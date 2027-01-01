//! `ListHub`: a lista do dono no Rust (`GET /api/sessions` e `/api/sessions/events`). Um produtor
//! por servidor, ligado enquanto houver lista aberta: tique de 1,5 s depois do trabalho (descoberta,
//! fatos do Python, classificação, decoração e rebaixamento, tudo pela ponte), assinatura, e JSON
//! só quando ela muda. Cada conexão só lê o último publicado. Contrato público do `list_events`
//! (`sse.py`): `sessions`, `list_error` uma vez na transição, `shortcut_terminals`, `nav` uma vez
//! por conexão, `ping` a cada 8 s e comentário a cada 15 s. O convidado da 8766 lê o mesmo produtor,
//! recortado ao token dele, e não conta como lista do dono. Quem anuncia `list_delta=1` recebe em `sessions` só o que
//! mudou desde o último quadro da própria conexão (`session_list`).
//!
//! Entre os tiques, o produtor observa as pastas de estado das contas (marcador, registro nativo,
//! pergunta aberta): escrita nelas reclassifica só a sessão do arquivo e publica na hora, com a
//! rajada juntada em 150 ms. O observador que falha vai ao diário e o tique continua valendo.
use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use hangar_api::session::SessionRow;
use hangar_api::status::{ConnectStage, ConnectStep};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

pub use super::bridge::HeadlessSource;
use super::bridge::{ListBridge, ListError, Partial, Produced, TICK};
use super::facts_files;
use super::session_list::ListView;
use super::sig;
use crate::connect::supervisor::{Status as ConnectStatus, Supervisor};
use crate::devices::Registry;
use crate::diag::DiagClient;
use crate::routes::{AppState, cors, pass, who};
use crate::share::ShareState;
use crate::share::access_requests::{AccessRequests, Request as AccessRequest};
use crate::share::store::{Guest, Kind};
use crate::tail::{comment_frame, ping_frame, sse_frame};

const PING_EVERY: Duration = Duration::from_secs(8);
const COMMENT_EVERY: Duration = Duration::from_secs(15);
/// Envio preso por 30 s fecha a conexão, como o `send_timeout` do Python.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// Janela que junta uma rajada de escritas numa rodada só.
const COALESCE: Duration = Duration::from_millis(150);
/// Avisos de arquivo entre duas rodadas; cheia, os avisos se perdem e a rodada é a inteira.
const WAKE_QUEUE: usize = 256;

/// O que o produtor publicou por último, em quadros prontos: cada conexão só clona o `Bytes`.
/// Os `*_seq` andam quando o quadro deve sair de novo.
#[derive(Clone, Default)]
struct Published {
    sessions: Option<Bytes>,
    sessions_seq: u64,
    /// As linhas do quadro `sessions`, para quem recebe só a diferença.
    view: Option<ListView>,
    /// A produção do quadro `sessions` (só `Arc`s): cada convidado recorta as linhas dele.
    rows: Option<Produced>,
    /// Código e quadro enquanto a lista está em erro.
    error: Option<(&'static str, Bytes)>,
    error_seq: u64,
    shortcuts: Option<Bytes>,
    shortcuts_seq: u64,
    /// `{state}` do chaveiro desta máquina; só o dono recebe.
    keyring: Option<Bytes>,
    keyring_seq: u64,
    /// `{accounts}` das contas Claude com o login perto de vencer; só o dono recebe.
    login_expiring: Option<Bytes>,
    login_expiring_seq: u64,
    /// Etiquetas de máquina e contas; só o dono recebe.
    tags: Option<Bytes>,
    tags_seq: u64,
    /// Avisos da CLI ignorados nesta máquina; só o dono recebe.
    notice_ignores: Option<Bytes>,
    notice_ignores_seq: u64,
    /// Escolha de esconder as filhas; só o dono recebe.
    hide_children: Option<Bytes>,
    hide_children_seq: u64,
    /// Janelas flutuantes dos clientes do canal IPC externo; só o dono recebe.
    floats: Option<Bytes>,
    floats_seq: u64,
    /// Resumo da revisão do trabalho de cada sessão atual; só o dono recebe.
    work_reviews: Option<Bytes>,
    work_reviews_seq: u64,
    /// Aparelhos que já abriram a lista; só o dono recebe.
    devices: Option<Bytes>,
    devices_seq: u64,
    /// (nome, `ts` do pedido, quadro `{name, url}`)
    nav: Arc<Vec<(String, f64, Bytes)>>,
    /// `{state, requests}` do cofre desta máquina; só o dono recebe.
    vault: Option<Bytes>,
    vault_seq: u64,
    /// Pedidos de aprovação das integrações MCP desta máquina; só o dono recebe.
    integrations_approvals: Option<Bytes>,
    integrations_approvals_seq: u64,
    /// `{drafts}` dos rascunhos de WhatsApp pendentes; só o dono recebe.
    whatsapp_outbox: Option<Bytes>,
    whatsapp_outbox_seq: u64,
    /// `{host}` do Connect que os apps podem usar, ou `null`; só o dono recebe.
    connect: Option<Bytes>,
    connect_seq: u64,
    /// `{messages_changed, open_cards}` do Assistente desta máquina; só o dono recebe.
    assistant: Option<Bytes>,
    assistant_seq: u64,
    /// `{active, finished}` da bancada; só o dono recebe.
    bench: Option<Bytes>,
    bench_seq: u64,
    /// `{requests}` das sessões que pedem para ligar o assistente próprio; só o dono recebe.
    own_assistant: Option<Bytes>,
    own_assistant_seq: u64,
    /// `MusicState` do que toca nesta máquina; só o dono recebe.
    music: Option<Bytes>,
    music_seq: u64,
}

impl Published {
    /// As linhas para quem decide pela ausência (sessão sumida é sessão fechada). Com as transferências sem leitura
    /// falta gente: a lista aparece na tela e aqui não vale.
    fn complete_rows(&self) -> Option<Arc<Vec<SessionRow>>> {
        if self.error.is_some() { return None; }
        self.rows.as_ref().filter(|p| !p.facts.unknown).map(|p| p.rows.clone())
    }
}

/// `clients`: listas do dono (o que o Python conta como app aberto); `guests`, as da 8766 e a
/// assinatura interna do retorno da filha ligada: mantêm o produtor ligado sem contar como app aberto.
/// `music`: as do dono que pediram a música (`music=1`), as únicas que ligam o produtor dela.
#[derive(Default)]
struct Refs { clients: u32, guests: u32, music: u32, running: bool }

/// Retratos do `GET` guardados à espera da lista ao vivo.
const HANDED_MAX: usize = 8;
/// O retrato entregue pelo `GET`, que a lista ao vivo aberta em seguida devolve em `list_rev`.
const LIST_REV: &str = "x-hangar-list-rev";

pub struct ListHub {
    tx: watch::Sender<Arc<Published>>,
    refs: Mutex<Refs>,
    /// Quem leu (`viewer`) e o retrato que o `GET` lhe deu.
    handed: Mutex<VecDeque<(String, ListView)>>,
    /// Pedidos do cofre (`vault::requests`); o padrão é um canal sem quem escreva.
    vault: watch::Receiver<Arc<crate::vault::requests::Feed>>,
    /// Pedidos de aprovação das integrações MCP; o padrão é um canal sem quem escreva.
    integrations_approvals: watch::Receiver<Arc<hangar_integrations::approvals::ApprovalFeed>>,
    /// Rascunhos de WhatsApp pendentes; ligado por `whatsapp_outbox::spawn`, na subida.
    whatsapp: std::sync::OnceLock<OutboxFeed>,
    /// Ligado na primeira lista do dono (`events`).
    connect: std::sync::OnceLock<Arc<Supervisor>>,
    /// O Assistente, a pasta do banco dele e o observador da aparência; ligado na primeira lista do dono (`events`).
    assistant: std::sync::OnceLock<(Arc<crate::assistant::Assistant>, PathBuf, crate::assistant::look::Feed)>,
    /// O andamento da bancada; ligado com o estado do servidor.
    bench: std::sync::OnceLock<watch::Receiver<hangar_bench::Feed>>,
    /// Pedidos para ligar o assistente próprio; ligado com o estado do servidor.
    own_assistant: std::sync::OnceLock<OwnAssistantFeed>,
    /// Chaveiro desta máquina: a lista do dono publica o estado dele.
    pub keyring: Arc<crate::keyring::Keyring>,
    /// Etiquetas de máquina e contas: a lista do dono publica o evento `tags`.
    pub tags: crate::tags::Feed,
    /// Avisos da CLI ignorados nesta máquina: a lista do dono publica o evento `notice_ignores`.
    pub notice_ignores: crate::notice_ignores::Feed,
    /// Escolha de esconder as filhas: a lista do dono publica o evento `hide_children`.
    pub hide_children: crate::hide_children::Feed,
    /// Produtor da música; lê só enquanto há lista do dono aberta.
    music: std::sync::OnceLock<Arc<hangar_music::feed::Feed>>,
}

impl Default for ListHub {
    fn default() -> Self {
        Self {
            tx: watch::channel(Arc::default()).0,
            refs: Mutex::default(),
            handed: Mutex::default(),
            vault: watch::channel(Arc::default()).1,
            integrations_approvals: watch::channel(Arc::default()).1,
            whatsapp: std::sync::OnceLock::new(),
            connect: std::sync::OnceLock::new(),
            assistant: std::sync::OnceLock::new(),
            bench: std::sync::OnceLock::new(),
            own_assistant: std::sync::OnceLock::new(),
            keyring: Arc::new(crate::keyring::Keyring::system()),
            tags: Default::default(),
            notice_ignores: Default::default(),
            hide_children: Default::default(),
            music: std::sync::OnceLock::new(),
        }
    }
}

/// Uma lista aberta; solta a contagem ao cair.
struct Subscription { hub: Arc<ListHub>, rx: watch::Receiver<Arc<Published>>, owner: bool, music: bool }

impl Drop for Subscription {
    fn drop(&mut self) {
        let mut r = lock(&self.hub.refs);
        let n = if self.owner { &mut r.clients } else { &mut r.guests };
        *n = n.saturating_sub(1);
        if self.music { r.music = r.music.saturating_sub(1); }
    }
}

/// A lista do dono pede a música (`music=1`): só o app desta máquina a mostra.
fn wants_music(query: Option<&str>) -> bool {
    crate::auth::query_param(query, "music").as_deref() == Some("1")
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl ListHub {
    pub fn with_feeds(
        vault: watch::Receiver<Arc<crate::vault::requests::Feed>>,
        integrations_approvals: watch::Receiver<Arc<hangar_integrations::approvals::ApprovalFeed>>,
    ) -> Self {
        Self { vault, integrations_approvals, ..Self::default() }
    }

    /// A primeira ligação vale: o WhatsApp do servidor é um só.
    pub fn bind_whatsapp(&self, outbox: watch::Receiver<Option<Arc<hangar_whatsapp::outbox::Feed>>>) { let _ = self.whatsapp.set(outbox); }

    /// A primeira ligação vale: o Connect do servidor é um só.
    pub fn bind_connect(&self, supervisor: &Arc<Supervisor>) { let _ = self.connect.set(supervisor.clone()); }

    /// A primeira ligação vale: a bancada do servidor é uma só.
    pub fn bind_bench(&self, feed: watch::Receiver<hangar_bench::Feed>) { let _ = self.bench.set(feed); }

    /// A primeira ligação vale: os pedidos do servidor são de uma fila só.
    pub fn bind_own_assistant(&self, feed: OwnAssistantFeed) { let _ = self.own_assistant.set(feed); }

    /// A primeira ligação vale: o Assistente do servidor é um só. Dentro do runtime: o observador da aparência nasce aqui.
    pub fn bind_assistant(&self, assistant: &Arc<crate::assistant::Assistant>, hangar_dir: &Path) {
        self.assistant.get_or_init(|| (assistant.clone(), hangar_dir.to_path_buf(), crate::assistant::look::Feed::start(hangar_dir)));
    }

    fn hand_out(&self, viewer: String, view: &ListView) {
        let mut handed = lock(&self.handed);
        if handed.len() == HANDED_MAX { handed.pop_front(); }
        handed.push_back((viewer, view.clone()));
    }

    /// Serve a uma conexão só: a URL repetida depois de uma queda traria um retrato que o cliente já trocou.
    fn take_handed(&self, viewer: &str, rev: &str) -> Option<ListView> {
        let mut handed = lock(&self.handed);
        let at = handed.iter().position(|(owner, view)| owner == viewer && view.rev() == rev)?;
        handed.remove(at).map(|(_, view)| view)
    }

    /// A primeira ligação vale: o produtor da música do servidor é um só.
    pub fn bind_music(&self, feed: &Arc<hangar_music::feed::Feed>) { let _ = self.music.set(feed.clone()); }

    fn subscribe(self: &Arc<Self>, list: &Arc<ListBridge>, devices: &Arc<Registry>, diag: &DiagClient, owner: bool, music: bool) -> Subscription {
        let (subscription, start) = self.join(owner, music);
        if start { tokio::spawn(supervise(self.clone(), list.clone(), devices.clone(), diag.clone())); }
        subscription
    }

    /// Conta a lista; `true` quando o produtor precisa nascer. `music` vale só com `owner`: o convidado
    /// nunca recebe a música.
    fn join(self: &Arc<Self>, owner: bool, music: bool) -> (Subscription, bool) {
        let music = owner && music;
        let mut r = lock(&self.refs);
        if owner { r.clients += 1 } else { r.guests += 1 }
        if music { r.music += 1 }
        let start = !r.running;
        r.running = true;
        (Subscription { hub: self.clone(), rx: self.tx.subscribe(), owner, music }, start)
    }

    /// Para tarefa de dentro do servidor: conta como convidado, fora de `set_owner_clients`, senão o
    /// push do celular acharia o app aberto.
    pub(crate) fn subscribe_internal(self: &Arc<Self>, list: &Arc<ListBridge>, devices: &Arc<Registry>, diag: &DiagClient) -> InternalSubscription {
        InternalSubscription(self.subscribe(list, devices, diag, false, false))
    }

    /// Observa o que o produtor publica sem mantê-lo acordado: sem cliente nem assinatura ativa,
    /// o produtor para e o observador acorda assim que outro consumidor religar a lista.
    pub(crate) fn observe(&self) -> PassiveObserver {
        PassiveObserver { rx: self.tx.subscribe() }
    }
}

/// Observador passivo das publicações da lista, sem contar como cliente nem manter o produtor vivo.
pub(crate) struct PassiveObserver {
    rx: watch::Receiver<Arc<Published>>,
}

impl PassiveObserver {
    /// Linhas da última produção boa; `None` antes dela, com o produtor parado ou com a lista em erro.
    pub(crate) fn rows(&self) -> Option<Arc<Vec<SessionRow>>> {
        self.rx.borrow().complete_rows()
    }

    /// Como `rows`, marcando a versão atual como vista para o próximo `changed()`.
    pub(crate) fn rows_and_update(&mut self) -> Option<Arc<Vec<SessionRow>>> {
        self.rx.borrow_and_update().complete_rows()
    }

    pub(crate) async fn changed(&mut self) -> Result<(), watch::error::RecvError> {
        self.rx.changed().await
    }
}

/// Assinatura interna; solta a contagem ao cair.
pub(crate) struct InternalSubscription(Subscription);

impl InternalSubscription {
    /// Linhas da última produção boa e completa; `None` antes dela ou com a lista em erro.
    pub(crate) fn rows(&self) -> Option<Arc<Vec<SessionRow>>> { self.0.rx.borrow().complete_rows() }

    /// A última produção saiu sem os fatos: há linhas, mas sessão viva pode faltar nelas.
    pub(crate) fn incomplete(&self) -> bool {
        let published = self.0.rx.borrow();
        published.error.is_none() && published.rows.as_ref().is_some_and(|p| p.facts.unknown)
    }

    /// Como `rows`, esperando até `timeout` pela primeira produção boa.
    pub(crate) async fn wait_rows(&self, timeout: std::time::Duration) -> Option<Arc<Vec<SessionRow>>> {
        let mut rx = self.0.rx.clone();
        let ready = tokio::time::timeout(timeout, rx.wait_for(|p| p.complete_rows().is_some())).await.ok()?.ok()?;
        ready.complete_rows()
    }
}

/// O que o produtor guarda entre tiques para só publicar mudança.
#[derive(Default)]
struct Last { sig: Option<String>, nav: Vec<(String, crate::nav_requests::Marker)>, shortcuts: Option<String>,
    keyring: Option<crate::keyring::KeyringState>, login_expiring: Option<Value>, login_expiring_read: Option<tokio::time::Instant>, tags: Option<Arc<str>>, tags_error: Option<&'static str>,
    devices: Option<Arc<str>>, vault: Option<Arc<crate::vault::requests::Feed>>,
    integrations_approvals: Option<Arc<hangar_integrations::approvals::ApprovalFeed>>,
    whatsapp_outbox: Option<Arc<hangar_whatsapp::outbox::Feed>>,
    /// Host do último `connect` publicado; `None` antes do primeiro.
    connect: Option<Option<String>>,
    /// Já saiu um `assistant`; com a última leitura em falha, quando tentar de novo.
    assistant_published: bool, assistant_retry: Option<tokio::time::Instant>,
    /// O último `assistant` que saiu: a mudança só da aparência o repete, com o `messages_changed` que um leitor lento pode não ter visto.
    assistant_event: hangar_api::assistant::ListEvent,
    bench: Option<Value>,
    own_assistant: Option<Arc<hangar_own_assistant::Feed>>,
    music: Option<Arc<str>>,
    notice_ignores: Option<Arc<str>>, notice_ignores_failed: bool, hide_children: Option<Arc<str>>, work_reviews: Option<Value>, floats: Option<Arc<str>>,
    /// Versão do motor e linhas da última leitura dos resumos: iguais, o corpo não mudou.
    work_reviews_read: Option<(u64, Arc<Vec<SessionRow>>, Arc<crate::list::facts::ListFacts>)> }

/// Pânico fora da produção (assinatura, publicação) não deixa o hub sem produtor: as listas abertas
/// ficariam só com `ping`, e nenhuma nova religaria.
async fn supervise(hub: Arc<ListHub>, list: Arc<ListBridge>, devices: Arc<Registry>, diag: DiagClient) {
    loop {
        match tokio::spawn(produce(hub.clone(), list.clone(), devices.clone(), diag.clone())).await {
            Err(e) if e.is_panic() => {
                diag.report("rust.list_failed", "", "list_producer_panic", "produtor da lista do dono caiu; recomeça");
                tokio::time::sleep(TICK).await;
            }
            _ => return,
        }
    }
}

/// O laço único. Para quando a última lista fecha; quem abrir depois religa.
async fn produce(hub: Arc<ListHub>, list: Arc<ListBridge>, devices: Arc<Registry>, diag: DiagClient) {
    let mut last = Last::default();
    let mut files = FileWake::new();
    let mut keyring = hub.keyring.subscribe();
    let mut floats = list.floats.subscribe();
    // A única leitura do arquivo, fora do runtime e sem segurar o laço: disco travado não para a lista
    // das sessões. Terminada, o `changed` publica o retrato sem esperar o tique.
    let (d, g) = (devices.clone(), diag.clone());
    tokio::spawn(async move {
        let (r, rg) = (d.clone(), g.clone());
        match tokio::task::spawn_blocking(move || r.snapshot(&rg)).await {
            Ok(_) => d.changed.notify_one(),
            Err(error) => {
                tracing::warn!(code = "devices_task_failed", error = &error as &dyn std::error::Error, "leitura de devices.json caiu");
                g.report("rust.devices", "", "devices_task_failed", "leitura de devices.json caiu");
            }
        }
    });
    let mut vault = hub.vault.clone();
    let mut integrations_approvals = hub.integrations_approvals.clone();
    let mut outbox = hub.whatsapp.get().cloned();
    let review = list.work_review.get().cloned();
    let mut connect = None;
    // A leitura das credenciais roda fora do laço, uma por vez: disco travado não para a lista.
    let (login_tx, mut login_rx) = mpsc::unbounded_channel::<(Vec<Value>, Vec<String>)>();
    let login_reading = Arc::new(AtomicBool::new(false));
    let mut assistant = None;
    let mut bench = hub.bench.get().cloned();
    let mut own_assistant = hub.own_assistant.get().cloned();
    let mut music = None;
    loop {
        bind_outbox(&hub, &mut outbox);
        bind_connect(&hub, &mut connect);
        bind_assistant(&hub, &mut assistant);
        bind_music(&hub, &mut music);
        let (clients, music_lists) = {
            let mut r = lock(&hub.refs);
            if r.clients + r.guests == 0 {
                r.running = false;
                list.set_owner_clients(0);
                if let Some((feed, _)) = &music { feed.set_demand(false); }
                // Quem abrir depois não recebe primeiro a lista de quando esta fechou.
                hub.tx.send_replace(Arc::default());
                return;
            }
            (r.clients, r.music)
        };
        list.set_owner_clients(clients);
        // A música só é lida com lista do dono que a pede: as outras do dono recebem o quadro que houver.
        if let Some((feed, _)) = &music { feed.set_demand(music_lists > 0); }
        // Armado antes de produzir: escrita depois da leitura dos marcadores acorda a parcial, e a
        // lista publicada nunca é mais velha que o observador.
        files = files.sync(&list, &diag).await;
        // Pânico na produção vira erro da rodada, e o laço segue.
        let l = list.clone();
        let outcome = match tokio::spawn(async move { l.refresh().await }).await {
            Ok(Ok(p)) => Ok(p),
            Ok(Err(e)) => Err(e.code),
            Err(_) => Err("list_task_failed"),
        };
        if let Err(code) = outcome {
            diag.report("rust.list_failed", "", code, "lista do dono em erro");
        }
        publish(&hub.tx, &mut last, outcome, &diag, list.env().dirs.as_ref().map(|dirs| dirs.home.as_path()));
        publish_nav(&hub.tx, &mut last, list.nav.live(crate::nav_requests::now()));
        publish_keyring(&hub.tx, &mut last, *keyring.borrow_and_update());
        publish_vault(&hub.tx, &mut last, vault.borrow_and_update().clone());
        publish_integrations_approvals(&hub.tx, &mut last, integrations_approvals.borrow_and_update().clone());
        publish_whatsapp_outbox(&hub.tx, &mut last, current_outbox(&mut outbox));
        // Sem o supervisor ligado o produtor não sabe do Connect: um `null` aqui seria falso para a lista que chega já.
        if let Some(host) = connect_host(&mut connect) { publish_connect(&hub.tx, &mut last, host); }
        publish_bench(&hub.tx, &mut last, current_bench(&mut bench));
        publish_own_assistant(&hub.tx, &mut last, current_own_assistant(&mut own_assistant));
        // Só a lista do dono recebe: sem ela (convidado, assinatura interna) nada é lido.
        if clients > 0 {
            publish_tags(&hub.tx, &mut last, hub.tags.read().await, &diag);
            if let Some(dirs) = list.env().dirs.as_ref()
                && last.login_expiring_read.is_none_or(|at| at.elapsed() >= LOGIN_EXPIRING_EVERY)
                && !login_reading.swap(true, Ordering::AcqRel) {
                last.login_expiring_read = Some(tokio::time::Instant::now());
                let (home, claude) = (dirs.home.clone(), dirs.claude.clone());
                let (tx, reading, g) = (login_tx.clone(), login_reading.clone(), diag.clone());
                tokio::spawn(async move {
                    match tokio::task::spawn_blocking(move || super::login_expiring::read(&home, &claude, crate::state::monitor::wall_now())).await {
                        Ok(Some(accounts)) => { let _ = tx.send(accounts); }
                        Ok(None) => {}
                        Err(_) => g.report("rust.list_failed", "", "login_expiring_task_failed", "leitura do login das contas caiu"),
                    }
                    reading.store(false, Ordering::Release);
                });
            }
            publish_notice_ignores(&hub.tx, &mut last, hub.notice_ignores.read().await, &diag);
            publish_hide_children(&hub.tx, &mut last, hub.hide_children.read().await);
            publish_floats(&hub.tx, &mut last, floats.borrow_and_update().clone());
            publish_engine_reviews(&hub.tx, &mut last, review.as_deref());
            // Aparelho novo acorda pelo `changed`; aqui a primeira publicação e o aviso lido com a trava ocupada (o
            // retrato igual não sai de novo).
            if let Some(json) = devices.current() { publish_devices(&hub.tx, &mut last, json); }
            // A primeira volta e, depois de uma leitura com falha, a volta seguinte ao prazo; no resto quem publica é o
            // `changed` do Assistente. Depois da falha a conversa pode ter mudado sem aviso: a tela recarrega.
            if !last.assistant_published || last.assistant_retry.is_some() {
                let changed = last.assistant_published;
                publish_assistant(&hub.tx, &mut last, assistant.as_ref(), changed, tokio::time::Instant::now(), &diag).await;
            }
            publish_look(&hub.tx, &mut last, assistant.as_ref());
        }
        // Sem lista do dono o produtor para e esvazia o canal: o quadro guardado sai junto.
        publish_music(&hub.tx, &mut last, current_music(&mut music));
        let tick = tokio::time::Instant::now() + list.tick();
        // Até o tique, escrita numa pasta de estado reclassifica só a sessão dela.
        loop {
            let first = tokio::select! {
                () = tokio::time::sleep_until(tick) => break,
                () = list.nav.changed.notified() => {
                    publish_nav(&hub.tx, &mut last, list.nav.live(crate::nav_requests::now()));
                    continue;
                }
                Ok(()) = keyring.changed() => {
                    publish_keyring(&hub.tx, &mut last, *keyring.borrow_and_update());
                    continue;
                }
                Ok(()) = vault.changed() => {
                    publish_vault(&hub.tx, &mut last, vault.borrow_and_update().clone());
                    continue;
                }
                Ok(()) = integrations_approvals.changed() => {
                    publish_integrations_approvals(&hub.tx, &mut last, integrations_approvals.borrow_and_update().clone());
                    continue;
                }
                () = outbox_changed(&mut outbox) => {
                    publish_whatsapp_outbox(&hub.tx, &mut last, current_outbox(&mut outbox));
                    continue;
                }
                () = own_assistant_changed(&mut own_assistant) => {
                    publish_own_assistant(&hub.tx, &mut last, current_own_assistant(&mut own_assistant));
                    continue;
                }
                () = bench_changed(&mut bench) => {
                    publish_bench(&hub.tx, &mut last, current_bench(&mut bench));
                    continue;
                }
                () = connect_changed(&mut connect) => {
                    if let Some(host) = connect_host(&mut connect) { publish_connect(&hub.tx, &mut last, host); }
                    continue;
                }
                Some((fresh, unreadable)) = login_rx.recv() => {
                    let accounts = super::login_expiring::keep_unread(fresh, &unreadable, last.login_expiring.as_ref());
                    publish_login_expiring(&hub.tx, &mut last, json!({"accounts": accounts}));
                    continue;
                }
                () = hub.tags.changed.notified(), if clients > 0 => {
                    publish_tags(&hub.tx, &mut last, hub.tags.read().await, &diag);
                    continue;
                }
                () = hub.notice_ignores.changed.notified(), if clients > 0 => {
                    publish_notice_ignores(&hub.tx, &mut last, hub.notice_ignores.read().await, &diag);
                    continue;
                }
                () = hub.hide_children.changed.notified(), if clients > 0 => {
                    publish_hide_children(&hub.tx, &mut last, hub.hide_children.read().await);
                    continue;
                }
                Ok(()) = floats.changed(), if clients > 0 => {
                    publish_floats(&hub.tx, &mut last, floats.borrow_and_update().clone());
                    continue;
                }
                // Único consumidor do `changed` do motor (`notify_one`).
                () = work_review_changed(review.as_deref()), if clients > 0 => {
                    publish_engine_reviews(&hub.tx, &mut last, review.as_deref());
                    continue;
                }
                () = devices.changed.notified(), if clients > 0 => {
                    if let Some(json) = devices.current() { publish_devices(&hub.tx, &mut last, json); }
                    continue;
                }
                change = assistant_changed(&mut assistant), if clients > 0 => {
                    if change == AssistantChange::Look {
                        publish_look(&hub.tx, &mut last, assistant.as_ref());
                    } else {
                        let messages_changed = change == AssistantChange::Messages;
                        publish_assistant(&hub.tx, &mut last, assistant.as_ref(), messages_changed, tokio::time::Instant::now(), &diag).await;
                    }
                    continue;
                }
                () = music_changed(&mut music), if clients > 0 => {
                    publish_music(&hub.tx, &mut last, current_music(&mut music));
                    continue;
                }
                w = files.recv() => w,
            };
            tokio::time::sleep(COALESCE).await;
            let Some(asked) = files.drain(first, &diag) else { break };
            match list.reclassify(asked).await {
                Ok(Partial::Done(p)) => {
                    publish(&hub.tx, &mut last, Ok(p), &diag, list.env().dirs.as_ref().map(|dirs| dirs.home.as_path()));
                    if clients > 0 { publish_engine_reviews(&hub.tx, &mut last, review.as_deref()); }
                }
                // Sem produção guardada (fatos desconhecidos, invalidada) quem resolve é o tique: rodar a
                // inteira a cada escrita tiraria o teto de frequência.
                Ok(Partial::Unchanged | Partial::NeedsFull) => {}
                Err(e) => diag.report("rust.list_failed", "", e.code, "rodada acordada por arquivo falhou; vale o tique"),
            }
        }
    }
}

enum Wake { Path(PathBuf), Failed }

fn watch_code(e: &notify::Error) -> &'static str {
    match e.kind {
        notify::ErrorKind::MaxFilesWatch => "list_watch_limit",
        notify::ErrorKind::PathNotFound => "list_watch_missing",
        notify::ErrorKind::Io(_) => "list_watch_io",
        _ => "list_watch_failed",
    }
}

/// Identidade da pasta; `None` se não é pasta (ou sumiu). Fora do Unix, só a existência.
fn dir_inode(dir: &Path) -> Option<u64> {
    let meta = std::fs::metadata(dir).ok().filter(std::fs::Metadata::is_dir)?;
    #[cfg(unix)]
    { use std::os::unix::fs::MetadataExt; Some(meta.ino()) }
    #[cfg(not(unix))]
    { let _ = meta; Some(0) }
}

/// `<conta>/<pasta>`: o diário diz qual pasta sem o caminho inteiro.
fn dir_label(dir: &Path) -> String {
    let mut parts = dir.iter().rev().take(2).map(|p| p.to_string_lossy()).collect::<Vec<_>>();
    parts.reverse();
    parts.join("/")
}

/// Observador das pastas de estado das contas, vivo enquanto o produtor roda: um só (um inotify)
/// para todas, sem tarefa por evento. O callback só enfileira o caminho.
struct FileWake {
    watcher: Option<RecommendedWatcher>,
    tx: mpsc::Sender<Wake>,
    rx: mpsc::Receiver<Wake>,
    /// Fila cheia ou `rescan` do sistema: avisos perdidos, só a rodada inteira serve.
    lost: Arc<AtomicBool>,
    /// Última falha vista pelo callback; fora da fila, que pode estar cheia justamente nela.
    fault: Arc<Mutex<Option<&'static str>>>,
    /// Pasta observada e o inode dela: apagada e recriada entre dois tiques, o observador da velha
    /// já foi solto pelo sistema.
    watched: HashMap<PathBuf, u64>,
    /// Último código de falha por pasta (a do observador na chave vazia): o diário só na troca.
    failed: HashMap<PathBuf, &'static str>,
}

impl FileWake {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel(WAKE_QUEUE);
        Self { watcher: None, tx, rx, lost: Arc::default(), fault: Arc::default(), watched: HashMap::new(), failed: HashMap::new() }
    }

    /// Arma o que falta e solta a pasta que sumiu, uma vez por tique. Stat e `inotify_add_watch`
    /// fora da thread do runtime.
    async fn sync(mut self, list: &Arc<ListBridge>, diag: &DiagClient) -> Self {
        let list = list.clone();
        let (me, report) = match tokio::task::spawn_blocking(move || {
            let report = match list.watch_dirs() {
                Ok(dirs) => self.arm(&dirs),
                // Sem pastas a ponte também recusa a produção, que já vai ao diário.
                Err(_) => Vec::new(),
            };
            (self, report)
        }).await {
            Ok(v) => v,
            Err(_) => {
                diag.report("rust.list_watch", "", "list_watch_task_failed", "observador das pastas de estado interrompido; vale o tique");
                return Self::new();
            }
        };
        for (dir, code) in report {
            diag.report("rust.list_watch", &dir, code, "pasta de estado sem observador; vale o tique");
        }
        me
    }

    fn arm(&mut self, dirs: &[PathBuf]) -> Vec<(String, &'static str)> {
        let mut report = Vec::new();
        let mut note = |failed: &mut HashMap<PathBuf, &'static str>, dir: &Path, code: &'static str| {
            if failed.insert(dir.to_owned(), code) != Some(code) {
                report.push((dir_label(dir), code));
            }
        };
        if self.watcher.is_none() {
            let (tx, lost, fault) = (self.tx.clone(), self.lost.clone(), self.fault.clone());
            let failed = move |code: &'static str| {
                *lock(&fault) = Some(code);
                // Cheia, já há aviso na fila para acordar o produtor.
                let _ = tx.try_send(Wake::Failed);
            };
            let tx = self.tx.clone();
            let made = notify::recommended_watcher(move |res: notify::Result<notify::Event>| match res {
                // A fila do sistema transbordou: o que mudou não está nos avisos.
                Ok(ev) if ev.need_rescan() => {
                    lost.store(true, Ordering::Relaxed);
                    failed("list_watch_overflow");
                }
                // O notify assina abrir/fechar: a leitura da própria lista o acordaria sem fim.
                Ok(ev) if ev.kind.is_access() => {}
                Ok(ev) => {
                    for p in ev.paths.into_iter().filter(|p| p.extension().is_some_and(|x| x == "json")) {
                        if tx.try_send(Wake::Path(p)).is_err() {
                            lost.store(true, Ordering::Relaxed);
                        }
                    }
                }
                Err(e) => failed(watch_code(&e)),
            });
            match made {
                Ok(w) => {
                    self.watcher = Some(w);
                    self.failed.remove(Path::new(""));
                }
                Err(e) => {
                    note(&mut self.failed, Path::new(""), watch_code(&e));
                    return report;
                }
            }
        }
        let Some(w) = self.watcher.as_mut() else { return report };
        let gone: Vec<PathBuf> = self.watched.iter()
            .filter(|(d, ino)| dir_inode(d) != Some(**ino) || !dirs.contains(d)).map(|(d, _)| d.clone()).collect();
        for d in gone {
            // O sistema já soltou a pasta apagada; o erro do `unwatch` é esse.
            let _ = w.unwatch(&d);
            self.watched.remove(&d);
            if dir_inode(&d).is_none() {
                note(&mut self.failed, &d, "list_watch_gone");
            }
        }
        for d in dirs {
            // Conta sem a pasta é normal: o tique cobre até ela nascer.
            let Some(ino) = dir_inode(d).filter(|_| !self.watched.contains_key(d)) else { continue };
            match w.watch(d, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.watched.insert(d.clone(), ino);
                    self.failed.remove(d);
                }
                Err(e) => note(&mut self.failed, d, watch_code(&e)),
            }
        }
        report
    }

    /// Sem observador, só o tique acorda.
    async fn recv(&mut self) -> Wake {
        match self.rx.recv().await {
            Some(w) => w,
            // O `tx` mora aqui: a fila nunca fecha.
            None => std::future::pending().await,
        }
    }

    /// O que chegou na janela: sessões cuja pergunta aberta mudou (marcador e registro nativo a
    /// ponte acha sozinha), ou `None` se só a rodada inteira serve.
    fn drain(&mut self, first: Wake, diag: &DiagClient) -> Option<Vec<String>> {
        let mut asked = Vec::new();
        let mut take = |w: Wake| match w {
            Wake::Path(p) => {
                if let Some(sid) = facts_files::askq_sid(&p).filter(|s| !asked.contains(s)) { asked.push(sid) }
            }
            Wake::Failed => {}
        };
        take(first);
        while let Ok(w) = self.rx.try_recv() {
            take(w);
        }
        if let Some(code) = lock(&self.fault).take() {
            diag.report("rust.list_watch", "", code, "observador das pastas de estado falhou; vale o tique");
        }
        (!self.lost.swap(false, Ordering::Relaxed)).then_some(asked)
    }
}

/// Linhas que o dono vê: as escondidas dele (sessão de convidado que ele não vê) não saem.
fn visible(p: &Produced) -> Vec<&SessionRow> {
    p.rows.iter().filter(|r| !p.facts.hidden.contains(&r.name)).collect()
}

/// Retrato com identidade sorteada: um contador contaria ao convidado as mudanças que ele não vê.
fn list_view<'a>(rows: impl IntoIterator<Item = &'a SessionRow>) -> serde_json::Result<ListView> {
    ListView::new(&hangar_core::ids::random_hex(8), rows)
}

fn error_frame(code: &str) -> Bytes { sse_frame("list_error", &json!({"code": code}).to_string(), None) }

fn publish(tx: &watch::Sender<Arc<Published>>, last: &mut Last, outcome: Result<Produced, &'static str>, diag: &DiagClient,
    home: Option<&std::path::Path>) {
    let prev = tx.borrow().clone();
    let mut next = (*prev).clone();
    let mut changed = false;
    match outcome {
        Err(code) => changed |= fail(&prev, &mut next, code),
        Ok(p) => {
            let mut rows = visible(&p);
            let fallen = home.map(|home| crate::session_open::fallen::rows(home, &rows)).unwrap_or_default();
            rows.extend(fallen.iter());
            let sig = sig::list_sig(rows.iter().copied());
            // Volta do erro reemite a mesma lista: é ela que limpa o erro na tela.
            // Quem decide pela ausência só recebe a lista completa: a volta das transferências também reemite a mesma.
            let settled = prev.rows.as_ref().is_some_and(|before| before.facts.unknown != p.facts.unknown);
            if prev.error.is_some() || settled || last.sig.as_deref() != Some(sig.as_str()) {
                match list_view(rows.iter().copied()) {
                    Ok(view) => {
                        next.sessions = Some(sse_frame("sessions", &view.array(), None));
                        next.view = Some(view);
                        next.sessions_seq += 1;
                        next.rows = Some(p.clone());
                        next.error = None;
                        last.sig = Some(sig);
                        changed = true;
                    }
                    Err(_) => {
                        diag.report("rust.list_failed", "", "list_unserializable", "lista do dono sem serializar");
                        changed |= fail(&prev, &mut next, "list_unserializable");
                    }
                }
            }
            // `None` é antes da primeira leitura boa: nada a mandar, como no Python.
            if let Some(sc) = p.facts.shortcuts.as_deref().filter(|sc| last.shortcuts.as_deref() != Some(*sc)) {
                next.shortcuts = Some(sse_frame("shortcut_terminals", sc, None));
                next.shortcuts_seq += 1;
                last.shortcuts = Some(sc.to_owned());
                changed = true;
            }
        }
    }
    if changed {
        tx.send_replace(Arc::new(next));
    }
}

/// Pedidos de navegador vivos, fora da rodada: lista em erro não segura nem repete o pedido.
fn publish_nav(tx: &watch::Sender<Arc<Published>>, last: &mut Last, nav: Vec<(String, crate::nav_requests::Marker)>) {
    if nav == last.nav { return; }
    let mut next = (**tx.borrow()).clone();
    next.nav = Arc::new(nav_entries(&nav));
    last.nav = nav;
    tx.send_replace(Arc::new(next));
}

/// Fora da rodada, como o `nav`: lista em erro não esconde o chaveiro trancado.
fn publish_keyring(tx: &watch::Sender<Arc<Published>>, last: &mut Last, state: crate::keyring::KeyringState) {
    if last.keyring == Some(state) { return; }
    let mut next = (**tx.borrow()).clone();
    next.keyring = Some(sse_frame("keyring", &json!({"state": state}).to_string(), None));
    next.keyring_seq += 1;
    last.keyring = Some(state);
    tx.send_replace(Arc::new(next));
}

/// A credencial é relida no máximo uma vez por minuto: o prazo do aviso é de horas.
const LOGIN_EXPIRING_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

fn publish_login_expiring(tx: &watch::Sender<Arc<Published>>, last: &mut Last, body: Value) {
    if last.login_expiring.as_ref() == Some(&body) { return; }
    let mut next = (**tx.borrow()).clone();
    next.login_expiring = Some(sse_frame("login_expiring", &body.to_string(), None));
    next.login_expiring_seq += 1;
    last.login_expiring = Some(body);
    tx.send_replace(Arc::new(next));
}

/// Fora da rodada, como o chaveiro; sai só quando muda e chega só à lista do dono (`frames`).
fn publish_vault(tx: &watch::Sender<Arc<Published>>, last: &mut Last, feed: Arc<crate::vault::requests::Feed>) {
    if last.vault.as_deref() == Some(&*feed) { return; }
    let Ok(json) = serde_json::to_string(&*feed) else { return };
    let mut next = (**tx.borrow()).clone();
    next.vault = Some(sse_frame("vault", &json, None));
    next.vault_seq += 1;
    last.vault = Some(feed);
    tx.send_replace(Arc::new(next));
}

/// Fora da rodada, como o cofre; sai só quando muda e chega só à lista do dono (`frames`).
fn publish_integrations_approvals(
    tx: &watch::Sender<Arc<Published>>,
    last: &mut Last,
    feed: Arc<hangar_integrations::approvals::ApprovalFeed>,
) {
    if last.integrations_approvals.as_deref() == Some(&*feed) { return; }
    let Ok(json) = serde_json::to_string(&*feed) else { return };
    let mut next = (**tx.borrow()).clone();
    next.integrations_approvals = Some(sse_frame("integrations_approvals", &json, None));
    next.integrations_approvals_seq += 1;
    last.integrations_approvals = Some(feed);
    tx.send_replace(Arc::new(next));
}

type OutboxFeed = watch::Receiver<Option<Arc<hangar_whatsapp::outbox::Feed>>>;

/// O WhatsApp é ligado no fim da subida, e a lista aberta antes já tem produtor: até a ligação, ele a procura a cada
/// volta.
fn bind_outbox(hub: &ListHub, outbox: &mut Option<OutboxFeed>) {
    if outbox.is_none() { *outbox = hub.whatsapp.get().cloned(); }
}

fn current_outbox(outbox: &mut Option<OutboxFeed>) -> Option<Arc<hangar_whatsapp::outbox::Feed>> {
    outbox.as_mut().and_then(|outbox| outbox.borrow_and_update().clone())
}

/// A lista dos rascunhos mudou; sem WhatsApp ligado, nunca.
async fn outbox_changed(outbox: &mut Option<OutboxFeed>) {
    if let Some(outbox) = outbox.as_mut() && outbox.changed().await.is_ok() { return; }
    std::future::pending::<()>().await;
}

/// Como o cofre: fora da rodada, só quando muda, e só à lista do dono (`frames`). Lista vazia lida do binário sai
/// (quem abre a folha por um aviso espera resposta); antes da primeira leitura com envio (`None`), nada sai. O
/// `Outbox` só troca o `Arc` quando a lista muda: o mesmo ponteiro é a mesma lista.
fn publish_whatsapp_outbox(tx: &watch::Sender<Arc<Published>>, last: &mut Last, feed: Option<Arc<hangar_whatsapp::outbox::Feed>>) {
    let Some(feed) = feed else { return };
    if last.whatsapp_outbox.as_ref().is_some_and(|previous| Arc::ptr_eq(previous, &feed)) { return; }
    let Ok(json) = serde_json::to_string(&*feed) else { return };
    let mut next = (**tx.borrow()).clone();
    next.whatsapp_outbox = Some(sse_frame("whatsapp_outbox", &json, None));
    next.whatsapp_outbox_seq += 1;
    last.whatsapp_outbox = Some(feed);
    tx.send_replace(Arc::new(next));
}

/// Fora da rodada; sai só quando o texto muda (mesmo `Arc` compara pelo ponteiro). Leitura com falha
/// mantém o último publicado.
fn publish_tags(tx: &watch::Sender<Arc<Published>>, last: &mut Last, read: Option<Result<Arc<str>, &'static str>>, diag: &DiagClient) {
    match read {
        None => {}
        Some(Err(code)) => {
            if last.tags_error.replace(code) != Some(code) {
                diag.report("rust.list_tags", "", code, "etiquetas sem leitura; vale a última publicada");
            }
        }
        Some(Ok(json)) => {
            last.tags_error = None;
            if last.tags.as_ref() == Some(&json) { return; }
            let mut next = (**tx.borrow()).clone();
            next.tags = Some(sse_frame("tags", &json, None));
            next.tags_seq += 1;
            last.tags = Some(json);
            tx.send_replace(Arc::new(next));
        }
    }
}

/// Fora da rodada, como `tags`: sai quando a rota grava. Leitura com falha mantém o último publicado.
fn publish_notice_ignores(tx: &watch::Sender<Arc<Published>>, last: &mut Last, read: Option<Result<Arc<str>, &'static str>>, diag: &DiagClient) {
    match read {
        None => {}
        Some(Err(code)) => {
            if !std::mem::replace(&mut last.notice_ignores_failed, true) {
                diag.report("rust.list_notice_ignores", "", code, "avisos ignorados sem leitura; vale a última lista publicada");
            }
        }
        Some(Ok(json)) => {
            last.notice_ignores_failed = false;
            if last.notice_ignores.as_ref() == Some(&json) { return; }
            let mut next = (**tx.borrow()).clone();
            next.notice_ignores = Some(sse_frame("notice_ignores", &json, None));
            next.notice_ignores_seq += 1;
            last.notice_ignores = Some(json);
            tx.send_replace(Arc::new(next));
        }
    }
}

/// Fora da rodada, como `tags`: sai quando a rota grava. Sem leitura, vale a última publicada.
fn publish_hide_children(tx: &watch::Sender<Arc<Published>>, last: &mut Last, read: Option<Arc<str>>) {
    if let Some(json) = read { publish_snapshot(tx, &mut last.hide_children, json, "hide_children", |p| (&mut p.hide_children, &mut p.hide_children_seq)); }
}

/// Fora da rodada, como `tags`: sai quando o quadro das janelas flutuantes muda (o retrato troca o `Arc`).
fn publish_floats(tx: &watch::Sender<Arc<Published>>, last: &mut Last, json: Arc<str>) {
    publish_snapshot(tx, &mut last.floats, json, "floats", |p| (&mut p.floats, &mut p.floats_seq));
}

/// Retrato pronto de uma fonte (um `Arc<str>` por mudança): vira o quadro SSE `event` só quando é outro.
fn publish_snapshot(tx: &watch::Sender<Arc<Published>>, last: &mut Option<Arc<str>>, json: Arc<str>, event: &str,
    slot: fn(&mut Published) -> (&mut Option<Bytes>, &mut u64)) {
    if last.as_ref().is_some_and(|prev| Arc::ptr_eq(prev, &json)) { return; }
    let mut next = (**tx.borrow()).clone();
    let (frame, seq) = slot(&mut next);
    *frame = Some(sse_frame(event, &json, None));
    *seq += 1;
    *last = Some(json);
    tx.send_replace(Arc::new(next));
}

async fn work_review_changed(engine: Option<&hangar_work_review::Engine>) {
    match engine {
        Some(engine) => engine.changed().notified().await,
        None => std::future::pending().await,
    }
}

/// Fora da rodada: segue o `changed` do motor e as linhas publicadas, porque sessão renomeada ou fechada
/// sai do evento. Sai só quando o JSON muda; antes da primeira lista boa não há sessões a resumir.
fn publish_engine_reviews(tx: &watch::Sender<Arc<Published>>, last: &mut Last, engine: Option<&hangar_work_review::Engine>) {
    if let Some(engine) = engine {
        publish_work_reviews(tx, last, engine.summaries_version(), |current| engine.summaries_for(current));
    }
}

/// `version` lida antes de `summaries`: mesma versão e mesmas linhas publicadas não releem o motor.
fn publish_work_reviews(tx: &watch::Sender<Arc<Published>>, last: &mut Last, version: u64, summaries: impl FnOnce(&[(&str, Option<&str>)]) -> Value) {
    let Some(produced) = tx.borrow().rows.clone() else { return };
    let same = last.work_reviews_read.as_ref()
        .is_some_and(|(seen, rows, facts)| *seen == version && Arc::ptr_eq(rows, &produced.rows) && Arc::ptr_eq(facts, &produced.facts));
    if same { return; }
    last.work_reviews_read = Some((version, produced.rows.clone(), produced.facts.clone()));
    let current: Vec<(&str, Option<&str>)> = visible(&produced).into_iter().map(|row| (row.name.as_str(), row.lifecycle_id.as_deref())).collect();
    let body = summaries(&current);
    // Igualdade de `Value`, não de texto: a ordem das chaves segue a das linhas.
    if last.work_reviews.as_ref() == Some(&body) { return; }
    let mut next = (**tx.borrow()).clone();
    next.work_reviews = Some(sse_frame("work_reviews", &body.to_string(), None));
    next.work_reviews_seq += 1;
    last.work_reviews = Some(body);
    tx.send_replace(Arc::new(next));
}

/// Fora da rodada; sai na primeira volta (a lista nova sabe que não há Connect) e quando o host muda.
fn publish_connect(tx: &watch::Sender<Arc<Published>>, last: &mut Last, host: Option<String>) {
    if last.connect.as_ref() == Some(&host) { return; }
    let mut next = (**tx.borrow()).clone();
    next.connect = Some(sse_frame("connect", &json!({"host": host}).to_string(), None));
    next.connect_seq += 1;
    last.connect = Some(host);
    tx.send_replace(Arc::new(next));
}

/// O último `{active, finished}` da bancada; sem bancada ligada, nada.
fn current_bench(feed: &mut Option<watch::Receiver<hangar_bench::Feed>>) -> Option<Value> {
    feed.as_mut().map(|feed| feed.borrow_and_update().event.clone())
}

/// A bancada publicou; sem bancada ligada, nunca.
async fn bench_changed(feed: &mut Option<watch::Receiver<hangar_bench::Feed>>) {
    if let Some(feed) = feed.as_mut() && feed.changed().await.is_ok() { return; }
    std::future::pending::<()>().await;
}

/// Fora da rodada; sai na primeira volta e quando o andamento ou o último fim mudam.
fn publish_bench(tx: &watch::Sender<Arc<Published>>, last: &mut Last, event: Option<Value>) {
    let Some(event) = event else { return };
    if last.bench.as_ref() == Some(&event) { return; }
    let mut next = (**tx.borrow()).clone();
    next.bench = Some(sse_frame("bench", &event.to_string(), None));
    next.bench_seq += 1;
    last.bench = Some(event);
    tx.send_replace(Arc::new(next));
}

type OwnAssistantFeed = watch::Receiver<Arc<hangar_own_assistant::Feed>>;

fn current_own_assistant(feed: &mut Option<OwnAssistantFeed>) -> Option<Arc<hangar_own_assistant::Feed>> {
    feed.as_mut().map(|feed| feed.borrow_and_update().clone())
}

/// Um pedido abriu ou fechou; sem a fila ligada, nunca.
async fn own_assistant_changed(feed: &mut Option<OwnAssistantFeed>) {
    if let Some(feed) = feed.as_mut() && feed.changed().await.is_ok() { return; }
    std::future::pending::<()>().await;
}

/// Fora da rodada; sai na primeira volta, mesmo sem pedido, e a cada mudança.
fn publish_own_assistant(tx: &watch::Sender<Arc<Published>>, last: &mut Last, feed: Option<Arc<hangar_own_assistant::Feed>>) {
    let Some(feed) = feed else { return };
    if last.own_assistant.as_ref() == Some(&feed) { return; }
    let Ok(json) = serde_json::to_string(&*feed) else { return };
    let mut next = (**tx.borrow()).clone();
    next.own_assistant = Some(sse_frame("own_assistant", &json, None));
    next.own_assistant_seq += 1;
    last.own_assistant = Some(feed);
    tx.send_replace(Arc::new(next));
}

/// O Assistente e os avisos de mudança dele (`Assistant::changed`, `pendings_changed`, `reading_changed` e o `rev` da aparência).
struct AssistantFeed { assistant: Arc<crate::assistant::Assistant>, dir: PathBuf, changed: watch::Receiver<u64>, pendings: watch::Receiver<u64>,
    reading: watch::Receiver<u64>, look: watch::Receiver<Option<String>> }

/// Lista aberta antes da primeira do dono: até a ligação, o produtor o procura a cada volta.
fn bind_assistant(hub: &ListHub, feed: &mut Option<AssistantFeed>) {
    if feed.is_none() {
        *feed = hub.assistant.get().map(|(assistant, dir, look)| AssistantFeed { assistant: assistant.clone(), dir: dir.clone(), changed: assistant.changed(),
            pendings: assistant.pendings_changed(), reading: assistant.reading_changed(), look: look.revs() });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AssistantChange {
    Messages,
    /// Só pendência ou o que a rodada lê.
    Counts,
    /// Só a aparência: não depende do banco.
    Look,
}

async fn assistant_changed(feed: &mut Option<AssistantFeed>) -> AssistantChange {
    if let Some(feed) = feed {
        tokio::select! {
            Ok(()) = feed.changed.changed() => return AssistantChange::Messages,
            Ok(()) = feed.pendings.changed() => return AssistantChange::Counts,
            Ok(()) = feed.reading.changed() => return AssistantChange::Counts,
            Ok(()) = feed.look.changed() => return AssistantChange::Look,
            else => {}
        }
    }
    // Sem Assistente ligado, ou sem o emissor (que vive no estado do servidor): não há o que esperar.
    std::future::pending().await
}

/// Espera depois de uma leitura com falha: banco que não abre não é reaberto a cada volta da lista.
const ASSISTANT_RETRY: Duration = Duration::from_secs(60);

/// Fora da rodada: `messages_changed` diz à tela que recarregue a conversa; a primeira publicação só conta
/// os cartões. Toda gravação sai, mesmo com a contagem igual (mensagem nova sem cartão). Leitura com falha
/// mantém o último publicado e nada é lido de novo antes de `ASSISTANT_RETRY`.
async fn publish_assistant(tx: &watch::Sender<Arc<Published>>, last: &mut Last, feed: Option<&AssistantFeed>, messages_changed: bool,
    now: tokio::time::Instant, diag: &DiagClient) {
    let Some(feed) = feed else { return };
    if last.assistant_retry.is_some_and(|at| now < at) { return }
    let (assistant, dir) = (feed.assistant.clone(), feed.dir.clone());
    let read = tokio::task::spawn_blocking(move || {
        // Sem banco o Assistente nunca rodou aqui: a lista não o cria só para contar zero.
        if !hangar_assistant::store_path(&dir).exists() {
            return Ok((0, 0, false, 0, 0, 0, 0));
        }
        assistant.store(&dir).and_then(|store| assistant_counts(&store))
    })
    .await;
    let (open_cards, unseen_cards, running, open_pendings, inbox, pendings_rev, expired_cards) = match read {
        Ok(Ok(read)) => read,
        failed => {
            let code = match failed { Ok(Err(error)) => error.code, _ => "assistant_task_failed" };
            if last.assistant_retry.replace(now + ASSISTANT_RETRY).is_none() {
                diag.report("rust.list_assistant", "", code, "cartões do Assistente sem leitura; vale o último publicado");
            }
            return;
        }
    };
    last.assistant_retry = None;
    let reading = running.then(|| feed.assistant.reading()).flatten();
    let event = hangar_api::assistant::ListEvent {
        messages_changed: messages_changed || expired_cards > 0,
        open_cards,
        unseen_cards: Some(unseen_cards),
        running,
        open_pendings,
        inbox: Some(inbox),
        pendings_rev,
        reading,
        look_rev: feed.look.borrow().clone(),
    };
    last.assistant_published = true;
    send_assistant(tx, last, event);
}

/// Com outro `look_rev`, repete o último evento com ele, também enquanto o banco não se lê. Antes da primeira leitura boa não sai: as
/// contagens zeradas apagariam o selo das telas, e `publish_assistant` já leva o `look_rev`.
fn publish_look(tx: &watch::Sender<Arc<Published>>, last: &mut Last, feed: Option<&AssistantFeed>) {
    let Some(rev) = feed.and_then(|feed| feed.look.borrow().clone()) else { return };
    if !last.assistant_published || last.assistant_event.look_rev.as_ref() == Some(&rev) { return }
    let event = hangar_api::assistant::ListEvent { look_rev: Some(rev), ..last.assistant_event.clone() };
    send_assistant(tx, last, event);
}

fn send_assistant(tx: &watch::Sender<Arc<Published>>, last: &mut Last, event: hangar_api::assistant::ListEvent) {
    let mut next = (**tx.borrow()).clone();
    next.assistant = Some(sse_frame("assistant", &serde_json::to_string(&event).unwrap_or_default(), None));
    next.assistant_seq += 1;
    last.assistant_event = event;
    tx.send_replace(Arc::new(next));
}

/// Os cartões abertos, os cartões e pendências ainda não vistos pelo dono, a rodada em curso, as pendências abertas, o que espera o
/// dono (as pendências e os cartões que nenhuma cita), o contador das gravações delas e quantos cartões venceram nesta leitura. Fora de `Settings::active` as telas escondem o Assistente.
fn assistant_counts(store: &hangar_assistant::Store) -> Result<(usize, usize, bool, usize, usize, u64, usize), hangar_assistant::Error> {
    let now = chrono::Utc::now();
    let running = store.last_round()?.is_some_and(|round| round.status == hangar_api::assistant::RoundStatus::Running);
    // Antes do contador: adiamentos e cartões de ação vencidos já saem neste evento.
    store.expire_due(now)?;
    let expired_cards = store.expire_due_cards(now)?;
    let rev = store.pendings_rev()?;
    if !store.settings()?.active() {
        return Ok((0, 0, running, 0, 0, rev, expired_cards));
    }
    let open_pendings = store.open_pending_count(now)?;
    Ok((store.open_card_count()?, store.unseen_count()?, running, open_pendings, open_pendings + store.loose_card_count()?, rev, expired_cards))
}

/// O host que os apps podem usar: conferido de fora e com túnel e Caddy de pé agora (o passo fica em `ready` quando o
/// túnel cai). É o texto que o `/api/alcance` anuncia: outro faria o app nativo pedir credencial a cada lista aberta.
fn ready_host(status: &ConnectStatus) -> Option<String> {
    let ready = status.stage.as_ref().is_some_and(|stage| stage.step == ConnectStep::Ready);
    status.host.clone().filter(|_| ready && status.enabled)
}

/// O supervisor e o passo dele. O túnel não avisa quando cai: o tique relê o estado.
type ConnectFeed = (Arc<Supervisor>, watch::Receiver<Option<ConnectStage>>);

/// Lista aberta antes da primeira do dono: até a ligação, o produtor a procura a cada volta.
fn bind_connect(hub: &ListHub, connect: &mut Option<ConnectFeed>) {
    if connect.is_none() { *connect = hub.connect.get().map(|supervisor| (supervisor.clone(), supervisor.stages())); }
}

/// `None` enquanto o supervisor não foi ligado ao hub; `Some(None)` é "sem Connect pronto".
fn connect_host(connect: &mut Option<ConnectFeed>) -> Option<Option<String>> {
    let (supervisor, stages) = connect.as_mut()?;
    stages.borrow_and_update();
    Some(ready_host(&supervisor.status()))
}

/// O passo mudou; sem Connect ligado ao hub, nunca.
async fn connect_changed(connect: &mut Option<ConnectFeed>) {
    if let Some((_, stages)) = connect.as_mut() && stages.changed().await.is_ok() { return; }
    std::future::pending::<()>().await;
}

/// O produtor da música e o canal do estado que ele publica.
type MusicFeed = (Arc<hangar_music::feed::Feed>, watch::Receiver<Option<Arc<str>>>);

/// Ligado na montagem do roteador; até lá, o produtor o procura a cada volta.
fn bind_music(hub: &ListHub, music: &mut Option<MusicFeed>) {
    if music.is_none() { *music = hub.music.get().map(|feed| (feed.clone(), feed.subscribe())); }
}

fn current_music(music: &mut Option<MusicFeed>) -> Option<Arc<str>> {
    music.as_mut().and_then(|(_, rx)| rx.borrow_and_update().clone())
}

/// O produtor publicou outro estado; sem produtor ligado, nunca.
async fn music_changed(music: &mut Option<MusicFeed>) {
    if let Some((_, rx)) = music.as_mut() && rx.changed().await.is_ok() { return; }
    std::future::pending::<()>().await;
}

/// Fora da rodada, como `devices`: o produtor só troca o `Arc` quando o estado muda. Produtor parado (`None`)
/// tira o quadro guardado: a lista que abrir depois espera a leitura nova em vez de receber a de antes.
fn publish_music(tx: &watch::Sender<Arc<Published>>, last: &mut Last, json: Option<Arc<str>>) {
    match json {
        Some(json) => publish_snapshot(tx, &mut last.music, json, "music", |p| (&mut p.music, &mut p.music_seq)),
        None => {
            last.music = None;
            if tx.borrow().music.is_some() {
                let mut next = (**tx.borrow()).clone();
                next.music = None;
                tx.send_replace(Arc::new(next));
            }
        }
    }
}

/// Fora da rodada, como `tags`: sai só quando um aparelho entra (o registro troca o `Arc`).
fn publish_devices(tx: &watch::Sender<Arc<Published>>, last: &mut Last, json: Arc<str>) {
    publish_snapshot(tx, &mut last.devices, json, "devices", |p| (&mut p.devices, &mut p.devices_seq));
}

/// Na transição ou na troca de motivo: lista vazia por falha seria igual a nenhuma sessão.
fn fail(prev: &Published, next: &mut Published, code: &'static str) -> bool {
    if prev.error.as_ref().map(|e| e.0) == Some(code) {
        return false;
    }
    next.error = Some((code, error_frame(code)));
    next.error_seq += 1;
    true
}

/// Pedidos em quadros prontos.
fn nav_entries(nav: &[(String, crate::nav_requests::Marker)]) -> Vec<(String, f64, Bytes)> {
    nav.iter().map(|(name, m)| (name.clone(), m.ts, sse_frame("nav", &json!({"name": name, "url": m.url}).to_string(), None))).collect()
}

fn wants_delta(query: Option<&str>) -> bool { crate::auth::query_param(query, "list_delta").as_deref() == Some("1") }

/// Como a conexão recebe a lista: sempre inteira ou, com `list_delta=1`, a diferença sobre o último retrato que ela tem.
#[derive(Default)]
enum ListMode { #[default] Full, Delta(Option<ListView>) }

impl ListMode {
    fn of(hub: &ListHub, query: Option<&str>, viewer: &str) -> Self {
        if !wants_delta(query) { return Self::Full; }
        Self::Delta(crate::auth::query_param(query, "list_rev").and_then(|rev| hub.take_handed(viewer, &rev)))
    }

    fn frame(&mut self, view: &ListView) -> Bytes {
        let body = match self {
            Self::Full => view.array(),
            Self::Delta(last) => {
                let body = view.frame(last.as_ref());
                *last = Some(view.clone());
                body
            }
        };
        sse_frame("sessions", &body, None)
    }
}

/// De quem é o retrato do `GET`: o de um leitor nunca é base para outro.
fn viewer(req: &Request, grant: Option<&Arc<hangar_core::guest::GuestGrant>>) -> String {
    if let Some(login) = req.extensions().get::<crate::login_guests::gate::Login>() { return format!("login:{}", login.token); }
    grant.map_or_else(|| "owner".to_owned(), |grant| format!("guest:{}", grant.token_hash))
}

/// O que uma conexão já entregou.
#[derive(Default)]
struct Sent { list: ListMode, sessions: u64, error: u64, shortcuts: u64, keyring: u64, login_expiring: u64, tags: u64, notice_ignores: u64, hide_children: u64, floats: u64, work_reviews: u64, devices: u64, vault: u64, integrations_approvals: u64, whatsapp_outbox: u64, connect: u64, assistant: u64, bench: u64, own_assistant: u64, music: u64, nav: HashMap<String, f64> }

/// Quadros que esta conexão ainda não mandou do que está publicado.
fn frames(p: &Published, sent: &mut Sent) -> Vec<Bytes> {
    let mut out = Vec::new();
    if let Some((_, frame)) = &p.error {
        if sent.error != p.error_seq {
            sent.error = p.error_seq;
            out.push(frame.clone());
        }
    } else if let Some(s) = p.sessions.as_ref().filter(|_| sent.sessions != p.sessions_seq) {
        sent.sessions = p.sessions_seq;
        out.push(match &p.view {
            Some(view) if matches!(sent.list, ListMode::Delta(_)) => sent.list.frame(view),
            _ => s.clone(),
        });
    }
    if let Some(sc) = p.shortcuts.as_ref().filter(|_| sent.shortcuts != p.shortcuts_seq) {
        sent.shortcuts = p.shortcuts_seq;
        out.push(sc.clone());
    }
    if let Some(k) = p.keyring.as_ref().filter(|_| sent.keyring != p.keyring_seq) {
        sent.keyring = p.keyring_seq;
        out.push(k.clone());
    }
    if let Some(l) = p.login_expiring.as_ref().filter(|_| sent.login_expiring != p.login_expiring_seq) {
        sent.login_expiring = p.login_expiring_seq;
        out.push(l.clone());
    }
    if let Some(t) = p.tags.as_ref().filter(|_| sent.tags != p.tags_seq) {
        sent.tags = p.tags_seq;
        out.push(t.clone());
    }
    if let Some(n) = p.notice_ignores.as_ref().filter(|_| sent.notice_ignores != p.notice_ignores_seq) {
        sent.notice_ignores = p.notice_ignores_seq;
        out.push(n.clone());
    }
    if let Some(h) = p.hide_children.as_ref().filter(|_| sent.hide_children != p.hide_children_seq) {
        sent.hide_children = p.hide_children_seq;
        out.push(h.clone());
    }
    if let Some(f) = p.floats.as_ref().filter(|_| sent.floats != p.floats_seq) {
        sent.floats = p.floats_seq;
        out.push(f.clone());
    }
    if let Some(w) = p.work_reviews.as_ref().filter(|_| sent.work_reviews != p.work_reviews_seq) {
        sent.work_reviews = p.work_reviews_seq;
        out.push(w.clone());
    }
    if let Some(d) = p.devices.as_ref().filter(|_| sent.devices != p.devices_seq) {
        sent.devices = p.devices_seq;
        out.push(d.clone());
    }
    if let Some(v) = p.vault.as_ref().filter(|_| sent.vault != p.vault_seq) {
        sent.vault = p.vault_seq;
        out.push(v.clone());
    }
    if let Some(ia) = p.integrations_approvals.as_ref().filter(|_| sent.integrations_approvals != p.integrations_approvals_seq) {
        sent.integrations_approvals = p.integrations_approvals_seq;
        out.push(ia.clone());
    }
    if let Some(w) = p.whatsapp_outbox.as_ref().filter(|_| sent.whatsapp_outbox != p.whatsapp_outbox_seq) {
        sent.whatsapp_outbox = p.whatsapp_outbox_seq;
        out.push(w.clone());
    }
    if let Some(c) = p.connect.as_ref().filter(|_| sent.connect != p.connect_seq) {
        sent.connect = p.connect_seq;
        out.push(c.clone());
    }
    if let Some(a) = p.assistant.as_ref().filter(|_| sent.assistant != p.assistant_seq) {
        sent.assistant = p.assistant_seq;
        out.push(a.clone());
    }
    if let Some(b) = p.bench.as_ref().filter(|_| sent.bench != p.bench_seq) {
        sent.bench = p.bench_seq;
        out.push(b.clone());
    }
    if let Some(o) = p.own_assistant.as_ref().filter(|_| sent.own_assistant != p.own_assistant_seq) {
        sent.own_assistant = p.own_assistant_seq;
        out.push(o.clone());
    }
    if let Some(m) = p.music.as_ref().filter(|_| sent.music != p.music_seq) {
        sent.music = p.music_seq;
        out.push(m.clone());
    }
    for (name, ts, frame) in p.nav.iter() {
        if sent.nav.get(name) != Some(ts) {
            sent.nav.insert(name.clone(), *ts);
            out.push(frame.clone());
        }
    }
    // Pedido confirmado ou vencido sai do mapa: a memória da conexão não cresce com eles.
    sent.nav.retain(|n, _| p.nav.iter().any(|(m, ..)| m == n));
    out
}

async fn push(out: &mpsc::Sender<Bytes>, frame: Bytes) -> bool {
    matches!(tokio::time::timeout(SEND_TIMEOUT, out.send(frame)).await, Ok(Ok(())))
}

async fn client_loop(mut sub: Subscription, out: mpsc::Sender<Bytes>, list: ListMode) {
    // O ping sai antes de qualquer lista: a primeira produção pode levar segundos.
    if !push(&out, ping_frame()).await {
        return;
    }
    let start = tokio::time::Instant::now();
    let mut ping = tokio::time::interval_at(start + PING_EVERY, PING_EVERY);
    let mut comment = tokio::time::interval_at(start + COMMENT_EVERY, COMMENT_EVERY);
    let mut sent = Sent { list, ..Sent::default() };
    loop {
        let p = sub.rx.borrow_and_update().clone();
        // Quem não pediu a música (celular, outra máquina) não recebe o quadro dela.
        if !sub.music { sent.music = p.music_seq; }
        for f in frames(&p, &mut sent) {
            if !push(&out, f).await {
                return;
            }
        }
        tokio::select! {
            _ = out.closed() => return,
            _ = ping.tick() => if !push(&out, ping_frame()).await { return },
            _ = comment.tick() => if !push(&out, comment_frame()).await { return },
            changed = sub.rx.changed() => if changed.is_err() { return },
        }
    }
}

/// Linhas que o convidado vê (`guest_safe` do Python): só as sessões do token, com o grupo
/// recortado ao que ele enxerga (nenhum nome de outra sessão do dono), com o tipo de acesso a cada
/// uma. A tarefa do grupo é texto do dono: só o par, que trabalha nela, a recebe.
fn guest_rows<'a>(rows: impl IntoIterator<Item = &'a SessionRow>, guest: &Guest, requests: &HashMap<String, AccessRequest>) -> Vec<SessionRow> {
    rows.into_iter().filter(|r| guest.sees(&r.name)).map(|r| {
        let mut r = r.clone();
        if let Some(peers) = r.pair_peers.as_mut() { peers.retain(|p| guest.sees(p)); }
        r.linked_by = r.linked_by.filter(|p| guest.sees(p));
        r.pair_lead = r.pair_lead.filter(|p| guest.sees(p));
        // A etiqueta é organização do dono, como a tarefa: só o par a vê.
        if guest.invite { (r.pair_task, r.pair_tag) = (None, None); }
        // A descrição segue a tarefa do grupo: o convidado de convite não a vê.
        if guest.invite { r.description = None; }
        (r.pair_external, r.pair_externals, r.then_target) = (None, None, None);
        // Renomear pela sugestão é do dono.
        (r.rename_suggestion, r.rename_weak, r.description_suggestion) = (None, false, None);
        // O interruptor do continuar sozinho também.
        r.auto_continue_off = false;
        // Ocultar é organização da lista do dono.
        r.hidden_from_list = false;
        // As portas são da máquina do dono: o túnel não atende convidado.
        r.ports = Vec::new();
        // As tarefas agendadas e o pedido ao dono são do dono.
        r.scheduled = None;
        crate::owner_ask::hide(&mut r);
        r.guest_kind = guest.kind_of(&r.name).map(|k| match k { Kind::Share => "share", Kind::Pair => "pair" }.to_owned());
        r.access_request = requests.get(&r.name).map(|q| q.wire().to_owned());
        r
    }).collect()
}

/// O pedido de acesso completo do token para `name`, pela raiz do par que a dá.
fn guest_requests(guest: &Guest, requests: &AccessRequests) -> HashMap<String, AccessRequest> {
    guest.sessions().into_iter()
        .filter_map(|name| { let request = requests.get(guest.share_for(&name)?.root_id(), &name)?; Some((name, request)) }).collect()
}

/// A lista do convidado: o registro é relido a cada volta (sessão ligada ao token ou renomeada
/// depois de aberto aparece), e só sai o que mudou no recorte dele. Sem atalhos e sem `nav`.
async fn guest_loop(mut sub: Subscription, share: Arc<ShareState>, token: String, out: mpsc::Sender<Bytes>, mut list: ListMode) {
    if !push(&out, ping_frame()).await {
        return;
    }
    let start = tokio::time::Instant::now();
    let mut ping = tokio::time::interval_at(start + PING_EVERY, PING_EVERY);
    let mut comment = tokio::time::interval_at(start + COMMENT_EVERY, COMMENT_EVERY);
    let (mut last, mut error_seq) = (None::<ListView>, 0);
    // Lista publicada e recorte do token da última volta: iguais, o quadro sairia igual.
    let mut seen: Option<(u64, Vec<(String, Option<Kind>, Option<AccessRequest>)>)> = None;
    loop {
        let p = sub.rx.borrow_and_update().clone();
        if let Some((_, frame)) = p.error.as_ref().filter(|_| p.error_seq != error_seq) {
            error_seq = p.error_seq;
            // A volta do erro reemite a lista.
            (last, seen) = (None, None);
            if !push(&out, frame.clone()).await { return }
        } else if let (None, Some(produced), Some(guest)) = (&p.error, &p.rows, share.store.lookup_token(&token)) {
            // Uma leitura dos pedidos por volta: a chave que evita reemitir e o corpo enviado veem o mesmo estado.
            let requests = guest_requests(&guest, &share.access_requests);
            let mut view: Vec<_> = guest.sessions().into_iter().map(|n| { let (k, q) = (guest.kind_of(&n), requests.get(&n).copied()); (n, k, q) }).collect();
            view.sort_by(|a, b| a.0.cmp(&b.0));
            let key = (p.sessions_seq, view);
            if seen.as_ref() != Some(&key) {
                match list_view(&guest_rows(visible(produced), &guest, &requests)) {
                    Ok(view) if !last.as_ref().is_some_and(|last| last.same_rows(&view)) => {
                        if !push(&out, list.frame(&view)).await { return }
                        last = Some(view);
                    }
                    Ok(_) => {}
                    Err(_) => return,
                }
                seen = Some(key);
            }
        }
        tokio::select! {
            _ = out.closed() => return,
            _ = ping.tick() => if !push(&out, ping_frame()).await { return },
            _ = comment.tick() => if !push(&out, comment_frame()).await { return },
            changed = sub.rx.changed() => if changed.is_err() { return },
        }
    }
}

/// O Python não tem mais o `GET` da lista: sem dono, a recusa (401/429) sai daqui, não um 405 de lá.
async fn refuse_or_pass(st: &AppState, peer: SocketAddr, req: Request, fwd: &crate::proxy::Forward) -> Response {
    if req.method() == Method::GET && !crate::routes::on_guest_port(&req)
        && req.extensions().get::<crate::login_guests::gate::Login>().is_none()
        && let Err(mut refused) = crate::routes::owner_gate(st, peer, &req).await {
        cors(req.headers(), refused.headers_mut());
        return refused;
    }
    pass(st, req, fwd).await
}

/// `GET /api/sessions/events` do dono e do convidado da 8766.
pub async fn events(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (fwd, who) = match who(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let grant = match &who {
        Some(caller) if req.method() == Method::GET => caller.grant().cloned(),
        _ => return refuse_or_pass(&st, peer, req, &fwd).await,
    };
    let (tx, rx) = mpsc::channel::<Bytes>(16);
    let mode = ListMode::of(&st.hub, req.uri().query(), &viewer(&req, grant.as_ref()));
    if let Some(login) = req.extensions().get::<crate::login_guests::gate::Login>() {
        tokio::spawn(login_loop(st.hub.subscribe(&st.list, &st.devices, &st.diag, false, false), st.login_guests.clone(), login.token.clone(), tx, mode));
    } else { match (grant, st.share.clone()) {
        (None, _) => {
            // Só o dono; pelo Connect, só com credencial de aparelho. Aparelho ilegível é ignorado sem afetar a lista.
            let trusted = fwd.client_ip != crate::devices::CONNECT_PEER || req.extensions().get::<crate::connect::gate::DeviceCaller>().is_some();
            if trusted && let Some((kind, id)) = crate::devices::parse(req.uri().query())
                && !st.devices.is_known(&id) {
                let (devices, diag) = (st.devices.clone(), st.diag.clone());
                // Antes de assinar: a primeira lista desta conexão já traz o aparelho.
                if let Err(error) = tokio::task::spawn_blocking({ let diag = diag.clone(); move || devices.record(kind, &id, &diag) }).await {
                    tracing::warn!(code = "devices_task_failed", error = &error as &dyn std::error::Error, "registro do aparelho caiu");
                    diag.report("rust.devices", "", "devices_task_failed", "registro do aparelho caiu");
                }
            }
            st.hub.bind_connect(&st.connect_supervisor);
            st.hub.bind_assistant(&st.assistant, &st.hangar_dir);
            let music = wants_music(req.uri().query());
            tokio::spawn(client_loop(st.hub.subscribe(&st.list, &st.devices, &st.diag, true, music), tx, mode));
        }
        (Some(grant), Some(share)) => {
            tokio::spawn(guest_loop(st.hub.subscribe(&st.list, &st.devices, &st.diag, false, false), share, grant.token.clone(), tx, mode));
        }
        // Convidado sem convites no Rust não existe: o porteiro nem sobe.
        (Some(_), None) => return pass(&st, req, &fwd).await,
    }
    }
    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|b| (Ok::<Bytes, Infallible>(b), rx)) });
    let mut resp = Response::new(Body::from_stream(stream));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream; charset=utf-8"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    cors(req.headers(), h);
    resp
}

/// `GET /api/sessions` do dono e do convidado: o retrato de até 2 s (o do tique, com lista aberta).
pub async fn list(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (fwd, who) = match who(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if who.is_none() || req.method() != Method::GET {
        return refuse_or_pass(&st, peer, req, &fwd).await;
    }
    // Relido agora: o grant do porteiro é desta mesma requisição, mas o registro é a fonte.
    let login = req.extensions().get::<crate::login_guests::gate::Login>().cloned();
    let guest = match who.as_ref().and_then(|c| c.grant()).filter(|_|login.is_none()) {
        None => None,
        Some(grant) => match st.share.as_ref().and_then(|s| s.store.lookup_token(&grant.token).map(|g| (g, s.clone()))) {
            Some(found) => Some(found),
            None => return pass(&st, req, &fwd).await,
        },
    };
    let produced = match st.list.snapshot().await {
        Ok(p) => p,
        Err(e) => return unavailable(&st, req.headers(), e),
    };
    let view = if let Some(login) = login {
        match login_rows(st.login_guests.clone(), produced.clone(), login.guest).await {
            Ok(rows) => list_view(&rows),
            Err(()) => return unavailable(&st, req.headers(), ListError { code: "guests_worker_failed", detail: "" }),
        }
    } else { match &guest {
        None => owner_view(&st, &produced),
        Some((guest, share)) => list_view(&guest_rows(visible(&produced), guest, &guest_requests(guest, &share.access_requests))),
    }};
    let view = match view {
        Ok(view) => view,
        Err(_) => return unavailable(&st, req.headers(), ListError { code: "list_unserializable", detail: "" }),
    };
    let mut resp = Response::new(Body::empty());
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    // Quem não vai continuar pela diferença não ocupa a vaga de quem vai.
    if wants_delta(req.uri().query()) && let Ok(rev) = HeaderValue::from_str(view.rev()) {
        st.hub.hand_out(viewer(&req, who.as_ref().and_then(|c| c.grant())), &view);
        resp.headers_mut().insert(LIST_REV, rev);
    }
    let body = crate::routes::maybe_gzip_async(req.headers(), resp.headers_mut(), view.array().into_bytes()).await;
    *resp.body_mut() = Body::from(body);
    cors(req.headers(), resp.headers_mut());
    resp
}

/// O que o dono vê: as sessões vivas e as que caíram e dá para reabrir.
fn owner_view(st: &AppState, produced: &Produced) -> serde_json::Result<ListView> {
    let mut rows = visible(produced);
    let fallen = st.list.env().dirs.as_ref().map(|dirs| crate::session_open::fallen::rows(&dirs.home, &rows)).unwrap_or_default();
    rows.extend(fallen.iter());
    list_view(rows.iter().copied())
}

/// As linhas de `GET /api/sessions` do dono, para quem as junta com as de outros PCs. O erro é a frase da falha.
pub(crate) async fn owner_rows(st: &AppState) -> Result<Vec<Value>, String> {
    let read = async {
        let broken = |_| ListError { code: "list_unserializable", detail: "" };
        let view = owner_view(st, &st.list.snapshot().await?).map_err(broken)?;
        serde_json::from_str(&view.array()).map_err(broken)
    };
    read.await.map_err(|e: ListError| {
        st.diag.report("rust.list_route_failed", "", e.code, "lista do dono indisponível para a frota");
        unavailable_detail(&e)["msg"].as_str().unwrap_or(e.code).to_owned()
    })
}

/// 503 no formato do `api.py` (`_mux_indisponivel`, `_lista_indisponivel`): "não sei quais sessões
/// existem" nunca vira "você não tem nenhuma".
fn unavailable(st: &AppState, req: &HeaderMap, e: ListError) -> Response {
    st.diag.report("rust.list_route_failed", "", e.code, "lista do dono indisponível no GET");
    let mut resp = (StatusCode::SERVICE_UNAVAILABLE, [(header::CONTENT_TYPE, "application/json")],
        json!({"detail": unavailable_detail(&e)}).to_string()).into_response();
    cors(req, resp.headers_mut());
    resp
}

/// O `detail` do 503 da lista, também para as rotas que dependem dela para saber se a sessão existe.
pub(crate) fn unavailable_detail(e: &ListError) -> Value {
    if e.code == "mux_unavailable" {
        json!({"code": "erro_mux_indisponivel", "params": {"detalhe": e.detail},
            "msg": "o tmux não respondeu — a lista de sessões está indisponível"})
    } else {
        json!({"code": "erro_lista_indisponivel", "params": {"detalhe": e.code}, "msg": "a lista de sessões está indisponível"})
    }
}

async fn login_rows(service:Arc<crate::login_guests::Service>,produced:Produced,guest:crate::login_guests::store::Guest)->Result<Vec<SessionRow>,()> {
    tokio::task::spawn_blocking(move||produced.rows.iter().filter(|row|service.store.visible(Some(&guest),&row.name,row.lifecycle_id.as_deref())).map(|row|{let mut row=row.clone();crate::owner_ask::hide(&mut row);row}).map(|row|SessionRow{ports:Vec::new(),rename_suggestion:None,rename_weak:false,description_suggestion:None,scheduled:None,..row}).collect()).await.map_err(|_|())
}

async fn login_loop(mut sub:Subscription,service:Arc<crate::login_guests::Service>,token:String,out:mpsc::Sender<Bytes>,mut list:ListMode) {
    let start=tokio::time::Instant::now();
    let mut refresh=tokio::time::interval(TICK);
    let mut ping=tokio::time::interval_at(start+PING_EVERY,PING_EVERY);
    let mut comment=tokio::time::interval_at(start+COMMENT_EVERY,COMMENT_EVERY);
    let mut previous=None::<ListView>;let mut error=None;
    loop {
        let read=service.clone();let credential=token.clone();
        let Some(guest)=tokio::task::spawn_blocking(move||read.store.lookup(credential.as_bytes())).await.ok().flatten() else{return};
        let published=sub.rx.borrow_and_update().clone();
        if let Some((code,frame))=&published.error {
            if error!=Some(*code) {if !push(&out,frame.clone()).await{return;}error=Some(*code);}
            previous=None;
        }else if let Some(rows)=&published.rows {
            error=None;
            let Ok(rows)=login_rows(service.clone(),rows.clone(),guest).await else{let _=push(&out,error_frame("guests_worker_failed")).await;return;};
            let Ok(view)=list_view(&rows) else{return};
            if !previous.as_ref().is_some_and(|last|last.same_rows(&view)) {
                if !push(&out,list.frame(&view)).await{return;}
                previous=Some(view);
            }
        }
        tokio::select! {
            _=out.closed()=>return,
            _=refresh.tick()=>{},
            _=ping.tick()=>if !push(&out,ping_frame()).await{return},
            _=comment.tick()=>if !push(&out,comment_frame()).await{return},
            changed=sub.rx.changed()=>if changed.is_err(){return},
        }
    }
}

/// Os grupos `orq` da última lista; sem lista ainda, nenhum.
pub(crate) fn current_orq_groups(st: &AppState) -> Vec<String> {
    st.list.last_rows().map(|rows| super::reply::orq_groups(rows.iter())).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assistant_counts_no_open_card_outside_active() {
        use chrono::TimeZone;
        use hangar_api::assistant::{CardBody, MessageKind, Settings};
        let dir = tempfile::tempdir().unwrap();
        let store = hangar_assistant::Store::open(&hangar_assistant::store_path(dir.path())).unwrap();
        let now = chrono::Utc.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap();
        let task = CardBody::Task { title: "Revisar".into(), context: "PR 12".into(), cwd: None, provider: None, links: Vec::new(), machine: None, model: None, effort: None, account: None, send_to: None, reasons: Default::default() };
        store.add_message(MessageKind::Assistant, "", None, Some(task), now).unwrap();
        // Ligado, mas fora do Beta.
        store.save_settings(Settings { enabled: true, ..Settings::default() }, now).unwrap();
        assert_eq!(assistant_counts(&store).unwrap(), (0, 0, false, 0, 0, 0, 0));
        store.save_settings(Settings { enabled: true, beta: true, ..Settings::default() }, now).unwrap();
        assert_eq!(assistant_counts(&store).unwrap(), (1, 1, false, 0, 1, 0, 0));
        store.mark_seen(None).unwrap();
        assert_eq!(assistant_counts(&store).unwrap(), (1, 0, false, 0, 1, 0, 0));
    }

    fn published(sessions: &str, seq: u64) -> Published {
        Published { sessions: Some(sse_frame("sessions", sessions, None)), sessions_seq: seq, ..Default::default() }
    }

    #[test]
    fn a_connection_sends_each_frame_once() {
        let mut sent = Sent::default();
        let p = published("[1]", 1);
        assert_eq!(frames(&p, &mut sent).len(), 1);
        assert!(frames(&p, &mut sent).is_empty(), "nada mudou");
        let err = Published { error: Some(("mux_unavailable", error_frame("mux_unavailable"))), error_seq: 1, ..p.clone() };
        let f = frames(&err, &mut sent);
        assert!(f.len() == 1 && f[0].starts_with(b"event: list_error"));
        assert!(frames(&err, &mut sent).is_empty(), "erro uma vez só");
        let back = Published { sessions_seq: 2, error: None, ..err.clone() };
        assert!(frames(&back, &mut sent)[0].starts_with(b"event: sessions"));
    }

    /// A lista de avisos ignorados sai quando a rota grava, e de novo só com outra gravação.
    #[tokio::test]
    async fn notice_ignores_event_follows_what_the_route_published() {
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let (mut last, mut sent, diag) = (Last::default(), Sent::default(), DiagClient::new());
        let read = |json: &str| Some(Ok(Arc::<str>::from(json)));
        publish_notice_ignores(&tx, &mut last, read(r#"{"keys":[]}"#), &diag);
        let first = frames(&tx.borrow(), &mut sent);
        assert!(first.len() == 1 && first[0].starts_with(b"event: notice_ignores"), "{first:?}");
        publish_notice_ignores(&tx, &mut last, read(r#"{"keys":[]}"#), &diag);
        assert!(frames(&tx.borrow(), &mut sent).is_empty(), "a mesma lista não sai de novo");
        // Leitura com falha não apaga o que os clientes já têm.
        publish_notice_ignores(&tx, &mut last, Some(Err("notice_ignores_unreadable")), &diag);
        assert!(frames(&tx.borrow(), &mut sent).is_empty());
        publish_notice_ignores(&tx, &mut last, read(r#"{"keys":["hook:Stop"]}"#), &diag);
        let changed = frames(&tx.borrow(), &mut sent);
        assert!(changed.len() == 1 && std::str::from_utf8(&changed[0]).unwrap().contains("hook:Stop"));
    }

    fn with_rows(tx: &watch::Sender<Arc<Published>>, rows: &[(&str, &str)]) {
        let rows = rows.iter().map(|(name, life)| serde_json::from_value(json!({"name": name, "lifecycle_id": life})).unwrap()).collect();
        let produced = Produced { rows: Arc::new(rows), facts: Arc::new(crate::list::facts::ListFacts { unknown: false, ..Default::default() }) };
        let mut next = (**tx.borrow()).clone();
        next.rows = Some(produced);
        tx.send_replace(Arc::new(next));
    }

    /// Resumos guardados por (nome, vida), filtrados pelas linhas atuais como o motor faz.
    fn summaries(stored: &'static [(&'static str, &'static str, &'static str)]) -> impl Fn(&[(&str, Option<&str>)]) -> Value {
        move |current| {
            let reviews: serde_json::Map<String, Value> = stored.iter()
                .filter(|(name, life, _)| current.iter().any(|(n, l)| n == name && *l == Some(*life)))
                .map(|(name, _, state)| ((*name).to_owned(), json!({"review_id": "r-1", "state": state, "badge": null, "updated_at": "2026-11-18T10:00:00Z"})))
                .collect();
            json!({"reviews": reviews})
        }
    }

    fn work_reviews_body(frames: &[Bytes]) -> Option<Value> {
        let frame = std::str::from_utf8(frames.iter().find(|f| f.starts_with(b"event: work_reviews\r\n"))?).unwrap();
        let data = frame.lines().find_map(|line| line.strip_prefix("data: "))?;
        Some(serde_json::from_str(data).unwrap())
    }

    /// O evento sai na primeira lista, de novo só quando o resumo muda, e perde a sessão que saiu das linhas.
    #[test]
    fn work_reviews_event_follows_the_summaries_and_the_rows() {
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let (mut last, mut sent) = (Last::default(), Sent::default());
        publish_work_reviews(&tx, &mut last, 0, summaries(&[("a", "l1", "waiting")]));
        assert!(frames(&tx.borrow(), &mut sent).is_empty(), "sem lista boa não há o que resumir");
        with_rows(&tx, &[("a", "l1"), ("b", "l2")]);
        frames(&tx.borrow(), &mut sent);
        publish_work_reviews(&tx, &mut last, 0, summaries(&[("a", "l1", "waiting")]));
        let first = work_reviews_body(&frames(&tx.borrow(), &mut sent)).expect("primeira publicação");
        assert_eq!(first["reviews"]["a"]["state"], "waiting");
        assert!(first["reviews"].get("b").is_none(), "sessão sem revisão fica fora");
        publish_work_reviews(&tx, &mut last, 0, |_| panic!("mesma versão e mesmas linhas não releem o motor"));
        publish_work_reviews(&tx, &mut last, 1, summaries(&[("a", "l1", "waiting")]));
        assert!(frames(&tx.borrow(), &mut sent).is_empty(), "o mesmo resumo não sai de novo");
        publish_work_reviews(&tx, &mut last, 2, summaries(&[("a", "l1", "done")]));
        let changed = work_reviews_body(&frames(&tx.borrow(), &mut sent)).expect("resumo mudou");
        assert_eq!(changed["reviews"]["a"]["state"], "done");
        // Renomeada: o nome antigo sai das linhas, e o resumo dele com ele, mesmo sem versão nova.
        with_rows(&tx, &[("a2", "l1"), ("b", "l2")]);
        frames(&tx.borrow(), &mut sent);
        publish_work_reviews(&tx, &mut last, 2, summaries(&[("a", "l1", "done")]));
        let renamed = work_reviews_body(&frames(&tx.borrow(), &mut sent)).expect("linhas mudaram");
        assert_eq!(renamed, json!({"reviews": {}}));
    }

    fn share_state(home: &Path) -> Arc<ShareState> {
        let dirs = crate::list::discover_other::Dirs { home: home.into(), claude: home.join(".claude"),
            codex_home: home.join(".codex"), pi_sessions: home.join("pi"), omp_config: home.join("omp"),
            omp_agent: home.join("omp/agent"), kimi_home: home.join("kimi") };
        crate::share::from_env(Some(home.join("shares.json")), Some(&dirs), "missing-test-mux".into(), None).unwrap()
    }

    /// O que o dono e o convidado recebem ao abrir a lista deste hub.
    async fn owner_and_guest_frames(hub: Arc<ListHub>) -> (Vec<Bytes>, Vec<Bytes>) {
        let tmp = tempfile::tempdir().unwrap();
        let share = share_state(tmp.path());
        let (owner_tx, owner_rx) = mpsc::channel(16);
        tokio::spawn(client_loop(Subscription { hub: hub.clone(), rx: hub.tx.subscribe(), owner: true, music: false }, owner_tx, ListMode::Full));
        let (guest_tx, guest_rx) = mpsc::channel(16);
        let rx = hub.tx.subscribe();
        tokio::spawn(guest_loop(Subscription { hub, rx, owner: false, music: false }, share, "tok".into(), guest_tx, ListMode::Full));
        (drain(owner_rx).await, drain(guest_rx).await)
    }

    /// Uma produção boa com estas sessões e estados, nesta ordem.
    fn listed(rows: &[(&str, &str)]) -> Produced {
        let rows = rows.iter().map(|(name, state)| serde_json::from_value(json!({"name": name, "state": state})).unwrap()).collect();
        Produced { rows: Arc::new(rows), facts: Arc::new(crate::list::facts::ListFacts { unknown: false, ..Default::default() }) }
    }

    /// O corpo do quadro `sessions`, se há um entre estes.
    fn list_body(frames: &[Bytes]) -> Option<Value> {
        let frame = std::str::from_utf8(frames.iter().find(|f| f.starts_with(b"event: sessions\r\n"))?).unwrap();
        serde_json::from_str(frame.lines().find_map(|line| line.strip_prefix("data: "))?).ok()
    }

    fn row_names(rows: &Value) -> Vec<&str> { rows.as_array().unwrap().iter().map(|row| row["name"].as_str().unwrap()).collect() }

    /// Quem demora e pula publicações recebe a diferença sobre o que recebeu de verdade; a volta do erro também.
    #[test]
    fn a_delta_connection_gets_what_changed_since_its_own_last_frame() {
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let (mut last, diag) = (Last::default(), DiagClient::new());
        let mut publish = |outcome| publish(&tx, &mut last, outcome, &diag, None);
        let mut sent = Sent { list: ListMode::Delta(None), ..Sent::default() };
        publish(Ok(listed(&[("a", "idle"), ("b", "idle"), ("c", "idle")])));
        let first = list_body(&frames(&tx.borrow(), &mut sent)).unwrap();
        assert_eq!((first.get("base"), row_names(&first["rows"])), (None, vec!["a", "b", "c"]));
        publish(Ok(listed(&[("a", "working"), ("b", "idle"), ("c", "idle")])));
        publish(Ok(listed(&[("a", "working"), ("b", "working"), ("c", "idle")])));
        let second = list_body(&frames(&tx.borrow(), &mut sent)).unwrap();
        assert_eq!((&second["base"], row_names(&second["rows"]), &second["removed"]), (&first["seq"], vec!["a", "b"], &json!([])));
        publish(Err("mux_unavailable"));
        assert!(list_body(&frames(&tx.borrow(), &mut sent)).is_none(), "o erro não mexe na lista");
        publish(Ok(listed(&[("a", "working"), ("b", "working"), ("c", "idle")])));
        let back = list_body(&frames(&tx.borrow(), &mut sent)).expect("a volta reemite para limpar o erro");
        assert_eq!((&back["base"], &back["rows"]), (&second["seq"], &json!([])));
        let old = list_body(&frames(&tx.borrow(), &mut Sent::default())).unwrap();
        assert_eq!(row_names(&old), ["a", "b", "c"], "quem não anuncia recebe o array de sempre");
    }

    #[test]
    fn the_list_resumes_from_the_get_once_and_only_for_who_read_it() {
        let hub = ListHub::default();
        let read = list_view(listed(&[("a", "idle"), ("b", "idle"), ("c", "idle")]).rows.iter()).unwrap();
        let now = list_view(listed(&[("a", "idle"), ("b", "working"), ("c", "idle")]).rows.iter()).unwrap();
        hub.hand_out("owner".into(), &read);
        let query = format!("list_delta=1&list_rev={}", read.rev());
        let first = |hub: &ListHub, query: &str, viewer: &str| list_body(&[ListMode::of(hub, Some(query), viewer).frame(&now)]).unwrap();
        assert!(first(&hub, &query, "guest:x").get("base").is_none(), "outro leitor não parte dele");
        assert!(first(&ListHub::default(), &query, "owner").get("base").is_none(), "nem o servidor que reiniciou");
        let resumed = first(&hub, &query, "owner");
        assert_eq!((resumed["base"].as_str(), row_names(&resumed["rows"])), (Some(read.rev()), vec!["b"]));
        assert!(first(&hub, &query, "owner").get("base").is_none(), "a mesma URL de novo recebe a lista inteira");
        assert_eq!(row_names(&first(&hub, "device=ios%3Ba", "owner")), ["a", "b", "c"]);
        for _ in 0..=HANDED_MAX { hub.hand_out("owner".into(), &now); }
        assert_eq!(lock(&hub.handed).len(), HANDED_MAX, "o que ninguém busca não se acumula");
    }

    #[tokio::test]
    async fn a_guest_delta_never_shows_a_session_outside_the_invite() {
        async fn next_list(rx: &mut mpsc::Receiver<Bytes>) -> Value {
            loop {
                let frame = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("quadro em 5 s").expect("lista aberta");
                let text = String::from_utf8_lossy(&frame).into_owned();
                assert!(!text.contains("secret"), "{text}");
                if let Some(body) = list_body(&[frame]) { return body; }
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let share = share_state(tmp.path());
        let (_, token) = share.store.create_redeemed("mine", None, Kind::Share).unwrap();
        let (_, other) = share.store.create_redeemed("also", None, Kind::Share).unwrap();
        assert_eq!(share.store.attach(&token, &other).unwrap(), 1);
        let hub = Arc::new(ListHub::default());
        let (mut last, diag) = (Last::default(), DiagClient::new());
        publish(&hub.tx, &mut last, Ok(listed(&[("secret", "idle"), ("mine", "idle"), ("also", "idle")])), &diag, None);
        let (tx, mut rx) = mpsc::channel(16);
        let sub = Subscription { hub: hub.clone(), rx: hub.tx.subscribe(), owner: false, music: false };
        tokio::spawn(guest_loop(sub, share, token, tx, ListMode::Delta(None)));
        let first = next_list(&mut rx).await;
        assert_eq!(row_names(&first["rows"]), ["mine", "also"]);
        // Só o que ele não vê mudou (estado, nome, lugar, saída): nada sai, e a mudança seguinte parte do primeiro quadro.
        publish(&hub.tx, &mut last, Ok(listed(&[("mine", "idle"), ("secret-2", "working"), ("also", "idle")])), &diag, None);
        publish(&hub.tx, &mut last, Ok(listed(&[("mine", "working"), ("also", "idle"), ("secret-3", "idle")])), &diag, None);
        let second = next_list(&mut rx).await;
        assert_eq!((&second["base"], row_names(&second["rows"]), &second["removed"]), (&first["seq"], vec!["mine"], &json!([])));
        assert!(second.get("order").is_none(), "a ordem entre as dele não mudou");
        publish(&hub.tx, &mut last, Ok(listed(&[("mine", "working")])), &diag, None);
        let third = next_list(&mut rx).await;
        assert_eq!((&third["base"], &third["rows"], &third["removed"]), (&second["seq"], &json!([]), &json!(["also"])));
    }

    #[tokio::test]
    async fn the_work_reviews_event_reaches_the_owner_list_and_never_a_guest() {
        let hub = Arc::new(ListHub::default());
        with_rows(&hub.tx, &[("a", "l1")]);
        publish_work_reviews(&hub.tx, &mut Last::default(), 0, summaries(&[("a", "l1", "waiting")]));
        let (owner, guest) = owner_and_guest_frames(hub).await;
        assert!(work_reviews_body(&owner).is_some());
        assert!(work_reviews_body(&guest).is_none());
    }

    #[tokio::test]
    async fn the_hide_children_event_reaches_the_owner_list_and_never_a_guest() {
        let hub = Arc::new(ListHub::default());
        publish_hide_children(&hub.tx, &mut Last::default(), Some(r#"{"enabled":true,"stamp":5}"#.into()));
        let (owner, guest) = owner_and_guest_frames(hub).await;
        let sent = |frames: Vec<Bytes>| frames.iter().any(|f| f.starts_with(b"event: hide_children\r\n"));
        assert!(sent(owner));
        assert!(!sent(guest));
    }

    #[test]
    fn a_guest_row_never_carries_the_ports() {
        let share: crate::share::store::Share = serde_json::from_value(json!({"id": "1", "session": "s", "life": null,
            "created_at": 0.0, "code_expires_at": 0.0, "code_hash": "h"})).unwrap();
        let guest = Guest { token_hash: "t".into(), records: vec![share], invite: true };
        let row: SessionRow = serde_json::from_value(json!({"name": "s", "ports": [{"port": 8123, "process": "python3", "pid": 7}]})).unwrap();
        assert_eq!(row.ports.len(), 1);
        let rows = guest_rows([&row], &guest, &HashMap::new());
        assert_eq!(rows.len(), 1);
        assert!(serde_json::to_value(&rows[0]).unwrap().get("ports").is_none());
    }

    /// Os subagentes rodando são atividade da sessão que o convidado já vê, como o estado: o convite e o par recebem.
    #[test]
    fn a_guest_row_keeps_the_running_subagents() {
        let share: crate::share::store::Share = serde_json::from_value(json!({"id": "1", "session": "s", "life": null,
            "created_at": 0.0, "code_expires_at": 0.0, "code_hash": "h"})).unwrap();
        let row: SessionRow = serde_json::from_value(json!({"name": "s", "subagents_running": 2, "subagents_since": 5.0})).unwrap();
        for invite in [true, false] {
            let guest = Guest { token_hash: "t".into(), records: vec![share.clone()], invite };
            let seen = &guest_rows([&row], &guest, &HashMap::new())[0];
            assert_eq!((seen.subagents_running, seen.subagents_since), (2, Some(5.0)), "invite={invite}");
        }
    }

    /// A sugestão nunca chega ao convidado; a descrição só ao par, como a tarefa do grupo.
    #[test]
    fn a_guest_row_gets_the_description_only_as_a_pair_and_never_the_suggestion() {
        let share: crate::share::store::Share = serde_json::from_value(json!({"id": "1", "session": "s", "life": null,
            "created_at": 0.0, "code_expires_at": 0.0, "code_hash": "h"})).unwrap();
        let row: SessionRow = serde_json::from_value(json!({"name": "s", "description": "Tela de login",
            "description_suggestion": "Corrige o login", "pair_task": "ABC-1 Login"})).unwrap();
        for invite in [true, false] {
            let guest = Guest { token_hash: "t".into(), records: vec![share.clone()], invite };
            let seen = &guest_rows([&row], &guest, &HashMap::new())[0];
            assert_eq!(seen.description_suggestion, None, "invite={invite}");
            assert_eq!(seen.description.is_some(), !invite, "invite={invite}");
            assert_eq!(seen.description.is_some(), seen.pair_task.is_some(), "a descrição segue a tarefa do grupo");
        }
    }

    /// A tarefa agendada é do dono: nem o convidado de convite nem o par a recebem.
    #[test]
    fn a_guest_row_never_gets_the_scheduled_mark() {
        let share: crate::share::store::Share = serde_json::from_value(json!({"id": "1", "session": "s", "life": null,
            "created_at": 0.0, "code_expires_at": 0.0, "code_hash": "h"})).unwrap();
        let row: SessionRow = serde_json::from_value(json!({"name": "s",
            "scheduled": {"task": "t1", "name": "Revisão", "next_run_at": null}})).unwrap();
        assert!(row.scheduled.is_some());
        for invite in [true, false] {
            let guest = Guest { token_hash: "t".into(), records: vec![share.clone()], invite };
            assert_eq!(guest_rows([&row], &guest, &HashMap::new())[0].scheduled, None, "invite={invite}");
        }
    }

    #[test]
    fn nav_map_is_pruned_with_the_request() {
        let mut sent = Sent::default();
        let marker = crate::nav_requests::Marker { url: "u".into(), ts: 1.0 };
        let p = Published { nav: Arc::new(nav_entries(&[("a".into(), marker)])), ..Default::default() };
        assert_eq!(frames(&p, &mut sent).len(), 1);
        frames(&Published::default(), &mut sent);
        assert!(sent.nav.is_empty());
    }

    #[test]
    fn the_vault_event_goes_out_only_on_change_and_again_to_a_new_list() {
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let mut last = Last::default();
        let feed = Arc::new(crate::vault::requests::Feed { state: Some(crate::vault::State::Open), requests: vec![] });
        publish_vault(&tx, &mut last, feed.clone());
        let seq = tx.borrow().vault_seq;
        publish_vault(&tx, &mut last, Arc::new((*feed).clone()));
        assert_eq!(tx.borrow().vault_seq, seq, "igual não republica");
        let p = tx.borrow().clone();
        let f = frames(&p, &mut Sent::default());
        assert!(f.iter().any(|f| f.starts_with(b"event: vault\r\n")), "quem abre a lista recebe o último");
        let mut sent = Sent::default();
        frames(&p, &mut sent);
        assert!(frames(&p, &mut sent).is_empty(), "uma vez por conexão");
    }

    const MUSIC_STATE: &str = r#"{"active":"vlc","players":[],"at_ms":1}"#;

    #[test]
    fn the_music_event_goes_out_only_on_change_and_again_to_a_new_list() {
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let mut last = Last::default();
        publish_music(&tx, &mut last, None);
        assert!(tx.borrow().music.is_none(), "antes da primeira leitura nada sai");
        let state: Arc<str> = Arc::from(MUSIC_STATE);
        publish_music(&tx, &mut last, Some(state.clone()));
        let seq = tx.borrow().music_seq;
        publish_music(&tx, &mut last, Some(state));
        assert_eq!(tx.borrow().music_seq, seq, "o mesmo estado não republica");
        let p = tx.borrow().clone();
        let first = frames(&p, &mut Sent::default());
        let frame = first.iter().find(|f| f.starts_with(b"event: music\r\n")).expect("quem abre a lista recebe o último");
        assert!(std::str::from_utf8(frame).unwrap().contains(MUSIC_STATE), "o quadro leva o MusicState");
        let mut sent = Sent::default();
        frames(&p, &mut sent);
        assert!(frames(&p, &mut sent).is_empty(), "uma vez por conexão");
    }

    #[test]
    fn the_music_frame_is_dropped_when_the_producer_stops() {
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let mut last = Last::default();
        let state: Arc<str> = Arc::from(MUSIC_STATE);
        publish_music(&tx, &mut last, Some(state.clone()));
        publish_music(&tx, &mut last, None);
        let p = tx.borrow().clone();
        assert!(!frames(&p, &mut Sent::default()).iter().any(|f| f.starts_with(b"event: music\r\n")), "lista nova recebeu o quadro velho");
        publish_music(&tx, &mut last, Some(state));
        assert!(tx.borrow().music.is_some(), "a leitura nova depois da volta sai");
    }

    #[test]
    fn only_an_owner_list_with_music_1_counts_as_music_demand() {
        assert!(wants_music(Some("device=pwa;a1&music=1")));
        assert!(!wants_music(None) && !wants_music(Some("device=pwa;a1")) && !wants_music(Some("music=0")));
        let hub = Arc::new(ListHub::default());
        let music = |hub: &ListHub| lock(&hub.refs).music;
        let (plain, start) = hub.join(true, wants_music(Some("device=pwa;a1")));
        assert!(start, "a primeira lista liga o produtor");
        assert_eq!(music(&hub), 0, "lista do dono sem music=1 não liga a música");
        let (guest, _) = hub.join(false, true);
        assert_eq!(music(&hub), 0, "o convidado nunca liga a música");
        let (asked, start) = hub.join(true, wants_music(Some("music=1")));
        assert!(!start, "o produtor já roda");
        assert_eq!(music(&hub), 1, "a lista do dono com music=1 liga a música");
        drop((plain, guest));
        assert_eq!(music(&hub), 1);
        drop(asked);
        assert_eq!(music(&hub), 0, "a lista que pediu a música fechou");
    }

    #[tokio::test]
    async fn the_music_event_reaches_only_the_owner_list_that_asked_for_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = crate::list::discover_other::Dirs { home: tmp.path().into(), claude: tmp.path().join(".claude"),
            codex_home: tmp.path().join(".codex"), pi_sessions: tmp.path().join("pi"), omp_config: tmp.path().join("omp"),
            omp_agent: tmp.path().join("omp/agent"), kimi_home: tmp.path().join("kimi") };
        let share = crate::share::from_env(Some(tmp.path().join("shares.json")), Some(&dirs), "missing-test-mux".into(), None).unwrap();
        let hub = Arc::new(ListHub::default());
        publish_music(&hub.tx, &mut Last::default(), Some(Arc::from(MUSIC_STATE)));
        let (owner_tx, owner_rx) = mpsc::channel(16);
        tokio::spawn(client_loop(Subscription { hub: hub.clone(), rx: hub.tx.subscribe(), owner: true, music: true }, owner_tx, ListMode::Full));
        let (phone_tx, phone_rx) = mpsc::channel(16);
        tokio::spawn(client_loop(Subscription { hub: hub.clone(), rx: hub.tx.subscribe(), owner: true, music: false }, phone_tx, ListMode::Full));
        let (guest_tx, guest_rx) = mpsc::channel(16);
        let rx = hub.tx.subscribe();
        tokio::spawn(guest_loop(Subscription { hub, rx, owner: false, music: false }, share, "tok".into(), guest_tx, ListMode::Full));
        let is_music = |f: &Bytes| f.starts_with(b"event: music\r\n");
        assert!(drain(owner_rx).await.iter().any(is_music));
        assert!(!drain(phone_rx).await.iter().any(is_music), "a lista do dono que não pediu a música");
        assert!(!drain(guest_rx).await.iter().any(is_music));
    }

    async fn drain(mut rx: mpsc::Receiver<Bytes>) -> Vec<Bytes> {
        let mut out = Vec::new();
        while let Ok(Some(frame)) = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await { out.push(frame); }
        out
    }

    #[test]
    fn the_bench_event_goes_out_on_change_and_is_owner_only() {
        assert!(crate::side::owner_only(b"event: bench\r\ndata: {}\r\n\r\n"), "no chat também é só do dono");
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let mut last = Last::default();
        publish_bench(&tx, &mut last, None);
        assert!(tx.borrow().bench.is_none(), "sem bancada ligada, nada");
        let event = json!({"active": null, "finished": {"run_id": "r1", "state": "done"}});
        publish_bench(&tx, &mut last, Some(event.clone()));
        let seq = tx.borrow().bench_seq;
        publish_bench(&tx, &mut last, Some(event));
        assert_eq!(tx.borrow().bench_seq, seq, "igual não republica");
        let p = tx.borrow().clone();
        let f = frames(&p, &mut Sent::default());
        assert!(f.iter().any(|f| f.starts_with(b"event: bench\r\n") && String::from_utf8_lossy(f).contains("\"run_id\":\"r1\"")), "quem abre a lista recebe o último");
    }

    #[tokio::test]
    async fn the_vault_event_reaches_the_owner_list_and_never_a_guest() {
        assert!(crate::side::owner_only(b"event: vault\r\ndata: {}\r\n\r\n"), "no chat também é só do dono");
        let requests = crate::vault::requests::Requests::default();
        let hub = Arc::new(ListHub { vault: requests.feed(), ..ListHub::default() });
        requests.note_state(crate::vault::State::Open);
        publish_vault(&hub.tx, &mut Last::default(), hub.vault.clone().borrow_and_update().clone());
        let (owner, guest) = owner_and_guest_frames(hub).await;
        let is_vault = |f: &Bytes| f.starts_with(b"event: vault\r\n");
        assert!(owner.iter().any(is_vault));
        assert!(!guest.iter().any(is_vault));
    }

    #[test]
    fn the_integrations_approvals_event_goes_out_only_on_change_and_again_to_a_new_list() {
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let mut last = Last::default();
        let feed = Arc::new(hangar_integrations::approvals::ApprovalFeed { requests: vec![] });
        publish_integrations_approvals(&tx, &mut last, feed.clone());
        let seq = tx.borrow().integrations_approvals_seq;
        publish_integrations_approvals(&tx, &mut last, Arc::new((*feed).clone()));
        assert_eq!(tx.borrow().integrations_approvals_seq, seq, "igual não republica");
        let p = tx.borrow().clone();
        let f = frames(&p, &mut Sent::default());
        assert!(
            f.iter().any(|f| f.starts_with(b"event: integrations_approvals\r\n")),
            "quem abre a lista recebe o último"
        );
        let mut sent = Sent::default();
        frames(&p, &mut sent);
        assert!(frames(&p, &mut sent).is_empty(), "uma vez por conexão");
    }

    #[tokio::test]
    async fn the_integrations_approvals_event_reaches_the_owner_list_and_never_a_guest() {
        assert!(
            crate::side::owner_only(b"event: integrations_approvals\r\ndata: {}\r\n\r\n"),
            "no chat também é só do dono"
        );
        let approvals = hangar_integrations::ApprovalStore::new();
        let hub = Arc::new(ListHub::with_feeds(watch::channel(Arc::default()).1, approvals.feed()));
        let _waiter = approvals.open_request(hangar_integrations::OpenApprovalRequest {
            origin: "pc::s1".into(),
            session_key: "k1".into(),
            integration_id: "github".into(),
            integration_name: "GitHub".into(),
            tool: "create_issue".into(),
            arguments_preview: "{}".into(),
            reason: "criar issue".into(),
        }).unwrap();
        publish_integrations_approvals(&hub.tx, &mut Last::default(), hub.integrations_approvals.clone().borrow_and_update().clone());
        let (owner, guest) = owner_and_guest_frames(hub).await;
        let is_approvals = |f: &Bytes| f.starts_with(b"event: integrations_approvals\r\n");
        assert!(owner.iter().any(is_approvals));
        assert!(!guest.iter().any(is_approvals));
    }

    #[tokio::test]
    async fn the_request_to_connect_an_assistant_reaches_the_owner_list_and_never_a_guest() {
        assert!(crate::side::owner_only(b"event: own_assistant\r\ndata: {}\r\n\r\n"), "no chat também é só do dono");
        let requests = Arc::new(hangar_own_assistant::Requests::default());
        let hub = Arc::new(ListHub::default());
        hub.bind_own_assistant(requests.feed());
        let _waiting = requests.open("casa", "web", "Harvey", "http://127.0.0.1:8790").unwrap();
        let mut last = Last::default();
        publish_own_assistant(&hub.tx, &mut last, current_own_assistant(&mut hub.own_assistant.get().cloned()));
        let seq = hub.tx.borrow().own_assistant_seq;
        publish_own_assistant(&hub.tx, &mut last, current_own_assistant(&mut hub.own_assistant.get().cloned()));
        assert_eq!(hub.tx.borrow().own_assistant_seq, seq, "igual não republica");
        let (owner, guest) = owner_and_guest_frames(hub).await;
        let is_request = |f: &Bytes| f.starts_with(b"event: own_assistant\r\n");
        assert!(owner.iter().any(is_request));
        assert!(!guest.iter().any(is_request));
    }

    fn outbox_feed(ids: &[&str]) -> Arc<hangar_whatsapp::outbox::Feed> {
        Arc::new(hangar_whatsapp::outbox::Feed { drafts: ids.iter().map(|id| json!({"id": id, "state": "pending"})).collect(), edit: false })
    }

    /// Sem WhatsApp com envio nada sai; lida a lista, sai mesmo vazia, também para a lista que fechou e reabriu (o
    /// produtor recomeça do zero), senão a folha aberta pelo aviso fica esperando para sempre.
    #[test]
    fn the_whatsapp_outbox_event_goes_out_once_read_and_only_on_change() {
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let mut last = Last::default();
        publish_whatsapp_outbox(&tx, &mut last, None);
        assert!(tx.borrow().whatsapp_outbox.is_none(), "sem WhatsApp com envio, nada sai");
        publish_whatsapp_outbox(&tx, &mut last, Some(outbox_feed(&[])));
        assert!(tx.borrow().whatsapp_outbox.as_ref().is_some_and(|f| f.starts_with(b"event: whatsapp_outbox\r\ndata: {\"drafts\":[],\"edit\":false}")),
            "lida e vazia, sai");
        let (reopened, _rx) = watch::channel(Arc::new(Published::default()));
        publish_whatsapp_outbox(&reopened, &mut Last::default(), Some(outbox_feed(&[])));
        assert!(reopened.borrow().whatsapp_outbox.is_some(), "a lista reaberta recebe a vazia");
        let d1 = outbox_feed(&["d1"]);
        publish_whatsapp_outbox(&tx, &mut last, Some(d1.clone()));
        let seq = tx.borrow().whatsapp_outbox_seq;
        publish_whatsapp_outbox(&tx, &mut last, Some(d1));
        assert_eq!(tx.borrow().whatsapp_outbox_seq, seq, "a mesma lista não republica");
        let p = tx.borrow().clone();
        let mut sent = Sent::default();
        assert!(frames(&p, &mut sent).iter().any(|f| f.starts_with(b"event: whatsapp_outbox\r\n")), "quem abre a lista recebe o último");
        assert!(frames(&p, &mut sent).is_empty(), "uma vez por conexão");
        publish_whatsapp_outbox(&tx, &mut last, Some(outbox_feed(&[])));
        let f = frames(&tx.borrow(), &mut sent);
        assert!(f.iter().any(|f| f.starts_with(b"event: whatsapp_outbox\r\ndata: {\"drafts\":[],\"edit\":false}")), "o cartão respondido some");
    }

    /// Lista aberta antes de a subida ligar o WhatsApp: o produtor que nasceu sem ele passa a publicar depois da ligação.
    #[test]
    fn a_producer_born_before_the_whatsapp_binding_publishes_after_it() {
        let hub = ListHub::default();
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let mut last = Last::default();
        let mut outbox = hub.whatsapp.get().cloned();
        bind_outbox(&hub, &mut outbox);
        publish_whatsapp_outbox(&tx, &mut last, current_outbox(&mut outbox));
        assert!(outbox.is_none() && tx.borrow().whatsapp_outbox.is_none(), "ainda sem WhatsApp");
        let (_feed_tx, feed_rx) = watch::channel(Some(outbox_feed(&["d1"])));
        hub.bind_whatsapp(feed_rx);
        bind_outbox(&hub, &mut outbox);
        publish_whatsapp_outbox(&tx, &mut last, current_outbox(&mut outbox));
        assert!(tx.borrow().whatsapp_outbox.as_ref().is_some_and(|f| f.starts_with(b"event: whatsapp_outbox\r\ndata: {\"drafts\":[{")),
            "a volta seguinte à ligação publica o cartão");
    }

    #[tokio::test]
    async fn the_whatsapp_outbox_event_reaches_the_owner_list_and_never_a_guest() {
        assert!(crate::side::owner_only(b"event: whatsapp_outbox\r\ndata: {}\r\n\r\n"), "no chat também é só do dono");
        let (feed_tx, feed_rx) = watch::channel(Some(outbox_feed(&[])));
        let hub = Arc::new(ListHub::default());
        hub.bind_whatsapp(feed_rx);
        feed_tx.send_replace(Some(outbox_feed(&["d1"])));
        let mut outbox = hub.whatsapp.get().cloned();
        publish_whatsapp_outbox(&hub.tx, &mut Last::default(), current_outbox(&mut outbox));
        let (owner, guest) = owner_and_guest_frames(hub).await;
        let is_outbox = |f: &Bytes| f.starts_with(b"event: whatsapp_outbox\r\n");
        assert!(owner.iter().any(is_outbox));
        assert!(!guest.iter().any(is_outbox));
    }

    /// Os hosts dos quadros `connect`, em ordem.
    #[test]
    fn without_the_supervisor_bound_the_producer_says_nothing_about_connect() {
        assert_eq!(connect_host(&mut None), None, "um null aqui chegaria à lista do dono antes do host de verdade");
    }

    fn connect_hosts(frames: Vec<Bytes>) -> Vec<Value> {
        frames.iter().filter_map(|f| std::str::from_utf8(f).ok()?.strip_prefix("event: connect\r\ndata: ")?.split("\r\n").next()
            .and_then(|data| serde_json::from_str::<Value>(data).ok())).map(|data| data["host"].clone()).collect()
    }

    /// C4: o host sai só conferido de fora e com o túnel de pé; a lista nova recebe o último, e cada entrada e saída
    /// (passo ou túnel) gera um evento.
    #[test]
    fn the_connect_event_carries_the_host_only_while_ready_and_up_and_reaches_a_new_list() {
        let host = "casa.jeff.hangar.dev.br";
        let status = |step: Option<ConnectStep>, enabled: bool| ConnectStatus { enabled, running: true, host: Some(host.into()),
            error: None, stage: step.map(ConnectStage::at) };
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let (mut last, mut sent) = (Last::default(), Sent::default());
        let mut publish = |s: ConnectStatus| publish_connect(&tx, &mut last, ready_host(&s));
        publish(status(Some(ConnectStep::CheckingOutside), true));
        assert_eq!(connect_hosts(frames(&tx.borrow(), &mut sent)), [Value::Null], "a lista nova recebe o evento mesmo sem Connect");
        publish(status(Some(ConnectStep::CheckingOutside), true));
        assert!(connect_hosts(frames(&tx.borrow(), &mut sent)).is_empty(), "igual não sai de novo");
        publish(status(Some(ConnectStep::Ready), true));
        assert_eq!(connect_hosts(frames(&tx.borrow(), &mut sent)), [json!(host)], "entrou em ready");
        assert_eq!(connect_hosts(frames(&tx.borrow(), &mut Sent::default())), [json!(host)], "quem abre a lista agora recebe o host");
        publish(status(Some(ConnectStep::Ready), false));
        assert_eq!(connect_hosts(frames(&tx.borrow(), &mut sent)), [Value::Null], "o túnel caiu com o passo ainda em ready");
        publish(status(Some(ConnectStep::Ready), true));
        assert_eq!(connect_hosts(frames(&tx.borrow(), &mut sent)), [json!(host)], "o túnel voltou");
        publish(status(None, false));
        assert_eq!(connect_hosts(frames(&tx.borrow(), &mut sent)), [Value::Null], "saiu de ready: Connect parado");
    }

    #[tokio::test]
    async fn passive_observer_sees_published_rows_without_counting_as_subscriber() {
        let hub = Arc::new(ListHub::default());
        let mut observer = hub.observe();
        {
            let r = lock(&hub.refs);
            assert_eq!((r.clients, r.guests, r.running), (0, 0, false), "observe não liga o produtor nem conta cliente");
        }
        assert!(observer.rows().is_none());
        let row: SessionRow = serde_json::from_value(json!({"name": "s1", "state": "working"})).unwrap();
        let produced = |unknown| Produced { rows: Arc::new(vec![row.clone()]),
            facts: Arc::new(crate::list::facts::ListFacts { unknown, ..Default::default() }) };
        let mut last = Last::default();
        publish(&hub.tx, &mut last, Ok(produced(true)), &DiagClient::new(), None);
        observer.changed().await.unwrap();
        assert!(hub.tx.borrow().sessions.is_some(), "a tela recebe a lista mesmo incompleta");
        assert!(observer.rows().is_none(), "quem decide pela ausência não");
        publish(&hub.tx, &mut last, Ok(produced(false)), &DiagClient::new(), None);
        observer.changed().await.unwrap();
        let rows = observer.rows_and_update().expect("linhas publicadas chegam ao observador passivo");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "s1");
        assert_eq!(rows[0].state, "working");
    }

    fn assistant_feed(dir: &Path) -> AssistantFeed {
        let assistant = Arc::new(crate::assistant::Assistant::default());
        let look = watch::channel(None).1;
        AssistantFeed { changed: assistant.changed(), pendings: assistant.pendings_changed(), reading: assistant.reading_changed(), look, assistant, dir: dir.into() }
    }

    /// A falha do banco não segura a aparência, que sai com as contagens de antes; antes da primeira leitura boa nada sai.
    #[tokio::test(start_paused = true)]
    async fn a_look_change_goes_out_with_the_last_counts_and_never_before_them() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hangar");
        // Uma pasta no lugar do arquivo do banco: ele existe e não abre.
        std::fs::create_dir_all(hangar_assistant::store_path(&dir)).unwrap();
        let (looks, look) = watch::channel(Some("r1".to_owned()));
        let feed = AssistantFeed { look, ..assistant_feed(&dir) };
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let (diag, now) = (DiagClient::new(), tokio::time::Instant::now());
        let mut last = Last::default();
        publish_assistant(&tx, &mut last, Some(&feed), false, now, &diag).await;
        publish_look(&tx, &mut last, Some(&feed));
        assert!(tx.borrow().assistant.is_none(), "o banco nunca se leu");

        let counts = hangar_api::assistant::ListEvent { open_cards: 2, ..Default::default() };
        let mut last = Last { assistant_published: true, assistant_event: counts, ..Last::default() };
        publish_assistant(&tx, &mut last, Some(&feed), false, now, &diag).await;
        publish_look(&tx, &mut last, Some(&feed));
        let sent = |rev: &str| {
            let frame = tx.borrow().assistant.as_ref().map(|f| String::from_utf8_lossy(f).into_owned()).unwrap_or_default();
            frame.contains("\"open_cards\":2") && frame.contains(&format!("\"look_rev\":\"{rev}\""))
        };
        assert!(sent("r1"));
        let seq = tx.borrow().assistant_seq;
        publish_look(&tx, &mut last, Some(&feed));
        assert_eq!(tx.borrow().assistant_seq, seq, "igual não republica");
        looks.send_replace(Some("r2".to_owned()));
        let mut feed = Some(feed);
        assert_eq!(assistant_changed(&mut feed).await, AssistantChange::Look);
        publish_look(&tx, &mut last, feed.as_ref());
        assert!(sent("r2"));
    }

    #[tokio::test(start_paused = true)]
    async fn the_assistant_event_reaches_the_owner_list_and_never_a_guest() {
        let tmp = tempfile::tempdir().unwrap();
        let hub = Arc::new(ListHub::default());
        let feed = assistant_feed(&tmp.path().join("hangar"));
        let paused = tokio::time::Instant::now();
        publish_assistant(&hub.tx, &mut Last::default(), Some(&feed), false, paused, &DiagClient::new()).await;
        let (owner, guest) = owner_and_guest_frames(hub).await;
        let is_assistant = |f: &Bytes| f.starts_with(b"event: assistant\r\n");
        assert!(owner.iter().any(is_assistant));
        assert!(!guest.iter().any(is_assistant));
    }

    /// Sem banco a lista publica zero e não o cria. Banco que existe e não abre: a lista só tenta de novo passado o
    /// prazo, e então publica. O relógio parado só dá a base; cada volta recebe o instante dela.
    #[tokio::test(start_paused = true)]
    async fn a_failed_assistant_read_waits_before_opening_the_store_again() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hangar");
        let store = hangar_assistant::store_path(&dir);
        let feed = assistant_feed(&dir);
        let (tx, _rx) = watch::channel(Arc::new(Published::default()));
        let (mut last, diag, t0) = (Last::default(), DiagClient::new(), tokio::time::Instant::now());
        let published = |changed: bool| {
            let frame = format!(
                "event: assistant\r\ndata: {{\"messages_changed\":{changed},\"open_cards\":0,\"unseen_cards\":0,\"running\":false"
            );
            tx.borrow().assistant.as_ref().is_some_and(|f| f.starts_with(frame.as_bytes()))
        };
        publish_assistant(&tx, &mut last, Some(&feed), false, t0, &diag).await;
        assert!(published(false), "sem banco publica zero");
        assert!(!store.exists(), "e não cria o banco só para contar");
        // Uma pasta no lugar do arquivo do banco: ele existe e não abre.
        std::fs::create_dir_all(&store).unwrap();
        publish_assistant(&tx, &mut last, Some(&feed), true, t0, &diag).await;
        assert!(published(false), "leitura com falha mantém o último publicado");
        std::fs::remove_dir(&store).unwrap();
        publish_assistant(&tx, &mut last, Some(&feed), true, t0 + Duration::from_secs(59), &diag).await;
        assert!(published(false), "antes do prazo nem tenta abrir");
        // Com o banco criado de verdade, a próxima leitura não cai no atalho de banco ausente.
        hangar_assistant::Store::open(&store).unwrap();
        publish_assistant(&tx, &mut last, Some(&feed), true, t0 + Duration::from_secs(60), &diag).await;
        assert!(published(true), "passado o prazo, abre e publica");
    }
}
