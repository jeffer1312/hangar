//! Captura agendada fora do envio e somente para a vida autorizada.
mod pending;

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

fn destination(config: &dictation::model::OrganizationConfig) -> Option<(String, String)> {
    let endpoint = config.llm_base_url.trim().trim_end_matches('/');
    let model = config.llm_model.trim();
    if !endpoint.starts_with("https://") && !endpoint.starts_with("http://")
        || config.llm_api_key.trim().is_empty()
        || model.is_empty()
    {
        return None;
    }
    let url = reqwest::Url::parse(endpoint).ok()?;
    let host = url.host_str()?;
    let id = hangar_core::ids::sha256_hex(format!("{endpoint}\0{model}").as_bytes());
    Some((
        id,
        format!("{host} · {}", hangar_dream::secrets::scrub(model)),
    ))
}

pub(super) async fn api_destination(st: &AppState) -> Option<(String, String)> {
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

// A vida só pode alimentar o projeto em que nasceu, mesmo que a origem Git mude depois.
fn origin_path(root: &Path, key: &str) -> Result<std::path::PathBuf, Error> {
    let directory = root.join("origins");
    let path = directory.join(hangar_core::ids::sha256_hex(key.as_bytes()));
    if directory.is_symlink() || path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

pub(crate) fn remember_project(dir: &Path, key: &str, cwd: &Path) {
    let Ok(state) = settings::read(dir) else {
        return;
    };
    if !active(&state) {
        return;
    }
    let recorded = settings::with_enabled(dir, state.generation, |root| {
        let path = origin_path(root, key)?;
        if !path.try_exists()? {
            let id = project::resolve(root, cwd)?;
            std::fs::create_dir_all(root.join("origins"))?;
            hangar_core::fs::atomic_write(&path, id.as_bytes())?;
        }
        Ok(())
    });
    // A sessão continua utilizável sem captura.
    if recorded.is_err() {
        tracing::warn!(
            code = "memory_capture_origin_missing",
            "captura indisponível para a nova conversa"
        );
    }
}

fn require_origin(root: &Path, key: &str, project: &str) -> Result<(), Error> {
    if std::fs::read(origin_path(root, key)?).as_deref().ok() != Some(project.as_bytes()) {
        return Err(Error::UnknownProject);
    }
    Ok(())
}

fn idle(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified)
        .is_ok_and(|elapsed| elapsed >= Duration::from_secs(120))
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
            if let Err(err) = pending::enqueue(st, &row, &current).await
                && !matches!(err, Error::Disabled | Error::UnknownProject)
            {
                tracing::warn!(
                    code = "memory_pending_unavailable",
                    "não foi possível reservar o resumo final"
                );
            }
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
            pending::drain(&st, &settings, &mut retry).await;
            let now = SystemTime::now();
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
                // A descoberta crua ainda não tem os fatos de atividade da lista.
                let flush = row.asleep
                    || idle(modified, now)
                    || seen.get(life).is_some_and(|old| old.path != *path);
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
                match process(&st, row, &settings, flush, None).await {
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
    pending: Option<&pending::Job>,
) -> Result<bool, Error> {
    if row.shared
        || row.owner.is_some()
        || row.guest_kind.is_some()
        || row.orq_arbiter.is_some()
        || row.provider == "orq"
    {
        return Err(Error::UnknownProject);
    }
    let authorized = match pending {
        Some(job) => job.scope.clone(),
        None => scope(st, &row.name).await?,
    };
    if authorized.generation != settings.generation
        || row.jsonl.is_none()
        || row.jsonl != authorized.transcript
        || Some(&authorized.life) != row.lifecycle_id.as_ref()
        || row.cwd.as_deref().map(Path::new) != Some(authorized.cwd.as_path())
    {
        return Err(Error::UnknownProject);
    }
    let key = authorized.key.clone().ok_or(Error::UnknownProject)?;
    if let Some(job) = pending {
        job.check(st).await?;
    }
    let _in_flight = Running::acquire(&key)?;
    let dirs = st.list.env().dirs.as_ref().ok_or(Error::UnknownProject)?;
    let home = dirs.home.clone();
    let claude = dirs.claude.clone();
    let directory = st.hangar_dir.clone();
    let since = settings.capture_since;
    let closed_start = pending.map(|job| job.created);
    let mut initial = row.clone();
    initial.transfer_id.clone_from(&authorized.transfer);
    let (authorized, project, batch, flush) = tokio::task::spawn_blocking(move || {
        let created = match closed_start {
            Some(created) => created,
            None => creation(&home, &key, &initial.provider, since)?,
        };
        if summary::excluded(&directory, &format!("k:{key}")) {
            return Err(Error::UnknownProject);
        }
        let (project, mut batch) = in_scope(&directory, &authorized, None, |store| {
            Capture::begin(store, &key, &initial.name)
        })?;
        if authorized.transfer.is_none()
            && let Some(sid) = authorized.sid.as_deref()
        {
            batch.follow_conversation(&initial.provider, sid);
        }
        let boundary = read_events(
            &mut batch,
            &initial,
            &home,
            &claude,
            created,
            project.resumed,
        )?;
        Ok::<_, Error>((authorized, project, batch, flush || boundary))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    revalidate(st, row, &authorized, pending).await?;
    let directory = st.hangar_dir.clone();
    let (authorized, project, batch, rejected) = tokio::task::spawn_blocking(move || {
        let (_, rejected) = in_scope(&directory, &authorized, Some(&project), |_| {
            batch.checkpoint(&directory)?;
            batch.rejected(&directory)
        })?;
        Ok::<_, Error>((authorized, project, batch, rejected))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if rejected || !batch.ready(flush)? {
        return Ok(true);
    }
    let output = generate(
        st,
        row,
        settings,
        &authorized,
        &project,
        &batch.input(),
        pending,
    )
    .await;
    revalidate(st, row, &authorized, pending).await?;
    let directory = st.hangar_dir.clone();
    let provider = row.provider.clone();
    let conversation =
        crate::locate::session_key(row.jsonl.as_deref().ok_or(Error::UnknownProject)?);
    tokio::task::spawn_blocking(move || {
        let (_, finished) = in_scope(
            &directory,
            &authorized,
            Some(&project),
            |store| match output
                .and_then(|text| batch.commit(store, &provider, &conversation, &text))
            {
                Ok(()) => Ok(false),
                Err(Error::Invalid) => {
                    batch.reject(&directory)?;
                    Ok(true)
                }
                Err(error) => Err(error),
            },
        )?;
        Ok::<_, Error>(finished)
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
        require_origin(
            root,
            scope.key.as_deref().ok_or(Error::UnknownProject)?,
            &id,
        )?;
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

fn creation(home: &Path, key: &str, provider: &str, since: u64) -> Result<f64, Error> {
    let spec = crate::session_open::record::read(home, key)?.ok_or(Error::UnknownProject)?;
    if spec.key != key
        || spec.provider.name() != provider
        || spec.read_only
        || !spec.created_at.is_finite()
        || spec.created_at.floor() <= since as f64
    {
        return Err(Error::UnknownProject);
    }
    Ok(spec.created_at.floor())
}

async fn revalidate(
    st: &AppState,
    row: &SessionRow,
    authorized: &Scope,
    pending: Option<&pending::Job>,
) -> Result<(), Error> {
    if let Some(job) = pending {
        return job.check(st).await;
    }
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
    pending: Option<&pending::Job>,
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
                || settings.api_destination != destination(&config).map(|(id, _)| id)
            {
                return Err(Error::Disabled);
            }
            revalidate(st, row, authorized, pending).await?;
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
            .map_err(provider_error);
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
    // O catálogo pode aguardar uma vaga. A autorização precisa valer na hora do envio.
    let model = rename_suggestion::harness_model(st, &config, &context)
        .await
        .map_err(|_| Error::Unavailable)?;
    revalidate(st, row, authorized, pending).await?;
    if settings::resume_since(&st.hangar_dir.join("memory"), &project.id) != project.resumed {
        return Err(Error::Disabled);
    }
    dictation::harness::run_prompt(st, &context, &model, summary::PROMPT, input, TIMEOUT)
        .await
        .map_err(provider_error)
}

fn provider_error(code: &str) -> Error {
    match code {
        "dictation_api_invalid_response" | "dictation_organization_failed" => Error::Invalid,
        _ => Error::Unavailable,
    }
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
    let mut internal = false;
    let mut observe = |ts: f64, event: hangar_api::chat::ChatEvent| {
        if !ts.is_finite() || ts < since || event.queued_ts.is_some() {
            return;
        }
        if resumed > 0 && ts.floor() <= resumed as f64 {
            batch.skip_paused(&event.id);
            return;
        }
        let Some(text) = event.text.as_deref() else {
            return;
        };
        let role = match event.kind {
            ChatKind::Notice if text == "compacted" => {
                boundary = batch.has_events();
                return;
            }
            ChatKind::UserMsg => Role::User,
            ChatKind::AssistantMsg => Role::Assistant,
            _ => return,
        };
        if role == Role::User
            && prefixes
                .iter()
                .any(|prefix| text.trim_start().starts_with(prefix))
        {
            internal = true;
            return;
        }
        batch.observe(&event.id, role, text);
    };
    if row.transfer_id.is_some() {
        let events = crate::speech::history::transfer_history::published_history(
            home,
            &row.name,
            &info,
            usize::MAX,
        )?
        .ok_or(Error::UnknownProject)?;
        for event in events {
            observe(event.ts.unwrap_or(since), event);
        }
    } else {
        let request = info.history_request(None).ok_or(Error::UnknownProject)?;
        history::each_dated_event(&request, observe)?;
    }
    if internal {
        return Err(Error::UnknownProject);
    }
    Ok(boundary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_memory::store::Store;
    use serde_json::json;

    #[test]
    fn memory_summary_rejects_bad_responses_and_retries_transient_failures() {
        assert!(matches!(
            provider_error("dictation_api_invalid_response"),
            Error::Invalid
        ));
        assert!(matches!(
            provider_error("dictation_api_rate_limited"),
            Error::Unavailable
        ));
    }

    #[test]
    fn memory_summary_destination_hides_secrets_and_pins_the_endpoint_and_model() {
        let mut config = dictation::model::OrganizationConfig {
            llm_base_url: "https://api.example/v1/private-path".into(),
            llm_api_key: "secret".into(),
            llm_model: "modelo".into(),
            ..Default::default()
        };
        let (first, label) = destination(&config).unwrap();
        assert_eq!(label, "api.example · modelo");
        config.llm_api_key = "rotated".into();
        assert_eq!(destination(&config).unwrap().0, first);
        config.llm_model = "novo".into();
        assert_ne!(destination(&config).unwrap().0, first);
        config.llm_model = "modelo".into();
        config.llm_base_url = "https://api.example/v2".into();
        assert_ne!(destination(&config).unwrap().0, first);
    }

    #[test]
    fn memory_summary_rejects_rebinding_the_same_life() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let cwd = dir.join("src");
        let other = dir.join("other");
        std::fs::create_dir(&cwd).unwrap();
        std::fs::create_dir(&other).unwrap();
        settings::set(dir, true).unwrap();
        settings::configure(dir, true, Some(SummaryMode::Session)).unwrap();
        let root = dir.join("memory");
        remember_project(dir, "life", &cwd);
        require_origin(&root, "life", &project::resolve(&root, &cwd).unwrap()).unwrap();
        project::bind(&root, &cwd, &other).unwrap();
        remember_project(dir, "life", &cwd);
        assert!(require_origin(&root, "life", &project::resolve(&root, &cwd).unwrap()).is_err());
    }

    #[test]
    fn memory_summary_flushes_short_conversations_after_two_minutes() {
        let written = SystemTime::UNIX_EPOCH;
        assert!(!idle(written, written + Duration::from_secs(119)));
        assert!(idle(written, written + Duration::from_secs(120)));
    }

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
