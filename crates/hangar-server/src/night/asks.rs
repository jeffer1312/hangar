//! A pergunta aberta de uma sessão: o que ela é, quanto espera e como segue sem o dono.
use std::path::PathBuf;
use std::sync::Arc;

use hangar_api::night::NightChoice;
use hangar_api::session::{OwnerAsk, SessionRow};
use hangar_night::{Event, Journal, Kind, Left, Night, Picked};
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

/// As perguntas que o modo respondeu numa sessão durante a noite, na ordem, para casar com o que ela fizer delas.
#[derive(Debug, Default)]
pub(super) struct Batch(Vec<Item>);

#[derive(Debug)]
struct Item {
    choice: String,
    sent_at: f64,
    /// Foi a única da mensagem: a sessão pode citá-la de qualquer jeito.
    alone: bool,
    /// Como a linha `Ficou para o dono` a cita.
    mark: String,
    question: String,
    option: Option<String>,
    /// O que a sessão disse ao deixá-la para o dono.
    left: String,
}

impl Item {
    fn new(choice: String, picked: Option<Picked>, sent_at: f64, alone: bool) -> Self {
        let (mark, question, option) = match picked {
            Some(p) => (p.number.map_or_else(|| p.letter.to_string(), |n| n.to_string()), asked(&p.source), Some(p.option)),
            None => (hangar_night::WHOLE.to_owned(), String::new(), None),
        };
        Self { choice, sent_at, alone, mark, question, option, left: String::new() }
    }

    /// A pergunta costuma voltar com outras palavras e a mesma opção. "Sim", sem descrição, serve a qualquer pergunta.
    fn same(&self, picked: &Picked) -> bool {
        self.option.as_ref() == Some(&picked.option) && (picked.option.contains(['—', '–']) || self.question == asked(&picked.source))
    }

    /// Anota de novo a cada resposta: o dono pode ter escrito outra coisa no meio, e a pergunta segue esperando.
    fn leave(&mut self, detail: &str) -> Kind {
        if !detail.is_empty() { self.left = cut(detail); }
        Kind::Left { detail: self.left.clone(), choice: Some(self.choice.clone()) }
    }
}

impl Batch {
    /// O que as linhas `Ficou para o dono` de uma resposta deixam. A que não cita pergunta é outro assunto.
    fn said(&mut self, at: f64, lines: &[Left]) -> Vec<Kind> {
        let mut found = Vec::new();
        for line in lines {
            let before = found.len();
            for mark in &line.about {
                // O número se repete de uma mensagem para outra: vale a mais recente.
                let last = self.0.iter().rposition(|item| at >= item.sent_at && item.mark == *mark)
                    .or_else(|| self.0.iter().rposition(|item| at >= item.sent_at).filter(|i| self.0[*i].alone));
                if let Some(i) = last { found.push(self.0[i].leave(&line.text)); }
            }
            if found.len() == before { found.push(Kind::Left { detail: cut(&line.text), choice: None }); }
        }
        found
    }

    /// Tira das perguntas as que o modo acabou de responder: a sessão não seguiu, e elas são do dono.
    fn drop_repeated(&mut self, picked: &mut Vec<Picked>) -> Vec<Kind> {
        let mut found = Vec::new();
        picked.retain(|p| {
            let Some(item) = self.0.iter_mut().rfind(|item| item.same(p)) else { return true };
            found.push(item.leave(""));
            false
        });
        found
    }
}

/// A última resposta de uma sessão, lida uma vez.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Read {
    at: f64,
    /// Terminou com a linha, mesmo dizendo "nada": não há o que cobrar.
    pub closed: bool,
}

/// Lê a última resposta da sessão e anota o que ela deixou para o dono durante a noite; `None` sem resposta lida.
pub(super) async fn note_left(st: &AppState, night: &Night, key: &str, row: &SessionRow) -> Option<Read> {
    let at = row.last_reply_at.filter(|at| *at >= night.started_at - RECENT && row.state != "working")?;
    if let Some(read) = super::lock(&st.night.read).get(key).filter(|read| read.at == at) { return Some(*read); }
    let text = match last_reply(row).await {
        Ok(text) => text?,
        Err(error) => {
            if crate::warn_limit::allow(Some(&row.name), "night_reply_unreadable") {
                tracing::warn!(code = "night_reply_unreadable", session = %row.name, %error, "modo noite: a resposta não foi lida; tenta de novo");
            }
            return None;
        }
    };
    let read = Read { at, closed: hangar_night::closed(&text) };
    super::lock(&st.night.read).insert(key.to_owned(), read);
    if at >= night.started_at {
        let found = super::lock(&st.night.batches).entry(key.to_owned()).or_default().said(at, &hangar_night::left(&text));
        for kind in found { journal(st, night, key, &row.name, kind).await; }
    }
    Some(read)
}

/// Quanto antes da noite a sessão ainda conta como em uso.
const RECENT: f64 = 86_400.0;
const MAX_NUDGES: u8 = 3;
/// Entre uma cobrança e a seguinte: acordar todas juntas pesaria na máquina.
const NUDGE_GAP: f64 = 60.0;

/// A resposta em que a sessão está parada sem dizer que terminou, quando é hora de cobrar.
fn stalled(row: &SessionRow, started_at: f64, now: f64, owner_at: Option<f64>, before: Option<(u8, f64)>) -> Option<f64> {
    let at = row.last_reply_at.filter(|at| *at >= started_at - RECENT)?;
    let free = row.state == "idle" && row.subagents_running == 0 && row.queue_waiting == 0 && !row.limited && row.problema.is_none()
        && !row.loop_status.as_deref().is_some_and(|s| crate::loops::store::ACTIVE.contains(&s));
    // A filha responde ao pai, a agendada tem o próprio pedido, e a oculta saiu da vista do dono.
    let own = row.linked_by.is_none() && row.scheduled.is_none() && !row.hidden_from_list;
    if !free || !own || open(row, started_at).is_some() { return None; }
    if before.is_some_and(|(times, reply)| times >= MAX_NUDGES || reply == at) { return None; }
    let due = if at < started_at { started_at + WAIT } else { at + LONG_WAIT };
    (now >= due && owner_at.is_none_or(|wrote| now >= wrote + LONG_WAIT)).then_some(at)
}

/// Cobra a sessão parada; uma por vez em toda a máquina.
pub(super) async fn nudge(st: &AppState, night: &Night, key: &str, row: &SessionRow) {
    let now = wall_now();
    if now < *super::lock(&st.night.nudged_at) + NUDGE_GAP { return; }
    let before = super::lock(&st.night.nudged).get(key).copied();
    let owner_at = super::lock(&st.night.wrote).get(&row.name).copied();
    let Some(at) = stalled(row, night.started_at, now, owner_at, before) else { return };
    if crate::list::reply::orq_role(row, &crate::list::hub::current_orq_groups(st)) { return; }
    let (home, asked) = (super::home(st), row.clone());
    if blocking(move || Ok(crate::owner_ask::dismissed(&home, &asked))).await.unwrap_or(true) { return; }
    // Um comando em segundo plano, como a espera do CI, acorda a sessão quando acaba.
    if crate::groups::idle_parent::running(st, row).await == Some(true) { return; }
    *super::lock(&st.night.nudged_at) = now;
    let text = format!("{}\n\n{}", hangar_night::rule(night.of(key, &row.name).can_merge), hangar_night::nudge());
    let sent = crate::session_write::input::send_text(st, &row.name, &text).await;
    // A que não chegou conta, mas a mesma parada pode ser cobrada de novo.
    let reply = if sent.is_ok() { at } else { 0.0 };
    super::lock(&st.night.nudged).insert(key.to_owned(), (before.map_or(0, |(times, _)| times) + 1, reply));
    match sent {
        Ok(_) => super::told(&super::home(st), key).await,
        Err(code) => st.diag.report(super::DIARY, &row.name, &code, "modo noite: a cobranca nao chegou a sessao parada"),
    }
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
    // A resposta vale como do dono: numa pergunta de dias atrás ele já pode ter mudado de ideia.
    let in_use = row.last_reply_at.is_none_or(|at| at >= started_at - RECENT);
    if row.awaiting_reply && in_use || (row.awaiting_parent && row.last_reply_at.is_some_and(|at| at >= started_at - CHILD_RECENT)) {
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

pub(super) fn parts(form: &Value, can_merge: bool) -> Vec<Part> {
    form["questions"].as_array().into_iter().flatten().map(|q| {
        let options: Vec<String> = q["options"].as_array().into_iter().flatten().filter_map(|o| o["label"].as_str().map(str::to_owned)).collect();
        let multi = q["multiSelect"] == true;
        let marked: Vec<usize> = if multi {
            options.iter().enumerate().filter(|(_, label)| hangar_night::marked(label)).map(|(i, _)| i).collect()
        } else { hangar_night::pick(options.iter().map(String::as_str)).into_iter().collect() };
        let labels: Vec<&str> = marked.iter().map(|i| options[*i].as_str()).collect();
        let body = if marked.is_empty() { json!({"kind": "text", "value": hangar_night::decide(can_merge), "type_index": options.len()}) }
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

type Choices = Vec<(NightChoice, Option<Picked>)>;

/// As recomendadas e o que fazer com elas. As letras podem ser de outro assunto que não o pedido declarado, então o relatório
/// mostra os dois.
fn follow(picked: Vec<Picked>, declared: Option<&str>, can_merge: bool) -> (String, Choices) {
    let letters: Vec<String> = picked.iter().map(Picked::reply).collect();
    let choices = picked.into_iter().enumerate().map(|(at, picked)| {
        let question = asked(&picked.source);
        let question = declared.filter(|_| at == 0).map_or_else(|| question.clone(), |reason| cut(&format!("{reason} · {question}")));
        (NightChoice { question, answer: Some(cut(&picked.option)), ..NightChoice::default() }, Some(picked))
    }).collect();
    (format!("{}\n\n{}", letters.join(" "), hangar_night::follow(can_merge)), choices)
}

/// Sem recomendada em toda pergunta, a sessão decide.
fn decide(markdown: &str, declared: Option<&str>, can_merge: bool) -> (String, Choices) {
    let rule = hangar_night::decide(can_merge);
    let (reply, question) = match declared {
        Some(reason) => (format!("{rule}\n\nO pedido em aberto: {reason}"), cut(reason)),
        None => (rule, asked(markdown)),
    };
    (reply, vec![(NightChoice { question, ..NightChoice::default() }, None)])
}

/// O que o relatório mostra da pergunta que ficou para o dono.
pub(super) async fn detail(row: &SessionRow, what: &What) -> String {
    match what {
        What::Form(form) => parts(form, false).into_iter().map(|part| part.question).collect::<Vec<_>>().join(" · "),
        What::Letters => match declared(row) {
            Some(reason) => cut(reason),
            None => last_reply(row).await.ok().flatten().map(|text| asked(&text)).unwrap_or_default(),
        },
        What::Owner(_) => cut(row.question.as_deref().or(row.label.as_deref()).unwrap_or_default()),
    }
}

pub(super) fn has_recommended(what: &What, reply: Option<&str>) -> bool {
    match what {
        What::Form(form) => { let parts = parts(form, false); !parts.is_empty() && parts.iter().all(|part| part.answer.is_some()) }
        What::Letters => reply.is_some_and(|text| hangar_night::lettered(text).is_some()),
        What::Owner(_) => false,
    }
}

/// Responde como o dono responderia; `false` quando só havia pergunta repetida, que fica para ele. `Err` leva o código da recusa.
pub(super) async fn answer(st: &Arc<AppState>, night: &Night, key: &str, row: &SessionRow, ask: &Ask) -> Result<bool, String> {
    let (sent_at, can_merge) = (wall_now(), night.of(key, &row.name).can_merge);
    let choices: Choices = match &ask.what {
        What::Owner(_) => return Ok(false),
        What::Form(form) => {
            // Só pergunta: permissão e menu nunca se respondem sozinhos.
            if crate::mcp::tools::interaction_kind_for(st, &row.name, &ask.id).await != Some(InteractionKind::Question) { return Err("night_not_a_question".into()); }
            let parts = parts(form, can_merge);
            if parts.is_empty() { return Err("night_form_empty".into()); }
            let answers: Vec<&Value> = parts.iter().map(|part| &part.body).collect();
            let (status, reply) = crate::session_write::answer::answer_as_owner(st, &row.name, &json!({"answers": answers, "interaction_id": ask.id})).await;
            if !status.is_success() { return Err(reply["detail"]["code"].as_str().unwrap_or("night_answer_refused").to_owned()); }
            // A resposta de formulário não traz a regra: sem isto a sessão não ouviria que o modo acabou.
            super::told(&super::home(st), key).await;
            parts.into_iter().map(|part| (NightChoice { question: part.question, answer: part.answer, options: part.options, ..NightChoice::default() }, None)).collect()
        }
        What::Letters => {
            let text = last_reply(row).await.map_err(|_| "night_reply_unreadable")?.ok_or("night_reply_missing")?;
            let (reply, choices) = match hangar_night::lettered(&text) {
                Some(mut picked) => {
                    let repeated = super::lock(&st.night.batches).entry(key.to_owned()).or_default().drop_repeated(&mut picked);
                    for kind in repeated { journal(st, night, key, &row.name, kind).await; }
                    if picked.is_empty() { return Ok(false); }
                    follow(picked, declared(row), can_merge)
                }
                None => decide(&text, declared(row), can_merge),
            };
            crate::session_write::input::send_text(st, &row.name, &hangar_night::answer(&reply)).await?;
            // Sem isto o pedido declarado seria respondido de novo na parada seguinte. O formulário não o encerra: é outra pergunta.
            if row.owner_ask.is_some() { crate::owner_ask::answered(st, &row.name, sent_at).await; }
            choices
        }
    };
    let now = wall_now();
    let (mut items, alone) = (Vec::new(), choices.len() == 1);
    for (mut choice, picked) in choices {
        (choice.id, choice.key, choice.session, choice.at) = (crate::mods::state::random_hex(8), key.to_owned(), row.name.clone(), now);
        let kind = Kind::Choice { id: choice.id.clone(), question: choice.question.clone(), answer: choice.answer.clone(), options: choice.options.clone() };
        journal(st, night, key, &row.name, kind).await;
        note(st, &night.id, &choice).await;
        // A opção escolhida num formulário não pediu linha nenhuma à sessão: uma que venha depois é de outro assunto.
        if picked.is_some() || choice.answer.is_none() { items.push(Item::new(choice.id, picked, sent_at, alone)); }
    }
    super::lock(&st.night.batches).entry(key.to_owned()).or_default().0.extend(items);
    Ok(true)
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
        (None, Some(answer)) => format!("Modo noite: respondeu “{answer}”, a recomendada."),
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
        let old = row(json!({"name": "a", "state": "idle", "awaiting_reply": true, "last_reply_at": 7.0}));
        assert_eq!((open(&old, 86_000.0).map(|(_, what)| what), open(&old, 90_000.0)), (Some(What::Letters), None));
        let declared = row(json!({"name": "a", "state": "idle", "awaiting_reply": true, "last_reply_at": 7.0, "owner_ask": {"reason": "Posso abrir o PR?", "at": 9.0}}));
        assert_eq!(open(&declared, 0.0), Some(("ask:9".into(), What::Letters)));
    }

    #[test]
    fn the_recommended_option_goes_and_without_one_the_session_decides() {
        let parts = parts(&form(json!([
            {"question": "Quantas?", "options": [{"label": "Uma (Recomendado)"}, {"label": "Duas"}]},
            {"question": "Quais?", "multiSelect": true, "options": [{"label": "X (Recommended)"}, {"label": "Y"}, {"label": "Z (Recommended)"}]},
            {"question": "Cor?", "options": [{"label": "Azul"}, {"label": "Verde"}]}])), false);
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

    fn replied(text: &str, declared: Option<&str>) -> (String, Choices) {
        match hangar_night::lettered(text) { Some(picked) => follow(picked, declared, false), None => decide(text, declared, false) }
    }

    #[test]
    fn the_letters_follow_the_recommended_and_keep_the_question() {
        let only = |text: &str, declared: Option<&str>| {
            let (reply, mut choices) = replied(text, declared);
            assert_eq!(choices.len(), 1, "{text}");
            (reply, choices.remove(0).0)
        };
        let (reply, choice) = only("Achei dois jeitos. Como sigo?\n\n- **A) Corrigir agora (Recomendado)** — só aqui\n- **B) Abrir tarefa** — depois", None);
        assert_eq!(reply, format!("A\n\n{}", hangar_night::follow(false)));
        assert!(choice.question.ends_with("Como sigo?") && choice.answer.unwrap().contains("Corrigir agora"));
        let (reply, choice) = only("Como sigo?\n\n- **A) Corrigir** — só aqui\n- **B) Abrir tarefa** — depois", None);
        assert_eq!((reply.as_str(), choice.answer), (hangar_night::decide(false).as_str(), None));
        let (reply, choice) = only("Deixei tudo pronto.", Some("Posso abrir o PR?"));
        assert!(reply.starts_with(&hangar_night::decide(false)) && reply.ends_with("Posso abrir o PR?"));
        assert_eq!(choice.question, "Posso abrir o PR?");
        let (_, choice) = only("Como sigo?\n\n- **A) Corrigir (Recomendado)** — só aqui\n- **B) Abrir tarefa** — depois", Some("Aprova as telas?"));
        assert!(choice.question.contains("Aprova as telas?") && choice.question.contains("Como sigo?"));
    }

    const TWO: &str = "1. Mudo o texto?\n- **A) Mudar (Recomendado)** — cita as conversas\n- **B) Deixar** — como está\n\n\
2. Apago os temporários?\n- **A) Apagar (Recomendado)** — só o que eu criei\n- **B) Deixar** — ficam\n";

    /// O lote que `answer` guardaria: as escolhas `c1`, `c2`…
    fn batch(text: &str) -> Batch {
        let choices = replied(text, None).1;
        let alone = choices.len() == 1;
        Batch(choices.into_iter().enumerate().map(|(at, (_, picked))| Item::new(format!("c{}", at + 1), picked, 10.0, alone)).collect())
    }

    fn found(kinds: Vec<Kind>) -> Vec<(Option<String>, String)> {
        kinds.into_iter().map(|kind| match kind { Kind::Left { detail, choice } => (choice, detail), other => panic!("{other:?}") }).collect()
    }

    #[test]
    fn only_a_free_session_in_use_is_nudged_and_once_per_stop() {
        let idle = |reply: f64| row(json!({"name": "a", "state": "idle", "last_reply_at": reply}));
        let due = |row: &SessionRow, now: f64| stalled(row, 100_000.0, now, None, None);
        assert_eq!((due(&idle(90_000.0), 100_100.0), due(&idle(90_000.0), 100_120.0)), (None, Some(90_000.0)), "parada antes da noite");
        assert_eq!(due(&idle(10_000.0), 200_000.0), None, "fora de uso");
        assert_eq!((due(&idle(101_000.0), 101_899.0), due(&idle(101_000.0), 101_900.0)), (None, Some(101_000.0)), "pode esperar o CI");
        let at = |owner, before| stalled(&idle(101_000.0), 100_000.0, 102_000.0, owner, before);
        assert_eq!(at(Some(101_500.0), None), None, "o dono está por perto");
        assert_eq!((at(None, Some((1, 101_000.0))), at(None, Some((3, 1.0)))), (None, None));
        assert_eq!((at(None, Some((1, 1.0))), at(None, Some((1, 0.0)))), (Some(101_000.0), Some(101_000.0)), "resposta nova, ou cobrança que não chegou");
        for other in [json!({"linked_by": "pai"}), json!({"state": "working"}), json!({"subagents_running": 1}), json!({"hidden_from_list": true}), json!({"awaiting_reply": true}),
            json!({"loop_status": "running"})] {
            let mut value = json!({"name": "a", "state": "idle", "last_reply_at": 101_000.0});
            value.as_object_mut().unwrap().extend(other.as_object().unwrap().clone());
            assert_eq!(due(&row(value), 200_000.0), None, "{other}");
        }
    }

    #[test]
    fn each_question_is_its_own_choice() {
        let (reply, choices) = replied(TWO, None);
        assert!(reply.starts_with("1A 2A\n"));
        assert!(choices[0].0.question.contains("Mudo o texto?") && choices[1].0.question.contains("Apago os temporários?"));
    }

    #[test]
    fn only_the_question_the_session_named_goes_back_to_the_owner() {
        let mut two = batch(TWO);
        let lines = hangar_night::left("Mudei o texto.\nFicou para o dono: 2 — apagar os temporários");
        assert_eq!(found(two.said(5.0, &lines)), [(None, "apagar os temporários".to_owned())], "resposta anterior à do modo");
        assert_eq!(found(two.said(20.0, &lines)), [(Some("c2".to_owned()), "apagar os temporários".to_owned())]);
        assert_eq!(found(two.said(30.0, &lines)).len(), 1, "o dono pode ter escrito outra coisa no meio");
        two.0.extend(batch("Como sigo?\n- A) X (Recomendado)\n- B) Y").0.into_iter().map(|item| Item { choice: "c3".into(), sent_at: 40.0, ..item }));
        assert_eq!(found(two.said(50.0, &lines))[0].0.as_deref(), Some("c2"), "a resposta seguinte não apaga a anterior");
        let one = "Como sigo?\n- A) X (Recomendado)\n- B) Y";
        let loose = hangar_night::left("Ficou para o dono: testar no celular");
        assert_eq!(found(batch(one).said(20.0, &loose)), [(None, "testar no celular".to_owned())], "seguiu a escolha e deixou outra coisa");
        assert_eq!(found(batch(one).said(20.0, &hangar_night::left("Ficou para o dono: A — é de produção"))), [(Some("c1".to_owned()), "é de produção".to_owned())]);
        assert_eq!(found(batch(one).said(20.0, &hangar_night::left("Ficou para o dono: 1 — é de produção")))[0].0.as_deref(), Some("c1"), "a única da mensagem");
        let open = "Como sigo?\n- A) X\n- B) Y";
        assert_eq!(found(batch(open).said(20.0, &hangar_night::left("Ficou para o dono: a pergunta — é de produção"))), [(Some("c1".to_owned()), "é de produção".to_owned())]);
    }

    #[test]
    fn a_question_asked_again_is_not_answered_twice() {
        let repeat = |batch: &mut Batch, text: &str| {
            let mut picked = hangar_night::lettered(text).unwrap();
            let kinds = found(batch.drop_repeated(&mut picked)).into_iter().filter_map(|(choice, _)| choice).collect::<Vec<_>>();
            (kinds, picked.iter().map(Picked::reply).collect::<Vec<_>>())
        };
        let mut two = batch(TWO);
        let other = "Sigo para a etapa 3?\n- **A) Mudar (Recomendado)** — outra tela\n- **B) Parar** — fico aqui";
        assert_eq!(repeat(&mut two, other), (vec![], vec!["A".to_owned()]), "o mesmo rótulo noutro assunto é pergunta nova");
        let again = format!("{TWO}\n3. Testo no celular?\n- **A) Testar (Recomendado)** — no aparelho\n- **B) Não** — depois\n");
        assert_eq!(repeat(&mut two, &again), (vec!["c1".to_owned(), "c2".to_owned()], vec!["3A".to_owned()]), "só a nova é respondida");
        assert_eq!(repeat(&mut two, TWO), (vec!["c1".to_owned(), "c2".to_owned()], vec![]), "na terceira vez também não é respondida");
        let bare = |question: &str| format!("{question}\n- A) Sim (Recomendado)\n- B) Não");
        let mut yes = batch(&bare("Abro o PR?"));
        assert_eq!(repeat(&mut yes, &bare("Atualizo a documentação?")), (vec![], vec!["A".to_owned()]));
        assert_eq!(repeat(&mut yes, &bare("Abro o PR?")), (vec!["c1".to_owned()], vec![]));
    }
}
