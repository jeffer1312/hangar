//! Acompanhamento das execuções ocultas das tarefas agendadas (`hidden` e `hidden_notify`) e rota
//! `POST /api/sessions/{name}/notify-owner` (usada pela tool MCP `notify_owner` e `hangar-send --avisar`).
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_api::session::SessionRow;
use hangar_scheduled_tasks::Visibility;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Notify;

use super::jev::{self, Triage};
use crate::groups::link_state::blocking;
use crate::owner_ask::store::{REPLY_MAX_CHARS, clean_replies, one_line};
use crate::routes::{AppState, cors, gate};
use crate::session_write::{detail_body, json_response, session_name};
use crate::state::monitor::wall_now;
use crate::transcript::history::merged_history_capped;
use crate::transcript::{HistoryRequest, Provider, TAIL_WINDOW};

const TICK: Duration = Duration::from_secs(2);
/// Espera de estabilização após `idle` antes de decidir (evita pegar pausa entre turnos).
const DEFAULT_SETTLE: Duration = Duration::from_secs(10);
/// Limite máximo de guarda de uma execução em memória/disco (evita vazamento se a sessão travar para sempre).
const MAX_RUN_AGE_SECS: f64 = 12.0 * 3600.0;
/// Janela inicial para aguardar a sessão recém-aberta aparecer na lista antes de considerá-la encerrada.
const APPEAR_GRACE_SECS: f64 = 45.0;
const HISTORY_LIMIT: usize = 120;
const MAX_HISTORY_BYTES: u64 = 8 * 1024 * 1024;
/// O modo noite devolve o pedido à sessão: cortado, ele perdia as últimas opções. O push tem o corte dele.
const REASON_MAX_CHARS: usize = 1_500;
/// Não manda repetir: o dono pode já ter respondido ou dispensado, e a repetição reabriria o pedido.
const REPLIES_HINT: &str = "o dono só vê a marca de que você espera por ele: a pergunta precisa estar no texto da sua resposta. Não repita o pedido. No próximo que uma frase curta responda, mande essa frase como sugestão (`replies`, ou `--reply` no hangar-send); com opções A/B/C na conversa, não precisa";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackedRun {
    pub run_id: String,
    pub task_id: String,
    pub task_name: String,
    pub task_prompt: String,
    pub session_name: String,
    pub session_key: String,
    pub visibility: Visibility,
    /// `true` na conversa que a tarefa abriu, também quando outro aviso segue nela: se concluir silenciosa sem precisar
    /// avisar, encerra a sessão (fica no Arquivo).
    pub auto_close_on_silent: bool,
    pub started_at: f64,
    /// Última resposta já existente antes deste disparo (em `Target::Session`), para não confundir turno antigo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_reply_at: Option<f64>,
    #[serde(default)]
    pub saw_working: bool,
    /// Revelação pedida e ainda não gravada: o vigia repete só ela, nunca fecha em silêncio.
    #[serde(default)]
    pub reveal_pending: bool,
    /// Push que o gatilho da revelação pendente pediu; `None` = o padrão do modo (só `hidden_notify` avisa).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal_push: Option<bool>,
    /// O dono já recebeu o resultado por aviso com `keep_hidden`: a triagem do fim do turno não o repete revelando.
    #[serde(default)]
    pub owner_told: bool,
}

impl TrackedRun {
    /// O acompanhamento da conversa que a tarefa abriu.
    pub(super) fn new(attempt: &hangar_scheduled_tasks::Attempt, visibility: Visibility, name: &str, key: &str, started_at: f64) -> Self {
        Self {
            run_id: attempt.id.clone(),
            task_id: attempt.task.id.clone(),
            task_name: attempt.task.input.name.clone(),
            task_prompt: attempt.task.input.prompt.clone(),
            session_name: name.to_owned(),
            session_key: key.to_owned(),
            visibility,
            auto_close_on_silent: true,
            started_at,
            baseline_reply_at: None,
            saw_working: false,
            reveal_pending: false,
            reveal_push: None,
            owner_told: false,
        }
    }
}

const PENDING_REVEAL_TTL_SECS: f64 = 60.0;
const CLOSE_RETRY_BACKOFF_SECS: [u64; 4] = [10, 30, 90, 270];

#[derive(Default)]
struct TrackerState {
    runs: HashMap<String, TrackedRun>,
    /// Pedidos de revelação (`vault_request`, `whatsapp_draft`) recebidos antes de o despacho terminar o registro,
    /// indexados por nome da sessão -> instante `wall_now()`.
    pending_reveals: HashMap<String, f64>,
    /// Avisos com `keep_hidden` recebidos antes de o despacho terminar o registro: chave da sessão -> instante.
    pending_told: HashMap<String, f64>,
    /// `run_id` que já disparou push `Notice::Scheduled` (evita tempestade de push a cada 2s em erro de disco).
    push_sent: HashSet<String>,
}

#[derive(Default)]
pub struct Tracker {
    state: Arc<Mutex<TrackerState>>,
    /// Serializa a gravação no disco para que snapshots concorrentes nunca sobrescrevam estado mais novo.
    disk_lock: Arc<Mutex<()>>,
    wake: Notify,
}

impl Tracker {
    pub fn load(&self, home: &Path) -> io::Result<()> {
        let mut loaded = read_runs(home)?;
        if loaded.is_empty() {
            return Ok(());
        }
        // Aplica a mesma regra de uma execução por sessão: entradas mais novas vencem e nunca sobrescrevem
        // uma execução já registrada em memória para a mesma sessão.
        loaded.sort_by(|a, b| b.started_at.total_cmp(&a.started_at));
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for run in loaded {
            let clash = guard
                .runs
                .values()
                .any(|existing| existing.session_key == run.session_key || existing.session_name == run.session_name);
            if !clash {
                guard.runs.entry(run.run_id.clone()).or_insert(run);
            }
        }
        drop(guard);
        self.wake.notify_one();
        Ok(())
    }

    /// Verifica atomicamente se a sessão já está acompanhada; se não estiver, registra o instante do pedido de
    /// revelação sob a mesma trava (consumido por `register` só se `marked_at >= run.started_at`).
    pub fn check_or_note_pending_reveal(&self, session_name: &str) -> bool {
        let now = wall_now();
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut tracked = false;
        for run in guard.runs.values_mut().filter(|run| run.session_name == session_name) {
            run.reveal_pending = true;
            tracked = true;
        }
        if tracked {
            return true;
        }
        guard
            .pending_reveals
            .retain(|_, at| now - *at < PENDING_REVEAL_TTL_SECS);
        guard.pending_reveals.insert(session_name.to_owned(), now);
        false
    }

    /// O dono escreveu na conversa que a tarefa abriu: ela não pode mais fechar nem continuar oculta. `true` = revelar.
    fn owner_wrote(&self, session_name: &str) -> bool {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut own = false;
        for run in guard.runs.values_mut().filter(|run| run.session_name == session_name && run.auto_close_on_silent) {
            (run.reveal_pending, own) = (true, true);
            run.reveal_push.get_or_insert(false);
        }
        own
    }

    /// Há execução acompanhada nesta vida: trabalhando, em triagem ou fechando.
    pub(super) fn tracks(&self, session_key: &str) -> bool {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).runs.values().any(|run| run.session_key == session_key)
    }

    /// `at`: quando o aviso chegou. A execução dele pode ainda estar em despacho, e `register` a marca.
    async fn note_owner_told(&self, home: &Path, session_name: &str, session_key: &str, at: f64) {
        {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let mut followed = false;
            for run in guard.runs.values_mut().filter(|run| run.session_key == session_key || run.session_name == session_name) {
                (run.owner_told, followed) = (true, true);
            }
            guard.pending_told.retain(|_, told_at| at - *told_at < PENDING_REVEAL_TTL_SECS);
            if !followed { guard.pending_told.insert(session_key.to_owned(), at); }
        }
        self.persist(home).await;
    }

    /// Marca push já enviado para o run ativo desta sessão; devolve `true` apenas na primeira vez.
    fn claim_push(&self, session_name: &str, session_key: Option<&str>) -> bool {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let run_id = guard
            .runs
            .iter()
            .find(|(_, run)| match session_key {
                Some(key) if !key.is_empty() => run.session_key == key,
                _ => run.session_name == session_name,
            })
            .map(|(id, _)| id.clone());
        match run_id {
            Some(id) => guard.push_sent.insert(id),
            None => true,
        }
    }

    async fn persist(&self, home: &Path) {
        let home = home.to_owned();
        let state = self.state.clone();
        let disk_lock = self.disk_lock.clone();
        let res = tokio::task::spawn_blocking(move || {
            let _disk = disk_lock.lock().unwrap_or_else(PoisonError::into_inner);
            let snapshot: Vec<TrackedRun> = state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .runs
                .values()
                .cloned()
                .collect();
            write_runs(&home, &snapshot)
        })
        .await;
        match res {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(code = "scheduled_hidden_store_failed", %error, "execuções ocultas agendadas não gravadas");
            }
            Err(_) => {
                tracing::warn!(code = "scheduled_hidden_store_failed", "tarefa de persistência das execuções ocultas falhou");
            }
        }
    }

    /// Registra o acompanhamento atomicamente e devolve `true` se já havia pedido de revelação
    /// recebido durante este despacho (`marked_at >= run.started_at`).
    pub async fn register(&self, home: &Path, mut run: TrackedRun) -> bool {
        let now = wall_now();
        let pending = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .pending_reveals
                .retain(|_, at| now - *at < PENDING_REVEAL_TTL_SECS);
            let pending = guard
                .pending_reveals
                .remove(&run.session_name)
                .is_some_and(|marked_at| marked_at >= run.started_at);
            // Aviso de antes deste despacho é da execução anterior, e não cala esta.
            run.owner_told |= guard.pending_told.remove(&run.session_key).is_some_and(|told_at| told_at >= run.started_at);
            // Revelação ainda devida pelo acompanhamento substituído passa para o novo.
            let owed_runs: Vec<Option<bool>> = guard
                .runs
                .values()
                .filter(|existing| {
                    existing.reveal_pending
                        && (existing.session_key == run.session_key || existing.session_name == run.session_name)
                })
                .map(|existing| existing.reveal_push)
                .collect();
            let owed = !owed_runs.is_empty();
            // Substitui acompanhamento antigo da mesma sessão (ex.: novo disparo na mesma `Target::Session`).
            let replaced: Vec<String> = guard
                .runs
                .iter()
                .filter(|(_, existing)| existing.session_key == run.session_key || existing.session_name == run.session_name)
                .map(|(id, _)| id.clone())
                .collect();
            for old_id in replaced {
                guard.runs.remove(&old_id);
                guard.push_sent.remove(&old_id);
            }
            run.reveal_pending |= pending || owed;
            // A revelação herdada leva junto o push que o gatilho dela pediu.
            for push in owed_runs.into_iter().flatten() {
                run.reveal_push = Some(run.reveal_push.unwrap_or(false) || push);
            }
            guard.runs.insert(run.run_id.clone(), run);
            pending
        };
        self.persist(home).await;
        self.wake.notify_one();
        pending
    }

    pub fn is_silencing_finished(&self, session_name: &str) -> bool {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.runs.values().any(|run| run.session_name == session_name)
    }

    pub fn has_runs(&self) -> bool {
        !self.state.lock().unwrap_or_else(PoisonError::into_inner).runs.is_empty()
    }

    pub fn contains(&self, run_id: &str) -> bool {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).runs.contains_key(run_id)
    }

    /// Acompanhada e sem revelação pendente: só assim o fechamento silencioso pode seguir.
    fn closable(&self, run_id: &str) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .runs
            .get(run_id)
            .is_some_and(|run| !run.reveal_pending)
    }

    /// Revelação que não gravou: o vigia passa a repeti-la com backoff (`reveal_pending`), sem refazer o
    /// gatilho a cada tique (nem a triagem do Jev). A gravação no disco fica com quem chamou.
    fn note_reveal_failed(&self, session_name: &str, session_key: Option<&str>, send_push: bool) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for run in guard.runs.values_mut().filter(|run| match session_key {
            Some(key) if !key.is_empty() => run.session_key == key,
            _ => run.session_name == session_name,
        }) {
            run.reveal_pending = true;
            // A nova tentativa avisa só se o gatilho original pediu aviso.
            run.reveal_push = Some(run.reveal_push.unwrap_or(false) || send_push);
        }
    }

    async fn mark_reveal_pending(&self, home: &Path, run_id: &str) {
        let changed = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            match guard.runs.get_mut(run_id) {
                Some(run) if !run.reveal_pending => {
                    run.reveal_pending = true;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.persist(home).await;
        }
    }

    pub fn session_key_of(&self, session_name: &str) -> Option<String> {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .runs
            .values()
            .find(|run| run.session_name == session_name)
            .map(|run| run.session_key.clone())
    }

    pub fn snapshot(&self) -> Vec<TrackedRun> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).runs.values().cloned().collect()
    }

    pub async fn mark_working(&self, home: &Path, run_id: &str) {
        let changed = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            match guard.runs.get_mut(run_id) {
                Some(run) if !run.saw_working => {
                    run.saw_working = true;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.persist(home).await;
        }
    }

    pub async fn remove(&self, home: &Path, run_id: &str) -> Option<TrackedRun> {
        let removed = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard.push_sent.remove(run_id);
            guard.runs.remove(run_id)?
        };
        self.persist(home).await;
        Some(removed)
    }

    /// Remove acompanhamento ativo da sessão: quando `session_key` é informada, casa só pela chave
    /// (evita remover uma sessão nova que reutilizou o mesmo nome); cai no nome apenas sem chave.
    pub async fn remove_session(&self, home: &Path, session_name: &str, session_key: Option<&str>) -> Option<TrackedRun> {
        let removed = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let id = guard
                .runs
                .iter()
                .find(|(_, run)| match session_key {
                    Some(key) if !key.is_empty() => run.session_key == key,
                    _ => run.session_name == session_name,
                })
                .map(|(id, _)| id.clone())?;
            guard.push_sent.remove(&id);
            guard.runs.remove(&id)?
        };
        self.persist(home).await;
        Some(removed)
    }
}

/// Resposta final pedida ao agente quando a execução oculta termina sem nada para o dono. Curta e fixa
/// para encerrar em silêncio de forma determinística, sem acionar a triagem do Jev.
pub(crate) const SILENT_REPLY: &str = "OK — nada a reportar";

/// Confere se um bloco textual é apenas o marcador `SILENT_REPLY`, aceitando variações triviais de
/// espaço, caixa, crase de código, travessão/meia-risca/hífen e um ponto final, sem texto extra.
fn is_silent_reply(text: &str) -> bool {
    let mut s = text.trim();
    if s.contains(['\n', '\r']) {
        return false;
    }
    let mut had_dot = false;
    if let Some(inner) = s.strip_suffix('.') {
        s = inner.trim_end();
        had_dot = true;
    }
    if let Some(inner) = s.strip_prefix('`').and_then(|rest| rest.strip_suffix('`')) {
        s = inner.trim();
        if !had_dot && let Some(inner) = s.strip_suffix('.') {
            s = inner.trim_end();
        }
    }
    let Some((head, rest)) = s.split_at_checked(2) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("ok") {
        return false;
    }
    let rest = rest.trim_start();
    let Some(after_dash) = ["—", "–", "--", "-"].into_iter().find_map(|dash| rest.strip_prefix(dash)) else {
        return false;
    };
    let mut words = after_dash.split_whitespace();
    matches!(
        (words.next(), words.next(), words.next(), words.next()),
        (Some(a), Some(b), Some(c), None)
            if a.eq_ignore_ascii_case("nada")
                && b.eq_ignore_ascii_case("a")
                && c.eq_ignore_ascii_case("reportar")
    )
}

/// Instrução curta acrescentada ao pedido despachado (nunca salva no SQLite) nos modos ocultos.
pub(crate) fn wrap_prompt(prompt: &str, visibility: Visibility) -> String {
    match visibility {
        Visibility::Visible => prompt.to_owned(),
        Visibility::Hidden => format!(
            "{prompt}\n\n\
            [Hangar — execução oculta: esta tarefa está rodando oculta e o dono não acompanha esta resposta. \
            Se concluir sem nada para o dono, responda apenas `{SILENT_REPLY}`, sem relatório, números ou resumo do que foi feito. \
            Se algo falhou, ou se o pedido mandou deixar um resultado por escrito, responda só com isso, em poucas linhas.{TOLD_WHEN_ASKED}]"
        ),
        Visibility::HiddenNotify => format!(
            "{prompt}\n\n\
            [Hangar — execução oculta: esta tarefa está rodando oculta para o dono. \
            Se concluir sem nada que precise da atenção do dono, responda apenas `{SILENT_REPLY}`, \
            sem relatório, números ou resumo do que foi feito, e NÃO chame `notify_owner`: \
            uma triagem automática lê a resposta e qualquer detalhe pode mostrar a conversa ao dono sem necessidade. \
            Se encontrar problema, alerta, informação importante ou precisar de decisão do dono, \
            chame a tool MCP `notify_owner` (ou `hangar-send --avisar \"motivo\"`) com um resumo curto.{TOLD_WHEN_ASKED}]"
        ),
    }
}

/// O pedido pode mandar avisar o dono de um resultado de rotina: vale por cima do que a instrução diz do silêncio.
const TOLD_WHEN_ASKED: &str = " Exceção: se o pedido acima mandar avisar o dono do resultado, avise com `notify_owner`, `kind: \"done\"` e `keep_hidden: true` \
    (ou `hangar-send --avisar --kind done --keep-hidden \"resultado\"`), que manda o aviso ao celular sem mostrar a conversa, e termine com a resposta curta.";

/// O que o vigia fez com uma execução oculta, no diário (`tarefa_oculta.desfecho`): `outcome` é o desfecho
/// (`revelada`, `fechada`, `mantida_oculta`, `solta`, `revelacao_falhou`) e `cause`, o motivo. Sem texto da conversa.
pub(crate) fn note_outcome(st: &AppState, session: &str, outcome: &'static str, cause: &str, extra: serde_json::Value) {
    let mut line = json!({"evento": "scheduled_hidden.outcome", "nivel": "ok", "sessao": session, "codigo": outcome, "cause": cause});
    if let (Some(line), serde_json::Value::Object(extra)) = (line.as_object_mut(), extra) {
        line.extend(extra);
    }
    st.diag.record_line(line);
}

pub(crate) fn note_run(st: &AppState, run: &TrackedRun, session: &str, outcome: &'static str, cause: &str) {
    note_outcome(st, session, outcome, cause, json!({"task": run.task_id, "visibility": visibility_code(run.visibility)}));
}

fn visibility_code(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Visible => "visible",
        Visibility::Hidden => "hidden",
        Visibility::HiddenNotify => "hidden_notify",
    }
}

fn runs_path(home: &Path) -> PathBuf {
    home.join(".hangar").join("scheduled-hidden-runs.json")
}

fn read_runs(home: &Path) -> io::Result<Vec<TrackedRun>> {
    let path = runs_path(home);
    if !path.exists() {
        return Ok(Vec::new());
    }
    match crate::runtime::queue::read_replaced(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn write_runs(home: &Path, runs: &[TrackedRun]) -> io::Result<()> {
    let path = runs_path(home);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::runtime::queue::atomic_write(&path, &serde_json::to_vec(runs)?)
}

fn clean_reason(raw: Option<&str>) -> Option<String> {
    // As quebras ficam: as opções do pedido vêm uma por linha.
    let lines: Vec<String> = raw?.lines().map(one_line).filter(|line| !line.is_empty()).collect();
    let trimmed = lines.join("\n");
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= REASON_MAX_CHARS {
        return Some(trimmed);
    }
    let clipped: String = trimmed.chars().take(REASON_MAX_CHARS - 1).collect();
    Some(format!("{}…", clipped.trim_end()))
}

pub(super) fn list_home(st: &AppState) -> PathBuf {
    st.list
        .env()
        .dirs
        .as_ref()
        .map(|dirs| dirs.home.clone())
        .unwrap_or_else(|| st.accounts.env.home.clone())
}

fn queue_path(st: &AppState, session_name: &str) -> PathBuf {
    let claude_dir = st
        .list
        .env()
        .dirs
        .as_ref()
        .map(|dirs| dirs.claude.clone())
        .unwrap_or_else(|| st.accounts.env.claude_base.clone());
    hangar_runtime_queue::projection_path(&claude_dir.join(".hangar-queue"), session_name)
}

fn send_scheduled_push(st: &Arc<AppState>, session_name: &str, reason: Option<String>) {
    crate::push::watch::suppress_finished(session_name);
    match crate::push::send::Sender::from_state(st.clone()) {
        Ok(sender) => sender.scheduled_notice(session_name, reason),
        Err(error) => {
            tracing::warn!(code = "scheduled_push_unavailable", session = session_name, %error, "push de tarefa agendada oculta indisponível");
            st.diag.report("rust.scheduled_tasks", session_name, "scheduled_push_unavailable", "push de tarefa agendada oculta indisponível");
        }
    }
}

/// Se o aviso sai desta máquina: sem isso, quem pediu ouviria que o dono soube, e a triagem se calaria por ele.
async fn push_ready(st: &Arc<AppState>, session_name: &str) -> bool {
    let ready = match crate::push::send::Sender::from_state(st.clone()) {
        Ok(sender) => sender.prefs_readable().await,
        Err(_) => false,
    };
    if !ready {
        tracing::warn!(code = "scheduled_push_unavailable", session = session_name, "aviso ao celular recusado: o envio não está pronto nesta máquina");
        st.diag.report("rust.scheduled_tasks", session_name, "scheduled_push_unavailable", "aviso ao celular recusado: o envio não está pronto nesta máquina");
    }
    ready
}

/// Revela a sessão na lista do dono, encerra o acompanhamento silencioso somente após gravar no disco
/// e (se pedido) manda push — inclusive se a gravação no disco falhar, para o dono não ficar sem aviso.
/// `cause` vai ao diário (`tarefa_oculta.desfecho`) para dizer qual gatilho revelou a conversa.
pub(crate) async fn reveal_session(
    st: &Arc<AppState>,
    session_name: &str,
    session_key: Option<String>,
    reason: Option<String>,
    send_push: bool,
    cause: &'static str,
) -> Result<bool, &'static str> {
    let home = list_home(st);
    let key = match session_key {
        Some(key) if !key.is_empty() => Some(key),
        _ => {
            let lifecycle = st
                .list
                .find_row(session_name)
                .await
                .ok()
                .flatten()
                .and_then(|row| row.lifecycle_id);
            crate::dictation::rename_suggestion::key_of(st, session_name, lifecycle.as_deref())
                .await
                .or_else(|| st.scheduled_tasks.tracker.session_key_of(session_name))
        }
    };
    let mut revealed = false;
    // A marca de oculta saiu agora: um "Mostrar" que chegou antes deixa só a gravação, sem desfecho repetido.
    let mut unhid = false;
    if let Some(key_ref) = key.as_ref() {
        let now = wall_now();
        let (home_write, key_write) = (home.clone(), key_ref.clone());
        let write_result = tokio::task::spawn_blocking(move || {
            if crate::session_visibility::store::registered(&home_write, &key_write)? {
                let was_hidden = is_still_hidden(&home_write, &key_write)?;
                crate::session_visibility::store::set_hidden(&home_write, &key_write, false, now)?;
                Ok::<_, io::Error>((true, was_hidden))
            } else {
                Ok((false, false))
            }
        })
        .await;
        match write_result {
            Ok(Ok((done, was_hidden))) => {
                revealed = done;
                unhid = was_hidden;
                if done {
                    crate::session_visibility::fill::forget(session_name);
                    st.list.invalidate();
                }
            }
            Ok(Err(error)) => {
                tracing::warn!(code = "session_hidden_store_failed", session = session_name, %error, "falha ao revelar sessão oculta");
                st.diag.report("rust.scheduled_tasks", session_name, "session_hidden_store_failed", "falha ao revelar sessão oculta");
                let pushed = send_push && st.scheduled_tasks.tracker.claim_push(session_name, key.as_deref());
                if pushed {
                    send_scheduled_push(st, session_name, reason);
                }
                // Guarda a revelação pendente, marcada só em memória, para sobreviver a um reinício.
                st.scheduled_tasks.tracker.note_reveal_failed(session_name, key.as_deref(), send_push);
                st.scheduled_tasks.tracker.persist(&home).await;
                note_outcome(st, session_name, "reveal_failed", cause, json!({"push": u8::from(pushed)}));
                return Err("session_hidden_store_failed");
            }
            Err(_) => {
                tracing::warn!(code = "session_hidden_store_failed", session = session_name, "tarefa de revelação da sessão oculta falhou");
                st.diag.report("rust.scheduled_tasks", session_name, "session_hidden_store_failed", "tarefa de revelação da sessão oculta falhou");
                let pushed = send_push && st.scheduled_tasks.tracker.claim_push(session_name, key.as_deref());
                if pushed {
                    send_scheduled_push(st, session_name, reason);
                }
                // Guarda a revelação pendente, marcada só em memória, para sobreviver a um reinício.
                st.scheduled_tasks.tracker.note_reveal_failed(session_name, key.as_deref(), send_push);
                st.scheduled_tasks.tracker.persist(&home).await;
                note_outcome(st, session_name, "reveal_failed", cause, json!({"push": u8::from(pushed)}));
                return Err("session_hidden_store_failed");
            }
        }
    }
    let should_push = send_push && st.scheduled_tasks.tracker.claim_push(session_name, key.as_deref());
    let removed = st
        .scheduled_tasks
        .tracker
        .remove_session(&home, session_name, key.as_deref())
        .await;
    if should_push {
        send_scheduled_push(st, session_name, reason);
    }
    // Só conta como desfecho de tarefa oculta o que era acompanhado ou estava oculto: o `notify_owner` de uma
    // sessão comum não entra no diário como revelação.
    if removed.is_some() || unhid {
        let mut extra = json!({"push": u8::from(should_push), "unhid": u8::from(unhid)});
        if let Some(run) = &removed {
            extra["task"] = json!(run.task_id);
            extra["visibility"] = json!(visibility_code(run.visibility));
        }
        note_outcome(st, session_name, "revealed", cause, extra);
    }
    Ok(revealed)
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct NotifyOwnerBody {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    kind: Option<crate::owner_ask::Kind>,
    #[serde(default)]
    replies: Vec<String>,
    /// Avisa o celular e deixa a conversa oculta como está. Só no `done`: no `needs_you` o dono precisa achá-la.
    #[serde(default)]
    keep_hidden: bool,
}

fn replies_hint(kind: crate::owner_ask::Kind, replies: &[String]) -> Option<&'static str> {
    (kind == crate::owner_ask::Kind::NeedsYou && replies.is_empty()).then_some(REPLIES_HINT)
}

fn refuse(status: StatusCode, code: &str, msg: &str) -> Response {
    json_response(status, detail_body(code, msg, json!({})))
}

/// `POST /api/sessions/{name}/notify-owner`: revela a sessão oculta na lista do dono; com `kind`, abre ou fecha o pedido dela.
/// `DELETE ?at=`: o dono tira da tela, sem responder, o pedido daquela hora.
pub async fn notify_owner_route(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let headers = req.headers().clone();
    let mut response = match gate(&st, peer, &req).await {
        Err(e) => crate::auth::unavailable(e),
        Ok((_, false)) => refuse(
            StatusCode::FORBIDDEN,
            "session_hidden_owner_only",
            "só o dono pode revelar ou avisar a partir desta sessão",
        ),
        Ok((_, true)) => match session_name(req.uri().path()) {
            None => StatusCode::NOT_FOUND.into_response(),
            Some(name) if *req.method() == axum::http::Method::DELETE => {
                let asked = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(key, _)| key == "at").and_then(|(_, at)| at.parse::<f64>().ok());
                match asked {
                    None => refuse(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "informe em `at` o pedido a dispensar"),
                    Some(at) if crate::owner_ask::dismiss(&st, &name, at).await => StatusCode::NO_CONTENT.into_response(),
                    Some(_) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "owner_ask_store_failed", "o pedido não foi dispensado"),
                }
            }
            Some(name) => handle_notify_owner(&st, &name, req).await,
        },
    };
    cors(&headers, response.headers_mut());
    response
}

async fn handle_notify_owner(st: &Arc<AppState>, name: &str, req: Request) -> Response {
    let bytes = match to_bytes(req.into_body(), 16 * 1024).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return refuse(
                StatusCode::BAD_REQUEST,
                "erro_corpo_invalido",
                "o motivo do aviso ultrapassa 16 KiB",
            );
        }
    };
    let parsed: NotifyOwnerBody = if bytes.is_empty() {
        NotifyOwnerBody::default()
    } else {
        match serde_json::from_slice(&bytes) {
            Ok(body) => body,
            Err(_) => {
                return refuse(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "erro_corpo_invalido",
                    "corpo inválido; informe {\"reason\": \"...\"}",
                );
            }
        }
    };
    if parsed.keep_hidden && parsed.kind != Some(crate::owner_ask::Kind::Done) {
        return refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "notify_owner_keep_hidden_done_only",
            "`keep_hidden` só vale com `kind` `done`: para o dono responder, a conversa precisa aparecer na lista",
        );
    }
    let row = match st.list.find_row(name).await {
        Ok(Some(row)) => row,
        Ok(None) => return refuse(StatusCode::NOT_FOUND, "erro_sessao_inexistente", "a sessão não existe"),
        Err(e) => return refuse(StatusCode::SERVICE_UNAVAILABLE, e.code, e.detail),
    };
    // `resolved` só fecha um pedido antigo: não avisa ninguém.
    if parsed.kind != Some(crate::owner_ask::Kind::Resolved) && crate::coordination_beta::speaks_through_parent(st, name, crate::coordination_beta::ChildNotice::Ending).await {
        return refuse(
            StatusCode::CONFLICT,
            "notify_owner_linked_child",
            "esta sessão é filha de uma coordenadora, e só a coordenadora avisa o dono. Ponha o pedido ou o resultado na sua resposta final, que volta sozinha para ela, ou mande agora com a tool `send`",
        );
    }
    let key = crate::dictation::rename_suggestion::key_of(st, name, row.lifecycle_id.as_deref()).await;
    let scheduled = st.scheduled_tasks.tracker.snapshot().iter().any(|run| run.session_name == name || key.as_deref() == Some(run.session_key.as_str()));
    let reason = clean_reason(parsed.reason.as_deref());
    let notice = reason.as_deref().map(one_line);
    // Com `kind`, a sessão só fica marcada; avisa o celular apenas a tarefa agendada, que rodava oculta. O registro vem antes: recusado, a
    // sessão segue oculta e acompanhada.
    if let Some(kind) = parsed.kind {
        let Some(replies) = clean_replies(&parsed.replies) else {
            return refuse(StatusCode::UNPROCESSABLE_ENTITY, "owner_ask_replies_invalid", &format!("a resposta sugerida em `replies` vai até {REPLY_MAX_CHARS} caracteres"));
        };
        let hint = replies_hint(kind, &replies);
        let home = list_home(st);
        // Só a conversa de uma tarefa avisa sem aparecer: a acompanhada, ou a que uma tarefa abriu e o vigia já soltou.
        let mut hidden_key = None;
        if parsed.keep_hidden && !scheduled {
            hidden_key = hidden_by_a_task(st, name).await;
        } else if parsed.keep_hidden && let Some(key) = key.clone().or_else(|| st.scheduled_tasks.tracker.session_key_of(name)) {
            let (home, looked) = (home.clone(), key.clone());
            match blocking(move || is_still_hidden(&home, &looked)).await {
                Ok(hidden) => hidden_key = hidden.then_some(key),
                Err(_) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, "session_hidden_store_failed", "não foi possível ler se a sessão está oculta; o dono não foi avisado"),
            }
        }
        if hidden_key.is_some() && !push_ready(st, name).await {
            return refuse(StatusCode::INTERNAL_SERVER_ERROR, "scheduled_push_unavailable", "o aviso não saiu: o envio ao celular não está pronto nesta máquina. A conversa segue oculta; tente de novo ou avise sem `keep_hidden`");
        }
        match crate::owner_ask::declare(st, &row, kind, reason.clone(), replies).await {
            Ok(()) => {}
            Err("owner_ask_without_reason") => return refuse(StatusCode::UNPROCESSABLE_ENTITY, "owner_ask_without_reason", "informe em `reason` o pedido ou o resultado"),
            Err(code) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, code, "o aviso ao dono não foi registrado"),
        }
        // Sem `claim_push`: a execução segue acompanhada, e um motivo real de revelar ainda avisa.
        if let Some(key) = &hidden_key {
            st.scheduled_tasks.tracker.note_owner_told(&home, name, key, wall_now()).await;
            send_scheduled_push(st, name, notice);
        } else if let Err(code) = reveal_session(st, name, key, notice, scheduled && kind != crate::owner_ask::Kind::Resolved, "notify_owner").await {
            return refuse(StatusCode::INTERNAL_SERVER_ERROR, code, "o aviso foi registrado, mas não foi possível revelar a sessão");
        }
        let mut body = json!({"ok": true, "session": name, "reason": reason, "owner_view": crate::presence::owner_view(name).as_str()});
        if hidden_key.is_some() { body["kept_hidden"] = json!(true); }
        if let Some(hint) = hint { body["hint"] = json!(hint); }
        return json_response(StatusCode::OK, body);
    }
    match reveal_session(st, name, key, notice.clone(), true, "notify_owner").await {
        Ok(revealed) => json_response(
            StatusCode::OK,
            json!({"ok": true, "session": name, "revealed": revealed, "reason": notice, "owner_view": crate::presence::owner_view(name).as_str()}),
        ),
        Err(code) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            code,
            "não foi possível revelar a sessão",
        ),
    }
}

/// O dono escreveu na sessão: a conversa oculta que uma tarefa abriu passa a ser dele.
pub(crate) async fn owner_wrote(st: &Arc<AppState>, name: &str) {
    let tracked = st.scheduled_tasks.tracker.owner_wrote(name);
    let key = hidden_by_a_task(st, name).await;
    if tracked || key.is_some() {
        let _ = reveal_session(st, name, key, None, false, "owner_wrote").await;
    }
}

/// A chave da sessão oculta que uma tarefa abriu, também depois que o vigia a soltou (limite de uso, prazo).
async fn hidden_by_a_task(st: &AppState, name: &str) -> Option<String> {
    let home = list_home(st);
    let read = { let home = home.clone(); blocking(move || crate::session_visibility::store::read(&home)).await };
    let marks = match read {
        Ok(marks) => marks,
        Err(error) => {
            tracing::warn!(code = "session_hidden_store_failed", session = name, %error, "marcas de oculta ilegíveis; a conversa da tarefa não foi reconhecida");
            return None;
        }
    };
    if !marks.values().any(|mark| mark.hidden) {
        return None;
    }
    let life = st.list.find_row(name).await.ok().flatten().and_then(|row| row.lifecycle_id);
    let key = crate::dictation::rename_suggestion::key_of(st, name, life.as_deref()).await?;
    if !marks.get(&key).is_some_and(|mark| mark.hidden) {
        return None;
    }
    let looked = key.clone();
    let spec = blocking(move || crate::session_open::record::read(&home, &looked)).await.ok().flatten()?;
    spec.scheduled_task.is_some().then_some(key)
}

/// Inicia a vigia das execuções ocultas agendadas. Dorme sem assinatura da lista quando não há nenhuma ativa.
pub(crate) fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        st.startup.wait().await;
        let home = list_home(&st);
        let tracker = st.scheduled_tasks.tracker.clone();
        let home_load = home.clone();
        let tracker_load = tracker.clone();
        match tokio::task::spawn_blocking(move || tracker_load.load(&home_load)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(code = "scheduled_hidden_store_unreadable", %error, "execuções ocultas agendadas ilegíveis no disco");
                st.diag.report("rust.scheduled_tasks", "scheduled_tasks", "scheduled_hidden_store_unreadable", "execuções ocultas agendadas ilegíveis no disco");
            }
            Err(_) => {
                tracing::warn!(code = "scheduled_hidden_store_unreadable", "tarefa de carga das execuções ocultas falhou");
                st.diag.report("rust.scheduled_tasks", "scheduled_tasks", "scheduled_hidden_store_unreadable", "tarefa de carga das execuções ocultas falhou");
            }
        }
        let settle = DEFAULT_SETTLE;
        let mut idle_since: HashMap<String, (Instant, Option<f64>)> = HashMap::new();
        let mut close_retries: HashMap<String, CloseRetry> = HashMap::new();
        loop {
            if !tracker.has_runs() {
                idle_since.clear();
                close_retries.clear();
                tracker.wake.notified().await;
                continue;
            }
            let sub = st.hub.subscribe_internal(&st.list, &st.devices, &st.diag);
            while tracker.has_runs() {
                tokio::time::sleep(TICK).await;
                let Some(rows) = sub.rows() else {
                    idle_since.clear();
                    continue;
                };
                let runs = tracker.snapshot();
                for run in runs {
                    step_run(&st, &home, &run, &rows, settle, &mut idle_since, &mut close_retries).await;
                }
            }
            idle_since.clear();
            close_retries.clear();
        }
    })
}

fn find_row<'a>(rows: &'a [SessionRow], run: &TrackedRun) -> Option<&'a SessionRow> {
    rows.iter()
        .find(|row| {
            crate::list::links::runtime_key(row.lifecycle_id.as_deref()) == Some(run.session_key.as_str())
        })
        .or_else(|| rows.iter().find(|row| row.name == run.session_name))
}

pub(super) fn is_still_hidden(home: &Path, key: &str) -> io::Result<bool> {
    let marks = crate::session_visibility::store::read(home)?;
    Ok(marks.get(key).is_some_and(|mark| mark.hidden))
}

fn has_new_reply(run: &TrackedRun, row: &SessionRow) -> bool {
    if let Some(reply_at) = row.last_reply_at {
        return match run.baseline_reply_at {
            Some(base) => reply_at > base,
            None if !run.auto_close_on_silent => reply_at >= run.started_at || run.saw_working,
            None => true,
        };
    }
    run.saw_working && row.last_reply.is_some()
}

#[derive(Debug, Default, PartialEq, Eq)]
struct TurnReply {
    text: Option<String>,
    prompt_seen: bool,
    last_is_coord: bool,
    last_is_silent: bool,
    last_offset: Option<u64>,
    last_ts_ms: Option<i64>,
}

fn is_disruptive_notice(ev: &ChatEvent) -> bool {
    ev.kind == ChatKind::Notice
        && (ev.hook_error.is_some()
            || matches!(ev.text.as_deref(), Some("interrupted" | "turn_aborted" | "hook_prompt" | "hook_failed")))
}

/// Confere na projeção da fila (`.hangar-queue/<nome>.jsonl`) se há falha de hook gravada ou
/// atualizada em/após `floor_ts`, sem mesclar a fila inteira no turno (o que misturaria notas de
/// inicialização e avisos retidos com a resposta do assistente).
fn queue_has_hook_error_after(path: &Path, floor_ts: f64) -> io::Result<bool> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    for line in raw.lines() {
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if entry["papel"].as_str() != Some("assistant") {
            continue;
        }
        if !entry["hook_error"].as_str().is_some_and(|s| !s.trim().is_empty()) {
            continue;
        }
        // Usa apenas timestamp numérico explícito (`updated_ts` prevalece em falhas repetidas).
        let Some(entry_ts) = entry["updated_ts"]
            .as_f64()
            .or_else(|| entry["ts"].as_f64())
            .filter(|ts| ts.is_finite())
        else {
            continue;
        };
        if entry_ts >= floor_ts {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A resposta do último turno, se o pedido dele foi visto na leitura, se o último bloco textual
/// é apenas de coordenação (`[coord-interno]` ou `[coord-update]`) e se encerra com `SILENT_REPLY`.
fn read_last_turn_reply(row: &SessionRow, queue: Option<PathBuf>, run_started_at: f64) -> io::Result<TurnReply> {
    let jsonl = row.jsonl.as_deref().filter(|p| !p.is_empty());
    let provider = Provider::parse(&row.provider);
    if let (Some(jsonl), Some(provider)) = (jsonl, provider) {
        let req = HistoryRequest {
            provider,
            jsonl: PathBuf::from(jsonl),
            queue: None,
            limit: Some(HISTORY_LIMIT),
            tail_window: TAIL_WINDOW,
        };
        // Com transcript, o `last_reply` pode ser de um turno anterior: a resposta sai só da janela.
        let mut turn = turn_reply_with_coord(&merged_history_capped(&req, MAX_HISTORY_BYTES)?);
        if turn.last_is_silent {
            let transcript_failed = match turn.last_offset {
                Some(offset) => crate::transcript::turn_facts::failed_or_interrupted_after(provider, Path::new(jsonl), offset)
                    .unwrap_or(true),
                None => true,
            };
            let floor_ts = turn.last_ts_ms.map_or(run_started_at, |ms| ms as f64 / 1000.0);
            let queue_failed = queue
                .as_deref()
                .is_some_and(|path| queue_has_hook_error_after(path, floor_ts).unwrap_or(true));
            if transcript_failed || queue_failed {
                turn.last_is_silent = false;
            }
        }
        return Ok(turn);
    }
    let reply = row.last_reply.clone().filter(|t| !t.trim().is_empty());
    let last_is_coord = reply
        .as_deref()
        .is_some_and(hangar_delegation::coord_marker::is_coord_only_reply);
    let last_is_silent = reply.as_deref().is_some_and(is_silent_reply);
    Ok(TurnReply {
        text: reply,
        prompt_seen: true,
        last_is_coord,
        last_is_silent,
        last_offset: None,
        last_ts_ms: None,
    })
}

/// O texto do assistente depois do último pedido. Turno com mais eventos que a janela (muitas ferramentas) fica
/// sem o pedido nela: vale o fim, que é todo do turno atual, e `prompt_seen == false` diz que o começo não foi lido.
fn turn_reply_with_coord(events: &[ChatEvent]) -> TurnReply {
    let prompt_at = events.iter().rposition(|ev| ev.kind == ChatKind::UserMsg);
    let tail = &events[prompt_at.map_or(0, |idx| idx + 1)..];
    let final_start = tail
        .iter()
        .rposition(|ev| matches!(ev.kind, ChatKind::ToolUse | ChatKind::ToolResult))
        .map_or(0, |idx| idx + 1);
    let mut texts: Vec<&str> = Vec::new();
    let mut last_assistant: Option<(usize, &str)> = None;
    let mut final_segment_texts = 0usize;
    for (idx, ev) in tail.iter().enumerate() {
        if ev.kind != ChatKind::AssistantMsg {
            continue;
        }
        let Some(text) = ev.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
            continue;
        };
        texts.push(text);
        last_assistant = Some((idx, text));
        if idx >= final_start {
            final_segment_texts += 1;
        }
    }
    let last_is_coord = last_assistant
        .is_some_and(|(_, text)| hangar_delegation::coord_marker::is_coord_only_reply(text));
    // Notas de andamento antes de ferramentas/timers não invalidam o `SILENT_REPLY` final, mas o início
    // do segmento final precisa estar visível na janela e o marcador precisa ser o único bloco textual
    // após a última ferramenta (sem outro texto no mesmo passo, sem aviso sintetizado e sem interrupção,
    // aborto ou falha de hook depois dele).
    let last_is_silent = (prompt_at.is_some() || final_start > 0)
        && final_segment_texts == 1
        && last_assistant.is_some_and(|(idx, text)| {
            tail[idx].notice_meta.is_none()
                && is_silent_reply(text)
                && !tail[idx + 1..].iter().any(is_disruptive_notice)
        });
    let last_ts_ms = last_assistant
        .and_then(|(idx, _)| tail[idx].ts)
        .filter(|ts| ts.is_finite())
        .map(|ts| (ts * 1000.0).round() as i64);
    TurnReply {
        text: (!texts.is_empty()).then(|| texts.join("\n\n")),
        prompt_seen: prompt_at.is_some(),
        last_is_coord,
        last_is_silent,
        last_offset: last_assistant.and_then(|(idx, _)| tail[idx].offset),
        last_ts_ms,
    }
}

/// Motivo e causa da revelação depois da triagem; `None` = segue em silêncio. Sem Jev ninguém julga o turno
/// lido pela metade, e o alerta pode estar na parte que faltou.
fn reveal_after_triage(triage: Option<Triage>, prompt_seen: bool, reply: &str) -> Option<(Option<String>, &'static str)> {
    match triage {
        Some(Triage::Notify { reason, failed }) => Some((reason, if failed { "jev_failed" } else { "jev_notify" })),
        None if !prompt_seen => Some((crate::push::watch::summary(Some(reply)), "long_turn_unjudged")),
        Some(Triage::Silent) | None => None,
    }
}

pub(crate) fn background_open(row: &SessionRow, now: f64) -> io::Result<bool> {
    if row.provider != "claude" {
        return Ok(crate::push::watch::opencode_working(row));
    }
    let Some(jsonl) = row.jsonl.as_deref().filter(|p| !p.is_empty()) else {
        return Ok(false);
    };
    crate::push::watch::scan(Path::new(jsonl), now).map(|scan| scan.open > 0)
}

fn needs_direct_interaction(row: &SessionRow) -> bool {
    row.state == "awaiting_input" || row.pending_questions > 0
}

fn runtime_failed(row: &SessionRow) -> bool {
    row.limited || row.stalled || row.state == "dead" || row.problema.as_deref() == Some("headless_nao_subiu")
}

fn runtime_failure_cause(row: &SessionRow) -> &'static str {
    if row.problema.as_deref() == Some("headless_nao_subiu") {
        "launch_failed"
    } else if row.state == "dead" {
        "session_died"
    } else if row.limited {
        "limited"
    } else {
        "stalled"
    }
}

async fn handle_runtime_failure(st: &Arc<AppState>, home: &Path, run: &TrackedRun, row: &SessionRow) {
    if run.visibility == Visibility::HiddenNotify {
        let launch_failed = row.problema.as_deref() == Some("headless_nao_subiu");
        let dead = row.state == "dead";
        let send_push = launch_failed || dead;
        let reason = if launch_failed {
            Some("a sessão não conseguiu iniciar".to_owned())
        } else if dead {
            Some("a sessão foi encerrada inesperadamente".to_owned())
        } else {
            None
        };
        let _ = reveal_session(st, &row.name, Some(run.session_key.clone()), reason, send_push, runtime_failure_cause(row)).await;
    } else {
        st.scheduled_tasks.tracker.remove(home, &run.run_id).await;
        note_run(st, run, &row.name, "released", runtime_failure_cause(row));
    }
}

struct CloseRetry {
    reply_at: Option<f64>,
    attempts: u32,
    next_at: Instant,
}

async fn finish_settled_run(
    st: &Arc<AppState>,
    home: &Path,
    run: &TrackedRun,
    row: &SessionRow,
    close_retries: &mut HashMap<String, CloseRetry>,
) {
    let tracker = &st.scheduled_tasks.tracker;
    let live_name = row.name.clone();
    if !tracker.contains(&run.run_id) {
        close_retries.remove(&run.run_id);
        return;
    }
    let already_authorized_close = close_retries
        .get(&run.run_id)
        .is_some_and(|retry| retry.reply_at == row.last_reply_at);
    if !already_authorized_close {
        close_retries.remove(&run.run_id);
        let row_read = row.clone();
        let queue = Some(queue_path(st, &live_name));
        let started_at = run.started_at;
        let reply_result = tokio::task::spawn_blocking(move || read_last_turn_reply(&row_read, queue, started_at)).await;
        let turn = match reply_result {
            Ok(Ok(turn)) if turn.text.is_some() => turn,
            Ok(Ok(_)) => {
                if run.visibility == Visibility::HiddenNotify && !run.owner_told && row.jsonl.as_deref().is_some_and(|p| !p.is_empty()) {
                    tracing::warn!(code = "scheduled_hidden_transcript_failed", session = %live_name, "resposta final vazia na tarefa oculta; revelando por segurança");
                    st.diag.report("rust.scheduled_tasks", &live_name, "scheduled_hidden_transcript_failed", "resposta final vazia na tarefa oculta; revelada por segurança");
                    let _ = reveal_session(st, &live_name, Some(run.session_key.clone()), crate::push::watch::summary(row.last_reply.as_deref()), true, "empty_reply").await;
                    return;
                }
                TurnReply::default()
            }
            Ok(Err(error)) => {
                if run.visibility == Visibility::HiddenNotify {
                    tracing::warn!(code = "scheduled_hidden_transcript_failed", session = %live_name, %error, "falha ao ler resposta final da tarefa oculta; revelando por segurança");
                    st.diag.report("rust.scheduled_tasks", &live_name, "scheduled_hidden_transcript_failed", "falha ao ler resposta final da tarefa oculta; revelada por segurança");
                    let _ = reveal_session(st, &live_name, Some(run.session_key.clone()), crate::push::watch::summary(row.last_reply.as_deref()), true, "transcript_unreadable").await;
                    return;
                }
                TurnReply::default()
            }
            Err(_) => {
                if run.visibility == Visibility::HiddenNotify {
                    tracing::warn!(code = "scheduled_hidden_transcript_failed", session = %live_name, "tarefa de leitura da resposta final falhou; revelando por segurança");
                    st.diag.report("rust.scheduled_tasks", &live_name, "scheduled_hidden_transcript_failed", "tarefa de leitura da resposta final falhou; revelada por segurança");
                    let _ = reveal_session(st, &live_name, Some(run.session_key.clone()), crate::push::watch::summary(row.last_reply.as_deref()), true, "transcript_unreadable").await;
                    return;
                }
                TurnReply::default()
            }
        };
        if crate::coordination_beta::enabled(st) && turn.last_is_coord {
            return;
        }
        if run.visibility == Visibility::HiddenNotify {
            if turn.last_is_silent {
                jev::note_silent_reply(st, &live_name);
            } else if let Some(reply) = turn.text.as_deref() {
                if hangar_api::lettered::awaits_reply(reply) {
                    if tracker.contains(&run.run_id) {
                        let reason = crate::push::watch::summary(Some(reply));
                        let _ = reveal_session(st, &live_name, Some(run.session_key.clone()), reason, true, "lettered_options").await;
                    }
                    return;
                }
                if !run.owner_told
                    && let Some((reason, cause)) = reveal_after_triage(
                        jev::triage(st, &live_name, &run.task_name, &run.task_prompt, reply).await,
                        turn.prompt_seen,
                        reply,
                    )
                {
                    if tracker.contains(&run.run_id) {
                        let _ = reveal_session(st, &live_name, Some(run.session_key.clone()), reason, true, cause).await;
                    }
                    return;
                }
            }
        }
    }
    // Antes de fechar silenciosamente, revalida identidade (headless e terminal), visibilidade e estado `idle` —
    // preservando o acompanhamento com backoff limitado até confirmar o fechamento sem repetir Jev.
    if run.auto_close_on_silent {
        match st.list.find_row(&live_name).await {
            Ok(Some(fresh)) => {
                let fresh_key =
                    crate::dictation::rename_suggestion::key_of(st, &live_name, fresh.lifecycle_id.as_deref()).await;
                match fresh_key.as_deref() {
                    // Chave não lida (ex.: tmux sem resposta) não prova que o nome mudou de dono.
                    None => {
                        retry_close_or_reveal(st, home, run, row, close_retries, "session_key_unreadable").await;
                        return;
                    }
                    // O nome agora pertence a outra sessão; nunca fecha uma conversa fora desta execução.
                    Some(key) if key != run.session_key => {
                        close_retries.remove(&run.run_id);
                        tracker.remove(home, &run.run_id).await;
                        note_run(st, run, &live_name, "released", "key_changed");
                        return;
                    }
                    Some(_) => {}
                }
                if fresh.state != "idle"
                    || fresh.queue_waiting > 0
                    || needs_direct_interaction(&fresh)
                    || fresh.awaiting_reply
                    || fresh.last_reply_at != row.last_reply_at
                {
                    close_retries.remove(&run.run_id);
                    return;
                }
            }
            Ok(None) => {
                close_retries.remove(&run.run_id);
                tracker.remove(home, &run.run_id).await;
                note_run(st, run, &live_name, "released", "session_gone");
                return;
            }
            Err(_) => {
                retry_close_or_reveal(st, home, run, row, close_retries, "list_unavailable").await;
                return;
            }
        }
        // Reconfirma imediatamente antes de encerrar que a sessão continua acompanhada e oculta no disco.
        if !tracker.contains(&run.run_id) {
            close_retries.remove(&run.run_id);
            return;
        }
        let (home_check, key_check) = (home.to_owned(), run.session_key.clone());
        let still_hidden = match tokio::task::spawn_blocking(move || is_still_hidden(&home_check, &key_check)).await {
            Ok(Ok(hidden)) => hidden,
            Ok(Err(error)) => {
                tracing::warn!(code = "scheduled_hidden_store_unreadable", session = %live_name, %error, "falha ao conferir visibilidade antes de fechar tarefa oculta");
                retry_close_or_reveal(st, home, run, row, close_retries, "visibility_unreadable").await;
                return;
            }
            Err(_) => {
                retry_close_or_reveal(st, home, run, row, close_retries, "visibility_unreadable").await;
                return;
            }
        };
        if !still_hidden {
            close_retries.remove(&run.run_id);
            tracker.remove(home, &run.run_id).await;
            note_run(st, run, &live_name, "released", "already_visible");
            return;
        }
        crate::push::watch::suppress_finished(&live_name);
        crate::push::watch::suppress_dead(&live_name, row.jsonl.as_deref().map(crate::locate::session_key));
        let guard = close_guard(st, &live_name, &run.session_key, home, &run.run_id);
        match crate::session_write::bridge::close_session_guarded(st, &live_name, true, None, Some(&guard)).await {
            Ok(_) => {
                crate::push::watch::finish_suppressed_dead(&live_name);
                close_retries.remove(&run.run_id);
                tracker.remove(home, &run.run_id).await;
                note_run(st, run, &live_name, "closed", "settled_silent");
            }
            Err(error) if error.code == "erro_sessao_inexistente" => {
                crate::push::watch::clear_suppressed_dead(&live_name);
                close_retries.remove(&run.run_id);
                tracker.remove(home, &run.run_id).await;
                note_run(st, run, &live_name, "released", "session_gone");
            }
            Err(error) => {
                crate::push::watch::clear_suppressed_dead(&live_name);
                retry_close_or_reveal(st, home, run, row, close_retries, &error.code).await;
            }
        }
    } else {
        // Segue oculta e aberta: o "Terminou" deste turno sairia depois que o acompanhamento some.
        crate::push::watch::suppress_finished(&live_name);
        close_retries.remove(&run.run_id);
        tracker.remove(home, &run.run_id).await;
        note_run(st, run, &live_name, "kept_hidden", "settled_silent");
    }
}

/// Falha passageira no fechamento silencioso: guarda a autorização (o Jev não roda de novo) e tenta outra
/// vez com backoff; esgotadas as tentativas, revela a conversa em vez de deixá-la oculta e aberta.
async fn retry_close_or_reveal(
    st: &Arc<AppState>,
    home: &Path,
    run: &TrackedRun,
    row: &SessionRow,
    close_retries: &mut HashMap<String, CloseRetry>,
    reason: &str,
) {
    let live_name = row.name.as_str();
    let prev_attempts = close_retries.get(&run.run_id).map_or(0, |r| r.attempts);
    if let Some(&delay_secs) = CLOSE_RETRY_BACKOFF_SECS.get(prev_attempts as usize) {
        if prev_attempts == 0 {
            tracing::warn!(
                code = "scheduled_hidden_close_failed",
                session = %live_name,
                reason = %reason,
                "sessão oculta silenciosa não fechou automaticamente; tentará novamente com backoff"
            );
            st.diag.report("rust.scheduled_tasks", live_name, "scheduled_hidden_close_failed", "sessão oculta silenciosa não fechou automaticamente");
        }
        close_retries.insert(
            run.run_id.clone(),
            CloseRetry {
                reply_at: row.last_reply_at,
                attempts: prev_attempts + 1,
                next_at: Instant::now() + Duration::from_secs(delay_secs),
            },
        );
        return;
    }
    tracing::warn!(
        code = "scheduled_hidden_close_failed",
        session = %live_name,
        reason = %reason,
        attempts = prev_attempts + 1,
        "sessão oculta silenciosa esgotou tentativas de fechamento automático; revelando"
    );
    st.diag.report("rust.scheduled_tasks", live_name, "scheduled_hidden_close_failed", "sessão oculta silenciosa esgotou tentativas de fechamento automático; revelada");
    close_retries.remove(&run.run_id);
    st.scheduled_tasks.tracker.mark_reveal_pending(home, &run.run_id).await;
    let send_push = run.visibility == Visibility::HiddenNotify;
    let why = Some("a tarefa oculta terminou, mas a conversa não fechou sozinha".to_owned());
    if reveal_session(st, live_name, Some(run.session_key.clone()), why, send_push, "close_exhausted").await.is_err() {
        schedule_reveal_retry(close_retries, run, row);
    }
}

/// Revelação que não gravou: tenta de novo com o mesmo backoff, sem fechar nem chamar o Jev.
fn schedule_reveal_retry(close_retries: &mut HashMap<String, CloseRetry>, run: &TrackedRun, row: &SessionRow) {
    let attempts = close_retries.get(&run.run_id).map_or(0, |r| r.attempts);
    let last = CLOSE_RETRY_BACKOFF_SECS.len() - 1;
    let delay_secs = CLOSE_RETRY_BACKOFF_SECS[(attempts as usize).min(last)];
    close_retries.insert(
        run.run_id.clone(),
        CloseRetry {
            reply_at: row.last_reply_at,
            attempts: attempts + 1,
            next_at: Instant::now() + Duration::from_secs(delay_secs),
        },
    );
}

/// Revalida, também com o nome reservado pelo fechamento, que a vida é a da execução, que ela segue
/// acompanhada sem revelação pendente (o Mostrar tira o acompanhamento) e que continua oculta no disco.
fn close_guard(
    st: &Arc<AppState>,
    name: &str,
    key: &str,
    home: &Path,
    run_id: &str,
) -> impl Fn() -> futures_util::future::BoxFuture<'static, bool> + Send + Sync + use<> {
    let (st, name, key, home, run_id) = (st.clone(), name.to_owned(), key.to_owned(), home.to_owned(), run_id.to_owned());
    move || {
        let (st, name, key, home, run_id) = (st.clone(), name.clone(), key.clone(), home.clone(), run_id.clone());
        Box::pin(async move {
            if !st.scheduled_tasks.tracker.closable(&run_id) {
                return false;
            }
            let life = match st.list.find_row(&name).await {
                Ok(Some(row)) => row.lifecycle_id,
                _ => return false,
            };
            if crate::dictation::rename_suggestion::key_of(&st, &name, life.as_deref()).await.as_deref() != Some(key.as_str()) {
                return false;
            }
            matches!(tokio::task::spawn_blocking(move || is_still_hidden(&home, &key)).await, Ok(Ok(true)))
        })
    }
}

async fn step_run(
    st: &Arc<AppState>,
    home: &Path,
    run: &TrackedRun,
    rows: &[SessionRow],
    settle: Duration,
    idle_since: &mut HashMap<String, (Instant, Option<f64>)>,
    close_retries: &mut HashMap<String, CloseRetry>,
) {
    let now = wall_now();
    let tracker = &st.scheduled_tasks.tracker;
    if now - run.started_at > MAX_RUN_AGE_SECS {
        idle_since.remove(&run.run_id);
        close_retries.remove(&run.run_id);
        tracing::warn!(code = "scheduled_hidden_expired", session = %run.session_name, "acompanhamento da tarefa agendada oculta expirou após 12h");
        st.diag.report("rust.scheduled_tasks", &run.session_name, "scheduled_hidden_expired", "acompanhamento da tarefa agendada oculta expirou após 12h");
        if run.visibility == Visibility::HiddenNotify {
            let _ = reveal_session(
                st,
                &run.session_name,
                Some(run.session_key.clone()),
                Some("a tarefa oculta excedeu o tempo de acompanhamento".to_owned()),
                true,
                "expired",
            )
            .await;
        } else {
            note_run(st, run, &run.session_name, "released", "expired");
        }
        // Expirou: sai do acompanhamento mesmo se a revelação não gravou (o push, se pedido, já saiu).
        tracker.remove(home, &run.run_id).await;
        return;
    }
    let Some(row) = find_row(rows, run) else {
        // Sessão ainda nascendo ou já encerrada manualmente.
        if now - run.started_at > APPEAR_GRACE_SECS {
            idle_since.remove(&run.run_id);
            close_retries.remove(&run.run_id);
            tracker.remove(home, &run.run_id).await;
            note_run(st, run, &run.session_name, "released", "session_gone");
        }
        return;
    };
    let live_name = row.name.clone();
    if run.reveal_pending {
        idle_since.remove(&run.run_id);
        if close_retries.get(&run.run_id).is_some_and(|retry| Instant::now() < retry.next_at) {
            return;
        }
        let send_push = run.reveal_push.unwrap_or(run.visibility == Visibility::HiddenNotify);
        if reveal_session(st, &live_name, Some(run.session_key.clone()), None, send_push, "pending_reveal").await.is_err() {
            schedule_reveal_retry(close_retries, run, row);
        }
        return;
    }
    // Sinais de interação e falha (ex.: `stalled`, que só ocorre em `working`) prevalecem sobre trabalho normal.
    if needs_direct_interaction(row) {
        idle_since.remove(&run.run_id);
        close_retries.remove(&run.run_id);
        let _ = reveal_session(st, &live_name, Some(run.session_key.clone()), None, false, "direct_interaction").await;
        return;
    }
    if runtime_failed(row) {
        idle_since.remove(&run.run_id);
        close_retries.remove(&run.run_id);
        handle_runtime_failure(st, home, run, row).await;
        return;
    }
    if row.state == "working" || row.queue_waiting > 0 {
        idle_since.remove(&run.run_id);
        close_retries.remove(&run.run_id);
        tracker.mark_working(home, &run.run_id).await;
        return;
    }
    if row.state != "idle" || !has_new_reply(run, row) {
        idle_since.remove(&run.run_id);
        close_retries.remove(&run.run_id);
        return;
    }
    // Boletim de andamento (`[coord-update]`) ou nota interna (`[coord-interno]`) não conclui a execução agendada.
    if crate::coordination_beta::enabled(st)
        && row.last_reply.as_deref().is_some_and(hangar_delegation::coord_marker::is_coord_only_reply)
    {
        idle_since.remove(&run.run_id);
        close_retries.remove(&run.run_id);
        return;
    }
    if row.awaiting_reply {
        idle_since.remove(&run.run_id);
        close_retries.remove(&run.run_id);
        let send_push = run.visibility == Visibility::HiddenNotify;
        let reason = send_push.then(|| crate::push::watch::summary(row.last_reply.as_deref())).flatten();
        let _ = reveal_session(st, &live_name, Some(run.session_key.clone()), reason, send_push, "awaiting_reply").await;
        return;
    }
    if let Some(retry) = close_retries.get(&run.run_id) {
        if retry.reply_at == row.last_reply_at {
            if Instant::now() < retry.next_at {
                return;
            }
            finish_settled_run(st, home, run, row, close_retries).await;
            return;
        }
        close_retries.remove(&run.run_id);
    }
    let row_bg = row.clone();
    match tokio::task::spawn_blocking(move || background_open(&row_bg, now)).await {
        Ok(Ok(true)) => {
            idle_since.remove(&run.run_id);
            return;
        }
        Ok(Ok(false)) => {}
        Ok(Err(error)) => {
            idle_since.remove(&run.run_id);
            tracing::warn!(code = "scheduled_hidden_transcript_failed", session = %live_name, %error, "falha ao verificar tarefas em segundo plano do Claude");
            if run.visibility == Visibility::HiddenNotify {
                st.diag.report("rust.scheduled_tasks", &live_name, "scheduled_hidden_transcript_failed", "falha ao verificar tarefas em segundo plano; revelada por segurança");
                let _ = reveal_session(st, &live_name, Some(run.session_key.clone()), crate::push::watch::summary(row.last_reply.as_deref()), true, "background_unreadable").await;
            }
            return;
        }
        Err(_) => {
            idle_since.remove(&run.run_id);
            tracing::warn!(code = "scheduled_hidden_transcript_failed", session = %live_name, "tarefa de verificação de segundo plano do Claude falhou");
            if run.visibility == Visibility::HiddenNotify {
                st.diag.report("rust.scheduled_tasks", &live_name, "scheduled_hidden_transcript_failed", "tarefa de verificação de segundo plano falhou; revelada por segurança");
                let _ = reveal_session(st, &live_name, Some(run.session_key.clone()), crate::push::watch::summary(row.last_reply.as_deref()), true, "background_unreadable").await;
            }
            return;
        }
    }
    let entry = idle_since
        .entry(run.run_id.clone())
        .or_insert_with(|| (Instant::now(), row.last_reply_at));
    if entry.1 != row.last_reply_at {
        *entry = (Instant::now(), row.last_reply_at);
        return;
    }
    if entry.0.elapsed() < settle {
        return;
    }
    idle_since.remove(&run.run_id);
    finish_settled_run(st, home, run, row, close_retries).await;
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn opencode_background_is_its_running_subagents() {
        let row = |provider: &str, running: u32| -> SessionRow {
            serde_json::from_value(serde_json::json!({"name": "s", "provider": provider, "subagents_running": running})).unwrap()
        };
        assert!(background_open(&row("opencode", 1), 0.0).unwrap());
        assert!(!background_open(&row("opencode", 0), 0.0).unwrap());
        assert!(!background_open(&row("codex", 1), 0.0).unwrap());
    }

    #[test]
    fn silent_reply_matches_exact_marker_and_trivial_variants_only() {
        for ok in [
            SILENT_REPLY,
            "  OK — nada a reportar  \n",
            "OK — nada a reportar.",
            "`OK — nada a reportar`",
            "`OK — nada a reportar`.",
            "`OK — nada a reportar.`",
            "OK - nada a reportar",
            "OK – nada a reportar",
            "OK -- nada a reportar",
            "OK—nada a reportar",
            "ok — nada a reportar",
            "Ok — Nada a reportar.",
            "OK —  nada\u{00a0}a  reportar",
        ] {
            assert!(is_silent_reply(ok), "deveria aceitar: {ok:?}");
        }
        for bad in [
            "",
            "OK",
            "OK — nada a reportar..",
            "`OK — nada a reportar.`.",
            "OK — nada a reportar, exceto disco cheio",
            "OKAY — nada a reportar",
            "OK nada a reportar",
            "Erro no backup\nOK — nada a reportar",
            "OK — nada a reportar\nDetalhes: 2 alertas",
            "Alerta: serviço caiu",
        ] {
            assert!(!is_silent_reply(bad), "não deveria aceitar: {bad:?}");
        }
    }

    fn chat_ev(kind: ChatKind, text: &str) -> ChatEvent {
        ChatEvent { kind, text: Some(text.to_owned()), ..Default::default() }
    }

    #[test]
    fn turn_reply_ignores_older_turns_and_reads_the_end_of_a_long_one() {
        assert_eq!(turn_reply_with_coord(&[]), TurnReply::default());
        // Pedido fora da janela: tudo nela é do turno atual, e o fim é a resposta.
        let long = [
            chat_ev(ChatKind::AssistantMsg, "olhando os logs"),
            chat_ev(ChatKind::ToolUse, "passo"),
            chat_ev(ChatKind::Thinking, "pensando"),
            chat_ev(ChatKind::AssistantMsg, SILENT_REPLY),
        ];
        assert_eq!(
            turn_reply_with_coord(&long),
            TurnReply {
                text: Some(format!("olhando os logs\n\n{SILENT_REPLY}")),
                prompt_seen: false,
                last_is_coord: false,
                last_is_silent: true,
                last_offset: None,
                last_ts_ms: None,
            }
        );
        let old = chat_ev(ChatKind::AssistantMsg, "turno anterior");
        assert_eq!(
            turn_reply_with_coord(&[old.clone(), chat_ev(ChatKind::UserMsg, "pedido")]),
            TurnReply { text: None, prompt_seen: true, last_is_coord: false, last_is_silent: false, last_offset: None, last_ts_ms: None }
        );
        let reply = turn_reply_with_coord(&[old, chat_ev(ChatKind::UserMsg, "pedido"), chat_ev(ChatKind::AssistantMsg, " feito ")]);
        assert_eq!(
            reply,
            TurnReply { text: Some("feito".to_owned()), prompt_seen: true, last_is_coord: false, last_is_silent: false, last_offset: None, last_ts_ms: None }
        );

        // Apenas o último bloco textual do turno decide se a resposta é interna/boletim de coordenação.
        let coord_then_final = [
            chat_ev(ChatKind::UserMsg, "pedido"),
            chat_ev(ChatKind::AssistantMsg, "[coord-interno] Conferindo diff da filha..."),
            chat_ev(ChatKind::ToolUse, "Read"),
            chat_ev(ChatKind::AssistantMsg, "Tudo pronto."),
        ];
        assert!(!turn_reply_with_coord(&coord_then_final).last_is_coord);

        let narration_then_update = [
            chat_ev(ChatKind::UserMsg, "pedido"),
            chat_ev(ChatKind::AssistantMsg, "Conferindo entregas..."),
            chat_ev(ChatKind::ToolUse, "Read"),
            chat_ev(ChatKind::AssistantMsg, "[coord-update] Ainda aguardando irmã."),
        ];
        assert!(turn_reply_with_coord(&narration_then_update).last_is_coord);
    }

    #[test]
    fn turn_reply_silent_shortcut_requires_unique_terminal_assistant_block() {
        // Nota intermediária de progresso (antes de timer/ferramenta) + `SILENT_REPLY` sozinho no segmento final.
        let progress_then_silent = [
            chat_ev(ChatKind::UserMsg, "Verifique o homelab"),
            chat_ev(ChatKind::AssistantMsg, "Detectei reinício do serviço; aguardando 60s para confirmar."),
            chat_ev(ChatKind::ToolUse, "schedule"),
            chat_ev(ChatKind::ToolResult, "ok"),
            chat_ev(ChatKind::AssistantMsg, "OK — nada a reportar."),
        ];
        let turn = turn_reply_with_coord(&progress_then_silent);
        assert!(turn.last_is_silent);
        assert!(turn.prompt_seen);

        // Alerta no mesmo segmento final (sem ferramenta entre os blocos) não pode ser silenciado por `SILENT_REPLY`.
        let alert_then_silent_same_step = [
            chat_ev(ChatKind::UserMsg, "Verifique o homelab"),
            chat_ev(ChatKind::AssistantMsg, "ALERTA: disco em 98%"),
            chat_ev(ChatKind::AssistantMsg, SILENT_REPLY),
        ];
        assert!(!turn_reply_with_coord(&alert_then_silent_same_step).last_is_silent);

        // Alerta anterior sem encerramento por `SILENT_REPLY` preserva todo o texto para o Jev.
        let alert_then_summary = [
            chat_ev(ChatKind::UserMsg, "Verifique o homelab"),
            chat_ev(ChatKind::AssistantMsg, "ERRO: container X fora do ar"),
            chat_ev(ChatKind::ToolUse, "Bash"),
            chat_ev(ChatKind::ToolResult, "exit 1"),
            chat_ev(ChatKind::AssistantMsg, "Verificação encerrada."),
        ];
        let turn = turn_reply_with_coord(&alert_then_summary);
        assert!(!turn.last_is_silent);
        assert_eq!(turn.text.as_deref(), Some("ERRO: container X fora do ar\n\nVerificação encerrada."));

        // Ferramenta após `SILENT_REPLY` invalida o curto-circuito (o bloco não encerrou o turno).
        let silent_then_tool = [
            chat_ev(ChatKind::UserMsg, "Verifique o homelab"),
            chat_ev(ChatKind::AssistantMsg, SILENT_REPLY),
            chat_ev(ChatKind::ToolUse, "Bash"),
            chat_ev(ChatKind::ToolResult, "erro"),
        ];
        assert!(!turn_reply_with_coord(&silent_then_tool).last_is_silent);

        // Interrupção, aborto ou erro de hook após `SILENT_REPLY` desqualificam o curto-circuito; compactação não.
        for kind in ["interrupted", "turn_aborted", "hook_prompt", "hook_failed"] {
            let aborted = [
                chat_ev(ChatKind::UserMsg, "pedido"),
                chat_ev(ChatKind::AssistantMsg, SILENT_REPLY),
                chat_ev(ChatKind::Notice, kind),
            ];
            assert!(!turn_reply_with_coord(&aborted).last_is_silent, "deveria desqualificar aviso {kind}");
        }
        let compacted = [
            chat_ev(ChatKind::UserMsg, "pedido"),
            chat_ev(ChatKind::AssistantMsg, SILENT_REPLY),
            chat_ev(ChatKind::Notice, "compacted"),
        ];
        assert!(turn_reply_with_coord(&compacted).last_is_silent);

        // Janela truncada sem `UserMsg` nem ferramenta não prova que o marcador é o único texto do segmento final.
        let truncated_without_boundary = [
            chat_ev(ChatKind::Thinking, "pensando"),
            chat_ev(ChatKind::AssistantMsg, SILENT_REPLY),
        ];
        assert!(!turn_reply_with_coord(&truncated_without_boundary).last_is_silent);

        // Aviso sintetizado (`notice_meta`) nunca ativa o curto-circuito.
        let mut synthetic = chat_ev(ChatKind::AssistantMsg, SILENT_REPLY);
        synthetic.notice_meta = json!({"level": "error"}).as_object().cloned();
        assert!(!turn_reply_with_coord(&[chat_ev(ChatKind::UserMsg, "pedido"), synthetic]).last_is_silent);
    }

    #[test]
    fn without_jev_only_a_turn_read_in_part_is_revealed() {
        let cause = |triage, prompt_seen| reveal_after_triage(triage, prompt_seen, "backup falhou").map(|(_, cause)| cause);
        assert_eq!(cause(None, false), Some("long_turn_unjudged"));
        assert_eq!(cause(None, true), None);
        // Com Jev, o veredito dele vale também para o turno longo.
        assert_eq!(cause(Some(Triage::Silent), false), None);
        assert_eq!(cause(Some(Triage::Notify { reason: None, failed: false }), true), Some("jev_notify"));
        assert_eq!(cause(Some(Triage::Notify { reason: None, failed: true }), true), Some("jev_failed"));
    }

    #[test]
    fn wrap_prompt_asks_both_hidden_modes_for_the_short_silent_reply() {
        assert_eq!(wrap_prompt("Revise logs.", Visibility::Visible), "Revise logs.");
        let hidden = wrap_prompt("Revise logs.", Visibility::Hidden);
        assert!(hidden.starts_with("Revise logs."));
        assert!(hidden.contains(SILENT_REPLY));
        let notify = wrap_prompt("Revise logs.", Visibility::HiddenNotify);
        assert!(notify.starts_with("Revise logs."));
        assert!(notify.contains(SILENT_REPLY));
        assert!(notify.contains("notify_owner"));
        assert!(notify.contains("hangar-send --avisar"));
        for text in [&hidden, &notify] {
            assert!(text.contains("keep_hidden: true") && text.contains("--keep-hidden"), "o pedido que manda avisar avisa sem mostrar a conversa: {text}");
        }
    }

    /// Estado com a lista e as contas na pasta temporária: o acompanhamento grava ali, nunca na home real.
    pub(in crate::scheduled_tasks) fn isolated_state(home: &Path, diag: crate::diag::DiagClient) -> Arc<AppState> {
        use crate::list::bridge::{ListBridge, ListEnv, parse_dirs};
        let mut st = crate::telemetry_hooks::test_state(home, false);
        let state = Arc::get_mut(&mut st).unwrap();
        state.diag = diag;
        let env = std::collections::BTreeMap::from([("HOME".to_owned(), home.to_string_lossy().into_owned())]);
        state.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(env));
        let dirs = parse_dirs(&json!({"home": home, "claude": home.join(".claude"), "codex_home": home.join(".codex"),
            "pi_sessions": home.join(".pi/agent/sessions"), "omp_config": home.join(".omp"), "omp_agent": home.join(".omp/agent"),
            "kimi_home": home.join(".kimi-code")}).to_string());
        state.list = Arc::new(ListBridge::new(
            ListEnv { mux: Default::default(), capture_program: "unused".into(), procs: Arc::new(crate::list::procs::SystemProcs::default()), dirs },
            crate::list::facts::FactsClient::new(),
        ));
        state.voice = Arc::new(crate::voice::hub::VoiceHub::with_parts(crate::voice::hub::TestParts {
            home: home.to_owned(),
            claude_dir: home.join(".claude"),
            grace: Duration::from_secs(1),
            spawn: None,
            accounts: None,
        }));
        st
    }

    struct SettledCase {
        triage: serde_json::Value,
        outcome: serde_json::Value,
        still_hidden: bool,
        has_runs: bool,
    }

    /// Roda `finish_settled_run` com `runtime-config.json` inválido na pasta isolada: se o Jev for
    /// chamado, falha na hora sem rede (`jev_config` / `jev_failed`) e revela a conversa.
    async fn run_settled_hidden_case_with(
        provider: &str,
        lines: &[serde_json::Value],
        queue_lines: &[serde_json::Value],
        last_reply: &str,
    ) -> SettledCase {
        let home = tempfile::tempdir().unwrap();
        let (diag, reports) = crate::diag::test_support::diag_sink().await;
        let st = isolated_state(home.path(), diag);

        let claude_dir = home.path().join(".claude");
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::write(claude_dir.join("runtime-config.json"), "{").unwrap();

        let tracked = TrackedRun { auto_close_on_silent: false, ..run("r-case", "vigia", 'a') };
        let specs = home.path().join(".hangar").join("session-specs");
        std::fs::create_dir_all(&specs).unwrap();
        std::fs::write(specs.join(format!("{}.json", tracked.session_key)), "{}").unwrap();
        crate::session_visibility::store::set_hidden(home.path(), &tracked.session_key, true, 100.0).unwrap();
        st.scheduled_tasks.tracker.register(home.path(), tracked.clone()).await;

        if !queue_lines.is_empty() {
            let queue_file = queue_path(&st, "vigia");
            std::fs::create_dir_all(queue_file.parent().unwrap()).unwrap();
            let qbody: String = queue_lines.iter().map(|line| format!("{line}\n")).collect();
            std::fs::write(&queue_file, qbody).unwrap();
        }

        let jsonl = home.path().join("vigia.jsonl");
        let body: String = lines.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(&jsonl, body).unwrap();
        let row: SessionRow = serde_json::from_value(json!({
            "name": "vigia",
            "provider": provider,
            "state": "idle",
            "jsonl": jsonl,
            "last_reply_at": 150.0,
            "last_reply": last_reply,
        }))
        .unwrap();
        let mut retries = HashMap::new();
        finish_settled_run(&st, home.path(), &tracked, &row, &mut retries).await;
        st.diag.flush().await;

        let rows = crate::diag::test_support::rows(reports.path());
        let triage = rows.iter().find(|r| r["evento"] == "scheduled_hidden.triage").expect("triage no diário").clone();
        let outcome = rows.iter().find(|r| r["evento"] == "scheduled_hidden.outcome").expect("desfecho no diário").clone();
        SettledCase {
            triage,
            outcome,
            still_hidden: is_still_hidden(home.path(), &tracked.session_key).unwrap(),
            has_runs: st.scheduled_tasks.tracker.has_runs(),
        }
    }

    async fn run_settled_hidden_case(lines: &[serde_json::Value], last_reply: &str) -> SettledCase {
        run_settled_hidden_case_with("claude", lines, &[], last_reply).await
    }

    #[tokio::test]
    async fn silent_reply_skips_jev_and_keeps_hidden_run_silent() {
        let res = run_settled_hidden_case(&[
            json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": "Verifique alertas críticos"}}),
            json!({"type": "assistant", "uuid": "a1", "message": {"role": "assistant", "content": [{"type": "text", "text": SILENT_REPLY}]}}),
        ], SILENT_REPLY).await;

        assert_eq!(res.triage["codigo"].as_str(), Some("silent_reply"));
        assert!(res.triage.get("action").is_none());
        assert_eq!((res.outcome["codigo"].as_str(), res.outcome["cause"].as_str()), (Some("kept_hidden"), Some("settled_silent")));
        assert!(res.still_hidden);
        assert!(!res.has_runs);
    }

    #[tokio::test]
    async fn progress_before_final_silent_reply_skips_jev_even_in_long_turn() {
        // Sem `user` na janela (simula turno longo) + nota de progresso citando erro + ferramenta + `SILENT_REPLY` final.
        let res = run_settled_hidden_case(&[
            json!({"type": "assistant", "uuid": "a1", "message": {"role": "assistant", "content": [
                {"type": "text", "text": "Serviço X reiniciou com erro; aguardando 60s para confirmar estabilização."},
                {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "true"}}
            ]}}),
            json!({"type": "user", "uuid": "u2", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "t1", "content": "ok"}
            ]}}),
            json!({"type": "assistant", "uuid": "a2", "message": {"role": "assistant", "content": [
                {"type": "text", "text": "OK - nada a reportar."}
            ]}}),
        ], "OK - nada a reportar.").await;

        assert_eq!(res.triage["codigo"].as_str(), Some("silent_reply"));
        assert_eq!((res.outcome["codigo"].as_str(), res.outcome["cause"].as_str()), (Some("kept_hidden"), Some("settled_silent")));
        assert!(res.still_hidden);
    }

    #[tokio::test]
    async fn alert_reply_still_runs_jev_and_reveals_session() {
        let res = run_settled_hidden_case(&[
            json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": "Verifique alertas"}}),
            json!({"type": "assistant", "uuid": "a1", "message": {"role": "assistant", "content": [
                {"type": "text", "text": "ALERTA: disco em 98% no servidor principal."}
            ]}}),
        ], "ALERTA: disco em 98% no servidor principal.").await;

        assert_eq!(res.triage["codigo"].as_str(), Some("jev_config"), "alerta real precisa acionar o Jev");
        assert_eq!((res.outcome["codigo"].as_str(), res.outcome["cause"].as_str()), (Some("revealed"), Some("jev_failed")));
        assert!(!res.still_hidden);
    }

    #[tokio::test]
    async fn claude_stop_hook_error_after_silent_reply_falls_back_to_jev() {
        // Inclusive na 2ª ocorrência repetida do mesmo hook em turnos diferentes (que o NoticeFold deduplicaria).
        let res = run_settled_hidden_case(&[
            json!({"type": "user", "entrypoint": "cli", "uuid": "u0", "timestamp": "2026-12-29T11:50:00.000Z",
                "message": {"role": "user", "content": "Turno anterior"}}),
            json!({"type": "attachment", "entrypoint": "cli", "uuid": "h0", "timestamp": "2026-12-29T11:50:02.000Z",
                "attachment": {"type": "hook_non_blocking_error", "hookName": "Stop", "stderr": "hook falhou 1", "exitCode": 1}}),
            json!({"type": "user", "entrypoint": "cli", "uuid": "u1", "timestamp": "2026-12-29T12:00:00.000Z",
                "message": {"role": "user", "content": "Verifique alertas"}}),
            json!({"type": "assistant", "entrypoint": "cli", "uuid": "a1", "timestamp": "2026-12-29T12:00:01.000Z",
                "message": {"role": "assistant", "content": [{"type": "text", "text": SILENT_REPLY}]}}),
            json!({"type": "attachment", "entrypoint": "cli", "uuid": "h1", "timestamp": "2026-12-29T12:00:02.000Z",
                "attachment": {"type": "hook_non_blocking_error", "hookName": "Stop", "stderr": "hook falhou 2", "exitCode": 1}}),
        ], SILENT_REPLY).await;

        assert_eq!(res.triage["codigo"].as_str(), Some("jev_config"), "falha de hook (mesmo repetida) após SILENT_REPLY não fecha em silêncio");
        assert_eq!((res.outcome["codigo"].as_str(), res.outcome["cause"].as_str()), (Some("revealed"), Some("jev_failed")));
        assert!(!res.still_hidden);
    }

    #[tokio::test]
    async fn claude_api_error_after_silent_reply_falls_back_to_jev() {
        let res = run_settled_hidden_case(&[
            json!({"type": "user", "entrypoint": "cli", "uuid": "u1", "timestamp": "2026-12-29T12:00:00.000Z",
                "message": {"role": "user", "content": "Verifique alertas"}}),
            json!({"type": "assistant", "entrypoint": "cli", "uuid": "a1", "timestamp": "2026-12-29T12:00:01.000Z",
                "message": {"role": "assistant", "content": [{"type": "text", "text": SILENT_REPLY}]}}),
            json!({"type": "system", "subtype": "api_error", "entrypoint": "cli", "uuid": "e1", "timestamp": "2026-12-29T12:00:02.000Z",
                "retryAttempt": 1, "maxRetries": 3}),
        ], SILENT_REPLY).await;

        assert_eq!(res.triage["codigo"].as_str(), Some("jev_config"), "api_error após SILENT_REPLY deve ir ao Jev");
        assert!(!res.still_hidden);
    }

    #[tokio::test]
    async fn queue_hook_error_after_silent_reply_falls_back_to_jev() {
        // Falha repetida na fila mantém `ts` antigo na 1ª ocorrência e atualiza `updated_ts`.
        let res = run_settled_hidden_case_with(
            "claude",
            &[
                json!({"type": "user", "uuid": "u1", "timestamp": "2026-12-29T12:00:00.000Z",
                    "message": {"role": "user", "content": "Verifique alertas"}}),
                json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-12-29T12:00:01.000Z",
                    "message": {"role": "assistant", "content": [{"type": "text", "text": SILENT_REPLY}]}}),
            ],
            &[
                json!({"id": "h1", "ts": 1798540000.0, "updated_ts": 1798545602.0, "papel": "assistant", "confirmed": true,
                    "text": "Hook falhou — Stop: exit 1 (2×)", "hook_error": "Stop: exit 1", "notice": "hook_failed"}),
            ],
            SILENT_REPLY,
        )
        .await;

        assert_eq!(res.triage["codigo"].as_str(), Some("jev_config"), "hook_failed (ou updated_ts) na fila não fecha em silêncio");
        assert_eq!((res.outcome["codigo"].as_str(), res.outcome["cause"].as_str()), (Some("revealed"), Some("jev_failed")));
        assert!(!res.still_hidden);
    }

    #[tokio::test]
    async fn queue_startup_and_held_notices_do_not_break_silent_reply() {
        let res = run_settled_hidden_case_with(
            "claude",
            &[
                json!({"type": "user", "uuid": "u1", "timestamp": "2026-12-29T12:00:00.000Z",
                    "message": {"role": "user", "content": "Verifique alertas"}}),
                json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-12-29T12:00:01.000Z",
                    "message": {"role": "assistant", "content": [{"type": "text", "text": SILENT_REPLY}]}}),
            ],
            &[
                json!({"id": "startup-1", "ts": 1798545600.5, "papel": "assistant", "confirmed": true,
                    "text": "⚙️ Servidores MCP que precisam de login", "notice_meta": {"key": "note:startup:mcp"}}),
                json!({"id": "notice-1", "ts": 1798545605.0, "papel": "assistant", "confirmed": true,
                    "text": "[de: irmã] aviso retido"}),
                json!({"id": "old-hook", "ts": 1798540000.0, "papel": "assistant", "confirmed": true,
                    "text": "Hook falhou no turno anterior", "hook_error": "Stop: exit 1", "notice": "hook_failed"}),
                json!({"id": "no-ts-hook", "papel": "assistant", "confirmed": true,
                    "text": "Hook residual sem ts", "hook_error": "Stop: exit 1", "notice": "hook_failed"}),
            ],
            SILENT_REPLY,
        )
        .await;

        assert_eq!(res.triage["codigo"].as_str(), Some("silent_reply"), "notas de startup/retidas/antigas da fila não quebram SILENT_REPLY");
        assert_eq!((res.outcome["codigo"].as_str(), res.outcome["cause"].as_str()), (Some("kept_hidden"), Some("settled_silent")));
        assert!(res.still_hidden);
    }

    #[tokio::test]
    async fn codex_native_turn_aborted_blocks_shortcut_only_when_after_silent_reply() {
        let codex_msg = |ts: &str, role: &str, kind: &str, text: &str| {
            json!({"timestamp": ts, "type": "response_item", "payload": {"type": "message", "role": role, "content": [{"type": kind, "text": text}]}})
        };
        let aborted = |ts: &str| json!({"timestamp": ts, "type": "event_msg", "payload": {"type": "turn_aborted", "reason": "interrupted"}});
        let task_done = |ts: &str, error: serde_json::Value| {
            json!({"timestamp": ts, "type": "event_msg", "payload": {"type": "task_complete", "error": error}})
        };

        let after = run_settled_hidden_case_with(
            "codex",
            &[
                codex_msg("2026-12-29T12:00:00.000Z", "user", "input_text", "Verifique alertas"),
                codex_msg("2026-12-29T12:00:01.000Z", "assistant", "output_text", SILENT_REPLY),
                aborted("2026-12-29T12:00:02.000Z"),
            ],
            &[],
            SILENT_REPLY,
        )
        .await;
        assert_eq!(after.triage["codigo"].as_str(), Some("jev_config"), "turn_aborted nativo após SILENT_REPLY deve ir ao Jev");
        assert!(!after.still_hidden);

        let failed_done = run_settled_hidden_case_with(
            "codex",
            &[
                codex_msg("2026-12-29T12:00:00.000Z", "user", "input_text", "Verifique alertas"),
                codex_msg("2026-12-29T12:00:01.000Z", "assistant", "output_text", SILENT_REPLY),
                task_done("2026-12-29T12:00:02.000Z", json!("internal_error")),
            ],
            &[],
            SILENT_REPLY,
        )
        .await;
        assert_eq!(failed_done.triage["codigo"].as_str(), Some("jev_config"), "task_complete com erro após SILENT_REPLY deve ir ao Jev");
        assert!(!failed_done.still_hidden);

        let before = run_settled_hidden_case_with(
            "codex",
            &[
                codex_msg("2026-12-29T11:59:00.000Z", "user", "input_text", "Turno anterior"),
                aborted("2026-12-29T11:59:05.000Z"),
                codex_msg("2026-12-29T12:00:00.000Z", "user", "input_text", "Verifique alertas"),
                codex_msg("2026-12-29T12:00:01.000Z", "assistant", "output_text", SILENT_REPLY),
                task_done("2026-12-29T12:00:02.000Z", serde_json::Value::Null),
            ],
            &[],
            SILENT_REPLY,
        )
        .await;
        assert_eq!(before.triage["codigo"].as_str(), Some("silent_reply"), "turn_aborted anterior e task_complete sem erro liberam o atalho");
        assert!(before.still_hidden);
    }

    fn run(id: &str, session: &str, key: char) -> TrackedRun {
        TrackedRun {
            run_id: id.into(),
            task_id: "t1".into(),
            task_name: "Backup".into(),
            task_prompt: "Verifique o backup".into(),
            session_name: session.into(),
            session_key: key.to_string().repeat(32),
            visibility: Visibility::HiddenNotify,
            auto_close_on_silent: true,
            started_at: 100.0,
            baseline_reply_at: None,
            saw_working: false,
            reveal_pending: false,
            reveal_push: None,
            owner_told: false,
        }
    }

    #[tokio::test]
    async fn reveal_records_the_trigger_only_for_a_tracked_run() {
        let home = tempfile::tempdir().unwrap();
        let (diag, reports) = crate::diag::test_support::diag_sink().await;
        let st = isolated_state(home.path(), diag);
        assert_eq!(list_home(&st), home.path());
        let key = "b".repeat(32);
        st.scheduled_tasks.tracker.register(home.path(), run("r1", "backup", 'b')).await;
        // Sessão comum, sem acompanhamento nem marca: não é desfecho de tarefa oculta.
        assert_eq!(reveal_session(&st, "comum", Some("c".repeat(32)), None, false, "notify_owner").await, Ok(false));
        assert_eq!(reveal_session(&st, "backup", Some(key), None, false, "jev_notify").await, Ok(false));
        st.diag.flush().await;
        let rows = crate::diag::test_support::rows(reports.path());
        let outcomes: Vec<_> = rows.iter().filter(|r| r["evento"] == "scheduled_hidden.outcome").collect();
        assert_eq!(outcomes.len(), 1, "{outcomes:?}");
        let line = outcomes[0];
        assert_eq!((line["sessao"].as_str(), line["codigo"].as_str(), line["cause"].as_str()), (Some("backup"), Some("revealed"), Some("jev_notify")));
        assert_eq!((line["task"].as_str(), line["visibility"].as_str(), line["push"].as_u64()), (Some("t1"), Some("hidden_notify"), Some(0)));
        assert!(!st.scheduled_tasks.tracker.has_runs());
    }

    #[tokio::test]
    async fn an_owed_reveal_keeps_its_push_intent_when_the_run_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let tracker = Tracker::default();
        tracker.register(dir.path(), TrackedRun { auto_close_on_silent: false, ..run("r1", "backup", 'a') }).await;
        tracker.note_reveal_failed("backup", Some(&"a".repeat(32)), false);
        tracker.register(dir.path(), TrackedRun { auto_close_on_silent: false, started_at: 200.0, ..run("r2", "backup", 'a') }).await;
        let next = tracker.snapshot();
        assert_eq!(next.len(), 1);
        assert!(next[0].reveal_pending);
        assert_eq!(next[0].reveal_push, Some(false), "a revelação herdada não passa a avisar");
    }

    #[tokio::test]
    async fn tracker_persists_replaces_same_session_and_removes() {
        let dir = tempfile::tempdir().unwrap();
        let tracker = Tracker::default();
        let first = run("r1", "backup", 'a');
        tracker.register(dir.path(), first.clone()).await;
        assert!(tracker.is_silencing_finished("backup"));

        let reloaded = Tracker::default();
        reloaded.load(dir.path()).unwrap();
        assert_eq!(reloaded.snapshot(), vec![first]);
        assert!(reloaded.remove_session(dir.path(), "backup", None).await.is_some());
        assert!(!reloaded.has_runs());
        assert!(read_runs(dir.path()).unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_reveal_that_did_not_save_is_left_pending_only_for_that_run() {
        let dir = tempfile::tempdir().unwrap();
        let tracker = Tracker::default();
        tracker.register(dir.path(), run("r1", "backup", 'a')).await;
        tracker.register(dir.path(), run("r2", "logs", 'b')).await;
        tracker.note_reveal_failed("backup", Some(&"a".repeat(32)), false);
        assert!(!tracker.closable("r1"), "a revelação pendente não deixa fechar em silêncio");
        assert!(tracker.closable("r2"));
        let pending = tracker.snapshot().into_iter().find(|run| run.run_id == "r1").unwrap();
        assert_eq!(pending.reveal_push, Some(false), "a nova tentativa não avisa quando o gatilho não avisava");
    }

    /// O dono escreveu: a conversa que a tarefa abriu não fecha mais debaixo dele; a sessão dele segue as regras de antes.
    #[tokio::test]
    async fn the_owner_writing_keeps_the_conversation_the_task_opened() {
        let dir = tempfile::tempdir().unwrap();
        let tracker = Tracker::default();
        tracker.register(dir.path(), run("r1", "video", 'a')).await;
        tracker.register(dir.path(), TrackedRun { auto_close_on_silent: false, ..run("r2", "minha", 'b') }).await;
        assert!(tracker.tracks(&"a".repeat(32)) && !tracker.tracks(&"c".repeat(32)));
        assert!(tracker.owner_wrote("video"));
        assert!(!tracker.closable("r1"));
        assert!(!tracker.owner_wrote("minha") && tracker.closable("r2"));
    }

    /// O agente avisou antes de o despacho registrar a execução; o aviso de um despacho anterior não vale para este.
    #[tokio::test]
    async fn a_result_told_before_the_run_is_registered_still_counts() {
        let dir = tempfile::tempdir().unwrap();
        for (told_at, told) in [(100.5, true), (99.0, false)] {
            let tracker = Tracker::default();
            tracker.note_owner_told(dir.path(), "video", &"a".repeat(32), told_at).await;
            tracker.register(dir.path(), run("r1", "video", 'a')).await;
            assert_eq!(tracker.snapshot()[0].owner_told, told);
            tracker.register(dir.path(), run("r2", "video", 'a')).await;
            assert!(!tracker.snapshot()[0].owner_told, "a marca serve a uma execução só");
        }
    }

    /// O vigia já soltou a execução (limite, prazo): quem decide é a origem da sessão e a marca de oculta.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_owner_writing_reveals_a_task_conversation_nobody_watches() {
        use crate::session_visibility::{fixture, store};
        let root = tempfile::tempdir().unwrap();
        let st = fixture::state(root.path());
        let mut spec: crate::session_open::SessionSpec = serde_json::from_value(json!({"version": 1, "key": fixture::KEY, "name": "fixture", "cwd": "/w",
            "provider": "pi", "surface": "terminal", "account": {"kind": "default"}, "account_source": "default", "jev": false, "read_only": false,
            "created_at": 1.0})).unwrap();
        crate::session_open::record::write(root.path(), &spec).unwrap();
        store::set_hidden(root.path(), fixture::KEY, true, 1.0).unwrap();
        owner_wrote(&st, "fixture").await;
        assert!(is_still_hidden(root.path(), fixture::KEY).unwrap(), "a que o próprio dono ocultou segue oculta");
        spec.scheduled_task = Some("t1".into());
        crate::session_open::record::write(root.path(), &spec).unwrap();
        owner_wrote(&st, "fixture").await;
        assert!(!is_still_hidden(root.path(), fixture::KEY).unwrap());
    }

    /// Sem Jev, o turno longo revela por segurança; com o resultado já no celular do dono, não.
    #[tokio::test]
    async fn the_end_of_the_turn_does_not_reveal_a_result_the_owner_already_got() {
        let home = tempfile::tempdir().unwrap();
        let (diag, _reports) = crate::diag::test_support::diag_sink().await;
        let st = isolated_state(home.path(), diag);
        let jsonl = home.path().join("c1.jsonl");
        let line = json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-12-02T10:00:05Z",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "Vídeo pronto, dono avisado."}]}});
        std::fs::write(&jsonl, format!("{line}\n")).unwrap();
        let row: SessionRow = serde_json::from_value(json!({"name": "video", "state": "idle", "provider": "claude", "jsonl": jsonl, "last_reply_at": 200.0})).unwrap();
        for (told, key) in [(false, 'a'), (true, 'b')] {
            let run = TrackedRun { auto_close_on_silent: false, ..run("r1", "video", key) };
            let record = crate::session_open::record::path(home.path(), &run.session_key).unwrap();
            std::fs::create_dir_all(record.parent().unwrap()).unwrap();
            std::fs::write(record, "{}").unwrap();
            crate::session_visibility::store::set_hidden(home.path(), &run.session_key, true, 1.0).unwrap();
            let tracker = &st.scheduled_tasks.tracker;
            tracker.register(home.path(), run.clone()).await;
            if told { tracker.note_owner_told(home.path(), "video", &run.session_key, run.started_at).await; }
            finish_settled_run(&st, home.path(), &tracker.snapshot()[0], &row, &mut HashMap::new()).await;
            assert_eq!(is_still_hidden(home.path(), &run.session_key).unwrap(), told);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_result_reaches_the_phone_and_the_conversation_stays_hidden() {
        use crate::session_visibility::{fixture, store};
        let root = tempfile::tempdir().unwrap();
        let mut st = fixture::state(root.path());
        let env = std::collections::BTreeMap::from([("HOME".to_owned(), root.path().to_string_lossy().into_owned())]);
        Arc::get_mut(&mut st).unwrap().accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(env));
        let mut spec: crate::session_open::SessionSpec = serde_json::from_value(json!({"version": 1, "key": fixture::KEY, "name": "fixture", "cwd": "/w",
            "provider": "pi", "surface": "terminal", "account": {"kind": "default"}, "account_source": "default", "jev": false, "read_only": false,
            "created_at": 1.0})).unwrap();
        crate::session_open::record::write(root.path(), &spec).unwrap();
        let notify = async |body: serde_json::Value| {
            fixture::call(&st, notify_owner_route, axum::http::Method::POST, "/api/sessions/fixture/notify-owner", "fixture-owner", &body.to_string()).await
        };
        for body in [json!({"reason": "Posso publicar?", "kind": "needs_you", "keep_hidden": true}), json!({"reason": "Pronto", "keep_hidden": true})] {
            let (status, refused) = notify(body).await;
            assert_eq!((status, refused["detail"]["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("notify_owner_keep_hidden_done_only")));
        }

        let done = json!({"reason": "Vídeo pronto", "kind": "done", "keep_hidden": true});
        store::set_hidden(root.path(), fixture::KEY, true, 1.0).unwrap();
        let (status, body) = notify(done.clone()).await;
        assert_eq!((status, &body["kept_hidden"]), (StatusCode::OK, &serde_json::Value::Null), "a que não é de tarefa aparece: {body}");
        assert!(!is_still_hidden(root.path(), fixture::KEY).unwrap());
        spec.scheduled_task = Some("t1".into());
        crate::session_open::record::write(root.path(), &spec).unwrap();
        store::set_hidden(root.path(), fixture::KEY, true, 1.0).unwrap();
        let (status, body) = notify(done.clone()).await;
        assert_eq!((status, &body["kept_hidden"]), (StatusCode::OK, &json!(true)), "a tarefa abriu, e o vigia já a soltou: {body}");
        assert!(is_still_hidden(root.path(), fixture::KEY).unwrap());

        let tracker = &st.scheduled_tasks.tracker;
        // Começa depois do aviso acima, que é da execução anterior.
        tracker.register(root.path(), TrackedRun { session_key: fixture::KEY.into(), started_at: 1e12, ..run("r1", "fixture", 'a') }).await;
        // As preferências do push não se leem: nada saiu, e a execução não conta o dono como avisado.
        let prefs = root.path().join(".claude/.hangar-push/push_prefs.json");
        let _ = std::fs::remove_file(&prefs);
        std::fs::create_dir_all(&prefs).unwrap();
        let (status, refused) = notify(done.clone()).await;
        assert_eq!((status, refused["detail"]["code"].as_str()), (StatusCode::INTERNAL_SERVER_ERROR, Some("scheduled_push_unavailable")));
        assert!(!tracker.snapshot()[0].owner_told && is_still_hidden(root.path(), fixture::KEY).unwrap());
        std::fs::remove_dir(&prefs).unwrap();
        let (status, body) = notify(done.clone()).await;
        assert_eq!((status, &body["kept_hidden"]), (StatusCode::OK, &json!(true)), "{body}");
        assert!(is_still_hidden(root.path(), fixture::KEY).unwrap());
        assert!(tracker.snapshot()[0].owner_told && tracker.closable("r1"), "a execução ainda fecha em silêncio");
        assert!(tracker.claim_push("fixture", Some(fixture::KEY)), "um motivo real de revelar ainda avisa");

        store::set_hidden(root.path(), fixture::KEY, false, 2.0).unwrap();
        let (status, body) = notify(done).await;
        assert_eq!((status, &body["kept_hidden"]), (StatusCode::OK, &serde_json::Value::Null), "sessão visível segue como sempre: {body}");
    }

    #[test]
    fn has_new_reply_ignores_baseline_and_detects_new_turn() {
        let mut run = TrackedRun { auto_close_on_silent: false, baseline_reply_at: Some(90.0), ..run("r1", "backup", 'a') };
        let mut row: SessionRow = serde_json::from_value(json!({
            "name": "backup", "state": "idle", "last_reply_at": 90.0, "last_reply": "antiga"
        }))
        .unwrap();
        assert!(!has_new_reply(&run, &row));
        row.last_reply_at = Some(105.0);
        assert!(has_new_reply(&run, &row));
        // Sem baseline em Target::Session, resposta anterior a started_at não dispara.
        run.baseline_reply_at = None;
        row.last_reply_at = Some(95.0);
        assert!(!has_new_reply(&run, &row));
        row.last_reply_at = Some(105.0);
        assert!(has_new_reply(&run, &row));
        row.last_reply_at = None;
        assert!(!has_new_reply(&run, &row));
        run.saw_working = true;
        assert!(has_new_reply(&run, &row));
    }

    #[test]
    fn clean_reason_keeps_the_lines_and_clips() {
        assert_eq!(clean_reason(Some("   \n  ")), None);
        assert_eq!(clean_reason(Some("  Qual   caminho?\n\n A)  Mesclar\r\nB) Esperar  ")), Some("Qual caminho?\nA) Mesclar\nB) Esperar".into()));
        let long = "a".repeat(REASON_MAX_CHARS + 50);
        let clipped = clean_reason(Some(&long)).unwrap();
        assert_eq!(clipped.chars().count(), REASON_MAX_CHARS);
        assert!(clipped.ends_with('…'));
    }

    #[test]
    fn only_the_recommended_reply_is_kept_and_it_fits_the_limit() {
        let of = |replies: &[&str]| clean_replies(&replies.iter().map(|r| (*r).to_owned()).collect::<Vec<_>>());
        let long = "a".repeat(REPLY_MAX_CHARS + 1);
        assert_eq!(of(&[&long, "Não", "  Pode  encerrar ", ""]), Some(vec!["Pode encerrar".to_owned()]));
        assert_eq!(of(&["Pode", &long]), None);
        for letters in ["C", "B)", "1A 2B", "1AC 2B"] { assert_eq!(of(&["Não mescla", letters]), Some(vec![]), "{letters}: a contrária não vira a sugerida"); }
        assert_eq!(of(&["A primeira"]), Some(vec!["A primeira".to_owned()]));
    }

    #[test]
    fn only_a_request_without_replies_gets_the_hint() {
        use crate::owner_ask::Kind;
        assert!(replies_hint(Kind::NeedsYou, &[]).is_some());
        assert!(replies_hint(Kind::NeedsYou, &["Pode aplicar".to_owned()]).is_none());
        assert!(replies_hint(Kind::Done, &[]).is_none() && replies_hint(Kind::Resolved, &[]).is_none());
    }
}
