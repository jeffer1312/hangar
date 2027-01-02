//! As travas de arquivo como o kernel as lista. Tentar pegar uma só para saber se está livre faria outro comando achá-la
//! ocupada.
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

struct Lock { waiting: bool, pid: u32, inode: u64 }

/// `1: -> FLOCK  ADVISORY  WRITE 123 00:2d:456 0 EOF`; a seta é de quem espera.
fn parse(text: &str) -> Vec<Lock> {
    text.lines().filter_map(|line| {
        let mut fields = line.split_whitespace().skip(1).peekable();
        let waiting = fields.next_if_eq(&"->").is_some();
        if fields.next()? != "FLOCK" { return None; }
        let pid = fields.nth(2)?.parse().ok()?;
        // O dispositivo fica de fora: no btrfs não é o que o `stat` diz.
        let inode = fields.next()?.rsplit(':').next()?.parse().ok()?;
        Some(Lock { waiting, pid, inode })
    }).collect()
}

fn read() -> io::Result<Vec<Lock>> { Ok(parse(&fs::read_to_string("/proc/locks")?)) }

/// Alguém segura a trava deste arquivo.
pub fn held(path: &Path) -> io::Result<bool> {
    let inode = match fs::metadata(path) {
        Ok(meta) => meta.ino(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    Ok(read()?.iter().any(|lock| !lock.waiting && lock.inode == inode))
}

/// O comando `child` está parado à espera da vez da máquina ou da pasta de compilação do cargo. Trava que um teste dele
/// espera não conta.
pub fn waits(child: u32, machine: &Path) -> io::Result<bool> {
    let turn = fs::metadata(machine).ok().map(|meta| meta.ino());
    Ok(read()?.iter().any(|lock| lock.waiting && (Some(lock.inode) == turn || process(lock.pid).is_some_and(|(name, _)| name == "cargo")) && descends(lock.pid, child)))
}

/// O nome e o pai. `pid (nome) estado pai …`, e o nome pode ter espaço e parêntese.
fn process(pid: u32) -> Option<(String, u32)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (name, rest) = stat.split_once('(')?.1.rsplit_once(')')?;
    Some((name.to_owned(), rest.split_whitespace().nth(1)?.parse().ok()?))
}

fn descends(pid: u32, from: u32) -> bool {
    std::iter::successors(Some(pid), |pid| process(*pid).map(|(_, parent)| parent).filter(|parent| *parent > 1)).any(|pid| pid == from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_list_tells_who_holds_from_who_waits() {
        let text = "1: FLOCK  ADVISORY  WRITE 10 00:2d:456 0 EOF\n1: -> FLOCK  ADVISORY  WRITE 20 00:2d:456 0 EOF\n\
            2: POSIX  ADVISORY  WRITE 30 08:01:789 0 EOF\n3: OFDLCK ADVISORY  READ -1 08:01:790 0 EOF\n";
        let found: Vec<_> = parse(text).iter().map(|lock| (lock.waiting, lock.pid, lock.inode)).collect();
        assert_eq!(found, [(false, 10, 456), (true, 20, 456)]);
    }

    #[test]
    fn a_lock_is_seen_without_touching_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        assert!(!held(&path).unwrap() && !path.exists());
        let lock = crate::try_lock(&path).unwrap().unwrap();
        assert!(held(&path).unwrap());
        assert!(!waits(std::process::id(), &path).unwrap());
        drop(lock);
        assert!(!held(&path).unwrap());
    }

    #[test]
    fn a_process_descends_from_itself_and_its_parents_only() {
        let me = std::process::id();
        let parent = process(me).unwrap().1;
        assert!(descends(me, me) && !descends(parent, me));
        assert!(parent <= 1 || descends(me, parent));
    }
}
