use chrono::{DateTime, Utc};
use hangar_api::assistant::{Round, RoundStatus, RoundTrigger, Settings};
use hangar_assistant::{Next, next_round};
use hangar_scheduled_tasks::zone_or_utc;

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn enabled() -> Settings {
    Settings { enabled: true, ..Settings::default() }
}

fn finished(at: &str) -> Round {
    Round {
        id: "r1".into(),
        trigger: RoundTrigger::Schedule,
        since: None,
        started_at: at.into(),
        finished_at: Some(at.into()),
        status: RoundStatus::Done,
        account: None,
        calls: Vec::new(),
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
