//! Modo noite no servidor: as rotas do dono, o que as outras peças perguntam (atualização, avisos, ferramentas) e o
//! relógio que responde as perguntas de rotina (`engine`). O estado mora em disco (`hangar-night`), porque os hooks dos
//! agentes também o leem.
mod asks;
mod engine;
mod finish;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use hangar_api::night::{NightAction, NightChoice, NightReport, NightSession, NightStart, NightView, NightWaiting};
use hangar_api::session::SessionRow;
use hangar_night::{Event, Journal, Kind, Member, Night, Reading, ReportStore};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::groups::link_state::blocking;
use crate::push::send::{Outgoing, Sender};
use crate::routes::{AppState, gate, pass};
use crate::session_write::{detail_body, json_response};
use crate::state::monitor::wall_now;

pub(crate) use engine::spawn;

const DIARY: &str = "session.night";

/// O que só vive na memória: a pergunta aberta de cada sessão e onde o dono escreveu.
#[derive(Default)]
pub struct Mode {
    asks: Mutex<HashMap<String, asks::Ask>>,
    wrote: Mutex<HashMap<String, f64>>,
    /// A última resposta do modo a cada sessão, até a seguinte.
    batches: Mutex<HashMap<String, asks::Batch>>,
    /// A última resposta lida de cada sessão.
    read: Mutex<HashMap<String, asks::Read>>,
    /// Quantas vezes cada sessão parada já foi cobrada, e em que resposta.
    nudged: Mutex<HashMap<String, (u8, f64)>>,
    /// Quando saiu a última cobrança, de qualquer sessão.
    nudged_at: Mutex<f64>,
    /// Quantas vezes cada sessão já ouviu "decida você" nesta noite.
    decided: Mutex<HashMap<String, u8>>,
    /// A noite a que `decided` pertence; outra (ou nenhuma, na subida) manda refazê-lo pelo diário.
    following: Mutex<Option<String>>,
    /// Ligar, desligar e fechar a noite mexem no mesmo arquivo.
    changing: tokio::sync::Mutex<()>,
    /// A noite cujo relatório não fechou na última tentativa, e por quê.
    unfinished: Mutex<Option<(String, String)>>,
    /// Avisos que saem quando a noite fecha.
    held: Mutex<Vec<Outgoing>>,
    wake: Notify,
}

impl Mode {
    /// Por que o relatório desta noite não fechou; `None` sem falha.
    fn failure(&self, id: &str) -> Option<String> { lock(&self.unfinished).as_ref().filter(|(failed, _)| failed == id).map(|(_, why)| why.clone()) }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { mutex.lock().unwrap_or_else(PoisonError::into_inner) }

fn home(st: &AppState) -> PathBuf { st.accounts.env.home.clone() }

/// Sessão do dono: a de convidado nunca entra, a linha da orquestração não é sessão, e a regra mudaria o que a bancada mede.
fn mine(row: &SessionRow) -> bool {
    row.owner.is_none() && row.guest_kind.is_none() && row.bench_env.is_none() && row.provider != "orq"
}

async fn key_of(st: &AppState, row: &SessionRow) -> String {
    crate::session_description::index::row_key(&st.list.env().mux, row).await.unwrap_or_else(|| format!("n:{}", row.name))
}

async fn keyed(st: &AppState, night: Option<&Night>, rows: &[SessionRow]) -> Vec<(String, SessionRow)> {
    // Em paralelo: cada falta no cache é um processo do multiplexador.
    let rows = futures_util::future::join_all(rows.iter().filter(|row| row.provider != "orq")
        .map(|row| async move { (key_of(st, row).await, row.clone()) })).await;
    match night { Some(night) => settled(night, rows), None => rows }
}

/// A chave que não se leu desta vez é a que a noite já guarda para o mesmo nome.
fn settled(night: &Night, mut rows: Vec<(String, SessionRow)>) -> Vec<(String, SessionRow)> {
    for (key, row) in rows.iter_mut().filter(|(key, _)| key.starts_with("n:")) {
        if let Some((known, _)) = night.sessions.iter().find(|(known, member)| !known.starts_with("n:") && member.name == row.name) { key.clone_from(known); }
    }
    rows
}

/// O modo vale agora nesta máquina. Estado ilegível vale como ligado: soltar no escuro perderia a trava.
pub(crate) fn active(home: &Path, now: f64) -> bool {
    match hangar_night::read(home) {
        Reading::Off => false,
        Reading::On(night) => now < night.ends_at,
        Reading::Unreadable => true,
    }
}

/// O aviso espera o fim do modo: o da própria máquina (`None`), ou o de uma sessão da noite. Nome que a noite não conhece
/// não é sessão dela.
pub(crate) async fn holds_notices(st: &AppState, session: Option<&str>) -> bool {
    let (home, session) = (home(st), session.map(str::to_owned));
    tokio::task::spawn_blocking(move || matches!(hangar_night::read(&home), Reading::On(night) if holds(&night, session.as_deref(), wall_now())))
        .await.unwrap_or(false)
}

fn holds(night: &Night, session: Option<&str>, now: f64) -> bool {
    now < night.ends_at && session.is_none_or(|name| night.sessions.values().any(|member| member.name == name && !member.excluded))
}

const HELD: usize = 20;

/// Guarda o aviso até a noite fechar.
pub(crate) fn hold(st: &AppState, out: Outgoing) {
    tracing::info!(code = "night_notice_held", session = %out.session, "modo noite: aviso guardado");
    let old = keep(&mut lock(&st.night.held), out);
    if let Some(old) = old { dropped(&old.session); }
}

pub(crate) fn dropped(session: &str) { tracing::warn!(code = "night_notice_dropped", session, "modo noite: aviso descartado"); }

/// Devolve o mais antigo quando passa do teto.
fn keep(held: &mut Vec<Outgoing>, out: Outgoing) -> Option<Outgoing> {
    held.push(out);
    (held.len() > HELD).then(|| held.remove(0))
}

async fn release(st: &Arc<AppState>) {
    if lock(&st.night.held).is_empty() { return; }
    let sender = match Sender::from_state(st.clone()) {
        Ok(sender) => sender,
        Err(code) => {
            if crate::warn_limit::allow(None, "night_release_failed") {
                tracing::warn!(code = "night_release_failed", why = code, "modo noite: avisos guardados ainda não saíram");
            }
            return;
        }
    };
    if sender.quiet().await { return; }
    let held = std::mem::take(&mut *lock(&st.night.held));
    held.into_iter().for_each(|out| sender.release(out));
}

/// O que acompanha a mensagem de quem não tem hook de contexto: a regra e, uma vez, o fim dela.
pub(crate) async fn rule_for(home: &Path, key: &str, name: &str, provider: &str, text: &str) -> Option<String> {
    if !matches!(provider, "kimi" | "pi" | "omp") || text.trim_start().starts_with('/') || hangar_night::is_rule(text) { return None; }
    let (home, key, name) = (home.to_owned(), key.to_owned(), name.to_owned());
    tokio::task::spawn_blocking(move || hangar_night::notice(&home, Some(&key), Some(&name), wall_now())).await.ok().flatten()
}

/// A sessão ainda precisa ouvir que o modo acabou.
pub(crate) async fn told(home: &Path, key: &str) {
    let (home, key) = (home.to_owned(), key.to_owned());
    let _ = tokio::task::spawn_blocking(move || hangar_night::told(&home, &key)).await;
}

/// O dono escreveu nesta sessão com o modo ligado: a pergunta dela passa a esperar mais.
pub(crate) fn owner_wrote(st: &AppState, name: &str, text: &str) {
    if !crate::session_write::input::is_relay(text) && !hangar_night::is_answer(text) { lock(&st.night.wrote).insert(name.to_owned(), wall_now()); }
}

/// Recusa da ação que só o dono libera, com a linha no diário da noite. `None`: a sessão não está no modo.
pub(crate) async fn refuse(st: &AppState, session: &str, what: &'static str, detail: String) -> Option<String> {
    let (home, name) = (home(st), session.to_owned());
    let noted = blocking(move || {
        let night = match hangar_night::read(&home) {
            Reading::Off => return Ok(None),
            Reading::Unreadable => return Ok(Some(false)),
            Reading::On(night) => night,
        };
        let now = wall_now();
        let Some(who) = hangar_night::member(&night, None, Some(&name), now) else { return Ok(None) };
        Ok(Some(hangar_night::block(&home, &night, who, what, &detail, None, now)))
    }).await.unwrap_or(Some(false))?;
    Some(hangar_night::refusal("night_mode: o dono está dormindo e isto espera por ele", noted))
}

/// A sessão está no modo agora: a máquina dona de uma integração não tem como saber isso da sessão daqui.
pub(crate) async fn includes(st: &AppState, session: &str) -> bool {
    let (home, name) = (home(st), session.to_owned());
    tokio::task::spawn_blocking(move || match hangar_night::read(&home) {
        Reading::Off => false,
        Reading::Unreadable => true,
        Reading::On(night) => hangar_night::member(&night, None, Some(&name), wall_now()).is_some(),
    }).await.unwrap_or(true)
}

/// Ação do dono pedida por quem não se identificou: com o modo ligado, pode ser uma sessão da noite.
pub(crate) async fn refuse_unidentified(st: &AppState, tool: &str) -> Option<String> {
    let home = home(st);
    if !tokio::task::spawn_blocking(move || active(&home, wall_now())).await.unwrap_or(true) { return None; }
    tracing::warn!(code = "night_caller_unknown", tool, "modo noite: recusada a ação de quem não se identificou");
    Some(hangar_night::refusal("night_mode: o dono está dormindo e não deu para saber que sessão pediu isto", false))
}

/// A tool do Hangar que o modo barra, com o tipo que vai ao relatório.
pub(crate) fn owner_only_tool(name: &str, args: &serde_json::Map<String, Value>) -> Option<&'static str> {
    Some(match name {
        "whatsapp_draft" | "org_pair_request" => "message",
        "webhooks" if !matches!(args.get("action").and_then(Value::as_str), Some("list" | "requests" | "pause")) => "message",
        "request_secret" | "connect_assistant" | "vault_exec" | "vault_file" | "vault_fill" => "vault",
        "continue_on_machine" => "restart",
        _ => return None,
    })
}

pub(crate) async fn view(st: &AppState) -> std::io::Result<NightView> {
    let at = home(st);
    let (reading, newest) = blocking(move || Ok((hangar_night::read(&at), ReportStore::new(&at).newest()))).await?;
    let unseen = match newest {
        // Com a noite aberta o dono precisa ver o estado dela para desligar, mesmo sem a pasta dos relatórios.
        Err(error) if reading != Reading::Off => {
            if crate::warn_limit::allow(None, "night_reports_unreadable") { tracing::warn!(code = "night_reports_unreadable", %error, "modo noite: relatórios sem leitura"); }
            None
        }
        newest => newest?.filter(|report| !report.seen).map(|report| report.id),
    };
    let now = wall_now();
    let night = match &reading { Reading::On(night) => Some(night), _ => None };
    let on = night.map_or(reading == Reading::Unreadable, |night| now < night.ends_at);
    let closing = night.is_some() && !on;
    let closing_failed = closing && night.is_some_and(|night| st.night.failure(&night.id).is_some());
    let rows = match st.list.snapshot().await {
        Ok(produced) => produced.rows,
        // Pode ser a própria causa da falha, que já está no log: o Desligar continua à vista.
        Err(_) if closing_failed => Arc::default(),
        Err(error) => return Err(std::io::Error::other(error.code)),
    };
    let mut sessions = Vec::new();
    for (key, row) in keyed(st, night, &rows).await.into_iter().filter(|(_, row)| mine(row)) {
        let member = night.map(|night| night.chosen(&key, &row.name)).unwrap_or_default();
        let ask = lock(&st.night.asks).get(&key).filter(|ask| on && !member.excluded && ask.counts_down()).map(|ask| (ask.deadline(), ask.recommended));
        sessions.push(NightSession { name: row.name, included: !member.excluded, can_merge: member.can_merge,
            deadline: ask.map(|(deadline, _)| deadline), recommended: ask.is_some_and(|(_, recommended)| recommended) });
    }
    Ok(NightView { on, id: night.map(|n| n.id.clone()), started_at: night.map(|n| n.started_at), ends_at: night.map(|n| n.ends_at),
        now, sessions, unseen, closing, closing_failed, merge_all: Some(night.is_some_and(|night| night.merge_all)) })
}

fn failure(status: StatusCode, code: &str, message: &str) -> Response { json_response(status, detail_body(code, message, json!({}))) }

fn unreadable(error: &std::io::Error) -> Response {
    tracing::warn!(code = "night_unavailable", %error, "modo noite sem leitura ou gravação");
    failure(StatusCode::SERVICE_UNAVAILABLE, "erro_night_unavailable", "não consegui ler ou gravar o modo noite")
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
            match blocking(move || ReportStore::new(&at).list()).await {
                Ok(list) => json_response(StatusCode::OK, json!(renamed(&st, list).await)),
                Err(error) => unreadable(&error),
            }
        }
        (Some("reports"), true) => match serde_json::from_slice::<NightAction>(&body) { Ok(action) => act(&st, action).await, Err(_) => invalid() },
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

fn invalid() -> Response { failure(StatusCode::BAD_REQUEST, "erro_night_invalid", "pedido do modo noite inválido") }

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
/// O nome que o app ainda não tinha visto (rename, sessão recém-aberta) fica como estava.
fn members(rows: &[(String, SessionRow)], wanted: &NightStart, previous: Option<&Night>) -> std::collections::BTreeMap<String, Member> {
    rows.iter().map(|(key, row)| {
        let unseen = wanted.known.as_ref().is_some_and(|known| !known.contains(&row.name));
        let (excluded, can_merge) = if unseen {
            let before = previous.map(|night| night.chosen(key, &row.name)).unwrap_or_default();
            (before.excluded, before.can_merge)
        } else { (wanted.excluded.contains(&row.name), wanted.can_merge.contains(&row.name)) };
        let excluded = excluded || !mine(row);
        (key.clone(), Member { name: row.name.clone(), excluded, can_merge: !excluded && can_merge, conversation: conversation(row) })
    }).collect()
}

fn conversation(row: &SessionRow) -> Option<String> { row.jsonl.as_deref().map(crate::locate::session_key).filter(|id| !id.is_empty()) }

/// Sem a trava instalada o modo não protege nada.
async fn install_guard(st: &AppState) -> Result<(), Response> {
    let accounts = st.accounts.clone();
    let guarded = tokio::task::spawn_blocking(move || {
        crate::install_root::root(&accounts.env.home).ok_or_else(|| vec!["raiz da instalação não encontrada".to_owned()])?;
        crate::harness_setup::sync_guards(&accounts)
    }).await;
    if matches!(guarded, Ok(Ok(()))) { return Ok(()); }
    tracing::warn!(code = "night_guard_failed", ?guarded, "modo noite: a trava dos agentes não foi instalada");
    Err(failure(StatusCode::SERVICE_UNAVAILABLE, "erro_night_guard_failed", "não consegui instalar a trava dos agentes; o modo noite não ligou"))
}

async fn start(st: &Arc<AppState>, wanted: NightStart) -> Response {
    let now = wall_now();
    if !accepted(&wanted, now) { return failure(StatusCode::BAD_REQUEST, "erro_night_hour_invalid", "a hora do fim precisa estar nas próximas 12 horas"); }
    let changing = st.night.changing.lock().await;
    let at = home(st);
    let previous = match blocking({ let at = at.clone(); move || Ok(hangar_night::read(&at)) }).await {
        Ok(Reading::On(night)) => Some(night),
        Ok(_) => None,
        Err(error) => return unreadable(&error),
    };
    // A noite que venceu e ainda não virou relatório não se apaga por cima.
    if let Some(night) = previous.as_ref().filter(|night| now >= night.ends_at) {
        st.night.wake.notify_one();
        let message = st.night.failure(&night.id).map_or_else(|| "o relatório da noite anterior ainda está sendo montado".to_owned(),
            |why| format!("o relatório da noite anterior não fechou: {why}"));
        return failure(StatusCode::CONFLICT, "erro_night_closing", &message);
    }
    // O app repete o pedido a cada ajuste da noite em curso, que já passou por aqui.
    if previous.is_none() && let Err(refusal) = install_guard(st).await { return refusal; }
    // Sem os fatos da lista não se sabe qual sessão é de convidado.
    let rows = match st.list.snapshot().await { Ok(produced) if !produced.facts.unknown => keyed(st, previous.as_ref(), &produced.rows).await,
        _ => return failure(StatusCode::SERVICE_UNAVAILABLE, "erro_lista_indisponivel", "a lista de sessões não respondeu") };
    let night = Night {
        id: previous.as_ref().map_or_else(|| wanted.id.clone(), |night| night.id.clone()),
        started_at: previous.as_ref().map_or(now, |night| night.started_at),
        ends_at: wanted.ends_at, notify: wanted.notify, sessions: members(&rows, &wanted, previous.as_ref()),
        merge_all: wanted.merge_all.unwrap_or_else(|| previous.as_ref().is_some_and(|night| night.merge_all)),
    };
    let saved = night.clone();
    if let Err(error) = blocking(move || saved.save(&at)).await { return unreadable(&error); }
    if previous.is_none() {
        lock(&st.night.asks).clear();
        lock(&st.night.wrote).clear();
        lock(&st.night.decided).clear();
        lock(&st.night.batches).clear();
        lock(&st.night.read).clear();
        lock(&st.night.nudged).clear();
        *lock(&st.night.following) = Some(night.id.clone());
        let busy: Vec<(String, String, bool)> = rows.iter().filter(|(_, row)| row.state == "working" && row.linked_by.is_none() && row.orq_arbiter.is_none())
            .map(|(key, row)| (key, row, night.of(key, &row.name))).filter(|(_, _, m)| !m.excluded)
            .map(|(key, row, m)| (key.clone(), row.name.clone(), m.can_merge)).collect();
        let st = st.clone();
        tokio::spawn(async move { engine::tell(&st, busy).await });
    }
    drop(changing);
    st.night.wake.notify_one();
    shown(st).await
}

fn end(at: &Path, now: f64, unfinished: Option<&(String, String)>) -> std::io::Result<()> {
    let night = match hangar_night::read(at) { Reading::On(night) => night, Reading::Unreadable => return Night::clear(at), Reading::Off => return Ok(()) };
    let Some((id, why)) = unfinished.filter(|(id, _)| *id == night.id && now >= night.ends_at) else {
        // Desligado à mão: o dono já está de volta e não precisa do aviso.
        return Night { ends_at: night.ends_at.min(now), notify: false, ..night }.save(at);
    };
    Night::clear(at)?;
    match Journal::new(at, id).set_aside() {
        Ok(journal) => tracing::warn!(code = "night_abandoned", %why, ?journal, "modo noite: encerrado sem relatório; o diário ficou guardado"),
        Err(error) => tracing::warn!(code = "night_abandoned", %why, %error, "modo noite: encerrado sem relatório; o diário ficou com o nome de antes"),
    }
    Ok(())
}

/// Encerra na hora; o relatório sai logo depois, pelo `engine`, e aparece em `unseen`. A noite vencida que não consegue
/// fechar acaba sem relatório.
async fn stop(st: &Arc<AppState>) -> Response {
    let changing = st.night.changing.lock().await;
    let (at, unfinished) = (home(st), lock(&st.night.unfinished).clone());
    let ended = blocking(move || end(&at, wall_now(), unfinished.as_ref())).await;
    drop(changing);
    if let Err(error) = ended { return unreadable(&error); }
    st.night.wake.notify_one();
    shown(st).await
}

fn authorized(item: &NightWaiting) -> String {
    match (&item.pr, item.kind.as_str()) {
        (Some(pr), "merge") => format!("O dono voltou e autorizou o merge do PR #{} ({}). Confira o CI e a revisão e faça o merge.", pr.number, pr.url),
        (None, "merge") => format!("O dono voltou e autorizou o que o modo noite barrou: {}. Confira o CI e a revisão antes de fazer.", item.detail),
        _ => format!("O dono voltou e autorizou o que o modo noite barrou: {}. Pode fazer agora.", item.detail),
    }
}

fn changed(choice: &NightChoice, answer: &str) -> String {
    let followed = choice.changed_to.as_ref().or(choice.answer.as_ref()).map_or_else(|| "do que você decidiu".to_owned(), |old| format!("de “{old}”"));
    format!("O dono trocou uma escolha feita no modo noite. Na pergunta “{}”, siga “{answer}” em vez {followed}. Ajuste o que já foi feito; o que \
já foi mesclado se corrige numa mudança nova.", choice.question)
}

const ANSWER_CHARS: usize = 2000;

fn missing() -> Response { failure(StatusCode::NOT_FOUND, "erro_night_item_missing", "este item não está mais no relatório") }

async fn act(st: &AppState, action: NightAction) -> Response {
    let _changing = st.night.changing.lock().await;
    let id = match &action { NightAction::Seen { id } | NightAction::Authorize { id, .. } | NightAction::Change { id, .. } => id.clone() };
    let report = match blocking({ let (at, id) = (home(st), id.clone()); move || ReportStore::new(&at).get(&id) }).await {
        Ok(report) => report,
        Err(error) => return unreadable(&error),
    };
    let authorized_item = match action {
        NightAction::Change { item, answer, .. } => return change(st, id, item, answer, report).await,
        NightAction::Authorize { item, .. } => Some(item),
        NightAction::Seen { .. } => None,
    };
    let Some(mut report) = report else { return missing() };
    match authorized_item {
        Some(item) => {
            let Some(waiting) = report.waiting.iter_mut().find(|w| w.id == item && w.can_authorize()) else { return missing() };
            if let Err(refusal) = deliver(st, &waiting.key, &waiting.session, &authorized(waiting)).await { return refusal; }
            waiting.resolved = true;
        }
        None => report.seen = true,
    }
    match saved(st, report).await { Ok(body) => json_response(StatusCode::OK, body), Err(error) => unreadable(&error) }
}

/// Troca a escolha no relatório; com o modo ligado ele ainda não existe, e ela está no diário.
async fn change(st: &AppState, id: String, item: String, answer: String, report: Option<NightReport>) -> Response {
    let answer = answer.trim().to_owned();
    if answer.is_empty() || answer.chars().count() > ANSWER_CHARS { return invalid(); }
    // A máquina que voltou na mesma noite já tem um relatório, sem as escolhas feitas depois dele.
    let report = report.filter(|report| report.choices.iter().any(|choice| choice.id == item));
    let found = match &report {
        Some(report) => report.choices.iter().find(|choice| choice.id == item).cloned(),
        None if !hangar_night::valid_id(&id) => return invalid(),
        None => match choice_tonight(st, &id, &item).await { Ok(found) => found, Err(error) => return unreadable(&error) },
    };
    let Some(mut choice) = found else { return missing() };
    match deliver(st, &choice.key, &choice.session, &changed(&choice, &answer)).await { Ok(name) => choice.session = name, Err(refusal) => return refusal }
    choice.changed_to = Some(answer.clone());
    let written = match report {
        Some(mut report) => {
            if let Some(old) = report.choices.iter_mut().find(|old| old.id == item) { old.clone_from(&choice); }
            saved(st, report).await
        }
        None => {
            let event = Event { at: wall_now(), key: choice.key.clone(), session: choice.session.clone(), kind: Kind::Changed { id: item, answer } };
            let (at, night) = (home(st), id.clone());
            blocking(move || Journal::new(&at, &night).append(&event)).await.map(|()| json!({"ok": true}))
        }
    };
    match written {
        Ok(body) => { asks::note(st, &id, &choice).await; json_response(StatusCode::OK, body) }
        Err(error) => unreadable(&error),
    }
}

async fn choice_tonight(st: &AppState, night: &str, item: &str) -> std::io::Result<Option<NightChoice>> {
    let (at, night, item) = (home(st), night.to_owned(), item.to_owned());
    blocking(move || Ok(chosen(Journal::new(&at, &night).events()?, &item))).await
}

/// A escolha como está agora, com a última troca.
fn chosen(events: Vec<Event>, item: &str) -> Option<NightChoice> {
    let mut found: Option<NightChoice> = None;
    for event in events {
        match event.kind {
            Kind::Choice { id, question, answer, options } if id == item => found = Some(NightChoice { id, key: event.key, session: event.session,
                at: event.at, question, answer, options, changed_to: None }),
            Kind::Changed { id, answer } if id == item => if let Some(choice) = &mut found { choice.changed_to = Some(answer); },
            _ => {}
        }
    }
    found
}

/// Grava o relatório e o devolve como o app o recebe.
async fn saved(st: &AppState, report: NightReport) -> std::io::Result<Value> {
    let (at, copy) = (home(st), report.clone());
    blocking(move || ReportStore::new(&at).save(&copy)).await?;
    Ok(json!(renamed(st, vec![report]).await.pop()))
}

/// O relatório guarda as sessões da hora em que fechou; quem o abre precisa das de agora. Sem a lista, ficam as guardadas.
async fn renamed(st: &AppState, mut reports: Vec<NightReport>) -> Vec<NightReport> {
    if reports.is_empty() { return reports; }
    let Ok(produced) = st.list.snapshot().await else { return reports };
    let live: Vec<(String, String)> = keyed(st, None, &produced.rows).await.into_iter().filter(|(_, row)| mine(row)).map(|(key, row)| (key, row.name)).collect();
    // Logo depois de o servidor subir, a falta na lista não prova que a sessão fechou.
    reports.iter_mut().for_each(|report| refresh(report, &live, !produced.facts.unknown));
    reports
}

/// O nome de agora de cada sessão e, com a lista completa (`whole`), quais já fecharam.
fn refresh(report: &mut NightReport, live: &[(String, String)], whole: bool) {
    let now = |key: &str, session: &mut String| {
        let found = live.iter().find(|(k, name)| same_session((k.as_str(), name.as_str()), (key, session.as_str())));
        if let Some((_, name)) = found { session.clone_from(name); }
        whole.then_some(found.is_none())
    };
    for w in &mut report.waiting { w.closed = now(&w.key, &mut w.session); }
    for f in &mut report.finished { f.closed = now(&f.key, &mut f.session); }
    for c in &mut report.choices { now(&c.key, &mut c.session); }
}

/// A sessão viva é a do relatório. O nome só vale quando uma das duas ficou sem a chave: outra pode ter nascido com ele.
fn same_session((live_key, live_name): (&str, &str), (key, name): (&str, &str)) -> bool {
    live_key == key || (key.is_empty() || key.starts_with("n:") || live_key.starts_with("n:")) && live_name == name
}

/// Manda à sessão pela chave, que segue o rename; devolve o nome de agora.
async fn deliver(st: &AppState, key: &str, name: &str, text: &str) -> Result<String, Response> {
    let rows = st.list.snapshot().await
        .map_err(|_| failure(StatusCode::SERVICE_UNAVAILABLE, "erro_lista_indisponivel", "a lista de sessões não respondeu"))?.rows;
    let own: Vec<SessionRow> = rows.iter().filter(|row| mine(row)).cloned().collect();
    let current = keyed(st, None, &own).await.into_iter()
        .find(|(k, row)| same_session((k.as_str(), row.name.as_str()), (key, name)))
        .map(|(_, row)| row.name)
        .ok_or_else(|| failure(StatusCode::NOT_FOUND, "erro_night_session_gone", "a sessão foi fechada; abra outra para continuar"))?;
    crate::session_write::input::send_text(st, &current, text).await.map_err(|code| {
        st.diag.report(DIARY, &current, &code, "modo noite: a sessão recusou a mensagem");
        failure(StatusCode::CONFLICT, &code, "a sessão não aceitou a mensagem agora")
    })?;
    Ok(current)
}

/// O nome e a conversa que a noite guarda acompanham a sessão, e a sessão de convidado aberta depois sai do modo.
fn refreshed(night: &Night, rows: &[(String, SessionRow)]) -> Option<Night> {
    let mut next = night.clone();
    for (key, row) in rows {
        match next.sessions.get_mut(key) {
            Some(member) => {
                member.name.clone_from(&row.name);
                if let Some(now) = conversation(row) { member.conversation = Some(now); }
            }
            None => {
                // Entrou pelo nome, quando a chave não se leu.
                let before = next.sessions.remove(&format!("n:{}", row.name)).unwrap_or_default();
                let excluded = before.excluded || !mine(row);
                next.sessions.insert(key.clone(), Member { name: row.name.clone(), excluded, can_merge: !excluded && before.can_merge, conversation: conversation(row) });
            }
        }
    }
    (next != *night).then_some(next)
}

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
    fn a_guest_or_bench_session_never_joins_and_merge_needs_the_owner_switch() {
        let rows = vec![("a".to_owned(), row(json!({"name": "a"}))), ("b".to_owned(), row(json!({"name": "b", "owner": "ana"}))),
            ("c".to_owned(), row(json!({"name": "c"}))), ("d".to_owned(), row(json!({"name": "d", "bench_env": "limpo"})))];
        let wanted = NightStart { excluded: vec!["c".into()], can_merge: vec!["a".into(), "b".into(), "c".into()], ..NightStart::default() };
        let found = members(&rows, &wanted, None);
        let state = |key: &str| (found[key].excluded, found[key].can_merge);
        assert_eq!((state("a"), state("b"), state("c")), ((false, true), (true, false), (true, false)));
        assert!(found["d"].excluded);
    }

    #[test]
    fn a_rename_and_a_new_session_reach_the_saved_night() {
        let night = Night { id: "noite-0001".into(), started_at: 0.0, ends_at: 10.0, notify: false, merge_all: false,
            sessions: [("a".to_owned(), Member { name: "velho".into(), excluded: true, ..Default::default() })].into() };
        let next = refreshed(&night, &[("a".to_owned(), row(json!({"name": "novo"}))), ("b".to_owned(), row(json!({"name": "b"})))]).unwrap();
        assert_eq!((next.of("a", "").name.as_str(), next.of("a", "").excluded, next.of("b", "").excluded), ("novo", true, false));
        assert!(refreshed(&next, &[("a".to_owned(), row(json!({"name": "novo"})))]).is_none());
        let talked = refreshed(&next, &[("a".to_owned(), row(json!({"name": "novo", "jsonl": "/k/sessions/wd/c-1/agents/main/wire.jsonl"})))]).unwrap();
        assert_eq!(talked.sessions["a"].conversation.as_deref(), Some("c-1"));
    }

    #[test]
    fn an_adjustment_sent_with_the_old_name_keeps_the_renamed_session_as_it_was() {
        let before = night(10.0);
        let rows = [("a".to_owned(), row(json!({"name": "a"}))), ("b".to_owned(), row(json!({"name": "novo"})))];
        let wanted = |known: Option<Vec<String>>| NightStart { can_merge: vec!["a".into()], known, ..NightStart::default() };
        let found = members(&rows, &wanted(Some(vec!["a".into(), "b".into()])), Some(&before));
        assert_eq!((found["a"].can_merge, found["b"].excluded), (true, true));
        assert!(!members(&rows, &wanted(None), Some(&before))["b"].excluded, "app sem a lista de nomes");
    }

    #[test]
    fn an_unreadable_key_never_splits_a_session_in_two() {
        let mut before = night(10.0);
        let unread = vec![("n:b".to_owned(), row(json!({"name": "b"}))), ("n:c".to_owned(), row(json!({"name": "c"})))];
        assert_eq!(settled(&before, unread).into_iter().map(|(key, _)| key).collect::<Vec<_>>(), ["b", "n:c"]);
        before.sessions.insert("n:c".into(), Member { name: "c".into(), excluded: true, ..Default::default() });
        let next = refreshed(&before, &[("k".to_owned(), row(json!({"name": "c"})))]).unwrap();
        assert!(next.sessions["k"].excluded && !next.sessions.contains_key("n:c"));
    }

    #[test]
    fn a_second_change_starts_from_the_first_one() {
        let event = |kind| Event { at: 1.0, key: "a".into(), session: "a".into(), kind };
        let events = vec![event(Kind::Choice { id: "c1".into(), question: "Qual base?".into(), answer: Some("main".into()), options: Vec::new() }),
            event(Kind::Changed { id: "c1".into(), answer: "dev".into() }), event(Kind::Changed { id: "c2".into(), answer: "outra".into() })];
        let choice = chosen(events, "c1").unwrap();
        assert_eq!(choice.changed_to.as_deref(), Some("dev"));
        assert!(changed(&choice, "beta").contains("de “dev”"));
    }

    #[test]
    fn the_report_shows_the_current_name_of_each_session_and_which_closed() {
        let mut report = NightReport { waiting: vec![NightWaiting { key: "a".into(), session: "velho".into(), ..Default::default() }],
            finished: vec![hangar_api::night::NightFinished { key: "z".into(), session: "fechada".into(), ..Default::default() }], ..Default::default() };
        // Outra sessão nasceu com o nome da que fechou.
        let live = [("a".to_owned(), "novo".to_owned()), ("b".to_owned(), "fechada".to_owned())];
        refresh(&mut report, &live, false);
        assert_eq!((report.waiting[0].closed, report.finished[0].closed), (None, None), "lista incompleta não diz quem fechou");
        refresh(&mut report, &live, true);
        assert_eq!((report.waiting[0].session.as_str(), report.waiting[0].closed), ("novo", Some(false)));
        assert_eq!((report.finished[0].session.as_str(), report.finished[0].closed), ("fechada", Some(true)));
    }

    fn night(ends_at: f64) -> Night {
        let member = |name: &str, excluded| Member { name: name.into(), excluded, ..Default::default() };
        Night { id: "noite-0001".into(), started_at: 0.0, ends_at, notify: true, merge_all: false,
            sessions: [("a".to_owned(), member("a", false)), ("b".to_owned(), member("b", true))].into() }
    }

    #[test]
    fn turning_off_a_night_that_cannot_close_ends_it_and_keeps_the_journal() {
        let home = tempfile::tempdir().unwrap();
        let at = home.path();
        let event = Event { at: 1.0, key: "a".into(), session: "a".into(), kind: Kind::Changed { id: "c".into(), answer: "B".into() } };
        Journal::new(at, "noite-0001").append(&event).unwrap();
        night(10.0).save(at).unwrap();
        // Vencida sem falha: o relatório ainda está a caminho.
        for unfinished in [None, Some(("noite-0000".to_owned(), "disco cheio".to_owned()))] {
            end(at, 20.0, unfinished.as_ref()).unwrap();
            assert!(matches!(hangar_night::read(at), Reading::On(night) if night.ends_at == 10.0 && !night.notify));
        }
        end(at, 20.0, Some(&("noite-0001".to_owned(), "disco cheio".to_owned()))).unwrap();
        assert_eq!(hangar_night::read(at), Reading::Off);
        assert!(Journal::new(at, "noite-0001").events().unwrap().is_empty());
        assert_eq!(Journal::new(at, "noite-0001.unreported").events().unwrap(), [event]);
    }

    #[test]
    fn a_failure_belongs_to_its_own_night() {
        let mode = Mode::default();
        *lock(&mode.unfinished) = Some(("noite-0001".into(), "disco cheio".into()));
        assert_eq!((mode.failure("noite-0001").as_deref(), mode.failure("noite-0002")), (Some("disco cheio"), None));
    }

    #[test]
    fn only_the_machine_and_the_sessions_of_the_night_have_notices_held() {
        let night = night(10.0);
        let held = |session, now| holds(&night, session, now);
        assert!(held(None, 5.0) && held(Some("a"), 5.0));
        assert!(!held(Some("b"), 5.0) && !held(Some("assistente"), 5.0) && !held(None, 10.0) && !held(Some("a"), 10.0));
    }

    #[test]
    fn a_full_list_of_held_notices_drops_the_oldest() {
        let mut held = Vec::new();
        let out = |n: usize| Outgoing::single(&n.to_string(), crate::push::send::Notice::Scheduled(None));
        for n in 0..HELD { assert!(keep(&mut held, out(n)).is_none()); }
        assert_eq!(keep(&mut held, out(HELD)).map(|old| old.session).as_deref(), Some("0"));
        assert_eq!(held.len(), HELD);
    }

    #[tokio::test]
    async fn an_unidentified_caller_is_refused_only_with_the_mode_on() {
        use crate::accounts::{AccountService, environment::AccountEnvironment};
        let home = tempfile::tempdir().unwrap();
        let mut st = AppState::new(crate::config::Config { listen: "127.0.0.1:1".parse().unwrap(), internal_secret: "fixture".into(),
            auth_token: "owner".into(), log_path: None, trusted: crate::auth::TrustedHosts::parse("") });
        let at = home.path().to_str().unwrap();
        st.accounts = AccountService::new(AccountEnvironment::from_pairs([("HOME", at), ("USERPROFILE", at)]));
        assert!(refuse_unidentified(&st, "vault_exec").await.is_none());
        night(1e12).save(home.path()).unwrap();
        assert!(refuse_unidentified(&st, "vault_exec").await.unwrap().contains("night_mode"));
    }

    #[test]
    fn the_authorized_merge_is_the_one_the_session_tried() {
        let item = NightWaiting { kind: "merge".into(), detail: "gh pr merge 55 --squash".into(), ..NightWaiting::default() };
        assert!(authorized(&item).contains("gh pr merge 55"));
        let pr = hangar_api::night::NightPr { number: 60, url: "https://github.com/dono/app/pull/60".into(), ..Default::default() };
        assert!(authorized(&NightWaiting { pr: Some(pr), ..item }).contains("PR #60 (https://"));
    }

    #[test]
    fn reading_the_webhook_list_passes_and_publishing_waits() {
        let args = |value: Value| value.as_object().cloned().unwrap();
        assert_eq!(owner_only_tool("webhooks", &args(json!({"action": "list"}))), None);
        assert_eq!(owner_only_tool("webhooks", &args(json!({"action": "create"}))), Some("message"));
        for asks in ["request_secret", "connect_assistant"] { assert_eq!(owner_only_tool(asks, &args(json!({}))), Some("vault"), "{asks}"); }
        for free in ["html_render", "browser_open"] { assert_eq!(owner_only_tool(free, &args(json!({}))), None, "{free}"); }
    }
}
