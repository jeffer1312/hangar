//! As travas de arquivo (`flock`) como o kernel as lista. Tentar pegar uma só para saber se está livre faria outro processo
//! achá-la ocupada.
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// O arquivo como o kernel o lista. O inode sozinho se repete entre discos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileId { device: (u32, u32), inode: u64 }

impl FileId {
    /// `None`: o arquivo não existe. O dispositivo vem da montagem: no btrfs, o do `stat` é outro.
    pub fn of(path: &Path) -> io::Result<Option<Self>> {
        let file = match File::open(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            opened => opened?,
        };
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
        let mounts = fs::read("/proc/self/mountinfo")?;
        let device = info.lines().find_map(|line| line.strip_prefix("mnt_id:")).and_then(|mount| device_of(&String::from_utf8_lossy(&mounts), mount.trim()))
            .ok_or_else(|| io::Error::other("o disco do arquivo não está entre as montagens"))?;
        Ok(Some(Self { device, inode: file.metadata()?.ino() }))
    }
}

/// `39 1 0:33 /@ / rw …`: o id da montagem, o da de cima e o dispositivo.
fn device_of(mounts: &str, mount: &str) -> Option<(u32, u32)> {
    let line = mounts.lines().find(|line| line.split(' ').next() == Some(mount))?;
    let (major, minor) = line.split(' ').nth(2)?.split_once(':')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

pub struct Lock { pub waiting: bool, pub pid: u32, pub file: FileId }

/// `1: -> FLOCK  ADVISORY  WRITE 123 00:2d:456 0 EOF`; a seta é de quem espera.
fn parse(text: &str) -> Vec<Lock> {
    text.lines().filter_map(|line| {
        let mut fields = line.split_whitespace().skip(1).peekable();
        let waiting = fields.next_if_eq(&"->").is_some();
        if fields.next()? != "FLOCK" { return None; }
        let pid = fields.nth(2)?.parse().ok()?;
        let mut file = fields.next()?.split(':');
        let mut part = || u32::from_str_radix(file.next()?, 16).ok();
        let device = (part()?, part()?);
        Some(Lock { waiting, pid, file: FileId { device, inode: file.next()?.parse().ok()? } })
    }).collect()
}

pub fn all() -> io::Result<Vec<Lock>> { Ok(parse(&fs::read_to_string("/proc/locks")?)) }

/// Alguém segura a trava deste arquivo.
pub fn held(path: &Path) -> io::Result<bool> {
    let Some(file) = FileId::of(path)? else { return Ok(false) };
    Ok(all()?.iter().any(|lock| !lock.waiting && lock.file == file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_list_tells_who_holds_from_who_waits_and_on_which_disk() {
        let text = "1: FLOCK  ADVISORY  WRITE 10 00:21:456 0 EOF\n1: -> FLOCK  ADVISORY  WRITE 20 00:21:456 0 EOF\n\
            2: POSIX  ADVISORY  WRITE 30 08:01:789 0 EOF\n3: OFDLCK ADVISORY  READ -1 08:01:790 0 EOF\n4: FLOCK  ADVISORY  WRITE 40 00:1c:456 0 EOF\n";
        let file = |minor: u32| FileId { device: (0, minor), inode: 456 };
        let found: Vec<_> = parse(text).iter().map(|lock| (lock.waiting, lock.pid, lock.file)).collect();
        assert_eq!(found, [(false, 10, file(33)), (true, 20, file(33)), (false, 40, file(28))]);
        let mounts = "39 1 0:33 /@ / rw,noatime shared:1 - btrfs /dev/x rw\n390 39 0:28 / /run rw - tmpfs tmpfs rw\n";
        assert_eq!((device_of(mounts, "39"), device_of(mounts, "390"), device_of(mounts, "3")), (Some((0, 33)), Some((0, 28)), None));
    }

    #[test]
    fn a_lock_is_seen_without_touching_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        assert!(!held(&path).unwrap() && !path.exists());
        let lock = File::create(&path).unwrap();
        lock.try_lock().unwrap();
        assert!(held(&path).unwrap());
        drop(lock);
        assert!(!held(&path).unwrap());
    }
}
