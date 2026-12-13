//! Observação independente do chat e do índice de busca.
mod ledger;
mod reader;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime};

use hangar_runtime_queue::{Operation, State, Status};
use hangar_telemetry::events::{MessageSource, Surface};
use hangar_transcript::Provider;
use hangar_transcript::terminal_input::{TerminalInput, input_text, terminal_input};

use ledger::{Ledger, fingerprint};

static ACTIVE: LazyLock<Mutex<HashMap<String, Weak<Life>>>> = LazyLock::new(Default::default);

static OPENING: LazyLock<Mutex<HashMap<String, (u64, Instant, Opening)>>> = LazyLock::new(Default::default);

enum Opening {
    Prompt(u64),
    Antigravity { key: u64, started: SystemTime },
}

pub(crate) struct Watch {
    life: Arc<Life>,
    last: Instant,
}

struct Life {
    name: String,
    key: String,
    generation: u64,
    conversation: Mutex<String>,
    provider: Provider,
    path: Mutex<PathBuf>,
    dirty: AtomicBool,
    guest_input: AtomicBool,
    reader: Mutex<reader::Reader>,
    book: Mutex<(Option<u64>, Ledger)>,
}

impl Watch {
    pub(crate) fn attach(state: &State, conversation: &str, provider: Provider, path: &Path) -> Self {
        let guest_input = active(&state.name).is_some_and(|previous| previous.key == state.owner_key
            && previous.generation == state.generation && previous.guest_input.load(Ordering::Acquire));
        let epoch = if guest_input { None } else { owner_epoch(&state.name) };
        let mut ledger = Ledger::default();
        let mut reader = reader::Reader::default();
        // O agy pode mostrar os Termos numa conversa provisória antes de criar o arquivo de verdade.
        let initial = if provider == Provider::Antigravity && !path.exists() {
            None
        } else {
            OPENING.lock().unwrap_or_else(|e| e.into_inner()).remove(&state.name)
        };
        let mut fresh = false;
        if let Some(epoch) = epoch {
            if let Some((opened, _, Opening::Antigravity { key, started })) = initial
                && opened == epoch && provider == Provider::Antigravity && key == fingerprint(&state.owner_key)
                && state.rows.is_empty()
            {
                fresh = reader.fresh_antigravity(conversation, path, epoch, started);
            }
            if !fresh && provider != Provider::Codex && let Err(e) = reader.read(provider, conversation, path, epoch) {
                tracing::warn!(kind = ?e.kind(), "posição inicial das mensagens indisponível");
            }
            if let Some((opened, time, Opening::Prompt(text))) = initial
                && opened == epoch && time.elapsed().as_secs() < 120
                && (provider == Provider::Codex || !reader.has_initial(path, text))
            {
                ledger.reserve(0, 0, text);
            }
        }
        for row in &state.rows {
            if row["delivered"] == true && row["confirmed"] != true && row["papel"] != "assistant"
                && let Some(id) = row["id"].as_str()
            {
                let key = fingerprint(id);
                if epoch.is_some() && let Some(text) = row["text"].as_str() {
                    ledger.reserve(key, 0, fingerprint(text));
                    if row["desistiu"] == true { ledger.abandon(key); }
                } else if row["desistiu"] != true {
                    ledger.untracked(key);
                }
            }
        }
        let life = Arc::new(Life {
            name: state.name.clone(), key: state.owner_key.clone(), generation: state.generation,
            conversation: Mutex::new(conversation.into()), provider, path: Mutex::new(path.into()),
            dirty: AtomicBool::new(fresh), guest_input: AtomicBool::new(guest_input), reader: Mutex::new(reader), book: Mutex::new((epoch, ledger)),
        });
        ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).insert(state.name.clone(), Arc::downgrade(&life));
        Self { life, last: Instant::now() }
    }

    // Mudar de pasta mantém a conversa e as reservas, inclusive as que não têm linha na fila.
    pub(crate) fn follow_transcript(&mut self, path: &Path) {
        *self.life.path.lock().unwrap_or_else(|e| e.into_inner()) = path.into();
        self.life.dirty.store(true, Ordering::Relaxed);
    }

    pub(crate) fn tick(&mut self) {
        if !self.life.dirty.swap(false, Ordering::Relaxed) && self.last.elapsed() < Duration::from_secs(5) { return; }
        self.last = Instant::now();
        let life = self.life.clone();
        tokio::task::spawn_blocking(move || {
            let Ok(mut reader) = life.reader.try_lock() else { life.dirty.store(true, Ordering::Relaxed); return };
            let epoch = life.sync();
            let Some(epoch) = epoch else { *reader = reader::Reader::default(); return };
            let conversation = life.conversation.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let path = life.path.lock().unwrap_or_else(|e| e.into_inner()).clone();
            match reader.read(life.provider, &conversation, &path, epoch) {
                Ok(inputs) => {
                    if *life.path.lock().unwrap_or_else(|e| e.into_inner()) != path { return; }
                    for (offset, input) in inputs {
                        life.consume(epoch, offset, input);
                    }
                }
                Err(e) => tracing::warn!(kind = ?e.kind(), "não foi possível ler as novas entradas do terminal"),
            }
        });
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if active.get(&self.life.name).is_some_and(|w| w.ptr_eq(&Arc::downgrade(&self.life))) {
            active.remove(&self.life.name);
        }
    }
}

impl Life {
    fn sync(&self) -> Option<u64> {
        let epoch = if self.guest_input.load(Ordering::Acquire) { None } else { owner_epoch(&self.name) };
        let mut book = self.book.lock().unwrap_or_else(|e| e.into_inner());
        if book.0 != epoch { book.0 = epoch; book.1.forget(); }
        epoch
    }

    fn consume(&self, epoch: u64, offset: u64, input: TerminalInput) {
        if self.sync() != Some(epoch) || !active(&self.name).is_some_and(|life| std::ptr::eq(self, Arc::as_ref(&life))) { return; }
        let keys = |text: &str| hangar_transcript::history::chaves_de_commit(text)
            .iter().map(|text| fingerprint(text)).collect::<Vec<_>>();
        let blocks = input.commit_blocks.as_ref().map(|parts| parts.iter()
            .filter(|part| !part.trim_start().starts_with('/')).map(|part| keys(part)).collect::<Vec<_>>());
        let marks = blocks.is_none().then(|| keys(&input.text));
        let mut book = self.book.lock().unwrap_or_else(|e| e.into_inner());
        if book.0 != Some(epoch) { return; }
        let count = match blocks {
            Some(parts) => book.1.merged(&input.id, offset, fingerprint(&input.text), &parts),
            None => usize::from(book.1.direct(&input.id, offset, marks.as_deref().unwrap_or_default())),
        };
        drop(book);
        let Some(provider) = hangar_telemetry::events::Provider::parse(self.provider.as_str()) else { return };
        for _ in 0..count {
            super::count_message_accepted(super::installed(), Some(epoch), MessageSource::Person, provider,
                Surface::Terminal, input.steer, None);
        }
    }
}

// A caixa da TUI pode reter o texto até depois da revogação do convite.
pub(crate) fn guest_input(name: &str) {
    OPENING.lock().unwrap_or_else(|e| e.into_inner()).remove(name);
    if let Some(life) = active(name) {
        life.guest_input.store(true, Ordering::Release);
        *life.book.lock().unwrap_or_else(|e| e.into_inner()) = (None, Ledger::default());
    }
}

pub(crate) fn changed(paths: &[PathBuf]) {
    let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    for entry in active.values().filter_map(Weak::upgrade) {
        if paths.contains(&entry.path.lock().unwrap_or_else(|e| e.into_inner())) {
            entry.dirty.store(true, Ordering::Relaxed);
        }
    }
}

pub(crate) fn dispatch(state: &State, id: &str, receipt: Option<u64>) {
    let Some(life) = active(&state.name) else { return };
    if state.owner_key != life.key || state.generation != life.generation || life.guest_input.load(Ordering::Acquire) { return; }
    let conversation = life.conversation.lock().unwrap_or_else(|e| e.into_inner());
    let epoch = super::message_epoch(super::installed());
    let mut book = life.book.lock().unwrap_or_else(|e| e.into_inner());
    if epoch != book.0 {
        book.0 = None;
        book.1.forget();
    }
    let enabled = book.0.is_some();
    if receipt.is_none() && state.rows.iter().any(|row| row["id"] == id && row["desistiu"] == true) {
        book.1.abandon(fingerprint(id));
        return;
    }
    let op = state.operations.get(id);
    let key = fingerprint(op.and_then(|o| o.entry_id.as_deref()).unwrap_or(id));
    if let Some(offset) = receipt {
        if !enabled { book.1.cancel(key); }
        else if life.provider != Provider::Codex { book.1.receipt(key, offset); }
    } else if let Some(op) = op {
        if enabled || matches!(op.status, Status::Deferred | Status::Rejected) {
            observe(&mut book.1, op, &conversation, life.provider);
        } else if op.status == Status::Dispatching && sends_input(op, life.provider, &conversation) {
            book.1.untracked(key);
        }
    }
}

pub(crate) struct AnswerReservation {
    life: Arc<Life>,
    key: u64,
    may_have_written: bool,
}

impl AnswerReservation {
    pub(crate) fn finish(mut self, may_have_written: bool) {
        self.may_have_written = may_have_written;
    }
}

impl Drop for AnswerReservation {
    fn drop(&mut self) {
        self.life.book.lock().unwrap_or_else(|e| e.into_inner()).1.finish_answer(self.key, self.may_have_written);
    }
}

pub(crate) fn answer(name: &str, conversation: &str, id: &str, text: &str) -> Option<AnswerReservation> {
    let life = active(name)?;
    if *life.conversation.lock().unwrap_or_else(|e| e.into_inner()) != conversation { return None; }
    let key = fingerprint(id);
    let enabled = life.sync().is_some();
    {
        let mut book = life.book.lock().unwrap_or_else(|e| e.into_inner());
        if enabled { book.1.reserve(key, 0, fingerprint(text)); } else { book.1.untracked(key); }
    }
    // Cancelar a tarefa enquanto o terminal escreve não descarta a possibilidade de eco.
    Some(AnswerReservation { life, key, may_have_written: true })
}

pub(crate) fn codex_thread(name: &str, thread: &str) {
    if let Some(life) = active(name) && life.provider == Provider::Codex {
        let mut conversation = life.conversation.lock().unwrap_or_else(|e| e.into_inner());
        if *conversation != thread {
            *conversation = thread.into();
            life.book.lock().unwrap_or_else(|e| e.into_inner()).1 = Ledger::default();
        }
    }
}

pub(crate) fn codex_history(name: &str, thread: &str, turns: &serde_json::Value) {
    let Some(life) = active(name) else { return };
    if life.provider != Provider::Codex || *life.conversation.lock().unwrap_or_else(|e| e.into_inner()) != thread
        || life.sync().is_none() { return; }
    let mut book = life.book.lock().unwrap_or_else(|e| e.into_inner());
    for item in turns.as_array().into_iter().flatten().filter_map(|t| t["items"].as_array()).flatten() {
        if item["type"] == "userMessage" && let Some(id) = item["id"].as_str().filter(|id| !id.is_empty()) {
            book.1.historical(id, input_text(&item["content"]).as_deref().map(fingerprint));
        }
    }
}

pub(crate) fn codex(name: &str, thread: &str, line: &serde_json::Value) {
    if let Some(life) = active(name) && life.provider == Provider::Codex && *life.conversation.lock().unwrap_or_else(|e| e.into_inner()) == thread
    {
        if let Some(epoch) = life.sync() {
            if let Some(input) = terminal_input(Provider::Codex, thread, line) { life.consume(epoch, 0, input); }
        } else {
            life.book.lock().unwrap_or_else(|e| e.into_inner()).1.completed_while_paused();
        }
    }
}

fn active(name: &str) -> Option<Arc<Life>> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).get(name)?.upgrade()
}

fn sends_input(op: &Operation, provider: Provider, conversation: &str) -> bool {
    if provider == Provider::Codex {
        op.payload["frame"]["params"]["threadId"] == conversation
            && op.payload["logical_id"].is_string() && matches!(op.payload["frame"]["method"].as_str(), Some("turn/start" | "turn/steer"))
    } else {
        op.payload["kind"] == "input" && op.entry_id.is_some()
    }
}

fn observe(ledger: &mut Ledger, op: &Operation, conversation: &str, provider: Provider) {
    let key = fingerprint(op.entry_id.as_deref().unwrap_or(&op.id));
    if matches!(op.status, Status::Deferred | Status::Rejected) {
        ledger.cancel(key);
    } else if op.status == Status::Dispatching && sends_input(op, provider, conversation) && op.dispatch_cursor["conversation"] == conversation {
        if provider == Provider::Codex {
            let frame = &op.payload["frame"];
            if let Some(text) = input_text(&frame["params"]["input"]) {
                ledger.reserve(key, 0, fingerprint(&text));
            }
        } else if let Some(text) = op.payload["payload"]["text"].as_str() {
            let offset = op.dispatch_cursor["offset"].as_u64().unwrap_or_default();
            ledger.reserve(key, offset, fingerprint(text));
        }
    }
}

pub(crate) struct Initial(Option<(String, Instant)>);

impl Initial {
    pub(crate) fn commit(mut self) {
        self.0 = None;
    }
}

impl Drop for Initial {
    fn drop(&mut self) {
        if let Some((name, started)) = &self.0 {
            let mut opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
            if opening.get(name).is_some_and(|entry| entry.1 == *started) {
                opening.remove(name);
            }
        }
    }
}

pub(crate) fn initial(name: &str, text: &str) -> Initial {
    opening(name, || Opening::Prompt(fingerprint(text)))
}

pub(crate) fn new_antigravity(name: &str, key: &str) -> Initial {
    opening(name, || Opening::Antigravity { key: fingerprint(key), started: SystemTime::now() })
}

fn opening(name: &str, marker: impl FnOnce() -> Opening) -> Initial {
    let Some(epoch) = owner_epoch(name) else { return Initial(None) };
    let now = Instant::now();
    let mut opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
    opening.retain(|_, (e, time, _)| *e == epoch && time.elapsed() < Duration::from_secs(86400));
    opening.insert(name.into(), (epoch, now, marker()));
    Initial(Some((name.into(), now)))
}

fn owner_epoch(name: &str) -> Option<u64> {
    let epoch = super::message_epoch(super::installed())?;
    let st = super::APP.get()?.upgrade()?;
    owner_in(&st, name).then_some(epoch)
}

pub(crate) fn owner_in(st: &crate::routes::AppState, name: &str) -> bool {
    if st.share_unavailable || st.login_guests.opening_owner(name).is_some()
        || st.login_guests.store.seen_by_any_guest(name, None).unwrap_or(true)
        || st.share.as_ref().is_some_and(|share| share.store.unreadable() || share.pairs.unreadable()
            || share.store.session_has_active(name) || !share.pairs.by_local(name).is_empty())
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_source_terminal_guest_or_share() {
        let home = tempfile::tempdir().unwrap();
        let mut st = super::super::test_app_state(home.path(), true);
        let dirs = crate::list::discover_other::Dirs { home: home.path().into(), claude: home.path().join(".claude"),
            codex_home: home.path().join(".codex"), pi_sessions: home.path().join("pi"), omp_config: home.path().join("omp"),
            omp_agent: home.path().join("omp/agent"), kimi_home: home.path().join("kimi") };
        st.login_guests = std::sync::Arc::new(crate::login_guests::Service::uninitialized(home.path(), &dirs.claude));
        st.share = None;
        st.share_unavailable = true;
        assert!(!owner_in(&st, "local"));
        st.share_unavailable = false;
        st.share = crate::share::from_env(Some(home.path().join("shares.json")), Some(&dirs), "missing-test-mux".into(), None);
        assert!(owner_in(&st, "local"));
        st.login_guests.hold_opening("local", "externo");
        assert!(!owner_in(&st, "local"));
        st.login_guests.release_opening("local");
        st.share.as_ref().unwrap().store.create("local", None, crate::share::store::Kind::Pair, false).unwrap();
        assert!(!owner_in(&st, "local"));
    }

    #[test]
    fn message_source_terminal_cancelled_answer_allows_other_input_and_skips_late_echo() {
        let state = State::new("k", 1, "cancelled-answer-pty", vec![]);
        let watch = Watch::attach(&state, "s", Provider::Claude, Path::new(""));
        let text = [fingerprint("resposta")];
        let reservation = answer(&state.name, "s", "answer", "resposta").unwrap();
        watch.life.book.lock().unwrap().1.reserve(fingerprint("answer"), 0, text[0]);
        drop(reservation);
        let mut book = watch.life.book.lock().unwrap();
        assert!(book.1.direct("other", 1, &[fingerprint("outra")]));
        assert!(!book.1.direct("late", 2, &text));
        assert!(book.1.direct("typed", 3, &text));
    }

    #[test]
    fn message_source_terminal_follows_transcript_without_rebuilding_the_ledger() {
        let state = State::new("k", 1, "moved-pty", vec![]);
        let mut watch = Watch::attach(&state, "s", Provider::Claude, Path::new("old"));
        let text = fingerprint("resposta");
        watch.life.book.lock().unwrap().1.reserve(7, 0, text);
        watch.follow_transcript(Path::new("new"));
        assert!(watch.life.dirty.swap(false, Ordering::Relaxed));
        changed(&[PathBuf::from("old")]);
        assert!(!watch.life.dirty.load(Ordering::Relaxed));
        changed(&[PathBuf::from("new")]);
        assert!(watch.life.dirty.load(Ordering::Relaxed));
        let mut book = watch.life.book.lock().unwrap();
        assert!(!book.1.direct("echo", 1, &[text]));
        assert!(book.1.direct("again", 2, &[text]));
    }

    #[test]
    fn message_source_terminal_guest_input_invalidates_life_across_file_move() {
        let mut state = State::new("k", 1, "guest-pty", vec![]);
        let first = Watch::attach(&state, "s", Provider::Claude, Path::new(""));
        guest_input("guest-pty");
        let moved = Watch::attach(&state, "s", Provider::Claude, Path::new("other"));
        drop(first);
        assert!(moved.life.guest_input.load(Ordering::Acquire));
        assert_eq!(moved.life.sync(), None);
        state.generation = 2;
        let next = Watch::attach(&state, "s", Provider::Claude, Path::new(""));
        assert!(!next.life.guest_input.load(Ordering::Acquire));
    }

    #[test]
    fn message_source_terminal_dispatch_window() {
        use hangar_runtime_queue::Status;
        use serde_json::json;

        let mut ledger = Ledger::default();
        let update = |status, payload: serde_json::Value, book: &mut Ledger| {
            let operation = hangar_runtime_queue::Operation {
                id:"send".into(), entry_id:Some("message".into()), status, payload, result:json!({}),
                dispatch_cursor:json!({"offset":30,"conversation":"c"}), wire_attempts:Default::default(),
                terminal_finalized:false, entry_materialized:true, seq:1,
            };
            observe(book, &operation, "c", Provider::Claude);
        };
        let payload = json!({"kind":"input","payload":{"text":"mensagem"}});
        update(Status::Dispatching, payload.clone(), &mut ledger);
        let keys = [fingerprint("mensagem")];
        assert!(ledger.direct("earlier", 20, &keys));
        assert!(!ledger.direct("echo", 30, &keys));
        update(Status::Accepted, payload.clone(), &mut ledger);
        assert!(ledger.direct("direct", 31, &keys));
        update(Status::Dispatching, payload.clone(), &mut ledger);
        update(Status::Deferred, payload, &mut ledger);
        assert!(ledger.direct("again", 32, &keys));
    }
    #[test]
    fn message_source_terminal_child_dispatch_uses_its_own_thread() {
        for method in ["turn/start", "turn/steer"] {
            let op = Operation {
                id:"send".into(), entry_id:Some("message".into()), status:Status::Dispatching,
                payload:serde_json::json!({"logical_id":"send","frame":{"method":method,"params":{"threadId":"child","input":[{"type":"text","text":"oi"}]}}}),
                result:serde_json::Value::Null, dispatch_cursor:serde_json::json!({"offset":0,"conversation":"parent"}),
                wire_attempts:Default::default(), terminal_finalized:false, entry_materialized:true, seq:1,
            };
            assert!(!sends_input(&op, Provider::Codex, "parent"));
            let mut ledger = Ledger::default();
            observe(&mut ledger, &op, "parent", Provider::Codex);
            assert!(ledger.direct("owner", 0, &[fingerprint("oi")]));
        }
    }

    #[test]
    fn message_source_terminal_by_provider() {
        use hangar_transcript::terminal_input::terminal_input;
        use serde_json::json;

        for provider in [Provider::Claude, Provider::Codex, Provider::Pi, Provider::Omp, Provider::Kimi, Provider::Antigravity] {
            let row = |n: usize| {
                let id = format!("i{n}");
                let message = json!({"origin":{"kind":"user"},"id":id,"role":"user","content":[{"type":"text","text":"oi"}]});
                match provider {
                    Provider::Claude => json!({"type":"user","sessionId":"c","uuid":id,"message":message}),
                    Provider::Codex => json!({"method":"item/completed","params":{"threadId":"c","item":{"type":"userMessage","id":id,"content":message["content"]}}}),
                    Provider::Pi | Provider::Omp => json!({"type":"message","id":id,"message":message}),
                    Provider::Kimi => json!({"type":"context.append_message","message":message}),
                    Provider::Antigravity => json!({"type":"USER_INPUT","source":"USER_EXPLICIT","step_index":n,"content":"oi"}),
                    _ => unreachable!(),
                }
            };
            for first in [true, false] {
                let mut ledger = super::ledger::Ledger::default();
                let mut count = 1;
                let payload = if provider == Provider::Codex {
                    json!({"logical_id":"send","frame":{"method":"turn/start","params":{"threadId":"c","input":[{"type":"text","text":"oi"}]}}})
                } else {
                    json!({"kind":"input","payload":{"text":"oi"}})
                };
                let op = Operation {
                    id:"send".into(), entry_id:Some("message".into()), status:Status::Dispatching, payload, result:json!({}),
                    dispatch_cursor:json!({"offset":0,"conversation":"c"}), wire_attempts:Default::default(),
                    terminal_finalized:false, entry_materialized:true, seq:1,
                };
                observe(&mut ledger, &op, "c", provider);
                for n in 0..3 {
                    let input = terminal_input(provider, "c", &row(n)).unwrap();
                    if n == 0 && first { ledger.receipt(fingerprint("message"), 0); }
                    count += usize::from(ledger.direct(&input.id, n as u64, &[fingerprint(&input.text)]));
                    if n == 0 && !first { ledger.receipt(fingerprint("message"), 0); }
                    assert!(!ledger.direct(&input.id, n as u64, &[fingerprint(&input.text)]));
                }
                assert_eq!(count, 3, "{provider:?}");
            }
        }
    }
}
