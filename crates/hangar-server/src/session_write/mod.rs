//! Rotas de escrita de sessão Claude e Codex. O Rust as reivindica na tabela (`table`) e decide por
//! pedido; `/input` e `/steer` (`input`), o controle (`control`) e `/answer` (`answer`) têm corpo no
//! Rust; as rotas só do Codex moram em `codex`. Sessão do Rust com corpo que a rota não aceita recebe
//! `erro_corpo_invalido` (`invalid_body`), nunca o repasse.
//!
//! Ordem fixa de `admit`: quem pede (dono, ou convidado na sessão do convite) → porta (`enter`) → entrada (`writable`) → decisão → corpo. A entrada
//! é procurada DEPOIS da porta: a achada antes de esperar pode ser a que o relançamento parou.
//! Repasse nunca acontece com o passe na mão: o `freeze` do Python fecha a porta e esperaria o
//! nosso próprio passe.
pub mod account;
pub mod answer;
pub mod bridge;
pub mod btw;
pub mod codex;
pub mod control;
pub mod engine;
pub mod handoff;
pub mod input;
pub(crate) mod delivery_timing;
pub mod limit_switch;
pub mod limit_switch_routes;
pub(crate) mod message_source;
mod model_effort;
pub mod permissions;
pub mod relaunch;
pub mod resume;
pub use hangar_session_base::session_write::table;
mod unowned;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Bytes, to_bytes};
use axum::extract::Request;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::Response;
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};

use crate::routes::{AppState, cors, who};
use crate::share::caller::Caller;
use crate::runtime::gateway::{RuntimeRegistry, WriteTarget};
use crate::runtime::ingress::{GateClosed, IngressPass};
pub use table::{Owner, Provider, WriteRoute, decide};

pub use hangar_core::http::detail_body;
pub(crate) use hangar_core::http::{BODY_LIMIT, busy_body, detail, json_response, too_large};
const INVALID_BODY_MSG: &str = "Pedido em formato inválido para esta rota; nada foi enviado.";
const UNHEALTHY_MSG: &str = "A sessão está com problema no Rust; tente de novo em instantes.";

/// O que a rota precisa para escrever: o passe mantém a porta aberta até o fim da escrita.
/// Marca do pedido interno em que outra sessão responde com o acesso do dono: não é a pessoa.
#[derive(Clone)]
pub(crate) struct NotThePerson;

pub(crate) struct Ctx {
    pub(crate) st: Arc<AppState>,
    pub(crate) name: String,
    pub(crate) target: WriteTarget,
    message: message_source::MessageContext,
    /// Quem escreve é a pessoa: nem convidado, nem a sessão-mãe respondendo por dentro do servidor (`answer_as_owner`).
    pub(crate) owner: bool,
    // Só segura a porta: o `Drop` a solta quando a escrita termina.
    pub(crate) _pass: IngressPass,
    parts: Parts,
}

impl Ctx {
    pub(crate) fn headers(&self) -> &axum::http::HeaderMap { &self.parts.headers }
    pub(crate) fn asks_approval(&self) -> bool { asks_approval(&self.parts.extensions) }
}


/// Entra na porta e SÓ ENTÃO procura a entrada; sem entrada o passe volta a sair (solto aqui).
pub async fn enter_then_find(runtime: &RuntimeRegistry, name: &str, wait: Duration) -> Result<Option<(IngressPass, WriteTarget)>, GateClosed> {
    let pass = runtime.ingress().enter(name, wait).await?;
    Ok(runtime.writable(name).await.map(|target| (pass, target)))
}

/// Nome da sessão em `/api/sessions/{name}/...`, já sem o escape da URL.
pub(crate) fn session_name(path: &str) -> Option<String> {
    let raw = path.strip_prefix("/api/sessions/")?.split('/').next().filter(|n| !n.is_empty())?;
    percent_decode_str(raw).decode_utf8().ok().map(|n| n.into_owned())
}

/// Decide quem atende. `Ok`: o Rust atende, com o passe na mão e o corpo já lido. `Err`: a resposta
/// pronta (recusa de quem não pode na sessão, recusa da porta fechada, ou a recusa do Rust).
pub(crate) async fn admit(st: &Arc<AppState>, peer: SocketAddr, req: Request, route: WriteRoute) -> Result<(Ctx, Bytes), Response> {
    let (_, who) = match who(st, peer, &req).await { Ok(value) => value, Err(e) => return Err(crate::auth::unavailable(e)) };
    let runtime = st.state.runtime.get().cloned();
    let name = session_name(req.uri().path()).filter(|n| who.as_ref().is_some_and(|c| c.can(n, req.method())));
    let Some(name) = name else { return Err(stranger(st, peer, req, who.as_ref()).await) };
    let message = match route {
        WriteRoute::Input | WriteRoute::Steer | WriteRoute::Answer =>
            message_source::MessageContext::request(st, &req, matches!(who, Some(Caller::Owner))),
        _ => Default::default(),
    };
    let owner = matches!(who, Some(Caller::Owner)) && !crate::telemetry_routes::guest(&req)
        && req.extensions().get::<NotThePerson>().is_none();
    if matches!(route, WriteRoute::Input | WriteRoute::Interrupt)
        && let Some(response) = orchestration_guard(st, &name, req.headers()).await {
        return Err(response);
    }
    let Some(runtime) = runtime else { return Err(no_runtime(req.headers())) };
    // Sem turno não há o que parar: o Esc não acorda a adormecida nem sobe a estacionada.
    if route == WriteRoute::Interrupt && let Some((status, body)) = control::parked_no_turn(&runtime, &name).await {
        let mut response = json_response(status, body);
        cors(req.headers(), response.headers_mut());
        return Err(response);
    }
    // A troca de agente à espera segurou a fila para o Codex: orientar ou "Enviar agora" entregaria ao Claude.
    if matches!(route, WriteRoute::Steer | WriteRoute::QueueSteer) && runtime.handoff_held(&name) {
        let mut response = json_response(StatusCode::CONFLICT, detail_body("session_transfer_busy", "a sessão está trocando de agente", json!({})));
        cors(req.headers(), response.headers_mut());
        return Err(response);
    }
    let (parts, body) = req.into_parts();
    let Ok(bytes) = to_bytes(body, BODY_LIMIT).await else { return Err(too_large(&parts.headers)) };
    // Aqui passam todas as rotas de texto, também para a sessão que abre ou dorme.
    let written = matches!(route, WriteRoute::Input | WriteRoute::Steer).then(|| input::parse_input(&bytes)).flatten();
    if route == WriteRoute::Input && let Some(body) = &written
        && let Some(response) = input::hold_child(st, &name, peer, &parts.headers, message, body).await { return Err(response); }
    let text = if route == WriteRoute::QueueEdit { control::parse_queue_text(&bytes) } else { written.map(|body| body.text) };
    let noted_at = crate::state::monitor::wall_now();
    if !owner && let Some(text) = &text { crate::owner_ask::guest_wrote(st, &name, Some(text), noted_at).await; }
    let shaped = table::body_ok(route, &bytes);
    let mut other=runtime.other_info(&name).await.is_some();
    if !other && runtime.asleep(&name).await.is_some(){other=runtime.ensure_other(&name).await.is_some();}
    if !other && let Some(response)=control::asleep_queue(&runtime,&name,route,st.write_gate_wait,&parts,&bytes).await {return Err(response);}
    let routed = route_write(&runtime, &name, route, st.write_gate_wait).await;
    if !owner && text.is_some() && matches!(routed, Write::Busy | Write::Failed(_)) { crate::owner_ask::guest_unwrote(st, &name, noted_at).await; }
    let handled = match routed {
        Write::Rust(_, _) if !shaped => Err(invalid_body(&parts.headers)),
        Write::Rust(pass_in, target) => return Ok((Ctx { st: st.clone(), name, target, message, owner, _pass: pass_in, parts }, bytes)),
        Write::Unowned if route == WriteRoute::Input => Err(message.scope(input::unowned_response(st, &name, peer, &parts.headers, &bytes)).await),
        // O Python não tem a rota de parar: sem agente do Rust no nome, a recusa é a mesma do Codex.
        Write::Unowned if route == WriteRoute::StopTask => Err(control::stop_unowned(&parts.headers)),
        Write::Unowned if !shaped && !matches!(route, WriteRoute::QueueEdit | WriteRoute::QueueReorder | WriteRoute::QueueSteer) => Err(invalid_body(&parts.headers)),
        Write::Unowned => {
            let (status, body) = unowned::refusal(st, &name, route, &bytes).await;
            let mut response = json_response(status, body);
            cors(&parts.headers, response.headers_mut());
            Err(response)
        }
        Write::Busy => {
            let mut response = json_response(StatusCode::CONFLICT, busy_body());
            cors(&parts.headers, response.headers_mut());
            Err(response)
        }
        Write::Opening(key) => Err(message.scope(input::opening_response(st, &name, &key, &parts.headers, &bytes)).await),
        Write::Asleep(key) => Err(message.scope(input::asleep_response(st, &name, &key, &parts.headers, &bytes)).await),
        Write::Failed(error) => {
            let params = if error.code == crate::machine_move::guard::MOVED { json!({"target": runtime.moved_to(&name)}) } else { json!({}) };
            let mut response = detail(failed_status(&error), &error.code, &error.message, params);
            cors(&parts.headers, response.headers_mut());
            Err(response)
        }
    };
    // A sessão que dorme ou abre guarda o texto na fila: a resposta do dono vale já.
    let taken = route == WriteRoute::Input && handled.as_ref().is_err_and(|response| response.status().is_success());
    if handled.is_err() && !taken && let Some(text) = &text { crate::groups::notice_hold::refused(&name, text); }
    if owner && taken && let Some(text) = text.filter(|text| input::queued(text) && crate::auto_continue::is_person(text)) {
        crate::owner_ask::answered(st, &name, noted_at).await;
    }
    handled
}

pub(crate) async fn orchestration_guard(st: &Arc<AppState>, name: &str, headers: &axum::http::HeaderMap) -> Option<Response> {
    if !name.ends_with("-orq") { return None; }
    let mut response = match crate::groups::orq::is_orchestrator(st, &[name.to_owned()]).await {
        Ok(names) if names.is_empty() => return None,
        Ok(_) => json_response(StatusCode::CONFLICT, detail_body("erro_sessao_orq",
            "o orquestrador não recebe mensagens; fale com o árbitro", serde_json::json!({}))),
        Err(_) => json_response(StatusCode::SERVICE_UNAVAILABLE, detail_body("orq_runs_unavailable",
            "não foi possível conferir as execuções", serde_json::json!({}))),
    };
    cors(headers, response.headers_mut());
    Some(response)
}

/// Servidor sem o registro de sessões (subiu sem `runtime_instance`): ele nunca vai existir nesta vida,
/// então o código não pede repetição. A subida em curso já é o `server_starting` do `startup::guard`,
/// porque o registro é ligado antes de a porta atender.
pub(crate) fn no_runtime(headers: &axum::http::HeaderMap) -> Response {
    let mut response = detail(StatusCode::SERVICE_UNAVAILABLE, "runtime_unavailable",
        "o servidor está sem o registro de sessões; nada foi enviado. Reinicie o Hangar.", json!({}));
    cors(headers, response.headers_mut());
    response
}

/// O convidado com login que o dono marcou para pedir aprovação (`asks_approval` no `guests.json`).
pub(crate) fn asks_approval(extensions: &axum::http::Extensions) -> bool {
    extensions.get::<crate::login_guests::gate::Login>().is_some_and(|login| login.guest.asks_approval)
}

/// O convidado marcado pedindo um modo em que o agente age sem perguntar: 403, nada muda.
pub(crate) fn guest_mode_refusal(asks_approval: bool, mode: Option<crate::session_open::PermissionMode>, headers: &axum::http::HeaderMap) -> Option<Response> {
    let mode = mode.filter(|mode| asks_approval && mode.acts_alone())?;
    let mut response = detail(StatusCode::FORBIDDEN, hangar_session_open_policy::GUEST_MODE_REFUSED,
        "o convidado não põe a sessão num modo que age sem pedir aprovação", json!({"mode": mode.name()}));
    cors(headers, response.headers_mut());
    Some(response)
}

/// Quem não é o dono numa rota só dele: a recusa do `stranger`, com o convidado que o porteiro pôs.
pub(crate) async fn not_owner(st: &AppState, peer: SocketAddr, req: Request) -> Response {
    let who = crate::share::caller::caller(&req).cloned();
    stranger(st, peer, req, who.as_ref()).await
}

/// Quem não pode escrever nesta sessão: o Python não tem mais as rotas, a recusa é daqui. Convidado
/// com login fora do alcance dele é 403 e não perde o login; desconhecido recebe o 401 contado.
pub(crate) async fn stranger(st: &AppState, peer: SocketAddr, req: Request, who: Option<&Caller>) -> Response {
    // Convidado de convite (8766) leva o código do convite; o de login (8765), o do convidado.
    if !matches!(who, Some(Caller::Guest(_))) || crate::routes::on_guest_port(&req) {
        return crate::routes::refuse_without_python(st, peer, req, who).await;
    }
    let mut response = detail(StatusCode::FORBIDDEN, "erro_fora_do_convidado", "fora do acesso do convidado", json!({}));
    cors(req.headers(), response.headers_mut());
    response
}

/// Recusa do Rust a uma sessão dele: esperar a conversa abrir ou a troca de vida acabar é 409; rota que não existe para a sessão
/// também, porque repetir não muda nada; o resto, 503.
pub(crate) fn failed_status(error: &crate::runtime::protocol::RuntimeError) -> StatusCode {
    if error.code == crate::runtime::codex_relaunch::STARTING || error.code == crate::runtime::gateway::ASLEEP_WAKING || error.code=="other_terminal_starting"
        || error.code == ROUTE_UNAVAILABLE || error.code == PROVIDER_UNKNOWN || error.code == "session_transfer_busy"
        || error.code == crate::machine_move::guard::BUSY || error.code == crate::machine_move::guard::MOVED { StatusCode::CONFLICT } else { StatusCode::SERVICE_UNAVAILABLE }
}

const ROUTE_UNAVAILABLE: &str = "session_route_unavailable";
const PROVIDER_UNKNOWN: &str = "runtime_provider_unknown";


/// Quem atende uma escrita. `Failed`: a sessão é do Rust e não pôde ser atendida (entrada doente,
/// Codex com terminal que não deu para adotar); a escrita nunca cai no Python.
/// `Opening`: texto para o Codex com terminal que ainda abre a conversa, com a chave da fila dela.
/// `Asleep`: texto para a sessão adormecida (ou acordando), com a chave da fila dela.
/// `Unowned`: nenhum agente do Rust no nome (shell, Codex cru, nome inexistente); a resposta é do `unowned`.
pub(crate) enum Write { Rust(IngressPass, WriteTarget), Unowned, Busy, Opening(String), Asleep(String), Failed(crate::runtime::protocol::RuntimeError) }

/// Porta, entrada e tabela, nessa ordem. O passe só volta com `Rust`: repasse nunca o segura. Sem
/// entrada, o Codex com terminal do Rust é adotado na hora (`adopt_now`) e a entrada procurada de novo;
/// Codex com terminal ainda abrindo a conversa: texto vira `Opening`, o resto espera (`codex_terminal_starting`);
/// sem nada a adotar, `Unowned`.
pub(crate) async fn route_write(runtime: &RuntimeRegistry, name: &str, route: WriteRoute, wait: Duration) -> Write {
    use crate::runtime::protocol::RuntimeError;
    // O acordar fecha a porta: o texto que chega no meio dele vai à fila, sem esperar a vida nova.
    if route == WriteRoute::Input && let Some(key) = runtime.waking_key_for_text(name) { return Write::Asleep(key); }
    let (pass_in, mut target) = match enter_then_find(runtime, name, wait).await {
        Err(GateClosed) => return Write::Busy,
        Ok(Some(found)) => found,
        // Já foi para outra máquina: fila nova aqui ninguém levaria.
        Ok(None) => if let Some(target) = runtime.moved_to(name) {
            return Write::Failed(RuntimeError::new(crate::machine_move::guard::MOVED, &format!("a sessão foi para {target}; escreva lá")));
        // Parada para ir a outra máquina: o texto entra na fila dela e vai junto; o resto espera a mudança.
        } else if let Some(key) = runtime.moving_away(name) {
            return match key.filter(|_| route == WriteRoute::Input) {
                Some(key) => Write::Asleep(key),
                None => Write::Failed(crate::machine_move::guard::busy()),
            };
        } else { match runtime.adopt_now(name).await {
            None => return Write::Unowned,
            // Adormecida: o texto vai à fila da chave dela e o acordar já corre à parte; o resto espera.
            Some(Err(error)) if error.code == crate::runtime::gateway::ASLEEP_WAKING => {
                if route != WriteRoute::Input { return Write::Busy; }
                if let Some(key) = runtime.waking_key_for_text(name) { return Write::Asleep(key); }
                if let Some(mark) = runtime.asleep(name).await { return Write::Asleep(mark.key); }
                // O acordar acabou nesse meio-tempo: a vida nova recebe.
                match enter_then_find(runtime, name, wait).await {
                    Err(GateClosed) => return Write::Busy,
                    Ok(Some(found)) => found,
                    Ok(None) => return Write::Failed(error),
                }
            }
            Some(Err(error)) if error.code=="other_terminal_starting" && route==WriteRoute::Input=> {return match runtime.other_opening_key(name).await {Some(key)=>Write::Opening(key),None=>Write::Failed(error)};}
            Some(Err(error)) if error.code == crate::runtime::codex_relaunch::STARTING && route == WriteRoute::Input => {
                return match runtime.codex_opening(name).await {
                    Some(Ok(key)) => Write::Opening(key),
                    Some(Err(other)) => Write::Failed(other),
                    None => Write::Failed(error),
                };
            }
            Some(Err(error)) => return Write::Failed(error),
            Some(Ok(())) => match enter_then_find(runtime, name, wait).await {
                Err(GateClosed) => return Write::Busy,
                Ok(Some(found)) => found,
                Ok(None) => return Write::Failed(RuntimeError::new("codex_terminal_unadopted", "o Codex com terminal foi adotado e fechou em seguida")),
            },
        } },
    };
    let Some(provider) = Provider::from_str(&target.provider) else {
        return Write::Failed(RuntimeError::new(PROVIDER_UNKNOWN, "a sessão tem um agente que o servidor não conhece; nada foi enviado"));
    };
    if decide(route, provider, target.terminal) == Owner::Refused {
        return Write::Failed(RuntimeError::new(ROUTE_UNAVAILABLE, "esta ação não existe para este tipo de sessão; nada foi enviado"));
    }
    // Sem retrato no teto da escrita, o ator está preso: nada que espere a resposta dele passa adiante.
    let mut unanswered = false;
    if target.busy {
        let settled = runtime.settle_busy(name, &target).await;
        unanswered = settled.is_none();
        target.healthy = settled.unwrap_or(false);
    }
    // Exceção da entrada doente: o modo de permissão do Codex sem terminal cujo processo caiu e não voltou
    // é lido e gravado no arquivo da sessão, e vale na próxima subida (como no Python).
    if !target.healthy && route == WriteRoute::CodexPermission && dead_headless_codex(&target).await { return Write::Rust(pass_in, target); }
    // Tirar, editar e mover na fila sem terminal mexem só na fila do ator, que atende com o agente fora do ar:
    // sem isto, a mensagem de uma sessão que não consegue reabrir não sai da fila. Sem pedir a reabertura aqui:
    // ela pararia o ator e cancelaria a ação já admitida; os outros caminhos de escrita e o SSE a pedem. Só com o
    // ator respondendo: preso, a ação ficaria esperando sem prazo.
    if !target.healthy && !target.terminal && !unanswered && route.queue_only() && actor_answers(&target).await {
        return Write::Rust(pass_in, target);
    }
    if !target.healthy {
        // O 503 fica; a reabertura que o Python fazia antes de entregar é pedida agora.
        runtime.request_reopen(name);
        return Write::Failed(RuntimeError::new("runtime_unhealthy", UNHEALTHY_MSG));
    }
    Write::Rust(pass_in, target)
}

/// O ator devolve o retrato: vivo, mesmo com o agente fora do ar. Encerrado, a escrita vai ao 503 com reabertura.
async fn actor_answers(target: &WriteTarget) -> bool {
    matches!(tokio::time::timeout(std::time::Duration::from_secs(1), target.handle.snapshot()).await, Ok(Ok(_)))
}

async fn dead_headless_codex(target: &WriteTarget) -> bool {
    target.provider == "codex" && !target.terminal && target.handle.view().await.is_ok_and(|view| view["alive"] == false)
}


/// Recusa por sessão ocupada (trocando de agente ou nas frases do `_OCUPADA`); `None` = outra recusa.
pub(crate) fn busy_refusal(error: &crate::runtime::protocol::RuntimeError) -> Option<(StatusCode, Value)> {
    if error.code == "session_transfer_busy" { return Some((StatusCode::CONFLICT, busy_body())); }
    if let Some(refused) = guest_refusal(error) { return Some(refused); }
    crate::runtime::claude_reopen::busy_message(&error.code).map(|message| (StatusCode::CONFLICT, detail_body(&error.code, message, json!({}))))
}

/// Troca de vida recusada por não saber de quem é a sessão (503, tente de novo) ou que reabriu sem o convidado (500).
pub(crate) fn guest_refusal(error: &crate::runtime::protocol::RuntimeError) -> Option<(StatusCode, Value)> {
    let status = match error.code.as_str() {
        crate::login_guests::gate::GUESTS_UNREADABLE => StatusCode::SERVICE_UNAVAILABLE,
        "guest_life_unknown" | "guest_life_unsaved" | "guest_owner_missing" => StatusCode::INTERNAL_SERVER_ERROR,
        _ => return None,
    };
    Some((status, detail_body(&error.code, &error.message, json!({}))))
}

/// Corpo que a rota do Rust não aceita: 422 com código, nunca o repasse ao Python.
pub(crate) fn invalid_body(headers: &axum::http::HeaderMap) -> Response {
    let mut response = detail(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", INVALID_BODY_MSG, json!({}));
    cors(headers, response.headers_mut());
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::protocol::RuntimeError;

    /// Achado 2 da revisão: recusa que repetir não muda é 409, nunca o 503 de "tente de novo".
    #[test]
    fn permanent_refusals_are_409_and_unhealthy_stays_503() {
        for code in [ROUTE_UNAVAILABLE, PROVIDER_UNKNOWN] { assert_eq!(failed_status(&RuntimeError::new(code, "x")), StatusCode::CONFLICT, "{code}"); }
        assert_eq!(failed_status(&RuntimeError::new("runtime_unhealthy", "x")), StatusCode::SERVICE_UNAVAILABLE);
    }

    /// Com o ator antigo já desligado, a troca de vida chega como falha da adoção: o 409 é o mesmo do ator vivo.
    #[test]
    fn transfer_busy_from_adoption_is_409_like_busy_refusal() {
        let error = RuntimeError::new("session_transfer_busy", "x");
        assert_eq!(failed_status(&error), StatusCode::CONFLICT);
        assert_eq!(busy_refusal(&error).map(|(status, _)| status), Some(StatusCode::CONFLICT));
    }
}
