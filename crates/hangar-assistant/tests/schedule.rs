use chrono::{DateTime, Utc};
use hangar_api::assistant::{Round, RoundStatus, RoundTrigger, Settings};
use hangar_assistant::{Next, next_round};
use hangar_scheduled_tasks::zone_or_utc;

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn enabled() -> Settings {
    Settings { enabled: true, beta: true, ..Settings::default() }
}

fn finished(at: &str) -> Round {
    round(RoundTrigger::Schedule, at, at)
}

fn round(trigger: RoundTrigger, started: &str, finished: &str) -> Round {
    Round {
        id: "r1".into(),
        trigger,
        since: None,
        started_at: started.into(),
        finished_at: Some(finished.into()),
        status: RoundStatus::Done,
        account: None,
        calls: Vec::new(),
        actions: Vec::new(),
        cost_usd: None,
        last_owner_message: None,
        steps: Vec::new(),
        origin: None,
        stopped: false,
    }
}

#[test]
fn schedule_friday_night_waits_for_monday_morning() {
    let zone = zone_or_utc(Some("America/Sao_Paulo"));
    let last = finished("2026-12-18T20:00:00-03:00");
    let next = next_round(&enabled(), Some(&last), at("2026-12-18T20:00:30-03:00"), &zone);
    assert_eq!(next, Some(Next::At(at("2026-12-21T08:00:00-03:00"))));
}

#[test]
fn schedule_many_missed_times_give_one_catchup_since_the_last_round() {
    let zone = zone_or_utc(Some("America/Sao_Paulo"));
    let last = finished("2026-12-14T20:00:00-03:00");
    let next = next_round(&enabled(), Some(&last), at("2026-12-15T18:00:00-03:00"), &zone);
    assert_eq!(
        next,
        Some(Next::Now { trigger: RoundTrigger::Catchup, since: Some(at("2026-12-14T20:00:00-03:00")) })
    );
}

#[test]
fn schedule_time_seen_on_time_runs_as_schedule() {
    let zone = zone_or_utc(Some("America/Sao_Paulo"));
    let last = finished("2026-12-15T08:01:00-03:00");
    let next = next_round(&enabled(), Some(&last), at("2026-12-15T11:00:20-03:00"), &zone);
    assert_eq!(
        next,
        Some(Next::Now { trigger: RoundTrigger::Schedule, since: Some(at("2026-12-15T08:01:00-03:00")) })
    );
}

#[test]
fn schedule_without_rounds_waits_for_the_next_time() {
    let zone = zone_or_utc(Some("America/Sao_Paulo"));
    let next = next_round(&enabled(), None, at("2026-12-15T09:00:00-03:00"), &zone);
    assert_eq!(next, Some(Next::At(at("2026-12-15T11:00:00-03:00"))));
}

#[test]
fn schedule_disabled_has_no_round() {
    let zone = zone_or_utc(Some("America/Sao_Paulo"));
    let last = finished("2026-12-14T20:00:00-03:00");
    assert_eq!(next_round(&Settings::default(), Some(&last), at("2026-12-15T10:00:00-03:00"), &zone), None);
}

#[test]
fn schedule_without_rounds_runs_the_time_just_passed() {
    let zone = zone_or_utc(Some("America/Sao_Paulo"));
    let next = next_round(&enabled(), None, at("2026-12-15T11:00:30-03:00"), &zone);
    assert_eq!(next, Some(Next::Now { trigger: RoundTrigger::Schedule, since: None }));
}

#[test]
fn schedule_owner_round_across_the_time_does_not_swallow_it() {
    let zone = zone_or_utc(Some("America/Sao_Paulo"));
    // O dono conversou das 07:59 às 08:01; ela não entra na conta.
    let scheduled = finished("2026-12-14T20:00:00-03:00");
    let next = next_round(&enabled(), Some(&scheduled), at("2026-12-15T08:01:30-03:00"), &zone);
    assert_eq!(
        next,
        Some(Next::Now { trigger: RoundTrigger::Schedule, since: Some(at("2026-12-14T20:00:00-03:00")) })
    );
}

#[test]
fn schedule_round_finished_in_the_future_does_not_block_the_time() {
    let zone = zone_or_utc(Some("America/Sao_Paulo"));
    let ahead = finished("2026-12-16T09:00:00-03:00");
    let next = next_round(&enabled(), Some(&ahead), at("2026-12-15T11:00:30-03:00"), &zone);
    assert!(matches!(next, Some(Next::Now { trigger: RoundTrigger::Schedule, .. })), "{next:?}");
}

#[test]
fn schedule_turning_on_after_a_missed_time_waits_for_the_next_time() {
    let zone = zone_or_utc(Some("America/Sao_Paulo"));
    // Desligado desde domingo; religado às 09:30 de terça, com a rodada `manual` do ligar já feita.
    let settings = Settings { enabled: true, beta: true, enabled_at: Some("2026-12-15T12:30:00Z".into()), ..Settings::default() };
    let scheduled = finished("2026-12-13T20:00:00-03:00");
    let next = next_round(&settings, Some(&scheduled), at("2026-12-15T09:31:30-03:00"), &zone);
    assert_eq!(next, Some(Next::At(at("2026-12-15T11:00:00-03:00"))), "as 08:00 perdidas não viram catchup");
}

#[test]
fn schedule_time_missed_after_turning_on_still_catches_up() {
    let zone = zone_or_utc(Some("America/Sao_Paulo"));
    let settings = Settings { enabled: true, beta: true, enabled_at: Some("2026-12-15T12:30:00Z".into()), ..Settings::default() };
    let next = next_round(&settings, None, at("2026-12-15T15:00:00-03:00"), &zone);
    // Sem agendada ainda: o despachante põe o `since` em 24 h antes do ligar.
    assert_eq!(next, Some(Next::Now { trigger: RoundTrigger::Catchup, since: None }));
}
