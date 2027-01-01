//! Hábitos do dono: lê as conversas novas, junta as observações de cada projeto, pede ao modelo os padrões e entrega
//! os que valem na abertura das conversas. A rota da página é só do dono.
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_api::session::SessionRow;
use hangar_core::http::json_response;
use hangar_memory::habits::digest::{Digest, What};
use hangar_memory::habits::files::{self, Choice, Cursor, Engine, GLOBAL};
use hangar_memory::habits::{self, ACTION_CHARS, BATCH_CHARS, Book, Habit, INTERVAL_S, MAX_LINES, MIN_LINES, TRIGGER_CHARS, one_line, reply, skill};
use hangar_memory::{Error, forget, project, settings};
use serde::Deserialize;
use serde_json::{Value, json};

use super::summary::{self, CallError};
use super::{denied, failure, scope, transcript_info, unread};
use hangar_core::agent_headers;
use crate::host::MemoryState;
use crate::host::uptime;
use hangar_transcript::history;

pub(super) const PATH: &str = "/api/memory/habits";
const TICK: Duration = Duration::from_secs(30);
const BACKOFF: [Duration; 3] = [Duration::from_secs(5 * 60), Duration::from_secs(15 * 60), Duration::from_secs(60 * 60)];
/// Respostas fora do formato antes de o lote sair da fila: repetir para sempre só gastaria.
const REPLY_ATTEMPTS: u32 = 2;

fn now() -> i64 { chrono::Utc::now().timestamp() }

fn month() -> String { chrono::Local::now().format("%Y-%m").to_string() }

async fn blocking<T: Send + 'static>(action: impl FnOnce() -> Result<T, Error> + Send + 'static) -> Result<T, Error> {
    tokio::task::spawn_blocking(action).await.map_err(|_| Error::Unavailable)?
}

/// O texto dos hábitos para a abertura de uma conversa do projeto. Defeito aqui não tira as notas da abertura.
pub(super) fn opening(root: &Path, project: &str, topics: &BTreeSet<String>) -> String {
    let read = || -> Result<String, Error> {
        if !files::home(root).try_exists()? || !files::choice(root)?.enabled { return Ok(String::new()); }
        files::locked(root, || {
            let (mut own, mut global) = (files::book(root, project)?, files::book(root, GLOBAL)?);
            let (text, shown) = habits::opening(&own, &global, topics, now());
            for (everywhere, id) in &shown {
                let book = if *everywhere { &mut global } else { &mut own };
                if let Some(habit) = book.get_mut(id) { habit.delivered += 1; }
            }
            if shown.iter().any(|(everywhere, _)| !everywhere) { files::set_book(root, project, &own)?; }
            if shown.iter().any(|(everywhere, _)| *everywhere) { files::set_book(root, GLOBAL, &global)?; }
            Ok(text)
        })
    };
    read().unwrap_or_else(|error| {
        tracing::warn!(code = "memory_habits_opening", %error, "hábitos ficaram fora da abertura da conversa");
        String::new()
    })
}

/// Falhas seguidas do provedor antes de o lote sair: um que ele nunca aceita prenderia o projeto para sempre.
const PROVIDER_ATTEMPTS: usize = 12;

/// Espera de um projeto depois de falha, e as respostas recusadas do lote dele.
#[derive(Default)]
struct Pace { failures: usize, until: Duration, rejected: u32 }

impl Pace {
    fn failed(&mut self, now: Duration) {
        self.until = now + BACKOFF[self.failures.min(BACKOFF.len() - 1)];
        self.failures += 1;
    }
}

pub fn spawn(st: Arc<MemoryState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut seen: HashMap<String, Seen> = HashMap::new();
        let mut pace: HashMap<String, Pace> = HashMap::new();
        let mut last: Option<Choice> = None;
        loop {
            tokio::time::sleep(TICK).await;
            let dir = st.hangar_dir.clone();
            let read = blocking(move || {
                let memory = settings::read(&dir)?;
                let root = dir.join("memory");
                if !memory.enabled {
                    // Desligar a Memória também descarta o que esperava análise.
                    if !files::queues(&root)?.is_empty() { files::locked(&root, || files::drop_pending(&root))?; }
                    return Ok(None);
                }
                let choice = files::choice(&root)?;
                Ok(choice.enabled.then_some((memory, choice)))
            }).await;
            let Ok(Some((memory, choice))) = read else { seen.clear(); continue };
            // Outro modelo ou outro teto não herda a espera do anterior.
            if last.as_ref() != Some(&choice) { pace.clear(); last = Some(choice.clone()); }
            collect_all(&st, &memory, &choice, &mut seen).await;
            analyze_due(&st, &memory, &choice, &mut pace).await;
        }
    })
}

/// O que o laço sabe do arquivo de uma conversa.
#[derive(Default)]
struct Seen { read: (String, u64), last: (String, u64), read_at: Duration, source: Option<Source> }

/// Conversa já conferida: basta para ler o fim do arquivo depois de um `/clear` ou de ela fechar.
#[derive(Clone)]
struct Source {
    row: SessionRow,
    key: String,
    project: String,
    /// O arquivo da conversa, ou o de quem a abriu: as filhas de uma tarefa contam como uma conversa só.
    thread: String,
}

fn thread(row: &SessionRow, rows: &[SessionRow]) -> String {
    let mut top = row;
    // Um passo por sessão, no máximo: um laço de ligações não prende a volta.
    for _ in rows {
        let Some(parent) = top.linked_by.as_deref().or(top.orphaned_from.as_deref()) else { break };
        let Some(found) = rows.iter().find(|r| r.name == parent) else { return parent.to_owned() };
        top = found;
    }
    // Só o nome do arquivo: trocar a sessão de conta muda a pasta, e a conversa é a mesma.
    top.jsonl.as_deref().and_then(|path| std::path::Path::new(path).file_name()).map_or_else(|| top.name.clone(), |file| file.to_string_lossy().into_owned())
}

impl Seen {
    /// Ler custa uma busca completa das sessões: conversa em andamento é lida a cada intervalo, e a que parou de
    /// crescer, logo na volta seguinte, antes que feche.
    fn due(&mut self, stamp: &(String, u64), now: Duration) -> bool {
        let quiet = self.last == *stamp;
        self.last.clone_from(stamp);
        self.read != *stamp && (quiet || now.saturating_sub(self.read_at) >= Duration::from_secs(INTERVAL_S.unsigned_abs()))
    }

    /// O arquivo anterior, se cresceu depois da última leitura.
    fn unread_end(&self) -> Option<Source> {
        let source = self.source.as_ref()?;
        let path = source.row.jsonl.as_ref()?;
        let size = std::fs::metadata(path).ok()?.len();
        (self.read != (path.clone(), size)).then(|| source.clone())
    }
}

async fn collect_all(st: &Arc<MemoryState>, memory: &settings::Settings, choice: &Choice, seen: &mut HashMap<String, Seen>) {
    let Some(rows) = st.host.sessions().await else { return };
    let host = st.host.clone();
    let Ok(internal) = tokio::task::spawn_blocking(move || host.internal_paths()).await else { return };
    // Lido uma vez, sem repetir: a conversa saiu da lista ou trocou de arquivo.
    let mut ended = Vec::new();
    seen.retain(|life, state| {
        let row = rows.iter().find(|r| r.lifecycle_id.as_ref() == Some(life));
        if row.and_then(|r| r.jsonl.as_ref()) != state.source.as_ref().and_then(|s| s.row.jsonl.as_ref()) {
            ended.extend(state.unread_end());
            state.source = None;
        }
        row.is_some()
    });
    let reader = Reader::new(st, memory, choice);
    for source in ended {
        let name = source.row.name.clone();
        if let Err(error) = reader.read(st, source).await {
            tracing::warn!(code = "memory_habits_end", session = name, %error, "fim da conversa ficou fora dos hábitos");
        }
    }
    for row in rows.iter() {
        let (Some(life), Some(path)) = (&row.lifecycle_id, &row.jsonl) else { continue };
        if internal.contains(path) { continue; }
        let Ok(file) = std::fs::metadata(path) else { continue };
        let stamp = (path.clone(), file.len());
        let state = seen.entry(life.clone()).or_default();
        if !state.due(&stamp, uptime()) { continue; }
        // Parada desde antes de ligar: não há nada para ler até ela crescer.
        let old = file.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|at| (at.as_secs() as i64) < reader.since as i64);
        if old { state.read = stamp; continue; }
        let read = match authorize(st, row, &rows, memory).await {
            Ok(source) => { state.source = Some(source.clone()); reader.read(st, source).await }
            Err(error) => { state.source = None; Err(error) }
        };
        match read {
            Ok(()) | Err(Error::UnknownProject | Error::Disabled | Error::NotFound) => (state.read, state.read_at) = (stamp, uptime()),
            Err(error) => tracing::warn!(code = "memory_habits_collect", session = row.name, %error, "conversa não pôde ser lida para os hábitos"),
        }
    }
    let dir = st.hangar_dir.clone();
    if let Err(error) = blocking(move || files::prune_cursors(&dir.join("memory"))).await {
        tracing::warn!(code = "memory_habits_cursors", %error, "posições antigas de leitura não puderam ser limpas");
    }
}

/// A conversa é do dono, de um projeto conhecido, e o arquivo é mesmo o dela.
async fn authorize(st: &MemoryState, row: &SessionRow, rows: &[SessionRow], memory: &settings::Settings) -> Result<Source, Error> {
    if unread(row) {
        return Err(Error::UnknownProject);
    }
    let authorized = scope(st, &row.name).await?;
    if authorized.generation != memory.generation || row.jsonl != authorized.transcript
        || Some(&authorized.life) != row.lifecycle_id.as_ref() { return Err(Error::UnknownProject); }
    Ok(Source { row: row.clone(), key: authorized.key.ok_or(Error::UnknownProject)?, project: authorized.project, thread: thread(row, rows) })
}

/// O que vale para todas as conversas da mesma volta.
struct Reader { generation: u64, enabled_at: i64, since: f64, prompts: Arc<Vec<String>>, prefixes: Vec<String> }

impl Reader {
    fn new(st: &MemoryState, memory: &settings::Settings, choice: &Choice) -> Self {
        Self {
            generation: memory.generation, enabled_at: choice.since,
            // Religar a Memória também recomeça: o que foi dito com ela desligada não é lido.
            since: (choice.since as f64).max(memory.capture_since as f64),
            prompts: Arc::new(scheduled_prompts(st)),
            prefixes: st.host.internal_prefixes(),
        }
    }

    /// Põe na fila do projeto o que a conversa tem de novo.
    async fn read(&self, st: &MemoryState, source: Source) -> Result<(), Error> {
        let Source { row, key, project, thread } = source;
        if st.list_home.is_none() { return Err(Error::UnknownProject); }
        let (dir, enabled_at, since, generation) = (st.hangar_dir.clone(), self.enabled_at, self.since, self.generation);
        let (prompts, prefixes) = (self.prompts.clone(), self.prefixes.clone());
        blocking(move || {
            let root = dir.join("memory");
            let resumed = settings::resume_since(&root, &project);
            if resumed == u64::MAX || hangar_memory::summary::excluded(&dir, &format!("k:{key}")) { return Err(Error::UnknownProject); }
            let from = since.max(resumed as f64);
            let known = files::cursor(&root, &key)?;
            let child = row.linked_by.is_some() || row.orphaned_from.is_some();
            let thread = known.thread.clone().filter(|_| child).unwrap_or(thread);
            let request = transcript_info(&row).history_request(None).ok_or(Error::NotFound)?;
            let mut reading = Reading::new(&known, from, request.jsonl.to_string_lossy().into_owned(), &thread, prompts, prefixes);
            reading.cursor.thread = child.then_some(thread);
            reading.cursor.shared |= row.shared;
            // Arquivo trocado ou regravado menor: relê do começo, e a hora do que já foi lido separa o novo.
            let size = std::fs::metadata(&request.jsonl)?.len();
            let start = if known.path == reading.cursor.path && known.offset <= size { known.offset } else { 0 };
            history::each_dated_event(&request, start, |ts, _, event| {
                reading.see(ts, &event);
                !reading.internal
            })?;
            if reading.internal { return Err(Error::NotFound); }
            reading.cursor.offset = reading.anchor.unwrap_or(start);
            if reading.cursor == known { return Ok(()); }
            settings::with_enabled(&dir, generation, |root| files::locked(root, || {
                let current = files::choice(root)?;
                if !current.enabled || current.since != enabled_at || forget::forgotten(root, &project)? { return Err(Error::Disabled); }
                if !reading.cursor.shared { files::append(root, &project, &reading.digest.lines)?; }
                files::set_cursor(root, &key, &reading.cursor)
            }))
        }).await
    }
}

/// Recado de outra sessão, pedido de quem abriu a filha, aviso do app, volta de loop e tarefa agendada (`prompts`) não são
/// a pessoa falando.
pub(super) fn not_typed(text: &str, prompts: &[String]) -> bool {
    let scheduled = |p: &String| text.trim_start().strip_prefix(p.as_str())
        .is_some_and(|rest| rest.trim().is_empty() || rest.trim_start().starts_with("[Hangar — execução oculta"));
    let child = hangar_delegation::guidance::without_child_prefix(text) != text;
    // O pedido montado com um aviso traz texto de fora, que não pode virar hábito do dono.
    let notice = text.contains(hangar_scheduled_tasks::webhook::NOTICE_MARK);
    child || notice || hangar_delegation::coord_marker::is_automatic_message(text) || text.starts_with("[loop ") || prompts.iter().any(scheduled)
}

/// Os textos das tarefas agendadas, como chegam à conversa.
pub(super) fn scheduled_prompts(st: &MemoryState) -> Vec<String> {
    st.host.scheduled_prompts().unwrap_or_default().iter().map(|prompt| prompt.trim().to_owned()).collect()
}

struct Reading {
    digest: Digest,
    cursor: Cursor,
    /// Hora até onde já foi lido e os eventos lidos nessa mesma hora.
    known: (f64, Vec<String>),
    from: f64,
    prefixes: Vec<String>,
    /// Os textos das tarefas agendadas: chegam como mensagem, mas ninguém os digitou agora.
    prompts: Arc<Vec<String>>,
    internal: bool,
    recent: VecDeque<(f64, u64)>,
    /// Linha de onde a próxima volta começa: uma janela antes do fim, que o filtro do `--resume` precisa rever.
    anchor: Option<u64>,
}

impl Reading {
    fn new(known: &Cursor, from: f64, path: String, thread: &str, prompts: Arc<Vec<String>>, prefixes: Vec<String>) -> Self {
        Self {
            digest: Digest::new(hangar_core::ids::sha256_hex(thread.as_bytes())[..16].to_owned()),
            cursor: Cursor { path, ..known.clone() },
            known: (known.ts, known.ids.clone()),
            from,
            prefixes,
            prompts,
            internal: false,
            recent: VecDeque::new(),
            anchor: None,
        }
    }

    fn see(&mut self, ts: f64, event: &ChatEvent) {
        if !ts.is_finite() || event.queued_ts.is_some() { return; }
        if let Some(at) = event.offset {
            self.recent.push_back((ts, at));
            while self.recent.front().is_some_and(|(old, _)| *old < ts - history::REWRITE_WINDOW_S) {
                self.anchor = self.recent.pop_front().map(|(_, at)| at);
            }
        }
        let read = ts < self.known.0 || ts == self.known.0 && self.known.1.contains(&event.id);
        if read || ts < self.from {
            self.digest.remember(event);
            return;
        }
        if ts > self.cursor.ts { (self.cursor.ts, self.cursor.ids) = (ts, Vec::new()); }
        if ts == self.cursor.ts { self.cursor.ids.push(event.id.clone()); }
        if event.kind == ChatKind::UserMsg && let Some(text) = event.text.as_deref() {
            if self.prefixes.iter().any(|p| text.trim_start().starts_with(p)) { self.internal = true; }
            if not_typed(text, &self.prompts) { return; }
        }
        self.digest.observe(event);
    }
}

async fn analyze_due(st: &Arc<MemoryState>, memory: &settings::Settings, choice: &Choice, pace: &mut HashMap<String, Pace>) {
    let resting: BTreeSet<String> = pace.iter().filter(|(_, p)| uptime() < p.until).map(|(id, _)| id.clone()).collect();
    let (dir, wanted) = (st.hangar_dir.clone(), choice.clone());
    let due = blocking(move || {
        let root = dir.join("memory");
        let ledger = files::ledger(&root)?;
        if capped(&wanted, ledger.spent(&month())) { return Ok(Vec::new()); }
        let mut due = Vec::new();
        for project in files::queues(&root)? {
            if resting.contains(&project) || now() - ledger.analyzed.get(&project).copied().unwrap_or(0) < INTERVAL_S || settings::paused(&root, &project) { continue; }
            let mut lines = files::queue(&root, &project)?;
            if lines.len() < MIN_LINES { continue; }
            let mut chars = 0;
            let fits = lines.iter().take(MAX_LINES).take_while(|l| { chars += l.text.len(); chars <= BATCH_CHARS }).count();
            lines.truncate(fits);
            // Só comando do agente: não há pedido do dono para achar, e a chamada seria paga.
            if !lines.iter().any(|l| l.what == What::User) {
                files::locked(&root, || files::consume(&root, &project, &lines))?;
                continue;
            }
            due.push((project, lines));
        }
        Ok(due)
    }).await;
    let due = match due {
        Ok(due) => due,
        Err(error) => {
            tracing::warn!(code = "memory_habits_queue", %error, "fila dos hábitos ilegível");
            return;
        }
    };
    for (project, lines) in due {
        let Some(_slot) = st.host.background_slot() else { return };
        let state = pace.entry(project.clone()).or_default();
        match analyze(st, memory, choice, &project, lines, state).await {
            Ok(true) => { pace.remove(&project); }
            Ok(false) => state.rejected += 1,
            Err(Error::Disabled) => return,
            // Só este projeto espera: os outros têm a vez na próxima volta.
            Err(_) => return state.failed(uptime()),
        }
    }
}

fn capped(choice: &Choice, spent: f64) -> bool {
    matches!(choice.engine, Engine::OpenRouter { .. }) && choice.month_cap_usd.is_some_and(|cap| spent >= cap)
}

/// `false`: o modelo respondeu fora do formato e o lote fica para mais uma tentativa.
async fn analyze(st: &Arc<MemoryState>, memory: &settings::Settings, choice: &Choice, project: &str, lines: Vec<habits::digest::Line>, pace: &Pace) -> Result<bool, Error> {
    let (dir, id) = (st.hangar_dir.clone(), project.to_owned());
    let (input, lines) = blocking(move || {
        let root = dir.join("memory");
        // O teto e o interruptor valem também entre um projeto e outro da mesma volta.
        let current = files::choice(&root)?;
        if !current.enabled || capped(&current, files::ledger(&root)?.spent(&month())) { return Err(Error::Disabled); }
        Ok((reply::input(&files::book(&root, &id)?, &files::book(&root, GLOBAL)?, &lines), lines))
    }).await?;
    let answer = summary::run_habits_prompt(st, memory, &choice.engine, reply::PROMPT, &input).await;
    let (dir, id, generation) = (st.hangar_dir.clone(), project.to_owned(), memory.generation);
    let (rejected, failures) = (pace.rejected, pace.failures);
    blocking(move || settings::with_enabled(&dir, generation, |root| files::locked(root, || {
        let mut ledger = files::ledger(root)?;
        let found = match answer.text {
            Ok(text) => reply::parse(&text),
            Err(CallError::Provider) => Err(Error::Unavailable),
            Err(CallError::Cut | CallError::Refused) => Err(Error::Invalid),
        };
        ledger.charge(&month(), answer.cost_usd);
        let gone = !files::choice(root)?.enabled || forget::forgotten(root, &id)?;
        let result = match found {
            _ if gone => Err(Error::Disabled),
            Ok(found) => {
                let (mut own, mut global) = (files::book(root, &id)?, files::book(root, GLOBAL)?);
                let before = global.clone();
                reply::apply(&id, &mut own, &mut global, found, &lines, now());
                files::set_book(root, &id, &own)?;
                if global != before { files::set_book(root, GLOBAL, &global)?; }
                files::consume(root, &id, &lines)?;
                ledger.problem = None;
                Ok(true)
            }
            Err(Error::Invalid) => {
                ledger.problem = Some("reply".into());
                let last = rejected + 1 >= REPLY_ATTEMPTS;
                if last { files::consume(root, &id, &lines)?; }
                tracing::warn!(code = "memory_habits_reply", again = !last, "resposta do modelo para os hábitos recusada");
                Ok(last)
            }
            Err(error) => {
                ledger.problem = Some("provider".into());
                if (failures + 1).is_multiple_of(PROVIDER_ATTEMPTS) { files::consume(root, &id, &lines)?; }
                Err(error)
            }
        };
        if !gone && result.is_ok() { ledger.analyzed.insert(id, now()); }
        files::set_ledger(root, &ledger)?;
        result
    }))).await
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Configure {
        #[serde(default)]
        enabled: Option<bool>,
        #[serde(default)]
        engine: Option<Engine>,
        /// Zero = sem limite.
        #[serde(default)]
        month_cap_usd: Option<f64>,
    },
    Edit { place: String, id: String, trigger: String, text: String },
    Approve { place: String, id: String },
    /// Passa a valer em todos os projetos.
    Everywhere { place: String, id: String },
    Delete { place: String, id: String },
    SkillDraft { place: String, ids: Vec<String> },
    SkillSave { name: String, content: String, place: String, ids: Vec<String> },
}

pub(super) async fn view_route(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    if agent_headers::presented(req.headers()) { return denied(); }
    answer(view(&st).await)
}

pub(super) async fn action_route(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    if agent_headers::presented(req.headers()) { return denied(); }
    let Ok(raw) = to_bytes(req.into_body(), 64 * 1024).await else { return failure(Error::Invalid) };
    let Ok(action) = serde_json::from_slice::<Action>(&raw) else { return failure(Error::Invalid) };
    answer(act(&st, action).await)
}

fn answer(result: Result<Value, Error>) -> Response {
    match result { Ok(value) => json_response(StatusCode::OK, value), Err(error) => failure(error) }
}

async fn act(st: &Arc<MemoryState>, action: Action) -> Result<Value, Error> {
    let dir = st.hangar_dir.clone();
    let memory = blocking(move || settings::read(&dir)).await?;
    if !memory.enabled { return Err(Error::Disabled); }
    if let Action::Configure { enabled, engine, .. } = &action && (*enabled == Some(true) || engine.is_some()) {
        let apis = summary::available_apis(st).await;
        let dir = st.hangar_dir.clone();
        let current = blocking(move || files::choice(&dir.join("memory"))).await?;
        let wanted = engine.clone().unwrap_or(current.engine);
        // Ligar sem quem responda deixaria a pessoa esperando hábitos que nunca viriam.
        if !serves(&apis, &memory, &wanted) { return Err(Error::Conflict); }
    }
    let skills = st.env.home.join(".claude").join("skills");
    let dir = st.hangar_dir.clone();
    let extra = blocking(move || settings::with_enabled(&dir, memory.generation, |root| files::locked(root, || change(root, &skills, action)))).await?;
    match extra { Some(extra) => Ok(extra), None => view(st).await }
}

/// O que a ação devolve no lugar da página; `None` = a página relida.
fn change(root: &Path, skills: &Path, action: Action) -> Result<Option<Value>, Error> {
    let edit = |place: &str, id: &str, action: &dyn Fn(&mut Habit)| -> Result<Option<Value>, Error> {
        let mut book = files::book(root, place)?;
        action(book.get_mut(id).filter(|h| !h.dismissed).ok_or(Error::NotFound)?);
        files::set_book(root, place, &book)?;
        Ok(None)
    };
    match action {
        Action::Configure { enabled, engine, month_cap_usd } => {
            let mut choice = files::choice(root)?;
            let before = choice.clone();
            if let Some(engine) = engine {
                if let Engine::OpenRouter { model } = &engine
                    && (model.trim().is_empty() || model.len() > 120 || model.contains(char::is_whitespace)) { return Err(Error::Invalid); }
                choice.engine = engine;
            }
            if let Some(cap) = month_cap_usd {
                if !cap.is_finite() || !(0. ..=10_000.).contains(&cap) { return Err(Error::Invalid); }
                choice.month_cap_usd = (cap > 0.).then_some(cap);
            }
            if let Some(on) = enabled && on != choice.enabled {
                choice.enabled = on;
                if on { choice.since = now(); } else { files::drop_pending(root)?; }
            }
            files::set_choice(root, &choice)?;
            // A falha era do modelo anterior.
            if (choice.enabled, &choice.engine) != (before.enabled, &before.engine) {
                let mut ledger = files::ledger(root)?;
                if ledger.problem.take().is_some() { files::set_ledger(root, &ledger)?; }
            }
            Ok(None)
        }
        Action::Edit { place, id, trigger, text } => {
            let (trigger, text) = (one_line(&trigger, TRIGGER_CHARS), one_line(&text, ACTION_CHARS));
            if trigger.is_empty() || text.is_empty() { return Err(Error::Invalid); }
            edit(&place, &id, &|h| { h.trigger.clone_from(&trigger); h.action.clone_from(&text); })
        }
        Action::Approve { place, id } => edit(&place, &id, &|h| h.approved = true),
        Action::Delete { place, id } => edit(&place, &id, &|h| h.dismissed = true),
        Action::Everywhere { place, id } => {
            if place == GLOBAL { return Err(Error::Invalid); }
            let (mut own, mut global) = (files::book(root, &place)?, files::book(root, GLOBAL)?);
            let at = own.habits.iter().position(|h| h.id == id && !h.dismissed).ok_or(Error::NotFound)?;
            let mut habit = own.habits.remove(at);
            habit.approved = true;
            habit.origin = Some(place.clone());
            if let Some(old) = global.habits.iter().position(|h| h.id == id) {
                let old = global.habits.remove(old);
                habit.delivered += old.delivered;
                habit.said.extend(old.said);
                habit.rule |= old.rule;
            }
            global.habits.push(habit);
            // O global primeiro: uma queda no meio deixa o hábito nos dois, nunca em nenhum.
            files::set_book(root, GLOBAL, &global)?;
            files::set_book(root, &place, &own)?;
            Ok(None)
        }
        Action::SkillDraft { place, ids } => {
            let draft = skill::draft(&files::book(root, &place)?, &ids)?;
            Ok(Some(json!({"name": draft.name, "content": draft.content})))
        }
        Action::SkillSave { name, content, place, ids } => {
            let mut book = files::book(root, &place)?;
            let path = skill::save(skills, &name, &content)?;
            for habit in book.habits.iter_mut().filter(|h| ids.contains(&h.id)) { habit.skill = true; }
            files::set_book(root, &place, &book)?;
            Ok(Some(json!({"path": path.to_string_lossy()})))
        }
    }
}

fn serves(apis: &summary::AvailableApis, memory: &settings::Settings, engine: &Engine) -> bool {
    match engine {
        Engine::OpenRouter { .. } => apis.openrouter,
        Engine::Claude => apis.claude_harness,
        Engine::Writer => summary::writer_on_account(&memory.summary),
    }
}

async fn view(st: &Arc<MemoryState>) -> Result<Value, Error> {
    let apis = summary::available_apis(st).await;
    let dir = st.hangar_dir.clone();
    blocking(move || {
        let memory = settings::read(&dir)?;
        if !memory.enabled { return Err(Error::Disabled); }
        let root = dir.join("memory");
        let (choice, ledger, now) = (files::choice(&root)?, files::ledger(&root)?, now());
        let mut places: Vec<(String, Book)> = Vec::new();
        for place in files::books(&root)? { let book = files::book(&root, &place)?; places.push((place, book)); }
        let (mut listed, mut groups) = (Vec::new(), Vec::new());
        let mut spread: HashMap<&str, usize> = HashMap::new();
        for (_, book) in places.iter().filter(|(p, _)| p != GLOBAL) {
            for habit in book.live() { *spread.entry(&habit.id).or_default() += 1; }
        }
        for (place, book) in &places {
            let label = if place == GLOBAL { Value::Null } else { json!(project::label(&root, place)) };
            for habit in book.live() {
                let others = spread.get(habit.id.as_str()).copied().unwrap_or(0) - usize::from(place != GLOBAL);
                // `count` repete `sessions`: o app já instalado não abre a página sem ele.
                listed.push(json!({
                    "place": place, "project": label, "id": habit.id, "trigger": habit.trigger, "text": habit.action,
                    "state": habit.state(now), "confidence": habit.confidence(now), "count": habit.said.len(), "sessions": habit.said.len(),
                    "quote": habit.quote, "last_seen": habit.last_seen, "delivered": habit.delivered, "other_projects": others,
                }));
            }
            for ids in skill::groups(book, now) { groups.push(json!({"place": place, "project": label, "ids": ids})); }
        }
        listed.sort_by(|a, b| b["confidence"].as_f64().unwrap_or(0.).total_cmp(&a["confidence"].as_f64().unwrap_or(0.)));
        let spent = ledger.spent(&month());
        Ok(json!({
            "enabled": choice.enabled, "engine": choice.engine, "default_model": files::DEFAULT_MODEL,
            "month_cap_usd": choice.month_cap_usd, "month_usd": spent, "capped": capped(&choice, spent),
            "openrouter_available": apis.openrouter, "claude_available": apis.claude_harness,
            "writer_available": serves(&apis, &memory, &Engine::Writer),
            "last_at": ledger.analyzed.values().max(), "problem": ledger.problem, "shown_max": habits::SHOWN_MAX,
            "habits": listed, "groups": groups,
        }))
    }).await
}

#[cfg(test)]
mod tests;
