//! Conta Codex adicional por atalho: configuração, skills, hooks e plugins são os da padrão. Login, conversas, bancos e
//! plugins remotos continuam da conta. Nada fora das listas daqui é tocado.
use crate::{
    Error, Native, Paths, engine::{profile_names, source_config}, hash, issue, object, plugins::edit, preparation_status, status, storage,
};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

/// Na conta, enquanto ela é por atalho; nasce antes da primeira troca, para uma queda no meio ser retomada.
const MARKER: &str = ".hangar-linked-v1";
/// O que a conta tinha antes, uma pasta por conversão. Na própria conta: trocar de disco impediria mover.
const REPLACED: &str = ".hangar-before-links";
const SHARED: &[&str] = &[
    "config.toml", "hooks.json", "hooks", ".hangar-hooks", "AGENTS.md", "AGENTS.override.md",
    ".tmp/marketplaces", ".tmp/bundled-marketplaces",
];
/// Pastas em que cada item vira atalho: o Codex regrava `skills/.system` e apaga os plugins remotos que a conta não tem.
const SHARED_CHILDREN: &[&str] = &["skills", "plugins/cache"];
/// Fica na conta, com os agentes da padrão copiados: plugin que instala os próprios recusa a pasta ou o arquivo em atalho.
const AGENTS: &str = "agents";
const OWN_SKILLS: &str = ".system";
const REMOTE_CATALOGS: &[&str] = &[
    "openai-curated-remote", "created-by-me-remote", "workspace-directory", "workspace-shared-with-me",
    "workspace-shared-with-me-private", "workspace-shared-with-me-unlisted",
];

/// Segura a gravação do Hangar no `config.toml` de uma conta e a troca dele por atalho: uma no meio da outra se perderia.
pub static CONFIG_WRITES: Mutex<()> = Mutex::new(());
const CARRY_ATTEMPTS: usize = 3;

/// A conta usa a padrão por atalho.
pub fn active(account: &Path) -> bool {
    account.join(MARKER).is_file()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Segue a cópia.
    Copy,
    /// Monta ou confere os atalhos, sem tirar pasta da conta.
    Link,
    /// Tira pastas da conta para pôr os atalhos: só com ela sem processo.
    Convert,
    /// Há uma chave que é só de uma das contas: volta à cópia, também só com a conta sem processo.
    Undo(&'static str),
}

/// O que fazer com a conta agora. Fonte ilegível fica com a cópia, que já a relata sem mudar nada.
pub fn next(paths: Paths<'_>, native: &impl Native) -> Step {
    let linked = active(paths.destination);
    let unreadable = if linked { Step::Link } else { Step::Copy };
    let bound = account_bound(paths.source, native).and_then(|key| match key {
        Some(key) => Ok(Some(key)),
        // A chave própria da adicional se perderia com o atalho.
        None => account_bound(paths.destination, native),
    });
    match bound {
        Err(_) => unreadable,
        Ok(Some(key)) => if linked { Step::Undo(key) } else { Step::Copy },
        Ok(None) => match moves_folders(paths) {
            Ok(false) => Step::Link,
            Ok(true) => Step::Convert,
            Err(_) => unreadable,
        },
    }
}

fn moves_folders(paths: Paths<'_>) -> Result<bool, Error> {
    if !paths.destination.is_dir() { return Ok(false); }
    let state = storage::read_state(paths)?;
    for name in shared_names(&[paths.source, paths.destination])? {
        if matches!(change(paths, &state, &name)?, Change::Replace | Change::Remove) { return Ok(true); }
    }
    Ok(false)
}

/// A primeira chave de identidade ou de provedor do `config.toml`, dos perfis dele e dos `*.config.toml`.
fn account_bound(home: &Path, native: &impl Native) -> Result<Option<&'static str>, Error> {
    for name in std::iter::once("config.toml".to_owned()).chain(profile_names(home)?) {
        let config = source_config(native, home, &name)?;
        let tables = object(&config["profiles"]);
        for table in std::iter::once(&config).chain(tables.values()) {
            if table["cli_auth_credentials_store"].as_str().is_some_and(|store| store != "file") {
                return Ok(Some("cli_auth_credentials_store"));
            }
            if table["model_provider"].as_str().is_some_and(|provider| provider != "openai") {
                return Ok(Some("model_provider"));
            }
            // Endereço próprio levaria o login de uma conta ao servidor da outra.
            for key in ["openai_base_url", "chatgpt_base_url", "forced_login_method", "forced_chatgpt_workspace_id", "sqlite_home"] {
                if table.get(key).is_some() { return Ok(Some(key)); }
            }
        }
    }
    Ok(None)
}

/// Os caminhos que a conta divide com a padrão, dos que existem nestas pastas.
fn shared_names(homes: &[&Path]) -> Result<BTreeSet<String>, Error> {
    let mut names: BTreeSet<String> = SHARED.iter().map(|name| (*name).to_owned()).collect();
    for home in homes {
        names.extend(profile_names(home)?);
        for dir in SHARED_CHILDREN {
            names.extend(children(&home.join(dir))?.into_iter().filter(|name| !own(dir, name)).map(|name| format!("{dir}/{name}")));
        }
    }
    Ok(names)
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

/// Monta os atalhos que faltam e tira os que perderam o alvo. Repetir não muda nada. Com a conta em uso (`free` falso), as
/// pastas dela ficam onde estão e a mudança segue pendente.
pub async fn link(paths: Paths<'_>, native: &mut impl Native, free: bool) -> Value {
    match try_link(paths, native, free).await {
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

async fn try_link(paths: Paths<'_>, native: &mut impl Native, free: bool) -> Result<Value, Error> {
    if paths.destination.is_symlink() || !paths.destination.is_dir() {
        return Ok(preparation_status(paths, false));
    }
    // Quem só usa contas adicionais pode não ter a pasta da padrão.
    fs::create_dir_all(paths.source)?;
    if fs::canonicalize(paths.source)? == fs::canonicalize(paths.destination)? { return Err(Error::Conflict); }
    let _guard = storage::lock(&paths.destination.join(".hangar-integracao.lock")).await?;
    let mut state = storage::read_state(paths)?;
    try_carry(paths, native).await?;
    let source = source_config(native, paths.source, "config.toml")?;
    // Sem ela, o catálogo adicionado pela conta nasceria só na conta.
    fs::create_dir_all(paths.source.join(".tmp/marketplaces"))?;
    fs::write(paths.destination.join(MARKER), b"")?;

    let (agents, issues) = copy_agents(paths, &state);
    // Já, e não no fim: sem o registro, o agente que sair da padrão ficaria na conta.
    let mut resources = object(&state["resources"]);
    resources.retain(|name, _| !name.starts_with("agents/"));
    resources.extend(agents.clone());
    state["resources"] = Value::Object(resources);
    if state["public"].is_object() { storage::write_state(paths, &state)?; }

    let mut account = Account { paths, state: &state, free, held: false, replaced: None, moved: 0 };
    let mut attempts = 0;
    while !account.share_config(native)? {
        attempts += 1;
        if attempts > CARRY_ATTEMPTS { return Err(Error::Changed); }
        try_carry(paths, native).await?;
    }
    adopt_catalogs(paths, &source)?;
    for name in shared_names(&[paths.source, paths.destination])? { account.share(&name)?; }
    if let Some(replaced) = &account.replaced {
        tracing::info!(code = "codex_account_linked", account = %paths.destination.display(), replaced = %replaced.display(),
            items = account.moved, "a conta Codex passou a usar a padrão por atalho; o que ela tinha foi guardado");
    }

    if account.held {
        let mut public = waiting();
        if let Some(pending) = public["issues"].as_array_mut() { pending.extend(issues); }
        state["public"] = public.clone();
        storage::write_state(paths, &state)?;
        return Ok(public);
    }
    let count = |dir: &str| children(&paths.source.join(dir)).map(|names| names.iter().filter(|name| !own(dir, name)).count());
    let inherited = json!({"skills":count("skills")?,"hooks":count("hooks")?+count(".hangar-hooks")?+usize::from(paths.source.join("hooks.json").is_file()),
        "agents":agents.len(),"plugins":object(&source["plugins"]).len(),"mcps":object(&source["mcp_servers"]).len()});
    let public = status(if issues.is_empty() { "ready" } else { "partial" }, issues, false, None, Some(inherited));
    storage::write_state(paths, &json!({"public":public,"resources":agents}))?;
    Ok(public)
}

/// Leva à padrão o que o `config.toml` da conta perderia com o atalho. Falha aqui reaparece em `link`, que repete.
pub async fn carry(paths: Paths<'_>, native: &mut impl Native) {
    let _ = try_carry(paths, native).await;
}

async fn try_carry(paths: Paths<'_>, native: &mut impl Native) -> Result<(), Error> {
    let private = storage::private(paths, true)?;
    let trusted = trusted_folders(paths, native)?;
    let mut plan = |current: &Value| -> Result<Vec<Value>, String> {
        let mut edits = Vec::new();
        // O mesmo valor de quando a chave falta; escrito, a versão anterior do Hangar também aceita a conta.
        if current.get("cli_auth_credentials_store").is_none() { edits.push(edit(&["cli_auth_credentials_store"], json!("file"))); }
        edits.extend(missing(&trusted, current).map(|folder| edit(&["projects", folder, "trust_level"], json!("trusted"))));
        Ok(edits)
    };
    native.edit_config(&paths.source.join("config.toml"), &private.join("backups"), &private, &mut plan).await.map_err(|_| Error::Native)
}

fn missing<'a>(trusted: &'a [String], config: &'a Value) -> impl Iterator<Item = &'a str> {
    trusted.iter().map(String::as_str).filter(move |folder| config["projects"].get(folder).is_none())
}

/// As pastas em que a pessoa já confia nesta conta: sem elas na padrão, o Codex perguntaria de novo.
fn trusted_folders(paths: Paths<'_>, native: &impl Native) -> Result<Vec<String>, Error> {
    if fs::read_link(paths.destination.join("config.toml")).is_ok_and(|target| target == paths.source.join("config.toml")) { return Ok(Vec::new()); }
    let config = source_config(native, paths.destination, "config.toml")?;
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
            Err(error) if error.kind() == io::ErrorKind::CrossesDevices => continue,
            result => result?,
        }
        // Já, e não na vez dele: a sessão que o adicionou lê por este caminho.
        let (_dir, next) = storage::new_link(&path, &target)?;
        hangar_core::fs::replace(&next, &path)?;
    }
    Ok(())
}

enum Change {
    None,
    /// Perdeu o alvo na padrão.
    Unlink,
    /// A herança por cópia o trouxe, e a padrão já não o tem.
    Remove,
    Link,
    File,
    /// Pasta da conta, ou atalho para outro lugar.
    Replace,
}

fn change(paths: Paths<'_>, state: &Value, name: &str) -> Result<Change, Error> {
    let (source, path) = (paths.source.join(name), paths.destination.join(name));
    let linked = fs::read_link(&path).is_ok_and(|target| target == source);
    // Pelo alvo, não só pelo nome: atalho quebrado na padrão não vale a pena repetir na conta.
    match fs::metadata(&source) {
        Ok(_) => {}
        // Só sai o que veio da padrão: o que a pessoa pôs na conta fica.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(if linked { Change::Unlink } else if copied(state, name) && present(&path)? { Change::Remove } else { Change::None });
        }
        Err(error) => return Err(error.into()),
    }
    // Item da padrão que já aponta para dentro da conta: ligar de volta fecharia um laço.
    if linked || fs::canonicalize(&source)?.starts_with(fs::canonicalize(paths.destination)?) { return Ok(Change::None); }
    if linked_parent(paths, name).is_some() { return Ok(Change::Replace); }
    Ok(match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() => Change::File,
        Ok(_) => Change::Replace,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Change::Link,
        Err(error) => return Err(error.into()),
    })
}

/// A herança por cópia gravou este item, ou algo dentro dele.
fn copied(state: &Value, name: &str) -> bool {
    let inside = format!("{name}/");
    ["resources", "profiles"].iter().any(|kind| object(&state[*kind]).keys().any(|key| key == name || key.starts_with(&inside)))
}

/// Pasta-mãe que é atalho levaria a escrita para fora da conta. Só a de fora: a de dentro dela já não é da conta.
fn linked_parent<'a>(paths: Paths<'_>, name: &'a str) -> Option<&'a str> {
    Path::new(name).ancestors().skip(1).filter(|dir| !dir.as_os_str().is_empty() && paths.destination.join(dir).is_symlink())
        .last().and_then(Path::to_str)
}

/// Copia os agentes da padrão e devolve o registro do que é cópia, com o que não deu para ler. O que a conta mudou, ou já tinha
/// com outro conteúdo, fica com ela: pode ser do plugin que acabou de atualizá-lo.
fn copy_agents(paths: Paths<'_>, state: &Value) -> (Map<String, Value>, Vec<Value>) {
    let mut copies = object(&state["resources"]);
    copies.retain(|name, _| name.starts_with("agents/"));
    let mut issues = Vec::new();
    let mut failed = |name: &str, error: &Error| issues.push(issue("codex_account_source_unreadable", json!({"path":name,"error":error.kind()})));
    match agent_names(paths) {
        Ok(None) => {}
        Err(error) => failed(AGENTS, &error),
        Ok(Some(mut names)) => {
            names.extend(copies.keys().cloned());
            for name in names {
                match copy_agent(paths, &name, copies.get(&name).and_then(|copy| copy["hash"].as_str())) {
                    Ok(Some(hash)) => { copies.insert(name, json!({"hash":hash})); }
                    Ok(None) => { copies.remove(&name); }
                    // Gravado agora por outro: a próxima passada decide com o conteúdo novo.
                    Err(Error::Changed) => {}
                    Err(error) => failed(&name, &error),
                }
            }
        }
    }
    (copies, issues)
}

/// Os agentes da padrão, com o caminho a partir da conta; `None` = não há como copiar sem mexer no que não é nosso.
fn agent_names(paths: Paths<'_>) -> Result<Option<BTreeSet<String>>, Error> {
    let (from, to) = (paths.source.join(AGENTS), paths.destination.join(AGENTS));
    // Atalho quebrado na padrão (disco fora) não é remoção.
    if present(&from)? && !from.is_dir() { return Ok(None); }
    let real = fs::canonicalize(&from).ok();
    if real.as_ref().is_some_and(|real| fs::canonicalize(paths.destination).is_ok_and(|account| real.starts_with(account))) { return Ok(None); }
    if to.is_symlink() {
        if real.is_none() || fs::canonicalize(&to).ok() != real { return Ok(None); }
        fs::remove_file(&to)?;
    }
    let (mut names, mut seen) = (BTreeSet::new(), BTreeSet::new());
    agent_files(&from, AGENTS, &mut seen, &mut names)?;
    Ok(Some(names))
}

fn agent_files(dir: &Path, name: &str, seen: &mut BTreeSet<PathBuf>, names: &mut BTreeSet<String>) -> Result<(), Error> {
    if dir.is_dir() && !seen.insert(fs::canonicalize(dir)?) { return Ok(()); }
    for file in children(dir)? {
        let (path, name) = (dir.join(&file), format!("{name}/{file}"));
        if path.is_dir() { agent_files(&path, &name, seen, names)?; } else { names.insert(name); }
    }
    Ok(())
}

/// O hash da cópia que ficou na conta; `None` = o arquivo é da conta, ou não existe mais.
fn copy_agent(paths: Paths<'_>, name: &str, recorded: Option<&str>) -> Result<Option<String>, Error> {
    let (source, path) = (paths.source.join(name), paths.destination.join(name));
    if linked_parent(paths, name).is_some() { return Ok(None); }
    let ours = |raw: &[u8]| recorded == Some(hash(raw).as_str());
    if !present(&source)? {
        if path.is_file() && !path.is_symlink() && ours(&fs::read(&path)?) { fs::remove_file(&path)?; }
        return Ok(None);
    }
    if !source.is_file() || fs::canonicalize(&source)?.starts_with(fs::canonicalize(paths.destination)?) { return Ok(recorded.map(str::to_owned)); }
    let raw = fs::read(&source)?;
    if path.is_symlink() {
        if fs::canonicalize(&path).ok() != Some(fs::canonicalize(&source)?) { return Ok(None); }
        hangar_core::fs::atomic_write(&path, &raw)?;
    } else if !present(&path)? {
        storage::write(&path, &raw, None, None)?;
    } else {
        if !path.is_file() { return Ok(None); }
        let current = fs::read(&path)?;
        if current != raw && !ours(&current) { return Ok(None); }
        storage::write(&path, &raw, Some(&current), None)?;
    }
    Ok(Some(hash(&raw)))
}

struct Account<'a> {
    paths: Paths<'a>,
    state: &'a Value,
    free: bool,
    /// Ficou pasta por trocar.
    held: bool,
    replaced: Option<PathBuf>,
    moved: usize,
}

impl Account<'_> {
    /// `false`: uma abertura gravou a confiança de uma pasta depois da última passagem por `try_carry`.
    fn share_config(&mut self, native: &impl Native) -> Result<bool, Error> {
        let _writes = CONFIG_WRITES.lock().unwrap_or_else(PoisonError::into_inner);
        let trusted = trusted_folders(self.paths, native)?;
        let source = source_config(native, self.paths.source, "config.toml")?;
        if missing(&trusted, &source).next().is_some() { return Ok(false); }
        self.share("config.toml")?;
        Ok(true)
    }

    fn share(&mut self, name: &str) -> Result<(), Error> {
        let (source, path) = (self.paths.source.join(name), self.paths.destination.join(name));
        match change(self.paths, self.state, name)? {
            Change::None => return Ok(()),
            Change::Unlink => return Ok(fs::remove_file(&path)?),
            Change::Remove | Change::Replace if !self.free => { self.held = true; return Ok(()); }
            Change::Remove => return self.set_aside(name),
            Change::Link => {}
            Change::File => { fs::copy(&path, self.keep(name)?)?; }
            Change::Replace => self.set_aside(linked_parent(self.paths, name).unwrap_or(name))?,
        }
        // Troca de uma vez: o Codex que abre agora nunca acha o arquivo ausente.
        let (_dir, next) = storage::new_link(&path, &source)?;
        hangar_core::fs::replace(&next, &path)?;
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
    let _writes = CONFIG_WRITES.lock().unwrap_or_else(PoisonError::into_inner);
    for name in shared_names(&[paths.destination])? {
        let path = paths.destination.join(&name);
        if fs::read_link(&path).ok().as_deref() == Some(&paths.source.join(&name)) { fs::remove_file(&path)?; }
    }
    let config = paths.destination.join("config.toml");
    if !present(&config)? { hangar_core::fs::atomic_write(&config, b"cli_auth_credentials_store = \"file\"\n")?; }
    // Por último: uma queda antes daqui volta a desfazer.
    fs::remove_file(paths.destination.join(MARKER))?;
    Ok(())
}

/// A mudança espera a conta ficar sem processo.
pub fn waiting() -> Value {
    status("partial", vec![issue("codex_account_links_waiting", json!({}))], false, None, None)
}
