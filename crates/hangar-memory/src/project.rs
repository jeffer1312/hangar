//! A autorização e a trava de acesso abrangem da resolução ao uso da chave.
//! O servidor chama estas funções dentro de [`crate::settings::with_enabled`].

mod origin;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use hangar_core::fs::{atomic_write, read_replaced};
use hangar_core::path_markers::HEAVY_DIRS;
use serde::{Deserialize, Serialize};

use crate::store::{Store, private_directory, reject_symlink, slugify};
use crate::{Error, fingerprint};

type Bindings = BTreeMap<String, String>;

const PROJECTS_REGISTRY: &str = ".hangar-projects.json";
/// Até onde a varredura das pastas escolhidas desce, e quantos repositórios ela consulta no Git.
const SCAN_DEPTH: usize = 3;
const SCAN_REPOS: usize = 512;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct ProjectRecord {
    dir: String,
    label: String,
    /// Pasta de trabalho do projeto nesta máquina; registro antigo não tem.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ProjectInfo {
    pub id: String,
    pub label: String,
    pub dir: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Identifica a pasta ou o projeto Git com uma chave opaca e estável.
///
/// # Errors
///
/// Recusa diretório inválido, Git ilegível, vínculo corrompido ou incompatível.
pub fn resolve(memory_root: &Path, cwd: &Path) -> Result<String, Error> {
    locate(memory_root, cwd).map(|(id, _)| id)
}

/// O id e a raiz do projeto, com uma só consulta da raiz ao Git.
fn locate(memory_root: &Path, cwd: &Path) -> Result<(String, PathBuf), Error> {
    let cwd = directory(cwd)?;
    let local = local_key(&cwd)?;
    let bindings = read_bindings(memory_root)?;
    match (git_root(&cwd)?, bindings.get(&local)) {
        (None, Some(target)) => Ok((target.clone(), cwd)),
        (None, None) => Ok((local, cwd)),
        (Some(_), Some(_)) => Err(Error::Conflict),
        (Some(root), None) => Ok((git_key(&root, &bindings)?, root)),
    }
}

/// Vincula uma pasta sem Git à chave atual do alvo. Mudar a origem do alvo
/// depois não dá acesso ao novo projeto.
///
/// # Errors
///
/// Recusa pasta inválida, acervo próprio, troca de destino e vínculos em cadeia.
/// Falha de leitura ou gravação preserva a separação dos projetos.
pub fn bind(memory_root: &Path, cwd: &Path, target: &Path) -> Result<(), Error> {
    let cwd = directory(cwd)?;
    if git_root(&cwd)?.is_some() {
        return Err(Error::Invalid);
    }
    let source = local_key(&cwd)?;
    let target = directory(target)?;
    let mut bindings = read_bindings(memory_root)?;
    if bindings.contains_key(&local_key(&target)?) {
        return Err(Error::Conflict);
    }
    let destination = match git_root(&target)? {
        Some(root) => git_key(&root, &bindings)?,
        None => local_key(&target)?,
    };
    if source == destination
        || bindings.values().any(|key| key == &source)
        || bindings.get(&source).is_some_and(|old| old != &destination)
        || has_archive(memory_root, &source)?
    {
        return Err(Error::Conflict);
    }
    bindings.insert(source, destination);
    write_bindings(memory_root, &bindings)
}

/// Identifica o vínculo explícito mesmo depois que a pasta ganha um repositório Git.
///
/// # Errors
/// Recusa a ausência do vínculo ou uma configuração ilegível.
pub fn bound_target(memory_root: &Path, cwd: &Path) -> Result<String, Error> {
    let source = local_key(&directory(cwd)?)?;
    read_bindings(memory_root)?
        .remove(&source)
        .ok_or(Error::ScopeChanged)
}

/// Remove apenas o vínculo da pasta, sem mover ou excluir o acervo do alvo.
///
/// # Errors
///
/// Recusa pasta inválida, vínculo corrompido ou falha de leitura ou gravação.
pub fn unbind(memory_root: &Path, cwd: &Path) -> Result<(), Error> {
    let source = local_key(&directory(cwd)?)?;
    let mut bindings = read_bindings(memory_root)?;
    if bindings.remove(&source).is_some() {
        write_bindings(memory_root, &bindings)?;
    }
    Ok(())
}

fn directory(path: &Path) -> Result<PathBuf, Error> {
    if !path.is_absolute() || !path.is_dir() {
        return Err(Error::UnknownProject);
    }
    path.canonicalize().map_err(|_| Error::UnknownProject)
}

fn local_key(path: &Path) -> Result<String, Error> {
    let name = path.to_str().ok_or(Error::UnknownProject)?;
    Ok(fingerprint(format!("local:{name}").as_bytes()))
}

// A configuração de outra conta ou do Git que abriu o servidor não define o projeto.
fn git(cwd: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        );
    for key in [
        "GIT_CONFIG",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
    ] {
        command.env_remove(key);
    }
    command
}

fn git_root(cwd: &Path) -> Result<Option<PathBuf>, Error> {
    for ancestor in cwd.ancestors() {
        let marker = ancestor.join(".git");
        match fs::symlink_metadata(marker) {
            Ok(metadata) if metadata.is_dir() || metadata.is_file() => {}
            Ok(_) => return Err(Error::UnknownProject),
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        let output = git(ancestor)
            .args([
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--git-common-dir",
            ])
            .output()?;
        let text = std::str::from_utf8(&output.stdout).map_err(|_| Error::UnknownProject)?;
        let mut lines = text.lines();
        let top = Path::new(lines.next().ok_or(Error::UnknownProject)?);
        let common = Path::new(lines.next().ok_or(Error::UnknownProject)?);
        // Um marcador inválido não pode fazer o Git subir silenciosamente ao repositório externo.
        if !output.status.success() || lines.next().is_some() || directory(top)? != ancestor {
            return Err(Error::UnknownProject);
        }
        // O diretório comum une worktrees. Submódulos preservam a própria raiz.
        return if common.file_name().is_some_and(|name| name == ".git") {
            directory(common.parent().ok_or(Error::UnknownProject)?).map(Some)
        } else {
            Ok(Some(ancestor.to_owned()))
        };
    }
    Ok(None)
}

fn git_key(root: &Path, bindings: &Bindings) -> Result<String, Error> {
    let local = local_key(root)?;
    if bindings.contains_key(&local) {
        return Err(Error::Conflict);
    }
    match origin::key(root)? {
        Some(key) => Ok(key),
        None => Ok(local),
    }
}

fn read_bindings(memory_root: &Path) -> Result<Bindings, Error> {
    let path = memory_root.join("bindings.json");
    match fs::symlink_metadata(&path) {
        Ok(metadata) if !metadata.is_file() => return Err(Error::Invalid),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Bindings::new()),
        Err(error) => return Err(error.into()),
        Ok(_) => {}
    }
    let bindings: Bindings =
        serde_json::from_slice(&read_replaced(&path)?).map_err(|_| Error::Invalid)?;
    let valid = |s: &str| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    };
    if bindings
        .iter()
        .any(|(source, target)| !valid(source) || !valid(target) || bindings.contains_key(target))
    {
        return Err(Error::Invalid);
    }
    Ok(bindings)
}

fn write_bindings(memory_root: &Path, bindings: &Bindings) -> Result<(), Error> {
    let data = serde_json::to_vec(bindings).map_err(|_| Error::Invalid)?;
    Ok(atomic_write(&memory_root.join("bindings.json"), &data)?)
}

/// Deriva um rótulo legível do projeto (nome da raiz comum do repo Git ou da pasta).
pub fn label_from_cwd(cwd: &Path) -> String {
    label_of(&project_root(cwd))
}

fn project_root(cwd: &Path) -> PathBuf {
    directory(cwd)
        .ok()
        .and_then(|canon| git_root(&canon).ok().flatten().or(Some(canon)))
        .unwrap_or_else(|| cwd.to_path_buf())
}

fn label_of(base: &Path) -> String {
    base.file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("projeto")
        .to_owned()
}

/// Rótulo e pasta do projeto que o cwd indica; a pasta só quando existe e é texto válido.
fn hint_from_cwd(cwd: &Path) -> (String, Option<String>) {
    let base = project_root(cwd);
    (label_of(&base), recorded_path(&base))
}

/// A raiz como o registro a grava, sem o prefixo \\?\ que o canonicalize põe no Windows.
fn recorded_path(base: &Path) -> Option<String> {
    (base.is_dir() && base.to_str().is_some()).then(|| hangar_core::account_env::display_account_path(base))
}

/// Abre o `Store` de um projeto resolvendo sua pasta legível em `<private_root>/<projeto>/`.
///
/// # Errors
/// Retorna erro se a raiz de memória for inválida ou inacessível.
pub fn open_store(
    memory_root: &Path,
    project_id: &str,
    hint_cwd: Option<&Path>,
) -> Result<Store, Error> {
    refuse_forgotten(memory_root, project_id)?;
    let private = crate::settings::private_root(memory_root)?;
    let (hint_label, hint_path) = hint_cwd.map(hint_from_cwd).unzip();
    let (dir, label) = resolve_project_location(
        &private,
        project_id,
        hint_label.as_deref(),
        hint_path.flatten().as_deref(),
    )?;
    Ok(Store::with_project(&dir, project_id.to_owned(), label))
}

/// Abre o `Store` de um projeto informando diretamente um rótulo legível (ex.: importação de
/// projeto cujo diretório original não existe mais em disco).
///
/// # Errors
/// Retorna erro se a raiz de memória for inválida ou inacessível.
pub fn open_store_with_label(
    memory_root: &Path,
    project_id: &str,
    hint_label: Option<&str>,
) -> Result<Store, Error> {
    refuse_forgotten(memory_root, project_id)?;
    let private = crate::settings::private_root(memory_root)?;
    let (dir, label) = resolve_project_location(&private, project_id, hint_label, None)?;
    Ok(Store::with_project(&dir, project_id.to_owned(), label))
}

// Toda pasta de projeto nasce ao abrir: barrar aqui vale para a sincronização, as sessões e a importação.
fn refuse_forgotten(memory_root: &Path, project_id: &str) -> Result<(), Error> {
    if crate::forget::forgotten(memory_root, project_id)? {
        return Err(Error::Disabled);
    }
    Ok(())
}

/// Resolve o caminho no disco da pasta de um projeto (legível quando conhecido, com fallback
/// para `<private_root>/<project_id>` para pastas legadas ou sem rótulo).
///
/// # Errors
/// Retorna erro se a raiz de memória for inválida ou inacessível.
pub fn project_dir(
    memory_root: &Path,
    project_id: &str,
    hint_cwd: Option<&Path>,
) -> Result<PathBuf, Error> {
    let private = crate::settings::private_root(memory_root)?;
    let (hint_label, hint_path) = hint_cwd.map(hint_from_cwd).unzip();
    let (dir, _) = resolve_project_location(
        &private,
        project_id,
        hint_label.as_deref(),
        hint_path.flatten().as_deref(),
    )?;
    Ok(dir)
}

/// Retorna o nome legível registrado para um `project_id`, ou `Projeto <8-hex>` como fallback.
pub fn label(memory_root: &Path, project_id: &str) -> String {
    if let Ok(private) = crate::settings::private_root(memory_root) {
        if let Ok(registry) = read_registry(&private)
            && let Some(rec) = registry.get(project_id)
            && !rec.label.trim().is_empty()
        {
            return rec.label.clone();
        }
        if let Ok(projects) = list_projects(memory_root)
            && let Some(info) = projects.into_iter().find(|p| p.id == project_id)
        {
            return info.label;
        }
    }
    let short: String = project_id.chars().take(8).collect();
    format!("Projeto {short}")
}

/// Lista todos os projetos presentes em `<private_root>` com seu `id` estável, rótulo legível e caminho.
///
/// # Errors
/// Retorna erro em falha de leitura da raiz privada.
pub fn list_projects(memory_root: &Path) -> Result<Vec<ProjectInfo>, Error> {
    let private = crate::settings::private_root(memory_root)?;
    let registry = read_registry(&private)?;
    let mut by_dir: BTreeMap<&str, (&str, &str)> = BTreeMap::new();
    for (id, rec) in &registry {
        by_dir.insert(rec.dir.as_str(), (id.as_str(), rec.label.as_str()));
    }
    let path_of = |id: &str| registry.get(id).and_then(|rec| rec.path.clone());
    let entries = match fs::read_dir(&private) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() || !ft.is_dir() {
            continue;
        }
        let Some(dir_name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if dir_name.starts_with('.') {
            continue;
        }
        let dir = entry.path();
        let (id, label) = if let Some((id, label)) = by_dir.get(dir_name.as_str()) {
            ((*id).to_owned(), (*label).to_owned())
        } else if let Some((id, label)) = read_dir_project_meta(&dir).ok().flatten() {
            let clean = label
                .filter(|l| !is_hex64(l))
                .unwrap_or_else(|| {
                    if is_hex64(&dir_name) {
                        let short: String = id.chars().take(8).collect();
                        format!("Projeto {short}")
                    } else {
                        dir_name.clone()
                    }
                });
            (id, clean)
        } else if is_hex64(&dir_name) {
            let short = &dir_name[..8];
            (dir_name.clone(), format!("Projeto {short}"))
        } else {
            continue;
        };
        if seen.insert(id.clone()) {
            let path = path_of(&id);
            out.push(ProjectInfo { id, label, dir, path });
        }
    }
    out.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

pub(crate) fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

// `None` só quando a pasta comprovadamente não se identifica; falha de leitura não vira ausência.
fn read_dir_project_meta(dir: &Path) -> Result<Option<(String, Option<String>)>, Error> {
    #[derive(Deserialize)]
    struct Meta {
        id: String,
        #[serde(default)]
        label: Option<String>,
    }
    let path = dir.join(crate::store::RUNTIME_DIR).join("project.json");
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_symlink() => return Ok(None),
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let Ok(meta) = serde_json::from_slice::<Meta>(&bytes) else {
        return Ok(None);
    };
    if meta.id.is_empty() {
        Ok(None)
    } else {
        Ok(Some((meta.id, meta.label.filter(|s| !s.is_empty()))))
    }
}

fn read_registry(private: &Path) -> Result<BTreeMap<String, ProjectRecord>, Error> {
    let path = private.join(PROJECTS_REGISTRY);
    reject_symlink(&path)?;
    match fs::read(&path) {
        Ok(bytes) => {
            let (registry, whole) = parse_registry(&bytes);
            if !whole && hangar_core::warn_limit::allow(None, "memory_projects_unreadable") {
                tracing::warn!(code = "memory_projects_unreadable", entries = registry.len(), "registro de projetos ilegível; só as entradas boas valem até a próxima gravação");
            }
            Ok(registry)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(err) => Err(err.into()),
    }
}

/// As entradas que ainda se entendem e se o arquivo inteiro se entende. A que falta volta pelo
/// `project.json` da pasta: o registro ruim não para os projetos que não dependem dele.
fn parse_registry(bytes: &[u8]) -> (BTreeMap<String, ProjectRecord>, bool) {
    if let Ok(registry) = serde_json::from_slice(bytes) {
        return (registry, true);
    }
    let entries: BTreeMap<String, serde_json::Value> = serde_json::from_slice(bytes).unwrap_or_default();
    let readable = entries
        .into_iter()
        .filter_map(|(id, value)| Some((id, serde_json::from_value(value).ok()?)))
        .collect();
    (readable, false)
}

/// Copia para o lado o registro que não se entende por inteiro, antes de outro ser gravado no lugar
/// dele. O original não sai do caminho: uma queda no meio deixaria a memória sem registro nenhum.
fn copy_registry_aside(path: &Path) -> Result<(), Error> {
    let bytes = match fs::read(path) {
        Ok(bytes) if parse_registry(&bytes).1 => return Ok(()),
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    // O nome vem do conteúdo: repetir a gravação que falhou não junta cópias iguais.
    let copy = path.with_file_name(format!("{PROJECTS_REGISTRY}.unreadable-{}", &fingerprint(&bytes)[..8]));
    atomic_write(&copy, &bytes)?;
    tracing::warn!(code = "memory_projects_set_aside", "registro de projetos ilegível guardado ao lado antes de gravar outro");
    Ok(())
}

fn write_registry(
    private: &Path,
    registry: &BTreeMap<String, ProjectRecord>,
) -> Result<(), Error> {
    private_directory(private)?;
    let path = private.join(PROJECTS_REGISTRY);
    reject_symlink(&path)?;
    let data = serde_json::to_vec_pretty(registry).map_err(|_| Error::Unavailable)?;
    copy_registry_aside(&path)?;
    atomic_write(&path, &data)?;
    Ok(())
}

/// Projetos do registro ainda sem pasta (as camadas nunca têm uma) e as pastas que ele já conhece.
#[derive(Debug, Default)]
pub struct Unlocated {
    pub ids: BTreeSet<String>,
    known: HashMap<PathBuf, String>,
}

/// O que a varredura das pastas precisa saber do registro, lido sob a trava da memória.
///
/// # Errors
/// Retorna erro se a raiz de memória for inválida ou inacessível.
pub fn unlocated(memory_root: &Path) -> Result<Unlocated, Error> {
    let private = crate::settings::private_root(memory_root)?;
    let mut out = Unlocated::default();
    for (id, rec) in read_registry(&private)? {
        if let Some(path) = rec.path {
            out.known.insert(path.into(), id);
        } else if crate::layer::Layer::from_id(&id).is_none() {
            out.ids.insert(id);
        }
    }
    Ok(out)
}

/// A pasta de cada projeto procurado e o que a varredura não conseguiu ler.
#[derive(Debug, Default)]
pub struct FolderScan {
    pub paths: BTreeMap<String, String>,
    /// A pasta ou o repositório pulado e a causa.
    pub failed: Vec<(PathBuf, String)>,
    pub truncated: bool,
}

/// Procura em `folders` as pastas dos projetos `wanted`, com o mesmo id e a mesma pasta que uma
/// sessão aberta neles gravaria. Só lê: roda fora da trava da memória, porque chama o Git por repositório.
pub fn scan_folders(memory_root: &Path, folders: &[String], wanted: &Unlocated) -> FolderScan {
    let mut scan = FolderScan::default();
    let bindings = match read_bindings(memory_root) {
        Ok(bindings) => bindings,
        Err(error) => {
            scan.failed.push((memory_root.join("bindings.json"), error.to_string()));
            return scan;
        }
    };
    // Pasta vinculada só serve ao alvo que a varredura não achar.
    let mut bound = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut repos = 0;
    let mut queue: VecDeque<(PathBuf, usize)> = folders.iter().map(|folder| (folder.into(), 0)).collect();
    while let Some((dir, depth)) = queue.pop_front() {
        if scan.paths.len() == wanted.ids.len() {
            break;
        }
        if !seen.insert(dir.clone()) {
            continue;
        }
        let real = match dir.canonicalize() {
            Ok(real) => real,
            Err(error) => {
                scan.failed.push((dir, error.to_string()));
                continue;
            }
        };
        // Caminho que não é texto fica com chave vazia: nenhum projeto tem esse id.
        let local = local_key(&real).unwrap_or_default();
        if fs::symlink_metadata(dir.join(".git")).is_err() {
            if let Some(path) = recorded_path(&real) {
                if wanted.ids.contains(&local) {
                    scan.paths.insert(local, path);
                } else if let Some(target) = bindings.get(&local).filter(|target| wanted.ids.contains(*target)) {
                    bound.entry(target.clone()).or_insert(path);
                }
            }
        // Gravada pela chave da pasta, ela pode ter ganhado um `origin` depois, que muda o id.
        } else if wanted.known.get(&dir).is_none_or(|id| *id == local) {
            if repos == SCAN_REPOS {
                scan.truncated = true;
                break;
            }
            repos += 1;
            match locate(memory_root, &dir) {
                Ok((id, _)) if !wanted.ids.contains(&id) => {}
                Ok((id, root)) => match recorded_path(&root) {
                    Some(path) => {
                        scan.paths.entry(id).or_insert(path);
                    }
                    None => scan.failed.push((dir.clone(), Error::UnknownProject.to_string())),
                },
                Err(error) => scan.failed.push((dir.clone(), error.to_string())),
            }
        }
        if depth == SCAN_DEPTH {
            continue;
        }
        queue.extend(subfolders(&dir, &mut scan.failed).into_iter().map(|child| (child, depth + 1)));
    }
    for (id, path) in bound {
        scan.paths.entry(id).or_insert(path);
    }
    scan
}

/// O que não abre vai para `failed`; as outras subpastas seguem.
fn subfolders(dir: &Path, failed: &mut Vec<(PathBuf, String)>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            failed.push((dir.to_path_buf(), error.to_string()));
            return out;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                // A listagem parou aqui: insistir nela pode devolver o mesmo erro sem fim.
                failed.push((dir.to_path_buf(), error.to_string()));
                break;
            }
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name == "target" || HEAVY_DIRS.contains(&&*name) {
            continue;
        }
        // O tipo da entrada não segue atalho: pasta apontada por um fica de fora.
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => out.push(entry.path()),
            Ok(_) => {}
            Err(error) => failed.push((entry.path(), error.to_string())),
        }
    }
    out.sort();
    out
}

/// Grava as pastas achadas só nos registros que existem e continuam sem uma.
///
/// # Errors
/// Retorna erro se o registro não puder ser lido ou gravado.
pub fn fill_paths(memory_root: &Path, paths: &BTreeMap<String, String>) -> Result<(), Error> {
    let private = crate::settings::private_root(memory_root)?;
    let mut registry = read_registry(&private)?;
    let mut changed = false;
    for (id, rec) in &mut registry {
        if rec.path.is_none()
            && let Some(path) = paths.get(id)
        {
            rec.path = Some(path.clone());
            changed = true;
        }
    }
    if changed {
        write_registry(&private, &registry)?;
    }
    Ok(())
}

/// Registra uma camada na pasta reservada dela, sem criar a pasta; o índice global passa a
/// listá-la quando ela existir.
pub(crate) fn register_fixed(private: &Path, id: &str, dir: &str, label: &str) -> Result<(), Error> {
    let mut registry = read_registry(private)?;
    let record = ProjectRecord { dir: dir.to_owned(), label: label.to_owned(), path: None };
    if registry.get(id) != Some(&record) {
        registry.insert(id.to_owned(), record);
        write_registry(private, &registry)?;
        let _ = write_root_index(private, &registry);
    } else if private.join(dir).is_dir() && !root_index_lists(private, dir) {
        let _ = write_root_index(private, &registry);
    }
    Ok(())
}

fn write_root_index(
    private: &Path,
    registry: &BTreeMap<String, ProjectRecord>,
) -> Result<(), Error> {
    // Mantém `index.md` global da raiz de memórias conforme OKF v0.2 (§2 e §8).
    let mut rows: Vec<(&String, &ProjectRecord)> = registry
        .iter()
        .filter(|(_, rec)| private.join(&rec.dir).is_dir())
        .collect();
    rows.sort_by(|a, b| {
        a.1.label
            .to_lowercase()
            .cmp(&b.1.label.to_lowercase())
            .then_with(|| a.1.dir.cmp(&b.1.dir))
    });
    let mut md = format!(
        "---\nokf_version: \"{}\"\n---\n# Memórias\n",
        crate::store::okf::OKF_VERSION
    );
    if !rows.is_empty() {
        md.push('\n');
        for (_, rec) in rows {
            md.push_str(&format!("* [{}]({}/index.md)\n", rec.label, rec.dir));
        }
    }
    let idx_path = private.join("index.md");
    reject_symlink(&idx_path)?;
    atomic_write(&idx_path, md.as_bytes())?;
    Ok(())
}

fn root_index_lists(private: &Path, dir: &str) -> bool {
    let path = private.join("index.md");
    reject_symlink(&path).is_ok()
        && fs::read_to_string(&path).is_ok_and(|md| md.contains(&format!("]({dir}/index.md)")))
}

/// Pastas de `private` cujo `project.json` aponta para o projeto, com o rótulo gravado nelas, e o
/// primeiro erro de leitura: uma pasta ilegível não esconde as que foram identificadas.
type Found = (Vec<(String, Option<String>)>, Option<Error>);

fn dirs_of(
    private: &Path,
    registry: &BTreeMap<String, ProjectRecord>,
    project_id: &str,
) -> Result<Found, Error> {
    // A ilegível que o registro já dá a outro projeto ou camada não pode ser deste.
    let owned = |name: &str| registry.iter().any(|(id, rec)| id != project_id && rec.dir == name);
    let entries = match fs::read_dir(private) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok((Vec::new(), None)),
        Err(err) => return Err(err.into()),
    };
    let mut found = Vec::new();
    let mut unreadable = None;
    for entry in entries {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() || !ft.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        // A pasta com o nome do id é a legada: `remove` a confere à parte e a abertura não a procura aqui.
        if name.starts_with('.') || name == project_id {
            continue;
        }
        match read_dir_project_meta(&entry.path()) {
            Ok(Some((id, label))) if id == project_id => found.push((name, label)),
            Ok(_) => {}
            Err(_) if owned(&name) => {}
            Err(err) => {
                unreadable.get_or_insert(err);
            }
        }
    }
    Ok((found, unreadable))
}

// Recupera a pasta legível que perdeu a entrada no registro; mais de uma candidata não é adivinhada.
fn bundle_by_meta(
    private: &Path,
    registry: &BTreeMap<String, ProjectRecord>,
    project_id: &str,
) -> Result<Option<(String, Option<String>)>, Error> {
    let (found, unreadable) = dirs_of(private, registry, project_id)?;
    if let Some(err) = unreadable {
        return Err(err);
    }
    let mut found = found.into_iter();
    Ok(match (found.next(), found.next()) {
        (Some((name, label)), None) => Some((name, label.filter(|l| !is_hex64(l)))),
        _ => None,
    })
}

fn resolve_project_location(
    private: &Path,
    project_id: &str,
    hint_label: Option<&str>,
    hint_path: Option<&str>,
) -> Result<(PathBuf, Option<String>), Error> {
    let mut registry = read_registry(private)?;
    if let Some(existing) = registry.get(project_id).cloned() {
        // Só troca a pasta gravada quando ela sumiu, para worktrees do mesmo projeto não se alternarem.
        if let Some(path) = hint_path
            && existing
                .path
                .as_deref()
                .is_none_or(|old| old != path && !Path::new(old).is_dir())
        {
            let mut record = existing.clone();
            record.path = Some(path.to_owned());
            registry.insert(project_id.to_owned(), record);
            // A pasta só aparece na tela; sem gravá-la, a próxima abertura tenta de novo.
            let _ = write_registry(private, &registry);
        }
        let dir = private.join(&existing.dir);
        // Se havia uma pasta legada 64-hex e a nova ainda não existe, migra uma única vez.
        let legacy = private.join(project_id);
        if existing.dir != project_id
            && !dir.try_exists()?
            && legacy.is_dir()
            && reject_symlink(&legacy).is_ok()
            && fs::rename(&legacy, &dir).is_err()
        {
            // Abrir o destino criaria um acervo vazio que impediria a migração depois.
            return Ok((legacy, Some(existing.label)));
        }
        // O registro nasce antes da pasta; o índice global a inclui quando ela passa a existir.
        if dir.is_dir() && !root_index_lists(private, &existing.dir) {
            let _ = write_root_index(private, &registry);
        }
        return Ok((dir, Some(existing.label)));
    }

    if let Some((dir_name, meta_label)) = bundle_by_meta(private, &registry, project_id)? {
        let label = meta_label
            .or_else(|| hint_label.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned))
            .unwrap_or_else(|| dir_name.clone());
        registry.insert(
            project_id.to_owned(),
            ProjectRecord {
                dir: dir_name.clone(),
                label: label.clone(),
                path: hint_path.map(str::to_owned),
            },
        );
        if write_registry(private, &registry).is_ok() {
            let _ = write_root_index(private, &registry);
        }
        return Ok((private.join(dir_name), Some(label)));
    }

    let legacy = private.join(project_id);
    let Some(raw_label) = hint_label.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok((legacy, None));
    };

    let base_slug = slugify(raw_label);
    let short: String = project_id.chars().take(4).collect();
    let dir_name = allocate_project_dir_name(private, &registry, &base_slug, &short, project_id);
    let target = private.join(&dir_name);

    // Se já existia pasta legada `<private>/<64-hex>/`, renomeia para o nome legível.
    let mut renamed = false;
    if dir_name != project_id
        && legacy.is_dir()
        && !target.try_exists()?
        && reject_symlink(&legacy).is_ok()
    {
        if fs::rename(&legacy, &target).is_err() {
            // Se rename falhou (ex.: trava externa), registra o caminho legado sem perder dados.
            registry.insert(
                project_id.to_owned(),
                ProjectRecord {
                    dir: project_id.to_owned(),
                    label: raw_label.to_owned(),
                    path: hint_path.map(str::to_owned),
                },
            );
            if write_registry(private, &registry).is_ok() {
                let _ = write_root_index(private, &registry);
            }
            return Ok((legacy, Some(raw_label.to_owned())));
        }
        renamed = true;
    }

    registry.insert(
        project_id.to_owned(),
        ProjectRecord {
            dir: dir_name,
            label: raw_label.to_owned(),
            path: hint_path.map(str::to_owned),
        },
    );
    // Sem o vínculo gravado, a próxima abertura alocaria outra pasta para o mesmo projeto.
    if let Err(err) = write_registry(private, &registry) {
        if renamed {
            let _ = fs::rename(&target, &legacy);
        }
        return Err(err);
    }
    let _ = write_root_index(private, &registry);
    Ok((target, Some(raw_label.to_owned())))
}

/// Ids gravados no registro, com ou sem pasta.
pub(crate) fn registered(private: &Path) -> Result<Vec<String>, Error> {
    Ok(read_registry(private)?.into_keys().collect())
}

/// Apaga as pastas do projeto dentro de `private` (a do registro, a legada `<id>` e as que se identificam pelo
/// `project.json`), tira a entrada do registro e regrava o índice da raiz. Link simbólico é recusado sem apagar o alvo.
pub(crate) fn remove(private: &Path, project_id: &str) -> Result<(), Error> {
    let mut registry = read_registry(private)?;
    let mut candidates = vec![project_id.to_owned()];
    if let Some(record) = registry.get(project_id) {
        if !crate::portable::valid_folder_name(&record.dir) {
            return Err(Error::Invalid);
        }
        // Pasta que o registro também dá a outro projeto é dele, mesmo sem `project.json`.
        if !registry.iter().any(|(id, other)| id != project_id && other.dir == record.dir) {
            candidates.push(record.dir.clone());
        }
    }
    // Registro torto ou cópia restaurada pode pôr a pasta de outro projeto no caminho: essa fica.
    // Link simbólico segue para o laço, que o recusa sem apagar o alvo.
    let mut dirs = Vec::new();
    let mut unreadable = None;
    for name in candidates {
        let dir = private.join(&name);
        if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir() && !meta.is_symlink()) {
            dirs.push(name);
            continue;
        }
        match read_dir_project_meta(&dir) {
            Ok(meta) if meta.as_ref().is_none_or(|(id, _)| id == project_id) => dirs.push(name),
            Ok(_) => {}
            Err(err) => {
                unreadable.get_or_insert(err);
            }
        }
    }
    let (found, scan_error) = dirs_of(private, &registry, project_id)?;
    let unreadable = unreadable.or(scan_error);
    dirs.extend(found.into_iter().map(|(name, _)| name));
    dirs.sort();
    dirs.dedup();
    for name in &dirs {
        let dir = private.join(name);
        match fs::symlink_metadata(&dir) {
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
            Ok(meta) if meta.is_dir() && !meta.is_symlink() => fs::remove_dir_all(&dir)?,
            Ok(_) => return Err(Error::Invalid),
        }
    }
    // A pasta ilegível pode ser deste projeto: a entrada fica no registro e a próxima volta tenta de novo.
    if let Some(err) = unreadable {
        return Err(err);
    }
    // Só regrava o índice quando o registro muda: um registro ilegível é lido sem as entradas ruins e tiraria do índice os projetos delas.
    // O índice vai antes: se ele falha, a entrada que fica no registro faz a próxima volta tentar de novo.
    if registry.remove(project_id).is_some() {
        write_root_index(private, &registry)?;
        write_registry(private, &registry)?;
    }
    Ok(())
}

fn allocate_project_dir_name(
    private: &Path,
    registry: &BTreeMap<String, ProjectRecord>,
    base_slug: &str,
    short: &str,
    project_id: &str,
) -> String {
    let taken = |name: &str| {
        registry
            .iter()
            .any(|(id, rec)| id != project_id && rec.dir == name)
            || private.join(name).exists()
    };
    if !taken(base_slug) {
        return base_slug.to_owned();
    }
    let with_short = format!("{base_slug}-{short}");
    if !taken(&with_short) {
        return with_short;
    }
    for n in 2..=99 {
        let cand = format!("{base_slug}-{short}-{n}");
        if !taken(&cand) {
            return cand;
        }
    }
    project_id.to_owned()
}

fn has_archive(memory_root: &Path, key: &str) -> Result<bool, Error> {
    let path = project_dir(memory_root, key, None)?;
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    // Só consultar uma pasta vazia já pode criar `.hangar/` (trava e índice descartável).
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str();
        if name == Some(crate::store::RUNTIME_DIR) {
            continue;
        }
        if !entry.file_type()?.is_file()
            || !matches!(
                name,
                Some(
                    "store.lock"
                        | "index.sqlite3"
                        | "index.sqlite3-journal"
                        | "index.sqlite3-wal"
                        | "index.sqlite3-shm"
                )
            )
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
