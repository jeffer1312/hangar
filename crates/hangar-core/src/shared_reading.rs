//! Leitura cara do disco dividida entre quem a pede.
use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

const MAX_KEYS: usize = 64;

type Slot<V> = Arc<Mutex<Option<(Instant, V)>>>;

/// Uma leitura por chave de cada vez: quem chega durante ela espera e recebe a mesma resposta.
pub struct SharedReading<K, V>(Mutex<HashMap<K, Slot<V>>>);

impl<K, V> Default for SharedReading<K, V> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<K: Eq + Hash, V: Clone> SharedReading<K, V> {
    /// A resposta guardada há menos de `fresh` ou a de `read`. `None` é falha: não fica guardada.
    pub fn get(&self, key: K, fresh: Duration, read: impl FnOnce() -> Option<V>) -> Option<V> {
        let slot = {
            let mut slots = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if slots.len() >= MAX_KEYS && !slots.contains_key(&key) {
                slots.retain(|_, slot| Arc::strong_count(slot) > 1);
            }
            slots.entry(key).or_default().clone()
        };
        let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, value)) = &*slot
            && at.elapsed() < fresh
        {
            return Some(value.clone());
        }
        let at = Instant::now();
        let value = read()?;
        *slot = Some((at, value.clone()));
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };

    const HOUR: Duration = Duration::from_secs(3600);

    #[test]
    fn who_arrives_during_a_reading_gets_its_answer() {
        let readings = SharedReading::default();
        let count = AtomicUsize::new(0);
        let (started, wait_start) = mpsc::channel();
        let (release, wait_release) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                readings.get("casa", HOUR, move || {
                    started.send(()).unwrap();
                    wait_release.recv().unwrap();
                    Some(7)
                })
            });
            wait_start.recv().unwrap();
            let second = scope.spawn(|| {
                readings.get("casa", HOUR, || {
                    count.fetch_add(1, Ordering::Relaxed);
                    Some(8)
                })
            });
            // Outra chave não espera a leitura presa.
            assert_eq!(readings.get("trabalho", HOUR, || Some(9)), Some(9));
            release.send(()).unwrap();
            assert_eq!(first.join().unwrap(), Some(7));
            assert_eq!(second.join().unwrap(), Some(7));
        });
        assert_eq!(count.into_inner(), 0);
    }

    #[test]
    fn an_old_answer_or_a_failure_is_read_again() {
        let readings = SharedReading::default();
        assert_eq!(readings.get("casa", HOUR, || None), None);
        assert_eq!(readings.get("casa", HOUR, || Some(1)), Some(1));
        assert_eq!(readings.get("casa", HOUR, || Some(2)), Some(1));
        assert_eq!(readings.get("casa", Duration::ZERO, || Some(3)), Some(3));
    }
}
