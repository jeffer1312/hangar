//! O ouvinte da fila do agente: mantém `GET /eventos` aberto só para acordar e, a cada evento e a
//! cada conexão nova, relê `/agente/pendentes` desde o começo e entrega cada pedido uma vez só.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::future::BoxFuture;
use tokio::sync::{Notify, broadcast, mpsc};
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

/// A espera antes de tentar de novo; o teste troca pelo relógio dele.
pub type Pause = Arc<dyn Fn(Duration) -> BoxFuture<'static, ()> + Send + Sync>;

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
            pause: Arc::new(|duration| Box::pin(tokio::time::sleep(duration))),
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
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl ZapListener {
    /// Sobe o ouvinte do zap de `client` com o `gateway` desta vida do servidor. Os pedidos chegam
    /// pelo canal devolvido, cada um uma vez só enquanto continuar pendente.
    pub fn spawn(client: ZapClient, gateway: String, options: ListenerOptions) -> (Self, mpsc::Receiver<AgentRequest>) {
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        let (redeliver, redelivered) = mpsc::unbounded_channel();
        let (requests, received) = mpsc::channel(REQUEST_BUFFER);
        let wake = Wake::default();
        let reader = Reader {
            client: client.clone(),
            gateway: gateway.clone(),
            name: options.agent_name,
            wake: wake.clone(),
            redelivered,
            requests,
            backoff: options.backoff,
            pause: Arc::clone(&options.pause),
        };
        let watcher = Watcher { client, wake, events: events.clone(), backoff: options.backoff, pause: options.pause };
        let tasks = vec![tokio::spawn(reader.run()), tokio::spawn(watcher.run())];
        (Self { gateway, events, redeliver, tasks: Mutex::new(tasks) }, received)
    }

    pub fn gateway(&self) -> &str {
        &self.gateway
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

/// O sinal de reler a fila. `reconnected` pede também o `/agente/iniciar`: o zap pode ter
/// reiniciado.
#[derive(Clone, Default)]
struct Wake {
    notify: Arc<Notify>,
    reconnected: Arc<AtomicBool>,
}

impl Wake {
    fn event(&self) {
        self.notify.notify_one();
    }

    fn connected(&self) {
        self.reconnected.store(true, Ordering::SeqCst);
        self.notify.notify_one();
    }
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
                    self.wake.connected();
                    loop {
                        match tokio::time::timeout(IDLE_LIMIT, stream.next()).await {
                            Ok(Some(Ok(event))) => {
                                // Sem assinante, o evento só acorda.
                                let _ = self.events.send(event);
                                self.wake.event();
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
}

impl Reader {
    async fn run(mut self) {
        let mut delivered = HashSet::new();
        let mut started = false;
        let mut delays = Delays::new(self.backoff);
        let mut retry: Option<Duration> = None;
        loop {
            let pause = Arc::clone(&self.pause);
            let retried = async move {
                match retry {
                    Some(delay) => pause(delay).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = self.wake.notify.notified() => {}
                Some(seq) = self.redelivered.recv() => { delivered.remove(&seq); }
                () = retried => {}
            }
            while let Ok(seq) = self.redelivered.try_recv() {
                delivered.remove(&seq);
            }
            if self.wake.reconnected.swap(false, Ordering::SeqCst) {
                started = false;
            }
            match self.read(&mut started, &mut delivered).await {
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

    /// Uma leitura inteira da fila, página por página. O que saiu da fila (assumido, concluído ou
    /// sem autorização) sai também da lista de entregues, para não crescer sem fim.
    async fn read(&self, started: &mut bool, delivered: &mut HashSet<i64>) -> Result<(), ZapError> {
        if !*started {
            self.client.start_agent(&self.gateway, &self.name).await?;
            *started = true;
        }
        let mut seen = HashSet::new();
        let mut after = 0;
        loop {
            let page = self.client.pending(after).await?;
            let full = page.len() >= PAGE_SIZE;
            let last = page.last().map(|request| request.seq);
            for request in page {
                seen.insert(request.seq);
                if delivered.insert(request.seq) {
                    // Sem quem receba, quem consome já parou.
                    let _ = self.requests.send(request).await;
                }
            }
            match last {
                Some(last) if full && last > after => after = last,
                _ => break,
            }
        }
        delivered.retain(|seq| seen.contains(seq));
        Ok(())
    }
}
