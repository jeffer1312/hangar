//! O número de agente do WhatsApp ligado ao despachante: o ouvinte do zap entrega cada pedido como uma mensagem
//! na fila da próxima rodada, e cada pedido termina no zap com um desfecho, nunca em silêncio: a rodada que
//! falhou tenta de novo e, na terceira, conclui com falha e avisa o dono; o Assistente desligado responde que
//! está desligado; a rodada que terminou sem responder conclui o pedido; a rodada interrompida entrega de novo sem
//! contar como falha. O pedido que o `/agente/iniciar` marcou como incerto (a vida anterior do servidor parou no meio
//! dele) vira aviso ao dono; o que o próprio Hangar concluiu como incerto não, porque o aviso dele já saiu com a causa certa.
//!
//! A rodada responde pelo número de agente (`reply`), e o cartão aberto que veio de um pedido daqui pede a decisão ao
//! dono pela mesma conversa, com um código curto: a resposta "1 <código>" ou "2 <código>" dele, na conversa direta,
//! decide o cartão antes de virar rodada (`ApprovalDesk`).
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use hangar_api::assistant::{
    AgentMessage, Card, CardBody, CardState, MessageKind, Round, RoundOrigin, RoundStatus, RoundTrigger, WatchMode, WhatsappNumber,
};
use hangar_assistant::zap::{self as rules, Decision};
use hangar_assistant::{DispatchHandle, Error, Host, HostFuture, Refused};
use hangar_zap::{
    AgentAccount, AgentOccurrence, AgentRequest, CallBridgeOptions, ChatMessage, ListenerOptions, Outcome, Pause, SentMessage, ZapCallBridge, ZapClient,
    ZapError, ZapEvent, ZapListener, new_gateway,
};
use serde_json::Value;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

use super::{lock, with_store};
use crate::routes::AppState;

/// Teto do texto de uma mensagem no pedido da rodada: 50 mensagens cheias ainda cabem nele.
pub const TEXT_MAX: usize = 4000;
const CUT_MARK: &str = "[\u{2026}]";
/// Rodadas `failed` ou `limited` seguidas que um pedido aguenta antes de concluir com falha.
pub const ROUND_FAILURES_MAX: u32 = 3;
/// Espera antes de devolver ao despachante o pedido da rodada que falhou: a cota cheia não volta na hora.
pub const FAILED_ROUND_RETRY: Duration = Duration::from_secs(5 * 60);
/// Espera antes de entregar de novo o pedido que achou a fila do despachante cheia.
pub const INBOX_RETRY: Duration = Duration::from_secs(30);
/// Espera entre as tentativas de falar com o zap que não respondeu.
pub const ZAP_RETRY: Duration = Duration::from_secs(5);
/// Teto da espera entre as leituras do estado da fila antes de subir o ouvinte.
const STATE_RETRY_MAX: Duration = Duration::from_secs(60);
const ZAP_TRIES: u32 = 3;
/// A cada quanto a tarefa reconfere a conta de agente e se esta máquina atende.
const ACCOUNT_RECHECK: Duration = Duration::from_secs(60);
/// A resposta a quem manda mensagem com o Assistente desligado.
pub const OFF_TEXT: &str = "O Assistente do Hangar está desligado agora e não vai responder por aqui. Quando ele for religado, mande de novo.";
/// O motivo de nada sair com o zap fora.
pub const ZAP_OFF: &str = "o WhatsApp do agente está desligado";
/// O motivo de a resposta de grupo aprovada não sair: o pedido dela não é mais deste servidor.
pub const HOLD_LOST: &str = "a resposta não saiu: o Hangar reiniciou depois do cartão e o pedido do grupo deixou de ser dele (o zap o \
marcou como incerto e o aviso já chegou); se ainda quiser, responda no grupo pelo celular";
/// A sessão do push do Assistente (`push::send`): o horário de silêncio dela vale para o aviso pelo WhatsApp.
const PUSH_SESSION: &str = "assistant";
/// O "digitando…" antes da resposta: uma base, mais um tanto por caractere, entre o piso e o teto.
const TYPING_BASE: Duration = Duration::from_millis(1200);
const TYPING_PER_CHAR: Duration = Duration::from_millis(45);
const TYPING_MIN: Duration = Duration::from_secs(2);
const TYPING_MAX: Duration = Duration::from_secs(8);
/// Prazo de cada ação ao redor da resposta (lida, digitando): fora dele a resposta segue sem ela, em vez de esperar o prazo
/// do envio.
pub const AROUND_REPLY_TIMEOUT: Duration = Duration::from_secs(3);

/// Quanto o "digitando…" fica ligado antes de a resposta `text` sair: a resposta na hora entrega que é robô.
pub fn typing_delay(text: &str) -> Duration {
    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    TYPING_BASE.saturating_add(TYPING_PER_CHAR.saturating_mul(chars)).clamp(TYPING_MIN, TYPING_MAX)
}

/// `action` com o `AROUND_REPLY_TIMEOUT`; o estouro volta como falha, para o mesmo aviso no log.
async fn around_reply(action: impl Future<Output = Result<(), ZapError>>) -> Result<(), String> {
    match tokio::time::timeout(AROUND_REPLY_TIMEOUT, action).await {
        Ok(done) => done.map_err(|error| error.to_string()),
        Err(_) => Err(format!("o zap não respondeu em {} s", AROUND_REPLY_TIMEOUT.as_secs())),
    }
}

/// Quem recebe o aviso ao dono (a conversa do Assistente e o push, no servidor).
pub trait OwnerNotice: Send + Sync {
    fn notify(&self, text: String);
}

/// Quem decide o cartão pela resposta do dono com o código (no servidor, o mesmo caminho das rotas dos cartões).
pub trait ApprovalDesk: Send + Sync {
    /// O id do cartão de ação aberto com `code`; `None` quando nenhum aberto o tem, e a mensagem segue para a rodada.
    fn open_card<'a>(&'a self, code: &'a str) -> HostFuture<'a, Option<String>>;
    /// Aprova ou recusa o cartão e devolve a frase que volta ao dono.
    fn decide<'a>(&'a self, card: &'a str, decision: Decision) -> HostFuture<'a, String>;
}

/// Um cartão aberto cujo pedido de decisão ainda não chegou ao dono pelo WhatsApp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAsk {
    pub card: String,
    pub code: String,
    pub preview: String,
}

/// Onde ficam os pedidos de decisão ao dono até saírem (no servidor, o banco do Assistente) e o horário de silêncio dele.
pub trait OwnerAsks: Send + Sync {
    /// O dono está no horário de silêncio: os pedidos esperam.
    fn quiet(&self) -> HostFuture<'_, bool>;
    fn unasked(&self) -> HostFuture<'_, Vec<PendingAsk>>;
    fn mark_asked<'a>(&'a self, card: &'a str) -> HostFuture<'a, ()>;
}

/// O que a ponte grava e lê no banco do Assistente (no servidor, o `Store`): os pedidos da semana, o modo dos contatos
/// vigiados e a pergunta ao dono sobre quem escreve sem estar na lista.
pub trait AgentLedger: Send + Sync {
    /// Conta o pedido entregue; o mesmo `(seq, id)` conta uma vez.
    fn count_request(&self, seq: i64, id: &str);
    /// O modo da conversa `chat` entre os vigiados do número de agente.
    fn watch_mode<'a>(&'a self, chat: &'a str) -> HostFuture<'a, Option<WatchMode>>;
    /// Pergunta ao dono sobre o texto novo de quem não está na lista, se a pergunta dele não está aberta nem foi recusada.
    fn ask_newcomer<'a>(&'a self, message: &'a ChatMessage) -> HostFuture<'a, ()>;
}

/// A cada quanto o pedido de decisão segurado pelo silêncio reconfere se pode sair.
pub const QUIET_RECHECK: Duration = Duration::from_secs(5 * 60);

/// A resposta pelo número de agente que não saiu certa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplyFailure {
    /// Nada saiu e a chave não chegou a ser tentada: o zap fora, ou o pedido não está mais com o Hangar.
    NotSent(String),
    /// Nada saiu: o WhatsApp ou o zap recusou (400 e os outros 4xx). A mesma chave não sai de novo: o zap já a gravou como
    /// falha, e repetir só devolveria a chave já tentada.
    Refused(String),
    /// Pode ter saído: quem lê confere antes de repetir.
    Uncertain(String),
}

impl ReplyFailure {
    pub fn uncertain(&self) -> bool {
        matches!(self, Self::Uncertain(_))
    }

    pub fn reason(&self) -> &str {
        match self {
            Self::NotSent(reason) | Self::Refused(reason) | Self::Uncertain(reason) => reason,
        }
    }

    fn outcome(&self) -> Outcome {
        if self.uncertain() { Outcome::Uncertain } else { Outcome::Failed }
    }
}

impl std::fmt::Display for ReplyFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotSent(reason) | Self::Refused(reason) => write!(f, "zap_reply_failed: nada saiu ({reason})"),
            Self::Uncertain(reason) => write!(f, "zap_reply_uncertain: a resposta pode ter saído ({reason}); confira no WhatsApp antes de repetir"),
        }
    }
}

/// O envio que falhou pelo que o zap diz. O 400 é a recusa do WhatsApp (ou do zap) antes de qualquer coisa sair. O 502
/// é a falha que pode ter deixado a mensagem sair (o motor depois do pedido, o prazo), e o 409 é a chave já tentada sem
/// confirmação: os dois, como o 5xx e o prazo, podem ter saído.
fn send_failure(error: &ZapError) -> ReplyFailure {
    let reason = error.to_string();
    match error {
        ZapError::Unavailable { .. } => ReplyFailure::NotSent(reason),
        ZapError::Status { status, .. } if *status == 409 || *status >= 500 => ReplyFailure::Uncertain(reason),
        ZapError::Status { .. } => ReplyFailure::Refused(reason),
        ZapError::Timeout(_) | ZapError::Protocol(_) => ReplyFailure::Uncertain(reason),
    }
}

/// O que se tenta de novo: o zap fora do ar, o prazo e o 5xx. A recusa (4xx) não, que se repetiria; nem o 502, que o zap
/// já gravou com a chave (a mesma não sai de novo, e outra chave mandaria duas vezes o que pode ter saído).
fn retryable(error: &ZapError) -> bool {
    error.status().is_none_or(|status| status >= 500 && status != 502)
}

/// A pasta de dados do zap no Hangar.
pub fn data_dir(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("zap")
}

/// Quem pediu: no grupo, o autor da menção; na conversa direta, ela mesma.
fn requester(request: &AgentRequest) -> &str {
    if request.requester.is_empty() { &request.sender } else { &request.requester }
}

/// Quem pediu é o dono do número (`account`, o `/conta`).
pub fn is_owner(request: &AgentRequest, account: &AgentAccount) -> bool {
    account.is_owner(requester(request))
}

/// O texto com no máximo `TEXT_MAX` caracteres, cortado em limite de caractere e marcado.
fn capped(text: &str) -> String {
    if text.chars().count() <= TEXT_MAX {
        return text.to_owned();
    }
    let keep = TEXT_MAX - CUT_MARK.chars().count();
    let end = text.char_indices().nth(keep).map_or(text.len(), |(at, _)| at);
    format!("{}{CUT_MARK}", &text[..end])
}

/// A mensagem que o despachante põe na rodada.
pub fn message_for(request: &AgentRequest, owner: bool) -> AgentMessage {
    let kind = (!request.kind.is_empty() && request.kind != "texto").then(|| request.kind.clone());
    AgentMessage {
        seq: request.seq,
        id: request.id.clone(),
        contact: requester(request).to_owned(),
        text: capped(&request.text),
        owner,
        group: request.is_group(),
        kind,
        watch: None,
    }
}

/// O zap de uma conta, enquanto ligado.
struct Live {
    client: ZapClient,
    gateway: String,
    listener: ZapListener,
    /// Os pedidos entregues ao despachante que ainda esperam desfecho.
    requests: Mutex<HashMap<i64, AgentRequest>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

/// O que a ponte guarda de um pedido entregue. O `id` separa o pedido novo que reaproveitou o `seq` (o zap dá o
/// `seq` de mensagem apagada à seguinte), que começa do zero.
#[derive(Default)]
struct Tracked {
    id: String,
    /// Rodadas `failed`/`limited` seguidas.
    failures: u32,
    /// A rodada em curso já concluiu o pedido no zap (a resposta dela): o fim da rodada não o conclui de novo.
    concluded: bool,
}

/// O desfecho que ainda não chegou ao zap.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Unfinished {
    outcome: Outcome,
    error: String,
}

/// A ocorrência de pedido incerto: o `seq` em texto e a hora da mensagem, que separa o `seq` reaproveitado.
type OccurrenceKey = (String, i64);

/// A ponte entre o zap e o despachante, uma por vida do servidor.
pub struct ZapBridge {
    /// A leitura do estado da fila que vem antes do ouvinte, enquanto o zap não responde.
    starting: Mutex<Option<JoinHandle<()>>>,
    live: Mutex<Option<Arc<Live>>>,
    tracked: Mutex<HashMap<i64, Tracked>>,
    /// Os pedidos incertos já avisados ao dono, os que já estavam incertos antes do primeiro iniciar desta ligação e os que
    /// o próprio Hangar concluiu como incertos.
    uncertain: Mutex<HashSet<OccurrenceKey>>,
    /// Os pedidos de grupo seguros por `hold` até o cartão da resposta fechar, como o zap os entregou.
    held: Mutex<HashMap<i64, AgentRequest>>,
    /// Os concluir que o zap não atendeu (fora do ar, prazo, 5xx): o pedido segue assumido por este gateway, e o próximo
    /// iniciar os repete.
    unfinished: Mutex<HashMap<i64, Unfinished>>,
    notice: Arc<dyn OwnerNotice>,
    /// Sem ela, nenhuma resposta do dono decide cartão: tudo vira rodada.
    desk: OnceLock<Arc<dyn ApprovalDesk>>,
    /// Os pedidos de decisão que esperam: cada ligação ao zap manda os que ficaram.
    asks: OnceLock<Arc<dyn OwnerAsks>>,
    /// Um envio dos pedidos de decisão por vez: os outros esperam e releem o que ainda falta.
    asking: tokio::sync::Mutex<()>,
    /// Sem ele, pedido não conta, vigiado não tem modo e pessoa nova não vira pergunta.
    ledger: OnceLock<Arc<dyn AgentLedger>>,
    /// Uma gravação da lista de quem pode falar por vez: ela é lida e gravada inteira.
    allowing: tokio::sync::Mutex<()>,
    pause: Pause,
}

impl ZapBridge {
    pub fn new(notice: Arc<dyn OwnerNotice>, pause: Pause) -> Arc<Self> {
        Arc::new(Self {
            starting: Mutex::default(),
            live: Mutex::default(),
            tracked: Mutex::default(),
            uncertain: Mutex::default(),
            held: Mutex::default(),
            unfinished: Mutex::default(),
            notice,
            desk: OnceLock::new(),
            asks: OnceLock::new(),
            asking: tokio::sync::Mutex::new(()),
            ledger: OnceLock::new(),
            allowing: tokio::sync::Mutex::new(()),
            pause,
        })
    }

    /// O banco dos pedidos, dos vigiados e das pessoas novas; o primeiro vale.
    pub fn set_ledger(&self, ledger: Arc<dyn AgentLedger>) {
        let _ = self.ledger.set(ledger);
    }

    /// Quem decide o cartão pela resposta do dono com o código; a primeira vale.
    pub fn set_desk(&self, desk: Arc<dyn ApprovalDesk>) {
        let _ = self.desk.set(desk);
    }

    /// Onde ficam os pedidos de decisão ao dono; o primeiro vale.
    pub fn set_asks(&self, asks: Arc<dyn OwnerAsks>) {
        let _ = self.asks.set(asks);
    }

    /// Manda ao dono os pedidos de decisão que ainda não chegaram. No horário de silêncio espera ele acabar e manda só os
    /// cartões ainda abertos; o que não saiu (zap fora) fica para a próxima ligação ou o próximo cartão.
    pub async fn deliver_asks(&self, asks: &dyn OwnerAsks) {
        let _turn = self.asking.lock().await;
        loop {
            let pending = asks.unasked().await;
            if pending.is_empty() {
                return;
            }
            if asks.quiet().await {
                (self.pause)(QUIET_RECHECK).await;
                continue;
            }
            for ask in pending {
                match self.ask_owner(&ask.card, &ask.code, &ask.preview).await {
                    Ok(_) => asks.mark_asked(&ask.card).await,
                    // Pode ter saído: a mesma chave não sai de novo, então não há o que repetir.
                    Err(failure) if failure.uncertain() => {
                        tracing::warn!(code = "assistant_zap_ask_uncertain", %failure, card = %ask.card, "pedido de decisão sem confirmação de envio");
                        asks.mark_asked(&ask.card).await;
                    }
                    Err(failure) => {
                        // A recusa não sai de novo com a mesma chave; o zap fora fica para a próxima ligação.
                        let refused = matches!(failure, ReplyFailure::Refused(_));
                        tracing::warn!(code = "assistant_zap_ask_failed", %failure, refused, card = %ask.card, "pedido de decisão pelo WhatsApp do agente não saiu; o dono decide pelo app");
                        if refused {
                            asks.mark_asked(&ask.card).await;
                        }
                    }
                }
            }
            return;
        }
    }

    /// O zap da conta de agente está ligado a esta ponte: as ferramentas `zap_*` aparecem na rodada.
    pub fn is_live(&self) -> bool {
        self.current().is_some()
    }

    /// O cliente do zap ligado, para o que não passa pela fila (a ligação ao dono).
    pub(crate) fn client(&self) -> Option<ZapClient> {
        self.current().map(|live| live.client.clone())
    }

    /// O pedido `seq` (mensagem `id`) entregue ao despachante e ainda sem desfecho.
    pub fn request(&self, seq: i64, id: &str) -> Option<AgentRequest> {
        let live = self.current()?;
        lock(&live.requests).get(&seq).filter(|request| request.id == id).cloned()
    }

    /// Sobe o ouvinte do zap de `client` com o `gateway` desta vida do servidor e entrega cada pedido em `inbox`.
    /// Troca o zap ligado antes, se havia. O ouvinte sobe depois de o estado da fila ser lido, em segundo plano.
    pub async fn connect(self: &Arc<Self>, client: ZapClient, gateway: String, inbox: DispatchHandle, options: ListenerOptions) {
        self.disconnect().await;
        let bridge = self.clone();
        let starter = tokio::spawn(async move {
            bridge.mark_known_uncertain(&client).await;
            bridge.listen(client, gateway, inbox, options);
        });
        *lock(&self.starting) = Some(starter);
    }

    /// Antes do primeiro iniciar: o incerto que já estava lá foi avisado na vida que o viu nascer. A leitura se repete
    /// até dar certo; sem o zap, o ouvinte também não teria o que fazer.
    async fn mark_known_uncertain(&self, client: &ZapClient) {
        let mut wait = ZAP_RETRY;
        let mut failing = false;
        loop {
            match client.agent_state().await {
                Ok(state) => {
                    lock(&self.uncertain).extend(state.occurrences.iter().filter(|o| o.left_by_restart()).map(occurrence_key));
                    return;
                }
                Err(error) if failing => tracing::debug!(%error, "estado da fila do agente ainda ilegível"),
                Err(error) => {
                    tracing::warn!(code = "assistant_zap_state_unread", %error, "estado da fila do agente ilegível; o ouvinte espera o zap responder");
                    failing = true;
                }
            }
            (self.pause)(wait).await;
            wait = (wait * 2).min(STATE_RETRY_MAX);
        }
    }

    fn listen(self: &Arc<Self>, client: ZapClient, gateway: String, inbox: DispatchHandle, options: ListenerOptions) {
        let (listener, mut requests) = ZapListener::spawn(client.clone(), gateway.clone(), options);
        let live = Arc::new(Live { client, gateway, listener, requests: Mutex::default(), tasks: Mutex::default() });
        let consumer = tokio::spawn({
            let (bridge, live) = (self.clone(), live.clone());
            async move {
                while let Some(request) = requests.recv().await {
                    bridge.receive(&live, &inbox, request).await;
                }
            }
        });
        let uncertain = tokio::spawn({
            let (bridge, live) = (self.clone(), live.clone());
            async move {
                let mut starts = live.listener.starts();
                while starts.changed().await.is_ok() {
                    bridge.finish_unfinished(&live).await;
                    bridge.tell_uncertain(&live).await;
                }
            }
        });
        let newcomers = tokio::spawn({
            let (bridge, live) = (self.clone(), live.clone());
            let mut events = live.listener.subscribe();
            async move {
                loop {
                    match events.recv().await {
                        Ok(ZapEvent::Message(message)) => bridge.newcomer(&live, &message).await,
                        Ok(_) => {}
                        Err(broadcast::error::RecvError::Lagged(lost)) => {
                            tracing::warn!(code = "assistant_zap_events_lagged", lost, "eventos do zap perdidos; pessoa nova desses fica sem pergunta");
                        }
                        Err(broadcast::error::RecvError::Closed) => return,
                    }
                }
            }
        });
        lock(&live.tasks).extend([consumer, uncertain, newcomers]);
        *lock(&self.live) = Some(live.clone());
        // Na subida e a cada religação: o pedido de decisão que o silêncio, o zap fora ou o reinício seguraram.
        if let Some(asks) = self.asks.get().cloned() {
            let bridge = self.clone();
            lock(&live.tasks).push(tokio::spawn(async move { bridge.deliver_asks(&*asks).await }));
        }
    }

    /// Para o ouvinte e espera as tarefas dele.
    pub async fn disconnect(&self) {
        let starter = lock(&self.starting).take();
        if let Some(starter) = starter {
            starter.abort();
            // O fim por `abort` é o pedido; terminado, ele já pôs o ouvinte em `live`.
            let _ = starter.await;
        }
        let Some(live) = lock(&self.live).take() else { return };
        live.listener.stop().await;
        let tasks = std::mem::take(&mut *lock(&live.tasks));
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            // O fim por `abort` é o pedido.
            let _ = task.await;
        }
    }

    /// A rodada já concluiu o pedido `seq` (mensagem `id`) no zap (respondeu): o fim dela não o conclui de novo.
    pub fn concluded(&self, seq: i64, id: &str) {
        if let Some(tracked) = lock(&self.tracked).get_mut(&seq).filter(|tracked| tracked.id == id) {
            tracked.concluded = true;
        }
    }

    /// Há pedido entregue esperando desfecho, ou desfecho esperando o zap: religar o zap agora o derrubaria.
    pub fn in_use(&self) -> bool {
        !lock(&self.unfinished).is_empty() || self.current().is_some_and(|live| !lock(&live.requests).is_empty())
    }

    /// Avisa o dono, uma vez cada, dos pedidos que o último iniciar marcou como incertos.
    async fn tell_uncertain(&self, live: &Live) {
        let state = match self.with_retries(|| live.client.agent_state()).await {
            Ok(state) => state,
            Err(error) => {
                tracing::warn!(code = "assistant_zap_state_unread", %error, "estado da fila do agente ilegível; pedido incerto sem aviso até o próximo iniciar");
                return;
            }
        };
        for occurrence in state.occurrences.iter().filter(|o| o.left_by_restart()) {
            if lock(&self.uncertain).insert(occurrence_key(occurrence)) {
                self.notice.notify(format!(
                    "A mensagem de {} no WhatsApp do agente ficou sem desfecho certo: o Hangar parou enquanto a atendia. Confira se ela foi atendida antes de pedir de novo. A mensagem: \u{201c}{}\u{201d}",
                    occurrence.chat,
                    excerpt(&occurrence.text)
                ));
            }
        }
    }

    fn current(&self) -> Option<Arc<Live>> {
        lock(&self.live).clone()
    }

    fn live_or_off(&self) -> Result<Arc<Live>, ReplyFailure> {
        self.current().ok_or_else(|| ReplyFailure::NotSent(ZAP_OFF.to_owned()))
    }

    /// O texto novo de quem não está na lista do número de agente vira pergunta ao dono. O grupo não pergunta: entra só pela
    /// lista de grupos da tela.
    async fn newcomer(&self, live: &Live, message: &ChatMessage) {
        if !message.is_new_direct_text() {
            return;
        }
        let Some(ledger) = self.ledger.get() else { return };
        let account = match live.client.account().await {
            Ok(account) => account,
            Err(error) => {
                tracing::warn!(code = "assistant_zap_owner_unread", %error, "lista do número de agente ilegível; a pessoa nova fica sem pergunta");
                return;
            }
        };
        // Sem dono, ninguém decide a pergunta.
        if account.owner.trim().is_empty() || account.allows(&message.chat) {
            return;
        }
        ledger.ask_newcomer(message).await;
    }

    /// Põe `jid` na lista de quem pode falar com o número de agente: a pergunta da pessoa nova aprovada pelo dono.
    ///
    /// # Errors
    ///
    /// `ReplyFailure` com o motivo de a lista não ter sido gravada, ou de não se saber.
    pub async fn allow_contact(&self, jid: &str) -> Result<(), ReplyFailure> {
        let live = self.live_or_off()?;
        let _turn = self.allowing.lock().await;
        let account = self.with_retries(|| live.client.account()).await
            .map_err(|error| ReplyFailure::NotSent(format!("a lista do número não se leu ({error})")))?;
        let Some(next) = account.with_allowed(jid) else {
            return if account.allows(jid) {
                Ok(())
            } else {
                Err(ReplyFailure::NotSent("só conversa direta de telefone entra na lista".to_owned()))
            };
        };
        self.with_retries(|| live.client.save_account(&next)).await.map(drop).map_err(|error| send_failure(&error))
    }

    async fn receive(self: &Arc<Self>, live: &Arc<Live>, inbox: &DispatchHandle, request: AgentRequest) {
        let ledger = self.ledger.get().cloned();
        if let Some(ledger) = &ledger {
            ledger.count_request(request.seq, &request.id);
        }
        let owner = match live.client.account().await {
            Ok(account) => is_owner(&request, &account),
            Err(error) => {
                // Sem o dono lido, ninguém passa por ele.
                tracing::warn!(code = "assistant_zap_owner_unread", seq = request.seq, %error, "dono do número de agente ilegível");
                false
            }
        };
        // Só o dono, na conversa direta dele, decide pelo código; o código que nenhum cartão aberto tem segue para a rodada.
        if owner
            && !request.is_group()
            && let Some((decision, code)) = rules::approval_reply(&request.text)
            && let Some(desk) = self.desk.get().cloned()
            && let Some(card) = desk.open_card(&code).await
        {
            let (bridge, live) = (self.clone(), live.clone());
            // Tarefa própria: o Aprovar pode demorar (o envio da integração) e não segura os pedidos seguintes.
            tokio::spawn(async move { bridge.decide_by_text(&live, &*desk, request, &card, decision).await });
            return;
        }
        let seq = request.seq;
        let mut message = message_for(&request, owner);
        if let Some(ledger) = &ledger {
            message.watch = ledger.watch_mode(&request.chat).await;
        }
        {
            let mut tracked = lock(&self.tracked);
            if tracked.get(&seq).is_none_or(|t| t.id != request.id) {
                tracked.insert(seq, Tracked { id: request.id.clone(), ..Tracked::default() });
            }
        }
        // O zap só entrega pendente: o pedido antigo deste `seq`, cujo concluir esperava, não existe mais lá.
        lock(&self.unfinished).remove(&seq);
        lock(&live.requests).insert(seq, request);
        match inbox.enqueue_message(message) {
            Ok(()) => {}
            Err(Refused::Full) => {
                tracing::warn!(code = "assistant_zap_inbox_full", seq, "fila do Assistente cheia; o pedido volta depois");
                self.redeliver_later(live, seq, INBOX_RETRY);
            }
            Err(Refused::InRound) => {
                tracing::debug!(seq, "a rodada em curso atende outro pedido com este seq; o novo volta depois");
                self.redeliver_later(live, seq, INBOX_RETRY);
            }
        }
    }

    /// Assume o pedido do dono, decide o cartão, responde a ele com o desfecho e conclui o pedido sem rodada.
    async fn decide_by_text(&self, live: &Arc<Live>, desk: &dyn ApprovalDesk, request: AgentRequest, card: &str, decision: Decision) {
        let seq = request.seq;
        match self.claim(live, seq).await {
            Ok(()) => {}
            Err(error) if error.status() == Some(409) => {
                tracing::debug!(seq, %error, "resposta do dono já atendida; o cartão não é decidido de novo");
                return;
            }
            Err(error) => {
                tracing::warn!(code = "assistant_zap_claim_failed", seq, %error, "resposta do dono com código não assumida; volta depois");
                self.redeliver_later(live, seq, INBOX_RETRY);
                return;
            }
        }
        let answer = desk.decide(card, decision).await;
        let key = rules::reply_key("decide", seq, &request.id);
        let (outcome, error) = match self.with_retries(|| live.client.reply(&live.gateway, &request, &key, &answer)).await {
            Ok(_) => (Outcome::Done, String::new()),
            Err(error) => {
                tracing::warn!(code = "assistant_zap_decision_reply_failed", seq, %error, "o desfecho do cartão não chegou ao dono pelo WhatsApp");
                (send_failure(&error).outcome(), error.to_string())
            }
        };
        self.finish_request(live, &request, outcome, &error).await;
    }

    /// Responde, na rodada `round`, a mensagem do lote dela: assume o pedido, envia com a chave da rodada e conclui. A
    /// falha conclui o pedido com ela e avisa o dono; o fim da rodada não o conclui de novo. A espera do "digitando…" vem
    /// antes de assumir: a resposta solta no meio dela deixa o pedido com o fim da rodada, não preso no zap.
    ///
    /// # Errors
    ///
    /// `ReplyFailure` com o que aconteceu.
    pub async fn reply(&self, round: &str, message: &AgentMessage, text: &str) -> Result<SentMessage, ReplyFailure> {
        let (live, request) = self.held_request(message)?;
        if lock(&self.tracked).get(&message.seq).is_some_and(|tracked| tracked.id == message.id && tracked.concluded) {
            return Err(ReplyFailure::NotSent("esta mensagem já teve resposta".to_owned()));
        }
        self.before_reply(&live, &request.chat, text).await;
        if let Err(failure) = self.claim_for_reply(&live, message).await {
            self.stop_typing(&live, &request.chat).await;
            return Err(failure);
        }
        let key = rules::reply_key(round, message.seq, &message.id);
        match self.with_retries(|| live.client.reply(&live.gateway, &request, &key, text)).await {
            Ok(sent) => {
                self.finish(&live, message.seq, Outcome::Done, "").await;
                Ok(sent)
            }
            Err(error) => {
                self.stop_typing(&live, &request.chat).await;
                let failure = send_failure(&error);
                self.finish_request(&live, &request, failure.outcome(), &error.to_string()).await;
                let how = if failure.uncertain() { "pode ter saído; confira na conversa antes de repetir" } else { "não saiu" };
                self.notice.notify(format!(
                    "A resposta a {} no WhatsApp do agente {how} ({error}). A mensagem: \u{201c}{}\u{201d}",
                    message.contact,
                    excerpt(&message.text)
                ));
                Err(failure)
            }
        }
    }

    /// Segura o pedido do grupo para a resposta que virou cartão: a resposta num grupo só sai com o pedido assumido por
    /// este gateway. O fim da rodada não o conclui; quem conclui é a decisão do cartão.
    ///
    /// # Errors
    ///
    /// `ReplyFailure::NotSent` quando o pedido não está mais com o Hangar ou o zap não deixa assumir.
    pub async fn hold(&self, message: &AgentMessage) -> Result<AgentRequest, ReplyFailure> {
        let (live, request) = self.held_request(message)?;
        self.claim_for_reply(&live, message).await?;
        lock(&self.held).insert(message.seq, request.clone());
        Ok(request)
    }

    /// Conclui o pedido de grupo seguro por `hold` cujo cartão o dono recusou ou que não chegou a virar cartão.
    pub async fn release(&self, seq: i64, reason: &str) {
        lock(&self.held).remove(&seq);
        self.settle(seq, Outcome::Done, reason).await;
    }

    /// Manda a resposta do cartão `card` aprovado pelo dono: no grupo, dentro do pedido seguro por `hold`; na conversa
    /// direta, como mensagem nova (o pedido já teve desfecho no fim da rodada). A chave é a do cartão, que só se aprova uma vez.
    /// O pedido seguro que não sai (zap fora, cartão sem destino) conclui com falha, agora ou no próximo iniciar.
    ///
    /// # Errors
    ///
    /// `ReplyFailure` com o que aconteceu.
    pub async fn send_approved(&self, card: &str, arguments: &Value) -> Result<(), ReplyFailure> {
        let field = |key: &str| arguments.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        let (chat, text, id) = (field("chat"), field("text"), field("id"));
        let seq = arguments.get("seq").and_then(Value::as_i64);
        let group = arguments.get("group").and_then(Value::as_bool) == Some(true);
        let seq = seq.filter(|_| group);
        // Tirado já: todo caminho daqui dá o desfecho do pedido do grupo, que senão ficaria assumido no zap.
        let held = seq.and_then(|seq| {
            let mut held = lock(&self.held);
            if held.get(&seq).is_some_and(|request| request.id == id) { held.remove(&seq) } else { None }
        });
        let invalid = chat.is_empty() || text.trim().is_empty() || (group && seq.is_none());
        let live = match self.current() {
            Some(live) if !invalid => live,
            _ => {
                let reason = if invalid { "o cartão não diz para quem nem o quê" } else { ZAP_OFF };
                if let Some(request) = &held {
                    self.settle(request.seq, Outcome::Failed, reason).await;
                }
                return Err(ReplyFailure::NotSent(reason.to_owned()));
            }
        };
        let key = format!("hangar-card-{card}");
        let Some(seq) = seq else {
            self.before_reply(&live, &chat, &text).await;
            let sent = self.with_retries(|| live.client.send(&key, &chat, &text)).await;
            if sent.is_err() {
                self.stop_typing(&live, &chat).await;
            }
            return sent.map(drop).map_err(|error| send_failure(&error));
        };
        // O pedido seguro vivia só na memória da vida que o assumiu: o iniciar desta já o deixou incerto no zap, e o dono
        // foi avisado. Mandar agora sairia sem posse do pedido.
        let Some(request) = held else {
            tracing::warn!(code = "assistant_zap_hold_lost", seq, %card, "resposta de grupo aprovada sem o pedido seguro; não sai");
            return Err(ReplyFailure::NotSent(HOLD_LOST.to_owned()));
        };
        self.before_reply(&live, &request.chat, &text).await;
        let sent = self.with_retries(|| live.client.reply(&live.gateway, &request, &key, &text)).await;
        match &sent {
            Ok(_) => self.finish(&live, seq, Outcome::Done, "").await,
            Err(error) => {
                self.stop_typing(&live, &request.chat).await;
                self.finish_request(&live, &request, send_failure(error).outcome(), &error.to_string()).await;
            }
        }
        sent.map(drop).map_err(|error| send_failure(&error))
    }

    /// Manda `text` ao dono, na conversa direta dele com o número de agente; a mesma `key` não sai duas vezes.
    ///
    /// # Errors
    ///
    /// `ReplyFailure` com o motivo de não ter saído, ou de não se saber.
    pub async fn notify_owner(&self, key: &str, text: &str) -> Result<SentMessage, ReplyFailure> {
        let live = self.live_or_off()?;
        let account = self.with_retries(|| live.client.account()).await
            .map_err(|error| ReplyFailure::NotSent(format!("o dono do número não se leu ({error})")))?;
        if account.owner.trim().is_empty() {
            return Err(ReplyFailure::NotSent("o número de agente ainda não tem dono".to_owned()));
        }
        self.with_retries(|| live.client.send(key, &account.owner, text)).await.map_err(|error| send_failure(&error))
    }

    /// Pede ao dono a decisão do cartão `card` que veio de um pedido do WhatsApp, com o código dele.
    ///
    /// # Errors
    ///
    /// Os de `notify_owner`.
    pub async fn ask_owner(&self, card: &str, code: &str, preview: &str) -> Result<SentMessage, ReplyFailure> {
        self.notify_owner(&format!("hangar-ask-{card}"), &rules::approval_prompt(preview, code)).await
    }

    /// Antes de responder em `chat`: marca a conversa como lida, liga o "digitando…" e espera o tempo de escrever `text`.
    /// Roda uma vez, fora das novas tentativas do envio. A falha da lida ou do digitando não segura a resposta.
    async fn before_reply(&self, live: &Live, chat: &str, text: &str) {
        if let Err(error) = around_reply(live.client.mark_read(chat)).await {
            tracing::warn!(code = "assistant_zap_mark_read_failed", %error, "conversa não marcada como lida antes da resposta");
        }
        if let Err(error) = around_reply(live.client.set_typing(chat, true)).await {
            tracing::warn!(code = "assistant_zap_typing_failed", %error, "digitando não ligou antes da resposta");
        }
        (self.pause)(typing_delay(text)).await;
    }

    /// O assumir ou o envio depois do `before_reply` falhou: o "digitando…" que ele ligou não fica na conversa.
    async fn stop_typing(&self, live: &Live, chat: &str) {
        if let Err(error) = around_reply(live.client.set_typing(chat, false)).await {
            tracing::warn!(code = "assistant_zap_typing_off_failed", %error, "digitando não desligou depois do envio que falhou");
        }
    }

    /// O zap ligado e o pedido da mensagem, como ele o entregou.
    fn held_request(&self, message: &AgentMessage) -> Result<(Arc<Live>, AgentRequest), ReplyFailure> {
        let live = self.live_or_off()?;
        let request = lock(&live.requests).get(&message.seq).filter(|request| request.id == message.id).cloned();
        let request = request.ok_or_else(|| ReplyFailure::NotSent("o pedido não está mais com o Hangar (já teve desfecho ou o zap reconectou)".to_owned()))?;
        Ok((live, request))
    }

    /// Assume o pedido da resposta e marca que o fim da rodada não o conclui.
    async fn claim_for_reply(&self, live: &Live, message: &AgentMessage) -> Result<(), ReplyFailure> {
        match self.claim(live, message.seq).await {
            Ok(()) => {
                self.concluded(message.seq, &message.id);
                Ok(())
            }
            Err(error) if error.status() == Some(409) => {
                Err(ReplyFailure::NotSent("o zap não deixa mais responder este pedido (já atendido, ou quem mandou saiu da lista)".to_owned()))
            }
            Err(error) => Err(ReplyFailure::NotSent(format!("o zap não atendeu ({error})"))),
        }
    }

    /// O zap entrega `seq` de novo depois de `wait`, enquanto o pedido continuar pendente.
    fn redeliver_later(&self, live: &Arc<Live>, seq: i64, wait: Duration) {
        let (pause, live) = (self.pause.clone(), live.clone());
        tokio::spawn(async move {
            pause(wait).await;
            live.listener.redeliver(seq);
        });
    }

    /// O desfecho dos pedidos do lote de `round`.
    pub async fn after_round(&self, round: &Round) {
        let Some(RoundOrigin::Whatsapp { messages }) = &round.origin else { return };
        let Some(live) = self.current() else {
            tracing::warn!(code = "assistant_zap_gone", round = %round.id, "zap desligado antes do fim da rodada; os pedidos seguem pendentes");
            return;
        };
        for message in messages {
            let seq = message.seq;
            // O `seq` reaproveitado por um pedido novo não é o desta rodada: o desfecho do novo é da rodada dele.
            let replied = match lock(&self.tracked).get(&seq) {
                Some(tracked) if tracked.id == message.id => tracked.concluded,
                _ => {
                    tracing::debug!(seq, round = %round.id, "pedido da rodada já trocado ou sem acompanhamento; sem desfecho daqui");
                    continue;
                }
            };
            match round.status {
                // A resposta já saiu: a falha depois dela não pede nova tentativa nem aviso.
                RoundStatus::Done | RoundStatus::Failed | RoundStatus::Limited if replied => {
                    lock(&self.tracked).remove(&seq);
                    lock(&live.requests).remove(&seq);
                }
                RoundStatus::Done => {
                    lock(&self.tracked).remove(&seq);
                    // Sem resposta da rodada: concluído, para o pedido não voltar em toda rodada.
                    self.conclude(&live, seq, Outcome::Done, "").await;
                }
                // Interrompida (o Assistente foi desligado no meio): não é falha do pedido.
                RoundStatus::Failed if round.stopped => self.redeliver_later(&live, seq, INBOX_RETRY),
                RoundStatus::Failed | RoundStatus::Limited => {
                    let failures = {
                        let mut tracked = lock(&self.tracked);
                        let entry = tracked.entry(seq).or_default();
                        entry.failures += 1;
                        entry.failures
                    };
                    if failures < ROUND_FAILURES_MAX {
                        self.redeliver_later(&live, seq, FAILED_ROUND_RETRY);
                        continue;
                    }
                    lock(&self.tracked).remove(&seq);
                    let reason = format!("A rodada do Assistente falhou {failures} vezes seguidas.");
                    self.conclude(&live, seq, Outcome::Failed, &reason).await;
                    self.notice.notify(format!(
                        "Não consegui atender a mensagem de {} no WhatsApp do agente: a rodada falhou {failures} vezes seguidas. A mensagem: \u{201c}{}\u{201d}",
                        message.contact,
                        excerpt(&message.text)
                    ));
                }
                RoundStatus::Running => {}
            }
        }
    }

    /// O Assistente está desligado: quem mandou recebe `OFF_TEXT`, e o pedido é concluído.
    pub fn refuse(self: &Arc<Self>, messages: Vec<AgentMessage>) {
        let bridge = self.clone();
        tokio::spawn(async move {
            for message in messages {
                bridge.answer_off(&message).await;
            }
        });
    }

    async fn answer_off(&self, message: &AgentMessage) {
        let seq = message.seq;
        let Some(live) = self.current() else { return };
        let request = {
            let mut requests = lock(&live.requests);
            match requests.get(&seq) {
                Some(request) if request.id == message.id => requests.remove(&seq),
                Some(_) => {
                    tracing::debug!(seq, "pedido recusado já trocado por outro com o mesmo seq; o novo tem desfecho próprio");
                    return;
                }
                None => None,
            }
        };
        let Some(request) = request else {
            tracing::warn!(code = "assistant_zap_unknown_request", seq, "pedido recusado que o zap não entregou nesta ligação");
            return;
        };
        match self.claim(&live, seq).await {
            Ok(()) => {}
            Err(error) if error.status() == Some(409) => {
                tracing::debug!(seq, %error, "pedido já atendido ou sem autorização; sem resposta de desligado");
                lock(&self.tracked).remove(&seq);
                return;
            }
            Err(error) => {
                tracing::warn!(code = "assistant_zap_claim_failed", seq, %error, "pedido não assumido; volta depois");
                lock(&live.requests).insert(seq, request);
                self.redeliver_later(&live, seq, INBOX_RETRY);
                return;
            }
        }
        lock(&self.tracked).remove(&seq);
        // A chave é a do pedido, com o id da mensagem: o zap devolve sem enviar a reserva já gravada com a mesma chave e
        // o mesmo texto, e o `seq` sozinho volta num pedido novo.
        let key = format!("hangar-off-{seq}-{}", request.id);
        let outcome = match self.with_retries(|| live.client.reply(&live.gateway, &request, &key, OFF_TEXT)).await {
            Ok(_) => (Outcome::Done, String::new()),
            Err(error) => {
                let failure = send_failure(&error);
                tracing::warn!(code = "assistant_zap_off_reply_failed", seq, %failure, "resposta de desligado não saiu certa");
                (failure.outcome(), error.to_string())
            }
        };
        self.finish_request(&live, &request, outcome.0, &outcome.1).await;
    }

    /// Assume e conclui `seq`. O 409 diz que outro desfecho já levou o pedido; o zap que não atende entrega o pedido
    /// de novo depois.
    async fn conclude(&self, live: &Arc<Live>, seq: i64, outcome: Outcome, error: &str) {
        lock(&live.requests).remove(&seq);
        match self.claim(live, seq).await {
            Ok(()) => self.finish(live, seq, outcome, error).await,
            Err(claim) if claim.status() == Some(409) => tracing::debug!(seq, %claim, "pedido já concluído no zap"),
            Err(claim) => {
                tracing::warn!(code = "assistant_zap_claim_failed", seq, %claim, "pedido não assumido; volta depois");
                self.redeliver_later(live, seq, INBOX_RETRY);
            }
        }
    }

    /// Assume `seq` com as novas tentativas de `with_retries`. O 409 depois de uma tentativa que chegou ao zap sem a resposta
    /// voltar (prazo, 5xx) é ela que assumiu: o pedido já é deste gateway, e o concluir do zap só aceita ele.
    async fn claim(&self, live: &Live, seq: i64) -> Result<(), ZapError> {
        let (mut tries, mut maybe_claimed) = (1, false);
        loop {
            match live.client.claim(&live.gateway, seq).await {
                Err(error) if maybe_claimed && error.status() == Some(409) => {
                    tracing::debug!(seq, %error, "o assumir anterior já valeu");
                    return Ok(());
                }
                Err(error) if tries < ZAP_TRIES && retryable(&error) => {
                    maybe_claimed |= !matches!(error, ZapError::Unavailable { .. });
                    tries += 1;
                    (self.pause)(ZAP_RETRY).await;
                }
                result => return result,
            }
        }
    }

    /// Conclui o pedido no zap. O incerto que o próprio Hangar fechou aparece no `/automacao` igual ao que o reinício
    /// deixou: entra entre os já avisados, para a reconexão não o avisar de novo com a causa errada.
    async fn finish_request(&self, live: &Live, request: &AgentRequest, outcome: Outcome, error: &str) {
        if outcome == Outcome::Uncertain {
            lock(&self.uncertain).insert((request.seq.to_string(), request.at));
        }
        self.finish(live, request.seq, outcome, error).await;
    }

    async fn finish(&self, live: &Live, seq: i64, outcome: Outcome, error: &str) {
        match self.with_retries(|| live.client.finish(&live.gateway, seq, outcome, error)).await {
            Ok(_) => {}
            Err(finish) if retryable(&finish) => {
                tracing::warn!(code = "assistant_zap_finish_later", seq, %finish, "zap sem atender o concluir; repete no próximo iniciar");
                lock(&self.unfinished).insert(seq, Unfinished { outcome, error: error.to_owned() });
            }
            Err(finish) => tracing::warn!(code = "assistant_zap_finish_failed", seq, %finish, "pedido assumido sem conclusão no zap"),
        }
    }

    /// Conclui `seq` no zap ligado; com ele fora, no próximo iniciar.
    async fn settle(&self, seq: i64, outcome: Outcome, error: &str) {
        match self.current() {
            Some(live) => self.finish(&live, seq, outcome, error).await,
            None => {
                tracing::info!(seq, "zap desligado; o desfecho do pedido sai no próximo iniciar");
                lock(&self.unfinished).insert(seq, Unfinished { outcome, error: error.to_owned() });
            }
        }
    }

    /// Repete os concluir que o zap não atendeu. O que ele recusa (o pedido não é mais deste gateway, já teve desfecho) sai
    /// da fila; o que ele ainda não atende fica para o próximo iniciar.
    async fn finish_unfinished(&self, live: &Live) {
        let waiting: Vec<(i64, Unfinished)> = lock(&self.unfinished).iter().map(|(seq, item)| (*seq, item.clone())).collect();
        for (seq, item) in waiting {
            match live.client.finish(&live.gateway, seq, item.outcome, &item.error).await {
                Ok(_) => {}
                Err(error) if retryable(&error) => {
                    tracing::debug!(seq, %error, "concluir ainda sem resposta do zap");
                    continue;
                }
                Err(error) => tracing::warn!(code = "assistant_zap_finish_failed", seq, %error, "concluir repetido recusado pelo zap"),
            }
            let mut unfinished = lock(&self.unfinished);
            if unfinished.get(&seq) == Some(&item) {
                unfinished.remove(&seq);
            }
        }
    }

    /// Tenta de novo o que o zap não atendeu (fora do ar, prazo, erro 5xx); a recusa dele, e a do WhatsApp (502), volta
    /// na hora. O envio repetido leva a mesma chave, e o zap não manda duas vezes.
    async fn with_retries<T, F: Future<Output = Result<T, ZapError>>>(&self, call: impl Fn() -> F) -> Result<T, ZapError> {
        let mut tries = 1;
        loop {
            match call().await {
                Err(error) if tries < ZAP_TRIES && retryable(&error) => {
                    tries += 1;
                    (self.pause)(ZAP_RETRY).await;
                }
                result => return result,
            }
        }
    }
}

fn occurrence_key(occurrence: &AgentOccurrence) -> OccurrenceKey {
    (occurrence.identity.clone(), occurrence.at)
}

/// O começo do texto, para o aviso ao dono.
fn excerpt(text: &str) -> String {
    const EXCERPT_MAX: usize = 200;
    if text.chars().count() <= EXCERPT_MAX {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(EXCERPT_MAX).collect();
    short.push('\u{2026}');
    short
}

/// O `Host` do despachante com o zap ao lado: o fim de cada rodada dá o desfecho dos pedidos do lote dela, e as
/// mensagens recusadas com o Assistente desligado recebem a resposta de desligado.
pub struct WithZap<H> {
    pub inner: H,
    pub bridge: Arc<ZapBridge>,
}

impl<H: Host> Host for WithZap<H> {
    fn now(&self) -> DateTime<Utc> {
        self.inner.now()
    }

    fn timezone(&self) -> Tz {
        self.inner.timezone()
    }

    fn run_round(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>, origin: Option<RoundOrigin>) -> HostFuture<'_, Result<Round, Error>> {
        Box::pin(async move {
            let result = self.inner.run_round(trigger, since, origin).await;
            // Sem registro, o despachante devolve o lote à fila sozinho.
            if let Ok(round) = &result {
                let (bridge, round) = (self.bridge.clone(), round.clone());
                tokio::spawn(async move { bridge.after_round(&round).await });
            }
            result
        })
    }

    fn refuse_messages(&self, messages: Vec<AgentMessage>) {
        self.inner.refuse_messages(messages.clone());
        self.bridge.refuse(messages);
    }
}

/// O aviso ao dono na conversa do Assistente, com push. Fraco: a ponte mora no estado do servidor.
pub(crate) struct ServerNotice {
    pub(crate) st: Weak<AppState>,
}

impl OwnerNotice for ServerNotice {
    fn notify(&self, text: String) {
        let Some(st) = self.st.upgrade() else { return };
        tokio::spawn(async move {
            let added = with_store(&st, move |store| store.add_message(MessageKind::System, &text, None, None, Utc::now())).await;
            match added {
                Ok(message) => {
                    st.assistant.mark_changed();
                    match crate::push::send::Sender::from_state(st.clone()) {
                        Ok(sender) => sender.assistant(&st.current_server_id(), &message.id, &message.text),
                        Err(code) => tracing::warn!(code, "push do aviso do WhatsApp do agente sem configuração"),
                    }
                }
                Err(error) => tracing::warn!(code = error.code, detail = ?error.detail, "aviso do WhatsApp do agente ao dono não gravado"),
            }
        });
    }
}

/// O cartão pelo código no banco do Assistente e a decisão pelo Aprovar e pelo Descartar das rotas.
pub(crate) struct ServerDesk {
    pub(crate) st: Weak<AppState>,
}

impl ApprovalDesk for ServerDesk {
    fn open_card<'a>(&'a self, code: &'a str) -> HostFuture<'a, Option<String>> {
        Box::pin(async move {
            let st = self.st.upgrade()?;
            let code = code.to_owned();
            match with_store(&st, move |store| store.open_card_by_code(&code, Utc::now())).await {
                // Só o cartão de ação se aprova; o de tarefa se inicia na tela.
                Ok(card) => card.filter(|card| matches!(card.body, CardBody::Action { .. })).map(|card| card.id),
                Err(error) => {
                    tracing::warn!(code = error.code, detail = ?error.detail, "cartão do código ilegível; a resposta do dono vira rodada");
                    None
                }
            }
        })
    }

    fn decide<'a>(&'a self, card: &'a str, decision: Decision) -> HostFuture<'a, String> {
        Box::pin(async move {
            let stopping = || "Não deu para decidir o cartão agora: o Hangar está parando. Decida pelo app.".to_owned();
            let Some(st) = self.st.upgrade() else { return stopping() };
            let Some(desk) = st.assistant.cards() else { return stopping() };
            let decided = match decision {
                Decision::Approve => desk.approve(card).await,
                Decision::Dismiss => desk.dismiss(card).await,
            };
            if decided.is_ok() {
                let id = card.to_owned();
                if let Err(error) = with_store(&st, move |store| store.mark_decided_by_text(&id, Utc::now())).await {
                    tracing::warn!(code = error.code, detail = ?error.detail, %card, "decisão pelo código fora dos números da semana");
                }
            }
            decided_text(decision, decided)
        })
    }
}

/// Os pedidos, os vigiados e as pessoas novas no banco do Assistente.
pub(crate) struct ServerLedger {
    pub(crate) st: Weak<AppState>,
}

impl AgentLedger for ServerLedger {
    fn count_request(&self, seq: i64, id: &str) {
        let Some(st) = self.st.upgrade() else { return };
        let id = id.to_owned();
        tokio::spawn(async move {
            if let Err(error) = with_store(&st, move |store| store.count_zap_request(seq, &id, Utc::now())).await {
                tracing::warn!(code = error.code, detail = ?error.detail, seq, "pedido do WhatsApp do agente fora dos números da semana");
            }
        });
    }

    fn watch_mode<'a>(&'a self, chat: &'a str) -> HostFuture<'a, Option<WatchMode>> {
        Box::pin(async move {
            let st = self.st.upgrade()?;
            match with_store(&st, |store| store.settings()).await {
                Ok(settings) => rules::watched_mode(&settings.watched_contacts, WhatsappNumber::Agent, chat),
                Err(error) => {
                    // Sem o modo, o pedido segue no atendimento de sempre, que ainda passa pelas travas da resposta.
                    tracing::warn!(code = error.code, detail = ?error.detail, "contatos vigiados ilegíveis; o pedido segue sem o modo");
                    None
                }
            }
        })
    }

    fn ask_newcomer<'a>(&'a self, message: &'a ChatMessage) -> HostFuture<'a, ()> {
        Box::pin(async move {
            let Some(st) = self.st.upgrade() else { return };
            let (jid, name, text, at) = (message.chat.clone(), message.author.clone(), message.text.clone(), message.at);
            match with_store(&st, move |store| store.ask_newcomer(&jid, &name, &text, at, Utc::now())).await {
                Ok(Some(card)) => {
                    st.assistant.mark_changed();
                    ask_owner_later(&st, &card.id);
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(code = error.code, detail = ?error.detail, "pessoa nova no WhatsApp do agente sem pergunta ao dono"),
            }
        })
    }
}

/// O desfecho do cartão, dito ao dono no WhatsApp.
fn decided_text(decision: Decision, decided: Result<Value, Error>) -> String {
    let card = match decided {
        Ok(value) => serde_json::from_value::<Card>(value).ok(),
        Err(error) => return format!("Não decidi o cartão: {}", error.message),
    };
    let Some(card) = card else { return "Decidido, mas não li o resultado do cartão; confira no app.".to_owned() };
    let what = match &card.body {
        CardBody::Action { preview, .. } => excerpt(preview),
        CardBody::Task { title, .. } => excerpt(title),
    };
    let error = card.error.as_deref().unwrap_or("sem motivo");
    match (decision, card.state) {
        (Decision::Dismiss, _) => format!("Recusado: {what}"),
        (Decision::Approve, CardState::Sent) => format!("Aprovado e feito: {what}"),
        (Decision::Approve, CardState::Failed) => format!("Aprovado, mas não saiu ({error}): {what}"),
        (Decision::Approve, CardState::Uncertain) => format!("Aprovado, mas sem confirmação de que saiu ({error}). Confira antes de repetir: {what}"),
        (Decision::Approve, _) => format!("Aprovado: {what}"),
    }
}

/// O horário de silêncio do push vale para o aviso pelo WhatsApp. Sem as preferências lidas, o aviso fica segurado, como o
/// push do Assistente.
pub(crate) async fn owner_quiet(st: &Arc<AppState>) -> bool {
    match crate::push::send::Sender::from_state(st.clone()) {
        Ok(sender) => {
            let gate = sender.gate(PUSH_SESSION).await;
            gate.quiet || gate.muted
        }
        Err(code) => {
            tracing::warn!(code, "preferências do push ilegíveis; aviso pelo WhatsApp do agente segurado");
            true
        }
    }
}

/// O `assistant_post` com aviso da rodada também vai ao dono pelo número de agente, com a opção ligada e fora do horário
/// de silêncio. A chave é a da mensagem: a mesma não sai duas vezes. Devolve a tarefa, que segue sozinha.
pub fn forward_post(st: &Arc<AppState>, message_id: &str, text: &str) -> JoinHandle<()> {
    let (st, key, text) = (st.clone(), format!("hangar-post-{message_id}"), text.to_owned());
    tokio::spawn(async move {
        let settings = match with_store(&st, |store| store.settings()).await {
            Ok(settings) => settings,
            Err(error) => {
                tracing::warn!(code = error.code, detail = ?error.detail, "configuração do Assistente ilegível; aviso pelo WhatsApp do agente não saiu");
                return;
            }
        };
        if !settings.whatsapp_notify {
            return;
        }
        let Some(bridge) = st.assistant.zap().filter(|bridge| bridge.is_live()) else {
            tracing::debug!("aviso pelo WhatsApp do agente sem o zap ligado");
            return;
        };
        if owner_quiet(&st).await {
            tracing::debug!("aviso pelo WhatsApp do agente no horário de silêncio");
            return;
        }
        if let Err(failure) = bridge.notify_owner(&key, &text).await {
            tracing::warn!(code = "assistant_zap_notify_failed", %failure, "aviso da rodada pelo WhatsApp do agente não saiu");
        }
    })
}

/// O cartão novo de uma rodada com pedido do WhatsApp: o código dele, guardado até o pedido de decisão chegar ao dono, e o
/// envio, fora da chamada do MCP.
pub(crate) fn ask_owner_later(st: &Arc<AppState>, card: &str) {
    let Some(bridge) = st.assistant.zap() else { return };
    let (st, card) = (st.clone(), card.to_owned());
    tokio::spawn(async move {
        let id = card.clone();
        if let Err(error) = with_store(&st, move |store| store.approval_code(&id)).await {
            tracing::warn!(code = error.code, detail = ?error.detail, %card, "cartão sem código; o dono decide pelo app");
            return;
        }
        bridge.deliver_asks(&ServerAsks { st: Arc::downgrade(&st) }).await;
    });
}

/// Os pedidos de decisão no banco do Assistente e o horário de silêncio do push.
pub(crate) struct ServerAsks {
    pub(crate) st: Weak<AppState>,
}

impl OwnerAsks for ServerAsks {
    fn quiet(&self) -> HostFuture<'_, bool> {
        Box::pin(async move {
            match self.st.upgrade() {
                Some(st) => owner_quiet(&st).await,
                None => true,
            }
        })
    }

    fn unasked(&self) -> HostFuture<'_, Vec<PendingAsk>> {
        Box::pin(async move {
            let Some(st) = self.st.upgrade() else { return Vec::new() };
            match with_store(&st, |store| store.unasked_approvals(Utc::now())).await {
                Ok(cards) => cards.into_iter().filter_map(|(code, card)| match card.body {
                    CardBody::Action { preview, .. } => Some(PendingAsk { card: card.id, code, preview }),
                    CardBody::Task { .. } => None,
                }).collect(),
                Err(error) => {
                    tracing::warn!(code = error.code, detail = ?error.detail, "pedidos de decisão ilegíveis; o dono decide pelo app");
                    Vec::new()
                }
            }
        })
    }

    fn mark_asked<'a>(&'a self, card: &'a str) -> HostFuture<'a, ()> {
        Box::pin(async move {
            let Some(st) = self.st.upgrade() else { return };
            let id = card.to_owned();
            if let Err(error) = with_store(&st, move |store| store.mark_approval_asked(&id)).await {
                // O pedido pode sair de novo; a chave é a mesma e o zap não manda duas vezes.
                tracing::warn!(code = error.code, detail = ?error.detail, %card, "pedido de decisão sem a marca de avisado");
            }
        })
    }
}

/// Segue o cartão `card` da resposta de grupo que segura o pedido `seq` (`ZapBridge::hold`): fechado sem aprovação
/// (descartado sozinho ou em lote, vencido, trocado por outro do mesmo assunto, apagado) solta o pedido, que senão ficaria
/// preso no zap. Acorda a cada mudança do Assistente, que todo fechamento de cartão avisa; enviado ou com o envio falho,
/// o envio do cartão já deu o desfecho.
pub(crate) fn watch_hold(st: &Arc<AppState>, bridge: Arc<ZapBridge>, seq: i64, card: String) {
    let (weak, mut changed) = (Arc::downgrade(st), st.assistant.changed());
    tokio::spawn(async move {
        loop {
            let Some(st) = weak.upgrade() else { return };
            let id = card.clone();
            match with_store(&st, move |store| store.card(&id)).await {
                Ok(found) if found.state == CardState::Hidden => {
                    bridge.release(seq, closed_reason(&found)).await;
                    return;
                }
                Ok(found) if matches!(found.state, CardState::Open | CardState::Approved) => {}
                Ok(_) => return,
                Err(error) if error.code == "assistant_not_found" => {
                    bridge.release(seq, "o cartão da resposta sumiu").await;
                    return;
                }
                Err(error) => {
                    tracing::warn!(code = error.code, detail = ?error.detail, %card, "cartão da resposta do grupo ilegível; o pedido espera a próxima mudança");
                }
            }
            drop(st);
            if changed.changed().await.is_err() {
                return;
            }
        }
    });
}

/// Por que o cartão da resposta fechou sem sair, no `erro` do concluir.
fn closed_reason(card: &Card) -> &'static str {
    if card.expired_at.is_some() {
        "o cartão da resposta venceu sem aprovação"
    } else if card.superseded_by.is_some() {
        "o cartão da resposta foi trocado por outro do mesmo assunto"
    } else {
        "o dono recusou a resposta"
    }
}

/// Liga o zap da conta de agente desta máquina ao despachante e reconfere a cada `ACCOUNT_RECHECK` e a cada pausar,
/// religar ou remover: sem o zap instalado, pausado ou com o Assistente noutra máquina
/// (`ZapManager::serves_assistant`), o ouvinte fica parado. O gateway é um por vida do servidor.
pub(crate) async fn supervise(st: Arc<AppState>, bridge: Arc<ZapBridge>, inbox: DispatchHandle) {
    let gateway = new_gateway();
    let zap = crate::zap_update::manager(&st);
    let mut serving: Option<String> = None;
    // A ponte de áudio da ligação vive com o ouvinte: o zap só atende ligação com ela ligada.
    let mut calls: Option<ZapCallBridge> = None;
    // A ligação no ar, de qualquer ponte desta vida, segura a atualização automática do zap.
    let on_air = Arc::new(AtomicBool::new(false));
    zap.add_in_use(Arc::new({
        let on_air = Arc::clone(&on_air);
        move || on_air.load(Ordering::SeqCst)
    }));
    loop {
        let wanted = zap.serves_assistant().await.map(|agent| agent.name);
        if wanted != serving {
            bridge.disconnect().await;
            if let Some(calls) = calls.take() {
                calls.stop().await;
            }
            match &wanted {
                Some(account) => {
                    tracing::info!(%account, "WhatsApp do agente ligado ao Assistente");
                    let client = ZapClient::for_account(&zap.context().paths.data, account);
                    let notice = Arc::new(ServerNotice { st: Arc::downgrade(&st) });
                    let voice = Arc::new(super::call::AssistantVoice::new(&st, client.clone(), notice));
                    let options = CallBridgeOptions { on_air: Arc::clone(&on_air), ..CallBridgeOptions::default() };
                    calls = Some(ZapCallBridge::spawn(client.clone(), voice, options));
                    bridge.connect(client, gateway.clone(), inbox.clone(), ListenerOptions::default()).await;
                }
                None => tracing::info!("WhatsApp do agente desligado do Assistente"),
            }
            serving = wanted;
        }
        tokio::select! {
            () = tokio::time::sleep(ACCOUNT_RECHECK) => {}
            () = zap.changed() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_delay_grows_with_the_text_between_two_and_eight_seconds() {
        assert_eq!(typing_delay(""), TYPING_MIN);
        assert_eq!(typing_delay("Oi!"), TYPING_MIN, "texto curto fica no piso");
        assert_eq!(typing_delay(&"a".repeat(1000)), TYPING_MAX, "texto longo fica no teto");
        // 1,2 s + 60 × 45 ms = 3,9 s.
        assert_eq!(typing_delay(&"a".repeat(60)), Duration::from_millis(3900));
        // Conta caractere, não byte: 60 "ç" são 120 bytes.
        assert_eq!(typing_delay(&"ç".repeat(60)), Duration::from_millis(3900));
    }
}
