//! Memória, swap, carga, núcleos e disco desta máquina, para o bloco "Esta máquina", e a carga que
//! o balanceamento lê na hora.
#[cfg(not(target_os = "linux"))]
use std::path::Component;
use std::path::{Path, PathBuf};

use hangar_api::status::{DirSize, DiskUse, HostBlock};
#[cfg(not(target_os = "linux"))]
use sysinfo::{DiskRefreshKind, Disks};
#[cfg(not(windows))]
use sysinfo::CpuRefreshKind;
use sysinfo::{MemoryRefreshKind, System};

/// Leitor da máquina que guarda o `System` entre as rodadas; cada leitura o atualiza.
///
/// No Linux o disco é perguntado só no caminho da casa e da pasta temporária: listar todos os pontos
/// de montagem consultaria também os de rede e FUSE (rclone, sshfs), e um deles parado prende a thread
/// num estado que nem o SIGKILL encerra, segurando a parada do servidor. O macOS segue na lista, que
/// conta o espaço que o sistema libera sozinho; o `statvfs` não conta.
#[derive(Default)]
pub struct HostReader {
    system: System,
    /// O uso da CPU é a diferença desde a leitura anterior: a primeira não tem base e sai `None`.
    cpu_primed: bool,
    #[cfg(not(target_os = "linux"))]
    disks: Disks,
}

impl HostReader {
    /// Lê a máquina com o disco da partição da casa do usuário e da pasta temporária. `None` quando
    /// não há casa ou nenhum disco a contém: sem disco não há bloco.
    pub fn read(&mut self, dir_hangar: DirSize, dir_build_cache: DirSize) -> Option<HostBlock> {
        let home = std::env::home_dir()?;
        self.read_at(&home, &std::env::temp_dir(), dir_hangar, dir_build_cache)
    }

    pub fn read_at(&mut self, home: &Path, temp: &Path, dir_hangar: DirSize, dir_build_cache: DirSize) -> Option<HostBlock> {
        self.system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram().with_swap());
        // Não `refresh_cpu_list`: ele recria a lista e zera a base da diferença.
        self.system.refresh_cpu_usage();
        let cpu_pct = std::mem::replace(&mut self.cpu_primed, true).then(|| f64::from(self.system.global_cpu_usage()))
            .filter(|pct| pct.is_finite());
        let (disk_home, disk_tmp) = self.disks(home, temp)?;
        let system = &self.system;
        Some(HostBlock {
            mem_total: system.total_memory(),
            mem_available: system.available_memory(),
            swap_total: system.total_swap(),
            swap_used: system.used_swap(),
            load: load(),
            cpus: u32::try_from(system.cpus().len()).unwrap_or(u32::MAX),
            disk_home,
            disk_tmp,
            dir_hangar,
            dir_build_cache,
            cpu_pct,
        })
    }
}

#[cfg(windows)]
fn load() -> Option<[f64; 3]> { None }

#[cfg(not(windows))]
fn load() -> Option<[f64; 3]> {
    let l = System::load_average();
    Some([l.one, l.five, l.fifteen])
}

/// Bytes livres no disco que guarda `path`; `None` quando ele não responde.
pub fn free_bytes(path: &Path) -> Option<u64> {
    #[cfg(target_os = "linux")]
    let usage = disk_at(path)?.usage;
    #[cfg(not(target_os = "linux"))]
    let usage = {
        let disks = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage());
        usage(disk_of(&disks, path)?)
    };
    Some(usage.total.saturating_sub(usage.used))
}

/// Memória e processador de agora, para quem escolhe a máquina de uma sessão nova.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacementLoad {
    pub mem_total: u64,
    pub mem_available: u64,
    /// `None` quando a máquina não sabe medir.
    pub cpu_pct: Option<f32>,
}

/// Lido na hora, sem medidor ligado: no Windows bloqueia o intervalo de duas amostras.
pub fn placement_load() -> PlacementLoad {
    let mut system = System::new();
    system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    PlacementLoad { mem_total: system.total_memory(), mem_available: system.available_memory(), cpu_pct: cpu_pct(&mut system) }
}

/// O Windows não tem carga média: uso medido entre duas amostras.
#[cfg(windows)]
fn cpu_pct(system: &mut System) -> Option<f32> {
    system.refresh_cpu_usage();
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    system.refresh_cpu_usage();
    Some(system.global_cpu_usage())
}

/// Carga média de 5 min sobre os núcleos: o limite do dono fala dos últimos 5 min.
#[cfg(not(windows))]
fn cpu_pct(system: &mut System) -> Option<f32> {
    system.refresh_cpu_list(CpuRefreshKind::nothing());
    load_pct(System::load_average().five, system.cpus().len())
}

#[cfg_attr(windows, allow(dead_code))]
fn load_pct(five: f64, cpus: usize) -> Option<f32> {
    (cpus > 0).then(|| (five / cpus as f64 * 100.0) as f32)
}

impl HostReader {
    /// O disco da casa e o da pasta temporária quando é outro.
    #[cfg(target_os = "linux")]
    fn disks(&mut self, home: &Path, temp: &Path) -> Option<(DiskUse, Option<DiskUse>)> {
        let home = disk_at(home)?;
        let tmp = disk_at(temp).filter(|tmp| !tmp.same_disk(&home)).map(|tmp| tmp.usage);
        Some((home.usage, tmp))
    }

    #[cfg(not(target_os = "linux"))]
    fn disks(&mut self, home: &Path, temp: &Path) -> Option<(DiskUse, Option<DiskUse>)> {
        self.disks.refresh_specifics(true, DiskRefreshKind::nothing().with_storage());
        let home_disk = disk_of(&self.disks, home)?;
        let tmp = disk_of(&self.disks, temp).filter(|tmp| tmp.mount_point() != home_disk.mount_point()).map(usage);
        Some((usage(home_disk), tmp))
    }
}

/// O disco que guarda um caminho: o dispositivo e a montagem, para comparar, e o uso.
#[cfg(target_os = "linux")]
struct PathDisk {
    device: u64,
    /// `None` em kernel que não informa a montagem.
    mount: Option<u64>,
    usage: DiskUse,
}

#[cfg(target_os = "linux")]
impl PathDisk {
    /// No btrfs cada subvolume tem o próprio dispositivo, mesmo sem montagem própria: mesma montagem é o mesmo disco.
    fn same_disk(&self, other: &Self) -> bool {
        self.device == other.device || (self.mount.is_some() && self.mount == other.mount)
    }
}

/// O disco de `path`, perguntado só por esse caminho. Caminho que ainda não existe usa a pasta existente
/// mais próxima acima dele, como o ponto de montagem que o contém. `None` quando nem a raiz responde ou
/// o tamanho vem zerado.
#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_cast)] // os campos do `statvfs` mudam de largura entre sistemas
fn disk_at(path: &Path) -> Option<PathDisk> {
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let path = resolved(path);
    let (path, meta) = path.ancestors().find_map(|dir| std::fs::metadata(dir).ok().map(|meta| (dir, meta)))?;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: caminho terminado em zero e destino do tamanho do `statvfs`, preenchido quando volta 0.
    while unsafe { libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted { return None; }
    }
    // SAFETY: a chamada acima devolveu 0.
    let stat = unsafe { stat.assume_init() };
    let block = stat.f_frsize as u64;
    let total = block.saturating_mul(stat.f_blocks as u64);
    let available = block.saturating_mul(stat.f_bavail as u64);
    (total > 0).then(|| PathDisk {
        device: meta.dev(),
        mount: mount_id(&c_path),
        usage: DiskUse { used: total.saturating_sub(available), total },
    })
}

/// A montagem que contém o caminho, sem consultar as outras.
#[cfg(target_os = "linux")]
fn mount_id(path: &std::ffi::CStr) -> Option<u64> {
    let mut stat = std::mem::MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: caminho terminado em zero e destino do tamanho do `statx`.
    if unsafe { libc::statx(libc::AT_FDCWD, path.as_ptr(), 0, libc::STATX_MNT_ID, stat.as_mut_ptr()) } != 0 { return None; }
    // SAFETY: só inteiros, zerados antes da chamada.
    let stat = unsafe { stat.assume_init() };
    (stat.stx_mask & libc::STATX_MNT_ID != 0).then_some(stat.stx_mnt_id)
}

#[cfg(not(target_os = "linux"))]
fn usage(disk: &sysinfo::Disk) -> DiskUse {
    let total = disk.total_space();
    DiskUse { used: total.saturating_sub(disk.available_space()), total }
}

/// O disco cujo ponto de montagem é o prefixo mais longo do caminho.
#[cfg(not(target_os = "linux"))]
fn disk_of<'a>(disks: &'a Disks, path: &Path) -> Option<&'a sysinfo::Disk> {
    let path = resolved(path);
    disks.list().iter()
        .filter(|disk| disk.total_space() > 0 && contains(disk.mount_point(), &path))
        .max_by_key(|disk| disk.mount_point().components().count())
}

/// Caminho absoluto sem link no meio. No Windows o `canonicalize` devolve `\\?\C:\...`, que não casa
/// com o ponto de montagem `C:\`: ali basta o absoluto.
fn resolved(path: &Path) -> PathBuf {
    if cfg!(windows) {
        return std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    }
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Comparação por componente; no Windows a letra do disco e os nomes não diferenciam maiúscula.
#[cfg(not(target_os = "linux"))]
fn contains(mount: &Path, path: &Path) -> bool {
    let norm = |c: Component<'_>| {
        let text = c.as_os_str().to_string_lossy().into_owned();
        if cfg!(windows) { text.to_lowercase() } else { text }
    };
    let mut path = path.components();
    mount.components().all(|m| path.next().is_some_and(|p| norm(p) == norm(m)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: DirSize = DirSize { bytes: None, computing: false };

    #[test]
    fn host_reading_is_within_ranges() {
        let home = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let mut reader = HostReader::default();
        let host = reader.read_at(home.path(), temp.path(), NONE, NONE).expect("disco da pasta");
        assert_eq!(host.cpu_pct, None, "a primeira leitura da CPU não tem base");
        let second = reader.read_at(home.path(), temp.path(), NONE, NONE).expect("a segunda leitura atualiza o mesmo leitor");
        // Sem espera entre as leituras a diferença pode não ter base; com ela, fica na escala da máquina.
        assert!(second.cpu_pct.is_none_or(|pct| (0.0..=100.0).contains(&pct)), "{:?}", second.cpu_pct);
        assert!(host.mem_total > 0);
        assert!(host.mem_available > 0 && host.mem_available <= host.mem_total);
        assert!(host.swap_used <= host.swap_total);
        assert!(host.cpus > 0);
        assert!(0 < host.disk_home.used && host.disk_home.used <= host.disk_home.total);
        assert_eq!(host.disk_tmp, None, "pasta temporária no mesmo disco da casa não repete o disco");
        let missing = home.path().join("ainda-nao-existe");
        assert!(reader.read_at(&missing, temp.path(), NONE, NONE).is_some(), "casa inexistente usa a pasta de cima");
        if cfg!(windows) {
            assert_eq!(host.load, None);
        } else {
            assert!(host.load.is_some_and(|l| l.iter().all(|v| *v >= 0.0)));
        }
        assert_eq!((host.dir_hangar, host.dir_build_cache), (NONE, NONE), "tamanhos vêm de quem chama");
    }

    #[test]
    fn load_over_cores_is_percent() {
        assert_eq!(load_pct(4.0, 8), Some(50.0));
        assert_eq!(load_pct(12.0, 8), Some(150.0), "carga acima dos núcleos passa de 100");
        assert_eq!(load_pct(1.0, 0), None, "sem núcleos lidos não há medida");
    }

    #[test]
    fn placement_load_measures_on_every_system() {
        let load = placement_load();
        assert!(load.mem_total > 0 && load.mem_available <= load.mem_total);
        assert!(load.cpu_pct.is_some_and(|pct| pct >= 0.0), "{load:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn temp_disk_repeats_only_by_device_or_mount() {
        let disk = |device, mount| PathDisk { device, mount, usage: DiskUse { used: 1, total: 2 } };
        let home = disk(1, Some(10));
        assert!(disk(1, Some(11)).same_disk(&home), "mesmo dispositivo em duas montagens");
        assert!(disk(2, Some(10)).same_disk(&home), "subvolume btrfs sem montagem própria");
        assert!(!disk(2, Some(11)).same_disk(&home), "outro disco");
        assert!(!disk(2, None).same_disk(&disk(1, None)), "sem a montagem vale só o dispositivo");
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn mount_contains_by_component() {
        assert!(contains(Path::new("/"), Path::new("/home/u")));
        assert!(contains(Path::new("/home"), Path::new("/home/u")));
        assert!(!contains(Path::new("/home"), Path::new("/homes/u")), "prefixo de texto não é prefixo de pasta");
        assert!(!contains(Path::new("/tmp"), Path::new("/")));
    }
}
