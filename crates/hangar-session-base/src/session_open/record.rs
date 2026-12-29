//! Registro do spec: `~/.hangar/session-specs/<key>.json`, um por sessão, gravado só pelo Rust
//! (tmp + troca). Pela `key` e não pelo nome porque o rename (ainda do Python,
//! `runtime_coordinator.py`) troca o nome e não conhece este arquivo: o `name` gravado é o de quando
//! a sessão nasceu, e quem reabre toma o nome atual da lista.
//!
//! Os sidecars de hoje (`claude-headless/`, `codex-sessions/`) seguem com todos os campos nesta
//! entrega, para um revert não reabrir sessão em modo errado. O `hangar-codex-tui` lê e grava
//! `permission_mode` no sidecar Codex (`scripts/hangar-codex-tui`, relançar e retomar importado):
//! por isso o modo do Codex continua morando lá, e `from_sidecars` o lê de lá para as sessões que
//! nasceram antes do registro.
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde_json::Value;

use hangar_session_open_policy::{Account, AccountSource, AgentProvider, BenchEnv, PermissionMode, SPEC_VERSION, ServiceTier, SessionSpec, Surface};

pub fn dir(home: &Path) -> PathBuf { home.join(".hangar").join("session-specs") }

/// A `key` vira nome de arquivo: só o formato que o Hangar gera (hex de 32).
pub fn path(home: &Path, key: &str) -> io::Result<PathBuf> {
    // Só minúsculas: disco que não distingue maiúsculas (macOS, Windows) acharia o registro de outra chave.
    if key.len() != 32 || !key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "chave de sessão fora do formato"));
    }
    Ok(dir(home).join(format!("{key}.json")))
}

/// O interruptor do continuar sozinho e a descrição têm um escritor só cada, a rota do dono: quem regrava o
/// registro a partir de um spec lido antes dela (reabertura, troca de conta) conserva o valor do disco.
static WRITING: Mutex<()> = Mutex::new(());

pub fn write(home: &Path, spec: &SessionSpec) -> io::Result<()> {
    let path = path(home, &spec.key)?;
    if !path.try_exists()? {
        hangar_memory::origins::remember_project(&home.join(".hangar"), &spec.key, Path::new(&spec.cwd));
    }
    // O Arquivo reabre a mesma conversa com outra chave, inclusive depois de desligar a beta.
    remember_privacy(home, &spec.key, spec.conversation.as_deref())?;
    let main = if spec.worktree.is_none() { hangar_workspace::worktrees::linked_main(&spec.cwd) } else { Ok(None) };
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let recorded = read(home, &spec.key).unwrap_or_else(|error| {
        // Sem a releitura, o que só o disco guarda (descrição, continuar sozinho) sai com o spec recebido.
        tracing::warn!(code = "session_spec_reread_failed", key = %spec.key, %error, "registro da sessão ilegível ao regravar");
        None
    });
    let mut spec = spec.clone();
    // O spec remontado (troca de agente, sidecar) não sabe da tarefa agendada que abriu a sessão.
    if spec.scheduled_task.is_none() { spec.scheduled_task = recorded.as_ref().and_then(|r| r.scheduled_task.clone()); }
    // Quem leu antes do fechamento não sabe da conversa que ele gravou (`write_task_conversation`). A troca de agente, que muda
    // o provedor, a limpa de propósito.
    if spec.conversation.is_none() && spec.scheduled_task.is_some() {
        spec.conversation = recorded.as_ref().filter(|r| r.provider == spec.provider).and_then(|r| r.conversation.clone());
    }
    // Com a worktree já apagada, ou o git dela ilegível agora, vale a origem gravada enquanto ela existia; outra pasta no
    // mesmo caminho não a herda.
    spec.cwd_origin = match main {
        Ok(Some(main)) => Some(main),
        Ok(None) if Path::new(&spec.cwd).exists() => None,
        _ => match &recorded {
            Some(recorded) => recorded.cwd_origin.clone().filter(|_| recorded.cwd == spec.cwd),
            None => spec.cwd_origin,
        },
    };
    match recorded {
        Some(recorded) if recorded.auto_continue_off != spec.auto_continue_off || recorded.description != spec.description
            || recorded.description_auto_done != spec.description_auto_done => {
            let description_suggestion = if recorded.description.is_some() || recorded.description_auto_done {
                None
            } else {
                spec.description_suggestion.clone()
            };
            write_at(home, &path, &SessionSpec { auto_continue_off: recorded.auto_continue_off, description: recorded.description,
                description_auto_done: recorded.description_auto_done, description_suggestion, ..spec })
        }
        _ => write_at(home, &path, &spec),
    }
}

/// A rota da descrição, com o texto já normalizado. `false`: a sessão não tem registro (chave fora do formato
/// ou registro ausente).
pub fn write_description(home: &Path, key: &str, description: Option<&str>) -> io::Result<bool> {
    let path = match path(home, key) {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => return Ok(false),
        other => other?,
    };
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut spec) = read(home, key)? else { return Ok(false) };
    if spec.description.as_deref() != description || !spec.description_auto_done || spec.description_suggestion.is_some() {
        spec.description = description.map(str::to_owned);
        spec.description_auto_done = true;
        spec.description_suggestion = None;
        write_at(home, &path, &spec)?;
    }
    Ok(true)
}

/// Preenchimento automático da descrição: grava só se a sessão ainda não tem descrição nem decisão do dono
/// (escrita ou limpeza anterior). `true` quando gravou.
pub fn write_auto_description(home: &Path, key: &str, description: &str) -> io::Result<bool> {
    let path = match path(home, key) {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => return Ok(false),
        other => other?,
    };
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut spec) = read(home, key)? else { return Ok(false) };
    if spec.description.is_some() || spec.description_auto_done {
        return Ok(false);
    }
    spec.description = Some(description.to_owned());
    spec.description_auto_done = true;
    spec.description_suggestion = None;
    write_at(home, &path, &spec)?;
    Ok(true)
}

/// A rota do interruptor. `false`: a sessão não tem registro (chave fora do formato, de pane antigo, inclusive).
pub fn write_auto_continue(home: &Path, key: &str, off: bool) -> io::Result<bool> {
    let path = match path(home, key) {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => return Ok(false),
        other => other?,
    };
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut spec) = read(home, key)? else { return Ok(false) };
    if spec.auto_continue_off != off {
        spec.auto_continue_off = off;
        write_at(home, &path, &spec)?;
    }
    Ok(true)
}

/// A conversa de quem uma tarefa agendada abriu sem ela no registro. `true` quando gravou: a já gravada fica, e a
/// sessão que não é de tarefa não a recebe.
pub fn write_task_conversation(home: &Path, key: &str, conversation: &str) -> io::Result<bool> {
    let path = match path(home, key) {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => return Ok(false),
        other => other?,
    };
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut spec) = read(home, key)?.filter(|spec| spec.scheduled_task.is_some() && spec.conversation.is_none()) else { return Ok(false) };
    spec.conversation = Some(conversation.to_owned());
    write_at(home, &path, &spec)?;
    Ok(true)
}

/// Os registros legíveis da pasta; o ilegível fica de fora.
pub fn all(home: &Path) -> Vec<SessionSpec> {
    std::fs::read_dir(dir(home)).into_iter().flatten().flatten().filter_map(|entry| {
        let path = entry.path();
        if path.extension()?.to_str()? != "json" { return None; }
        read(home, path.file_stem()?.to_str()?).ok().flatten()
    }).collect()
}

/// Sessão aberta antes de `worktree.origin` ou de `cwd_origin`: com a worktree ainda no disco, a origem sai do
/// git dela e fica gravada para quando ela for apagada. Devolve quantas ganharam a origem.
pub fn fill_worktree_origins(home: &Path) -> usize {
    let missing = |spec: &SessionSpec| spec.worktree.as_ref().map_or(spec.cwd_origin.is_none(), |w| w.origin.is_none());
    let mut filled = 0;
    for spec in all(home).into_iter().filter(missing) {
        let tree = spec.worktree.as_ref().and_then(|w| w.path.as_ref()).unwrap_or(&spec.cwd);
        if !Path::new(tree).is_dir() { continue; }
        let main = if spec.worktree.is_some() {
            Some(hangar_workspace::worktrees::main_repo_of(tree)).filter(|main| main != tree)
        } else {
            hangar_workspace::worktrees::linked_main(tree).ok().flatten()
        };
        let Some(main) = main else { continue };
        // A trava só na gravação, relendo: a varredura não segura as outras escritas do registro.
        let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        let written = path(home, &spec.key).and_then(|path| {
            let Some(mut current) = read(home, &spec.key)?.filter(|now| missing(now) && now.cwd == spec.cwd) else { return Ok(false) };
            match current.worktree.as_mut() {
                Some(worktree) => worktree.origin = Some(main),
                None => current.cwd_origin = Some(main),
            }
            write_at(home, &path, &current).map(|()| true)
        });
        match written {
            Ok(true) => filled += 1,
            Ok(false) => {},
            Err(error) => tracing::warn!(code = "worktree_origin_unwritten", key = %spec.key, %error, "origem da worktree não gravada no registro"),
        }
    }
    filled
}

/// A sessão vai subir em `cwd`, que existe: a origem gravada que o git desmente é trocada ou apagada. Leitura do git que
/// falhou não desmente nada.
pub(crate) fn recheck_origin(home: &Path, key: &str, cwd: &str) {
    let stale = |spec: &SessionSpec| spec.worktree.is_none() && spec.cwd == cwd && spec.cwd_origin.is_some();
    if !read(home, key).ok().flatten().is_some_and(|spec| stale(&spec)) { return; }
    let Ok(main) = hangar_workspace::worktrees::linked_main(cwd) else { return };
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let written = path(home, key).and_then(|path| match read(home, key)?.filter(|now| stale(now) && now.cwd_origin != main) {
        Some(spec) => write_at(home, &path, &SessionSpec { cwd_origin: main, ..spec }),
        None => Ok(()),
    });
    if let Err(error) = written {
        tracing::warn!(code = "worktree_origin_unwritten", key, %error, "origem da worktree não gravada no registro");
    }
}

pub fn confirm_binding(home: &Path, spec: &SessionSpec) -> io::Result<()> {
    if let Some(conversation) = &spec.conversation { save_binding_history(home, spec, conversation)?; }
    Ok(())
}

fn write_at(home: &Path, path: &Path, spec: &SessionSpec) -> io::Result<()> {
    std::fs::create_dir_all(dir(home))?;
    hangar_core::fs::atomic_write(path, &serde_json::to_vec_pretty(spec)?)
}

/// A troca de conta em curso: o spec de destino, gravado antes de a conversa mudar de conta e apagado quando
/// a vida nova está de pé e registrada. Sobrando na subida, a troca parou no meio. Fora do `*.json`: quem
/// varre os registros não o confunde com um.
pub fn switching_path(home: &Path, key: &str) -> io::Result<PathBuf> {
    path(home, key).map(|p| p.with_extension("switching"))
}

pub fn write_switching(home: &Path, spec: &SessionSpec) -> io::Result<()> { write_at(home, &switching_path(home, &spec.key)?, spec) }

/// A abertura que não nasceu tira o registro que gravou. Só o arquivo: os índices em memória saem em
/// `session_open::remove_record`, do servidor.
pub fn remove(home: &Path, key: &str) -> io::Result<()> {
    match std::fs::remove_file(path(home, key)?) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Os registros da conversa, do mais recente ao mais antigo: o de uma chave fechada fica, e o Arquivo reabre a mesma
/// conversa com outra. O ilegível é erro quando cita a conversa: sem ele, uma restrição dela sumiria calada.
pub fn of_conversation(home: &Path, conversation: &str) -> io::Result<Vec<SessionSpec>> {
    let entries = match std::fs::read_dir(dir(home)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let mut specs = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|x| x != "json") { continue; }
        let Some(key) = path.file_stem().and_then(|stem| stem.to_str()) else { continue };
        match read(home, key) {
            Ok(spec) => specs.extend(spec.filter(|spec| spec.conversation.as_deref() == Some(conversation))),
            // Nome fora do formato não é registro de sessão.
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => {}
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                let bytes = hangar_core::fs::read_replaced(&path)?;
                if String::from_utf8_lossy(&bytes).contains(conversation) { return Err(unread(key, error)); }
            }
            Err(error) => return Err(unread(key, error)),
        }
    }
    specs.sort_by(|a, b| b.created_at.total_cmp(&a.created_at));
    Ok(specs)
}

fn unread(key: &str, error: io::Error) -> io::Error {
    tracing::warn!(code = "session_spec_unread", key, %error, "registro de sessão ilegível ao procurar a conversa");
    error
}

/// O modo com que a conversa nasceu, fora de `plan` (que não diz a classe), no registro mais recente dela.
pub fn launch_mode(home: &Path, conversation: &str) -> Option<String> {
    all(home).into_iter()
        .filter(|spec| spec.conversation.as_deref() == Some(conversation) && spec.permission_mode.is_some_and(|mode| mode != PermissionMode::Plan))
        .max_by(|a, b| a.created_at.total_cmp(&b.created_at))
        .and_then(|spec| spec.permission_mode).map(|mode| mode.name().to_owned())
}

fn binding_history_path(home: &Path, conversation: &str) -> Option<PathBuf> {
    hangar_archive_resume::UUID.is_match(conversation).then(|| dir(home).join("conversations").join(format!("{conversation}.json")))
}

/// Kimi e Antigravity podem informar a conversa só depois da publicação do spec.
pub fn remember_privacy(home: &Path, key: &str, sid: Option<&str>) -> io::Result<()> {
    let Some(sid) = sid else { return Ok(()) };
    hangar_memory::privacy::bind(&home.join(".hangar"), hangar_memory::privacy::Identity {
        name: "", life: "", key: Some(key), sid: Some(sid),
    }).map_err(io::Error::other)
}

pub fn remember_claude_binding(home: &Path, key: &str, conversation: &str) -> io::Result<()> {
    let Some(spec) = (match read(home, key) {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => None,
        other => other?,
    }) else { return Ok(()) };
    remember_privacy(home, &spec.key, Some(conversation))?;
    if let Some(previous) = &spec.conversation { save_binding_history(home, &spec, previous)?; }
    save_binding_history(home, &spec, conversation)
}

fn save_binding_history(home: &Path, spec: &SessionSpec, conversation: &str) -> io::Result<()> {
    if spec.provider != AgentProvider::Claude { return Ok(()); }
    let bound = matches!(spec.account, Account::Engine { binding: Some(_), .. });
    let Some(path) = binding_history_path(home, conversation) else {
        if bound { return Err(io::Error::new(io::ErrorKind::InvalidInput, "identificador de conversa inválido")); }
        return Ok(());
    };
    if !bound && !path.exists() { return Ok(()); }
    let mut snapshot = spec.clone();
    snapshot.conversation = Some(conversation.to_owned());
    std::fs::create_dir_all(path.parent().unwrap())?;
    write_at(home, &path, &snapshot)
}

pub fn archived_claude(home: &Path, conversation: &str) -> Option<SessionSpec> {
    let active_record = all(home).into_iter()
        .filter(|spec| spec.provider == AgentProvider::Claude && spec.conversation.as_deref() == Some(conversation))
        .max_by(|a, b| a.created_at.total_cmp(&b.created_at));
    active_record.or_else(|| serde_json::from_slice(&std::fs::read(binding_history_path(home, conversation)?).ok()?).ok())
}

/// `Ok(None)` só quando não existe; arquivo ilegível ou de outra versão é erro, nunca um spec inventado.
pub fn read(home: &Path, key: &str) -> io::Result<Option<SessionSpec>> {
    let bytes = match hangar_core::fs::read_replaced(&path(home, key)?) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let spec: SessionSpec = serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if spec.version != SPEC_VERSION {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("registro de versão {}", spec.version)));
    }
    Ok(Some(spec))
}

/// O registro da sessão viva `name`, com o nome de agora: a chave já é a dela, e o gravado pode ser de antes de renomear.
pub fn read_as(home: &Path, key: &str, name: &str) -> io::Result<Option<SessionSpec>> {
    Ok(read(home, key)?.map(|spec| SessionSpec { name: name.into(), ..spec }))
}

/// O nome novo no registro, sem mexer no resto. `false`: a sessão não tem registro (chave fora do formato inclusive).
pub fn rename(home: &Path, key: &str, name: &str) -> io::Result<bool> {
    let path = match path(home, key) {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => return Ok(false),
        other => other?,
    };
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let bytes = match hangar_core::fs::read_replaced(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    let mut spec: Value = serde_json::from_slice(&bytes).ok().filter(Value::is_object)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "registro da sessão ilegível"))?;
    spec["name"] = name.into();
    hangar_core::fs::atomic_write(&path, &serde_json::to_vec_pretty(&spec)?)?;
    Ok(true)
}

/// O spec que vale para reabrir a sessão viva `name`: o registro dela (pela `key` do sidecar), senão
/// o montado do sidecar. No Codex o modo que o `hangar-codex-tui` gravou por último no sidecar (só
/// valor válido) vence o da criação: o estado observado vale, como no Claude.
pub fn live(home: &Path, name: &str) -> io::Result<Option<SessionSpec>> {
    let Some(sidecar) = from_sidecars(home, name)? else { return Ok(None) };
    let Some(mut spec) = read(home, &sidecar.key)? else { return Ok(Some(sidecar)) };
    if spec.provider == AgentProvider::Codex && sidecar.permission_mode.is_some() {
        spec.permission_mode = sidecar.permission_mode;
    }
    spec.name = sidecar.name;
    Ok(Some(spec))
}

fn text(meta: &Value, key: &str) -> Option<String> { meta[key].as_str().filter(|s| !s.is_empty()).map(str::to_owned) }

/// O spec que relança o Claude sem terminal: o sidecar manda no que ele guarda (o modo, o modelo e o
/// esforço que a CLI mudou sozinha; a conta trocada), e o registro da `key` traz o que só ele tem
/// (escolhas de plugins e skills, worktree, criadora, de onde veio a conta).
pub fn claude_live(home: &Path, meta: &Value, name: &str) -> io::Result<SessionSpec> {
    let mut spec = claude_from_meta(meta, name, 0.0)?;
    // Chave de outro formato (`terminal_<hash>`, herdada da troca de modo) nunca teve registro.
    let recorded = match read(home, &spec.key) {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => None,
        other => other?,
    };
    let Some(recorded) = recorded else { return Ok(spec) };
    if let (Account::Engine { name, context_window_unknown, .. }, Account::Engine { name: was, context_window_unknown: unknown, .. })
        = (&mut spec.account, &recorded.account) && name == was && meta["context_window"].is_null() {
        *context_window_unknown = *unknown;
    }
    spec.customizations = recorded.customizations;
    spec.worktree = recorded.worktree;
    spec.creator = recorded.creator;
    spec.account_source = recorded.account_source;
    spec.created_at = recorded.created_at;
    (spec.name_auto, spec.rename_suggestion, spec.rename_weak_at, spec.rename_dismissed) =
        (recorded.name_auto, recorded.rename_suggestion, recorded.rename_weak_at, recorded.rename_dismissed);
    (spec.description, spec.description_suggestion, spec.description_auto_done) =
        (recorded.description, recorded.description_suggestion, recorded.description_auto_done);
    spec.auto_continue_off = recorded.auto_continue_off;
    spec.bench_env = recorded.bench_env;
    spec.bench_isolation = recorded.bench_isolation;
    Ok(spec)
}

/// Spec de uma sessão Claude sem terminal montado do sidecar dela; o sidecar sem `key` ou sem `cwd` é erro.
pub fn claude_from_meta(meta: &Value, name: &str, created_at: f64) -> io::Result<SessionSpec> {
    let missing = |field: &str| io::Error::new(io::ErrorKind::InvalidData, format!("sidecar de {name} sem {field}"));
    let cwd = text(meta, "cwd").ok_or_else(|| missing("cwd"))?;
    let key = text(meta, "key").ok_or_else(|| missing("key"))?;
    let config_dir = text(meta, "config_dir");
    let account = match text(meta, "engine") {
        Some(name) => Account::Engine { name, account: text(meta, "engine_account"), binding: text(meta, "engine_binding"), config_dir,
            context_window: meta["context_window"].as_u64(), context_window_unknown: false },
        None => config_dir.map_or(Account::Default, |config_dir| Account::Claude { config_dir }),
    };
    let tier = meta["service_tier"].as_str().and_then(|t| serde_json::from_value::<ServiceTier>(Value::from(t)).ok());
    let bench_env = BenchEnv::of_meta(meta);
    Ok(SessionSpec {
        version: SPEC_VERSION, key, name: text(meta, "name").unwrap_or_else(|| name.into()),
        cwd, provider: AgentProvider::Claude, surface: Surface::Headless, account,
        account_source: AccountSource::Explicit, model: text(meta, "model"), effort: text(meta, "effort"), service_tier: tier,
        permission_mode: text(meta, "permission_mode").as_deref().and_then(PermissionMode::claude),
        // A seleção de plugins e skills mora no registro de customizações do Rust, pelo id da conversa.
        subagent_model: text(meta, "subagent_model"), customizations: None, jev: meta["jev"] == true,
        code_mode: meta["code_mode"] == true,
        read_only: meta["read_only"] == true, worktree: None, creator: None, created_at,
        conversation: text(meta, "session_id"),
        name_auto: None, rename_suggestion: None, rename_weak_at: None, rename_dismissed: false, cwd_origin: None,
        description: None, description_suggestion: None, description_auto_done: false,
        // O sidecar guarda o settings da conversa: a sessão sem hooks continua sem hooks reconstruída por ele.
        hooks_off: meta["claude_settings"]["disableAllHooks"] == true,
        // A bancada não continua sozinha, também remontada do sidecar sem registro.
        auto_continue_off: bench_env.is_some(),
        scheduled_task: None,
        bench_env,
        bench_isolation: isolation_of(meta)?,
    })
}

/// Spec de uma sessão viva que nasceu antes do registro, montado do sidecar dela. A conta gravada
/// vale como escolhida (reabrir nunca a troca pela cota). Claude com terminal, Pi, omp, Kimi, Antigravity e o
/// sidecar sem `key` (Codex com terminal, CDX-9) não dão spec: `None`.
/// Sidecar ilegível, que não é objeto ou sem `cwd` é erro, nunca "sessão sem sidecar".
pub fn from_sidecars(home: &Path, name: &str) -> io::Result<Option<SessionSpec>> {
    let safe = crate::list::discover_other::sanitize_session_name(name);
    let hangar = home.join(".hangar");
    let read = |path: &Path| crate::runtime::codex_sidecar::read(path).map(|meta| meta.map(Value::Object));
    let cwd = |meta: &Value| text(meta, "cwd").ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("sidecar de {name} sem cwd")));
    let created = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs_f64());
    let tier = |meta: &Value| meta["service_tier"].as_str().and_then(|t| serde_json::from_value::<ServiceTier>(Value::from(t)).ok());
    let claude_path = hangar.join("claude-headless").join(format!("{safe}.json"));
    if let Some(meta) = read(&claude_path)? {
        cwd(&meta)?;
        if text(&meta, "key").is_none() { return Ok(None) }
        return claude_from_meta(&meta, name, created(&claude_path)).map(Some);
    }
    let codex_path = crate::runtime::codex_sidecar::path(&crate::runtime::codex_sidecar::dir(home), name);
    let Some(meta) = read(&codex_path)? else { return Ok(None) };
    let cwd = cwd(&meta)?;
    let Some(key) = text(&meta, "key") else { return Ok(None) };
    let bench_env = BenchEnv::of_meta(&meta);
    Ok(Some(SessionSpec {
        version: SPEC_VERSION, key, name: text(&meta, "name").unwrap_or_else(|| name.into()),
        cwd, provider: AgentProvider::Codex,
        surface: if meta["headless"] == true { Surface::Headless } else { Surface::Terminal },
        account: Account::Codex { account_id: text(&meta, "codex_account").unwrap_or_else(|| "default".into()) },
        account_source: AccountSource::Explicit, model: text(&meta, "model"), effort: text(&meta, "effort"), service_tier: tier(&meta),
        // Modo gravado fora da lista fica ausente: quem reabre recusa em vez de abrir em Full Access.
        permission_mode: text(&meta, "permission_mode").as_deref().and_then(PermissionMode::codex),
        subagent_model: None, customizations: None, jev: meta["jev"] == true, code_mode: false, read_only: meta["read_only"] == true,
        worktree: None, creator: None, created_at: created(&codex_path), conversation: text(&meta, "thread_id"),
        name_auto: None, rename_suggestion: None, rename_weak_at: None, rename_dismissed: false, cwd_origin: None,
        description: None, description_suggestion: None, description_auto_done: false, hooks_off: false,
        // A bancada não continua sozinha, também remontada do sidecar sem registro.
        auto_continue_off: bench_env.is_some(),
        scheduled_task: None,
        bench_env,
        bench_isolation: isolation_of(&meta)?,
    }))
}

/// O envelope de leitura da bancada gravado no sidecar. Ilegível é erro: o spec sem ele regravaria o sidecar, e a
/// sessão subiria sem o envelope pedido.
pub fn isolation_of(meta: &Value) -> io::Result<Option<Box<hangar_bench_isolation::Request>>> {
    match meta.get("bench_isolation") {
        None | Some(Value::Null) => Ok(None),
        Some(raw) => serde_json::from_value(raw.clone()).map(|isolation| Some(Box::new(isolation)))
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("bench_isolation ilegível no sidecar: {error}"))),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn clearing_a_conversation_keeps_the_engine_binding_in_both_archive_entries() {
        use super::*;
        let home = tempfile::tempdir().unwrap();
        let prior = "00000000-0000-4000-8000-000000000001";
        let next = "00000000-0000-4000-8000-000000000002";
        let mut spec = claude_from_meta(&serde_json::json!({"key":"a".repeat(32),"cwd":"/work","session_id":prior,
            "engine":"gpt-pro","engine_account":"default","engine_binding":"pro-identity"}), "chat", 10.0).unwrap();
        write(home.path(), &spec).unwrap();
        remember_claude_binding(home.path(), &spec.key, next).unwrap();
        assert_eq!(archived_claude(home.path(), next).unwrap().account, spec.account);
        assert_eq!(archived_claude(home.path(), prior).unwrap().account, spec.account);
        spec.conversation = Some(next.into());
        spec.account = Account::Default;
        write(home.path(), &spec).unwrap();
        assert_eq!(archived_claude(home.path(), next).unwrap().account, Account::Default);
        assert!(matches!(archived_claude(home.path(), prior).unwrap().account, Account::Engine { binding: Some(_), .. }));
    }

    #[test]
    fn unconfirmed_launch_does_not_leave_a_binding_in_the_archive() {
        use super::*;
        let home = tempfile::tempdir().unwrap();
        let sid = "00000000-0000-4000-8000-000000000003";
        let spec = claude_from_meta(&serde_json::json!({"key":"b".repeat(32),"cwd":"/work","session_id":sid,
            "engine":"gpt-pro","engine_account":"default","engine_binding":"pro-identity"}), "chat", 10.0).unwrap();
        write(home.path(), &spec).unwrap();
        remove(home.path(), &spec.key).unwrap();
        assert!(archived_claude(home.path(), sid).is_none());
        confirm_binding(home.path(), &spec).unwrap();
        assert_eq!(archived_claude(home.path(), sid).unwrap().account, spec.account);
    }

    /// Sem registro, o spec remontado do sidecar (Claude e Codex) desliga o continuar sozinho da bancada.
    #[test]
    fn a_bench_session_without_a_record_does_not_continue_alone() {
        use super::*;
        use serde_json::json;
        let home = tempfile::tempdir().unwrap();
        let claude_dir = home.path().join(".hangar").join("claude-headless");
        let codex_dir = crate::runtime::codex_sidecar::dir(home.path());
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::create_dir_all(&codex_dir).unwrap();
        for (bench, expected) in [(Some("clean"), Some(BenchEnv::Clean)), (Some("user"), Some(BenchEnv::User)),
            (Some("user_no_memory"), Some(BenchEnv::UserNoMemory)), (None, None)] {
            let mut claude = json!({"name": "bc", "key": "e".repeat(32), "cwd": "/work", "session_id": "00000000-0000-4000-8000-000000000004"});
            let mut codex = json!({"name": "bx", "key": "f".repeat(32), "cwd": "/work", "headless": true, "thread_id": "t1"});
            if let Some(bench) = bench { claude["bench_env"] = json!(bench); codex["bench_env"] = json!(bench); }
            let from_meta = claude_from_meta(&claude, "bc", 0.0).unwrap();
            assert_eq!((from_meta.bench_env, from_meta.auto_continue_off), (expected, expected.is_some()), "claude_from_meta {bench:?}");
            std::fs::write(claude_dir.join("bc.json"), claude.to_string()).unwrap();
            std::fs::write(crate::runtime::codex_sidecar::path(&codex_dir, "bx"), codex.to_string()).unwrap();
            for name in ["bc", "bx"] {
                let spec = from_sidecars(home.path(), name).unwrap().unwrap();
                assert_eq!((spec.bench_env, spec.auto_continue_off), (expected, expected.is_some()), "from_sidecars {name} {bench:?}");
            }
            let live = claude_live(home.path(), &claude, "bc").unwrap();
            assert_eq!((live.bench_env, live.auto_continue_off), (expected, expected.is_some()), "claude_live sem registro {bench:?}");
        }
    }

    #[test]
    fn only_a_task_session_without_a_conversation_receives_it_later() {
        use super::*;
        let home = tempfile::tempdir().unwrap();
        let sid = "00000000-0000-4000-8000-000000000005";
        let mut spec = claude_from_meta(&serde_json::json!({"key": "d".repeat(32), "cwd": "/work", "session_id": sid}), "chat", 10.0).unwrap();
        spec.conversation = None;
        write(home.path(), &spec).unwrap();
        assert!(!write_task_conversation(home.path(), &spec.key, "c1").unwrap(), "sessão do dono não muda");
        spec.scheduled_task = Some("t1".into());
        write(home.path(), &spec).unwrap();
        assert!(write_task_conversation(home.path(), &spec.key, "c1").unwrap());
        assert!(!write_task_conversation(home.path(), &spec.key, "c2").unwrap());
        assert_eq!(read(home.path(), &spec.key).unwrap().unwrap().conversation.as_deref(), Some("c1"));
        assert!(!write_task_conversation(home.path(), "fora-do-formato", "c1").unwrap());
        // A sugestão de nome leu o registro antes do fechamento e grava depois.
        let recorded = || read(home.path(), &spec.key).unwrap().unwrap();
        write(home.path(), &SessionSpec { rename_suggestion: Some("video".into()), ..spec.clone() }).unwrap();
        assert_eq!((recorded().conversation.as_deref(), recorded().rename_suggestion.as_deref()), (Some("c1"), Some("video")));
        write(home.path(), &SessionSpec { provider: AgentProvider::Kimi, ..spec.clone() }).unwrap();
        assert_eq!(recorded().conversation, None, "a troca de agente começa outra conversa");
    }

    /// SO4: o Arquivo reabre a mesma conversa com chave nova e o spec antigo fica: vale o mais recente.
    #[test]
    fn the_launch_mode_is_the_one_of_the_latest_spec_of_the_conversation() {
        let home = tempfile::tempdir().unwrap();
        let dir = super::dir(home.path());
        std::fs::create_dir_all(&dir).unwrap();
        // Vários antigos: a ordem da leitura do diretório não decide.
        let mut specs: Vec<(String, &str, f64)> = vec![("a".repeat(32), "acceptEdits", 20.0), ("b".repeat(32), "plan", 30.0)];
        specs.extend((1..9).map(|i| (format!("{i}").repeat(32), "bypassPermissions", f64::from(i))));
        for (key, mode, created) in specs {
            let spec = serde_json::json!({"version": super::SPEC_VERSION, "key": key, "name": "s", "cwd": "/w", "provider": "claude", "surface": "terminal",
                "account": {"kind": "default"}, "account_source": "default", "jev": false, "read_only": false,
                "conversation": "c1", "permission_mode": mode, "created_at": created});
            std::fs::write(dir.join(format!("{key}.json")), spec.to_string()).unwrap();
        }
        assert_eq!(super::launch_mode(home.path(), "c1").as_deref(), Some("acceptEdits"));
    }

    /// A descrição tem um escritor só: a reabertura que regrava um spec lido antes da rota não a apaga, e o
    /// spec do Claude sem terminal montado do sidecar a traz do registro.
    #[test]
    fn the_description_survives_a_rewrite_from_an_older_spec_and_the_live_spec() {
        use super::*;
        let home = tempfile::tempdir().unwrap();
        let meta = serde_json::json!({"key": "c".repeat(32), "cwd": "/work", "session_id": "00000000-0000-4000-8000-000000000004"});
        let mut stale = claude_from_meta(&meta, "chat", 10.0).unwrap();
        stale.description_suggestion = Some("sugerida".into());
        write(home.path(), &stale).unwrap();
        assert!(write_description(home.path(), &stale.key, Some("Tela de login")).unwrap());
        stale.model = Some("opus".into());
        write(home.path(), &stale).unwrap();
        let after = read(home.path(), &stale.key).unwrap().unwrap();
        assert_eq!((after.description.as_deref(), after.model.as_deref()), (Some("Tela de login"), Some("opus")));
        let live = claude_live(home.path(), &meta, "chat").unwrap();
        assert_eq!((live.description.as_deref(), live.description_suggestion.as_deref()), (Some("Tela de login"), None));
        assert!(write_description(home.path(), &stale.key, None).unwrap());
        assert_eq!(read(home.path(), &stale.key).unwrap().unwrap().description, None, "vazio apaga");
        assert!(!write_description(home.path(), &"d".repeat(32), Some("x")).unwrap(), "sem registro");
        assert!(!write_description(home.path(), "terminal_abc", Some("x")).unwrap(), "chave de pane antigo");
    }
}

#[cfg(test)]
#[test]
fn privacy_reopened_archive_is_protected_before_the_agent_starts() {
    use hangar_memory::privacy::{self, Identity};
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(".hangar");
    let sid = "00000000-0000-4000-8000-000000000003";
    let spec = claude_from_meta(&serde_json::json!({"key":"b".repeat(32),"cwd":"/work","session_id":sid}),"chat",10.0).unwrap();
    hangar_memory::settings::set(&root,true).unwrap();
    privacy::disclose(&root,Identity {name:"old",life:"t:5",key:Some("alpha"),sid:Some(sid)}).unwrap();
    write(home.path(),&spec).unwrap();
    let life = format!("k:{}",spec.key);
    assert!(privacy::disclosed(&root,Identity::life("chat",&life)));
}
