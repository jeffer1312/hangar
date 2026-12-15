//! O laço das rodadas: uma por vez, nos horários, no `catchup` e quando o dono pede.
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use hangar_api::assistant::{Round, RoundTrigger, Settings};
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
    fn run_round(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>) -> HostFuture<'_, Result<Round, Error>>;
}

struct Shared {
    wake: Notify,
    /// Pedido do dono ou do `POST /run` à espera; vários viram um.
    pending: Mutex<Option<RoundTrigger>>,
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
        let mut pending = self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if *pending != Some(RoundTrigger::Owner) {
            *pending = Some(trigger);
        }
        drop(pending);
        self.shared.wake.notify_one();
    }
}

pub struct Dispatcher {
    store: Arc<Store>,
    host: Arc<dyn Host>,
    shared: Arc<Shared>,
}

enum Step {
    Run(RoundTrigger, Option<DateTime<Utc>>),
    Sleep(Duration),
}

impl Dispatcher {
    pub fn new(store: Arc<Store>, host: Arc<dyn Host>) -> (DispatchHandle, Self) {
        let shared = Arc::new(Shared { wake: Notify::new(), pending: Mutex::new(None) });
        (DispatchHandle { shared: shared.clone() }, Self { store, host, shared })
    }

    pub async fn run(self) {
        loop {
            let step = match self.read().await {
                Ok((settings, last)) => self.step(&settings, last.as_ref()),
                Err(error) => {
                    tracing::warn!(code = error.code, "configuração do Assistente ilegível; o despachante tenta de novo");
                    Step::Sleep(MAX_SLEEP)
                }
            };
            match step {
                Step::Run(trigger, since) => {
                    if let Err(error) = self.host.run_round(trigger, since).await {
                        tracing::warn!(code = error.code, "rodada do Assistente não gravada");
                        self.sleep(RETRY_AFTER_FAILURE).await;
                    }
                }
                Step::Sleep(wait) => self.sleep(wait).await,
            }
        }
    }

    fn step(&self, settings: &Settings, last: Option<&Round>) -> Step {
        let requested = self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner).take();
        if !settings.enabled {
            // Desligado: o pedido feito antes não roda quando religar.
            return Step::Sleep(MAX_SLEEP);
        }
        if let Some(trigger) = requested {
            return Step::Run(trigger, last.and_then(round_end));
        }
        let now = self.host.now();
        match next_round(settings, last, now, &self.host.timezone()) {
            Some(Next::Now { trigger, since }) => Step::Run(trigger, since),
            Some(Next::At(at)) => Step::Sleep((at - now).to_std().unwrap_or(Duration::ZERO).min(MAX_SLEEP)),
            None => Step::Sleep(MAX_SLEEP),
        }
    }

    async fn read(&self) -> Result<(Settings, Option<Round>), Error> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || Ok((store.settings()?, store.last_round()?)))
            .await
            .map_err(|_| Error::unavailable())?
    }

    async fn sleep(&self, wait: Duration) {
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = self.shared.wake.notified() => {}
        }
    }
}
