//! `/input` e `/steer` de sessão Claude, com a mesma resposta do Python (`api.py`: `input_prompt`,
//! `steer_session`, `_send_managed`). Daqui para baixo o Rust é o dono: falha é erro com código,
//! nunca repasse. Divergência deliberada: `/steer` recusado pelo ator sem terminal é 409
//! `erro_sem_turno` (o Python deixava o ValueError virar 500; a rota dele foi corrigida junto).
use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::{Bytes, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};

use hangar_telemetry::events::SenderOrigin;

use super::message_source::MessageContext;
use super::{Ctx, Write, WriteRoute, admit, busy_body, detail_body, invalid_body, json_response, route_write};
use crate::mods::state::random_hex;
use crate::routes::{AppState, cors, pass};
use crate::runtime::gateway::WriteTarget;
use crate::runtime::protocol::{Disposition, OperationKind, RuntimeCommand, RuntimeError, RuntimeReply};
use crate::runtime::queue::InputReceipt;

pub use hangar_interaction_policy::reply::Diary;
pub(super) use hangar_interaction_policy::reply::{
    MSG_CONTROL_DEFERRED, MSG_CONTROL_UNCONFIRMED, MSG_STEER_REFUSED, control_failed, diary_code,
    payload_code, runtime_failed,
};

const MSG_UNKNOWN: &str = "resultado incerto; entrada conservada sem reenvio";
const MSG_REJECTED: &str = "entrada recusada pelo runtime";
const MSG_CLEAR_WAIT: &str = "Espere o /clear terminar e envie de novo.";
pub(super) const MSG_STEER_UNKNOWN: &str = "resultado incerto; a operação foi conservada sem reenvio";

pub struct Params<'a> {
    pub text: &'a str,
    pub steer: bool,
    pub terminal: bool,
    /// No Codex a barra também tem linha na fila (o ator anexa toda entrada), como no `_send_one_codex_locked`.
    pub codex: bool,
    /// O Kimi recebe a mensagem digitada na fila da própria TUI: entregue ainda espera o turno acabar.
    pub kimi: bool,
}

pub enum Sent {
    /// `entry`: o recado tem linha na fila (texto sem `/`) e o pedido quer orientação imediata.
    Done { delivered: bool, native: bool, entry: bool },
    Refused { code: &'static str, msg: String, params: Value },
}

pub(super) fn queued(text: &str) -> bool { !text.trim_start().starts_with('/') }

fn failed(code: String, msg: String) -> (Sent, Diary) {
    let refused = Sent::Refused { code: "erro_envio_falhou", params: json!({"erro": msg}), msg };
    (refused, Some(("runtime.send_failed", diary_code(&code))))
}

/// A resposta do ator ao `submit` → o que o `_send_managed` devolveria.
pub fn classify(p: &Params, sent: &Result<RuntimeReply, RuntimeError>) -> (Sent, Diary) {
    let reply = match sent {
        Ok(reply) => reply,
        // Texto durante a trava do `/clear`: fora da fila (a troca de conversa a esvaziaria calada), o app o guarda.
        Err(error) if error.code == "runtime_clear_barrier" => {
            let refused = Sent::Refused { code: "erro_aguarde_clear", msg: MSG_CLEAR_WAIT.into(), params: json!({}) };
            return (refused, Some(("runtime.send_failed", diary_code(&error.code))));
        }
        Err(error) => return failed(error.code.clone(), error.to_string()),
    };
    let queued = queued(p.text) || p.codex;
    let entry = p.steer && queued;
    let unknown = reply.disposition == Disposition::Unknown;
    // Com terminal a entrega incerta é confirmada depois pelo transcript, uma vez, sem reenvio.
    // Sem terminal, queda do transporte (`transport_lost`) ou escrita incerta (`write_outcome == "unknown"`)
    // em mensagem já na fila reconciliam pelo transcript sem 400 espúrio e sem orientar de novo pela fila.
    let proved_later = unknown && queued && p.terminal;
    let transport_lost = unknown && queued && reply.payload["transport_lost"] == true;
    let write_unknown = unknown && queued && reply.payload["write_outcome"] == "unknown";
    // Orientação inline (`steer_attempted`) já gravou a entrada na fila: `Unknown` sem `transport_lost`
    // (ex.: timeout de 30 s ou queda RPC no Codex) reconcilia sem devolver 400 nem disparar `SteerQueue`.
    let steer_unknown = unknown && queued && reply.payload["steer_attempted"] == true;
    if proved_later || transport_lost || write_unknown || steer_unknown {
        let fallback = if proved_later {
            "terminal_delivery_unknown"
        } else if transport_lost {
            "transport_lost"
        } else {
            "headless_delivery_unknown"
        };
        let code = payload_code(reply).unwrap_or(fallback);
        return (
            Sent::Done { delivered: false, native: false, entry: false },
            Some(("runtime.send_uncertain", diary_code(code))),
        );
    }
    match reply.disposition {
        Disposition::Unknown => failed("unknown".into(), MSG_UNKNOWN.into()),
        Disposition::Rejected => failed("rejected".into(), MSG_REJECTED.into()),
        Disposition::Deferred if !queued && p.terminal => {
            // Comando de barra não tem linha na fila: adiado, ele não roda depois sozinho.
            let motivo = payload_code(reply).unwrap_or("deferred");
            let comando = p.text.split_whitespace().next().unwrap_or_default();
            // Mensagens esperando no Hangar: o comando não passa à frente delas (nem as apaga num `/clear`).
            let msg = if motivo == "queue_waiting" { format!("{comando} não foi executado: há mensagens na fila. Oriente ou apague antes de mandar o comando.") }
                else { format!("{comando} não foi executado: o terminal não aceitou agora ({motivo}). Mande de novo.") };
            let refused = Sent::Refused { code: "erro_comando_nao_executado", msg, params: json!({"comando": comando, "motivo": motivo}) };
            (refused, Some(("runtime.command_deferred", diary_code(motivo))))
        }
        disposition => (Sent::Done { delivered: disposition == Disposition::Accepted, native: reply.payload["native"] == true, entry }, None),
    }
}

/// TUI com fila própria para a mensagem digitada no meio do turno, que uma tecla manda ao turno em curso: o Kimi
/// (Ctrl+S) e o Antigravity com terminal (Alt+M). Sem terminal o Antigravity orienta por um segundo prompt do ACP.
pub fn tui_queue(provider: &str, terminal: bool) -> bool {
    provider == "kimi" || (provider == "antigravity" && terminal)
}

/// A orientação afeta só a entrada criada por este pedido, em qualquer modo do Claude e Codex. No Kimi a entregue
/// está na fila da TUI, à espera do fim do turno: é ela que o Ctrl+S orienta.
pub fn wants_steer_queue(p: &Params, sent: &Sent) -> bool {
    p.steer && matches!(sent, Sent::Done { entry: true, delivered, .. } if !*delivered || p.kimi)
}

/// No Kimi o Ctrl+S promove a fila da TUI inteira, onde a mensagem acabou de entrar: a resposta não lista ids.
pub fn was_steered(operation_id: &str, kimi: bool, promoted: &Result<RuntimeReply, RuntimeError>) -> bool {
    matches!(promoted, Ok(reply) if reply.disposition == Disposition::Accepted
        && (reply.payload["ids"].as_array().is_some_and(|ids| ids.iter().any(|id| id == operation_id))
            || kimi && reply.payload["steered"] == true))
}

/// O resultado da escolha do Jev. No Kimi, entregue sem orientar é a mensagem esperando na fila da TUI.
pub fn timing_outcome(steer: bool, kimi: bool, body: &Value, note: &'static str) -> &'static str {
    if kimi && body["waiting"] == true { "queue" }
    else if steer && body["delivered"] != true { "refused" }
    else if kimi && body["steered"] != true { if steer { "queue" } else { note } }
    else if !steer && body["delivered"] == true { "delivered" } else { note }
}

pub fn input_answer(sent: &Sent, steered: bool) -> (StatusCode, Value) {
    match sent {
        // A orientação confirmada também conta como entrega.
        Sent::Done { delivered, native, .. } => (StatusCode::OK, json!({"ok": true, "delivered": *delivered || steered, "steered": steered, "native": native})),
        Sent::Refused { code, msg, params } => (StatusCode::BAD_REQUEST, detail_body(code, msg, params.clone())),
    }
}

fn terminal_input_answer(sent: &Sent, result: &Result<RuntimeReply, RuntimeError>) -> (StatusCode, Value) {
    let reply = result.as_ref().ok();
    let steered = reply.is_some_and(|reply| reply.disposition == Disposition::Accepted && reply.payload["steered"] == true);
    let (status, mut body) = input_answer(sent, steered);
    // O ator só informa que drenou a entrada depois de a CLI aceitar o texto.
    if status.is_success() && reply.is_some_and(|reply| {
        matches!(reply.disposition, Disposition::Accepted | Disposition::Unknown)
            && reply.payload["drained"] == 1
    }) {
        body["delivered"] = json!(true);
    }
    (status, body)
}

pub(super) fn sem_turno(msg: &str) -> (StatusCode, Value) { (StatusCode::CONFLICT, detail_body("erro_sem_turno", msg, json!({}))) }

pub(super) const MSG_CODEX_CONTROL: &str = "O Codex não aceitou a alteração; atualize a sessão e tente novamente.";
/// Recusa de controle do Codex sem terminal: código e frase próprios, iguais aos do Python.
pub(super) fn codex_control(msg: &str) -> (StatusCode, Value) { (StatusCode::CONFLICT, detail_body("erro_codex_controle", msg, json!({}))) }

/// `/steer` sem terminal: com texto vai ao turno em voo; sem texto promove a fila. No Codex toda
/// recusa é `erro_codex_controle`.
pub fn steer_headless(with_text: bool, codex: bool, control: &Result<RuntimeReply, RuntimeError>) -> (StatusCode, Value) {
    let answer = steer_headless_claude(with_text, control);
    if codex && answer.0 != StatusCode::OK { return codex_control(MSG_CODEX_CONTROL); }
    answer
}

fn steer_headless_claude(with_text: bool, control: &Result<RuntimeReply, RuntimeError>) -> (StatusCode, Value) {
    let reply = match control {
        Ok(reply) => reply,
        Err(error) => return sem_turno(&error.to_string()),
    };
    match reply.disposition {
        Disposition::Accepted if with_text => (StatusCode::OK, json!({"ok": true, "promoted": false})),
        Disposition::Accepted => {
            let ids: Vec<&str> = reply.payload["ids"].as_array().map(|ids| ids.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            let queued: Vec<String> = ids.iter().map(|id| format!("queued-{id}")).collect();
            (StatusCode::OK, json!({"ok": true, "promoted": false, "confirmed": ids.len(), "queued_ids": queued}))
        }
        Disposition::Unknown => sem_turno(MSG_STEER_UNKNOWN),
        _ => sem_turno(reply.payload["error"].as_str().filter(|e| !e.is_empty()).unwrap_or(MSG_STEER_REFUSED)),
    }
}

/// `/steer` com terminal, 1ª metade: `Ok(promoted)` quando o controle foi aceito.
pub fn steer_terminal_control(control: &Result<RuntimeReply, RuntimeError>) -> Result<bool, (StatusCode, Value)> {
    let reply = control.as_ref().map_err(runtime_failed)?;
    match reply.disposition {
        Disposition::Accepted => Ok(match reply.payload.get("promoted") { None => true, Some(Value::Bool(b)) => *b, Some(Value::Null) => false, Some(_) => true }),
        Disposition::Deferred => Err(control_failed(MSG_CONTROL_DEFERRED)),
        _ => Err(control_failed(MSG_CONTROL_UNCONFIRMED)),
    }
}

/// `/steer` sem corpo que orientou uma entrada do Hangar (`steer_first` com `entry_id`): a resposta é a do
/// Orientar, mais os campos que o chip de app antigo lê. Nunca `promoted: true`: o app antigo tiraria todas as
/// bolhas da fila. `confirmed` conta a que saiu agora (orientada ou entregue com o Claude parado); `None` é o
/// caminho de antes, sem entrada esperando.
pub fn steer_first_answer(control: &Result<RuntimeReply, RuntimeError>) -> Option<(StatusCode, Value)> {
    let entry = control.as_ref().ok()?.payload.get("entry_id")?.clone();
    let (status, mut body) = super::control::queue_steer_terminal(control);
    if status == StatusCode::OK {
        let payload = &control.as_ref().ok()?.payload;
        let sent = payload["steered"] == true || payload["drained"].as_u64().is_some_and(|n| n > 0);
        body["promoted"] = json!(false);
        body["confirmed"] = json!(u64::from(sent));
        body["queued_ids"] = json!([entry]);
    }
    Some((status, body))
}

/// 2ª metade: a contagem de entregas que o `confirm` baixou da fila.
pub fn steer_terminal_done(promoted: bool, confirm: &Result<Value, RuntimeError>) -> (StatusCode, Value) {
    match confirm {
        Ok(done) => (StatusCode::OK, json!({"ok": true, "promoted": promoted, "confirmed": done["confirmed"].as_u64().unwrap_or(0)})),
        Err(error) => runtime_failed(error),
    }
}

/// O `/compact` do Codex é controle do motor (`thread/compact/start`), não texto, com e sem terminal.
pub fn is_codex_compact(provider: &str, text: &str) -> bool { provider == "codex" && text.split_whitespace().next() == Some("/compact") }

/// `/reload-plugins` sem argumentos no Claude sem terminal tenta `control_request: reload_plugins` ao vivo (~50 ms);
/// ocupado ou sem suporte na CLI cai de volta no envio comum.
pub fn is_claude_reload_plugins(provider: &str, terminal: bool, text: &str) -> bool {
    provider == "claude" && !terminal && text.trim() == "/reload-plugins"
}

async fn try_claude_reload_plugins(target: &WriteTarget) -> Option<(StatusCode, Value)> {
    let command = RuntimeCommand {
        operation_id: random_hex(16),
        kind: OperationKind::ReloadPlugins,
        payload: json!({"from_slash": true}),
    };
    let Ok(reply) = target.handle.command(command).await else { return None };
    if reply.disposition != Disposition::Accepted { return None; }
    Some((
        StatusCode::OK,
        json!({"ok": true, "delivered": true, "native": true, "consumed": true, "reloaded": true}),
    ))
}

pub fn is_codex_clear(provider: &str, text: &str) -> bool { provider == "codex" && text.split_whitespace().next() == Some("/clear") }

/// No Antigravity sem terminal (`agy acp`), `/clear` abre conversa nova pelo protocolo (`session/new`).
pub fn is_antigravity_headless_clear(provider: &str, terminal: bool, text: &str) -> bool {
    provider == "antigravity" && !terminal && text.split_whitespace().next() == Some("/clear")
}

async fn clear_antigravity_headless_sent(st: &AppState, name: &str, target: &WriteTarget, text: &str) -> Result<RuntimeReply, RuntimeError> {
    let failed = |message: &str| RuntimeError::new("antigravity_clear", message);
    if text.trim() != "/clear" { return Err(failed("O /clear do Antigravity não aceita argumentos.")); }
    let handle = match &target.handle {
        crate::runtime::gateway::EntryHandle::Headless(handle) => handle,
        _ => return Err(failed("Esta sessão não é do Antigravity sem terminal.")),
    };
    let _turns = handle.hold_turns().await?;
    let before = handle.view().await?;
    if before["deliverable"] != true || before["public_state"]["state"] != "idle" {
        return Err(failed("Espere o Antigravity terminar e responda às perguntas antes de limpar a conversa."));
    }
    let rows = handle.queue(random_hex(16), crate::runtime::queue::Action::Load).await?;
    if rows.as_array().is_some_and(|rows| rows.iter().any(crate::runtime::queue::row_waits)) {
        return Err(failed("Há mensagens na fila esperando entrega. Envie ou descarte antes de limpar a conversa."));
    }
    let (_, inline_action) = prepare_inline_delivery_async(&st.accounts.env.home, name, &target.provider, &target.key, text).await;
    let sent = handle.command(RuntimeCommand { operation_id: random_hex(16), kind: OperationKind::Clear, payload: json!({}) }).await;
    let succeeded = matches!(&sent, Ok(reply) if reply.disposition == Disposition::Accepted);
    finish_inline_delivery_async(&st.accounts.env.home, inline_action, succeeded, false).await;
    sent
}

/// O incerto do `/clear` é a troca de conversa, não uma entrada guardada na fila.
fn antigravity_clear_answer(sent: &Result<RuntimeReply, RuntimeError>) -> (StatusCode, Value) {
    if matches!(sent, Ok(reply) if reply.disposition == Disposition::Unknown) {
        let unconfirmed = RuntimeError::new("antigravity_clear_unconfirmed", "Não foi possível confirmar a conversa nova. Confira a sessão antes de repetir o /clear.");
        return super::codex::compact_answer(&Err(unconfirmed));
    }
    super::codex::compact_answer(sent)
}

pub(crate) use hangar_core::json_envelope::scrub_lone_surrogates;

#[derive(Debug, PartialEq)]
pub(super) struct InputBody {
    pub(super) text: String,
    steer: bool,
    task: Option<(String, String)>,
    /// `"delivery":"conversation"`: com a sessão trabalhando a mensagem fica na conversa e a CLI a lê na próxima
    /// pausa entre ferramentas, sem cortar o turno.
    conversation: bool,
}

/// `jev_task` e `jev_message` pedem a decisão automática; `delivery` pede a entrega na conversa. Nenhum dos
/// dois se combina com orientação explícita nem com o outro.
pub(super) fn parse_input(bytes: &Bytes) -> Option<InputBody> {
    let object = serde_json::from_slice::<Value>(&scrub_lone_surrogates(bytes)).ok()?;
    let object = object.as_object()?;
    if object.keys().any(|k| !matches!(k.as_str(), "text" | "steer" | "jev_task" | "jev_message" | "delivery")) { return None; }
    let steer = match object.get("steer") { None => false, Some(Value::Bool(b)) => *b, Some(_) => return None };
    let task = match object.get("jev_task") {
        None if !object.contains_key("jev_message") => None,
        Some(Value::String(task)) if task.chars().count() <= 1000 && !steer => {
            let message = object.get("jev_message")?.as_str()?;
            if message.chars().count() > 2000 { return None; }
            Some((task.clone(), message.to_owned()))
        }
        _ => return None,
    };
    let conversation = match object.get("delivery") {
        None => false,
        Some(Value::String(mode)) if mode == "conversation" && !steer && task.is_none() => true,
        Some(_) => return None,
    };
    Some(InputBody { text: object.get("text")?.as_str()?.to_owned(), steer, task, conversation })
}

fn parse_body(bytes: &Bytes) -> Option<(String, bool)> {
    let body = parse_input(bytes)?;
    (body.task.is_none() && !body.conversation).then_some((body.text, body.steer))
}

/// Na conversa onde a mensagem entra no turno sem cortá-lo: Claude e Codex sem terminal, Codex com terminal
/// (`turn/steer`), Claude com terminal, onde o ator digita com o turno em curso e o Claude Code a lê na pausa
/// seguinte, e OpenCode, cujo prompt aceita `delivery: steer` no turno em curso. Pi, omp, Kimi e Antigravity
/// seguem o caminho da fila.
fn gentle(target: &WriteTarget) -> bool {
    use crate::runtime::gateway::EntryHandle;
    gentle_surface(matches!(target.handle, EntryHandle::Headless(_) | EntryHandle::CodexTerminal { .. } | EntryHandle::Terminal { .. }),
        &target.provider)
}

fn gentle_surface(own_process: bool, provider: &str) -> bool { own_process && matches!(provider, "claude" | "codex" | "opencode") }

/// Comando de barra não é mensagem da conversa: segue o caminho dele.
fn conversation_route(wanted: bool, target: &WriteTarget, text: &str) -> bool {
    wanted && queued(text) && gentle(target)
}

/// O FastAPI só lê o corpo como JSON sem `Content-Type` ou com `application/json`; outro tipo é 422 dele.
pub(crate) fn json_content_type(headers: &HeaderMap) -> bool {
    let Some(value) = headers.get(header::CONTENT_TYPE) else { return true };
    let Ok(text) = value.to_str() else { return false };
    let mime = text.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    mime == "application/json" || (mime.starts_with("application/") && mime.ends_with("+json"))
}

pub(super) fn answer(ctx: &Ctx, (status, body): (StatusCode, Value)) -> Response {
    let mut response = json_response(status, body);
    cors(ctx.headers(), response.headers_mut());
    response
}

fn report(st: &AppState, name: &str, diary: Diary) {
    let Some((event, code)) = diary else { return };
    let reason = match event {
        "runtime.send_failed" => "o runtime não entregou o recado",
        "runtime.send_uncertain" => "entrega sem prova; o recado fica na fila até o transcript confirmar",
        _ => "o terminal não aceitou o comando de barra agora",
    };
    st.diag.report(event, name, &code, reason);
}

#[derive(Clone, Debug)]
struct InlineClaim {
    transfer_id: String,
    dossier: String,
}

#[derive(Clone, Debug)]
enum InlineAction {
    Claim(InlineClaim),
    ClearOnSuccess(String),
}

/// Sessões (nome e chave) sem dossiê pendente, lidas na geração guardada: o `/input` comum não abre uma thread
/// para reler o índice. Qualquer gravação de transferência deste processo muda a geração e esvazia o conjunto.
type InlineSlot = (std::path::PathBuf, String, String);
static NO_INLINE: std::sync::LazyLock<std::sync::Mutex<(u64, std::collections::HashSet<InlineSlot>)>> =
    std::sync::LazyLock::new(Default::default);

fn inline_slot(home: &std::path::Path, name: &str, key: &str) -> InlineSlot {
    (home.to_owned(), name.to_owned(), key.to_owned())
}

fn known_without_inline(home: &std::path::Path, name: &str, key: &str) -> bool {
    let generation = hangar_conversation_transfer::Store::generation();
    let set = NO_INLINE.lock().unwrap_or_else(|e| e.into_inner());
    set.0 == generation && set.1.contains(&inline_slot(home, name, key))
}

/// `read_at`: a geração de antes da leitura; gravação no meio deixa a ausência sem valer.
fn remember_without_inline(home: &std::path::Path, name: &str, key: &str, read_at: u64) {
    let mut set = NO_INLINE.lock().unwrap_or_else(|e| e.into_inner());
    if set.0 != read_at {
        if hangar_conversation_transfer::Store::generation() != read_at { return; }
        *set = (read_at, Default::default());
    }
    set.1.insert(inline_slot(home, name, key));
}

/// `Err`: algum registro não pôde ser lido, e a ausência não é certa.
fn find_inline_pending_id(
    home: &std::path::Path,
    name: &str,
    provider: &str,
    key: &str,
) -> Result<Option<String>, ()> {
    let store = hangar_conversation_transfer::Store::new(home.join(".hangar/conversation-transfers"));
    let mut unread = false;
    for id in store.session_ids(name).map_err(|_| ())?.iter().rev() {
        let record = match store.load(id) {
            Ok(Some(record)) => record,
            Ok(None) => continue,
            Err(_) => { unread = true; continue }
        };
        if !matches!(
            record.phase,
            hangar_conversation_transfer::TransferPhase::Publishing
                | hangar_conversation_transfer::TransferPhase::Complete
        ) {
            continue;
        }
        let Some(dest) = record.destination_meta.as_ref() else { continue };
        // Só a troca mais recente para este destino vale: o dossiê de uma visita anterior nunca é entregue depois.
        if dest["provider"].as_str() == Some(provider) && dest["key"].as_str() == Some(key) {
            return Ok(record.inline_pending.is_some().then_some(record.id));
        }
    }
    if unread { Err(()) } else { Ok(None) }
}

/// Aplica a entrega inline única (destinos Antigravity/Kimi e sessão que chegou de outra máquina):
/// - `/clear` limpa `inline_pending` (descartando o contexto antigo) sem prefixar;
/// - qualquer outro `/...` mantém `inline_pending` pendente sem prefixar;
/// - primeira mensagem real consome atomicamente `inline_pending` e devolve `InlineClaim` para
///   eventual rollback se o ator recusar o envio sem entrega incerta.
fn prepare_inline_delivery(
    home: &std::path::Path,
    name: &str,
    provider: &str,
    key: &str,
    text: &str,
) -> (String, Option<InlineAction>) {
    let read_at = hangar_conversation_transfer::Store::generation();
    let transfer_id = match find_inline_pending_id(home, name, provider, key) {
        Ok(Some(id)) => id,
        found => {
            if found.is_ok() { remember_without_inline(home, name, key, read_at); }
            return (text.to_owned(), None);
        }
    };
    let store = hangar_conversation_transfer::Store::new(home.join(".hangar/conversation-transfers"));
    let trimmed = text.trim_start();
    if trimmed.starts_with('/') {
        if trimmed.split_whitespace().next() == Some("/clear") {
            return (text.to_owned(), Some(InlineAction::ClearOnSuccess(transfer_id)));
        }
        return (text.to_owned(), None);
    }
    match store.take_inline_pending(&transfer_id) {
        Ok(Some(dossier)) => (
            format!("{dossier}\n\n{text}"),
            Some(InlineAction::Claim(InlineClaim { transfer_id, dossier })),
        ),
        _ => (text.to_owned(), None),
    }
}

fn finish_inline_delivery(
    home: &std::path::Path,
    action: Option<InlineAction>,
    succeeded: bool,
    delivery_uncertain: bool,
) {
    let Some(action) = action else { return };
    match action {
        InlineAction::Claim(claim) => {
            if !succeeded && !delivery_uncertain {
                restore_inline_delivery(home, claim);
            }
        }
        InlineAction::ClearOnSuccess(transfer_id) => {
            if succeeded {
                let store = hangar_conversation_transfer::Store::new(home.join(".hangar/conversation-transfers"));
                let _ = store.clear_inline_pending(&transfer_id);
            }
        }
    }
}

fn restore_inline_delivery(home: &std::path::Path, claim: InlineClaim) {
    let store = hangar_conversation_transfer::Store::new(home.join(".hangar/conversation-transfers"));
    let _ = store.set_inline_pending(&claim.transfer_id, claim.dossier);
}

async fn prepare_inline_delivery_async(
    home: &std::path::Path,
    name: &str,
    provider: &str,
    key: &str,
    text: &str,
) -> (String, Option<InlineAction>) {
    if known_without_inline(home, name, key) { return (text.to_owned(), None); }
    let home = home.to_path_buf();
    let name = name.to_owned();
    let provider = provider.to_owned();
    let key = key.to_owned();
    let owned_text = text.to_owned();
    let fallback = owned_text.clone();
    tokio::task::spawn_blocking(move || prepare_inline_delivery(&home, &name, &provider, &key, &owned_text))
        .await
        .unwrap_or_else(|_| (fallback, None))
}

async fn prepare_opening_inline_delivery_async(
    home: &std::path::Path,
    name: &str,
    key: &str,
    text: &str,
) -> (String, Option<InlineAction>) {
    if known_without_inline(home, name, key) { return (text.to_owned(), None); }
    let home = home.to_path_buf();
    let name = name.to_owned();
    let key = key.to_owned();
    let owned_text = text.to_owned();
    let fallback = owned_text.clone();
    tokio::task::spawn_blocking(move || {
        let Some(provider) = opening_provider(&home, &key) else {
            return (owned_text, None);
        };
        prepare_inline_delivery(&home, &name, &provider, &key, &owned_text)
    })
    .await
    .unwrap_or_else(|_| (fallback, None))
}

async fn finish_inline_delivery_async(
    home: &std::path::Path,
    action: Option<InlineAction>,
    succeeded: bool,
    delivery_uncertain: bool,
) {
    let Some(action) = action else { return };
    let home = home.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || {
        finish_inline_delivery(&home, Some(action), succeeded, delivery_uncertain);
    })
    .await;
}

fn opening_provider(home: &std::path::Path, key: &str) -> Option<String> {
    crate::session_open::record::read(home, key)
        .ok()
        .flatten()
        .map(|spec| spec.provider.name().to_owned())
}

/// `conversation` só chega `true` onde `gentle` vale: a linha nasce marcada e, com turno, entra nele pela
/// orientação sem `now`, que espera a ferramenta em curso acabar.
#[allow(clippy::too_many_arguments)]
async fn send_with_entry(st: &AppState, name: &str, target: &WriteTarget, text: &str, steer: bool, conversation: bool, expected_turn: Option<Value>, include_uncertain: bool, count: InputCount<'_>, id: Option<&str>) -> ((StatusCode, Value), String) {
    let (text, carried) = crate::groups::notice_hold::attach(st, name, text).await;
    let sent = send_entry(st, name, target, &text, steer, conversation, expected_turn, include_uncertain, count, id).await;
    if carried.is_empty() { return sent; }
    let accepted = sent.0.0.is_success() || sent.0.1["uncertain"] == true;
    let entered = if accepted && id.is_none() { true } else {
        let rows = target.handle.queue(format!("notices-check:{}", random_hex(8)), crate::runtime::queue::Action::Load).await;
        carried.went_in(live_row(rows.as_ref().ok(), &sent.1), accepted)
    };
    if entered { carried.delivered(st, name).await; }
    sent
}

fn live_row<'a>(rows: Option<&'a Value>, entry_id: &str) -> Option<&'a Value> {
    rows?.as_array()?.iter().find(|row| row["id"] == entry_id && row["desistiu"] != true)
}

#[allow(clippy::too_many_arguments)]
async fn send_entry(st: &AppState, name: &str, target: &WriteTarget, text: &str, steer: bool, conversation: bool, expected_turn: Option<Value>, include_uncertain: bool, mut count: InputCount<'_>, id: Option<&str>) -> ((StatusCode, Value), String) {
    let operation_id = id.map_or_else(|| random_hex(16), str::to_owned);
    // No Claude com terminal o Orientar aperta `ctrl+x ctrl+s`, que corta o turno: lá o próprio ator digita a
    // mensagem marcada mesmo com o Claude trabalhando.
    let claude_terminal = matches!(target.handle, crate::runtime::gateway::EntryHandle::Terminal { .. });
    let steer = steer || (conversation && !claude_terminal);
    let (effective_text, inline_action) = prepare_inline_delivery_async(
        &st.accounts.env.home,
        name,
        &target.provider,
        &target.key,
        text,
    )
    .await;
    let night_rule = crate::night::rule_for(&st.accounts.env.home, &target.key, name, &target.provider, text).await;
    let night_over = night_rule.as_deref() == Some(hangar_night::ENDED);
    let effective_text = night_rule.map_or_else(|| effective_text.clone(), |rule| format!("{effective_text}\n\n{rule}"));
    let params = Params { text, steer, terminal: target.terminal, codex: target.provider == "codex", kimi: tui_queue(&target.provider, target.terminal) };
    let mut payload = json!({"text": effective_text, "pre_transcript": false});
    if conversation { payload["conversation"] = json!(true); }
    // Claude/Codex sem terminal e Codex com terminal: leva a intenção de orientação suave no próprio
    // `Input` para o ator orientar direto durante turno aberto sem o ciclo `Deferred -> SteerQueue -> Steer`.
    let inline_steer = steer && (queued(text) || params.codex)
        && matches!(target.handle, crate::runtime::gateway::EntryHandle::Headless(_) | crate::runtime::gateway::EntryHandle::CodexTerminal { .. });
    if inline_steer {
        payload["steer"] = json!(true);
        if let Some(expected) = &expected_turn { payload["expected_turn"] = expected.clone(); }
    }
    count.observe(st, &operation_id, &effective_text);
    let sent_raw = target.handle.command(RuntimeCommand { operation_id: operation_id.clone(), kind: OperationKind::Input, payload }).await;
    let delivery_uncertain = unproven(&sent_raw);
    let unreached = never_reached(&sent_raw);
    let uncertain = include_uncertain && delivery_uncertain;
    let inline_steered = sent_raw.as_ref().is_ok_and(|reply| reply.disposition == Disposition::Accepted && reply.payload["steered"] == true);
    let inline_steer_attempted = sent_raw.as_ref().is_ok_and(|reply| reply.disposition == Disposition::Deferred && reply.payload["steer_attempted"] == true);
    let (sent, diary) = classify(&params, &sent_raw);
    report(st, name, diary);
    // O reenvio leva o aviso de novo.
    if night_over && !delivery_uncertain && !matches!(sent, Sent::Done { .. }) { crate::night::told(&st.accounts.env.home, &target.key).await; }
    let (mut steered, mut unconfirmed) = (inline_steered, false);
    if !inline_steered && !inline_steer_attempted && wants_steer_queue(&params, &sent) {
        let mut payload = json!({"entry_id": operation_id});
        if let Some(expected) = expected_turn { payload["expected_turn"] = expected; }
        if let crate::runtime::gateway::EntryHandle::Terminal { handle, .. } = &target.handle {
            let result = handle.control(random_hex(16), "steer_entry".into(), payload).await;
            let mut answer = terminal_input_answer(&sent, &result);
            count.finish(st, &answer);
            if uncertain { answer.1["uncertain"] = json!(true); }
            settle_inline_delivery(st, target, inline_action, answer.0.is_success(), delivery_uncertain, unreached, &operation_id).await;
            return (answer, operation_id);
        }
        let promoted = target.handle.command(RuntimeCommand { operation_id: random_hex(16), kind: OperationKind::SteerQueue,
            payload }).await;
        // O recado já está na fila: falha de orientação nunca desfaz nem repete o envio.
        if let Err(error) = &promoted { tracing::warn!(session = %name, code = %error.code, "orientação do recado falhou; ele segue na fila"); }
        steered = was_steered(&operation_id, params.kimi, &promoted);
        // Ctrl+S do Kimi sem confirmação: a mensagem pode estar esperando na fila da TUI, não no turno.
        unconfirmed = params.kimi && !steered && !matches!(&promoted, Ok(reply) if reply.disposition == Disposition::Accepted);
    }
    let mut answer=input_answer(&sent, steered);
    count.finish(st, &answer);
    // `waiting`: digitada na fila da TUI, que roda no fim do turno; sem fila à vista (`sem_fila`), ela já abriu o turno.
    if unconfirmed { answer.1["delivered"] = json!(false); answer.1["waiting"] = json!(true); }
    if uncertain {answer.1["uncertain"]=json!(true);}
    // Recado guardado recusado com a linha já gravada: a fila o entrega sozinha, e outra tentativa o daria em dobro.
    if id.is_some() && !answer.0.is_success() && !uncertain && !unreached {
        match target.handle.queue(format!("held-check:{}", random_hex(8)), crate::runtime::queue::Action::Load).await {
            Ok(rows) if entry_keeps_dossier(Some(&rows), &operation_id) => answer = (StatusCode::OK, json!({"ok": true, "delivered": false})),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(session = %name, code = %error.code, "fila ilegível depois da recusa; o recado guardado pode ter entrado");
                answer.1["uncertain"] = json!(true);
            }
        }
    }
    settle_inline_delivery(st, target, inline_action, answer.0.is_success(), delivery_uncertain, unreached, &operation_id).await;
    (answer, operation_id)
}

/// O ator grava a linha com o dossiê antes de drenar: falha depois disso deixa o dossiê na fila, que o
/// entrega sozinha. Devolvê-lo ao registro faria a próxima mensagem levar uma segunda cópia.
async fn settle_inline_delivery(st: &AppState, target: &WriteTarget, action: Option<InlineAction>, succeeded: bool, uncertain: bool, unreached: bool, entry_id: &str) {
    let queued = !succeeded && !uncertain && !unreached && matches!(action, Some(InlineAction::Claim(_)))
        && entry_keeps_dossier(target.handle.queue(format!("inline-check:{}", random_hex(8)), crate::runtime::queue::Action::Load).await.as_ref().ok(), entry_id);
    finish_inline_delivery_async(&st.accounts.env.home, action, succeeded, uncertain || queued).await;
}

/// Linha viva com o id do envio leva o dossiê. Fila ilegível não prova que a linha faltou: como na entrega
/// incerta, o dossiê não volta.
fn entry_keeps_dossier(rows: Option<&Value>, entry_id: &str) -> bool {
    rows.is_none() || live_row(rows, entry_id).is_some()
}

/// O pedido nem chegou ao ator: nada foi gravado na fila.
fn never_reached(sent: &Result<RuntimeReply, RuntimeError>) -> bool {
    matches!(sent, Err(error) if matches!(error.code.as_str(), "runtime_stopping" | "runtime_closed"))
}

/// Quem escreveu e se a escrita conta na telemetria. O `admit` só deixa passar o dono ou um convidado:
/// fora as marcas de convidado, é o dono, também pelo MCP, que zera a continuação automática como
/// antes. A telemetria só conta o que prova a autoria, e o bearer sintético do MCP não prova.
fn writer(req: &Request) -> (bool, bool) {
    (!crate::telemetry_routes::guest(req), crate::telemetry_hooks::eligible_request(req))
}

/// O cabeçalho decide; sem ele (servidor anterior), só o retorno automático ia "Na conversa".
fn is_automatic_child_return(headers: &HeaderMap, conversation: bool) -> bool {
    headers.get("x-hangar-child-return").map_or(conversation, |v| v == "1")
}

/// Quem mandou disse que é só aviso: não acorda a sessão. Servidor anterior ignora o cabeçalho e entrega na hora.
fn declared_notice(headers: &HeaderMap) -> bool { headers.get("x-hangar-notice").is_some_and(|v| v == "1") }

/// O que não entra agora: o recado de filha com a sessão esperando o dono e, sem isso, o aviso que não acorda.
async fn hold(st: &AppState, name: &str, text: &str, automatic: bool, counted: bool, declared: bool) -> Option<((StatusCode, Value), String)> {
    if let Some(held) = crate::groups::child_hold::hold(st, name, text, automatic, counted).await { return Some(held); }
    crate::groups::notice_hold::hold(st, name, text, automatic, counted, declared).await
}

/// A resposta ao recado que fica guardado; `None` = segue o caminho comum.
pub(super) async fn hold_child(st: &AppState, name: &str, peer: SocketAddr, headers: &HeaderMap, message: MessageContext, body: &InputBody) -> Option<Response> {
    if !json_content_type(headers) { return None; }
    let (automatic, declared) = (is_automatic_child_return(headers, body.conversation), declared_notice(headers));
    let held = hold(st, name, &body.text, automatic, message.enabled(), declared).await;
    // O cabeçalho do retorno só vem do servidor da filha; sem ele, alguém escreveu.
    if !automatic && !declared && !headers.contains_key("x-hangar-child-return") { crate::groups::notice_hold::heard(name, &body.text); }
    let (result, _) = held?;
    crate::diag::record(crate::diag::diary_dir(), vec![received_line(name, headers, peer, &body.text, body.steer, &result)], "mensagem recebida");
    let mut response = json_response(result.0, result.1);
    cors(headers, response.headers_mut());
    Some(response)
}

/// Quem precisa saber que o dono escreveu na sessão.
async fn owner_wrote(st: &Arc<AppState>, name: &str, text: &str, sent_at: f64) {
    crate::night::owner_wrote(st, name, text);
    crate::auto_continue::owner_wrote(st, name, text, sent_at).await;
    if crate::auto_continue::is_person(text) { person_wrote(st, name).await; }
}

/// O dono escreveu ele mesmo, e não um recado em nome dele.
pub(super) async fn person_wrote(st: &Arc<AppState>, name: &str) {
    crate::scheduled_tasks::watch::owner_wrote(st, name).await;
    if st.state.runtime.get().is_some_and(|runtime| runtime.forget_failed_move(name)) { st.list.invalidate(); }
}

/// No Claude, o ator terminal conduz o `/clear`; no Codex, ele é controle de conversa nova.
pub async fn input(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (owner, counted) = writer(&req);
    let (ctx, bytes) = match admit(&st, peer, req, WriteRoute::Input).await {
        Ok(admitted) => admitted,
        Err(response) => return response,
    };
    let Some(InputBody { text, steer, task, conversation: wants_conversation }) = parse_input(&bytes).filter(|_| json_content_type(ctx.headers()))
        else { return invalid_body(ctx.headers()) };
    let auto_return = is_automatic_child_return(ctx.headers(), wants_conversation);
    let (text, rules_commit) = crate::groups::coord_parent::enrich_child_return(&st, &ctx.name, &text, auto_return).await;
    let noted = if owner { note_origin(&st, &ctx.name, ctx.headers(), peer, &text).await } else { None };
    let sent_at = crate::state::monitor::wall_now();
    if is_codex_clear(&ctx.target.provider, &text) {
        return answer(&ctx, super::codex::clear(&ctx.target, &text, Some(ctx.st.term.clone())).await);
    }
    if is_antigravity_headless_clear(&ctx.target.provider, ctx.target.terminal, &text) {
        let sent = clear_antigravity_headless_sent(&ctx.st, &ctx.name, &ctx.target, &text).await;
        let mut result = antigravity_clear_answer(&sent);
        if wants_conversation && result.0.is_success() { result.1["conversation"] = json!(false); }
        if owner && result.0.is_success() { owner_wrote(&st, &ctx.name, &text, sent_at).await; }
        crate::diag::record(crate::diag::diary_dir(), vec![received_line(&ctx.name, ctx.headers(), peer, &text, steer, &result)], "mensagem recebida");
        return answer(&ctx, result);
    }
    if is_codex_compact(&ctx.target.provider, &text) {
        let result = super::codex::compact(&ctx.st, &ctx.name, &ctx.target, &text).await;
        return answer(&ctx, result);
    }
    if super::codex::is_slash_control(&ctx.target.provider, &text) {
        let sent = super::codex::slash_sent(&ctx.target, &text).await;
        let mut result = super::codex::slash_answer(&sent);
        if wants_conversation && result.0.is_success() { result.1["conversation"] = json!(false); }
        return answer(&ctx, result);
    }
    if is_claude_reload_plugins(&ctx.target.provider, ctx.target.terminal, &text)
        && let Some(mut result) = try_claude_reload_plugins(&ctx.target).await
    {
        if wants_conversation { result.1["conversation"] = json!(false); }
        crate::diag::record(crate::diag::diary_dir(), vec![received_line(&ctx.name, ctx.headers(), peer, &text, steer, &result)], "mensagem recebida");
        return answer(&ctx, result);
    }
    let (steer, note, expected_turn) = if let Some((task, message)) = task.filter(|_| !text.trim_start().starts_with('/')) {
        let before = ctx.target.handle.snapshot().await.ok();
        let (mut direct, mut note) = super::delivery_timing::decide(&ctx.st, &ctx.name, &message, &task).await;
        if direct {
            let after = ctx.target.handle.snapshot().await.ok();
            if !super::delivery_timing::same_work(before.as_ref(), after.as_ref()) { direct = false; note = "work_changed"; }
        }
        let expected = direct.then(|| before.as_ref().and_then(|snapshot| crate::runtime::protocol::turn_marker(&snapshot["view"]))).flatten();
        (direct, Some(note), expected)
    } else { (steer, None, None) };
    let conversation = conversation_route(wants_conversation, &ctx.target, &text);
    // Antes do envio: a fila pode confirmar a linha antes de a resposta voltar.
    if counted && st.counting().is_some() {
        let (provider, surface) = wire_session(&ctx.target.provider, ctx.target.terminal);
        // O spec só é lido na primeira mensagem da sessão nesta vida: o relógio guarda modelo e esforço dela.
        let profile = match crate::telemetry_hooks::speed_needs_profile(&ctx.name) {
            true => {
                let (home, key) = (st.accounts.env.home.clone(), ctx.target.key.clone());
                match tokio::task::spawn_blocking(move || crate::session_open::record::read(&home, &key)).await {
                    Ok(Ok(spec)) => spec.map(|spec| crate::session_open::open::telemetry_profile(&spec)),
                    Ok(Err(error)) => {
                        tracing::warn!(code = "telemetry_spec_unreadable", session = %ctx.name, kind = ?error.kind(), "telemetria: spec ilegível; a resposta sai sem modelo");
                        None
                    }
                    Err(_) => { crate::telemetry_routes::task_failed(&st.diag); None }
                }
            }
            false => None,
        };
        crate::telemetry_hooks::speed_touch(&ctx.name, provider, surface, profile, &text);
    }
    let count = if counted && st.counting().is_some() {
        InputCount::request(ctx.message, &ctx.target.provider, ctx.target.terminal, steer, &text)
    } else {
        InputCount::new(ctx.message, &ctx.target, steer)
    };
    let (mut result, _) = send_with_entry(&ctx.st, &ctx.name, &ctx.target, &text, steer, conversation, expected_turn, false, count, None).await;
    if !result.0.is_success() { crate::groups::notice_hold::refused(&ctx.name, &text); }
    if counted && !result.0.is_success() { crate::telemetry_hooks::speed_untouch(&ctx.name, &text); }
    if let Some(at) = noted.filter(|_| !result.0.is_success()) { forget_origin(&st, &ctx.name, at).await; }
    // `false`: o pedido foi para a fila comum (Claude com terminal, Pi, omp, Kimi, Antigravity, comando de barra).
    if wants_conversation && result.0.is_success() { result.1["conversation"] = json!(conversation); }
    if let Some(note) = note {
        let outcome = timing_outcome(steer, tui_queue(&ctx.target.provider, ctx.target.terminal), &result.1, note);
        tracing::info!(target: "delivery_timing", session=%ctx.name, outcome, "decisão de entrega aplicada");
        result.1["timing_note"] = json!(outcome);
    }
    if owner && result.0.is_success() { owner_wrote(&st, &ctx.name, &text, sent_at).await; }
    if result.0.is_success() && let Some(commit) = rules_commit { commit.confirm(); }
    crate::diag::record(crate::diag::diary_dir(), vec![received_line(&ctx.name, ctx.headers(), peer, &text, steer, &result)], "mensagem recebida");
    answer(&ctx, result)
}

/// As recusas do `classify`; outra sai `other`.
const SEND_REFUSALS: &[&str] = &["erro_envio_falhou", "erro_aguarde_clear", "erro_comando_nao_executado"];

pub(crate) fn wire_session(provider: &str, terminal: bool) -> (hangar_telemetry::events::Provider, hangar_telemetry::events::Surface) {
    use hangar_telemetry::events::{Provider, Surface};
    (Provider::parse(provider).unwrap_or(Provider::Other), if terminal { Surface::Terminal } else { Surface::Headless })
}

struct InputCount<'a> {
    message: MessageContext,
    provider: &'a str,
    terminal: bool,
    steer: bool,
    request: Option<&'a str>,
    queued: Option<Arc<InputReceipt>>,
}

impl<'a> InputCount<'a> {
    fn new(message: MessageContext, target: &'a WriteTarget, steer: bool) -> Self {
        Self { message, provider: &target.provider, terminal: target.terminal, steer, request: None, queued: None }
    }

    fn request(message: MessageContext, provider: &'a str, terminal: bool, steer: bool, text: &'a str) -> Self {
        Self { message, provider, terminal, steer, request: Some(text), queued: None }
    }

    fn observe(&mut self, st: &AppState, id: &str, text: &str) {
        if !self.message.enabled() { return; }
        if matches!(self.provider, "claude" | "antigravity" | "codex") && text.split_whitespace().next() == Some("/clear") {
            self.message = MessageContext::default();
            return;
        }
        // Fora do Codex, uma barra no terminal é executada sem linha na fila.
        if self.terminal && self.provider != "codex" && !queued(text) { return; }
        let telemetry = st.telemetry.clone();
        let (provider, _) = wire_session(self.provider, self.terminal);
        let (message, terminal, steer) = (self.message, self.terminal, self.steer);
        let origin = self.request.map(input_origin);
        self.queued = Some(InputReceipt::register(id, move || message.record(telemetry.as_deref(), provider.as_str(), terminal, steer, origin)));
    }

    fn finish(&self, st: &AppState, result: &(StatusCode, Value)) {
        // Com observador só o Append novo conta. Repetir uma operação pode devolver sucesso sem inserir.
        if self.queued.as_ref().is_some_and(|receipt| result.0.is_success() || receipt.accepted()) { return; }
        if let Some(text) = self.request {
            count_input(st.counting(), self.message, self.provider, self.terminal, text, self.steer, result);
        } else {
            self.message.on_success(st, self.provider, self.terminal, self.steer, result.0);
        }
    }
}

fn input_origin(text: &str) -> SenderOrigin {
    if FROM.is_match(text) { SenderOrigin::Session } else { SenderOrigin::Person }
}

/// `message_sent` ou `send_failed` do `/input`; `telemetry` só vem com o dono.
fn count_input(telemetry: Option<&hangar_telemetry::Telemetry>, message: MessageContext, provider: &str, terminal: bool,
    text: &str, steer: bool, result: &(StatusCode, Value)) {
    use hangar_telemetry::events::{Code, Dims, Event};
    let (Some(telemetry), Some(epoch)) = (telemetry, message.epoch()) else { return };
    let (status, body) = result;
    if !status.is_success() {
        let code = body["detail"]["code"].as_str().unwrap_or_default();
        telemetry.count_in(epoch, Event::SendFailed, Dims::new().with("code", Code::known(code, SEND_REFUSALS)), 1);
        return;
    }
    message.record(Some(telemetry), provider, terminal, steer, Some(input_origin(text)));
}

static COMMAND: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^/[a-z][a-z0-9:_-]{0,30}$").unwrap());
use hangar_agent_hooks::origin::RELAY as FROM;
/// Nome de computador: vai ao contexto do agente, então nada além de um nome curto.
static MACHINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$").unwrap());

/// De onde o dono escreveu, para o `nav-hook` dizer ao agente. Grava antes da entrega, que dispara o hook; devolve
/// a hora do registro, para tirá-lo se a entrega falhar.
async fn note_origin(st: &AppState, name: &str, headers: &HeaderMap, peer: SocketAddr, text: &str) -> Option<f64> {
    if is_relay(text) || text.trim_start().starts_with('/') { return None; }
    let Some(client) = message_client(headers) else {
        // App que não diz o aparelho (navegador do PC): o aparelho guardado da sessão não vale mais.
        let (home, session) = (st.accounts.env.home.clone(), name.to_owned());
        if let Ok(Err(e)) = tokio::task::spawn_blocking(move || hangar_agent_hooks::origin::clear_last(&home, &session)).await {
            tracing::warn!(session = %name, "aparelho antigo do dono não removido: {e}");
        }
        return None;
    };
    let local = hangar_core::auth::is_loopback(&st.cfg.trusted.resolve(peer.ip(), headers).0);
    let machine = headers.get("x-hangar-machine").and_then(|v| v.to_str().ok()).map(str::trim)
        .filter(|name| MACHINE.is_match(name)).map(str::to_owned);
    let now = crate::queue_feed::wall_now();
    let (home, session, text) = (st.accounts.env.home.clone(), name.to_owned(), text.to_owned());
    match tokio::task::spawn_blocking(move || hangar_agent_hooks::origin::record(&home, &session, client, local, machine.as_deref(), &text, now)).await {
        Ok(Ok(())) => Some(now),
        Ok(Err(e)) => { tracing::warn!(session = %name, "origem da mensagem não gravada: {e}"); None }
        Err(e) => { tracing::error!(panic = e.is_panic(), "gravação da origem da mensagem interrompida"); None }
    }
}

/// A última mensagem do dono a esta sessão, nas últimas horas, veio do celular.
pub(crate) async fn owner_on_phone(st: &AppState, name: &str) -> bool {
    let (home, session, now) = (st.accounts.env.home.clone(), name.to_owned(), crate::queue_feed::wall_now());
    tokio::task::spawn_blocking(move || hangar_agent_hooks::origin::last_device(&home, &session, now)).await
        .is_ok_and(|device| device == Some(hangar_agent_hooks::origin::Device::Phone))
}

async fn forget_origin(st: &AppState, name: &str, at: f64) {
    let (home, session) = (st.accounts.env.home.clone(), name.to_owned());
    match tokio::task::spawn_blocking(move || hangar_agent_hooks::origin::forget(&home, &session, at)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!(session = %name, "origem da mensagem não entregue ficou gravada: {e}"),
        Err(e) => tracing::error!(panic = e.is_panic(), "remoção da origem da mensagem interrompida"),
    }
}

/// O app que mandou: `X-Hangar-Client` dos apps; sem ele (app anterior), o user-agent do app do celular.
fn message_client(headers: &HeaderMap) -> Option<hangar_agent_hooks::origin::Client> {
    use hangar_agent_hooks::origin::Client;
    let agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default().to_ascii_lowercase();
    // `pwa` só sai de tela de toque (`deviceIdentity` da web); o navegador do PC não se identifica.
    match headers.get("x-hangar-client").and_then(|v| v.to_str().ok()) {
        Some("desktop") => Some(Client::Desktop),
        Some("ios" | "android" | "pwa") => Some(Client::Phone),
        _ => (agent.contains("cfnetwork") || agent.contains("okhttp")).then_some(Client::Phone),
    }
}

/// Recado de outra sessão ou aviso do app (`[de: …]`, `[grupo: …]`, `[de fora: …]`, `[painel: …]`), não a pessoa.
pub(crate) fn is_relay(text: &str) -> bool { FROM.is_match(text) }

/// De onde veio cada mensagem e o que aconteceu com ela, sem o texto: o cliente (`hangar-mcp (de x)`,
/// app), o remetente do recado (`[de: x]`), o endereço, o pedido do cliente e a resposta da entrega.
fn received_line(name: &str, headers: &HeaderMap, peer: SocketAddr, text: &str, steer: bool, result: &(StatusCode, Value)) -> Value {
    let header = |key: &str| headers.get(key).and_then(|v| v.to_str().ok()).map(|v| v.chars().take(80).collect::<String>());
    let from = FROM.captures(text).map(|c| format!("{}: {}", &c[1], &c[2]));
    let (status, body) = result;
    let failed = !status.is_success();
    json!({"evento": "sessao.mensagem_recebida", "nivel": if failed { "erro" } else { "ok" }, "sessao": name,
        "codigo": if failed { body["detail"]["code"].as_str().or(body["code"].as_str()).map(str::to_owned).or(Some(status.as_u16().to_string())) } else { None },
        "remetente": from, "cliente": header("user-agent"), "req": header("x-hangar-req"),
        "origem": header("x-forwarded-for").unwrap_or_else(|| peer.ip().to_string()),
        // Só nome de comando: caminho colado (`/home/…`) também começa com barra.
        "comando": text.split_whitespace().next().filter(|w| COMMAND.is_match(w)),
        "caracteres": text.chars().count(), "orientar": steer, "status": status.as_u16(),
        "entregue": body["delivered"].as_bool(), "fila": body["queued"].as_bool().or(body["queue_id"].as_str().map(|_| true))})
}

/// Texto para o Codex com terminal que ainda abre a conversa: fica na fila da chave dela e a resposta é a
/// do envio enfileirado, na hora. Sem turno, orientar vira só fila; `/clear` e `/compact` esperam a conversa.
async fn queue_opening(st: &AppState, name: &str, key: &str, text: &str, steer: bool) -> (StatusCode, Value) {
    let (text, carried) = crate::groups::notice_hold::attach(st, name, text).await;
    let answer = queue_opening_text(st, name, key, &text, steer).await;
    if answer.0.is_success() { carried.delivered(st, name).await; }
    answer
}

async fn queue_opening_text(st: &AppState, name: &str, key: &str, text: &str, steer: bool) -> (StatusCode, Value) {
    if let Some(runtime)=st.state.runtime.get() && runtime.other_opening_key(name).await.is_some() {
        let (effective_text, inline_action) =
            prepare_opening_inline_delivery_async(&st.accounts.env.home, name, key, text).await;
        return match runtime.queue_other_opening(name,key,&effective_text,&random_hex(16)).await {
            Ok(body)=>{
                count_queued(st, name, key, steer).await;
                finish_inline_delivery_async(&st.accounts.env.home, inline_action, true, false).await;
                (StatusCode::OK,body)
            }
            Err(error)=>{
                finish_inline_delivery_async(&st.accounts.env.home, inline_action, false, false).await;
                (super::failed_status(&error),detail_body(&error.code,&error.message,json!({})))
            }
        };
    }
    if is_codex_clear("codex", text) || is_codex_compact("codex", text) || super::codex::is_slash_control("codex", text) {
        let error = crate::runtime::codex_relaunch::starting();
        return (StatusCode::CONFLICT, detail_body(&error.code, &error.message, json!({})));
    }
    let Some(runtime) = st.state.runtime.get() else { return (StatusCode::SERVICE_UNAVAILABLE, detail_body("runtime_watcher", "o servidor ainda não abriu as sessões", json!({}))) };
    match runtime.queue_codex_opening(name, key, text).await {
        Ok(()) => {
            MessageContext::current().accepted(st, "codex", true, steer);
            (StatusCode::OK, json!({"ok": true, "delivered": false, "steered": false, "native": false}))
        }
        // A fila já tem dono (adotada nesse meio-tempo, ou o ator segura a trava): o texto vai pela entrada
        // dele, uma vez só; vida antiga gravada na fila sem ator nenhum fica no erro.
        Err(error) if error.code == crate::runtime::codex_terminal::ADOPTED_MEANWHILE || error.code == "runtime_lease" => {
            match route_write(runtime, name, WriteRoute::Input, st.write_gate_wait).await {
                Write::Rust(held, target) => {
                    let count = InputCount::new(MessageContext::current(), &target, steer);
                    // O texto já leva os avisos.
                    let (result, _) = send_entry(st, name, &target, text, steer, false, None, false, count, None).await;
                    drop(held);
                    result
                }
                _ => (StatusCode::SERVICE_UNAVAILABLE, detail_body(&error.code, &error.message, json!({}))),
            }
        }
        Err(error) => (super::failed_status(&error), detail_body(&error.code, &error.message, json!({}))),
    }
}

/// `/input` do dono (ou pela ponte) para o Codex com terminal que ainda abre a conversa.
pub(super) async fn opening_response(st: &Arc<AppState>, name: &str, key: &str, headers: &HeaderMap, bytes: &Bytes) -> Response {
    // Sem turno na conversa que abre, "Na conversa" é só fila.
    let Some(InputBody { text, steer, conversation, .. }) = parse_input(bytes).filter(|_| json_content_type(headers)) else { return invalid_body(headers) };
    let (text, rules_commit) = crate::groups::coord_parent::enrich_child_return(st, name, &text, is_automatic_child_return(headers, conversation)).await;
    let (status, body) = queue_opening(st, name, key, &text, steer).await;
    if status.is_success() && let Some(commit) = rules_commit { commit.confirm(); }
    let mut response = json_response(status, body);
    cors(headers, response.headers_mut());
    response
}

/// `/input` do dono para a sessão que o Rust não adotou (`unowned`), com a linha do diário do handler.
pub(super) async fn unowned_response(st: &AppState, name: &str, peer: SocketAddr, headers: &HeaderMap, bytes: &Bytes) -> Response {
    let Some(InputBody { text, steer, conversation, .. }) = parse_input(bytes).filter(|_| json_content_type(headers)) else { return invalid_body(headers) };
    let (text, rules_commit) = crate::groups::coord_parent::enrich_child_return(st, name, &text, is_automatic_child_return(headers, conversation)).await;
    let result = super::unowned::input_answer(send_unowned(st, name, &text, steer).await);
    if result.0.is_success() && let Some(commit) = rules_commit { commit.confirm(); }
    crate::diag::record(crate::diag::diary_dir(), vec![received_line(name, headers, peer, &text, steer, &result)], "mensagem recebida");
    let mut response = json_response(result.0, result.1);
    cors(headers, response.headers_mut());
    response
}

/// Só o Codex cru aceita texto sem ator, e só com prova do terminal.
async fn send_unowned(st: &AppState, name: &str, text: &str, steer: bool) -> super::unowned::Sent {
    let sent = super::unowned::send(st, name, text).await;
    if let super::unowned::Sent::Answer(status, _) = &sent && unowned_message(*status, text) {
        MessageContext::current().accepted(st, "codex", true, steer);
    }
    sent
}

fn unowned_message(status: StatusCode, text: &str) -> bool {
    status.is_success() && !is_codex_clear("codex", text) && !is_codex_compact("codex", text)
        && !super::codex::is_slash_control("codex", text)
}

/// A chave identifica a vida que aceitou a mensagem mesmo se o ator mudar durante a escrita.
async fn count_queued(st: &AppState, name: &str, key: &str, steer: bool) {
    let message = MessageContext::current();
    if !message.enabled() { return; }
    let (home, id) = (st.accounts.env.home.clone(), key.to_owned());
    let spec = tokio::task::spawn_blocking(move || crate::session_open::record::read(&home, &id)).await;
    if let Ok(Ok(Some(spec))) = spec {
        message.accepted(st, spec.provider.name(), spec.surface == crate::session_open::Surface::Terminal, steer);
    } else if let Some(runtime) = st.state.runtime.get() {
        if let Some(target) = runtime.writable(name).await.filter(|target| target.key == key) {
            message.accepted(st, &target.provider, target.terminal, steer);
        } else if let Some(mark) = runtime.asleep(name).await.filter(|mark| mark.key == key) {
            message.accepted(st, mark.provider, mark.wake_surface == crate::session_open::Surface::Terminal, steer);
        } else if runtime.other_opening_key(name).await.as_deref() == Some(key)
            && let Some(info) = runtime.other_info(name).await {
            message.accepted(st, &info.provider, true, steer);
        }
    }
}

/// Com o id da linha que entrou na fila do ator, quando entrou por ela; a fila da sessão
/// adormecida não devolve id.
async fn queue_while_asleep_entry(st: &AppState, name: &str, key: &str, text: &str, steer: bool, id: Option<&str>) -> ((StatusCode, Value), Option<String>) {
    let Some(runtime) = st.state.runtime.get() else { return ((StatusCode::SERVICE_UNAVAILABLE, detail_body("runtime_watcher", "o servidor ainda não abriu as sessões", json!({}))), None) };
    // Comando de barra não tem linha na fila: só a vida nova o executa.
    if !queued(text) {
        let error = crate::runtime::gateway::asleep_waking();
        return ((StatusCode::CONFLICT, detail_body(&error.code, &error.message, json!({}))), None);
    }
    let (text, carried) = crate::groups::notice_hold::attach(st, name, text).await;
    let (answer, entry) = match runtime.queue_asleep(name, key, &text, id).await {
        Ok(()) => ((StatusCode::OK, json!({"ok": true, "delivered": false, "steered": false, "native": false})), None),
        // A vida nova já pegou a fila e o acordar ainda confere a subida (a porta segue fechada): o texto entra
        // pela fila do ator dela, uma vez só, e ele o entrega quando ficar pronto.
        Err(error) if error.code == "runtime_lease" => {
            let id = id.map_or_else(|| random_hex(16), str::to_owned);
            let row = crate::runtime::queue::Action::Append { text, delivered: false, ts: None, pre_transcript: true, entry_id: Some(id.clone()) };
            match runtime.queue_action(name, id.clone(), row).await {
                Ok(_) => ((StatusCode::OK, json!({"ok": true, "delivered": false, "steered": false, "native": false})), Some(id)),
                Err(other) => ((StatusCode::SERVICE_UNAVAILABLE, detail_body(&other.code, &other.message, json!({}))), None),
            }
        }
        Err(error) => ((StatusCode::SERVICE_UNAVAILABLE, detail_body(&error.code, &error.message, json!({}))), None),
    };
    if answer.0.is_success() {
        carried.delivered(st, name).await;
        count_queued(st, name, key, steer).await;
    }
    (answer, entry)
}

/// `/input` do dono (ou pela ponte) para a sessão adormecida.
pub(super) async fn asleep_response(st: &Arc<AppState>, name: &str, key: &str, headers: &HeaderMap, bytes: &Bytes) -> Response {
    let Some(InputBody { text, steer, conversation, .. }) = parse_input(bytes).filter(|_| json_content_type(headers)) else { return invalid_body(headers) };
    let (text, rules_commit) = crate::groups::coord_parent::enrich_child_return(st, name, &text, is_automatic_child_return(headers, conversation)).await;
    let (status, body) = queue_while_asleep_entry(st, name, key, &text, steer, None).await.0;
    if status.is_success() && let Some(commit) = rules_commit { commit.confirm(); }
    let mut response = json_response(status, body);
    cors(headers, response.headers_mut());
    response
}

/// Recado de fora da rota (aviso de grupo): o mesmo `/input` com `steer: false` que o `_enviar` do
/// Python faz. `Err` = o `detail` da resposta, o envelope `{code, params, msg}`.
pub async fn deliver_text(st: &AppState, name: &str, text: &str) -> Result<(), Value> {
    let (status, reply) = deliver_reply(st, name, text).await;
    if status.is_success() { return Ok(()); }
    Err(match reply.get("detail") {
        Some(detail) if !detail.is_null() => detail.clone(),
        // O mesmo genérico do `_deliver` do Python para resposta sem o envelope.
        _ => json!({"code": "erro_envio_falhou_desconhecida", "params": {}, "msg": "falha desconhecida no envio"}),
    })
}

/// O mesmo recado, com a resposta inteira do `/input` (o broadcast a devolve por sessão).
pub async fn deliver_reply(st: &AppState, name: &str, text: &str) -> (StatusCode, Value) {
    write_input(st, name, text, false).await
}

/// Entrega no turno sem interrompê-lo, com a mesma fila de reserva do modo "Na conversa" do app. `notice`: é só aviso (o
/// retorno da filha que ainda trabalha) e não acorda a sessão.
pub async fn deliver_conversation(st: &AppState, name: &str, text: &str, notice: bool) -> (StatusCode, Value) {
    write_input_entry(st, name, text, Delivery::Conversation { notice }).await.0
}

/// O mesmo recado, com o id da linha que ele criou na fila de `name`, para tirá-la depois se ainda esperar.
/// A entrada do Rust tem esse id, e a adormecida cuja vida nova já pegou a fila também; a fila da adormecida,
/// abrindo ou sem dono voltam `None`.
pub async fn deliver_reply_entry(st: &AppState, name: &str, text: &str) -> ((StatusCode, Value), Option<String>) {
    write_input_entry(st, name, text, Delivery::Queue).await
}

/// Entregue ou não, ninguém confirmou: o ator saiu depois de receber, o motor não respondeu, ou o `/clear`
/// do Codex já foi digitado sem a conversa nova aparecer.
pub(super) fn unproven(sent: &Result<RuntimeReply, RuntimeError>) -> bool {
    match sent {
        Ok(reply) => reply.disposition == Disposition::Unknown,
        Err(error) => error.code == crate::runtime::protocol::REPLY_LOST || error.code == super::codex::CLEAR_UNCONFIRMED,
    }
}

fn with_receipt((status, mut body): (StatusCode, Value), uncertain: bool) -> (StatusCode, Value) {
    if uncertain { body["uncertain"] = json!(true); }
    (status, body)
}

/// Entrada de automação vinculada à vida e à conversa da sessão; toda escrita conserva o ingresso até terminar.
/// `conversation` ausente: tarefa sem conversa conhecida na criação, só a vida é conferida.
pub async fn write_bound_input(st: &AppState, name: &str, key: &str, conversation: Option<&str>, text: &str) -> (StatusCode, Value) {
    let Some(runtime) = st.state.runtime.get() else {
        return (StatusCode::SERVICE_UNAVAILABLE, detail_body("scheduled_runtime_unavailable", "O servidor ainda não abriu as sessões.", json!({})));
    };
    match route_write(runtime, name, WriteRoute::Input, st.write_gate_wait).await {
        Write::Rust(held, target) => {
            let result=send_bound_target(st,name,key,conversation,text,&target).await;
            drop(held);
            result
        }
        Write::Asleep(found) if found == key => queue_bound_input(st,runtime,name,key,conversation,text,false).await,
        Write::Opening(found) if found == key => queue_bound_input(st,runtime,name,key,conversation,text,true).await,
        Write::Busy => (StatusCode::CONFLICT,busy_body()),
        Write::Failed(error) => (super::failed_status(&error),detail_body(&error.code,&error.message,json!({}))),
        _ => bound_life_changed(),
    }
}

fn bound_life_changed()->(StatusCode,Value) {
    (StatusCode::CONFLICT,detail_body("scheduled_session_changed","A sessão de destino foi encerrada, recriada ou começou outra conversa.",json!({})))
}

/// O `/clear` troca a conversa e conserva a chave: a tarefa vinculada à conversa antiga não escreve na nova.
async fn conversation_changed(st:&AppState,name:&str,expected:Option<&str>)->Option<(StatusCode,Value)> {
    let expected=expected?;
    // Sem conversa achada (adormecida, abrindo) não há prova de troca: o `/clear` deixa outra conversa, não nenhuma.
    match tokio::time::timeout(crate::locate::LOCATE_TIMEOUT,st.side.info(name)).await.unwrap_or(Err(crate::locate::InfoFailed("locate_timeout"))) {
        Ok(Some(info)) if !info.session_key.is_empty() && info.session_key!=expected => Some(bound_life_changed()),
        Ok(_) => None,
        Err(failed) => Some((StatusCode::SERVICE_UNAVAILABLE,detail_body(failed.0,"Não foi possível conferir a conversa da sessão.",json!({})))),
    }
}

async fn send_bound_target(st:&AppState,name:&str,key:&str,conversation:Option<&str>,text:&str,target:&WriteTarget)->(StatusCode,Value) {
    if target.key!=key {return bound_life_changed();}
    if let Some(changed)=conversation_changed(st,name,conversation).await {return changed;}
    if !target.healthy {(StatusCode::SERVICE_UNAVAILABLE,detail_body("runtime_unhealthy","A sessão está com problema no Rust.",json!({})))}
    else if is_codex_clear(&target.provider,text) {
        let sent=super::codex::clear_conversation(target,text,Some(st.term.clone())).await;
        with_receipt(super::codex::compact_answer(&sent),unproven(&sent))
    }
    else if is_antigravity_headless_clear(&target.provider, target.terminal, text) {
        let sent = clear_antigravity_headless_sent(st, name, target, text).await;
        with_receipt(antigravity_clear_answer(&sent), unproven(&sent))
    }
    else if is_codex_compact(&target.provider,text) {
        let sent=super::codex::compact_sent(st,name,target,text).await;
        with_receipt(super::codex::compact_answer(&sent),unproven(&sent))
    }
    else if super::codex::is_slash_control(&target.provider, text) {
        let sent = super::codex::slash_sent(target, text).await;
        with_receipt(super::codex::slash_answer(&sent), unproven(&sent))
    }
    else {
        let count = InputCount::new(MessageContext::current(), target, false);
        send_with_entry(st, name, target, text, false, false, None, true, count, None).await.0
    }
}

async fn queue_bound_input(st:&AppState,runtime:&crate::runtime::gateway::RuntimeRegistry,name:&str,key:&str,conversation:Option<&str>,text:&str,opening:bool)->(StatusCode,Value) {
    let held=match runtime.ingress().enter(name,st.write_gate_wait).await {
        Ok(held)=>held,
        Err(_)=>return (StatusCode::CONFLICT,busy_body()),
    };
    // A adoção pode ter terminado enquanto esperávamos a porta; a entrada nova precisa da mesma chave.
    if let Some(target)=runtime.writable(name).await {
        let result=send_bound_target(st,name,key,conversation,text,&target).await;
        drop(held);
        return result;
    }
    if let Some(changed)=conversation_changed(st,name,conversation).await {drop(held);return changed;}
    if !opening {
        let current=runtime.asleep(name).await.map(|mark|mark.key);
        if current.as_deref()!=Some(key) {drop(held);return bound_life_changed();}
        // O mesmo enfileiramento do `/input`: recusa comando de barra e cai na fila da vida nova que já pegou a dela.
        let result=queue_while_asleep_entry(st,name,key,text,false,None).await.0;
        drop(held);
        return result;
    }
    let other=runtime.other_opening_key(name).await;
    let current=match &other {Some(key)=>Some(key.clone()),None=>runtime.codex_opening(name).await.and_then(Result::ok)};
    if current.as_deref()!=Some(key) {drop(held);return bound_life_changed();}
    // Mesma regra do `/input` com a conversa abrindo: `/clear` e `/compact` esperam a conversa.
    if other.is_none() && (is_codex_clear("codex",text) || is_codex_compact("codex",text) || super::codex::is_slash_control("codex", text)) {
        drop(held);
        let error=crate::runtime::codex_relaunch::starting();
        return (StatusCode::CONFLICT,detail_body(&error.code,&error.message,json!({})));
    }
    let (effective_text, inline_action) = if other.is_some() {
        prepare_opening_inline_delivery_async(&st.accounts.env.home, name, key, text).await
    } else {
        (text.to_owned(), None)
    };
    let result=if other.is_some() {runtime.queue_other_opening(name,key,&effective_text,&random_hex(16)).await.map(|_| ())}
    else {runtime.queue_codex_opening(name,key,text).await};
    // O dossiê volta ao registro antes de abrir a porta: a próxima entrada precisa encontrá-lo.
    finish_inline_delivery_async(&st.accounts.env.home, inline_action, result.is_ok(), false).await;
    drop(held);
    match result {
        Ok(())=>{
            if other.is_some() { count_queued(st, name, key, false).await; }
            else { MessageContext::current().accepted(st, "codex", true, false); }
            (StatusCode::OK,json!({"ok":true,"delivered":false}))
        }
        Err(error)=>(StatusCode::SERVICE_UNAVAILABLE,detail_body(&error.code,&error.message,json!({}))),
    }
}

/// O `/input` do dono feito por dentro, com a resposta inteira (o recado do par externo devolve
/// o que a entrega respondeu).
pub async fn write_input(st: &AppState, name: &str, text: &str, steer: bool) -> (StatusCode, Value) {
    let delivery = if steer { Delivery::Steer } else { Delivery::Queue };
    write_input_entry(st, name, text, delivery).await.0
}

/// O texto automático do servidor pelo `/input`. `Ok(true)`: entregue; `Ok(false)`: na fila da sessão.
pub(crate) async fn send_text(st: &AppState, name: &str, text: &str) -> Result<bool, String> {
    let message = MessageContext::session_automation(st, name);
    let (status, reply) = message.scope(write_input(st, name, text, false)).await;
    if status.is_success() { return Ok(reply["delivered"] == true); }
    Err(reply["detail"]["code"].as_str().unwrap_or("automatic_send_refused").to_owned())
}

/// O texto do dono escrito noutra tela do servidor (a resposta a uma pendência do Assistente): entra como o `/input` dele, e
/// quem esperava por ele fica sabendo.
///
/// # Errors
///
/// `OwnerSend::Refused` com o código da recusa; `OwnerSend::Uncertain` quando o texto pode ter entrado.
pub(crate) async fn send_as_owner(st: &Arc<AppState>, name: &str, text: &str, headers: &HeaderMap, peer: Option<SocketAddr>) -> Result<(), OwnerSend> {
    let noted = match peer { Some(peer) => note_origin(st, name, headers, peer, text).await, None => None };
    let sent_at = crate::state::monitor::wall_now();
    // Com id, a recusa sem confirmação vem marcada `uncertain`.
    let (status, reply) = write_now(st, name, text, Delivery::Queue, false, Some(&random_hex(16))).await.0;
    if !status.is_success() && reply["uncertain"] == true { return Err(OwnerSend::Uncertain); }
    if let Some(at) = noted.filter(|_| !status.is_success()) { forget_origin(st, name, at).await; }
    if !status.is_success() { return Err(OwnerSend::Refused(reply["detail"]["code"].as_str().unwrap_or("owner_send_refused").to_owned())); }
    owner_wrote(st, name, text, sent_at).await;
    Ok(())
}

pub(crate) enum OwnerSend { Refused(String), Uncertain }

enum Delivery { Queue, Steer, Conversation { notice: bool } }

async fn write_input_entry(st: &AppState, name: &str, text: &str, delivery: Delivery) -> ((StatusCode, Value), Option<String>) {
    let automatic = matches!(delivery, Delivery::Conversation { .. });
    let notice = matches!(delivery, Delivery::Conversation { notice: true });
    if let Some((answer, id)) = hold(st, name, text, automatic, MessageContext::current().enabled(), notice).await { return (answer, Some(id)); }
    write_now(st, name, text, delivery, automatic, None).await
}

/// O recado da filha que esperou o dono responder. Vai na conversa: na fila, entraria no fim do turno, por cima da próxima pergunta.
/// `id`: o do envio; o do próprio recado ainda serve para cancelá-lo se ele cair na fila. `uncertain` na recusa: pode ter entrado.
pub(crate) async fn deliver_held(st: &AppState, name: &str, text: &str, automatic: bool, id: &str) -> (StatusCode, Value) {
    write_now(st, name, text, Delivery::Conversation { notice: false }, automatic, Some(id)).await.0
}

async fn write_now(st: &AppState, name: &str, text: &str, delivery: Delivery, automatic: bool, id: Option<&str>) -> ((StatusCode, Value), Option<String>) {
    let (enriched, rules_commit) = crate::groups::coord_parent::enrich_child_return(st, name, text, automatic).await;
    let text = enriched.as_str();
    let steer = matches!(delivery, Delivery::Steer);
    let route = match st.state.runtime.get() {
        Some(runtime) => route_write(runtime, name, WriteRoute::Input, st.write_gate_wait).await,
        None => Write::Unowned,
    };
    let answer = match route {
        Write::Rust(held, target) if is_codex_clear(&target.provider, text) => {
            let result = super::codex::clear(&target, text, Some(st.term.clone())).await;
            drop(held);
            result
        }
        Write::Rust(held, target) if is_antigravity_headless_clear(&target.provider, target.terminal, text) => {
            let sent = clear_antigravity_headless_sent(st, name, &target, text).await;
            drop(held);
            antigravity_clear_answer(&sent)
        }
        // O /compact do Codex é do motor, como no handler.
        Write::Rust(held, target) if is_codex_compact(&target.provider, text) => {
            let result = super::codex::compact(st, name, &target, text).await;
            drop(held);
            result
        }
        Write::Rust(held, target) if super::codex::is_slash_control(&target.provider, text) => {
            let sent = super::codex::slash_sent(&target, text).await;
            drop(held);
            super::codex::slash_answer(&sent)
        }
        Write::Rust(held, target) => {
            let conversation = conversation_route(matches!(delivery, Delivery::Conversation { .. }), &target, text);
            let count = InputCount::new(MessageContext::current(), &target, steer);
            let (result, entry) = send_with_entry(st, name, &target, text, steer, conversation, None, id.is_some(), count, id).await;
            drop(held);
            if result.0.is_success() && let Some(commit) = rules_commit { commit.confirm(); }
            let entry = (result.0.is_success() && queued(text)).then_some(entry);
            return (result, entry);
        }
        Write::Busy => (StatusCode::CONFLICT, busy_body()),
        Write::Opening(key) => queue_opening(st, name, &key, text, steer).await,
        Write::Asleep(key) => {
            let out = queue_while_asleep_entry(st, name, &key, text, steer, id).await;
            if out.0.0.is_success() && let Some(commit) = rules_commit { commit.confirm(); }
            return out;
        }
        Write::Unowned => super::unowned::input_answer(send_unowned(st, name, text, steer).await),
        Write::Failed(error) => (super::failed_status(&error), detail_body(&error.code, &error.message, json!({}))),
    };
    if answer.0.is_success() && let Some(commit) = rules_commit { commit.confirm(); }
    (answer, None)
}

/// Corpo do `BroadcastBody` do FastAPI (estrito): `names` não vazio de textos e `text`.
fn parse_broadcast(bytes: &Bytes) -> Option<(Vec<String>, String)> {
    let object = serde_json::from_slice::<Value>(bytes).ok()?;
    let object = object.as_object()?;
    if object.keys().any(|k| k != "names" && k != "text") { return None; }
    let names: Vec<String> = object.get("names")?.as_array()?.iter().map(|n| n.as_str().map(str::to_owned)).collect::<Option<_>>()?;
    let text = object.get("text")?.as_str()?.to_owned();
    (!names.is_empty()).then_some((names, text))
}

/// `POST /api/broadcast` do dono, um nome por vez e na ordem pedida: o alvo com entrada no Rust (ou que dá
/// para adotar) recebe pela entrega do `/input`; o resto pelo envio a sessão sem dono (`unowned`). Falha
/// de um nome nunca para os outros.
pub async fn broadcast(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (fwd, owner) = match crate::routes::gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if !owner { return pass(&st, req, &fwd).await; }
    let message = MessageContext::request(&st, &req, owner);
    let runtime = st.state.runtime.get().cloned();
    let (parts, body) = req.into_parts();
    let Ok(bytes) = to_bytes(body, super::BODY_LIMIT).await else { return super::too_large(&parts.headers) };
    let normalized = scrub_lone_surrogates(&bytes);
    let Some((names, text)) = parse_broadcast(&Bytes::copy_from_slice(&normalized)).filter(|_| json_content_type(&parts.headers)) else {
        return super::detail(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "corpo da mensagem inválido", json!({}));
    };
    if text.trim_start().starts_with('/') {
        return super::detail(StatusCode::BAD_REQUEST, "erro_broadcast_slash", "broadcast não suporta slash-commands: envie por sessão", json!({}));
    }
    let mut ours = std::collections::BTreeSet::new();
    // Codex com terminal do Rust que não deu para adotar: o código é daqui e o nome nunca vai ao Python.
    let mut refused = serde_json::Map::new();
    for name in &names {
        let Some(runtime) = &runtime else { break };
        if runtime.has_entry(None, name).await { ours.insert(name.clone()); continue; }
        match runtime.adopt_now(name).await {
            Some(Ok(())) => { ours.insert(name.clone()); }
            // Conversa ainda abrindo ou sessão adormecida: a entrega do `/input` guarda o texto na fila dela.
            Some(Err(error)) if error.code == crate::runtime::codex_relaunch::STARTING || error.code == crate::runtime::gateway::ASLEEP_WAKING || error.code == "other_terminal_starting" => { ours.insert(name.clone()); }
            Some(Err(error)) => {
                let detail = detail_body(&error.code, &error.message, json!({}))["detail"].clone();
                refused.insert(name.clone(), json!({"ok": false, "error": detail, "delivered": false}));
            }
            None => {}
        }
    }
    // Resposta sem corpo legível nunca vira `error: null`: o envio pode ter falhado sem dizer por quê.
    let unreadable = || json!({"ok": false, "delivered": false, "error": detail_body("broadcast_reply_unreadable",
        "A resposta do envio veio ilegível; confira a sessão antes de reenviar.", json!({}))["detail"].clone()});
    let mut results = serde_json::Map::new();
    for name in &names {
        let result = if let Some(refusal) = refused.get(name) { refusal.clone() } else if ours.contains(name) {
            match message.scope(deliver_reply(&st, name, &text)).await {
                (status, reply) if status.is_success() => reply,
                (_, reply) => match reply.get("detail").filter(|detail| !detail.is_null()) {
                    Some(detail) => json!({"ok": false, "error": detail, "delivered": false}),
                    None => unreadable(),
                },
            }
        } else {
            // A mesma porta do `/input`: no meio de uma troca de agente o nome recusa, nada é digitado.
            let open = match &runtime {
                Some(runtime) => runtime.ingress().enter(name, st.write_gate_wait).await.map(drop).is_ok(),
                None => true,
            };
            if open { super::unowned::broadcast_result(message.scope(send_unowned(&st, name, &text, false)).await) }
            else { json!({"ok": false, "error": busy_body()["detail"].clone(), "delivered": false}) }
        };
        results.insert(name.clone(), result);
    }
    let mut response = json_response(StatusCode::OK, json!({"results": results}));
    crate::routes::cors(&parts.headers, response.headers_mut());
    response
}

/// A fila da TUI já aceitou o texto mesmo quando não confirma que o promoveu ao turno.
fn steer_result(st: &AppState, message: MessageContext, provider: &str, terminal: bool, with_text: bool,
    sent: (StatusCode, Value)) -> (StatusCode, Value) {
    if !with_text { return sent; }
    message.on_success(st, provider, terminal, true, sent.0);
    if terminal && tui_queue(provider, terminal) && sent.0.is_success() && sent.1["delivered"] != true {
        sem_turno(MSG_STEER_UNKNOWN)
    } else { sent }
}

pub async fn steer(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, bytes) = match admit(&st, peer, req, WriteRoute::Steer).await {
        Ok(admitted) => admitted,
        Err(response) => return response,
    };
    // Sem corpo = promover a fila; com corpo, o `InputBody` estrito do FastAPI.
    let body = if bytes.is_empty() { Some(None) } else { parse_body(&bytes).map(|(text, _)| Some(text)) };
    let Some(text) = body.filter(|_| bytes.is_empty() || json_content_type(ctx.headers())) else { return invalid_body(ctx.headers()) };
    let (operation_id, sent_at) = (random_hex(16), crate::state::monitor::wall_now());
    if let Some(text) = text.as_deref().filter(|text| super::codex::is_slash_control(&ctx.target.provider, text)) {
        let sent = super::codex::slash_sent(&ctx.target, text).await;
        return answer(&ctx, super::codex::slash_answer(&sent));
    }
    let result = match &ctx.target.handle {
        crate::runtime::gateway::EntryHandle::Terminal { handle, .. } => {
            // Só o Kimi promove com texto; no Claude com terminal o corpo é ignorado. Com mensagem esperando no
            // Hangar, ela é orientada (a primeira); sem nenhuma, promove a fila do Claude Code.
            let control = handle.control(operation_id, "steer_first".into(), json!({})).await;
            match steer_first_answer(&control) {
                Some(answered) => answered,
                None => match steer_terminal_control(&control) {
                    Err(refused) => refused,
                    Ok(promoted) => steer_terminal_done(promoted, &handle.confirm().await),
                },
            }
        }
        // O Ctrl+S do Kimi e o Alt+M do Antigravity não levam texto: a mensagem é digitada na fila da TUI e então
        // orientada, como no Direto.
        crate::runtime::gateway::EntryHandle::OtherTerminal { .. } if text.is_some() && tui_queue(&ctx.target.provider, true) => {
            let count = InputCount::new(ctx.message, &ctx.target, true);
            let (sent, _) = send_with_entry(&ctx.st, &ctx.name, &ctx.target, text.as_deref().unwrap_or_default(), true, false, None, false, count, None).await;
            steer_result(&st, MessageContext::default(), &ctx.target.provider, ctx.target.terminal, true, sent)
        }
        headless => {
            let (kind, payload) = match &text {
                // `now`: o botão corta o turno do Claude; o Codex ignora.
                Some(text) => (OperationKind::Steer, json!({"text": text, "turn_id": null, "now": true})),
                None => (OperationKind::SteerQueue, json!({"entry_id": null, "now": true})),
            };
            let codex = ctx.target.provider == "codex";
            // No Codex o Steer com texto vai direto ao turno. Claude e Antigravity o gravam na fila.
            let mut count = InputCount::new(ctx.message, &ctx.target, true);
            if !codex && !ctx.target.terminal && let Some(text) = text.as_deref() {
                count.observe(&st, &operation_id, text);
            }
            let sent = headless.command(RuntimeCommand { operation_id, kind, payload }).await;
            let result = steer_headless(text.is_some(), codex, &sent);
            if codex && result.0 != StatusCode::OK { super::codex::log_outcome(&ctx.name, "steer", &sent, "orientação do Codex não aceita; a rota responde 409 erro_codex_controle"); }
            let message = if count.queued.is_some() { MessageContext::default() } else { count.message };
            steer_result(&st, message, &ctx.target.provider, ctx.target.terminal, text.is_some(), result)
        }
    };
    // O Claude com terminal ignora o texto.
    let typed = text.as_deref().filter(|_| !matches!(ctx.target.handle, crate::runtime::gateway::EntryHandle::Terminal { .. }));
    if ctx.owner && result.0.is_success() && let Some(text) = typed { owner_wrote(&st, &ctx.name, text, sent_at).await; }
    answer(&ctx, result)
}

#[cfg(test)]
mod broadcast_tests {
    use super::*;

    #[test]
    fn message_source_input_persisted_before_projection_error_counts_once() {
        use hangar_telemetry::events::{Event, MessageSource};

        use crate::runtime::protocol::ClockSample;
        use crate::runtime::queue::{Action, State, Status, open_observed_store};

        let home = tempfile::tempdir().unwrap();
        let mut st = crate::telemetry_hooks::test_state(home.path(), false);
        let now = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let fixed = hangar_telemetry::Telemetry::for_test(&home.path().join("counts"), Arc::new(move || now));
        fixed.set_consent(true).unwrap();
        Arc::get_mut(&mut st).unwrap().telemetry = Some(Arc::new(fixed));
        let telemetry = st.counting().unwrap();
        let message = MessageContext::authorized(&st, MessageSource::Agent);
        let dir = home.path().join("queue");
        let mut store = open_observed_store(&home.path().join("state"), &dir, State::new("key", 1, "session", vec![])).unwrap();
        let clock = ClockSample { monotonic_s: 1., epoch_s: 1. };
        let error = (StatusCode::BAD_REQUEST, detail_body("erro_envio_falhou", "x", json!({})));
        let text = "[de: par] segredo";
        let [invalid, fresh, other_id, batch_id] = std::array::from_fn(|_| random_hex(16));
        let count = |id: &str, provider, terminal| {
            let mut count = InputCount::request(message, provider, terminal, false, text);
            count.observe(&st, id, text);
            count
        };
        let append = |id: &str| Action::Append {
            text: text.into(), delivered: false, ts: None, pre_transcript: false, entry_id: Some(id.into()),
        };
        let rejected = count(&invalid, "claude", true);
        assert!(store.exec_held(2, "wrong-generation", clock, append(&invalid), true).is_err());
        rejected.finish(&st, &error);
        drop(rejected);
        assert!(InputReceipt::get(&invalid).is_none());
        assert!(crate::telemetry_hooks::counted(telemetry, Event::MessageSent, "sent_by").is_empty());

        let accepted = count(&fresh, "claude", true);
        store.exec(1, "prepare", clock, Action::Prepare {
            id: fresh.clone(), payload: json!({"kind":"input"}), entry_id: Some(fresh.clone()),
        }).unwrap();
        store.exec_held(1, "append", clock, append(&fresh), true).unwrap();
        let projection = dir.join("session.jsonl");
        std::fs::remove_file(&projection).unwrap();
        std::fs::create_dir(&projection).unwrap();
        let finish = || Action::Finish { id: fresh.clone(), status: Status::Deferred, result: json!({}) };
        assert!(store.exec(1, "finish", clock, finish()).is_err());
        assert_eq!(store.state().rows[0]["id"], fresh);
        accepted.finish(&st, &error);
        drop(accepted);
        assert_eq!(crate::telemetry_hooks::counted(telemetry, Event::MessageSent, "sent_by"), [("agent".into(), 1)]);

        let other = count(&other_id, "kimi", true);
        assert!(store.exec(1, "other-input", clock, append(&other_id)).is_err());
        other.finish(&st, &error);
        let batch = count(&batch_id, "codex", false);
        let actor = InputReceipt::get(&batch_id).unwrap();
        drop(batch);
        let conversation = || Action::AppendConversation { text: text.into(), pre_transcript: false, entry_id: Some(batch_id.clone()) };
        assert!(store.exec_batch(1, clock, vec![("row".into(), conversation()), (String::new(), Action::Load)]).is_err());
        assert!(!actor.accepted());
        assert!(store.exec_batch(1, clock, vec![("row".into(), conversation()), ("prep".into(), Action::Prepare {
            id: batch_id.clone(), payload: json!({"kind":"input"}), entry_id: Some(batch_id.clone()),
        })]).is_err());
        assert!(actor.accepted());
        drop(actor);
        assert!(InputReceipt::get(&batch_id).is_none());
        std::fs::remove_dir(&projection).unwrap();
        store.exec(1, "finish", clock, finish()).unwrap();
        let replay = count(&fresh, "claude", true);
        store.exec(1, "append", clock, append(&fresh)).unwrap();
        replay.finish(&st, &(StatusCode::OK, json!({})));
        let mut accepted = crate::telemetry_hooks::counted(telemetry, Event::MessageSent, "provider");
        accepted.sort();
        assert_eq!(accepted, [("claude".into(), 1), ("codex".into(), 1), ("kimi".into(), 1)]);
        assert_eq!(crate::telemetry_hooks::counted(telemetry, Event::SendFailed, "code"), [("erro_envio_falhou".into(), 1)]);
    }

    #[test]
    fn message_source_input_clear_is_not_a_message_but_paths_and_prompts_are() {
        use hangar_telemetry::events::MessageSource;

        let home = tempfile::tempdir().unwrap();
        let st = crate::telemetry_hooks::test_state(home.path(), true);
        let message = MessageContext::authorized(&st, MessageSource::Person);
        for (provider, terminal) in [("claude", true), ("antigravity", true), ("claude", false)] {
            for text in [" /clear ", "/clear motivo", "/clear/arquivo", "/clearance", "/review", "use /clear"] {
                let mut count = InputCount::request(message, provider, terminal, false, text);
                count.observe(&st, &random_hex(16), text);
                assert_eq!(count.message.enabled(), !matches!(text, " /clear " | "/clear motivo"), "{provider}: {text}");
            }
        }
    }

    #[test]
    fn message_source_input_unowned_codex_skips_controls_not_paths() {
        for control in ["  /clear ", "/compact contexto", "/goal", "/plan", "/pwd", "/cwd"] {
            assert!(!unowned_message(StatusCode::OK, control), "{control}");
        }
        assert!(unowned_message(StatusCode::OK, "/home/a/arquivo"));
        assert!(!unowned_message(StatusCode::CONFLICT, "texto"));
    }

    #[test]
    fn message_source_input_steer_counts_before_tui_conflict_but_never_promotion() {
        let home = tempfile::tempdir().unwrap();
        let st = crate::telemetry_hooks::test_state(home.path(), true);
        let message = MessageContext::authorized(&st, hangar_telemetry::events::MessageSource::Person);
        for provider in ["kimi", "antigravity"] {
            let queued = (StatusCode::OK, json!({"delivered":false}));
            assert_eq!(steer_result(&st, message, provider, true, true, queued).0, StatusCode::CONFLICT);
        }
        let promoted = (StatusCode::OK, json!({"confirmed":1}));
        assert_eq!(steer_result(&st, message, "codex", false, false, promoted).0, StatusCode::OK);
        let rejected = (StatusCode::CONFLICT, json!({}));
        assert_eq!(steer_result(&st, message, "claude", false, true, rejected).0, StatusCode::CONFLICT);
        let mut accepted = crate::telemetry_hooks::counted(st.counting().unwrap(), hangar_telemetry::events::Event::MessageSent, "provider");
        accepted.sort();
        assert_eq!(accepted, [("antigravity".to_owned(), 1), ("kimi".to_owned(), 1)]);
    }

    #[test]
    fn message_source_input_counts_identical_messages_and_queued_accepts_only() {
        let home = tempfile::tempdir().unwrap();
        let st = crate::telemetry_hooks::test_state(home.path(), true);
        let telemetry = st.counting().unwrap();
        let req = Request::builder().header("X-Hangar-Message-Source", "person").body(axum::body::Body::empty()).unwrap();
        let message = MessageContext::request(&st, &req, true);
        let text = "[de: outra] copiado";
        for status in [StatusCode::OK, StatusCode::BAD_REQUEST, StatusCode::OK] {
            count_input(Some(telemetry), message, "kimi", true, text, true, &(status, json!({"delivered":false})));
        }
        let counters = telemetry.counters();
        let sent = counters.iter().find(|c| c.event == "message_sent").unwrap();
        assert_eq!(sent.count, 2);
        assert_eq!(sent.dims["sent_by"], "person");
        assert_eq!(sent.dims["origin"], "session");
    }

    #[test]
    fn message_source_input_failure_requires_eligible_source_and_original_consent() {
        use hangar_telemetry::events::Event;
        let home = tempfile::tempdir().unwrap();
        let st = crate::telemetry_hooks::test_state(home.path(), true);
        let telemetry = st.counting().unwrap();
        let request = |source: &str| {
            let req = Request::builder().header("X-Hangar-Message-Source", source).body(axum::body::Body::empty()).unwrap();
            MessageContext::request(&st, &req, true)
        };
        let refused = (StatusCode::BAD_REQUEST, detail_body("erro_envio_falhou", "x", json!({})));
        let fail = |message| count_input(Some(telemetry), message, "codex", true, "oi", false, &refused);
        let previous = request("person");
        assert!(telemetry.set_consent(false).unwrap().is_none());
        let disabled = request("person");
        assert!(telemetry.set_consent(true).unwrap().is_none());
        fail(previous);
        fail(disabled);
        fail(request("excluded"));
        fail(request("person"));
        assert_eq!(crate::telemetry_hooks::counted(telemetry, Event::SendFailed, "code"),
            [("erro_envio_falhou".to_owned(), 1)]);
    }

    #[test]
    fn telemetry_input_counts_the_owner_only_and_never_the_text() {
        use hangar_telemetry::events::Event;
        let home = tempfile::tempdir().unwrap();
        let st = crate::telemetry_hooks::test_state(home.path(), true);
        let telemetry = st.counting().unwrap();
        let ok = (StatusCode::OK, json!({"ok": true}));
        let req = Request::builder().header("X-Hangar-Message-Source", "person").body(axum::body::Body::empty()).unwrap();
        let message = MessageContext::request(&st, &req, true);
        count_input(Some(telemetry), message, "claude", true, "oi, segredo", false, &ok);
        count_input(Some(telemetry), message, "claude", true, "[grupo: par-1] terminei", false, &ok);
        count_input(Some(telemetry), message, "codex", false, "  [de: outra] olha", true, &ok);
        // O convidado chega sem o motor: o `input` só o passa com o dono.
        count_input(None, MessageContext::default(), "claude", true, "do convidado", false, &ok);
        let refused = (StatusCode::BAD_REQUEST, detail_body("erro_envio_falhou", "x", json!({})));
        count_input(Some(telemetry), message, "claude", true, "oi", false, &refused);
        count_input(Some(telemetry), message, "claude", true, "oi", false, &(StatusCode::CONFLICT, detail_body("Erro Livre", "x", json!({}))));
        assert_eq!(crate::telemetry_hooks::counted(telemetry, Event::MessageSent, "origin"),
            [("person".to_owned(), 1), ("session".to_owned(), 1), ("session".to_owned(), 1)]);
        let sent: u64 = telemetry.counters().iter().filter(|c| c.event == "message_sent").map(|c| c.count).sum();
        assert_eq!(sent, 3);
        let mut failed = crate::telemetry_hooks::counted(telemetry, Event::SendFailed, "code");
        failed.sort();
        assert_eq!(failed, [("erro_envio_falhou".to_owned(), 1), ("other".to_owned(), 1)]);
        assert!(telemetry.counters().iter().all(|c| c.dims.values().all(|v| !v.contains("segredo") && !v.contains("par-1"))));
    }

    #[test]
    fn telemetry_guest_requests_are_not_the_owner() {
        let plain = || axum::http::Request::builder().uri("/api/sessions/s/input").body(axum::body::Body::empty()).unwrap();
        assert!(!crate::telemetry_routes::guest(&plain()));
        let mut port = plain();
        port.extensions_mut().insert(ConnectInfo(crate::share::gate::GuestConn { peer: "127.0.0.1:1".parse().unwrap(), local: None }));
        assert!(crate::telemetry_routes::guest(&port), "porta 8766");
        let mut signed = plain();
        signed.headers_mut().insert("x-hangar-guest", "1".parse().unwrap());
        assert!(crate::telemetry_routes::guest(&signed));
    }

    #[test]
    fn mcp_input_is_the_owner_for_auto_continue_but_not_counted() {
        let plain = || axum::http::Request::builder().uri("/api/sessions/s/input").body(axum::body::Body::empty()).unwrap();
        assert_eq!(writer(&plain()), (true, true));
        let mut mcp = plain();
        mcp.extensions_mut().insert(crate::telemetry_hooks::NoTelemetry);
        assert_eq!(writer(&mcp), (true, false));
        let mut guest = plain();
        guest.headers_mut().insert("x-hangar-guest", "1".parse().unwrap());
        assert_eq!(writer(&guest), (false, false));
    }

    #[test]
    fn direct_delivery_reports_when_the_claude_terminal_accepted_the_message() {
        let queued = Sent::Done { delivered: false, native: false, entry: true };
        for (disposition, payload, delivered, steered) in [
            (Disposition::Accepted, json!({"drained": 1, "steered": false}), true, false),
            (Disposition::Accepted, json!({"drained": 1, "steered": false, "code": "queue_steer_hint_missing"}), true, false),
            (Disposition::Accepted, json!({"drained": 1, "steered": true}), true, true),
            (Disposition::Accepted, json!({"drained": 0, "steered": false}), false, false),
            (Disposition::Unknown, json!({"code": "queue_steer_uncertain", "drained": 1}), true, false),
            (Disposition::Unknown, json!({"code": "queue_steer_uncertain"}), false, false),
        ] {
            let result = Ok(RuntimeReply {
                operation_id: "steer".into(),
                disposition,
                payload,
            });
            let (status, body) = terminal_input_answer(&queued, &result);
            assert_eq!(status, StatusCode::OK);
            assert_eq!(body["delivered"], delivered);
            assert_eq!(body["steered"], steered);
        }
    }

    #[test]
    fn agy_and_kimi_tuis_with_their_own_queue_steer_the_typed_message() {
        assert!(tui_queue("kimi", true));
        assert!(tui_queue("antigravity", true), "Alt+M da fila do agy com terminal");
        assert!(!tui_queue("antigravity", false), "sem terminal o agy orienta pelo ACP");
        assert!(!tui_queue("pi", true) && !tui_queue("claude", true) && !tui_queue("codex", true));
    }

    #[test]
    fn kimi_steer_counts_when_its_tui_queue_was_promoted() {
        let reply = |payload: Value| Ok(RuntimeReply { operation_id: "s".into(), disposition: Disposition::Accepted, payload });
        assert!(was_steered("op", true, &reply(json!({"ok": true, "steered": true}))));
        assert!(!was_steered("op", true, &reply(json!({"ok": true, "steered": false, "sem_fila": true}))));
        assert!(!was_steered("op", false, &reply(json!({"ok": true, "steered": true}))), "fora do Kimi vale a lista de ids");
        assert!(was_steered("op", false, &reply(json!({"ids": ["op"]}))));
    }

    #[test]
    fn jev_direct_on_kimi_without_the_steer_is_a_queued_message() {
        assert_eq!(timing_outcome(true, true, &json!({"delivered": true, "steered": false}), "direct"), "queue");
        assert_eq!(timing_outcome(true, true, &json!({"delivered": true, "steered": true}), "direct"), "direct");
        assert_eq!(timing_outcome(true, false, &json!({"delivered": true, "steered": false}), "direct"), "direct");
        assert_eq!(timing_outcome(true, true, &json!({"delivered": false}), "direct"), "refused");
        assert_eq!(timing_outcome(true, true, &json!({"delivered": false, "waiting": true}), "direct"), "queue", "Ctrl+S sem confirmação");
        assert_eq!(timing_outcome(false, true, &json!({"delivered": true}), "queue"), "queue", "na fila da TUI, não no turno");
        assert_eq!(timing_outcome(false, false, &json!({"delivered": true}), "queue"), "delivered");
    }

    #[test]
    fn kimi_steers_the_message_already_typed_in_its_own_queue() {
        let params = |kimi| Params { text: "oi", steer: true, terminal: true, codex: false, kimi };
        let typed = Sent::Done { delivered: true, native: false, entry: true };
        assert!(wants_steer_queue(&params(true), &typed));
        assert!(!wants_steer_queue(&params(false), &typed));
        let waiting = Sent::Done { delivered: false, native: false, entry: true };
        assert!(wants_steer_queue(&params(false), &waiting));
        let unasked = Params { steer: false, ..params(true) };
        assert!(!wants_steer_queue(&unasked, &typed));
    }

    #[test]
    fn automatic_delivery_requires_bounded_context_and_cannot_override_explicit_steering() {
        let b = |s: &str| Bytes::copy_from_slice(s.as_bytes());
        assert_eq!(parse_input(&b(r#"{"text":"oi","jev_task":"Criar a tela","jev_message":"Use azul"}"#)),
            Some(InputBody { text: "oi".into(), steer: false, task: Some(("Criar a tela".into(), "Use azul".into())), conversation: false }));
        for refused in [r#"{"text":"oi","jev_task":"Criar a tela"}"#,
            r#"{"text":"oi","jev_message":"Use azul"}"#,
            r#"{"text":"oi","steer":true,"jev_task":"t","jev_message":"m"}"#,
            r#"{"text":"oi","jev_task":true,"jev_message":"m"}"#] {
            assert!(parse_input(&b(refused)).is_none());
        }
        assert!(parse_input(&b(&json!({"text":"oi","jev_task":"t","jev_message":"á".repeat(2001)}).to_string())).is_none());
        assert!(parse_input(&b(&json!({"text":"oi","jev_task":"á".repeat(1001),"jev_message":"m"}).to_string())).is_none());
        assert!(parse_body(&b(r#"{"text":"oi","jev_task":"t","jev_message":"m"}"#)).is_none(), "Orientar explícito não aceita contexto automático");
    }

    #[test]
    fn conversation_delivery_is_its_own_choice() {
        let b = |s: &str| Bytes::copy_from_slice(s.as_bytes());
        assert_eq!(parse_input(&b(r#"{"text":"oi","delivery":"conversation"}"#)),
            Some(InputBody { text: "oi".into(), steer: false, task: None, conversation: true }));
        assert_eq!(parse_input(&b(r#"{"text":"oi","steer":false,"delivery":"conversation"}"#)).map(|body| body.conversation), Some(true));
        // Com `steer:true` o Claude com terminal cortaria o turno; com o Jev seriam duas decisões para a mesma mensagem.
        for refused in [r#"{"text":"oi","steer":true,"delivery":"conversation"}"#,
            r#"{"text":"oi","delivery":"conversation","jev_task":"t","jev_message":"m"}"#,
            r#"{"text":"oi","delivery":"queue"}"#,
            r#"{"text":"oi","delivery":true}"#,
            r#"{"text":"oi","delivery":null}"#] {
            assert!(parse_input(&b(refused)).is_none(), "{refused}");
        }
        assert!(parse_body(&b(r#"{"text":"oi","delivery":"conversation"}"#)).is_none(), "/steer não leva modo de entrega");
    }

    #[test]
    fn conversation_is_gentle_only_where_the_turn_belongs_to_the_process() {
        // Sem terminal (Claude, Codex e OpenCode) e Codex com terminal: entrega sem corte.
        assert!(gentle_surface(true, "claude"));
        assert!(gentle_surface(true, "codex"));
        assert!(gentle_surface(true, "opencode"));
        // Claude com terminal, Pi, omp, Kimi, Antigravity e OpenCode sem o dono do turno: o pedido vira a fila comum.
        assert!(!gentle_surface(false, "claude"));
        for other in ["pi", "omp", "kimi", "antigravity", "opencode"] { assert!(!gentle_surface(false, other), "{other}"); }
    }

    #[test]
    fn broadcast_body_is_as_strict_as_the_fastapi_model() {
        let b = |s: &'static str| Bytes::from_static(s.as_bytes());
        assert_eq!(parse_broadcast(&b(r#"{"names":["a","b"],"text":"oi"}"#)), Some((vec!["a".into(), "b".into()], "oi".into())));
        for refused in [r#"{"names":[],"text":"oi"}"#, r#"{"names":["a"],"text":"oi","x":1}"#, r#"{"names":["a",1],"text":"oi"}"#,
            r#"{"names":"a","text":"oi"}"#, r#"{"names":["a"]}"#, "[]", "oi"] {
            assert_eq!(parse_broadcast(&b(refused)), None, "{refused}");
        }
    }

    #[test]
    fn cut_emoji_is_replaced_and_the_text_still_goes() {
        let b = |s: &'static str| Bytes::from_static(s.as_bytes());
        assert_eq!(parse_body(&b(r#"{"text":"oi \ud83d"}"#)), Some(("oi \u{FFFD}".into(), false)));
        // Par completo escapado (alto + baixo) continua sendo o emoji.
        let pair = format!("{{\"text\":\"{}udc00 e {}ud83d{}ude00 e {}{}ud83d\"}}", '\\', '\\', '\\', '\\', '\\');
        assert_eq!(parse_body(&Bytes::from(pair)), Some(("\u{FFFD} e \u{1F600} e \\ud83d".into(), false)));
        assert!(crate::session_write::table::body_ok(crate::session_write::table::WriteRoute::Steer, &b(r#"{"text":"\ud83d"}"#)));
    }

    #[test]
    fn machine_move_envelope_goes_with_the_first_message_of_every_provider() {
        use hangar_conversation_transfer::{MACHINE_MOVE_LIFE, Store, TransferPhase, TransferRecord};

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let store = Store::new(home.join(".hangar/conversation-transfers"));
        let note = "<hangar-handoff-context kind=\"machine_move\" move_id=\"m\">\nVeio de outra máquina\n</hangar-handoff-context>";
        for (index, provider) in ["claude", "codex", "pi", "omp", "kimi", "antigravity"].into_iter().enumerate() {
            let id = format!("{:08}-1111-4111-8111-111111111111", index + 1);
            let (name, key) = (format!("sess-{provider}"), format!("key-{provider}"));
            store.save(&TransferRecord {
                id: id.clone(),
                name: name.clone(),
                source_life: format!("{MACHINE_MOVE_LIFE}{id}"),
                phase: TransferPhase::Complete,
                source: None,
                origin_meta: json!({"provider": provider, "key": key}),
                destination_meta: Some(json!({"provider": provider, "key": key})),
                boundary: None,
                error_code: None,
                inline_pending: Some(note.into()),
            }).unwrap();
            let (first, claim) = prepare_inline_delivery(home, &name, provider, &key, "Continue");
            assert_eq!(first, format!("{note}\n\nContinue"), "{provider}");
            assert!(claim.is_some(), "{provider}");
            assert_eq!(prepare_inline_delivery(home, &name, provider, &key, "Outra").0, "Outra", "{provider}: uma vez só");
        }
    }

    #[tokio::test]
    async fn a_session_without_dossier_skips_the_index_until_this_process_writes_a_transfer() {
        use hangar_conversation_transfer::{MACHINE_MOVE_LIFE, Store, TransferPhase, TransferRecord};

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let before = Store::generation();
        assert_eq!(prepare_inline_delivery_async(home, "sess-cache", "pi", "key-cache", "Oi").await.0, "Oi");
        assert!(known_without_inline(home, "sess-cache", "key-cache") || Store::generation() != before,
            "sem gravação no meio, a ausência fica guardada");
        let id = "55555555-5555-4555-8555-555555555555";
        let note = "<hangar-handoff-context kind=\"machine_move\" move_id=\"m\">\nVeio de outra máquina\n</hangar-handoff-context>";
        Store::new(home.join(".hangar/conversation-transfers")).save(&TransferRecord {
            id: id.into(),
            name: "sess-cache".into(),
            source_life: format!("{MACHINE_MOVE_LIFE}{id}"),
            phase: TransferPhase::Complete,
            source: None,
            origin_meta: json!({"provider": "pi", "key": "key-cache"}),
            destination_meta: Some(json!({"provider": "pi", "key": "key-cache"})),
            boundary: None,
            error_code: None,
            inline_pending: Some(note.into()),
        }).unwrap();
        assert!(!known_without_inline(home, "sess-cache", "key-cache"));
        let (text, action) = prepare_inline_delivery_async(home, "sess-cache", "pi", "key-cache", "Oi").await;
        assert_eq!(text, format!("{note}\n\nOi"));
        assert!(action.is_some());
    }

    #[test]
    fn inline_pending_is_consumed_once_skips_slash_commands_and_clears_on_slash_clear() {
        use hangar_conversation_transfer::{Store, TransferPhase, TransferRecord};

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let store = Store::new(home.join(".hangar/conversation-transfers"));
        let dossier = "<hangar-handoff-context transfer_id=\"11111111-1111-4111-8111-111111111111\">\nContexto\n</hangar-handoff-context>";

        let make_record = |id: &str, name: &str, provider: &str, key: &str| TransferRecord {
            id: id.into(),
            name: name.into(),
            source_life: format!("k:{key}"),
            phase: TransferPhase::Complete,
            source: None,
            origin_meta: json!({"provider": "claude", "key": key}),
            destination_meta: Some(json!({
                "provider": provider,
                "key": key,
                "lifecycle_id": format!("k:{key}")
            })),
            boundary: None,
            error_code: None,
            inline_pending: Some(dossier.into()),
        };

        // 1) Comando /model não prefixa nem consome inline_pending
        let id1 = "11111111-1111-4111-8111-111111111111";
        store.save(&make_record(id1, "sess-agy", "antigravity", "key1")).unwrap();
        let (out_cmd, claim_cmd) = prepare_inline_delivery(home, "sess-agy", "antigravity", "key1", "/model gemini-4-neon");
        assert_eq!(out_cmd, "/model gemini-4-neon");
        assert!(claim_cmd.is_none());
        assert!(store.load(id1).unwrap().unwrap().inline_pending.is_some());

        // 2) Primeira mensagem real consome inline_pending exatamente uma vez
        let (out_first, claim_first) = prepare_inline_delivery(home, "sess-agy", "antigravity", "key1", "Continue o passo 2");
        assert_eq!(out_first, format!("{dossier}\n\nContinue o passo 2"));
        let claim = claim_first.expect("primeira mensagem deve devolver claim");
        assert!(store.load(id1).unwrap().unwrap().inline_pending.is_none());

        // 3) Segunda mensagem não recebe o dossiê de novo
        let (out_second, claim_second) = prepare_inline_delivery(home, "sess-agy", "antigravity", "key1", "Outra mensagem");
        assert_eq!(out_second, "Outra mensagem");
        assert!(claim_second.is_none());

        // 4) Falha de entrega restaura inline_pending para a próxima tentativa
        finish_inline_delivery(home, Some(claim), false, false);
        assert_eq!(store.load(id1).unwrap().unwrap().inline_pending.as_deref(), Some(dossier));

        // 5) /clear só descarta inline_pending após sucesso (recusa mantém o dossiê)
        let id2 = "22222222-2222-4222-8222-222222222222";
        store.save(&make_record(id2, "sess-kimi", "kimi", "key2")).unwrap();
        let (out_clear, action_clear) = prepare_inline_delivery(home, "sess-kimi", "kimi", "key2", "/clear");
        assert_eq!(out_clear, "/clear");
        // Ainda não pode ter apagado antes da resposta do ator
        assert_eq!(
            store.load(id2).unwrap().unwrap().inline_pending.as_deref(),
            Some(dossier),
            "/clear não pode limpar inline_pending antes de confirmar sucesso"
        );
        // Recusa do /clear preserva o dossiê
        finish_inline_delivery(home, action_clear.clone(), false, false);
        assert_eq!(
            store.load(id2).unwrap().unwrap().inline_pending.as_deref(),
            Some(dossier),
            "/clear recusado deve preservar inline_pending"
        );
        // Sucesso do /clear limpa o dossiê
        finish_inline_delivery(home, action_clear, true, false);
        assert!(
            store.load(id2).unwrap().unwrap().inline_pending.is_none(),
            "/clear aceito deve limpar inline_pending"
        );

        // 6) Falha incerta (Disposition::Unknown / REPLY_LOST) NUNCA restaura inline_pending
        let id3 = "33333333-3333-4333-8333-333333333333";
        store.save(&make_record(id3, "sess-unc", "antigravity", "key3")).unwrap();
        let (_, action_unc) = prepare_inline_delivery(home, "sess-unc", "antigravity", "key3", "Prompt incerto");
        assert!(store.load(id3).unwrap().unwrap().inline_pending.is_none());
        let unknown_reply = Ok(RuntimeReply {
            operation_id: "op-u".into(),
            disposition: Disposition::Unknown,
            payload: json!({}),
        });
        assert!(unproven(&unknown_reply));
        finish_inline_delivery(home, action_unc, false, unproven(&unknown_reply));
        assert!(
            store.load(id3).unwrap().unwrap().inline_pending.is_none(),
            "falha incerta nunca pode restaurar/duplicar inline_pending"
        );
    }

    #[test]
    fn inline_pending_is_injected_into_first_non_command_waiting_row_in_queue() {
        use hangar_conversation_transfer::{Store, TransferPhase, TransferRecord};
        use crate::runtime::protocol::ClockSample;
        use crate::runtime::queue::{Action, State as QueueState, open_observed_store};

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let queue_dir = home.join(".claude/.hangar-queue");
        let transfer_store = Store::new(home.join(".hangar/conversation-transfers"));
        let dossier = "<hangar-handoff-context transfer_id=\"33333333-3333-4333-8333-333333333333\">\nDossiê fila\n</hangar-handoff-context>";

        // Caso A: /model seguido de mensagem real esperando na fila -> injeta só na mensagem real
        let id1 = "33333333-3333-4333-8333-333333333333";
        let key1 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        transfer_store
            .save(&TransferRecord {
                id: id1.into(),
                name: "sess-q1".into(),
                source_life: format!("k:{key1}"),
                phase: TransferPhase::Publishing,
                source: None,
                origin_meta: json!({"provider": "claude", "key": key1}),
                destination_meta: Some(json!({"provider": "antigravity", "key": key1, "lifecycle_id": format!("k:{key1}")})),
                boundary: None,
                error_code: None,
                inline_pending: Some(dossier.into()),
            })
            .unwrap();
        let (state_path, _) = crate::runtime::codex_terminal::queue_files(&queue_dir, key1);
        std::fs::create_dir_all(state_path.parent().unwrap()).unwrap();
        let clock = ClockSample { monotonic_s: 0.0, epoch_s: 1700000000.0 };
        {
            let mut q = open_observed_store(&state_path, &queue_dir, QueueState::new(key1, 1, "sess-q1", Vec::new())).unwrap();
            q.exec(1, "add-1", clock, Action::Append { text: "/model fast".into(), delivered: false, ts: Some(1700000000.0), pre_transcript: true, entry_id: Some("e1".into()) }).unwrap();
            q.exec(1, "add-2", clock, Action::Append { text: "Siga daqui".into(), delivered: false, ts: Some(1700000001.0), pre_transcript: true, entry_id: Some("e2".into()) }).unwrap();
        }
        assert!(crate::runtime::gateway::inject_inline_into_queue_file(&queue_dir, home, key1, id1, 1700000002.0).unwrap());
        let q = open_observed_store(&state_path, &queue_dir, QueueState::new(key1, 1, "sess-q1", Vec::new())).unwrap();
        assert_eq!(q.state().rows[0]["text"], "/model fast");
        assert_eq!(q.state().rows[1]["text"], format!("{dossier}\n\nSiga daqui"));
        assert!(transfer_store.load(id1).unwrap().unwrap().inline_pending.is_none());

        // Caso B: /clear esperando antes de qualquer mensagem -> descarta inline_pending sem alterar a fila
        let id2 = "44444444-4444-4444-8444-444444444444";
        let key2 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        transfer_store
            .save(&TransferRecord {
                id: id2.into(),
                name: "sess-q2".into(),
                source_life: format!("k:{key2}"),
                phase: TransferPhase::Publishing,
                source: None,
                origin_meta: json!({"provider": "claude", "key": key2}),
                destination_meta: Some(json!({"provider": "kimi", "key": key2, "lifecycle_id": format!("k:{key2}")})),
                boundary: None,
                error_code: None,
                inline_pending: Some(dossier.into()),
            })
            .unwrap();
        let (state_path2, _) = crate::runtime::codex_terminal::queue_files(&queue_dir, key2);
        {
            let mut q = open_observed_store(&state_path2, &queue_dir, QueueState::new(key2, 1, "sess-q2", Vec::new())).unwrap();
            q.exec(1, "add-c", clock, Action::Append { text: "/clear".into(), delivered: false, ts: Some(1700000000.0), pre_transcript: true, entry_id: Some("ec".into()) }).unwrap();
        }
        assert!(crate::runtime::gateway::inject_inline_into_queue_file(&queue_dir, home, key2, id2, 1700000002.0).unwrap());
        let q2 = open_observed_store(&state_path2, &queue_dir, QueueState::new(key2, 1, "sess-q2", Vec::new())).unwrap();
        assert_eq!(q2.state().rows[0]["text"], "/clear");
        assert!(transfer_store.load(id2).unwrap().unwrap().inline_pending.is_none());
    }

    #[test]
    fn dossier_stays_with_the_queued_row_when_the_drain_fails_after_the_append() {
        // A linha gravada antes da falha da drenagem já leva o dossiê: ele não volta ao registro.
        let rows = json!([{"id": "op-1", "text": "dossiê\n\noi", "delivered": false}]);
        assert!(entry_keeps_dossier(Some(&rows), "op-1"));
        // Linha que não chegou a ser gravada, ou desistida, não leva nada: o dossiê volta.
        assert!(!entry_keeps_dossier(Some(&json!([])), "op-1"));
        assert!(!entry_keeps_dossier(Some(&rows), "op-2"));
        let given_up = json!([{"id": "op-1", "delivered": true, "desistiu": true}]);
        assert!(!entry_keeps_dossier(Some(&given_up), "op-1"));
        // Fila ilegível não prova que a linha faltou.
        assert!(entry_keeps_dossier(None, "op-1"));

        // Recusa antes do ator não grava linha; `queue_io` da drenagem pode ter gravado.
        assert!(never_reached(&Err(RuntimeError::new("runtime_closed", "x"))));
        assert!(never_reached(&Err(RuntimeError::new("runtime_stopping", "x"))));
        assert!(!never_reached(&Err(RuntimeError::new("queue_io", "x"))));
        assert!(!never_reached(&Ok(RuntimeReply { operation_id: "op-1".into(), disposition: Disposition::Rejected, payload: json!({}) })));
    }

    #[test]
    fn a_dossier_left_by_an_earlier_visit_is_never_delivered_after_a_newer_transfer() {
        use hangar_conversation_transfer::{Store, TransferPhase, TransferRecord};

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let store = Store::new(home.join(".hangar/conversation-transfers"));
        let key = "cccccccccccccccccccccccccccccccc";
        let record = |id: &str, dossier: &str| TransferRecord {
            id: id.into(),
            name: "sess-volta".into(),
            source_life: format!("k:{key}"),
            phase: TransferPhase::Complete,
            source: None,
            origin_meta: json!({"provider": "claude", "key": key}),
            destination_meta: Some(json!({"provider": "kimi", "key": key, "lifecycle_id": format!("k:{key}")})),
            boundary: None,
            error_code: None,
            inline_pending: Some(dossier.into()),
        };
        // Primeira visita ao Kimi saiu sem mensagem comum; a segunda volta à mesma chave.
        let (old, new) = ("77777777-7777-4777-8777-777777777777", "88888888-8888-4888-8888-888888888888");
        store.save(&record(old, "dossiê antigo")).unwrap();
        store.save(&record(new, "dossiê novo")).unwrap();

        let (first, _) = prepare_inline_delivery(home, "sess-volta", "kimi", key, "Primeira");
        assert_eq!(first, "dossiê novo\n\nPrimeira");
        let (second, action) = prepare_inline_delivery(home, "sess-volta", "kimi", key, "Segunda");
        assert_eq!(second, "Segunda", "o dossiê da visita anterior não entra depois do atual");
        assert!(action.is_none());
    }

    #[test]
    fn headless_unknown_with_transport_lost_or_write_outcome_reconciles_without_steer_queue() {
        let params = |text: &'static str, steer: bool| Params {
            text,
            steer,
            terminal: false,
            codex: false,
            kimi: false,
        };
        let reply = |payload: Value| Ok(RuntimeReply {
            operation_id: "op-1".into(),
            disposition: Disposition::Unknown,
            payload,
        });

        // Queda do cano (`transport_lost: true` vindo do `uncertain_wire`): 200 incerto e sem disparar SteerQueue.
        for steer in [false, true] {
            let p = params("oi", steer);
            let (sent, diary) = classify(&p, &reply(json!({"error": "a conexão com o cano caiu", "transport_lost": true})));
            assert!(!wants_steer_queue(&p, &sent), "resultado incerto não pode disparar SteerQueue (steer={steer})");
            let (status, body) = input_answer(&sent, false);
            assert_eq!((status, body), (StatusCode::OK, json!({"ok": true, "delivered": false, "steered": false, "native": false})));
            assert_eq!(diary, Some(("runtime.send_uncertain", "transport_lost".into())));
        }

        // `WriteOutcome::Unknown` em mensagem já gravada na fila: reconcilia pelo transcript sem 400 espúrio.
        for steer in [false, true] {
            let p = params("oi", steer);
            let (sent, diary) = classify(&p, &reply(json!({"write_outcome": "unknown"})));
            assert!(!wants_steer_queue(&p, &sent), "write_outcome=unknown não pode disparar SteerQueue (steer={steer})");
            let (status, body) = input_answer(&sent, false);
            assert_eq!((status, body), (StatusCode::OK, json!({"ok": true, "delivered": false, "steered": false, "native": false})));
            assert_eq!(diary, Some(("runtime.send_uncertain", "headless_delivery_unknown".into())));
        }

        // `steer_attempted: true` com `Unknown` sem `transport_lost`/`write_outcome` (ex.: prazo 30 s ou
        // queda RPC no Codex durante inline steer) mantém 200 incerto sem 400 e sem `SteerQueue`.
        let p = params("oi", true);
        let (sent, diary) = classify(&p, &reply(json!({"error": "operação sem resposta", "steer_attempted": true})));
        assert!(!wants_steer_queue(&p, &sent), "inline steer Unknown não pode disparar SteerQueue");
        let (status, body) = input_answer(&sent, false);
        assert_eq!((status, body), (StatusCode::OK, json!({"ok": true, "delivered": false, "steered": false, "native": false})));
        assert_eq!(diary, Some(("runtime.send_uncertain", "headless_delivery_unknown".into())));

        // Comando de barra (sem linha na fila) com write_outcome=unknown ou transport_lost continua sendo falha 400.
        for payload in [json!({"write_outcome": "unknown"}), json!({"transport_lost": true})] {
            let (slash_sent, slash_diary) = classify(&params("/model opus", false), &reply(payload));
            assert_eq!(input_answer(&slash_sent, false).0, StatusCode::BAD_REQUEST);
            assert_eq!(slash_diary.as_ref().map(|(event, _)| *event), Some("runtime.send_failed"));
        }

        // Payload vazio (contrato congelado em input.json) segue 400.
        let (empty_sent, empty_diary) = classify(&params("oi", false), &reply(json!({})));
        assert_eq!(input_answer(&empty_sent, false).0, StatusCode::BAD_REQUEST);
        assert_eq!(empty_diary.as_ref().map(|(event, _)| *event), Some("runtime.send_failed"));
    }

    #[test]
    fn claude_reload_plugins_only_matches_headless_slash_without_args() {
        assert!(is_claude_reload_plugins("claude", false, "/reload-plugins"));
        assert!(is_claude_reload_plugins("claude", false, "  /reload-plugins  "));
        assert!(!is_claude_reload_plugins("claude", false, "/reload-plugins --force"));
        assert!(!is_claude_reload_plugins("claude", true, "/reload-plugins"));
        assert!(!is_claude_reload_plugins("codex", false, "/reload-plugins"));
    }

    #[test]
    fn antigravity_headless_clear_only_matches_headless_antigravity() {
        assert!(is_antigravity_headless_clear("antigravity", false, "/clear"));
        assert!(is_antigravity_headless_clear("antigravity", false, "  /clear  "));
        assert!(is_antigravity_headless_clear("antigravity", false, "/clear extra"));
        assert!(!is_antigravity_headless_clear("antigravity", true, "/clear"));
        assert!(!is_antigravity_headless_clear("codex", false, "/clear"));
        assert!(!is_antigravity_headless_clear("claude", false, "/clear"));
        assert!(!is_antigravity_headless_clear("antigravity", false, "/compact"));
    }

    /// O motor do Codex marca a queda no turno em voo, e a rota lê a marca como entrega incerta, sem 400.
    #[test]
    fn transport_lost_marks_unknown_replies_with_transport_lost_for_input_classify() {
        use crate::runtime::codex::Engine;
        use crate::runtime::protocol::{ClockSample, Effect};
        use std::collections::BTreeSet;
        let clock = ClockSample { monotonic_s: 10.0, epoch_s: 1.0 };
        let mut engine = Engine::new(
            json!({"name":"s","thread_id":"t","headless":true,"initialized":true,"ready":true,"cwd":"/w"}),
            1,
            clock,
        );
        engine.command(RuntimeCommand {
            operation_id: "op-codex-lost".into(),
            kind: OperationKind::Input,
            payload: json!({"text":"oi"}),
        }, clock).unwrap();
        let handed = BTreeSet::from(["op-codex-lost".to_owned()]);
        let effects = engine.transport_lost("queda de rede", &handed);
        let reply = effects.iter().find_map(|effect| match effect {
            Effect::Reply { operation_id, disposition, payload } if operation_id == "op-codex-lost" => {
                Some(RuntimeReply {
                    operation_id: operation_id.clone(),
                    disposition: *disposition,
                    payload: payload.clone(),
                })
            }
            _ => None,
        }).expect("transport_lost deve responder op-codex-lost");
        assert_eq!(reply.disposition, Disposition::Unknown);
        assert_eq!(reply.payload["transport_lost"], true, "codex::transport_lost deve marcar transport_lost=true: {}", reply.payload);

        let params = Params {
            text: "oi",
            steer: false,
            terminal: false,
            codex: true,
            kimi: false,
        };
        let (sent, diary) = classify(&params, &Ok(reply));
        let (status, body) = input_answer(&sent, false);
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({"ok": true, "delivered": false, "steered": false, "native": false}));
        assert_eq!(diary, Some(("runtime.send_uncertain", "transport_lost".into())));
    }
}
