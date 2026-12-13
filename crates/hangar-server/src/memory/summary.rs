//! Captura agendada fora do envio e somente para a vida autorizada.
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use hangar_api::chat::ChatKind;
use hangar_api::session::SessionRow;
use hangar_memory::{
    Error, project,
    settings::{self, Settings, SummaryMode},
    store::Store,
    summary::{self, Capture, Role},
};

use super::{Scope, scope};
use crate::dictation::{self, rename_suggestion};
use crate::routes::AppState;
use crate::transcript::history;

fn destination(config: &dictation::model::OrganizationConfig) -> Option<String> {
    let endpoint = config.llm_base_url.trim().trim_end_matches('/');
    let model = config.llm_model.trim();
    if !endpoint.starts_with("https://") && !endpoint.starts_with("http://")
        || config.llm_api_key.trim().is_empty()
        || model.is_empty()
    {
        return None;
    }
    Some(hangar_core::ids::sha256_hex(
        format!("{endpoint}\0{model}").as_bytes(),
    ))
}

pub(super) async fn api_destination(st: &AppState) -> Option<String> {
    destination(&dictation::routes::configuration(st).await.ok()?)
}

const TICK: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_secs(600);
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(PartialEq, Eq)]
struct Stamp {
    path: String,
    size: u64,
    modified: SystemTime,
    generation: u64,
    flush: bool,
}

// O encerramento e o ciclo periódico podem observar o mesmo lote.
static ACTIVE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(std::sync::Mutex::default);

struct Running(String);
impl Running {
    fn acquire(key: &str) -> Result<Self, Error> {
        let mut active = ACTIVE.lock().map_err(|_| Error::Unavailable)?;
        if !active.insert(key.to_owned()) {
            return Err(Error::Conflict);
        }
        Ok(Self(key.to_owned()))
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

fn active(settings: &Settings) -> bool {
    settings.enabled && settings.summary != SummaryMode::Manual && settings.capture_since > 0
}

/// Melhor esforço enquanto o servidor ainda consegue provar a identidade da sessão.
pub(crate) async fn before_close(st: &Arc<AppState>, name: &str) {
    let Ok(current) = settings::read(&st.hangar_dir) else {
        return;
    };
    if !active(&current) {
        return;
    }
    let attempt = async {
        let Ok(Some((row, _))) = st.list.fresh_session(name).await else {
            return;
        };
        let search = st.search.clone();
        let Ok(internal) = tokio::task::spawn_blocking(move || search.internal_paths()).await
        else {
            return;
        };
        if row
            .jsonl
            .as_ref()
            .is_some_and(|path| !internal.contains(path))
        {
            let _ = process(st, &row, &current, true).await;
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), Box::pin(attempt)).await;
}

#[derive(PartialEq, Eq)]
struct Project {
    id: String,
    resumed: u64,
}

pub(crate) fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut seen: HashMap<String, Stamp> = HashMap::new();
        let mut retry: HashMap<String, Instant> = HashMap::new();
        loop {
            tokio::time::sleep(TICK).await;
            let Ok(settings) = settings::read(&st.hangar_dir) else {
                continue;
            };
            if !active(&settings) {
                seen.clear();
                retry.clear();
                continue;
            }
            let Ok(rows) = st.list.discover(None).await else {
                continue;
            };
            let search = st.search.clone();
            let Ok(internal) = tokio::task::spawn_blocking(move || search.internal_paths()).await
            else {
                continue;
            };
            let now = crate::state::monitor::wall_now();
            seen.retain(|life, _| rows.iter().any(|r| r.lifecycle_id.as_ref() == Some(life)));
            retry.retain(|_, until| *until > Instant::now());
            for row in rows.iter() {
                let (Some(life), Some(path)) = (&row.lifecycle_id, &row.jsonl) else {
                    continue;
                };
                if internal.contains(path) || retry.contains_key(life) {
                    continue;
                }
                let Ok(metadata) = std::fs::metadata(path) else {
                    continue;
                };
                let Ok(modified) = metadata.modified() else {
                    continue;
                };
                let flush = row.asleep
                    || (row.transfer_id.is_some()
                        && seen.get(life).is_none_or(|old| old.path != *path))
                    || (row.state != "working"
                        && row.last_activity.is_some_and(|last| now - last >= 120.0));
                let stamp = Stamp {
                    path: path.clone(),
                    size: metadata.len(),
                    modified,
                    generation: settings.generation,
                    flush,
                };
                if seen.get(life) == Some(&stamp) {
                    continue;
                }
                match process(&st, row, &settings, flush).await {
                    Ok(true) => {
                        seen.insert(life.clone(), stamp);
                    }
                    Ok(false) => {
                        seen.remove(life);
                    }
                    Err(Error::UnknownProject | Error::Disabled | Error::NotFound) => {}
                    Err(_) => {
                        retry.insert(life.clone(), Instant::now() + RETRY);
                    }
                }
            }
        }
    })
}

// A leitura do transcript e a inferência rodam sem as travas da memória.
async fn process(
    st: &Arc<AppState>,
    row: &SessionRow,
    settings: &Settings,
    flush: bool,
) -> Result<bool, Error> {
    if row.shared
        || row.owner.is_some()
        || row.guest_kind.is_some()
        || row.orq_arbiter.is_some()
        || row.provider == "orq"
    {
        return Err(Error::UnknownProject);
    }
    let authorized = scope(st, &row.name).await?;
    if authorized.generation != settings.generation
        || Some(&authorized.life) != row.lifecycle_id.as_ref()
        || row.cwd.as_deref().map(Path::new) != Some(authorized.cwd.as_path())
    {
        return Err(Error::UnknownProject);
    }
    let key = crate::session_description::row_key(&st.list.env().mux, row)
        .await
        .ok_or(Error::UnknownProject)?;
    let _in_flight = Running::acquire(&key)?;
    let dirs = st.list.env().dirs.as_ref().ok_or(Error::UnknownProject)?;
    let home = dirs.home.clone();
    let claude = dirs.claude.clone();
    let directory = st.hangar_dir.clone();
    let since = settings.capture_since;
    let initial = row.clone();
    let (authorized, project, batch, flush) = tokio::task::spawn_blocking(move || {
        let spec = crate::session_open::record::read(&home, &key)?.ok_or(Error::UnknownProject)?;
        if spec.key != key
            || spec.name != initial.name
            || spec.provider.name() != initial.provider
            || spec.read_only
            || !spec.created_at.is_finite()
            || spec.created_at.floor() <= since as f64
        {
            return Err(Error::UnknownProject);
        }
        if summary::excluded(&directory, &format!("k:{key}")) {
            return Err(Error::UnknownProject);
        }
        let (project, mut batch) = in_scope(&directory, &authorized, None, |store| {
            Capture::begin(store, &key, &initial.name)
        })?;
        let boundary = read_events(
            &mut batch,
            &initial,
            &home,
            &claude,
            spec.created_at.floor(),
            project.resumed,
        )?;
        Ok::<_, Error>((authorized, project, batch, flush || boundary))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    revalidate(st, row, &authorized).await?;
    let directory = st.hangar_dir.clone();
    let (authorized, project, batch) = tokio::task::spawn_blocking(move || {
        in_scope(&directory, &authorized, Some(&project), |_| {
            batch.checkpoint(&directory)
        })?;
        Ok::<_, Error>((authorized, project, batch))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if !batch.ready(flush)? {
        return Ok(true);
    }
    let output = generate(st, row, settings, &authorized, &project, &batch.input()).await?;
    revalidate(st, row, &authorized).await?;
    let directory = st.hangar_dir.clone();
    let provider = row.provider.clone();
    let conversation =
        crate::locate::session_key(row.jsonl.as_deref().ok_or(Error::UnknownProject)?);
    tokio::task::spawn_blocking(move || {
        in_scope(&directory, &authorized, Some(&project), |store| {
            batch.commit(store, &provider, &conversation, &output)
        })?;
        Ok::<_, Error>(false)
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

fn in_scope<T>(
    dir: &Path,
    scope: &Scope,
    expected: Option<&Project>,
    action: impl FnOnce(&Store) -> Result<T, Error>,
) -> Result<(Project, T), Error> {
    settings::with_enabled(dir, scope.generation, |root| {
        let id = project::resolve(root, &scope.cwd)?;
        let project = Project {
            id: id.clone(),
            resumed: settings::resume_since(root, &id),
        };
        let private = root.join("private");
        if private.is_symlink()
            || project.resumed == u64::MAX
            || expected.is_some_and(|previous| previous != &project)
            || id != scope.project
            || hangar_memory::privacy::excluded(dir, scope.identity())
        {
            return Err(Error::UnknownProject);
        }
        let value = action(&Store::new(&private.join(id)))?;
        Ok((project, value))
    })
}

async fn revalidate(st: &AppState, row: &SessionRow, authorized: &Scope) -> Result<(), Error> {
    if scope(st, &row.name).await? != *authorized {
        return Err(Error::UnknownProject);
    }
    let (fresh, _) = st
        .list
        .fresh_session(&row.name)
        .await
        .map_err(|_| Error::Unavailable)?
        .ok_or(Error::UnknownProject)?;
    if !rename_suggestion::same_life(row, &fresh)
        || fresh.jsonl != row.jsonl
        || fresh.engine != row.engine
        || fresh.engine_account != row.engine_account
        || fresh.transfer_id != row.transfer_id
    {
        return Err(Error::UnknownProject);
    }
    Ok(())
}

async fn generate(
    st: &AppState,
    row: &SessionRow,
    settings: &Settings,
    authorized: &Scope,
    project: &Project,
    input: &str,
) -> Result<String, Error> {
    use crate::accounts::Provider;
    let _slot = rename_suggestion::BACKGROUND_LIGHT_SLOTS
        .try_acquire()
        .map_err(|_| Error::Unavailable)?;
    let config = dictation::routes::configuration(st)
        .await
        .map_err(|_| Error::Unavailable)?;
    let context = match &settings.summary {
        SummaryMode::Manual => return Err(Error::Disabled),
        SummaryMode::Api => {
            if settings.api_destination.is_none()
                || settings.api_destination != destination(&config)
            {
                return Err(Error::Disabled);
            }
            revalidate(st, row, authorized).await?;
            if settings::resume_since(&st.hangar_dir.join("memory"), &project.id) != project.resumed
            {
                return Err(Error::Disabled);
            }
            return dictation::service::run_external_prompt(
                st,
                &config,
                summary::PROMPT,
                input,
                TIMEOUT,
            )
            .await
            .map_err(|_| Error::Unavailable);
        }
        SummaryMode::Session => {
            if !matches!(row.provider.as_str(), "claude" | "codex") || row.limited {
                return Err(Error::Unavailable);
            }
            let request = dictation::model::OrganizationRequest {
                session: Some(row.name.clone()),
                harness_allowed: true,
                ..Default::default()
            };
            dictation::context::for_row(st, row, &request).map_err(|_| Error::Unavailable)?
        }
        SummaryMode::Account { provider, account } => {
            let target = match provider.as_str() {
                "claude" => Provider::Claude,
                "codex" => Provider::Codex,
                _ => return Err(Error::Invalid),
            };
            if !hangar_core::ids::valid_config_name(account) {
                return Err(Error::Invalid);
            }
            let chosen = st
                .accounts
                .resolve(target, account)
                .map_err(|_| Error::Unavailable)?;
            dictation::context::account(provider, &chosen.home, &st.accounts.env)
                .map_err(|_| Error::Unavailable)?
        }
    };
    revalidate(st, row, authorized).await?;
    if settings::resume_since(&st.hangar_dir.join("memory"), &project.id) != project.resumed {
        return Err(Error::Disabled);
    }
    rename_suggestion::run_harness_prompt(st, &config, &context, summary::PROMPT, input, TIMEOUT)
        .await
        .map_err(|_| Error::Unavailable)
}

// O horário de certas mensagens do Codex está na linha do rollout e não no ChatEvent.
fn read_events(
    batch: &mut Capture,
    row: &SessionRow,
    home: &Path,
    claude: &Path,
    since: f64,
    resumed: u64,
) -> Result<bool, Error> {
    let mut info = crate::locate::info_of(row, claude);
    info.provider = row.provider.clone();
    info.history = serde_json::Value::Null;
    let prefixes = crate::search::internal_prefixes();
    let mut boundary = false;
    let events = if row.transfer_id.is_some() {
        let events = crate::speech::history::transfer_history::published_history(
            home,
            &row.name,
            &info,
            usize::MAX,
        )?
        .ok_or(Error::UnknownProject)?;
        events
            .into_iter()
            .map(|event| (event.ts.unwrap_or(since), event))
            .collect()
    } else {
        let request = info.history_request(None).ok_or(Error::UnknownProject)?;
        history::dated_history_capped(&request, u64::MAX)?
    };
    for (ts, event) in events {
        if !ts.is_finite() || ts < since || event.queued_ts.is_some() {
            continue;
        }
        if resumed > 0 && ts.floor() <= resumed as f64 {
            batch.skip_paused(&event.id);
            continue;
        }
        let Some(text) = event.text.as_deref() else {
            continue;
        };
        let role = match event.kind {
            ChatKind::Notice if text == "compacted" => {
                boundary = batch.has_events();
                continue;
            }
            ChatKind::UserMsg => Role::User,
            ChatKind::AssistantMsg => Role::Assistant,
            _ => continue,
        };
        if role == Role::User
            && prefixes
                .iter()
                .any(|prefix| text.trim_start().starts_with(prefix))
        {
            return Err(Error::UnknownProject);
        }
        batch.observe(&event.id, role, text);
    }
    Ok(boundary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_memory::store::Store;
    use serde_json::json;

    #[test]
    fn memory_summary_incremental_reads_the_six_native_transcripts() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("store"));
        let time = "2026-01-01T00:00:00Z";
        let pi = json!({"type":"message","id":"a","timestamp":time,"message":{"role":"user","content":[{"type":"text","text":"pedido"}]}});
        for (provider, line) in [
            (
                "claude",
                json!({"type":"user","uuid":"a","timestamp":time,"message":{"role":"user","content":"pedido"}}),
            ),
            (
                "codex",
                json!({"type":"response_item","timestamp":time,"payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"pedido"}]}}),
            ),
            ("pi", pi.clone()),
            ("omp", pi),
            (
                "kimi",
                json!({"type":"context.append_message","time":1767225600000_u64,"message":{"id":"a","role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":"pedido"}]}}),
            ),
            (
                "antigravity",
                json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","created_at":time,"content":"<USER_REQUEST>\npedido\n</USER_REQUEST>"}),
            ),
        ] {
            let path = dir.path().join(format!("{provider}.jsonl"));
            std::fs::write(&path, format!("{line}\n")).unwrap();
            let row: SessionRow =
                serde_json::from_value(json!({"name":"tema","provider":provider,"jsonl":path}))
                    .unwrap();
            let mut batch = Capture::begin(&store, "key", "tema").unwrap();
            read_events(&mut batch, &row, dir.path(), dir.path(), 1.0, 0).unwrap();
            assert!(batch.input().contains("pedido"), "{provider}");
        }
    }
}
