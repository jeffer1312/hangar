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
        keep_request(&self.shared, trigger);
        self.shared.wake.notify_one();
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
    Sleep(Duration),
}

impl Dispatcher {
    pub fn new(store: Arc<Store>, host: Arc<dyn Host>) -> (DispatchHandle, Self) {
        let shared = Arc::new(Shared { wake: Notify::new(), pending: Mutex::new(None) });
        (DispatchHandle { shared: shared.clone() }, Self { store, host, shared })
    }

    pub async fn run(self) {
        // Só na primeira leitura: o pedido da primeira rodada que o ligar fez antes de o despachante existir.
        let mut boot = true;
        loop {
            // O pedido sai antes da leitura: assim o descarte por "desligado" só usa configuração lida
            // depois dele, e o "liga e pede" do dono não se perde.
            let requested = self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner).take();
            let step = match self.read().await {
                Ok((settings, last, last_scheduled)) => {
                    let missed = std::mem::take(&mut boot) && first_round_missing(&settings, last.as_ref());
                    let requested = requested.or(missed.then_some(RoundTrigger::Manual));
                    self.step(&settings, last.as_ref(), last_scheduled.as_ref(), requested)
                }
                Err(error) => {
                    if let Some(trigger) = requested {
                        keep_request(&self.shared, trigger);
                    }
                    tracing::warn!(code = error.code, detail = ?error.detail, "configuração do Assistente ilegível; o despachante tenta de novo");
                    Step::Sleep(MAX_SLEEP)
                }
            };
            match step {
                Step::Run(trigger, since) => {
                    let host = self.host.clone();
                    // Tarefa própria: um pânico no Host derruba só a rodada, não o despachante.
                    let result = match tokio::spawn(async move { host.run_round(trigger, since).await }).await {
                        Ok(result) => result,
                        Err(_) => {
                            tracing::warn!(code = "assistant_round_panicked", "rodada do Assistente interrompida");
                            Err(Error::unavailable())
                        }
                    };
                    if let Err(error) = result {
                        tracing::warn!(code = error.code, detail = ?error.detail, "rodada do Assistente não gravada");
                        self.fail_running().await;
                        self.sleep(RETRY_AFTER_FAILURE).await;
                    }
                }
                Step::Sleep(wait) => self.sleep(wait).await,
            }
        }
    }

    fn step(
        &self,
        settings: &Settings,
        last: Option<&Round>,
        last_scheduled: Option<&Round>,
        requested: Option<RoundTrigger>,
    ) -> Step {
        if !settings.active() {
            // Desligado (ou fora do Beta): o pedido feito antes não roda quando religar.
            return Step::Sleep(MAX_SLEEP);
        }
        if let Some(trigger) = requested {
            return Step::Run(trigger, since_floor(settings, last.and_then(round_end)));
        }
        let now = self.host.now();
        match next_round(settings, last_scheduled, now, &self.host.timezone()) {
            Some(Next::Now { trigger, since }) => Step::Run(trigger, since_floor(settings, since)),
            Some(Next::At(at)) => Step::Sleep((at - now).to_std().unwrap_or(Duration::ZERO).min(MAX_SLEEP)),
            None => Step::Sleep(MAX_SLEEP),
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
