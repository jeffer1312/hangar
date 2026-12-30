//! O que muda em mais de um lugar anda com o toque: o pedido da pessoa vira uma ordem à principal, que grava a entrada como ela escolheu e a
//! libera; cada máquina aplica a liberação uma vez. O que mudou só na principal vem sem pedido.
use std::{collections::{BTreeMap, BTreeSet}, io, sync::Arc, time::{Duration, Instant}};

use hangar_main_machine::{Conflict, Difference, Entry, Erased, Failed, Kind, Pair, Reason, Release, ReleaseAction, Role, Side, Sides, State, load_state, update_state};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    Live, Standing, blocking, comeback,
    cycle::{self, CHANGED, FAILED, FRAGILE, MISSING, OFFLINE, PASSING, Remote, SOON, Stop},
    lock, now_ms,
    routes::{COPY_ORDER, HEAVY, NOT_MAIN, OLDER, SEND_ORDER},
    snapshot, unavailable,
    undo::{self, UNDONE},
};
use crate::{
    config_sync::{
        apply_http::{BUSY, apply_entries_at, stamp},
        bundle::{Bundle, Expected, Outcome, reason},
        entries::{self, Compared, can_delete},
        http::full_context,
    },
    groups::peers::PeerError,
    routes::AppState,
};

/// O hook ou o MCP usa um script que aqui é outro.
const SCRIPT: &str = "config_sync_script_differs";
const UNSUPPORTED: &str = "config_sync_entry_unsupported";
const NO_DIFFERENCE: &str = "main_machine_no_difference";
pub(super) const JOB_UNKNOWN: &str = "main_machine_job_unknown";
/// Uma instalação de plugin em andamento leva minutos, e a ordem espera a vez dela.
pub(super) const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// Quanto o hook espera os scripts do mesmo toque; sem eles, a principal o recusa se o script de lá for outro.
const ARRIVAL: Duration = Duration::from_secs(60);
/// Quanto a principal segura a pergunta sobre uma ordem em andamento; menos que o prazo de quem pergunta.
const HOLD: Duration = Duration::from_secs(5);
/// Quantas vezes a mesma liberação encontra outra coisa, com a principal parada, antes de virar falha.
const TRIES: u32 = 3;
/// Perguntas sem resposta antes de desistir da ordem.
const SILENT: u32 = 30;
/// Quantos reenvios um toque tem, somando todas as entradas dele: uma queda de conexão não é máquina desligada, e com ela
/// desligada mesmo as entradas seguintes não esperam tudo de novo.
const RESENDS: u32 = 5;
/// A tentativa que gastou mais que isto esperou o prazo inteiro: outra igual não ajuda.
const DROPPED: Duration = Duration::from_secs(15);
/// De quanto em quanto tempo a pessoa ouve de novo que a mesma coisa voltou: um script pode trazê-la a cada sessão.
const TOLD: i64 = 24 * 60 * 60 * 1000;
/// Por quantas rodadas o apagado que voltou espera uma recusa que passa sozinha, como uma conta ocupada, antes de virar pergunta.
const RETURN_TRIES: u32 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Keep {
    /// A versão de quem pediu.
    Here,
    /// A que a principal já tem.
    Main,
    /// Nenhuma: apagar em todas.
    Delete,
}

/// O que a pessoa pediu para uma entrada.
#[derive(Clone, Copy, Debug)]
pub(super) struct Wanted {
    pub keep: Keep,
    /// Só copiar para quem não tem: outra versão que apareça no caminho fica como está.
    pub missing: bool,
    /// Só esta máquina recebe; as outras nem sabem.
    pub alone: bool,
}

/// A versão de um lado que a tela mostrava quando a pessoa decidiu; `Some(None)`: ele não tinha a entrada. `None`: não disse.
type Shown = Option<Option<String>>;

#[derive(Clone, Debug, Default)]
pub(super) struct Seen {
    pub here: Shown,
    pub main: Shown,
}

/// A confirmação de que um pedido saiu e, ao apagar, as versões que a pessoa viu.
#[derive(Clone, Debug)]
pub(super) struct Origin {
    pub batch: String,
    pub seen: BTreeSet<String>,
}

/// O que a principal fez com a ordem: o número da liberação e os hashes do que gravou e do que recebeu.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct Receipt {
    number: u64,
    #[serde(default)]
    stored: Option<String>,
    #[serde(default)]
    received: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) struct Failure {
    pub code: String,
    /// O motivo que o programa deu, já sem credencial.
    pub detail: Option<String>,
}

impl From<&str> for Failure {
    fn from(code: &str) -> Self {
        Self { code: code.to_owned(), detail: None }
    }
}

impl From<Stop> for Failure {
    fn from(stop: Stop) -> Self {
        match stop {
            Stop::Round(cause) => cause.into(),
            Stop::Lot(code) => Self { code, detail: None },
        }
    }
}

pub(super) fn local(error: io::Error) -> Failure {
    cycle::local(error).into()
}

#[derive(Clone, Debug)]
enum Phase {
    Sending,
    /// A principal liberou; falta a rodada daqui aplicar.
    Released(u64),
    Done(Receipt),
    Failed(Failure),
}

/// Um toque em andamento, ou o fim dele.
#[derive(Clone, Debug)]
pub(super) struct Tap {
    id: String,
    keep: Keep,
    phase: Phase,
}

/// Por entrada: um toque novo na mesma entrada toma o lugar do antigo.
pub(super) type Taps = BTreeMap<Entry, Tap>;

fn begin(st: &AppState, entry: &str, id: String, keep: Keep, phase: Phase) {
    lock(&st.main_machine.taps).insert(entry.to_owned(), Tap { id, keep, phase });
    st.main_machine.touch();
}

/// Um toque mais novo na entrada, ou outra principal, tira o anterior de lá.
fn current(st: &AppState, entry: &str, id: &str) -> bool {
    lock(&st.main_machine.taps).get(entry).is_some_and(|tap| tap.id == id)
}

/// Só enquanto o toque ainda é este.
fn turn(st: &AppState, entry: &str, id: &str, phase: Phase) {
    if let Phase::Failed(failure) = &phase {
        let cause = failure.code.as_str();
        tracing::warn!(code = "main_machine_sync_failed", entry, cause, "máquina principal: uma entrada pedida não foi sincronizada");
    }
    // A rodada pode aplicar a liberação antes de a resposta da ordem chegar aqui: o fim não volta a ser espera.
    let late = |tap: &Tap| matches!(phase, Phase::Released(_)) && !matches!(tap.phase, Phase::Sending);
    if let Some(tap) = lock(&st.main_machine.taps).get_mut(entry).filter(|tap| tap.id == id && !late(tap)) {
        tap.phase = phase;
    }
    st.main_machine.touch();
}

/// O andamento como as telas o mostram. `pending`: as liberações que ainda não chegaram à vez delas.
pub(super) fn rows(st: &AppState, pending: &[(Entry, ReleaseAction, u64)], failed: &BTreeMap<Entry, Failed>, differences: &[Difference]) -> Vec<Value> {
    let mut taps = lock(&st.main_machine.taps).clone();
    for (entry, action, number) in pending {
        // O toque daqui responde pelo id dele, também quando falhou; o fim de uma ordem anterior dá lugar à nova.
        let kept = taps.get(entry).is_some_and(|tap| match tap.phase {
            Phase::Sending | Phase::Released(_) => true,
            Phase::Failed(_) => !tap.id.starts_with(ELSEWHERE),
            Phase::Done(_) => false,
        });
        if !kept {
            taps.insert(entry.clone(), elsewhere(*action, *number));
        }
    }
    let rows = taps.iter().map(|(entry, tap)| {
        let mut row = progress(&tap.phase);
        row["id"] = json!(tap.id);
        row["entry"] = json!(entry);
        row["keep"] = json!(tap.keep);
        row
    });
    // O que falhou antes de reiniciar, ou ao vir sozinho, e continua diferente.
    let kept = failed.iter().filter(|(entry, _)| !taps.contains_key(*entry) && differences.iter().any(|found| found.entry == **entry));
    let kept = kept.map(|(entry, Failed { code, detail })| {
        let mut row = progress(&Phase::Failed(Failure { code: code.clone(), detail: detail.clone() }));
        row["id"] = json!("");
        row["entry"] = json!(entry);
        row["keep"] = json!(Keep::Main);
        row
    });
    rows.chain(kept).collect()
}

fn progress(phase: &Phase) -> Value {
    match phase {
        Phase::Sending | Phase::Released(_) => json!({"state": "sending"}),
        Phase::Done(_) => json!({"state": "done"}),
        Phase::Failed(Failure { code, detail: None }) => json!({"state": "failed", "code": code}),
        Phase::Failed(Failure { code, detail }) => json!({"state": "failed", "code": code, "detail": detail}),
    }
}

/// O nome que diz algo à pessoa, quando a própria entrada o traz.
pub(super) fn readable(entry: &str) -> Option<&str> {
    let (item, key) = entry.split_once('/')?;
    if key.starts_with("ref:") || key.starts_with("marketplace:") {
        return None;
    }
    let last = || key.rsplit('/').next();
    match item {
        "claude_skills" => last(),
        "claude_agents" => last().map(|name| name.strip_suffix(".md").unwrap_or(name)),
        "claude_hooks" => key.strip_prefix("hooks:").or_else(last),
        "claude_plugins" => key.strip_prefix("plugin:"),
        "claude_mcp" | "claude_env" | "claude_settings" => Some(key),
        _ => None,
    }
}

/// A entrada pode ser o script de um hook ou de um MCP: vai antes de tudo, ou eles seriam recusados por um que ainda está a caminho.
pub(super) fn brings(entry: &str) -> bool {
    match entry.split_once('/') {
        Some(("claude_skills" | "claude_agents", _)) => true,
        Some(("claude_hooks" | "claude_mcp", key)) => key.starts_with("ref:") || key.starts_with("hooks/"),
        _ => false,
    }
}

/// A entrada usa scripts que são de outras.
fn leans(entry: &str) -> bool {
    matches!(entry.split_once('/'), Some(("claude_hooks" | "claude_mcp", _))) && !brings(entry)
}

/// Espera a rodada daqui aplicar os scripts que a principal já liberou deste lote: o hook leva junto o script como está aqui.
async fn arrived(st: &Arc<AppState>, id: &str) {
    let mut changes = st.main_machine.changes();
    let coming = || {
        let taps = lock(&st.main_machine.taps);
        taps.iter().any(|(entry, tap)| tap.id == id && brings(entry) && matches!(tap.phase, Phase::Released(_)))
    };
    if !coming() {
        return;
    }
    // A principal acabou de responder: só conta a rodada que parar daqui em diante.
    lock(&st.main_machine.live).error = None;
    st.main_machine.wake();
    let stopped = || lock(&st.main_machine.live).error.is_some_and(|cause| cause != BUSY);
    let applied = async {
        while coming() && !stopped() {
            if changes.changed().await.is_err() {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(ARRIVAL, applied).await;
}

/// Depois de desfazer, os toques nestas entradas já não dizem nada, e o que faltava aplicar não vem mais. Só a ordem que
/// ainda está indo à principal espera a resposta dela.
pub(super) fn forget(st: &AppState, entries: &[Entry]) {
    lock(&st.main_machine.taps).retain(|entry, tap| matches!(tap.phase, Phase::Sending) || !entries.contains(entry));
    lock(&st.main_machine.live).pending.retain(|(entry, ..)| !entries.contains(entry));
}

/// Começa os toques e devolve o id deles na hora; o andamento sai no estado.
pub(super) fn start(st: &Arc<AppState>, standing: Standing, wanted: BTreeMap<Entry, (Wanted, Seen)>, batch: Option<String>) -> String {
    let id = hangar_core::ids::random_hex(8);
    for (entry, (Wanted { keep, .. }, _)) in &wanted {
        begin(st, entry, id.clone(), *keep, Phase::Sending);
    }
    let (st, answer) = (st.clone(), id.clone());
    tokio::spawn(async move {
        // Em ordem de nome: a chave de API chega antes do serviço que aponta para ela.
        let mut wanted: Vec<(Entry, (Wanted, Seen))> = wanted.into_iter().collect();
        wanted.sort_by_key(|(entry, _)| !brings(entry));
        // A chave do mesmo pedido pode trocar o segredo do serviço antes da vez dele: a versão vista é a de antes dela.
        let mut early = BTreeMap::new();
        for (entry, (_, seen)) in &mut wanted {
            if entry.starts_with("hangar_prefs/service:") {
                let Seen { here, main } = std::mem::take(seen);
                let same = unchanged(&st, entry, here).await;
                early.insert(entry.clone(), same.and_then(|()| main_unchanged(&st, &standing, entry, &main)));
            }
        }
        let mut resends = RESENDS;
        for (entry, (wanted, seen)) in wanted {
            // Outro toque tomou o lugar deste enquanto a entrada esperava a vez.
            if !current(&st, &entry, &id) {
                continue;
            }
            if wanted.keep == Keep::Here && leans(&entry) {
                arrived(&st, &id).await;
            }
            let same = match early.remove(&entry) {
                Some(checked) => checked,
                None => unchanged(&st, &entry, seen.here.clone()).await,
            };
            let taken = if let Err(failure) = same {
                Err(failure)
            } else if standing.role == Role::Main {
                own(&st, &entry, wanted, batch.clone()).await.map(Phase::Done)
            } else {
                ask(&st, &standing, &id, &entry, (wanted, seen), batch.clone(), &mut resends).await
            };
            turn(&st, &entry, &id, taken.unwrap_or_else(Phase::Failed));
        }
        st.main_machine.remeasure();
        st.main_machine.wake();
    });
    answer
}

/// Ninguém decidiu sobre outra versão além da que a tela mostrou.
async fn unchanged(st: &Arc<AppState>, entry: &str, shown: Shown) -> Result<(), Failure> {
    let Some(shown) = shown else { return Ok(()) };
    let name = entry.to_owned();
    let now = blocking(st, move |st| {
        let now = snapshot::fresh(st);
        Ok(match now.sides.get(&name) {
            Some(Side::Present(hash)) => Ok(Some(version(&name, hash, &now.plain))),
            Some(Side::Retained) => Ok(None),
            None if !now.unread.contains_key(name.split('/').next().unwrap_or("")) => Ok(None),
            Some(Side::Unread) | None => Err(Failure::from("config_sync_unreadable")),
        })
    });
    if now.await.map_err(local)?? == shown { Ok(()) } else { Err(CHANGED.into()) }
}

/// O mesmo, do que a última comparação viu na principal. A diferença que já acabou fica com quem faz a ordem.
fn main_unchanged(st: &AppState, standing: &Standing, entry: &str, shown: &Shown) -> Result<(), Failure> {
    let live = cycle::shown(st, &standing.choice.main);
    let found = live.differences.iter().find(|found| found.entry == entry);
    if found.is_none_or(|found| is_shown(entry, found.main.as_ref(), &live.main_plain, shown)) { Ok(()) } else { Err(CHANGED.into()) }
}

/// `hash` é da versão que a tela mostrou, ou o pedido não disse qual era.
fn is_shown(entry: &str, hash: Option<&String>, plain: &BTreeMap<Entry, String>, shown: &Shown) -> bool {
    shown.as_ref().is_none_or(|shown| hash.map(|hash| version(entry, hash, plain)) == *shown)
}

/// O toque dado na própria principal: a versão que vale é a dela.
async fn own(st: &Arc<AppState>, entry: &str, Wanted { keep, missing, .. }: Wanted, batch: Option<String>) -> Result<Receipt, Failure> {
    let name = entry.to_owned();
    let now = blocking(st, move |st| Ok(snapshot::fresh(st).sides.get(&name).cloned())).await.map_err(local)?;
    let expected = match now {
        Some(Side::Present(hash)) => Some(hash),
        None => None,
        Some(Side::Retained | Side::Unread) => return Err("config_sync_unreadable".into()),
    };
    let keep = if keep == Keep::Delete { keep } else { Keep::Main };
    let origin = batch.map(|batch| Origin { batch, seen: expected.iter().cloned().collect() });
    order(st, entry, Wanted { keep, missing, alone: false }, expected, None, origin, None).await
}

/// Nesta máquina, a principal: grava a entrada como foi pedida, se ela ainda for `expected`, e a libera para todas, ou só para `to`.
pub(super) async fn order(
    st: &Arc<AppState>,
    entry: &str,
    Wanted { keep, missing, .. }: Wanted,
    expected: Option<String>,
    bundle: Option<Bundle>,
    origin: Option<Origin>,
    to: Option<String>,
) -> Result<Receipt, Failure> {
    let _turn = st.main_machine.ordering.lock().await;
    let batch = origin.as_ref().map(|origin| origin.batch.as_str());
    if let Some(batch) = batch {
        // Também quando nada muda aqui: é pelo lote da principal que se desfaz o das outras.
        let (batch, name) = (batch.to_owned(), [entry.to_owned()]);
        let open = blocking(st, move |st| {
            let state = load_state(&st.accounts.env.home)?;
            undo::noted(st, &state, &state.store_id, &batch, &name)
        });
        if !open.await.map_err(local)? {
            return Err(UNDONE.into());
        }
    }
    // Quem segue não pode ver a entrada já gravada e ainda sem a liberação: contaria como acerto de antes do lote. A
    // instalação de plugin leva minutos, e ele só aparece no fim dela.
    let _quiet = match batch {
        Some(_) if !entry.starts_with("claude_plugins/") => Some(st.main_machine.settling.lock().await),
        _ => None,
    };
    let shown = expected.clone();
    let (stored, received) = match (keep, bundle) {
        (Keep::Here, Some(bundle)) => put(st, entry, bundle, expected, batch).await?.hashes,
        (Keep::Here, None) => return Err(FAILED.into()),
        (Keep::Main, _) if expected.is_none() => return Err(CHANGED.into()),
        (Keep::Main, _) => (expected.clone(), expected),
        (Keep::Delete, _) if !can_delete(entry) => return Err(UNSUPPORTED.into()),
        (Keep::Delete, _) => {
            if expected.is_some() {
                put(st, entry, erasing(entry), expected, batch).await?;
            }
            (None, None)
        }
    };
    let everyone = to.is_none();
    let (name, wanted, from) = (entry.to_owned(), stored.clone(), received.clone().filter(|_| missing));
    let released = blocking(st, move |st| {
        if super::standing(st)?.is_none_or(|standing| standing.role != Role::Main) {
            return Ok(Err(NOT_MAIN));
        }
        let now = snapshot::fresh(st);
        let full = match now.sides.get(&name) {
            Some(Side::Present(hash)) => Some(hash.clone()),
            None if !now.unread.contains_key(name.split('/').next().unwrap_or("")) => None,
            // Sobrou nela só o que é da máquina: para as outras, já está apagada.
            Some(Side::Retained) if keep == Keep::Delete => None,
            _ => return Ok(Err(CHANGED)),
        };
        // Editada entre a gravação e a liberação: ninguém escolheu esta versão.
        if full != wanted && (wanted.is_none() || now.plain.get(&name) != wanted.as_ref()) {
            return Ok(Err(CHANGED));
        }
        if let Some(machine) = to {
            let Some(hash) = full else { return Ok(Err(CHANGED)) };
            let batch = origin.map(|origin| origin.batch);
            return update_state(&st.accounts.env.home, |state| state.send(&machine, &name, hash, missing, batch)).map(Ok);
        }
        let release = |state: &mut State| {
            // Duas ordens do mesmo lote para apagar a mesma entrada: vale o que a pessoa viu nas duas.
            let before = state.released.remove(&name).filter(|before| origin.as_ref().is_some_and(|origin| before.batch.as_ref() == Some(&origin.batch)));
            let number = state.release(&name, full, missing);
            if let Some(release) = state.released.get_mut(&name) {
                release.from = from;
                if let Some(Origin { batch, seen }) = origin {
                    release.batch = Some(batch);
                    if release.hash.is_none() {
                        release.seen = seen.into_iter().chain(shown).chain(before.into_iter().flat_map(|before| before.seen)).collect();
                    }
                }
            }
            number
        };
        update_state(&st.accounts.env.home, release).map(Ok)
    });
    let number = released.await.map_err(local)??;
    // A ordem de uma só já responde a ela, e as outras não têm o que buscar.
    if everyone {
        st.main_machine.wake();
    }
    Ok(Receipt { number, stored, received })
}

pub(super) fn erasing(entry: &str) -> Bundle {
    let mut bundle = Bundle::default();
    bundle.remove(entry);
    bundle
}

#[derive(Clone)]
struct Written {
    /// O hash do que ficou e o do que veio.
    hashes: Pair,
    /// A pasta do backup, quando havia outro valor aqui.
    backup: Option<String>,
}

/// Grava uma entrada nesta máquina, com backup. Num lote, o que havia antes fica no diário dele.
async fn put(st: &Arc<AppState>, entry: &str, bundle: Bundle, expected: Option<String>, batch: Option<&str>) -> Result<Written, Failure> {
    let stamp = stamp();
    let Some(batch) = batch else { return write(st, entry, bundle, expected, &stamp).await };
    let (held, bundle) = undo::hold(st, batch, entry, bundle, expected.clone(), &stamp).await?;
    let written = write(st, entry, bundle, expected, &stamp).await;
    match &written {
        Ok(written) => undo::left(st, held, entry, written.hashes.0.clone()).await?,
        Err(failure) => undo::dropped(st, held, entry, &failure.code).await,
    }
    written
}

async fn write(st: &Arc<AppState>, entry: &str, bundle: Bundle, expected: Option<String>, stamp: &str) -> Result<Written, Failure> {
    let asked: Expected = [(entry.to_owned(), expected)].into();
    let applied = apply_entries_at(st.clone(), bundle, asked, PATIENCE, stamp).await;
    // Também na falha: parte pode ter sido gravada antes dela.
    st.main_machine.remeasure();
    let (mut outcomes, backup) = applied.map_err(|error| Failure::from(error.code))?;
    match outcomes.remove(entry) {
        Some(Outcome::Applied { stored, received, replaced }) => Ok(Written { hashes: (stored, received), backup: replaced.then_some(backup) }),
        Some(Outcome::Stale) => Err(CHANGED.into()),
        Some(Outcome::Refused { code, detail }) => Err(Failure { code, detail }),
        None => Err(FAILED.into()),
    }
}

/// A primeira linha do corpo de uma ordem; o pacote vem depois dela, cru. Nada disto vai na URL.
#[derive(Deserialize, Serialize)]
pub(super) struct Order {
    pub machine: String,
    pub version: String,
    pub id: String,
    pub entry: Entry,
    pub keep: Keep,
    #[serde(default)]
    pub expected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub seen: BTreeSet<String>,
    /// Só na ordem para uma máquina: nas outras, quem diz é a rota.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}

/// Numa que segue: manda a ordem à principal e espera ela terminar.
async fn ask(
    st: &Arc<AppState>,
    standing: &Standing,
    id: &str,
    entry: &str,
    (Wanted { keep, missing, alone }, seen): (Wanted, Seen),
    batch: Option<String>,
    resends: &mut u32,
) -> Result<Phase, Failure> {
    let main = &standing.choice.main;
    let live = cycle::shown(st, main);
    let shown = live.differences.into_iter().find(|found| found.entry == entry).ok_or(NO_DIFFERENCE)?;
    // A ordem leva o que a pessoa viu, e não o que uma comparação de depois dela encontrou.
    if !is_shown(entry, shown.main.as_ref(), &live.main_plain, &seen.main)
        || keep == Keep::Delete && !is_shown(entry, shown.here.as_ref(), &live.plain, &seen.here)
    {
        return Err(CHANGED.into());
    }
    // Ela gravaria sem guardar o que havia antes.
    if batch.is_some() && !live.undoes {
        return Err(cycle::OUTDATED.into());
    }
    match keep {
        // O outro lado ganhou uma versão própria depois da leitura da tela.
        _ if missing && shown.here.is_some() && shown.main.is_some() => return Err(CHANGED.into()),
        Keep::Here if shown.here.is_none() => return Err(NO_DIFFERENCE.into()),
        Keep::Main if shown.main.is_none() => return Err(NO_DIFFERENCE.into()),
        Keep::Delete if !can_delete(entry) => return Err(UNSUPPORTED.into()),
        _ => {}
    }
    let seen = if keep == Keep::Delete && batch.is_some() {
        shown.here.iter().chain(live.plain.get(entry)).chain(&shown.main).cloned().collect()
    } else {
        BTreeSet::new()
    };
    let order = Order {
        machine: standing.id.clone(),
        version: st.main_machine.version.clone(),
        id: id.to_owned(),
        entry: entry.to_owned(),
        keep,
        expected: shown.main,
        batch: batch.clone(),
        seen,
        missing: alone && missing,
    };
    let body = blocking(st, move |st| {
        // O toque de agora vale mais que o "Deixar como está" de antes.
        let store = update_state(&st.accounts.env.home, |state| -> io::Result<Option<String>> {
            if let Some(batch) = &order.batch
                && !undo::noted(st, state, &state.main_store, batch, std::slice::from_ref(&order.entry))?
            {
                return Ok(None);
            }
            state.ignored.remove(&order.entry);
            // Até a ordem se cumprir, e também se ela falhar, a versão da principal não vem sozinha por cima da daqui.
            if !hangar_main_machine::is_automatic(&order.entry) {
                state.rewound.insert(order.entry.clone());
            }
            Ok(Some(state.main_store.clone()))
        })??;
        let Some(store) = store else { return Ok(Err(UNDONE.into())) };
        let mut body = serde_json::to_vec(&order)?;
        body.push(b'\n');
        if order.keep == Keep::Here {
            let picked = [order.entry.clone()].into();
            match entries::pack(&full_context(st), &picked).and_then(|bundle| bundle.pack()) {
                Ok(raw) => body.extend(raw),
                Err(error) => return Ok(Err(Failure::from(error.code))),
            }
        }
        Ok(Ok((body, store)))
    });
    let (body, store) = body.await.map_err(local)??;
    let body = Some((body, "application/octet-stream"));
    let path = if alone { SEND_ORDER } else if missing { COPY_ORDER } else { HEAVY };
    let began = Instant::now();
    // Repetir é seguro: a principal reconhece o pedido pelo id, e a ordem para uma máquina só marca a mesma versão de novo.
    let reply = loop {
        let sent = Instant::now();
        let error = match st.peers.send_heavy(main, Method::POST, path, body.clone(), cycle::MAX_REPLY).await {
            Ok((_, reply)) => break reply,
            Err(error) => error,
        };
        // A principal ainda cumpre a ordem de antes: instalar um plugin leva minutos.
        let queued = alone && cycle::refusal(&error, true) == BUSY && began.elapsed() < PATIENCE;
        if !queued {
            if cycle::refusal(&error, true) != OFFLINE || *resends == 0 || sent.elapsed() > DROPPED {
                return Err(refused(st, &error).await);
            }
            *resends -= 1;
        }
        tokio::time::sleep(SOON).await;
        if !current(st, entry, id) {
            return Err(refused(st, &error).await);
        }
    };
    if alone {
        let receipt = serde_json::from_slice::<Value>(&reply).ok().and_then(|reply| serde_json::from_value::<Receipt>(reply["receipt"].clone()).ok());
        return receipt.map(|receipt| Phase::Released(receipt.number)).ok_or_else(|| FAILED.into());
    }
    let receipt = follow_order(st, standing, id, entry).await?;
    if keep != Keep::Here {
        return Ok(Phase::Released(receipt.number));
    }
    let (name, done) = (entry.to_owned(), receipt.clone());
    let recorded = blocking(st, move |st| {
        update_state(&st.accounts.env.home, |state| {
            // A escolha pode ter mudado durante a ordem: o acerto e o número são da principal que a cumpriu.
            // O lote desfeito enquanto isso já devolveu o acerto de antes.
            if state.main_store == store && !batch.is_some_and(|batch| state.closed(&batch)) {
                state.settle(&name, (done.received, done.stored));
                state.applied.insert(name, done.number);
            }
        })
    });
    recorded.await.map_err(local)?;
    Ok(Phase::Done(receipt))
}

async fn refused(st: &Arc<AppState>, error: &PeerError) -> Failure {
    cycle::heard(st, error).await;
    cycle::refused_with(error).into()
}

/// Pergunta pela ordem até ela terminar; a principal segura cada resposta enquanto trabalha.
async fn follow_order(st: &Arc<AppState>, standing: &Standing, id: &str, entry: &str) -> Result<Receipt, Failure> {
    let path = format!("{HEAVY}?machine={}&id={id}&entry={}", cycle::encoded(&standing.id), cycle::encoded(entry));
    let mut silent = 0;
    loop {
        let reply = match st.peers.call(&standing.choice.main, Method::GET, &path, None).await {
            Ok(reply) => reply.unwrap_or_default(),
            Err(error) if cycle::refusal(&error, true) == OFFLINE && silent < SILENT => {
                silent += 1;
                tokio::time::sleep(SOON).await;
                continue;
            }
            Err(error) => return Err(refused(st, &error).await),
        };
        silent = 0;
        match reply["state"].as_str() {
            Some("sending") => {}
            Some("done") => return serde_json::from_value(reply["receipt"].clone()).map_err(|_| FAILED.into()),
            _ => {
                let code = reply["code"].as_str().filter(|code| cycle::known_code(code)).unwrap_or(FAILED).to_owned();
                return Err(Failure { code, detail: reply["detail"].as_str().and_then(|text| reason(text, &[])) });
            }
        }
    }
}

/// Na principal: a ordem para uma máquina só. Nada se grava aqui, e a resposta já é o fim dela: duas máquinas pedindo a mesma
/// entrada não disputam a linha do andamento.
pub(super) async fn send_to_one(st: &Arc<AppState>, order: Order) -> Result<Receipt, Failure> {
    let Order { machine, entry, expected, batch, missing, .. } = order;
    if tokio::time::timeout(HOLD, st.main_machine.ordering.lock()).await.is_err() {
        return Err(BUSY.into());
    }
    let origin = batch.map(|batch| Origin { batch, seen: BTreeSet::new() });
    self::order(st, &entry, Wanted { keep: Keep::Main, missing, alone: true }, expected, None, origin, Some(machine)).await
}

/// Na principal: aceita a ordem e a cumpre depois de responder. Instalar um plugin leva minutos.
pub(super) fn accept(st: &Arc<AppState>, order: Order, missing: bool, bundle: Option<Bundle>) {
    let Order { version, id, entry, keep, expected, batch, seen, .. } = order;
    let origin = batch.map(|batch| Origin { batch, seen });
    // O pedido repetido pela rede é o mesmo.
    if lock(&st.main_machine.taps).get(&entry).is_some_and(|tap| tap.id == id) {
        return;
    }
    begin(st, &entry, id.clone(), keep, Phase::Sending);
    let st = st.clone();
    tokio::spawn(async move {
        let cut = keep == Keep::Here && FRAGILE.contains(&entry.as_str()) && snapshot::older(&version, &st.main_machine.version);
        let taken = if cut { Err(OLDER.into()) } else { self::order(&st, &entry, Wanted { keep, missing, alone: false }, expected, bundle, origin, None).await };
        turn(&st, &entry, &id, taken.map_or_else(Phase::Failed, Phase::Done));
    });
}

/// Como está a ordem `id`, assim que ela terminar ou no fim do prazo. `None`: não há essa ordem aqui.
pub(super) async fn state_of(st: &Arc<AppState>, id: &str, entry: &str) -> Option<Value> {
    let mut changes = st.main_machine.changes();
    let now = || lock(&st.main_machine.taps).get(entry).filter(|tap| tap.id == id).map(|tap| tap.phase.clone());
    let finished = async {
        while now().is_some_and(|phase| matches!(phase, Phase::Sending | Phase::Released(_))) {
            if changes.changed().await.is_err() {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(HOLD, finished).await;
    let phase = now()?;
    let mut reply = progress(&phase);
    if let Phase::Done(receipt) = phase {
        reply["receipt"] = json!(receipt);
    }
    Some(reply)
}

/// "Deixar como está": a diferença some enquanto os dois lados continuarem como estão. `false`: o lote já foi desfeito.
pub(super) fn ignore(st: &Arc<AppState>, entries: &[Entry], batch: Option<&str>) -> io::Result<bool> {
    let listed = |entry: &Entry| entries.contains(entry);
    let pairs: Vec<_> = {
        let live = lock(&st.main_machine.live);
        live.differences.iter().filter(|found| listed(&found.entry)).cloned().collect()
    };
    let open = update_state(&st.accounts.env.home, |state| -> io::Result<bool> {
        if let Some(batch) = batch
            && !pairs.is_empty()
        {
            let names: Vec<Entry> = pairs.iter().map(|found| found.entry.clone()).collect();
            if !undo::noted(st, state, &state.main_store, batch, &names)? {
                return Ok(false);
            }
        }
        for found in pairs {
            state.ignored.insert(found.entry, (found.here, found.main));
        }
        Ok(true)
    })??;
    if !open {
        return Ok(false);
    }
    lock(&st.main_machine.live).differences.retain(|found| !listed(&found.entry));
    // A rodada em andamento ainda pode mostrar a lista de antes.
    st.main_machine.wake();
    Ok(true)
}

/// O que ficou em "Deixar como está" volta a esperar a pessoa. Sem `rewound`, a versão da principal viria sozinha.
pub(super) fn ask_again(st: &Arc<AppState>, entries: &[Entry]) -> io::Result<()> {
    let back: Vec<Difference> = update_state(&st.accounts.env.home, |state| {
        let mut back = Vec::new();
        for entry in entries {
            let Some((here, main)) = state.ignored.remove(entry) else { continue };
            state.rewound.insert(entry.clone());
            let kind = Kind::between(state.base.contains_key(entry), here.as_deref(), main.as_deref());
            back.push(Difference { entry: entry.clone(), kind, here, main });
        }
        back
    })?;
    {
        let mut live = lock(&st.main_machine.live);
        // A que mudou desde então já está na lista, com as versões de agora.
        let new: Vec<Difference> = back.into_iter().filter(|one| !live.differences.iter().any(|found| found.entry == one.entry)).collect();
        live.differences.extend(new);
        live.differences.sort_by(|a, b| a.entry.cmp(&b.entry));
    }
    st.main_machine.wake();
    Ok(())
}

/// Os toques que esperavam esta rodada e não têm mais nada a aplicar nela.
async fn close_waiting(st: &Arc<AppState>, releases: &[(Entry, ReleaseAction, u64)], released: &BTreeMap<Entry, Release>) -> io::Result<()> {
    let waiting: Vec<(Entry, String, u64)> = lock(&st.main_machine.taps)
        .iter()
        .filter_map(|(entry, tap)| match tap.phase {
            Phase::Released(number) => Some((entry.clone(), tap.id.clone(), number)),
            _ => None,
        })
        // O retrato da principal pode ser de antes da liberação.
        .filter(|(entry, _, number)| released.get(entry).is_some_and(|release| release.number >= *number))
        .filter(|(entry, ..)| !releases.iter().any(|(pending, ..)| pending == entry))
        .collect();
    if waiting.is_empty() {
        return Ok(());
    }
    let applied = blocking(st, |st| Ok(load_state(&st.accounts.env.home)?.applied)).await?;
    for (entry, id, number) in waiting {
        let done = applied.get(&entry).is_some_and(|applied| *applied >= number);
        let phase = if done { Phase::Done(Receipt::default()) } else { Phase::Failed(CHANGED.into()) };
        turn(st, &entry, &id, phase);
    }
    Ok(())
}

/// Por entrada: a liberação e a revisão da principal com que ela não pôde ser aplicada, e quantas vezes.
pub(super) type Tries = BTreeMap<Entry, ((u64, String), u32)>;

/// Algo mudou no meio: a próxima comparação decide de novo, até a mesma falha se repetir com a principal parada.
fn later(tried: &mut Tries, entry: &str, number: u64, revision: &str, code: &str) -> bool {
    if code == BUSY {
        return true;
    }
    if ![CHANGED, MISSING].contains(&code) {
        return false;
    }
    let now = (number, revision.to_owned());
    let (at, count) = tried.entry(entry.to_owned()).or_default();
    if *at != now {
        (*at, *count) = (now, 0);
    }
    *count += 1;
    *count < TRIES
}

/// Traz a versão que a comparação viu na principal e a grava aqui.
async fn take(
    st: &Arc<AppState>,
    standing: &Standing,
    entry: &Entry,
    expected: Option<String>,
    remote: &Remote,
    batch: Option<&str>,
) -> Result<Result<Written, Failure>, &'static str> {
    Ok(match cycle::bundle_of(st, &standing.choice.main, std::slice::from_ref(entry), true).await {
        Ok(bundle) if released_content(entry, &bundle, remote) => put(st, entry, bundle, expected, batch).await,
        Ok(_) => Err(CHANGED.into()),
        Err(Stop::Round(cause)) => return Err(cause),
        Err(stop) => Err(stop.into()),
    })
}

/// Aplica o que a principal liberou. `true`: algo foi tentado, e vale comparar de novo já. `coming`: um script ficou para a
/// próxima rodada.
pub(super) async fn apply_released(
    st: &Arc<AppState>,
    standing: &Standing,
    releases: &[(Entry, ReleaseAction, u64)],
    compared: &Compared,
    remote: &Remote,
    tried: &mut Tries,
    coming: &mut bool,
) -> Result<bool, &'static str> {
    if let Err(error) = close_waiting(st, releases, &remote.released).await {
        unavailable(&error);
    }
    let mut ordered: Vec<_> = releases.iter().collect();
    ordered.sort_by_key(|(entry, ..)| !brings(entry));
    for (entry, action, number) in ordered {
        if !cycle::still(st, standing).await {
            return Ok(true);
        }
        let batch = remote.released.get(entry).and_then(|release| release.batch.as_deref());
        let id = tapped(st, entry, *action, *number);
        lock(&st.main_machine.live).pending.retain(|(pending, ..)| pending != entry);
        let expected = cycle::hash_of(&compared.here, entry);
        let before = expected.clone();
        let taken = match action {
            ReleaseAction::Delete => put(st, entry, erasing(entry), expected, batch).await,
            ReleaseAction::Take => take(st, standing, entry, expected, remote, batch).await?,
        };
        let code = taken.as_ref().err().map_or("", |failure| failure.code.as_str());
        if later(tried, entry, *number, &remote.revision, code) {
            *coming |= !leans(entry);
            continue;
        }
        let blocked = code == SCRIPT;
        if blocked && *coming {
            continue;
        }
        tried.remove(entry);
        let (name, number, written) = (entry.clone(), *number, taken.as_ref().ok().cloned());
        // Quem tocou aqui viu o que ia trocar; o toque em outra máquina pode levar uma versão que ninguém viu.
        let unseen = id.starts_with(ELSEWHERE);
        let reason = if *action == ReleaseAction::Take { Reason::Release } else { Reason::Delete };
        // Chegou algo que pode ser o script que faltava a um hook de outra rodada.
        let sides = (!leans(entry) && written.is_some()).then(|| compared.here.clone());
        let failure = taken.as_ref().err().map(|Failure { code, detail }| Failed { code: code.clone(), detail: detail.clone() });
        let recorded = blocking(st, move |st| {
            update_state(&st.accounts.env.home, |state| {
                state.failed.extend(failure.map(|failure| (name.clone(), failure)));
                if let Some(Written { hashes, backup }) = written {
                    state.settle(&name, hashes);
                    if reason == Reason::Delete
                        && let Some(hash) = before.clone()
                    {
                        state.erased.insert(name.clone(), Erased { hash, backup: backup.clone().unwrap_or_default(), ..Erased::default() });
                    }
                    if let Some(backup) = backup.filter(|_| unseen) {
                        state.conflicts.insert(name.clone(), Conflict { at: now_ms(), backup, reason, ..Conflict::default() });
                    }
                }
                if blocked {
                    state.blocked.insert(name.clone(), before);
                } else {
                    state.blocked.remove(&name);
                }
                // Também a que falhou: só outro toque tenta de novo.
                state.applied.insert(name, number);
                sides.map(|sides| unblock(state, &sides)).unwrap_or_default()
            })
        });
        wait_again(st, &recorded.await.map_err(cycle::local)?);
        turn(st, entry, &id, taken.map_or_else(Phase::Failed, |_| Phase::Done(Receipt::default())));
    }
    Ok(!releases.is_empty())
}

/// Tira de novo o que voltou depois de a pessoa mandar apagar. `true`: algo foi tentado, e vale comparar de novo já.
pub(super) async fn erase_returned(
    st: &Arc<AppState>,
    standing: &Standing,
    returned: &[(Entry, String)],
    remote: &Remote,
    tried: &mut Tries,
) -> Result<bool, &'static str> {
    let mut again = false;
    for (entry, hash) in returned {
        if !cycle::still(st, standing).await {
            return Ok(true);
        }
        let name = entry.clone();
        let source = blocking(st, move |st| Ok(comeback::source(&full_context(st).roots, &name))).await.map_err(cycle::local)?;
        let taken = put(st, entry, erasing(entry), Some(hash.clone()), None).await;
        if let Err(failure) = &taken {
            if later(tried, entry, 0, &remote.revision, &failure.code) {
                again = true;
                continue;
            }
            if PASSING.contains(&failure.code.as_str()) {
                let (_, count) = tried.entry(entry.clone()).or_default();
                *count += 1;
                if *count < RETURN_TRIES {
                    continue;
                }
            }
        }
        again = true;
        tried.remove(entry);
        let (name, hash) = (entry.clone(), hash.clone());
        let recorded = blocking(st, move |st| {
            let home = &st.accounts.env.home;
            let written = match taken {
                Ok(written) => written,
                Err(failure) => return update_state(home, |state| leave_to_person(state, name, failure, "o apagado que voltou não saiu")),
            };
            tracing::info!(entry = name, source, "máquina principal: o apagado voltou e saiu de novo");
            // Fora da trava do estado: compara as duas cópias inteiras.
            let before = load_state(home)?.erased.remove(&name).unwrap_or_default();
            // A cópia de um valor é o arquivo inteiro, que muda por outros motivos; a de antes já tem este valor.
            let known = before.hash == hash && entries::place(&full_context(st).roots, &name).is_none();
            let backup = comeback::one_backup(&before.backup, &written.backup.unwrap_or_default(), known);
            let now = now_ms();
            let tell = now - before.told >= TOLD;
            update_state(home, |state| {
                state.settle(&name, written.hashes);
                if tell {
                    let told = Conflict { at: now, backup: backup.clone(), reason: Reason::Delete, returned: true, source };
                    state.conflicts.insert(name.clone(), told);
                }
                state.erased.insert(name, Erased { hash, backup, told: if tell { now } else { before.told } });
            })
        });
        recorded.await.map_err(cycle::local)?;
    }
    Ok(again)
}

/// Não deu para fazer sozinho: a entrada passa a esperar a pessoa.
fn leave_to_person(state: &mut State, name: Entry, Failure { code, detail }: Failure, what: &str) {
    tracing::warn!(code = "main_machine_sync_failed", entry = name, cause = code, detail, "máquina principal: {what}, e espera a pessoa");
    state.failed.insert(name.clone(), Failed { code, detail });
    state.rewound.insert(name);
}

/// Chegou um script: as liberações recusadas por falta dele voltam a valer na próxima rodada.
fn unblock(state: &mut State, sides: &Sides) -> Vec<Entry> {
    let mut waiting = std::mem::take(&mut state.blocked);
    // A que mudou aqui depois da recusa não é trocada por uma ordem de antes.
    waiting.retain(|entry, before| cycle::hash_of(sides, entry) == *before);
    for entry in waiting.keys() {
        state.applied.remove(entry);
    }
    waiting.into_keys().collect()
}

fn wait_again(st: &AppState, unblocked: &[Entry]) {
    for hook in unblocked {
        if let Some(tap) = lock(&st.main_machine.taps).get_mut(hook).filter(|tap| matches!(tap.phase, Phase::Failed(_))) {
            tap.phase = Phase::Released(0);
        }
    }
}

/// Traz o que mudou só na principal, sem toque. `true`: algo foi tentado, e vale comparar de novo já.
pub(super) async fn apply_led(
    st: &Arc<AppState>,
    standing: &Standing,
    led: &[Entry],
    compared: &Compared,
    remote: &Remote,
    tried: &mut Tries,
    coming: &mut bool,
) -> Result<bool, &'static str> {
    let mut ordered: Vec<_> = led.iter().collect();
    ordered.sort_by_key(|entry| !brings(entry));
    for entry in ordered {
        if !cycle::still(st, standing).await {
            return Ok(true);
        }
        let expected = cycle::hash_of(&compared.here, entry);
        let taken = take(st, standing, entry, expected, remote, None).await?.map(|written| written.hashes);
        if let Err(failure) = &taken
            && (later(tried, entry, 0, &remote.revision, &failure.code) || failure.code == SCRIPT && *coming)
        {
            *coming |= !leans(entry);
            continue;
        }
        tried.remove(entry);
        let (name, release) = (entry.clone(), remote.released.get(entry).map(|release| release.number));
        let sides = (!leans(entry)).then(|| compared.here.clone());
        let recorded = blocking(st, move |st| {
            update_state(&st.accounts.env.home, |state| match taken {
                Ok(hashes) => {
                    state.settle(&name, hashes);
                    // A liberação de antes não vale por cima do que chegou depois dela.
                    state.applied.extend(release.map(|number| (name, number)));
                    sides.map(|sides| unblock(state, &sides)).unwrap_or_default()
                }
                Err(failure) => {
                    leave_to_person(state, name, failure, "o que mudou nela não entrou aqui");
                    Vec::new()
                }
            })
        });
        wait_again(st, &recorded.await.map_err(cycle::local)?);
    }
    Ok(!led.is_empty())
}

/// O começo do id de um toque dado em outra máquina.
const ELSEWHERE: &str = "release-";

fn elsewhere(action: ReleaseAction, number: u64) -> Tap {
    let keep = if action == ReleaseAction::Take { Keep::Main } else { Keep::Delete };
    Tap { id: format!("{ELSEWHERE}{number}"), keep, phase: Phase::Released(number) }
}

/// O toque desta máquina que esperava a liberação, ou um novo quando o toque foi em outra.
fn tapped(st: &AppState, entry: &str, action: ReleaseAction, number: u64) -> String {
    let waiting = lock(&st.main_machine.taps)
        .get(entry)
        .filter(|tap| matches!(tap.phase, Phase::Released(_) | Phase::Sending))
        .map(|tap| tap.id.clone());
    waiting.unwrap_or_else(|| {
        let Tap { id, keep, phase } = elsewhere(action, number);
        begin(st, entry, id.clone(), keep, phase);
        id
    })
}

/// O pacote traz o que foi liberado, e não uma edição posterior. O que vai sozinho não precisa: a edição iria de qualquer jeito.
fn released_content(entry: &str, bundle: &Bundle, remote: &Remote) -> bool {
    let Some((item, key)) = entry.split_once('/').filter(|_| !hangar_main_machine::is_automatic(entry)) else { return true };
    let sent = bundle.items.get(item).and_then(|data| data["hashes"][key].as_str());
    matches!(remote.snapshot.sides.get(entry), Some(Side::Present(hash)) if sent == Some(hash.as_str()))
}

/// A versão como a tela a recebe. `plain`: o hash sem a permissão de execução, que o Windows não enxerga; com ela, o mesmo
/// conteúdo teria duas versões.
fn version(entry: &str, hash: &str, plain: &BTreeMap<Entry, String>) -> String {
    plain.get(entry).map_or(hash, String::as_str).chars().take(12).collect()
}

/// O que cada diferença diz às telas além da entrada.
pub(super) fn describe(row: &mut Map<String, Value>, found: &Difference, live: &Live) {
    row.insert("kind".into(), json!(found.kind));
    row.insert("can_delete".into(), json!(can_delete(&found.entry)));
    for (name, hash, plain) in [("version", &found.here, &live.plain), ("main_version", &found.main, &live.main_plain)] {
        row.insert(name.into(), json!(hash.as_ref().map(|hash| version(&found.entry, hash, plain))));
    }
    if let Some(name) = readable(&found.entry) {
        row.entry("name").or_insert_with(|| json!(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_uses_a_script_goes_after_what_can_bring_it_and_before_the_plugins() {
        let mut all = ["claude_hooks/hooks:Stop", "claude_hooks/hooks/a.sh", "claude_hooks/ref:x", "claude_mcp/m", "claude_mcp/ref:y", "claude_plugins/plugin:p@l", "claude_skills/skills/x"];
        all.sort_by_key(|entry| !brings(entry));
        assert_eq!(all[4..], ["claude_hooks/hooks:Stop", "claude_mcp/m", "claude_plugins/plugin:p@l"]);
    }
}
