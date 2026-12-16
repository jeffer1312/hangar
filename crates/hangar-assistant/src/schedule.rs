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
    /// Roda já; `since` é o fim da última `schedule`/`catchup`.
    Now {
        trigger: RoundTrigger,
        since: Option<DateTime<Utc>>,
    },
    At(DateTime<Utc>),
}

/// A próxima rodada agendada depois do fim da última `schedule`/`catchup` (`last_scheduled`) ou do ligar
/// (`enabled_at`), o que veio depois; `since` também sai da última `schedule`/`catchup`: a rodada `owner` ou
/// `manual` no meio olha só o que o dono pediu e não encolhe a janela da agendada. O despachante limita o `since`
/// a 24 h antes do ligar. `None` = fora de `Settings::active` ou sem horário. Vários horários perdidos dão uma
/// rodada só, porque a conta parte da última.
#[must_use]
pub fn next_round(
    settings: &Settings,
    last_scheduled: Option<&Round>,
    now: DateTime<Utc>,
    zone: &Tz,
) -> Option<Next> {
    if !settings.active() {
        return None;
    }
    let since = last_scheduled.and_then(round_end);
    // Rodada `owner` ou `manual` não conta: atravessar as 08:00 não pode engolir o resumo das 08:00.
    // O ligar conta: a rodada `manual` dele já cobre o horário perdido antes, sem um `catchup` logo atrás.
    // Sem base (ou com ela no futuro, relógio corrigido depois), recua LATE_AFTER: `next_run` pede
    // horário estritamente depois dela, e a partir de `now` o horário da vez nunca venceria.
    let enabled_at = settings.enabled_at.as_deref().and_then(crate::parse_stamp);
    let after = [last_scheduled.and_then(round_end), enabled_at]
        .into_iter()
        .flatten()
        .filter(|at| *at <= now)
        .max()
        .unwrap_or(now - LATE_AFTER);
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
    crate::parse_stamp(round.finished_at.as_deref().unwrap_or(&round.started_at))
}
