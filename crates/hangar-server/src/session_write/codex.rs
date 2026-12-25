//! Rotas só do Codex (`/models`, `/model`, `/service-tier`, `/codex/mode`, `/limits`, `/question/skip`,
//! `/commands`, `/codex-permissions`) da sessão Codex do Rust, com o corpo e o código da rota
//! Python no modo `python` (`api.py`). Com terminal valem as mesmas rotas quando a tabela entrega o
//! modo ao Rust; lá `/codex-permissions` dirige o seletor da TUI (`permission_control::codex`). O que
//! não é sessão Codex do Rust é recusado antes da porta (`not_codex`): a lista de comandos do Claude
//! não pode esperar uma troca de agente.
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::{Map, Value, json};

use super::input::{MSG_CODEX_CONTROL, MSG_CONTROL_UNCONFIRMED, answer, codex_control, control_failed, json_content_type};
use super::{Ctx, Owner, Provider, WriteRoute, admit, decide, detail_body, enter_then_find, invalid_body, json_response, session_name};
use crate::mods::state::random_hex;
use crate::permission_control::PermissionAction;
use crate::routes::{AppState, cors, who};
use crate::runtime::gateway::EntryHandle;
use crate::runtime::protocol::{Disposition, OperationKind, RuntimeCommand, RuntimeError, RuntimeReply};

type Answer = (StatusCode, Value);

const MSG_INVALID_ANSWER: &str = "A pergunta mudou ou não aceita essas respostas. Confira as opções e tente novamente.";
const MSG_ANSWER_UNSENT: &str = "Não foi possível confirmar o envio da resposta ao Codex.";
/// `sem_terminal.MODOS` (nome e descrição), na ordem da tela.
const PERMISSION_MODES: [(&str, &str); 3] = [
    ("Ask for approval", "Codex só lê o workspace; editar ou rodar comando pede aprovação."),
    ("Approve for me", "Codex edita o workspace sozinho; fora dele ou com rede, pede aprovação."),
    ("Full Access", "Codex faz tudo sem perguntar."),
];
const DEFAULT_PERMISSION_MODE: &str = "Full Access";

fn accepted(sent: &Result<RuntimeReply, RuntimeError>) -> Option<&Value> {
    sent.as_ref().ok().filter(|reply| reply.disposition == Disposition::Accepted).map(|reply| &reply.payload)
}

/// Resposta fixa 409 do Codex; o motivo real (ator morto, cano fechado, prazo) vai ao log pela rota (`log_outcome`).
fn refused() -> Answer { codex_control(MSG_CODEX_CONTROL) }

/// Registra o código/disposição real de um desfecho que não foi `Accepted`.
/// O limitador usa só o código estável; a mensagem varia e vai só no texto do log.
pub(super) fn log_outcome(name: &str, what: &str, sent: &Result<RuntimeReply, RuntimeError>, why: &str) {
    if accepted(sent).is_some() { return; }
    let (code, message) = match sent {
        Err(error) => (error.code.clone(), error.message.clone()),
        Ok(reply) => (format!("{:?}", reply.disposition).to_lowercase(), reply.payload["error"].as_str().unwrap_or("").to_owned()),
    };
    if crate::warn_limit::allow(Some(name), &format!("{what}:{code}")) {
        tracing::warn!(session = %name, what, code = %code, message = %message, "{why}");
    }
}

// ── corpos de resposta, sem E/S ─────────────────────────────────────────────────────────────────

/// `/models`: configuração lida antes; a lista que falha sai vazia, como no adapter Python.
pub fn models_answer(settings: &Result<RuntimeReply, RuntimeError>, models: &Result<RuntimeReply, RuntimeError>) -> Answer {
    let Some(current) = accepted(settings) else { return refused() };
    let models = accepted(models).filter(|m| m.is_array()).cloned().unwrap_or_else(|| json!([]));
    (StatusCode::OK, json!({"models": models, "current": current}))
}

pub fn model_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    if accepted(sent).is_some() { (StatusCode::OK, json!({"ok": true})) } else { refused() }
}

/// `/codex/terminate`: a recusa do motor ou do Codex ("esse comando já terminou", erro do app-server) chega à tela.
pub fn terminate_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    match sent {
        Ok(reply) if reply.disposition == Disposition::Accepted => (StatusCode::OK, json!({"ok": true})),
        // Prazo estourado: o encerramento pode ter acontecido; dizer "recusado" seria falso.
        Ok(reply) if reply.disposition == Disposition::Unknown => control_failed(MSG_CONTROL_UNCONFIRMED),
        Ok(reply) => reply.payload["error"]["message"].as_str().or(reply.payload["error"].as_str())
            .map_or_else(refused, codex_control),
        Err(error) if error.code == "codex_command" => codex_control(&error.message),
        Err(_) => refused(),
    }
}

pub fn service_tier_answer(tier: &str, sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    match accepted(sent) {
        Some(done) if done["service_tier"] == tier => (StatusCode::OK, json!({"ok": true, "service_tier": tier})),
        _ => refused(),
    }
}

pub fn mode_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    accepted(sent).map_or_else(refused, |settings| (StatusCode::OK, settings.clone()))
}

/// `_normalize_rate_window`: só os três campos que o app lê.
fn rate_window(window: &Value) -> Value {
    if window.is_null() { return Value::Null; }
    json!({"usedPercent": window["usedPercent"], "windowMins": window["windowDurationMins"], "resetsAt": window["resetsAt"]})
}

/// `/limits`: falha de leitura é a resposta neutra, nunca erro (o app só não mostra o chip).
pub fn limits_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    let snapshot = accepted(sent).map_or(&Value::Null, |result| &result["rateLimits"]);
    if snapshot.is_null() { return (StatusCode::OK, json!({"primary": null, "secondary": null, "planType": null})); }
    (StatusCode::OK, json!({"primary": rate_window(&snapshot["primary"]), "secondary": rate_window(&snapshot["secondary"]), "planType": snapshot["planType"]}))
}

/// `/question/skip`: pergunta que não está mais lá (recusa do motor) é 409; falha de envio é 503.
pub fn skip_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    let invalid = || (StatusCode::CONFLICT, detail_body("erro_codex_resposta_invalida", MSG_INVALID_ANSWER, json!({})));
    let unsent = || (StatusCode::SERVICE_UNAVAILABLE, detail_body("erro_codex_resposta_envio", MSG_ANSWER_UNSENT, json!({})));
    // Identidade ausente, trocada ou ilegível sai com o código próprio, nunca como falha de envio.
    if let Some(failed) = super::control::interaction_result(sent) { return failed; }
    match sent {
        Ok(reply) if reply.disposition == Disposition::Accepted => (StatusCode::OK, json!({"ok": true})),
        // Com terminal o cancelamento escrito não prova quem decidiu: resultado incerto, como em /answer e /select.
        Ok(reply) if reply.disposition == Disposition::Unknown && reply.payload["decision_confirmed"] == false =>
            (StatusCode::CONFLICT, detail_body("erro_sem_confirmacao_resposta", super::control::MSG_UNCONFIRMED_ANSWER, json!({}))),
        // Gravar o "Pular" falhou: a pergunta continua, e o erro é do envio, como o 503 do Python.
        Ok(reply) if reply.disposition == Disposition::Rejected && reply.payload["skip_not_saved"] == true => unsent(),
        Ok(reply) if reply.disposition == Disposition::Rejected => invalid(),
        Err(error) if matches!(error.code.as_str(), "codex_command" | crate::runtime::codex::INVALID_ANSWER) => invalid(),
        _ => unsent(),
    }
}

/// `/commands`: controles embutidos primeiro, sem skills homônimas nem caminhos locais no catálogo.
pub fn commands_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    let Some(catalog) = accepted(sent) else { return refused() };
    const BUILTINS: &[(&str, &str, Option<&str>, bool)] = &[
        ("clear", "Limpa o histórico da conversa", None, true),
        ("compact", "Resume e compacta o contexto", None, true),
        ("goal", "Consulta, define ou altera a meta da conversa", Some("[… | edit … | pause | resume | clear]"), false),
        ("plan", "Ativa o modo Plano para a próxima mensagem", None, false),
        ("pwd", "Mostra a pasta de trabalho atual do Codex", None, false),
        ("cwd", "Mostra a pasta de trabalho atual do Codex", None, false),
    ];
    let mut commands: Vec<_> = BUILTINS.iter().map(|(name, description, hint, destructive)| {
        let mut command = json!({"name":name,"display":format!("/{name}"),"source":"builtin","description":description,"destructive":destructive});
        if let Some(hint) = hint { command["argumentHint"] = json!(hint); }
        command
    }).collect();
    for mut skill in crate::runtime::local_policy::skills(catalog) {
        if BUILTINS.iter().any(|(name, ..)| skill["name"] == *name) { continue; }
        if let Some(fields) = skill.as_object_mut() { fields.remove("path"); fields.remove("native_name"); }
        commands.push(skill);
    }
    (StatusCode::OK, Value::Array(commands))
}

const MSG_COMPACT_ARGS: &str = "O /compact do Codex não aceita argumentos.";

/// `/compact` pelo `/input`, com o corpo do `_send_managed` do Python: aceito é entregue, adiado é
/// ok sem entrega, o resto é 400 `erro_envio_falhou` com o motivo.
pub fn compact_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    let failed = |msg: &str| (StatusCode::BAD_REQUEST, detail_body("erro_envio_falhou", msg, json!({"erro": msg})));
    match sent {
        Err(error) if error.code == "terminal_panel_open" => super::control::panel_open_refusal(),
        Ok(reply) if matches!(reply.disposition, Disposition::Accepted | Disposition::Deferred) => (StatusCode::OK,
            json!({"ok": true, "delivered": reply.disposition == Disposition::Accepted, "steered": false, "native": false})),
        Ok(reply) if reply.disposition == Disposition::Unknown => failed("resultado incerto; entrada conservada sem reenvio"),
        Ok(reply) => failed(reply.payload["error"].as_str().or_else(|| reply.payload["error"]["message"].as_str())
            .filter(|e| !e.is_empty()).unwrap_or("entrada recusada pelo runtime")),
        Err(error) => failed(&error.message),
    }
}

/// O `/compact` do Codex com terminal é controle do motor (`thread/compact/start`), nunca texto na fila.
pub(super) async fn compact(st: &AppState, name: &str, target: &crate::runtime::gateway::WriteTarget, text: &str) -> Answer {
    compact_answer(&compact_sent(st, name, target, text).await)
}

/// A recusa vai ao diário com o código da trava: a tela só mostra a frase, e sem isso a causa se perde.
pub(super) async fn compact_sent(st: &AppState, name: &str, target: &crate::runtime::gateway::WriteTarget, text: &str) -> Result<RuntimeReply, RuntimeError> {
    if text.trim() != "/compact" { return Err(RuntimeError::new("codex_command", MSG_COMPACT_ARGS)); }
    let sent = target.handle.command(RuntimeCommand { operation_id: random_hex(16), kind: OperationKind::Compact, payload: json!({}) }).await;
    // Turno rodando é a espera comum e já aparece na tela; o resto é trava que precisa de causa no diário.
    if let Err(error) = &sent && error.code != "codex_compact_turn_running" {
        st.diag.report_with("rust.codex_compact_refused", name, &error.code, "compactação do Codex recusada",
            json!({"detalhe": error.message}));
    }
    sent
}

pub(super) fn is_slash_control(provider: &str, text: &str) -> bool {
    provider == "codex" && matches!(text.split_whitespace().next(), Some("/goal" | "/plan" | "/pwd" | "/cwd"))
}

pub(super) fn slash_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    let (status, mut body) = compact_answer(sent);
    if body["delivered"] == true { body["consumed"] = json!(true); }
    (status, body)
}

pub(super) async fn slash_sent(
    target: &crate::runtime::gateway::WriteTarget,
    text: &str,
) -> Result<RuntimeReply, RuntimeError> {
    let (kind, payload) = if text.split_whitespace().next() == Some("/plan") {
        if text.trim() != "/plan" {
            return Err(RuntimeError::new("codex_command", "Envie /plan sozinho e depois mande o que você quer planejar."));
        }
        (OperationKind::SetMode, json!({"mode":"plan"}))
    } else {
        (OperationKind::CodexSlash, json!({"text":text}))
    };
    let nonce = random_hex(16);
    let operation_id = if kind == OperationKind::CodexSlash { format!("codex-slash:{nonce}") } else { nonce };
    target.handle.command(RuntimeCommand { operation_id, kind, payload }).await
}

/// O `/clear` já foi digitado no terminal e a conversa nova não se confirmou: pode ter trocado.
pub(super) const CLEAR_UNCONFIRMED: &str = "codex_clear_unconfirmed";

/// A conversa nova não pode levar nem descartar uma mensagem que ainda espera na fila.
pub(super) async fn clear(target: &crate::runtime::gateway::WriteTarget, text: &str, panels: Option<Arc<dyn crate::runtime::terminal::OpenPanels>>) -> Answer {
    let sent = clear_conversation(target, text, panels).await;
    compact_answer(&sent)
}

pub(super) async fn clear_conversation(target: &crate::runtime::gateway::WriteTarget, text: &str, panels: Option<Arc<dyn crate::runtime::terminal::OpenPanels>>) -> Result<RuntimeReply, RuntimeError> {
    let failed = |message:&str|RuntimeError::new("codex_clear", message);
    if text.trim() != "/clear" { return Err(failed("O /clear do Codex não aceita argumentos.")); }
    let handle = match &target.handle {
        EntryHandle::Headless(handle) | EntryHandle::CodexTerminal { handle, .. } => handle,
        _ => return Err(failed("Esta sessão não é do Codex.")),
    };
    let _turns = handle.hold_turns().await?;
    let before = handle.view().await?;
    if before["deliverable"] != true || before["async_questions"].as_array().is_some_and(|questions|!questions.is_empty()) {
        return Err(failed("Espere o Codex terminar e responda às perguntas antes de limpar a conversa."));
    }
    let rows = handle.queue(random_hex(16), crate::runtime::queue::Action::Load).await?;
    if rows.as_array().is_some_and(|rows|rows.iter().any(crate::runtime::queue::row_waits)) {
        return Err(failed("Há mensagens na fila esperando entrega. Envie ou descarte antes de limpar a conversa."));
    }
    if let EntryHandle::CodexTerminal { target, cell, .. } = &target.handle {
        let driver = crate::runtime::codex_terminal::pane_driver(&target.terminal, cell.pane_serial(), panels);
        crate::permission_control::codex_clear(&driver).await?;
        let until = tokio::time::Instant::now() + Duration::from_secs(10);
        let unconfirmed = || RuntimeError::new(CLEAR_UNCONFIRMED, "Não foi possível confirmar a conversa nova. Confira a sessão antes de repetir o /clear.");
        loop {
            let current = handle.view().await.map_err(|_| unconfirmed())?;
            if current["thread_id"].as_str().is_some_and(|id|!id.is_empty()) && current["thread_id"] != before["thread_id"] {
                return Ok(RuntimeReply { operation_id:String::new(), disposition:Disposition::Accepted, payload:json!({}) });
            }
            if tokio::time::Instant::now() >= until { return Err(unconfirmed()); }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    handle.command(RuntimeCommand { operation_id:random_hex(16), kind:OperationKind::Clear, payload:json!({}) }).await
}

/// `modos_para_tela`: o mesmo formato do picker da TUI.
pub fn permission_modes(current: Option<&str>) -> Value {
    let current = current.unwrap_or(DEFAULT_PERMISSION_MODE);
    let modes: Vec<Value> = PERMISSION_MODES.iter().enumerate().map(|(i, (name, desc))|
        json!({"numero": i + 1, "nome": name, "desc": desc, "cursor": *name == current, "atual": *name == current})).collect();
    json!({"modes": modes, "current": current})
}

pub fn permission_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    let picker = |status: StatusCode, msg: &str| (status, detail_body("erro_permissao_picker", msg, json!({})));
    match sent {
        Ok(reply) if reply.disposition == Disposition::Accepted => (StatusCode::OK, reply.payload.clone()),
        Err(error) if error.code == "erro_modo_desconhecido" => picker(StatusCode::BAD_REQUEST, &error.message),
        Err(error) if error.code == "erro_permissao_ocupada" => (StatusCode::CONFLICT, detail_body("erro_permissao_ocupada", &error.message, json!({}))),
        Err(error) => picker(StatusCode::SERVICE_UNAVAILABLE, &format!("não consegui trocar a permissão do Codex: {}", error.message)),
        Ok(reply) => {
            let why = reply.payload["error"].as_str().unwrap_or("operação recusada pelo runtime");
            picker(StatusCode::SERVICE_UNAVAILABLE, &format!("não consegui trocar a permissão do Codex: {why}"))
        }
    }
}

// ── corpos de pedido: o modelo estrito do FastAPI; o resto é `erro_corpo_invalido` daqui ───────

fn object(bytes: &Bytes, headers: &axum::http::HeaderMap) -> Option<Map<String, Value>> {
    if !json_content_type(headers) { return None; }
    match serde_json::from_slice::<Value>(bytes).ok()? { Value::Object(fields) => Some(fields), _ => None }
}

/// Só os campos de `allowed`, com `required` presente e texto (ou `null` nos opcionais).
fn strings(fields: &Map<String, Value>, required: &str, optional: Option<&str>) -> Option<Map<String, Value>> {
    if fields.keys().any(|key| key != required && Some(key.as_str()) != optional) { return None; }
    fields.get(required)?.as_str()?;
    if let Some(key) = optional && !matches!(fields.get(key), None | Some(Value::Null) | Some(Value::String(_))) { return None; }
    Some(fields.clone())
}

fn literal(fields: &Map<String, Value>, key: &str, values: &[&str]) -> Option<String> {
    strings(fields, key, None)?;
    fields[key].as_str().filter(|value| values.contains(value)).map(str::to_owned)
}

// ── rotas ───────────────────────────────────────────────────────────────────────────────────────

/// Sessão Codex que a tabela entrega ao Rust nesta rota. Sem ator aberto, o Codex do Rust é adotado (com
/// terminal) ou aberto (sem terminal parado) agora: o Python recusaria o próprio cliente.
async fn ours(st: &AppState, name: Option<&str>, read: bool) -> Result<bool, RuntimeError> {
    let (Some(runtime), Some(name)) = (st.state.runtime.get(), name) else { return Ok(false) };
    if runtime.writable(name).await.is_none() {
        // Leitura não acorda a adormecida: só a próxima mensagem sobe o processo dela.
        // Adormecida de outro agente não é desta rota: segue como antes, sem acordar.
        if read && let Some(mark) = runtime.asleep(name).await {
            if mark.provider != "codex" { return Ok(false); }
            return Err(RuntimeError::new(ASLEEP_READ, "a sessão está adormecida; ela acorda com a próxima mensagem"));
        }
        match runtime.adopt_now(name).await {
            None => return Ok(false),
            // É do Rust e não abriu: a falha aparece com o código dela, nunca vira repasse.
            Some(Err(error)) => return Err(error),
            Some(Ok(())) => {}
        }
    }
    Ok(runtime.writable(name).await.is_some_and(|t| codex_owned(&t.provider, t.terminal)))
}

/// Leitura numa sessão adormecida, que segue dormindo.
const ASLEEP_READ: &str = "session_asleep";

/// O arquivo da adormecida: o que ele grava é o que vale quando ela acordar.
async fn asleep_sidecar(st: &AppState, name: &str) -> Map<String, Value> {
    let Some(runtime) = st.state.runtime.get() else { return Map::new() };
    let file = crate::runtime::codex_sidecar::path(&crate::runtime::codex_sidecar::dir(&runtime.codex_environment().home), name);
    tokio::task::spawn_blocking(move || crate::runtime::codex_sidecar::load(&file)).await.ok().flatten().unwrap_or_default()
}

/// A leitura da adormecida responde pelo arquivo dela, nas formas de sempre: o modo de permissão, a
/// configuração sem catálogo (como quando a lista de modelos falha) e nenhum comando. `None`: outra leitura.
async fn asleep_answer(st: &AppState, name: &str, path: &str, route: WriteRoute) -> Option<Answer> {
    let meta = asleep_sidecar(st, name).await;
    let field = |f: &str| meta.get(f).cloned().unwrap_or(Value::Null);
    if route == WriteRoute::CodexPermission { return Some((StatusCode::OK, permission_modes(meta.get("permission_mode").and_then(Value::as_str)))); }
    if path.ends_with("/models") {
        // O plan/default da adormecida com terminal mora na marca.
        let mode = meta.get("asleep").map(|mark| mark["mode"].clone()).filter(|mode| !mode.is_null()).unwrap_or_else(|| field("mode"));
        let current = json!({"model": field("model"), "effort": field("effort"), "service_tier": field("service_tier"), "mode": mode});
        return Some((StatusCode::OK, json!({"models": [], "current": current})));
    }
    path.ends_with("/commands").then(|| (StatusCode::OK, json!([])))
}

/// A saúde fica com a admissão; aqui só provedor e modo, pela mesma tabela que anuncia a posse.
fn codex_owned(provider: &str, terminal: bool) -> bool {
    provider == "codex" && decide(WriteRoute::CodexControl, Provider::Codex, terminal) == Owner::Rust
}

/// Só a sessão Codex do Rust passa pela porta; o que não é Codex recebe a recusa da rota (`not_codex`).
async fn admit_codex(st: &Arc<AppState>, peer: SocketAddr, req: Request) -> Result<(Ctx, Bytes), Response> {
    admit_codex_as(st, peer, req, WriteRoute::CodexControl).await
}

/// Dono e convidado com acesso à sessão passam pelo mesmo caminho; quem não pode recebe a recusa do Rust.
async fn admit_codex_as(st: &Arc<AppState>, peer: SocketAddr, req: Request, route: WriteRoute) -> Result<(Ctx, Bytes), Response> {
    let (_, who) = match who(st, peer, &req).await { Ok(value) => value, Err(e) => return Err(crate::auth::unavailable(e)) };
    let Some(name) = session_name(req.uri().path()).filter(|n| who.as_ref().is_some_and(|c| c.can(n, req.method()))) else {
        return Err(super::stranger(st, peer, req, who.as_ref()).await);
    };
    if st.state.runtime.get().is_none() { return Err(super::no_runtime(req.headers())); }
    match ours(st, Some(&name), req.method() == axum::http::Method::GET).await {
        Ok(true) => admit(st, peer, req, route).await,
        Ok(false) => Err(not_codex(st, &name, req).await),
        Err(error) => {
            let asleep = if error.code == ASLEEP_READ { asleep_answer(st, &name, req.uri().path(), route).await } else { None };
            let (status, body) = asleep.unwrap_or_else(|| (super::failed_status(&error), detail_body(&error.code, &error.message, json!({}))));
            let mut response = json_response(status, body);
            cors(req.headers(), response.headers_mut());
            Err(response)
        }
    }
}

/// As rotas do Codex numa sessão que não é Codex do Rust, com o status e o código da rota Python; nada é
/// escrito em pane nenhum. Arquivo de sessão Codex sem dono no Rust (que o `adopt_now` não adota) é
/// `erro_codex_controle`, e o `/limits` dele a resposta neutra. `/codex/terminate` nunca existiu no Python.
/// Não conseguir conferir o arquivo não é "não há arquivo": a resposta errada seria a de sessão sem Codex.
/// Modo de um Codex sem dono, lido do arquivo dele: arquivo que não se lê é 503, nunca o modo padrão.
async fn orphan_permission_modes(st: &AppState, name: &str) -> Answer {
    let Some(runtime) = st.state.runtime.get() else { return (StatusCode::OK, permission_modes(None)) };
    let file = crate::runtime::codex_sidecar::path(&crate::runtime::codex_sidecar::dir(&runtime.codex_environment().home), name);
    let read = tokio::task::spawn_blocking(move || crate::runtime::codex_sidecar::read(&file)).await;
    let meta = match read {
        Ok(Ok(meta)) => meta.unwrap_or_default(),
        Ok(Err(error)) => return sidecar_unread(name, false, Some(error.kind())),
        Err(error) => return sidecar_unread(name, error.is_panic(), None),
    };
    (StatusCode::OK, permission_modes(meta.get("permission_mode").and_then(Value::as_str)))
}

fn sidecar_found(name: &str, checked: Result<std::io::Result<bool>, tokio::task::JoinError>) -> Result<bool, Answer> {
    match checked {
        Ok(Ok(exists)) => Ok(exists),
        Ok(Err(error)) => Err(sidecar_unread(name, false, Some(error.kind()))),
        Err(error) => Err(sidecar_unread(name, error.is_panic(), None)),
    }
}

fn sidecar_unread(name: &str, panic: bool, io: Option<std::io::ErrorKind>) -> Answer {
    tracing::error!(session = %name, code = "codex_sidecar_check_failed", panic, io = ?io, "arquivo da sessão Codex não conferido");
    (StatusCode::SERVICE_UNAVAILABLE, detail_body("codex_sidecar_check_failed",
        "não deu para conferir o arquivo da sessão Codex; tente de novo", json!({})))
}

async fn not_codex(st: &Arc<AppState>, name: &str, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let headers = &parts.headers;
    let route = parts.uri.path().strip_prefix("/api/sessions/").and_then(|tail| tail.split_once('/')).map_or("", |(_, route)| route).to_owned();
    let reply = |(status, body): Answer| {
        let mut response = json_response(status, body);
        cors(headers, response.headers_mut());
        response
    };
    if route == "codex/terminate" { return reply((StatusCode::NOT_FOUND, json!({"detail": "Not Found"}))); }
    let bytes = match axum::body::to_bytes(body, super::BODY_LIMIT).await {
        Ok(bytes) => bytes,
        Err(error) if std::error::Error::source(&error).is_some_and(|s| s.is::<http_body_util::LengthLimitError>()) => return super::too_large(headers),
        Err(_) => return reply((StatusCode::BAD_REQUEST, detail_body("erro_corpo_interrompido",
            "o pedido não chegou inteiro; nada foi enviado", json!({})))),
    };
    let post = parts.method == axum::http::Method::POST;
    let fields = || object(&bytes, headers);
    let shaped = match route.as_str() {
        "model" => fields().and_then(|f| strings(&f, "model", Some("effort"))).is_some(),
        "service-tier" => fields().and_then(|f| literal(&f, "service_tier", &crate::session_open::ServiceTier::NAMES)).is_some(),
        "codex/mode" => fields().and_then(|f| literal(&f, "mode", &["default", "plan"])).is_some(),
        "question/skip" => fields().and_then(|f| strings(&f, "request_id", Some("interaction_id"))).is_some(),
        "codex-permissions" if post => fields().and_then(|f| strings(&f, "mode", None)).is_some(),
        _ => true,
    };
    if !shaped { return invalid_body(headers); }
    let Some(runtime) = st.state.runtime.get() else { return super::no_runtime(headers) };
    let rust_session = runtime.writable(name).await.is_some();
    let sidecar = crate::runtime::codex_sidecar::path(&crate::runtime::codex_sidecar::dir(&runtime.codex_environment().home), name);
    let orphan = !rust_session && match sidecar_found(name, tokio::task::spawn_blocking(move || sidecar.try_exists()).await) {
        Ok(found) => found,
        Err(answer) => {
            st.diag.report("rust.codex_route_failed", name, "codex_sidecar_check_failed", "o arquivo da sessão Codex não foi conferido");
            return reply(answer);
        }
    };
    if orphan {
        if route == "limits" { return reply(limits_answer(&Err(RuntimeError::new("codex_sidecar_invalid", "sem dono no Rust")))); }
        // Ler o modo não digita nada: vem do arquivo, como o `modos_para_tela` do Python.
        if route == "codex-permissions" && !post { return reply(orphan_permission_modes(st, name).await); }
        tracing::warn!(session = %name, route = %route, code = "codex_sidecar_invalid", "rota do Codex num arquivo de sessão sem dono no Rust; nada foi enviado");
        return reply(refused());
    }
    // Nome que não existe não é "sessão que não é Codex" (decisão 9).
    if route == "limits" && !rust_session && runtime.asleep(name).await.is_none() {
        match super::unowned::presence(st, name).await {
            Err(error) => return reply((StatusCode::SERVICE_UNAVAILABLE, json!({"detail": crate::list::hub::unavailable_detail(&error)}))),
            Ok(super::unowned::Presence::Missing) => return reply((StatusCode::NOT_FOUND, detail_body("erro_sessao_inexistente", "sessão não encontrada", json!({})))),
            Ok(_) => {}
        }
    }
    let only_codex = |code: &str, msg: &str| (StatusCode::BAD_REQUEST, detail_body(code, msg, json!({})));
    reply(match route.as_str() {
        "models" => only_codex("erro_models_so_codex", "models so existe pra sessoes Codex"),
        "model" => only_codex("erro_model_so_codex", "model so existe pra sessoes Codex"),
        "service-tier" => only_codex("erro_fast_indisponivel", "Fast exige Codex ou Claude com GPT no CLIProxyAPI local"),
        "codex/mode" => only_codex("erro_model_so_codex", "model só existe para sessões Codex"),
        "limits" => only_codex("erro_limits_so_codex", "limits so existe pra sessoes Codex"),
        "question/skip" => (StatusCode::CONFLICT, detail_body("erro_codex_resposta_invalida", MSG_INVALID_ANSWER, json!({}))),
        "codex-permissions" => only_codex("erro_permissao_so_codex", "este modo de permissao so vale para sessoes Codex"),
        "codex/plan/implement" => {
            let exists = if rust_session || runtime.asleep(name).await.is_some() { Ok(true) } else { super::unowned::exists(st, name).await };
            match exists {
                Ok(true) => only_codex("erro_model_so_codex", "esta ação só existe para sessões Codex"),
                Ok(false) => (StatusCode::NOT_FOUND, detail_body("erro_sessao_opcao_nao_enviada", "sessão não encontrada — plano NÃO iniciado", json!({}))),
                Err(error) => (StatusCode::SERVICE_UNAVAILABLE, json!({"detail": crate::list::hub::unavailable_detail(&error)})),
            }
        }
        _ => refused(),
    })
}

async fn run(ctx: &Ctx, kind: OperationKind, payload: Value) -> Result<RuntimeReply, RuntimeError> {
    ctx.target.handle.command(RuntimeCommand { operation_id: random_hex(16), kind, payload }).await
}

/// Falha que a resposta engole (lista vazia, limites neutros) ainda vai ao log, como no adapter Python.
fn note(name: &str, what: &str, sent: &Result<RuntimeReply, RuntimeError>) {
    if accepted(sent).is_some() { return; }
    let code = match sent { Err(error) => error.code.clone(), Ok(reply) => format!("{:?}", reply.disposition).to_lowercase() };
    if crate::warn_limit::allow(Some(name), &format!("{what}:{code}")) {
        tracing::warn!(session = %name, what, code = %code, "leitura do Codex falhou; a rota responde vazio");
    }
}

macro_rules! admitted {
    ($st:expr, $peer:expr, $req:expr) => {
        match admit_codex(&$st, $peer, $req).await { Ok(admitted) => admitted, Err(response) => return response }
    };
}

pub async fn models(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, _) = admitted!(st, peer, req);
    let settings = run(&ctx, OperationKind::ReadSettings, json!({"include_turns": false})).await;
    if accepted(&settings).is_none() { log_outcome(&ctx.name, "settings", &settings, "leitura de configuração do Codex falhou; a rota responde 409 erro_codex_controle"); return answer(&ctx, refused()); }
    let models = run(&ctx, OperationKind::ListModels, json!({})).await;
    note(&ctx.name, "model_list", &models);
    answer(&ctx, models_answer(&settings, &models))
}

pub async fn model(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, bytes) = admitted!(st, peer, req);
    let Some(body) = object(&bytes, ctx.headers()).and_then(|f| strings(&f, "model", Some("effort"))) else { return invalid_body(ctx.headers()) };
    let payload = json!({"model": body["model"], "effort": body.get("effort").cloned().unwrap_or(Value::Null)});
    let sent = run(&ctx, OperationKind::SetModel, payload).await;
    log_outcome(&ctx.name, "model", &sent, "troca de modelo do Codex não aceita; a rota responde 409 erro_codex_controle");
    answer(&ctx, model_answer(&sent))
}

pub async fn service_tier(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, bytes) = admitted!(st, peer, req);
    let Some(tier) = object(&bytes, ctx.headers()).and_then(|f| literal(&f, "service_tier", &crate::session_open::ServiceTier::NAMES)) else { return invalid_body(ctx.headers()) };
    let sent = run(&ctx, OperationKind::SetServiceTier, json!({"service_tier": tier})).await;
    log_outcome(&ctx.name, "service_tier", &sent, "troca de service tier do Codex não aceita; a rota responde 409 erro_codex_controle");
    answer(&ctx, service_tier_answer(&tier, &sent))
}

pub async fn mode(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, bytes) = admitted!(st, peer, req);
    let Some(mode) = object(&bytes, ctx.headers()).and_then(|f| literal(&f, "mode", &["default", "plan"])) else { return invalid_body(ctx.headers()) };
    let sent = run(&ctx, OperationKind::SetMode, json!({"mode": mode})).await;
    log_outcome(&ctx.name, "mode", &sent, "troca de modo do Codex não aceita; a rota responde 409 erro_codex_controle");
    answer(&ctx, mode_answer(&sent))
}

/// `/limits` nunca é erro nem espera, como no Python: porta fechada (troca em curso) ou leitura que falha
/// dão a resposta neutra.
pub async fn limits(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (_, who) = match who(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let name = session_name(req.uri().path()).filter(|n| who.as_ref().is_some_and(|c| c.can(n, req.method())));
    let Some(name) = name else { return super::stranger(&st, peer, req, who.as_ref()).await };
    let Some(runtime) = st.state.runtime.get() else { return super::no_runtime(req.headers()) };
    match ours(&st, Some(&name), true).await {
        Ok(true) => {}
        Ok(false) => return not_codex(&st, &name, req).await,
        // Conversa ainda abrindo ou adormecida: não há cota a ler, e a resposta é a neutra.
        Err(error) if error.code == crate::runtime::codex_relaunch::STARTING || error.code == ASLEEP_READ => {}
        // Do Rust e não abriu: o código da falha, como nas outras rotas do Codex, nunca a resposta neutra.
        Err(error) => {
            let mut response = json_response(StatusCode::SERVICE_UNAVAILABLE, detail_body(&error.code, &error.message, json!({})));
            cors(req.headers(), response.headers_mut());
            return response;
        }
    }
    let sent = match enter_then_find(runtime, &name, Duration::ZERO).await {
        Ok(Some((_held, target))) if codex_owned(&target.provider, target.terminal) =>
            target.handle.command(RuntimeCommand { operation_id: random_hex(16), kind: OperationKind::ReadRateLimits, payload: json!({}) }).await,
        _ => Err(RuntimeError::new("session_transfer_busy", "porta de entrada fechada")),
    };
    note(&name, "rate_limits", &sent);
    let (status, body) = limits_answer(&sent);
    let mut response = json_response(status, body);
    cors(req.headers(), response.headers_mut());
    response
}

pub async fn skip_question(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, bytes) = admitted!(st, peer, req);
    let Some(body) = object(&bytes, ctx.headers()).and_then(|f| strings(&f, "request_id", Some("interaction_id"))) else { return invalid_body(ctx.headers()) };
    // O motor exige o `interaction_id` da pergunta exibida; sem ele responde 409 sem identidade.
    let sent = run(&ctx, OperationKind::SkipQuestion, json!({"request_id": body["request_id"], "interaction_id": body.get("interaction_id")})).await;
    log_outcome(&ctx.name, "question_skip", &sent, "pular pergunta do Codex não confirmado");
    answer(&ctx, skip_answer(&sent))
}

/// `/codex/terminate`: encerra um comando que o Codex deixou rodando (`codex_commands` do estado).
pub async fn terminate(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, bytes) = admitted!(st, peer, req);
    let Some(body) = object(&bytes, ctx.headers()).and_then(|f| strings(&f, "process_id", None)) else { return invalid_body(ctx.headers()) };
    let sent = run(&ctx, OperationKind::TerminateTerminal, json!({"process_id": body["process_id"]})).await;
    log_outcome(&ctx.name, "terminate", &sent, "encerrar comando do Codex não confirmado; a rota responde 409 erro_codex_controle");
    answer(&ctx, terminate_answer(&sent))
}

pub async fn commands(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, _) = admitted!(st, peer, req);
    let sent = run(&ctx, OperationKind::ListSkills, json!({})).await;
    log_outcome(&ctx.name, "commands", &sent, "lista de comandos do Codex falhou; a rota responde 409 erro_codex_controle");
    answer(&ctx, commands_answer(&sent))
}

pub async fn permissions(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, _) = match admit_codex_as(&st, peer, req, WriteRoute::CodexPermission).await { Ok(admitted) => admitted, Err(response) => return response };
    if matches!(ctx.target.handle, EntryHandle::CodexTerminal { .. }) {
        let result = terminal_permission(&ctx, PermissionAction::Read { probe: false }).await;
        return answer(&ctx, result);
    }
    // O modo do motor, que vale com o processo caído; a vista publicada só chega depois de gravada e
    // logo após abrir ou trocar o modo ainda traria o anterior.
    let result = match ctx.target.handle.view().await {
        // O modo gravado: com o processo caído, a troca em gravação só vale quando o arquivo a aceitar.
        Ok(view) => (StatusCode::OK, permission_modes(view["permission_mode_saved"].as_str().or(view["permission_mode"].as_str()))),
        Err(error) => (StatusCode::SERVICE_UNAVAILABLE, detail_body("erro_permissao_picker", &error.to_string(), json!({}))),
    };
    answer(&ctx, result)
}

pub async fn set_permission(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, bytes) = match admit_codex_as(&st, peer, req, WriteRoute::CodexPermission).await { Ok(admitted) => admitted, Err(response) => return response };
    let Some(body) = object(&bytes, ctx.headers()).and_then(|f| strings(&f, "mode", None)) else { return invalid_body(ctx.headers()) };
    let asked = body["mode"].as_str().and_then(crate::session_open::PermissionMode::codex);
    if let Some(refused) = super::guest_mode_refusal(ctx.asks_approval(), asked, ctx.headers()) { return refused; }
    // O seletor do terminal escolhe qualquer rótulo que leia: o convidado marcado só os que o servidor conhece.
    if asked.is_none() && ctx.asks_approval() { return invalid_body(ctx.headers()); }
    if matches!(ctx.target.handle, EntryHandle::CodexTerminal { .. }) {
        let mode = body["mode"].as_str().unwrap_or_default().to_owned();
        let result = terminal_permission(&ctx, PermissionAction::Set { mode }).await;
        return answer(&ctx, result);
    }
    let sent = run(&ctx, OperationKind::SetPermissionMode, json!({"mode": body["mode"]})).await;
    log_outcome(&ctx.name, "permission", &sent, "troca de permissão do Codex não aceita");
    answer(&ctx, permission_answer(&sent))
}

const MSG_PLAN_NOT_OPEN: &str = "O seletor de implementação não está aberto na sessão.";
const MSG_PLAN_STILL_OPEN: &str = "O Codex não fechou o seletor de implementação.";
/// Espera do seletor aparecer e de fechar depois do Enter, a mesma do Python.
const PLAN_MENU_WAIT: Duration = Duration::from_secs(2);

fn implement_menu(screen: &str) -> Option<bool> {
    let menu = crate::terminal_state::analyze(screen).codex_menu?;
    Some(menu.question.as_deref() == Some("Implement this plan?") && menu.options.first().is_some_and(|o| o.starts_with("Yes, implement this plan")))
}

/// `POST /codex/plan/implement`: o "Yes, implement this plan" do seletor da TUI, pela trava do pane desta
/// vida (a mesma de `/keys`, `/term-input` e do seletor de permissões). Sem terminal não há seletor.
pub async fn plan_implement(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, _) = admitted!(st, peer, req);
    let not_open = || (StatusCode::CONFLICT, detail_body("erro_codex_controle", MSG_PLAN_NOT_OPEN, json!({})));
    let EntryHandle::CodexTerminal { target, cell, .. } = &ctx.target.handle else { return answer(&ctx, not_open()) };
    if ctx.st.term.is_active(&ctx.name) { return answer(&ctx, super::control::panel_open_refusal()); }
    let driver = crate::runtime::codex_terminal::pane_driver(&target.terminal, cell.pane_serial(), Some(ctx.st.term.clone()));
    let deadline = tokio::time::Instant::now() + PLAN_MENU_WAIT;
    loop {
        let screen = driver.capture().await.unwrap_or_default();
        match implement_menu(&screen) {
            Some(true) => break,
            // Outro seletor aberto: não é o do plano.
            Some(false) => return answer(&ctx, not_open()),
            None if tokio::time::Instant::now() >= deadline => return answer(&ctx, not_open()),
            None => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
    // Escolher "sim" faz a TUI escrever a mensagem que inicia o plano.
    let noted_at = crate::state::monitor::wall_now();
    if !ctx.owner { crate::owner_ask::guest_wrote(&ctx.st, &ctx.name, None, noted_at).await; }
    let selected = driver.select(1, true).await;
    use crate::terminal_input::Disposition as Pane;
    if !ctx.owner && !matches!(selected.disposition, Pane::Accepted | Pane::Unknown) { crate::owner_ask::guest_unwrote(&ctx.st, &ctx.name, noted_at).await; }
    let result = match selected.disposition {
        Pane::Accepted => (StatusCode::OK, json!({"ok": true})),
        Pane::Unknown => (StatusCode::CONFLICT, detail_body("erro_codex_controle", MSG_PLAN_STILL_OPEN, json!({}))),
        _ => (StatusCode::CONFLICT, detail_body("erro_opcao_nao_convergiu", "não consegui iniciar o plano pelo terminal", json!({"detalhe": selected.code}))),
    };
    if result.0 != StatusCode::OK && crate::warn_limit::allow(Some(&ctx.name), &format!("codex_plan:{}", selected.code)) {
        tracing::warn!(session = %ctx.name, code = %selected.code, "seletor de implementação do plano não convergiu");
    }
    answer(&ctx, result)
}

const MSG_PERMISSION_BUSY: &str = "a sessão está trabalhando — espere ela terminar";

/// Corpo e código do `api.py` para o seletor da TUI: modo desconhecido é 400, o resto do seletor 409.
pub fn terminal_permission_answer(sent: &Result<Value, RuntimeError>) -> Answer {
    match sent {
        Ok(value) => (StatusCode::OK, value.clone()),
        Err(error) if error.code == "terminal_panel_open" => super::control::panel_open_refusal(),
        Err(error) if error.code == "erro_modo_desconhecido" => (StatusCode::BAD_REQUEST, detail_body("erro_permissao_picker", &error.message, json!({}))),
        Err(error) => (StatusCode::CONFLICT, detail_body("erro_permissao_picker", &error.message, json!({}))),
    }
}

/// Seletor do `/permissions` no pane, na trava da vida que `/keys` e `/term-input` também usam. Turno em
/// voo recusa antes de tocar no pane: o `/permissions` digitado viraria mensagem enfileirada.
///
/// Ordem das travas: passe da porta de entrada (`admitted!`, nunca fechada daqui) → retenção de turnos
/// do ator (`hold_turns`) → trava do pane. O ator não toma a trava do pane, e a retenção vale a
/// sequência inteira: a fila e as respostas reservadas não abrem `turn/start` no meio do seletor.
async fn terminal_permission(ctx: &Ctx, action: PermissionAction) -> Answer {
    let EntryHandle::CodexTerminal { target, cell, handle } = &ctx.target.handle else { return refused() };
    if ctx.st.term.is_active(&ctx.name) { return super::control::panel_open_refusal(); }
    // Ator caído não despacha nada: segue sem retenção e a leitura do pane decide, como antes.
    let _turns = match handle.hold_turns().await {
        Ok(hold) => Some(hold),
        Err(error) if error.code == crate::runtime::actor::TURN_HOLD_BUSY =>
            return (StatusCode::CONFLICT, detail_body("erro_permissao_ocupada", MSG_PERMISSION_BUSY, json!({}))),
        Err(_) => None,
    };
    let driver = crate::runtime::codex_terminal::pane_driver(&target.terminal, cell.pane_serial(), Some(ctx.st.term.clone()));
    let setting = matches!(action, PermissionAction::Set { .. });
    let sent = crate::permission_control::codex(&driver, action).await;
    if let Err(error) = &sent && crate::warn_limit::allow(Some(&ctx.name), &format!("codex_permission:{}", error.code)) {
        tracing::warn!(session = %ctx.name, code = %error.code, message = %error.message, "seletor de permissões do Codex falhou");
    }
    // O modo trocado vai ao arquivo da sessão: o rollout só o grava na próxima rodada, e adormecer antes
    // dela acordaria com o modo antigo, às vezes mais permissivo.
    let confirmed = sent.as_ref().ok().filter(|_| setting).and_then(|value| value["current"].as_str()).map(str::to_owned);
    if let (Some(mode), Some(dir)) = (confirmed, target.sidecar_dir.clone()) {
        let (name, key, app_pid) = (ctx.name.clone(), target.key.clone(), target.app_pid);
        let saved = tokio::task::spawn_blocking(move || crate::runtime::codex_sidecar::remember_permission(&dir, &name, &key, app_pid, &mode)).await;
        if !matches!(saved, Ok(Ok(true))) { tracing::warn!(session = %ctx.name, code = "codex_permission_unsaved", "o modo trocado no terminal não foi gravado no arquivo da sessão"); }
    }
    terminal_permission_answer(&sent)
}

#[cfg(test)]
mod tests {
    /// Skill com nome de controle do Codex continua no menu, com o sufixo das homônimas, e o controle fica com o nome.
    #[test]
    fn a_skill_named_like_a_codex_control_stays_reachable() {
        use crate::runtime::protocol::{Disposition, RuntimeReply};
        let catalog = serde_json::json!({"data":[{"skills":[
            {"name":"plan","path":"/skills/plan/SKILL.md","enabled":true,"description":"minha skill"},
            {"name":"review","path":"/skills/review/SKILL.md","enabled":true,"description":"outra"},
        ]}]});
        let sent = Ok(RuntimeReply { operation_id: String::new(), disposition: Disposition::Accepted, payload: catalog });
        let (_, commands) = super::commands_answer(&sent);
        let commands = commands.as_array().unwrap();
        let named = |name: &str| commands.iter().filter(|c| c["name"] == name).count();
        assert_eq!(named("plan"), 1, "/plan continua sendo o controle do Codex");
        assert!(commands.iter().any(|c| c["name"] == "plan" && c["source"] == "builtin"));
        let skill = commands.iter().find(|c| c["source"] == "skill" && c["name"].as_str().is_some_and(|n| n.starts_with("plan:")))
            .expect("a skill plan continua no menu com o sufixo");
        assert_eq!(skill["display"], format!("/{}", skill["name"].as_str().unwrap()));
        assert_eq!(named("review"), 1, "skill sem conflito fica com o próprio nome");
    }

    /// O arquivo que não deu para conferir é 503 com código, nunca a resposta de "não há arquivo".
    #[test]
    fn an_unchecked_sidecar_is_503_not_absent() {
        assert_eq!(super::sidecar_found("s", Ok(Ok(true))), Ok(true));
        assert_eq!(super::sidecar_found("s", Ok(Ok(false))), Ok(false));
        let (status, body) = super::sidecar_found("s", Ok(Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)))).unwrap_err();
        assert_eq!((status, body["detail"]["code"].as_str()), (axum::http::StatusCode::SERVICE_UNAVAILABLE, Some("codex_sidecar_check_failed")));
    }
}
