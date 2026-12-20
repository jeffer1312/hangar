//! O número de agente do WhatsApp ligado ao despachante: o ouvinte do zap entrega cada pedido como uma mensagem
//! na fila da próxima rodada, e cada pedido termina no zap com um desfecho, nunca em silêncio: a rodada que
//! falhou tenta de novo e, na terceira, conclui com falha e avisa o dono; o Assistente desligado responde que
//! está desligado; a rodada que terminou sem responder conclui o pedido; a rodada interrompida entrega de novo sem
//! contar como falha. O pedido que o `/agente/iniciar` marcou como incerto (a vida anterior do servidor parou no meio
//! dele) vira aviso ao dono.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use hangar_api::assistant::{AgentMessage, MessageKind, Round, RoundOrigin, RoundStatus, RoundTrigger};
use hangar_assistant::{DispatchHandle, Error, Host, HostFuture, Refused};
use hangar_zap::{AgentOccurrence, AgentRequest, ListenerOptions, Outcome, Pause, ZapClient, ZapError, ZapListener, new_gateway};
use tokio::task::JoinHandle;

use super::with_store;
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

/// Quem recebe o aviso ao dono (a conversa do Assistente e o push, no servidor).
pub trait OwnerNotice: Send + Sync {
    fn notify(&self, text: String);
}

/// A pasta de dados do zap no Hangar.
pub fn data_dir(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("zap")
}

/// O número de um JID de telefone, limpo como o zap limpa o dono (`normalizar_destino`), sem o aparelho
/// (`:12`); `None` para o que não é número de telefone (grupo, `@lid`).
fn phone(jid: &str) -> Option<String> {
    let jid = jid.trim();
    let user = jid.strip_suffix("@s.whatsapp.net").unwrap_or(jid);
    let user = user.split(':').next().unwrap_or_default();
    let cleaned: String = user.chars().filter(|c| !matches!(c, ' ' | '-' | '(' | ')' | '.')).collect();
    let digits = cleaned.strip_prefix('+').unwrap_or(&cleaned);
    let valid = (10..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0');
    valid.then(|| digits.to_owned())
}

/// Quem pediu: no grupo, o autor da menção; na conversa direta, ela mesma.
fn requester(request: &AgentRequest) -> &str {
    if request.requester.is_empty() { &request.sender } else { &request.requester }
}

/// Quem pediu é o dono do número (`owner`, o `dono` do `/conta`).
pub fn is_owner(request: &AgentRequest, owner: &str) -> bool {
    matches!((phone(requester(request)), phone(owner)), (Some(who), Some(owner)) if who == owner)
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
    }
}

/// A resposta do dono que decide um cartão (código de aprovação) é atendida aqui, sem rodada. Sem código de
/// aprovação ainda, nada é interceptado.
fn owner_reply_decided(_request: &AgentRequest, _owner: bool) -> bool {
    false
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

/// A ocorrência de pedido incerto: o `seq` em texto e a hora da mensagem, que separa o `seq` reaproveitado.
type OccurrenceKey = (String, i64);

/// A ponte entre o zap e o despachante, uma por vida do servidor.
pub struct ZapBridge {
    /// A leitura do estado da fila que vem antes do ouvinte, enquanto o zap não responde.
    starting: Mutex<Option<JoinHandle<()>>>,
    live: Mutex<Option<Arc<Live>>>,
    tracked: Mutex<HashMap<i64, Tracked>>,
    /// Os pedidos incertos já avisados ao dono, ou que já estavam incertos antes do primeiro iniciar desta ligação.
    uncertain: Mutex<HashSet<OccurrenceKey>>,
    notice: Arc<dyn OwnerNotice>,
    pause: Pause,
}

impl ZapBridge {
    pub fn new(notice: Arc<dyn OwnerNotice>, pause: Pause) -> Arc<Self> {
        Arc::new(Self {
            starting: Mutex::default(),
            live: Mutex::default(),
            tracked: Mutex::default(),
            uncertain: Mutex::default(),
            notice,
            pause,
        })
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
                    bridge.tell_uncertain(&live).await;
                }
            }
        });
        lock(&live.tasks).extend([consumer, uncertain]);
        *lock(&self.live) = Some(live);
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

    /// Há pedido entregue esperando desfecho: religar o zap agora o derrubaria.
    pub fn in_use(&self) -> bool {
        self.current().is_some_and(|live| !lock(&live.requests).is_empty())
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

    async fn receive(self: &Arc<Self>, live: &Arc<Live>, inbox: &DispatchHandle, request: AgentRequest) {
        let owner = match live.client.account().await {
            Ok(account) => is_owner(&request, &account.owner),
            Err(error) => {
                // Sem o dono lido, ninguém passa por ele.
                tracing::warn!(code = "assistant_zap_owner_unread", seq = request.seq, %error, "dono do número de agente ilegível");
                false
            }
        };
        if owner_reply_decided(&request, owner) {
            self.conclude(live, request.seq, Outcome::Done, "").await;
            return;
        }
        let seq = request.seq;
        let message = message_for(&request, owner);
        {
            let mut tracked = lock(&self.tracked);
            if tracked.get(&seq).is_none_or(|t| t.id != request.id) {
                tracked.insert(seq, Tracked { id: request.id.clone(), ..Tracked::default() });
            }
        }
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
        match self.with_retries(|| live.client.claim(&live.gateway, seq)).await {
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
                tracing::warn!(code = "assistant_zap_off_reply_failed", seq, %error, "resposta de desligado não saiu");
                (Outcome::Failed, error.to_string())
            }
        };
        self.finish(&live, seq, outcome.0, &outcome.1).await;
    }

    /// Assume e conclui `seq`. O 409 diz que outro desfecho já levou o pedido; o zap que não atende entrega o pedido
    /// de novo depois.
    async fn conclude(&self, live: &Arc<Live>, seq: i64, outcome: Outcome, error: &str) {
        lock(&live.requests).remove(&seq);
        match self.with_retries(|| live.client.claim(&live.gateway, seq)).await {
            Ok(()) => self.finish(live, seq, outcome, error).await,
            Err(claim) if claim.status() == Some(409) => tracing::debug!(seq, %claim, "pedido já concluído no zap"),
            Err(claim) => {
                tracing::warn!(code = "assistant_zap_claim_failed", seq, %claim, "pedido não assumido; volta depois");
                self.redeliver_later(live, seq, INBOX_RETRY);
            }
        }
    }

    async fn finish(&self, live: &Live, seq: i64, outcome: Outcome, error: &str) {
        if let Err(finish) = self.with_retries(|| live.client.finish(&live.gateway, seq, outcome, error)).await {
            tracing::warn!(code = "assistant_zap_finish_failed", seq, %finish, "pedido assumido sem conclusão no zap");
        }
    }

    /// Tenta de novo o que o zap não atendeu (fora do ar, prazo, erro 5xx); a recusa dele volta na hora.
    async fn with_retries<T, F: Future<Output = Result<T, ZapError>>>(&self, call: impl Fn() -> F) -> Result<T, ZapError> {
        let mut tries = 1;
        loop {
            match call().await {
                Err(error) if tries < ZAP_TRIES && error.status().is_none_or(|status| status >= 500) => {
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

/// O aviso ao dono na conversa do Assistente, com push.
pub(crate) struct ServerNotice {
    pub(crate) st: Arc<AppState>,
}

impl OwnerNotice for ServerNotice {
    fn notify(&self, text: String) {
        let st = self.st.clone();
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

/// A espera de verdade.
pub(crate) fn real_pause() -> Pause {
    Arc::new(|wait| Box::pin(tokio::time::sleep(wait)))
}

/// Liga o zap da conta de agente desta máquina ao despachante e reconfere a cada `ACCOUNT_RECHECK` e a cada pausar,
/// religar ou remover: sem o zap instalado, pausado ou com o Assistente noutra máquina
/// (`ZapManager::serves_assistant`), o ouvinte fica parado. O gateway é um por vida do servidor.
pub(crate) async fn supervise(st: Arc<AppState>, bridge: Arc<ZapBridge>, inbox: DispatchHandle) {
    let gateway = new_gateway();
    let zap = crate::zap_update::manager(&st);
    let mut serving: Option<String> = None;
    loop {
        let wanted = zap.serves_assistant().await.map(|agent| agent.name);
        if wanted != serving {
            bridge.disconnect().await;
            match &wanted {
                Some(account) => {
                    tracing::info!(%account, "WhatsApp do agente ligado ao Assistente");
                    let client = ZapClient::for_account(&zap.context().paths.data, account);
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
