//! O fim da noite: o retrato de cada sessão, o relatório e o aviso no celular.
use std::sync::Arc;
use std::time::Duration;

use hangar_api::night::NightPr;
use hangar_api::session::SessionRow;
use hangar_night::{Event, Finish, Journal, Night, Outcome, Reading, ReportStore};

use super::asks;
use crate::groups::link_state::blocking;
use crate::routes::AppState;

/// O provedor de PR fora do ar não segura o relatório.
const PR_DEADLINE: Duration = Duration::from_secs(20);

/// A sessão que terminou algo depois de o modo ligar. Pergunta aberta não é fim.
fn outcome(row: &SessionRow, started_at: f64, open: bool) -> Outcome {
    if open { return Outcome::Quiet; }
    if row.state == "working" { return Outcome::Working; }
    if row.last_reply_at.is_some_and(|at| at >= started_at) { Outcome::Finished(asks::cut(row.last_reply.as_deref().unwrap_or_default())) } else { Outcome::Quiet }
}

/// A primeira frase da resposta, que é onde a sessão diz o que fez.
fn headline(markdown: &str) -> Option<String> {
    let line = markdown.lines().map(crate::list::reply::plain_text).find(|line| !line.is_empty())?;
    let end = line.char_indices().zip(line.chars().skip(1).chain([' '])).find(|((_, c), next)| matches!(c, '.' | '!' | '?') && *next == ' ')
        .map_or(line.len(), |((at, c), _)| at + c.len_utf8());
    Some(asks::cut(&line[..end]))
}

async fn pr_of(st: &Arc<AppState>, row: &SessionRow) -> Option<NightPr> {
    let dir = row.git_cwd.as_deref().or(row.worktree_path.as_deref()).or(row.cwd.as_deref()).filter(|dir| !dir.is_empty())?;
    tokio::time::timeout(PR_DEADLINE, crate::reviews::latest(st, dir)).await.ok().flatten()
}

async fn snapshot(st: &Arc<AppState>, night: &Night, key: String, row: SessionRow, noted: bool) -> Finish {
    let open = asks::open(&row).map(|(id, _)| id);
    let mut outcome = outcome(&row, night.started_at, open.is_some());
    if matches!(outcome, Outcome::Finished(_)) && let Some(line) = asks::last_reply(&row).await.ok().flatten().as_deref().and_then(headline) {
        outcome = Outcome::Finished(line);
    }
    let pr = if noted || matches!(outcome, Outcome::Finished(_)) { pr_of(st, &row).await } else { None };
    Finish { can_merge: night.of(&key).can_merge, name: row.name, key, outcome, pr, open }
}

pub(super) async fn finish(st: &Arc<AppState>, night: &Night) -> Result<(), String> {
    let rows = st.list.snapshot().await.map_err(|error| error.code.to_owned())?.rows;
    let at = super::home(st);
    let events: Vec<Event> = blocking({ let (at, id) = (at.clone(), night.id.clone()); move || Journal::new(&at, &id).events() }).await.map_err(|e| e.to_string())?;
    let members = super::keyed(st, &rows).await.into_iter().filter(|(key, row)| super::mine(row) && !night.of(key).excluded)
        .map(|(key, row)| { let noted = events.iter().any(|event| event.key == key); snapshot(st, night, key, row, noted) });
    let sessions = futures_util::future::join_all(members).await;
    let _changing = st.night.changing.lock().await;
    let ended = night.clone();
    let closed = blocking(move || {
        // O dono pode ter mexido enquanto o relatório era montado.
        let Reading::On(current) = hangar_night::read(&at) else { return Ok(None) };
        if current.id != ended.id { return Ok(None); }
        // A escolha trocada durante a montagem ainda entra.
        let journal = Journal::new(&at, &ended.id);
        let report = hangar_night::build(&ended, &journal.events()?, &sessions, ended.ends_at);
        ReportStore::new(&at).save(&report)?;
        Night::clear(&at)?;
        // Noite sem nada anotado não tem diário.
        if let Err(error) = journal.remove() && error.kind() != std::io::ErrorKind::NotFound { tracing::warn!(%error, "modo noite: diário não removido"); }
        Ok(Some(report))
    }).await.map_err(|e| e.to_string())?;
    super::lock(&st.night.asks).clear();
    let Some(report) = closed else { return Ok(()) };
    if night.notify {
        match crate::push::send::Sender::from_state(st.clone()) {
            Ok(sender) => sender.night(&st.current_server_id(), &report.id),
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

    #[test]
    fn the_headline_is_the_first_sentence_without_markup() {
        assert_eq!(headline("## \n\n**PR aberto** na v1.2 do app. O resto segue abaixo.\n\n- x").as_deref(), Some("PR aberto na v1.2 do app."));
        assert_eq!(headline("Sem ponto final").as_deref(), Some("Sem ponto final"));
        assert_eq!(headline("\n"), None);
    }
}
