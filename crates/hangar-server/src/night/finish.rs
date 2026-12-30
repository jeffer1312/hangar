//! O fim da noite: o retrato de cada sessão, o relatório e o aviso no celular.
use std::sync::Arc;
use std::time::Duration;

use hangar_api::night::NightPr;
use hangar_api::session::SessionRow;
use hangar_night::{Event, Finish, Journal, Night, OpenAsk, Outcome, Reading, ReportStore};
use hangar_reviews::Failure;

use super::asks;
use crate::groups::link_state::blocking;
use crate::routes::AppState;
use crate::state::monitor::wall_now;

/// O provedor de PR fora do ar não segura o relatório.
const PR_DEADLINE: Duration = Duration::from_secs(20);
/// Quanto a noite vencida espera a lista ficar completa, em segundos.
const LIST_GRACE: f64 = 120.0;

/// A sessão que terminou algo depois de o modo ligar. Pergunta aberta não é fim.
fn outcome(row: &SessionRow, started_at: f64, open: bool) -> Outcome {
    if open { return Outcome::Quiet; }
    if row.state == "working" { return Outcome::Working; }
    if row.last_reply_at.is_some_and(|at| at >= started_at) { Outcome::Finished(asks::cut(row.last_reply.as_deref().unwrap_or_default())) } else { Outcome::Quiet }
}

/// A primeira frase da resposta, que é onde a sessão diz o que fez.
fn headline(markdown: &str) -> Option<String> {
    let line = markdown.lines().filter(|line| !hangar_night::closed(line)).map(crate::list::reply::plain_text).find(|line| !line.is_empty())?;
    let end = line.char_indices().zip(line.chars().skip(1).chain([' '])).find(|((_, c), next)| matches!(c, '.' | '!' | '?') && *next == ' ')
        .map_or(line.len(), |((at, c), _)| at + c.len_utf8());
    Some(asks::cut(&line[..end]))
}

async fn pr_of(row: &SessionRow) -> Result<Option<NightPr>, Failure> {
    let Some(dir) = row.git_cwd.as_deref().or(row.worktree_path.as_deref()).or(row.cwd.as_deref()).filter(|dir| !dir.is_empty()) else { return Ok(None) };
    tokio::time::timeout(PR_DEADLINE, crate::reviews::latest(dir)).await
        .unwrap_or_else(|_| Err(Failure::new("timeout", "o provedor não respondeu no prazo")))
}

async fn snapshot(night: &Night, key: String, row: SessionRow, noted: bool, known: Option<asks::Ask>) -> Finish {
    let asked = asks::open(&row, night.started_at);
    // O pedido declarado que a linha não mostra como pergunta: a sessão ainda trabalha ou tem outra pergunta aberta.
    let declared = row.owner_ask.as_ref().map(|ask| OpenAsk { id: asks::declared_id(ask), what: "question".to_owned(), detail: asks::cut(&ask.reason), since: ask.at })
        .filter(|open| !known.as_ref().is_some_and(|ask| ask.answered && ask.id == open.id));
    let mut outcome = outcome(&row, night.started_at, asked.is_some());
    if matches!(outcome, Outcome::Finished(_)) && let Some(line) = asks::last_reply(&row).await.ok().flatten().as_deref().and_then(headline) {
        outcome = Outcome::Finished(line);
    }
    let known = known.filter(|ask| asked.as_ref().is_some_and(|(id, _)| ask.id == *id));
    let open = match asked.filter(|_| !known.as_ref().is_some_and(|ask| ask.answered)) {
        Some((id, what)) => {
            let mut detail = asks::detail(&row, &what).await;
            if let Some(other) = declared.filter(|open| open.id != id) { detail = format!("{detail} · {}", other.detail); }
            Some(OpenAsk { id, what: what.key().to_owned(), detail, since: known.map_or(night.ends_at, |ask| ask.since) })
        }
        None => declared,
    };
    let found = if noted || matches!(outcome, Outcome::Finished(_)) { pr_of(&row).await } else { Ok(None) };
    if let Err(error) = &found {
        tracing::warn!(code = "night_pr_unchecked", session = %row.name, cause = error.code, error = %error.message, "modo noite: o PR não foi conferido");
    }
    Finish { can_merge: night.of(&key, &row.name).can_merge, name: row.name, key, outcome, pr_unchecked: found.is_err(), pr: found.ok().flatten(), open, owner_at: None }
}

pub(super) async fn finish(st: &Arc<AppState>, night: &Night) -> Result<(), String> {
    let produced = st.list.snapshot().await.map_err(|error| error.code.to_owned())?;
    // Logo depois de o servidor subir, a lista ainda não diz qual sessão é de convidado.
    if produced.facts.unknown && wall_now() < night.ends_at + LIST_GRACE { return Ok(()); }
    let rows = produced.rows;
    let at = super::home(st);
    let ours: Vec<_> = super::keyed(st, Some(night), &rows).await.into_iter().filter(|(key, row)| super::mine(row) && !night.of(key, &row.name).excluded).collect();
    // A resposta dada depois da última volta do relógio ainda não foi lida.
    for (key, row) in &ours { asks::note_left(st, night, key, row).await; }
    let events: Vec<Event> = blocking({ let (at, id) = (at.clone(), night.id.clone()); move || Journal::new(&at, &id).events() }).await.map_err(|e| e.to_string())?;
    let members = ours.into_iter().map(|(key, row)| {
        let noted = events.iter().any(|event| event.key == key);
        let known = super::lock(&st.night.asks).get(&key).cloned();
        snapshot(night, key, row, noted, known)
    });
    let mut sessions = futures_util::future::join_all(members).await;
    for session in &mut sessions { session.owner_at = super::lock(&st.night.wrote).get(&session.name).copied(); }
    let _changing = st.night.changing.lock().await;
    let ended = night.clone();
    let closed = blocking(move || {
        // O dono pode ter mexido enquanto o relatório era montado.
        let Reading::On(current) = hangar_night::read(&at) else { return Ok(None) };
        if current.id != ended.id { return Ok(None); }
        // A escolha trocada durante a montagem ainda entra.
        let journal = Journal::new(&at, &ended.id);
        let report = hangar_night::build(&ended, &journal.events()?, &sessions, ended.ends_at);
        let reports = ReportStore::new(&at);
        // O anterior que não se lê segura o fechamento, que o app mostra: gravar por cima apagaria o que ele deixou esperando.
        let report = match reports.get(&report.id)? { Some(before) => hangar_night::rejoin(before, report), None => report };
        reports.save(&report)?;
        Night::clear(&at)?;
        // Noite sem nada anotado não tem diário.
        if let Err(error) = journal.remove() && error.kind() != std::io::ErrorKind::NotFound { tracing::warn!(%error, "modo noite: diário não removido"); }
        Ok(Some(report))
    }).await.map_err(|e| e.to_string())?;
    super::lock(&st.night.asks).clear();
    let Some(report) = closed else { return Ok(()) };
    if night.notify {
        match crate::push::send::Sender::from_state(st.clone()) {
            Ok(sender) => sender.night(&report.id),
            Err(code) => tracing::warn!(code, "modo noite: aviso do fim não enviado"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_reply_given_during_the_night_counts_as_finished() {
        let row = |value| serde_json::from_value::<SessionRow>(value).unwrap();
        let done = row(json!({"name": "a", "state": "idle", "last_reply": "Pronto.", "last_reply_at": 50.0}));
        assert_eq!(outcome(&done, 40.0, false), Outcome::Finished("Pronto.".into()));
        assert_eq!(outcome(&done, 60.0, false), Outcome::Quiet);
        assert_eq!(outcome(&done, 40.0, true), Outcome::Quiet);
        assert_eq!(outcome(&row(json!({"name": "a", "state": "working"})), 40.0, false), Outcome::Working);
    }

    #[tokio::test]
    async fn a_question_opened_just_before_the_end_reaches_the_report_unless_the_mode_answered_it() {
        let night = Night { id: "noite-0001".into(), started_at: 0.0, ends_at: 100.0, notify: false, merge_all: false, sessions: Default::default() };
        let row: SessionRow = serde_json::from_value(json!({"name": "a", "state": "awaiting_input", "interaction_id": "p1", "question": "Rodar?"})).unwrap();
        let ask = |answered| asks::Ask { id: "p1".into(), since: 40.0, wait: 120.0, tries: 0, settled: answered, answered, held: false, recommended: false,
            what: asks::What::Owner("permission") };
        let mut found = Vec::new();
        for known in [None, Some(ask(false)), Some(ask(true))] {
            let session = snapshot(&night, "k".into(), row.clone(), false, known).await;
            let report = hangar_night::build(&night, &[], &[session], night.ends_at);
            found.push(report.waiting.into_iter().map(|w| (w.kind, w.detail, w.at)).collect::<Vec<_>>());
        }
        let line = |at| vec![("permission".to_owned(), "Rodar?".to_owned(), at)];
        assert_eq!(found, [line(100.0), line(40.0), Vec::new()]);
    }

    #[tokio::test]
    async fn an_ask_declared_by_a_working_session_reaches_the_report() {
        let night = Night { id: "noite-0001".into(), started_at: 0.0, ends_at: 100.0, notify: false, merge_all: false, sessions: Default::default() };
        let row: SessionRow = serde_json::from_value(json!({"name": "a", "state": "working", "owner_ask": {"reason": "Aprova as telas?", "at": 40.0}})).unwrap();
        let session = snapshot(&night, "k".into(), row, false, None).await;
        let report = hangar_night::build(&night, &[], &[session], night.ends_at);
        assert_eq!(report.waiting.iter().map(|w| (w.detail.as_str(), w.at)).collect::<Vec<_>>(), [("Aprova as telas?", 40.0)]);
        assert_eq!(report.working, ["a"]);
    }

    #[test]
    fn the_headline_is_the_first_sentence_without_markup() {
        assert_eq!(headline("## \n\n**PR aberto** na v1.2 do app. O resto segue abaixo.\n\n- x").as_deref(), Some("PR aberto na v1.2 do app."));
        assert_eq!(headline("Sem ponto final").as_deref(), Some("Sem ponto final"));
        assert_eq!(headline("\n"), None);
        assert_eq!(headline("Ficou para o dono: nada\nPR aberto.").as_deref(), Some("PR aberto."));
    }
}
