//! Quando a manutenção ao fundo de uma conta Codex roda. Pura: idades e ocupação vêm de quem chama.
use std::time::Duration;

/// Intervalo entre as passadas.
pub const EVERY: Duration = Duration::from_secs(3600);
/// Menor intervalo entre passadas pedidas por aberturas.
pub const MIN_GAP: Duration = Duration::from_secs(600);
/// Conferência de catálogos que falhou só se repete depois disto.
const CATALOG_RETRY: Duration = Duration::from_secs(900);
/// Catálogo cuja cópia passou do prazo do Codex só é baixado de novo depois disto.
const CATALOG_PAUSE: Duration = Duration::from_secs(24 * 3600);
/// Conta sempre com turno em andamento não fica para sempre sem manutenção.
const MAX_DEFER: Duration = Duration::from_secs(6 * 3600);

/// `None` = nunca (ou marca ilegível, ou no futuro).
pub fn catalogs_due(upgraded: Option<Duration>, attempted: Option<Duration>) -> bool {
    upgraded.is_none_or(|age| age >= EVERY) && attempted.is_none_or(|age| age >= CATALOG_RETRY)
}

/// `failed` = há quanto tempo a cópia do catálogo passou do prazo; `None` = nunca.
pub fn catalog_paused(failed: Option<Duration>) -> bool {
    failed.is_some_and(|age| age < CATALOG_PAUSE)
}

/// `waiting` = há quanto tempo a conta espera por causa de turno em andamento.
pub fn defer(busy: bool, waiting: Duration) -> bool {
    busy && waiting < MAX_DEFER
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn minutes(value: u64) -> Duration {
        Duration::from_secs(value * 60)
    }

    #[test]
    fn catalogs_run_hourly_after_success_and_sooner_after_failure() {
        assert!(catalogs_due(None, None));
        assert!(!catalogs_due(Some(minutes(59)), None));
        assert!(catalogs_due(Some(minutes(60)), None));
        assert!(!catalogs_due(None, Some(minutes(14))));
        assert!(catalogs_due(None, Some(minutes(15))));
        assert!(!catalogs_due(Some(minutes(90)), Some(minutes(1))));
        assert!(!catalogs_due(Some(minutes(1)), Some(minutes(30))));
    }

    #[test]
    fn a_catalog_too_slow_to_copy_waits_a_day() {
        assert!(!catalog_paused(None));
        assert!(catalog_paused(Some(minutes(24 * 60 - 1))));
        assert!(!catalog_paused(Some(minutes(24 * 60))));
    }

    #[test]
    fn a_busy_account_waits_up_to_six_hours() {
        assert!(!defer(false, minutes(0)));
        assert!(defer(true, minutes(359)));
        assert!(!defer(true, minutes(360)));
    }
}
