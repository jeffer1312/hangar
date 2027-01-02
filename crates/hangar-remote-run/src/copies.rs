//! As cópias de projeto na executora: até duas por repositório, cada uma de um comando por vez, com o que já foi compilado.
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hangar_core::project::ProjectId;

use crate::protocol::RunRequest;

/// Livre no disco para criar uma cópia, e abaixo do qual o que está rodando para.
pub const DISK_TO_START: u64 = 15 * 1024 * 1024 * 1024;
pub const DISK_TO_GO_ON: u64 = 5 * 1024 * 1024 * 1024;
/// Basta a uma cópia pronta: ela recompila pouco, e refazer outra sai mais caro.
pub const DISK_TO_REUSE: u64 = 10 * 1024 * 1024 * 1024;
/// Cópia parada há mais que isto sai.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// O que o nome da segunda cópia tem a mais.
const SECOND: &str = ".2";

/// Um passo para o comando caber no disco, do que custa menos refazer ao que custa mais.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    /// Os pacotes baixados que o sistema guarda.
    Packages,
    /// As outras cópias livres.
    Others,
    /// A própria cópia.
    Own,
    Fits,
    Full,
}

/// O passo depois de `last`. `ready`: a cópia já existia; `wanted`: o que ela pede livre.
pub fn next_room(last: Option<Room>, ready: bool, wanted: u64, free: u64) -> Room {
    let enough = match last {
        None | Some(Room::Packages) => wanted,
        // Sem mais o que apagar, o tamanho anotado não recusa: é só previsão, e o disco é vigiado durante o comando.
        Some(Room::Others) => wanted.min(DISK_TO_START),
        _ => DISK_TO_START,
    };
    match last {
        _ if free >= enough => Room::Fits,
        None => Room::Packages,
        Some(Room::Packages) => Room::Others,
        Some(Room::Others) if ready => Room::Own,
        _ => Room::Full,
    }
}

/// A cópia reservada; a trava sai com ela, mesmo que o processo morra.
pub struct Copy {
    pub folder: PathBuf,
    base: PathBuf,
    name: String,
    _lock: crate::Lock,
}

fn base(home: &Path) -> PathBuf { crate::base_dir(home).join("copies") }

/// O nome da pasta: o do repositório e um resumo do endereço, para dois `app` não dividirem a mesma.
pub(crate) fn name_of(origin: &str) -> String {
    let id = ProjectId::from_origin(origin).map_or_else(|| origin.to_owned(), |project| project.0);
    let last: String = id.rsplit('/').next().unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(60).collect();
    format!("{last}-{}", &hangar_core::ids::sha256_hex(id.as_bytes())[..8])
}

/// A cópia por lista de arquivos é outra pasta: ela não tem `.git`.
fn copy_name(request: &RunRequest, by_files: bool) -> String {
    let name = name_of(&request.project_id());
    if by_files { format!("{name}-files") } else { name }
}

fn note(base: &Path, name: &str, kind: &str) -> PathBuf { base.join(".notes").join(format!("{name}.{kind}")) }

/// Quem pede, como a cópia o anota: a máquina e o checkout dela.
fn owner_of(request: &RunRequest) -> String { format!("{}\n{}", request.from, request.checkout) }

/// A data do escopo anotado é a do último uso.
fn last_used(base: &Path, name: &str) -> Option<SystemTime> {
    fs::metadata(note(base, name, "unit")).or_else(|_| fs::metadata(base.join(name))).and_then(|meta| meta.modified()).ok()
}

/// O maior tamanho anotado das cópias do projeto.
fn largest(base: &Path, name: &str) -> u64 {
    let first = name.strip_suffix(SECOND).unwrap_or(name);
    [first.to_owned(), format!("{first}{SECOND}")].iter()
        .filter_map(|name| fs::read_to_string(note(base, name, "size")).ok()?.parse().ok()).max().unwrap_or(0)
}

/// Uma cópia do projeto para o pedido: a livre que o mesmo checkout usou por último, a livre parada há mais tempo ou uma
/// nova. A segunda só nasce com disco sobrando (`free`): apagar outra para isso trocaria uma espera por uma compilação inteira.
/// `by_files`: a que recebe o código por lista de arquivos.
pub fn take(home: &Path, request: &RunRequest, by_files: bool, free: impl Fn() -> Option<u64>) -> io::Result<Option<Copy>> {
    take_in(&base(home), &copy_name(request, by_files), &owner_of(request), free)
}

/// Já há uma cópia que recebe o código por lista de arquivos.
pub fn ready_by_files(home: &Path, request: &RunRequest) -> bool { !in_order(&base(home), &copy_name(request, true), "").0.is_empty() }

/// O repositório de onde saiu uma cópia pelo git que ainda existe.
pub fn source_of(home: &Path, request: &RunRequest) -> Option<PathBuf> {
    let base = base(home);
    in_order(&base, &copy_name(request, false), "").0.iter().find_map(|name| fs::read_to_string(note(&base, name, "source")).ok()).map(PathBuf::from)
}

fn take_in(base: &Path, first: &str, owner: &str, free: impl Fn() -> Option<u64>) -> io::Result<Option<Copy>> {
    let (ready, missing) = in_order(base, first, owner);
    for name in &ready {
        if let Some(copy) = take_named(base, name)? { return Ok(Some(copy)); }
    }
    for (at, name) in missing.iter().enumerate() {
        if may_create(base, name, ready.is_empty() && at == 0, &free) && let Some(copy) = take_named(base, name)? { return Ok(Some(copy)); }
    }
    Ok(None)
}

/// As que existem, na ordem em que o pedido as quer, e as que faltam.
fn in_order(base: &Path, first: &str, owner: &str) -> (Vec<String>, Vec<String>) {
    let (mut ready, missing): (Vec<_>, Vec<_>) = [first.to_owned(), format!("{first}{SECOND}")].into_iter().partition(|name| base.join(name).exists());
    ready.sort_by_key(|name| last_used(base, name));
    let (own, others): (Vec<_>, Vec<_>) = ready.into_iter().partition(|name| fs::read_to_string(note(base, name, "owner")).ok().as_deref() == Some(owner));
    (own.into_iter().rev().chain(others).collect(), missing)
}

fn may_create(base: &Path, name: &str, only: bool, free: impl Fn() -> Option<u64>) -> bool {
    only || free().is_some_and(|free| free >= DISK_TO_START + largest(base, name))
}

/// A cópia que o pedido pegaria agora.
#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
pub struct Next {
    /// Há alguma cópia do projeto.
    pub exists: bool,
    /// Há uma livre, ou dá para criar.
    pub free: bool,
    pub warm: bool,
    /// Nada foi compilado nela ainda, ou ela vai ser criada.
    pub empty: bool,
    /// Há disco para ela sem apagar nada.
    pub fits: bool,
}

/// Como `take`, sem pegar nada.
#[cfg(target_os = "linux")]
pub fn next(home: &Path, request: &RunRequest, by_files: bool, free: Option<u64>) -> io::Result<Next> {
    let tool = crate::eligible::portable(&request.argv).map_err(|stay| io::Error::other(stay.to_string()))?;
    next_in(&base(home), &copy_name(request, by_files), &owner_of(request), &crate::history::command_key(request, tool), free)
}

#[cfg(target_os = "linux")]
fn next_in(base: &Path, first: &str, owner: &str, command: &str, free: Option<u64>) -> io::Result<Next> {
    use hangar_core::file_locks::held;
    let (ready, missing) = in_order(base, first, owner);
    let has = |needed: u64| free.is_none_or(|free| free >= needed);
    for name in &ready {
        if !held(&note(base, name, "lock"))? {
            return Ok(Next { exists: true, free: true, warm: built(base, name, command), empty: empty(base, name), fits: has(DISK_TO_REUSE) });
        }
    }
    let exists = !ready.is_empty();
    for (at, name) in missing.iter().enumerate() {
        if may_create(base, name, !exists && at == 0, || free) && !held(&note(base, name, "lock"))? {
            return Ok(Next { exists, free: true, warm: false, empty: true, fits: has(DISK_TO_START + largest(base, name)) });
        }
    }
    Ok(Next { exists, free: false, warm: ready.iter().any(|name| built(base, name, command)), empty: ready.iter().all(|name| empty(base, name)), fits: has(DISK_TO_REUSE) })
}

/// O comando já compilou inteiro nesta cópia. O `check` de um pacote não compila os testes de outro: a anotação é por comando.
fn built(base: &Path, name: &str, command: &str) -> bool {
    fs::read_to_string(note(base, name, "built")).is_ok_and(|text| text.lines().any(|line| line == command))
}

fn empty(base: &Path, name: &str) -> bool { !note(base, name, "built").exists() }

fn take_named(base: &Path, name: &str) -> io::Result<Option<Copy>> {
    fs::create_dir_all(base.join(".notes"))?;
    let lock = crate::try_lock(&note(base, name, "lock"))?;
    Ok(lock.map(|lock| Copy { folder: base.join(name), base: base.to_owned(), name: name.to_owned(), _lock: lock }))
}

impl Copy {
    /// Anota de quem é o comando de agora e o escopo dele, e devolve o escopo do anterior, que pode durar uns segundos a
    /// mais que o supervisor que caiu.
    pub fn begin(&self, unit: &str, request: &RunRequest) -> io::Result<Option<String>> {
        let path = note(&self.base, &self.name, "unit");
        let last = fs::read_to_string(&path).ok();
        fs::write(path, unit)?;
        fs::write(note(&self.base, &self.name, "owner"), owner_of(request))?;
        Ok(last)
    }

    /// Anota o repositório de onde ela sai.
    pub fn set_source(&self, source: &Path) -> io::Result<()> { fs::write(note(&self.base, &self.name, "source"), source.to_string_lossy().as_bytes()) }

    /// O disco livre que ela pede para começar: a que ainda não existe vai crescer até o tamanho das outras.
    pub fn disk_needed(&self) -> u64 { if self.folder.exists() { DISK_TO_REUSE } else { DISK_TO_START + largest(&self.base, &self.name) } }

    pub fn empty(&self) -> bool { empty(&self.base, &self.name) }
    /// O comando ainda não compilou inteiro nela: a memória medida numa quente não vale.
    pub fn cold(&self, command: &str) -> bool { !built(&self.base, &self.name, command) }
    pub fn set_cold(&self) -> io::Result<()> { self.forget("built") }
    pub fn set_warm(&self, command: &str) -> io::Result<()> {
        if !self.cold(command) { return Ok(()); }
        let path = note(&self.base, &self.name, "built");
        let before = match fs::read_to_string(&path) { Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(), read => read? };
        hangar_core::fs::atomic_write(&path, format!("{before}{command}\n").as_bytes())
    }

    /// Apaga a cópia e o tamanho anotado: o de uma que inchou ou quebrou não diz o da nova.
    pub fn discard(&self) -> io::Result<()> {
        self.clear()?;
        self.forget("size")
    }

    /// Apaga a cópia e o que se sabe dos arquivos dela.
    fn clear(&self) -> io::Result<()> {
        // Antes da pasta: apagada pela metade, ela não pode parecer compilada.
        self.set_cold()?;
        if self.folder.exists() { hangar_core::fs::remove_tree(&self.folder)?; }
        ["seen", "list"].into_iter().try_for_each(|kind| self.forget(kind))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn note(&self, kind: &str) -> PathBuf { note(&self.base, &self.name, kind) }

    pub(crate) fn forget(&self, kind: &str) -> io::Result<()> {
        match fs::remove_file(note(&self.base, &self.name, kind)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Anota o tamanho da cópia. Sem a trava: medir demora, e o próximo comando do mesmo checkout já quer esta.
pub fn note_size(folder: &Path) -> io::Result<()> {
    let (Some(base), Some(name)) = (folder.parent(), folder.file_name().and_then(|name| name.to_str())) else { return Ok(()) };
    match hangar_status::dirs::dir_bytes(folder) {
        Some(bytes) => hangar_core::fs::atomic_write(&note(base, name, "size"), bytes.to_string().as_bytes()),
        None => Ok(()),
    }
}

/// As cópias no disco, da parada há mais tempo para a mais recente.
fn oldest_first(base: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(base).into_iter().flatten().flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| !name.starts_with('.')).collect();
    names.sort_by_key(|name| last_used(base, name));
    names
}

/// O que sobrou de uma criação que caiu no meio.
fn drop_unfinished(base: &Path) {
    for entry in fs::read_dir(base).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().and_then(|name| name.strip_prefix('.')?.strip_suffix(".new")) else { continue };
        if let Ok(Some(_copy)) = take_named(base, name) { let _ = hangar_core::fs::remove_tree(&entry.path()); }
    }
}

/// Apaga as cópias livres, uma por vez e a parada há mais tempo primeiro, até `enough`.
pub fn evict(home: &Path, enough: impl Fn() -> bool) -> bool { evict_in(&base(home), enough) }

fn evict_in(base: &Path, enough: impl Fn() -> bool) -> bool {
    drop_unfinished(base);
    oldest_first(base).iter().any(|name| match take_named(base, name) {
        Ok(Some(copy)) => {
            let _ = copy.clear();
            // Conferir o disco pode demorar, e quem quer recriar esta não espera por isso.
            drop(copy);
            enough()
        }
        _ => false,
    })
}

/// Apaga as cópias livres paradas há mais de uma semana.
pub fn sweep(home: &Path, now: SystemTime) { sweep_in(&base(home), now) }

fn sweep_in(base: &Path, now: SystemTime) {
    drop_unfinished(base);
    for name in oldest_first(base) {
        let idle = || last_used(base, &name).is_some_and(|at| now.duration_since(at).is_ok_and(|age| age > KEEP));
        // Antes da trava: presa por um instante, a cópia quente pareceria ocupada e quem chega agora criaria outra.
        if !idle() { continue; }
        if let Ok(Some(copy)) = take_named(base, &name) && idle() { let _ = copy.clear(); }
    }
    // O tamanho de uma cópia que saiu apagaria as outras à toa e impediria a segunda para sempre num disco menor que ele.
    for entry in fs::read_dir(base.join(".notes")).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().and_then(|name| name.strip_suffix(".size")) else { continue };
        let old = entry.metadata().and_then(|meta| meta.modified()).is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > KEEP));
        if old && !base.join(name).exists() { let _ = fs::remove_file(entry.path()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOTS: u64 = u64::MAX;

    fn request(origin: &str, checkout: &str) -> RunRequest {
        RunRequest {
            id: "a".repeat(32), from: "nb".into(), origin: origin.into(), checkout: checkout.into(),
            argv: vec!["cargo".into(), "test".into()], cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), max_wait_secs: None, channel: None, project: None,
        }
    }

    fn used_at(base: &Path, name: &str, seconds: u64) {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        File::options().write(true).open(note(base, name, "unit")).unwrap().set_modified(at).unwrap();
    }

    /// Uma cópia pronta, usada por `owner` em `seconds`.
    fn ready(base: &Path, name: &str, owner: &str, seconds: u64) {
        let copy = take_named(base, name).unwrap().unwrap();
        fs::create_dir_all(&copy.folder).unwrap();
        copy.begin("x", &request("o", owner)).unwrap();
        used_at(base, name, seconds);
    }

    #[test]
    fn the_same_repository_shares_its_copies_and_the_last_command_is_known() {
        let home = tempfile::tempdir().unwrap();
        let take = |origin: &str| take(home.path(), &request(origin, "/h/app"), false, || Some(0)).unwrap();
        let first = take("https://example.com/a/app.git").unwrap();
        // O mesmo repositório por ssh é a mesma cópia; outro com o mesmo nome, não.
        assert!(take("git@example.com:a/app.git").is_none());
        assert!(take("https://example.com/b/app.git").is_some());
        assert_eq!(first.begin("um", &request("o", "/h/app")).unwrap(), None);
        assert_eq!(first.begin("dois", &request("o", "/h/app")).unwrap().as_deref(), Some("um"));
        drop(first);
        assert!(take("git@example.com:a/app.git").is_some());
    }

    #[test]
    fn projects_without_an_origin_never_share_a_copy_and_worktrees_do() {
        let name = |from: &str, folder: &str| copy_name(&RunRequest { from: from.into(), project: Some(folder.into()), ..request("", "/h/w") }, true);
        let first = name("nb", "/h/app");
        assert!(first.starts_with("app-") && first.ends_with("-files"), "{first}");
        assert_eq!(name("nb", "/h/app"), first, "a worktree muda o checkout, e não o repositório");
        for (from, folder) in [("pc", "/h/app"), ("nb", "/h/App"), ("nb", "/x/app")] { assert_ne!(name(from, folder), first, "{from} {folder}"); }
        // O mesmo projeto pelo git e por lista não divide a pasta.
        let both = RunRequest { project: Some("https://example.com/a/app".into()), ..request("https://example.com/a/app", "/h/w") };
        assert_ne!(copy_name(&both, true), copy_name(&both, false));
        let listed = RunRequest { origin: String::new(), ..both.clone() };
        assert_eq!(copy_name(&listed, true), copy_name(&both, true));
    }

    #[test]
    fn the_copy_of_the_same_checkout_comes_first_then_another_free_one_then_a_wait() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        ready(base, "app", "/h/um", 100);
        ready(base, "app.2", "/h/dois", 200);
        let take = |checkout: &str| take_in(base, "app", &owner_of(&request("o", checkout)), || Some(LOTS)).unwrap();
        let name = |copy: &Option<Copy>| copy.as_ref().map(|copy| copy.name.clone());
        for (checkout, wanted) in [("/h/um", "app"), ("/h/dois", "app.2"), ("/h/outro", "app")] {
            assert_eq!(name(&take(checkout)).as_deref(), Some(wanted), "{checkout}");
        }
        let held = take("/h/dois");
        assert_eq!(name(&held).as_deref(), Some("app.2"));
        let other = take("/h/dois");
        assert_eq!(name(&other).as_deref(), Some("app"));
        assert!(take("/h/um").is_none(), "nunca uma terceira");
        drop((held, other));
        ready(base, "app", "/h/dois", 100);
        assert_eq!(name(&take("/h/dois")).as_deref(), Some("app.2"), "das duas dele, a mais recente");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn looking_at_the_next_copy_creates_and_holds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("copies");
        let next = |free: u64| next_in(&base, "app", "x", "k", Some(free)).unwrap();
        let of = |exists: bool, free: bool, warm: bool, fits: bool| Next { exists, free, warm, empty: !warm, fits };
        assert_eq!((next(LOTS), next(0)), (of(false, true, false, true), of(false, true, false, false)));
        assert!(!base.exists());
        ready(&base, "app", "/h/um", 100);
        assert_eq!(next(LOTS), of(true, true, false, true), "nada compilado nela");
        take_named(&base, "app").unwrap().unwrap().set_warm("outro").unwrap();
        assert_eq!(next(LOTS), Next { empty: false, ..of(true, true, false, true) }, "pronta, mas não para este comando");
        take_named(&base, "app").unwrap().unwrap().set_warm("k").unwrap();
        assert_eq!((next(DISK_TO_REUSE), next(DISK_TO_REUSE - 1)), (of(true, true, true, true), of(true, true, true, false)));
        let held = take_named(&base, "app").unwrap().unwrap();
        assert_eq!(next(LOTS), of(true, true, false, true), "criaria a segunda");
        assert_eq!(next(DISK_TO_REUSE), of(true, false, true, true), "espera a que existe");
        held.set_cold().unwrap();
        drop(held);
        assert_eq!(next(LOTS), of(true, true, false, true));
        // Saiu do disco e deixou o tamanho: a nova vai crescer até ele, e caber só com menos apagaria as dos outros projetos.
        fs::remove_dir(base.join("app")).unwrap();
        fs::write(note(&base, "app", "size"), "1000").unwrap();
        assert_eq!((next(DISK_TO_START + 999), next(DISK_TO_START + 1000)), (of(false, true, false, false), of(false, true, false, true)));
    }

    #[test]
    fn a_second_copy_needs_disk_for_the_largest_one_and_the_first_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let take = |free: Option<u64>| take_in(base, "app", "x", || free).unwrap();
        let first = take(Some(0)).unwrap();
        // Ainda sendo criada, a primeira já conta.
        assert!(take(Some(DISK_TO_START - 1)).is_none());
        fs::create_dir_all(&first.folder).unwrap();
        fs::write(note(base, "app", "size"), "1000").unwrap();
        for free in [None, Some(DISK_TO_START + 999)] { assert!(take(free).is_none(), "{free:?}"); }
        let second = take(Some(DISK_TO_START + 1000)).unwrap();
        assert_eq!((second.name.as_str(), second.disk_needed(), first.disk_needed()), ("app.2", DISK_TO_START + 1000, DISK_TO_REUSE));
        first.discard().unwrap();
        assert_eq!(first.disk_needed(), DISK_TO_START, "a que inchou não impede a nova");
    }

    #[test]
    fn a_copy_of_the_previous_version_is_still_used() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("app")).unwrap();
        fs::create_dir_all(dir.path().join(".notes")).unwrap();
        fs::write(note(dir.path(), "app", "unit"), "antigo").unwrap();
        let copy = take_in(dir.path(), "app", "x", || Some(LOTS)).unwrap().unwrap();
        assert_eq!((copy.name.as_str(), copy.disk_needed(), copy.cold("k")), ("app", DISK_TO_REUSE, true));
        assert_eq!(copy.begin("novo", &request("o", "/h/app")).unwrap().as_deref(), Some("antigo"));
    }

    #[test]
    fn a_copy_is_cold_for_each_command_until_it_builds_there() {
        let dir = tempfile::tempdir().unwrap();
        let take = || take_named(dir.path(), "app").unwrap().unwrap();
        assert!(take().cold("check") && take().empty());
        for command in ["check", "test", "check"] { take().set_warm(command).unwrap(); }
        assert!(!take().cold("check") && !take().cold("test") && take().cold("tes") && !take().empty());
        take().set_cold().unwrap();
        assert!(take().cold("check") && take().empty());
        take().set_warm("check").unwrap();
        take().discard().unwrap();
        assert!(take().empty(), "a apagada não parece compilada");
    }

    #[test]
    fn room_comes_from_what_is_cheapest_to_make_again() {
        /// Os passos dados quando cada um deixa livre o valor seguinte de `free`.
        fn steps(ready: bool, wanted: u64, free: &[u64]) -> Vec<Room> {
            let mut steps: Vec<Room> = Vec::new();
            for free in free { steps.push(next_room(steps.last().copied(), ready, wanted, *free)); }
            steps
        }
        use Room::{Fits, Full, Others, Own, Packages};
        // A pronta não apaga nada com o mínimo dela livre.
        assert_eq!(steps(true, DISK_TO_REUSE, &[DISK_TO_REUSE]), [Fits]);
        let little = DISK_TO_REUSE - 1;
        assert_eq!(steps(true, DISK_TO_REUSE, &[little, DISK_TO_REUSE]), [Packages, Fits]);
        assert_eq!(steps(true, DISK_TO_REUSE, &[little, little, DISK_TO_REUSE]), [Packages, Others, Fits]);
        assert_eq!(steps(true, DISK_TO_REUSE, &[little, little, little, DISK_TO_START]), [Packages, Others, Own, Fits]);
        assert_eq!(steps(true, DISK_TO_REUSE, &[little, little, little, DISK_TO_START - 1]), [Packages, Others, Own, Full]);
        // A nova de um projeto grande tenta o tamanho dele, e aceita o mínimo quando não há mais o que apagar.
        let wanted = DISK_TO_START + 1000;
        assert_eq!(steps(false, wanted, &[wanted]), [Fits]);
        assert_eq!(steps(false, wanted, &[wanted - 1, wanted - 1, DISK_TO_START]), [Packages, Others, Fits]);
        assert_eq!(steps(false, wanted, &[0, 0, DISK_TO_START - 1]), [Packages, Others, Full]);
    }

    #[test]
    fn room_is_made_one_free_copy_at_a_time_from_the_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        for (name, at) in [("recent", 300), ("busy", 50), ("old", 100), ("middle", 200)] { ready(base, name, "/h", at); }
        fs::create_dir_all(base.join(".broken.new")).unwrap();
        let busy = take_named(base, "busy").unwrap().unwrap();
        let exists = |name: &str| base.join(name).exists();
        assert!(evict_in(base, || !exists("middle")));
        assert!(!exists(".broken.new") && !exists("old") && exists("recent") && busy.folder.exists());
        assert!(!evict_in(base, || false));
        assert!(!exists("recent") && busy.folder.exists());
    }

    #[test]
    fn cleaning_spares_the_copy_in_use_and_the_one_being_created() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let (used, keep) = (1_700_000_000, KEEP.as_secs());
        for (name, at) in [("old", used), ("busy", used), ("recent", used + keep)] { ready(base, name, "/h", at); }
        for name in [".busy.new", ".dead.new"] { fs::create_dir_all(base.join(name)).unwrap(); }
        for (name, at) in [("gone", used), ("busy", used), ("left", used + keep)] {
            fs::write(note(base, name, "size"), "7").unwrap();
            File::options().write(true).open(note(base, name, "size")).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(at)).unwrap();
        }
        let busy = take_named(base, "busy").unwrap().unwrap();
        sweep_in(base, SystemTime::UNIX_EPOCH + Duration::from_secs(used + keep + 1));
        let exists = |name: &str| base.join(name).exists();
        assert!(!exists("old") && !exists(".dead.new"));
        assert!(exists("recent") && exists(".busy.new") && busy.folder.exists());
        assert_eq!(["gone", "busy", "left"].map(|name| largest(base, name)), [0, 7, 7]);
    }

    #[test]
    fn the_size_is_noted_next_to_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        ready(base, "app.2", "/h", 100);
        fs::write(base.join("app.2/x"), "12345").unwrap();
        note_size(&base.join("app.2")).unwrap();
        note_size(&base.join("gone")).unwrap();
        assert_eq!((largest(base, "app"), largest(base, "gone")), (5, 0));
    }
}
