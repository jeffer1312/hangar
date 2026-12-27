//! Qual conta Claude recebe sessão nova: a prioridade pela folga e pela hora em que a semana vira.
//! Sem `hangar-core`: o app nativo usa este crate para mostrar a conta que o servidor vai escolher.
use serde_json::Value;

/// Uso da janela mais cheia a partir do qual a conta não recebe sessão nova.
pub const QUOTA_LIMIT: f64 = 95.0;
/// Idade, em segundos, a partir da qual a leitura de cota guardada é velha.
pub const READING_TTL: f64 = 300.0;
const WEEK_H: f64 = 168.0;

/// Ordem de preferência de uma conta para sessão nova; a maior vence. Abaixo de `QUOTA_LIMIT` vale a
/// folga da semana por hora até ela virar: a folga que vira logo se perde se ninguém a usar. Acima, só a folga.
/// Abaixo do limite, a conta que o dono pôs em ordem vem antes das outras, e a Pro fica atrás de qualquer outra:
/// a janela de 5 h dela acaba com uma tarefa pesada.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Priority { below_limit: bool, pinned: u32, large_plan: bool, value: f64 }

impl Priority {
    /// Sem reset semanal conhecido: a folga, como se a semana virasse daqui a sete dias.
    pub fn from_usage(usage: f64) -> Self { Self::new(usage, 100.0 - usage, WEEK_H) }

    fn new(usage: f64, room: f64, hours: f64) -> Self {
        let below_limit = usage < QUOTA_LIMIT;
        Self { below_limit, pinned: 0, large_plan: true, value: if below_limit { room / hours } else { 100.0 - usage } }
    }

    /// A prioridade com o plano da conta: a Pro perde a vez só abaixo do limite.
    pub fn for_plan(self, plan: Option<&str>) -> Self {
        if is_small_plan(plan) { Self { large_plan: !self.below_limit, ..self } } else { self }
    }

    /// A prioridade com a posição da conta na ordem do dono (1 = primeira); no limite, a posição não conta.
    pub fn pinned_at(self, position: Option<u32>) -> Self {
        let pinned = position.filter(|_| self.below_limit).map_or(0, |position| u32::MAX - position);
        Self { pinned, ..self }
    }

    /// A conta está na ordem do dono e abaixo do limite.
    pub fn is_pinned(&self) -> bool { self.pinned > 0 }
}

/// A posição de uma linha de `/api/cotas` na ordem do dono (`pin`, 1 = primeira).
pub fn row_pin(row: &Value) -> Option<u32> { row["pin"].as_u64().and_then(|position| u32::try_from(position).ok()) }

/// O id da primeira conta de `provider` na ordem do dono com cota lida e abaixo do limite, fora as que `is_off` recusa,
/// conferidas na ordem e só até achar.
pub fn first_pinned<'a>(rows: &'a [Value], provider: &str, now: f64, is_off: impl Fn(&str) -> bool) -> Option<&'a str> {
    let mut pinned: Vec<(u32, &str)> = rows.iter().filter(|row| row["provedor"] == provider && row["estado"] == "lida")
        .filter(|row| row["janelas"].as_array().and_then(|windows| general_usage(windows, now)).is_some_and(|usage| usage < QUOTA_LIMIT))
        .filter_map(|row| Some((row_pin(row)?, row["id"].as_str()?))).collect();
    pinned.sort_unstable();
    pinned.into_iter().map(|(_, id)| id).find(|id| !is_off(id))
}

/// O `plano` de uma linha de `/api/cotas` (o `subscriptionType` da credencial) é o Pro.
pub fn is_small_plan(plan: Option<&str>) -> bool { plan == Some("pro") }

/// `is_small_plan` de uma linha de `/api/cotas`.
pub fn is_small_plan_row(row: &Value) -> bool { is_small_plan(row["plano"].as_str()) }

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

/// `priority` sobre as `janelas` de `/api/cotas`, sem olhar o plano.
pub fn claude_priority(values: &[Value], now: f64) -> Option<Priority> { priority(&windows(values), now) }

/// A prioridade de uma linha Claude de `/api/cotas`: as janelas, o plano e a ordem do dono.
pub fn claude_row_priority(row: &Value, now: f64) -> Option<Priority> {
    Some(claude_priority(row["janelas"].as_array()?, now)?.for_plan(row["plano"].as_str()).pinned_at(row_pin(row)))
}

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
    fn a_pro_account_comes_after_any_larger_plan_below_the_limit() {
        let pro = |five: f64, week: f64, reset_h: f64| {
            claude_row_priority(&json!({"janelas": reading(five, week, Some(reset_h)), "plano": "pro"}), NOW).unwrap()
        };
        let max = |five: f64, week: f64, reset_h: f64| {
            claude_row_priority(&json!({"janelas": reading(five, week, Some(reset_h)), "plano": "max"}), NOW).unwrap()
        };
        assert!(max(80.0, 90.0, 160.0) > pro(0.0, 10.0, 2.0), "a Pro com a semana quase toda livre ainda perde");
        assert!(pro(10.0, 10.0, 2.0) > max(96.0, 10.0, 2.0), "Max acima do limite não é opção melhor que a Pro");
        assert!(pro(96.0, 10.0, 2.0) > max(97.0, 10.0, 2.0), "acima do limite vale só a folga");
        let unknown = claude_row_priority(&json!({"janelas": reading(10.0, 40.0, Some(24.0))}), NOW);
        assert_eq!(unknown, claude_priority(&reading(10.0, 40.0, Some(24.0)), NOW), "sem plano lido, a conta conta como maior");
    }

    #[test]
    fn the_owner_order_wins_below_the_limit() {
        let row = |week: f64, reset_h: f64, plan: &str, pin: Value| {
            claude_row_priority(&json!({"janelas": reading(10.0, week, Some(reset_h)), "plano": plan, "pin": pin}), NOW).unwrap()
        };
        let automatic = row(10.0, 2.0, "max", Value::Null);
        let first = row(90.0, 160.0, "pro", json!(1));
        let second = row(10.0, 2.0, "max", json!(2));
        assert!(first > second && second > automatic, "a posição vence a folga e o plano");
        let full = row(96.0, 2.0, "max", json!(1));
        assert!(!full.is_pinned() && automatic > full, "a 95% ou mais a conta cede a vez");
        assert_eq!(Priority::from_usage(10.0).pinned_at(None), Priority::from_usage(10.0));
    }

    #[test]
    fn the_first_pinned_account_skips_the_full_the_unread_and_the_switched_off() {
        let row = |id: &str, provider: &str, state: &str, pct: f64, pin: Value| {
            json!({"id": id, "provedor": provider, "estado": state, "janelas": reading(10.0, pct, Some(24.0)), "pin": pin})
        };
        let rows = [row("codex:/x", "codex", "lida", 10.0, json!(1)), row("claude:/full", "claude", "lida", 96.0, json!(1)),
            row("claude:/unread", "claude", "expirada", 10.0, json!(2)), row("claude:/off", "claude", "lida", 10.0, json!(3)),
            row("claude:/last", "claude", "lida", 10.0, json!(5)), row("claude:/next", "claude", "lida", 90.0, json!(4)),
            row("claude:/free", "claude", "lida", 0.0, Value::Null)];
        assert_eq!(first_pinned(&rows, "claude", NOW, |id| id == "claude:/off"), Some("claude:/next"));
        assert_eq!(first_pinned(&rows[6..], "claude", NOW, |_| false), None);
    }

    #[test]
    fn a_model_window_does_not_count_and_no_window_is_none() {
        let mut list = reading(10.0, 40.0, Some(24.0));
        list.push(json!({"rotulo": "7d opus", "pct": 100.0, "por_modelo": true}));
        assert_eq!(claude_priority(&list, NOW), claude_priority(&reading(10.0, 40.0, Some(24.0)), NOW));
        assert_eq!(claude_priority(&[], NOW), None);
    }
}
