//! Os números dos últimos 7 dias e a atividade recente do Assistente (`GET /api/assistant/overview`).
use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Duration};
use chrono_tz::Tz;
use hangar_api::assistant::{Activity, CardState, Day, Message, MessageKind, Overview, Round, RoundStatus};

const DAYS: i64 = 7;
const ACTIVITY_MAX: usize = 8;

/// O que as mensagens de uma rodada dizem dela.
#[derive(Default)]
struct Wrote {
    posted: bool,
    summary: bool,
    cards: u32,
}

/// Monta a visão a partir das rodadas e mensagens recentes (`Store::rounds_since`, `Store::messages_since`); `now` no
/// fuso da máquina, que decide em que dia cada coisa cai.
#[must_use]
pub fn overview(rounds: &[Round], messages: &[Message], now: DateTime<Tz>) -> Overview {
    let today = now.date_naive();
    let zone = now.timezone();
    let mut days: Vec<Day> = (0..DAYS)
        .rev()
        .map(|back| Day { date: (today - Duration::days(back)).format("%Y-%m-%d").to_string(), ..Day::default() })
        .collect();
    let day_of = |at: &str| -> Option<usize> {
        let back = (today - crate::parse_stamp(at)?.with_timezone(&zone).date_naive()).num_days();
        (0..DAYS).contains(&back).then(|| usize::try_from(DAYS - 1 - back).unwrap_or_default())
    };
    let mut wrote: HashMap<&str, Wrote> = HashMap::new();
    for message in messages {
        if let Some(round) = message.round.as_deref() && message.kind == MessageKind::Assistant {
            let entry = wrote.entry(round).or_default();
            if message.card.is_some() {
                entry.cards += 1;
            } else if !message.text.trim().is_empty() {
                entry.posted = true;
                entry.summary |= message.summary;
            }
        }
        if let Some(card) = &message.card && let Some(day) = day_of(&message.at) {
            days[day].cards += 1;
            // Aprovar ou Iniciar foi o dono aceitando, mesmo que o envio depois falhe.
            if matches!(card.state, CardState::Started | CardState::Approved | CardState::Sent | CardState::Uncertain | CardState::Failed) {
                days[day].cards_accepted += 1;
            }
        }
    }
    let finished: Vec<&Round> = rounds.iter().filter(|round| round.status != RoundStatus::Running).collect();
    for round in &finished {
        let Some(day) = day_of(round.finished_at.as_deref().unwrap_or(&round.started_at)) else { continue };
        let entry = &mut days[day];
        entry.rounds += 1;
        if wrote.get(round.id.as_str()).is_some_and(|w| w.posted || w.cards > 0) {
            entry.with_news += 1;
        }
        entry.sessions_opened += u32::try_from(round.actions.iter().filter(|call| call.tool == "new_session").count()).unwrap_or(u32::MAX);
        entry.cost_usd += round.cost_usd.unwrap_or_default();
    }
    let activity = finished
        .iter()
        .rev()
        .take(ACTIVITY_MAX)
        .map(|round| {
            let w = wrote.remove(round.id.as_str()).unwrap_or_default();
            // A chamada que falhou não leu nada.
            let read = || round.calls.iter().filter(|call| !call.failed);
            let integrations_read: BTreeSet<String> = read()
                .filter_map(|call| match call.tool.as_str() {
                    "integration_call" | "integration_tools" => call.arguments["integration"].as_str().map(str::to_owned),
                    tool if tool.starts_with("whatsapp_") => Some("whatsapp".to_owned()),
                    _ => None,
                })
                .collect();
            Activity {
                round: round.id.clone(),
                at: round.finished_at.clone().unwrap_or_else(|| round.started_at.clone()),
                trigger: round.trigger,
                status: round.status,
                posted: w.posted,
                summary: w.summary,
                cards: w.cards,
                actions: round.actions.clone(),
                integrations_read: integrations_read.into_iter().collect(),
                sessions_read: u32::try_from(read().filter(|call| call.tool == "session_read").count()).unwrap_or(u32::MAX),
            }
        })
        .collect();
    Overview { days, activity }
}

#[cfg(test)]
mod tests {
    use super::overview;
    use chrono::TimeZone;
    use hangar_api::assistant::{Card, CardBody, CardState, Message, MessageKind, Round, RoundCall, RoundStatus, RoundTrigger};
    use serde_json::json;

    fn round(id: &str, at: &str, status: RoundStatus, calls: Vec<RoundCall>, actions: Vec<RoundCall>, cost: f64) -> Round {
        Round { id: id.into(), trigger: RoundTrigger::Schedule, since: None, started_at: at.into(), finished_at: Some(at.into()), status,
            account: None, calls, actions, cost_usd: Some(cost), last_owner_message: None, steps: Vec::new(), origin: None, stopped: false }
    }

    fn message(round: &str, at: &str, text: &str, card: Option<CardState>) -> Message {
        Message { id: format!("{round}-{text}"), at: at.into(), round: Some(round.into()), kind: MessageKind::Assistant, text: text.into(),
            card: card.map(|state| Card { id: "c".into(), body: CardBody::Task { title: "t".into(), context: "c".into(), cwd: None,
                provider: None, links: Vec::new(), machine: None, model: None, effort: None, account: None, send_to: None, reasons: Default::default() }, state, error: None, session: None,
                opened: None, dismissed: None, dismissal: None, topic_key: None, expires_at: None, expired_at: None, superseded_by: None }),
            summary: false, attachments: Vec::new(), mentions: Vec::new(), pendings: Vec::new(), filtered: Vec::new(), open_pendings: None, done: None, look_undo: None }
    }

    #[test]
    fn overview_counts_each_day_in_the_machine_zone_and_lists_the_newest_rounds_first() {
        let zone = chrono_tz::America::Sao_Paulo;
        let now = zone.with_ymd_and_hms(2026, 12, 16, 14, 0, 0).unwrap();
        let call = |tool: &str, arguments| RoundCall { tool: tool.into(), arguments, failed: false, unread: false, file: None };
        // A chamada que falhou não conta como lida.
        let failed = |tool: &str, arguments| RoundCall { tool: tool.into(), arguments, failed: true, unread: false, file: None };
        let rounds = vec![
            round("old", "2026-12-01T12:00:00Z", RoundStatus::Done, Vec::new(), Vec::new(), 5.0),
            // 01:30 UTC do dia 16 ainda é dia 15 em São Paulo.
            round("r1", "2026-12-16T01:30:00Z", RoundStatus::Done, vec![call("integration_call", json!({"integration": "slack"})),
                failed("integration_call", json!({"integration": "gmail"})), failed("whatsapp_read", json!({}))], Vec::new(), 0.1),
            round("r2", "2026-12-16T15:00:00Z", RoundStatus::Done, vec![call("session_read", json!({})), failed("session_read", json!({}))],
                vec![call("new_session", json!({"nome": "revisar"}))], 0.2),
            round("r3", "2026-12-16T16:00:00Z", RoundStatus::Running, Vec::new(), Vec::new(), 0.0),
        ];
        let messages = vec![message("r1", "2026-12-16T01:30:00Z", "", Some(CardState::Approved)), message("r2", "2026-12-16T15:00:00Z", "Abri", None)];
        let view = overview(&rounds, &messages, now);
        assert_eq!(view.days.len(), 7);
        let (yesterday, today) = (&view.days[5], &view.days[6]);
        assert_eq!((yesterday.date.as_str(), yesterday.rounds, yesterday.with_news, yesterday.cards, yesterday.cards_accepted), ("2026-12-15", 1, 1, 1, 1));
        assert_eq!((today.rounds, today.sessions_opened), (1, 1));
        assert!((today.cost_usd - 0.2).abs() < 1e-9, "a rodada em curso e a de fora da semana não contam");
        let ids: Vec<&str> = view.activity.iter().map(|a| a.round.as_str()).collect();
        assert_eq!(ids, ["r2", "r1", "old"]);
        assert_eq!((view.activity[1].integrations_read.as_slice(), view.activity[0].sessions_read, view.activity[0].posted), (&["slack".to_owned()][..], 1, true));
    }
}
