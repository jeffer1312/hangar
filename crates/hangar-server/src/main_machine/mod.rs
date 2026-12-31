//! A máquina principal: a escolha, o papel desta máquina e o estado que as telas mostram. Quem decide o que vai de um
//! lado para o outro é o crate `hangar-main-machine`; ler e gravar a configuração é do `config_sync`.
mod comeback;
pub mod cycle;
mod differences;
mod git_login;
pub mod routes;
mod snapshot;
mod undo;

use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, Mutex, MutexGuard},
};

use hangar_core::ids::{random_hex, sha256_hex};
use hangar_main_machine::{Choice, Difference, Entry, Release, ReleaseAction, Role, State, clear_batches, is_automatic, load_choice, load_state, receive_choice, rename, update_state};
use serde_json::{Map, Value, json};
use tokio::sync::{Notify, watch};

use crate::{
    config_sync::{bundle::Bundle, entries::Snapshot},
    routes::AppState,
};

const STEPS: [&str; 3] = ["settings", "keys", "rules"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    Waiting,
    Sending,
    Done,
    Failed,
}

type Steps = BTreeMap<&'static str, Step>;

/// O serviço com chave conta como chave; o item inteiro, como tudo o que há nele.
fn steps_of(entry: &str) -> &'static [&'static str] {
    match entry.split_once('/') {
        Some(("engines" | "api_keys", _)) => &["keys"],
        Some(("hangar_prefs", key)) if key.starts_with("service:") => &["keys"],
        Some(("claude_instructions", _)) => &["rules"],
        Some(_) => &["settings"],
        None => match entry {
            "engines" | "api_keys" => &["keys"],
            "claude_instructions" => &["rules"],
            "hangar_prefs" => &["settings", "keys"],
            _ => &["settings"],
        },
    }
}

fn steps<'a>(sending: &[Entry], waiting: impl IntoIterator<Item = &'a Entry>, failures: &BTreeMap<Entry, String>) -> Steps {
    let mut steps: Steps = STEPS.map(|step| (step, Step::Done)).into();
    let mut mark = |entry: &str, to: Step| {
        for step in steps_of(entry) {
            steps.insert(*step, to);
        }
    };
    for entry in waiting {
        mark(entry, Step::Waiting);
    }
    for entry in failures.keys() {
        mark(entry, Step::Failed);
    }
    for entry in sending {
        mark(entry, Step::Sending);
    }
    steps
}

/// O que a última rodada viu, só em memória. Nunca leva valor: só o nome da entrada e o código.
#[derive(Clone, Default)]
struct Live {
    /// De qual principal isto fala; de outra, não vale.
    main: String,
    /// Uma comparação com ela já terminou desde a subida: antes disso, lista vazia não quer dizer que está tudo igual.
    compared: bool,
    steps: Steps,
    error: Option<&'static str>,
    failures: BTreeMap<Entry, String>,
    differences: Vec<Difference>,
    /// As liberações desta rodada que ainda não chegaram à vez delas: já saíram das diferenças e ainda não estão aqui.
    pending: Vec<(Entry, ReleaseAction, u64)>,
    /// Os nomes das chaves de API dos dois lados.
    names: BTreeMap<Entry, String>,
    /// O que cada entrada faz; o que esta máquina diz vale mais que o da principal.
    about: BTreeMap<Entry, String>,
    /// O hash daqui sem a permissão de execução, onde ele é outro.
    plain: BTreeMap<Entry, String>,
    /// O mesmo, do que a principal tem.
    main_plain: BTreeMap<Entry, String>,
    /// A principal sabe desfazer: só a uma assim vai uma ordem com lote.
    undoes: bool,
    synced_at: i64,
}

pub struct MainMachine {
    version: String,
    /// Escolha, papel e identificador mudam e são lidos juntos: uma máquina separada que troca de nome não pode ser vista,
    /// nem por um instante, como uma que segue.
    choosing: Mutex<()>,
    cache: Mutex<snapshot::Cache>,
    live: Mutex<Live>,
    taps: Mutex<differences::Taps>,
    /// Na principal, uma ordem por vez: a gravação e a liberação são um passo só.
    ordering: tokio::sync::Mutex<()>,
    /// Na principal, uma entrada de lote já gravada e ainda sem a liberação: ninguém pode vê-la assim.
    settling: tokio::sync::Mutex<()>,
    /// Quem a tem na mão está numa rodada; só há uma por vez.
    memory: tokio::sync::Mutex<cycle::Memory>,
    wake: Notify,
    relay: Notify,
    changed: watch::Sender<u64>,
}

impl Default for MainMachine {
    fn default() -> Self {
        Self {
            version: snapshot::running_version(),
            choosing: Mutex::default(),
            cache: Mutex::default(),
            live: Mutex::default(),
            taps: Mutex::default(),
            ordering: tokio::sync::Mutex::default(),
            settling: tokio::sync::Mutex::default(),
            memory: tokio::sync::Mutex::default(),
            wake: Notify::new(),
            relay: Notify::new(),
            changed: watch::Sender::new(0),
        }
    }
}

impl MainMachine {
    /// A versão como as outras a veem; fora de um pacote instalado, ela não se compara.
    pub fn with_version(version: &str) -> Self {
        Self { version: version.to_owned(), ..Self::default() }
    }

    /// Avisa a cada passo de uma rodada e a cada escolha nova.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// Algo daqui pode ter mudado: a próxima rodada começa já.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Skill, hook, plugin e o resto que só se confere de tempos em tempos: a próxima leitura olha de novo.
    pub fn remeasure(&self) {
        lock(&self.cache).measure_again();
    }

    pub(crate) fn sent(&self, bundle: &Bundle, keys: &Map<String, Value>) {
        lock(&self.cache).sent(bundle, keys);
    }

    fn touch(&self) {
        self.changed.send_modify(|count| *count = count.wrapping_add(1));
    }

    fn show(&self, live: Live) {
        *lock(&self.live) = live;
        self.touch();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

async fn blocking<T: Send + 'static>(
    st: &Arc<AppState>,
    work: impl FnOnce(&Arc<AppState>) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let st = st.clone();
    tokio::task::spawn_blocking(move || work(&st)).await.map_err(io::Error::other)?
}

/// Quem esta máquina é diante da escolha em vigor.
#[derive(Clone, Debug, PartialEq)]
struct Standing {
    choice: Choice,
    id: String,
    role: Role,
}

/// `None` enquanto ninguém escolheu.
fn standing(st: &Arc<AppState>) -> io::Result<Option<Standing>> {
    let _choosing = lock(&st.main_machine.choosing);
    let id = st.current_server_id();
    Ok(load_choice(&st.accounts.env.home)?.map(|choice| Standing { role: choice.role(&id), choice, id }))
}

/// Grava uma escolha por `write` e acerta o papel desta máquina com ela. O identificador vai para `write`.
fn settle_choice(st: &Arc<AppState>, write: impl FnOnce(&str) -> io::Result<Choice>) -> io::Result<Choice> {
    let home = &st.accounts.env.home;
    let _choosing = lock(&st.main_machine.choosing);
    let id = st.current_server_id();
    let before = load_choice(home)?;
    let choice = write(&id)?;
    if before.as_ref() == Some(&choice) {
        return Ok(choice);
    }
    let (was, now) = (before.map(|before| before.role(&id)), choice.role(&id));
    if was != Some(now) {
        update_state(home, |state| {
            if now == Role::Main {
                state.become_main(|| random_hex(16));
            } else if was == Some(Role::Main) {
                state.withdraw();
                state.end_batches();
            }
            // Na entrada e na saída: uma rodada no meio da troca pode regravar o acerto depois de esquecido.
            if now == Role::Apart || was == Some(Role::Apart) {
                state.leave_main();
            }
        })?;
        // O que sobrar é de outra principal, e a limpeza de cada rodada o tira.
        if let Err(error) = clear_batches(home) {
            unavailable(&error);
        }
    }
    announce_choice(st);
    Ok(choice)
}

/// A escolha como uma máquina a repassa a outra.
fn announceable(choice: &Choice) -> Value {
    json!({"main": choice.main, "apart": choice.apart, "version": {"stamp": choice.stamp, "origin": choice.origin}})
}

fn announce_choice(st: &AppState) {
    st.main_machine.relay.notify_one();
    st.main_machine.wake();
    st.main_machine.touch();
}

/// A escolha que veio numa resposta de outra máquina; só a mais nova que a daqui muda alguma coisa.
async fn learn(st: &Arc<AppState>, reply: &Value) {
    let Ok(theirs) = serde_json::from_value::<Choice>(reply.clone()) else { return };
    if theirs.main.is_empty() {
        return;
    }
    let learned = blocking(st, move |st| settle_choice(st, |_| receive_choice(&st.accounts.env.home, theirs))).await;
    if let Err(error) = learned {
        unavailable(&error);
    }
}

fn unavailable(error: &io::Error) {
    if crate::warn_limit::allow(None, "main_machine_unavailable") {
        tracing::warn!(code = "main_machine_unavailable", %error, "máquina principal: escolha ou estado que não se lê ou não se grava");
    }
}

/// O identificador desta máquina mudou: a escolha acompanha quando ela é a principal ou uma separada.
pub(crate) fn identity_changed(st: &Arc<AppState>, new: String) {
    let _choosing = lock(&st.main_machine.choosing);
    let old = st.current_server_id();
    st.set_server_id(new.clone());
    if old == new || old.is_empty() || new.is_empty() {
        return;
    }
    let home = &st.accounts.env.home;
    match load_choice(home).and_then(|before| Ok((before, rename(home, &old, &new, now_ms())?))) {
        Ok((before, after)) if before != after => announce_choice(st),
        Ok(_) => {}
        Err(error) => unavailable(&error),
    }
}

/// O que a principal oferece agora.
struct Published {
    store_id: String,
    trail: Vec<String>,
    led_trail: Vec<String>,
    /// Igual enquanto nada muda aqui. Leva a marca além do número, que um backup antigo repetiria, e as mudanças que só
    /// esta máquina vê: elas podem desfazer o motivo de uma recusa.
    revision: String,
    snapshot: Snapshot,
    released: BTreeMap<Entry, Release>,
    /// O que foi mandado só para uma máquina.
    sent: BTreeMap<String, BTreeMap<Entry, Release>>,
    /// Os lotes desfeitos, para quem estava desligado também desfazer.
    undone: Vec<String>,
    /// Quantas vezes a pessoa pediu cada um deles de novo.
    asked: BTreeMap<String, u64>,
}

/// `None`: ela está devolvendo o que tinha antes de um lote, e o que se lê agora não é nem o de antes nem o de depois.
fn publish(st: &Arc<AppState>) -> io::Result<Option<Published>> {
    let home = &st.accounts.env.home;
    // Uma ordem que termina entre as duas leituras daria o arquivo de antes com a liberação de agora, e quem segue a recusaria.
    loop {
        let state = load_state(home)?;
        if !state.undoing.is_empty() {
            return Ok(None);
        }
        if let Some(published) = publish_with(st, &state)? {
            return Ok(Some(published));
        }
    }
}

/// `None`: `before` já não é o que vale.
fn publish_with(st: &Arc<AppState>, before: &State) -> io::Result<Option<Published>> {
    let (snapshot, changes) = snapshot::read_counted(st);
    let whole = sha256_hex(&serde_json::to_vec(&snapshot)?);
    let mut alone = snapshot.clone();
    alone.sides.retain(|entry, _| is_automatic(entry));
    alone.plain.retain(|entry, _| is_automatic(entry));
    alone.unread.retain(|entry, _| is_automatic(entry));
    alone.local.clear();
    alone.carries.clear();
    alone.about.clear();
    let view = sha256_hex(&serde_json::to_vec(&(&st.main_machine.version, &alone))?);
    let led: BTreeMap<_, _> = snapshot.sides.iter().filter(|(entry, _)| !is_automatic(entry)).collect();
    let led = sha256_hex(&serde_json::to_vec(&led)?);
    update_state(&st.accounts.env.home, |state| {
        if state.released != before.released || state.sent != before.sent || state.undone != before.undone || state.asked != before.asked || !state.undoing.is_empty() {
            return None;
        }
        if state.store_id.is_empty() {
            state.become_main(|| random_hex(16));
        }
        state.count(&view);
        state.count_led(&led);
        Some(Published {
            store_id: state.store_id.clone(),
            trail: state.trail.clone(),
            led_trail: state.led_trail.clone(),
            revision: format!("{}:{}:{}:{changes}:{whole}", state.store_id, state.counter, state.trail.last().map_or("", String::as_str)),
            snapshot,
            released: state.released.clone(),
            sent: state.sent.clone(),
            undone: state.undone.clone(),
            asked: state.asked.clone(),
        })
    })
}

fn view(st: &Arc<AppState>) -> io::Result<Value> {
    let home = &st.accounts.env.home;
    let standing = standing(st)?;
    let state = load_state(home)?;
    let choice = standing.as_ref().map(|standing| &standing.choice);
    let role = standing.as_ref().map(|standing| standing.role);
    let live = lock(&st.main_machine.live).clone();
    let live = if choice.is_some_and(|choice| choice.main == live.main) && role != Some(Role::Apart) { live } else { Live::default() };
    let known = live.error != Some(cycle::UNKNOWN)
        && choice.is_some_and(|choice| role == Some(Role::Main) || st.peers.base_url(&choice.main).is_some());
    let follows = role == Some(Role::Follower) && choice.is_some_and(|choice| choice.main == state.main);
    let synced_at = if follows {
        Some(live.synced_at.max(state.synced_at)).filter(|at| *at > 0)
    } else {
        None
    };
    let batches = if follows || role == Some(Role::Main) { undo::batches(st, &state)? } else { Vec::new() };
    let named = |entry: &Entry| entry.starts_with("api_keys/");
    let mut names = live.names.clone();
    let unreturned = batches.iter().flat_map(|(batch, _)| undo::failures(batch).map(|(entry, _)| entry));
    if live.failures.keys().chain(state.conflicts.keys()).chain(unreturned).any(named) {
        names.extend(key_names(st));
    }
    let row = |entry: &Entry| {
        let mut row = Map::new();
        row.insert("entry".into(), json!(entry));
        if let Some(name) = names.get(entry) {
            row.insert("name".into(), json!(name));
        }
        row
    };
    let failures: Vec<Value> = live.failures.iter().map(|(entry, code)| {
        let mut row = row(entry);
        row.insert("code".into(), json!(code));
        Value::Object(row)
    }).collect();
    let conflicts: Vec<Value> = state.conflicts.iter().map(|(entry, conflict)| {
        let mut row = row(entry);
        row.insert("at".into(), json!(conflict.at));
        row.insert("backup".into(), json!(conflict.backup));
        row.insert("reason".into(), json!(conflict.reason));
        if conflict.returned {
            row.insert("returned".into(), json!(true));
            row.insert("source".into(), json!(conflict.source));
        }
        Value::Object(row)
    }).collect();
    let differences: Vec<Value> = live.differences.iter().map(|found| {
        let mut row = row(&found.entry);
        differences::describe(&mut row, found, &live);
        if let Some(about) = live.about.get(&found.entry) {
            row.insert("about".into(), json!(about));
        }
        Value::Object(row)
    }).collect();
    let batches: Vec<Value> = batches.iter().map(|(batch, now)| {
        let failures = undo::failures(batch).map(|(entry, failed)| {
            let mut row = row(entry);
            if let Some(name) = differences::readable(entry) {
                row.entry("name").or_insert_with(|| json!(name));
            }
            row.extend(failed.as_object().cloned().unwrap_or_default());
            Value::Object(row)
        });
        json!({"id": batch.id, "at": batch.at, "state": now, "failures": failures.collect::<Vec<_>>()})
    }).collect();
    let syncs: Vec<Value> = differences::rows(st, &live.pending, &state.failed, &live.differences).into_iter().map(|mut row| {
        let entry = row["entry"].as_str().unwrap_or("");
        let name = names.get(entry).cloned().or_else(|| differences::readable(entry).map(str::to_owned));
        if let Some(name) = name {
            row["name"] = json!(name);
        }
        row
    }).collect();
    // O que a pessoa deixou como está não é diferença, mas também não é igual.
    let kept: Vec<&Entry> = state.ignored.keys().filter(|entry| follows && !live.differences.iter().any(|found| found.entry == **entry)).collect();
    let steps: Map<String, Value> = STEPS
        .into_iter()
        .map(|step| (step.to_owned(), json!(live.steps.get(step).copied().unwrap_or(Step::Waiting))))
        .collect();
    Ok(json!({
        "machine": standing.as_ref().map_or_else(|| st.current_server_id(), |standing| standing.id.clone()),
        "choice": choice,
        "main_known": known,
        "role": role,
        "steps": steps,
        "synced_at": synced_at,
        "error": live.error,
        "failures": failures,
        "conflicts": conflicts,
        "differences": differences,
        "can_undo": true,
        "sends": true,
        "kept": kept,
        "batches": batches,
        "syncs": syncs,
        "compared": role != Some(Role::Follower) || live.compared,
    }))
}

/// O nome que a pessoa deu a cada chave de API: o id dela não diz nada na tela.
fn key_names(st: &Arc<AppState>) -> BTreeMap<Entry, String> {
    let keys = crate::api_keys::transfer::entries(&st.memory_state()).unwrap_or_default();
    keys.iter().filter_map(|(id, key)| Some((format!("api_keys/{id}"), key["name"].as_str()?.to_owned()))).collect()
}
