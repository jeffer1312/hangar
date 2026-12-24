//! Adaptação da transferência ao ciclo de vida e aos processos já possuídos pelo servidor.
mod destinations;

use super::*;
use crate::accounts::AccountService;
use hangar_codex::client::{Client, Incoming};
use hangar_codex_transfer::{ImportOptions, NativeImport};
use hangar_conversation_transfer::{
    ImportBoundary, Store, TransferError, TransferPhase, TransferRecord,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

/// Recusa que passa sozinha quando o turno acaba: a troca pedida com `when_idle` espera em vez de falhar.
pub(crate) fn waits(code: &str) -> bool {
    matches!(code, "session_transfer_source_busy" | "session_transfer_queue_pending" | "session_transfer_busy" | "session_transfer_gate_unavailable")
}

/// A linha da fila que impede a transferência agora.
fn blocks_transfer(row: &Value, held: bool) -> bool {
    if held { row["delivered"] == true && row["confirmed"] != true } else { row["delivered"] != true || row["confirmed"] != true }
}

fn error(code: &str) -> TransferError {
    TransferError::new(code)
}
fn transfer_error(e: RuntimeError) -> TransferError {
    error(match e.code.as_str() {
        // O painel de terminal emprestado e a entrega ainda sem confirmação também passam sozinhos.
        "erro_sessao_iniciando" | "erro_sessao_esperando_resposta" | "erro_sessao_trabalhando"
        | "lifecycle_busy" | "lifecycle_uncertain" | "terminal_panel_active" => "session_transfer_source_busy",
        "erro_fila_pendente" => "session_transfer_queue_pending",
        _ => "session_transfer_source_changed",
    })
}
fn destination_error(failure:RuntimeError) -> TransferError {
    error("session_transfer_destination_failed").with_status(502).with_params(json!({"runtime_code":failure.code,"stage":"destination"}))
}

pub(crate) fn store(home: &Path) -> Store {
    Store::new(home.join(".hangar/conversation-transfers"))
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub credential_id: String,
    pub source_life: String,
    #[serde(default)]
    pub source_jsonl: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Com a sessão trabalhando, a troca espera ela ficar livre em vez de recusar; o que chegar à fila no meio
    /// vai ao agente de destino.
    #[serde(default)]
    pub when_idle: bool,
}

/// Destino da transferência; validação e despacho leem a mesma classificação.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Claude,
    Codex,
    Antigravity,
    Kimi,
    OpenCode,
}

/// O OpenCode não tem conta: os logins são dos provedores dele, e o modelo escolhido já diz qual.
const OPENCODE_CREDENTIAL: &str = "opencode:default";

fn target(credential_id: &str) -> Option<Target> {
    [
        ("claude:", Target::Claude),
        ("codex:", Target::Codex),
        ("antigravity:", Target::Antigravity),
        ("kimi:", Target::Kimi),
        ("opencode:", Target::OpenCode),
    ]
    .into_iter()
    .find_map(|(prefix, target)| {
        credential_id
            .strip_prefix(prefix)
            .is_some_and(|rest| !rest.trim().is_empty())
            .then_some(target)
    })
}

impl Request {
    fn target(&self) -> Option<Target> {
        target(&self.credential_id)
    }

    pub(crate) fn source_jsonl(&self) -> Option<&str> {
        self.source_jsonl.as_deref().filter(|s| !s.is_empty())
    }

    pub(crate) fn valid(&self) -> bool {
        self.target().is_some()
            && !self.source_life.is_empty()
            && self.model.as_ref().is_none_or(|m| !m.trim().is_empty())
            && self.effort.as_deref().is_none_or(|e| {
                // No OpenCode o esforço é o nome da variante do modelo, livre: a lista dele confere depois.
                if self.target() == Some(Target::OpenCode) { return !e.trim().is_empty() && e.len() <= 200; }
                ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"].contains(&e)
            })
    }
}

pub(super) fn current_source(current:&Current,env:&crate::accounts::environment::AccountEnvironment) -> PathBuf {
    match &current.life {
        Life::Terminal {target} => PathBuf::from(&target.transcript),
        Life::Antigravity {transcript,..} => transcript.clone(),
        Life::Codex {rollout,..} => rollout.clone(),
        Life::Kimi {transcript,..} | Life::OpenCode {transcript,..} => transcript.clone(),
        _ => super::super::claude_launch::transcript(env,&current.spec,&current.sid),
    }
}

fn codex_home_of(current: &Current) -> Option<&str> {
    match &current.life { Life::Codex { meta, .. } => meta["codex_home"].as_str(), _ => None }
}

#[allow(dead_code)] // consumido por transfer_for_limit_switch (Task 4)
pub(super) fn source_life_for_current(current: &Current) -> String {
    match &current.life {
        Life::Antigravity { meta: None, .. } | Life::Kimi { .. } => {
            super::super::other_terminal::lifecycle_id(&current.spec.key, current.generation)
        }
        _ => format!("k:{}", current.spec.key),
    }
}

pub(super) fn origin_metadata(
    name: &str,
    current: &Current,
    source: &Path,
    env: &crate::accounts::environment::AccountEnvironment,
) -> Value {
    let source_jsonl = (!source.as_os_str().is_empty()).then_some(source);
    let mut origin = json!({
        "name": name,
        "provider": current.spec.provider.name(),
        "cwd": current.spec.cwd,
        "jsonl": source_jsonl,
        "session_id": current.sid,
        "key": current.spec.key,
        "headless": current.spec.surface == Surface::Headless,
        "model": current.spec.model,
        "effort": current.spec.effort,
        "permission_mode": current.spec.permission_mode.map(PermissionMode::name),
        "previous_non_plan": current.previous_non_plan,
        "subagent_model": current.spec.subagent_model,
        "jev": current.spec.jev,
    });
    match current.spec.provider {
        crate::session_open::AgentProvider::Antigravity => {
            origin["config_dir"] = json!(
                crate::session_open::agents::agy_account(&current.spec.account)
                    .gemini_dir(&env.home)
                    .to_string_lossy()
                    .into_owned()
            );
        }
        crate::session_open::AgentProvider::Codex => {
            if let Life::Codex { codex_home, meta, .. } = &current.life {
                origin["codex_home"] = json!(codex_home.to_string_lossy().into_owned());
                origin["thread_id"] = json!(current.sid);
                origin["rollout_path"] = json!(source);
                if let Some(account) = meta["codex_account"].as_str() {
                    origin["codex_account"] = json!(account);
                }
            }
        }
        crate::session_open::AgentProvider::Kimi => {
            origin["config_dir"] = json!(destinations::default_kimi_credential(env));
        }
        crate::session_open::AgentProvider::OpenCode => {}
        _ => {
            origin["config_dir"] = json!(
                current
                    .spec
                    .account
                    .config_dir()
                    .map_or_else(|| env.claude_base.to_string_lossy().into_owned(), str::to_owned)
            );
        }
    }
    origin
}

fn strip_inline_from_normalized_line(line: &str) -> Result<String, TransferError> {
    let mut row: Value = serde_json::from_str(line)
        .map_err(|_| error("session_transfer_history_invalid"))?;
    if row["type"] == "user" {
        if let Some(text) = row["portable_text"].as_str() {
            let stripped = hangar_conversation_transfer::strip_inline_dossier(text);
            row["portable_text"] = Value::String(stripped);
        }
        if let Some(blocks) = row["message"]["content"].as_array_mut() {
            for block in blocks {
                if block["type"] == "text"
                    && let Some(text) = block["text"].as_str()
                {
                    let stripped = hangar_conversation_transfer::strip_inline_dossier(text);
                    block["text"] = Value::String(stripped);
                }
            }
        }
    }
    let mut encoded = serde_json::to_string(&row)
        .map_err(|_| error("session_transfer_history_invalid"))?;
    encoded.push('\n');
    Ok(encoded)
}

/// O dossiê inline vai no texto do primeiro pedido; achar o id dele no transcript prova que a
/// conversa atual é a que recebeu a transferência. O transcript é JSON, com as aspas escapadas.
fn carries_inline_dossier(transcript: &str, transfer_id: &str) -> bool {
    [
        format!("transfer_id=\\\"{transfer_id}\\\""),
        format!("transfer_id=\"{transfer_id}\""),
    ]
    .iter()
    .any(|needle| transcript.contains(needle.as_str()))
}

fn find_previous_transfer(
    store: &Store,
    name: &str,
    provider: crate::session_open::AgentProvider,
    source: &Path,
    sid: &str,
    lifecycle_id: &str,
    codex_home: Option<&str>,
) -> Result<Option<TransferRecord>, TransferError> {
    use crate::session_open::AgentProvider as P;
    let provider_name = provider.name();
    let eligible = |record: &TransferRecord| -> bool {
        record.phase == TransferPhase::Complete
            && record.source.is_some()
            && record
                .destination_meta
                .as_ref()
                .and_then(|meta| meta["provider"].as_str())
                == Some(provider_name)
    };
    if let Some(record) = store.for_conversation(provider_name, sid)?
        && eligible(&record)
    {
        return Ok(Some(record));
    }
    if provider == P::Codex
        && let Some(home) = codex_home
        && let Some(record) = store.for_thread(home, sid)?
        && eligible(&record)
    {
        return Ok(Some(record));
    }
    if matches!(provider, P::Antigravity | P::Kimi) {
        let wanted_key = hangar_api::session::runtime_key(Some(lifecycle_id));
        let mut transcript: Option<String> = None;
        for id in store.session_ids(name)?.into_iter().rev() {
            let Some(record) = store.load(&id)? else {
                continue;
            };
            if record.phase != TransferPhase::Complete || record.is_machine_move() {
                continue;
            }
            let Some(dest) = record.destination_meta.as_ref() else {
                continue;
            };
            if dest["provider"].as_str() != Some(provider_name) {
                continue;
            }
            let dest_life = dest["lifecycle_id"].as_str();
            let same_life = dest_life == Some(lifecycle_id)
                || wanted_key.is_some_and(|key| {
                    hangar_api::session::runtime_key(dest_life) == Some(key)
                        || dest["key"].as_str() == Some(key)
                });
            if !same_life {
                continue;
            }
            // Transferência vazia mais recente neste destino encerra a busca: não pode alcançar
            // um registro anterior com `inline_pending` da mesma chave.
            if record.source.is_none() && record.boundary.is_none() {
                return Ok(None);
            }
            if !eligible(&record) {
                continue;
            }
            // `k:K` ignora a geração: sem fronteira, outra conversa da mesma chave herdaria o histórico.
            let same_conversation = match record.boundary.as_ref() {
                Some(b) if !b.thread_id.is_empty() => b.thread_id == sid,
                // Dossiê ainda não entregue vai para a conversa que estiver nesta chave.
                _ if record.inline_pending.is_some() => true,
                _ => {
                    let text = transcript.get_or_insert_with(|| {
                        std::fs::read(source)
                            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                            .unwrap_or_default()
                    });
                    carries_inline_dossier(text.as_str(), &record.id)
                }
            };
            if same_conversation {
                return Ok(Some(record));
            }
        }
    }
    Ok(None)
}

/// Resultado da leitura do histórico da origem antes de congelar o snapshot.
#[derive(Debug, PartialEq, Eq)]
enum SourceCapture {
    /// Sessão nova sem nenhuma mensagem de conversa na origem.
    Empty,
    /// Origem Claude sem transferência anterior: o arquivo já está no formato nativo.
    RawFile,
    /// Origem normalizada (ou composta com uma transferência anterior).
    Normalized { raw: Option<Vec<u8>>, normalized: Vec<u8> },
}

fn read_optional_source(source: &Path) -> Result<Option<Vec<u8>>, TransferError> {
    if source.as_os_str().is_empty() {
        return Ok(None);
    }
    match std::fs::read(source) {
        Ok(raw) => Ok(Some(raw)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(error("session_transfer_source_unreadable")),
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_source_bytes(
    store: &Store,
    home: &Path,
    name: &str,
    provider: crate::session_open::AgentProvider,
    source: &Path,
    sid: &str,
    cwd: &str,
    lifecycle_id: &str,
    codex_home: Option<&str>,
    claude_config_dir: Option<&str>,
    only_new: bool,
) -> Result<SourceCapture, TransferError> {
    use crate::session_open::AgentProvider as P;
    use hangar_conversation_transfer::SourceProvider as SP;

    let previous =
        find_previous_transfer(store, name, provider, source, sid, lifecycle_id, codex_home)?;

    match provider {
        P::Claude => {
            let Some(previous) = previous else {
                let Some(raw) = read_optional_source(source)? else {
                    return Ok(SourceCapture::Empty);
                };
                if !hangar_conversation_transfer::claude_has_context(&raw)? {
                    return Ok(SourceCapture::Empty);
                }
                return Ok(SourceCapture::RawFile);
            };
            let row: hangar_api::session::SessionRow = serde_json::from_value(json!({
                "name": name,
                "provider": "claude",
                "jsonl": source,
                "conta": format!("claude:{}", claude_config_dir.unwrap_or("")),
                "transfer_id": previous.id,
            }))?;
            let rows = crate::speech::history::transfer_history::portable_source_rows(&row, home)
                .map_err(|_| error("session_transfer_history_invalid"))?
                .ok_or_else(|| error("session_transfer_history_invalid"))?;
            let normalized = hangar_conversation_transfer::compose_snapshot(&rows)?;
            let raw = std::fs::read(source).map_err(|_| error("session_transfer_source_unreadable"))?;
            Ok(SourceCapture::Normalized { raw: Some(raw), normalized })
        }
        P::Codex => {
            if let Some(previous) = previous {
                let raw = std::fs::read(source).map_err(|_| error("session_transfer_source_unreadable"))?;
                let owner = codex_home
                    .or_else(|| {
                        previous
                            .destination_meta
                            .as_ref()
                            .and_then(|meta| meta["codex_home"].as_str())
                    })
                    .ok_or_else(|| error("session_transfer_history_invalid"))?;
                let suffix =
                    crate::speech::history::transfer_history::codex_active_suffix_bytes(
                        home,
                        &previous.id,
                        source,
                        Path::new(owner),
                    )
                    .map_err(|_| error("session_transfer_history_invalid"))?;
                let new_rows = if suffix.is_empty() {
                    Vec::new()
                } else {
                    match hangar_conversation_transfer::normalize_source(SP::Codex, &suffix, sid, cwd) {
                        Ok(bytes) => String::from_utf8(bytes)
                            .map_err(|_| error("session_transfer_history_invalid"))?
                            .lines()
                            .filter(|line| !line.trim().is_empty())
                            .map(|line| format!("{line}\n"))
                            .collect(),
                        Err(err) if err.code == "session_transfer_no_source_context" => Vec::new(),
                        Err(err) => return Err(err),
                    }
                };
                if only_new {
                    return only_new_rows(Some(raw), &new_rows);
                }
                let (mut rows, marker) =
                    crate::speech::history::transfer_history::previous_source_rows_and_marker(
                        home,
                        &previous.id,
                    )
                    .map_err(|_| error("session_transfer_history_invalid"))?;
                if !new_rows.is_empty() {
                    rows.push(marker);
                    rows.extend(new_rows);
                }
                let normalized = hangar_conversation_transfer::compose_snapshot(&rows)?;
                return Ok(SourceCapture::Normalized { raw: Some(raw), normalized });
            }
            let Some(raw) = read_optional_source(source)? else {
                return Ok(SourceCapture::Empty);
            };
            if raw.is_empty() {
                return Ok(SourceCapture::Empty);
            }
            match hangar_conversation_transfer::normalize_source(SP::Codex, &raw, sid, cwd) {
                Ok(normalized) => Ok(SourceCapture::Normalized { raw: Some(raw), normalized }),
                Err(err) if err.code == "session_transfer_no_source_context" => Ok(SourceCapture::Empty),
                Err(err) => Err(err),
            }
        }
        P::Antigravity | P::Kimi | P::OpenCode => {
            let sp = match provider {
                P::Antigravity => SP::Antigravity,
                P::Kimi => SP::Kimi,
                _ => SP::OpenCode,
            };
            let raw = read_optional_source(source)?;
            if let Some(previous) = previous {
                let new_rows = match raw.as_deref().filter(|b| !b.is_empty()) {
                    None => Vec::new(),
                    Some(bytes) => match hangar_conversation_transfer::normalize_source(sp, bytes, sid, cwd) {
                        Ok(bytes) => {
                            let text = String::from_utf8(bytes)
                                .map_err(|_| error("session_transfer_history_invalid"))?;
                            let mut cleaned = Vec::new();
                            for line in text.lines().filter(|line| !line.trim().is_empty()) {
                                cleaned.push(strip_inline_from_normalized_line(line)?);
                            }
                            cleaned
                        }
                        Err(err) if err.code == "session_transfer_no_source_context" => Vec::new(),
                        Err(err) => return Err(err),
                    },
                };
                if only_new {
                    return only_new_rows(raw, &new_rows);
                }
                let (mut rows, marker) =
                    crate::speech::history::transfer_history::previous_source_rows_and_marker(
                        home,
                        &previous.id,
                    )
                    .map_err(|_| error("session_transfer_history_invalid"))?;
                if !new_rows.is_empty() {
                    rows.push(marker);
                    rows.extend(new_rows);
                }
                let normalized = hangar_conversation_transfer::compose_snapshot(&rows)?;
                return Ok(SourceCapture::Normalized { raw, normalized });
            }
            let Some(raw) = raw.filter(|b| !b.is_empty()) else {
                return Ok(SourceCapture::Empty);
            };
            match hangar_conversation_transfer::normalize_source(sp, &raw, sid, cwd) {
                Ok(normalized) => Ok(SourceCapture::Normalized { raw: Some(raw), normalized }),
                Err(err) if err.code == "session_transfer_no_source_context" => Ok(SourceCapture::Empty),
                Err(err) => Err(err),
            }
        }
        _ => Err(error("session_transfer_unsupported_provider")),
    }
}

fn only_new_rows(raw: Option<Vec<u8>>, rows: &[String]) -> Result<SourceCapture, TransferError> {
    if rows.is_empty() {
        return Ok(SourceCapture::Empty);
    }
    let normalized = hangar_conversation_transfer::compose_snapshot(rows)?;
    Ok(SourceCapture::Normalized { raw, normalized })
}

/// A conversa Claude de onde a sessão saiu, quando a ida está registrada e o arquivo dela ainda existe.
fn claude_origin(previous: &TransferRecord, key: &str) -> Option<(String, PathBuf, String)> {
    let meta = &previous.origin_meta;
    if meta["provider"] != "claude" || meta["key"] != key {
        return None;
    }
    let sid = meta["session_id"].as_str().filter(|sid| !sid.is_empty())?;
    let jsonl = PathBuf::from(meta["jsonl"].as_str()?);
    jsonl.is_file().then(|| (sid.to_owned(), jsonl, previous.id.clone()))
}

/// Encadeia os turnos do outro agente depois da última mensagem da conversa original: o `--resume` segue a folha.
fn append_to_original(mut out: Vec<u8>, rows: &[u8], sid: &str) -> Result<Vec<u8>, TransferError> {
    // O erro de API que parou a conversa fica num galho: os turnos novos seguem a última mensagem de verdade.
    let mut parent = String::from_utf8_lossy(&out).lines().rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|line| crate::session_write::limit_switch::is_main_line(line) && line["isApiErrorMessage"] != true)
        .map_or(Value::Null, |line| line["uuid"].clone());
    // Uma volta que falhou sem desfazer já deixou estes turnos: os uuids vêm da ida e não entram de novo.
    let present: std::collections::HashSet<String> = String::from_utf8_lossy(&out).lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok()?["uuid"].as_str().map(str::to_owned)).collect();
    if !out.is_empty() && !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    for line in rows.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
        let mut row: Value = serde_json::from_slice(line)?;
        // O já gravado fica onde está; o novo segue a última mensagem do arquivo, como na primeira gravação.
        if row["uuid"].as_str().is_some_and(|uuid| present.contains(uuid)) {
            continue;
        }
        row["parentUuid"] = parent;
        row["sessionId"] = json!(sid);
        parent = row["uuid"].clone();
        serde_json::to_writer(&mut out, &row)?;
        out.push(b'\n');
    }
    Ok(out)
}

pub(super) fn source_root_and_original(current: &Current, origin_meta: &Value) -> (i64, Value) {
    let root = match &current.life {
        Life::Terminal { target } => i64::from(target.metadata.agent_pid),
        Life::Headless { meta, .. } => meta["cano"]["pid"].as_i64().unwrap_or(0),
        Life::Bare { pane_pid } => *pane_pid,
        Life::Antigravity { root, .. } => *root,
        Life::Codex { root, .. } => *root,
        Life::Kimi { root, .. } => *root,
        Life::OpenCode { .. } => 0,
    };
    let original = match &current.life {
        Life::Headless { meta, .. } => meta.clone(),
        Life::Antigravity { meta: Some(meta), .. } => meta.clone(),
        Life::Codex { meta, .. } | Life::OpenCode { meta, .. } => meta.clone(),
        _ => origin_meta.clone(),
    };
    (root, original)
}

pub(super) fn codex_spec_from_meta(name: &str, key: &str, meta: &Value) -> std::io::Result<SessionSpec> {
    let account_id = meta["codex_account"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_owned();
    let surface = if meta["headless"] == true {
        Surface::Headless
    } else {
        Surface::Terminal
    };
    let permission_mode = super::super::codex_launch::stored_mode(meta)
        .ok()
        .and_then(PermissionMode::codex)
        .or(Some(PermissionMode::AskForApproval));
    let bench_env = crate::session_open::BenchEnv::of_meta(meta);
    Ok(SessionSpec {
        version: crate::session_open::SPEC_VERSION,
        key: key.to_owned(),
        name: name.to_owned(),
        cwd: meta["cwd"].as_str().unwrap_or("").to_owned(),
        provider: crate::session_open::AgentProvider::Codex,
        surface,
        account: Account::Codex { account_id },
        account_source: crate::session_open::AccountSource::Explicit,
        model: meta["model"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        effort: meta["effort"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        service_tier: None,
        permission_mode,
        subagent_model: None,
        customizations: None,
        jev: meta["jev"] == true,
        code_mode: false,
        read_only: false,
        worktree: None,
        creator: None,
        created_at: meta["created"].as_f64().unwrap_or(0.0),
        conversation: meta["thread_id"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        name_auto: None,
        rename_suggestion: None,
        rename_weak_at: None,
        rename_dismissed: false,
        description: None,
        description_suggestion: None,
        description_auto_done: false,
        hooks_off: false,
        // A marca da bancada vem do sidecar: sem ela o `Switcher` trocaria a conta da sessão medida.
        auto_continue_off: bench_env.is_some(),
        scheduled_task: None,
        bench_env,
        bench_isolation: crate::session_open::record::isolation_of(meta)?,
    })
}

pub(super) fn kimi_spec_from_info(
    name: &str,
    key: &str,
    info: &crate::transcript::InternalInfo,
) -> SessionSpec {
    SessionSpec {
        version: crate::session_open::SPEC_VERSION,
        key: key.to_owned(),
        name: name.to_owned(),
        cwd: info
            .cwd
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        provider: crate::session_open::AgentProvider::Kimi,
        surface: Surface::Terminal,
        account: Account::Default,
        account_source: crate::session_open::AccountSource::Explicit,
        model: None,
        effort: None,
        service_tier: None,
        permission_mode: None,
        subagent_model: None,
        customizations: None,
        jev: false,
        code_mode: false,
        read_only: false,
        worktree: None,
        creator: None,
        created_at: 0.0,
        conversation: (!info.session_key.is_empty()).then(|| info.session_key.clone()),
        name_auto: None,
        rename_suggestion: None,
        rename_weak_at: None,
        rename_dismissed: false,
        description: None,
        description_suggestion: None,
        description_auto_done: false,
        hooks_off: false,
        auto_continue_off: false,
        scheduled_task: None,
        bench_env: None,
        bench_isolation: None,
    }
}

fn unchanged_source(current:&Current,fresh:&Current,env:&crate::accounts::environment::AccountEnvironment) -> bool {
    let (a, b) = (current_source(current, env), current_source(fresh, env));
    let same_source = (a.as_os_str().is_empty() && b.as_os_str().is_empty())
        || (!a.as_os_str().is_empty()
            && !b.as_os_str().is_empty()
            && crate::accounts::catalog::resolved(&a) == crate::accounts::catalog::resolved(&b));
    current.spec.key == fresh.spec.key && current.sid == fresh.sid && current.generation == fresh.generation
        && current.spec.account == fresh.spec.account && current.spec.cwd == fresh.spec.cwd
        && current.spec.permission_mode == fresh.spec.permission_mode && current.previous_non_plan == fresh.previous_non_plan
        && current.spec.model == fresh.spec.model && current.spec.effort == fresh.spec.effort
        && current.spec.surface == fresh.spec.surface && current.spec.read_only == fresh.spec.read_only
        && same_source
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CanonicalPermissionLevel {
    Bypass,
    AutoEdits,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CanonicalPermission {
    pub level: CanonicalPermissionLevel,
    pub plan: bool,
}

pub(crate) fn canonical_permission(
    provider: crate::session_open::AgentProvider,
    mode: Option<PermissionMode>,
    previous_non_plan: Option<&str>,
) -> Result<CanonicalPermission, TransferError> {
    use crate::session_open::AgentProvider as P;
    use CanonicalPermissionLevel as L;

    if mode == Some(PermissionMode::Plan) {
        let base = match previous_non_plan {
            Some("bypassPermissions" | "Full Access" | "yolo") => L::Bypass,
            Some("acceptEdits" | "Approve for me" | "auto") => L::AutoEdits,
            Some("manual" | "default" | "Ask for approval") => L::Manual,
            None if provider != P::Claude => L::Manual,
            _ => return Err(error("session_transfer_invalid_permission_mode")),
        };
        return Ok(CanonicalPermission { level: base, plan: true });
    }

    let level = match mode {
        Some(PermissionMode::BypassPermissions | PermissionMode::FullAccess | PermissionMode::Yolo) => L::Bypass,
        Some(PermissionMode::AcceptEdits | PermissionMode::ApproveForMe) => L::AutoEdits,
        Some(PermissionMode::Auto) if provider == P::Kimi => L::AutoEdits,
        // No Antigravity, "auto" nunca escala para Approve for me / acceptEdits.
        Some(PermissionMode::Auto) if provider == P::Antigravity => L::Manual,
        Some(PermissionMode::Manual | PermissionMode::AskForApproval) => L::Manual,
        // No Kimi, ausência de evento de permissão no wire é o estado inicial manual.
        None if provider == P::Kimi => L::Manual,
        // Sem modo escolhido valem as regras da configuração do OpenCode, que o outro agente não tem.
        None if provider == P::OpenCode => L::Manual,
        _ => return Err(error("session_transfer_invalid_permission_mode")),
    };
    Ok(CanonicalPermission { level, plan: false })
}

pub(crate) fn map_to_claude_permission(perm: CanonicalPermission) -> (PermissionMode, Option<&'static str>) {
    use CanonicalPermissionLevel as L;
    if perm.plan {
        let base = match perm.level {
            L::Bypass => "bypassPermissions",
            L::AutoEdits => "acceptEdits",
            L::Manual => "manual",
        };
        (PermissionMode::Plan, Some(base))
    } else {
        let mode = match perm.level {
            L::Bypass => PermissionMode::BypassPermissions,
            L::AutoEdits => PermissionMode::AcceptEdits,
            L::Manual => PermissionMode::Manual,
        };
        (mode, None)
    }
}

pub(crate) fn map_to_codex_permission(perm: CanonicalPermission) -> (&'static str, &'static str) {
    use CanonicalPermissionLevel as L;
    let base = match perm.level {
        L::Bypass => "Full Access",
        L::AutoEdits => "Approve for me",
        L::Manual => "Ask for approval",
    };
    (base, if perm.plan { "plan" } else { "default" })
}

pub(crate) fn map_to_antigravity_permission(perm: CanonicalPermission) -> PermissionMode {
    use CanonicalPermissionLevel as L;
    if perm.plan {
        PermissionMode::Plan
    } else {
        match perm.level {
            L::Bypass => PermissionMode::BypassPermissions,
            L::AutoEdits => PermissionMode::AcceptEdits,
            L::Manual => PermissionMode::Manual,
        }
    }
}

pub(crate) fn map_to_kimi_permission(perm: CanonicalPermission) -> Option<PermissionMode> {
    use CanonicalPermissionLevel as L;
    // O Kimi não tem modo Plan: cai no nível base sem escalar permissão.
    match perm.level {
        L::Bypass => Some(PermissionMode::Yolo),
        L::AutoEdits => Some(PermissionMode::Auto),
        L::Manual => None,
    }
}

pub(crate) fn target_surface(source: Surface, target: crate::session_open::AgentProvider) -> Surface {
    if target == crate::session_open::AgentProvider::Kimi {
        Surface::Terminal
    } else {
        source
    }
}

pub(crate) fn antigravity_launch_permission(surface: Surface, mode: PermissionMode) -> PermissionMode {
    if surface == Surface::Terminal && mode == PermissionMode::Manual {
        PermissionMode::Plan
    } else {
        mode
    }
}

fn permission(current: &Current) -> Result<CanonicalPermission, TransferError> {
    canonical_permission(
        current.spec.provider,
        current.spec.permission_mode,
        current.previous_non_plan.as_deref(),
    )
}

fn verify_restored_antigravity_conversation(info:&crate::transcript::InternalInfo,sid:&str,expected:&Path) -> Result<(),TransferError> {
    if info.provider == "antigravity" && info.session_key == sid && info.jsonl.as_deref().and_then(|path|path.canonicalize().ok())
        .zip(expected.canonicalize().ok()).is_some_and(|(actual,expected)|actual == expected) {Ok(())}
    else {Err(error("session_transfer_restore_failed"))}
}

// Uma segunda recuperação não pode disputar os processos da primeira.
fn operation(home: &Path, name: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<(PathBuf, String), Arc<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry((home.to_owned(), name.into()))
        .or_default()
        .clone()
}

fn processes(root: i64) -> Result<Value, TransferError> {
    let lives = tree(root).map_err(|_| error("session_transfer_process_identity_unknown"))?;
    let mut result = serde_json::Map::new();
    for (pid, birth) in lives {
        result.insert(
            pid.to_string(),
            json!({"started":birth,"command":command_digest(pid)?}),
        );
    }
    if !result.contains_key(&root.to_string()) {
        return Err(error("session_transfer_process_identity_unknown"));
    }
    Ok(Value::Object(result))
}

fn command_digest(pid: i64) -> Result<String, TransferError> {
    #[cfg(target_os = "linux")]
    let command = {
        let bytes = std::fs::read(format!("/proc/{pid}/cmdline"))
            .map_err(|_| error("session_transfer_process_identity_unknown"))?;
        String::from_utf8_lossy(&bytes).replace('\0', " ")
    };
    #[cfg(not(target_os = "linux"))]
    let command = SystemProcs::default()
        .argv_checked(pid)
        .map_err(|_| error("session_transfer_process_identity_unknown"))?
        .join(" ");
    if command.is_empty() {
        return Err(error("session_transfer_process_identity_unknown"));
    }
    Ok(digest(command.as_bytes()))
}

/// O processo `pid` gravado em `value` ainda é o mesmo: mesmo nascimento e mesmo comando.
fn recorded_alive(value: &Value, pid: i64) -> Result<bool, TransferError> {
    let identity = &value[pid.to_string()];
    let birth = identity["started"]
        .as_f64()
        .ok_or_else(|| error("session_transfer_invalid_record"))?;
    if super::super::lifecycle::process_absent(&SystemProcs::default(), pid, birth)
        .map_err(|_| error("session_transfer_process_identity_unknown"))?
    {
        return Ok(false);
    }
    Ok(command_digest(pid).ok().as_deref() == identity["command"].as_str())
}

async fn stop_recorded(value: &Value) -> Result<(), TransferError> {
    let values = value
        .as_object()
        .ok_or_else(|| error("session_transfer_invalid_record"))?;
    let mut lives = Vec::new();
    for (pid, identity) in values {
        let pid = pid
            .parse::<i64>()
            .map_err(|_| error("session_transfer_invalid_record"))?;
        let birth = identity["started"]
            .as_f64()
            .ok_or_else(|| error("session_transfer_invalid_record"))?;
        if !super::super::lifecycle::process_absent(&SystemProcs::default(), pid, birth)
            .map_err(|_| error("session_transfer_process_identity_unknown"))?
        {
            if identity["command"].as_str() != Some(command_digest(pid)?.as_str()) {
                return Err(error("session_transfer_process_identity_changed"));
            }
            lives.push((pid, birth));
        }
    }
    if lives.is_empty() {
        return Ok(());
    }
    force_kill(&lives);
    wait_gone(lives, Duration::from_secs(5))
        .await
        .map_err(|_| error("session_transfer_import_cleanup_unconfirmed"))
}

/// O cliente não executa ferramenta nem inferência durante a preparação.
struct ImportClient {
    client: Client,
    child: tokio::process::Child,
    tree: crate::terminal_process::CommandTree,
    drain: tokio::task::JoinHandle<()>,
    store: Store,
    record: TransferRecord,
    service: AccountService,
    models: Arc<crate::dictation::catalog::Models>,
    account_home: PathBuf,
    // O catálogo de modelos muda com a versão do cliente; vale a do Codex que importa.
    codex_version: String,
    /// Modo de colaboração anunciado por thread, e o aviso para quem espera por ele.
    modes: Arc<(Mutex<HashMap<String, String>>, tokio::sync::Notify)>,
}
impl NativeImport for ImportClient {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, TransferError> {
        self.client
            .request_method(method, params, Duration::from_secs(60))
            .await
            .map_err(|_| error("session_transfer_native_import_failed"))
    }
    async fn raw_model(&mut self, config: &Value, model: &str) -> Result<Value, TransferError> {
        self.models
            .raw_model(
                &self.service,
                &self.account_home,
                config,
                model,
                &self.codex_version,
            )
            .await
            .map_err(error)
    }
    async fn save_destination(
        &mut self,
        destination: Value,
        boundary: Option<ImportBoundary>,
    ) -> Result<(), TransferError> {
        self.record.destination_meta = Some(destination);
        self.record.boundary = boundary;
        self.store.save(&self.record)
    }
    async fn mode_applied(&mut self, thread: &str, wanted: &str) -> bool {
        let (modes, changed) = &*self.modes;
        let current = || modes.lock().unwrap_or_else(|e| e.into_inner()).get(thread).cloned();
        let wait = async {
            loop {
                // Inscrito antes de olhar o mapa: um anúncio entre a leitura e a espera não se perde.
                let notified = changed.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if current().as_deref() == Some(wanted) {
                    return;
                }
                notified.await;
            }
        };
        if tokio::time::timeout(Duration::from_secs(10), wait).await.is_ok() {
            return true;
        }
        tracing::warn!(transfer=%self.record.id,wanted,announced=?current(),"o Codex não anunciou o modo pedido na importação");
        false
    }
}
impl ImportClient {
    async fn open(
        service: AccountService,
        models: Arc<crate::dictation::catalog::Models>,
        account: &crate::accounts::catalog::Account,
        record: &TransferRecord,
        limit: usize,
        codex_version: String,
        context_overrides: &[String],
    ) -> Result<Self, TransferError> {
        let store = store(&service.env.home);
        let mut private = store.runtime(&record.id)?;
        let mut command = service
            .codex_command()
            .ok_or_else(|| error("session_transfer_native_unavailable"))?;
        let context_args: Vec<String> = context_overrides
            .iter()
            .flat_map(|value| ["-c".to_owned(), value.clone()])
            .collect();
        command
            .args([
                "app-server",
                "--stdio",
                "-c",
                &format!("tool_output_token_limit={limit}"),
            ])
            .args(&context_args)
            .env_clear()
            .envs(service.env.codex(account))
            .env("CP_SESSION_NAME", &record.name)
            .env(
                "CP_SESSION_KEY",
                record.origin_meta["key"].as_str().unwrap_or(""),
            )
            .current_dir(record.origin_meta["cwd"].as_str().unwrap_or(""))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        for key in crate::terminal_process::PRIVATE_ENV_KEYS {
            command.env_remove(key);
        }
        command.env_remove("TMUX").env_remove("TMUX_PANE");
        let mut tree = crate::terminal_process::CommandTree::configure(&mut command)
            .map_err(|_| error("session_transfer_native_unavailable"))?;
        // Gravado só aqui: daqui em diante um processo pode existir sem identidade registrada.
        private["import_launching"] = json!(true);
        store.write_runtime(&record.id, &private)?;
        let (client, mut incoming, mut child) = match Client::spawn_stdio(command) {
            Ok(started) => started,
            Err(_) => {
                private["import_launching"] = json!(false);
                private["import_stopped"] = json!(true);
                store.write_runtime(&record.id, &private)?;
                return Err(error("session_transfer_native_unavailable"));
            }
        };
        if tree.attach(&child).is_err() {
            let _ = child.start_kill();
            if child.wait().await.is_ok() {
                private["import_launching"] = json!(false);
                private["import_stopped"] = json!(true);
                store.write_runtime(&record.id, &private)?;
            }
            return Err(error("session_transfer_native_unavailable"));
        }
        let saved = match child.id() {
            Some(pid) => (|| {
                private["import_processes"] = processes(i64::from(pid))?;
                private["import_pid"] = json!(pid);
                private["import_launching"] = json!(false);
                store.write_runtime(&record.id, &private)
            })(),
            None => Err(error("session_transfer_process_identity_unknown")),
        };
        if let Err(e) = saved {
            crate::terminal_process::finish(&mut tree).await;
            // Só a espera confirmada prova que nada ficou vivo; sem ela a limpeza segue em aberto.
            if child.wait().await.is_ok() {
                private["import_launching"] = json!(false);
                private["import_stopped"] = json!(true);
                if let Err(write) = store.write_runtime(&record.id, &private) {
                    tracing::warn!(transfer=%record.id,code=%write.code,"importador parado sem registro gravado");
                }
            }
            return Err(e);
        }
        let responder = client.clone();
        let modes: Arc<(Mutex<HashMap<String, String>>, tokio::sync::Notify)> = Arc::default();
        let announced = modes.clone();
        let drain = tokio::spawn(async move {
            while let Some(event) = incoming.recv().await {
                match event {
                    Incoming::Request { id, .. } => {
                        let _ = responder
                            .respond(
                                id,
                                Err((-32601, "a importação não executa ferramentas".into())),
                            )
                            .await;
                    }
                    Incoming::Notification { method, params } if method == "thread/settings/updated" => {
                        let mode = params["threadSettings"]["collaborationMode"]["mode"].as_str();
                        if let (Some(thread), Some(mode)) = (params["threadId"].as_str(), mode) {
                            let (map, changed) = &*announced;
                            map.lock().unwrap_or_else(|e| e.into_inner()).insert(thread.to_owned(), mode.to_owned());
                            changed.notify_waiters();
                        } else {
                            tracing::warn!("thread/settings/updated sem threadId ou modo de colaboração na importação");
                        }
                    }
                    Incoming::Notification { .. } => {}
                }
            }
        });
        Ok(Self {
            client,
            child,
            tree,
            drain,
            store,
            record: record.clone(),
            service,
            models,
            account_home: account.home.clone(),
            codex_version,
            modes,
        })
    }
    async fn close(&mut self) -> Result<(), TransferError> {
        let saved = (|| {
            let mut private = self.store.runtime(&self.record.id)?;
            if let Some(pid) = self.child.id()
                && let Ok(lives) = processes(i64::from(pid))
            {
                private["import_processes"] = lives;
                private["import_tree_final"] = json!(true);
                self.store.write_runtime(&self.record.id, &private)?;
            }
            Ok::<_, TransferError>(private)
        })();
        self.drain.abort();
        crate::terminal_process::finish(&mut self.tree).await;
        self.child
            .wait()
            .await
            .map_err(|_| error("session_transfer_import_cleanup_unconfirmed"))?;
        let mut private = saved?;
        private["import_stopped"] = json!(true);
        self.store.write_runtime(&self.record.id, &private)?;
        Ok(())
    }
}

/// A conta de destino e a versão do Codex que vai importar. A versão não é comparada com nenhuma:
/// a importação confere cada resposta que usa, e o workflow `codex-schema` confere o Codex novo.
async fn check_target(
    service: &AccountService,
    id: &str,
    cached_only: bool,
) -> Result<(crate::accounts::catalog::Account, String), TransferError> {
    let accounts = service
        .visible_codex_accounts()
        .map_err(|_| error("session_transfer_unknown_account").with_status(400))?;
    let account = accounts
        .into_iter()
        .find(|a| {
            format!(
                "codex:{}",
                crate::accounts::catalog::resolved(&a.home).display()
            ) == id
        })
        .ok_or_else(|| error("session_transfer_unknown_account").with_status(400))?;
    let auth = service.read_codex_auth(&account).await;
    if auth["status"] != "connected" {
        return Err(error("session_transfer_login_required"));
    }
    let quota = service
        .quotas(None, false, cached_only)
        .await
        .map_err(|_| error("session_transfer_account_unavailable"))?;
    if quota
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["id"] == id && row["estado"] == "lida")
        .any(|row| {
            row["janelas"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|w| w["pct"].as_f64().is_some_and(|p| p >= 99.0))
        })
    {
        return Err(error("session_transfer_account_full"));
    }
    let mut command = service
        .codex_command()
        .ok_or_else(|| error("session_transfer_native_unavailable"))?;
    command
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(10), command.output())
        .await
        .ok()
        .and_then(Result::ok)
        .filter(|o| o.status.success())
        .ok_or_else(|| error("session_transfer_native_unavailable"))?;
    // O mesmo leitor do catálogo: os dois pedem a lista de modelos com a mesma versão.
    let version = hangar_codex::version::cli_version(&String::from_utf8_lossy(&output.stdout))
        .ok_or_else(|| error("session_transfer_native_unavailable"))?;
    Ok((account, version))
}

impl RuntimeRegistry {
    pub(crate) async fn transfer_key(&self, name: &str) -> Result<Option<String>, TransferError> {
        if let Some(spec) =
            crate::session_open::record::from_sidecars(&self.codex_environment().home, name)
                .map_err(|_| error("session_transfer_source_changed"))?
        {
            return Ok(Some(spec.key));
        }
        if let Some((key, _, _, _)) = self.terminal_life(name).await {
            return Ok(Some(key));
        }
        if let Some(watcher) = self.watcher_ref() {
            let target = crate::session_open::terminal::target(cfg!(windows), name);
            if let Some(shown) = watcher
                .mux_text(&["show-environment", "-t", &target, "CP_SESSION_KEY"])
                .await
            {
                return Ok(shown
                    .trim()
                    .strip_prefix("CP_SESSION_KEY=")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned));
            }
        }
        crate::session_open::record::live(&self.codex_environment().home, name)
            .map(|spec| spec.map(|spec| spec.key))
            .map_err(|_| error("session_transfer_source_changed"))
    }
    pub(crate) async fn transfer_blocked(&self, name: &str) -> bool {
        let records = match store(&self.codex_environment().home).incomplete_for_session(name) {
            Ok(records) => records,
            Err(failure) => {
                tracing::warn!(session=%name,code=%failure.code,"registros desta transferência não puderam ser lidos");
                return true;
            }
        };
        if records.is_empty() {
            return false;
        }
        let key = match self.transfer_key(name).await {
            Ok(key) => key,
            Err(_) => return true,
        };
        records
            .iter()
            .any(|r| key.as_ref().is_none_or(|key| r.origin_meta["key"] == *key))
    }
    pub(crate) async fn pending_transfer_lives(
        &self,
    ) -> Result<HashMap<String, String>, TransferError> {
        let mut lives = HashMap::new();
        let scan = store(&self.codex_environment().home).scan_incomplete()?;
        for id in scan.invalid_ids {
            tracing::warn!(transfer=%id,code="session_transfer_invalid_record","registro inválido excluído dos fatos de outras sessões");
        }
        for record in scan.records {
            match self.transfer_key(&record.name).await {
                Ok(key)
                    if key
                        .as_ref()
                        .is_none_or(|key| record.origin_meta["key"] == *key) =>
                {
                    lives.insert(record.name, record.source_life);
                }
                Ok(_) => {}
                Err(failure) => {
                    tracing::warn!(transfer=%record.id,session=%record.name,code=%failure.code,"identidade da transferência não pôde ser conferida")
                }
            }
        }
        Ok(lives)
    }
    pub(crate) async fn pending_transfer_snapshot(
        &self,names:std::collections::HashSet<String>,
    )->Result<(HashMap<String,String>,std::collections::HashSet<String>),TransferError> {
        let lives=self.pending_transfer_lives().await?;
        let store=store(&self.codex_environment().home);
        let mut uncertain=std::collections::HashSet::new();
        for name in names {
            let unreadable=match store.incomplete_for_session(&name) {
                Ok(records)=>!records.is_empty() && self.transfer_key(&name).await.is_err(),
                Err(failure)=>{tracing::warn!(session=%name,code=%failure.code,"convite conservado até conferir a transferência desta sessão");true},
            };
            if unreadable {uncertain.insert(name);}
        }
        Ok((lives,uncertain))
    }
    /// Vida de origem da transferência pendente só desta sessão, e se o registro dela ficou sem conferir.
    /// Sem registro incompleto não consulta o multiplexador.
    pub(crate) async fn pending_transfer_life(&self,name:&str)->(Option<String>,bool) {
        let records=match store(&self.codex_environment().home).incomplete_for_session(name) {
            Ok(records)=>records,
            Err(failure)=>{tracing::warn!(session=%name,code=%failure.code,"convite conservado até conferir a transferência desta sessão");return (None,true)},
        };
        if records.is_empty() {return (None,false);}
        match self.transfer_key(name).await {
            Ok(key)=>(records.into_iter().filter(|r|key.as_ref().is_none_or(|key|r.origin_meta["key"]==*key)).last().map(|r|r.source_life),false),
            Err(failure)=>{tracing::warn!(session=%name,code=%failure.code,"identidade da transferência não pôde ser conferida");(None,true)},
        }
    }
    /// A origem já aceitaria a transferência agora (livre, sem pergunta aberta); só confere, não para nada.
    pub(crate) async fn transfer_ready(&self, name: &str) -> Result<(), TransferError> {
        self.transfer_current(name)
            .await
            .map(|_| ())
            .map_err(transfer_error)
    }
    /// Entrada interna usada pela troca automática por limite (`limit_switch`): resolve automaticamente
    /// a origem viva (`source_life` e `source_jsonl`) da sessão em qualquer um dos 4 harnesses e valida
    /// cota apenas com cache (`cached_only = true`), sem bloquear em rede.
    pub(crate) async fn transfer_for_limit_switch(
        &self,
        name: &str,
        credential_id: String,
        model: Option<String>,
        effort: Option<String>,
        service: AccountService,
        models: Arc<crate::dictation::catalog::Models>,
    ) -> Result<Value, TransferError> {
        let current = self.transfer_current(name).await.map_err(transfer_error)?;
        let env = self.codex_environment();
        let source_jsonl = current_source(&current, &env).to_string_lossy().into_owned();
        let source_life = source_life_for_current(&current);
        let request = Request {
            credential_id,
            source_life,
            source_jsonl: (!source_jsonl.is_empty()).then_some(source_jsonl),
            model,
            effort,
            when_idle: false,
        };
        if !request.valid() {
            return Err(error("session_transfer_unknown_account").with_status(400));
        }
        self.transfer_with_quota_mode(name, request, service, models, true).await
    }

    pub(crate) async fn transfer_to_codex(
        &self,
        name: &str,
        request: Request,
        service: AccountService,
        models: Arc<crate::dictation::catalog::Models>,
    ) -> Result<Value, TransferError> {
        self.transfer_with_quota_mode(name, request, service, models, false).await
    }

    async fn transfer_with_quota_mode(
        &self,
        name: &str,
        request: Request,
        service: AccountService,
        models: Arc<crate::dictation::catalog::Models>,
        cached_only: bool,
    ) -> Result<Value, TransferError> {
        let env = self.codex_environment();
        let store = store(&env.home);
        let op = operation(&env.home, name);
        let _op = op.try_lock().map_err(|_| error("session_transfer_busy"))?;
        if self.transfer_blocked(name).await {
            return Err(error("session_transfer_busy"));
        }
        // A troca do seletor à espera só deixa passar a transferência dela: a direta levaria a fila segurada a outro destino.
        if !request.when_idle && self.handoff_held(name) {
            return Err(error("session_transfer_busy"));
        }
        self.ingress()
            .hold_transfer(name, Duration::from_secs(60))
            .await
            .map_err(|_| error("session_transfer_gate_unavailable").with_status(503))?;
        let result = self
            .transfer_locked(name, request, service, models, &store, cached_only)
            .await;
        if !self.transfer_blocked(name).await {
            self.ingress().release_transfer(name);
        }
        result
    }

    async fn transfer_locked(
        &self,
        name: &str,
        request: Request,
        service: AccountService,
        models: Arc<crate::dictation::catalog::Models>,
        store: &Store,
        cached_only: bool,
    ) -> Result<Value, TransferError> {
        let current = self
            .transfer_current(name)
            .await
            .map_err(transfer_error)?;
        if current.spec.read_only {
            return Err(error("session_transfer_read_only"));
        }
        if matches!(current.spec.account, Account::Engine { .. }) {
            return Err(error("session_transfer_source_changed"));
        }
        let env = self.codex_environment();
        let source = current_source(&current,&env);
        let source_life_matches = request.source_life == format!("k:{}", current.spec.key)
            || matches!(&current.life,Life::Terminal{target} if request.source_life==format!("t:{}",target.binding.created))
            || matches!(&current.life,Life::Antigravity{meta:None,..} | Life::Kimi{..} if request.source_life == super::super::other_terminal::lifecycle_id(&current.spec.key,current.generation));
        let source_path_matches = if source.as_os_str().is_empty() {
            request.source_jsonl().is_none()
        } else {
            request.source_jsonl().is_some_and(|req| {
                crate::accounts::catalog::resolved(&source)
                    == crate::accounts::catalog::resolved(Path::new(req))
            })
        };
        if !source_life_matches || !source_path_matches {
            return Err(error("session_transfer_source_changed"));
        }
        let canonical = permission(&current)?;
        match request.target() {
            Some(Target::Claude) => {
                return self.transfer_to_claude(name,request,service,models,store,current,source,canonical,cached_only).await;
            }
            Some(Target::Antigravity) => {
                return self.transfer_to_antigravity(name,request,service,store,current,source,canonical,cached_only).await;
            }
            Some(Target::Kimi) => {
                return self.transfer_to_kimi(name,request,service,store,current,source,canonical,cached_only).await;
            }
            Some(Target::OpenCode) => {
                return self.transfer_to_opencode(name,request,store,current,source,canonical).await;
            }
            Some(Target::Codex) => {}
            // Quem chama já passou por `valid`; destino desconhecido nunca cai no Codex.
            None => return Err(error("session_transfer_unknown_account").with_status(400)),
        }
        let (permission, collaboration) = map_to_codex_permission(canonical);
        let (account, codex_version) = check_target(&service, &request.credential_id, cached_only).await?;
        let (catalog, _) = models
            .get(
                &service,
                &tokio::sync::Semaphore::new(1),
                "codex",
                &account.home,
                false,
            )
            .await
            .map_err(|_| error("session_transfer_native_unavailable"))?;
        crate::dictation::catalog::validate(
            &catalog,
            request.model.as_deref(),
            request.effort.as_deref(),
            None,
        )
        .map_err(|_| error("session_transfer_invalid_model_choice"))?;
        let handoff = request.when_idle && self.handoff_held(name);
        let held = handoff || self.limit_held(name);
        self.transfer_queue_empty_for(name, &current.spec.key, handoff).await?;
        // Reconfere sob a mesma porta depois das consultas à conta.
        let fresh = self
            .transfer_current(name)
            .await
            .map_err(transfer_error)?;
        if !unchanged_source(&current,&fresh,&self.codex_environment()) {
            return Err(error("session_transfer_source_changed"));
        }
        let origin = origin_metadata(name, &current, &source, &env);
        let id = hangar_core::ids::uuid4(&crate::mods::state::random_hex(16));
        let mut record = TransferRecord {
            id,
            name: name.into(),
            source_life: request.source_life,
            phase: TransferPhase::Preparing,
            source: None,
            origin_meta: origin,
            destination_meta: None,
            boundary: None,
            error_code: None,
            inline_pending: None,
        };
        let (root, original) = source_root_and_original(&current, &record.origin_meta);
        let lives = if root > 0 {
            processes(root)?
        } else {
            json!({})
        };
        store.prepare_runtime(&record.id, original, lives)?;
        let mut private = store.runtime(&record.id)?;
        private["spec"] = serde_json::to_value(&current.spec)
            .map_err(|_| error("session_transfer_invalid_record"))?;
        private["settings"] = current.settings.clone().unwrap_or(Value::Null);
        private["source_provider"] = json!(current.spec.provider.name());
        private["source_path"] = json!(source);
        if source.as_os_str().is_empty() || !source.is_file() {
            private["source_empty"] = json!(true);
        }
        if root > 0 {
            private["root_pid"] = json!(root);
        }
        store.write_runtime(&record.id, &private)?;
        store.save(&record)?;
        let outcome=async {
            self.stop_claude(name,&current,Surface::Terminal).await.map_err(|_|error("session_transfer_source_not_stopped"))?;
            private["source_stopped"]=json!(true);store.write_runtime(&record.id,&private)?;
            record.phase=TransferPhase::SourceStopped;store.save(&record)?;
            // O que chegou à fila na espera é mais velho que o terminal do Codex, que só entrega o que nasceu depois dele.
            // A vida sem terminal já podou o que era de antes dela; a com terminal, não: o corte é o da folga dela.
            if held {
                let since=match &current.life {Life::Terminal{target}=>target.created-900.0,_=>0.0};
                self.restamp_asleep(&current.spec.key,since,true).await.map_err(|_|error("session_transfer_queue_unavailable"))?;
            }
            let context = self.prepare_portable_context(store, &mut record, &source, &current).await?;
            let omitted_images = context.as_ref().map_or(0, |c| c.omitted_images);
            let watcher = self.watcher_ref().ok_or_else(|| error("session_transfer_native_unavailable"))?;
            let (thread_id, rollout_path, effective_model, effective_effort) = if let Some(context) = context {
                let context_overrides = crate::runtime::codex_launch::context_overrides(
                    &account.home,
                    &hangar_core::account_env::runtime_config(&service.env),
                );
                let options = ImportOptions {
                    cwd: current.spec.cwd.clone(),
                    account_home: account.home.to_string_lossy().into_owned(),
                    account_id: account.id.clone(),
                    transfer_id: record.id.clone(),
                    model: request.model,
                    effort: request.effort,
                    permission_mode: permission.into(),
                    collaboration_mode: collaboration.into(),
                    extended_context: !context_overrides.is_empty(),
                };
                let limit = hangar_codex_transfer::import_output_limit(&context);
                let mut client = ImportClient::open(service, models, &account, &record, limit, codex_version, &context_overrides).await?;
                let imported = async {
                    client.request("initialize", json!({"clientInfo":{"name":"hangar","title":null,"version":"0.1.0"},"capabilities":{"experimentalApi":true}})).await?;
                    client.client.notify("initialized", json!({})).await.map_err(|_| error("session_transfer_native_unavailable"))?;
                    hangar_codex_transfer::prepare_import(&mut client, &options, &context).await
                }.await;
                let cleanup = client.close().await;
                let prepared = imported?;
                cleanup?;
                record = store.load(&record.id)?.ok_or_else(|| error("session_transfer_invalid_record"))?;
                let mut meta = record.destination_meta.clone().ok_or_else(|| error("session_transfer_invalid_record"))?;
                for (key, value) in [
                    ("name", json!(name)),
                    ("provider", json!("codex")),
                    ("key", json!(current.spec.key)),
                    ("headless", json!(current.spec.surface == Surface::Headless)),
                    ("jev", json!(current.spec.jev)),
                    ("lifecycle_id", json!(format!("k:{}", current.spec.key))),
                    ("previous_non_plan", if collaboration == "plan" { json!(permission) } else { Value::Null }),
                ] {
                    meta[key] = value;
                }
                if omitted_images > 0 { meta["images_omitted"] = json!(true); }
                record.destination_meta = Some(meta.clone());
                record.phase = TransferPhase::Imported;
                store.save(&record)?;
                meta["collaboration_mode"] = json!(collaboration);
                let _round = watcher.misses.lock().await;
                watcher.adopt_transfer(self, name, meta.as_object().ok_or_else(|| error("session_transfer_invalid_record"))?)
                    .await
                    .map_err(|_| error("session_transfer_native_import_failed"))?;
                (prepared.thread_id, prepared.rollout_path, Some(prepared.model), prepared.effort)
            } else {
                // Sessão vazia: abre a thread nova direto no ator definitivo sem passar pelo ImportClient
                // temporário (thread/start sem turno nem itens não cria rollout em disco para posterior resume).
                let mut meta = json!({
                    "name": name,
                    "provider": "codex",
                    "thread_id": Value::Null,
                    "rollout_path": "",
                    "cwd": current.spec.cwd,
                    "codex_home": account.home.to_string_lossy().into_owned(),
                    "codex_account": account.id,
                    "model": request.model,
                    "effort": request.effort,
                    "permission_mode": permission,
                    "tool_output_token_limit": Value::Null,
                    "transfer_id": record.id,
                    "key": current.spec.key,
                    "headless": current.spec.surface == Surface::Headless,
                    "jev": current.spec.jev,
                    "lifecycle_id": format!("k:{}", current.spec.key),
                    "previous_non_plan": if collaboration == "plan" { json!(permission) } else { Value::Null },
                });
                record.destination_meta = Some(meta.clone());
                record.phase = TransferPhase::Imported;
                store.save(&record)?;
                meta["collaboration_mode"] = json!(collaboration);
                let adopted = {
                    let _round = watcher.misses.lock().await;
                    watcher.adopt_transfer(self, name, meta.as_object().ok_or_else(|| error("session_transfer_invalid_record"))?)
                        .await
                        .map_err(|_| error("session_transfer_native_import_failed"))?
                };
                let resolved_model = adopted.model.or(request.model);
                let resolved_effort = adopted.effort.or(request.effort);
                let rollout = adopted.rollout_path.unwrap_or_default();
                if let Some(saved_meta) = record.destination_meta.as_mut() {
                    saved_meta["thread_id"] = json!(adopted.thread_id);
                    saved_meta["rollout_path"] = json!(rollout);
                    saved_meta["model"] = json!(resolved_model);
                    saved_meta["effort"] = json!(resolved_effort);
                }
                (adopted.thread_id, rollout, resolved_model, resolved_effort)
            };
            record.phase=TransferPhase::Publishing;store.save(&record)?;
            if let Some(snapshot)=&record.source {
                hangar_conversation_transfer::verify_source(snapshot)?;
                let private = store.runtime(&record.id)?;
                // O bruto e o snapshot normalizado têm digests diferentes.
                let expected = private["source_digest"]
                    .as_str()
                    .or_else(|| (current.spec.provider == crate::session_open::AgentProvider::Claude).then_some(snapshot.digest.as_str()));
                if let Some(expected) = expected
                    && !source.as_os_str().is_empty()
                    && digest(&std::fs::read(&source).map_err(|_|error("session_transfer_source_changed"))?) != expected
                {
                    return Err(error("session_transfer_source_changed"));
                }
            }
            let mut next=current.spec.clone();next.provider=crate::session_open::AgentProvider::Codex;next.account=Account::Codex{account_id:account.id.clone()};next.account_source=crate::session_open::AccountSource::Explicit;next.model=effective_model.clone();next.effort=effective_effort.clone();next.conversation=Some(thread_id);next.permission_mode=PermissionMode::codex(permission);next.subagent_model=None;next.customizations=None;
            crate::session_open::record::write(&env.home,&next).map_err(|_|error("session_transfer_publish_failed"))?;
            self.cleanup_origin_sidecar(
                name,
                &current,
                crate::session_open::AgentProvider::Codex,
                next.surface,
            )
            .await;
            if record.source.is_some() {
                let mut complete=record.clone();complete.phase=TransferPhase::Complete;
                crate::speech::history::transfer_history::verify_boundary(&serde_json::to_value(&complete).map_err(|_|error("session_transfer_invalid_record"))?,Path::new(&rollout_path),&account.home).map_err(|_|error("session_transfer_import_persistence_mismatch"))?;
            }
            record.phase=TransferPhase::Complete;store.save(&record)?;
            Ok(json!({"ok":true,"provider":"codex","conta":request.credential_id,"model":effective_model,"effort":effective_effort,"transfer_id":record.id,"images_omitted":omitted_images > 0}))
        }.await;
        if let Err(cause) = outcome {
            record = match store.load(&record.id) {
                Ok(saved) => saved.unwrap_or(record),
                Err(failure) => {
                    tracing::warn!(transfer=%record.id,code=%failure.code,"registro não pôde ser relido; restauração usa a etapa confirmada em memória");
                    record
                }
            };
            record.error_code = Some(cause.code.clone());
            self.restore_transfer_record(store, &mut record).await?;
            return Err(cause);
        }
        outcome
    }

    async fn transfer_queue_empty_for(&self, name: &str, key: &str, handoff: bool) -> Result<(), TransferError> {
        let held = handoff || self.limit_held(name);
        self.transfer_queue_empty(name, key, held).await
    }

    /// Com a fila segurada para a troca, só a linha entregue e ainda não confirmada segura: a que espera
    /// entrega vai ao Codex.
    async fn transfer_queue_empty(&self, name: &str, key: &str, held: bool) -> Result<(), TransferError> {
        let queue = self.codex_environment().claude_base.join(".hangar-queue");
        let (state, _) = super::super::codex_terminal::queue_files(&queue, key);
        let name = name.to_owned();
        let rows = tokio::task::spawn_blocking(move || {
            match super::super::queue::load_state_sqlite(&state) {
                Ok(Some(loaded)) => return Ok(Value::Array(loaded.rows)),
                Err(_) => return Err(error("session_transfer_queue_pending")),
                Ok(None) => {}
            }
            // Ausência confirmada no SQLite: tenta o JSON legado (completo ou parcial com `rows`) e só então a projeção.
            match super::super::queue::read_replaced(&state) {
                Ok(raw) => {
                    let parsed: Value = serde_json::from_slice(&raw)
                        .map_err(|_| error("session_transfer_queue_pending"))?;
                    parsed
                        .get("rows")
                        .cloned()
                        .ok_or_else(|| error("session_transfer_queue_pending"))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let path = queue.join(format!("{name}.jsonl"));
                    match std::fs::read_to_string(path) {
                        Ok(raw) => Ok(Value::Array(
                            raw.lines()
                                .map(serde_json::from_str)
                                .collect::<Result<Vec<Value>, _>>()
                                .map_err(|_| error("session_transfer_queue_pending"))?,
                        )),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!([])),
                        Err(_) => Err(error("session_transfer_queue_pending")),
                    }
                }
                Err(_) => Err(error("session_transfer_queue_pending")),
            }
        })
        .await
        .map_err(|_| error("session_transfer_queue_pending"))??;
        if rows
            .as_array()
            .ok_or_else(|| error("session_transfer_queue_pending"))?
            .iter()
            .any(|r| blocks_transfer(r, held))
        {
            return Err(error("session_transfer_queue_pending"));
        }
        Ok(())
    }

    pub(crate) async fn recover_transfers(&self) {
        let store = store(&self.codex_environment().home);
        match store.scan_incomplete() {
            Ok(scan) => {
                for id in scan.invalid_ids {
                    tracing::warn!(transfer=%id,code="session_transfer_invalid_record","registro inválido não pôde ser recuperado");
                }
                for record in scan.records {
                    if let Err(e) = self.recover_transfer(record).await {
                        tracing::warn!(code=%e.code,"transferência interrompida não pôde ser recuperada");
                    }
                }
            }
            Err(e) => tracing::warn!(code=%e.code,"registros de transferência ilegíveis"),
        }
    }
    pub(crate) async fn recover_transfer(
        &self,
        mut record: TransferRecord,
    ) -> Result<Value, TransferError> {
        let env = self.codex_environment();
        let store = store(&env.home);
        let op = operation(&env.home, &record.name);
        let _op = op.try_lock().map_err(|_| error("session_transfer_busy"))?;
        if self
            .transfer_key(&record.name)
            .await?
            .as_ref()
            .is_some_and(|key| record.origin_meta["key"] != *key)
        {
            record.phase = TransferPhase::RestoreFailed;
            record.error_code = Some("session_transfer_source_changed".into());
            store.save(&record)?;
            return Err(error("session_transfer_source_changed"));
        }
        // Uma recuperação anterior pode ter conservado a retenção na mesma instância.
        if !self.ingress().held(&record.name) {
            self.ingress()
                .hold_transfer(&record.name, Duration::from_secs(60))
                .await
                .map_err(|_| error("session_transfer_gate_unavailable"))?;
        }
        let provider=self.restore_transfer_record(&store, &mut record).await?;
        self.ingress().release_transfer(&record.name);
        Ok(json!({"ok":true,"provider":provider.name(),"transfer_id":record.id}))
    }

    async fn restore_transfer_record(
        &self,
        store: &Store,
        record: &mut TransferRecord,
    ) -> Result<crate::session_open::AgentProvider, TransferError> {
        if let Some(failure) = store.begin_restore(record)? {
            tracing::warn!(transfer=%record.id,code=%failure.code,cause=?record.error_code,"etapa de restauração não gravada; origem ainda será recuperada");
        }
        let restored = self.restore_transfer_inner(store, record).await;
        let provider=restored.as_ref().ok().copied();
        store.finish_restore(record,restored.map(|_|()))?;
        provider.ok_or_else(||error("session_transfer_restore_failed"))
    }

    async fn restore_transfer_inner(
        &self,
        store: &Store,
        record: &TransferRecord,
    ) -> Result<crate::session_open::AgentProvider, TransferError> {
        let mut private = store.runtime(&record.id)?;
        if private["import_launching"] == true {
            return Err(error("session_transfer_import_cleanup_unconfirmed"));
        }
        if private["import_stopped"] != true
            && let Some(pid) = private["import_pid"].as_i64()
        {
            let recorded = private["import_processes"][pid.to_string()]["started"]
                .as_f64()
                .ok_or_else(|| error("session_transfer_process_identity_unknown"))?;
            let absent =
                super::super::lifecycle::process_absent(&SystemProcs::default(), pid, recorded)
                    .map_err(|_| error("session_transfer_process_identity_unknown"))?;
            if !absent {
                if private["import_processes"][pid.to_string()]["command"].as_str()
                    != Some(command_digest(pid)?.as_str())
                {
                    return Err(error("session_transfer_process_identity_changed"));
                }
                let live = processes(pid)?;
                let saved = private["import_processes"]
                    .as_object_mut()
                    .ok_or_else(|| error("session_transfer_invalid_record"))?;
                saved.extend(live.as_object().cloned().unwrap_or_default());
                private["import_tree_final"] = json!(true);
                store.write_runtime(&record.id, &private)?;
            } else if private["import_tree_final"] != true {
                return Err(error("session_transfer_import_cleanup_unconfirmed"));
            }
            stop_recorded(&private["import_processes"]).await?;
            private["import_stopped"] = json!(true);
            store.write_runtime(&record.id, &private)?;
        }
        let name = &record.name;
        let env = self.codex_environment();
        let spec: SessionSpec = if private.get("spec").is_some() {
            serde_json::from_value(private["spec"].clone())
                .map_err(|_| error("session_transfer_invalid_record"))?
        } else {
            let mut spec =
                crate::session_open::record::claude_from_meta(&record.origin_meta, name, 0.0)
                    .map_err(|_| error("session_transfer_invalid_record"))?;
            if record.origin_meta["headless"] == false {
                spec.surface = Surface::Terminal;
            }
            spec
        };
        // A vida nova com o mesmo nome pertence a outra sessão e não é encerrada.
        if let Some(current) = crate::session_open::record::live(&env.home, name)
            .map_err(|_| error("session_transfer_source_changed"))?
            && current.key != spec.key
        {
            return Err(error("session_transfer_source_changed"));
        }
        if let Some(meta) = super::super::codex_sidecar::read(&super::super::codex_sidecar::path(
            &super::super::codex_sidecar::dir(&env.home),
            name,
        )).map_err(|_| error("session_transfer_import_cleanup_unconfirmed"))? {
            let is_origin_codex = spec.provider == crate::session_open::AgentProvider::Codex
                && meta.get("key").and_then(Value::as_str) == Some(spec.key.as_str())
                && private["source_stopped"] != true;
            if !is_origin_codex {
                if meta.get("transfer_id").and_then(Value::as_str) != Some(&record.id) {
                    return Err(error("session_transfer_source_changed"));
                }
                self.watcher_ref()
                    .ok_or_else(|| error("session_transfer_native_unavailable"))?
                    .abort_transfer(self, name, &record.id)
                    .await
                    .map_err(|_| error("session_transfer_import_cleanup_unconfirmed"))?;
            }
        }
        if let Some(source) = &record.source {
            hangar_conversation_transfer::verify_source(source)?;
            let expected = private["source_digest"]
                .as_str()
                .or_else(|| (spec.provider == crate::session_open::AgentProvider::Claude).then_some(source.digest.as_str()));
            if let Some(expected) = expected {
                let raw = std::fs::read(
                    record.origin_meta["jsonl"]
                        .as_str()
                        .ok_or_else(|| error("session_transfer_invalid_record"))?,
                )
                .map_err(|_| error("session_transfer_source_changed"))?;
                if digest(&raw) != expected {
                    return Err(error("session_transfer_source_changed"));
                }
            }
        }
        if spec.provider == crate::session_open::AgentProvider::Antigravity {
            self.restore_antigravity_transfer(store,record,&private,&spec).await?;
            return Ok(spec.provider);
        }
        if spec.provider == crate::session_open::AgentProvider::Codex {
            self.restore_codex_transfer(record, &private, &spec).await?;
            return Ok(spec.provider);
        }
        if spec.provider == crate::session_open::AgentProvider::Kimi {
            self.restore_kimi_transfer(record, &private, &spec).await?;
            return Ok(spec.provider);
        }
        if spec.provider == crate::session_open::AgentProvider::OpenCode {
            self.restore_opencode_transfer(record, &private, &spec).await?;
            return Ok(spec.provider);
        }
        self.cleanup_failed_destination(record, &spec).await?;
        let sid = record.origin_meta["session_id"]
            .as_str()
            .ok_or_else(|| error("session_transfer_invalid_record"))?
            .to_owned();
        // Uma parada recusada conserva a origem viva: não abre outra por cima dela.
        if let Ok(current) = self.claude_current(name, BusyCheck::Skip, false).await {
            if current.spec.key != spec.key || current.sid != sid {
                return Err(error("session_transfer_source_changed"));
            }
            let alive = match &current.life {
                Life::Terminal { .. } => true,
                Life::Headless { .. } => self
                    .claude_headless_view(name)
                    .await
                    .is_some_and(|(_, view)| view["alive"] == true),
                _ => false,
            };
            if alive {
                return Ok(spec.provider);
            }
        }
        // Na subida a origem ainda não foi adotada; sem parada confirmada, a raiz viva prova que ela segue.
        if private["source_stopped"] != true
            && let Some(root) = private["root_pid"].as_i64()
            && recorded_alive(&private["processes"], root)?
        {
            return Ok(spec.provider);
        }
        stop_recorded(&private["processes"]).await?;
        let generation = self
            .queue_generation(&spec.key)
            .await
            .map_err(transfer_error)?;
        let original = private["original"].clone();
        let current = Current {
            spec: spec.clone(),
            sid: sid.clone(),
            generation,
            life: Life::Headless {
                meta: original,
                open: false,
            },
            previous_non_plan: record.origin_meta["previous_non_plan"]
                .as_str()
                .map(str::to_owned),
            settings: private.get("settings").filter(|v| !v.is_null()).cloned(),
        };
        let start = self
            .prepare_start(name, &spec, &current, &sid, None)
            .await
            .map_err(|_| error("session_transfer_restore_failed"))?;
        self.start_claude(name, &spec, start, &sid)
            .await
            .map_err(|_| error("session_transfer_restore_failed"))?;
        crate::session_open::record::write(&env.home, &spec)
            .map_err(|_| error("session_transfer_restore_failed"))?;
        Ok(spec.provider)
    }
}

impl RuntimeRegistry {
    pub(super) async fn transfer_current(&self, name:&str) -> Result<Current,RuntimeError> {
        use super::super::gateway::EntryHandle;
        let open = match self.writable(name).await {
            Some(open) => Some(open),
            None => {
                // Re-sonda sessão em abertura sem liberar a porta: se o 1º turno ou o onboarding acabou de
                // começar, ela é promovida para `entries` e cai nas guardas completas abaixo.
                if self.other_opening(name).await.is_some() {
                    let _ = self.adopt_other_entered(name).await;
                }
                self.writable(name).await
            }
        };
        let Some(open) = open else {
            if let Some(opening) = self.other_opening(name).await
                && matches!(
                    opening.spec.provider,
                    crate::session_open::AgentProvider::Antigravity | crate::session_open::AgentProvider::Kimi
                )
            {
                let Some(agent) = opening.agent else {
                    return Err(busy("erro_sessao_iniciando"));
                };
                let absent = tokio::task::spawn_blocking(move || {
                    super::super::lifecycle::process_absent(&SystemProcs::default(), agent.pid, agent.birth)
                })
                .await
                .map_err(|_| refused("lifecycle_process_read", "falha ao conferir o agente"))?
                .map_err(|_| refused("lifecycle_process_read", "falha ao conferir o agente"))?;
                if absent {
                    return Err(refused("runtime_binding", "a origem mudou"));
                }
                let env = self.codex_environment();
                let mut spec = crate::session_open::record::read(&env.home, &opening.spec.key)
                    .map_err(|_| refused("session_spec_read", "o registro da sessão não foi lido"))?
                    .filter(|s| s.provider == opening.spec.provider && s.name == name)
                    .unwrap_or_else(|| opening.spec.clone());
                if spec.read_only {
                    return Err(refused("session_transfer_read_only", "a sessão é somente leitura"));
                }
                let held = self.queue_held(name);
                self.transfer_queue_empty(name, &spec.key, held)
                    .await
                    .map_err(|_| busy("erro_fila_pendente"))?;
                // Captura o pane vivo para recusar onboarding, turno ativo ou diálogo aberto e ler o modo efetivo.
                let pane = {
                    let (program, prefix) = opening
                        .binding
                        .mux_argv
                        .split_first()
                        .ok_or_else(|| busy("erro_sessao_iniciando"))?;
                    let mut argv: Vec<String> = Vec::with_capacity(prefix.len() + 5);
                    argv.push(program.clone());
                    argv.extend(prefix.iter().cloned());
                    argv.extend(["capture-pane".into(), "-p".into(), "-t".into(), opening.pane_address.clone()]);
                    let output = crate::session_open::terminal::ProcessMux::default().run(argv).await;
                    if output.code != Some(0) || output.stdout.trim().is_empty() {
                        return Err(busy("erro_sessao_iniciando"));
                    }
                    output.stdout
                };
                let transcript_provider = match spec.provider {
                    crate::session_open::AgentProvider::Antigravity => hangar_transcript::Provider::Antigravity,
                    _ => hangar_transcript::Provider::Kimi,
                };
                if spec.provider == crate::session_open::AgentProvider::Antigravity
                    && (crate::terminal_state::agy_terms(&pane).is_some()
                        || crate::terminal_state::agy_onboarding_list(&pane).is_some())
                {
                    return Err(busy("erro_sessao_esperando_resposta"));
                }
                let analysis = hangar_other_terminal_policy::screen(transcript_provider, &pane);
                if analysis.question.is_some() || analysis.overlay || analysis.state == "awaiting_input" {
                    return Err(busy("erro_sessao_esperando_resposta"));
                }
                if analysis.state != "idle" {
                    return Err(busy("erro_sessao_trabalhando"));
                }
                spec.surface = Surface::Terminal;
                let (life, previous_non_plan) = match spec.provider {
                    crate::session_open::AgentProvider::Antigravity => {
                        if let Some(footer) = crate::terminal_state::agy_footer(&pane) {
                            if spec.permission_mode != Some(PermissionMode::BypassPermissions)
                                && let Some(mode) = footer.mode.and_then(PermissionMode::antigravity)
                            {
                                spec.permission_mode = Some(mode);
                            }
                            if !footer.model.is_empty() {
                                spec.model = Some(footer.model_id());
                            }
                        }
                        if spec.permission_mode.is_none() {
                            spec.permission_mode = Some(PermissionMode::Manual);
                        }
                        let prev = (spec.permission_mode == Some(PermissionMode::Plan)).then(|| "manual".to_owned());
                        (Life::Antigravity { transcript: PathBuf::new(), meta: None, root: agent.pid }, prev)
                    }
                    _ => (Life::Kimi { transcript: PathBuf::new(), root: agent.pid }, None),
                };
                return Ok(Current {
                    spec,
                    sid: String::new(),
                    generation: opening.binding.generation,
                    life,
                    previous_non_plan,
                    settings: None,
                });
            }
            return self.claude_current(name,BusyCheck::Refuse,false).await;
        };
        if open.provider == "claude" {
            return self.claude_current(name, BusyCheck::Refuse, false).await;
        }
        if !open.healthy || open.busy { return Err(busy("erro_sessao_iniciando")); }
        let env = self.codex_environment();
        let held = self.queue_held(name);
        match open.provider.as_str() {
            "antigravity" => {
                let mut spec = crate::session_open::record::read(&env.home,&open.key)
                    .map_err(|_|refused("session_spec_read","o registro da sessão não foi lido"))?
                    .filter(|s|s.provider == crate::session_open::AgentProvider::Antigravity && s.name == name)
                    .ok_or_else(||refused("runtime_binding","a origem mudou"))?;
                let (transcript,sid,meta,root) = match open.handle {
                    EntryHandle::OtherTerminal { target,handle } => {
                        if super::super::other_terminal::targets::is_onboarding(&target) {
                            return Err(busy("erro_sessao_esperando_resposta"));
                        }
                        let snapshot = handle.snapshot().await?;
                        let state = &snapshot["view"]["public_state"];
                        if state["state"] != "idle" || !state["question"].is_null() { return Err(busy("erro_sessao_trabalhando")); }
                        let conversation = hangar_antigravity::paths::conversation_of_transcript(&target.transcript)
                            .ok_or_else(|| refused("lifecycle_conversation", "a conversa ainda não foi identificada"))?;
                        let mode = if spec.permission_mode == Some(PermissionMode::BypassPermissions) {
                            PermissionMode::BypassPermissions
                        } else {
                            let probe_mode = state["claude_permission_mode"]
                                .as_str()
                                .and_then(PermissionMode::antigravity)
                                .or(spec.permission_mode)
                                .unwrap_or(PermissionMode::Manual);
                            let probe_id = format!("agy-transfer:{}", crate::mods::state::random_hex(8));
                            let ready = handle
                                .control(
                                    probe_id,
                                    "set_permission_mode".into(),
                                    json!({"mode": probe_mode.name(), "reopen": true}),
                                )
                                .await?;
                            if ready.disposition != crate::runtime::protocol::Disposition::Accepted
                                || ready.payload["requires_reopen"] != true
                            {
                                let code = ready.payload["error_code"]
                                    .as_str()
                                    .unwrap_or("erro_permissao_leitura");
                                return Err(RuntimeError::new(
                                    code,
                                    "a tela do Antigravity não permite fechar o terminal agora",
                                ));
                            }
                            ready.payload["current"]
                                .as_str()
                                .and_then(PermissionMode::antigravity)
                                .unwrap_or(probe_mode)
                        };
                        spec.permission_mode = Some(mode);
                        if let Some(model) = snapshot.pointer("/view/public_state/footer_model/name").and_then(Value::as_str).filter(|model|!model.is_empty()) {
                            let footer = crate::terminal_state::AgyFooter {mode:None,model:model.into(),effort:snapshot.pointer("/view/public_state/footer_model/effort").and_then(Value::as_str).map(str::to_owned)};
                            spec.model = Some(footer.model_id());
                        }
                        (target.transcript.clone(),conversation,None,target.agent_pid)
                    },
                    EntryHandle::Headless(handle) => {
                        let view = handle.view().await?;
                        if view["ready"] != true || view["alive"] != true { return Err(busy("erro_sessao_iniciando")); }
                        if view["in_progress"] == true { return Err(busy("erro_sessao_trabalhando")); }
                        if view["pending"].as_array().is_some_and(|rows|!rows.is_empty()) || !view["question"].is_null() {
                            return Err(busy("erro_sessao_esperando_resposta"));
                        }
                        let meta = self.antigravity_headless_meta(name).await.ok_or_else(||refused("runtime_binding","a origem mudou"))?;
                        let sid = meta["conversation_id"].as_str().filter(|s|hangar_antigravity::paths::valid_conversation_id(s))
                            .ok_or_else(||refused("lifecycle_conversation","a conversa ainda não foi identificada"))?.to_owned();
                        let transcript = Path::new(meta["brain_dir"].as_str().ok_or_else(||refused("launch_meta","a pasta da conversa não foi identificada"))?)
                            .join(&sid).join(".system_generated/logs/transcript_full.jsonl");
                        spec.permission_mode = Some(super::super::antigravity_launch::stored_mode(&meta)?);
                        if let Some(model) = meta["model"].as_str().filter(|model|!model.is_empty()) { spec.model = Some(model.into()); }
                        let root = meta["cano"]["pid"].as_i64().unwrap_or(0);
                        (transcript,sid,Some(meta),root)
                    },
                    _ => return Err(refused("runtime_binding","a origem mudou")),
                };
                if spec.read_only { return Err(refused("session_transfer_read_only","a sessão é somente leitura")); }
                self.transfer_queue_empty(name,&spec.key,held).await.map_err(|_|busy("erro_fila_pendente"))?;
                let previous_non_plan = if spec.permission_mode == Some(PermissionMode::Plan) { Some("manual".into()) } else { None };
                Ok(Current { spec,sid,generation:open.generation,life:Life::Antigravity {transcript,meta,root},previous_non_plan,settings:None })
            }
            "codex" => {
                let (view, headless) = match &open.handle {
                    EntryHandle::Headless(handle) => (handle.view().await?, true),
                    EntryHandle::CodexTerminal { handle, .. } => (handle.view().await?, false),
                    _ => return Err(refused("runtime_binding", "a origem mudou")),
                };
                let engine_up = if headless { view["ready"] == true } else { view["connected"] == true };
                if view["alive"] != true || !engine_up { return Err(busy("erro_sessao_iniciando")); }
                if view["in_progress"] == true || view["deliverable"] == false { return Err(busy("erro_sessao_trabalhando")); }
                let has_items = |v: &Value| v.as_array().is_some_and(|a| !a.is_empty()) || v.as_object().is_some_and(|o| !o.is_empty());
                if has_items(&view["pending"]) || has_items(&view["async_questions"]) {
                    return Err(busy("erro_sessao_esperando_resposta"));
                }
                let sidecar_path = super::super::codex_sidecar::path(&super::super::codex_sidecar::dir(&env.home), name);
                let meta_map = tokio::task::spawn_blocking(move || super::super::codex_sidecar::read(&sidecar_path))
                    .await
                    .map_err(|_| refused("session_spec_read", "falha ao ler sidecar Codex"))?
                    .map_err(|_| refused("session_spec_read", "sidecar Codex ilegível"))?
                    .ok_or_else(|| refused("runtime_binding", "a origem mudou"))?;
                let meta = Value::Object(meta_map);
                if meta["key"].as_str() != Some(open.key.as_str()) {
                    return Err(refused("runtime_binding", "a origem mudou"));
                }
                let sid = meta["thread_id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| refused("lifecycle_conversation", "a conversa Codex ainda não foi identificada"))?
                    .to_owned();
                let rollout = PathBuf::from(
                    meta["rollout_path"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| refused("lifecycle_conversation", "o rollout Codex ainda não existe"))?,
                );
                let codex_home = PathBuf::from(
                    meta["codex_home"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| refused("launch_meta", "a conta Codex não foi identificada"))?,
                );
                let mut spec = crate::session_open::record::read(&env.home, &open.key)
                    .map_err(|_| refused("session_spec_read", "o registro da sessão não foi lido"))?
                    .filter(|s| s.provider == crate::session_open::AgentProvider::Codex && s.name == name)
                    .map_or_else(|| codex_spec_from_meta(name, &open.key, &meta), Ok)
                    .map_err(|error| refused("session_spec_read", &format!("o registro da sessão não foi lido: {error}")))?;
                spec.surface = if headless { Surface::Headless } else { Surface::Terminal };
                if let Some(model) = view["model"].as_str().filter(|m| !m.is_empty()) {
                    spec.model = Some(model.to_owned());
                }
                if let Some(effort) = view["effort"].as_str().filter(|e| !e.is_empty()) {
                    spec.effort = Some(effort.to_owned());
                }
                let stored_perm = super::super::codex_launch::stored_mode(&meta).unwrap_or("Ask for approval");
                let is_plan = view["mode"].as_str() == Some("plan");
                let previous_non_plan = if is_plan {
                    spec.permission_mode = Some(PermissionMode::Plan);
                    Some(stored_perm.to_owned())
                } else {
                    spec.permission_mode = PermissionMode::codex(stored_perm).or(Some(PermissionMode::AskForApproval));
                    None
                };
                if spec.read_only { return Err(refused("session_transfer_read_only", "a sessão é somente leitura")); }
                self.transfer_queue_empty(name, &spec.key, held).await.map_err(|_| busy("erro_fila_pendente"))?;
                let mut pids = Vec::new();
                for field in ["app_pid", "tui_pid", "launcher_pid"] {
                    if let Some(pid) = meta[field].as_i64().filter(|p| *p > 0) {
                        pids.push(pid);
                    }
                }
                let root = if headless {
                    meta["cano"]["pid"].as_i64().unwrap_or(0)
                } else {
                    pids.first().copied().unwrap_or(0)
                };
                Ok(Current {
                    spec,
                    sid,
                    generation: open.generation,
                    life: Life::Codex { rollout, meta, codex_home, headless, root, pids },
                    previous_non_plan,
                    settings: None,
                })
            }
            "kimi" => {
                let EntryHandle::OtherTerminal { target, handle } = open.handle else {
                    return Err(refused("runtime_binding", "a origem mudou"));
                };
                let snapshot = handle.snapshot().await?;
                let state = &snapshot["view"]["public_state"];
                if state["state"] != "idle" || !state["question"].is_null() {
                    return Err(busy("erro_sessao_trabalhando"));
                }
                let sid = target.binding.conversation.clone();
                if sid.is_empty() {
                    return Err(refused("lifecycle_conversation", "a conversa Kimi ainda não foi identificada"));
                }
                let mut spec = crate::session_open::record::read(&env.home, &open.key)
                    .map_err(|_| refused("session_spec_read", "o registro da sessão não foi lido"))?
                    .filter(|s| s.provider == crate::session_open::AgentProvider::Kimi && s.name == name)
                    .unwrap_or_else(|| {
                        let info = crate::transcript::InternalInfo {
                            provider: "kimi".into(),
                            jsonl: Some(target.transcript.clone()),
                            session_key: sid.clone(),
                            history: json!({}),
                            headless: false,
                            lifecycle_id: Some(super::super::other_terminal::lifecycle_id(&open.key, open.generation)),
                            cwd: Some(PathBuf::from(&target.cwd)),
                        };
                        kimi_spec_from_info(name, &open.key, &info)
                    });
                spec.surface = Surface::Terminal;
                if let Some(mode_str) = state["kimi_permission_mode"].as_str() {
                    spec.permission_mode = match mode_str {
                        "yolo" => Some(PermissionMode::Yolo),
                        "auto" => Some(PermissionMode::Auto),
                        "manual" | "default" => None,
                        _ => spec.permission_mode,
                    };
                }
                if let Some(model) = state["model"].as_str().filter(|m| !m.is_empty()) {
                    spec.model = Some(model.to_owned());
                }
                if spec.read_only { return Err(refused("session_transfer_read_only", "a sessão é somente leitura")); }
                self.transfer_queue_empty(name, &spec.key, held).await.map_err(|_| busy("erro_fila_pendente"))?;
                Ok(Current {
                    spec,
                    sid,
                    generation: open.generation,
                    life: Life::Kimi { transcript: target.transcript.clone(), root: target.agent_pid },
                    previous_non_plan: None,
                    settings: None,
                })
            }
            "opencode" => {
                use super::super::opencode_link;
                let EntryHandle::Headless(handle) = open.handle else {
                    return Err(refused("runtime_binding", "a origem mudou"));
                };
                let view = handle.view().await?;
                if view["in_progress"] == true { return Err(busy("erro_sessao_trabalhando")); }
                if view["pending"].as_array().is_some_and(|rows| !rows.is_empty()) { return Err(busy("erro_sessao_esperando_resposta")); }
                let meta = self.opencode_meta(name).await?
                    .filter(|meta| meta["key"].as_str() == Some(open.key.as_str()))
                    .ok_or_else(|| refused("runtime_binding", "a origem mudou"))?;
                let sid = meta["conversation_id"].as_str().filter(|id| hangar_opencode::client::valid_id("ses_", id))
                    .ok_or_else(|| refused("lifecycle_conversation", "a conversa ainda não foi identificada"))?.to_owned();
                // Com o serviço parado nada roda, e o espelho já tem a conversa: não é preciso subi-lo para sair dele.
                if opencode_link::serving(&self.opencode_hub(), &sid).await?.is_some() {
                    let behind = view["public_state"]["problema"] == super::super::opencode::BEHIND;
                    let (Some(children), true, false) = (view["subagents"].as_object(), view["deliverable"] == true, behind) else {
                        return Err(busy("erro_sessao_iniciando"));
                    };
                    if children.values().any(|child| child["state"] == "running") { return Err(busy("erro_sessao_trabalhando")); }
                }
                let mut spec = crate::session_open::record::read(&env.home, &open.key)
                    .map_err(|_| refused("session_spec_read", "o registro da sessão não foi lido"))?
                    .filter(|s| s.provider == crate::session_open::AgentProvider::OpenCode && s.name == name)
                    .ok_or_else(|| refused("runtime_binding", "a origem mudou"))?;
                spec.surface = if self.opencode_pane_open(name).await? { Surface::Terminal } else { Surface::Headless };
                let text = |field: &str| view[field].as_str().filter(|value| !value.is_empty()).map(str::to_owned);
                (spec.model, spec.effort) = (text("current_model"), text("effort"));
                spec.permission_mode = view["permission_mode"].as_str().and_then(PermissionMode::opencode);
                // O plano pode ter sido ligado no terminal: o modo combinado com a pessoa segue no arquivo.
                let previous_non_plan = (spec.permission_mode == Some(PermissionMode::Plan))
                    .then(|| meta["permission_mode"].as_str().filter(|mode| *mode != "plan").map(str::to_owned)).flatten();
                if spec.read_only { return Err(refused("session_transfer_read_only", "a sessão é somente leitura")); }
                self.transfer_queue_empty(name, &spec.key, held).await.map_err(|_| busy("erro_fila_pendente"))?;
                let transcript = super::super::opencode_launch::mirror_path(&env.home, &sid);
                Ok(Current { spec, sid, generation: open.generation, life: Life::OpenCode { transcript, meta }, previous_non_plan, settings: None })
            }
            _ => Err(refused("runtime_binding", "provedor não suportado na transferência")),
        }
    }

    async fn capture_transfer_source(&self, store:&Store, record:&mut TransferRecord, source:&Path, current:&Current) -> Result<bool,TransferError> {
        let env = self.codex_environment();
        let source_provider_str = current.spec.provider.name();
        let codex_home = codex_home_of(current);
        let claude_config_dir = current
            .spec
            .account
            .config_dir()
            .map(str::to_owned)
            .unwrap_or_else(|| env.claude_base.to_string_lossy().into_owned());
        let lifecycle_id = source_life_for_current(current);
        let prepared = compose_source_bytes(
            store,
            &env.home,
            &record.name,
            current.spec.provider,
            source,
            &current.sid,
            &current.spec.cwd,
            &lifecycle_id,
            codex_home,
            Some(claude_config_dir.as_str()),
            false,
        )?;
        let path = match prepared {
            SourceCapture::Empty => return Ok(false),
            SourceCapture::Normalized { raw, normalized } => {
                if let Some(raw) = raw {
                    if current.spec.provider != crate::session_open::AgentProvider::Claude {
                        let raw_path = store.base().join(format!("{}.{source_provider_str}.jsonl", record.id));
                        super::super::queue::atomic_write(&raw_path, &raw)
                            .map_err(|_| error("session_transfer_source_unreadable"))?;
                    }
                    let mut private = store.runtime(&record.id)?;
                    private["source_digest"] = json!(digest(&raw));
                    store.write_runtime(&record.id, &private)?;
                }
                let path = store.base().join(format!("{}.origin.jsonl", record.id));
                super::super::queue::atomic_write(&path, &normalized)
                    .map_err(|_| error("session_transfer_source_unreadable"))?;
                path
            }
            SourceCapture::RawFile => source.to_owned(),
        };
        *record = store.capture_snapshot_with_provider(record, &path, source_provider_str, Vec::new())?;
        Ok(true)
    }

    pub(super) async fn prepare_portable_context(
        &self,
        store: &Store,
        record: &mut TransferRecord,
        source: &Path,
        current: &Current,
    ) -> Result<Option<hangar_conversation_transfer::ImportedContext>, TransferError> {
        if !self.capture_transfer_source(store, record, source, current).await? {
            let mut private = store.runtime(&record.id)?;
            private["source_empty"] = json!(true);
            store.write_runtime(&record.id, &private)?;
            return Ok(None);
        }
        let header = crate::runtime::claude_reopen::dossier::collect_dossier_header(
            &current.spec.cwd,
            current.spec.provider.name(),
            &source.to_string_lossy(),
        );
        let snapshot_path = record
            .source
            .as_ref()
            .ok_or_else(|| error("session_transfer_invalid_record"))?
            .path
            .clone();
        let context = hangar_conversation_transfer::portable_dossier_snapshot(
            Path::new(&snapshot_path),
            &header,
            hangar_conversation_transfer::DEFAULT_HISTORY_BUDGET,
        )?;
        let Some(src) = record.source.as_mut() else {
            return Err(error("session_transfer_invalid_record"));
        };
        if src.digest != context.source_digest {
            return Err(error("session_transfer_source_changed"));
        }
        hangar_conversation_transfer::verify_source(src)?;
        // Apenas o item de cabeçalho (`history_coverage`) e nenhuma imagem: sem conteúdo conversacional real.
        if context.items.len() <= 1 && context.omitted_images == 0 {
            record.source = None;
            store.save(record)?;
            let mut private = store.runtime(&record.id)?;
            private["source_empty"] = json!(true);
            store.write_runtime(&record.id, &private)?;
            return Ok(None);
        }
        src.selected_uuids = context.selected_uuids.iter().cloned().collect();
        store.save(record)?;
        Ok(Some(context))
    }

    /// Na volta à conversa Claude de antes, só os turnos do outro agente depois do corte da ida.
    async fn turns_after_cut(&self, store: &Store, record: &TransferRecord, source: &Path, current: &Current)
        -> Result<Option<hangar_conversation_transfer::ImportedContext>, TransferError> {
        let env = self.codex_environment();
        let codex_home = codex_home_of(current);
        let SourceCapture::Normalized { normalized, .. } = compose_source_bytes(store, &env.home, &record.name, current.spec.provider, source,
            &current.sid, &current.spec.cwd, &source_life_for_current(current), codex_home, None, true)? else { return Ok(None) };
        let path = store.base().join(format!("{}.origin.jsonl", record.id));
        super::super::queue::atomic_write(&path, &normalized).map_err(|_| error("session_transfer_source_unreadable"))?;
        let header = crate::runtime::claude_reopen::dossier::collect_dossier_header(&current.spec.cwd, current.spec.provider.name(), &source.to_string_lossy());
        let context = hangar_conversation_transfer::portable_dossier_snapshot(&path, &header, hangar_conversation_transfer::DEFAULT_HISTORY_BUDGET);
        // O registro da volta não aponta para o recorte: ele não fica na pasta.
        if let Err(e) = std::fs::remove_file(&path) { tracing::warn!(transfer=%record.id,kind=?e.kind(),"recorte da volta ao Claude não foi apagado"); }
        let context = context?;
        Ok((context.items.len() > 1 || context.omitted_images > 0).then_some(context))
    }

    async fn restore_antigravity_transfer(&self,store:&Store,record:&TransferRecord,private:&Value,spec:&SessionSpec) -> Result<(),TransferError> {
        let env = self.codex_environment();
        if private["source_stopped"] != true {
            if let Some(root) = private["root_pid"].as_i64() && recorded_alive(&private["processes"],root)? { return Ok(()); }
            if self.antigravity_headless(&record.name).await.is_some() || self.other_info(&record.name).await.is_some() { return Ok(()); }
        }
        if let (Some(path),Some(expected)) = (private["source_path"].as_str(),private["source_digest"].as_str()) {
            let raw = std::fs::read(path).map_err(|_|error("session_transfer_source_unreadable"))?;
            if digest(&raw) != expected { return Err(error("session_transfer_source_changed")); }
        }
        stop_recorded(&private["processes"]).await?;
        self.cleanup_failed_destination(record, spec).await?;
        crate::session_open::record::write(&env.home,spec).map_err(|_|error("session_transfer_restore_failed"))?;
        if spec.surface == Surface::Headless {
            let mut meta = private["original"].clone();
            meta.as_object_mut().ok_or_else(||error("session_transfer_invalid_record"))?.remove("cano");
            super::super::codex_sidecar::put(&super::super::antigravity_sidecar::dir(&env.home),&record.name,meta.as_object().unwrap())
                .map_err(|_|error("session_transfer_restore_failed"))?;
            self.open_antigravity_headless(&record.name).await.ok_or_else(||error("session_transfer_restore_failed"))?.map_err(transfer_error)?;
            self.antigravity_wait_ready(&record.name).await.map_err(transfer_error)?;
        } else {
            let watcher = self.watcher_ref().ok_or_else(||error("session_transfer_restore_failed"))?;
            let mut terminal = TerminalEnv::local(&env.home,&env.base);
            terminal.program = watcher.mux_program();
            let runtime = super::super::codex_launch::runtime_config(&env);
            let ctx = crate::session_open::agents::AgentContext {home:&env.home,server_env:&env.base,runtime_config:&runtime,read_only:None,windows:terminal.windows};
            let sid = record.origin_meta["session_id"].as_str().unwrap_or("");
            // O CLI não tem flag para Manual: subir em Plano evita uma janela em Automático.
            let mut launch_spec = spec.clone();
            if spec.permission_mode == Some(PermissionMode::Manual) {launch_spec.permission_mode = Some(PermissionMode::Plan);}
            let conversation = if sid.is_empty() {
                crate::session_open::agents::Conversation::New("")
            } else {
                crate::session_open::agents::Conversation::Resume(sid)
            };
            let pane = crate::session_open::agents::pane(&launch_spec,conversation,&ctx)
                .map_err(|_|error("session_transfer_restore_failed"))?;
            crate::session_open::terminal::spawn(&watcher.spawn_mux(),&terminal,&pane).await.map_err(|_|error("session_transfer_restore_failed"))?;
            let expected = if sid.is_empty() {
                None
            } else {
                Some(Path::new(private["source_path"].as_str().or_else(||record.origin_meta["jsonl"].as_str()).ok_or_else(||error("session_transfer_invalid_record"))?))
            };
            let deadline = tokio::time::Instant::now() + STARTUP_WAIT;
            loop {
                let adopted=self.adopt_other_entered(&record.name).await;
                if matches!(adopted,Some(Ok(()))) && let Some(target) = self.writable(&record.name).await {
                    if target.key != spec.key || target.provider != "antigravity" {return Err(error("session_transfer_restore_failed"));}
                    if let Some(expected) = expected {
                        let info=self.other_info(&record.name).await.ok_or_else(||error("session_transfer_restore_failed"))?;
                        verify_restored_antigravity_conversation(&info,sid,expected)?;
                    }
                    // O bypass só entra pela flag da abertura: o pane vivo recusa trocar para ele.
                    if spec.permission_mode == Some(PermissionMode::BypassPermissions) {break;}
                    let confirmed = target.handle.command(super::super::protocol::RuntimeCommand {
                        operation_id:format!("restore-mode:{}",crate::mods::state::random_hex(8)),
                        kind:super::super::protocol::OperationKind::SetPermissionMode,
                        payload:json!({"mode":spec.permission_mode.unwrap_or(PermissionMode::Manual).name()}),
                    }).await;
                    if confirmed.is_ok_and(|reply|reply.disposition == super::super::protocol::Disposition::Accepted
                        && reply.payload["current"] == spec.permission_mode.unwrap_or(PermissionMode::Manual).name())
                        && matches!(self.adopt_other_entered(&record.name).await,Some(Ok(()))) {
                        if let Some(expected) = expected {
                            let info=self.other_info(&record.name).await.ok_or_else(||error("session_transfer_restore_failed"))?;
                            verify_restored_antigravity_conversation(&info,sid,expected)?;
                        }
                        break;
                    }
                } else if sid.is_empty()
                    && self
                        .other_opening(&record.name)
                        .await
                        .is_some_and(|opening| opening.spec.key == spec.key && opening.spec.provider == spec.provider)
                {
                    if spec.permission_mode == Some(PermissionMode::Manual) {
                        if self.apply_other_opening_permission_mode(&record.name, &spec.key, PermissionMode::Manual.name()).await.unwrap_or(false) {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                if tokio::time::Instant::now() >= deadline {return Err(error("session_transfer_restore_failed"));}
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        let _ = store;
        Ok(())
    }
}

impl RuntimeRegistry {
    async fn transfer_to_claude(&self,name:&str,request:Request,service:AccountService,models:Arc<crate::dictation::catalog::Models>,store:&Store,
        mut current:Current,source:PathBuf,canonical:CanonicalPermission,cached_only:bool) -> Result<Value,TransferError> {
        let catalog = service.claude_catalog().map_err(|_|error("session_transfer_account_unavailable"))?;
        let path = catalog.as_array().into_iter().flatten().filter_map(|row|row["path"].as_str())
            .find(|p|format!("claude:{}",crate::accounts::catalog::resolved(Path::new(p)).display()) == request.credential_id)
            .ok_or_else(||error("session_transfer_unknown_account"))?.to_owned();
        if !crate::accounts::claude_refresh::has_login(Path::new(&path)) { return Err(error("session_transfer_login_required")); }
        let key = crate::accounts::AccountKey::new(crate::accounts::Provider::Claude,Path::new(&path)).map_err(|_|error("session_transfer_unknown_account"))?;
        let _account_guard = service.locks.try_acquire(&key,crate::accounts::GuardMode::Shared).map_err(|_|error("session_transfer_account_unavailable"))?;
        let quotas = service.quotas(None,false,cached_only).await.map_err(|_|error("session_transfer_account_unavailable"))?;
        if quotas.as_array().into_iter().flatten().filter(|row|row["id"] == request.credential_id && row["estado"] == "lida")
            .any(|row|row["janelas"].as_array().into_iter().flatten().any(|w|w["por_modelo"] != true && w["pct"].as_f64().is_some_and(|pct|pct >= 99.))) {
            return Err(error("session_transfer_account_full"));
        }
        if request.model.is_some() || request.effort.is_some() {
            let (catalog,_) = models.get(&service,&tokio::sync::Semaphore::new(1),"claude",Path::new(&path),false).await
                .map_err(|_|error("session_transfer_native_unavailable"))?;
            crate::dictation::catalog::validate(&catalog,request.model.as_deref(),request.effort.as_deref(),None)
                .map_err(|_|error("session_transfer_invalid_model_choice"))?;
        }
        let handoff = request.when_idle && self.handoff_held(name);
        let held = handoff || self.limit_held(name);
        self.transfer_queue_empty_for(name,&current.spec.key,handoff).await?;
        let env = self.codex_environment();
        let id = crate::session_open::open::new_session_id();
        // Volta de uma ida registrada: retoma a conversa Claude de antes em vez de abrir outra a partir do resumo.
        let back = if current.spec.provider == crate::session_open::AgentProvider::Claude { None } else {
            let codex_home = codex_home_of(&current);
            find_previous_transfer(store,name,current.spec.provider,&source,&current.sid,&source_life_for_current(&current),codex_home)?
                .and_then(|previous|claude_origin(&previous,&current.spec.key))
        };
        let sid = back.as_ref().map_or_else(||id.clone(),|(sid,_,_)|sid.clone());
        let (claude_mode, prev_non_plan) = map_to_claude_permission(canonical);
        let mut next = current.spec.clone();
        next.provider = crate::session_open::AgentProvider::Claude;
        next.surface = target_surface(current.spec.surface, crate::session_open::AgentProvider::Claude);
        next.account = Account::Claude {config_dir:path.clone()};
        next.account_source = crate::session_open::AccountSource::Explicit;
        next.model = request.model.clone(); next.effort = request.effort.clone(); next.service_tier = None;
        next.permission_mode = Some(claude_mode);
        next.conversation = Some(sid.clone()); next.subagent_model = None; next.customizations = None; next.code_mode = false;
        let (checked_env,mut checked,handle) = (env.clone(),next,tokio::runtime::Handle::current());
        let (next,mut warnings) = tokio::task::spawn_blocking(move || preflight(&checked_env,&mut checked,None,handle,false).map(|warnings|(checked,warnings)))
            .await.map_err(|_|error("session_transfer_native_unavailable"))?.map_err(destination_error)?;
        if request.model.is_some() && next.model != request.model {return Err(error("session_transfer_invalid_model_choice"));}
        warnings.extend(reconcile_account(&env,next.account.config_dir(),&next.cwd).await.map_err(destination_error)?);
        let fresh = self.transfer_current(name).await.map_err(transfer_error)?;
        if !unchanged_source(&current,&fresh,&env) {return Err(error("session_transfer_source_changed"));}
        let destination = super::super::claude_launch::transcript(&env,&next,&sid);
        if back.is_none() && destination.exists() { return Err(error("session_transfer_source_changed")); }
        let origin = origin_metadata(name, &current, &source, &env);
        let mut record = TransferRecord {id:id.clone(),name:name.into(),source_life:request.source_life.clone(),phase:TransferPhase::Preparing,source:None,
            origin_meta:origin,
            destination_meta:Some(json!({"name":name,"provider":"claude","cwd":next.cwd,"key":next.key,"jsonl":destination,"session_id":sid,
                "config_dir":path,"headless":next.surface == Surface::Headless,"model":next.model,"effort":next.effort,"lifecycle_id":format!("k:{}",next.key),"transfer_id":id})),
            boundary:None,error_code:None,inline_pending:None};
        let (root, original) = source_root_and_original(&current, &record.origin_meta);
        store.prepare_runtime(&id,original,if root > 0 {processes(root)?} else {json!({})})?;
        let mut private = store.runtime(&id)?;
        private["spec"] = serde_json::to_value(&current.spec)?; private["source_provider"] = json!(current.spec.provider.name());
        private["source_path"] = json!(source);
        if source.as_os_str().is_empty() || !source.is_file() {
            private["source_empty"] = json!(true);
        } if root > 0 {private["root_pid"] = json!(root);}
        store.write_runtime(&id,&private)?; store.save(&record)?;
        if let Some(prev) = prev_non_plan {
            current.previous_non_plan = Some(prev.to_owned());
        }
        // O destino de antes da volta e o que foi gravado: a falha desfaz só o que esta troca escreveu.
        let mut replaced:Option<(Option<Vec<u8>>,Vec<u8>)> = None;
        let outcome = async {
            self.stop_claude(name,&current,next.surface).await.map_err(|_|error("session_transfer_source_not_stopped"))?;
            private["source_stopped"] = json!(true); store.write_runtime(&id,&private)?;
            record.phase = TransferPhase::SourceStopped; store.save(&record)?;
            if held {
                let since = match &current.life { Life::Terminal { target } => target.created - 900.0, _ => 0.0 };
                self.restamp_asleep(&current.spec.key, since, true).await.map_err(|_| error("session_transfer_queue_unavailable"))?;
            }
            let context = if back.is_some() { self.turns_after_cut(store, &record, &source, &current).await? }
                else { self.prepare_portable_context(store, &mut record, &source, &current).await? };
            let omitted_images = context.as_ref().map_or(0, |c| c.omitted_images);
            if omitted_images > 0 && let Some(meta) = record.destination_meta.as_mut() {meta["images_omitted"] = json!(true);}
            // Na volta, os uuids vêm da ida: outra ida gera outros, e repetir esta volta não duplica os turnos.
            let rows_key = back.as_ref().map_or(&id,|(_,_,outbound_id)|outbound_id);
            let rows = match &context {
                Some(context) => hangar_conversation_transfer::claude_history(context,rows_key,&next.cwd,next.model.as_deref().unwrap_or_default(),&chrono::Utc::now().to_rfc3339())?,
                None => Vec::new(),
            };
            // Na volta, o destino que já existe é lido antes de montar: pode ser a base, e o desfazer volta a ele.
            let before = match &back {
                Some(_) => match std::fs::read(&destination) {
                    Ok(bytes) => Some(bytes),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(_) => return Err(error("session_transfer_source_unreadable")),
                },
                None => None,
            };
            let raw = match &back {
                Some((_,original,_)) => {
                    let original = std::fs::read(original).map_err(|_|error("session_transfer_source_unreadable"))?;
                    // Uma volta anterior que falhou sem desfazer deixou turnos no destino: ele é a base e eles não se repetem.
                    let base = match &before { Some(before) if before.starts_with(&original) => before.clone(), _ => original };
                    append_to_original(base,&rows,&sid)?
                }
                None => {
                    if !rows.is_empty() {
                        record.boundary = Some(ImportBoundary {thread_id:id.clone(),rollout_path:destination.to_string_lossy().into_owned(),min_offset:rows.len() as u64,
                            imported_item_ids:Vec::new(),prefix_digest:Some(digest(&rows))});
                    }
                    rows
                }
            };
            record.phase = TransferPhase::Imported; store.save(&record)?;
            if back.is_some() || !raw.is_empty() {
                // O desfazer fica pronto antes da escrita: ela pode falhar depois de já ter trocado o arquivo.
                let written = if back.is_some() {
                    // A conta de destino só pode ter a original ou uma cópia antiga dela: turnos que só ela tem não se perdem.
                    if before.as_ref().is_some_and(|before| !raw.starts_with(before)) {
                        return Err(error("session_transfer_destination_diverged"));
                    }
                    &replaced.insert((before,raw)).1
                } else { &raw };
                super::super::queue::atomic_write(&destination,written).map_err(|_|error("session_transfer_import_persistence_unconfirmed"))?;
                if std::fs::read(&destination).ok().as_deref() != Some(written.as_slice()) { return Err(error("session_transfer_import_persistence_mismatch")); }
            }
            let start = self.prepare_start(name,&next,&current,&sid,None).await.map_err(destination_error)?;
            record.phase = TransferPhase::Publishing; store.save(&record)?;
            crate::session_open::record::write(&env.home,&next).map_err(|_|error("session_transfer_publish_failed"))?;
            self.start_claude(name,&next,start,&sid).await.map_err(destination_error)?;
            if current.spec.provider == crate::session_open::AgentProvider::Antigravity {
                self.finish_leave_headless(name,&current.spec.key).await;
            }
            record.phase = TransferPhase::Complete; store.save(&record)?;
            Ok(json!({"ok":true,"provider":"claude","conta":request.credential_id,"model":next.model,"effort":next.effort,"transfer_id":id,"warnings":warnings,"images_omitted":omitted_images > 0}))
        }.await;
        if let Err(cause) = outcome {
            record.error_code = Some(cause.code.clone());
            let restored = self.restore_transfer_record(store,&mut record).await;
            // Só com o destino parado: o que ele acrescentou ao que a troca gravou também sai.
            if replaced.is_some() && restored.is_err() {
                tracing::warn!(transfer=%id,"volta ao Claude falhou sem confirmar o destino parado; a conversa original fica como está");
            } else if let Some((before,written)) = &replaced
                && std::fs::read(&destination).is_ok_and(|raw|raw.starts_with(written)) {
                let undone = match before { Some(raw)=>super::super::queue::atomic_write(&destination,raw), None=>std::fs::remove_file(&destination) };
                if let Err(e) = undone { tracing::warn!(transfer=%id,kind=?e.kind(),"volta ao Claude falhou e a conversa original não voltou ao que era"); }
            }
            restored?;
            return Err(cause);
        }
        outcome
    }
}

fn digest(raw: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, raw)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    struct TestProcessGuard(std::process::Child);
    #[cfg(unix)]
    impl Drop for TestProcessGuard {
        fn drop(&mut self) {let _=self.0.kill();let _=self.0.wait();}
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn recovery_never_kills_an_unowned_terminal_that_reused_the_name() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Stdio;
        use crate::runtime::codex_terminal::{WatchConfig,Watcher};
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let mux = home.join("mux-fixture");
        std::fs::write(&mux,r#"#!/bin/sh
root=$(dirname "$0")
case "$1" in
 show-environment) echo "unknown variable: CP_SESSION_KEY" >&2; exit 1 ;;
 display-message) cat "$root/foreign.pid" ;;
 has-session) test ! -f "$root/killed" ;;
 kill-session) : > "$root/killed"; kill -TERM "$(cat "$root/foreign.pid")" ;;
 *) exit 1 ;;
esac
"#).unwrap();
        std::fs::set_permissions(&mux,std::fs::Permissions::from_mode(0o700)).unwrap();
        let env = crate::accounts::environment::AccountEnvironment::from_map([("HOME".into(),home.to_string_lossy().into_owned())].into());
        let runtime = RuntimeRegistry::new("fixture".into()).with_codex_environment(env);
        runtime.bind_watcher(Arc::new(Watcher::new(WatchConfig {home:home.into(),queue_dir:home.join(".claude/.hangar-queue"),
            mux:crate::list::mux::Mux::with_program(&mux,Duration::from_secs(5)),mux_program:mux.into_os_string()}).with_scope_probe(Vec::new)));
        let key = "11111111111111111111111111111111";
        let sid = "12345678-1234-4234-8234-123456789abc";
        let mut origin = json!({"name":"session","provider":"claude","key":key,"cwd":home,"config_dir":home.join(".claude"),"session_id":sid,"jsonl":home.join("original.jsonl"),"headless":false,"permission_mode":"auto"});
        let mut spec = crate::session_open::record::claude_from_meta(&origin,"session",1.0).unwrap();
        spec.provider = crate::session_open::AgentProvider::Antigravity;spec.surface = Surface::Terminal;spec.account = Account::Antigravity {gemini_home:None};
        origin["provider"] = json!("antigravity");
        let record = TransferRecord {id:"01234567-89ab-4cde-8fab-0123456789ab".into(),name:"session".into(),source_life:format!("k:{key}"),
            phase:TransferPhase::SourceStopped,source:None,origin_meta:origin.clone(),destination_meta:Some(json!({"provider":"claude","key":key,"session_id":"22345678-1234-4234-8234-123456789abc"})),boundary:None,error_code:None,inline_pending:None};
        let store = store(home);store.save(&record).unwrap();store.prepare_runtime(&record.id,origin,json!({})).unwrap();
        let mut private = store.runtime(&record.id).unwrap();private["spec"] = serde_json::to_value(spec).unwrap();private["source_stopped"] = json!(true);store.write_runtime(&record.id,&private).unwrap();
        let mut command = tokio::process::Command::new("/bin/cat");
        command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        let mut foreign = command.spawn().unwrap();
        let _foreign_input = foreign.stdin.take().unwrap();
        std::fs::write(home.join("foreign.pid"),foreign.id().unwrap().to_string()).unwrap();
        let recovery = runtime.recover_transfer(record);
        tokio::pin!(recovery);
        let (outcome,killed) = tokio::select! {
            result = &mut recovery => (result,foreign.try_wait().unwrap().is_some()),
            status = foreign.wait() => {status.unwrap();(recovery.await,true)},
        };
        if foreign.try_wait().unwrap().is_none() {foreign.kill().await.unwrap();}
        foreign.wait().await.unwrap();
        assert!(outcome.is_err(),"não se restaura a origem sobre um terminal alheio");
        assert!(!killed,"a recuperação não pode encerrar o processo que reutilizou o nome");
        assert!(!home.join("killed").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn manual_antigravity_rollback_never_launches_in_automatic_mode() {
        use std::os::unix::fs::PermissionsExt;
        use crate::runtime::codex_terminal::{WatchConfig,Watcher};
        let dir = tempfile::tempdir().unwrap(); let home = dir.path();
        let mux = home.join("mux-fixture");
        std::fs::write(&mux,r#"#!/bin/sh
root=$(dirname "$0")
case "$1" in
 new-session) printf '%s\n' "$@" > "$root/launch.argv"; echo 'fixture: abertura recusada' >&2; exit 1 ;;
 *) echo "can't find session: session" >&2; exit 1 ;;
esac
"#).unwrap();
        std::fs::set_permissions(&mux,std::fs::Permissions::from_mode(0o700)).unwrap();
        let env = crate::accounts::environment::AccountEnvironment::from_map([("HOME".into(),home.to_string_lossy().into_owned())].into());
        let runtime = RuntimeRegistry::new("fixture".into()).with_codex_environment(env);
        runtime.bind_watcher(Arc::new(Watcher::new(WatchConfig {home:home.into(),queue_dir:home.join(".claude/.hangar-queue"),
            mux:crate::list::mux::Mux::with_program(&mux,Duration::from_secs(5)),mux_program:mux.into_os_string()}).with_scope_probe(Vec::new)));
        let key = "11111111111111111111111111111111";
        let sid = "12345678-1234-4234-8234-123456789abc";
        let mut origin = json!({"name":"session","provider":"claude","key":key,"cwd":home,"config_dir":home.join(".claude"),"session_id":sid,"jsonl":home.join("original.jsonl"),"headless":false,"permission_mode":"default"});
        let mut spec = crate::session_open::record::claude_from_meta(&origin,"session",1.0).unwrap();
        spec.provider = crate::session_open::AgentProvider::Antigravity;spec.surface = Surface::Terminal;
        spec.account = Account::Antigravity {gemini_home:None};spec.permission_mode = Some(PermissionMode::Manual);
        origin["provider"] = json!("antigravity");origin["permission_mode"] = json!("manual");
        let record = TransferRecord {id:"01234567-89ab-4cde-8fab-0123456789ab".into(),name:"session".into(),source_life:format!("k:{key}"),
            phase:TransferPhase::SourceStopped,source:None,origin_meta:origin.clone(),destination_meta:None,boundary:None,error_code:None,inline_pending:None};
        let store = store(home);store.save(&record).unwrap();store.prepare_runtime(&record.id,origin,json!({})).unwrap();
        let mut private = store.runtime(&record.id).unwrap();private["spec"] = serde_json::to_value(spec).unwrap();private["source_stopped"] = json!(true);store.write_runtime(&record.id,&private).unwrap();
        assert!(runtime.recover_transfer(record).await.is_err(),"abertura recusada não confirma a restauração");
        let launched = std::fs::read_to_string(home.join("launch.argv")).expect("a recuperação tentou reabrir a origem");
        assert!(launched.contains("--mode plan"),"Manual deve nascer em Plano até confirmar o rodapé: {launched}");
        assert!(!launched.contains("--mode auto"));
    }

    #[test]
    fn restored_antigravity_requires_both_the_saved_conversation_and_its_transcript() {
        let dir=tempfile::tempdir().unwrap();let expected=dir.path().join("saved.jsonl");let other=dir.path().join("other.jsonl");std::fs::write(&expected,b"").unwrap();std::fs::write(&other,b"").unwrap();
        let mut info:crate::transcript::InternalInfo=serde_json::from_value(json!({"provider":"antigravity","session_key":"saved","jsonl":expected})).unwrap();
        verify_restored_antigravity_conversation(&info,"saved",&expected).unwrap();
        info.session_key="other".into();assert_eq!(verify_restored_antigravity_conversation(&info,"saved",&expected).unwrap_err().code,"session_transfer_restore_failed");
        info.session_key="saved".into();info.jsonl=Some(other);assert!(verify_restored_antigravity_conversation(&info,"saved",&expected).is_err());
    }

    #[test]
    fn destination_failure_keeps_process_output_out_of_the_public_payload() {
        let failure=destination_error(RuntimeError::new("reopen_terminal_spawn","conteúdo-privado-do-cli"));
        assert_eq!(failure.params["runtime_code"],"reopen_terminal_spawn");
        assert!(!failure.public().to_string().contains("conteúdo-privado-do-cli"));
    }

    #[test]
    fn a_source_held_by_the_terminal_or_an_unconfirmed_delivery_is_busy_not_changed() {
        for code in ["lifecycle_busy", "lifecycle_uncertain", "terminal_panel_active"] {
            let mapped = transfer_error(RuntimeError { code: code.into(), message: String::new() }).code;
            assert!(waits(&mapped), "{code} -> {mapped}");
        }
        assert_eq!(transfer_error(RuntimeError { code: "erro_sessao_inexistente".into(), message: String::new() }).code,
            "session_transfer_source_changed");
    }

    #[tokio::test]
    async fn recovery_never_reopens_or_blocks_an_old_life_over_a_new_session() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let env = crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned())].into(),
        );
        let runtime = RuntimeRegistry::new("fixture".into())
        .with_codex_environment(env);
        let origin = json!({"name":"session","provider":"claude","key":"11111111111111111111111111111111","cwd":home,"config_dir":home.join(".claude"),"session_id":"original","jsonl":home.join("original.jsonl"),"headless":true,"permission_mode":"default"});
        let original =
            crate::session_open::record::claude_from_meta(&origin, "session", 1.0).unwrap();
        let mut newer = original.clone();
        newer.key = "22222222222222222222222222222222".into();
        crate::session_open::record::write(home, &newer).unwrap();
        let mut newer_meta = origin.clone();
        newer_meta["key"] = json!(newer.key);
        super::super::super::codex_sidecar::put(
            &home.join(".hangar/claude-headless"),
            "session",
            newer_meta.as_object().unwrap(),
        )
        .unwrap();
        let record = TransferRecord {
            id: "01234567-89ab-4cde-8fab-0123456789ab".into(),
            name: "session".into(),
            source_life: format!("k:{}", original.key),
            phase: TransferPhase::SourceStopped,
            source: None,
            origin_meta: origin.clone(),
            destination_meta: None,
            boundary: None,
            error_code: None,
            inline_pending: None,
        };
        let store = store(home);
        store.save(&record).unwrap();
        store
            .prepare_runtime(&record.id, origin, json!({}))
            .unwrap();
        let mut private = store.runtime(&record.id).unwrap();
        private["spec"] = serde_json::to_value(original).unwrap();
        store.write_runtime(&record.id, &private).unwrap();
        let error = runtime.recover_transfer(record.clone()).await.unwrap_err();
        assert_eq!(error.code, "session_transfer_source_changed");
        assert_eq!(
            store.load(&record.id).unwrap().unwrap().phase,
            TransferPhase::RestoreFailed
        );
        assert!(
            runtime
                .ingress()
                .enter("session", Duration::ZERO)
                .await
                .is_ok()
        );
        assert!(!runtime.transfer_blocked("session").await);
        assert_eq!(
            crate::session_open::record::live(home, "session")
                .unwrap()
                .unwrap()
                .key,
            newer.key
        );
    }

    #[tokio::test]
    async fn recovery_does_not_restore_while_an_untracked_import_may_still_be_alive() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let env = crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned())].into(),
        );
        let runtime = RuntimeRegistry::new("fixture".into())
        .with_codex_environment(env);
        let record = TransferRecord {
            id: "11234567-89ab-4cde-8fab-0123456789ab".into(),
            name: "session".into(),
            source_life: "k:key".into(),
            phase: TransferPhase::SourceStopped,
            source: None,
            origin_meta: json!({"key":"key"}),
            destination_meta: None,
            boundary: None,
            error_code: None,
            inline_pending: None,
        };
        let store = store(home);
        store.save(&record).unwrap();
        store
            .write_runtime(&record.id, &json!({"import_launching":true}))
            .unwrap();
        let error = runtime.recover_transfer(record.clone()).await.unwrap_err();
        assert_eq!(
            error.params["phase"],
            "session_transfer_import_cleanup_unconfirmed"
        );
        assert!(runtime.ingress().held("session"));
        assert_eq!(
            store.load(&record.id).unwrap().unwrap().phase,
            TransferPhase::RestoreFailed
        );
        assert!(runtime.list_snapshots_readonly().await.is_empty());
    }

    #[tokio::test]
    async fn import_that_never_spawned_does_not_block_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        // Sem PATH no ambiente não há `codex`: a importação desiste antes de lançar processo.
        let service = AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned())].into(),
        ));
        let record = TransferRecord {
            id: "41234567-89ab-4cde-8fab-0123456789ab".into(),
            name: "session".into(),
            source_life: "k:key".into(),
            phase: TransferPhase::SourceStopped,
            source: None,
            origin_meta: json!({"key":"key"}),
            destination_meta: None,
            boundary: None,
            error_code: None,
            inline_pending: None,
        };
        let store = store(home);
        store.save(&record).unwrap();
        store.prepare_runtime(&record.id, json!({}), json!({})).unwrap();
        let account = crate::accounts::catalog::Account {
            id: "default".into(),
            home: home.join(".codex"),
            is_default: true,
        };
        let failure = ImportClient::open(service, Default::default(), &account, &record, 1, "0.0.0".into(), &[])
            .await
            .err()
            .unwrap();
        assert_eq!(failure.code, "session_transfer_native_unavailable");
        assert!(store.runtime(&record.id).unwrap().get("import_launching").is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn startup_recovery_keeps_a_source_that_was_never_stopped() {
        for provider in ["claude","antigravity"] {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path();
            let env = crate::accounts::environment::AccountEnvironment::from_map(
                [("HOME".into(), home.to_string_lossy().into_owned())].into(),
            );
            let runtime = RuntimeRegistry::new("fixture".into())
            .with_codex_environment(env);
            let mut source=TestProcessGuard(std::process::Command::new("/bin/cat").stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap());
            let _input=source.0.stdin.take().unwrap();
            let root=i64::from(source.0.id());
            let mut origin = json!({"name":"session","provider":"claude","key":"11111111111111111111111111111111","cwd":home,"config_dir":home.join(".claude"),"session_id":"original","jsonl":home.join("original.jsonl"),"headless":true,"permission_mode":"default"});
            let mut spec = crate::session_open::record::claude_from_meta(&origin, "session", 1.0).unwrap();
            if provider == "antigravity" {spec.provider=crate::session_open::AgentProvider::Antigravity;spec.account=Account::Antigravity {gemini_home:None};origin["provider"]=json!(provider);}
            let record = TransferRecord {
                id: "51234567-89ab-4cde-8fab-0123456789ab".into(),
                name: "session".into(),
                source_life: format!("k:{}", spec.key),
                phase: TransferPhase::Preparing,
                source: None,
                origin_meta: origin.clone(),
                destination_meta: None,
                boundary: None,
                error_code: None,
                inline_pending: None,
            };
            let store = store(home);
            store.save(&record).unwrap();
            store
                .prepare_runtime(&record.id, origin, processes(root).unwrap())
                .unwrap();
            let mut private = store.runtime(&record.id).unwrap();
            private["spec"] = serde_json::to_value(spec).unwrap();
            private["root_pid"] = json!(root);
            store.write_runtime(&record.id, &private).unwrap();
            // A sessão ainda não foi adotada: só a identidade gravada da raiz diz que ela segue viva.
            let result=runtime.recover_transfer(record).await;
            let alive=source.0.try_wait().unwrap().is_none();
            if alive {source.0.kill().unwrap();}
            source.0.wait().unwrap();
            assert!(alive,"a origem viva não é encerrada");
            assert_eq!(result.unwrap()["provider"],provider);
        }
    }

    #[tokio::test]
    async fn corrupt_transfer_is_local_and_does_not_prevent_other_recoveries() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let env = crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned())].into(),
        );
        let runtime = RuntimeRegistry::new("fixture".into())
        .with_codex_environment(env);
        let store = store(home);
        let record = |id: &str, name: &str| TransferRecord {
            id: id.into(),
            name: name.into(),
            source_life: "k:key".into(),
            phase: TransferPhase::SourceStopped,
            source: None,
            origin_meta: json!({"key":"key"}),
            destination_meta: None,
            boundary: None,
            error_code: None,
            inline_pending: None,
        };
        let broken = record("21234567-89ab-4cde-8fab-0123456789ab", "broken");
        let healthy = record("31234567-89ab-4cde-8fab-0123456789ab", "recoverable");
        store.save(&broken).unwrap();
        store.save(&healthy).unwrap();
        store
            .write_runtime(&healthy.id, &json!({"import_launching":true}))
            .unwrap();
        std::fs::write(
            home.join(format!(".hangar/conversation-transfers/{}.json", broken.id)),
            b"{",
        )
        .unwrap();
        assert!(runtime.transfer_blocked("broken").await);
        assert!(!runtime.transfer_blocked("unrelated").await);
        let lives = runtime.pending_transfer_lives().await.unwrap();
        assert_eq!(lives.get("recoverable").map(String::as_str), Some("k:key"));
        assert!(!lives.contains_key("broken"));
        let (_,uncertain)=runtime.pending_transfer_snapshot(["broken".into(),"recoverable".into(),"unrelated".into()].into()).await.unwrap();
        assert_eq!(uncertain,["broken".into()].into());
        runtime.recover_transfers().await;
        assert_eq!(
            store.load(&healthy.id).unwrap().unwrap().phase,
            TransferPhase::RestoreFailed
        );
        assert!(runtime.ingress().held("recoverable"));
        assert!(!runtime.transfer_blocked("unrelated").await);
    }

    #[test]
    fn a_held_queue_lets_waiting_rows_go_to_codex_but_never_one_in_flight() {
        let waiting = json!({"delivered":false});
        let in_flight = json!({"delivered":true,"confirmed":false});
        let done = json!({"delivered":true,"confirmed":true});
        assert!(!blocks_transfer(&waiting, true) && blocks_transfer(&in_flight, true) && !blocks_transfer(&done, true));
        assert!(blocks_transfer(&waiting, false) && blocks_transfer(&in_flight, false) && !blocks_transfer(&done, false));
        assert!(waits("session_transfer_source_busy") && waits("session_transfer_queue_pending"));
        assert!(!waits("session_transfer_login_required") && !waits("session_transfer_source_changed"));
    }

    #[test]
    fn transfer_body_accepts_registered_provider_names_without_losing_source_identity() {
        let request: Request = serde_json::from_value(json!({"credential_id":"claude:/account", "source_life":"k:key:g:1", "source_jsonl":"/source.jsonl", "model":"opus"})).unwrap();
        assert!(request.valid());
    }

    #[test]
    fn when_idle_is_optional_in_the_transfer_body() {
        let base = json!({"credential_id":"codex:/account","source_life":"k:key","source_jsonl":"/source.jsonl"});
        assert!(!serde_json::from_value::<Request>(base.clone()).unwrap().when_idle);
        let mut idle = base;
        idle["when_idle"] = json!(true);
        assert!(serde_json::from_value::<Request>(idle).unwrap().when_idle);
    }

    #[test]
    fn transfer_body_accepts_every_codex_effort_and_refuses_unknown_ones() {
        let base = json!({"credential_id":"codex:/account","source_life":"k:key","source_jsonl":"/source.jsonl"});
        let with = |effort: &str| {
            let mut body = base.clone();
            body["effort"] = json!(effort);
            serde_json::from_value::<Request>(body).unwrap().valid()
        };
        for effort in ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"] {
            assert!(with(effort), "{effort}");
        }
        assert!(!with("ultracode"));
        assert!(!with(""));

        // A variante do OpenCode tem nome livre; quem a confere é a lista de modelos dele.
        let variant = |effort: &str| serde_json::from_value::<Request>(json!({"credential_id":"opencode:default","source_life":"k:key",
            "model":"p/m","effort":effort})).unwrap().valid();
        assert!(variant("thinking-32k") && !variant(" "));
    }

    #[test]
    fn transfer_body_requires_source_life_and_never_accepts_another_target() {
        let base = json!({"credential_id":"codex:/account","source_life":"k:key","source_jsonl":"/source.jsonl"});
        assert!(
            serde_json::from_value::<Request>(base.clone())
                .unwrap()
                .valid()
        );
        let mut without_life = base.clone();
        without_life.as_object_mut().unwrap().remove("source_life");
        assert!(serde_json::from_value::<Request>(without_life).is_err());
        let mut without_jsonl = base.clone();
        without_jsonl.as_object_mut().unwrap().remove("source_jsonl");
        assert!(
            serde_json::from_value::<Request>(without_jsonl)
                .unwrap()
                .valid()
        );
        let mut wrong = base.clone();
        wrong["config_dir"] = json!("/claude");
        assert!(serde_json::from_value::<Request>(wrong).is_err());
        let mut wrong = base;
        wrong["credential_id"] = json!("pi:/account");
        assert!(!serde_json::from_value::<Request>(wrong).unwrap().valid());
    }

    #[test]
    fn dispatch_and_validation_classify_the_same_target() {
        for (cred, expected) in [
            ("claude:/home/u/.claude", Some(Target::Claude)),
            ("codex:/home/u/.codex", Some(Target::Codex)),
            ("antigravity:/home/u/.gemini", Some(Target::Antigravity)),
            ("kimi:managed:kimi-code", Some(Target::Kimi)),
            ("opencode:default", Some(Target::OpenCode)),
            ("pi:/x", None),
            ("codex: ", None),
        ] {
            assert_eq!(target(cred), expected, "{cred}");
            let body = json!({"credential_id":cred,"source_life":"k:key","source_jsonl":"/source.jsonl"});
            assert_eq!(serde_json::from_value::<Request>(body).unwrap().valid(), expected.is_some(), "{cred}");
        }
    }

    #[test]
    fn transfer_body_accepts_all_four_harness_credential_prefixes() {
        for cred in [
            "claude:/home/u/.claude",
            "codex:/home/u/.codex",
            "antigravity:/home/u/.gemini",
            "kimi:managed:kimi-code",
        ] {
            let body = json!({
                "credential_id": cred,
                "source_life": "k:key",
                "source_jsonl": "/source.jsonl"
            });
            assert!(
                serde_json::from_value::<Request>(body).unwrap().valid(),
                "credencial {cred} deve ser aceita"
            );
        }
        for bad in ["pi:/x", "omp:/x", "claude:", "codex:", "antigravity:", "kimi:", ""] {
            let body = json!({
                "credential_id": bad,
                "source_life": "k:key",
                "source_jsonl": "/source.jsonl"
            });
            assert!(
                !serde_json::from_value::<Request>(body).unwrap().valid(),
                "credencial inválida {bad:?} deve ser recusada"
            );
        }
    }

    #[test]
    fn dossier_header_collector_reads_plan_and_tolerates_non_git_dir() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("source.jsonl");
        std::fs::write(
            &transcript,
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"Read\",\"input\":{\"file_path\":\"docs/superpowers/plans/2026-12-02-plano.md\"}}]}}\n",
        )
        .unwrap();
        let header = crate::runtime::claude_reopen::dossier::collect_dossier_header(
            &dir.path().to_string_lossy(),
            "claude",
            &transcript.to_string_lossy(),
        );
        assert_eq!(header.cwd, dir.path().to_string_lossy());
        assert_eq!(header.source_provider, "claude");
        assert_eq!(header.source_path, transcript.to_string_lossy());
        assert_eq!(header.git_branch, None);
        assert!(header.modified_files.is_empty());
        assert_eq!(
            header.active_plan.as_deref(),
            Some("docs/superpowers/plans/2026-12-02-plano.md")
        );
    }

    #[test]
    fn permission_and_surface_mapping_covers_all_four_harnesses_without_escalation() {
        use crate::session_open::AgentProvider as P;
        // Bypass <-> Full Access <-> bypassPermissions <-> yolo
        let bypass = canonical_permission(P::Codex, Some(PermissionMode::FullAccess), None).unwrap();
        assert_eq!(map_to_claude_permission(bypass), (PermissionMode::BypassPermissions, None));
        assert_eq!(map_to_codex_permission(bypass), ("Full Access", "default"));
        assert_eq!(map_to_antigravity_permission(bypass), PermissionMode::BypassPermissions);
        assert_eq!(map_to_kimi_permission(bypass), Some(PermissionMode::Yolo));

        // Auto/Edits <-> Approve for me <-> acceptEdits <-> auto
        let edits = canonical_permission(P::Kimi, Some(PermissionMode::Auto), None).unwrap();
        assert_eq!(map_to_claude_permission(edits), (PermissionMode::AcceptEdits, None));
        assert_eq!(map_to_codex_permission(edits), ("Approve for me", "default"));
        assert_eq!(map_to_antigravity_permission(edits), PermissionMode::AcceptEdits);
        assert_eq!(map_to_kimi_permission(edits), Some(PermissionMode::Auto));

        // Manual <-> Ask for approval <-> manual <-> None (manual no Kimi)
        let manual = canonical_permission(P::Kimi, None, None).unwrap();
        assert_eq!(map_to_claude_permission(manual), (PermissionMode::Manual, None));
        assert_eq!(map_to_codex_permission(manual), ("Ask for approval", "default"));
        assert_eq!(map_to_antigravity_permission(manual), PermissionMode::Manual);
        assert_eq!(map_to_kimi_permission(manual), None);

        // Plan preserva plan onde suportado e cai no previous_non_plan (sem escalar) no Kimi
        let plan = canonical_permission(P::Claude, Some(PermissionMode::Plan), Some("acceptEdits")).unwrap();
        assert_eq!(map_to_claude_permission(plan), (PermissionMode::Plan, Some("acceptEdits")));
        assert_eq!(map_to_codex_permission(plan), ("Approve for me", "plan"));
        assert_eq!(map_to_antigravity_permission(plan), PermissionMode::Plan);
        assert_eq!(map_to_kimi_permission(plan), Some(PermissionMode::Auto));

        // OpenCode sem modo escolhido segue a configuração dele: o outro agente começa perguntando
        assert_eq!(canonical_permission(P::OpenCode, None, None).unwrap(), manual);
        let plan = canonical_permission(P::OpenCode, Some(PermissionMode::Plan), Some("bypassPermissions")).unwrap();
        assert_eq!(map_to_codex_permission(plan), ("Full Access", "plan"));
        assert_eq!(target_surface(Surface::Terminal, P::OpenCode), Surface::Terminal);

        // Superfície: Kimi sempre Terminal; Antigravity terminal + Manual lança em Plan
        assert_eq!(target_surface(Surface::Headless, P::Kimi), Surface::Terminal);
        assert_eq!(target_surface(Surface::Headless, P::Antigravity), Surface::Headless);
        assert_eq!(target_surface(Surface::Terminal, P::Codex), Surface::Terminal);
        assert_eq!(
            antigravity_launch_permission(Surface::Terminal, PermissionMode::Manual),
            PermissionMode::Plan
        );
        assert_eq!(
            antigravity_launch_permission(Surface::Headless, PermissionMode::Manual),
            PermissionMode::Manual
        );
    }

    #[tokio::test]
    async fn transfer_queue_empty_accepts_waiting_rows_when_limit_held_is_active() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let env = crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned())].into(),
        );
        let queue_dir = env.claude_base.join(".hangar-queue");
        let key = "11111111111111111111111111111111";
        let (state_path, _) = crate::runtime::codex_terminal::queue_files(&queue_dir, key);
        std::fs::create_dir_all(state_path.parent().unwrap()).unwrap();
        std::fs::write(
            &state_path,
            json!({
                "rows": [
                    {"id": "q1", "text": "esperando na fila", "delivered": false, "confirmed": false}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let runtime = RuntimeRegistry::new("fixture".into()).with_codex_environment(env);
        // Sem hold, fila pendente bloqueia
        assert!(runtime.transfer_queue_empty_for("sess", key, false).await.is_err());
        // Com limit_held ativo, fila esperando é permitida (será drenada no destino)
        runtime.hold_limit_for_test("sess");
        assert!(runtime.transfer_queue_empty_for("sess", key, false).await.is_ok());
        // Mas linha entregue e não confirmada continua bloqueando mesmo com limit_held
        std::fs::write(
            &state_path,
            json!({
                "rows": [
                    {"id": "q2", "text": "em voo", "delivered": true, "confirmed": false}
                ]
            })
            .to_string(),
        )
        .unwrap();
        assert!(runtime.transfer_queue_empty_for("sess", key, false).await.is_err());
    }

    #[test]
    fn chained_transfer_from_codex_keeps_previous_origin_marker_and_only_new_codex_turns() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let store = Store::new(home.join(".hangar/conversation-transfers"));

        let prev_source = home.join("prev_claude.jsonl");
        let prev_bytes = format!(
            "{}\n{}\n",
            json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-12-02T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Pedido original no Claude"}]}}),
            json!({"uuid":"a1","parentUuid":"u1","type":"assistant","timestamp":"2026-12-02T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"Resposta original no Claude"}]}}),
        )
        .into_bytes();
        std::fs::write(&prev_source, &prev_bytes).unwrap();

        let codex_home = home.join(".codex-a");
        std::fs::create_dir_all(&codex_home).unwrap();
        let rollout = codex_home.join("rollout-2026-12-02T10-01-00-11111111-1111-4111-8111-111111111111.jsonl");
        let prefix = format!(
            "{}\n{}\n",
            json!({"timestamp":"2026-12-02T10:00:59Z","type":"session_meta","payload":{"id":"11111111-1111-4111-8111-111111111111","cwd":"/tmp/repo"}}),
            json!({"timestamp":"2026-12-02T10:01:00Z","type":"response_item","payload":{"id":"seed-prefix","type":"message","role":"user","content":[{"type":"input_text","text":"COPIA_INJETADA_NO_PREFIXO"}]}})
        )
        .into_bytes();
        let active = format!(
            "{}\n{}\n{}\n",
            json!({"timestamp":"2026-12-02T10:01:01Z","type":"response_item","payload":{"id":"imp-1","type":"message","role":"user","content":[{"type":"input_text","text":"COPIA_IMPORTADA_ITEM_ID"}]}}),
            json!({"timestamp":"2026-12-02T10:02:00Z","type":"response_item","payload":{"id":"new-u","type":"message","role":"user","content":[{"type":"input_text","text":"Novo passo no Codex"}]}}),
            json!({"timestamp":"2026-12-02T10:02:05Z","type":"response_item","payload":{"id":"new-a","type":"message","role":"assistant","content":[{"type":"output_text","text":"Feito no Codex"}]}}),
        )
        .into_bytes();
        let mut full_rollout = prefix.clone();
        full_rollout.extend_from_slice(&active);
        std::fs::write(&rollout, &full_rollout).unwrap();

        let prev_id = "11111111-1111-4111-8111-111111111111";
        store
            .save(&TransferRecord {
                id: prev_id.into(),
                name: "sess-chain".into(),
                source_life: "k:old".into(),
                phase: TransferPhase::Complete,
                source: Some(hangar_conversation_transfer::ConversationSource {
                    path: prev_source.to_string_lossy().into_owned(),
                    provider: "claude".into(),
                    digest: digest(&prev_bytes),
                    selected_uuids: vec!["u1".into(), "a1".into()],
                }),
                origin_meta: json!({"provider":"claude","model":"opus","key":"old"}),
                destination_meta: Some(json!({
                    "provider": "codex",
                    "model": "gpt-6.2-sol",
                    "key": "codex-key",
                    "lifecycle_id": "k:codex-key",
                    "codex_home": codex_home.to_string_lossy(),
                    "thread_id": "11111111-1111-4111-8111-111111111111",
                    "rollout_path": rollout.to_string_lossy(),
                })),
                boundary: Some(ImportBoundary {
                    thread_id: "11111111-1111-4111-8111-111111111111".into(),
                    rollout_path: rollout.to_string_lossy().into_owned(),
                    min_offset: prefix.len() as u64,
                    imported_item_ids: vec!["imp-1".into()],
                    prefix_digest: Some(digest(&prefix)),
                }),
                error_code: None,
                inline_pending: None,
            })
            .unwrap();

        let SourceCapture::Normalized { normalized, .. } = compose_source_bytes(
            &store,
            home,
            "sess-chain",
            crate::session_open::AgentProvider::Codex,
            &rollout,
            "11111111-1111-4111-8111-111111111111",
            "/tmp/repo",
            "k:codex-key",
            Some(&codex_home.to_string_lossy()),
            None,
            false,
        )
        .unwrap() else {
            panic!("snapshot encadeado saindo do Codex");
        };

        let text = String::from_utf8(normalized).unwrap();
        assert!(text.contains("Pedido original no Claude"), "deve preservar origem anterior: {text}");
        assert!(text.contains("\"subtype\":\"hangar_handoff\""), "deve incluir marcador hangar_handoff: {text}");
        assert!(text.contains("Novo passo no Codex"), "deve incluir turno novo do Codex: {text}");
        assert!(text.contains("Feito no Codex"), "deve incluir resposta nova do Codex: {text}");
        assert!(!text.contains("COPIA_INJETADA_NO_PREFIXO"), "não pode duplicar prefixo importado: {text}");
        assert!(!text.contains("COPIA_IMPORTADA_ITEM_ID"), "não pode duplicar imported_item_ids: {text}");

        // Na volta à conversa Claude de antes, só os turnos depois do corte: o resto ela já tem.
        let SourceCapture::Normalized { normalized, .. } = compose_source_bytes(
            &store, home, "sess-chain", crate::session_open::AgentProvider::Codex, &rollout,
            "11111111-1111-4111-8111-111111111111", "/tmp/repo", "k:codex-key", Some(&codex_home.to_string_lossy()), None, true,
        )
        .unwrap() else {
            panic!("turnos novos do Codex");
        };
        let text = String::from_utf8(normalized).unwrap();
        assert!(text.contains("Novo passo no Codex") && text.contains("Feito no Codex"), "{text}");
        assert!(!text.contains("Pedido original no Claude"), "a original não volta duplicada: {text}");
        assert!(!text.contains("hangar_handoff"), "{text}");
        assert!(!text.contains("COPIA_IMPORTADA_ITEM_ID"), "{text}");
    }

    #[test]
    fn the_way_back_resumes_the_claude_conversation_the_session_left() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("orig.jsonl");
        std::fs::write(&jsonl, "{}\n").unwrap();
        let record = |provider: &str, key: &str| TransferRecord {
            id: "01234567-89ab-4cde-8fab-0123456789ab".into(), name: "s".into(), source_life: "k:k".into(), phase: TransferPhase::Complete,
            source: None, origin_meta: json!({"provider":provider,"key":key,"session_id":"sid-orig","jsonl":jsonl}),
            destination_meta: Some(json!({"provider":"codex"})), boundary: None, error_code: None, inline_pending: None,
        };
        assert_eq!(claude_origin(&record("claude", "k"), "k"), Some(("sid-orig".to_owned(), jsonl.clone(), "01234567-89ab-4cde-8fab-0123456789ab".to_owned())));
        assert_eq!(claude_origin(&record("claude", "outra"), "k"), None, "outra sessão com o mesmo nome");
        assert_eq!(claude_origin(&record("antigravity", "k"), "k"), None, "a ida não saiu do Claude");
        std::fs::remove_file(&jsonl).unwrap();
        assert_eq!(claude_origin(&record("claude", "k"), "k"), None, "sem o arquivo, conversa nova pelo resumo");
    }

    #[test]
    fn the_other_agent_turns_hang_after_the_last_message_of_the_original() {
        let original = format!("{}\n{}\n{}\n{}\n",
            json!({"uuid":"u1","parentUuid":null,"type":"user","sessionId":"sid","message":{"role":"user","content":"oi"}}),
            json!({"uuid":"a1","parentUuid":"u1","type":"assistant","sessionId":"sid","message":{"role":"assistant","content":"olá"}}),
            json!({"uuid":"e1","parentUuid":"a1","type":"assistant","isApiErrorMessage":true,"sessionId":"sid","message":{"role":"assistant","content":"Please run /login"}}),
            json!({"type":"last-prompt","sessionId":"sid"}));
        let rows = format!("{}\n{}\n",
            json!({"uuid":"n1","parentUuid":null,"type":"user","sessionId":"troca"}),
            json!({"uuid":"n2","parentUuid":"n1","type":"assistant","sessionId":"troca"}));
        let out = append_to_original(original.as_bytes().to_vec(), rows.as_bytes(), "sid").unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.starts_with(&original), "a original fica intacta");
        let added: Vec<Value> = out[original.len()..].lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(added.len(), 2);
        assert_eq!(added[0]["parentUuid"], "a1");
        assert_eq!(added[1]["parentUuid"], "n1");
        assert!(added.iter().all(|row| row["sessionId"] == "sid"));
        assert_eq!(append_to_original(original.as_bytes().to_vec(), b"", "sid").unwrap(), original.as_bytes(), "sem turno novo, a original como está");
        let again = append_to_original(out.clone().into_bytes(), rows.as_bytes(), "sid").unwrap();
        assert_eq!(again, out.as_bytes(), "repetir a volta não duplica os turnos");
    }

    #[test]
    fn chained_transfer_from_antigravity_and_kimi_keeps_previous_origin_marker_and_strips_inline_dossier() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let store = Store::new(home.join(".hangar/conversation-transfers"));

        let prev_source = home.join("prev_claude.jsonl");
        let prev_bytes = format!(
            "{}\n{}\n",
            json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-12-02T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Origem no Claude"}]}}),
            json!({"uuid":"a1","parentUuid":"u1","type":"assistant","timestamp":"2026-12-02T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"Resposta no Claude"}]}}),
        )
        .into_bytes();
        std::fs::write(&prev_source, &prev_bytes).unwrap();

        // Caso 1: saída de Antigravity
        let agy_conv = "904fd70e-847b-49ed-9999-a13d7a4d9a98";
        let agy_path = home.join(agy_conv).join(".system_generated/logs/transcript_full.jsonl");
        std::fs::create_dir_all(agy_path.parent().unwrap()).unwrap();
        let agy_prompt = "<hangar-handoff-context transfer_id=\"22222222-2222-4222-8222-222222222222\">\nDOSSIE_ANTIGRAVITY\n</hangar-handoff-context>\n\nSiga no módulo C";
        std::fs::write(
            &agy_path,
            format!(
                "{}\n{}\n",
                json!({"step_index":0,"type":"USER_INPUT","created_at":"2026-12-02T10:05:00Z","content":format!("<USER_REQUEST>{agy_prompt}</USER_REQUEST>")}),
                json!({"step_index":1,"type":"PLANNER_RESPONSE","created_at":"2026-12-02T10:05:05Z","content":"Avançando no Antigravity"}),
            ),
        )
        .unwrap();
        store
            .save(&TransferRecord {
                id: "22222222-2222-4222-8222-222222222222".into(),
                name: "sess-agy".into(),
                source_life: "k:old1".into(),
                phase: TransferPhase::Complete,
                source: Some(hangar_conversation_transfer::ConversationSource {
                    path: prev_source.to_string_lossy().into_owned(),
                    provider: "claude".into(),
                    digest: digest(&prev_bytes),
                    selected_uuids: vec!["u1".into(), "a1".into()],
                }),
                origin_meta: json!({"provider":"claude","model":"opus","key":"old1"}),
                destination_meta: Some(json!({"provider":"antigravity","model":"gemini-4-neon","key":"agy1","lifecycle_id":"k:agy1"})),
                boundary: Some(ImportBoundary {
                    thread_id: agy_conv.into(),
                    rollout_path: agy_path.to_string_lossy().into_owned(),
                    min_offset: 0,
                    imported_item_ids: Vec::new(),
                    prefix_digest: None,
                }),
                error_code: None,
                inline_pending: None,
            })
            .unwrap();

        let SourceCapture::Normalized { normalized: agy_norm, .. } = compose_source_bytes(
            &store,
            home,
            "sess-agy",
            crate::session_open::AgentProvider::Antigravity,
            &agy_path,
            agy_conv,
            "/tmp/repo",
            "k:agy1",
            None,
            None,
            false,
        )
        .unwrap() else {
            panic!("snapshot encadeado saindo do Antigravity");
        };
        let agy_text = String::from_utf8(agy_norm).unwrap();
        assert!(agy_text.contains("Origem no Claude"), "Antigravity deve preservar origem anterior: {agy_text}");
        assert!(agy_text.contains("\"subtype\":\"hangar_handoff\""), "Antigravity deve incluir marcador handoff: {agy_text}");
        assert!(agy_text.contains("Siga no módulo C"), "Antigravity deve incluir turno novo: {agy_text}");
        assert!(!agy_text.contains("DOSSIE_ANTIGRAVITY"), "Antigravity deve remover dossiê inline: {agy_text}");

        // Caso 2: saída de Kimi (sem boundary prévio, resolvido pela vida da sessão)
        let kimi_conv = "session_12345678-1234-4234-8234-123456789abc";
        let kimi_path = home.join("kimi").join(kimi_conv).join("agents/main/wire.jsonl");
        std::fs::create_dir_all(kimi_path.parent().unwrap()).unwrap();
        let kimi_prompt = "<hangar-handoff-context transfer_id=\"33333333-3333-4333-8333-333333333333\">\nDOSSIE_KIMI\n</hangar-handoff-context>\n\nConclua o módulo D";
        std::fs::write(
            &kimi_path,
            format!(
                "{}\n{}\n",
                json!({"type":"context.append_message","time":1767225700000_i64,"message":{"id":"m1","role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":kimi_prompt}]}}),
                json!({"type":"context.append_loop_event","time":1767225705000_i64,"event":{"uuid":"e1","type":"content.part","part":{"type":"text","text":"Concluído no Kimi"}}}),
            ),
        )
        .unwrap();
        let kimi_key = "abcdef0123456789abcdef0123456789";
        store
            .save(&TransferRecord {
                id: "33333333-3333-4333-8333-333333333333".into(),
                name: "sess-kimi".into(),
                source_life: "k:old2".into(),
                phase: TransferPhase::Complete,
                source: Some(hangar_conversation_transfer::ConversationSource {
                    path: prev_source.to_string_lossy().into_owned(),
                    provider: "claude".into(),
                    digest: digest(&prev_bytes),
                    selected_uuids: vec!["u1".into(), "a1".into()],
                }),
                origin_meta: json!({"provider":"claude","model":"opus","key":"old2"}),
                destination_meta: Some(json!({"provider":"kimi","model":"kimi-k3.1","key":kimi_key,"lifecycle_id":format!("k:{kimi_key}")})),
                boundary: None,
                error_code: None,
                inline_pending: None,
            })
            .unwrap();

        let SourceCapture::Normalized { normalized: kimi_norm, .. } = compose_source_bytes(
            &store,
            home,
            "sess-kimi",
            crate::session_open::AgentProvider::Kimi,
            &kimi_path,
            kimi_conv,
            "/tmp/repo",
            &format!("k:{kimi_key}:g:1"),
            None,
            None,
            false,
        )
        .unwrap() else {
            panic!("snapshot encadeado saindo do Kimi");
        };
        let kimi_text = String::from_utf8(kimi_norm).unwrap();
        assert!(kimi_text.contains("Origem no Claude"), "Kimi deve preservar origem anterior: {kimi_text}");
        assert!(kimi_text.contains("\"subtype\":\"hangar_handoff\""), "Kimi deve incluir marcador handoff: {kimi_text}");
        assert!(kimi_text.contains("Conclua o módulo D"), "Kimi deve incluir turno novo: {kimi_text}");
        assert!(!kimi_text.contains("DOSSIE_KIMI"), "Kimi deve remover dossiê inline: {kimi_text}");
    }

    #[test]
    fn chained_transfer_from_opencode_keeps_the_first_origin_and_drops_the_injected_dossier() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let store = Store::new(home.join(".hangar/conversation-transfers"));
        let previous = home.join("prev_claude.jsonl");
        let bytes = format!("{}\n", json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-12-02T10:00:00Z",
            "message":{"role":"user","content":[{"type":"text","text":"Origem no Claude"}]}})).into_bytes();
        std::fs::write(&previous, &bytes).unwrap();
        let mirror = crate::runtime::opencode_launch::mirror_path(home, "ses_a1");
        std::fs::create_dir_all(mirror.parent().unwrap()).unwrap();
        let prompt = "<hangar-handoff-context transfer_id=\"44444444-4444-4444-8444-444444444444\">\nDOSSIE_OPENCODE\n</hangar-handoff-context>\n\nSiga no módulo E";
        std::fs::write(&mirror, format!("{}\n{}\n",
            json!({"type":"user","uuid":"msg_1","timestamp":"2026-12-02T10:05:00Z","message":{"role":"user","content":prompt}}),
            json!({"type":"assistant","uuid":"msg_2:0","timestamp":"2026-12-02T10:05:05Z","message":{"id":"msg_2","role":"assistant","content":[{"type":"text","text":"Avançando no OpenCode"}]}}),
        )).unwrap();
        store.save(&TransferRecord {
            id: "44444444-4444-4444-8444-444444444444".into(),
            name: "sess-oc".into(),
            source_life: "k:oc1".into(),
            phase: TransferPhase::Complete,
            source: Some(hangar_conversation_transfer::ConversationSource {
                path: previous.to_string_lossy().into_owned(), provider: "claude".into(), digest: digest(&bytes), selected_uuids: vec!["u1".into()] }),
            origin_meta: json!({"provider":"claude","model":"opus","key":"oc1"}),
            destination_meta: Some(json!({"provider":"opencode","model":"p/m","key":"oc1","lifecycle_id":"k:oc1"})),
            boundary: Some(ImportBoundary { thread_id: "ses_a1".into(), rollout_path: mirror.to_string_lossy().into_owned(), min_offset: 0,
                imported_item_ids: Vec::new(), prefix_digest: None }),
            error_code: None,
            inline_pending: None,
        }).unwrap();
        let compose = |only_new| {
            let captured = compose_source_bytes(&store, home, "sess-oc", crate::session_open::AgentProvider::OpenCode, &mirror, "ses_a1", "/w", "k:oc1",
                None, None, only_new).unwrap();
            let SourceCapture::Normalized { normalized, .. } = captured else { panic!("a conversa tem mensagens") };
            String::from_utf8(normalized).unwrap()
        };
        let whole = compose(false);
        for kept in ["Origem no Claude", "\"subtype\":\"hangar_handoff\"", "Siga no módulo E", "Avançando no OpenCode"] { assert!(whole.contains(kept), "{kept}: {whole}"); }
        assert!(!whole.contains("DOSSIE_OPENCODE"), "{whole}");
        let new = compose(true);
        assert!(new.contains("Siga no módulo E") && !new.contains("Origem no Claude"), "{new}");
    }

    /// Com o serviço parado a sessão sai do OpenCode sem subi-lo, e o desfazer a devolve com o mesmo arquivo.
    #[tokio::test]
    async fn an_opencode_session_leaves_with_the_service_stopped_and_its_file_comes_out_only_by_its_own_key() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let key = "0123456789abcdef0123456789abcdef";
        let env = crate::accounts::environment::AccountEnvironment::from_map([("HOME".into(), home.to_string_lossy().into_owned())].into());
        let runtime = RuntimeRegistry::new("fixture".into()).with_codex_environment(env.clone());
        let meta = json!({"name":"oc","provider":"opencode","headless":true,"key":key,"cwd":"/w","conversation_id":"ses_a1","model":"p/m",
            "effort":"high","permission_mode":"acceptEdits","created":1.0});
        let mut spec = crate::session_open::record::claude_from_meta(&json!({"key":key,"cwd":"/w","session_id":"x"}), "oc", 0.0).unwrap();
        spec.provider = crate::session_open::AgentProvider::OpenCode;
        spec.account = Account::Default;
        spec.conversation = Some("ses_a1".into());
        crate::session_open::record::write(home, &spec).unwrap();
        let sidecars = crate::runtime::opencode_sidecar::dir(home);
        crate::runtime::codex_sidecar::put(&sidecars, "oc", meta.as_object().unwrap()).unwrap();
        runtime.open_opencode("oc", false).await.expect("há sessão com esse nome").unwrap();

        let current = runtime.transfer_current("oc").await.unwrap();
        assert_eq!((current.sid.as_str(), current.spec.model.as_deref(), current.spec.effort.as_deref()), ("ses_a1", Some("p/m"), Some("high")));
        assert_eq!((current.spec.permission_mode, current.spec.surface), (Some(PermissionMode::AcceptEdits), Surface::Headless));
        assert_eq!(current_source(&current, &env), crate::runtime::opencode_launch::mirror_path(home, "ses_a1"));
        assert_eq!(source_life_for_current(&current), format!("k:{key}"));
        assert_eq!(runtime.session_spec_for_transfer("oc").await.unwrap().unwrap().key, key);

        let file = crate::runtime::codex_sidecar::path(&sidecars, "oc");
        runtime.leave_opencode("oc", "ffffffffffffffffffffffffffffffff").await.unwrap();
        assert!(file.exists() && runtime.opencode_session("oc").await.is_some(), "outra chave não tira a sessão");
        assert!(runtime.stop_claude("oc", &current, Surface::Terminal).await.is_ok());
        assert!(!file.exists() && runtime.opencode_session("oc").await.is_none());
    }

    #[test]
    fn boundaryless_kimi_transfer_is_not_inherited_by_another_conversation_of_the_same_key() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let store = Store::new(home.join(".hangar/conversation-transfers"));
        let kimi_key = "abcdef0123456789abcdef0123456789";
        let transfer_id = "44444444-4444-4444-8444-444444444444";
        store
            .save(&TransferRecord {
                id: transfer_id.into(),
                name: "sess-kimi".into(),
                source_life: "k:old".into(),
                phase: TransferPhase::Complete,
                source: Some(hangar_conversation_transfer::ConversationSource {
                    path: home.join("prev.jsonl").to_string_lossy().into_owned(),
                    provider: "claude".into(),
                    digest: digest(b"prev"),
                    selected_uuids: vec!["u1".into()],
                }),
                origin_meta: json!({"provider":"claude","model":"opus","key":"old"}),
                destination_meta: Some(json!({"provider":"kimi","model":"kimi-k3.1","key":kimi_key,"lifecycle_id":format!("k:{kimi_key}")})),
                boundary: None,
                error_code: None,
                inline_pending: None,
            })
            .unwrap();
        // Outra geração da mesma chave: só a busca por `k:K` alcança o registro.
        let life = format!("k:{kimi_key}:g:2");
        let find = |path: &Path, sid: &str| {
            find_previous_transfer(
                &store,
                "sess-kimi",
                crate::session_open::AgentProvider::Kimi,
                path,
                sid,
                &life,
                None,
            )
            .unwrap()
            .map(|record| record.id)
        };
        let user_row = |text: &str| {
            format!(
                "{}\n",
                json!({"type":"context.append_message","time":1767225700000_i64,"message":{"id":"m1","role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":text}]}})
            )
        };

        let other = home.join("other.jsonl");
        std::fs::write(&other, user_row("Conversa nova sem dossiê")).unwrap();
        assert_eq!(find(&other, "session_other"), None, "outra conversa da chave não herda o histórico");

        let landed = home.join("landed.jsonl");
        let prompt = format!(
            "<hangar-handoff-context transfer_id=\"{transfer_id}\">\nDOSSIE\n</hangar-handoff-context>\n\nSiga"
        );
        std::fs::write(&landed, user_row(&prompt)).unwrap();
        assert_eq!(find(&landed, "session_landed").as_deref(), Some(transfer_id));

        // Dossiê ainda não entregue: a conversa atual da chave é a que vai recebê-lo.
        assert!(
            store
                .set_inline_pending(transfer_id, format!("<hangar-handoff-context transfer_id=\"{transfer_id}\">\n</hangar-handoff-context>"))
                .unwrap()
        );
        assert_eq!(find(&other, "session_other").as_deref(), Some(transfer_id));
    }

    #[test]
    fn kimi_target_validation_and_origin_metadata_read_configured_providers() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let env = crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned())].into(),
        );
        // Sem config.toml: fallback seguro é kimi:managed:kimi-code e provedor inexistente é recusado
        assert_eq!(destinations::default_kimi_credential(&env), "kimi:managed:kimi-code");
        assert!(!destinations::kimi_credential_configured(&env, "kimi:inexistente"));

        // Com config.toml válido: valida o provedor real e recusa qualquer outro
        let kimi_dir = home.join(".kimi-code");
        std::fs::create_dir_all(&kimi_dir).unwrap();
        std::fs::write(
            kimi_dir.join("config.toml"),
            r#"
default_model = "kimi-k3"

[models."kimi-k3"]
provider = "managed:kimi-code"

[providers."managed:kimi-code"]
type = "kimi"
base_url = "https://api.kimi.com/coding/v1"
api_key = "sk-test-123"
"#,
        )
        .unwrap();
        assert!(
            destinations::kimi_credential_configured(&env, "kimi:managed:kimi-code"),
            "provedor Kimi configurado no config.toml deve ser aceito"
        );
        assert!(
            !destinations::kimi_credential_configured(&env, "kimi:outro-inexistente"),
            "provedor Kimi ausente no config.toml deve ser recusado"
        );
        assert_eq!(destinations::default_kimi_credential(&env), "kimi:managed:kimi-code");
    }

    #[test]
    fn antigravity_headless_to_headless_never_cleans_up_new_sidecar() {
        use crate::session_open::AgentProvider as P;
        assert!(
            !destinations::should_cleanup_origin_antigravity_headless(
                P::Antigravity,
                Surface::Headless,
                P::Antigravity,
                Surface::Headless,
            ),
            "Antigravity Headless -> Antigravity Headless não pode apagar o sidecar novo"
        );
        assert!(destinations::should_cleanup_origin_antigravity_headless(
            P::Antigravity,
            Surface::Headless,
            P::Kimi,
            Surface::Terminal,
        ));
        assert!(!destinations::should_cleanup_origin_antigravity_headless(
            P::Antigravity,
            Surface::Terminal,
            P::Kimi,
            Surface::Terminal,
        ));
    }

    #[test]
    fn empty_new_sessions_in_every_harness_capture_as_empty_while_corrupt_files_fail() {
        use crate::session_open::AgentProvider as P;
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let store = Store::new(home.join(".hangar/conversation-transfers"));

        for provider in [P::Claude, P::Codex, P::Antigravity, P::Kimi, P::OpenCode] {
            let missing = home.join(format!("missing-{}.jsonl", provider.name()));
            assert_eq!(
                compose_source_bytes(&store, home, "nova", provider, &missing, "sid-1", "/w", "k:1", None, None, false).unwrap(),
                SourceCapture::Empty,
                "{}: arquivo ausente em sessão nova deve capturar como vazio",
                provider.name()
            );
            assert_eq!(
                compose_source_bytes(&store, home, "nova", provider, Path::new(""), "sid-1", "/w", "k:1", None, None, false).unwrap(),
                SourceCapture::Empty,
                "{}: caminho vazio (sessão em abertura) deve capturar como vazio",
                provider.name()
            );
            let zero = home.join(format!("zero-{}.jsonl", provider.name()));
            std::fs::write(&zero, b"").unwrap();
            assert_eq!(
                compose_source_bytes(&store, home, "nova", provider, &zero, "sid-1", "/w", "k:1", None, None, false).unwrap(),
                SourceCapture::Empty,
                "{}: arquivo de 0 bytes deve capturar como vazio",
                provider.name()
            );
            let corrupt = home.join(format!("corrupt-{}.jsonl", provider.name()));
            std::fs::write(&corrupt, b"{json-quebrado\n").unwrap();
            assert_eq!(
                compose_source_bytes(&store, home, "nova", provider, &corrupt, "sid-1", "/w", "k:1", None, None, false)
                    .unwrap_err()
                    .code,
                "session_transfer_invalid_source_json",
                "{}: arquivo corrompido nunca pode ser tratado como sessão nova vazia",
                provider.name()
            );
            let partial = home.join(format!("partial-{}.jsonl", provider.name()));
            std::fs::write(&partial, b"{\"type\":\"system\"}").unwrap();
            assert_eq!(
                compose_source_bytes(&store, home, "nova", provider, &partial, "sid-1", "/w", "k:1", None, None, false)
                    .unwrap_err()
                    .code,
                "session_transfer_source_partial_line",
                "{}: linha truncada nunca pode ser tratada como sessão nova vazia",
                provider.name()
            );
        }

        // Sessão nova do Codex: rollout só com session_meta e 0 mensagens.
        let codex_meta = home.join("codex-meta.jsonl");
        std::fs::write(&codex_meta, format!("{}\n", json!({"type":"session_meta","payload":{"id":"t1","cwd":"/w"}}))).unwrap();
        assert_eq!(
            compose_source_bytes(&store, home, "nova", P::Codex, &codex_meta, "t1", "/w", "k:1", None, None, false).unwrap(),
            SourceCapture::Empty
        );

        // Sessão nova do Claude: transcript só com metadados/sistema e 0 mensagens.
        let claude_meta = home.join("claude-meta.jsonl");
        std::fs::write(
            &claude_meta,
            format!("{}\n", json!({"type":"file-history-snapshot","messageId":"m1","snapshot":{}})),
        )
        .unwrap();
        assert_eq!(
            compose_source_bytes(&store, home, "nova", P::Claude, &claude_meta, "s1", "/w", "k:1", None, None, false).unwrap(),
            SourceCapture::Empty
        );
    }

    #[test]
    fn request_valid_accepts_missing_or_empty_source_jsonl() {
        for raw in [
            json!({"credential_id":"codex:/c","source_life":"k:1"}),
            json!({"credential_id":"codex:/c","source_life":"k:1","source_jsonl":null}),
            json!({"credential_id":"codex:/c","source_life":"k:1","source_jsonl":""}),
            json!({"credential_id":"claude:/c","source_life":"k:1","source_jsonl":"/a.jsonl"}),
        ] {
            let req: Request = serde_json::from_value(raw).unwrap();
            assert!(req.valid());
        }
    }

    #[test]
    fn chained_transfer_from_antigravity_without_transcript_yet_preserves_previous_origin() {
        use crate::session_open::AgentProvider as P;
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let store = Store::new(home.join(".hangar/conversation-transfers"));
        let prev_source = home.join("prev_claude.jsonl");
        let prev_bytes = format!(
            "{}\n{}\n",
            json!({"uuid":"u1","parentUuid":null,"type":"user","timestamp":"2026-12-02T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Pedido inicial"}]}}),
            json!({"uuid":"a1","parentUuid":"u1","type":"assistant","timestamp":"2026-12-02T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"Resposta inicial"}]}}),
        ).into_bytes();
        std::fs::write(&prev_source, &prev_bytes).unwrap();
        store.save(&TransferRecord {
            id: "77777777-7777-4777-8777-777777777777".into(),
            name: "sess-chain-empty".into(),
            source_life: "k:old".into(),
            phase: TransferPhase::Complete,
            source: Some(hangar_conversation_transfer::ConversationSource {
                path: prev_source.to_string_lossy().into_owned(),
                provider: "claude".into(),
                digest: digest(&prev_bytes),
                selected_uuids: vec!["u1".into(), "a1".into()],
            }),
            origin_meta: json!({"provider":"claude","key":"old"}),
            destination_meta: Some(json!({"provider":"antigravity","key":"agy2","lifecycle_id":"k:agy2"})),
            boundary: None,
            error_code: None,
            inline_pending: Some("<hangar-handoff-context transfer_id=\"77777777-7777-4777-8777-777777777777\">\nResumo\n</hangar-handoff-context>".into()),
        }).unwrap();
        let missing_agy = home.join("not-created-yet.jsonl");
        let SourceCapture::Normalized { raw, normalized } = compose_source_bytes(
            &store, home, "sess-chain-empty", P::Antigravity, &missing_agy, "conv-1", "/w", "k:agy2", None, None,
            false,
        ).unwrap() else {
            panic!("transferência encadeada antes do 1º turno deve preservar a origem anterior");
        };
        assert!(raw.is_none());
        let text = String::from_utf8(normalized).unwrap();
        assert!(text.contains("Pedido inicial"));
        assert!(text.contains("Resposta inicial"));
    }
}
