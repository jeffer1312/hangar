//! Qual conta Claude recebe sessão nova: a prioridade pela folga e pela hora em que a semana vira.
//! Sem `hangar-core`: o app nativo usa este crate para mostrar a conta que o servidor vai escolher.
use serde_json::Value;

/// Uso da janela mais cheia a partir do qual a conta não recebe sessão nova.
pub const QUOTA_LIMIT: f64 = 95.0;
const WEEK_H: f64 = 168.0;

/// Ordem de preferência de uma conta para sessão nova; a maior vence. Abaixo de `QUOTA_LIMIT` vale a
/// folga da semana por hora até ela virar: a folga que vira logo se perde se ninguém a usar. Acima, só a folga.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Priority { below_limit: bool, value: f64 }

impl Priority {
    /// Sem reset semanal conhecido: a folga, como se a semana virasse daqui a sete dias.
    pub fn from_usage(usage: f64) -> Self { Self::new(usage, 100.0 - usage, WEEK_H) }

    fn new(usage: f64, room: f64, hours: f64) -> Self {
        let below_limit = usage < QUOTA_LIMIT;
        Self { below_limit, value: if below_limit { room / hours } else { 100.0 - usage } }
    }
}

/// Uma janela de cota já lida: `rotulo` (`5h`, `7d`), uso, reset e se é a de um modelo só.
#[derive(Clone, Copy, Debug)]
pub struct Window<'a> { pub label: &'a str, pub pct: f64, pub reset_ts: Option<f64>, pub by_model: bool }

/// As janelas gerais com o uso de agora: a que já virou recomeçou do zero.
fn general<'a>(windows: &'a [Window<'a>], now: f64) -> impl Iterator<Item = (&'a Window<'a>, f64)> {
    windows.iter().filter(|w| !w.by_model && w.pct.is_finite())
        .map(move |w| (w, if w.reset_ts.is_some_and(|reset| reset <= now) { 0.0 } else { w.pct }))
}

/// O uso da conta: a janela geral mais cheia; `None` sem janela geral.
pub fn usage(windows: &[Window], now: f64) -> Option<f64> {
    general(windows, now).map(|(_, pct)| pct).reduce(f64::max)
}

/// A prioridade pelas janelas gerais; `None` sem janela geral.
pub fn priority(windows: &[Window], now: f64) -> Option<Priority> {
    let usage = usage(windows, now)?;
    Some(match general(windows, now).find(|(w, _)| w.label == "7d") {
        Some((week, pct)) => {
            let hours = week.reset_ts.filter(|reset| *reset > now)
                .map_or(WEEK_H, |reset| ((reset - now) / 3600.0).clamp(1.0, WEEK_H));
            Priority::new(usage, 100.0 - pct, hours)
        }
        None => Priority::from_usage(usage),
    })
}

/// As `janelas` de uma linha de `/api/cotas`.
fn windows(values: &[Value]) -> Vec<Window<'_>> {
    values.iter().filter_map(|w| Some(Window {
        label: w["rotulo"].as_str().unwrap_or_default(),
        pct: w["pct"].as_f64()?,
        reset_ts: w["reset_ts"].as_f64(),
        by_model: w["por_modelo"] == true,
    })).collect()
}

/// `usage` sobre as `janelas` de `/api/cotas`.
pub fn general_usage(values: &[Value], now: f64) -> Option<f64> { usage(&windows(values), now) }

/// `priority` sobre as `janelas` de `/api/cotas`.
pub fn claude_priority(values: &[Value], now: f64) -> Option<Priority> { priority(&windows(values), now) }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: f64 = 1_000_000.0;
    const HOUR: f64 = 3600.0;

    fn reading(five: f64, week: f64, week_reset_h: Option<f64>) -> Vec<Value> {
        vec![json!({"rotulo": "5h", "pct": five, "reset_ts": NOW + HOUR}),
            json!({"rotulo": "7d", "pct": week, "reset_ts": week_reset_h.map(|h| NOW + h * HOUR)})]
    }

    #[test]
    fn the_week_that_resets_soon_wins_over_more_room() {
        let soon = claude_priority(&reading(10.0, 70.0, Some(9.0)), NOW).unwrap();
        let later = claude_priority(&reading(10.0, 40.0, Some(72.0)), NOW).unwrap();
        assert!(soon > later, "30% que viram em 9 h valem mais que 60% em 3 dias");
    }

    #[test]
    fn an_account_at_the_limit_comes_after_any_below_it() {
        let five_full = claude_priority(&reading(96.0, 10.0, Some(1.0)), NOW).unwrap();
        let week_full = claude_priority(&reading(10.0, 97.0, Some(1.0)), NOW).unwrap();
        let roomy = claude_priority(&reading(90.0, 90.0, Some(160.0)), NOW).unwrap();
        assert!(roomy > five_full && roomy > week_full);
        assert!(five_full > week_full, "acima do limite vale só a folga");
    }

    #[test]
    fn a_week_already_reset_or_unknown_counts_as_a_full_week() {
        let reset = claude_priority(&reading(0.0, 80.0, Some(-2.0)), NOW).unwrap();
        assert_eq!(reset, Priority::from_usage(0.0), "virou: uso zero e sete dias pela frente");
        let unknown = claude_priority(&reading(20.0, 40.0, None), NOW).unwrap();
        assert_eq!(unknown, Priority::new(40.0, 60.0, WEEK_H));
        let no_week = claude_priority(&[json!({"rotulo": "5h", "pct": 30.0})], NOW).unwrap();
        assert_eq!(no_week, Priority::from_usage(30.0));
    }

    #[test]
    fn a_model_window_does_not_count_and_no_window_is_none() {
        let mut list = reading(10.0, 40.0, Some(24.0));
        list.push(json!({"rotulo": "7d opus", "pct": 100.0, "por_modelo": true}));
        assert_eq!(claude_priority(&list, NOW), claude_priority(&reading(10.0, 40.0, Some(24.0)), NOW));
        assert_eq!(claude_priority(&[], NOW), None);
    }
}
