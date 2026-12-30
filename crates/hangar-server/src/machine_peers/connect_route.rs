//! O Connect como caminho a mais das máquinas que já estão no `peers.json`. Corre por evento (Connect
//! ligado aqui, lista da conta lida, máquina gravada pelo dono), nunca por varredura periódica.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{Value, json};

use super::{Error, Service};
use super::network::revoke_device;
use super::store::{Book, is_device_entry};
use crate::connect::peers::{AccountMachine, FormerName, account_machines, account_peer, account_route, on_connect_host};
use crate::connect::state::Linked;
use crate::groups::peers::PeerError;
use crate::routes::AppState;

/// Máquina que falhou ou que disse estar fora do Connect espera isto antes do próximo evento tentar de
/// novo: abrir a tela do Connect não repete a chamada nem enche o diário.
const COOLDOWN: Duration = Duration::from_secs(600);

/// Connect ligado nesta máquina, máquina gravada pelo dono ou a tela que acabou de ler a lista da conta
/// (`machines`). Sem ela, a lista só é lida se houver o que fazer.
pub fn spawn(st: &Arc<AppState>, machines: Option<Vec<AccountMachine>>) {
    tokio::spawn(run(st.clone(), machines, None, None));
}

/// Outra passagem com a vez que um aviso pediu, sem soltá-la no meio: a passagem da tela, com a lista da conta lida
/// antes do aviso, não a toma. A lista é relida: a máquina que avisou pode não estar na que a vez anterior usou.
/// Função à parte: `run` não chama a si mesma, e o `Send` do futuro dela continua dedutível.
fn spawn_again(st: &Arc<AppState>, slot: Slot) {
    let id = slot.0.1.clone();
    tokio::spawn(run(st.clone(), None, Some(id), Some(slot)));
}

/// `only`: só essa entrada do `peers.json` é conferida. `held`: a vez dela, já tomada.
async fn run(st: Arc<AppState>, machines: Option<Vec<AccountMachine>>, only: Option<String>, held: Option<Slot>) {
    let service = match Service::from_state(&st) {
        Ok(service) => service,
        Err(failure) => return report(&st, "", failure.code, "a configuração das máquinas não foi lida"),
    };
    // Sem ligação aqui não há conta para conferir o endereço de lá.
    let Ok(Some(linked)) = st.connect_supervisor.read_linked().await else { return };
    let link = format!("https://{}", linked.host);
    let (store, read_link) = (service.store.clone(), link.clone());
    let mut ids = match tokio::task::spawn_blocking(move || candidates(&store.tolerant(), Some(&read_link))).await {
        Ok(ids) => ids,
        Err(_) => return report(&st, "", "peers_read_failed", "a lista de máquinas não foi lida"),
    };
    ids.retain(|id| only.as_ref().is_none_or(|only| only == id));
    // A vez é tomada antes da leitura da conta: o aviso que chega durante ela acha a vez em curso e pede outra
    // passagem, em vez de perder para esta, que pode ter lido a lista de antes da máquina que avisou.
    let mut held = held;
    let slots: Vec<(String, Slot)> = ids.into_iter()
        .filter_map(|id| held.take().or_else(|| Slot::claim(&service.store.path, &id)).map(|slot| (id, slot))).collect();
    if slots.is_empty() {
        return;
    }
    let machines = match machines {
        Some(machines) => machines,
        None => match account_machines(&linked).await {
            Ok(machines) => machines,
            Err(failure) => {
                report(&st, "", failure.code, "a lista de máquinas da conta não foi lida");
                for (_, slot) in slots {
                    if let Some(again) = slot.end(None) { spawn_again(&st, again); }
                }
                return;
            }
        },
    };
    let (machines, linked) = (Arc::new(machines), Arc::new(linked));
    for (id, slot) in slots {
        let (st, service, machines, linked) = (st.clone(), service.clone(), machines.clone(), linked.clone());
        tokio::spawn(async move {
            let again = match enroll(&service, &id, &linked, &machines).await {
                Ok(Enrolled::Done) => slot.end(None),
                Ok(Enrolled::Absent) => slot.fail(),
                // Sem espera: a vez solta, e a entrada nova passa pelo mesmo caminho de um evento.
                Ok(Enrolled::Changed) => {
                    let again = slot.end(None);
                    spawn(&st, Some(machines.to_vec()));
                    again
                }
                Err((code, detail)) => {
                    let again = slot.fail();
                    tracing::warn!(code = "connect.peer_route_failed", reason = code, peer = %id, "o Connect não virou caminho de '{id}': {detail}");
                    report(&st, &id, code, "o Connect não virou caminho da máquina");
                    again
                }
            };
            if let Some(again) = again { spawn_again(&st, again); }
        });
    }
}

/// Entradas ativas, ainda sem o Connect e sem recusa. Com endereço já no Connect não há caminho a somar.
fn candidates(book: &Book, link: Option<&str>) -> Vec<String> {
    book.into_iter().filter(|(_, entry)| candidate(entry, link)).map(|(id, _)| id.clone()).collect()
}

fn candidate(entry: &Value, link: Option<&str>) -> bool {
    let filled = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    entry.is_object() && entry["enabled"] != false
        && entry["connect_refused"] != true && entry.get("connect_url").is_none() && filled(&entry["token"])
        && entry["base_url"].as_str().is_some_and(|url| !url.is_empty() && !on_connect_host(link, url))
}

/// Máquina e arquivo.
type Key = (PathBuf, String);

fn key(path: &Path, id: &str) -> Key {
    (path.to_path_buf(), id.to_owned())
}

/// Uma emissão por vez (dois eventos juntos emitiriam duas credenciais lá) e a espera depois dela. `again`: um
/// aviso ou gravação chegou com a vez em curso, cuja resposta pode ser de antes dele.
enum State { Running { again: bool }, FailedAt(Instant) }

impl State {
    fn busy(&self, now: Instant) -> bool {
        match self {
            State::Running { .. } => true,
            State::FailedAt(at) => now.saturating_duration_since(*at) < COOLDOWN,
        }
    }
}

fn states() -> MutexGuard<'static, HashMap<Key, State>> {
    static STATES: OnceLock<Mutex<HashMap<Key, State>>> = OnceLock::new();
    STATES.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Em curso ou ainda na espera.
#[cfg(test)]
fn busy(key: &Key, now: Instant) -> bool {
    states().get(key).is_some_and(|state| state.busy(now))
}

/// O dono gravou a máquina ou ela avisou que ligou o Connect: a espera anterior não vale. A vez em curso segue,
/// e outra passagem roda quando ela acabar, sem a espera que a resposta dela deixaria.
pub fn forget_failure(path: &Path, id: &str) {
    let (mut states, key) = (states(), key(path, id));
    match states.get_mut(&key) {
        Some(State::Running { again }) => *again = true,
        Some(State::FailedAt(_)) => { states.remove(&key); }
        None => {}
    }
}

/// A vez de uma máquina; sair sem `end` (tarefa cancelada) a solta sem espera.
struct Slot(Key);

impl Slot {
    /// Sob a trava: dois eventos juntos não tomam a mesma vez, e a que está na espera não é dada.
    fn claim(path: &Path, id: &str) -> Option<Self> {
        let (mut states, key) = (states(), key(path, id));
        if states.get(&key).is_some_and(|state| state.busy(Instant::now())) {
            return None;
        }
        states.insert(key.clone(), State::Running { again: false });
        Some(Self(key))
    }

    /// A máquina espera o `COOLDOWN` a partir de agora; devolve o mesmo que `end`.
    fn fail(self) -> Option<Self> {
        self.end(Some(Instant::now()))
    }

    /// `failed_at`: a máquina espera o `COOLDOWN` a partir dali. Outra passagem pedida durante esta leva a vez
    /// sem espera e sem soltá-la: é a devolvida.
    fn end(mut self, failed_at: Option<Instant>) -> Option<Self> {
        // Sem o id, o `Drop` que vem depois de soltar a trava não apaga a vez que outra passagem já tomou.
        let id = std::mem::take(&mut self.0);
        let mut states = states();
        if let Some(State::Running { again }) = states.get_mut(&id) && *again {
            *again = false;
            return Some(Self(id));
        }
        match failed_at {
            Some(at) => { states.insert(id, State::FailedAt(at)); }
            None => if matches!(states.get(&id), Some(State::Running { .. })) { states.remove(&id); },
        }
        None
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut states = states();
        if matches!(states.get(&self.0), Some(State::Running { .. })) {
            states.remove(&self.0);
        }
    }
}

type Failure = (&'static str, String);

/// Fim sem falha da vez de uma máquina.
enum Enrolled {
    /// Caminho gravado, ou a entrada já não precisa dele.
    Done,
    /// Lá não está no Connect: não é falha, mas espera como uma, senão cada tela e gravação perguntaria de novo.
    Absent,
    /// O dono trocou a entrada durante a emissão: o evento dele achou a vez ocupada, então a vez seguinte é desta.
    Changed,
}

async fn enroll(service: &Service, id: &str, linked: &Linked, machines: &[AccountMachine]) -> Result<Enrolled, Failure> {
    // Relida dentro da vez desta máquina: outro evento pode ter acabado de gravar o caminho ou a recusa.
    let (store, key) = (service.store.clone(), id.to_owned());
    let entry = match tokio::task::spawn_blocking(move || store.tolerant().get(&key).cloned()).await {
        Ok(entry) => entry.unwrap_or_default(),
        Err(_) => return Err(("peers_read_failed", "a entrada da máquina não foi lida".to_owned())),
    };
    if !candidate(&entry, Some(&format!("https://{}", linked.host))) {
        return Ok(Enrolled::Done);
    }
    let (Some(base), Some(owner)) = (entry["base_url"].as_str(), entry["token"].as_str()) else { return Ok(Enrolled::Done) };
    let (base, owner) = (base.trim_end_matches('/').to_owned(), owner.to_owned());
    let failed = |e: PeerError| (code_of(&e), e.text(id));
    // Pelo endereço salvo e sem redirect (`pairs::call`): as duas chamadas levam a senha do dono.
    let call = |method: Method, path: &'static str, body: Option<Value>| {
        let (base, owner) = (base.clone(), owner.clone());
        async move { crate::share::pairs::call(&base, Some(&owner), method, path, body.as_ref()).await.map(|(_, value)| value.unwrap_or_default()) }
    };
    let in_account = machines.iter().find(|machine| machine.machine_id == id && machine.online);
    // Com a marca, quem escolheu o endereço foi um aparelho: o que ele responde não vale, e só a conta diz quem é a máquina.
    let state = if is_device_entry(&entry) { None } else {
        match call(Method::GET, "/api/connect", None).await {
            Ok(state) => Some(state),
            // Endereço de outra rede: a conta ainda alcança a máquina.
            Err(PeerError::Transport(_)) if in_account.is_some() => None,
            Err(error) => return Err(failed(error)),
        }
    };
    let through_account = state.is_none();
    let (url, token, device) = match state {
        None => {
            // Sem identificador esta máquina não tem como ser reconhecida lá.
            let Some(machine) = in_account.filter(|_| !service.identity().is_empty()) else { return Ok(Enrolled::Absent) };
            let route = account_route(linked, machine, id, &service.identity()).await.map_err(|failure| (failure.code, failure.msg))?;
            (route.url, route.token, route.device)
        }
        Some(state) => {
            let Some(host) = state["host"].as_str().filter(|host| !host.is_empty()) else { return Ok(Enrolled::Absent) };
            // O endereço gravado é o da lista da conta, nunca o que a outra máquina disse.
            let Some(machine) = machines.iter().find(|machine| machine.host.eq_ignore_ascii_case(host)) else {
                return Err(("connect_peer_host_outside_account", format!("'{id}' diz estar no Connect em {host}, que não é desta conta")));
            };
            let body = json!({"device_name": format!("máquina {}", service.identity())});
            let issued = call(Method::POST, "/api/connect/devices/self", Some(body)).await.map_err(failed)?;
            let (Some(device), Some(token)) = (issued["device_id"].as_str(), issued["token"].as_str()) else {
                return Err(("connect_peer_invalid_reply", format!("'{id}' não devolveu a credencial de aparelho")));
            };
            (format!("https://{}", machine.host), token.to_owned(), device.to_owned())
        }
    };
    let (store, key, device_id, saved_token, saved_url) = (service.store.clone(), id.to_owned(), device.clone(), token.clone(), url.clone());
    let issued_by = (base.clone(), owner.clone());
    let saved = tokio::task::spawn_blocking(move || store.set_connect_route(&key, (&issued_by.0, &issued_by.1), &saved_url, &saved_token, &device_id)).await;
    let failure = match saved {
        Ok(Ok(previous)) => {
            // Caminho que já estava lá foi substituído: o aparelho dele se revoga pelo próprio Connect.
            if let Some(old) = previous {
                super::network::revoke_old_route(old).await;
            }
            return Ok(Enrolled::Done);
        }
        Ok(Err(e)) => (e.code, e.msg),
        Err(_) => ("peers_response_failed", "a gravação foi interrompida".to_owned()),
    };
    // Sem gravar aqui (entrada apagada, trocada ou recusada no meio), a credencial emitida lá ficaria valendo sem
    // dono. O endereço e as duas credenciais já estão à mão: a entrada pode nem existir mais. A que veio da conta sai só por
    // ela mesma: o endereço salvo não abre ou foi um aparelho que escreveu.
    revoke_device(id, Some((base, owner)).filter(|_| !through_account), Some((url, token)), &device).await;
    if failure.0 == "peers_entry_changed" {
        tracing::info!(code = "connect.peer_route_entry_changed", peer = id, "a entrada mudou durante a emissão: o aparelho emitido foi revogado e a entrada nova é lida de novo");
        return Ok(Enrolled::Changed);
    }
    Err(failure)
}

/// Refaz pela conta a ligação com `id`, que guarda o nome antigo desta máquina ou recusou (`refused`) a credencial tirada com ele.
pub fn relink(st: &Arc<AppState>, id: &str, refused: bool) {
    tokio::spawn(relink_peer(st.clone(), id.to_owned(), refused));
}

async fn relink_peer(st: Arc<AppState>, id: String, refused: bool) {
    let store = match Service::from_state(&st) {
        Ok(service) => service.store,
        Err(failure) => return report(&st, &id, failure.code, "a configuração das máquinas não foi lida"),
    };
    let Ok(Some(linked)) = st.connect_supervisor.read_linked().await else { return };
    let (book, key) = (store.clone(), id.clone());
    let Ok(Some(entry)) = tokio::task::spawn_blocking(move || book.tolerant().get(&key).cloned()).await else { return };
    let (Some(machine), Some(token)) = (account_peer(&linked, &entry), entry["token"].as_str()) else { return };
    let linker = crate::connect::routes::peer_linker(&st, linked, store.clone(), Some((id.clone(), token.to_owned())), true).await;
    let issued = st.connect_devices.list().into_iter().find(|row| entry["connect_return_device"] == row.device_id.as_str()).map(|row| row.created_at);
    if refused && !issued.zip(linker.former.as_ref()).is_some_and(|(at, former)| former.covers(at)) { return; }
    // Sem identificador a outra máquina não tem onde guardar a credencial de volta.
    if st.current_server_id().is_empty() { return; }
    let Some(slot) = Slot::claim(&store.path, &id) else { return };
    // Já em curso, pedida na tela.
    let Some(link) = linker.run(machine) else { return };
    let Ok(outcome) = link.await else { return };
    match outcome {
        Ok(_) => tracing::info!(code = "connect.peer_relinked", peer = %id, "a ligação com '{id}' foi refeita pela conta"),
        Err(failure) => {
            tracing::warn!(code = "connect.peer_relink_failed", reason = failure.code, peer = %id, "a ligação com '{id}' não foi refeita: {}", failure.msg);
            report(&st, &id, failure.code, "a ligação com a máquina não foi refeita pela conta");
            drop(slot.fail());
        }
    }
}

/// C5: outra máquina avisa que o Connect dela ficou pronto. A chave do `peers.json` é o id da máquina; só a entrada
/// dela roda, sem a espera de uma falha anterior, que era de quando lá ainda não havia Connect.
pub async fn linked_notice(st: &Arc<AppState>, service: &Service, body: &Value) -> Result<Value, Error> {
    let Some(id) = body["server_id"].as_str().filter(|id| !id.is_empty()) else {
        return Err(Error { status: 400, code: "peers_server_id_obrigatorio", msg: "server_id obrigatório".into() });
    };
    let (store, key) = (service.store.clone(), id.to_owned());
    let known = tokio::task::spawn_blocking(move || store.read().map(|book| book.contains_key(&key))).await.map_err(|_| Error::unavailable())??;
    if !known {
        return Err(Error::missing(format!("a máquina '{id}' não está no peers.json")));
    }
    forget_failure(&service.store.path, id);
    tokio::spawn(run(st.clone(), None, Some(id.to_owned()), None));
    Ok(json!({"ok": true}))
}

/// C5 de quem avisa: o Connect desta máquina acabou de ficar pronto, e cada máquina salva soma o caminho até aqui sem
/// esperar um evento de lá. Pelo endereço salvo e sem redirect (`pairs::call`): a chamada leva a senha de lá.
pub fn announce_linked(st: &Arc<AppState>) {
    tokio::spawn(announce(st.clone()));
}

async fn announce(st: Arc<AppState>) {
    let service = match Service::from_state(&st) {
        Ok(service) => service,
        Err(failure) => return report(&st, "", failure.code, "a configuração das máquinas não foi lida"),
    };
    let id = service.identity();
    if id.is_empty() {
        tracing::info!(code = "connect.peer_notice_skipped", "sem CP_SERVER_ID: as outras máquinas não acham esta no peers.json delas");
        return;
    }
    let store = service.store.clone();
    let Ok(book) = tokio::task::spawn_blocking(move || store.tolerant()).await else {
        return report(&st, "", "peers_read_failed", "a lista de máquinas não foi lida");
    };
    let body = json!({"server_id": id});
    let linked = st.connect_supervisor.read_linked().await.ok().flatten();
    let former = st.connect_supervisor.previous_name().await.zip(linked.as_ref()).and_then(|(previous, linked)| FormerName::of(linked, &previous));
    let filled = |value: &Value| value.as_str().filter(|text| !text.is_empty()).map(str::to_owned);
    for (peer, entry) in &book {
        if !entry.is_object() || entry["enabled"] == false { continue }
        let (Some(base), Some(token)) = (filled(&entry["base_url"]), filled(&entry["token"])) else { continue };
        let former = former.clone().filter(|_| linked.as_ref().is_some_and(|linked| account_peer(linked, entry).is_some()));
        let (st, id, peer, body) = (st.clone(), id.clone(), peer.clone(), body.clone());
        tokio::spawn(async move {
            let base = base.trim_end_matches('/');
            let told = crate::share::pairs::call(base, Some(&token), Method::POST, "/api/peers/connect-linked", Some(&body)).await;
            if let Some(former) = former {
                let refused = matches!(told, Err(PeerError::Refused { status: 401, .. }));
                let old = match &told {
                    Err(_) => refused,
                    Ok(_) => crate::share::pairs::call(base, Some(&token), Method::GET, "/api/peers", None).await.ok().and_then(|(_, rows)| rows)
                        .is_some_and(|rows| rows.as_array().into_iter().flatten().any(|row| row["id"] == id.as_str() && former.held_by(row))),
                };
                if old { relink(&st, &peer, refused); }
            }
            if let Err(e) = told {
                tracing::warn!(code = "connect.peer_notice_failed", reason = code_of(&e), peer = %peer, "'{peer}' não soube do Connect daqui: {}", e.text(&peer));
            }
        });
    }
}

fn code_of(error: &PeerError) -> &'static str {
    match error {
        PeerError::Transport(_) => "connect_peer_unreachable",
        PeerError::Refused { status: 401, .. } => "connect_peer_password_refused",
        // Sem a rota: Hangar de lá anterior ao Connect.
        PeerError::Refused { status: 404, .. } => "connect_peer_old_version",
        _ => "connect_peer_refused",
    }
}

fn report(st: &AppState, peer: &str, code: &str, reason: &'static str) {
    st.diag.report_with("connect.peer_route_failed", "", code, reason, json!({"peer": peer}));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(value: Value) -> Book {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers.json");
        std::fs::write(&path, value.to_string()).unwrap();
        super::super::store::Store::new(path).read().unwrap()
    }

    #[test]
    fn only_saved_entries_without_a_route_are_candidates() {
        let peers = book(json!({
            "tailscale": {"base_url": "https://note.tail.ts.net", "token": "senha"},
            "off": {"base_url": "https://off.tail.ts.net", "token": "senha", "enabled": false},
            "device": {"base_url": "https://b.acme.hangar.dev.br", "token": "aparelho", "connect": true},
            "device_on_lan": {"base_url": "http://192.168.0.7:8765", "token": "senha", "connect": true},
            "owner_on_connect": {"base_url": "https://c.acme.hangar.dev.br", "token": "senha"},
            "routed": {"base_url": "https://r.tail.ts.net", "token": "senha", "connect_url": "https://r.acme.hangar.dev.br",
                "connect_token": "aparelho", "connect_device": "abc"},
            "refused": {"base_url": "https://x.tail.ts.net", "token": "senha", "connect_refused": true},
            "app": {"app": {"nome": "celular"}},
        }));
        assert_eq!(candidates(&peers, Some("https://a.acme.hangar.dev.br")), vec!["device_on_lan".to_owned(), "tailscale".to_owned()]);
    }

    /// `/api/peers` diz o caminho só da máquina que já atendeu uma chamada de verdade.
    #[tokio::test]
    async fn the_peer_list_shows_the_route_of_the_last_answered_call() {
        let app = axum::Router::new().route("/x", axum::routing::any(|| async { "{}" }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let connect = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers.json");
        std::fs::write(&path, json!({
            "note": {"base_url": format!("http://{closed}"), "token": "senha", "connect_url": format!("http://{connect}"),
                "connect_token": "aparelho", "connect_device": "abc"},
            "casa": {"base_url": "http://100.64.0.9:8765", "token": "senha"},
        }).to_string()).unwrap();
        use crate::groups::peers::{PeerBook, PeerClient};
        let peers = PeerClient::new(PeerBook::new(Some(path.clone()))).with_connect_route();
        peers.call("note", Method::GET, "/x", None).await.unwrap();
        let mut rows = super::super::store::Store::new(path).list();
        super::super::with_routes(&peers, &mut rows);
        assert_eq!(rows[0]["id"], "casa");
        assert!(rows[0].get("route").is_none(), "sem chamada desde a subida, o caminho fica de fora");
        assert_eq!(rows[1]["route"], "connect");
        assert!(rows[1].get("connect_token").is_none() && !rows.to_string().contains("aparelho"), "a credencial não sai na lista");
    }

    /// Máquina que falhou (ou disse estar fora do Connect) fica 10 min sem nova tentativa, salvo o dono gravá-la de novo.
    #[test]
    fn a_failed_machine_waits_the_cooldown_unless_the_owner_saves_it() {
        let path = Path::new("/tmp/peers-cooldown-test.json");
        let note = key(path, "note");
        let failed_at = Instant::now();
        assert!(!busy(&note, failed_at));
        Slot::claim(path, "note").unwrap().end(Some(failed_at));
        assert!(busy(&note, failed_at + Duration::from_secs(60)));
        assert!(Slot::claim(path, "note").is_none(), "na espera, a vez não é dada");
        assert!(!busy(&note, failed_at + COOLDOWN + Duration::from_secs(1)));
        assert!(!busy(&key(path, "outra"), failed_at));
        forget_failure(path, "note");
        assert!(!busy(&note, failed_at));
        Slot::claim(path, "note").unwrap().end(None);
        assert!(!busy(&note, Instant::now()), "a vez que terminou bem não deixa espera");
    }

    /// Servidor com o Connect ligado e `note` e `casa` no `peers.json`, as duas e a conta no dublê em `addr`.
    fn linked_machine(home: &Path, addr: std::net::SocketAddr) -> Arc<AppState> {
        use base64::Engine as _;
        let config = home.join(".hangar/config");
        std::fs::create_dir_all(&config).unwrap();
        // Sem o `.env` no lugar novo e sem máquina migrada, o serviço não acha onde ler a configuração.
        std::fs::write(config.join(".env"), "").unwrap();
        std::fs::write(config.join("peers.json"), json!({
            "note": {"base_url": format!("http://{addr}"), "token": "senha-note"},
            "casa": {"base_url": format!("http://{addr}"), "token": "senha-casa"},
        }).to_string()).unwrap();
        let mut app = AppState::new(crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(),
            auth_token: "dono".into(), log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") });
        let home_text = home.to_string_lossy().into_owned();
        app.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home_text.clone()), ("USERPROFILE".into(), home_text)].into()));
        let connect_dir = home.join("connect");
        let linked = hangar_connect::state::Linked {
            service_url: format!("http://{addr}"), account: "ana".into(), machine_id: "pc1".into(),
            machine_key: "chave-de-maquina-de-teste".into(), host: "pc1.ana.hangar.dev.br".into(),
            guest_host: "pc1--guest.ana.hangar.dev.br".into(), preview_host: "pc1--preview.ana.hangar.dev.br".into(),
            hook_host: None, frps_addr: "frps.hangar.dev.br:443".into(), frps_token: "token-do-frps-de-teste".into(),
            service_public_key: base64::engine::general_purpose::STANDARD.encode([7u8; 32]),
            guest_published: false, preview_published: false, hook_published: false,
        };
        hangar_connect::state::write(&connect_dir, &linked).unwrap();
        let devices = Arc::new(crate::connect::devices::Store::new(connect_dir.clone(), None));
        app.connect_supervisor = Arc::new(crate::connect::supervisor::Supervisor::new(connect_dir, home.join("logs"), devices, 0));
        Arc::new(app)
    }

    /// O dublê da conta: a lista tem só `note`.
    fn account_machines_route() -> axum::Router {
        use axum::http::StatusCode;
        use crate::session_write::json_response;
        axum::Router::new().route("/v1/machines", axum::routing::get(|| async { json_response(StatusCode::OK,
            json!([{"machine_id": "note", "name": "note", "host": "note.ana.hangar.dev.br", "online": true}])) }))
    }

    async fn notice(st: &Arc<AppState>, server_id: &str) -> axum::http::StatusCode {
        use axum::extract::{ConnectInfo, State};
        let req = axum::http::Request::builder().method("POST").uri("/api/peers/connect-linked")
            .header("x-forwarded-for", "198.51.100.77").header("authorization", "Bearer dono")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(json!({"server_id": server_id}).to_string())).unwrap();
        super::super::handle(State(st.clone()), ConnectInfo("127.0.0.1:5000".parse().unwrap()), req).await.status()
    }

    /// C5: o aviso de uma máquina que ligou o Connect roda o caminho só para ela, mesmo na espera de uma falha
    /// anterior; quem não está no `peers.json` leva 404.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_connect_linked_notice_runs_the_route_for_that_machine_even_in_the_cooldown() {
        use axum::http::{HeaderMap, StatusCode};
        use crate::session_write::json_response;
        // O serviço da conta e as duas máquinas no mesmo dublê: cada `GET /api/connect` leva a senha da entrada que o pediu.
        let (asked_tx, mut asked) = tokio::sync::mpsc::unbounded_channel::<String>();
        let app = account_machines_route()
            .route("/api/connect", axum::routing::get(move |headers: HeaderMap| {
                let bearer = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
                let _ = asked_tx.send(bearer);
                async { json_response(StatusCode::OK, json!({"host": null})) }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let home = tempfile::tempdir().unwrap();
        let st = linked_machine(home.path(), addr);
        let path = Service::from_state(&st).unwrap().store.path;
        Slot::claim(&path, "note").unwrap().fail();
        assert!(Slot::claim(&path, "note").is_none(), "a máquina está na espera de uma falha");
        assert_eq!(notice(&st, "outra").await, StatusCode::NOT_FOUND, "máquina fora do peers.json");
        assert_eq!(notice(&st, "note").await, StatusCode::OK);
        let bearer = tokio::time::timeout(Duration::from_secs(10), asked.recv()).await.expect("o aviso não chamou a máquina").unwrap();
        server.abort();
        assert_eq!(bearer, "Bearer senha-note", "só a máquina que avisou");
    }

    /// O aviso que chega com a vez em curso não se perde: a resposta dela, que pode ser de antes do aviso, não deixa
    /// a espera de 10 min, e outra passagem roda quando ela acaba.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_notice_during_a_pass_runs_another_pass_after_it() {
        use axum::http::StatusCode;
        use crate::session_write::json_response;
        let (asked_tx, mut asked) = tokio::sync::mpsc::unbounded_channel::<()>();
        // A primeira resposta só sai depois do aviso, e diz o que valia antes dele: fora do Connect.
        let release = Arc::new(tokio::sync::Notify::new());
        let (held, first) = (release.clone(), Arc::new(std::sync::atomic::AtomicBool::new(true)));
        let app = account_machines_route()
            .route("/api/connect", axum::routing::get(move || {
                let _ = asked_tx.send(());
                let (held, first) = (held.clone(), first.swap(false, std::sync::atomic::Ordering::SeqCst));
                async move {
                    if first { held.notified().await; }
                    json_response(StatusCode::OK, json!({"host": null}))
                }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let home = tempfile::tempdir().unwrap();
        let st = linked_machine(home.path(), addr);
        let patience = Duration::from_secs(10);

        tokio::spawn(run(st.clone(), None, Some("note".to_owned()), None));
        tokio::time::timeout(patience, asked.recv()).await.expect("a primeira passagem não chamou a máquina").unwrap();
        assert_eq!(notice(&st, "note").await, StatusCode::OK);
        release.notify_one();
        tokio::time::timeout(patience, asked.recv()).await.expect("o aviso no meio da vez não rodou outra passagem").unwrap();
        server.abort();
    }

    /// O aviso que chega enquanto a passagem lê a lista da conta não se perde: a lista lida pode ser de antes da máquina
    /// que avisou entrar na conta, e a passagem seguinte relê a lista e soma o caminho.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_notice_during_the_account_read_runs_another_pass_with_the_new_list() {
        use axum::http::StatusCode;
        use crate::session_write::json_response;
        let (account_tx, mut account_asked) = tokio::sync::mpsc::unbounded_channel::<()>();
        let (enroll_tx, mut enrolled) = tokio::sync::mpsc::unbounded_channel::<()>();
        // A primeira leitura da conta espera o aviso e responde a lista de antes, sem `note`; as outras só saem depois
        // de a primeira passagem perguntar a `note`, com ela na lista.
        let (release_tx, release) = tokio::sync::watch::channel(false);
        let (asked_note_tx, asked_note) = tokio::sync::watch::channel(false);
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let app = axum::Router::new()
            .route("/v1/machines", axum::routing::get(move || {
                let _ = account_tx.send(());
                let first = reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
                let (mut release, mut asked_note) = (release.clone(), asked_note.clone());
                async move {
                    if first {
                        let _ = release.wait_for(|open| *open).await;
                        return json_response(StatusCode::OK, json!([]));
                    }
                    let _ = asked_note.wait_for(|asked| *asked).await;
                    json_response(StatusCode::OK,
                        json!([{"machine_id": "note", "name": "note", "host": "note.ana.hangar.dev.br", "online": true}]))
                }
            }))
            .route("/api/connect", axum::routing::get(move || {
                asked_note_tx.send_replace(true);
                async { json_response(StatusCode::OK, json!({"host": "note.ana.hangar.dev.br"})) }
            }))
            .route("/api/connect/devices/self", axum::routing::post(move || {
                let _ = enroll_tx.send(());
                async { json_response(StatusCode::OK, json!({"device_id": "aparelho1", "token": "credencial-1"})) }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let home = tempfile::tempdir().unwrap();
        let st = linked_machine(home.path(), addr);
        let patience = Duration::from_secs(10);

        tokio::spawn(run(st.clone(), None, Some("note".to_owned()), None));
        tokio::time::timeout(patience, account_asked.recv()).await.expect("a passagem não leu a conta").unwrap();
        assert_eq!(notice(&st, "note").await, StatusCode::OK);
        release_tx.send_replace(true);
        tokio::time::timeout(patience, enrolled.recv()).await.expect("o aviso durante a leitura da conta se perdeu").unwrap();
        let path = Service::from_state(&st).unwrap().store.path;
        let route = tokio::time::timeout(patience, until_route(&path, "note")).await.expect("a credencial emitida não virou caminho gravado");
        assert_eq!(route, "https://note.ana.hangar.dev.br");
        server.abort();
    }

    /// O caminho do Connect gravado para `id`; quem chama põe o prazo.
    async fn until_route(path: &Path, id: &str) -> String {
        loop {
            let book = super::super::store::Store::new(path.to_path_buf()).tolerant();
            if let Some(url) = book.get(id).and_then(|entry| entry["connect_url"].as_str()) {
                return url.to_owned();
            }
            tokio::task::yield_now().await;
        }
    }

    /// A vez passa à passagem pedida pelo aviso sem soltar: a passagem da tela, com a lista da conta de antes do aviso,
    /// não a toma no meio e não deixa a espera do `COOLDOWN` no lugar da rota.
    #[test]
    fn a_notice_during_a_pass_asks_for_another_without_the_cooldown() {
        let path = Path::new("/tmp/peers-again-test.json");
        let slot = Slot::claim(path, "note").unwrap();
        forget_failure(path, "note");
        let again = slot.fail().expect("o aviso no meio pede outra passagem");
        assert!(Slot::claim(path, "note").is_none(), "outra passagem tomou a vez entre o fim desta e a pedida pelo aviso");
        assert!(again.fail().is_none(), "sem aviso, a falha não pede outra passagem");
        assert!(Slot::claim(path, "note").is_none(), "e deixa a espera");
    }

    #[test]
    fn a_second_claim_waits_for_the_first_to_end() {
        let path = Path::new("/tmp/peers-slot-test.json");
        let first = Slot::claim(path, "note").unwrap();
        assert!(Slot::claim(path, "note").is_none());
        forget_failure(path, "note");
        assert!(Slot::claim(path, "note").is_none(), "gravar a máquina não solta a vez em curso");
        assert!(Slot::claim(path, "outra").is_some());
        drop(first);
        assert!(Slot::claim(path, "note").is_some());
    }
}
