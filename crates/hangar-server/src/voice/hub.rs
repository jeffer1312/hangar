//! Uma chamada por servidor; o aparelho que abriu por último é o dono. Sem dono, a chamada espera um prazo e encerra.
use super::call::{CallOptions, Spawn, Voice};
use super::google::{self, AgyHost, GoogleCalls, Reach, Served};
use super::controller::{Controller, DeviceLink};
use super::machines::{Machines, SelfApi};
use super::organizer::{guest_tools_for, tools_for};
use super::protocol::{ClientMsg, Screen, ServerMsg, ToController};
use super::rpc::Rpc;
use super::settings::{self, Provider, VOICES, VoiceSettings};
use crate::accounts::AccountService;
use crate::routes::AppState;
use hangar_voice::google::GoogleOptions;
use serde_json::Value;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, atomic::{AtomicBool, AtomicU64, Ordering}};
use std::time::Duration;
use tokio::sync::mpsc;

/// Sobe um app-server por chamada; o teste troca pelo falso.
pub type SpawnFactory = Arc<dyn Fn() -> Spawn + Send + Sync>;

const GRACE: Duration = Duration::from_secs(120);

/// O que o teste injeta: pastas próprias, prazos curtos, app-server falso e contas fixas.
pub struct TestParts {
    pub home: PathBuf, pub claude_dir: PathBuf, pub grace: Duration,
    pub spawn: Option<SpawnFactory>, pub accounts: Option<Vec<String>>,
}

/// Quem fala na chamada. O convidado com login usa a conta Codex da voz do dono, mas age com o token e a pasta dele.
#[derive(Clone, Debug)]
pub enum Identity { Owner, Guest { id: String, token: String, root: PathBuf } }

impl Identity {
    pub fn from_login(login: Option<&crate::login_guests::gate::Login>) -> Self {
        login.map_or(Self::Owner, |l| Self::Guest { id: l.guest.id.clone(), token: l.token.clone(), root: l.guest.root.clone() })
    }

    /// A mesma pessoa: vê a chamada dela e muda as configurações dela.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Owner, Self::Owner) => true,
            (Self::Guest { id: a, .. }, Self::Guest { id: b, .. }) => a == b,
            _ => false,
        }
    }

    /// O que acontece com a chamada viva de `self` quando `new` chega.
    fn arrival(&self, new: &Self) -> Arrival {
        match (self, new) {
            (Self::Owner, Self::Owner) => Arrival::TakeOver,
            // A chamada guarda o token e a pasta: outro acesso nunca segue com o velho.
            (Self::Guest { id: a, token: ta, root: ra }, Self::Guest { id: b, token: tb, root: rb }) if a == b =>
                if ta == tb && ra == rb { Arrival::TakeOver } else { Arrival::Replace(ServerMsg::Taken) },
            (Self::Guest { .. }, Self::Owner) => Arrival::Replace(ServerMsg::Error { code: "owner_took_call".into(), detail: None }),
            _ => Arrival::Busy,
        }
    }

    pub fn is_owner(&self) -> bool { matches!(self, Self::Owner) }

    /// Configurações, memória, conversas e planos: os do dono onde sempre estiveram, os do convidado à parte.
    pub fn voice_dir(&self, home: &Path) -> PathBuf {
        match self {
            Self::Owner => settings::voice_dir(home),
            Self::Guest { id, .. } => settings::voice_dir(home).join("convidados").join(id),
        }
    }
}

enum Arrival { TakeOver, Busy, Replace(ServerMsg) }

struct LiveCall {
    call_id: u64,
    who: Identity,
    /// Dono atual; muda a cada aparelho que assume.
    epoch: u64,
    client: String,
    /// Fica aqui a chamada inteira: o controlador encerra quando o canal fecha.
    to_controller: mpsc::UnboundedSender<ToController>,
    link: DeviceLink,
    /// De onde o aparelho dono conectou: a voz do Google responde a oferta dele por aí.
    device: DeviceAddress,
}

type DeviceAddress = Arc<Mutex<Option<IpAddr>>>;

/// Espera depois de uma leitura falha da lista de vozes.
const VOICE_LIST_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

pub struct VoiceHub {
    home: PathBuf,
    claude_dir: PathBuf,
    env_jev_key: Option<String>,
    grace: Duration,
    /// Contas do teste; `None` pergunta ao catálogo.
    accounts: Option<Vec<String>>,
    spawn: Option<SpawnFactory>,
    /// A API pública deste servidor; gravada quando o listener sobe.
    own: OnceLock<SelfApi>,
    live: Mutex<Option<LiveCall>>,
    /// Dois aparelhos abrindo juntos não sobem duas chamadas.
    opening: tokio::sync::Mutex<()>,
    /// `CallOptions::spoken_turn` da chamada do dono.
    spoken_turn: Arc<AtomicBool>,
    next: AtomicU64,
    /// Vozes que o Codex instalado aceita, lidas dele uma vez, e quando a última leitura falhou. A trava assíncrona faz
    /// pedidos simultâneos esperarem a mesma leitura em vez de subir um app-server cada.
    voices: tokio::sync::Mutex<(Option<Vec<String>>, Option<std::time::Instant>)>,
    google: GoogleCalls,
}

/// O que a conexão do aparelho recebe ao virar dono.
pub struct Attached { pub epoch: u64, pub from_call: mpsc::UnboundedReceiver<ServerMsg> }

/// O `hello` do aparelho.
pub struct Hello { pub client: String, pub screen: Option<Screen>, pub caps: Vec<String>, pub actions: Vec<Value>,
    /// O endereço dele, já sem o proxy.
    pub address: Option<IpAddr> }

impl Default for VoiceHub {
    fn default() -> Self { Self::new() }
}

impl VoiceHub {
    pub fn new() -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        let claude_dir = settings::claude_dir(&home);
        let hub = Self::with_parts(TestParts { home, claude_dir, grace: GRACE, spawn: None, accounts: None });
        Self { env_jev_key: settings::env_jev_key(), ..hub }
    }

    /// Sem a chave do Jev do ambiente: o teste nunca fala com o Jev de verdade.
    pub fn with_parts(p: TestParts) -> Self {
        Self { home: p.home, claude_dir: p.claude_dir, env_jev_key: None, grace: p.grace, accounts: p.accounts, spawn: p.spawn,
            own: OnceLock::new(), live: Mutex::new(None), opening: tokio::sync::Mutex::new(()), spoken_turn: Arc::default(), next: AtomicU64::new(0),
            voices: tokio::sync::Mutex::new((None, None)), google: GoogleCalls::default() }
    }

    pub fn home(&self) -> &Path { &self.home }

    pub(crate) fn google(&self) -> &GoogleCalls { &self.google }

    /// Se a voz do Google serve nesta máquina. O teste, que traz as próprias contas, nunca pergunta ao `agy` de verdade.
    pub(crate) async fn google_reach(&self, st: &Arc<AppState>) -> Reach {
        if self.accounts.is_some() { return Reach::NoAgy; }
        let st = st.clone();
        tokio::task::spawn_blocking(move || google::reach(&st)).await.unwrap_or(Reach::NoAgy)
    }

    /// As vozes do Codex e se a lista é dele (`true`) ou a fixa de reserva. A primeira leitura sobe um app-server e fica
    /// guardada; falha espera `VOICE_LIST_RETRY` antes de tentar de novo.
    pub async fn voices(&self, st: &AppState, account: &str) -> (Vec<String>, bool) {
        let mut cache = self.voices.lock().await;
        if let Some(known) = &cache.0 { return (known.clone(), true); }
        let fixed = || (VOICES.map(str::to_owned).to_vec(), false);
        if cache.1.is_some_and(|at| at.elapsed() < VOICE_LIST_RETRY) { return fixed(); }
        let read = match self.spawn_for(st, account).await {
            Ok(spawn) => super::rpc::fetch_voices(spawn, std::time::Duration::from_secs(8)).await,
            Err(_) => None,
        };
        match read {
            Some(list) => { super::log(format!("voice list read count={}", list.len())); cache.0 = Some(list.clone()); (list, true) }
            None => { super::log("voice list unreadable: fixed list"); cache.1 = Some(std::time::Instant::now()); fixed() }
        }
    }

    /// A voz salva pode ir à chamada: pela lista do Codex já lida, ou por ele mesmo na abertura.
    fn voice_allowed(&self, voice: &str) -> bool {
        self.voices.try_lock().map_or(true, |cache| super::rpc::voice_allowed(cache.0.as_deref(), voice))
    }

    pub fn claude_dir(&self) -> &Path { &self.claude_dir }

    pub fn env_jev_key(&self) -> Option<String> { self.env_jev_key.clone() }

    /// `Account.id` é o nome que as sessões gravam em `codex_account`.
    /// `None`: o catálogo não pôde ser lido, o que não é o mesmo que não ter conta.
    pub async fn account_ids(&self, accounts: &AccountService) -> Option<Vec<String>> {
        if let Some(ids) = &self.accounts { return Some(ids.clone()); }
        let accounts = accounts.clone();
        match tokio::task::spawn_blocking(move || accounts.visible_codex_accounts()).await {
            Ok(Ok(list)) => Some(list.into_iter().map(|a| a.id).collect()),
            Ok(Err(e)) => { super::log(format!("voice codex accounts unreadable status={}", e.status)); None }
            Err(_) => { super::log("voice codex accounts read panicked"); None }
        }
    }

    pub fn set_self(&self, addr: SocketAddr, token: &str) { let _ = self.own.set(SelfApi::new(addr, token)); }

    /// A chamada do dono está no turno de uma fala nova dele.
    pub fn spoken_turn(&self) -> &Arc<AtomicBool> { &self.spoken_turn }

    /// O número da chamada aberta do dono.
    pub(crate) fn owner_call(&self) -> Option<u64> { self.lock().as_ref().filter(|call| call.who.is_owner()).map(|call| call.call_id) }

    /// Conta à chamada `call` algo que o servidor fez por ela. O fim de uma ferramenta de chamada que já acabou não entra na seguinte.
    pub(crate) fn tell(&self, call: u64, msg: ToController) {
        if let Some(live) = &*self.lock() && live.call_id == call && live.who.is_owner() { let _ = live.to_controller.send(msg); }
    }

    pub fn self_api(&self) -> Option<SelfApi> { self.own.get().cloned() }

    fn lock(&self) -> MutexGuard<'_, Option<LiveCall>> { self.live.lock().unwrap_or_else(|e| e.into_inner()) }

    /// `(ativa, cliente dono)`; a chamada de outra pessoa não aparece.
    pub fn call_status(&self, who: &Identity) -> (bool, Option<String>) {
        match &*self.lock() { Some(call) if call.who.same(who) => (true, Some(call.client.clone())), _ => (false, None) }
    }

    /// Modelos novos valem já; voz e conta, na próxima chamada.
    pub fn apply_settings(&self, who: &Identity, chosen: &VoiceSettings) {
        if let Some(call) = &*self.lock() && call.who.same(who) { let _ = call.to_controller.send(ToController::Models(chosen.organizer.clone())); }
    }

    /// Bloqueia. A conta Codex do convidado é sempre a da voz do dono.
    pub fn settings_for(&self, who: &Identity) -> VoiceSettings {
        let mut chosen = settings::read_settings(&who.voice_dir(&self.home));
        if !who.is_owner() { chosen.codex_account = settings::read_settings(&settings::voice_dir(&self.home)).codex_account; }
        chosen
    }

    /// O aparelho vira dono: assume a chamada viva ou abre uma. `Err` é o código que vai ao aparelho.
    pub async fn attach(self: &Arc<Self>, st: &Arc<AppState>, hello: Hello, who: Identity) -> Result<Attached, &'static str> {
        let _opening = self.opening.lock().await;
        let (owner, from_call) = mpsc::unbounded_channel();
        let epoch = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let Hello { client, screen, caps, actions, address } = hello;
        let device_hello = ClientMsg::Hello { client: client.clone(), screen: screen.clone(), caps: caps.clone(), actions };
        {
            let mut live = self.lock();
            if let Some(call) = live.as_mut().filter(|c| !c.to_controller.is_closed()) {
                match call.who.arrival(&who) {
                    Arrival::Busy => { log_owner("voice refused: call of another person", &client); return Err("busy"); }
                    Arrival::Replace(told) => {
                        log_owner("voice call ended for a new access", &client);
                        call.link.send(told);
                        call.link.send(ServerMsg::Closed);
                        let _ = call.to_controller.send(ToController::Device(ClientMsg::Stop));
                        *live = None;
                    }
                    Arrival::TakeOver => {}
                }
            }
            if let Some(call) = live.as_mut().filter(|c| !c.to_controller.is_closed()) {
                log_owner("voice call taken over", &client);
                if let Some(old) = call.link.replace_owner(owner, caps, screen) { let _ = old.send(ServerMsg::Taken); }
                (call.epoch, call.client) = (epoch, client);
                *call.device.lock().unwrap_or_else(|e| e.into_inner()) = address;
                // A oferta que o aparelho manda em seguida vira a passagem da conversa falada para ele.
                let _ = call.to_controller.send(ToController::OwnerChanged);
                let _ = call.to_controller.send(ToController::Device(device_hello));
                return Ok(Attached { epoch, from_call });
            }
            *live = None;
        }
        let (hub, reader) = (self.clone(), who.clone());
        let (gate, chosen) = tokio::task::spawn_blocking(move || {
            (settings::read_gate(&hub.home, &hub.claude_dir, hub.env_jev_key.clone()), hub.settings_for(&reader))
        }).await.map_err(|_| "failed")?;
        let google = who.is_owner() && chosen.provider == Provider::Google;
        let spawn = if google {
            if let Some(code) = self.google_reach(st).await.refusal() { return Err(code); }
            None
        } else { Some(self.spawn_for(st, &chosen.codex_account).await?) };
        let Some(own) = self.self_api() else { super::log("voice refused: own api not ready"); return Err("failed") };
        // O convidado passa pelo porteiro com o token dele: só as sessões que ele vê, na pasta dele, nesta máquina.
        let (own, peers, jev, guest_root) = match &who {
            Identity::Owner => (own, st.peers.clone(), gate.jev, None),
            Identity::Guest { token, root, .. } => (own.with_token(token),
                Arc::new(crate::groups::peers::PeerClient::new(crate::groups::peers::PeerBook::new(None))), None, Some(root.clone())),
        };
        let name = screen.as_ref().map(|s| s.name.clone()).unwrap_or_default();
        let target_server = screen.as_ref().map(|s| s.server.clone()).unwrap_or_default();
        let context = if name.is_empty() { "Nenhuma sessão aberta na tela.".to_owned() } else { format!("A sessão na tela agora é {name}.") };
        let hangar_mcp = if who.is_owner() { own.voice_mcp(&st.cfg.internal_secret) } else { None };
        if who.is_owner() && hangar_mcp.is_none() { super::log("voice mcp off: no random bytes for the signature"); }
        let call_id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (assistant, round) = match &who {
            Identity::Owner => { let (kit, round) = super::assistant_kit::kit(st, &own, call_id).await; (Some(kit), round) }
            Identity::Guest { .. } => (None, None),
        };
        let spoken_turn = if who.is_owner() { self.spoken_turn.clone() } else { Arc::default() };
        let tools = if who.is_owner() { tools_for(&caps) } else { guest_tools_for(&caps) };
        let options = CallOptions { voice: chosen.voice.filter(|v| self.voice_allowed(v)), context, target: name, target_server,
            organizer: chosen.organizer, tools, voice_dir: who.voice_dir(&self.home),
            audio_grace: self.grace, hangar_mcp, command_limit: super::call::COMMAND_LIMIT, result_silence: super::organizer::RESULT_SILENCE,
            style: chosen.style, guest_root: guest_root.clone(), assistant, spoken_turn };
        let (events_tx, events) = async_channel::unbounded();
        let device: DeviceAddress = Arc::new(Mutex::new(address));
        let voice = match spawn {
            Some(spawn) => Voice::start(options, spawn, events_tx),
            None => {
                let (door, tools, served) = google::door(Served::new(st, round.as_ref().map(|round| round.token.clone())));
                let host = Arc::new(AgyHost::new(st.clone(), door));
                Voice::start_google(GoogleOptions { call: options, host, tools, served, device: device.clone() }, events_tx)
            }
        };
        // Sem id fica vazio: o aparelho mostra o nome que ele mesmo dá a este servidor.
        let own_label = st.groups.as_ref().map(|g| g.server_id().to_owned()).unwrap_or_default();
        let machines = Arc::new(Machines { own, peers, own_label, guest_root });
        let link = DeviceLink::default();
        link.replace_owner(owner, caps, screen);
        let controller = Controller::new(voice, machines, jev, link.clone(), st.diag.clone());
        let (to_controller, from_device) = mpsc::unbounded_channel();
        let _ = to_controller.send(ToController::Device(device_hello));
        log_owner("voice call opened", &client);
        *self.lock() = Some(LiveCall { call_id, who, epoch, client, to_controller, link, device });
        let (hub, telemetry, opened) = (self.clone(), st.telemetry.clone(), std::time::Instant::now());
        tokio::spawn(async move {
            let ended = controller.run(events, from_device).await;
            drop(round);
            hub.ended(call_id);
            // A chamada inteira, também a que passou de um aparelho a outro, com o que a encerrou.
            if let Some(telemetry) = telemetry {
                use hangar_telemetry::events::{Code, Dims, Event, VOICE_ENDS};
                telemetry.duration(Event::VoiceCall, Dims::new().with("end", Code::known(ended, VOICE_ENDS)), opened.elapsed());
            }
        });
        Ok(Attached { epoch, from_call })
    }

    /// Mensagem do aparelho: só a do dono atual chega à chamada. `false` = quem mandou já não é o dono.
    pub fn forward(&self, epoch: u64, msg: ClientMsg) -> bool {
        match &*self.lock() {
            Some(call) if call.epoch == epoch => { let _ = call.to_controller.send(ToController::Device(msg)); true }
            _ => { super::log("voice message from a former owner dropped"); false }
        }
    }

    /// A conexão do dono caiu: a chamada espera outro aparelho pelo prazo e então encerra.
    pub fn detach(self: &Arc<Self>, epoch: u64) {
        let mut live = self.lock();
        let Some(call) = live.as_mut().filter(|c| c.epoch == epoch) else { return };
        call.link.clear_owner();
        let _ = call.to_controller.send(ToController::Detached);
        let (hub, call_id, grace) = (self.clone(), call.call_id, self.grace);
        super::log("voice owner detached: grace started");
        tokio::spawn(async move {
            tokio::time::sleep(grace).await;
            let mut live = hub.lock();
            if live.as_ref().is_some_and(|c| c.call_id == call_id && c.epoch == epoch) {
                super::log("voice grace over: stopping the call");
                if let Some(call) = live.take() { let _ = call.to_controller.send(ToController::Device(ClientMsg::Stop)); }
            }
        });
    }

    /// O controlador terminou. O fim atrasado de uma chamada velha nunca limpa a nova.
    fn ended(&self, call_id: u64) {
        let mut live = self.lock();
        if live.as_ref().is_some_and(|c| c.call_id == call_id) && let Some(call) = live.take() {
            super::log("voice call ended");
            call.link.send(ServerMsg::Closed);
        }
    }

    /// O app-server da conta escolhida. Conta que sumiu recusa, nunca cai na padrão.
    pub(crate) async fn spawn_for(&self, st: &AppState, account_id: &str) -> Result<Spawn, &'static str> {
        if let Some(ids) = &self.accounts && !ids.iter().any(|id| id == account_id) { return Err("account_missing"); }
        if let Some(factory) = &self.spawn { return Ok(factory()); }
        let (accounts, id) = (st.accounts.clone(), account_id.to_owned());
        let command = tokio::task::spawn_blocking(move || -> Result<tokio::process::Command, &'static str> {
            // Codex primeiro: sem ele a conta padrão some da lista e a recusa diria "conta" em vez de "Codex".
            let mut command = accounts.codex_command().ok_or("codex_missing")?;
            let list = accounts.visible_codex_accounts().map_err(|e| {
                super::log(format!("voice codex accounts unreadable status={}", e.status));
                "account_missing"
            })?;
            let account = list.into_iter().find(|a| a.id == id).ok_or("account_missing")?;
            if !account.is_default { command.args(["-c", r#"cli_auth_credentials_store="file""#]); }
            // Fala nova cancelaria a resposta em andamento: quem falasse sem parar nunca ouviria nada.
            command.args(["-c", "features.instant_interrupt=false"]);
            // As conversas da voz já desligam cada plugin; no processo, evita conferir os marketplaces ao subir.
            command.args(["-c", "features.plugins=false"]);
            command.arg("app-server").env_clear().envs(accounts.env.codex(&account));
            Ok(command)
        }).await.map_err(|_| "failed")??;
        // Largar o `Rpc` (fim da chamada) derruba o app-server e o grupo dele.
        Ok(Box::new(move || Box::pin(Rpc::spawn(command))))
    }
}

/// Só o tipo de cliente (`pwa`, `native`), nunca texto do aparelho além disso.
fn log_owner(what: &str, client: &str) {
    let client = if matches!(client, "pwa" | "native") { client } else { "other" };
    super::log(format!("{what} client={client}"));
}
