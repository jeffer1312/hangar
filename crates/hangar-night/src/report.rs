use std::collections::BTreeMap;

use hangar_api::night::{NightChoice, NightFinished, NightPr, NightReport, NightWaiting};

use crate::store::{Event, Kind, Night};

/// Como a sessão estava quando o modo acabou.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome { Working, Finished(String), Quiet }

#[derive(Clone, Debug, PartialEq)]
pub struct Finish {
    pub key: String,
    pub name: String,
    pub can_merge: bool,
    pub outcome: Outcome,
    pub pr: Option<NightPr>,
    /// A pergunta aberta agora, se houver.
    pub open: Option<String>,
}

/// Junta o diário da noite com o retrato das sessões. A mesma ação barrada várias vezes vira uma linha só, com a hora da
/// primeira; a pergunta que o dono já respondeu sai.
pub fn build(night: &Night, events: &[Event], sessions: &[Finish], ended_at: f64) -> NightReport {
    // Quem anotou só com o nome (a ferramenta do Hangar, o agente sem a chave no ambiente) é achado por ele.
    let of = |event: &Event| sessions.iter().find(|s| s.key == event.key || event.key.strip_prefix("n:") == Some(s.name.as_str()));
    let key = |event: &Event| of(event).map_or_else(|| event.key.clone(), |s| s.key.clone());
    // O nome pode ter mudado durante a noite.
    let name = |event: &Event| of(event).map_or_else(|| event.session.clone(), |s| s.name.clone());
    let changed: BTreeMap<&str, &str> = events.iter().filter_map(|e| match &e.kind {
        Kind::Changed { id, answer } => Some((id.as_str(), answer.as_str())),
        _ => None,
    }).collect();
    let (mut waiting, mut choices): (Vec<NightWaiting>, Vec<NightChoice>) = (Vec::new(), Vec::new());
    for event in events {
        let (what, detail) = match &event.kind {
            Kind::Choice { id, question, answer, options } => {
                choices.push(NightChoice { id: id.clone(), key: key(event), session: name(event), at: event.at, question: question.clone(),
                    answer: answer.clone(), options: options.clone(), changed_to: changed.get(id.as_str()).map(|a| (*a).to_owned()) });
                continue;
            }
            Kind::Changed { .. } => continue,
            Kind::Open { interaction, .. } if of(event).is_none_or(|s| s.open.as_ref() != Some(interaction)) => continue,
            Kind::Open { what, detail, .. } | Kind::Blocked { what, detail } => (what, detail),
        };
        let session = name(event);
        // Um merge por sessão: as tentativas e o PR parado são a mesma espera.
        if waiting.iter().any(|w| w.session == session && w.kind == *what && (w.detail == *detail || what == "merge")) { continue; }
        waiting.push(NightWaiting { id: format!("w{}", waiting.len() + 1), key: key(event), session, kind: what.clone(), detail: detail.clone(),
            pr: (what == "merge").then(|| of(event).and_then(|s| s.pr.clone())).flatten(), at: event.at, resolved: false });
    }
    // Mesclado depois da recusa: não espera mais.
    waiting.retain(|w| w.kind != "merge" || w.pr.as_ref().is_none_or(|pr| pr.state == "open"));
    for s in sessions.iter().filter(|s| !s.can_merge && !matches!(s.outcome, Outcome::Working)) {
        let Some(pr) = s.pr.clone().filter(|pr| pr.state == "open") else { continue };
        if waiting.iter().any(|w| w.kind == "merge" && w.session == s.name) { continue; }
        waiting.push(NightWaiting { id: format!("w{}-pr", waiting.len() + 1), key: s.key.clone(), session: s.name.clone(), kind: "merge".into(),
            detail: String::new(), pr: Some(pr), at: ended_at, resolved: false });
    }
    NightReport {
        id: night.id.clone(), started_at: night.started_at, ended_at, seen: false,
        sessions: u32::try_from(sessions.len()).unwrap_or(u32::MAX), waiting, choices,
        finished: sessions.iter().filter_map(|s| match &s.outcome {
            Outcome::Finished(summary) => Some(NightFinished { session: s.name.clone(), summary: summary.clone(), pr: s.pr.clone() }),
            _ => None,
        }).collect(),
        working: sessions.iter().filter(|s| s.outcome == Outcome::Working).map(|s| s.name.clone()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(key: &str, at: f64, kind: Kind) -> Event { Event { at, key: key.into(), session: "antigo".into(), kind } }
    fn blocked(what: &str, detail: &str) -> Kind { Kind::Blocked { what: what.into(), detail: detail.into() } }
    fn finish(key: &str, name: &str, outcome: Outcome) -> Finish {
        Finish { key: key.into(), name: name.into(), can_merge: false, outcome, pr: None, open: None }
    }
    fn pr(state: &str) -> Option<NightPr> { Some(NightPr { number: 7, state: state.into(), ..Default::default() }) }
    fn night() -> Night { Night { id: "noite-0001".into(), started_at: 0.0, ends_at: 9.0, notify: false, sessions: BTreeMap::new() } }

    #[test]
    fn repeated_refusals_are_one_line_under_the_current_name() {
        let events = [event("k", 1.0, blocked("eas", "eas build")), event("k", 2.0, blocked("eas", "eas build"))];
        let report = build(&night(), &events, &[finish("k", "novo", Outcome::Working)], 9.0);
        assert_eq!(report.waiting.iter().map(|w| (w.session.as_str(), w.at)).collect::<Vec<_>>(), [("novo", 1.0)]);
        assert_eq!(report.working, ["novo"]);
    }

    #[test]
    fn an_answered_question_leaves_and_an_open_one_stays() {
        let open = |id: &str| Kind::Open { what: "question".into(), detail: id.into(), interaction: id.into() };
        let mut session = finish("k", "a", Outcome::Quiet);
        session.open = Some("q2".into());
        let report = build(&night(), &[event("k", 1.0, open("q1")), event("k", 2.0, open("q2"))], &[session], 9.0);
        assert_eq!(report.waiting.iter().map(|w| w.detail.as_str()).collect::<Vec<_>>(), ["q2"]);
    }

    #[test]
    fn an_open_pr_waits_once_and_a_merged_one_does_not() {
        let mut session = finish("k", "a", Outcome::Finished("feito".into()));
        session.pr = pr("open");
        let events = [event("k", 1.0, blocked("merge", "gh pr merge 7"))];
        assert_eq!(build(&night(), &events, std::slice::from_ref(&session), 9.0).waiting.len(), 1);
        assert_eq!(build(&night(), &[], std::slice::from_ref(&session), 9.0).waiting[0].kind, "merge");
        session.pr = pr("merged");
        assert!(build(&night(), &events, &[session], 9.0).waiting.is_empty());
    }

    #[test]
    fn a_choice_changed_during_the_night_shows_both() {
        let choice = Kind::Choice { id: "c1".into(), question: "Qual?".into(), answer: Some("A".into()), options: vec!["A".into(), "B".into()] };
        let events = [event("k", 1.0, choice), event("k", 2.0, Kind::Changed { id: "c1".into(), answer: "B".into() })];
        let report = build(&night(), &events, &[], 9.0);
        assert_eq!((report.choices[0].answer.as_deref(), report.choices[0].changed_to.as_deref()), (Some("A"), Some("B")));
    }
}
