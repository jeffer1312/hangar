use std::collections::{BTreeMap, BTreeSet};

use hangar_api::night::{NightChoice, NightFinished, NightPr, NightReport, NightWaiting};

use crate::store::{Event, Kind, Night};

/// Como a sessão estava quando o modo acabou.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome { Working, Finished(String), Quiet }

/// A pergunta que ainda espera o dono.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenAsk {
    pub id: String,
    /// O `kind` do relatório.
    pub what: String,
    pub detail: String,
    pub since: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finish {
    pub key: String,
    pub name: String,
    pub can_merge: bool,
    pub outcome: Outcome,
    pub pr: Option<NightPr>,
    pub open: Option<OpenAsk>,
}

/// O nome do repositório como o comando o diz. Variável, marcador do CLI e id numérico não dizem o nome.
fn named(repo: &str) -> Option<String> {
    let repo = repo.split_once("://").map_or(repo, |(_, rest)| rest).trim_matches('/');
    let repo = repo.strip_prefix("repos/").or_else(|| repo.strip_prefix("projects/")).unwrap_or(repo);
    let repo = repo.trim_end_matches(".git").to_lowercase().replace("%2f", "/");
    (repo.contains('/') && !repo.starts_with(['$', ':', '{'])).then_some(repo)
}

/// O PR de um link ou de um caminho da API (`repos/a/b/pulls/55/merge`).
fn linked(word: &str) -> Option<(u64, Option<String>)> {
    let (repo, rest) = ["/pulls/", "/pull/", "/-/merge_requests/", "/merge_requests/"].into_iter().find_map(|mark| word.split_once(mark))?;
    Some((rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?, named(repo)))
}

/// O PR que o comando cita, com o repositório quando ele o diz.
fn target(detail: &str) -> Option<(u64, Option<String>)> {
    let words: Vec<&str> = detail.split_whitespace().collect();
    let program = *words.first()?;
    if !matches!(program, "gh" | "glab") { return None; }
    let Some(at) = words.iter().position(|word| matches!(*word, "merge" | "accept")) else { return words.iter().find_map(|word| linked(word)) };
    // O detalhe perdeu as aspas: o texto livre de uma opção vai até a opção seguinte.
    let (mut value, mut text) = (false, false);
    let chosen = words[at + 1..].iter().find(|word| {
        if word.starts_with('-') {
            text = matches!(**word, "-b" | "--body" | "-t" | "--subject" | "--message" | "--squash-message") || program == "glab" && **word == "-m";
            value = matches!(**word, "-R" | "--repo" | "-A" | "--author-email" | "-F" | "--body-file" | "--match-head-commit" | "--sha");
            return false;
        }
        !text && !std::mem::take(&mut value)
    })?;
    if let Some(found) = linked(chosen) { return Some(found); }
    let repo = words.windows(2).find(|pair| matches!(pair[0], "-R" | "--repo")).map(|pair| pair[1])
        .or_else(|| words.iter().find_map(|word| word.strip_prefix("--repo=")));
    Some((chosen.trim_matches(['#', '!', '"', '\'']).parse().ok()?, repo.and_then(named)))
}

/// O PR citado que não é o da branch; `None` quando é ele ou quando o comando não diz qual é.
fn other_pr(detail: &str, own: Option<&NightPr>) -> Option<(u64, Option<String>)> {
    let (number, repo) = target(detail)?;
    let repo = repo.filter(|repo| !own.is_some_and(|pr| pr.url.to_lowercase().contains(&format!("/{repo}/"))));
    (repo.is_some() || own.is_none_or(|pr| pr.number != number)).then_some((number, repo))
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
    let mut merges = BTreeSet::new();
    for event in events {
        let (what, detail) = match &event.kind {
            Kind::Choice { id, question, answer, options } => {
                choices.push(NightChoice { id: id.clone(), key: key(event), session: name(event), at: event.at, question: question.clone(),
                    answer: answer.clone(), options: options.clone(), changed_to: changed.get(id.as_str()).map(|a| (*a).to_owned()) });
                continue;
            }
            Kind::Changed { .. } => continue,
            Kind::Open { interaction, .. } if !of(event).and_then(|s| s.open.as_ref()).is_some_and(|open| open.id == *interaction) => continue,
            Kind::Open { what, detail, .. } | Kind::Blocked { what, detail } => (what, detail),
        };
        let session = name(event);
        let merge = what == "merge";
        let own = of(event).and_then(|s| s.pr.as_ref()).filter(|_| merge);
        let other = if merge { other_pr(detail, own) } else { None };
        // Do PR de fora da branch não se sabe o estado: a linha fica com o comando, que traz o número.
        let pr = own.filter(|_| other.is_none()).cloned();
        // Um merge por PR: as tentativas e o PR parado são a mesma espera.
        let repeated = if merge { !merges.insert((session.clone(), other)) }
            else { waiting.iter().any(|w| w.session == session && w.kind == *what && w.detail == *detail) };
        if repeated { continue; }
        waiting.push(NightWaiting { id: format!("w{}", waiting.len() + 1), key: key(event), session, kind: what.clone(), detail: detail.clone(),
            pr, at: event.at, resolved: false });
    }
    // Mesclado depois da recusa: não espera mais.
    waiting.retain(|w| w.kind != "merge" || w.pr.as_ref().is_none_or(|pr| pr.state == "open"));
    // A pergunta feita perto do fim não chegou a vencer, então não está no diário.
    for s in sessions {
        let Some(open) = &s.open else { continue };
        let noted = |event: &Event| matches!(&event.kind, Kind::Open { interaction, .. } if *interaction == open.id) && of(event).is_some_and(|found| found.key == s.key);
        if events.iter().any(noted) { continue; }
        waiting.push(NightWaiting { id: format!("w{}-open", waiting.len() + 1), key: s.key.clone(), session: s.name.clone(), kind: open.what.clone(),
            detail: open.detail.clone(), pr: None, at: open.since, resolved: false });
    }
    for s in sessions.iter().filter(|s| !s.can_merge && !matches!(s.outcome, Outcome::Working)) {
        let Some(pr) = s.pr.clone().filter(|pr| pr.state == "open") else { continue };
        if waiting.iter().any(|w| w.kind == "merge" && w.session == s.name && w.pr.is_some()) { continue; }
        waiting.push(NightWaiting { id: format!("w{}-pr", waiting.len() + 1), key: s.key.clone(), session: s.name.clone(), kind: "merge".into(),
            detail: String::new(), pr: Some(pr), at: ended_at, resolved: false });
    }
    NightReport {
        id: night.id.clone(), started_at: night.started_at, ended_at, seen: false, waiting, choices,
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
        session.open = Some(OpenAsk { id: "q2".into(), what: "question".into(), detail: "q2".into(), since: 2.0 });
        let report = build(&night(), &[event("k", 1.0, open("q1")), event("k", 2.0, open("q2"))], &[session], 9.0);
        assert_eq!(report.waiting.iter().map(|w| w.detail.as_str()).collect::<Vec<_>>(), ["q2"]);
    }

    #[test]
    fn a_question_too_recent_for_the_journal_still_waits() {
        let mut session = finish("k", "a", Outcome::Quiet);
        session.open = Some(OpenAsk { id: "p1".into(), what: "permission".into(), detail: "Rodar?".into(), since: 8.0 });
        let report = build(&night(), &[], &[session], 9.0);
        assert_eq!(report.waiting.iter().map(|w| (w.kind.as_str(), w.detail.as_str(), w.at)).collect::<Vec<_>>(), [("permission", "Rodar?", 8.0)]);
    }

    #[test]
    fn a_blocked_merge_belongs_to_the_pr_the_command_names() {
        let own = NightPr { number: 60, state: "open".into(), url: "https://github.com/dono/app/pull/60".into(), ..Default::default() };
        let is_other = |detail: &str| other_pr(detail, Some(&own)).map(|(number, _)| number);
        for (detail, number) in [("gh pr merge 55 --squash", 55), ("gh pr merge --squash 55", 55), ("gh pr merge -t corrige 60 --squash 55", 55),
            ("gh pr merge https://github.com/dono/app/pull/55", 55), ("glab mr merge 7", 7), ("glab mr merge -R grupo/app 60", 60),
            ("gh api -X PUT repos/dono/app/pulls/55/merge", 55), ("gh api -X PUT repos/dono/outro/pulls/60/merge", 60),
            ("glab api -X PUT projects/grupo%2Fapp/merge_requests/7/merge", 7)] {
            assert_eq!(is_other(detail), Some(number), "{detail}");
        }
        for detail in ["gh pr merge --squash", "gh pr merge 60", "gh pr merge #60 -R Dono/App", "gh api -X PUT repos/{owner}/{repo}/pulls/60/merge",
            "gh pr merge -b fecha 55", "git push origin main"] {
            assert_eq!(is_other(detail), None, "{detail}");
        }
    }

    #[test]
    fn different_prs_never_share_a_line_nor_a_state() {
        let mut session = finish("k", "a", Outcome::Finished("feito".into()));
        let events = [event("k", 1.0, blocked("merge", "gh pr merge 55")), event("k", 2.0, blocked("merge", "gh pr merge 55 --squash")),
            event("k", 3.0, blocked("merge", "gh pr merge 56"))];
        let lines = |session: &Finish| build(&night(), &events, std::slice::from_ref(session), 9.0).waiting.into_iter()
            .map(|w| (w.detail, w.pr.map(|pr| pr.number))).collect::<Vec<_>>();
        let named = [("gh pr merge 55".to_owned(), None), ("gh pr merge 56".to_owned(), None)];
        session.pr = pr("merged");
        assert_eq!(lines(&session), named);
        session.pr = pr("open");
        assert_eq!(lines(&session), [&named[..], &[(String::new(), Some(7))]].concat());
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
