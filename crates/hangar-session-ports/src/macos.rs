use std::ffi::OsString;
use std::io;
use std::ptr;

use hangar_port_stop::pids;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::mac_layout::listening;
use crate::{Listener, ProcessInfo, Scan, is_devtools, reachable_locally, sorted};

/// `PROC_PIDFDSOCKETINFO` do `sys/proc_info.h`, que o `libc` não traz.
const SOCKET_INFO: libc::c_int = 3;
/// Maior que a `socket_fdinfo`: o kernel recusa buffer menor que ela.
const SOCKET_BUFFER: usize = 1024;

/// Não há tabela de sockets separada dos donos: lê os fds de todo processo deste usuário, e quem não é
/// candidato sai com o pid, para a sessão ser achada pela chave herdada.
pub(crate) fn scan() -> io::Result<Scan> {
    let mut found = Vec::new();
    for pid in pids()? {
        let ports: Vec<_> = sockets(pid).into_iter().filter(|(_, addr)| reachable_locally(*addr)).collect();
        if ports.is_empty() { continue; }
        let process = name(pid);
        found.extend(ports.into_iter().map(|(port, addr)| Listener { port, pid: pid.unsigned_abs(), process: process.clone(), addr }));
    }
    Ok(Scan { listeners: sorted(found), outside: Vec::new() })
}

/// Processo de outro usuário não se deixa ler e sai sem sockets.
fn sockets(pid: libc::pid_t) -> Vec<(u16, std::net::IpAddr)> {
    // SAFETY: buffer nulo com tamanho zero só pergunta o espaço.
    let need = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, ptr::null_mut(), 0) };
    if need <= 0 { return Vec::new(); }
    let mut fds = vec![libc::proc_fdinfo { proc_fd: 0, proc_fdtype: 0 }; need as usize / size_of::<libc::proc_fdinfo>()];
    // SAFETY: o tamanho em bytes é o do próprio vetor.
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), size_of_val(&fds[..]) as libc::c_int) };
    fds.truncate(got.max(0) as usize / size_of::<libc::proc_fdinfo>());
    fds.iter().filter(|fd| fd.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32).filter_map(|fd| {
        let mut raw = [0u8; SOCKET_BUFFER];
        // SAFETY: o tamanho passado é o do buffer.
        let got = unsafe { libc::proc_pidfdinfo(pid, fd.proc_fd, SOCKET_INFO, raw.as_mut_ptr().cast(), SOCKET_BUFFER as libc::c_int) };
        listening(raw.get(..usize::try_from(got).ok()?)?)
    }).collect()
}

fn name(pid: libc::pid_t) -> String {
    let mut raw = [0u8; 256];
    // SAFETY: o tamanho passado é o do buffer.
    let got = unsafe { libc::proc_name(pid, raw.as_mut_ptr().cast(), raw.len() as u32) };
    String::from_utf8_lossy(&raw[..got.max(0) as usize]).into_owned()
}

/// O kernel esconde o ambiente dos executáveis do próprio sistema: eles ficam sem chave.
pub(crate) fn process_info(pid: u32) -> ProcessInfo {
    let system = launch_facts(pid);
    let Some(process) = system.process(Pid::from_u32(pid)) else { return ProcessInfo::default() };
    ProcessInfo {
        session_key: environ_var(process.environ(), process.cmd(), "CP_SESSION_KEY"),
        devtools: is_devtools(process.cmd().iter().map(|arg| arg.to_string_lossy())),
        process: name(pid as libc::pid_t),
    }
}

/// Só este processo, com os argumentos e o ambiente.
fn launch_facts(pid: u32) -> System {
    let facts = ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always).with_environ(UpdateKind::Always);
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[Pid::from_u32(pid)]), true, facts);
    system
}

/// O `sysinfo` pula argumento vazio e completa a conta com o começo do ambiente: em quem troca o próprio título
/// (`process.title`), que zera os argumentos, a variável aparece em `cmd`.
fn environ_var(environ: &[OsString], cmd: &[OsString], name: &str) -> Option<String> {
    environ.iter().chain(cmd)
        .find_map(|item| item.to_str()?.strip_prefix(name)?.strip_prefix('='))
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[test]
    fn this_process_holds_its_own_listeners_in_both_families() {
        let v4 = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let v6 = std::net::TcpListener::bind((Ipv6Addr::UNSPECIFIED, 0)).unwrap();
        let found = scan().unwrap();
        for (listener, addr) in [(&v4, IpAddr::V4(Ipv4Addr::LOCALHOST)), (&v6, IpAddr::V6(Ipv6Addr::UNSPECIFIED))] {
            let port = listener.local_addr().unwrap().port();
            let mine = found.listeners.iter().find(|l| l.port == port && l.pid == std::process::id()).unwrap();
            assert_eq!(mine.addr, addr);
            assert!(!mine.process.is_empty());
        }
    }

    #[test]
    fn this_process_arguments_and_environment_are_read() {
        let pid = std::process::id();
        let system = launch_facts(pid);
        let process = system.process(Pid::from_u32(pid)).unwrap();
        assert_eq!(process.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>(), std::env::args().collect::<Vec<_>>());
        assert_eq!(environ_var(process.environ(), &[], "PATH"), std::env::var("PATH").ok());
        assert_eq!(environ_var(process.environ(), &[], "PAT"), None, "só pelo nome inteiro");
        assert!(!process_info(pid).devtools);
    }

    #[test]
    fn a_variable_counted_as_an_argument_is_still_found() {
        let list = |items: &[&str]| items.iter().map(OsString::from).collect::<Vec<_>>();
        let (environ, cmd) = (list(&["PATH=/bin"]), list(&["minha-api", "HOME=/h", "CP_SESSION_KEY=abc=d"]));
        assert_eq!(environ_var(&environ, &cmd, "CP_SESSION_KEY").as_deref(), Some("abc=d"));
        assert_eq!(environ_var(&list(&["CP_SESSION_KEY="]), &[], "CP_SESSION_KEY"), None);
    }
}
