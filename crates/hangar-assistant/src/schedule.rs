//! Quando roda a próxima rodada agendada.
use chrono::{DateTime, Duration, Utc};
use chrono_tz::Tz;
use hangar_api::assistant::{Round, RoundTrigger, Settings};
use hangar_scheduled_tasks::{Schedule, next_run};

/// Horário vencido há mais que isso não foi visto na hora (PC desligado ou suspenso): vira `catchup`.
/// O laço acorda no máximo a cada 60 s, então o horário visto na hora chega com menos atraso.
const LATE_AFTER: Duration = Duration::minutes(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Roda já; `since` é o fim da última rodada.
    Now {
        trigger: RoundTrigger,
        since: Option<DateTime<Utc>>,
    },
    At(DateTime<Utc>),
}

/// A próxima rodada agendada depois do fim da última (ou de `now`, sem nenhuma); `None` = desligado
/// ou sem horário. Vários horários perdidos dão uma rodada só, porque a conta parte da última.
#[must_use]
pub fn next_round(settings: &Settings, last: Option<&Round>, now: DateTime<Utc>, zone: &Tz) -> Option<Next> {
    if !settings.enabled {
        return None;
    }
    let since = last.and_then(round_end);
    let after = since.unwrap_or(now);
    // Horário inválido não chega aqui: `save_settings` confere cada um pelo mesmo `next_run`.
    let due = settings
        .times
        .iter()
        .filter_map(|time| {
            let schedule = Schedule::Weekly { time: time.clone(), weekdays: settings.weekdays.clone() };
            next_run(&schedule, after, zone).ok().flatten()
        })
        .min()?;
    if due > now {
        return Some(Next::At(due));
    }
    let trigger = if now - due < LATE_AFTER { RoundTrigger::Schedule } else { RoundTrigger::Catchup };
    Some(Next::Now { trigger, since })
}

/// O fim da rodada; a que não terminou conta do começo.
pub(crate) fn round_end(round: &Round) -> Option<DateTime<Utc>> {
    let at = round.finished_at.as_deref().unwrap_or(&round.started_at);
    DateTime::parse_from_rfc3339(at).ok().map(|at| at.with_timezone(&Utc))
}
