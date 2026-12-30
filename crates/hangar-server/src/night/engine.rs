//! O relógio do modo: olha as sessões, segue a pergunta que venceu e fecha a noite na hora.
use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt;
use hangar_api::session::SessionRow;
use hangar_night::{Event, Journal, Kind, Night, Reading};

use super::asks::{self, Ask, What};
use crate::groups::link_state::blocking;
use crate::list::hub::InternalSubscription;
use crate::routes::AppState;
use crate::state::monitor::wall_now;

const TICK: Duration = Duration::from_secs(5);
/// Desligado, só confere se o arquivo apareceu; quem liga pela rota acorda na hora.
const OFF_CHECK: Duration = Duration::from_secs(60);
const FIRST_LIST: Duration = Duration::from_secs(10);
/// A sessão que só pergunta sem recomendada pararia de trabalhar e gastaria a noite em conversa.
const MAX_DECIDES: u8 = 5;

pub(crate) fn spawn(st: Arc<AppState>, restoration: crate::startup::Readiness) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if !crate::startup::restored(&st, &restoration).await {
            tracing::warn!(code = "night_restoration_timeout", "restauro das sessões sem fim; o modo noite segue sem ele");
        }
        let mut list = None;
        loop {
            let on = AssertUnwindSafe(round(&st, &mut list)).catch_unwind().await.unwrap_or_else(|_| {
                tracing::error!(code = "night_round_panicked", "modo noite: a rodada caiu; a próxima segue");
                true
            });
            if !on { list = None; }
            let _ = tokio::time::timeout(if on { TICK } else { OFF_CHECK }, st.night.wake.notified()).await;
        }
    })
}

/// Uma rodada; `false` com o modo desligado.
async fn round(st: &Arc<AppState>, list: &mut Option<InternalSubscription>) -> bool {
    let at = super::home(st);
    let night = match blocking(move || Ok(hangar_night::read(&at))).await {
        Ok(Reading::Off) => { super::release(st).await; return false }
        Ok(Reading::On(night)) => night,
        Ok(Reading::Unreadable) | Err(_) => {
            if crate::warn_limit::allow(None, "night_state_unreadable") {
                tracing::warn!(code = "night_state_unreadable", "modo noite: estado ilegível; as travas seguem até o dono desligar");
            }
            return true;
        }
    };
    if wall_now() >= night.ends_at {
        super::release(st).await;
        let failed = AssertUnwindSafe(super::finish::finish(st, &night)).catch_unwind().await
            .unwrap_or_else(|_| Err("a montagem do relatório caiu".to_owned())).err();
        if let Some(why) = &failed && crate::warn_limit::allow(Some(why), "night_finish_failed") {
            tracing::warn!(code = "night_finish_failed", %why, "modo noite: o relatório não fechou; tenta de novo");
        }
        *super::lock(&st.night.unfinished) = failed.map(|why| (night.id.clone(), why));
        return true;
    }
    resume(st, &night).await;
    let sub = list.get_or_insert_with(|| st.hub.subscribe_internal(&st.list, &st.devices, &st.diag));
    let Some(rows) = sub.wait_rows(FIRST_LIST).await else { return true };
    let rows = super::keyed(st, Some(&night), &rows).await;
    remember(st, &night, &rows).await;
    // A sessão fechada durante a noite sai das perguntas em espera.
    super::lock(&st.night.asks).retain(|key, _| rows.iter().any(|(found, _)| found == key));
    // Quem recebeu resposta nesta rodada voltou a trabalhar, e `rows` ainda o mostra parado: o pai vem antes da filha.
    let mut answered = HashSet::new();
    let mut turn: Vec<_> = rows.iter().filter(|(key, row)| super::mine(row) && !night.of(key, &row.name).excluded).collect();
    turn.sort_by_key(|(_, row)| depth(row, &rows));
    for (key, row) in turn {
        let held = parent_reads(row, &rows, &answered);
        let read = asks::note_left(st, &night, key, row).await;
        if follow(st, &night, key, row, held).await { answered.insert(row.name.as_str()); continue; }
        // A mãe que espera uma filha trabalhando não está parada.
        let waits = rows.iter().any(|(_, child)| child.state == "working" && child.linked_by.as_ref() == Some(&row.name));
        if read.is_some_and(|read| !read.closed) && !waits { asks::nudge(st, &night, key, row).await; }
    }
    true
}

/// O servidor que voltou no meio da noite conta pelo diário o que cada sessão já decidiu.
async fn resume(st: &AppState, night: &Night) {
    if super::lock(&st.night.following).as_ref() == Some(&night.id) { return; }
    let (at, id) = (super::home(st), night.id.clone());
    match blocking(move || Journal::new(&at, &id).events()).await {
        Ok(events) => {
            *super::lock(&st.night.decided) = decided(&events);
            *super::lock(&st.night.following) = Some(night.id.clone());
        }
        Err(error) => if crate::warn_limit::allow(None, "night_journal_failed") {
            tracing::warn!(code = "night_journal_failed", %error, "modo noite: diário sem leitura; a conta do que cada sessão decidiu recomeça");
        }
    }
}

fn decided(events: &[Event]) -> HashMap<String, u8> {
    let mut found: HashMap<String, u8> = HashMap::new();
    for event in events.iter().filter(|event| matches!(event.kind, Kind::Choice { answer: None, .. })) {
        let count = found.entry(event.key.clone()).or_default();
        *count = count.saturating_add(1);
    }
    found
}

/// Nome trocado, sessão nova e convidado novo entram no arquivo que os hooks leem.
async fn remember(st: &AppState, night: &Night, rows: &[(String, SessionRow)]) {
    if super::refreshed(night, rows).is_none() { return; }
    let _changing = st.night.changing.lock().await;
    let (at, rows) = (super::home(st), rows.to_vec());
    let written = blocking(move || match hangar_night::read(&at) {
        Reading::On(fresh) => super::refreshed(&fresh, &rows).map_or(Ok(()), |next| next.save(&at)),
        _ => Ok(()),
    }).await;
    if let Err(error) = written { tracing::warn!(code = "night_state_write_failed", %error, "modo noite: as sessões novas não foram gravadas"); }
}

/// Quantas sessões há acima desta: a neta vem depois da filha.
fn depth(row: &SessionRow, rows: &[(String, SessionRow)]) -> usize {
    let above = |row: &SessionRow| rows.iter().map(|(_, other)| other).find(|other| row.linked_by.as_ref() == Some(&other.name));
    std::iter::successors(above(row), |row| above(row)).take(rows.len()).count()
}

/// O pai trabalha ou tem recado na fila: ainda vai ler a pergunta da filha, e a escolha do modo poderia contrariar a dele.
fn parent_reads(row: &SessionRow, rows: &[(String, SessionRow)], answered: &HashSet<&str>) -> bool {
    row.awaiting_parent && rows.iter().any(|(_, parent)| row.linked_by.as_ref() == Some(&parent.name)
        && (parent.state == "working" || parent.queue_waiting > 0 || answered.contains(parent.name.as_str())))
}

/// `true`: respondeu agora.
async fn follow(st: &Arc<AppState>, night: &Night, key: &str, row: &SessionRow, held: bool) -> bool {
    let Some((id, what)) = asks::open(row, night.started_at) else { super::lock(&st.night.asks).remove(key); return false };
    let mut sent = false;
    let known = super::lock(&st.night.asks).get(key).filter(|ask| ask.id == id).cloned();
    let mut ask = match known {
        Some(ask) => ask,
        None => {
            let reply = if what == What::Letters { asks::last_reply(row).await.ok().flatten() } else { None };
            Ask { id, since: wall_now(), wait: 0.0, tries: 0, settled: false, answered: false, held, recommended: asks::has_recommended(&what, reply.as_deref()), what }
        }
    };
    ask.wait = asks::wait_of(row, super::lock(&st.night.wrote).contains_key(&row.name));
    ask.held = held;
    if ask.due(wall_now()) {
        let tired = !ask.recommended && super::lock(&st.night.decided).get(key).is_some_and(|n| *n >= MAX_DECIDES);
        let refused = if tired || matches!(ask.what, What::Owner(_)) { true } else {
            match asks::answer(st, night, key, row, &ask).await {
                Ok(went) => {
                    if !ask.recommended { *super::lock(&st.night.decided).entry(key.to_owned()).or_default() += 1; }
                    (ask.settled, ask.answered, sent) = (true, true, went);
                    false
                }
                Err(code) => {
                    st.diag.report(super::DIARY, &row.name, &code, "modo noite: a pergunta nao foi respondida");
                    ask.tries += 1;
                    asks::gave_up(&ask)
                }
            }
        };
        if refused {
            let detail = asks::detail(row, &ask.what).await;
            asks::journal(st, night, key, &row.name, Kind::Open { what: ask.what.key().to_owned(), detail, interaction: ask.id.clone() }).await;
            ask.settled = true;
        }
    }
    super::lock(&st.night.asks).insert(key.to_owned(), ask);
    sent
}

/// A sessão no meio do turno só leria a regra no pedido seguinte, que ninguém vai fazer. Todas de uma vez: a entrega lenta
/// de uma deixaria as outras trabalhando sem a regra.
pub(super) async fn tell(st: &AppState, busy: Vec<(String, String, bool)>) {
    futures_util::future::join_all(busy.into_iter().map(|(key, name, can_merge)| async move {
        let text = format!("{}\n\nSiga o que já estava fazendo; se já terminou, não comece trabalho novo.", hangar_night::rule(can_merge));
        if let Err(code) = crate::session_write::input::send_text(st, &name, &text).await {
            return st.diag.report(super::DIARY, &name, &code, "modo noite: a regra nao chegou a sessao que trabalhava");
        }
        super::told(&super::home(st), &key).await;
    })).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_question_waits_while_the_parent_can_still_read_it() {
        let row = |value: serde_json::Value| -> SessionRow { serde_json::from_value(value).unwrap() };
        let child = SessionRow { awaiting_parent: true, ..row(serde_json::json!({"name": "filha", "state": "idle", "linked_by": "pai"})) };
        let reads = |parent: serde_json::Value| parent_reads(&child, &[("k".into(), row(parent))], &HashSet::new());
        assert!(reads(serde_json::json!({"name": "pai", "state": "working"})));
        assert!(reads(serde_json::json!({"name": "pai", "state": "idle", "queue_waiting": 1})));
        assert!(!reads(serde_json::json!({"name": "pai", "state": "idle"})));
        assert!(!reads(serde_json::json!({"name": "outra", "state": "working"})));
        let idle = [("k".to_owned(), row(serde_json::json!({"name": "pai", "state": "idle"})))];
        assert!(parent_reads(&child, &idle, &HashSet::from(["pai"])), "respondido nesta rodada, ele volta a trabalhar");
    }

    #[test]
    fn a_session_comes_after_every_one_above_it() {
        let row = |name: &str, by: Option<&str>| -> (String, SessionRow) {
            (name.to_owned(), serde_json::from_value(serde_json::json!({"name": name, "state": "idle", "linked_by": by})).unwrap())
        };
        let rows = [row("neta", Some("filha")), row("filha", Some("pai")), row("pai", None), row("x", Some("y")), row("y", Some("x"))];
        let found: Vec<usize> = rows.iter().map(|(_, row)| depth(row, &rows)).collect();
        assert_eq!(found[..3], [2, 1, 0]);
    }

    #[test]
    fn the_journal_tells_how_many_times_each_session_decided_alone() {
        let choice = |key: &str, answer: Option<&str>| Event { at: 1.0, key: key.into(), session: key.into(),
            kind: Kind::Choice { id: "c".into(), question: String::new(), answer: answer.map(str::to_owned), options: Vec::new() } };
        let found = decided(&[choice("a", None), choice("a", Some("main")), choice("b", None), choice("b", None)]);
        assert_eq!((found["a"], found["b"], found.len()), (1, 2, 2));
    }
}
