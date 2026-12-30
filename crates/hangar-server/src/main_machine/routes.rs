//! As rotas da máquina principal: as que o app usa e as que uma máquina do dono usa com a outra. Só do dono.
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};

use axum::{
    extract::{ConnectInfo, Request, State},
    body::Bytes,
    http::{Method, StatusCode},
    middleware::Next,
    response::Response,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use hangar_main_machine::{Choice, Entry, Role, choose, is_automatic, receive_choice, update_state, valid_batch};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{
    Standing, blocking,
    cycle::FRAGILE,
    git_login,
    differences::{self, JOB_UNKNOWN, Keep, Order, Seen as SeenVersions, Wanted},
    now_ms, publish, settle_choice, snapshot, unavailable,
    undo::{self, UNDONE},
    view,
};
use crate::{
    config_sync::{
        apply_http::{BUSY, PATIENCE, apply_entries},
        bundle::{Bundle, Error, Expected, Outcome},
    },
    routes::{AppState, cors},
    session_write::{detail_body, json_response},
};

pub(super) const PATH: &str = "/api/main-machine";
const SEEN: &str = "/api/main-machine/conflicts/seen";
pub(super) const ENTRIES: &str = "/api/main-machine/entries";
pub(super) const DEPOSIT: &str = "/api/main-machine/deposit";
pub(super) const WAKE: &str = "/api/main-machine/wake";
/// A ordem de quem segue sobre uma entrada que só vai com o toque, e a pergunta por ela.
pub(super) const HEAVY: &str = "/api/main-machine/heavy";
/// A mesma ordem, só para quem não tem a entrada. Rota própria: um Hangar anterior a recusa, em vez de trocar o que já existe.
pub(super) const COPY_ORDER: &str = "/api/main-machine/heavy/copy";
const SYNC: &str = "/api/main-machine/differences/sync";
const COPY: &str = "/api/main-machine/differences/copy";
/// A versão da principal só para esta máquina. Rota própria, aqui e na principal: um Hangar anterior a recusa, em vez de levá-la a todas.
const SEND: &str = "/api/main-machine/differences/send";
pub(super) const SEND_ORDER: &str = "/api/main-machine/heavy/send";
const IGNORE: &str = "/api/main-machine/differences/ignore";
/// O contrário de `IGNORE`: a pergunta volta.
const ASK: &str = "/api/main-machine/differences/ask";
const UNDO: &str = "/api/main-machine/undo";
/// Quanto a resposta de `entries` espera a liberação do que acabou de ser gravado; menos que o prazo de quem pergunta.
const SETTLING: Duration = Duration::from_secs(5);
/// Uma máquina mostra poucas formas da mesma versão.
const MAX_SEEN: usize = 16;

pub(super) const NOT_MAIN: &str = "main_machine_not_main";
pub(super) const APART: &str = "main_machine_apart";
pub(super) const OLDER: &str = "main_machine_older_version";
pub(super) const UNAVAILABLE: &str = "main_machine_unavailable";

/// O que se grava por elas viaja sozinho: a rodada começa logo, sem esperar a volta.
const WRITES: [&str; 9] = [
    "/api/config",
    "/api/engines",
    "/api/api-keys",
    "/api/session-defaults",
    "/api/session-options",
    "/api/session-auto-hide",
    "/api/placement/config",
    "/api/worktrees/settings",
    "/api/transcription/models",
];

/// `version` só vem de outra máquina, que repassa a escolha; sem ela, é o dono escolhendo agora.
#[derive(Deserialize)]
struct Save {
    main: String,
    #[serde(default)]
    apart: BTreeSet<String>,
    /// O maior carimbo que o aparelho já viu.
    #[serde(default)]
    known: i64,
    #[serde(default)]
    version: Option<Version>,
}

#[derive(Deserialize)]
struct Version {
    stamp: i64,
    origin: String,
}

#[derive(Deserialize)]
struct Seen {
    seen: Vec<SeenConflict>,
}

#[derive(Deserialize)]
struct SeenConflict {
    entry: Entry,
    at: i64,
}

#[derive(Deserialize)]
struct Tapped {
    entries: Vec<TappedEntry>,
    /// A confirmação de que tudo isto saiu: é por ela que se desfaz.
    #[serde(default)]
    batch: Option<String>,
}

#[derive(Deserialize)]
struct TappedEntry {
    entry: Entry,
    keep: Keep,
    /// Só para quem não tem, como em `differences/copy`.
    #[serde(default)]
    missing: bool,
    /// A `version` que a diferença mostrou nesta máquina; ausente quando ela não tinha a entrada.
    #[serde(default)]
    version: Option<String>,
    /// A `main_version` que ela mostrou; ausente quando a principal não tinha a entrada.
    #[serde(default)]
    main_version: Option<String>,
}

#[derive(Deserialize)]
struct Ignored {
    entries: Vec<Entry>,
    #[serde(default)]
    batch: Option<String>,
}

#[derive(Deserialize)]
struct Undo {
    batch: String,
}

#[derive(Deserialize)]
struct Deposit {
    machine: String,
    #[serde(default)]
    version: String,
    expected: Expected,
    bundle: String,
}

pub(super) fn failure(status: StatusCode, code: &str, message: &str, choice: Option<&Choice>) -> Response {
    let params = choice.map_or_else(|| json!({}), |choice| json!({"choice": choice}));
    json_response(status, detail_body(code, message, params))
}

pub(super) fn unreadable(error: &io::Error) -> Response {
    unavailable(error);
    failure(StatusCode::INTERNAL_SERVER_ERROR, UNAVAILABLE, "não foi possível ler ou guardar a máquina principal", None)
}

pub(super) fn invalid() -> Response {
    failure(StatusCode::UNPROCESSABLE_ENTITY, "main_machine_invalid", "pedido inválido", None)
}

pub async fn handle(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    let headers = request.headers().clone();
    let owner = st.edge().owner_only(peer, &request, ("main_machine_owner_only", "só o dono mexe na máquina principal"));
    let mut response = match owner.await {
        Ok(()) => answer(&st, request).await.unwrap_or_else(|refused| refused),
        Err(refused) => refused,
    };
    cors(&headers, response.headers_mut());
    response
}

async fn answer(st: &Arc<AppState>, request: Request) -> Result<Response, Response> {
    let path = request.uri().path().to_owned();
    let query = request.uri().query().map(str::to_owned);
    match path.as_str() {
        ENTRIES => entries(st, query.as_deref()).await,
        DEPOSIT => deposit(st, request).await,
        HEAVY if request.method() == Method::POST => heavy(st, request, false).await,
        COPY_ORDER => heavy(st, request, true).await,
        HEAVY => job(st, query.as_deref()).await,
        SEND_ORDER => send_order(st, request).await,
        git_login::DELIVER => git_login::deliver(st, request).await,
        git_login::PATH if request.method() == Method::POST => git_login::bring(st, request).await,
        git_login::PATH => git_login::list(st, query.as_deref()).await,
        SYNC | COPY | SEND => {
            let (copy, alone) = (path == COPY, path == SEND);
            let tapped: Tapped = body(request).await?;
            if tapped.entries.iter().any(|tapped| (copy || tapped.missing) && tapped.keep == Keep::Delete) {
                return Err(invalid());
            }
            if tapped.entries.is_empty() || !tapped.entries.iter().all(|tapped| snapshot::travels(&tapped.entry)) {
                return Err(invalid());
            }
            named(tapped.batch.as_deref())?;
            let standing = taking_part(st).await?;
            if alone && (standing.role == Role::Main || tapped.entries.iter().any(|tapped| tapped.keep != Keep::Main)) {
                return Err(invalid());
            }
            // A principal não mostra diferenças, e o app sem lote não diz a versão: neles, a falta dela não diz nada.
            let told = !copy && tapped.batch.is_some() && standing.role != Role::Main;
            let shown = |version: Option<String>| (told || version.is_some()).then_some(version);
            let wanted = tapped.entries.into_iter().map(|TappedEntry { entry, keep, missing, version, main_version }| {
                let seen = SeenVersions { here: shown(version), main: shown(main_version) };
                (entry, (Wanted { keep, missing: copy || missing, alone }, seen))
            });
            let wanted: BTreeMap<Entry, (Wanted, SeenVersions)> = wanted.collect();
            Ok(json_response(StatusCode::OK, json!({"id": differences::start(st, standing, wanted, tapped.batch)})))
        }
        IGNORE => {
            let ignored: Ignored = body(request).await?;
            named(ignored.batch.as_deref())?;
            taking_part(st).await?;
            let kept = blocking(st, move |st| differences::ignore(st, &ignored.entries, ignored.batch.as_deref()));
            if !kept.await.map_err(|error| unreadable(&error))? {
                return Err(failure(StatusCode::CONFLICT, UNDONE, "essa confirmação já foi desfeita", None));
            }
            shown(blocking(st, view).await)
        }
        ASK => {
            let Ignored { entries, .. } = body(request).await?;
            taking_part(st).await?;
            blocking(st, move |st| differences::ask_again(st, &entries)).await.map_err(|error| unreadable(&error))?;
            shown(blocking(st, view).await)
        }
        UNDO => {
            let undo: Undo = body(request).await?;
            named(Some(&undo.batch))?;
            commanding(st, "").await?;
            let started = blocking(st, move |st| undo::start(st, &undo.batch));
            if !started.await.map_err(|error| unreadable(&error))? {
                return Err(failure(StatusCode::NOT_FOUND, undo::UNKNOWN, "esta máquina não guarda mais essa confirmação", None));
            }
            shown(blocking(st, view).await)
        }
        WAKE => {
            st.main_machine.wake();
            let standing = blocking(st, super::standing).await.map_err(|error| unreadable(&error))?;
            Ok(json_response(StatusCode::OK, json!({"choice": standing.map(|standing| standing.choice)})))
        }
        SEEN => {
            let seen: Seen = body(request).await?;
            let written = blocking(st, move |st| {
                update_state(&st.accounts.env.home, |state| {
                    for SeenConflict { entry, at } in seen.seen {
                        // Um conflito novo na mesma entrada, que a pessoa ainda não viu, fica.
                        if state.conflicts.get(&entry).is_some_and(|conflict| conflict.at == at) {
                            state.conflicts.remove(&entry);
                        }
                    }
                })?;
                view(st)
            });
            shown(written.await)
        }
        _ if request.method() == Method::PUT => {
            let save: Save = body(request).await?;
            if save.main.trim().is_empty() {
                return Err(invalid());
            }
            shown(blocking(st, move |st| {
                settle_choice(st, |id| keep(st, id, save))?;
                view(st)
            }).await)
        }
        _ => shown(blocking(st, view).await),
    }
}

fn keep(st: &AppState, id: &str, save: Save) -> io::Result<Choice> {
    let home = &st.accounts.env.home;
    let Save { main, apart, known, version } = save;
    match version {
        Some(Version { stamp, origin }) => receive_choice(home, Choice { main, apart, stamp, origin }),
        None => choose(home, id, &main, apart, known, now_ms()),
    }
}

fn shown(view: io::Result<Value>) -> Result<Response, Response> {
    view.map(|view| json_response(StatusCode::OK, view)).map_err(|error| unreadable(&error))
}

pub(super) async fn body<T: DeserializeOwned>(request: Request) -> Result<T, Response> {
    let raw = axum::body::to_bytes(request.into_body(), 256 * 1024).await.map_err(|_| invalid())?;
    serde_json::from_slice(&raw).map_err(|_| invalid())
}

fn named(batch: Option<&str>) -> Result<(), Response> {
    if batch.is_none_or(valid_batch) { Ok(()) } else { Err(invalid()) }
}

/// O papel desta máquina, se ela é a principal ou segue uma.
pub(super) async fn taking_part(st: &Arc<AppState>) -> Result<Standing, Response> {
    let refused = |code, message, choice| Err(failure(StatusCode::CONFLICT, code, message, choice));
    match blocking(st, super::standing).await.map_err(|error| unreadable(&error))? {
        Some(standing) if standing.role == Role::Apart => refused(APART, "esta máquina ficou separada da principal", Some(&standing.choice)),
        Some(standing) => Ok(standing),
        None => refused(NOT_MAIN, "nenhuma máquina principal foi escolhida", None),
    }
}

/// A escolha em vigor, só se esta é a principal dela e `machine` não ficou separada.
pub(super) async fn commanding(st: &Arc<AppState>, machine: &str) -> Result<Choice, Response> {
    let standing = blocking(st, super::standing).await.map_err(|error| unreadable(&error))?;
    match standing {
        Some(standing) if standing.role == Role::Main && standing.choice.apart.contains(machine) => {
            Err(failure(StatusCode::CONFLICT, APART, "esta máquina ficou separada da principal", Some(&standing.choice)))
        }
        Some(standing) if standing.role == Role::Main => Ok(standing.choice),
        other => {
            // O nome daqui diz a quem pediu se o endereço da principal levou à máquina errada.
            let mut params = json!({"machine": st.current_server_id()});
            if let Some(standing) = other {
                params["choice"] = json!(standing.choice);
            }
            Err(json_response(StatusCode::CONFLICT, detail_body(NOT_MAIN, "esta máquina não é a principal", params)))
        }
    }
}

async fn entries(st: &Arc<AppState>, query: Option<&str>) -> Result<Response, Response> {
    let asked = |key| crate::auth::query_param(query, key).unwrap_or_default();
    let (machine, revision) = (asked("machine"), asked("revision"));
    let choice = commanding(st, &machine).await?;
    let busy = || failure(StatusCode::CONFLICT, BUSY, "a principal está terminando uma mudança", Some(&choice));
    let settled = tokio::time::timeout(SETTLING, st.main_machine.settling.lock()).await.map_err(|_| busy())?;
    let published = blocking(st, publish).await.map_err(|error| unreadable(&error))?;
    drop(settled);
    let mut published = published.ok_or_else(busy)?;
    let sent = published.sent.remove(&machine).unwrap_or_default();
    // Só esta máquina pergunta de novo pelo que foi mandado só para ela.
    if let Some(last) = sent.values().map(|release| release.number).max() {
        published.revision.push_str(&format!(":{last}"));
    }
    for (entry, release) in sent {
        if published.released.get(&entry).is_none_or(|general| general.number < release.number) {
            published.released.insert(entry, release);
        }
    }
    // Sem saber desfazer, ela apagaria ou trocaria algo que depois não teria volta. No que vai sozinho, a cópia só para quem
    // não tem segue: sem ela, a versão de lá, mudada nos dois lados, daria lugar à da principal.
    if asked("undo") != "1" {
        published.released.retain(|entry, release| release.batch.is_none() || (release.missing && is_automatic(entry)));
    }
    let reply = if published.revision == revision {
        // O `PeerClient` trata 304 como recusa.
        json!({"same": true, "undo": true, "undone": published.undone, "choice": choice})
    } else {
        json!({
            "store_id": published.store_id,
            "trail": published.trail,
            "led_trail": published.led_trail,
            "revision": published.revision,
            "version": st.main_machine.version,
            "snapshot": published.snapshot,
            "released": published.released,
            "undo": true,
            "undone": published.undone,
            "asked": published.asked,
            "choice": choice,
        })
    };
    Ok(json_response(StatusCode::OK, reply))
}

/// O corpo que pode trazer um pacote.
async fn packed(request: Request) -> Result<Bytes, Response> {
    if let Some(rejected) = crate::http_body_limit::precheck(request.headers()) {
        return Err(rejected);
    }
    crate::http_body_limit::read(request.into_body()).await.map_err(|error| {
        if crate::http_body_limit::is_limit(&error) { crate::http_body_limit::rejected() } else { invalid() }
    })
}

/// A ordem de quem quer a versão da principal só para si.
async fn send_order(st: &Arc<AppState>, request: Request) -> Result<Response, Response> {
    let order: Order = body(request).await?;
    let choice = commanding(st, &order.machine).await?;
    let named = valid_batch(&order.id) && order.batch.as_deref().is_none_or(valid_batch);
    if !named || order.machine.is_empty() || order.keep != Keep::Main || !snapshot::travels(&order.entry) {
        return Err(invalid());
    }
    match differences::send_to_one(st, order).await {
        Ok(receipt) => Ok(json_response(StatusCode::OK, json!({"receipt": receipt, "choice": choice}))),
        Err(refused) => Err(failure(StatusCode::CONFLICT, &refused.code, "a principal não liberou a entrada", Some(&choice))),
    }
}

/// Uma ordem de quem segue. Responde logo que a aceita: o resultado sai em `GET` pela mesma rota.
async fn heavy(st: &Arc<AppState>, request: Request, missing: bool) -> Result<Response, Response> {
    let raw = packed(request).await?;
    let opened = tokio::task::spawn_blocking(move || {
        let end = raw.iter().position(|byte| *byte == b'\n').ok_or(None::<Error>)?;
        let order: Order = serde_json::from_slice(&raw[..end]).map_err(|_| None::<Error>)?;
        let bundle = if raw.len() == end + 1 { None } else { Some(Bundle::unpack(&raw[end + 1..]).map_err(Some)?) };
        Ok::<_, Option<Error>>((order, bundle))
    });
    let (order, bundle) = match opened.await {
        Ok(Ok(opened)) => opened,
        Ok(Err(Some(error))) => return Err(failure(StatusCode::BAD_REQUEST, error.code, "pacote recusado", None)),
        Ok(Err(None)) | Err(_) => return Err(invalid()),
    };
    let choice = commanding(st, &order.machine).await?;
    let item = order.entry.split_once('/').map_or("", |(item, _)| item);
    let only_it = |bundle: &Bundle| bundle.removed.is_empty() && bundle.items.keys().all(|key| key == item);
    // O id do pedido segue a mesma regra do nome de um lote.
    let named = valid_batch(&order.id) && order.batch.as_deref().is_none_or(valid_batch) && order.seen.len() <= MAX_SEEN;
    let whole = bundle.is_some() == (order.keep == Keep::Here) && bundle.as_ref().is_none_or(only_it);
    if !named || !whole || missing && order.keep == Keep::Delete || !snapshot::travels(&order.entry) {
        return Err(invalid());
    }
    let id = order.id.clone();
    differences::accept(st, order, missing, bundle);
    Ok(json_response(StatusCode::OK, json!({"id": id, "choice": choice})))
}

async fn job(st: &Arc<AppState>, query: Option<&str>) -> Result<Response, Response> {
    let asked = |key| crate::auth::query_param(query, key).unwrap_or_default();
    let (machine, id, entry) = (asked("machine"), asked("id"), asked("entry"));
    commanding(st, &machine).await?;
    match differences::state_of(st, &id, &entry).await {
        Some(state) => Ok(json_response(StatusCode::OK, state)),
        None => Err(failure(StatusCode::NOT_FOUND, JOB_UNKNOWN, "esta máquina não tem esse pedido", None)),
    }
}

async fn deposit(st: &Arc<AppState>, request: Request) -> Result<Response, Response> {
    let raw = packed(request).await?;
    let opened = tokio::task::spawn_blocking(move || {
        let deposit: Deposit = serde_json::from_slice(&raw).map_err(|_| None::<Error>)?;
        let packed = STANDARD.decode(&deposit.bundle).map_err(|_| None::<Error>)?;
        let bundle = Bundle::unpack(&packed).map_err(Some)?;
        Ok::<_, Option<Error>>((deposit.machine, deposit.version, deposit.expected, bundle))
    });
    let (machine, version, mut expected, bundle) = match opened.await {
        Ok(Ok(opened)) => opened,
        Ok(Err(Some(error))) => return Err(failure(StatusCode::BAD_REQUEST, error.code, "pacote recusado", None)),
        Ok(Err(None)) | Err(_) => return Err(invalid()),
    };
    let choice = commanding(st, &machine).await?;
    let automatic = expected.keys().all(|entry| entry.contains('/') && is_automatic(entry))
        && bundle.items.keys().all(|item| is_automatic(item))
        && bundle.removed.is_empty();
    if !automatic {
        let message = "o pacote traz algo que só vai com o toque";
        return Err(failure(StatusCode::UNPROCESSABLE_ENTITY, "main_machine_not_automatic", message, Some(&choice)));
    }
    let mut outcomes = BTreeMap::new();
    if snapshot::older(&version, &st.main_machine.version) {
        for entry in FRAGILE.into_iter().filter(|entry| expected.contains_key(*entry)).collect::<Vec<_>>() {
            expected.remove(entry);
            outcomes.insert(entry.to_owned(), Outcome::refused(OLDER));
        }
    }
    if !expected.is_empty() {
        let asked: BTreeSet<Entry> = expected.keys().cloned().collect();
        let applied = apply_entries(st.clone(), bundle, expected, PATIENCE).await;
        // Também na falha: parte pode ter sido gravada antes dela.
        st.main_machine.wake();
        let (applied, _backup) = applied.map_err(|error| {
            let status = if error.code == BUSY { StatusCode::CONFLICT } else { StatusCode::INTERNAL_SERVER_ERROR };
            failure(status, error.code, "a principal não gravou o pacote", Some(&choice))
        })?;
        outcomes.extend(applied.into_iter().filter(|(entry, _)| asked.contains(entry)));
    }
    Ok(json_response(StatusCode::OK, json!({"outcomes": outcomes, "choice": choice})))
}

/// Uma gravação que deu certo no que viaja sozinho acorda a rodada.
pub async fn notice_writes(State(st): State<Arc<AppState>>, request: Request, next: Next) -> Response {
    let writes = !request.method().is_safe() && travels(request.uri().path());
    let response = next.run(request).await;
    // A que falhou no servidor pode ter gravado parte.
    if writes && !response.status().is_client_error() {
        st.main_machine.wake();
    }
    response
}

fn travels(path: &str) -> bool {
    WRITES.iter().any(|known| path.strip_prefix(known).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_travels_by_itself_wakes_the_round() {
        assert!(travels("/api/config") && travels("/api/api-keys/k1/test") && travels("/api/engines"));
        assert!(!travels("/api/config-sync/apply") && !travels("/api/sessions"));
    }
}
