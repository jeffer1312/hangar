use std::io;
use std::ptr;

use crate::mac_layout::{listening, procargs};
use crate::{Listener, ProcessInfo, Scan, environ_var, is_devtools, reachable_locally, sorted};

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

fn pids() -> io::Result<Vec<libc::pid_t>> {
    // SAFETY: buffer nulo com tamanho zero só pergunta a quantidade.
    let mut room = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) }.max(0) as usize + 64;
    loop {
        let mut pids: Vec<libc::pid_t> = vec![0; room];
        // SAFETY: o tamanho em bytes é o do próprio vetor.
        let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size_of_val(&pids[..]) as libc::c_int) };
        if got <= 0 { return Err(io::Error::last_os_error()); }
        // Lista cheia pode ter sido cortada.
        if (got as usize) < room {
            pids.truncate(got as usize);
            pids.retain(|pid| *pid > 0);
            return Ok(pids);
        }
        room *= 2;
    }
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
    let Ok(pid) = libc::pid_t::try_from(pid) else { return ProcessInfo::default() };
    let raw = raw_procargs(pid).unwrap_or_else(|e| {
        tracing::debug!(pid, kind = ?e.kind(), "session ports: process info unreadable");
        Vec::new()
    });
    let (args, environ) = procargs(&raw).unwrap_or_default();
    ProcessInfo {
        session_key: environ_var(environ, b"CP_SESSION_KEY"),
        devtools: is_devtools(args.into_iter().map(String::from_utf8_lossy)),
        process: name(pid),
    }
}

fn raw_procargs(pid: libc::pid_t) -> io::Result<Vec<u8>> {
    let mut max: libc::c_int = 0;
    let mut size = size_of::<libc::c_int>();
    // SAFETY: `max` e `size` descrevem o mesmo `c_int`; nada é gravado no kernel.
    if unsafe { libc::sysctl([libc::CTL_KERN, libc::KERN_ARGMAX].as_mut_ptr(), 2, (&raw mut max).cast(), &mut size, ptr::null_mut(), 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut raw = vec![0u8; max.max(0) as usize];
    let mut size = raw.len();
    // SAFETY: `size` entra com o tamanho do buffer e volta com o que foi escrito.
    if unsafe { libc::sysctl([libc::CTL_KERN, libc::KERN_PROCARGS2, pid].as_mut_ptr(), 3, raw.as_mut_ptr().cast(), &mut size, ptr::null_mut(), 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    raw.truncate(size);
    Ok(raw)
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
        let raw = raw_procargs(std::process::id() as libc::pid_t).unwrap();
        let (args, environ) = procargs(&raw).unwrap();
        assert_eq!(args.into_iter().map(|a| String::from_utf8_lossy(a).into_owned()).collect::<Vec<_>>(), std::env::args().collect::<Vec<_>>());
        assert_eq!(environ_var(environ, b"PATH"), std::env::var("PATH").ok());
        assert!(!process_info(std::process::id()).devtools);
    }
}
