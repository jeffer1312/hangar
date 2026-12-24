//! A pergunta aberta de uma sessão: o que ela é, quanto espera e como segue sem o dono.
use std::path::PathBuf;
use std::sync::Arc;

use hangar_api::night::NightChoice;
use hangar_api::session::{OwnerAsk, SessionRow};
use hangar_night::{Event, Journal, Kind, Night};
use serde_json::{Value, json};

use crate::groups::link_state::blocking;
use crate::interactions::InteractionKind;
use crate::routes::AppState;
use crate::state::monitor::wall_now;

/// O dono ainda pode estar por perto.
const WAIT: f64 = 120.0;
/// Ele escreveu nesta sessão durante a noite, ou quem responde primeiro é outra sessão (o pai, o condutor).
const LONG_WAIT: f64 = 900.0;
/// Quanto antes da noite a filha ainda pode ter perguntado: na mais antiga o pai já seguiu sem a resposta.
const CHILD_RECENT: f64 = 3600.0;
const RETRY: f64 = 30.0;
const MAX_TRIES: u8 = 3;
const QUESTION_CHARS: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum What {
    /// Formulário com opções, respondido pelo `/answer`.
    Form(Value),
    /// Opções em letras no fim da resposta, ou o pedido que a sessão declarou; quem responde é uma mensagem.
    Letters,
    /// Permissão, menu ou pergunta que o servidor não sabe responder.
    Owner(&'static str),
}

impl What {
    /// O `kind` do relatório quando a pergunta fica para o dono.
    pub(super) fn key(&self) -> &'static str { if let Self::Owner(what) = self { what } else { "question" } }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ask {
    pub id: String,
    pub since: f64,
    pub wait: f64,
    pub tries: u8,
    /// Já respondida ou anotada: espera sair da lista.
    pub settled: bool,
    /// O modo respondeu: não espera o dono, mesmo que a lista ainda a mostre.
    pub answered: bool,
    /// O pai ainda vai ler: sem contagem na tela até ele parar.
    pub held: bool,
    pub recommended: bool,
    pub what: What,
}

impl Ask {
    pub(super) fn deadline(&self) -> f64 { self.since + self.wait }
    pub(super) fn counts_down(&self) -> bool { !self.settled && !self.held && !matches!(self.what, What::Owner(_)) }
    pub(super) fn due(&self, now: f64) -> bool { !self.settled && !self.held && now >= self.deadline() + f64::from(self.tries) * RETRY }
}

/// A pergunta que a linha mostra agora, com o id que a distingue da seguinte.
pub(super) fn open(row: &SessionRow, started_at: f64) -> Option<(String, What)> {
    if let Some(form) = &row.ask_form {
        let id = form["interaction_id"].as_str().filter(|id| !id.is_empty());
        let secret = form["questions"].as_array().is_some_and(|qs| qs.iter().any(|q| q["isSecret"] == true));
        return Some(match id {
            Some(id) if !secret => (id.to_owned(), What::Form(form.clone())),
            _ => (id.unwrap_or("form").to_owned(), What::Owner(if secret { "secret" } else { "question" })),
        });
    }
    if row.state == "awaiting_input" {
        let id = row.interaction_id.clone().filter(|id| !id.is_empty());
        let what = What::Owner(if id.is_some() { "permission" } else { "question" });
        return Some((id.unwrap_or_else(|| format!("text:{}", row.question.as_deref().unwrap_or_default())), what));
    }
    if row.awaiting_reply || (row.awaiting_parent && row.last_reply_at.is_some_and(|at| at >= started_at - CHILD_RECENT)) {
        // O pedido declarado pela sessão se distingue pela hora dele: a resposta que ele cobre pode ser a mesma de antes.
        let id = row.owner_ask.as_ref().map_or_else(|| format!("reply:{}", row.last_reply_at.unwrap_or_default()), declared_id);
        return Some((id, What::Letters));
    }
    None
}

/// Filha e papel de orquestração têm quem responda por elas antes do modo.
pub(super) fn wait_of(row: &SessionRow, owner_wrote: bool) -> f64 {
    if owner_wrote || row.linked_by.is_some() || row.orq_arbiter.is_some() { LONG_WAIT } else { WAIT }
}

/// Cada pergunta do formulário com a opção recomendada; sem ela, a sessão decide.
pub(super) struct Part { pub question: String, pub options: Vec<String>, pub answer: Option<String>, body: Value }

pub(super) fn parts(form: &Value) -> Vec<Part> {
    form["questions"].as_array().into_iter().flatten().map(|q| {
        let options: Vec<String> = q["options"].as_array().into_iter().flatten().filter_map(|o| o["label"].as_str().map(str::to_owned)).collect();
        let multi = q["multiSelect"] == true;
        let marked: Vec<usize> = if multi {
            options.iter().enumerate().filter(|(_, label)| hangar_night::marked(label)).map(|(i, _)| i).collect()
        } else { hangar_night::pick(options.iter().map(String::as_str)).into_iter().collect() };
        let labels: Vec<&str> = marked.iter().map(|i| options[*i].as_str()).collect();
        let body = if marked.is_empty() { json!({"kind": "text", "value": hangar_night::DECIDE, "type_index": options.len()}) }
            else { json!({"kind": "option", "indices": marked, "multi": multi, "labels": labels}) };
        let answer = (!labels.is_empty()).then(|| labels.join(", "));
        Part { question: cut(q["question"].as_str().unwrap_or_default()), answer, body, options }
    }).collect()
}

pub(super) fn cut(text: &str) -> String {
    // O texto vai ao diário e ao relatório, que ficam em disco.
    let text = hangar_core::secrets::scrub(text.trim());
    if text.chars().count() <= QUESTION_CHARS { return text.into_owned(); }
    text.chars().take(QUESTION_CHARS).chain(['…']).collect()
}

/// A pergunta no fim de uma resposta: a última linha com interrogação; sem ela, a última que não é opção.
fn asked(markdown: &str) -> String {
    let lines = || markdown.lines().map(str::trim).filter(|line| !line.is_empty());
    let found = lines().rfind(|line| line.contains('?') && hangar_api::lettered::option_letter(line).is_none())
        .or_else(|| lines().rfind(|line| hangar_api::lettered::option_letter(line).is_none())).unwrap_or_default();
    cut(&crate::list::reply::plain_text(found))
}

/// O texto cru da última resposta: a linha da lista tira a marcação que separa as opções.
pub(super) async fn last_reply(row: &SessionRow) -> std::io::Result<Option<String>> {
    let Some(provider) = crate::transcript::Provider::parse(&row.provider) else { return Ok(None) };
    let Some(jsonl) = row.jsonl.clone().filter(|jsonl| !jsonl.is_empty()).map(PathBuf::from) else { return Ok(None) };
    blocking(move || crate::list::reply::last_reply_text(provider, &jsonl)).await
}

pub(super) fn declared_id(ask: &OwnerAsk) -> String { format!("ask:{}", ask.at) }

fn declared(row: &SessionRow) -> Option<&str> { row.owner_ask.as_ref().map(|ask| ask.reason.as_str()) }

/// O que a pergunta em letras responde: as recomendadas, ou a sessão decide. As letras podem ser de outro assunto que não o
/// pedido declarado, então o relatório mostra os dois.
fn lettered(markdown: &str, declared: Option<&str>) -> (String, NightChoice) {
    match (hangar_night::lettered(markdown), declared) {
        (Some((reply, chosen)), declared) => {
            let question = declared.map_or_else(|| asked(markdown), |reason| cut(&format!("{reason} · {}", asked(markdown))));
            (reply, NightChoice { question, answer: Some(cut(&chosen.join(" · "))), ..NightChoice::default() })
        }
        (None, Some(reason)) => (format!("{}\n\nO pedido em aberto: {reason}", hangar_night::DECIDE), NightChoice { question: cut(reason), ..NightChoice::default() }),
        (None, None) => (hangar_night::DECIDE.to_owned(), NightChoice { question: asked(markdown), ..NightChoice::default() }),
    }
}

/// O que o relatório mostra da pergunta que ficou para o dono.
pub(super) async fn detail(row: &SessionRow, what: &What) -> String {
    match what {
        What::Form(form) => parts(form).into_iter().map(|part| part.question).collect::<Vec<_>>().join(" · "),
        What::Letters => match declared(row) {
            Some(reason) => cut(reason),
            None => last_reply(row).await.ok().flatten().map(|text| asked(&text)).unwrap_or_default(),
        },
        What::Owner(_) => cut(row.question.as_deref().or(row.label.as_deref()).unwrap_or_default()),
    }
}

pub(super) fn has_recommended(what: &What, reply: Option<&str>) -> bool {
    match what {
        What::Form(form) => { let parts = parts(form); !parts.is_empty() && parts.iter().all(|part| part.answer.is_some()) }
        What::Letters => reply.is_some_and(|text| hangar_night::lettered(text).is_some()),
        What::Owner(_) => false,
    }
}

/// Responde como o dono responderia. `Err` leva o código da recusa.
pub(super) async fn answer(st: &Arc<AppState>, night: &Night, key: &str, row: &SessionRow, ask: &Ask) -> Result<(), String> {
    let choices = match &ask.what {
        What::Owner(_) => return Ok(()),
        What::Form(form) => {
            // Só pergunta: permissão e menu nunca se respondem sozinhos.
            if crate::mcp::tools::interaction_kind_for(st, &row.name, &ask.id).await != Some(InteractionKind::Question) { return Err("night_not_a_question".into()); }
            let parts = parts(form);
            if parts.is_empty() { return Err("night_form_empty".into()); }
            let answers: Vec<&Value> = parts.iter().map(|part| &part.body).collect();
            let (status, reply) = crate::session_write::answer::answer_as_owner(st, &row.name, &json!({"answers": answers, "interaction_id": ask.id})).await;
            if !status.is_success() { return Err(reply["detail"]["code"].as_str().unwrap_or("night_answer_refused").to_owned()); }
            parts.into_iter().map(|part| NightChoice { question: part.question, answer: part.answer, options: part.options, ..NightChoice::default() }).collect()
        }
        What::Letters => {
            let text = last_reply(row).await.map_err(|_| "night_reply_unreadable")?.ok_or("night_reply_missing")?;
            let (reply, choice) = lettered(&text, declared(row));
            let reply = if row.awaiting_parent { hangar_night::child_answer(&reply) } else { reply };
            let sent_at = wall_now();
            crate::session_write::input::send_text(st, &row.name, &reply).await?;
            // Sem isto o pedido declarado seria respondido de novo na parada seguinte. O formulário não o encerra: é outra pergunta.
            if row.owner_ask.is_some() { crate::owner_ask::answered(st, &row.name, sent_at).await; }
            vec![choice]
        }
    };
    let now = wall_now();
    for mut choice in choices {
        (choice.id, choice.key, choice.session, choice.at) = (crate::mods::state::random_hex(8), key.to_owned(), row.name.clone(), now);
        let kind = Kind::Choice { id: choice.id.clone(), question: choice.question.clone(), answer: choice.answer.clone(), options: choice.options.clone() };
        journal(st, night, key, &row.name, kind).await;
        note(st, &night.id, &choice).await;
    }
    Ok(())
}

pub(super) async fn journal(st: &AppState, night: &Night, key: &str, session: &str, kind: Kind) {
    let (home, id) = (super::home(st), night.id.clone());
    let event = Event { at: wall_now(), key: key.to_owned(), session: session.to_owned(), kind };
    if let Err(error) = blocking(move || Journal::new(&home, &id).append(&event)).await {
        tracing::warn!(code = "night_journal_failed", session, %error, "modo noite: a linha do relatório não foi gravada");
        st.diag.report(super::DIARY, session, "night_journal_failed", "modo noite: a linha do relatorio nao foi gravada");
    }
}

/// A linha na conversa, com o Trocar. A trocada volta no mesmo lugar.
pub(super) async fn note(st: &AppState, night: &str, choice: &NightChoice) {
    let text = match (&choice.changed_to, &choice.answer) {
        (Some(new), _) => format!("Modo noite: você trocou a escolha para “{new}”."),
        (None, Some(answer)) => format!("Modo noite: seguiu “{answer}”, a recomendada."),
        (None, None) => "Modo noite: a sessão decidiu sozinha.".to_owned(),
    };
    let meta = json!({"kind": "night_choice", "report_id": night, "choice_id": choice.id, "at": choice.at, "question": choice.question,
        "answer": choice.answer, "options": choice.options, "changed_to": choice.changed_to});
    let (entry, call) = (format!("night:{}", choice.id), format!("night-note:{}", crate::mods::state::random_hex(8)));
    if let Err(code) = crate::notice_actions::note(st, &choice.session, &entry, &call, &text, meta).await {
        st.diag.report(super::DIARY, &choice.session, &code, "modo noite: a escolha nao entrou na conversa; segue no relatorio");
    }
}

/// Depois de quantas recusas a pergunta fica para o dono.
pub(super) fn gave_up(ask: &Ask) -> bool { ask.tries >= MAX_TRIES }

#[cfg(test)]
mod tests {
    use super::*;

    fn row(value: Value) -> SessionRow { serde_json::from_value(value).unwrap() }

    fn form(questions: Value) -> Value { json!({"interaction_id": "q1", "questions": questions}) }

    #[test]
    fn a_form_is_answered_and_permission_or_secret_stays_with_the_owner() {
        let asked = form(json!([{"question": "Qual?", "options": [{"label": "A"}]}]));
        assert_eq!(open(&row(json!({"name": "a", "state": "awaiting_input", "ask_form": asked})), 0.0), Some(("q1".into(), What::Form(asked))));
        let secret = form(json!([{"question": "Token?", "isSecret": true}]));
        assert_eq!(open(&row(json!({"name": "a", "state": "awaiting_input", "ask_form": secret})), 0.0).unwrap().1, What::Owner("secret"));
        assert_eq!(open(&row(json!({"name": "a", "state": "awaiting_input", "interaction_id": "p1"})), 0.0).unwrap().1, What::Owner("permission"));
        assert_eq!(open(&row(json!({"name": "a", "state": "idle"})), 0.0), None);
        assert_eq!(open(&row(json!({"name": "a", "state": "idle", "awaiting_reply": true, "last_reply_at": 7.0})), 0.0).unwrap().1, What::Letters);
        let child = SessionRow { awaiting_parent: true, ..row(json!({"name": "a", "state": "idle", "linked_by": "pai", "last_reply_at": 7.0})) };
        assert_eq!(open(&child, 0.0), Some(("reply:7".into(), What::Letters)), "o pai pode não responder");
        assert_eq!(open(&child, 86_400.0), None, "a pergunta de dias atrás fica como está");
        let declared = row(json!({"name": "a", "state": "idle", "awaiting_reply": true, "last_reply_at": 7.0, "owner_ask": {"reason": "Posso abrir o PR?", "at": 9.0}}));
        assert_eq!(open(&declared, 0.0), Some(("ask:9".into(), What::Letters)));
    }

    #[test]
    fn the_recommended_option_goes_and_without_one_the_session_decides() {
        let parts = parts(&form(json!([
            {"question": "Quantas?", "options": [{"label": "Uma (Recomendado)"}, {"label": "Duas"}]},
            {"question": "Quais?", "multiSelect": true, "options": [{"label": "X (Recommended)"}, {"label": "Y"}, {"label": "Z (Recommended)"}]},
            {"question": "Cor?", "options": [{"label": "Azul"}, {"label": "Verde"}]}])));
        assert_eq!(parts[0].body, json!({"kind": "option", "indices": [0], "multi": false, "labels": ["Uma (Recomendado)"]}));
        assert_eq!(parts[1].body["indices"], json!([0, 2]));
        assert_eq!((parts[2].answer.as_ref(), &parts[2].body["kind"], &parts[2].body["type_index"]), (None, &json!("text"), &json!(2)));
    }

    #[test]
    fn a_session_with_someone_else_to_answer_waits_longer() {
        assert_eq!(wait_of(&row(json!({"name": "a"})), false), WAIT);
        assert_eq!(wait_of(&row(json!({"name": "a"})), true), LONG_WAIT);
        assert_eq!(wait_of(&row(json!({"name": "a", "linked_by": "pai"})), false), LONG_WAIT);
    }

    #[test]
    fn an_ask_is_due_at_its_hour_and_each_refusal_delays_the_next_try() {
        let ask = Ask { id: "q".into(), since: 100.0, wait: WAIT, tries: 0, settled: false, answered: false, held: false, recommended: true, what: What::Letters };
        assert!(!ask.due(219.0) && ask.due(220.0));
        let refused = Ask { tries: 1, ..ask.clone() };
        assert!(!refused.due(249.0) && refused.due(250.0));
        assert!(!Ask { held: true, ..ask.clone() }.due(1e9) && !Ask { held: true, ..ask.clone() }.counts_down());
        assert!(!Ask { settled: true, ..ask }.due(1e9));
    }

    #[test]
    fn the_letters_follow_the_recommended_and_keep_the_question() {
        let (reply, choice) = lettered("Achei dois jeitos. Como sigo?\n\n- **A) Corrigir agora (Recomendado)** — só aqui\n- **B) Abrir tarefa** — depois", None);
        assert_eq!(reply, "A");
        assert!(choice.question.ends_with("Como sigo?") && choice.answer.unwrap().contains("Corrigir agora"));
        let (reply, choice) = lettered("Como sigo?\n\n- **A) Corrigir** — só aqui\n- **B) Abrir tarefa** — depois", None);
        assert_eq!((reply.as_str(), choice.answer), (hangar_night::DECIDE, None));
        let (reply, choice) = lettered("Deixei tudo pronto.", Some("Posso abrir o PR?"));
        assert!(reply.starts_with(hangar_night::DECIDE) && reply.ends_with("Posso abrir o PR?"));
        assert_eq!(choice.question, "Posso abrir o PR?");
        let (reply, choice) = lettered("Como sigo?\n\n- **A) Corrigir (Recomendado)** — só aqui\n- **B) Abrir tarefa** — depois", Some("Aprova as telas?"));
        assert_eq!(reply, "A");
        assert!(choice.question.contains("Aprova as telas?") && choice.question.contains("Como sigo?"));
    }
}
