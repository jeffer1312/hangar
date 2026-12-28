//! O único escritor da entrada `mcpServers.hangar-computer-control` (e de `mcp.servers` no OpenCode):
//! ligar, desligar e o repasse do Jev. Cada arquivo relê antes de trocar, preservando o modo e o link;
//! erro no OpenCode não impede o Claude de ser gravado primeiro.
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use hangar_core::config_lock::{ConfigLock, lock_config_within, lock_owned_within};
use hangar_core::orq_codec::codec::python_string;
use hangar_core::pycompat::{pyjson, truthy};
use hangar_core::warn_cause::WarnCause;

use crate::files::{entry_of, known_from, parsed, read_entries, read_entry, read_raw};
use crate::{Error, NAME, Paths};

/// As variáveis da página Jev, na ordem em que o Python as gravava.
const JEV_VARS: [&str; 7] =
    ["TYPESAFE_API_KEY", "JEV_ENDPOINT", "JEV_MODEL", "LLM_PROXY_URL", "LLM_MODEL", "LLM_EFFORT", "LLM_PROXY_KEY"];
const LLM_VARS: [&str; 4] = ["LLM_PROXY_URL", "LLM_MODEL", "LLM_EFFORT", "LLM_PROXY_KEY"];

/// O que ligar grava: o programa do MCP e o alvo padrão. O env do Jev é lido depois da trava.
#[derive(Clone, Debug)]
pub struct Entry {
    pub command: String,
    pub agent_config: String,
}

/// Liga: a entrada vai ao principal e a cada conta com `.claude.json` não vazio. Alvo padrão, pasta dos
/// alvos e Jev são trocados; o resto do env da entrada conhecida é de quem montou o MCP e fica (o
/// `VIRTUAL_ENV` vazio de propósito impede herdar o venv), menos `PYTHONPATH`. Gerenciada vazia = ausente.
/// `jev` roda já sob a trava: um repasse do Jev no meio nunca é desfeito pelo env lido antes.
pub fn write_entry(
    paths: &Paths,
    entry: &Entry,
    jev: impl FnOnce() -> Result<Map<String, Value>, Error>,
) -> Result<(), Error> {
    let mut written = Written::default();
    let mut locks = lock_all(paths)?;
    let (command, env) = {
        let files = read_entries(paths)?;
        for file in &files {
            checked_servers(&file.path, &file.data)?;
        }
        let active = files.first().and_then(|file| file.entry.clone());
        let enabled = active.is_some();
        let known = known_from(paths, active)?;
        let previous = crate::state::env_of(known.as_ref(), paths, enabled)?;
        let env = managed_env(paths, &entry.agent_config, previous, &jev()?);
        let wanted = json!({"command": entry.command, "args": [], "env": env.clone()});
        for file in files {
            let account = paths.is_mirrored_account(&file.path);
            // Conta nunca aberta (vazia ou `{}`) ganha a entrada pelo espelho na primeira reconciliação.
            if account && file.data.is_empty() {
                continue;
            }
            let wrote = update(&file.path, false, |bytes| {
                let mut data = parsed(&file.path, bytes, account)?;
                checked_servers(&file.path, &data)?;
                if (account && data.is_empty()) || data.get("mcpServers").and_then(|s| s.get(NAME)) == Some(&wanted) {
                    return Ok(None);
                }
                let servers = data.entry("mcpServers").or_insert_with(|| json!({}));
                if !servers.is_object() {
                    *servers = json!({});
                }
                servers[NAME] = wanted.clone();
                Ok(Some(data))
            });
            written.note(&file.path, wrote)?;
        }
        // Religar pela tela também é o Hangar ligando: a marca fica, mesmo se só o OpenCode foi pulado.
        written.note(&paths.registered_marker(), mark(paths))?;
        locks.release_claude();
        (entry.command.clone(), env)
    };
    let Some(file) = crate::opencode::file(paths) else { return Ok(()) };
    match with_opencode_lock(paths, || crate::opencode::set(paths, &command, &env)) {
        Ok(wrote) => {
            written.note(&file, Ok(wrote))?;
            written.note(&opencode_marker(paths), mark_opencode(paths))?;
            Ok(())
        }
        Err(error) => written.note(&file, Err(error)),
    }
}

/// A marca de que o Hangar já ligou o MCP, gravada sob a trava se faltar; diz se gravou.
fn mark(paths: &Paths) -> Result<bool, Error> {
    let marker = paths.registered_marker();
    if marker.exists() {
        return Ok(false);
    }
    if let Some(parent) = marker.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::at(parent, &e))?;
    }
    std::fs::write(&marker, b"").map_err(|e| Error::at(&marker, &e))?;
    Ok(true)
}

/// A marca própria do OpenCode: uma entrada removida à mão continua fora do registro automático.
fn opencode_marker(paths: &Paths) -> PathBuf {
    paths.install_dir().join("opencode-registered")
}

fn mark_opencode(paths: &Paths) -> Result<bool, Error> {
    let marker = opencode_marker(paths);
    if marker.exists() {
        return Ok(false);
    }
    if let Some(parent) = marker.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::at(parent, &e))?;
    }
    std::fs::write(&marker, b"").map_err(|e| Error::at(&marker, &e))?;
    Ok(true)
}

/// O env que ligar grava: alvo padrão, pasta dos alvos e Jev trocados; o resto de `previous` fica, menos
/// `PYTHONPATH`. Gerenciada vazia = ausente.
fn managed_env(paths: &Paths, agent_config: &str, previous: Map<String, Value>, jev: &Map<String, Value>) -> Map<String, Value> {
    let mut managed = Map::new();
    managed.insert("HCC_AGENT_CONFIG".into(), json!(agent_config));
    managed.insert("HCC_AGENTS_DIR".into(), json!(paths.targets_dir().to_string_lossy()));
    for key in JEV_VARS {
        managed.insert(key.into(), jev.get(key).cloned().unwrap_or_else(|| json!("")));
    }
    let mut env: Map<String, Value> =
        previous.into_iter().filter(|(key, _)| !managed.contains_key(key) && key != "PYTHONPATH").collect();
    env.extend(managed.into_iter().filter(|(_, value)| truthy(value)));
    env
}

/// O registro sozinho, decidido inteiro sob a trava: um desligar que chega antes nunca é desfeito.
/// Principal sem a entrada: registra só sem a guardada e sem a marca (com qualquer uma das duas ela foi
/// desligada ou tirada à mão) e com alvo (`target`), Hyprland (sondado antes da trava) ou `local_auto`, que cria aqui o alvo local
/// `windows`. Entrada que já
/// roda o binário do pacote fica intocada; com outro programa vira o binário, com o env dela. Conta aberta
/// sem a entrada recebe a do principal. Com a entrada no principal, a marca é gravada se faltar. `None` =
/// não registra; senão, se gravou alguma entrada.
pub(crate) fn register_entry(
    paths: &Paths,
    target: Option<String>,
    hyprland: bool,
    local_auto: bool,
    jev: impl FnOnce() -> Result<Map<String, Value>, Error>,
) -> Result<Option<bool>, Error> {
    let mut written = Written::default();
    let mut locks = lock_all(paths)?;
    let (wrote, action) = {
        let files = read_entries(paths)?;
        for file in &files {
            checked_servers(&file.path, &file.data)?;
        }
        let active = files.first().and_then(|file| file.entry.clone());
        let off = || -> Result<bool, Error> {
            Ok(crate::files::parked_entry(paths)?.is_some() || paths.registered_marker().exists())
        };
        if active.is_none() && off()? {
            return Ok(None);
        }
        // Sob a trava: um desligar da tela ou uma entrada ativa não deixam alvo que ninguém pediu.
        let target = match target {
            None if active.is_none() && !hyprland && local_auto => Some(crate::register::local_target(paths)?),
            found => found,
        };
        if active.is_none() && target.is_none() && !hyprland {
            return Ok(None);
        }
        let binary = paths.binary().to_string_lossy().into_owned();
        let package = |entry: &Map<String, Value>| entry.get("command").and_then(Value::as_str) == Some(binary.as_str());
        let main = paths.main_file();
        let opened = |file: &crate::FileEntry| !paths.is_mirrored_account(&file.path) || !file.data.is_empty();
        if files.iter().filter(|file| opened(*file)).all(|file| file.entry.as_ref().is_some_and(|entry| package(entry))) {
            // Entrada ativa de antes da marca (ligada à mão ou por versão antiga): só a marca entra.
            written.note(&paths.registered_marker(), mark(paths))?;
            locks.release_claude();
            (false, active.as_ref().and_then(opencode_parts))
        } else {
            let jev = jev()?;
            let rewrite = |entry: &Map<String, Value>, path: &Path| -> Result<Value, Error> {
                let env = env_in(entry, path)?;
                let agent = env.get("HCC_AGENT_CONFIG").and_then(Value::as_str).map(str::to_owned);
                let agent = agent.or_else(|| target.clone()).unwrap_or_default();
                Ok(json!({"command": binary, "args": [], "env": managed_env(paths, &agent, env, &jev)}))
            };
            let main_entry = match &active {
                Some(entry) if package(entry) => Value::Object(entry.clone()),
                Some(entry) => rewrite(entry, &main)?,
                None => rewrite(&Map::new(), &main)?,
            };
            for file in files {
                let account = paths.is_mirrored_account(&file.path);
                if !opened(&file) {
                    continue;
                }
                let wrote = update(&file.path, false, |bytes| {
                    let mut data = parsed(&file.path, bytes, account)?;
                    checked_servers(&file.path, &data)?;
                    if account && data.is_empty() {
                        return Ok(None);
                    }
                    let next = match entry_of(&file.path, &data)? {
                        Some(entry) if package(&entry) => return Ok(None),
                        Some(entry) => rewrite(&entry, &file.path)?,
                        None => main_entry.clone(),
                    };
                    let servers = data.entry("mcpServers").or_insert_with(|| json!({}));
                    if !servers.is_object() {
                        *servers = json!({});
                    }
                    servers[NAME] = next;
                    Ok(Some(data))
                });
                written.note(&file.path, wrote)?;
            }
            let wrote = !written.0.is_empty();
            // Só depois das entradas do Claude: a marca sem a entrada leria como tirada à mão.
            written.note(&paths.registered_marker(), mark(paths))?;
            let action = match &main_entry {
                Value::Object(main) => opencode_parts(main),
                _ => None,
            };
            locks.release_claude();
            (wrote, action)
        }
    };
    let opencode_changed = match action {
        Some((command, env)) => match with_opencode_lock(paths, || sync_opencode_auto(paths, &command, &env)) {
            Ok(changed) => changed,
            Err(error) => {
                let file = crate::opencode::file(paths)
                    .unwrap_or_else(|| paths.home.join(".config/opencode/opencode.json"));
                return written.note(&file, Err(error)).map(|()| None);
            }
        },
        None => false,
    };
    Ok(Some(wrote || opencode_changed))
}

/// Comando e ambiente da entrada do Claude, o que o OpenCode recebe.
fn opencode_parts(entry: &Map<String, Value>) -> Option<(String, Map<String, Value>)> {
    let command = entry.get("command").and_then(Value::as_str).filter(|command| !command.is_empty())?.to_owned();
    let env = entry.get("env").and_then(Value::as_object).cloned().unwrap_or_default();
    Some((command, env))
}

/// O registro automático não mexe numa entrada que já roda o binário do pacote nem repõe uma que a
/// pessoa tirou à mão (marca própria do OpenCode); a tela de ligar (`write_entry`) religa.
fn opencode_auto_skip(paths: &Paths, command: &str) -> Result<bool, Error> {
    let existing = crate::opencode::existing(paths)?;
    if existing.as_ref().is_some_and(|entry| crate::opencode::uses_package(entry, command)) {
        return Ok(true);
    }
    Ok(existing.is_none() && opencode_marker(paths).exists())
}

fn sync_opencode_auto(paths: &Paths, command: &str, env: &Map<String, Value>) -> Result<bool, Error> {
    if crate::opencode::file(paths).is_none() {
        return Ok(false);
    }
    if opencode_auto_skip(paths, command)? {
        mark_opencode(paths)?;
        return Ok(false);
    }
    match crate::opencode::set(paths, command, env) {
        Ok(changed) => {
            mark_opencode(paths)?;
            Ok(changed)
        }
        Err(error) if matches!(error.code, "erro_computer_control_opencode_comments" | "erro_computer_control_opencode_version") => {
            tracing::warn!(code = error.code, msg = %error.msg, "Computer Use: OpenCode precisa de ajuste manual; registro automático seguiu");
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// Desliga: guarda a entrada ativa (0600, a marca de "desligado à mão"), ou grava a marca do registro se não
/// há entrada ativa, e tira a chave de todo arquivo que a tem.
pub fn remove_entry(paths: &Paths) -> Result<(), Error> {
    let mut written = Written::default();
    let mut locks = lock_all(paths)?;
    {
        let files = read_entries(paths)?;
        for file in &files {
            checked_servers(&file.path, &file.data)?;
        }
        if let Some(active) = files.first().and_then(|file| file.entry.clone()) {
            // A guardada é só a cópia da última entrada ativa: não precisa ser lida.
            let parked = paths.parked_file();
            written.note(&parked, update(&parked, true, |_| Ok(Some(active.clone()))))?;
        } else {
            // Desligar antes do primeiro registro: a marca sem a entrada é "desligado à mão" e segura o registro sozinho.
            written.note(&paths.registered_marker(), mark(paths))?;
        }
        let main = paths.main_file();
        for file in files {
            let account = file.path != main;
            let wrote = update(&file.path, false, |bytes| {
                let mut data = parsed(&file.path, bytes, account)?;
                checked_servers(&file.path, &data)?;
                let removed = match data.get_mut("mcpServers") {
                    Some(Value::Object(servers)) => servers.shift_remove(NAME).is_some(),
                    _ => false,
                };
                Ok(removed.then_some(data))
            });
            written.note(&file.path, wrote)?;
        }
        locks.release_claude();
    }
    if let Some(file) = crate::opencode::file(paths) {
        match with_opencode_lock(paths, || crate::opencode::remove(paths)) {
            Ok(outcome) => {
                written.note(&file, Ok(outcome))?;
                written.note(&opencode_marker(paths), mark_opencode(paths))?;
            }
            Err(error) => return written.note(&file, Err(error)),
        }
    }
    Ok(())
}

/// Leva o env do Jev às entradas ativas e à guardada, sem ligar nada nem mexer no resto do env. Lê e
/// valida tudo (guardada incluída) antes da primeira gravação; a guardada vai antes das contas.
pub fn sync_jev(paths: &Paths, jev: &Map<String, Value>) -> Result<(), Error> {
    let mut written = Written::default();
    let mut locks = lock_all(paths)?;
    {
        let main = paths.main_file();
        let mut pending = Vec::new();
        for path in paths.config_files() {
            let account = path != main;
            let file = read_entry(path, account)?;
            if let Some(entry) = &file.entry {
                let env = env_in(entry, &file.path)?;
                if with_jev(&env, jev) != env {
                    pending.push((file.path, env));
                }
            }
        }
        let parked = paths.parked_file();
        if let Some(entry) = crate::files::parked_entry(paths)? {
            env_in(&entry, &parked)?;
        }
        for (path, env) in &pending {
            keep_old_llm(paths, path, env, jev)?;
        }
        written.note(&parked, publish_jev(paths, &parked, false, jev))?;
        for (path, _) in pending {
            let wrote = publish_jev(paths, &path, path != main, jev);
            written.note(&path, wrote)?;
        }
        locks.release_claude();
    }
    if let Some(file) = crate::opencode::file(paths) {
        let outcome = with_opencode_lock(paths, || {
            let existing = crate::opencode::existing(paths)?.is_some();
            let outcome = crate::opencode::sync_jev(paths, jev)?;
            Ok((existing, outcome))
        });
        match outcome {
            Ok((existing, outcome)) => {
                written.note(&file, Ok(outcome))?;
                if existing {
                    written.note(&opencode_marker(paths), mark_opencode(paths))?;
                }
            }
            Err(error) => return written.note(&file, Err(error)),
        }
    }
    Ok(())
}

/// Arquivos já gravados na rodada: uma falha no meio diz quais ficaram com a mudança.
#[derive(Default)]
struct Written(Vec<String>);

impl Written {
    fn note(&mut self, path: &Path, result: Result<bool, Error>) -> Result<(), Error> {
        match result {
            Ok(true) => {
                self.0.push(path.to_string_lossy().into_owned());
                Ok(())
            }
            Ok(false) => Ok(()),
            Err(mut error) if !self.0.is_empty() => {
                error.msg = format!("{}; já gravados antes da falha: {}", error.msg, self.0.join(", "));
                if let Some(params) = error.params.as_object_mut() {
                    params.insert("written".into(), json!(self.0));
                }
                Err(error)
            }
            Err(error) => Err(error),
        }
    }
}

/// Só `null` vale como `mcpServers` ausente: qualquer outro valor que não é objeto recusa antes de gravar.
fn checked_servers(path: &Path, data: &Map<String, Value>) -> Result<(), Error> {
    match data.get("mcpServers") {
        None | Some(Value::Null | Value::Object(_)) => Ok(()),
        Some(_) => Err(Error::read(
            path,
            "mcpServers inválido",
            format!("mcpServers em {} não é um objeto JSON", path.display()),
            WarnCause::new("mcp_servers_invalid"),
        )),
    }
}

/// `account`: conta de 0 bytes vale `{}`, como no PUT.
fn publish_jev(paths: &Paths, path: &Path, account: bool, jev: &Map<String, Value>) -> Result<bool, Error> {
    let active = path != paths.parked_file().as_path();
    update(path, !active, |bytes| {
        let mut data = parsed(path, bytes, account)?;
        let entry = if active { entry_of(path, &data)? } else { (!data.is_empty()).then(|| data.clone()) };
        let Some(mut entry) = entry else {
            return Ok(None);
        };
        let env = env_in(&entry, path)?;
        let next = with_jev(&env, jev);
        if next == env {
            return Ok(None);
        }
        keep_old_llm(paths, path, &env, jev)?;
        entry.insert("env".into(), Value::Object(next));
        if !active {
            return Ok(Some(entry));
        }
        if let Some(servers) = data.get_mut("mcpServers").and_then(Value::as_object_mut) {
            servers.insert(NAME.into(), Value::Object(entry));
        }
        Ok(Some(data))
    })
}

pub(crate) fn with_jev(env: &Map<String, Value>, jev: &Map<String, Value>) -> Map<String, Value> {
    let mut out: Map<String, Value> =
        env.iter().filter(|(key, _)| !JEV_VARS.contains(&key.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    out.extend(jev.iter().map(|(k, v)| (k.clone(), v.clone())));
    out
}

/// `env` falso vale `{}`; verdadeiro e não objeto é erro com código.
fn env_in(entry: &Map<String, Value>, path: &Path) -> Result<Map<String, Value>, Error> {
    match entry.get("env").filter(|v| truthy(v)) {
        None => Ok(Map::new()),
        Some(Value::Object(env)) => Ok(env.clone()),
        Some(_) => Err(Error {
            status: 500,
            code: "erro_computer_control_io",
            msg: format!("env em {} não é um objeto JSON", path.display()),
            params: json!({"file": path.to_string_lossy(), "error": "env inválido"}),
            cause: Some(WarnCause::new("env_invalid")),
        }),
    }
}

/// O modelo do Computer Use que o auxiliar do Jev vai trocar fica guardado (0600), um por arquivo de
/// origem: o de antes da primeira troca; os seguintes já são do auxiliar.
fn keep_old_llm(paths: &Paths, source: &Path, old: &Map<String, Value>, new: &Map<String, Value>) -> Result<(), Error> {
    let old: Map<String, Value> = LLM_VARS
        .into_iter()
        .filter_map(|key| old.get(key).filter(|v| truthy(v)).map(|v| (key.to_owned(), json!(python_string(v)))))
        .collect();
    if old.is_empty() || old.iter().all(|(key, value)| new.get(key) == Some(value)) {
        return Ok(());
    }
    let backup = paths.old_llm_file();
    let source = source.to_string_lossy().into_owned();
    update(&backup, true, |bytes| {
        let mut previous = parsed(&backup, bytes, false)?;
        if previous.contains_key(&source) {
            return Ok(None);
        }
        previous.insert(source.clone(), Value::Object(old.clone()));
        Ok(Some(previous))
    })
    .map(drop)
}

/// As travas da rodada: as dos `.claude.json` saem assim que o Claude termina, para o Claude Code não
/// esperar pela etapa do OpenCode; as do Hangar ficam até o fim e impedem ligar e desligar de se cruzar.
struct Locks {
    claude: Vec<ConfigLock>,
    _hangar: Vec<ConfigLock>,
}

impl Locks {
    fn release_claude(&mut self) { self.claude.clear(); }
}

/// Trava, em ordem fixa, todo arquivo que um escritor desta entrada toca: duas gravações nunca se cruzam.
/// Os `.claude.json` levam a trava do Claude Code; os do Hangar, uma que o `kill -9` não deixa largada.
fn lock_all(paths: &Paths) -> Result<Locks, Error> {
    let mut files: Vec<PathBuf> = paths.config_files().into_iter().map(|path| path.canonicalize().unwrap_or(path)).collect();
    files.sort();
    files.dedup();
    let owned = [paths.parked_file(), paths.old_llm_file()];
    let acquire = |path: &Path, hangar: bool| -> Result<ConfigLock, Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::at(parent, &e))?;
        }
        let lock = if hangar { lock_owned_within(path, paths.lock_wait) } else { lock_config_within(path, paths.lock_wait) };
        lock.map_err(|e| Error::io_caused(WarnCause::from_lock(&e), format!("{}: {e}", path.display())))
    };
    let hangar = owned.iter().map(|path| acquire(path, true)).collect::<Result<Vec<_>, _>>()?;
    let claude = files.iter().map(|path| acquire(path, false)).collect::<Result<Vec<_>, _>>()?;
    Ok(Locks { claude, _hangar: hangar })
}

/// A trava do `opencode.json(c)` fica fora da dos `.claude.json`: falha nela não impede o Claude de
/// ligar, desligar ou repassar o Jev.
fn lock_opencode(paths: &Paths) -> Result<Option<ConfigLock>, Error> {
    let Some(file) = crate::opencode::file(paths) else { return Ok(None) };
    let path = file.canonicalize().unwrap_or(file);
    let lock = lock_config_within(&path, paths.lock_wait)
        .map_err(|error| Error::io_caused(WarnCause::from_lock(&error), format!("{}: {error}", path.display())))?;
    Ok(Some(lock))
}

fn with_opencode_lock<T>(paths: &Paths, action: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let _lock = lock_opencode(paths)?;
    action()
}

/// Relê o arquivo, monta o conteúdo novo e grava se ele não mudou no meio; `None` não grava. Diz se
/// gravou. Detecta a mudança vista durante a montagem; contra quem não usa a trava não é CAS.
pub(crate) fn update(
    path: &Path,
    private: bool,
    build: impl FnMut(Option<&[u8]>) -> Result<Option<Map<String, Value>>, Error>,
) -> Result<bool, Error> {
    update_encoded(path, private, true, build)
}

/// Como `update`, mas grava UTF-8 sem escapar acentos, no formato nativo do OpenCode.
pub(crate) fn update_utf8(
    path: &Path,
    private: bool,
    build: impl FnMut(Option<&[u8]>) -> Result<Option<Map<String, Value>>, Error>,
) -> Result<bool, Error> {
    update_encoded(path, private, false, build)
}

fn update_encoded(
    path: &Path,
    private: bool,
    ascii: bool,
    mut build: impl FnMut(Option<&[u8]>) -> Result<Option<Map<String, Value>>, Error>,
) -> Result<bool, Error> {
    for _ in 0..3 {
        let link = std::fs::read_link(path).ok();
        let raw = read_raw(path)?;
        let Some(data) = build(raw.as_deref())? else {
            return Ok(false);
        };
        if read_raw(path)? != raw {
            continue;
        }
        return write_json_encoded(path, data, private, raw.as_deref(), link.as_deref(), ascii).map(|()| true);
    }
    Err(Error::io_caused(WarnCause::new("file_changed"), format!("Arquivo continua mudando: {}; tentar novamente", path.display())))
}

/// O JSON do Python (`indent=2`, ASCII; surrogate solto lido volta como estava), trocado de uma vez só
/// se o que sai do lugar for `expected`. `private` grava 0600 (tem chave); senão fica o modo que o
/// arquivo tinha, lido através do link.
pub fn write_json(
    path: &Path,
    data: Map<String, Value>,
    private: bool,
    expected: Option<&[u8]>,
    link: Option<&Path>,
) -> Result<(), Error> {
    write_json_encoded(path, data, private, expected, link, true)
}

fn write_json_encoded(
    path: &Path,
    data: Map<String, Value>,
    private: bool,
    expected: Option<&[u8]>,
    link: Option<&Path>,
    ascii: bool,
) -> Result<(), Error> {
    let bytes = pyjson::dumps_indent(&Value::Object(data), 2, ascii).into_bytes();
    let mode = if private { 0o600 } else { hangar_core::fs::file_mode(path).unwrap_or(0o644) };
    let parent = path.parent().ok_or_else(|| Error::io_caused(WarnCause::new("invalid_input"), format!("{}: arquivo sem pasta", path.display())))?;
    let io = |error: std::io::Error| Error::at(path, &error);
    std::fs::create_dir_all(parent).map_err(io)?;
    let mut file = tempfile::Builder::new().prefix(".hangar-config-").tempfile_in(parent).map_err(io)?;
    file.write_all(&bytes).map_err(io)?;
    file.as_file().sync_all().map_err(io)?;
    hangar_core::fs::chmod(file.path(), mode).map_err(io)?;
    let file = file.into_temp_path();
    #[cfg(test)]
    race::fire(path);
    hangar_core::fs_replace::replace(&file, path, expected, link).map_err(|e| Error::io_caused(WarnCause::from_replace(&e), e))
}

/// Escrita alheia no último instante antes da troca, para provar que ela é retida e não perdida.
#[cfg(test)]
pub(crate) mod race {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    type Hook = (PathBuf, Box<dyn FnOnce()>);
    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    pub(crate) fn fire(path: &Path) {
        let hook = HOOK.with(|hook| {
            let mut hook = hook.borrow_mut();
            if hook.as_ref().is_some_and(|(target, _)| target == path) { hook.take().map(|(_, run)| run) } else { None }
        });
        if let Some(run) = hook {
            run();
        }
    }

    pub(crate) fn with<R>(path: &Path, hook: impl FnOnce() + 'static, action: impl FnOnce() -> R) -> R {
        HOOK.with(|slot| *slot.borrow_mut() = Some((path.to_owned(), Box::new(hook))));
        let result = action();
        HOOK.with(|slot| slot.borrow_mut().take());
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(home: &Path) -> Paths {
        Paths::new(home.to_owned(), Vec::new())
    }

    fn jev() -> Map<String, Value> {
        Map::from_iter([("TYPESAFE_API_KEY".to_owned(), json!("fixture-key"))])
    }

    /// Movido de `config_sync/review_tests.rs`: o repasse do Jev valida a guardada antes de gravar e
    /// retém a escrita alheia que chega no último instante.
    #[test]
    fn jev_validates_before_publication_and_retains_external_replacement() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let target = paths.main_file();
        let original = br#"{"mcpServers":{"hangar-computer-control":{"command":"tool","env":{"LOCAL":"kept"}}}}"#;
        std::fs::write(&target, original).unwrap();
        let parked = paths.parked_file();
        std::fs::create_dir_all(parked.parent().unwrap()).unwrap();
        std::fs::write(&parked, br#"{"env":"invalid"}"#).unwrap();
        assert!(sync_jev(&paths, &jev()).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), original);
        std::fs::remove_file(&parked).unwrap();
        let outside = target.clone();
        let error = race::with(
            &target,
            move || std::fs::write(outside, br#"{"external":"preserved"}"#).unwrap(),
            || sync_jev(&paths, &jev()),
        )
        .unwrap_err();
        let saved = std::fs::read_dir(home.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.file_name().unwrap().to_string_lossy().starts_with(".hangar-recovery-"))
            .expect("versão deslocada retida");
        assert!(error.msg.contains(saved.to_str().unwrap()), "{}", error.msg);
        assert_eq!(std::fs::read(&saved).unwrap(), br#"{"external":"preserved"}"#);
        std::fs::write(&target, b"third writer").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"third writer");
        assert_eq!(std::fs::read(saved).unwrap(), br#"{"external":"preserved"}"#);
    }

    /// O arquivo que a conta padrão lê entra antes de o CLI criá-lo, senão nasceria sem a entrada; as outras
    /// contas só com o arquivo.
    #[test]
    fn the_default_account_file_is_listed_before_the_cli_creates_it() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let mut paths = Paths::new(home.to_owned(), vec![home.join(".claude"), home.join("acc")]);
        paths.default_account = Some(home.join(".claude"));
        let files = paths.config_files();
        assert!(files.contains(&home.join(".claude").join(".claude.json")), "{files:?}");
        assert!(!files.contains(&home.join("acc").join(".claude.json")), "{files:?}");
        std::fs::create_dir_all(home.join("acc")).unwrap();
        std::fs::write(paths.main_file(), b"{}").unwrap();
        write_entry(&paths, &entry(), || Ok(Map::new())).unwrap();
        let default = std::fs::read_to_string(home.join(".claude").join(".claude.json")).expect("o arquivo da conta padrão nasce com a entrada");
        assert!(default.contains(NAME), "{default}");
        assert!(!home.join("acc").join(".claude.json").exists(), "conta nunca aberta segue para o espelho");
    }

    /// `CLAUDE_CONFIG_DIR` no próprio HOME com o principal ainda inexistente: um arquivo só, senão a segunda
    /// trava do mesmo arquivo recusa o registro.
    #[test]
    fn the_default_account_in_the_home_is_the_main_file_even_before_it_exists() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let mut paths = Paths::new(home.to_owned(), vec![home.to_owned()]);
        paths.default_account = Some(home.to_owned());
        assert_eq!(paths.config_files(), vec![paths.main_file()]);
    }

    fn with_account(home: &Path) -> Paths {
        std::fs::create_dir_all(home.join("acc")).unwrap();
        Paths::new(home.to_owned(), vec![home.join("acc")])
    }

    fn entry() -> Entry {
        Entry { command: "/bin/hcu".into(), agent_config: String::new() }
    }

    fn active() -> &'static str {
        r#"{"mcpServers":{"hangar-computer-control":{"command":"c","env":{"LOCAL":"1"}}}}"#
    }

    fn recovered(dir: &Path) -> PathBuf {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.file_name().unwrap().to_string_lossy().starts_with(".hangar-recovery-"))
            .expect("versão deslocada retida")
    }

    /// D2.7 no repasse do Jev: conta com `.claude.json` de 0 bytes é pulada, não derruba o resto.
    #[test]
    fn jev_skips_an_empty_account_file() {
        let home = tempfile::tempdir().unwrap();
        let paths = with_account(home.path());
        std::fs::write(paths.main_file(), active()).unwrap();
        std::fs::write(home.path().join("acc/.claude.json"), b"").unwrap();
        sync_jev(&paths, &jev()).unwrap();
        let main = std::fs::read_to_string(paths.main_file()).unwrap();
        assert!(main.contains("fixture-key"), "{main}");
        assert_eq!(std::fs::read(home.path().join("acc/.claude.json")).unwrap(), b"");
    }

    /// O modelo antigo só é guardado depois de tudo validado: guardada inválida não deixa backup.
    #[test]
    fn jev_keeps_the_old_model_only_after_validating_everything() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        std::fs::write(paths.main_file(), r#"{"mcpServers":{"hangar-computer-control":{"command":"c","env":{"LLM_MODEL":"velho"}}}}"#).unwrap();
        std::fs::create_dir_all(paths.parked_file().parent().unwrap()).unwrap();
        std::fs::write(paths.parked_file(), br#"{"env":"invalid"}"#).unwrap();
        let jev = Map::from_iter([("LLM_MODEL".to_owned(), json!("novo"))]);
        assert!(sync_jev(&paths, &jev).is_err());
        assert!(!paths.old_llm_file().exists());
    }

    /// O env do Jev é pedido com a trava já tomada.
    #[test]
    fn jev_env_is_read_under_the_lock() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let lock = hangar_core::config_lock::lock_path(&paths.main_file());
        write_entry(&paths, &entry(), || {
            assert!(lock.is_dir(), "trava ausente ao ler o Jev");
            Ok(jev())
        })
        .unwrap();
        assert!(!lock.exists());
        assert!(std::fs::read_to_string(paths.main_file()).unwrap().contains("fixture-key"));
    }

    /// Pasta de trava que um `kill -9` deixou na guardada e no modelo antigo não segura ligar, desligar
    /// nem o repasse do Jev: esses arquivos só o Hangar trava, e a trava dele sai com o processo.
    #[test]
    fn a_leftover_lock_on_hangar_files_does_not_block_the_writers() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        std::fs::create_dir_all(paths.parked_file().parent().unwrap()).unwrap();
        for file in [paths.parked_file(), paths.old_llm_file()] {
            std::fs::create_dir(hangar_core::config_lock::lock_path(&file)).unwrap();
        }
        write_entry(&paths, &entry(), || Ok(jev())).unwrap();
        sync_jev(&paths, &Map::from_iter([("TYPESAFE_API_KEY".to_owned(), json!("outra"))])).unwrap();
        remove_entry(&paths).unwrap();
        assert!(paths.parked_file().is_file());
    }

    /// Falha no meio: o erro diz quais arquivos já foram gravados.
    #[test]
    fn write_entry_failure_midway_lists_what_was_written() {
        let home = tempfile::tempdir().unwrap();
        let paths = with_account(home.path());
        let account = home.path().join("acc/.claude.json");
        std::fs::write(paths.main_file(), b"{}").unwrap();
        std::fs::write(&account, br#"{"x":1}"#).unwrap();
        let swapped = account.clone();
        let error = race::with(
            &paths.main_file(),
            move || {
                std::fs::remove_file(&swapped).unwrap();
                std::fs::create_dir(&swapped).unwrap();
            },
            || write_entry(&paths, &entry(), || Ok(Map::new())),
        )
        .unwrap_err();
        assert_eq!(error.params["written"], json!([paths.main_file().to_string_lossy()]), "{}", error.params);
        assert!(std::fs::read_to_string(paths.main_file()).unwrap().contains(NAME));
    }

    #[test]
    fn remove_entry_failure_midway_lists_the_parked_and_written_files() {
        let home = tempfile::tempdir().unwrap();
        let paths = with_account(home.path());
        let account = home.path().join("acc/.claude.json");
        std::fs::write(paths.main_file(), active()).unwrap();
        std::fs::write(&account, active()).unwrap();
        let swapped = account.clone();
        let error = race::with(
            &paths.main_file(),
            move || {
                std::fs::remove_file(&swapped).unwrap();
                std::fs::create_dir(&swapped).unwrap();
            },
            || remove_entry(&paths),
        )
        .unwrap_err();
        let written = json!([paths.parked_file().to_string_lossy(), paths.main_file().to_string_lossy()]);
        assert_eq!(error.params["written"], written, "{}", error.params);
        assert!(!std::fs::read_to_string(paths.main_file()).unwrap().contains(NAME));
    }

    /// Escrita alheia no último instante antes de ligar: retida, nunca sobrescrita calada.
    #[test]
    fn write_entry_retains_an_external_last_moment_write() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        std::fs::write(paths.main_file(), b"{}").unwrap();
        let outside = paths.main_file();
        let error = race::with(
            &paths.main_file(),
            move || std::fs::write(outside, br#"{"external":true}"#).unwrap(),
            || write_entry(&paths, &entry(), || Ok(Map::new())),
        )
        .unwrap_err();
        let saved = recovered(home.path());
        assert!(error.msg.contains(saved.to_str().unwrap()), "{}", error.msg);
        assert_eq!(std::fs::read(saved).unwrap(), br#"{"external":true}"#);
    }

    /// Idem ao desligar: a guardada já gravada aparece no erro.
    #[test]
    fn remove_entry_retains_an_external_last_moment_write() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        std::fs::write(paths.main_file(), active()).unwrap();
        let outside = paths.main_file();
        let error = race::with(
            &paths.main_file(),
            move || std::fs::write(outside, br#"{"external":true}"#).unwrap(),
            || remove_entry(&paths),
        )
        .unwrap_err();
        let saved = recovered(home.path());
        assert!(error.msg.contains(saved.to_str().unwrap()), "{}", error.msg);
        assert_eq!(std::fs::read(saved).unwrap(), br#"{"external":true}"#);
        assert_eq!(error.params["written"], json!([paths.parked_file().to_string_lossy()]), "{}", error.params);
    }

    fn with_opencode(home: &Path, text: &str) -> PathBuf {
        let dir = home.join(".config/opencode");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("opencode.json");
        std::fs::write(&file, text).unwrap();
        file
    }

    fn opencode_json(file: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
    }

    /// O OpenCode ganha a entrada local com o mesmo comando e ambiente, preservando o resto do arquivo.
    #[test]
    fn opencode_gets_the_local_entry_and_keeps_its_own_settings() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let file = with_opencode(home.path(), r#"{"theme":"escuro","mcp":{"servers":{"outro":{"type":"local","command":["x"]}}}}"#);
        write_entry(&paths, &entry(), || Ok(jev())).unwrap();
        let data = opencode_json(&file);
        assert_eq!(data["theme"], "escuro");
        assert_eq!(data["mcp"]["servers"]["outro"]["command"], json!(["x"]));
        let server = &data["mcp"]["servers"][NAME];
        assert_eq!(server["type"], "local");
        assert_eq!(server["command"], json!(["/bin/hcu"]));
        assert_eq!(server["environment"]["HCC_AGENTS_DIR"], paths.targets_dir().to_string_lossy().as_ref());
        assert_eq!(server["environment"]["TYPESAFE_API_KEY"], "fixture-key");
        let before = std::fs::read(&file).unwrap();
        write_entry(&paths, &entry(), || Ok(jev())).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), before, "segunda gravação não mexe no arquivo");
        remove_entry(&paths).unwrap();
        let removed = opencode_json(&file);
        assert!(removed["mcp"]["servers"].get(NAME).is_none());
        assert_eq!(removed["mcp"]["servers"]["outro"]["command"], json!(["x"]));
        assert_eq!(removed["theme"], "escuro");
    }

    /// Sem OpenCode instalado (pasta de configuração ausente), nada é criado.
    #[test]
    fn opencode_is_not_created_for_a_machine_without_it() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        write_entry(&paths, &entry(), || Ok(jev())).unwrap();
        assert!(!home.path().join(".config/opencode").exists());
    }

    /// O repasse do Jev atualiza a entrada do OpenCode existente, sem criar uma que não existe.
    #[test]
    fn opencode_jev_sync_only_touches_an_existing_entry() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let file = with_opencode(home.path(), r#"{"mcp":{"servers":{"hangar-computer-control":{"type":"local","command":["/bin/hcu"],"environment":{"OUTRO":"fica","LLM_MODEL":"velho"}}}}}"#);
        let jev = Map::from_iter([("LLM_MODEL".to_owned(), json!("novo")), ("TYPESAFE_API_KEY".to_owned(), json!("k"))]);
        sync_jev(&paths, &jev).unwrap();
        let entry = &opencode_json(&file)["mcp"]["servers"][NAME];
        assert_eq!(entry["environment"], json!({"OUTRO":"fica","LLM_MODEL":"novo","TYPESAFE_API_KEY":"k"}));
        let next = with_opencode(home.path(), r#"{"mcp":{"servers":{}}}"#);
        sync_jev(&paths, &jev).unwrap();
        assert!(opencode_json(&next)["mcp"]["servers"].get(NAME).is_none());
    }

    /// Comentários JSONC: o Claude liga, o OpenCode fica como está, e o aviso não mostra a chave do Jev.
    #[test]
    fn opencode_with_comments_does_not_block_claude_and_hides_keys() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let original = "{\n  // meu\n  \"mcp\": {\"servers\": {}}\n}\n";
        let file = with_opencode(home.path(), original);
        let error = write_entry(&paths, &entry(), || Ok(jev())).unwrap_err();
        assert_eq!(error.code, "erro_computer_control_opencode_comments");
        assert!(error.msg.contains("hangar-computer-control"), "{}", error.msg);
        assert!(!error.msg.contains("fixture-key"), "chave vazou: {}", error.msg);
        assert!(error.msg.contains("\"HCC_AGENTS_DIR\":\""), "o caminho fica no trecho: {}", error.msg);
        assert!(!error.msg.contains("\"HCC_AGENTS_DIR\":\"***\""), "caminho mascarado: {}", error.msg);
        assert!(error.msg.contains("***"), "{}", error.msg);
        assert!(error.msg.contains("troque os `***` pelos valores reais"), "{}", error.msg);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        assert!(std::fs::read_to_string(paths.main_file()).unwrap().contains(NAME), "o Claude precisa ficar ligado");
        remove_entry(&paths).unwrap();
        assert!(!std::fs::read_to_string(paths.main_file()).unwrap().contains(NAME), "o Claude desliga mesmo com o OpenCode pulado");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    }

    /// Ligar preserva as variáveis e opções que a pessoa pôs na entrada do OpenCode.
    #[test]
    fn opencode_entry_merges_the_person_environment() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let file = with_opencode(home.path(), r#"{"mcp":{"servers":{"hangar-computer-control":{"type":"local","command":["/velho"],"environment":{"MEU":"fica","LLM_MODEL":"velho","HCC_AGENTS_DIR":"/velho"},"disabled":true}}}}"#);
        write_entry(&paths, &entry(), || Ok(Map::from_iter([("TYPESAFE_API_KEY".into(), json!("fixture-key")), ("LLM_MODEL".into(), json!("novo"))]))).unwrap();
        let data = opencode_json(&file);
        let server = &data["mcp"]["servers"][NAME];
        assert_eq!(server["command"], json!(["/bin/hcu"]));
        assert_eq!(server["environment"]["MEU"], "fica");
        assert_eq!(server["environment"]["HCC_AGENTS_DIR"], paths.targets_dir().to_string_lossy().as_ref());
        assert_eq!(server["environment"]["TYPESAFE_API_KEY"], "fixture-key");
        assert_eq!(server["environment"]["LLM_MODEL"], "novo");
        assert_eq!(server["disabled"], true);
    }

    /// OpenCode inválido não impede ligar nem desligar no Claude; o erro sai depois.
    #[test]
    fn opencode_invalid_json_does_not_block_claude_enable_or_disable() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let file = with_opencode(home.path(), "{ quebrado");
        let error = write_entry(&paths, &entry(), || Ok(jev())).unwrap_err();
        assert_eq!(error.code, "erro_computer_control_read");
        assert!(std::fs::read_to_string(paths.main_file()).unwrap().contains(NAME), "o Claude ligou");
        let error = remove_entry(&paths).unwrap_err();
        assert_eq!(error.code, "erro_computer_control_read");
        assert!(!std::fs::read_to_string(paths.main_file()).unwrap().contains(NAME), "o Claude desligou");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ quebrado");
    }

    /// OpenCode antigo não aceita `mcp.servers`: o Claude liga e o arquivo do OpenCode fica intocado.
    #[test]
    #[cfg(unix)]
    fn old_opencode_is_skipped_after_claude_is_enabled() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = bin.join("opencode");
        std::fs::write(&script, "#!/bin/sh\necho 'opencode v1.18.10'\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut paths = paths(home.path());
        paths.opencode_env = Some(std::collections::BTreeMap::from([("PATH".into(), bin.to_string_lossy().into_owned())]));
        let before = "{\"mcp\":{\"servers\":{}}}";
        let file = with_opencode(home.path(), before);
        let error = write_entry(&paths, &entry(), || Ok(jev())).unwrap_err();
        assert_eq!(error.code, "erro_computer_control_opencode_version");
        assert!(std::fs::read_to_string(paths.main_file()).unwrap().contains(NAME), "o Claude ligou");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    }

    /// O OpenCode não ganha acentos escapados quando o Hangar reescreve o arquivo.
    #[test]
    fn opencode_keeps_utf8_text() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let file = with_opencode(home.path(), "{\"tema\":\"ação\",\"mcp\":{\"servers\":{}}}");
        write_entry(&paths, &entry(), || Ok(jev())).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("ação") && !text.contains("\\u00e7"), "{text}");
    }

    /// As travas dos `.claude.json` saem antes do OpenCode; as do Hangar seguem segurando a rodada.
    #[test]
    fn claude_lock_is_free_during_opencode_step() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let file = with_opencode(home.path(), "{\"mcp\":{\"servers\":{}}}");
        let (main, parked) = (paths.main_file(), paths.parked_file());
        let claude_free = Arc::new(AtomicBool::new(false));
        let hangar_held = Arc::new(AtomicBool::new(false));
        let (free_flag, held_flag) = (claude_free.clone(), hangar_held.clone());
        let result = race::with(&file, move || {
            free_flag.store(hangar_core::config_lock::lock_config_within(&main, std::time::Duration::ZERO).is_ok(), Ordering::SeqCst);
            held_flag.store(hangar_core::config_lock::lock_owned_within(&parked, std::time::Duration::ZERO).is_err(), Ordering::SeqCst);
        }, || write_entry(&paths, &entry(), || Ok(jev())));
        result.unwrap();
        assert!(claude_free.load(Ordering::SeqCst), "o Claude Code não pode esperar pelo OpenCode");
        assert!(hangar_held.load(Ordering::SeqCst), "a trava do Hangar precisa segurar a rodada");
    }

    /// Comentários no registro automático não viram erro no diário.
    #[test]
    fn opencode_auto_ignores_comments_without_error() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let file = with_opencode(home.path(), "{\n  // meu\n  \"mcp\": {\"servers\": {}}\n}\n");
        let before = std::fs::read(&file).unwrap();
        let binary = paths.binary().to_string_lossy().into_owned();
        assert!(!sync_opencode_auto(&paths, &binary, &jev()).unwrap());
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }

    /// O registro automático deixa intacta a entrada que já usa o binário e não repõe removida à mão.
    #[test]
    fn opencode_auto_registration_keeps_the_package_entry_and_respects_removal() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        let binary = paths.binary().to_string_lossy().into_owned();
        let own = json!({"type": "local", "command": [binary], "environment": {"MEU": "fica"}, "disabled": true});
        let file = with_opencode(home.path(), &json!({"mcp": {"servers": {NAME: own}}}).to_string());
        let before = std::fs::read(&file).unwrap();
        assert!(!sync_opencode_auto(&paths, &binary, &Map::from_iter([("HCC_AGENTS_DIR".into(), json!("/outro"))])).unwrap());
        assert_eq!(std::fs::read(&file).unwrap(), before, "não sobrescreve entrada do pacote");
        assert!(opencode_marker(&paths).is_file());
        std::fs::write(&file, "{\"mcp\":{\"servers\":{}}}").unwrap();
        let removed = std::fs::read(&file).unwrap();
        assert!(!sync_opencode_auto(&paths, &binary, &Map::new()).unwrap());
        assert_eq!(std::fs::read(&file).unwrap(), removed, "remoção à mão continua fora");
    }

    /// O registro sozinho grava a entrada no OpenCode e não regrava na passada seguinte.
    #[test]
    #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
    fn register_syncs_opencode_and_stays_idempotent() {
        let home = tempfile::tempdir().unwrap();
        let paths = with_account(home.path());
        std::fs::create_dir_all(home.path().join(".config/opencode")).unwrap();
        let file = home.path().join(".config/opencode/opencode.json");
        std::fs::write(&file, "{\"mcp\":{\"servers\":{}}}").unwrap();
        std::fs::create_dir_all(paths.targets_dir()).unwrap();
        std::fs::write(paths.binary(), b"\x7fELF").unwrap();
        std::fs::write(paths.install_json(), br#"{"tag":"v2.0.0"}"#).unwrap();
        std::fs::write(paths.targets_dir().join("a-agent.json"), "{}").unwrap();
        let first = crate::register::try_register(&paths, || false, || Ok(jev())).unwrap();
        assert_eq!(first, crate::Registered::Written);
        let entry = &opencode_json(&file)["mcp"]["servers"][NAME];
        assert_eq!(entry["type"], "local");
        assert_eq!(entry["command"], json!([paths.binary().to_string_lossy()]));
        let before = std::fs::read(&file).unwrap();
        assert_eq!(crate::register::try_register(&paths, || false, || Ok(jev())).unwrap(), crate::Registered::Unchanged);
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }

    /// O surrogate solto que o Claude Code grava volta igual depois da troca da entrada.
    #[test]
    fn lone_surrogate_is_written_back() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths(home.path());
        std::fs::write(paths.main_file(), r#"{"a": "x\ud800y"}"#).unwrap();
        let entry = Entry { command: "/bin/hcu".into(), agent_config: String::new() };
        write_entry(&paths, &entry, || Ok(Map::new())).unwrap();
        let text = std::fs::read_to_string(paths.main_file()).unwrap();
        assert!(text.contains(r#""a": "x\ud800y""#), "{text}");
        assert!(text.contains(NAME), "{text}");
    }
}
