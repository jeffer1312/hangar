use std::io;
use std::mem::{MaybeUninit, size_of};
use std::ptr;

use crate::{Proc, Table};

pub(crate) fn read_table() -> io::Result<Table> {
    Ok(pids()?.into_iter().filter_map(read).map(|p| (p.pid, p)).collect())
}

/// `None` = já saiu.
pub fn start_of(pid: u32) -> io::Result<Option<u64>> {
    let pid = libc::pid_t::try_from(pid).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    match info::<libc::proc_bsdinfo>(pid, libc::PROC_PIDTBSDINFO) {
        Ok(p) => Ok(Some(start(&p))),
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => Ok(None),
        Err(error) => Err(error),
    }
}

fn start(p: &libc::proc_bsdinfo) -> u64 { p.pbi_start_tvsec * 1_000_000 + p.pbi_start_tvusec }

fn state(status: u32) -> u8 { if status == libc::SZOMB { b'Z' } else { b'S' } }

/// O início de processo de outro usuário não se lê: ele entra com zero, porque a tabela precisa dele para
/// achar os ancestrais protegidos.
fn read(pid: libc::pid_t) -> Option<Proc> {
    if let Ok(p) = info::<libc::proc_bsdinfo>(pid, libc::PROC_PIDTBSDINFO) {
        return Some(Proc { pid: p.pbi_pid, ppid: p.pbi_ppid, pgid: p.pbi_pgid, start: start(&p), state: state(p.pbi_status) });
    }
    let p = info::<libc::proc_bsdshortinfo>(pid, libc::PROC_PIDT_SHORTBSDINFO).ok()?;
    Some(Proc { pid: p.pbsi_pid, ppid: p.pbsi_ppid, pgid: p.pbsi_pgid, start: 0, state: state(p.pbsi_status) })
}

/// As structs do `proc_pidinfo`: só inteiros, em que qualquer conteúdo é válido.
trait Plain {}
impl Plain for libc::proc_bsdinfo {}
impl Plain for libc::proc_bsdshortinfo {}

fn info<T: Plain>(pid: libc::pid_t, flavor: libc::c_int) -> io::Result<T> {
    let mut out = MaybeUninit::<T>::zeroed();
    let size = size_of::<T>() as libc::c_int;
    // SAFETY: o tamanho passado é o da struct.
    let got = unsafe { libc::proc_pidinfo(pid, flavor, 0, out.as_mut_ptr().cast(), size) };
    if got <= 0 { return Err(io::Error::last_os_error()); }
    if got != size { return Err(io::ErrorKind::InvalidData.into()); }
    // SAFETY: o kernel preencheu a struct inteira, e `Plain` aceita qualquer conteúdo.
    Ok(unsafe { out.assume_init() })
}

/// Todos os processos da máquina.
pub fn pids() -> io::Result<Vec<libc::pid_t>> {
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
