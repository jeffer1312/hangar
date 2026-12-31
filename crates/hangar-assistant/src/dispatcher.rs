//! O laço das rodadas: uma por vez, nos horários, no `catchup` e quando o dono pede.
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use hangar_api::assistant::{AgentMessage, FollowUpEvent, Round, RoundOrigin, RoundStatus, RoundTrigger, Settings, WatchedChat};
use tokio::sync::Notify;

use crate::personal::is_group;
use crate::schedule::{Next, next_round, round_end};
use crate::{Error, FollowUp, Store};

/// Teto do sono: a suspensão do notebook move o relógio de parede sem o tokio ver.
const MAX_SLEEP: Duration = Duration::from_secs(60);
/// Espera depois de uma rodada que nem chegou a ser gravada, para o `catchup` não girar sem parar.
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(5 * 60);
/// Entre duas rodadas dos contatos vigiados do WhatsApp pessoal: a conversa que não para não gasta uma por mensagem.
const PERSONAL_GAP: chrono::Duration = chrono::Duration::minutes(5);
/// O mesmo para cada grupo: ele não para, e uma rodada a cada poucos minutos gastaria o dia inteiro.
const GROUP_GAP: chrono::Duration = chrono::Duration::minutes(30);
/// A que falhou ou bateu no teto de uso: sem ela, cada mensagem nova repetiria o mesmo aviso.
const PERSONAL_GAP_AFTER_FAILURE: chrono::Duration = chrono::Duration::hours(1);

pub type HostFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// O que o servidor fornece ao despachante.
pub trait Host: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
    /// O fuso da máquina (`hangar_scheduled_tasks::zone_or_utc`), lido a cada conta.
    fn timezone(&self) -> Tz;
    /// Abre, roda e fecha a rodada no store. `Err` só quando nem o registro dela foi possível; a
    /// rodada que falhou ou bateu no limite volta `Ok` com esse estado.
    fn run_round(
        &self,
        trigger: RoundTrigger,
        since: Option<DateTime<Utc>>,
        origin: Option<RoundOrigin>,
    ) -> HostFuture<'_, Result<Round, Error>>;
    /// O desfecho da sessão acompanhada ainda vale; `false` = ele mudou na espera e a fila precisa ser relida.
    fn followup_waiting<'a>(&'a self, _follow: &'a FollowUp) -> HostFuture<'a, bool> {
        Box::pin(async { true })
    }
    /// Dá para atender os contatos vigiados do WhatsApp pessoal agora; `false` = eles esperam na fila.
    fn personal_ready(&self) -> HostFuture<'_, bool>;
    /// O Assistente está desligado: estas mensagens não viram rodada e quem mandou precisa saber. Não bloqueia.
    fn refuse_messages(&self, messages: Vec<AgentMessage>);
}

/// A fila de mensagens recusa a mais nova acima disso.
pub const MESSAGES_MAX: usize = 50;

/// A mensagem não entrou na fila; quem a entregou tenta de novo depois.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// `MESSAGES_MAX` à espera.
    Full,
    /// A rodada em curso atende outro pedido com o mesmo `seq`.
    InRound,
}

struct Shared {
    wake: Notify,
    /// Pedido do dono ou do `POST /run` à espera; vários viram um.
    pending: Mutex<Option<RoundTrigger>>,
    inbox: Mutex<Inbox>,
}

/// As mensagens do WhatsApp do agente: as que esperam e as que já estão na rodada em curso.
#[derive(Default)]
struct Inbox {
    waiting: VecDeque<AgentMessage>,
    /// Os `(seq, id)` tirados para a rodada em curso: a releitura das pendentes do zap não os repete.
    taken: Vec<(i64, String)>,
}

fn identity(message: &AgentMessage) -> (i64, String) {
    (message.seq, message.id.clone())
}

fn inbox(shared: &Shared) -> std::sync::MutexGuard<'_, Inbox> {
    shared.inbox.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tira o lote inteiro para a próxima rodada.
fn take_messages(shared: &Shared) -> Vec<AgentMessage> {
    let mut inbox = inbox(shared);
    let messages: Vec<AgentMessage> = inbox.waiting.drain(..).collect();
    inbox.taken.extend(messages.iter().map(identity));
    messages
}

/// O lote não rodou: volta à frente da fila, na mesma ordem.
fn put_back(shared: &Shared, messages: Vec<AgentMessage>) {
    let mut inbox = inbox(shared);
    inbox.taken.retain(|(seq, id)| !messages.iter().any(|message| message.seq == *seq && message.id == *id));
    for message in messages.into_iter().rev() {
        inbox.waiting.push_front(message);
    }
}

/// As mensagens do dono na conversa direta e as de terceiros (`zap::from_third_party`), cada grupo na ordem de chegada.
fn split_third_party(messages: Vec<AgentMessage>) -> (Vec<AgentMessage>, Vec<AgentMessage>) {
    messages.into_iter().partition(|message| !crate::zap::from_third_party(message))
}

/// O lote saiu do despachante (rodou ou foi recusado).
fn release_messages(shared: &Shared) {
    inbox(shared).taken.clear();
}

#[derive(Clone)]
pub struct DispatchHandle {
    shared: Arc<Shared>,
}

impl DispatchHandle {
    /// A configuração mudou: refaz a conta do próximo horário.
    pub fn settings_changed(&self) {
        self.shared.wake.notify_one();
    }

    /// Uma sessão acompanhada entrou na fila do banco (`Store::queue_followup`).
    pub fn followup_queued(&self) {
        self.shared.wake.notify_one();
    }

    /// Uma conversa vigiada do WhatsApp pessoal entrou na fila do banco (`Store::personal_looked`).
    pub fn personal_queued(&self) {
        self.shared.wake.notify_one();
    }

    /// Pede uma rodada (`owner` ou `manual`). Durante outra rodada, ela roda logo que a atual
    /// termina. `owner` vence `manual`: só ela pode gravar notas.
    pub fn request(&self, trigger: RoundTrigger) {
        keep_request(&self.shared, trigger);
        self.shared.wake.notify_one();
    }

    /// Enfileira uma mensagem do WhatsApp do agente para a próxima rodada. A mesma `(seq, id)` de novo não muda nada;
    /// outro `id` no `seq` de uma que espera toma o lugar dela (o zap deu o `seq` da apagada à seguinte).
    ///
    /// # Errors
    ///
    /// `Refused::Full` com `MESSAGES_MAX` à espera; `Refused::InRound` com outro `id` desse `seq` na rodada em curso.
    pub fn enqueue_message(&self, message: AgentMessage) -> Result<(), Refused> {
        {
            let mut inbox = inbox(&self.shared);
            if let Some((_, id)) = inbox.taken.iter().find(|(seq, _)| *seq == message.seq) {
                // O fim da rodada daria ao novo o desfecho do velho.
                return if *id == message.id { Ok(()) } else { Err(Refused::InRound) };
            }
            if let Some(waiting) = inbox.waiting.iter_mut().find(|item| item.seq == message.seq) {
                *waiting = message;
            } else {
                // Recusar a mais nova deixa o pedido pendente no zap, que a entrega de novo depois.
                if inbox.waiting.len() >= MESSAGES_MAX {
                    return Err(Refused::Full);
                }
                inbox.waiting.push_back(message);
            }
        }
        self.shared.wake.notify_one();
        Ok(())
    }
}

/// A primeira rodada depois de ligar (ou religar após muito tempo) olha no máximo 24 h antes do ligar; nas
/// seguintes o fim da anterior já passou do ligar e nada muda.
fn since_floor(settings: &Settings, since: Option<DateTime<Utc>>) -> Option<DateTime<Utc>> {
    let Some(on) = settings.enabled_at.as_deref().and_then(crate::parse_stamp) else {
        return since;
    };
    let floor = on - chrono::Duration::hours(24);
    Some(since.map_or(floor, |since| since.max(floor)))
}

/// Ativo e sem rodada desde o ligar: a primeira rodada pedida pelo ligar se perdeu (o servidor subiu ligado,
/// ou parou antes de rodá-la).
fn first_round_missing(settings: &Settings, last: Option<&Round>) -> bool {
    let Some(on) = settings.enabled_at.as_deref().and_then(crate::parse_stamp) else { return false };
    settings.active() && last.and_then(|round| crate::parse_stamp(&round.started_at)).is_none_or(|started| started < on)
}

/// Guarda o pedido; `owner` vence `manual`.
fn keep_request(shared: &Shared, trigger: RoundTrigger) {
    let mut pending = shared.pending.lock().unwrap_or_else(PoisonError::into_inner);
    if *pending != Some(RoundTrigger::Owner) {
        *pending = Some(trigger);
    }
}

pub struct Dispatcher {
    store: Arc<Store>,
    host: Arc<dyn Host>,
    shared: Arc<Shared>,
}

/// O que o banco diz a cada volta do laço.
struct Seen {
    settings: Settings,
    /// A última rodada que olhou as novidades (`Store::last_news_round`).
    last: Option<Round>,
    last_scheduled: Option<Round>,
    followup: Option<FollowUp>,
    /// As conversas vigiadas do WhatsApp pessoal que esperam rodada.
    personal: Vec<WatchedChat>,
}

enum Step {
    Run(RoundTrigger, Option<DateTime<Utc>>),
    /// Só as mensagens do WhatsApp à espera, numa rodada `manual`.
    Messages(Option<DateTime<Utc>>),
    /// Uma sessão acompanhada que parou, numa rodada `manual` só dela.
    FollowUp(FollowUp),
    /// Só as conversas vigiadas do WhatsApp pessoal, numa rodada `manual` delas.
    Personal(Vec<WatchedChat>),
    Sleep(Duration),
    /// Desligado ou fora do Beta.
    Off,
}

impl Dispatcher {
    pub fn new(store: Arc<Store>, host: Arc<dyn Host>) -> (DispatchHandle, Self) {
        let shared = Arc::new(Shared { wake: Notify::new(), pending: Mutex::new(None), inbox: Mutex::default() });
        (DispatchHandle { shared: shared.clone() }, Self { store, host, shared })
    }

    pub async fn run(self) {
        // Só na primeira leitura: o pedido da primeira rodada que o ligar fez antes de o despachante existir.
        let mut boot = true;
        let mut personal_after: Option<DateTime<Utc>> = None;
        let mut group_after: HashMap<String, DateTime<Utc>> = HashMap::new();
        loop {
            // O pedido sai antes da leitura: assim o descarte por "desligado" só usa configuração lida
            // depois dele, e o "liga e pede" do dono não se perde.
            let requested = self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner).take();
            let mut messages = take_messages(&self.shared);
            let step = match self.read().await {
                Ok(mut seen) => {
                    let missed = std::mem::take(&mut boot) && first_round_missing(&seen.settings, seen.last.as_ref());
                    let requested = requested.or(missed.then_some(RoundTrigger::Manual));
                    let now = self.host.now();
                    group_after.retain(|_, after| now < *after);
                    seen.personal.retain(|chat| personal_after.is_none_or(|after| now >= after) && !group_after.contains_key(&chat.jid));
                    let step = self.step(&seen, requested, !messages.is_empty());
                    // Só na vez deles: a conferência pergunta ao serviço do WhatsApp e às outras máquinas.
                    if matches!(step, Step::Personal(_)) && !self.host.personal_ready().await {
                        seen.personal.clear();
                        self.step(&seen, requested, !messages.is_empty())
                    } else {
                        step
                    }
                }
                Err(error) => {
                    if let Some(trigger) = requested {
                        keep_request(&self.shared, trigger);
                    }
                    put_back(&self.shared, std::mem::take(&mut messages));
                    tracing::warn!(code = error.code, detail = ?error.detail, "configuração do Assistente ilegível; o despachante tenta de novo");
                    Step::Sleep(MAX_SLEEP)
                }
            };
            match step {
                Step::Run(trigger, since) => {
                    // A rodada do dono age direto pela ordem dele: nenhuma mensagem vai junto. As outras levam o contexto
                    // do dono, então só a dele na conversa direta; a de terceiros fica para uma rodada só dela.
                    if trigger == RoundTrigger::Owner {
                        put_back(&self.shared, std::mem::take(&mut messages));
                    } else {
                        let (own, others) = split_third_party(std::mem::take(&mut messages));
                        put_back(&self.shared, others);
                        messages = own;
                    }
                    self.run_batch(trigger, since, messages).await;
                }
                Step::Messages(since) => {
                    // As do dono primeiro, com o contexto dele; a rodada de terceiros nasce sem ele e sem o texto do dono.
                    let (own, others) = split_third_party(std::mem::take(&mut messages));
                    let batch = if own.is_empty() {
                        others
                    } else {
                        put_back(&self.shared, others);
                        own
                    };
                    self.run_batch(RoundTrigger::Manual, since, batch).await;
                }
                Step::FollowUp(follow) => {
                    put_back(&self.shared, messages);
                    self.run_followup(follow).await;
                }
                Step::Personal(chats) => {
                    put_back(&self.shared, messages);
                    let groups: Vec<String> = chats.iter().filter(|chat| is_group(&chat.jid)).map(|chat| chat.jid.clone()).collect();
                    let gap = if self.run_personal(chats).await { PERSONAL_GAP } else { PERSONAL_GAP_AFTER_FAILURE };
                    let now = self.host.now();
                    personal_after = Some(now + gap);
                    group_after.extend(groups.into_iter().map(|jid| (jid, now + GROUP_GAP)));
                }
                Step::Off => {
                    self.drop_followups().await;
                    self.drop_personal().await;
                    release_messages(&self.shared);
                    if !messages.is_empty() {
                        self.host.refuse_messages(messages);
                    }
                    self.sleep(MAX_SLEEP).await;
                }
                Step::Sleep(wait) => {
                    put_back(&self.shared, messages);
                    self.sleep(wait).await;
                }
            }
        }
    }

    fn step(&self, seen: &Seen, requested: Option<RoundTrigger>, has_messages: bool) -> Step {
        let Seen { settings, last, last_scheduled, followup, personal } = seen;
        let last = last.as_ref();
        if !settings.active() {
            // Desligado (ou fora do Beta): o pedido feito antes não roda quando religar.
            return Step::Off;
        }
        if let Some(trigger) = requested {
            return Step::Run(trigger, since_floor(settings, last.and_then(round_end)));
        }
        let now = self.host.now();
        match next_round(settings, last_scheduled.as_ref(), now, &self.host.timezone()) {
            // O horário vencido leva o lote junto: mensagens seguidas não adiam a rodada agendada.
            Some(Next::Now { trigger, since }) => Step::Run(trigger, since_floor(settings, since)),
            _ if has_messages => Step::Messages(since_floor(settings, last.and_then(round_end))),
            _ if let Some(follow) = followup => Step::FollowUp(follow.clone()),
            _ if !personal.is_empty() => Step::Personal(personal.clone()),
            Some(Next::At(at)) => Step::Sleep((at - now).to_std().unwrap_or(Duration::ZERO).min(MAX_SLEEP)),
            None => Step::Sleep(MAX_SLEEP),
        }
    }

    /// Roda a rodada com o lote `messages`; sem registro dela, o lote volta à fila.
    async fn run_batch(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>, messages: Vec<AgentMessage>) {
        let origin = (!messages.is_empty()).then(|| RoundOrigin::Whatsapp { messages: messages.clone() });
        match self.run_host(trigger, since, origin).await {
            Ok(_) => release_messages(&self.shared),
            Err(error) => {
                tracing::warn!(code = error.code, detail = ?error.detail, "rodada do Assistente não gravada");
                // Sem registro, nada garante que a rodada viu o lote: ele volta para a próxima tentativa.
                put_back(&self.shared, messages);
                self.fail_running().await;
                self.sleep(RETRY_AFTER_FAILURE).await;
            }
        }
    }

    /// A rodada das conversas vigiadas do WhatsApp pessoal. Elas saem da fila antes: se o servidor cair no meio, quem as
    /// cobre é a próxima agendada, e o mesmo aviso não sai duas vezes. `true` = terminou `done`.
    async fn run_personal(&self, chats: Vec<WatchedChat>) -> bool {
        self.personal_store(chats.clone(), Store::take_personal).await;
        let origin = RoundOrigin::PersonalWhatsapp { chats: chats.clone() };
        match self.run_host(RoundTrigger::Manual, None, Some(origin)).await {
            Ok(round) => round.status == RoundStatus::Done,
            Err(error) => {
                tracing::warn!(code = error.code, detail = ?error.detail, "rodada dos contatos vigiados do Assistente não gravada");
                self.fail_running().await;
                self.personal_store(chats, Store::requeue_personal).await;
                false
            }
        }
    }

    async fn personal_store(&self, chats: Vec<WatchedChat>, run: fn(&Store, &[WatchedChat]) -> Result<(), Error>) {
        let store = self.store.clone();
        let written = tokio::task::spawn_blocking(move || run(&store, &chats)).await;
        if let Err(error) = written.map_err(|_| Error::unavailable()).flatten() {
            tracing::warn!(code = error.code, detail = ?error.detail, "fila dos contatos vigiados do WhatsApp pessoal não gravada");
        }
    }

    async fn drop_personal(&self) {
        let store = self.store.clone();
        let dropped = tokio::task::spawn_blocking(move || store.drop_personal()).await;
        if let Err(error) = dropped.map_err(|_| Error::unavailable()).flatten() {
            tracing::warn!(code = error.code, detail = ?error.detail, "contatos vigiados do WhatsApp pessoal seguem gravados com o Assistente desligado");
        }
    }

    async fn run_host(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>, origin: Option<RoundOrigin>) -> Result<Round, Error> {
        let host = self.host.clone();
        // Tarefa própria: um pânico no Host derruba só a rodada, não o despachante.
        match tokio::spawn(async move { host.run_round(trigger, since, origin).await }).await {
            Ok(result) => result,
            Err(_) => {
                tracing::warn!(code = "assistant_round_panicked", "rodada do Assistente interrompida");
                Err(Error::unavailable())
            }
        }
    }

    /// A rodada de uma sessão acompanhada. A que não termina `done` volta à fila com a pausa dela, sem segurar as outras.
    async fn run_followup(&self, follow: FollowUp) {
        if !self.host.followup_waiting(&follow).await {
            return;
        }
        let origin = RoundOrigin::SessionFollowUp {
            followup: follow.id.clone(),
            session: follow.target(),
            event: follow.event.unwrap_or(FollowUpEvent::Unknown),
        };
        let result = self.run_host(RoundTrigger::Manual, None, Some(origin)).await;
        if let Err(error) = &result {
            tracing::warn!(code = error.code, detail = ?error.detail, "rodada de acompanhamento do Assistente não gravada");
            self.fail_running().await;
        }
        let (store, now) = (self.store.clone(), self.host.now());
        let settled = tokio::task::spawn_blocking(move || {
            // A que falhou depois de falar com o dono já o atendeu: repetir mandaria a mesma mensagem.
            let done = match &result {
                Ok(round) => round.status == RoundStatus::Done || store.round_told_owner(&round.id)?,
                Err(_) => false,
            };
            store.settle_followup(&follow, done, now)
        })
        .await;
        if let Err(error) = settled.map_err(|_| Error::unavailable()).flatten() {
            tracing::warn!(code = error.code, detail = ?error.detail, "fim do acompanhamento da sessão não gravado");
            // Ainda na fila: sem a pausa, a mesma rodada recomeçaria na hora.
            self.sleep(RETRY_AFTER_FAILURE).await;
        }
    }

    async fn drop_followups(&self) {
        let (store, now) = (self.store.clone(), self.host.now());
        let dropped = tokio::task::spawn_blocking(move || store.drop_followups(now)).await;
        if let Err(error) = dropped.map_err(|_| Error::unavailable()).flatten() {
            tracing::warn!(code = error.code, detail = ?error.detail, "sessões acompanhadas seguem gravadas com o Assistente desligado");
        }
    }

    async fn read(&self) -> Result<Seen, Error> {
        let (store, now) = (self.store.clone(), self.host.now());
        tokio::task::spawn_blocking(move || {
            Ok(Seen {
                settings: store.settings()?,
                last: store.last_news_round()?,
                last_scheduled: store.last_scheduled_round()?,
                followup: store.next_followup(now)?,
                personal: store.queued_personal()?,
            })
        })
            .await
            .map_err(|_| Error::unavailable())?
    }

    /// A rodada que caiu (pânico, fim não gravado) não fica `running` para sempre.
    async fn fail_running(&self) {
        let (store, now) = (self.store.clone(), self.host.now());
        match tokio::task::spawn_blocking(move || store.fail_running(now)).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::warn!(code = error.code, detail = ?error.detail, "rodada do Assistente ficou running"),
            Err(_) => tracing::warn!(code = "assistant_unavailable", "rodada do Assistente ficou running"),
        }
    }

    async fn sleep(&self, wait: Duration) {
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = self.shared.wake.notified() => {}
        }
    }
}
