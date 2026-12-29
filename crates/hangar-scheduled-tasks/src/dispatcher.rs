use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::sync::mpsc;
use tokio::task::{Id, JoinSet};

use crate::schedule::parse_instant;
use crate::{Attempt, Engine, Error, Outcome, Status};

/// Teto do sono sem ler o banco: o relógio do sistema pode saltar (suspensão, NTP) sem o tokio ver.
const MAX_SLEEP: Duration = Duration::from_secs(60);
/// Leitura ou reserva que falhou no disco tenta de novo depois disto.
const RETRY_READ: chrono::Duration = chrono::Duration::seconds(5);

#[derive(Clone)]
pub struct DispatchHandle {
    engine: Arc<Engine>,
    sender: mpsc::Sender<Attempt>,
    automatic: Arc<AtomicBool>,
}
impl DispatchHandle {
    /// Se as tarefas rodam sozinhas na hora marcada.
    pub fn automatic(&self) -> bool {
        self.automatic.load(Ordering::SeqCst)
    }
    /// A escolha do dono pode só se ler depois de o despachante nascer; ligar executa o que já venceu.
    pub fn set_automatic(&self, automatic: bool) {
        self.automatic.store(automatic, Ordering::SeqCst);
        self.engine.changed.notify_one();
    }
    pub async fn run_now(&self, id: &str) -> Result<(), Error> {
        let permit = self.sender.try_reserve().map_err(|_| Error::unavailable())?;
        let attempt = self.engine.reserve(id, true).await?;
        permit.send(attempt);
        Ok(())
    }
}

pub struct Dispatcher {
    engine: Arc<Engine>,
    automatic: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Attempt>,
}
impl Dispatcher {
    pub fn new(engine: Arc<Engine>, automatic: bool) -> (DispatchHandle, Self) {
        let (sender, receiver) = mpsc::channel(256);
        let automatic = Arc::new(AtomicBool::new(automatic));
        (DispatchHandle { engine: engine.clone(), sender, automatic: automatic.clone() }, Self { engine, automatic, receiver })
    }
    /// Lê o banco só quando a lista mudou ou chegou a hora; entre uma coisa e outra, dorme.
    pub async fn run(mut self) {
        let mut children = JoinSet::new();
        let mut attempts = HashMap::new();
        let mut due: Option<DateTime<Utc>> = None;
        let mut stale = true;
        loop {
            let automatic = self.automatic.load(Ordering::SeqCst);
            if automatic && stale {
                stale = false;
                due = self.sweep(&mut children, &mut attempts).await;
            }
            let wait = due.map_or(MAX_SLEEP, |at| (at - self.engine.now()).to_std().unwrap_or(Duration::ZERO).min(MAX_SLEEP));
            tokio::select! {
                attempt = self.receiver.recv() => match attempt {
                    Some(attempt) => self.spawn(&mut children, &mut attempts, attempt),
                    None => break,
                },
                () = self.engine.changed.notified() => stale = true,
                () = tokio::time::sleep(wait), if automatic => {
                    stale = due.is_some_and(|at| at <= self.engine.now());
                }
                result = children.join_next_with_id(), if !children.is_empty() => match result {
                    Some(Ok((id, ()))) => { attempts.remove(&id); }
                    Some(Err(error)) => {
                        tracing::warn!(code = "scheduled_dispatch_interrupted", "envio agendado interrompido; tentativa marcada como incerta");
                        if let Some(attempt) = attempts.remove(&error.id()) { self.interrupted(&attempt); }
                    }
                    None => {}
                },
            }
        }
    }
    /// Reserva o que venceu e devolve a próxima hora a acordar.
    async fn sweep(&self, children: &mut JoinSet<()>, attempts: &mut HashMap<Id, Attempt>) -> Option<DateTime<Utc>> {
        let now = self.engine.now();
        let tasks = match self.engine.list().await {
            Ok(tasks) => tasks,
            Err(error) => {
                tracing::warn!(code = error.code, "leitura das tarefas agendadas indisponível");
                return Some(now + RETRY_READ);
            }
        };
        let mut next: Option<DateTime<Utc>> = None;
        let mut sooner = |at: DateTime<Utc>| next = Some(next.map_or(at, |next| next.min(at)));
        // A tarefa em envio volta à conta quando o resultado é gravado, que acorda o despachante.
        for task in tasks.into_iter().filter(|task| task.input.enabled && task.last_status != Status::Dispatching) {
            let Some(at) = task.next_run_at.as_deref().and_then(|at| parse_instant(at).ok()) else { continue };
            if at > now {
                sooner(at);
                continue;
            }
            match self.engine.reserve(&task.id, false).await {
                Ok(attempt) => self.spawn(children, attempts, attempt),
                Err(error) if error.status == 409 || error.status == 404 => {}
                Err(error) => {
                    tracing::warn!(code = error.code, "reserva da tarefa agendada indisponível");
                    sooner(now + RETRY_READ);
                }
            }
        }
        next
    }
    fn spawn(&self, children: &mut JoinSet<()>, attempts: &mut HashMap<Id, Attempt>, attempt: Attempt) {
        let engine = self.engine.clone();
        let child = attempt.clone();
        let id = children
            .spawn(async move {
                engine.dispatch(child).await;
            })
            .id();
        attempts.insert(id, attempt);
    }
    /// O envio parou no meio (pânico do host): sem prova de entrega, a reserva sai como incerta.
    fn interrupted(&self, attempt: &Attempt) {
        let outcome = Outcome {
            status: Status::Uncertain,
            error: Some("O envio foi interrompido. Confira a conversa antes de repetir.".into()),
            session: None,
            disable: false,
            conversation: None,
        };
        let engine = self.engine.clone();
        let attempt = attempt.clone();
        tokio::spawn(async move {
            engine.finish(&attempt, outcome).await;
        });
    }
}
