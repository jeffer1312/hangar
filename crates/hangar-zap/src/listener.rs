//! O ouvinte da fila do agente: mantém `GET /eventos` aberto só para acordar e, a cada evento que
//! pode mudar a fila e a cada conexão nova, relê `/agente/pendentes` desde o começo e entrega cada
//! pedido uma vez só.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::future::BoxFuture;
use tokio::sync::{Notify, broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use crate::client::{ZapClient, ZapError};
use crate::types::{AgentRequest, ZapEvent};

/// Tamanho da página de `/agente/pendentes` no zap.
const PAGE_SIZE: usize = 100;
/// O zap manda `: ping` a cada 25 s: sem nada por mais que isto, a conexão está morta.
const IDLE_LIMIT: Duration = Duration::from_secs(90);
/// Pedidos entregues e ainda não lidos por quem consome.
const REQUEST_BUFFER: usize = 256;
/// Eventos guardados para o assinante lento; os mais velhos se perdem, e o evento só acorda.
const EVENT_BUFFER: usize = 256;

/// Os pedidos já entregues, pelo `seq` e pelo id da mensagem: o zap dá o `seq` de mensagem apagada
/// à seguinte, e o banco recriado recomeça a contagem.
type Delivered = HashSet<(i64, String)>;

/// A espera antes de tentar de novo; o teste troca pelo relógio dele.
pub type Pause = Arc<dyn Fn(Duration) -> BoxFuture<'static, ()> + Send + Sync>;

/// A espera de verdade.
#[must_use]
pub fn real_pause() -> Pause {
    Arc::new(|duration| Box::pin(tokio::time::sleep(duration)))
}

/// Espera de reconexão: começa em `initial`, dobra a cada falha seguida e para em `max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    pub initial: Duration,
    pub max: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self { initial: Duration::from_millis(500), max: Duration::from_secs(30) }
    }
}

pub struct ListenerOptions {
    /// O nome do agente nas estatísticas de envio do zap.
    pub agent_name: String,
    pub backoff: Backoff,
    pub pause: Pause,
}

impl Default for ListenerOptions {
    fn default() -> Self {
        Self {
            agent_name: "Hangar".to_owned(),
            backoff: Backoff::default(),
            pause: real_pause(),
        }
    }
}

/// Um gateway novo, para uma vida do servidor do Hangar.
pub fn new_gateway() -> String {
    format!("hangar-{}", hangar_core::ids::random_hex(8))
}

/// O ouvinte rodando. Soltar ou [`ZapListener::stop`] encerra as tarefas.
pub struct ZapListener {
    gateway: String,
    events: broadcast::Sender<ZapEvent>,
    redeliver: mpsc::UnboundedSender<i64>,
    queue_error: QueueError,
    starts: watch::Receiver<u64>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

type QueueError = Arc<Mutex<Option<String>>>;

impl ZapListener {
    /// Sobe o ouvinte do zap de `client` com o `gateway` desta vida do servidor. Os pedidos chegam
    /// pelo canal devolvido, cada um uma vez só enquanto continuar pendente.
    pub fn spawn(client: ZapClient, gateway: String, options: ListenerOptions) -> (Self, mpsc::Receiver<AgentRequest>) {
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        let (redeliver, redelivered) = mpsc::unbounded_channel();
        let (requests, received) = mpsc::channel(REQUEST_BUFFER);
        let wake = Wake::default();
        let queue_error = QueueError::default();
        let (started, starts) = watch::channel(0);
        let reader = Reader {
            client: client.clone(),
            gateway: gateway.clone(),
            name: options.agent_name,
            wake: wake.clone(),
            redelivered,
            requests,
            backoff: options.backoff,
            pause: Arc::clone(&options.pause),
            error: Arc::clone(&queue_error),
            started,
        };
        let watcher = Watcher { client, wake, events: events.clone(), backoff: options.backoff, pause: options.pause };
        let tasks = vec![tokio::spawn(reader.run()), tokio::spawn(watcher.run())];
        (Self { gateway, events, redeliver, queue_error, starts, tasks: Mutex::new(tasks) }, received)
    }

    pub fn gateway(&self) -> &str {
        &self.gateway
    }

    /// O último erro ao ler a fila do agente (a conta não é de agente, `conta.toml` inválido, zap
    /// fora); `None` depois de uma leitura que deu certo.
    pub fn queue_error(&self) -> Option<String> {
        self.queue_error.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Quantos `/agente/iniciar` o zap aceitou; muda a cada um. Depois de um, o zap pode ter marcado
    /// como incerto o que outro gateway deixou em execução.
    pub fn starts(&self) -> watch::Receiver<u64> {
        self.starts.clone()
    }

    /// Os eventos brutos do zap, tipados nos que o Hangar usa.
    pub fn subscribe(&self) -> broadcast::Receiver<ZapEvent> {
        self.events.subscribe()
    }

    /// Entrega de novo o pedido `seq` na próxima leitura, se ele continuar pendente (a rodada que o
    /// atenderia falhou antes de assumi-lo).
    pub fn redeliver(&self, seq: i64) {
        // Sem quem receba, o ouvinte já parou.
        let _ = self.redeliver.send(seq);
    }

    /// Para as duas tarefas e espera que terminem.
    pub async fn stop(&self) {
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap_or_else(PoisonError::into_inner));
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            // O fim por `abort` é o pedido.
            let _ = task.await;
        }
    }
}

impl Drop for ZapListener {
    fn drop(&mut self) {
        for task in self.tasks.get_mut().unwrap_or_else(PoisonError::into_inner).iter() {
            task.abort();
        }
    }
}

/// Os sinais de reler a fila. A conexão nova pede também o `/agente/iniciar`: o zap pode ter
/// reiniciado.
#[derive(Clone, Default)]
struct Wake {
    event: Arc<Notify>,
    connected: Arc<Notify>,
}

/// As esperas seguidas de uma sequência de falhas.
struct Delays {
    backoff: Backoff,
    next: Duration,
}

impl Delays {
    fn new(backoff: Backoff) -> Self {
        Self { backoff, next: backoff.initial }
    }

    fn next(&mut self) -> Duration {
        let current = self.next;
        self.next = current.saturating_mul(2).min(self.backoff.max);
        current
    }

    fn reset(&mut self) {
        self.next = self.backoff.initial;
    }
}

/// Mantém `GET /eventos` aberto, repassa os eventos e acorda o leitor da fila.
struct Watcher {
    client: ZapClient,
    wake: Wake,
    events: broadcast::Sender<ZapEvent>,
    backoff: Backoff,
    pause: Pause,
}

impl Watcher {
    async fn run(self) {
        let mut delays = Delays::new(self.backoff);
        let mut failing = false;
        loop {
            match self.client.events().await {
                Ok(mut stream) => {
                    delays.reset();
                    failing = false;
                    // O que chegou com a conexão fora só aparece relendo a fila.
                    self.wake.connected.notify_one();
                    loop {
                        match tokio::time::timeout(IDLE_LIMIT, stream.next()).await {
                            Ok(Some(Ok(event))) => {
                                // Sem assinante, o evento só acorda.
                                if changes_queue(&event) {
                                    self.wake.event.notify_one();
                                }
                                let _ = self.events.send(event);
                            }
                            Ok(Some(Err(error))) => {
                                tracing::warn!("eventos do zap interrompidos: {error}");
                                break;
                            }
                            Ok(None) => break,
                            Err(_) => {
                                tracing::warn!("eventos do zap parados há {} s; reconectando", IDLE_LIMIT.as_secs());
                                break;
                            }
                        }
                    }
                }
                Err(error) if failing => tracing::debug!("eventos do zap ainda indisponíveis: {error}"),
                Err(error) => {
                    tracing::warn!("eventos do zap indisponíveis: {error}");
                    failing = true;
                }
            }
            (self.pause)(delays.next()).await;
        }
    }
}

/// Relê `/agente/pendentes` desde o começo a cada acordar e entrega o que ainda não entregou.
struct Reader {
    client: ZapClient,
    gateway: String,
    name: String,
    wake: Wake,
    redelivered: mpsc::UnboundedReceiver<i64>,
    requests: mpsc::Sender<AgentRequest>,
    backoff: Backoff,
    pause: Pause,
    error: QueueError,
    started: watch::Sender<u64>,
}

impl Reader {
    async fn run(mut self) {
        let mut delivered = Delivered::new();
        let mut started = false;
        let mut delays = Delays::new(self.backoff);
        let mut retry: Option<Duration> = None;
        loop {
            self.wait(retry, &mut started, &mut delivered).await;
            while let Ok(seq) = self.redelivered.try_recv() {
                forget(&mut delivered, seq);
            }
            let result = self.read(&mut started, &mut delivered).await;
            *self.error.lock().unwrap_or_else(PoisonError::into_inner) = result.as_ref().err().map(ToString::to_string);
            match result {
                Ok(()) => {
                    retry = None;
                    delays.reset();
                }
                Err(error) => {
                    if retry.is_none() {
                        tracing::warn!("fila do agente no zap ilegível: {error}");
                    } else {
                        tracing::debug!("fila do agente no zap ainda ilegível: {error}");
                    }
                    retry = Some(delays.next());
                }
            }
        }
    }

    /// Espera o motivo da próxima leitura. Com a fila falhando, só a conexão nova encurta a espera
    /// de nova tentativa: evento e reentrega repetiriam na hora o erro que não passa sozinho (a conta
    /// que não é de agente, o `conta.toml` inválido).
    async fn wait(&mut self, retry: Option<Duration>, started: &mut bool, delivered: &mut Delivered) {
        let mut retried: BoxFuture<'static, ()> = match retry {
            Some(delay) => (self.pause)(delay),
            None => Box::pin(std::future::pending()),
        };
        loop {
            tokio::select! {
                () = self.wake.connected.notified() => {
                    *started = false;
                    return;
                }
                () = self.wake.event.notified(), if retry.is_none() => return,
                Some(seq) = self.redelivered.recv() => {
                    forget(delivered, seq);
                    if retry.is_none() {
                        return;
                    }
                }
                () = &mut retried => return,
            }
        }
    }

    /// Uma leitura inteira da fila, página por página. O que saiu da fila (assumido, concluído ou
    /// sem autorização) sai também da lista de entregues, para não crescer sem fim.
    async fn read(&self, started: &mut bool, delivered: &mut Delivered) -> Result<(), ZapError> {
        if !*started {
            self.client.start_agent(&self.gateway, &self.name).await?;
            *started = true;
            self.started.send_modify(|starts| *starts += 1);
        }
        let mut seen = HashSet::new();
        let mut after = 0;
        loop {
            let page = self.client.pending(after).await?;
            let full = page.len() >= PAGE_SIZE;
            let last = page.last().map(|request| request.seq);
            for request in page {
                let key = (request.seq, request.id.clone());
                seen.insert(key.clone());
                if delivered.insert(key) {
                    // Sem quem receba, quem consome já parou.
                    let _ = self.requests.send(request).await;
                }
            }
            match last {
                Some(last) if full && last > after => after = last,
                _ => break,
            }
        }
        delivered.retain(|key| seen.contains(key));
        Ok(())
    }
}

/// Só mensagem nova, conversa limpa ou apagada e o histórico recarregado mudam a fila; presença e
/// recibo chegam a toda hora e releriam tudo à toa.
fn changes_queue(event: &ZapEvent) -> bool {
    match event {
        ZapEvent::Message(_) => true,
        ZapEvent::Other(name) => matches!(name.as_str(), "mensagem" | "conversa" | "recarregar"),
        ZapEvent::Pairing(_) => false,
    }
}

fn forget(delivered: &mut Delivered, seq: i64) {
    delivered.retain(|(delivered_seq, _)| *delivered_seq != seq);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_events_that_can_change_the_queue_wake_the_reader() {
        let wakes = |name: &str, data: &str| changes_queue(&ZapEvent::parse(name, data));
        assert!(wakes("mensagem", r#"{"seq":1,"conversa":"5511999990011@s.whatsapp.net"}"#));
        assert!(wakes("mensagem", "payload que não se lê"), "a mensagem ilegível ainda acorda");
        assert!(wakes("conversa", r#"{"jid":""}"#));
        assert!(wakes("recarregar", "{}"));
        for name in ["presenca", "recibo", "pareamento", "antigas", "automacao", "politica", "anonimo", "abrir", "foco", "chamada"] {
            assert!(!wakes(name, "{}"), "{name}");
        }
    }
}
