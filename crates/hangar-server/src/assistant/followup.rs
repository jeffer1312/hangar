//! O observador das sessões que o Assistente abriu ou acionou: pede uma rodada quando uma delas termina, espera resposta,
//! bate no limite ou cai. A fila e o prazo ficam no banco (`Store::track_session`).
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use hangar_api::assistant::FollowUpEvent;
use hangar_api::chat::ChatEvent;
use hangar_api::session::{SessionRow, runtime_key};
use hangar_assistant::{FollowUp, JournalEntry, JournalStatus, NewFollowUp};
use serde::Deserialize;
use serde_json::Value;
use tokio::time::Instant;

use super::with_store;
use crate::groups::link_return::{self, FollowedTurn};
use crate::list::hub::InternalSubscription;
use crate::mcp::identity::ASSISTANT;
use crate::routes::AppState;

const TICK: Duration = Duration::from_secs(5);
/// Pausa depois de o banco não se deixar ler.
const UNREADABLE_PAUSE: Duration = Duration::from_secs(60);
/// Tempo parada antes de valer como desfecho.
const SETTLE: Duration = Duration::from_secs(20);
/// O limite troca de conta, e a queda e o erro de turno se retomam sozinhos: esperam mais.
const SETTLE_RECOVERABLE: Duration = Duration::from_secs(60);
/// Fora da lista por este tempo, a sessão fechou; cobre a que ainda está abrindo.
const GONE: Duration = Duration::from_secs(60);
const REMOTE_POLL: Duration = Duration::from_secs(60);
const REMOTE_POLL_CANDIDATE: Duration = Duration::from_secs(20);
const REMOTE_WAIT: Duration = Duration::from_secs(5);
/// Os `problema` em que o processo da sessão sem terminal morreu.
const DEAD_PROBLEMS: [&str; 4] = ["headless_nao_subiu", "headless_processo_caiu", "headless_caiu", "codex_headless_nao_subiu"];
/// Os que encerram o turno sem resposta, com a sessão parada em `idle`.
const TURN_PROBLEMS: [&str; 6] = ["headless_turno_erro", "headless_sem_resposta", "headless_sem_login", "codex_sem_login", "antigravity_sem_login",
    "codex_prompt_bloqueado"];
/// Chaves sem nada que separe uma ocorrência da outra: valem de novo depois que a sessão volta a andar.
const STALLED: &str = "stalled";
const LIMITED: &str = "limited";
const MENU: &str = "menu:";
const PROBLEM: &str = "problem:";
/// O Codex não marca `limited` na lista.
const LIMIT_PROBLEM: &str = "codex_limite_uso";

/// O acompanhamento que a rodada atende.
#[derive(Clone, Debug)]
pub(crate) struct Followed {
    pub follow: FollowUp,
    pub journal: Option<JournalEntry>,
}

impl Followed {
    pub(crate) fn event(&self) -> FollowUpEvent {
        self.follow.event.unwrap_or(FollowUpEvent::Unknown)
    }

    /// Um recado responde: a pergunta é texto de um turno que terminou. Formulário, menu e permissão só se respondem na sessão.
    pub(crate) fn answered_by_message(&self) -> bool {
        self.follow.event_key.as_deref().is_some_and(|key| key.starts_with("reply:"))
    }

    /// `alvo` é a sessão desta rodada, com ou sem o id desta máquina na frente.
    pub(crate) fn is_target(&self, alvo: &str, own_server: &str) -> bool {
        let alvo = alvo.trim();
        let own = alvo.split_once("::").filter(|(server, _)| !own_server.is_empty() && *server == own_server).map(|(_, name)| name);
        own.unwrap_or(alvo) == self.follow.target()
    }

    /// A frase do servidor para a rodada que não escreveu nada, e o corpo do push dela.
    pub(crate) fn headline(&self) -> String {
        let session = self.follow.target();
        match self.event() {
            FollowUpEvent::Finished => format!("A sessão {session} terminou."),
            FollowUpEvent::Question => format!("A sessão {session} espera a sua resposta."),
            FollowUpEvent::Permission => format!("A sessão {session} pede a sua permissão."),
            FollowUpEvent::Limited => format!("A sessão {session} bateu no limite de uso."),
            FollowUpEvent::Stalled => format!("A sessão {session} está sem atividade no meio do trabalho."),
            FollowUpEvent::Died => format!("A sessão {session} caiu."),
            FollowUpEvent::Unknown => format!("A sessão {session} parou."),
        }
    }
}

/// A parada sem resposta que o `problema` da linha conta.
fn failure(row: &SessionRow) -> Option<(FollowUpEvent, String)> {
    let reply = reply_key(row);
    match row.problema.as_deref()? {
        problem if DEAD_PROBLEMS.contains(&problem) => Some((FollowUpEvent::Died, "died".to_owned())),
        LIMIT_PROBLEM => Some((FollowUpEvent::Limited, limit_key(row))),
        problem if TURN_PROBLEMS.contains(&problem) => Some((FollowUpEvent::Unknown, format!("{PROBLEM}{problem}:{reply}"))),
        _ => None,
    }
}

/// No menu do limite a linha não traz a última resposta.
fn limit_key(row: &SessionRow) -> String {
    row.last_reply_at.map_or_else(|| LIMITED.to_owned(), |at| format!("{LIMITED}:{at:.3}"))
}

/// A mesma parada: o limite visto no menu e depois com a sessão parada é um só.
fn same_stop(a: &str, b: &str) -> bool {
    a == b || (a.starts_with(LIMITED) && b.starts_with(LIMITED) && (a == LIMITED || b == LIMITED))
}

fn reply_key(row: &SessionRow) -> String {
    row.last_reply_at.map_or_else(|| "-".to_owned(), |at| format!("{at:.3}"))
}

/// O desfecho que a linha da lista mostra, com a chave dele; `None` = nada a tratar ainda.
fn look(base_reply: Option<f64>, row: &SessionRow) -> Option<(FollowUpEvent, String)> {
    if row.state == "dead" {
        return Some((FollowUpEvent::Died, "died".to_owned()));
    }
    let reply = reply_key(row);
    let asks = row.ask_form.is_some() || row.pending_questions > 0;
    // Antes da permissão: o Claude com terminal abre um menu junto com o aviso do limite.
    if row.limited && !asks {
        return Some((FollowUpEvent::Limited, limit_key(row)));
    }
    if row.state == "awaiting_input" || asks {
        // A pergunta que deixa o turno andar também tem id: sem ele, a chave mudaria quando a sessão parasse.
        let form = || row.ask_form.as_ref().and_then(|form| form["interaction_id"].as_str()).filter(|id| !id.is_empty()).map(str::to_owned);
        let key = link_return::open_interaction(row).or_else(form)
            .map_or_else(|| format!("{MENU}{}", row.question.as_deref().unwrap_or_default()), |id| format!("ask:{id}"));
        return Some((if asks { FollowUpEvent::Question } else { FollowUpEvent::Permission }, key));
    }
    if row.state == "working" {
        return row.stalled.then(|| (FollowUpEvent::Stalled, STALLED.to_owned()));
    }
    if row.queue_waiting > 0 {
        return None;
    }
    let answered = row.last_reply_at.is_some_and(|at| base_reply.is_none_or(|base| at > base));
    // Estes dois somem quando o turno anda: junto de uma resposta, ela é só o texto de antes do erro.
    let failed = matches!(row.problema.as_deref(), Some(LIMIT_PROBLEM | "headless_turno_erro"));
    if row.state == "idle" && answered && !failed {
        let event = if row.awaiting_reply { FollowUpEvent::Question } else { FollowUpEvent::Finished };
        return Some((event, format!("reply:{reply}")));
    }
    // Depois da resposta: a vida seguinte à queda ainda mostra o problema da anterior.
    failure(row)
}

const fn settle(event: FollowUpEvent) -> Duration {
    match event {
        FollowUpEvent::Limited | FollowUpEvent::Died | FollowUpEvent::Unknown => SETTLE_RECOVERABLE,
        _ => SETTLE,
    }
}

/// A linha da sessão acompanhada: pela vida, que segue o rename; pelo nome só quando uma das vidas é desconhecida (nome
/// reaproveitado por outra sessão não vale).
fn locate<'a>(follow: &FollowUp, rows: &'a [SessionRow]) -> Option<&'a SessionRow> {
    let life = |row: &'a SessionRow| runtime_key(row.lifecycle_id.as_deref());
    let by_life = follow.life.as_deref().and_then(|wanted| rows.iter().find(|row| life(row) == Some(wanted)));
    by_life.or_else(|| rows.iter().find(|row| row.name == follow.session && (follow.life.is_none() || life(row).is_none())))
}

/// O que se viu de um acompanhamento nas voltas anteriores. Os tempos contam da subida do observador.
#[derive(Default)]
struct Watch {
    candidate: Option<(String, Duration)>,
    missing: Option<Duration>,
    /// A sessão já andou desde o último desfecho visto.
    moved: bool,
}

#[derive(Debug, PartialEq)]
enum Look {
    Wait,
    /// Parada pelo tempo pedido: falta conferir quem pediu o turno.
    Settled(FollowUpEvent, String),
    Gone,
}

impl Watch {
    fn see(&mut self, follow: &FollowUp, row: Option<&SessionRow>, now: Duration) -> Look {
        let Some(row) = row else {
            self.candidate = None;
            let since = *self.missing.get_or_insert(now);
            return if now.saturating_sub(since) >= GONE { Look::Gone } else { Look::Wait };
        };
        self.missing = None;
        let stop = look(follow.base_reply, row);
        self.moved |= row.state == "working" && stop.is_none();
        let again = |key: &str| self.moved && (key == STALLED || key.starts_with(LIMITED) || key.starts_with(MENU) || key.starts_with(PROBLEM));
        let seen = |key: &str| follow.event_key.as_deref().is_some_and(|last| same_stop(last, key)) && !again(key);
        let Some((event, key)) = stop.filter(|(_, key)| !seen(key)) else {
            self.candidate = None;
            return Look::Wait;
        };
        match &self.candidate {
            Some((seen, since)) if *seen == key => {
                if now.saturating_sub(*since) >= settle(event) { Look::Settled(event, key) } else { Look::Wait }
            }
            _ => {
                self.candidate = Some((key, now));
                Look::Wait
            }
        }
    }

    /// Há quanto tempo a sessão está parada no mesmo desfecho.
    fn waited(&self, now: Duration) -> Duration {
        self.candidate.as_ref().map_or(Duration::ZERO, |(_, since)| now.saturating_sub(*since))
    }

    /// Ainda sem resposta certa: conta o tempo de novo.
    fn again(&mut self, now: Duration) {
        if let Some((_, since)) = self.candidate.as_mut() {
            *since = now;
        }
    }
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Queue { direct: bool },
    Wait,
    /// A última resposta é só texto do meio do turno.
    Unfinished,
    /// A última resposta é o erro que parou o turno.
    Failed,
    /// Outra pessoa ou sessão pediu o último turno.
    TakenOver,
}

fn verdict(turn: FollowedTurn, key: &str) -> Verdict {
    match turn {
        FollowedTurn::NotAsked => Verdict::TakenOver,
        // Só a resposta incompleta espera; a pergunta aberta e a queda chegam mesmo sem resposta final.
        FollowedTurn::Unfinished if key.starts_with("reply:") => Verdict::Unfinished,
        FollowedTurn::Failed if key.starts_with("reply:") => Verdict::Failed,
        FollowedTurn::Unfinished | FollowedTurn::Failed | FollowedTurn::Answered => Verdict::Queue { direct: true },
        FollowedTurn::Unknown => Verdict::Queue { direct: false },
    }
}

async fn local_verdict(st: &Arc<AppState>, follow: &FollowUp, row: &SessionRow, event: FollowUpEvent, key: &str) -> Verdict {
    if matches!(event, FollowUpEvent::Finished | FollowUpEvent::Limited | FollowUpEvent::Unknown) && link_return::continues_alone(st, row).await {
        return Verdict::Wait;
    }
    let (row, server, opened, beta) = (row.clone(), st.current_server_id(), follow.opened, crate::coordination_beta::enabled(st));
    let read = tokio::task::spawn_blocking(move || {
        if event == FollowUpEvent::Finished && crate::scheduled_tasks::watch::claude_background_open(&row, crate::accounts::quotas::now()).unwrap_or(false) {
            return None;
        }
        Some(link_return::followed_turn(&row, ASSISTANT, &server, opened, beta))
    })
    .await;
    match read {
        Ok(None) | Err(_) => Verdict::Wait,
        Ok(Some(Ok(turn))) => verdict(turn, key),
        Ok(Some(Err(error))) => {
            tracing::warn!(code = "assistant_followup_unread", kind = ?error.kind(), "conversa da sessão acompanhada ilegível; a rodada só propõe cartão");
            verdict(FollowedTurn::Unknown, key)
        }
    }
}

#[derive(Deserialize)]
struct Peek {
    events: Vec<ChatEvent>,
    #[serde(default)]
    has_more: bool,
    #[serde(default)]
    truncated: bool,
}

async fn remote_verdict(st: &Arc<AppState>, server: &str, follow: &FollowUp, row: &SessionRow, key: &str) -> Verdict {
    let path = format!("/api/sessions/{}/peek?tail=50&max_chars=40000", crate::groups::exit::segment(&row.name));
    let body = match tokio::time::timeout(REMOTE_WAIT, st.peers.call(server, reqwest::Method::GET, &path, None)).await {
        Ok(Ok(body)) => body.unwrap_or(Value::Null),
        // Respondeu, mas não tem a leitura (versão antiga): segue sem saber quem pediu o turno.
        Ok(Err(crate::groups::peers::PeerError::Refused { .. })) => return verdict(FollowedTurn::Unknown, key),
        Ok(Err(_)) | Err(_) => return Verdict::Wait,
    };
    let Ok(peek) = serde_json::from_value::<Peek>(body) else { return verdict(FollowedTurn::Unknown, key) };
    let whole = !peek.has_more && !peek.truncated;
    let turn = link_return::followed_events(peek.events, whole, ASSISTANT, &st.current_server_id(), follow.opened, crate::coordination_beta::enabled(st));
    if turn != FollowedTurn::Answered {
        return verdict(turn, key);
    }
    // A prévia só traz texto: é o fim do histórico que mostra o turno interrompido ou parado em ferramenta.
    let path = format!("/api/sessions/{}/history?limit=20&no_reopen=1", crate::groups::exit::segment(&row.name));
    let events = match tokio::time::timeout(REMOTE_WAIT, st.peers.call(server, reqwest::Method::GET, &path, None)).await {
        Ok(Ok(events)) => serde_json::from_value::<Vec<ChatEvent>>(events.unwrap_or(Value::Null)).ok(),
        Ok(Err(error)) if error.is_transport() && !error.is_unreadable_answer() => return Verdict::Wait,
        Ok(Err(_)) => None,
        Err(_) => return Verdict::Wait,
    };
    verdict(events.map_or(FollowedTurn::Unknown, |events| match link_return::final_answer(&events) {
        Some(_) => FollowedTurn::Answered,
        None => FollowedTurn::Unfinished,
    }), key)
}

/// A lista de outra máquina; `Err` = o tipo da falha, e nada se conclui dela.
pub(super) async fn remote_rows(st: &Arc<AppState>, server: &str) -> Result<Vec<SessionRow>, &'static str> {
    match tokio::time::timeout(REMOTE_WAIT, st.peers.call(server, reqwest::Method::GET, "/api/sessions", None)).await {
        Ok(Ok(rows)) => serde_json::from_value(rows.unwrap_or(Value::Null)).map_err(|_| "unreadable_list"),
        Ok(Err(error)) => Err(error.code()),
        Err(_) => Err("timeout"),
    }
}

/// A linha de agora da sessão acompanhada; `None` = não deu para ler, ou ela saiu da lista. O retrato pronto não serve:
/// com segundos de idade, ainda mostra a pergunta que o dono acabou de responder.
async fn row_now(st: &Arc<AppState>, follow: &FollowUp) -> Option<SessionRow> {
    let rows = match &follow.server {
        Some(server) => remote_rows(st, server).await.ok()?,
        None => return locate(follow, &st.list.refresh().await.ok()?.rows).cloned(),
    };
    locate(follow, &rows).cloned()
}

/// Por que a sessão não aceita agora a resposta pronta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NotAsking {
    /// A lista desta ou da outra máquina não respondeu.
    Unreadable,
    Gone,
    /// Sessão da bancada: um recado muda o que ela mede.
    Bench,
    /// A pergunta dele é de quem o abriu, e ele não está em lista nenhuma do dono.
    Subagent,
    /// Trabalha, tem fila, ou espera num formulário, menu ou permissão: um recado não responde.
    Busy,
}

/// A última resposta da sessão parada que um recado responde (`PendingAsk::reply`). `target` já é o canônico
/// (`suggest::session_target`).
pub(super) async fn asking(st: &Arc<AppState>, target: &str) -> Result<String, NotAsking> {
    let find = |rows: &[SessionRow], name: &str| rows.iter().find(|row| row.name == name).ok_or(NotAsking::Gone).and_then(asked);
    match target.split_once("::") {
        Some((server, name)) => find(&remote_rows(st, server).await.map_err(|_| NotAsking::Unreadable)?, name),
        None => find(&st.list.refresh().await.map_err(|_| NotAsking::Unreadable)?.rows, target),
    }
}

fn asked(row: &SessionRow) -> Result<String, NotAsking> {
    if row.bench_env.is_some() { return Err(NotAsking::Bench); }
    if row.subagent { return Err(NotAsking::Subagent); }
    look(None, row).and_then(|(_, key)| key.strip_prefix("reply:").map(str::to_owned)).ok_or(NotAsking::Busy)
}

/// O desfecho na fila ainda vale; o que mudou na espera (o dono respondeu, a sessão voltou a trabalhar) volta ao
/// observador, e a sessão renomeada é relida da fila com o nome novo.
pub(super) async fn still_waiting(st: &Arc<AppState>, follow: &FollowUp) -> bool {
    let Some(row) = row_now(st, follow).await else { return true };
    if row.name != follow.session {
        return !seen_as(st, follow, &row).await;
    }
    let same = |stop: Option<(FollowUpEvent, String)>| stop.is_some_and(|(_, key)| follow.event_key.as_deref().is_some_and(|last| same_stop(last, &key)));
    if same(look(follow.base_reply, &row)) || (row.state == "idle" && same(failure(&row))) {
        return true;
    }
    let id = follow.id.clone();
    let released = write(st, move |store| store.release_followup(&id)).await;
    if released {
        st.assistant.mark_followups_changed();
    }
    !released
}

/// Grava o nome e a vida que a lista mostra agora.
async fn seen_as(st: &Arc<AppState>, follow: &FollowUp, row: &SessionRow) -> bool {
    let (id, name, life) = (follow.id.clone(), row.name.clone(), runtime_key(row.lifecycle_id.as_deref()).map(str::to_owned));
    write(st, move |store| store.followup_seen(&id, &name, life.as_deref(), Utc::now())).await
}

/// A sessão ainda está parada no desfecho que pediu a rodada; devolve a última resposta dela.
pub(crate) async fn still_finished(st: &Arc<AppState>, follow: &FollowUp) -> Option<f64> {
    let row = row_now(st, follow).await?;
    let (event, key) = look(follow.base_reply, &row)?;
    (event == FollowUpEvent::Finished && follow.event_key.as_ref() == Some(&key)).then_some(row.last_reply_at).flatten()
}

/// O que acompanhar de uma ação do Hangar, visto antes de ela sair.
pub(crate) enum Order {
    Sent(NewFollowUp),
    Opens,
    Untracked,
}

impl Order {
    /// `seen`: o dono viu como a sessão está ao aprovar o cartão; na ordem direta, a pergunta já aberta ainda é novidade.
    pub(crate) async fn before(st: &Arc<AppState>, tool: &str, raw: &serde_json::Map<String, Value>, seen: bool) -> Self {
        let text = |field: &str| raw.get(field).and_then(Value::as_str).filter(|text| !text.trim().is_empty());
        match tool {
            // Sem pedido inicial não há desfecho a esperar.
            "new_session" if text("initial_prompt").is_some() => Self::Opens,
            "send" => match text("alvo") {
                Some(alvo) => sent_to(st, alvo, seen).await.map_or(Self::Untracked, Self::Sent),
                None => Self::Untracked,
            },
            _ => Self::Untracked,
        }
    }

    /// O pedido saiu: passa a acompanhar a sessão. `opened` é a que abriu; o item do diário vem direto ou pelo cartão. A
    /// falha só perde o acompanhamento.
    pub(crate) async fn done(self, st: &Arc<AppState>, opened: Option<&str>, journal_id: Option<String>, card_id: Option<String>) {
        let new = match (self, opened) {
            (Self::Sent(new), _) => new,
            (Self::Opens, Some(target)) => match session_of(st, target).await {
                Some((server, session)) => NewFollowUp { server, session, opened: true, ..NewFollowUp::default() },
                None => return,
            },
            _ => return,
        };
        let new = NewFollowUp { journal_id, card_id, ..new };
        match with_store(st, move |store| store.track_session(new, Utc::now())).await {
            Ok(Some(_)) => st.assistant.mark_followups_changed(),
            Ok(None) => {}
            Err(error) => tracing::warn!(code = error.code, detail = ?error.detail, "a sessão acionada pelo Assistente ficou sem acompanhamento"),
        }
    }
}

/// A máquina (`None` = esta) e o nome da sessão; `None` para o que não é sessão das máquinas do dono.
async fn session_of(st: &Arc<AppState>, alvo: &str) -> Option<(Option<String>, String)> {
    let target = super::suggest::session_target(st, alvo).await
        .inspect_err(|_| tracing::warn!(code = "assistant_followup_unread", kind = "target", "a sessão acionada pelo Assistente ficou sem acompanhamento"))
        .ok()?;
    Some(match target.split_once("::") {
        Some((server, name)) => (Some(server.to_owned()), name.to_owned()),
        None => (None, target),
    })
}

/// Lido antes do recado: a resposta que já existe não conta como a dele.
async fn sent_to(st: &Arc<AppState>, alvo: &str, seen: bool) -> Option<NewFollowUp> {
    let (server, session) = session_of(st, alvo).await?;
    let row = match &server {
        Some(server) => remote_rows(st, server).await.ok().and_then(|rows| rows.into_iter().find(|row| row.name == session)),
        None => st.list.find_row(&session).await.ok().flatten(),
    };
    let life = row.as_ref().and_then(|row| runtime_key(row.lifecycle_id.as_deref())).map(str::to_owned);
    // A pergunta ou o limite que o dono já viu ao aprovar não pede outra rodada.
    let event_key = row.as_ref().filter(|_| seen).and_then(|row| look(row.last_reply_at, row))
        .filter(|(event, _)| matches!(event, FollowUpEvent::Question | FollowUpEvent::Permission | FollowUpEvent::Limited))
        .map(|(_, key)| key);
    // Trabalhando ou esperando, a linha não traz a última resposta: a hora do último movimento, ou o relógio daqui, separa
    // a velha da nova.
    let base_reply = row.and_then(|row| row.last_reply_at.or(row.last_activity)).or_else(|| Some(crate::accounts::quotas::now()));
    Some(NewFollowUp { server, session, life, base_reply, event_key, ..NewFollowUp::default() })
}

struct Remote {
    rows: Result<Vec<SessionRow>, &'static str>,
    read_at: Duration,
}

/// O laço do observador. Sem acompanhamento em curso ele dorme até o próximo.
pub(super) async fn watch(st: Arc<AppState>) {
    st.startup.wait().await;
    let started = Instant::now();
    let mut changed = st.assistant.followups_changed();
    let mut watches: HashMap<String, Watch> = HashMap::new();
    let mut remotes: HashMap<String, Remote> = HashMap::new();
    let mut local: Option<InternalSubscription> = None;
    loop {
        changed.borrow_and_update();
        let all = match with_store(&st, |store| Ok((store.expire_followups(Utc::now())?, store.followups()?))).await {
            Ok((expired, all)) => {
                if expired > 0 {
                    st.assistant.mark_changed();
                }
                all
            }
            Err(error) => {
                tracing::warn!(code = error.code, detail = ?error.detail, "sessões acompanhadas pelo Assistente ilegíveis");
                tokio::time::sleep(UNREADABLE_PAUSE).await;
                continue;
            }
        };
        let watched: Vec<&FollowUp> = all.iter().filter(|follow| follow.event.is_none()).collect();
        watches.retain(|id, _| watched.iter().any(|follow| follow.id == *id));
        remotes.retain(|server, _| watched.iter().any(|follow| follow.server.as_ref() == Some(server)));
        if all.is_empty() {
            local = None;
            if changed.changed().await.is_err() {
                return;
            }
            continue;
        }
        if watched.iter().any(|follow| follow.server.is_none()) {
            let lists = local.get_or_insert_with(|| st.hub.subscribe_internal(&st.list, &st.devices, &st.diag));
            if lists.rows().is_none() {
                lists.wait_rows(TICK).await;
            }
        } else {
            local = None;
        }
        poll_remotes(&st, &watched, &watches, &mut remotes, started).await;
        for follow in &watched {
            let watch = watches.entry(follow.id.clone()).or_default();
            match &follow.server {
                // Vale a hora da leitura: entre duas, a lista de lá não prova que a sessão segue parada.
                Some(server) => if let Some(Remote { rows: Ok(rows), read_at }) = remotes.get(server) {
                    step(&st, follow, rows, watch, *read_at).await;
                },
                None => if let Some(rows) = local.as_ref().and_then(InternalSubscription::rows) {
                    step(&st, follow, &rows, watch, started.elapsed()).await;
                },
            }
        }
        tokio::select! {
            closed = changed.changed() => if closed.is_err() { return },
            () = tokio::time::sleep(TICK) => {}
        }
    }
}

/// Relê, em paralelo, as listas das máquinas vencidas.
async fn poll_remotes(st: &Arc<AppState>, watched: &[&FollowUp], watches: &HashMap<String, Watch>, remotes: &mut HashMap<String, Remote>, started: Instant) {
    let now = started.elapsed();
    let mut due: HashMap<&str, Duration> = HashMap::new();
    for follow in watched {
        let Some(server) = follow.server.as_deref() else { continue };
        let candidate = watches.get(&follow.id).is_some_and(|watch| watch.candidate.is_some());
        let every = if candidate { REMOTE_POLL_CANDIDATE } else { REMOTE_POLL };
        due.entry(server).and_modify(|wait| *wait = every.min(*wait)).or_insert(every);
    }
    due.retain(|server, every| remotes.get(*server).is_none_or(|remote| now.saturating_sub(remote.read_at) >= *every));
    let reads = due.into_keys().map(|server| async move { (server.to_owned(), remote_rows(st, server).await) });
    for (server, rows) in futures_util::future::join_all(reads).await {
        // Uma vez por falha nova: a máquina fora do ar é lida de novo a cada volta.
        if let Err(kind) = &rows
            && remotes.get(&server).is_none_or(|last| last.rows.as_ref().err() != Some(kind))
        {
            tracing::warn!(code = "assistant_followup_unread", %server, kind, "a lista da outra máquina não se leu; a sessão acompanhada espera");
        }
        remotes.insert(server, Remote { rows, read_at: started.elapsed() });
    }
}

async fn step(st: &Arc<AppState>, follow: &FollowUp, rows: &[SessionRow], watch: &mut Watch, now: Duration) {
    let row = locate(follow, rows);
    if let Some(row) = row
        && (row.name != follow.session || (follow.life.is_none() && runtime_key(row.lifecycle_id.as_deref()).is_some()))
    {
        seen_as(st, follow, row).await;
    }
    let id = follow.id.clone();
    let (event, key) = match watch.see(follow, row, now) {
        Look::Wait => return,
        Look::Gone => {
            write(st, move |store| store.end_followup(&id, JournalStatus::Done, "A sessão foi fechada; parei de acompanhar", Utc::now())).await;
            return;
        }
        Look::Settled(event, key) => (event, key),
    };
    let Some(row) = row else { return };
    let verdict = match &follow.server {
        Some(server) => remote_verdict(st, server, follow, row, &key).await,
        None => local_verdict(st, follow, row, event, &key).await,
    };
    match verdict {
        Verdict::Wait => watch.again(now),
        // O turno caiu depois de escrever algo.
        Verdict::Unfinished => match failure(row).filter(|(_, key)| follow.event_key.as_ref() != Some(key)) {
            // O prazo é o da falha, que pode se recuperar sozinha, não o da resposta.
            Some((event, key)) => if watch.waited(now) >= settle(event) { queue(st, id, event, key, true).await },
            None => watch.again(now),
        },
        Verdict::Failed => if watch.waited(now) >= settle(FollowUpEvent::Unknown) { queue(st, id, FollowUpEvent::Unknown, key, true).await },
        Verdict::TakenOver => {
            write(st, move |store| store.end_followup(&id, JournalStatus::Done, "A conversa seguiu com outro pedido; parei de acompanhar", Utc::now())).await;
        }
        Verdict::Queue { direct } => queue(st, id, event, key, direct).await,
    }
}

async fn queue(st: &Arc<AppState>, id: String, event: FollowUpEvent, key: String, direct: bool) {
    write(st, move |store| store.queue_followup(&id, event, &key, direct, Utc::now()).map(drop)).await;
    if let Some(dispatch) = st.assistant.dispatch() {
        dispatch.followup_queued();
    }
}

/// `false` = não gravou.
async fn write(st: &Arc<AppState>, run: impl FnOnce(&hangar_assistant::Store) -> Result<(), hangar_assistant::Error> + Send + 'static) -> bool {
    match with_store(st, move |store| run(store)).await {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(code = error.code, detail = ?error.detail, "acompanhamento da sessão não gravado");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn follow(base_reply: Option<f64>) -> FollowUp {
        FollowUp {
            id: "f1".into(), server: None, session: "api".into(), life: Some("k1".into()), journal_id: None, opened: false, base_reply,
            expires_at: i64::MAX, resumes: 0, attempts: 0, event: None, event_key: None,
        }
    }

    fn row(fields: Value) -> SessionRow {
        let mut row = json!({"name": "api", "lifecycle_id": "k:k1", "state": "idle"});
        row.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        serde_json::from_value(row).unwrap()
    }

    fn event(follow: &FollowUp, fields: Value) -> Option<FollowUpEvent> {
        look(follow.base_reply, &row(fields)).map(|(event, _)| event)
    }

    /// Só a sessão parada numa resposta aceita o texto pronto: formulário, permissão e trabalho em curso não.
    #[test]
    fn only_a_stopped_reply_can_be_answered_by_message() {
        assert!(asked(&row(json!({"last_reply_at": 11.0, "awaiting_reply": true}))).is_ok());
        assert_ne!(asked(&row(json!({"last_reply_at": 11.0}))), asked(&row(json!({"last_reply_at": 12.0}))), "outra resposta é outra pergunta");
        for busy in [json!({"last_reply_at": 11.0, "state": "working"}), json!({"state": "awaiting_input", "ask_form": {"interaction_id": "q1"}}), json!({"state": "awaiting_input"})] {
            assert_eq!(asked(&row(busy.clone())), Err(NotAsking::Busy), "{busy}");
        }
        assert_eq!(asked(&row(json!({"last_reply_at": 11.0, "awaiting_reply": true, "linked_by": "mae", "subagent": true}))), Err(NotAsking::Subagent));
    }

    #[test]
    fn each_stop_maps_to_its_event() {
        let f = follow(Some(10.0));
        assert_eq!(event(&f, json!({"last_reply_at": 11.0})), Some(FollowUpEvent::Finished));
        assert_eq!(event(&f, json!({"last_reply_at": 11.0, "awaiting_reply": true})), Some(FollowUpEvent::Question));
        assert_eq!(event(&f, json!({"state": "awaiting_input", "ask_form": {"interaction_id": "q1"}})), Some(FollowUpEvent::Question));
        assert_eq!(event(&f, json!({"state": "awaiting_input"})), Some(FollowUpEvent::Permission));
        assert_eq!(event(&f, json!({"last_reply_at": 11.0, "limited": true})), Some(FollowUpEvent::Limited));
        assert_eq!(event(&f, json!({"state": "awaiting_input", "limited": true})), Some(FollowUpEvent::Limited), "o menu do limite não é permissão");
        assert_eq!(event(&f, json!({"last_reply_at": 11.0, "problema": "codex_limite_uso"})), Some(FollowUpEvent::Limited), "a resposta é o texto de antes do limite");
        assert_eq!(event(&f, json!({"last_reply_at": 9.0, "problema": "headless_turno_erro"})), Some(FollowUpEvent::Unknown));
        assert_eq!(event(&f, json!({"last_reply_at": 9.0, "problema": "list_capture_failed"})), None, "aviso que não para o turno");
        assert_eq!(event(&f, json!({"state": "working", "stalled": true})), Some(FollowUpEvent::Stalled));
        assert_eq!(event(&f, json!({"state": "dead"})), Some(FollowUpEvent::Died));
        assert_eq!(event(&f, json!({"last_reply_at": 9.0, "problema": "headless_processo_caiu"})), Some(FollowUpEvent::Died));
    }

    #[test]
    fn a_session_still_at_work_has_no_event() {
        let f = follow(Some(10.0));
        assert_eq!(event(&f, json!({"state": "working", "last_reply_at": 11.0})), None);
        assert_eq!(event(&f, json!({"last_reply_at": 10.0})), None, "a resposta de antes do pedido");
        assert_eq!(event(&f, json!({"last_reply_at": 11.0, "queue_waiting": 1})), None, "ainda há recado na fila");
        assert_eq!(event(&f, json!({"last_reply_at": 11.0, "problema": "headless_processo_caiu"})), Some(FollowUpEvent::Finished),
            "a queda anterior à resposta não conta");
    }

    #[test]
    fn a_stop_only_counts_after_it_settles_and_never_twice() {
        let (mut watch, start) = (Watch::default(), Duration::ZERO);
        let mut f = follow(None);
        let done = row(json!({"last_reply_at": 11.0}));
        assert_eq!(watch.see(&f, Some(&done), start), Look::Wait);
        assert_eq!(watch.see(&f, Some(&row(json!({"state": "working"}))), start + SETTLE), Look::Wait, "voltou a trabalhar");
        assert_eq!(watch.see(&f, Some(&done), start + SETTLE), Look::Wait, "a conta recomeça");
        let Look::Settled(event, key) = watch.see(&f, Some(&done), start + SETTLE * 2) else { panic!("parada pelo tempo pedido") };
        assert_eq!(event, FollowUpEvent::Finished);
        f.event_key = Some(key);
        assert_eq!(watch.see(&f, Some(&done), start + SETTLE * 9), Look::Wait);
    }

    #[test]
    fn a_second_stall_counts_after_the_session_moves_again() {
        let (mut watch, start) = (Watch::default(), Duration::ZERO);
        let mut f = follow(None);
        f.event_key = Some(STALLED.to_owned());
        let stalled = row(json!({"state": "working", "stalled": true}));
        assert_eq!(watch.see(&f, Some(&stalled), start), Look::Wait);
        assert_eq!(watch.see(&f, Some(&stalled), start + SETTLE), Look::Wait, "a mesma parada já foi avisada");
        assert_eq!(watch.see(&f, Some(&row(json!({"state": "working"}))), start + SETTLE), Look::Wait);
        assert_eq!(watch.see(&f, Some(&stalled), start + SETTLE), Look::Wait);
        assert_eq!(watch.see(&f, Some(&stalled), start + SETTLE * 2), Look::Settled(FollowUpEvent::Stalled, STALLED.to_owned()));
    }

    #[test]
    fn a_question_open_while_the_session_works_is_told_once() {
        let (mut watch, start) = (Watch::default(), Duration::ZERO);
        let mut f = follow(None);
        let form = json!({"interaction_id": "q1"});
        let asking = row(json!({"state": "working", "pending_questions": 1, "ask_form": form}));
        assert_eq!(watch.see(&f, Some(&asking), start), Look::Wait);
        let Look::Settled(event, key) = watch.see(&f, Some(&asking), start + SETTLE) else { panic!("a pergunta conta com o turno andando") };
        assert_eq!(event, FollowUpEvent::Question);
        f.event_key = Some(key);
        let mut watch = Watch::default();
        for row in [asking, row(json!({"state": "awaiting_input", "ask_form": form}))] {
            assert_eq!(watch.see(&f, Some(&row), start), Look::Wait);
            assert_eq!(watch.see(&f, Some(&row), start + SETTLE), Look::Wait, "a mesma pergunta");
        }
    }

    #[test]
    fn a_second_limit_counts_after_the_session_works_again() {
        let (mut watch, start) = (Watch::default(), Duration::ZERO);
        let mut f = follow(None);
        f.event_key = Some(LIMITED.to_owned());
        let at_menu = row(json!({"state": "awaiting_input", "limited": true}));
        let idle = row(json!({"last_reply_at": 11.0, "limited": true}));
        for row in [&at_menu, &idle] {
            assert_eq!(watch.see(&f, Some(row), start), Look::Wait);
            assert_eq!(watch.see(&f, Some(row), start + SETTLE_RECOVERABLE), Look::Wait, "o mesmo limite");
        }
        f.event_key = Some(limit_key(&idle));
        let later = row(json!({"last_reply_at": 12.0, "limited": true}));
        assert_eq!(watch.see(&f, Some(&later), start), Look::Wait);
        assert!(matches!(watch.see(&f, Some(&later), start + SETTLE_RECOVERABLE), Look::Settled(FollowUpEvent::Limited, _)), "trabalhou sem ser visto");
        assert_eq!(watch.see(&f, Some(&row(json!({"state": "working"}))), start), Look::Wait);
        assert_eq!(watch.see(&f, Some(&at_menu), start), Look::Wait);
        assert_eq!(watch.see(&f, Some(&at_menu), start + SETTLE_RECOVERABLE), Look::Settled(FollowUpEvent::Limited, LIMITED.to_owned()));
    }

    #[test]
    fn a_missing_session_is_given_up_after_the_grace() {
        let (mut watch, f, start) = (Watch::default(), follow(None), Duration::ZERO);
        assert_eq!(watch.see(&f, None, start), Look::Wait);
        assert_eq!(watch.see(&f, Some(&row(json!({}))), start + GONE), Look::Wait, "voltou à lista");
        assert_eq!(watch.see(&f, None, start + GONE), Look::Wait);
        assert_eq!(watch.see(&f, None, start + GONE * 2), Look::Gone);
    }

    #[test]
    fn a_rename_keeps_the_session_and_a_reused_name_does_not() {
        let f = follow(None);
        let renamed = [row(json!({"name": "api-2"}))];
        assert_eq!(locate(&f, &renamed).map(|row| row.name.as_str()), Some("api-2"));
        assert!(locate(&f, &[row(json!({"lifecycle_id": "k:outra"}))]).is_none());
        assert!(locate(&f, &[row(json!({"lifecycle_id": null}))]).is_some());
    }

    #[test]
    fn only_the_assistants_own_turn_asks_for_a_round() {
        assert_eq!(verdict(FollowedTurn::NotAsked, "reply:1"), Verdict::TakenOver);
        assert_eq!(verdict(FollowedTurn::Unfinished, "reply:1"), Verdict::Unfinished);
        assert_eq!(verdict(FollowedTurn::Unfinished, "ask:q1"), Verdict::Queue { direct: true });
        assert_eq!(verdict(FollowedTurn::Failed, "reply:1"), Verdict::Failed, "o erro da API não é conclusão");
        assert_eq!(verdict(FollowedTurn::Unknown, "reply:1"), Verdict::Queue { direct: false });
    }

    #[test]
    fn the_resume_target_is_only_the_followed_session() {
        let followed = Followed { follow: follow(None), journal: None };
        assert!(followed.is_target("api", "pc"));
        assert!(followed.is_target("pc::api", "pc"));
        assert!(!followed.is_target("outro::api", "pc"));
        assert!(!followed.is_target("api-2", "pc"));
    }
}
