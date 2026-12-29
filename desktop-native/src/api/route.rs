//! Rota até cada servidor, como o `rota.ts` do web: o endereço da rede local quando ele responde como a MESMA máquina,
//! senão o Connect, e o salvo quando os dois falham. O salvo continua sendo a identidade (`Api::identity`); só o
//! caminho da rede muda.
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};
use reqwest::Client;
use serde_json::{Value, json};
use url::Url;
use super::Api;

// Rede local responde em poucos ms; fora dela o IP não existe ou é outra máquina.
const LAN_TIMEOUT: Duration = Duration::from_millis(800);
const SAVED_TIMEOUT: Duration = Duration::from_secs(4);
/// Quanto um caminho mudo (o Connect, ou o salvo na primeira vez) ainda segura a decisão.
const CONNECT_GRACE: Duration = Duration::from_millis(1500);
/// Na volta da suspensão a rede ainda acorda: a prova do Connect sem resposta ganha uma segunda tentativa, logo depois.
const CONNECT_RETRY: Duration = Duration::from_secs(1);
/// Com Connect, o endereço salvo de fora da rede local só começa depois disso sem resposta do Connect.
const CONNECT_HEAD_START: Duration = Duration::from_secs(2);
const ENROLL_TIMEOUT: Duration = Duration::from_secs(15);

/// O endereço da rede local que o servidor informou e o nome com que ele se apresentou. `url` vazio: sem acesso local.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Lan { pub url: String, pub id: String }

/// O endereço do Connect da máquina e a credencial de aparelho que ela emitiu para este app. A credencial só vai a
/// pedidos para esse endereço; os outros caminhos seguem com a senha do dono.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConnectRoute { pub url: String, pub id: String, pub device_id: String, pub token: String }

/// O que a decisão aprendeu e quem guarda a entrada precisa gravar.
pub enum Learned {
    Lan(Lan),
    Connect(ConnectRoute),
    /// 401 pelo Connect: o dono revogou a credencial, que não é pedida de novo sozinha.
    ConnectRefused,
    /// Rota decidida: a tela que diz o caminho redesenha.
    Route,
}

/// Por onde a chamada sai, para a tela dizer o caminho em uso.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteKind { Here, Local, Tailscale, Saved, Connect }

/// O caminho que este app usa até a máquina. `None`: ainda não decidido (conectando de novo).
pub fn route_kind(address: &str) -> Option<RouteKind> {
    let key = key(address)?;
    with(|t| t.get(&key)?.route.as_ref().map(|(_, kind)| *kind))
}

/// Há caminho até a porta do dono; o Connect e o convidado recusam o bilhete de página.
#[cfg(test)]
pub fn reaches_owner_port(address: &str) -> bool { key(address).and_then(|key| owner_base(&key)).is_some() }

/// Há caminho até a porta do dono, ou pode haver: rota no Connect com o salvo ainda não perguntado (`reach_owner`).
pub fn may_reach_owner_port(address: &str) -> bool {
    let Some(key) = key(address) else { return false };
    owner_base(&key).is_some() || with(|t| t.get(&key).is_some_and(|known| owner_unasked(known) && Url::parse(&key)
        .is_ok_and(|saved| owner_port(&saved, kind_of(known, &saved), known.invite))))
}

/// Base para o que o Connect recusa (bilhete de página, segredos do dono); sem caminho até a porta do dono, a rota em uso.
pub(super) fn owner_route(api: &Api) -> Url { owner_base(&api.identity()).unwrap_or_else(|| api.route()) }

/// A porta do dono confirmada agora (rota em uso ou salvo que respondeu); `None` sem caminho até ela.
pub(super) fn owner_port_base(api: &Api) -> Option<Url> { owner_base(&api.identity()) }

fn owner_unasked(known: &Known) -> bool {
    !known.invite && !known.saved_tried && !known.saved_answered && matches!(known.route, Some((_, RouteKind::Connect)))
}

/// Rota no Connect e salvo ainda não perguntado desde a decisão: pergunta a ele agora, uma vez por decisão. Respondendo,
/// o que o Connect recusa sai por ele (`owner_route`); calado, a recusa aparece como antes.
pub async fn reach_owner(api: &Api) {
    let identity = api.identity();
    let Some(gate) = with(|t| t.get(&identity).map(|known| known.owner_gate.clone())) else { return };
    let _turn = gate.lock().await;
    if with(|t| t.get(&identity).is_some_and(owner_unasked)) { learn(api).await; }
}

/// `reach_owner` sem esperar: o pedido segue pelo Connect e os seguintes já podem sair pela porta do dono.
pub(super) fn reach_owner_later(api: &Api) {
    if !with(|t| t.get(&api.identity()).is_some_and(owner_unasked)) { return; }
    let api = api.clone();
    tokio::spawn(async move { reach_owner(&api).await });
}

/// A rota em uso ou, com ela no Connect, o endereço salvo que respondeu desde a última decisão.
fn owner_base(identity: &str) -> Option<Url> {
    with(|t| {
        let known = t.get(identity)?;
        let (route, kind) = known.route.as_ref()?;
        if owner_port(route, *kind, known.invite) { return Some(route.clone()); }
        if *kind != RouteKind::Connect || !known.saved_answered { return None; }
        let saved = Url::parse(identity).ok()?;
        owner_port(&saved, kind_of(known, &saved), known.invite).then_some(saved)
    })
}

// 8766 é o convidado, 8443 o Funnel dele, 8768 o Connect; `*.hangar.dev.br` é sempre Connect ou convidado.
fn owner_port(route: &Url, kind: RouteKind, invite: bool) -> bool {
    let other_port = matches!(route.port_or_known_default(), Some(8766 | 8768 | 8443))
        || route.host_str().is_some_and(|host| host.to_ascii_lowercase().ends_with(".hangar.dev.br"));
    !invite && kind != RouteKind::Connect && !other_port
}

/// Nome da tailnet ou faixa 100.64.0.0/10: costuma depender do Tailscale ligado neste aparelho.
pub(crate) fn tailscale_host(base: &str) -> Option<String> {
    let url = Url::parse(base).ok()?;
    let tailscale = match url.host()? {
        url::Host::Domain(name) => name.ends_with(".ts.net"),
        url::Host::Ipv4(ip) => ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]),
        url::Host::Ipv6(_) => false,
    };
    tailscale.then(|| url.host_str().unwrap_or_default().to_owned())
}

/// O que abre a conta inteira pode ir a este endereço: cifrado, dentro deste computador ou pela tailnet.
pub(super) fn private_url(url: &Url) -> bool { url.scheme() == "https" || super::is_loopback(url) || tailscale_host(url.as_str()).is_some() }

fn kind_of(known: &Known, route: &Url) -> RouteKind {
    match route.host() {
        Some(url::Host::Ipv4(ip)) if ip.is_loopback() => RouteKind::Here,
        Some(url::Host::Ipv6(ip)) if ip.is_loopback() => RouteKind::Here,
        Some(url::Host::Domain(name)) if name.eq_ignore_ascii_case("localhost") => RouteKind::Here,
        _ if known.lan.as_ref().and_then(lan_url).as_ref() == Some(route) => RouteKind::Local,
        _ if known.connect_origins.contains(&route.origin()) => RouteKind::Connect,
        _ if tailscale_host(route.as_str()).is_some() => RouteKind::Tailscale,
        _ => RouteKind::Saved,
    }
}

/// A credencial de aparelho do Connect desta máquina.
#[derive(Default)]
enum ConnectState {
    #[default]
    Idle,
    /// Pedido de credencial em curso.
    Enrolling,
    /// Credencial em uso. A origem fica lida porque `credential` a compara em todo pedido.
    Active(ConnectRoute, Client, url::Origin),
    /// 401 pelo Connect: o dono revogou a credencial. Só a edição do dono (`reset_refused`) tira daqui.
    Refused,
}

#[derive(Default)]
struct Known {
    invite: bool,
    /// Entrada guardada pelo app (`seed`): só ela recebe o diário das falhas.
    seeded: bool,
    lan: Option<Lan>,
    /// O caminho vai junto porque a tela o lê a cada quadro.
    route: Option<(Url, RouteKind)>,
    /// O endereço salvo respondeu desde a última decisão, mesmo que outro caminho esteja em uso.
    saved_answered: bool,
    /// O endereço salvo já foi perguntado desde a última decisão.
    saved_tried: bool,
    /// Conta as decisões desfeitas: a resposta do salvo pedida antes de uma delas não vale para a seguinte.
    decision: u64,
    /// Uma pergunta ao salvo por vez quando o que o Connect recusa precisa dele (`reach_owner`).
    owner_gate: Arc<tokio::sync::Mutex<()>>,
    deciding: Arc<tokio::sync::Mutex<()>>,
    connect: ConnectState,
    /// Todo endereço do Connect que esta máquina já teve: a senha do dono nunca vai a eles, nem depois da recusa.
    connect_origins: Vec<url::Origin>,
    /// Id da máquina com que o `/api/alcance` já foi lido nesta execução: ele varre o alcance inteiro no servidor.
    connect_checked: Option<String>,
    /// Avisa a lista e as conversas da máquina que a rota vai ser decidida de novo.
    rerouted: tokio::sync::watch::Sender<u64>,
    /// O último `host` do evento `connect`: `None` antes do primeiro, `Some(None)` com o túnel fora.
    connect_host: Option<Option<String>>,
    /// O evento `connect` pediu a credencial: guardada, ela decide a rota de novo.
    reroute_on_store: bool,
}

impl Known {
    /// A próxima conexão decide a rota de novo, sem o que o salvo respondeu antes.
    fn reset_route(&mut self) {
        (self.route, self.saved_answered, self.saved_tried) = (None, false, false);
        self.decision = self.decision.wrapping_add(1);
    }
}

/// Quem leva a credencial a uma URL da máquina.
pub(super) enum Credential {
    Owner,
    /// Cliente e token da credencial de aparelho.
    Device(Client, String),
    /// Endereço do Connect sem credencial de aparelho: o pedido falha no app, sem sair.
    Blocked,
}

/// Escolha da credencial para `url` na máquina `identity`, a mesma para HTTP (`Authed`) e socket (`socket_token`).
pub(super) fn credential(identity: &str, url: &Url) -> Credential {
    let origin = url.origin();
    with(|t| {
        let Some(known) = t.get(identity) else { return Credential::Owner };
        match &known.connect {
            ConnectState::Active(c, client, own) if *own == origin => Credential::Device(client.clone(), c.token.clone()),
            _ if known.connect_origins.contains(&origin) => Credential::Blocked,
            _ => Credential::Owner,
        }
    })
}

/// URL sem host: o reqwest recusa antes de abrir conexão, então nada sai do app.
pub(crate) fn blocked_url() -> Url { Url::parse("hangar-blocked:connect-refused").expect("URL fixa") }

static TABLE: LazyLock<Mutex<HashMap<String, Known>>> = LazyLock::new(Default::default);
type Notify = Box<dyn Fn(String, Learned) + Send + Sync>;
static LEARNED: Mutex<Option<Notify>> = Mutex::new(None);
static DEVICE_NAME: OnceLock<String> = OnceLock::new();

fn with<R>(f: impl FnOnce(&mut HashMap<String, Known>) -> R) -> R {
    f(&mut TABLE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Só nos testes: quantos `Learned::Route` cada entrada recebeu (o retorno do app é global e único).
#[cfg(test)]
static ROUTE_NOTICES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn notify(key: String, learned: Learned) {
    #[cfg(test)]
    if matches!(learned, Learned::Route) { ROUTE_NOTICES.lock().unwrap_or_else(|e| e.into_inner()).push(key.clone()); }
    if let Some(notify) = LEARNED.lock().unwrap_or_else(|e| e.into_inner()).as_ref() { notify(key, learned); }
}

/// Mesma normalização do `Api::new`, para a chave casar com `Api::identity`.
fn key(address: &str) -> Option<String> {
    let mut url = Url::parse(address.trim()).ok()?;
    if !url.path().ends_with('/') { url.set_path(&format!("{}/", url.path())); }
    Some(url.into())
}

/// Credencial em uso. Endereço que não é URL ganha origem opaca, que não casa com pedido nenhum.
fn active(connect: ConnectRoute, client: Client) -> ConnectState {
    let origin = Url::parse(&connect.url).map(|url| url.origin()).unwrap_or_else(|_| url::Origin::new_opaque());
    ConnectState::Active(connect, client, origin)
}

/// Troca o estado do Connect. A rota que passava pelo endereço antigo é decidida de novo.
fn set_connect(known: &mut Known, connect: ConnectState) {
    let stale = matches!((&known.connect, &known.route), (ConnectState::Active(_, _, old), Some((route, _))) if *old == route.origin());
    if stale { known.reset_route(); }
    if let ConnectState::Active(_, _, origin) = &connect && !known.connect_origins.contains(origin) { known.connect_origins.push(origin.clone()); }
    known.connect = connect;
}

/// O que a entrada guardada sabe. A rede local aprendida nesta execução vale mais que a do arquivo, e a recusa
/// aprendida aqui não é desfeita pelo arquivo que ainda não a gravou.
pub fn seed(address: &str, invite: bool, lan: Option<&Lan>, connect: Option<&ConnectRoute>, refused: bool) {
    let Some(key) = key(address) else { return };
    let changed = connect.filter(|c| with(|t| !matches!(t.get(&key).map(|k| &k.connect), Some(ConnectState::Active(known, ..)) if known == *c)));
    let client = changed.and_then(|c| super::bearer_client(&c.token)
        .map_err(|_| crate::log_line(&format!("connect: cliente da credencial de aparelho de {key} não montou; o Connect fica fora")))
        .ok());
    with(|t| {
        let known = t.entry(key).or_default();
        known.invite = invite;
        known.seeded = true;
        if known.lan.is_none() { known.lan = lan.cloned(); }
        if refused || matches!(known.connect, ConnectState::Refused) { set_connect(known, ConnectState::Refused); }
        else if let (Some(connect), Some(client)) = (changed, client) { set_connect(known, active(connect.clone(), client)); }
    });
}

/// Quem guarda a entrada ouve aqui cada coisa aprendida (identidade, o quê). `device_name` é o nome com que este app
/// aparece na lista de aparelhos da máquina.
pub fn on_learned(device_name: String, f: impl Fn(String, Learned) + Send + Sync + 'static) {
    let _ = DEVICE_NAME.set(device_name);
    *LEARNED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(f));
}

/// O que a tabela já sabe do Connect de `address` (credencial em uso, recusa): a entrada criada depois de `Learned`
/// chegar nasce com isso, senão a credencial emitida não seria gravada nem revogada ao remover a máquina.
pub fn connect_known(address: &str) -> (Option<ConnectRoute>, bool) {
    let Some(key) = key(address) else { return (None, false) };
    with(|t| match t.get(&key).map(|k| &k.connect) {
        Some(ConnectState::Active(c, ..)) => (Some(c.clone()), false),
        Some(ConnectState::Refused) => (None, true),
        _ => (None, false),
    })
}

/// Máquina do dono guardada no app: a que recebe no diário as falhas dos pedidos (convite e servidor avulso, não).
pub(super) fn owner_entry(identity: &str) -> bool { with(|t| t.get(identity).is_some_and(|known| known.seeded && !known.invite)) }

/// Conexão caiu: a rede pode ter mudado, a próxima conexão decide de novo.
pub fn forget(api: &Api) {
    with(|t| if let Some(known) = t.get_mut(api.base.as_str()) { known.reset_route(); });
}

/// O dono trocou o endereço ou o token da máquina: a recusa do Connect deixa de valer e a credencial pode ser pedida
/// de novo na próxima decisão.
pub fn reset_refused(address: &str) {
    let Some(key) = key(address) else { return };
    with(|t| if let Some(known) = t.get_mut(&key) {
        if matches!(known.connect, ConnectState::Refused | ConnectState::Enrolling) { known.connect = ConnectState::Idle; }
        known.connect_checked = None;
    });
}

/// 401 vindo do endereço do Connect para um pedido da entrada `identity`: a credencial de aparelho dela foi revogada.
/// Outra entrada da mesma máquina tem credencial própria, que segue valendo.
pub(crate) fn refused_at(identity: &str, url: &Url) {
    // As rotas do próprio Connect respondem 401 na porta dele mesmo com credencial válida.
    if url.path().contains("/api/connect/") { return; }
    let origin = url.origin();
    let refused = with(|t| t.get_mut(identity)
        .filter(|k| matches!(&k.connect, ConnectState::Active(_, _, own) if *own == origin))
        .map(|k| set_connect(k, ConnectState::Refused)).is_some());
    if !refused { return; }
    crate::log_line(&format!("connect: credencial de aparelho recusada (401) para {identity}; o Connect sai dos caminhos dela"));
    notify(identity.to_owned(), Learned::ConnectRefused);
}

impl Api {
    /// Base dos pedidos: a rota decidida ou, sem decisão, o endereço salvo.
    pub(crate) fn route(&self) -> Url {
        with(|t| t.get(self.base.as_str()).and_then(|known| known.route.as_ref().map(|(url, _)| url.clone()))).unwrap_or_else(|| self.base.clone())
    }

    /// Credencial que vai na URL de um socket para `url`, pela mesma escolha do cliente HTTP (`Authed`). `None`: endereço
    /// do Connect sem credencial de aparelho, onde a senha do dono nunca vai.
    pub(crate) fn socket_token(&self, url: &Url, owner: &str) -> Option<String> {
        match credential(self.base.as_str(), url) {
            Credential::Owner => Some(owner.trim().to_owned()),
            Credential::Device(_, token) => Some(token),
            Credential::Blocked => None,
        }
    }
}

/// Muda quando a rota da máquina vai ser decidida de novo: quem conecta por ela reconecta.
pub(crate) fn rerouted(api: &Api) -> tokio::sync::watch::Receiver<u64> {
    with(|t| t.entry(api.identity()).or_default().rerouted.subscribe())
}

/// Evento `connect` da lista da máquina, com o host do Connect já conferido de fora (`None`: túnel fora ou desligado).
/// Sem credencial para esse host, relê o endereço e pede uma, e a guardada decide a rota de novo. Com ela, só a volta do
/// túnel pede nova decisão: o evento chega a cada abertura da lista.
pub(crate) async fn connect_event(api: Api, host: Option<String>) {
    // Esta própria máquina não passa pelo Connect (`ensure`).
    if api.is_loopback() { return; }
    let identity = api.identity();
    let host = host.map(|host| host.trim().to_ascii_lowercase()).filter(|host| !host.is_empty());
    let step = with(|t| {
        let known = t.entry(identity.clone()).or_default();
        let before = known.connect_host.replace(host.clone());
        // Convite é máquina de outra pessoa: a credencial de aparelho é do dono.
        let Some(host) = host.as_deref().filter(|_| !known.invite) else { return Step::Stay };
        // Entrada criada pela conta do Connect: o endereço salvo já é ele, e cada abertura da lista releria o alcance.
        if host_of(&identity).as_deref() == Some(host) { return Step::Stay; }
        match &known.connect {
            ConnectState::Refused => Step::Stay,
            ConnectState::Active(c, ..) if host_of(&c.url).as_deref() == Some(host) => {
                let back = before.as_ref().is_some_and(|before| before.as_deref() != Some(host));
                // Primeiro anúncio com a lista aberta pelo salvo: a prova do Connect que falhou na decisão vale outra, uma vez.
                let first_on_saved = before.is_none() && matches!(known.route, Some((_, RouteKind::Saved | RouteKind::Tailscale)));
                if back || first_on_saved { Step::Reroute } else { Step::Stay }
            }
            _ => {
                (known.reroute_on_store, known.connect_checked) = (true, None);
                Step::Refresh
            }
        }
    });
    match step {
        Step::Reroute => reroute(&identity),
        Step::Refresh => refresh(api, true).await,
        Step::Stay => {}
    }
}

enum Step { Stay, Reroute, Refresh }

fn host_of(url: &str) -> Option<String> { Url::parse(url).ok().map(|url| url.authority().to_ascii_lowercase()) }

/// A rota é decidida de novo e quem conecta por ela reconecta. A rede local em uso fica: ela já vence o Connect.
pub fn reroute(address: &str) {
    let Some(identity) = key(address) else { return };
    let moved = with(|t| t.get_mut(&identity)
        .filter(|k| k.route.as_ref().is_none_or(|(route, _)| k.lan.as_ref().and_then(lan_url).as_ref() != Some(route)))
        .map(|k| {
            k.reset_route();
            k.rerouted.send_modify(|n| *n = n.wrapping_add(1));
        })
        .is_some());
    if moved { notify(identity, Learned::Route); }
}

/// Só para os testes de quem monta URL pela rota (sockets).
#[cfg(test)]
pub(crate) fn route_to(api: &Api, route: Url) { set_route(&api.identity(), route); }

fn set_route(key: &str, route: Url) {
    with(|t| {
        let known = t.entry(key.to_owned()).or_default();
        let kind = kind_of(known, &route);
        known.route = Some((route, kind));
    });
}

/// Grava a rota decidida se nenhuma decisão nova foi pedida desde `generation`. Conferir e gravar sob a mesma trava:
/// um `reroute` entre as duas deixaria gravada a origem que ele acabou de tirar.
fn settle_route(key: &str, route: Url, generation: u64) -> bool {
    with(|t| {
        let Some(known) = t.get_mut(key).filter(|k| *k.rerouted.borrow() == generation) else { return false };
        let kind = kind_of(known, &route);
        known.route = Some((route, kind));
        true
    })
}

/// Decide a rota antes de conectar. Nunca falha: sem resposta, fica o endereço salvo.
pub async fn ensure(api: &Api) {
    let key = api.identity();
    let Some((skip, gate)) = with(|t| {
        let known = t.entry(key.clone()).or_default();
        known.route.is_none().then(|| (known.invite || api.is_loopback(), known.deciding.clone()))
    }) else { return };
    // Convite e esta própria máquina: o endereço salvo já é o caminho.
    if skip {
        set_route(&key, api.base.clone());
        return notify(key, Learned::Route);
    }
    // Lista e conversas da mesma máquina reconectam juntas: uma decide, as outras aproveitam.
    let _turn = gate.lock().await;
    let Some((saved, connect, generation)) = with(|t| t.get(&key).filter(|k| k.route.is_none()).map(|k| {
        let connect = match &k.connect { ConnectState::Active(c, ..) => Some(c.clone()), _ => None };
        (k.lan.clone(), connect, *k.rerouted.borrow())
    })) else { return };
    let route = decide(api, saved, connect).await;
    // Credencial nova durante a decisão: quem reconecta pelo aviso decide de novo, já com ela.
    if !settle_route(&key, route, generation) { return; }
    notify(key, Learned::Route);
    // Máquina com Connect ganha a credencial de aparelho; endereço novo do Connect fica guardado.
    tokio::spawn(refresh_connect(api.clone()));
}

async fn decide(api: &Api, saved: Option<Lan>, connect: Option<ConnectRoute>) -> Url {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    decide_by(api, saved, connect, || START.elapsed(), (!private_network(&api.base)).then_some(CONNECT_HEAD_START)).await
}

/// Rede local que se provar; senão o Connect que se provar; senão o salvo. `head_start`: a vantagem do Connect sobre o
/// salvo; `None` quando o salvo é da rede local e não espera.
async fn decide_by(api: &Api, saved: Option<Lan>, connect: Option<ConnectRoute>, clock: impl Fn() -> Duration, head_start: Option<Duration>) -> Url {
    let connect = connect.and_then(|c| lan_url(&Lan { url: c.url.clone(), id: c.id.clone() }).filter(|url| *url != api.base).map(|url| (url, c)));
    // Com Connect, o salvo de fora da rede local é reserva: espera a vez.
    let turn = connect.as_ref().and(head_start).map(|head_start| Arc::new(SavedTurn::new(head_start)));
    let _decided = CloseTurn(turn.clone());
    // Prova em paralelo para não somar ao prazo da rede local.
    let connect_proof = connect.as_ref().map(|(url, c)| {
        let (api, url, c, turn) = (api.clone(), url.clone(), c.clone(), turn.clone());
        tokio::spawn(async move {
            let (api, url, c, turn) = (&api, &url, &c, &turn);
            prove_connect(move || async move {
                let proof = prove(api, url, &c.id, Some(c), SAVED_TIMEOUT).await;
                if let Some(turn) = turn { if proof == Proof::Proven { turn.close() } else { turn.open() } }
                proof
            }).await
        })
    });
    // Sem Connect, o local ganha só se provar a identidade ANTES de o salvo responder: o mesmo IP alcançado por
    // VPN de outra rede responde, mas mais devagar que o Tailscale.
    let saved_answered = Arc::new(OnceLock::<Lan>::new());
    // A pergunta disputa com a prova do local e atualiza o IP dele (DHCP, bind aberto depois).
    let ask_saved = || {
        let (api, answered, turn) = (api.clone(), saved_answered.clone(), turn.clone());
        tokio::spawn(async move {
            if let Some(turn) = turn && !turn.wait().await { return None; }
            // Na vez do `reach_owner`: o que o Connect recusa espera esta pergunta em vez de sair pelo Connect.
            let gate = with(|t| t.entry(api.identity()).or_default().owner_gate.clone());
            let _owner = gate.lock().await;
            let lan = learn(&api).await;
            if let Some(lan) = &lan { let _ = answered.set(lan.clone()); }
            lan
        })
    };
    // Primeira vez: pergunta pelo salvo antes de conectar, pra já nascer na rota certa.
    let mut saved_waited = false;
    let (lan, saved_task, saved_took) = match saved {
        Some(lan) => (Some(lan), Some(ask_saved()), None),
        // O local tem o tempo que o salvo levou: perguntar de novo, pela conexão já aberta, venceria sempre.
        None if connect.is_none() => {
            let started = clock();
            let lan = learn(api).await;
            (lan, None, Some(clock() - started))
        }
        None if turn.is_some() => (None, Some(ask_saved()), None),
        // Com Connect, o salvo mudo não segura a decisão até o prazo dele.
        None => {
            let mut task = ask_saved();
            match tokio::time::timeout(CONNECT_GRACE, &mut task).await {
                Ok(answer) => (answer.ok().flatten(), None, None),
                Err(_) => { saved_waited = true; (None, Some(task), None) }
            }
        }
    };
    let asked = clock();
    let proven = match lan.as_ref().and_then(|lan| lan_url(lan).map(|route| (route, lan.id.clone()))) {
        Some((route, id)) if same_machine(api, &route, &id, None, LAN_TIMEOUT).await => Some(route),
        _ => None,
    };
    let lost = match saved_took {
        Some(took) => clock() - asked > took,
        None => connect.is_none() && saved_answered.get().is_some(),
    };
    let wins = proven.filter(|_| !lost);
    // Prova que já perdeu sai: não fica batendo no Connect até o prazo dela.
    if let Some(route) = wins {
        if let Some(proof) = &connect_proof { proof.abort(); }
        return route;
    }
    let (Some((url, _)), Some(mut proof)) = (connect, connect_proof) else { return api.base.clone() };
    let mut saved_task = saved_task;
    let saved_ok = async {
        saved_answered.get().is_some() || match saved_task.as_mut() { Some(task) => task.await.is_ok_and(|lan| lan.is_some()), None => false }
    };
    let connected = tokio::select! {
        proven = &mut proof => proven.unwrap_or(false),
        true = saved_ok => tokio::time::timeout(CONNECT_GRACE, &mut proof).await.is_ok_and(|proven| proven.unwrap_or(false)),
        else => false,
    };
    proof.abort();
    let known_lan = lan.as_ref().and_then(lan_url);
    if !connected {
        // A rede local que o salvo anunciou nesta decisão, ainda não tentada, vence o salvo. Mudo, ele não segura a
        // decisão além do prazo de um caminho mudo, contado uma vez só.
        if let Some(task) = saved_task.as_mut().filter(|task| !saved_waited && !task.is_finished()) { let _ = tokio::time::timeout(CONNECT_GRACE, task).await; }
        let heard = saved_answered.get().and_then(|lan| lan_url(lan).map(|route| (route, lan.id.clone())));
        if let Some((route, id)) = heard.filter(|(route, _)| Some(route) != known_lan.as_ref())
            && same_machine(api, &route, &id, None, LAN_TIMEOUT).await { return route; }
        crate::log_line(&format!("connect: {url} sem prova da máquina {}; a rota fica no endereço salvo", api.identity()));
        return api.base.clone();
    }
    // Provado, o Connect responde o identificador no lugar do salvo e ensina a rede local nova.
    match learn_at(api, url.clone()).await.as_ref().and_then(|lan| lan_url(lan).map(|route| (route, lan.id.clone()))) {
        Some((route, id)) if Some(&route) != known_lan.as_ref() && same_machine(api, &route, &id, None, LAN_TIMEOUT).await => route,
        _ => url,
    }
}

/// A vez do endereço salvo quando o Connect vai à frente: abre na primeira prova do Connect que falha ou depois da
/// vantagem dele; fechada antes disso (Connect provado, decisão tomada), o salvo não é tentado.
struct SavedTurn { head_start: Duration, state: tokio::sync::watch::Sender<Option<bool>> }

impl SavedTurn {
    fn new(head_start: Duration) -> Self { Self { head_start, state: tokio::sync::watch::Sender::new(None) } }

    /// Só a primeira decisão vale; as seguintes não mudam nada.
    fn settle(&self, open: bool) {
        self.state.send_if_modified(|state| state.is_none() && { *state = Some(open); true });
    }

    fn open(&self) { self.settle(true) }

    fn close(&self) { self.settle(false) }

    async fn wait(&self) -> bool {
        let mut settled = self.state.subscribe();
        tokio::select! {
            _ = settled.wait_for(Option::is_some) => {}
            _ = tokio::time::sleep(self.head_start) => self.open(),
        }
        *self.state.borrow() == Some(true)
    }
}

/// Decisão tomada, por qualquer caminho: o salvo que ainda esperava a vez não começa.
struct CloseTurn(Option<Arc<SavedTurn>>);

impl Drop for CloseTurn {
    fn drop(&mut self) { if let Some(turn) = &self.0 { turn.close(); } }
}

/// IP privado ou de enlace: o endereço salvo na rede local não espera o Connect.
fn private_network(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_private() || ip.is_link_local(),
        Some(url::Host::Ipv6(ip)) => ip.is_unique_local() || ip.is_unicast_link_local(),
        _ => false,
    }
}

fn lan_url(lan: &Lan) -> Option<Url> {
    if lan.url.is_empty() || lan.id.is_empty() { return None; }
    key(&lan.url).and_then(|url| Url::parse(&url).ok()).filter(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
}

async fn ask(api: &Api, mut url: Url, timeout: Duration) -> Option<Value> {
    url.path_segments_mut().ok()?.pop_if_empty().extend(["api", "peers", "identificador"]);
    let r = api.client.get(url).timeout(timeout).send().await.ok()?;
    if !r.status().is_success() { return None; }
    r.json().await.ok()
}

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

// Mesmo IP em outra rede pode ser outra máquina: o token só vai pro endereço depois de ele
// provar que conhece o token (HMAC do desafio) e dizer o mesmo nome. Por isso o cliente sem token.
// Com `device`, a prova é a do aparelho: a máquina só guarda o hash do token dele.
async fn same_machine(api: &Api, route: &Url, id: &str, device: Option<&ConnectRoute>, timeout: Duration) -> bool {
    prove(api, route, id, device, timeout).await == Proof::Proven
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Proof {
    Proven,
    Refused,
    /// Sem resposta (rede ou prazo): o único caso que vale tentar de novo.
    Unreachable,
}

/// Prova do Connect: sem resposta, tenta de novo uma vez, depois de `CONNECT_RETRY`.
async fn prove_connect<F: Future<Output = Proof>>(attempt: impl Fn() -> F) -> bool {
    match attempt().await {
        Proof::Unreachable => {
            tokio::time::sleep(CONNECT_RETRY).await;
            attempt().await == Proof::Proven
        }
        proof => proof == Proof::Proven,
    }
}

async fn prove(api: &Api, route: &Url, id: &str, device: Option<&ConnectRoute>, timeout: Duration) -> Proof {
    let mut raw = [0u8; 16];
    if ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut raw).is_err() { return Proof::Refused; }
    let challenge = hex(&raw);
    let mut url = route.clone();
    let Ok(mut segments) = url.path_segments_mut() else { return Proof::Refused };
    segments.pop_if_empty().extend(["api", "peers", "prova"]);
    drop(segments);
    url.query_pairs_mut().append_pair("desafio", &challenge);
    if let Some(device) = device { url.query_pairs_mut().append_pair("device", &device.device_id); }
    let Ok(r) = api.plain.get(url).timeout(timeout).send().await else { return Proof::Unreachable };
    let Ok(r) = r.error_for_status() else { return Proof::Refused };
    let v = match r.json::<Value>().await {
        Ok(v) => v,
        Err(e) if e.is_decode() => return Proof::Refused,
        Err(_) => return Proof::Unreachable,
    };
    let secret = match device {
        Some(device) => hex(ring::digest::digest(&ring::digest::SHA256, device.token.as_bytes()).as_ref()),
        None => api.token.clone(),
    };
    let proven = v.get("identificador").and_then(Value::as_str) == Some(id)
        && v.get("prova").and_then(Value::as_str) == Some(proof(&secret, &challenge, id, device.map(|_| route)).as_str());
    if proven { Proof::Proven } else { Proof::Refused }
}

/// HMAC do desafio. `bound`: o endereço chamado, que só a prova de aparelho assina.
fn proof(secret: &str, challenge: &str, id: &str, bound: Option<&Url>) -> String {
    let signed = match bound {
        // A prova de aparelho é pública: sem o host, uma rede hostil a repassaria do endereço do Connect.
        Some(url) => {
            let host = url.host_str().unwrap_or_default();
            match url.port() { Some(port) => format!("{challenge}|{id}|{host}:{port}"), None => format!("{challenge}|{id}|{host}") }
        }
        None => format!("{challenge}|{id}"),
    };
    hex(ring::hmac::sign(&ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes()), signed.as_bytes()).as_ref())
}

async fn learn(api: &Api) -> Option<Lan> { learn_at(api, api.base.clone()).await }

/// O identificador e a rede local lidos em `url`. Pelo endereço salvo, a resposta vale também para o que o Connect recusa.
async fn learn_at(api: &Api, url: Url) -> Option<Lan> {
    let (saved, key) = (url == api.base, api.identity());
    // A decisão em que o salvo foi perguntado: a resposta que chega depois de outra não vale para ela.
    let decision = saved.then(|| with(|t| {
        let known = t.entry(key.clone()).or_default();
        known.saved_tried = true;
        known.decision
    }));
    let lan = ask(api, url, if saved { SAVED_TIMEOUT } else { CONNECT_GRACE }).await.and_then(|answer| {
        let id = answer.get("identificador").and_then(Value::as_str).filter(|id| !id.is_empty())?.to_owned();
        // Backend antigo não manda `lan_url`: fica como sem acesso local.
        let url = answer.get("lan_url").and_then(Value::as_str).unwrap_or_default().trim_end_matches('/').to_owned();
        Some(Lan { url, id })
    });
    let (changed, redraw) = with(|t| {
        let known = t.entry(key.clone()).or_default();
        let changed = lan.as_ref().is_some_and(|lan| known.lan.as_ref() != Some(lan));
        if let Some(lan) = &lan { known.lan = Some(lan.clone()); }
        // A tela oferece o que só a porta do dono atende quando o salvo responde, e tira a oferta quando ele cala.
        let redraw = decision == Some(known.decision) && match &lan {
            Some(_) => !std::mem::replace(&mut known.saved_answered, true),
            None => !known.invite && matches!(known.route, Some((_, RouteKind::Connect))),
        };
        (changed, redraw)
    });
    if let Some(lan) = lan.as_ref().filter(|_| changed) { notify(key.clone(), Learned::Lan(lan.clone())); }
    if redraw { notify(key, Learned::Route); }
    lan
}

/// Identificador da máquina lido no endereço do Connect com a credencial de aparelho que ela acabou de dar. `None` sem
/// resposta.
pub async fn machine_id_at(address: &str, token: &str) -> Option<String> {
    let api = Api::new(address, token).ok()?;
    let answer = ask(&api, api.base.clone(), SAVED_TIMEOUT).await?;
    answer.get("identificador").and_then(Value::as_str).filter(|id| !id.is_empty()).map(str::to_owned)
}

/// Endereço que a máquina anuncia para o Connect (`/api/alcance`); `Ok(None)` sem Connect ou em máquina antiga, `Err`
/// quando a máquina não respondeu (rede ou 5xx), que vale uma nova leitura.
async fn announced(api: &Api) -> Result<Option<String>, ()> {
    let mut url = api.route();
    let Ok(mut parts) = url.path_segments_mut() else { return Ok(None) };
    parts.pop_if_empty().extend(["api", "alcance"]);
    drop(parts);
    let r = api.client.get(url).timeout(SAVED_TIMEOUT).send().await.map_err(drop)?;
    if r.status().is_server_error() { return Err(()); }
    if !r.status().is_success() { return Ok(None); }
    // Corpo cortado é rede, não resposta; JSON ilegível é resposta sem Connect.
    let body = r.bytes().await.map_err(drop)?;
    Ok(serde_json::from_slice::<Value>(&body).ok().and_then(|body| connect_announced(body.get("connect")?.as_str()?)))
}

fn connect_announced(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https" && url.host_str().is_some() && url.username().is_empty() && url.password().is_none()
        && url.query().is_none() && url.fragment().is_none()).then(|| url.as_str().trim_end_matches('/').to_owned())
}

/// Depois de decidir: máquina que anuncia o Connect e ainda não deu credencial a este app emite uma; a que já deu e
/// mudou de identificador tem o endereço relido (o `decide` prova antes de usar). Uma leitura por execução e por
/// identificador.
async fn refresh_connect(api: Api) { refresh(api, false).await }

/// `force`: o evento `connect` trouxe outro host, que a credencial em uso passa a seguir.
async fn refresh(api: Api, force: bool) {
    let identity = api.identity();
    let Some((id, current)) = with(|t| t.get_mut(&identity).and_then(|k| {
        let id = k.lan.as_ref().map(|l| l.id.clone()).filter(|id| !id.is_empty())?;
        if k.connect_checked.as_ref() == Some(&id) { return None; }
        let current = match &k.connect {
            ConnectState::Idle => None,
            ConnectState::Active(c, ..) if force || c.id != id => Some(c.clone()),
            _ => return None,
        };
        k.connect_checked = Some(id.clone());
        Some((id, current))
    })) else { return };
    let url = match announced(&api).await {
        Ok(Some(url)) => url,
        Ok(None) => return,
        // Queda de rede não é resposta: a próxima decisão lê de novo.
        Err(()) => return with(|t| if let Some(k) = t.get_mut(&identity) && k.connect_checked.as_ref() == Some(&id) { k.connect_checked = None; }),
    };
    // Endereço salvo que já é o do Connect: não há outro caminho para guardar.
    if key(&url).as_deref() == Some(identity.as_str()) { return; }
    match current {
        Some(c) => store(&identity, ConnectRoute { url, id, ..c }),
        None => enroll(&api, &identity, url, id).await,
    }
}

fn store(identity: &str, connect: ConnectRoute) {
    // Descartada aqui, ela segue válida na máquina: o id no log é o que se remove em Aparelhos.
    let Ok(client) = super::bearer_client(&connect.token) else {
        crate::log_line(&format!("connect: credencial de aparelho {} de {identity} com formato inválido, descartada; segue válida na máquina", connect.device_id));
        return;
    };
    let stored = with(|t| {
        let known = t.entry(identity.to_owned()).or_default();
        // Pedido que terminou depois do 401 não desfaz a recusa.
        if matches!(known.connect, ConnectState::Refused) { return None; }
        set_connect(known, active(connect.clone(), client));
        Some(std::mem::take(&mut known.reroute_on_store))
    });
    let Some(rerouted) = stored else {
        return crate::log_line(&format!("connect: credencial de aparelho {} de {identity} chegou depois da recusa e foi descartada; segue válida na máquina", connect.device_id));
    };
    notify(identity.to_owned(), Learned::Connect(connect));
    if rerouted { reroute(identity); }
}

/// `POST /api/connect/devices/self` com a senha do dono, como o `upgradeToDevice` do Expo. Recusa não é tentada de novo
/// nesta execução; queda de rede e 503 são, no próximo evento `connect` ou na próxima decisão.
async fn enroll(api: &Api, identity: &str, url: String, id: String) {
    let go = with(|t| {
        let known = t.entry(identity.to_owned()).or_default();
        let go = matches!(known.connect, ConnectState::Idle);
        if go { known.connect = ConnectState::Enrolling; }
        go
    });
    if !go { return; }
    let failed = |retry: bool, why: &str| {
        if retry {
            with(|t| if let Some(known) = t.get_mut(identity) {
                if matches!(known.connect, ConnectState::Enrolling) { known.connect = ConnectState::Idle; }
                known.connect_checked = None;
            });
        }
        crate::log_line(&format!("connect: credencial de aparelho não emitida por {identity}: {why}"));
    };
    let mut target = api.route();
    if let Ok(mut parts) = target.path_segments_mut() { parts.pop_if_empty().extend(["api", "connect", "devices", "self"]); }
    let name = DEVICE_NAME.get().cloned().unwrap_or_else(|| "Hangar desktop".into());
    let response = match api.client.post(target).json(&json!({"device_name": name})).timeout(ENROLL_TIMEOUT).send().await {
        Ok(response) => response,
        Err(cause) => return failed(true, &format!("rede: {cause}")),
    };
    let status = response.status().as_u16();
    let body = response.json::<Value>().await.ok();
    if !(200..300).contains(&status) {
        let code = super::envelope_code(body.as_ref()).unwrap_or_default();
        // 503 é a máquina que não gravou a credencial (`connect_store_failed`): nada foi emitido.
        return failed(status == 503, &format!("HTTP {status} {code}"));
    }
    let field = |name: &str| body.as_ref().and_then(|b| b.get(name)).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned);
    let (Some(device_id), Some(token)) = (field("device_id"), field("token")) else { return failed(false, "resposta sem device_id ou token") };
    crate::log_line(&format!("connect: credencial de aparelho {device_id} emitida por {identity}"));
    store(identity, ConnectRoute { url, id, device_id, token });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    struct Req { method: String, target: String, headers: HashMap<String, String>, body: String }

    impl Req {
        fn query(&self, name: &str) -> Option<String> {
            Url::parse(&format!("http://h{}", self.target)).ok()?.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
        }
        fn path(&self) -> &str { self.target.split('?').next().unwrap_or_default() }
        fn bearer(&self) -> Option<&str> { self.headers.get("authorization").and_then(|v| v.strip_prefix("Bearer ")) }
    }

    /// Segura a resposta até o teste soltar.
    type Hold = Option<Arc<tokio::sync::Notify>>;

    /// Servidor HTTP mínimo: `handler` devolve status, corpo e o que segura a resposta. Status 0 fecha a conexão
    /// sem responder, como a rede que caiu no meio.
    async fn serve(handler: impl Fn(&Req) -> (u16, Value, Hold) + Send + Sync + 'static) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let handler = Arc::new(handler);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut stream = BufReader::new(stream);
                    let mut line = String::new();
                    if stream.read_line(&mut line).await.unwrap_or(0) == 0 { return; }
                    let mut parts = line.split_whitespace();
                    let (method, target) = (parts.next().unwrap_or_default().to_owned(), parts.next().unwrap_or_default().to_owned());
                    let mut headers = HashMap::new();
                    loop {
                        let mut header = String::new();
                        if stream.read_line(&mut header).await.unwrap_or(0) == 0 || header == "\r\n" { break; }
                        if let Some((k, v)) = header.split_once(':') { headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned()); }
                    }
                    let length = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let mut body = vec![0; length];
                    if stream.read_exact(&mut body).await.is_err() { return; }
                    let req = Req { method, target, headers, body: String::from_utf8_lossy(&body).into_owned() };
                    let (status, reply, hold) = (*handler)(&req);
                    if status == 0 { return; }
                    if let Some(hold) = hold { hold.notified().await; }
                    let reply = reply.to_string();
                    let _ = stream.get_mut().write_all(format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).as_bytes()).await;
                });
            }
        });
        (address, task)
    }

    /// Porta sem ninguém ouvindo: conexão recusada na hora. Fica reservada até o fim do processo: o endereço é a chave da
    /// tabela global, e a porta devolvida a outro teste traria a credencial deste.
    async fn closed() -> String {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let address = format!("http://{}", socket.local_addr().unwrap());
        std::mem::forget(socket);
        address
    }

    fn sign(secret: &str, signed: &str) -> String {
        hex(ring::hmac::sign(&ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes()), signed.as_bytes()).as_ref())
    }

    /// A prova como o servidor monta (`machine_peers`): com `device`, chave = sha256 do token e o `Host` recebido.
    fn prova(req: &Req, id: &str, owner: &str, device: Option<(&str, &str)>) -> (u16, Value, Hold) {
        let challenge = req.query("desafio").unwrap_or_default();
        let signed = match (device, req.query("device")) {
            (Some((device_id, token)), Some(asked)) if asked == device_id => {
                let host = req.headers.get("host").cloned().unwrap_or_default().to_ascii_lowercase();
                sign(&hex(ring::digest::digest(&ring::digest::SHA256, token.as_bytes()).as_ref()), &format!("{challenge}|{id}|{host}"))
            }
            (_, Some(_)) => return (404, json!({"detail": "Not Found"}), None),
            _ => sign(owner, &format!("{challenge}|{id}")),
        };
        (200, json!({"identificador": id, "prova": signed}), None)
    }

    fn connect_route(url: &str) -> ConnectRoute {
        ConnectRoute { url: url.into(), id: "casa".into(), device_id: "dev-1".into(), token: "device-secret".into() }
    }

    fn route_of(url: &str) -> Url { Url::parse(&key(url).unwrap()).unwrap() }

    fn state(identity: &str) -> Option<&'static str> {
        with(|t| t.get(identity).map(|k| match k.connect {
            ConnectState::Idle => "idle",
            ConnectState::Enrolling => "enrolling",
            ConnectState::Active(..) => "active",
            ConnectState::Refused => "refused",
        }))
    }

    fn authority(url: &str) -> String { Url::parse(url).unwrap().authority().to_owned() }

    /// Endereço salvo de outra máquina (fora de `is_loopback`) que recusa na hora, sem sair para a rede.
    async fn elsewhere() -> String { closed().await.replace("127.0.0.1", "0.0.0.0") }

    #[tokio::test]
    async fn connect_event_issues_the_credential_and_asks_for_a_new_decision() {
        let (saved, server) = serve(|req| match (req.method.as_str(), req.path()) {
            ("GET", "/api/alcance") => (200, json!({"connect": "https://casa-event.jeff.hangar.dev.br"}), None),
            ("POST", "/api/connect/devices/self") if req.bearer() == Some("owner") => (200, json!({"device_id": "dev-ev", "token": "ev-token"}), None),
            _ => (404, json!({}), None),
        }).await;
        let api = Api::new(&elsewhere().await, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, Some(&Lan { url: String::new(), id: "casa".into() }), None, false);
        // A decisão de antes do Connect, com o alcance já lido sem ele.
        set_route(&identity, route_of(&saved));
        with(|t| t.get_mut(&identity).unwrap().connect_checked = Some("casa".into()));
        let rerouted = rerouted(&api);
        connect_event(api.clone(), Some("casa-event.jeff.hangar.dev.br".into())).await;
        server.abort();
        assert_eq!(connect_known(&identity).0.map(|c| (c.url, c.token)), Some(("https://casa-event.jeff.hangar.dev.br".into(), "ev-token".into())));
        assert_eq!(route_kind(&identity), None, "a rota é decidida de novo, já com a credencial");
        assert!(rerouted.has_changed().unwrap(), "lista e conversas reconectam");
    }

    #[tokio::test]
    async fn connect_event_for_an_entry_saved_at_the_connect_address_reads_nothing() {
        let reads = Arc::new(AtomicUsize::new(0));
        let counted = reads.clone();
        let (saved, server) = serve(move |req| match req.path() {
            "/api/alcance" => { counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst); (200, json!({"connect": null}), None) }
            _ => (404, json!({}), None),
        }).await;
        // Entrada criada pela conta do Connect: o endereço salvo já é o dele.
        let address = saved.replace("127.0.0.1", "0.0.0.0");
        let api = Api::new(&address, "device").unwrap();
        let identity = api.identity();
        seed(&identity, false, Some(&Lan { url: String::new(), id: "casa".into() }), None, false);
        with(|t| t.get_mut(&identity).unwrap().connect_checked = Some("casa".into()));
        let rerouted = rerouted(&api);
        for _ in 0..2 { connect_event(api.clone(), Some(authority(&address))).await; }
        server.abort();
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0, "cada abertura da lista não relê o alcance");
        assert!(!rerouted.has_changed().unwrap());
    }

    #[tokio::test]
    async fn connect_back_from_the_event_wins_the_next_decision_without_lan() {
        let (connect, server) = serve(|req| match req.path() {
            "/api/peers/prova" => prova(req, "casa", "owner", Some(("dev-1", "device-secret"))),
            _ => (404, json!({}), None),
        }).await;
        let api = Api::new(&elsewhere().await, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, Some(&Lan { url: closed().await, id: "casa".into() }), Some(&connect_route(&connect)), false);
        // Decidida com o túnel fora: ficou o endereço salvo.
        set_route(&identity, api.base.clone());
        connect_event(api.clone(), None).await;
        let rerouted = rerouted(&api);
        connect_event(api.clone(), Some(authority(&connect))).await;
        assert!(rerouted.has_changed().unwrap(), "lista e conversas reconectam");
        ensure(&api).await;
        server.abort();
        assert_eq!(api.route(), route_of(&connect));
    }

    #[tokio::test]
    async fn machine_id_is_read_at_the_connect_address_with_the_device_credential() {
        let (connect, server) = serve(|req| match (req.path(), req.bearer()) {
            ("/api/peers/identificador", Some("device-tok")) => (200, json!({"identificador": "casa", "lan_url": ""}), None),
            _ => (401, json!({}), None),
        }).await;
        assert_eq!(machine_id_at(&connect, "device-tok").await.as_deref(), Some("casa"));
        assert_eq!(machine_id_at(&connect, "outro").await, None);
        server.abort();
    }

    #[tokio::test]
    async fn a_proven_lan_stays_when_the_connect_event_arrives() {
        let (lan, lan_server) = serve(|req| prova(req, "casa", "owner", None)).await;
        let (connect, connect_server) = serve(|req| prova(req, "casa", "owner", Some(("dev-1", "device-secret")))).await;
        let api = Api::new(&elsewhere().await, "owner").unwrap();
        let identity = api.identity();
        let lan_url = lan.clone();
        seed(&identity, false, Some(&Lan { url: lan, id: "casa".into() }), Some(&connect_route(&connect)), false);
        ensure(&api).await;
        assert_eq!(api.route(), route_of(&lan_url));
        let rerouted = rerouted(&api);
        connect_event(api.clone(), None).await;
        connect_event(api.clone(), Some(authority(&connect))).await;
        lan_server.abort();
        connect_server.abort();
        assert_eq!(api.route(), route_of(&lan_url));
        assert!(!rerouted.has_changed().unwrap(), "a rede local em uso não reconecta");
    }

    #[tokio::test]
    async fn connect_wins_when_lan_and_saved_fail() {
        let (connect, server) = serve(|req| match req.path() {
            "/api/peers/prova" => prova(req, "casa", "owner", Some(("dev-1", "device-secret"))),
            _ => (404, json!({}), None),
        }).await;
        let api = Api::new(&closed().await, "owner").unwrap();
        let lan = Lan { url: closed().await, id: "casa".into() };
        let chosen = decide(&api, Some(lan), Some(connect_route(&connect))).await;
        server.abort();
        assert_eq!(chosen, route_of(&connect));
    }

    /// Connect cujas primeiras `drops` provas ficam sem resposta; o contador diz quantas provas chegaram.
    async fn connect_that_drops(drops: usize) -> (String, tokio::task::JoinHandle<()>, Arc<AtomicUsize>) {
        let tries = Arc::new(AtomicUsize::new(0));
        let counted = tries.clone();
        let (connect, server) = serve(move |req| match req.path() {
            "/api/peers/prova" if counted.fetch_add(1, Ordering::SeqCst) < drops => (0, json!({}), None),
            "/api/peers/prova" => prova(req, "casa", "owner", Some(("dev-1", "device-secret"))),
            _ => (404, json!({}), None),
        }).await;
        (connect, server, tries)
    }

    #[tokio::test(start_paused = true)]
    async fn the_connect_proof_is_tried_again_once_and_only_when_nothing_answered() {
        let run = async |answers: Vec<Proof>| {
            let answers = Mutex::new(answers.into_iter());
            let calls = Mutex::new(Vec::new());
            let started = tokio::time::Instant::now();
            let proven = prove_connect(|| {
                calls.lock().unwrap().push(started.elapsed());
                let next = answers.lock().unwrap().next().expect("no máximo duas tentativas");
                async move { next }
            }).await;
            (proven, calls.into_inner().unwrap())
        };
        let retry = Duration::from_secs(1);
        assert_eq!(run(vec![Proof::Unreachable, Proof::Proven]).await, (true, vec![Duration::ZERO, retry]));
        assert_eq!(run(vec![Proof::Unreachable, Proof::Unreachable]).await, (false, vec![Duration::ZERO, retry]));
        assert_eq!(run(vec![Proof::Refused]).await, (false, vec![Duration::ZERO]), "prova errada não é repetida");
        assert_eq!(run(vec![Proof::Proven]).await, (true, vec![Duration::ZERO]));
    }

    #[tokio::test]
    async fn a_connect_proof_without_answer_is_tried_once_more() {
        let (connect, server, tries) = connect_that_drops(1).await;
        let api = Api::new(&closed().await, "owner").unwrap();
        let chosen = decide(&api, None, Some(connect_route(&connect))).await;
        server.abort();
        assert_eq!(chosen, route_of(&connect));
        assert_eq!(tries.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_connect_that_never_answers_is_tried_only_twice() {
        let (connect, server, tries) = connect_that_drops(usize::MAX).await;
        let api = Api::new(&closed().await, "owner").unwrap();
        let chosen = decide(&api, None, Some(connect_route(&connect))).await;
        server.abort();
        assert_eq!(chosen, api.base);
        assert_eq!(tries.load(Ordering::SeqCst), 2);
    }

    /// Endereço salvo que responde; `asked` avisa a cada pergunta e conta quantas chegaram.
    async fn saved_that_answers() -> (String, tokio::task::JoinHandle<()>, Arc<AtomicUsize>, Arc<tokio::sync::Notify>) {
        let (count, asked) = (Arc::new(AtomicUsize::new(0)), Arc::new(tokio::sync::Notify::new()));
        let (counted, signal) = (count.clone(), asked.clone());
        let (saved, server) = serve(move |req| match req.path() {
            "/api/peers/identificador" => {
                counted.fetch_add(1, Ordering::SeqCst);
                signal.notify_one();
                (200, json!({"identificador": "casa", "lan_url": ""}), None)
            }
            _ => (404, json!({}), None),
        }).await;
        (saved, server, count, asked)
    }

    /// Connect que segura a prova até o fim do teste.
    async fn silent_connect() -> (String, tokio::task::JoinHandle<()>) {
        let hold = Arc::new(tokio::sync::Notify::new());
        serve(move |_| (200, json!({}), Some(hold.clone()))).await
    }

    const NEVER: Duration = Duration::from_secs(3600);

    #[tokio::test]
    async fn a_proven_connect_leaves_the_saved_address_untried() {
        let (saved, saved_server, count, _) = saved_that_answers().await;
        let (connect, connect_server) = serve(|req| prova(req, "casa", "owner", Some(("dev-1", "device-secret")))).await;
        let api = Api::new(&saved, "owner").unwrap();
        let lan = Lan { url: closed().await, id: "casa".into() };
        let chosen = decide_by(&api, Some(lan), Some(connect_route(&connect)), Duration::default, Some(NEVER)).await;
        saved_server.abort();
        connect_server.abort();
        assert_eq!(chosen, route_of(&connect));
        assert_eq!(count.load(Ordering::SeqCst), 0, "o salvo nem é tentado");
    }

    /// Connect que prova a identidade e responde o identificador com a rede local `lan_url`.
    async fn connect_that_teaches(lan_url: String) -> (String, tokio::task::JoinHandle<()>) {
        serve(move |req| match req.path() {
            "/api/peers/prova" => prova(req, "casa", "owner", Some(("dev-1", "device-secret"))),
            "/api/peers/identificador" => (200, json!({"identificador": "casa", "lan_url": lan_url}), None),
            _ => (404, json!({}), None),
        }).await
    }

    #[tokio::test]
    async fn a_proven_connect_teaches_the_new_lan_without_asking_the_saved_address() {
        let (saved, saved_server, count, _) = saved_that_answers().await;
        let new_lan = closed().await;
        let (connect, connect_server) = connect_that_teaches(new_lan.clone()).await;
        let api = Api::new(&saved, "owner").unwrap();
        let old = Lan { url: closed().await, id: "casa".into() };
        let chosen = decide_by(&api, Some(old), Some(connect_route(&connect)), Duration::default, Some(NEVER)).await;
        saved_server.abort();
        connect_server.abort();
        assert_eq!(chosen, route_of(&connect), "a rede local nova fora do ar não ganha");
        assert_eq!(with(|t| t.get(&api.identity()).and_then(|k| k.lan.clone())), Some(Lan { url: new_lan, id: "casa".into() }));
        assert_eq!(count.load(Ordering::SeqCst), 0, "o salvo nem é tentado");
    }

    #[tokio::test]
    async fn a_new_lan_learned_through_the_connect_wins_when_it_proves() {
        let (saved, saved_server, count, _) = saved_that_answers().await;
        let (lan, lan_server) = serve(|req| prova(req, "casa", "owner", None)).await;
        let (connect, connect_server) = connect_that_teaches(lan.clone()).await;
        let api = Api::new(&saved, "owner").unwrap();
        let old = Lan { url: closed().await, id: "casa".into() };
        let chosen = decide_by(&api, Some(old), Some(connect_route(&connect)), Duration::default, Some(NEVER)).await;
        for task in [saved_server, lan_server, connect_server] { task.abort(); }
        assert_eq!(chosen, route_of(&lan));
        assert_eq!(count.load(Ordering::SeqCst), 0, "o salvo nem é tentado");
    }

    #[tokio::test]
    async fn what_connect_refuses_asks_the_untried_saved_address_once() {
        let (saved, saved_server, count, _) = saved_that_answers().await;
        let connect = connect_route("https://casa-ask.jeff.hangar.dev.br");
        seed(&saved, false, None, Some(&connect), false);
        let api = Api::new(&saved, "owner").unwrap();
        set_route(&api.identity(), route_of(&connect.url));
        assert_eq!(api.server_target(&reqwest::Method::GET, &["config"], &[]).await.origin(), route_of(&connect.url).origin());
        assert_eq!(count.load(Ordering::SeqCst), 0, "a rota decidida não pergunta ao salvo");
        for _ in 0..2 {
            assert_eq!(api.server_target(&reqwest::Method::GET, &["peers", "casa", "token"], &[]).await.origin(), api.base.origin());
        }
        saved_server.abort();
        assert_eq!(count.load(Ordering::SeqCst), 1, "uma pergunta por decisão");
        assert_eq!(owner_route(&api), api.base);
    }

    #[tokio::test]
    async fn what_connect_refuses_stays_refused_when_the_saved_address_is_silent() {
        let saved = elsewhere().await;
        let connect = connect_route("https://casa-silent.jeff.hangar.dev.br");
        seed(&saved, false, None, Some(&connect), false);
        let api = Api::new(&saved, "owner").unwrap();
        set_route(&api.identity(), route_of(&connect.url));
        assert_eq!(api.server_target(&reqwest::Method::POST, &["connect", "link"], &[]).await.origin(), route_of(&connect.url).origin());
        assert!(with(|t| t[&api.identity()].saved_tried), "o salvo foi tentado");
    }

    #[tokio::test]
    async fn what_connect_serves_leaves_at_once_and_asks_the_silent_saved_address_behind() {
        // Salvo que recebe a pergunta e não responde.
        let (asked, hold) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
        let signal = asked.clone();
        let (saved, saved_server) = serve(move |_| {
            signal.notify_one();
            (200, json!({}), Some(hold.clone()))
        }).await;
        let connect = connect_route("https://casa-serves.jeff.hangar.dev.br");
        seed(&saved, false, None, Some(&connect), false);
        let api = Api::new(&saved, "owner").unwrap();
        set_route(&api.identity(), route_of(&connect.url));
        let target = tokio::select! {
            biased;
            url = api.server_target(&reqwest::Method::GET, &["peers"], &[]) => url,
            () = asked.notified() => panic!("a rota que o Connect atende esperou o salvo"),
        };
        assert_eq!(target.origin(), route_of(&connect.url).origin());
        tokio::time::timeout(Duration::from_secs(10), asked.notified()).await.expect("o salvo é perguntado por trás");
        saved_server.abort();
    }

    #[tokio::test]
    async fn the_page_ticket_never_goes_through_the_connect_when_the_saved_address_is_silent() {
        let posts = Arc::new(AtomicUsize::new(0));
        let counted = posts.clone();
        let (connect, connect_server) = serve(move |req| match (req.method.as_str(), req.path()) {
            ("POST", "/api/sessions/s/file/page") => {
                counted.fetch_add(1, Ordering::SeqCst);
                (200, json!({"open_url": "http://casa:8765/api/sessions/s/pages/p?ticket=t"}), None)
            }
            _ => (404, json!({}), None),
        }).await;
        // Fora de `is_loopback`, para a rota contar como Connect.
        let connect = connect.replace("127.0.0.1", "0.0.0.0");
        let saved = elsewhere().await;
        seed(&saved, false, None, Some(&connect_route(&connect)), false);
        let api = Api::new(&saved, "owner").unwrap();
        set_route(&api.identity(), route_of(&connect));
        assert!(may_reach_owner_port(&api.identity()), "salvo ainda não perguntado: o botão promete");
        let failure = api.request_page("s", "/home/x/pagina.html").await.expect_err("sem a porta do dono não há página");
        connect_server.abort();
        assert_eq!(failure.detail, "connection_failed");
        assert_eq!(posts.load(Ordering::SeqCst), 0, "o bilhete não passa pelo Connect");
        assert!(!may_reach_owner_port(&api.identity()), "salvo mudo: o botão some");
    }

    /// Relógio pausado: a leitura pelo Connect desiste no prazo dele, não no do salvo.
    #[tokio::test(start_paused = true)]
    async fn learning_through_the_connect_gives_up_after_its_grace() {
        let (connect, connect_server) = silent_connect().await;
        let api = Api::new(&elsewhere().await, "owner").unwrap();
        let started = tokio::time::Instant::now();
        assert_eq!(learn_at(&api, route_of(&connect)).await, None);
        connect_server.abort();
        assert_eq!(started.elapsed(), CONNECT_GRACE);
    }

    #[tokio::test]
    async fn a_connect_that_refuses_hands_over_to_the_saved_address_at_once() {
        let (saved, saved_server, count, asked) = saved_that_answers().await;
        let (connect, connect_server) = serve(|_| (200, json!({"identificador": "casa", "prova": "00"}), None)).await;
        let api = Api::new(&saved, "owner").unwrap();
        let lan = Lan { url: closed().await, id: "casa".into() };
        // A vantagem do Connect nunca acaba: só a recusa dele dá a vez ao salvo.
        let chosen = decide_by(&api, Some(lan), Some(connect_route(&connect)), Duration::default, Some(NEVER)).await;
        tokio::time::timeout(Duration::from_secs(10), asked.notified()).await.expect("o salvo é tentado");
        saved_server.abort();
        connect_server.abort();
        assert_eq!(chosen, api.base);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_silent_connect_gives_the_saved_address_its_turn_after_the_head_start() {
        let (saved, saved_server, count, _) = saved_that_answers().await;
        let (connect, connect_server) = silent_connect().await;
        let api = Api::new(&saved, "owner").unwrap();
        let lan = Lan { url: closed().await, id: "casa".into() };
        let chosen = decide_by(&api, Some(lan), Some(connect_route(&connect)), Duration::default, Some(Duration::ZERO)).await;
        saved_server.abort();
        connect_server.abort();
        assert_eq!(chosen, api.base);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    /// Relógio pausado sem rede: só os prazos da vez do salvo.
    #[tokio::test(start_paused = true)]
    async fn the_saved_turn_opens_on_the_first_connect_failure_or_after_the_head_start() {
        let elapsed = async |turn: &SavedTurn| {
            let started = tokio::time::Instant::now();
            (turn.wait().await, started.elapsed())
        };
        assert_eq!(elapsed(&SavedTurn::new(CONNECT_HEAD_START)).await, (true, Duration::from_secs(2)), "Connect mudo");
        let failed = SavedTurn::new(CONNECT_HEAD_START);
        failed.open();
        assert_eq!(elapsed(&failed).await, (true, Duration::ZERO), "Connect que falhou");
        let decided = SavedTurn::new(CONNECT_HEAD_START);
        decided.close();
        assert_eq!(elapsed(&decided).await, (false, Duration::ZERO), "decisão tomada ou Connect provado");
        let late = SavedTurn::new(CONNECT_HEAD_START);
        late.open();
        late.close();
        assert_eq!(elapsed(&late).await, (true, Duration::ZERO), "a vez já dada não é retirada");
    }

    #[tokio::test]
    async fn a_proven_lan_wins_and_the_saved_address_is_never_asked() {
        let (saved, saved_server, count, _) = saved_that_answers().await;
        let (lan, lan_server) = serve(|req| prova(req, "casa", "owner", None)).await;
        let (connect, connect_server) = silent_connect().await;
        let api = Api::new(&saved, "owner").unwrap();
        let chosen = decide_by(&api, Some(Lan { url: lan.clone(), id: "casa".into() }), Some(connect_route(&connect)), Duration::default, Some(NEVER)).await;
        for task in [saved_server, lan_server, connect_server] { task.abort(); }
        assert_eq!(chosen, route_of(&lan));
        assert_eq!(count.load(Ordering::SeqCst), 0, "o salvo nem é tentado");
    }

    #[test]
    fn the_account_session_only_goes_where_the_network_cannot_read_it() {
        let private = |url: &str| private_url(&Url::parse(url).unwrap());
        for url in ["https://192.168.0.10:8765", "https://casa.jeff.hangar.dev.br", "http://127.0.0.1:8765", "http://localhost:8765", "http://[::1]:8765",
            "http://100.64.0.2:8765", "http://casa.tail0000.ts.net:8765"] { assert!(private(url), "{url}"); }
        for url in ["http://192.168.0.10:8765", "http://casa:8765", "http://100.128.0.1:8765", "http://ts.net.exemplo.com"] { assert!(!private(url), "{url}"); }
    }

    #[test]
    fn only_a_private_saved_address_skips_the_connect_head_start() {
        for url in ["http://192.168.0.10:8765", "http://10.0.0.2:8765", "http://172.16.4.1:8765", "http://169.254.1.1:8765", "http://[fd00::1]:8765"] {
            assert!(private_network(&Url::parse(url).unwrap()), "{url}");
        }
        for url in ["http://100.64.0.2:8765", "https://maquina.exemplo.ts.net", "http://172.32.0.1:8765", "http://8.8.8.8:8765"] {
            assert!(!private_network(&Url::parse(url).unwrap()), "{url}");
        }
    }

    #[tokio::test]
    async fn with_connect_a_lan_proven_after_the_saved_answers_still_wins() {
        // O local só responde depois de o salvo atender; o Connect recusa, e o salvo começa na hora.
        let hold = Arc::new(tokio::sync::Notify::new());
        let release = hold.clone();
        let (saved, saved_server) = serve(move |req| match req.path() {
            "/api/peers/identificador" => { release.notify_one(); (200, json!({"identificador": "casa", "lan_url": ""}), None) }
            _ => (404, json!({}), None),
        }).await;
        let (lan, lan_server) = serve(move |req| { let (status, body, _) = prova(req, "casa", "owner", None); (status, body, Some(hold.clone())) }).await;
        let (connect, connect_server) = serve(|_| (200, json!({"identificador": "casa", "prova": "00"}), None)).await;
        let api = Api::new(&saved, "owner").unwrap();
        let chosen = decide(&api, Some(Lan { url: lan.clone(), id: "casa".into() }), Some(connect_route(&connect))).await;
        for task in [saved_server, lan_server, connect_server] { task.abort(); }
        assert_eq!(chosen, route_of(&lan));
    }

    #[tokio::test]
    async fn with_connect_refused_the_lan_announced_by_the_saved_address_is_proven() {
        // Sem rede local guardada: só a resposta do salvo, que chega depois da recusa do Connect, diz onde ela está.
        let (lan, lan_server) = serve(|req| prova(req, "casa", "owner", None)).await;
        let announced = lan.clone();
        let (saved, saved_server) = serve(move |req| match req.path() {
            "/api/peers/identificador" => (200, json!({"identificador": "casa", "lan_url": announced}), None),
            _ => (404, json!({}), None),
        }).await;
        let (connect, connect_server) = serve(|_| (200, json!({"identificador": "casa", "prova": "00"}), None)).await;
        let api = Api::new(&saved, "owner").unwrap();
        let chosen = decide_by(&api, None, Some(connect_route(&connect)), Duration::default, Some(NEVER)).await;
        for task in [saved_server, lan_server, connect_server] { task.abort(); }
        assert_eq!(chosen, route_of(&lan));
    }


    #[tokio::test]
    async fn the_first_answer_of_the_saved_address_is_not_asked_twice() {
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        let (saved, saved_server) = serve(move |req| match req.path() {
            "/api/peers/identificador" => { count.fetch_add(1, Ordering::SeqCst); (200, json!({"identificador": "casa", "lan_url": ""}), None) }
            _ => (404, json!({}), None),
        }).await;
        // Connect mudo: a decisão espera o prazo dele.
        let hold = Arc::new(tokio::sync::Notify::new());
        let (connect, connect_server) = serve(move |_| (200, json!({}), Some(hold.clone()))).await;
        let api = Api::new(&saved, "owner").unwrap();
        let chosen = decide(&api, None, Some(connect_route(&connect))).await;
        saved_server.abort();
        connect_server.abort();
        assert_eq!(chosen, api.base);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn without_connect_the_first_decision_gives_the_lan_the_time_the_saved_address_took() {
        let (lan, lan_server) = serve(|req| prova(req, "casa", "owner", None)).await;
        let lan_url = lan.clone();
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let (saved, saved_server) = serve(move |req| match req.path() {
            "/api/peers/identificador" => { count.fetch_add(1, Ordering::SeqCst); (200, json!({"identificador": "casa", "lan_url": lan}), None) }
            _ => (404, json!({}), None),
        }).await;
        let api = Api::new(&saved, "owner").unwrap();
        // Relógio falso: começo e fim da pergunta ao salvo, começo e fim da prova do local.
        let decided = async |reads: [u64; 4]| {
            let reads = std::cell::RefCell::new(reads.into_iter());
            decide_by(&api, None, None, || Duration::from_secs(reads.borrow_mut().next().unwrap()), Some(CONNECT_HEAD_START)).await
        };
        assert_eq!(decided([0, 5, 5, 6]).await, route_of(&lan_url), "o local foi mais rápido");
        assert_eq!(decided([0, 1, 1, 5]).await, api.base, "o local foi mais lento");
        saved_server.abort();
        lan_server.abort();
        assert_eq!(asked.load(Ordering::SeqCst), 2, "uma pergunta por decisão");
    }

    #[tokio::test]
    async fn connect_with_wrong_proof_is_never_chosen() {
        let (connect, server) = serve(|_| (200, json!({"identificador": "casa", "prova": "00"}), None)).await;
        let api = Api::new(&closed().await, "owner").unwrap();
        let chosen = decide(&api, None, Some(connect_route(&connect))).await;
        server.abort();
        assert_eq!(chosen, api.base);
    }

    #[tokio::test]
    async fn connect_route_carries_device_credential_and_its_401_drops_it() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let (connect, server) = serve(move |req| {
            log.lock().unwrap().push(req.bearer().unwrap_or_default().to_owned());
            (401, json!({"detail": {"code": "erro_nao_autorizado", "msg": "unauthorized"}}), None)
        }).await;
        let api = Api::new(&closed().await, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, None, Some(&connect_route(&connect)), false);
        set_route(&identity, route_of(&connect));
        let error = api.sessions().await.unwrap_err();
        server.abort();
        assert_eq!(error.status, Some(401));
        assert_eq!(*seen.lock().unwrap(), vec!["device-secret".to_owned()], "a senha do dono nunca vai ao Connect");
        assert_eq!(state(&identity), Some("refused"));
        assert!(with(|t| t.get(&identity).is_some_and(|k| k.route.is_none())));
        // O arquivo ainda sem a recusa não a desfaz.
        seed(&identity, false, None, Some(&connect_route(&connect)), false);
        assert_eq!(state(&identity), Some("refused"));
    }

    #[tokio::test]
    async fn connect_own_routes_401_keeps_the_credential() {
        let connect = closed().await;
        let api = Api::new(&closed().await, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, None, Some(&connect_route(&connect)), false);
        refused_at(&identity, &Url::parse(&format!("{connect}/api/connect/state")).unwrap());
        assert_eq!(state(&identity), Some("active"));
    }

    #[tokio::test]
    async fn a_401_refuses_only_the_entry_that_sent_the_request() {
        let connect = closed().await;
        let (one, other) = (Api::new(&closed().await, "owner").unwrap(), Api::new(&closed().await, "owner").unwrap());
        seed(&one.identity(), false, None, Some(&connect_route(&connect)), false);
        seed(&other.identity(), false, None, Some(&ConnectRoute { device_id: "dev-2".into(), token: "other-secret".into(), ..connect_route(&connect) }), false);
        refused_at(&one.identity(), &Url::parse(&format!("{connect}/api/sessions")).unwrap());
        assert_eq!(state(&one.identity()), Some("refused"));
        assert_eq!(state(&other.identity()), Some("active"), "a credencial da outra entrada segue valendo");
    }

    #[tokio::test]
    async fn other_routes_keep_the_owner_secret() {
        let api = Api::new(&closed().await, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, None, Some(&connect_route(&closed().await)), false);
        assert!(matches!(credential(&identity, &api.base), Credential::Owner));
        assert_eq!(api.socket_token(&api.base, " owner ").as_deref(), Some("owner"));
    }

    #[tokio::test]
    async fn owner_secret_never_reaches_a_refused_connect_origin() {
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        let (connect, server) = serve(move |_| { counted.fetch_add(1, Ordering::SeqCst); (200, json!([]), None) }).await;
        let api = Api::new(&closed().await, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, None, Some(&connect_route(&connect)), false);
        // URL calculada antes da recusa, como a de um SSE ou socket já aberto.
        let late = Url::parse(&format!("{connect}/api/sessions")).unwrap();
        refused_at(&identity, &late);
        assert!(matches!(credential(&identity, &late), Credential::Blocked));
        assert_eq!(api.socket_token(&late, "owner"), None);
        assert!(api.client.get(late.clone()).send().await.is_err());
        assert!(api.client.request(reqwest::Method::POST, late).send().await.is_err());
        server.abort();
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nada sai para o Connect sem credencial de aparelho");
    }

    #[tokio::test]
    async fn enroll_that_finishes_after_the_refusal_is_discarded() {
        let (arrived, hold) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
        let (reached, held) = (arrived.clone(), hold.clone());
        let (saved, server) = serve(move |req| match (req.method.as_str(), req.path()) {
            ("GET", "/api/alcance") => (200, json!({"connect": "https://late.jeff.hangar.dev.br"}), None),
            ("POST", "/api/connect/devices/self") => { reached.notify_one(); (200, json!({"device_id": "dev-late", "token": "late"}), Some(held.clone())) }
            _ => (404, json!({}), None),
        }).await;
        let api = Api::new(&saved, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, Some(&Lan { url: String::new(), id: "casa".into() }), None, false);
        let pending = tokio::spawn(refresh_connect(api.clone()));
        arrived.notified().await;
        // O 401 chega enquanto a emissão ainda espera a resposta.
        seed(&identity, false, None, None, true);
        hold.notify_one();
        pending.await.unwrap();
        server.abort();
        assert_eq!(state(&identity), Some("refused"));
    }

    #[tokio::test]
    async fn owner_edit_lifts_the_refusal() {
        let api = Api::new(&closed().await, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, None, None, true);
        reset_refused(&identity);
        assert_eq!(state(&identity), Some("idle"));
    }

    #[tokio::test]
    async fn connect_address_is_read_once_per_machine_id() {
        let reads = Arc::new(AtomicUsize::new(0));
        let counted = reads.clone();
        let (saved, server) = serve(move |req| match req.path() {
            "/api/alcance" => { counted.fetch_add(1, Ordering::SeqCst); (200, json!({"connect": null}), None) }
            _ => (404, json!({}), None),
        }).await;
        let api = Api::new(&saved, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, Some(&Lan { url: String::new(), id: "casa".into() }), None, false);
        refresh_connect(api.clone()).await;
        // Outra reconexão da mesma máquina não varre o alcance de novo.
        refresh_connect(api.clone()).await;
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        // Edição do dono libera uma nova leitura.
        reset_refused(&identity);
        refresh_connect(api.clone()).await;
        server.abort();
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn an_entry_created_later_reads_what_the_table_learned() {
        let connect = closed().await;
        let api = Api::new(&closed().await, "owner").unwrap();
        let identity = api.identity();
        assert_eq!(connect_known(&identity), (None, false));
        seed(&identity, false, None, Some(&connect_route(&connect)), false);
        assert_eq!(connect_known(identity.trim_end_matches('/')), (Some(connect_route(&connect)), false));
        refused_at(&identity, &Url::parse(&format!("{connect}/api/sessions")).unwrap());
        assert_eq!(connect_known(&identity), (None, true));
    }

    #[tokio::test]
    async fn a_machine_that_did_not_answer_is_read_again() {
        let api = Api::new(&closed().await, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, Some(&Lan { url: String::new(), id: "casa".into() }), None, false);
        refresh_connect(api.clone()).await;
        assert!(with(|t| t.get(&identity).is_some_and(|k| k.connect_checked.is_none())), "sem resposta, a leitura fica para a próxima decisão");
    }

    #[tokio::test]
    async fn machine_with_connect_issues_a_device_credential_with_the_owner_secret() {
        let posts = Arc::new(AtomicUsize::new(0));
        let counted = posts.clone();
        let (saved, server) = serve(move |req| match (req.method.as_str(), req.path()) {
            ("GET", "/api/alcance") => (200, json!({"connect": "https://casa.jeff.hangar.dev.br/"}), None),
            ("POST", "/api/connect/devices/self") => {
                counted.fetch_add(1, Ordering::SeqCst);
                let named = serde_json::from_str::<Value>(&req.body).ok()
                    .and_then(|b| b.get("device_name").and_then(Value::as_str).map(|n| !n.is_empty())).unwrap_or(false);
                if req.bearer() != Some("owner") || !named { return (400, json!({}), None); }
                (200, json!({"device_id": "dev-9", "token": "issued"}), None)
            }
            _ => (404, json!({}), None),
        }).await;
        let api = Api::new(&saved, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, Some(&Lan { url: String::new(), id: "casa".into() }), None, false);
        refresh_connect(api.clone()).await;
        // Já tem credencial: a próxima decisão não pede outra.
        refresh_connect(api.clone()).await;
        server.abort();
        assert_eq!(posts.load(Ordering::SeqCst), 1);
        let stored = with(|t| t.get(&identity).and_then(|k| match &k.connect { ConnectState::Active(c, ..) => Some(c.clone()), _ => None }));
        assert_eq!(stored, Some(ConnectRoute { url: "https://casa.jeff.hangar.dev.br".into(), id: "casa".into(), device_id: "dev-9".into(), token: "issued".into() }));
    }

    #[tokio::test]
    async fn revoked_machine_is_not_enrolled_again() {
        let posts = Arc::new(AtomicUsize::new(0));
        let counted = posts.clone();
        let (saved, server) = serve(move |req| match req.path() {
            "/api/alcance" => (200, json!({"connect": "https://casa.jeff.hangar.dev.br"}), None),
            _ => { counted.fetch_add(1, Ordering::SeqCst); (200, json!({"device_id": "x", "token": "y"}), None) }
        }).await;
        let api = Api::new(&saved, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, Some(&Lan { url: String::new(), id: "casa".into() }), None, true);
        refresh_connect(api).await;
        server.abort();
        assert_eq!(posts.load(Ordering::SeqCst), 0);
        assert_eq!(state(&identity), Some("refused"));
    }

    #[tokio::test]
    async fn route_kind_names_the_path_in_use() {
        let saved = "https://casa-kind.tail1.ts.net";
        assert_eq!(route_kind(saved), None, "sem rota decidida não há caminho a dizer");
        let lan = Lan { url: "http://192.168.50.7:8765".into(), id: "casa".into() };
        let connect = connect_route("https://casa-kind.jeff.hangar.dev.br");
        seed(saved, false, Some(&lan), Some(&connect), false);
        let identity = key(saved).unwrap();
        set_route(&identity, route_of(saved));
        assert_eq!(route_kind(saved), Some(RouteKind::Tailscale));
        set_route(&identity, route_of(&lan.url));
        assert_eq!(route_kind(saved), Some(RouteKind::Local));
        set_route(&identity, route_of(&connect.url));
        assert_eq!(route_kind(saved), Some(RouteKind::Connect));
        let other = "https://casa-kind.example.com/";
        set_route(&key(other).unwrap(), route_of(other));
        assert_eq!(route_kind(other), Some(RouteKind::Saved));
        let here = "http://localhost:1";
        set_route(&key(here).unwrap(), route_of(here));
        assert_eq!(route_kind(here), Some(RouteKind::Here));
        // Endereço da faixa do Tailscale, sem nome `.ts.net`.
        let cgnat = "http://100.64.0.2:8765";
        set_route(&key(cgnat).unwrap(), route_of(cgnat));
        assert_eq!(route_kind(cgnat), Some(RouteKind::Tailscale));
    }

    #[test]
    fn what_connect_refuses_goes_to_a_saved_address_that_answered() {
        let saved = "https://casa-owner.tail1.ts.net";
        let connect = connect_route("https://casa-owner.jeff.hangar.dev.br");
        seed(saved, false, None, Some(&connect), false);
        let api = Api::new(saved, "owner").unwrap();
        set_route(&api.identity(), route_of(&connect.url));
        assert!(!reaches_owner_port(saved));
        assert_eq!(owner_route(&api), route_of(&connect.url));
        with(|t| t.get_mut(&api.identity()).unwrap().saved_answered = true);
        assert!(reaches_owner_port(saved));
        assert_eq!(owner_route(&api), api.base);
        for path in [&["alcance", "pareamento"][..], &["connect", "link"], &["connect"], &["connect", "devices", "dev-2"], &["peers"], &["peers", "casa", "token"], &["peers", "app-list"]] {
            assert_eq!(api.server_url(path, &[]).origin(), api.base.origin(), "{path:?}");
        }
        for path in [&["peers", "identificador"][..], &["config"]] {
            assert_eq!(api.server_url(path, &[]).origin(), route_of(&connect.url).origin(), "{path:?}");
        }
        seed(saved, false, None, Some(&connect_route("https://casa-nova.jeff.hangar.dev.br")), false);
        assert!(!with(|t| t[&api.identity()].saved_answered), "trocar o Connect pede nova decisão");
        forget(&api);
        assert!(!reaches_owner_port(saved));
    }

    #[test]
    fn page_ticket_only_goes_over_a_route_to_the_owner_port() {
        let url = |raw: &str| Url::parse(raw).unwrap();
        assert!(owner_port(&url("http://127.0.0.1:8765/"), RouteKind::Here, false));
        assert!(owner_port(&url("http://192.168.0.7:8765/"), RouteKind::Local, false));
        assert!(owner_port(&url("https://casa.tail.ts.net/"), RouteKind::Tailscale, false));
        assert!(owner_port(&url("http://100.64.0.2:8765/"), RouteKind::Saved, false));
        assert!(!owner_port(&url("https://casa.jeff.hangar.dev.br/"), RouteKind::Connect, false), "Connect");
        assert!(!owner_port(&url("https://casa.jeff.hangar.dev.br/"), RouteKind::Saved, false), "Connect salvo como endereço");
        assert!(!owner_port(&url("https://casa--guest.jeff.hangar.dev.br/"), RouteKind::Saved, true), "site do convidado");
        assert!(!owner_port(&url("https://casa.tail.ts.net:8443/"), RouteKind::Tailscale, true), "Funnel do convidado");
        assert!(!owner_port(&url("http://192.168.0.7:8766/"), RouteKind::Saved, false), "porta do convidado");
        assert!(!owner_port(&url("http://127.0.0.1:8768/"), RouteKind::Here, false), "porta do Connect");
        assert!(!owner_port(&url("http://192.168.0.7:8765/"), RouteKind::Saved, true), "servidor de convite");
        assert!(!reaches_owner_port("http://page-ticket-undecided.example:8765"), "sem rota decidida");
    }

    #[test]
    fn a_decision_overtaken_by_a_reroute_is_not_written() {
        let saved = "https://casa-settle.example.com";
        let identity = key(saved).unwrap();
        let generation = with(|t| *t.entry(identity.clone()).or_default().rerouted.borrow());
        reroute(saved);
        assert!(!settle_route(&identity, route_of(saved), generation));
        assert_eq!(route_kind(saved), None, "a origem da decisão velha não fica gravada");
        assert!(settle_route(&identity, route_of(saved), generation.wrapping_add(1)));
        assert_eq!(route_kind(saved), Some(RouteKind::Saved));
    }

    fn route_notices(identity: &str) -> usize {
        ROUTE_NOTICES.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|key| *key == identity).count()
    }

    #[tokio::test]
    async fn the_page_request_leaves_by_the_saved_address_that_answered() {
        let (connect_posts, saved_posts) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let page = || json!({"open_url": "http://casa:8765/api/sessions/s/pages/p?ticket=t"});
        let counted = connect_posts.clone();
        let (connect, connect_server) = serve(move |req| match (req.method.as_str(), req.path()) {
            ("POST", "/api/sessions/s/file/page") => { counted.fetch_add(1, Ordering::SeqCst); (200, page(), None) }
            _ => (404, json!({}), None),
        }).await;
        let counted = saved_posts.clone();
        let (saved, saved_server) = serve(move |req| match (req.method.as_str(), req.path()) {
            ("GET", "/api/peers/identificador") => (200, json!({"identificador": "casa", "lan_url": ""}), None),
            ("POST", "/api/sessions/s/file/page") if req.bearer() == Some("owner") => { counted.fetch_add(1, Ordering::SeqCst); (200, page(), None) }
            _ => (404, json!({}), None),
        }).await;
        // Fora de `is_loopback`, para a rota contar como Connect.
        let connect = connect.replace("127.0.0.1", "0.0.0.0");
        seed(&saved, false, None, Some(&connect_route(&connect)), false);
        let api = Api::new(&saved, "owner").unwrap();
        set_route(&api.identity(), route_of(&connect));
        api.request_page("s", "/home/x/pagina.html").await.expect("a porta do dono atende");
        connect_server.abort();
        saved_server.abort();
        assert_eq!(connect_posts.load(Ordering::SeqCst), 0, "o bilhete não passa pelo Connect");
        assert_eq!(saved_posts.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_page_ticket_url_keeps_the_base_of_the_post_when_the_route_moves() {
        let (arrived, release) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
        let (signal, hold) = (arrived.clone(), release.clone());
        let (saved, saved_server) = serve(move |req| match (req.method.as_str(), req.path()) {
            ("GET", "/api/peers/identificador") => (200, json!({"identificador": "casa", "lan_url": ""}), None),
            ("POST", "/api/sessions/s/file/page") => {
                signal.notify_one();
                (200, json!({"open_url": "http://casa:8765/api/sessions/s/pages/p?ticket=t"}), Some(hold.clone()))
            }
            _ => (404, json!({}), None),
        }).await;
        let connect = "https://casa-page-move.jeff.hangar.dev.br";
        seed(&saved, false, None, Some(&connect_route(connect)), false);
        let api = Api::new(&saved, "owner").unwrap();
        set_route(&api.identity(), route_of(connect));
        let asking = api.clone();
        let task = tokio::spawn(async move { asking.request_page("s", "/home/x/pagina.html").await });
        arrived.notified().await;
        // Durante o POST a conexão cai e a nova decisão volta ao Connect, sem o salvo perguntado.
        forget(&api);
        set_route(&api.identity(), route_of(connect));
        release.notify_one();
        let opened = task.await.unwrap().expect("a porta do dono atende");
        saved_server.abort();
        assert_eq!(Url::parse(&opened).unwrap().origin(), route_of(&saved).origin(), "o bilhete abre onde foi criado");
    }

    #[tokio::test]
    async fn an_enroll_the_machine_could_not_store_is_asked_again() {
        let posts = Arc::new(AtomicUsize::new(0));
        let counted = posts.clone();
        let (saved, server) = serve(move |req| match (req.method.as_str(), req.path()) {
            ("GET", "/api/alcance") => (200, json!({"connect": "https://casa-store.jeff.hangar.dev.br"}), None),
            ("POST", "/api/connect/devices/self") if counted.fetch_add(1, Ordering::SeqCst) == 0 =>
                (503, json!({"detail": {"code": "connect_store_failed", "params": {}, "msg": "x"}}), None),
            ("POST", "/api/connect/devices/self") => (200, json!({"device_id": "dev-st", "token": "st"}), None),
            _ => (404, json!({}), None),
        }).await;
        let api = Api::new(&saved, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, Some(&Lan { url: String::new(), id: "casa".into() }), None, false);
        refresh_connect(api.clone()).await;
        assert_eq!(state(&identity), Some("idle"), "a máquina não gravou: nada foi emitido");
        refresh_connect(api.clone()).await;
        server.abort();
        assert_eq!(state(&identity), Some("active"));
        assert_eq!(posts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn revoking_another_device_waits_for_the_untried_saved_address() {
        let (saved, saved_server, count, _) = saved_that_answers().await;
        let connect = connect_route("https://casa-revoke.jeff.hangar.dev.br");
        seed(&saved, false, None, Some(&connect), false);
        let api = Api::new(&saved, "owner").unwrap();
        set_route(&api.identity(), route_of(&connect.url));
        let target = api.server_target(&reqwest::Method::DELETE, &["connect", "devices", "dev-2"], &[]).await;
        saved_server.abort();
        assert_eq!(target.origin(), api.base.origin(), "pelo Connect o aparelho só revoga o que ele aprovou");
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn what_connect_refuses_waits_for_the_saved_question_the_decision_left_running() {
        let (to_connect, to_test, release) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
        let asks = Arc::new(AtomicUsize::new(0));
        let (signal_connect, signal_test, held, counted) = (to_connect.clone(), to_test.clone(), release.clone(), asks.clone());
        let (saved, saved_server) = serve(move |req| match req.path() {
            "/api/peers/identificador" => {
                counted.fetch_add(1, Ordering::SeqCst);
                signal_connect.notify_one();
                signal_test.notify_one();
                (200, json!({"identificador": "casa", "lan_url": ""}), Some(held.clone()))
            }
            _ => (404, json!({}), None),
        }).await;
        // O Connect só prova depois de o salvo ser perguntado: a decisão fica nele com a pergunta ainda em curso.
        let (connect, connect_server) = serve(move |req| match req.path() {
            "/api/peers/prova" => {
                let (status, body, _) = prova(req, "casa", "owner", Some(("dev-1", "device-secret")));
                (status, body, Some(to_connect.clone()))
            }
            "/api/peers/identificador" => (200, json!({"identificador": "casa", "lan_url": ""}), None),
            _ => (404, json!({}), None),
        }).await;
        let connect = connect.replace("127.0.0.1", "0.0.0.0");
        seed(&saved, false, None, Some(&connect_route(&connect)), false);
        let api = Api::new(&saved, "owner").unwrap();
        let chosen = decide_by(&api, None, Some(connect_route(&connect)), Duration::default, Some(Duration::ZERO)).await;
        assert_eq!(chosen, route_of(&connect));
        set_route(&api.identity(), chosen);
        to_test.notified().await;
        let target = tokio::spawn({
            let api = api.clone();
            async move { api.server_target(&reqwest::Method::GET, &["alcance", "pareamento"], &[]).await }
        });
        for _ in 0..20 { tokio::task::yield_now().await; }
        assert!(!target.is_finished(), "espera a pergunta ao salvo que a decisão deixou correndo");
        release.notify_one();
        let target = target.await.unwrap();
        for task in [saved_server, connect_server] { task.abort(); }
        assert_eq!(target.origin(), api.base.origin());
        assert_eq!(asks.load(Ordering::SeqCst), 1, "nenhuma segunda pergunta");
    }

    #[tokio::test]
    async fn a_silent_saved_address_redraws_the_offer_it_took_away() {
        let saved = elsewhere().await;
        let connect = connect_route("https://casa-redraw.jeff.hangar.dev.br");
        seed(&saved, false, None, Some(&connect), false);
        let api = Api::new(&saved, "owner").unwrap();
        set_route(&api.identity(), route_of(&connect.url));
        assert!(may_reach_owner_port(&api.identity()));
        let before = route_notices(&api.identity());
        reach_owner(&api).await;
        assert!(!may_reach_owner_port(&api.identity()));
        assert_eq!(route_notices(&api.identity()), before + 1, "a tela redesenha sem a oferta");
    }

    #[tokio::test]
    async fn a_saved_answer_from_an_undone_decision_does_not_count() {
        let (asked, release) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
        let (signal, held) = (asked.clone(), release.clone());
        let (saved, saved_server) = serve(move |req| match req.path() {
            "/api/peers/identificador" => { signal.notify_one(); (200, json!({"identificador": "casa", "lan_url": ""}), Some(held.clone())) }
            _ => (404, json!({}), None),
        }).await;
        let connect = connect_route("https://casa-stale.jeff.hangar.dev.br");
        seed(&saved, false, None, Some(&connect), false);
        let api = Api::new(&saved, "owner").unwrap();
        set_route(&api.identity(), route_of(&connect.url));
        let pending = tokio::spawn({
            let api = api.clone();
            async move { reach_owner(&api).await }
        });
        asked.notified().await;
        // A rede mudou com a pergunta em curso, e a nova decisão ficou no Connect sem perguntar ao salvo.
        forget(&api);
        set_route(&api.identity(), route_of(&connect.url));
        release.notify_one();
        pending.await.unwrap();
        saved_server.abort();
        assert!(!reaches_owner_port(&api.identity()), "a resposta era da decisão desfeita");
        assert!(may_reach_owner_port(&api.identity()), "a decisão nova ainda pergunta ao salvo");
    }

    #[tokio::test]
    async fn the_first_connect_announcement_retries_a_list_opened_by_the_saved_address() {
        let connect = closed().await;
        let api = Api::new(&elsewhere().await, "owner").unwrap();
        let identity = api.identity();
        seed(&identity, false, None, Some(&connect_route(&connect)), false);
        // A prova do Connect falhou na decisão: a lista abriu pelo salvo.
        set_route(&identity, api.base.clone());
        let first = rerouted(&api);
        connect_event(api.clone(), Some(authority(&connect))).await;
        assert!(first.has_changed().unwrap(), "o Connect anunciado ganha outra decisão");
        assert_eq!(route_kind(&identity), None);
        // Uma vez só: a próxima abertura da lista, de novo pelo salvo, não reconecta.
        set_route(&identity, api.base.clone());
        let second = rerouted(&api);
        connect_event(api.clone(), Some(authority(&connect))).await;
        assert!(!second.has_changed().unwrap());
    }

    #[test]
    fn only_clean_https_is_a_connect_address() {
        assert_eq!(connect_announced("https://casa.jeff.hangar.dev.br/").as_deref(), Some("https://casa.jeff.hangar.dev.br"));
        for raw in ["http://casa.example", "https://u:p@casa.example", "https://casa.example/?x=1", "https://casa.example/#a", "nada"] {
            assert_eq!(connect_announced(raw), None, "{raw}");
        }
    }
}
