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
    pub pr_unchecked: bool,
    pub open: Option<OpenAsk>,
    /// Quando o dono escreveu nesta sessão pela última vez durante a noite.
    pub owner_at: Option<f64>,
}

/// O PR de um argumento: número, ou link com o repositório.
fn cited(word: &str) -> Option<(u64, Option<&str>)> {
    let Some((repo, rest)) = word.split_once("/-/merge_requests/").or_else(|| word.split_once("/pull/")) else {
        return Some((word.trim_matches(['#', '!']).parse().ok()?, None));
    };
    Some((rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?, Some(repo)))
}

/// O que o comando barrado mescla quando não é o PR da branch, para juntar as tentativas; `None` é o PR da branch. Push,
/// API e nome de branch valem pelo comando inteiro.
fn other_merge(detail: &str, own: Option<&NightPr>) -> Option<String> {
    let words: Vec<&str> = detail.split_whitespace().collect();
    let at = words.windows(2).position(|pair| matches!(pair, ["pr", "merge"] | ["mr", "merge" | "accept"]));
    let Some(at) = at.filter(|_| matches!(words[0], "gh" | "glab")) else { return Some(detail.to_owned()) };
    // O detalhe perdeu as aspas: o texto livre de uma opção vai até a opção seguinte.
    let (mut value, mut text) = (false, false);
    let chosen = words[at + 2..].iter().find(|word| {
        if word.starts_with('-') {
            text = matches!(**word, "-b" | "--body" | "-t" | "--subject" | "--message" | "--squash-message") || words[0] == "glab" && **word == "-m";
            value = matches!(**word, "-R" | "--repo" | "-A" | "--author-email" | "-F" | "--body-file" | "--match-head-commit" | "--sha");
            return false;
        }
        !text && !std::mem::take(&mut value)
    })
    // Número no fim do texto pode ser o alvo.
    .or_else(|| words.last().filter(|word| text && word.parse::<u64>().is_ok()));
    let (number, link) = match chosen.map(|word| cited(word)) {
        None => (None, None),
        Some(Some((number, link))) => (Some(number), link),
        Some(None) => return Some(detail.to_owned()),
    };
    let option = || words.windows(2).find(|pair| matches!(pair[0], "-R" | "--repo")).map(|pair| pair[1])
        .or_else(|| words.iter().find_map(|word| word.strip_prefix("--repo=")));
    let repo = link.or_else(option)
        .map(|repo| repo.split_once("://").map_or(repo, |(_, rest)| rest).trim_end_matches(".git").to_lowercase())
        .filter(|repo| !own.is_some_and(|pr| pr.url.to_lowercase().contains(&format!("/{repo}/"))));
    let same = repo.is_none() && number.is_none_or(|number| own.is_some_and(|pr| pr.number == number));
    (!same).then(|| format!("{number:?} {repo:?}"))
}

/// Junta o diário da noite com o retrato das sessões. A mesma ação barrada várias vezes vira uma linha só, com a hora da
/// primeira; a pergunta que o dono já respondeu sai.
pub fn build(night: &Night, events: &[Event], sessions: &[Finish], ended_at: f64) -> NightReport {
    // Quem anotou só com o nome (a ferramenta do Hangar, o agente sem a chave no ambiente) é achado por ele.
    let of = |event: &Event| sessions.iter().find(|s| s.key == event.key || event.key.strip_prefix("n:") == Some(s.name.as_str()));
    let key = |event: &Event| of(event).map_or_else(|| event.key.clone(), |s| s.key.clone());
    // O nome pode ter mudado durante a noite; o da que já fechou, só a noite sabe.
    let name = |event: &Event| of(event).map(|s| &s.name).or_else(|| night.sessions.get(&event.key).map(|member| &member.name)).unwrap_or(&event.session).clone();
    let changed: BTreeMap<&str, &str> = events.iter().filter_map(|e| match &e.kind {
        Kind::Changed { id, answer } => Some((id.as_str(), answer.as_str())),
        _ => None,
    }).collect();
    let left: BTreeMap<&str, (f64, &str)> = events.iter().filter_map(|e| match &e.kind {
        Kind::Left { choice: Some(id), detail } => Some((id.as_str(), (e.at, detail.as_str()))),
        _ => None,
    }).filter(|(id, _)| !changed.contains_key(id)).collect();
    let answered = |event: &Event, at: f64| of(event).and_then(|s| s.owner_at).is_some_and(|owner| owner > at);
    let (mut waiting, mut choices): (Vec<NightWaiting>, Vec<NightChoice>) = (Vec::new(), Vec::new());
    let mut merges = BTreeSet::new();
    for event in events {
        let both;
        let (what, detail, target) = match &event.kind {
            // A sessão não seguiu a escolha: a pergunta espera o dono, e sai se ele já escreveu ali depois.
            Kind::Choice { id, question, .. } if let Some((at, why)) = left.get(id.as_str()) => {
                if answered(event, *at) { continue; }
                both = if why.is_empty() { question.clone() } else { format!("{question} · {why}") };
                ("question", &both, None)
            }
            Kind::Left { choice: None, detail } if !answered(event, event.at) => ("question", detail, None),
            Kind::Left { .. } => continue,
            Kind::Choice { id, question, answer, options } => {
                choices.push(NightChoice { id: id.clone(), key: key(event), session: name(event), at: event.at, question: question.clone(),
                    answer: answer.clone(), options: options.clone(), changed_to: changed.get(id.as_str()).map(|a| (*a).to_owned()) });
                continue;
            }
            Kind::Changed { .. } => continue,
            Kind::Open { interaction, .. } if !of(event).and_then(|s| s.open.as_ref()).is_some_and(|open| open.id == *interaction) => continue,
            Kind::Open { what, detail, .. } => (what.as_str(), detail, None),
            Kind::Blocked { what, detail, target } => (what.as_str(), detail, target.clone()),
        };
        let session = name(event);
        let merge = what == "merge";
        let own = of(event).and_then(|s| s.pr.as_ref()).filter(|_| merge);
        let other = if merge { other_merge(detail, own) } else { None };
        // Do que não é o PR da branch não se sabe o estado: a linha fica com o comando.
        let pr = own.filter(|_| other.is_none()).cloned();
        // Um merge por alvo: as tentativas e o PR parado são a mesma espera.
        let repeated = if merge { !merges.insert((session.clone(), other)) }
            else { waiting.iter().any(|w| w.session == session && w.kind == what && w.detail == *detail) };
        if repeated { continue; }
        waiting.push(NightWaiting { id: format!("w{}", waiting.len() + 1), key: key(event), session, kind: what.to_owned(), detail: detail.clone(),
            target, pr, at: event.at, ..Default::default() });
    }
    // Mesclado depois da recusa: não espera mais.
    waiting.retain(|w| w.kind != "merge" || w.pr.as_ref().is_none_or(|pr| pr.state == "open"));
    // A pergunta feita perto do fim não chegou a vencer, então não está no diário.
    for s in sessions {
        let Some(open) = &s.open else { continue };
        let noted = |event: &Event| matches!(&event.kind, Kind::Open { interaction, .. } if *interaction == open.id) && of(event).is_some_and(|found| found.key == s.key);
        if events.iter().any(noted) { continue; }
        waiting.push(NightWaiting { id: format!("w{}-open", waiting.len() + 1), key: s.key.clone(), session: s.name.clone(), kind: open.what.clone(),
            detail: open.detail.clone(), at: open.since, ..Default::default() });
    }
    for s in sessions.iter().filter(|s| !s.can_merge && !matches!(s.outcome, Outcome::Working)) {
        let Some(pr) = s.pr.clone().filter(|pr| pr.state == "open") else { continue };
        if waiting.iter().any(|w| w.kind == "merge" && w.session == s.name && w.pr.is_some()) { continue; }
        waiting.push(NightWaiting { id: format!("w{}-pr", waiting.len() + 1), key: s.key.clone(), session: s.name.clone(), kind: "merge".into(),
            pr: Some(pr), at: ended_at, ..Default::default() });
    }
    let conversation = |key: &str| night.sessions.get(key).and_then(|member| member.conversation.clone());
    for item in &mut waiting { item.conversation = conversation(&item.key); }
    NightReport {
        id: night.id.clone(), started_at: night.started_at, ended_at, seen: false, waiting, choices,
        finished: sessions.iter().filter_map(|s| {
            let summary = match &s.outcome {
                Outcome::Finished(summary) => summary.clone(),
                // Sem resposta nova nem pergunta aberta, só esta linha diz que pode haver um PR esperando.
                Outcome::Quiet if s.pr_unchecked && s.open.is_none() => String::new(),
                _ => return None,
            };
            Some(NightFinished { key: s.key.clone(), session: s.name.clone(), summary, pr: s.pr.clone(), pr_unchecked: s.pr_unchecked, closed: None, conversation: conversation(&s.key) })
        }).collect(),
        working: sessions.iter().filter(|s| s.outcome == Outcome::Working).map(|s| s.name.clone()).collect(),
    }
}

/// A máquina que saiu do modo e voltou na mesma noite já tem um relatório com este id: o novo entra nele. Juntar o mesmo
/// relatório outra vez não repete nada.
pub fn rejoin(mut old: NightReport, new: NightReport) -> NightReport {
    let same = |a: &NightWaiting, b: &NightWaiting| (&a.key, &a.kind, &a.detail) == (&b.key, &b.kind, &b.detail) && (!a.resolved || a.at == b.at);
    for mut item in new.waiting {
        if let Some(kept) = old.waiting.iter_mut().find(|kept| same(kept, &item)) {
            if item.pr.is_some() { kept.pr = item.pr; }
            continue;
        }
        while old.waiting.iter().any(|kept| kept.id == item.id) { item.id.push('b'); }
        old.waiting.push(item);
    }
    for choice in new.choices {
        if !old.choices.iter().any(|kept| kept.id == choice.id) { old.choices.push(choice); }
    }
    old.finished.retain(|kept| !new.working.contains(&kept.session) && !new.finished.iter().any(|f| f.key == kept.key));
    old.finished.extend(new.finished);
    NightReport { ended_at: new.ended_at, seen: false, working: new.working, ..old }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(key: &str, at: f64, kind: Kind) -> Event { Event { at, key: key.into(), session: "antigo".into(), kind } }
    fn blocked(what: &str, detail: &str) -> Kind { Kind::Blocked { what: what.into(), detail: detail.into(), target: None } }
    fn finish(key: &str, name: &str, outcome: Outcome) -> Finish {
        Finish { key: key.into(), name: name.into(), can_merge: false, outcome, pr: None, pr_unchecked: false, open: None, owner_at: None }
    }
    fn pr(state: &str) -> Option<NightPr> { Some(NightPr { number: 7, state: state.into(), ..Default::default() }) }
    fn night() -> Night { Night { id: "noite-0001".into(), started_at: 0.0, ends_at: 9.0, notify: false, merge_all: false, sessions: BTreeMap::new() } }

    #[test]
    fn repeated_refusals_are_one_line_under_the_current_name() {
        let events = [event("k", 1.0, blocked("eas", "eas build")), event("k", 2.0, blocked("eas", "eas build"))];
        let report = build(&night(), &events, &[finish("k", "novo", Outcome::Working)], 9.0);
        assert_eq!(report.waiting.iter().map(|w| (w.session.as_str(), w.at)).collect::<Vec<_>>(), [("novo", 1.0)]);
        assert_eq!(report.working, ["novo"]);
    }

    #[test]
    fn a_session_renamed_before_it_closed_keeps_its_last_name() {
        let member = crate::Member { name: "voz".into(), conversation: Some("c1".into()), ..Default::default() };
        let night = Night { sessions: BTreeMap::from([("k".to_owned(), member)]), ..night() };
        let report = build(&night, &[event("k", 1.0, blocked("eas", "eas build"))], &[], 9.0);
        assert_eq!((report.waiting[0].session.as_str(), report.waiting[0].conversation.as_deref()), ("voz", Some("c1")));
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
    fn a_choice_the_session_left_waits_for_the_owner_instead_of_counting_as_followed() {
        let choice = |id: &str| Kind::Choice { id: id.into(), question: format!("{id}?"), answer: Some("A".into()), options: Vec::new() };
        let left = |detail: &str, choice: Option<&str>| Kind::Left { detail: detail.into(), choice: choice.map(str::to_owned) };
        let events = [event("k", 1.0, choice("c1")), event("k", 1.0, choice("c2")), event("k", 2.0, left("apagar", Some("c2"))),
            event("k", 3.0, left("testar no celular", None)), event("k", 4.0, left("testar no celular", None))];
        let mut session = finish("k", "a", Outcome::Finished("feito".into()));
        let seen = |session: &Finish| {
            let report = build(&night(), &events, std::slice::from_ref(session), 9.0);
            (report.choices.into_iter().map(|c| c.id).collect::<Vec<_>>(), report.waiting.into_iter().map(|w| w.detail).collect::<Vec<_>>())
        };
        assert_eq!(seen(&session), (vec!["c1".to_owned()], vec!["c2? · apagar".to_owned(), "testar no celular".to_owned()]));
        session.owner_at = Some(5.0);
        assert_eq!(seen(&session), (vec!["c1".to_owned()], vec![]), "o dono já respondeu");
    }

    #[test]
    fn a_question_too_recent_for_the_journal_still_waits() {
        let mut session = finish("k", "a", Outcome::Quiet);
        session.open = Some(OpenAsk { id: "p1".into(), what: "permission".into(), detail: "Rodar?".into(), since: 8.0 });
        let report = build(&night(), &[], &[session], 9.0);
        assert_eq!(report.waiting.iter().map(|w| (w.kind.as_str(), w.detail.as_str(), w.at)).collect::<Vec<_>>(), [("permission", "Rodar?", 8.0)]);
    }

    #[test]
    fn only_a_merge_command_for_the_branch_pr_takes_it() {
        let own = NightPr { number: 60, state: "open".into(), url: "https://github.com/dono/app/pull/60".into(), ..Default::default() };
        for detail in ["gh pr merge 55 --squash", "gh pr merge --squash 55", "gh pr merge -t corrige 60 --squash 55", "gh pr merge -b fecha 55",
            "gh pr merge https://github.com/dono/app/pull/55", "glab mr merge 7", "glab mr merge -R grupo/app 60", "gh pr merge feat/outra",
            "gh api -X PUT repos/dono/app/pulls/55/merge", "gh api repos/dono/app/merges -f base=main -f head=x", "git push origin HEAD:main"] {
            assert!(other_merge(detail, Some(&own)).is_some(), "{detail}");
        }
        for detail in ["gh pr merge --squash", "gh pr merge 60", "gh pr merge #60 -R Dono/App", "gh -R dono/app pr merge 60",
            "gh pr merge https://github.com/dono/app/pull/60", "gh pr merge --squash -b texto livre", "glab mr accept"] {
            assert_eq!(other_merge(detail, Some(&own)), None, "{detail}");
        }
    }

    #[test]
    fn a_blocked_push_shows_its_command_and_stays_with_the_branch_pr_merged() {
        let mut session = finish("k", "a", Outcome::Working);
        session.pr = pr("merged");
        let events = [event("k", 1.0, blocked("merge", "git push origin main")), event("k", 2.0, blocked("merge", "git push origin main"))];
        let report = build(&night(), &events, &[session], 9.0);
        assert_eq!(report.waiting.into_iter().map(|w| (w.detail, w.pr)).collect::<Vec<_>>(), [("git push origin main".to_owned(), None)]);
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
    fn a_session_whose_pr_was_not_checked_is_marked() {
        let unchecked = |name: &str, outcome| Finish { pr_unchecked: true, ..finish(name, name, outcome) };
        let sessions = [unchecked("a", Outcome::Finished("feito".into())), unchecked("b", Outcome::Quiet), unchecked("c", Outcome::Working),
            finish("d", "d", Outcome::Finished("feito".into())), finish("e", "e", Outcome::Quiet)];
        let report = build(&night(), &[], &sessions, 9.0);
        assert_eq!(report.finished.iter().map(|f| (f.session.as_str(), f.pr_unchecked)).collect::<Vec<_>>(), [("a", true), ("b", true), ("d", false)]);
    }

    #[test]
    fn a_machine_that_left_and_came_back_keeps_both_parts_of_the_night() {
        let choice = |id: &str| Kind::Choice { id: id.into(), question: "Qual?".into(), answer: None, options: Vec::new() };
        let first = build(&night(), &[event("k", 1.0, blocked("eas", "eas build")), event("k", 2.0, choice("c1"))], &[finish("k", "a", Outcome::Finished("um".into()))], 3.0);
        let second = build(&Night { started_at: 5.0, ..night() }, &[event("k", 6.0, blocked("delete", "rm -rf x")), event("k", 7.0, choice("c2"))],
            &[finish("k", "novo", Outcome::Finished("dois".into()))], 9.0);
        let both = rejoin(first, second.clone());
        assert_eq!((both.started_at, both.ended_at, both.choices.len(), both.finished.len()), (0.0, 9.0, 2, 1));
        assert_eq!(both.finished[0].summary, "dois");
        let ids: BTreeSet<&str> = both.waiting.iter().map(|w| w.id.as_str()).collect();
        assert_eq!((both.waiting.len(), ids.len()), (2, 2));
        assert_eq!(rejoin(both.clone(), second), both);
    }

    #[test]
    fn a_choice_changed_during_the_night_shows_both() {
        let choice = Kind::Choice { id: "c1".into(), question: "Qual?".into(), answer: Some("A".into()), options: vec!["A".into(), "B".into()] };
        let events = [event("k", 1.0, choice), event("k", 2.0, Kind::Changed { id: "c1".into(), answer: "B".into() })];
        let report = build(&night(), &events, &[], 9.0);
        assert_eq!((report.choices[0].answer.as_deref(), report.choices[0].changed_to.as_deref()), (Some("A"), Some("B")));
    }
}
