//! Relógio injetado: todo prazo e toda espera do crate passam por ele.

use std::future::Future;
use std::time::Duration;

use futures_util::future::BoxFuture;

pub trait Clock: Send + Sync {
    /// Milissegundos desde a época Unix.
    fn now_ms(&self) -> u64;
    fn sleep(&self, d: Duration) -> BoxFuture<'_, ()>;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
    }
    fn sleep(&self, d: Duration) -> BoxFuture<'_, ()> {
        Box::pin(tokio::time::sleep(d))
    }
}

/// Espera o trabalho até o prazo do relógio injetado; estourou, `None`.
pub(crate) async fn within<T>(clock: &dyn Clock, limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        biased;
        out = work => Some(out),
        () = clock.sleep(limit) => None,
    }
}

/// Relógio dos testes: só anda quando o teste chama `advance`, e cada `sleep` acorda quando o
/// relógio passa do prazo dele.
#[cfg(test)]
pub struct FakeClock {
    inner: std::sync::Mutex<Fake>,
}

#[cfg(test)]
struct Fake {
    now_ms: u64,
    waiting: Vec<(u64, tokio::sync::oneshot::Sender<()>)>,
}

#[cfg(test)]
impl FakeClock {
    pub fn new(start_ms: u64) -> Self {
        Self { inner: std::sync::Mutex::new(Fake { now_ms: start_ms, waiting: Vec::new() }) }
    }
    /// Quantos `sleep` esperam o relógio andar: o teste avança só depois de ver o laço dormindo.
    /// Espera cujo futuro já foi largado não conta.
    pub fn sleepers(&self) -> usize {
        crate::lock(&self.inner).waiting.iter().filter(|(_, wake)| !wake.is_closed()).count()
    }
    /// O prazo mais próximo entre as esperas vivas: o teste vê em que cadência o laço dorme.
    pub fn next_deadline_ms(&self) -> Option<u64> {
        crate::lock(&self.inner).waiting.iter().filter(|(_, wake)| !wake.is_closed()).map(|(deadline, _)| *deadline).min()
    }
    pub fn advance(&self, d: Duration) {
        let mut fake = crate::lock(&self.inner);
        fake.now_ms += d.as_millis() as u64;
        let now = fake.now_ms;
        fake.waiting.retain(|(_, wake)| !wake.is_closed());
        let (due, pending) = std::mem::take(&mut fake.waiting).into_iter().partition(|(deadline, _)| *deadline <= now);
        fake.waiting = pending;
        drop(fake);
        for (_, wake) in due {
            let _ = wake.send(());
        }
    }
}

#[cfg(test)]
impl Clock for FakeClock {
    fn now_ms(&self) -> u64 {
        crate::lock(&self.inner).now_ms
    }
    /// Registra o prazo já na chamada, não no primeiro poll: `sleepers` vê a espera assim que ela existe.
    fn sleep(&self, d: Duration) -> BoxFuture<'_, ()> {
        if d.is_zero() {
            return Box::pin(std::future::ready(()));
        }
        let (wake, woken) = tokio::sync::oneshot::channel();
        let mut fake = crate::lock(&self.inner);
        fake.waiting.retain(|(_, wake)| !wake.is_closed());
        let deadline = fake.now_ms + d.as_millis() as u64;
        fake.waiting.push((deadline, wake));
        Box::pin(async move {
            let _ = woken.await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::{Context, Poll, Waker};

    #[tokio::test(start_paused = true)]
    async fn clock_fake_sleep_ends_only_when_advanced() {
        let clock = FakeClock::new(1_000);
        let mut cx = Context::from_waker(Waker::noop());
        let mut nap = clock.sleep(Duration::from_secs(5));
        assert!(nap.as_mut().poll(&mut cx).is_pending());
        assert_eq!(clock.sleepers(), 1);

        clock.advance(Duration::from_millis(4_999));
        assert!(nap.as_mut().poll(&mut cx).is_pending(), "acordou antes do prazo");
        assert_eq!(clock.now_ms(), 5_999);

        clock.advance(Duration::from_millis(1));
        assert_eq!(nap.as_mut().poll(&mut cx), Poll::Ready(()));
        assert_eq!(clock.now_ms(), 6_000);
        assert_eq!(clock.sleepers(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn clock_fake_dropped_sleep_is_not_counted() {
        let clock = FakeClock::new(0);
        let abandoned = clock.sleep(Duration::from_secs(120));
        drop(abandoned);
        assert_eq!(clock.sleepers(), 0);

        let _alive = clock.sleep(Duration::from_secs(120));
        assert_eq!(clock.sleepers(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn clock_within_gives_up_when_the_fake_clock_passes_the_limit() {
        let clock = FakeClock::new(0);
        let mut cx = Context::from_waker(Waker::noop());
        let mut stuck = std::pin::pin!(within(&clock, Duration::from_secs(2), std::future::pending::<()>()));
        assert!(stuck.as_mut().poll(&mut cx).is_pending());

        clock.advance(Duration::from_secs(2));
        assert_eq!(stuck.as_mut().poll(&mut cx), Poll::Ready(None));

        let mut quick = std::pin::pin!(within(&clock, Duration::from_secs(2), std::future::ready(7)));
        assert_eq!(quick.as_mut().poll(&mut cx), Poll::Ready(Some(7)));
    }
}
