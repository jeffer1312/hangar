//! O ciclo: toda máquina repassa a escolha, a principal acorda as outras quando muda, e a que segue puxa, decide, traz e manda.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io,
    sync::Arc,
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hangar_main_machine::{
    Conflict, Entry, MainView, Pair, Plan, Reason, Release, Role, Side, Sides, follow, is_automatic, load_state, plan as decide, update_state,
};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Live, Standing, announceable, blocking, differences, learn, lock, now_ms, publish,
    routes::{APART, DEPOSIT, ENTRIES, NOT_MAIN, OLDER, PATH, UNAVAILABLE, WAKE},
    snapshot, steps, unavailable, undo,
};
use crate::{
    config_sync::{
        apply_http::{BUSY, PATIENCE, apply_entries},
        bundle::{Bundle, Expected, ITEMS, MAX_BUNDLE, Outcome},
        entries::{self, Snapshot},
        http::full_context,
    },
    groups::peers::PeerError,
    routes::AppState,
};

/// A cada volta a escolha vai de novo a todas e a que segue confere a principal: a que estava desligada fica em dia.
const EVERY: Duration = Duration::from_secs(60);
/// Algo mudou no meio da rodada: poucas tentativas logo em seguida, e depois só na volta.
pub(super) const SOON: Duration = Duration::from_secs(2);
const TRIES: u32 = 3;
/// Gravações seguidas viram uma rodada só.
const GATHER: Duration = Duration::from_millis(300);
/// O pedido leva os nomes na URL.
const MAX_KEYS: usize = 6_000;
pub(super) const MAX_REPLY: usize = 1 << 20;
/// A última vez em dia sobrevive ao reinício sem uma gravação por minuto.
const REMEMBER_MS: i64 = 10 * 60 * 1000;

const NO_IDENTIFIER: &str = "main_machine_no_identifier";
const NOT_LINKED: &str = "main_machine_not_linked";
pub(super) const OUTDATED: &str = "main_machine_outdated";
const TOKEN_REFUSED: &str = "main_machine_token_refused";
pub(super) const OFFLINE: &str = "main_machine_main_offline";
const UNREACHABLE: &str = "main_machine_main_unreachable";
/// No endereço da principal atende uma máquina com outro nome: o escolhido não é mais de ninguém.
pub(super) const UNKNOWN: &str = "main_machine_main_unknown";
pub(super) const FAILED: &str = "main_machine_failed";
pub(super) const MISSING: &str = "config_sync_entry_missing";
/// A entrada mudou depois que a pessoa a viu, ou depois de liberada.
pub(super) const CHANGED: &str = "config_sync_item_changed";

/// A máquina mais antiga apagaria delas o campo que não conhece.
pub(super) const FRAGILE: [&str; 4] =
    ["hangar_prefs/worktrees", "hangar_prefs/placement", "hangar_settings/options", "hangar_settings/auto_hide"];
/// Recusas que passam sozinhas: a mesma entrada se tenta de novo na próxima volta.
const PASSING: [&str; 4] = [MISSING, "config_sync_item_failed", CHANGED, "config_sync_link_target_missing"];

/// A resposta de `GET /api/main-machine/entries`.
#[derive(Clone, Deserialize)]
pub(super) struct Remote {
    store_id: String,
    /// As marcas dos passos dela, da mais velha à de agora.
    trail: Vec<String>,
    /// Vazia numa principal anterior, que não conta as mudanças em skills: dela nada disso vem sozinho.
    #[serde(default)]
    led_trail: Vec<String>,
    pub(super) revision: String,
    version: String,
    pub(super) snapshot: Snapshot,
    pub(super) released: BTreeMap<Entry, Release>,
    /// Ela sabe desfazer; uma anterior não diz nada.
    #[serde(default)]
    undo: bool,
    /// Os lotes que ela já desfez.
    #[serde(default)]
    undone: Vec<String>,
    /// Quantas vezes a pessoa pediu cada um deles de novo.
    #[serde(default)]
    asked: BTreeMap<String, u64>,
}

impl Remote {
    /// A resposta guardada pode ser de antes de a principal desfazer: a liberação de um lote desfeito não vale.
    fn without_undone(mut self, undone: Vec<String>) -> Self {
        self.released.retain(|_, release| !release.batch.as_ref().is_some_and(|batch| undone.contains(batch)));
        self.undone = undone;
        self
    }
}

/// O que uma rodada deixa para a seguinte. Vale para uma principal e um nome desta máquina.
#[derive(Default)]
pub(super) struct Memory {
    main: String,
    id: String,
    remote: Option<Arc<Remote>>,
    /// O que as outras já foram avisadas de que mudou aqui.
    announced: String,
    /// Recusa que só passa quando um dos lados mudar, mesmo em outra entrada ou no que só a máquina vê.
    refused: BTreeMap<Entry, String>,
    /// A revisão da principal e as mudanças daqui com que `refused` foi anotado.
    refused_at: (String, u64),
    tried: differences::Tries,
    /// O que já foi ao log: cada causa aparece uma vez.
    reported: BTreeSet<String>,
}

pub fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::join!(relaying(&st), syncing(&st));
    })
}

async fn relaying(st: &Arc<AppState>) {
    loop {
        tokio::select! {
            () = relay(st) => {}
            // Escolha nova no meio da entrega: não espera a máquina que demora a responder.
            () = st.main_machine.relay.notified() => continue,
        }
        tokio::select! {
            () = tokio::time::sleep(EVERY) => {}
            () = st.main_machine.relay.notified() => {}
        }
    }
}

async fn syncing(st: &Arc<AppState>) {
    loop {
        for _ in 0..=TRIES {
            if !sync(st).await {
                break;
            }
            tokio::time::sleep(SOON).await;
        }
        tokio::select! {
            () = tokio::time::sleep(EVERY) => {}
            () = st.main_machine.wake.notified() => tokio::time::sleep(GATHER).await,
        }
    }
}

/// Entrega a escolha em vigor a cada máquina do dono, e a que recebe também repassa. A resposta traz a que vale lá.
pub async fn relay(st: &Arc<AppState>) {
    let standing = match blocking(st, super::standing).await {
        Ok(Some(standing)) => standing,
        Ok(None) => return,
        Err(error) => return unavailable(&error),
    };
    let mut peers = st.peers.enabled_ids();
    peers.retain(|id| *id != standing.id);
    tell(st, peers, Method::PUT, PATH, Some(announceable(&standing.choice))).await;
}

/// O mesmo pedido a várias máquinas, ouvindo a escolha que cada uma tem. A que não atende fica para a próxima volta; o
/// motivo aparece no estado dela, que é quem puxa.
async fn tell(st: &Arc<AppState>, peers: Vec<String>, method: Method, path: &str, body: Option<Value>) {
    let body = body.as_ref();
    let sent = peers.into_iter().map(|id| {
        let method = method.clone();
        async move {
            let reply = st.peers.call(&id, method, path, body).await;
            (id, reply)
        }
    });
    for (id, reply) in futures_util::future::join_all(sent).await {
        match reply {
            Ok(Some(reply)) => learn(st, &reply["choice"]).await,
            Ok(None) => {}
            Err(error) => tracing::debug!(peer = id, code = error.code(), "máquina principal: aviso ainda não entregue"),
        }
    }
}

/// Uma rodada. `true`: algo mudou no meio dela, e vale tentar de novo já.
pub async fn sync(st: &Arc<AppState>) -> bool {
    let mut memory = st.main_machine.memory.lock().await;
    let standing = match blocking(st, super::standing).await {
        Ok(standing) => standing,
        Err(error) => {
            unavailable(&error);
            return false;
        }
    };
    let Some(standing) = standing.filter(|standing| standing.role != Role::Apart) else {
        *memory = Memory::default();
        lock(&st.main_machine.taps).clear();
        st.main_machine.show(Live::default());
        return false;
    };
    if memory.main != standing.choice.main || memory.id != standing.id {
        // Na subida a memória está vazia, e o toque já pode ter começado.
        if !memory.main.is_empty() {
            lock(&st.main_machine.taps).clear();
        }
        *memory = Memory { main: standing.choice.main.clone(), id: standing.id.clone(), ..Memory::default() };
    }
    if standing.role == Role::Main {
        // Antes de publicar: enquanto ela devolve o dela, quem pergunta ouve que está ocupada.
        match undo::run(st).await {
            Ok(true) => {}
            Ok(false) => return true,
            Err(error) => {
                unavailable(&error);
                return false;
            }
        }
        match blocking(st, |st| Ok(load_state(&st.accounts.env.home)?.store_id)).await {
            Ok(store) => undo::tidy(st, store).await,
            Err(error) => unavailable(&error),
        }
        lead(st, &standing, &mut memory).await;
        return false;
    }
    match pull(st, &standing, &mut memory).await {
        Ok(again) => again,
        Err(cause) => {
            stopped(st, &standing, &mut memory, cause).await;
            matches!(cause, BUSY | NOT_MAIN | APART)
        }
    }
}

/// A principal: publica o que tem e acorda as que seguem quando isso ou a escolha muda.
async fn lead(st: &Arc<AppState>, standing: &Standing, memory: &mut Memory) {
    let published = match blocking(st, publish).await {
        Ok(Some(published)) => published,
        // Um pedido para desfazer chegou agora: a próxima rodada publica.
        Ok(None) => return,
        Err(error) => return unavailable(&error),
    };
    let unread = published.snapshot.unread;
    report(memory, &unread);
    let failures = stalled(unread);
    let main = standing.choice.main.clone();
    st.main_machine.show(Live { main, steps: steps(&[], [], &failures), failures, ..Live::default() });
    let news = format!("{}@{}", published.revision, standing.choice.stamp);
    if memory.announced == news {
        return;
    }
    memory.announced = news;
    let mut peers = st.peers.enabled_ids();
    peers.retain(|id| *id != standing.id && !standing.choice.apart.contains(id));
    // Quem foi acordada pode pedir algo daqui antes de responder: a rodada não espera por ela.
    let st = st.clone();
    tokio::spawn(async move { tell(&st, peers, Method::POST, WAKE, None).await });
}

/// Uma skill ou um hook que não se lê fica no log, porque o resto está em dia sem ele; o item inteiro para de ir, e aparece.
fn stalled(unread: BTreeMap<Entry, String>) -> BTreeMap<Entry, String> {
    unread.into_iter().filter(|(entry, _)| is_automatic(entry) || !entry.contains('/')).collect()
}

/// O que para a rodada, ou só o lote.
pub(super) enum Stop {
    Round(&'static str),
    Lot(String),
}

/// Só estes códigos do outro lado chegam ao estado; qualquer outro texto vira falha comum.
pub(super) fn refused_with(error: &PeerError) -> Stop {
    let cause = refusal(error, true);
    let PeerError::Refused { detail, .. } = error else { return Stop::Round(cause) };
    if cause != FAILED {
        return Stop::Round(cause);
    }
    Stop::Lot(detail["code"].as_str().filter(|code| known_code(code)).unwrap_or(FAILED).to_owned())
}

pub(super) fn known_code(code: &str) -> bool {
    ["config_sync_", "main_machine_", "api_keys_"].iter().any(|prefix| code.starts_with(prefix))
        && code.len() <= 64
        && code.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_')
}

/// `reached`: esta máquina já se acertou com ela alguma vez.
pub(super) fn refusal(error: &PeerError, reached: bool) -> &'static str {
    let offline = if reached { OFFLINE } else { UNREACHABLE };
    match error {
        PeerError::Unknown => NOT_LINKED,
        _ if error.missing_route() => OUTDATED,
        PeerError::Refused { status: 401 | 403, .. } => TOKEN_REFUSED,
        PeerError::Refused { status: 502..=504, .. } => offline,
        PeerError::Refused { detail, .. } => {
            [NOT_MAIN, APART, BUSY].into_iter().find(|code| detail["code"].as_str() == Some(*code)).unwrap_or(FAILED)
        }
        PeerError::Transport(_) if !error.is_unreadable_answer() => offline,
        _ => FAILED,
    }
}

/// A recusa entre máquinas também traz a escolha que vale lá.
pub(super) async fn heard(st: &Arc<AppState>, error: &PeerError) {
    if let PeerError::Refused { detail, .. } = error {
        learn(st, &detail["params"]["choice"]).await;
    }
}

pub(super) fn local(error: io::Error) -> &'static str {
    unavailable(&error);
    UNAVAILABLE
}

pub(super) async fn still(st: &Arc<AppState>, standing: &Standing) -> bool {
    blocking(st, super::standing).await.is_ok_and(|now| now.as_ref() == Some(standing))
}

pub(super) fn encoded(text: &str) -> String {
    form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

pub(super) fn hash_of(sides: &Sides, entry: &str) -> Option<String> {
    match sides.get(entry) {
        Some(Side::Present(hash)) => Some(hash.clone()),
        _ => None,
    }
}

fn another_machine(error: &PeerError, main: &str) -> bool {
    matches!(error, PeerError::Refused { detail, .. } if detail["params"]["machine"].as_str().is_some_and(|machine| machine != main))
}

/// O que a principal tem agora; sem novidade lá, o da rodada anterior.
async fn fetch(st: &Arc<AppState>, standing: &Standing, memory: &mut Memory, reached: bool) -> Result<Arc<Remote>, &'static str> {
    let main = &standing.choice.main;
    let revision = memory.remote.as_ref().map_or("", |remote| remote.revision.as_str());
    let path = format!("{ENTRIES}?undo=1&machine={}&revision={}", encoded(&standing.id), encoded(revision));
    let mut reply = st.peers.call(main, Method::GET, &path, None).await;
    if let Err(error) = &reply {
        heard(st, error).await;
        if refusal(error, reached) == NOT_MAIN && still(st, standing).await {
            if another_machine(error, main) {
                return Err(UNKNOWN);
            }
            // Ela estava desligada quando foi escolhida.
            tell(st, vec![main.clone()], Method::PUT, PATH, Some(announceable(&standing.choice))).await;
            reply = st.peers.call(main, Method::GET, &path, None).await;
        }
    }
    let reply = match reply {
        Ok(reply) => reply.unwrap_or_default(),
        Err(error) => {
            heard(st, &error).await;
            return Err(refusal(&error, reached));
        }
    };
    learn(st, &reply["choice"]).await;
    if reply["same"] == true
        && let Some(remote) = &memory.remote
    {
        let undone = serde_json::from_value::<Vec<String>>(reply["undone"].clone()).unwrap_or_default();
        // A atualização dela não muda a revisão.
        let undo = reply["undo"] == true;
        if undone == remote.undone && undo == remote.undo {
            return Ok(remote.clone());
        }
        let remote = Arc::new(Remote { undo, ..Remote::clone(remote).without_undone(undone) });
        memory.remote = Some(remote.clone());
        return Ok(remote);
    }
    let mut remote = serde_json::from_value::<Remote>(reply).map_err(|_| FAILED)?;
    let undone = std::mem::take(&mut remote.undone);
    let remote = Arc::new(remote.without_undone(undone));
    memory.remote = Some(remote.clone());
    Ok(remote)
}

/// `heavy`: o prazo é pelo tamanho que um pacote pode ter.
pub(super) async fn bundle_of(st: &Arc<AppState>, main: &str, wanted: &[Entry], heavy: bool) -> Result<Bundle, Stop> {
    let (items, keys) = entries::request(wanted);
    let path = format!("/api/config-sync/bundle?items={}&keys={}", items.join(","), encoded(&Value::Object(keys).to_string()));
    let reply = if heavy {
        st.peers.send_heavy(main, Method::GET, &path, None, MAX_BUNDLE).await
    } else {
        st.peers.send_secret(true, main, Method::GET, &path, None, MAX_BUNDLE).await
    };
    let (_, raw) = reply.map_err(|error| refused_with(&error))?;
    let unpacked = tokio::task::spawn_blocking(move || Bundle::unpack(&raw)).await;
    unpacked.map_err(|_| Stop::Round(FAILED))?.map_err(|error| Stop::Lot(error.code.to_owned()))
}

/// Chave criada nas duas antes de existir principal: a daqui passa a usar o id de lá, senão ficariam duas iguais.
async fn adopt(st: &Arc<AppState>, main: &str, here: Snapshot, remote: &Remote) -> Result<Snapshot, &'static str> {
    let keys = |of: &Snapshot| -> Vec<Entry> {
        let named = |entry: &&Entry| entry.starts_with("api_keys/") && !entry.starts_with("api_keys/binding/");
        of.sides.iter().filter(|(_, side)| matches!(side, Side::Present(_))).map(|(entry, _)| entry).filter(named).cloned().collect()
    };
    let theirs = keys(&remote.snapshot);
    if keys(&here).is_empty() || theirs.iter().all(|entry| here.sides.contains_key(entry)) {
        return Ok(here);
    }
    let bundle = bundle_of(st, main, &theirs, false).await.map_err(|stop| match stop {
        Stop::Round(cause) => cause,
        Stop::Lot(_) => FAILED,
    })?;
    let adopted = blocking(st, move |st| {
        Ok(entries::adopt_keys(&full_context(st), &bundle).map(|()| snapshot::read(st)).map_err(|error| error.code))
    });
    adopted.await.map_err(local)?
}

/// A chave de API e os serviços que a usam vão juntos, e antes do resto: separados, o serviço ficaria com a chave velha.
fn lots(entries: Vec<Entry>) -> Vec<Vec<Entry>> {
    let bound = |entry: &Entry| entry.starts_with("api_keys/") || entry.starts_with("hangar_prefs/service:");
    let (bound, others): (Vec<_>, Vec<_>) = entries.into_iter().partition(bound);
    let mut lots = vec![bound];
    let mut size = MAX_KEYS;
    for entry in others {
        // As aspas e a vírgula de cada nome também vão codificadas.
        let cost = encoded(&entry).len() + 9;
        size += cost;
        match lots.last_mut() {
            Some(lot) if size <= MAX_KEYS => lot.push(entry),
            _ => {
                lots.push(vec![entry]);
                size = cost;
            }
        }
    }
    lots.retain(|lot| !lot.is_empty());
    lots
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Take,
    Send,
}

/// O que cada entrada deu e a pasta do backup, só quando a gravação foi aqui.
type Done = (BTreeMap<Entry, Outcome>, String);

async fn bring(st: &Arc<AppState>, main: &str, lot: &[Entry], here: &Sides) -> Result<Done, Stop> {
    let mut bundle = bundle_of(st, main, lot, false).await?;
    // Só o toque apaga, e ele não passa por aqui.
    bundle.removed.clear();
    let expected: Expected = lot.iter().map(|entry| (entry.clone(), hash_of(here, entry))).collect();
    apply_entries(st.clone(), bundle, expected, PATIENCE).await.map_err(|error| match error.code {
        BUSY => Stop::Round(BUSY),
        code => Stop::Lot(code.to_owned()),
    })
}

async fn deliver(st: &Arc<AppState>, standing: &Standing, lot: &[Entry], there: &Sides) -> Result<Done, Stop> {
    let expected: Expected = lot.iter().map(|entry| (entry.clone(), hash_of(there, entry))).collect();
    let picked: BTreeSet<Entry> = lot.iter().cloned().collect();
    let machine = standing.id.clone();
    let packed = blocking(st, move |st| {
        Ok(entries::pack(&full_context(st), &picked).and_then(|bundle| bundle.pack()).map(|raw| {
            let bundle = STANDARD.encode(raw);
            json!({"machine": machine, "version": st.main_machine.version, "expected": expected, "bundle": bundle}).to_string().into_bytes()
        }))
    });
    let packed = packed.await.map_err(|error| Stop::Round(local(error)))?.map_err(|error| Stop::Lot(error.code.to_owned()))?;
    let body = Some((packed, "application/json"));
    let (_, raw) = match st.peers.send_secret(true, &standing.choice.main, Method::POST, DEPOSIT, body, MAX_REPLY).await {
        Ok(reply) => reply,
        Err(error) => {
            heard(st, &error).await;
            return Err(refused_with(&error));
        }
    };
    let mut reply: Value = serde_json::from_slice(&raw).map_err(|_| Stop::Round(FAILED))?;
    learn(st, &reply["choice"]).await;
    let outcomes = reply.get_mut("outcomes").map(Value::take).unwrap_or_default();
    let outcomes = serde_json::from_value(outcomes).map_err(|_| Stop::Round(FAILED))?;
    Ok((outcomes, String::new()))
}

/// A que segue: compara com a principal, traz o que mudou lá e manda o que mudou aqui.
async fn pull(st: &Arc<AppState>, standing: &Standing, memory: &mut Memory) -> Result<bool, &'static str> {
    let main = &standing.choice.main;
    if standing.id.is_empty() {
        return Err(NO_IDENTIFIER);
    }
    if !st.peers.addressable().await.contains(main) {
        return Err(NOT_LINKED);
    }
    let known = blocking(st, |st| load_state(&st.accounts.env.home)).await.map_err(local)?.main;
    // O que um reinício deixou no meio, e o que a principal desfez: antes de comparar, para a diferença voltar como era.
    if !undo::run(st).await.map_err(local)? {
        return Ok(true);
    }
    let remote = fetch(st, standing, memory, known == *main).await?;
    if !still(st, standing).await {
        return Ok(true);
    }
    undo::learn(st, &remote.store_id, &remote.undone, &remote.asked).await.map_err(local)?;
    if !undo::run(st).await.map_err(local)? {
        return Ok(true);
    }
    undo::tidy(st, remote.store_id.clone()).await;
    let state = blocking(st, |st| load_state(&st.accounts.env.home)).await.map_err(local)?;
    let (mut here, changes) = blocking(st, |st| Ok(snapshot::read_counted(st))).await.map_err(local)?;
    let at = (remote.revision.clone(), changes);
    if memory.refused_at != at {
        memory.refused.clear();
        memory.refused_at = at;
    }
    if state.main_store != remote.store_id || !state.first_done.contains("api_keys") {
        here = adopt(st, main, here, &remote).await?;
    }
    let mut names = remote.snapshot.names.clone();
    names.extend(here.names.clone());
    let mut about = remote.snapshot.about.clone();
    about.extend(here.about.clone());
    let plain = here.plain.clone();
    let (compared, plan, unread) = {
        let (main, remote) = (main.clone(), remote.clone());
        let decided = blocking(st, move |st| {
            let compared = entries::compare(&here, &remote.snapshot, &remote.released);
            let view = MainView { sides: &compared.main, released: &compared.released };
            let plan = update_state(&st.accounts.env.home, |state| -> io::Result<Plan> {
                follow(state, &main, &remote.store_id, &remote.trail, &remote.led_trail, &view);
                // Antes de decidir: a máquina que já tem a versão liberada também precisa voltar ao que era.
                for (entry, release) in &compared.released {
                    if let Some(batch) = &release.batch
                        && release.number > state.applied.get(entry).copied().unwrap_or(0)
                    {
                        undo::noted(st, state, &state.main_store, batch, std::slice::from_ref(entry))?;
                    }
                }
                let mut plan = decide(&compared.here, &view, state);
                plan.record(state);
                let held = |entry: &str| remote.led_trail.is_empty() || remote.snapshot.local.contains(entry) || here.local.contains(entry);
                plan.hold_back(&compared.here, &compared.main, held);
                entries::hide_carried(&mut plan, &here, &remote.snapshot, &compared, &state.ignored);
                Ok(plan)
            })??;
            let mut unread = remote.snapshot.unread.clone();
            unread.extend(here.unread);
            Ok((compared, plan, unread))
        });
        decided.await.map_err(local)?
    };
    let mut failures = stalled(unread.clone());
    let older = snapshot::older(&st.main_machine.version, &remote.version);
    let mut allowed = |entries: &mut dyn Iterator<Item = &Entry>, sending: bool| -> Vec<Entry> {
        let mut allowed = Vec::new();
        for entry in entries {
            if sending && older && FRAGILE.contains(&entry.as_str()) {
                failures.insert(entry.clone(), OLDER.to_owned());
            } else if let Some(code) = memory.refused.get(entry) {
                failures.insert(entry.clone(), code.clone());
            } else {
                allowed.push(entry.clone());
            }
        }
        allowed
    };
    let take = allowed(&mut plan.take.iter().chain(&plan.conflicts), false);
    let send = allowed(&mut plan.send.iter(), true);
    let mut queue: VecDeque<(Way, Vec<Entry>)> =
        lots(take).into_iter().map(|lot| (Way::Take, lot)).chain(lots(send).into_iter().map(|lot| (Way::Send, lot))).collect();

    let mut live = Live {
        main: main.clone(),
        compared: true,
        differences: plan.differences,
        pending: plan.releases.clone(),
        names,
        about,
        plain,
        main_plain: remote.snapshot.plain.clone(),
        undoes: remote.undo,
        synced_at: shown(st, main).synced_at,
        ..Live::default()
    };
    let mut stale: Vec<Entry> = Vec::new();
    while let Some((way, lot)) = queue.pop_front() {
        // A escolha pode ter mudado durante o lote anterior: nada mais vai a quem deixou de ser a principal.
        if !still(st, standing).await {
            return Ok(true);
        }
        live.steps = steps(&lot, queue.iter().flat_map(|(_, lot)| lot).chain(&stale), &failures);
        live.failures = failures.clone();
        st.main_machine.show(live.clone());
        let done = match way {
            Way::Take => bring(st, main, &lot, &compared.here).await,
            Way::Send => deliver(st, standing, &lot, &compared.main).await,
        };
        let (mut outcomes, backup) = match done {
            Ok(done) => done,
            Err(Stop::Round(cause)) => return Err(cause),
            Err(Stop::Lot(code)) => {
                failures.extend(lot.into_iter().map(|entry| (entry, code.clone())));
                continue;
            }
        };
        let mut settled: Vec<(Entry, Pair, Option<Reason>)> = Vec::new();
        for entry in lot {
            match outcomes.remove(&entry) {
                Some(Outcome::Applied { stored, received, replaced }) => {
                    let hashes = if way == Way::Take { (stored, received) } else { (received, stored) };
                    let conflict = way == Way::Take && replaced && plan.conflicts.contains(&entry);
                    let reason = if plan.first.contains(&entry) { Reason::First } else { Reason::Both };
                    settled.push((entry, hashes, conflict.then_some(reason)));
                }
                Some(Outcome::Stale) => stale.push(entry),
                Some(Outcome::Refused { code, .. }) => {
                    if !PASSING.contains(&code.as_str()) {
                        memory.refused.insert(entry.clone(), code.clone());
                    }
                    failures.insert(entry, code);
                }
                None => {
                    failures.insert(entry, FAILED.to_owned());
                }
            }
        }
        let recorded = blocking(st, move |st| {
            update_state(&st.accounts.env.home, |state| {
                for (entry, hashes, conflict) in settled {
                    if let Some(reason) = conflict {
                        state.conflicts.insert(entry.clone(), Conflict { at: now_ms(), backup: backup.clone(), reason, returned: false, source: None });
                    }
                    state.settle(&entry, hashes);
                }
            })
        });
        recorded.await.map_err(local)?;
    }

    let again = !stale.is_empty() || failures.values().any(|code| code == MISSING);
    if failures.is_empty() && !again {
        let now = now_ms();
        live.synced_at = now;
        let remembered = blocking(st, move |st| {
            if load_state(&st.accounts.env.home)?.synced_at > now - REMEMBER_MS {
                return Ok(());
            }
            update_state(&st.accounts.env.home, |state| state.synced_at = now)
        });
        remembered.await.map_err(local)?;
    }
    let mut noted = unread;
    noted.extend(failures.clone());
    report(memory, &noted);
    live.steps = steps(&[], &stale, &failures);
    live.failures = failures;
    st.main_machine.show(live);
    // Por último: instalar um plugin leva minutos, e o que vai sozinho não espera por ele.
    let mut coming = false;
    let released = differences::apply_released(st, standing, &plan.releases, &compared, &remote, &mut memory.tried, &mut coming).await?;
    let returned = differences::erase_returned(st, standing, &plan.returned, &compared, &remote, &mut memory.tried).await?;
    let led = differences::apply_led(st, standing, &plan.led, &compared, &remote, &mut memory.tried, &mut coming).await?;
    Ok(released || returned || led || again)
}

/// O que as telas veem agora desta principal.
pub(super) fn shown(st: &AppState, main: &str) -> Live {
    let live = lock(&st.main_machine.live).clone();
    if live.main == main { live } else { Live { main: main.to_owned(), ..Live::default() } }
}

/// Uma linha no log por entrada e causa; a que se resolveu volta a aparecer se falhar de novo.
fn report(memory: &mut Memory, failures: &BTreeMap<Entry, String>) {
    let mut now = BTreeSet::new();
    for (entry, cause) in failures {
        let line = format!("{entry} {cause}");
        if !memory.reported.contains(&line) {
            tracing::warn!(code = "main_machine_sync_failed", entry, cause, "máquina principal: uma entrada não foi sincronizada");
        }
        now.insert(line);
    }
    memory.reported = now;
}

/// A rodada não terminou: o que já se sabia continua na tela, com o motivo e o que ficou esperando.
async fn stopped(st: &Arc<AppState>, standing: &Standing, memory: &mut Memory, cause: &'static str) {
    let peer = standing.choice.main.as_str();
    if matches!(cause, OFFLINE | BUSY | NOT_MAIN | APART | UNAVAILABLE) {
        tracing::debug!(peer, cause, "máquina principal: a rodada fica para a próxima volta");
    } else if memory.reported.insert(cause.to_owned()) {
        tracing::warn!(code = "main_machine_sync_failed", peer, cause, "máquina principal: esta máquina não conseguiu se acertar com ela");
    }
    let main = peer.to_owned();
    let waiting = blocking(st, move |st| waiting(st, &main)).await.unwrap_or_default();
    let mut live = shown(st, peer);
    live.error = Some(cause);
    live.steps = steps(&[], &waiting, &live.failures);
    st.main_machine.show(live);
}

/// O que daqui a principal ainda não tem, pelo que ficou acertado da última vez.
fn waiting(st: &Arc<AppState>, main: &str) -> io::Result<Vec<Entry>> {
    let state = load_state(&st.accounts.env.home)?;
    let automatic = ITEMS.into_iter().filter(|item| is_automatic(item)).map(str::to_owned);
    if state.main != main {
        return Ok(automatic.collect());
    }
    let mut waiting: Vec<Entry> = automatic.filter(|item| !state.first_done.contains(item)).collect();
    let here = snapshot::read(st);
    for (entry, side) in here.sides.iter().filter(|(entry, _)| is_automatic(entry)) {
        let Side::Present(hash) = side else { continue };
        let agreed = state.base.get(entry).is_some_and(|base| base.here == *hash || here.plain.get(entry) == Some(&base.here));
        if !agreed && !state.held.contains(entry) && !state.ignored.contains_key(entry) {
            waiting.push(entry.clone());
        }
    }
    Ok(waiting)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_travels_with_its_services_and_the_rest_fits_the_url() {
        let rules: Vec<Entry> = (0..200).map(|n| format!("claude_instructions/rules/regra número {n}.md")).collect();
        let mut all = vec!["hangar_prefs/service:llm".to_owned()];
        all.extend(rules.iter().cloned());
        all.push("api_keys/k1".to_owned());
        let lots = lots(all);
        assert_eq!(lots[0], ["hangar_prefs/service:llm", "api_keys/k1"]);
        assert_eq!(lots[1..].concat(), rules, "nenhuma fica de fora");
        for lot in &lots {
            let (_, keys) = entries::request(lot);
            assert!(encoded(&Value::Object(keys).to_string()).len() < MAX_KEYS + 200);
        }
        assert!(lots.len() > 2);
    }

    #[test]
    fn a_kept_answer_does_not_apply_what_was_undone_since() {
        let release = |batch: Value| json!({"hash": "h", "number": 1, "batch": batch});
        let kept = json!({
            "store_id": "a", "trail": [], "revision": "r", "version": "", "snapshot": {},
            "released": {"claude_skills/x": release(json!("l1")), "claude_skills/y": release(json!("l2")), "claude_skills/z": release(Value::Null)},
        });
        let kept: Remote = serde_json::from_value(kept).unwrap();
        assert!(kept.undone.is_empty(), "uma principal anterior não diz o que desfez");
        let now = kept.without_undone(vec!["l1".to_owned()]);
        assert_eq!(now.released.keys().collect::<Vec<_>>(), ["claude_skills/y", "claude_skills/z"]);
        assert_eq!(now.undone, ["l1"]);
    }

    #[test]
    fn each_failure_of_the_main_machine_has_its_own_cause() {
        let refused = |status, detail| PeerError::Refused { status, detail };
        let down = PeerError::Transport("sem rede".into());
        assert_eq!((refusal(&down, true), refusal(&down, false)), (OFFLINE, UNREACHABLE));
        assert_eq!(refusal(&refused(404, json!("Not Found")), true), OUTDATED);
        assert_eq!(refusal(&refused(401, json!("unauthorized")), true), TOKEN_REFUSED);
        assert_eq!(refusal(&refused(409, json!({"code": APART})), true), APART);
        assert_eq!(refusal(&refused(500, json!({"code": "outro"})), true), FAILED);
        let code = |detail| match refused_with(&refused(500, detail)) {
            Stop::Lot(code) => code,
            Stop::Round(cause) => cause.to_owned(),
        };
        assert_eq!(code(json!({"code": "config_sync_bundle_too_big"})), "config_sync_bundle_too_big");
        assert_eq!(code(json!({"code": "config_sync_/home/alguém"})), FAILED, "só nome de código chega ao estado");
    }
}
