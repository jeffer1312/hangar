//! Conta Codex adicional por atalho: configuração, skills, hooks e plugins são os da padrão. Login, conversas, bancos e
//! plugins remotos continuam da conta. Nada fora das listas daqui é tocado.
use crate::{Error, Native, Paths, issue, object, preparation_status, status, storage};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

/// Na conta, enquanto ela é por atalho; nasce antes da primeira troca, para uma queda no meio ser retomada.
const MARKER: &str = ".hangar-linked-v1";
/// O que a conta tinha antes, uma pasta por conversão. Na própria conta: trocar de disco impediria mover.
const REPLACED: &str = ".hangar-before-links";
const SHARED: &[&str] = &[
    "config.toml", "hooks.json", "hooks", ".hangar-hooks", "agents", "AGENTS.md", "AGENTS.override.md",
    ".tmp/marketplaces", ".tmp/bundled-marketplaces",
];
/// Pastas em que cada item vira atalho: o Codex regrava `skills/.system` e apaga os plugins remotos que a conta não tem.
const SHARED_CHILDREN: &[&str] = &["skills", "plugins/cache"];
const OWN_SKILLS: &str = ".system";
const REMOTE_CATALOGS: &[&str] = &[
    "openai-curated-remote", "created-by-me-remote", "workspace-directory", "workspace-shared-with-me",
    "workspace-shared-with-me-private", "workspace-shared-with-me-unlisted",
];

/// A conta usa a padrão por atalho.
pub fn active(account: &Path) -> bool {
    account.join(MARKER).is_file()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Segue a cópia.
    Copy,
    /// Monta ou confere os atalhos; não tira nada debaixo de quem usa a conta.
    Link,
    /// Troca a cópia pelos atalhos: só com a conta sem processo.
    Convert,
    /// A padrão passou a ter uma chave que é só dela: volta à cópia, também só com a conta sem processo.
    Undo(&'static str),
}

/// O que fazer com a conta agora. Fonte ilegível fica com a cópia, que já a relata sem mudar nada.
pub fn next(paths: Paths<'_>, native: &impl Native) -> Step {
    let linked = active(paths.destination);
    let Ok(source) = account_bound(paths.source, native) else {
        return if linked { Step::Link } else { Step::Copy };
    };
    if linked {
        return source.map_or(Step::Link, Step::Undo);
    }
    // A chave própria da adicional se perderia com o atalho.
    if source.is_some() || !matches!(account_bound(paths.destination, native), Ok(None)) {
        return Step::Copy;
    }
    // Conta nova: ainda não há cópia para tirar do lugar.
    match storage::read_state(paths) {
        Ok(state) if object(&state["resources"]).is_empty() && object(&state["plugins"]).is_empty() => Step::Link,
        _ => Step::Convert,
    }
}

/// A primeira chave de identidade ou de provedor do `config.toml`, dos perfis dele e dos `*.config.toml`.
fn account_bound(home: &Path, native: &impl Native) -> Result<Option<&'static str>, Error> {
    let mut files = vec!["config.toml".to_owned()];
    files.extend(profiles(home)?);
    for name in files {
        let Some(raw) = storage::read(&home.join(&name))? else { continue };
        let config = native.parse_toml(std::str::from_utf8(&raw).map_err(|_| Error::Unicode)?).map_err(|_| Error::Toml)?;
        let tables = object(&config["profiles"]);
        for table in std::iter::once(&config).chain(tables.values()) {
            if table["cli_auth_credentials_store"].as_str().is_some_and(|store| store != "file") {
                return Ok(Some("cli_auth_credentials_store"));
            }
            if table["model_provider"].as_str().is_some_and(|provider| provider != "openai") {
                return Ok(Some("model_provider"));
            }
            for key in ["forced_login_method", "forced_chatgpt_workspace_id", "sqlite_home"] {
                if table.get(key).is_some() { return Ok(Some(key)); }
            }
        }
    }
    Ok(None)
}

fn profiles(home: &Path) -> Result<BTreeSet<String>, Error> {
    Ok(children(home)?.into_iter().filter(|name| name.ends_with(".config.toml")).collect())
}

/// Os nomes de uma pasta; a que não existe é vazia, e a ilegível é erro: vazia, os atalhos sairiam.
fn children(dir: &Path) -> Result<BTreeSet<String>, Error> {
    match fs::read_dir(dir) {
        Ok(entries) => entries.map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned())).collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(error) => Err(error.into()),
    }
}

fn present(path: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Monta os atalhos que faltam e tira os que perderam o alvo. Repetir não muda nada.
pub async fn link(paths: Paths<'_>, native: &mut impl Native) -> Value {
    match try_link(paths, native).await {
        Ok(value) => value,
        Err(error) => failed(paths, &error),
    }
}

fn failed(paths: Paths<'_>, error: &Error) -> Value {
    let value = status("error", vec![issue("codex_account_prepare_failed", json!({"error":error.kind()}))], false, None, None);
    if let Ok(mut state) = storage::read_state(paths) {
        state["public"] = value.clone();
        let _ = storage::write_state(paths, &state);
    }
    value
}

async fn try_link(paths: Paths<'_>, native: &mut impl Native) -> Result<Value, Error> {
    if paths.destination.is_symlink() || !paths.destination.is_dir() {
        return Ok(preparation_status(paths, false));
    }
    if fs::canonicalize(paths.source)? == fs::canonicalize(paths.destination)? { return Err(Error::Conflict); }
    let _guard = storage::lock(&paths.destination.join(".hangar-integracao.lock")).await?;
    let state = storage::read_state(paths)?;
    let private = storage::private(paths, true)?;
    let trusted = trusted_folders(paths, native)?;
    let mut carry = |current: &Value| -> Result<Vec<Value>, String> {
        let mut edits = Vec::new();
        // O mesmo valor de quando a chave falta; escrito, a versão anterior do Hangar também aceita a conta.
        if current.get("cli_auth_credentials_store").is_none() { edits.push(set(&["cli_auth_credentials_store"], "file")); }
        edits.extend(trusted.iter().filter(|folder| current["projects"].get(folder).is_none())
            .map(|folder| set(&["projects", folder, "trust_level"], "trusted")));
        Ok(edits)
    };
    native.edit_config(&paths.source.join("config.toml"), &private.join("backups"), &private, &mut carry).await.map_err(|_| Error::Native)?;
    let source = storage::read(&paths.source.join("config.toml"))?.ok_or(Error::Invalid)?;
    let source = native.parse_toml(std::str::from_utf8(&source).map_err(|_| Error::Unicode)?).map_err(|_| Error::Toml)?;
    // Sem ela, o catálogo adicionado pela conta nasceria só na conta.
    fs::create_dir_all(paths.source.join(".tmp/marketplaces"))?;
    fs::write(paths.destination.join(MARKER), b"")?;

    let mut account = Account { paths, state: &state, replaced: None, moved: 0 };
    adopt_catalogs(paths, &source)?;
    let mut names: BTreeSet<String> = SHARED.iter().map(|name| (*name).to_owned()).collect();
    names.extend(profiles(paths.source)?);
    names.extend(profiles(paths.destination)?);
    for dir in SHARED_CHILDREN {
        let mut items = children(&paths.source.join(dir))?;
        items.extend(children(&paths.destination.join(dir))?);
        names.extend(items.into_iter().filter(|name| !own(dir, name)).map(|name| format!("{dir}/{name}")));
    }
    for name in &names { account.share(name)?; }
    if let Some(replaced) = &account.replaced {
        tracing::info!(code = "codex_account_linked", account = %paths.destination.display(), replaced = %replaced.display(),
            items = account.moved, "a conta Codex passou a usar a padrão por atalho; o que ela tinha foi guardado");
    }

    let count = |dir: &str| children(&paths.source.join(dir)).map(|names| names.iter().filter(|name| !own(dir, name)).count());
    let inherited = json!({"skills":count("skills")?,"hooks":count("hooks")?+count(".hangar-hooks")?+usize::from(paths.source.join("hooks.json").is_file()),
        "agents":count("agents")?,"plugins":object(&source["plugins"]).len(),"mcps":object(&source["mcp_servers"]).len()});
    let public = status("ready", vec![], false, None, Some(inherited));
    storage::write_state(paths, &json!({"public":public}))?;
    let mut result = public;
    result["linked"] = json!(true);
    Ok(result)
}

fn set(path: &[&str], value: &str) -> Value {
    let path: Vec<_> = path.iter().map(|part| Value::from(*part).to_string()).collect();
    json!({"keyPath":path.join("."),"value":value,"mergeStrategy":"replace"})
}

/// As pastas em que a pessoa já confia nesta conta: sem elas na padrão, o Codex perguntaria de novo.
fn trusted_folders(paths: Paths<'_>, native: &impl Native) -> Result<Vec<String>, Error> {
    let path = paths.destination.join("config.toml");
    if path.is_symlink() { return Ok(Vec::new()); }
    let Some(raw) = storage::read(&path)? else { return Ok(Vec::new()) };
    let config = native.parse_toml(std::str::from_utf8(&raw).map_err(|_| Error::Unicode)?).map_err(|_| Error::Toml)?;
    Ok(object(&config["projects"]).iter().filter(|(_, project)| project["trust_level"] == "trusted").map(|(folder, _)| folder.clone()).collect())
}

fn own(dir: &str, name: &str) -> bool {
    match dir {
        "skills" => name == OWN_SKILLS,
        "plugins/cache" => REMOTE_CATALOGS.contains(&name),
        _ => false,
    }
}

/// Catálogo adicionado por uma sessão da conta: o `config.toml` já é o comum, e os plugins dele só existiriam nela.
fn adopt_catalogs(paths: Paths<'_>, source: &Value) -> Result<(), Error> {
    let (from, to) = (paths.destination.join("plugins/cache"), paths.source.join("plugins/cache"));
    for name in children(&from)? {
        let (path, target) = (from.join(&name), to.join(&name));
        if source["marketplaces"].get(&name).is_none() || own("plugins/cache", &name) || path.is_symlink() || present(&target)? { continue; }
        fs::create_dir_all(&to)?;
        match fs::rename(&path, &target) {
            // Padrão em outro disco: o catálogo continua só na conta.
            Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {}
            result => result?,
        }
    }
    Ok(())
}

struct Account<'a> {
    paths: Paths<'a>,
    state: &'a Value,
    replaced: Option<PathBuf>,
    moved: usize,
}

impl Account<'_> {
    fn share(&mut self, name: &str) -> Result<(), Error> {
        let (source, path) = (self.paths.source.join(name), self.paths.destination.join(name));
        let current = fs::read_link(&path).ok();
        // Pelo alvo, não só pelo nome: atalho quebrado na padrão não vale a pena repetir na conta.
        let exists = match fs::metadata(&source) {
            Ok(_) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error.into()),
        };
        if !exists {
            // Só sai o que veio da padrão: o que a pessoa pôs na conta fica.
            if current.as_deref() == Some(&source) { fs::remove_file(&path)?; } else if self.copied(name) && present(&path)? { self.set_aside(name)?; }
            return Ok(());
        }
        if current.as_deref() == Some(&source) { return Ok(()); }
        // Item da padrão que já aponta para dentro da conta: ligar de volta fecharia um laço.
        if fs::canonicalize(&source)?.starts_with(fs::canonicalize(self.paths.destination)?) { return Ok(()); }
        self.real_parent(name)?;
        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
            // Troca de uma vez: o Codex que abre agora nunca acha o arquivo ausente.
            fs::copy(&path, self.keep(name)?)?;
            let next = path.with_file_name(".hangar-link-next");
            if present(&next)? { fs::remove_file(&next)?; }
            symlink(&source, &next)?;
            fs::rename(&next, &path)?;
            return Ok(());
        }
        if present(&path)? { self.set_aside(name)?; }
        symlink(&source, &path)?;
        Ok(())
    }

    /// A herança por cópia gravou este item, ou algo dentro dele.
    fn copied(&self, name: &str) -> bool {
        let inside = format!("{name}/");
        ["resources", "profiles"].iter().any(|kind| object(&self.state[*kind]).keys().any(|key| key == name || key.starts_with(&inside)))
    }

    /// Pasta-mãe que é atalho levaria a escrita para fora da conta.
    fn real_parent(&mut self, name: &str) -> Result<(), Error> {
        let mut inside = PathBuf::new();
        for part in Path::new(name).parent().into_iter().flat_map(Path::components) {
            inside.push(part);
            let dir = self.paths.destination.join(&inside);
            if dir.is_symlink() { self.set_aside(&inside.to_string_lossy())?; }
            fs::create_dir_all(&dir)?;
        }
        Ok(())
    }

    fn set_aside(&mut self, name: &str) -> Result<(), Error> {
        let kept = self.keep(name)?;
        fs::rename(self.paths.destination.join(name), kept)?;
        Ok(())
    }

    /// Onde guardar o item, na pasta desta conversão.
    fn keep(&mut self, name: &str) -> Result<PathBuf, Error> {
        let dir = match &self.replaced {
            Some(dir) => dir.clone(),
            None => {
                let dir = numbered(&self.paths.destination.join(REPLACED))?;
                self.replaced = Some(dir.clone());
                dir
            }
        };
        let kept = dir.join(name);
        fs::create_dir_all(kept.parent().ok_or(Error::Invalid)?)?;
        self.moved += 1;
        Ok(kept)
    }
}

/// Uma pasta nova por conversão: a segunda não pode cobrir o que a primeira guardou.
fn numbered(root: &Path) -> Result<PathBuf, Error> {
    fs::create_dir_all(root)?;
    for number in 1..10_000 {
        let dir = root.join(number.to_string());
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    Err(Error::Invalid)
}

/// Tira os atalhos para a cópia assumir a conta; `None` = pode seguir com ela.
pub async fn undo(paths: Paths<'_>) -> Option<Value> {
    match try_undo(paths).await {
        Ok(()) => None,
        Err(error) => Some(failed(paths, &error)),
    }
}

async fn try_undo(paths: Paths<'_>) -> Result<(), Error> {
    let _guard = storage::lock(&paths.destination.join(".hangar-integracao.lock")).await?;
    let mut names: BTreeSet<String> = SHARED.iter().map(|name| (*name).to_owned()).collect();
    names.extend(profiles(paths.destination)?);
    for dir in SHARED_CHILDREN { names.extend(children(&paths.destination.join(dir))?.into_iter().map(|name| format!("{dir}/{name}"))); }
    for name in names {
        let path = paths.destination.join(&name);
        if fs::read_link(&path).ok().as_deref() == Some(&paths.source.join(&name)) { fs::remove_file(&path)?; }
    }
    let config = paths.destination.join("config.toml");
    if !present(&config)? { hangar_core::fs::atomic_write(&config, b"cli_auth_credentials_store = \"file\"\n")?; }
    // Por último: uma queda antes daqui volta a desfazer.
    fs::remove_file(paths.destination.join(MARKER))?;
    Ok(())
}

/// A troca que espera a conta ficar sem uso: a chave que a impede, para a tela.
pub fn waiting(key: &str) -> Value {
    let mut value = status("partial", vec![issue("codex_account_provider_divergence", json!({"key":key}))], false, None, None);
    value["linked"] = json!(true);
    value
}

#[cfg(unix)]
fn symlink(target: &Path, path: &Path) -> io::Result<()> { std::os::unix::fs::symlink(target, path) }
#[cfg(not(unix))]
fn symlink(_target: &Path, _path: &Path) -> io::Result<()> { Err(io::ErrorKind::Unsupported.into()) }
