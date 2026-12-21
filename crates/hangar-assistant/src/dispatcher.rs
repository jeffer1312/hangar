//! O laço das rodadas: uma por vez, nos horários, no `catchup` e quando o dono pede.
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use hangar_api::assistant::{AgentMessage, Round, RoundOrigin, RoundTrigger, Settings};
use tokio::sync::Notify;

use crate::schedule::{Next, next_round, round_end};
use crate::{Error, Store};

/// Teto do sono: a suspensão do notebook move o relógio de parede sem o tokio ver.
const MAX_SLEEP: Duration = Duration::from_secs(60);
/// Espera depois de uma rodada que nem chegou a ser gravada, para o `catchup` não girar sem parar.
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(5 * 60);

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

enum Step {
    Run(RoundTrigger, Option<DateTime<Utc>>),
    /// Só as mensagens do WhatsApp à espera, numa rodada `manual`.
    Messages(Option<DateTime<Utc>>),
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
        loop {
            // O pedido sai antes da leitura: assim o descarte por "desligado" só usa configuração lida
            // depois dele, e o "liga e pede" do dono não se perde.
            let requested = self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner).take();
            let mut messages = take_messages(&self.shared);
            let step = match self.read().await {
                Ok((settings, last, last_scheduled)) => {
                    let missed = std::mem::take(&mut boot) && first_round_missing(&settings, last.as_ref());
                    let requested = requested.or(missed.then_some(RoundTrigger::Manual));
                    self.step(&settings, last.as_ref(), last_scheduled.as_ref(), requested, !messages.is_empty())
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
                Step::Off => {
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

    fn step(
        &self,
        settings: &Settings,
        last: Option<&Round>,
        last_scheduled: Option<&Round>,
        requested: Option<RoundTrigger>,
        has_messages: bool,
    ) -> Step {
        if !settings.active() {
            // Desligado (ou fora do Beta): o pedido feito antes não roda quando religar.
            return Step::Off;
        }
        if let Some(trigger) = requested {
            return Step::Run(trigger, since_floor(settings, last.and_then(round_end)));
        }
        let now = self.host.now();
        match next_round(settings, last_scheduled, now, &self.host.timezone()) {
            // O horário vencido leva o lote junto: mensagens seguidas não adiam a rodada agendada.
            Some(Next::Now { trigger, since }) => Step::Run(trigger, since_floor(settings, since)),
            _ if has_messages => Step::Messages(since_floor(settings, last.and_then(round_end))),
            Some(Next::At(at)) => Step::Sleep((at - now).to_std().unwrap_or(Duration::ZERO).min(MAX_SLEEP)),
            None => Step::Sleep(MAX_SLEEP),
        }
    }

    /// Roda a rodada com o lote `messages`; sem registro dela, o lote volta à fila.
    async fn run_batch(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>, messages: Vec<AgentMessage>) {
        let origin = (!messages.is_empty()).then(|| RoundOrigin::Whatsapp { messages: messages.clone() });
        let host = self.host.clone();
        // Tarefa própria: um pânico no Host derruba só a rodada, não o despachante.
        let result = match tokio::spawn(async move { host.run_round(trigger, since, origin).await }).await {
            Ok(result) => result,
            Err(_) => {
                tracing::warn!(code = "assistant_round_panicked", "rodada do Assistente interrompida");
                Err(Error::unavailable())
            }
        };
        match result {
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

    async fn read(&self) -> Result<(Settings, Option<Round>, Option<Round>), Error> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || {
            Ok((store.settings()?, store.last_round()?, store.last_scheduled_round()?))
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
