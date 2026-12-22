//! Modo noite no servidor: as rotas do dono, o que as outras peças perguntam (atualização, avisos, ferramentas) e o
//! relógio que responde as perguntas de rotina (`engine`). O estado mora em disco (`hangar-night`), porque os hooks dos
//! agentes também o leem.
mod asks;
mod engine;
mod finish;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use hangar_api::night::{NightAction, NightChoice, NightSession, NightStart, NightView, NightWaiting};
use hangar_api::session::SessionRow;
use hangar_night::{Event, Journal, Kind, Member, Night, Reading, ReportStore};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::groups::link_state::blocking;
use crate::routes::{AppState, gate, pass};
use crate::session_write::{detail_body, json_response};
use crate::state::monitor::wall_now;

pub(crate) use engine::spawn;

const DIARY: &str = "session.night";

/// O que só vive na memória: a pergunta aberta de cada sessão e onde o dono escreveu.
#[derive(Default)]
pub struct Mode {
    asks: Mutex<HashMap<String, asks::Ask>>,
    wrote: Mutex<HashSet<String>>,
    /// Ligar, desligar e fechar a noite mexem no mesmo arquivo.
    changing: tokio::sync::Mutex<()>,
    wake: Notify,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { mutex.lock().unwrap_or_else(PoisonError::into_inner) }

fn home(st: &AppState) -> PathBuf { st.accounts.env.home.clone() }

/// Sessão do dono: a de convidado nunca entra, e a linha da orquestração não é sessão.
fn mine(row: &SessionRow) -> bool { row.owner.is_none() && row.guest_kind.is_none() && row.provider != "orq" }

async fn key_of(st: &AppState, row: &SessionRow) -> String {
    crate::auto_continue::row_key(&st.list.env().mux, row).await.unwrap_or_else(|| format!("n:{}", row.name))
}

async fn keyed(st: &AppState, rows: &[SessionRow]) -> Vec<(String, SessionRow)> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows.iter().filter(|row| row.provider != "orq") { out.push((key_of(st, row).await, row.clone())); }
    out
}

/// O modo vale agora nesta máquina. Estado ilegível vale como ligado: soltar no escuro perderia a trava.
pub(crate) fn active(home: &Path, now: f64) -> bool {
    match hangar_night::read(home) {
        Reading::Off => false,
        Reading::On(night) => now < night.ends_at,
        Reading::Unreadable => true,
    }
}

/// O aviso comum da sessão espera o fim do modo.
pub(crate) async fn holds_notices(st: &AppState, session: &str) -> bool {
    let (home, session) = (home(st), session.to_owned());
    tokio::task::spawn_blocking(move || match hangar_night::read(&home) {
        Reading::On(night) => hangar_night::member(&night, None, Some(&session), wall_now()).is_some(),
        _ => false,
    }).await.unwrap_or(false)
}

/// A regra que acompanha a mensagem de quem não tem hook de contexto.
pub(crate) fn rule_for(home: &Path, key: &str, name: &str, provider: &str, text: &str) -> Option<String> {
    if !matches!(provider, "kimi" | "pi" | "omp") || text.trim_start().starts_with('/') { return None; }
    let Reading::On(night) = hangar_night::read(home) else { return None };
    hangar_night::member(&night, Some(key), Some(name), wall_now()).map(|(_, member)| hangar_night::rule(member.can_merge))
}

/// O dono escreveu nesta sessão com o modo ligado: a pergunta dela passa a esperar mais.
pub(crate) fn owner_wrote(st: &AppState, name: &str, text: &str) {
    if !crate::session_write::input::is_relay(text) { lock(&st.night.wrote).insert(name.to_owned()); }
}

/// Recusa da ação que só o dono libera, com a linha no diário da noite. `None`: a sessão não está no modo.
pub(crate) async fn refuse(st: &AppState, session: &str, what: &'static str, detail: String) -> Option<String> {
    let (home, name) = (home(st), session.to_owned());
    let outcome = blocking(move || {
        let night = match hangar_night::read(&home) {
            Reading::Off => return Ok(None),
            Reading::Unreadable => return Ok(Some(false)),
            Reading::On(night) => night,
        };
        let now = wall_now();
        let Some((key, member)) = hangar_night::member(&night, None, Some(&name), now) else { return Ok(None) };
        let event = Event { at: now, key, session: member.name, kind: Kind::Blocked { what: what.to_owned(), detail } };
        Ok(Some(Journal::new(&home, &night.id).append(&event).is_ok()))
    }).await.unwrap_or(Some(false))?;
    let noted = if outcome { "Já está anotado no relatório da volta" } else { "NÃO consegui anotar no relatório: diga isto na sua resposta final" };
    Some(format!("night_mode: o dono está dormindo e isto espera por ele. {noted}. Não procure outro caminho: siga com uma parte do \
trabalho que não dependa disto."))
}

/// A tool do Hangar que o modo barra, com o tipo que vai ao relatório.
pub(crate) fn owner_only_tool(name: &str, args: &serde_json::Map<String, Value>) -> Option<&'static str> {
    Some(match name {
        "whatsapp_draft" | "org_pair_request" => "message",
        "webhooks" if !matches!(args.get("action").and_then(Value::as_str), Some("list" | "requests" | "pause")) => "message",
        "request_secret" | "vault_exec" | "vault_file" | "vault_fill" => "vault",
        "browser_open" => "window",
        "continue_on_machine" => "restart",
        _ => return None,
    })
}

pub(crate) async fn view(st: &AppState) -> std::io::Result<NightView> {
    let at = home(st);
    let (reading, unseen) = blocking(move || {
        let unseen = ReportStore::new(&at).list()?.into_iter().next().filter(|report| !report.seen).map(|report| report.id);
        Ok((hangar_night::read(&at), unseen))
    }).await?;
    let now = wall_now();
    let rows = st.list.snapshot().await.map_err(|error| std::io::Error::other(error.code))?.rows;
    let night = match &reading { Reading::On(night) => Some(night), _ => None };
    let on = night.map_or(reading == Reading::Unreadable, |night| now < night.ends_at);
    let mut sessions = Vec::new();
    for (key, row) in keyed(st, &rows).await.into_iter().filter(|(_, row)| mine(row)) {
        let member = night.map(|night| night.of(&key)).unwrap_or_default();
        let ask = lock(&st.night.asks).get(&key).filter(|ask| on && !member.excluded && ask.counts_down()).map(|ask| (ask.deadline(), ask.recommended));
        sessions.push(NightSession { name: row.name, included: !member.excluded, can_merge: member.can_merge,
            deadline: ask.map(|(deadline, _)| deadline), recommended: ask.is_some_and(|(_, recommended)| recommended) });
    }
    Ok(NightView { on, id: night.map(|n| n.id.clone()), started_at: night.map(|n| n.started_at), ends_at: night.map(|n| n.ends_at),
        now, sessions, unseen, closing: night.is_some() && !on })
}

fn failure(status: StatusCode, code: &str, message: &str) -> Response { json_response(status, detail_body(code, message, json!({}))) }

fn unreadable(error: &std::io::Error) -> Response {
    tracing::warn!(code = "night_unavailable", %error, "modo noite sem leitura ou gravação");
    failure(StatusCode::SERVICE_UNAVAILABLE, "night_unavailable", "não consegui ler ou gravar o modo noite")
}

/// `GET /api/night`, `POST /api/night`, `POST /api/night/stop` e `GET`/`POST /api/night/reports`; só o dono.
pub async fn route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    let (forward, owner) = match gate(&st, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if !owner { return pass(&st, request, &forward).await; }
    let path = request.uri().path().trim_end_matches('/').to_owned();
    let post = request.method() == Method::POST;
    if !post && request.method() != Method::GET { return StatusCode::METHOD_NOT_ALLOWED.into_response(); }
    let Ok(body) = to_bytes(request.into_body(), 256 * 1024).await else { return invalid() };
    match (path.rsplit('/').next(), post) {
        (Some("night"), false) => shown(&st).await,
        (Some("night"), true) => match serde_json::from_slice::<NightStart>(&body) { Ok(wanted) => start(&st, wanted).await, Err(_) => invalid() },
        (Some("stop"), true) => stop(&st).await,
        (Some("reports"), false) => {
            let at = home(&st);
            blocking(move || ReportStore::new(&at).list()).await.map_or_else(|e| unreadable(&e), |list| json_response(StatusCode::OK, json!(list)))
        }
        (Some("reports"), true) => match serde_json::from_slice::<NightAction>(&body) { Ok(action) => act(&st, action).await, Err(_) => invalid() },
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

fn invalid() -> Response { failure(StatusCode::BAD_REQUEST, "night_invalid", "pedido do modo noite inválido") }

async fn shown(st: &AppState) -> Response {
    view(st).await.map_or_else(|error| unreadable(&error), |view| json_response(StatusCode::OK, json!(view)))
}

/// O que o pedido pode ligar: hora no futuro e dentro do limite, id que vira nome de arquivo.
fn accepted(wanted: &NightStart, now: f64) -> bool {
    hangar_night::valid_id(&wanted.id) && wanted.ends_at.is_finite() && wanted.ends_at > now + 60.0
        // Uma folga: o relógio do aparelho pode estar à frente.
        && wanted.ends_at <= now + hangar_night::MAX_HOURS * 3600.0 + 600.0
}

/// As sessões da noite pela chave; a de convidado entra como desmarcada, para a trava e a regra não a alcançarem.
fn members(rows: &[(String, SessionRow)], wanted: &NightStart) -> std::collections::BTreeMap<String, Member> {
    rows.iter().map(|(key, row)| {
        let excluded = !mine(row) || wanted.excluded.contains(&row.name);
        (key.clone(), Member { name: row.name.clone(), excluded, can_merge: !excluded && wanted.can_merge.contains(&row.name) })
    }).collect()
}

async fn start(st: &Arc<AppState>, wanted: NightStart) -> Response {
    let now = wall_now();
    if !accepted(&wanted, now) { return failure(StatusCode::BAD_REQUEST, "night_hour_invalid", "a hora do fim precisa estar nas próximas 12 horas"); }
    // Sem a trava instalada o modo não protege nada.
    let accounts = st.accounts.clone();
    let guarded = tokio::task::spawn_blocking(move || {
        let repo = crate::install_root::root(&accounts.env.home).ok_or_else(|| vec!["raiz da instalação não encontrada".to_owned()])?;
        crate::harness_setup::hooks::sync_installers(&accounts, &repo, &["ensure_guard_hooks_installed"]).map(crate::orchestration::codec::discard)
    }).await;
    if !matches!(guarded, Ok(Ok(()))) {
        tracing::warn!(code = "night_guard_failed", ?guarded, "modo noite: a trava dos agentes não foi instalada");
        return failure(StatusCode::SERVICE_UNAVAILABLE, "night_guard_failed", "não consegui instalar a trava dos agentes; o modo noite não ligou");
    }
    let rows = match st.list.snapshot().await { Ok(produced) => keyed(st, &produced.rows).await,
        Err(_) => return failure(StatusCode::SERVICE_UNAVAILABLE, "erro_lista_indisponivel", "a lista de sessões não respondeu") };
    let changing = st.night.changing.lock().await;
    let at = home(st);
    let previous = match blocking({ let at = at.clone(); move || Ok(hangar_night::read(&at)) }).await {
        Ok(Reading::On(night)) => Some(night),
        Ok(_) => None,
        Err(error) => return unreadable(&error),
    };
    // A noite que venceu e ainda não virou relatório não se apaga por cima.
    if previous.as_ref().is_some_and(|night| now >= night.ends_at) {
        st.night.wake.notify_one();
        return failure(StatusCode::CONFLICT, "night_closing", "o relatório da noite anterior ainda está sendo montado");
    }
    let night = Night {
        id: previous.as_ref().map_or_else(|| wanted.id.clone(), |night| night.id.clone()),
        started_at: previous.as_ref().map_or(now, |night| night.started_at),
        ends_at: wanted.ends_at, notify: wanted.notify, sessions: members(&rows, &wanted),
    };
    let saved = night.clone();
    if let Err(error) = blocking(move || saved.save(&at)).await { return unreadable(&error); }
    if previous.is_none() {
        lock(&st.night.asks).clear();
        lock(&st.night.wrote).clear();
        let busy: Vec<(String, bool)> = rows.iter().filter(|(_, row)| row.state == "working" && row.linked_by.is_none() && row.orq_arbiter.is_none())
            .filter_map(|(key, row)| night.sessions.get(key).filter(|m| !m.excluded).map(|m| (row.name.clone(), m.can_merge))).collect();
        let st = st.clone();
        tokio::spawn(async move { engine::tell(&st, busy).await });
    }
    drop(changing);
    st.night.wake.notify_one();
    shown(st).await
}

/// Encerra na hora; o relatório sai logo depois, pelo `engine`, e aparece em `unseen`.
async fn stop(st: &Arc<AppState>) -> Response {
    let changing = st.night.changing.lock().await;
    let at = home(st);
    let ended = blocking(move || match hangar_night::read(&at) {
        // Desligado à mão: o dono já está de volta e não precisa do aviso.
        Reading::On(night) => { let now = wall_now(); Night { ends_at: night.ends_at.min(now), notify: false, ..night }.save(&at) }
        Reading::Unreadable => Night::clear(&at),
        Reading::Off => Ok(()),
    }).await;
    drop(changing);
    if let Err(error) = ended { return unreadable(&error); }
    st.night.wake.notify_one();
    shown(st).await
}

fn authorized(item: &NightWaiting) -> String {
    match (&item.pr, item.kind.as_str()) {
        (Some(pr), "merge") => format!("O dono voltou e autorizou o merge do PR #{} ({}). Confira o CI e a revisão e faça o merge.", pr.number, pr.url),
        (None, "merge") => "O dono voltou e autorizou o merge do PR desta sessão. Confira o CI e a revisão e faça o merge.".to_owned(),
        _ => format!("O dono voltou e autorizou o que o modo noite barrou: {}. Pode fazer agora.", item.detail),
    }
}

fn changed(choice: &NightChoice, answer: &str) -> String {
    let followed = choice.answer.as_ref().map_or_else(|| "do que você decidiu".to_owned(), |old| format!("de “{old}”"));
    format!("O dono trocou uma escolha feita no modo noite. Na pergunta “{}”, siga “{answer}” em vez {followed}. Ajuste o que já foi feito; o que \
já foi mesclado se corrige numa mudança nova.", choice.question)
}

const ANSWER_CHARS: usize = 2000;

async fn act(st: &Arc<AppState>, action: NightAction) -> Response {
    let _changing = st.night.changing.lock().await;
    let store = || ReportStore::new(&home(st));
    let id = match &action { NightAction::Seen { id } | NightAction::Authorize { id, .. } | NightAction::Change { id, .. } => id.clone() };
    let report = match blocking({ let store = store(); move || store.get(&id) }).await { Ok(report) => report, Err(error) => return unreadable(&error) };
    let missing = || failure(StatusCode::NOT_FOUND, "night_item_missing", "este item não está mais no relatório");
    match action {
        NightAction::Seen { .. } => {
            let Some(mut report) = report else { return missing() };
            report.seen = true;
            saved(store(), report).await
        }
        NightAction::Authorize { item, .. } => {
            let Some(mut report) = report else { return missing() };
            let Some(waiting) = report.waiting.iter_mut().find(|w| w.id == item && w.can_authorize()) else { return missing() };
            if let Err(refusal) = deliver(st, &waiting.key, &waiting.session, &authorized(waiting)).await { return refusal; }
            waiting.resolved = true;
            saved(store(), report).await
        }
        NightAction::Change { id, item, answer } => {
            let answer = answer.trim().to_owned();
            if answer.is_empty() || answer.chars().count() > ANSWER_CHARS { return invalid(); }
            // Com o modo ligado o relatório ainda não existe: a escolha está no diário.
            let Some(mut report) = report else { return change_tonight(st, id, item, answer).await };
            let Some(choice) = report.choices.iter_mut().find(|c| c.id == item) else { return missing() };
            match deliver(st, &choice.key, &choice.session, &changed(choice, &answer)).await { Ok(name) => choice.session = name, Err(refusal) => return refusal }
            choice.changed_to = Some(answer);
            asks::note(st, &id, choice).await;
            saved(store(), report).await
        }
    }
}

async fn change_tonight(st: &AppState, id: String, item: String, answer: String) -> Response {
    if !hangar_night::valid_id(&id) { return invalid(); }
    let (at, night) = (home(st), id.clone());
    let events = match blocking(move || Journal::new(&at, &night).events()).await { Ok(events) => events, Err(error) => return unreadable(&error) };
    let Some(mut choice) = events.into_iter().find_map(|event| match event.kind {
        Kind::Choice { id, question, answer, options } if id == item => Some(NightChoice { id, key: event.key, session: event.session, at: event.at,
            question, answer, options, changed_to: None }),
        _ => None,
    }) else { return failure(StatusCode::NOT_FOUND, "night_item_missing", "esta escolha não está mais no diário da noite") };
    let name = match deliver(st, &choice.key, &choice.session, &changed(&choice, &answer)).await { Ok(name) => name, Err(refusal) => return refusal };
    let event = Event { at: wall_now(), key: choice.key.clone(), session: name.clone(), kind: Kind::Changed { id: item, answer: answer.clone() } };
    let (at, night) = (home(st), id.clone());
    if let Err(error) = blocking(move || Journal::new(&at, &night).append(&event)).await { return unreadable(&error); }
    (choice.session, choice.changed_to) = (name, Some(answer));
    asks::note(st, &id, &choice).await;
    json_response(StatusCode::OK, json!({"ok": true}))
}

async fn saved(store: ReportStore, report: hangar_api::night::NightReport) -> Response {
    let body = json!(report);
    match blocking(move || store.save(&report)).await { Ok(()) => json_response(StatusCode::OK, body), Err(error) => unreadable(&error) }
}

/// Manda à sessão pela chave, que segue o rename; devolve o nome de agora.
async fn deliver(st: &AppState, key: &str, name: &str, text: &str) -> Result<String, Response> {
    let rows = st.list.snapshot().await
        .map_err(|_| failure(StatusCode::SERVICE_UNAVAILABLE, "erro_lista_indisponivel", "a lista de sessões não respondeu"))?.rows;
    let own: Vec<SessionRow> = rows.iter().filter(|row| mine(row)).cloned().collect();
    let current = keyed(st, &own).await.into_iter().find(|(k, row)| k == key || (key.is_empty() || key.starts_with("n:")) && row.name == name)
        .map(|(_, row)| row.name)
        .ok_or_else(|| failure(StatusCode::NOT_FOUND, "night_session_gone", "a sessão foi fechada; abra outra para continuar"))?;
    crate::auto_continue::send_text(st, &current, text).await.map_err(|code| {
        st.diag.report(DIARY, &current, &code, "modo noite: a sessão recusou a mensagem");
        failure(StatusCode::CONFLICT, &code, "a sessão não aceitou a mensagem agora")
    })?;
    Ok(current)
}

/// Os nomes que a noite guarda acompanham o rename, e a sessão de convidado aberta depois sai do modo.
fn refreshed(night: &Night, rows: &[(String, SessionRow)]) -> Option<Night> {
    let mut next = night.clone();
    for (key, row) in rows {
        match next.sessions.get_mut(key) {
            Some(member) => member.name.clone_from(&row.name),
            None => { next.sessions.insert(key.clone(), Member { name: row.name.clone(), excluded: !mine(row), can_merge: false }); }
        }
    }
    (next != *night).then_some(next)
}

/// As sessões fechadas durante a noite saem das perguntas em espera.
fn forget_gone(asks: &mut HashMap<String, asks::Ask>, keys: &BTreeSet<&str>) { asks.retain(|key, _| keys.contains(key.as_str())); }

#[cfg(test)]
mod tests {
    use super::*;

    fn row(value: Value) -> SessionRow { serde_json::from_value(value).unwrap() }

    #[test]
    fn only_a_future_hour_within_the_limit_turns_the_mode_on() {
        let wanted = |ends_at: f64| NightStart { id: "noite-0001".into(), ends_at, ..NightStart::default() };
        assert!(accepted(&wanted(1000.0 + 6.0 * 3600.0), 1000.0));
        for ends_at in [999.0, 1010.0, 1000.0 + 13.0 * 3600.0, f64::NAN] { assert!(!accepted(&wanted(ends_at), 1000.0), "{ends_at}"); }
        assert!(!accepted(&NightStart { id: "../fora".into(), ..wanted(9000.0) }, 1000.0));
    }

    #[test]
    fn a_guest_session_never_joins_and_merge_needs_the_owner_switch() {
        let rows = vec![("a".to_owned(), row(json!({"name": "a"}))), ("b".to_owned(), row(json!({"name": "b", "owner": "ana"}))),
            ("c".to_owned(), row(json!({"name": "c"})))];
        let wanted = NightStart { excluded: vec!["c".into()], can_merge: vec!["a".into(), "b".into(), "c".into()], ..NightStart::default() };
        let found = members(&rows, &wanted);
        let state = |key: &str| (found[key].excluded, found[key].can_merge);
        assert_eq!((state("a"), state("b"), state("c")), ((false, true), (true, false), (true, false)));
    }

    #[test]
    fn a_rename_and_a_new_session_reach_the_saved_night() {
        let night = Night { id: "noite-0001".into(), started_at: 0.0, ends_at: 10.0, notify: false,
            sessions: [("a".to_owned(), Member { name: "velho".into(), excluded: true, can_merge: false })].into() };
        let next = refreshed(&night, &[("a".to_owned(), row(json!({"name": "novo"}))), ("b".to_owned(), row(json!({"name": "b"})))]).unwrap();
        assert_eq!((next.of("a").name.as_str(), next.of("a").excluded, next.of("b").excluded), ("novo", true, false));
        assert!(refreshed(&next, &[("a".to_owned(), row(json!({"name": "novo"})))]).is_none());
    }

    #[test]
    fn reading_the_webhook_list_passes_and_publishing_waits() {
        let args = |value: Value| value.as_object().cloned().unwrap();
        assert_eq!(owner_only_tool("webhooks", &args(json!({"action": "list"}))), None);
        assert_eq!(owner_only_tool("webhooks", &args(json!({"action": "create"}))), Some("message"));
        assert_eq!(owner_only_tool("request_secret", &args(json!({}))), Some("vault"));
        assert_eq!(owner_only_tool("html_render", &args(json!({}))), None);
    }
}
