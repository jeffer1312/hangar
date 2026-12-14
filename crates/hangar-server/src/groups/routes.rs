//! Rotas de grupo com as respostas do Python (`api.py`: `pair_session`, `unpair_session`,
//! `group_message`, `pair_contract`; o grupo entre máquinas mora em `federation.rs` e o par 1:1
//! antigo em `legacy.rs`). O convidado é recusado pelo porteiro e quem não é o dono, aqui; sem
//! pastas de grupo, 503 com código. Corpo que o Rust não aceita é 422 `erro_corpo_invalido`.
//! Texto do protocolo, avisos e chamadas a outra máquina saem depois de soltar o lock do grupo.
//!
//! `/pair` e `DELETE /pair` seguram a porta de entrada da sessão até gravar o grupo (um rename não
//! grava o nome velho por cima) e a soltam antes dos avisos: o aviso à própria sessão passa pela
//! porta de novo e, com o passe na mão, travaria contra um fechamento que espera esse passe.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Bytes, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::text::{ContractLine, Kind, TextArgs, protocol_text};
use super::local::{JoinRefusal, Snapshot, is_remote};
use super::orq::{is_orchestrator, list_unavailable};
use super::service::{GroupError, GroupService, JoinOutcome, JoinOwned, PromoteError};
use crate::routes::{AppState, cors, gate, pass_any};
use crate::runtime::ingress::IngressPass;
use crate::session_write::input::{deliver_text, json_content_type};
use crate::session_write::message_source::MessageContext;
use crate::session_write::{BODY_LIMIT, busy_body, detail_body, invalid_body, json_response, session_name, too_large};
use crate::transcript::py::{py_repr, py_str};

pub(super) use super::text::PREFIX;
/// Toda recusa `Mix` vem do par 1:1 antigo com outra máquina (sidecar sem `fed`), que ainda não virou grupo.
pub(super) const MIX_MSG: &str = "sessão em par 1:1 antigo com outra máquina não entra em grupo local nem recebe outro par; desfaça e refaça o par ou atualize o Hangar da outra máquina";
const ORQ_MSG: &str = "o orquestrador não recebe mensagens; fale com o árbitro";
/// `_group_unavailable` do Python.
const UNAVAILABLE_MSG: &str = "os grupos estão indisponíveis agora";
pub(crate) const STORM_MAX: usize = 5;
pub(crate) const STORM_WINDOW: Duration = Duration::from_secs(60);

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/sessions/{name}/pair", post(pair).delete(unpair).fallback(pass_any))
        .route("/api/sessions/{name}/group-message", post(group_message).fallback(pass_any))
        .route("/api/sessions/{name}/pair/contract", get(contract).put(super::fed_notice::session_contract_put).fallback(pass_any))
        .route("/api/sessions/{name}/pair/tag", put(super::tag::session_put).fallback(pass_any))
        .route("/api/sessions/{name}/pair-remote", post(super::legacy::pair_remote).fallback(pass_any))
        .route("/api/sessions/{name}/unpair-remote", post(super::legacy::unpair_remote).fallback(pass_any))
        .route("/api/sessions/{name}/group", get(super::federation::session_group).fallback(pass_any))
        .route("/api/sessions/{name}/linked-interrupt", post(linked_interrupt).fallback(pass_any))
        .route("/api/sessions/{name}/linked-child-status", post(linked_child_status).fallback(pass_any))
        .route("/api/sessions/{name}/linked-child-answer", post(linked_child_answer).fallback(pass_any))
        .route("/api/groups/{gid}", get(super::federation::get_record).put(super::federation::put_record))
        .route("/api/groups/{gid}/ops", post(super::federation::ops))
        .route("/api/groups/{gid}/unshared-check", post(super::federation::unshared_check))
        .route("/api/groups/{gid}/deliver", post(super::fed_notice::deliver))
        .route("/api/groups/{gid}/contract", get(super::fed_notice::owner_contract).put(super::fed_notice::owner_contract))
        .route("/api/groups/{gid}/tag", put(super::tag::owner_put))
}

/// Pedido do dono que o Rust atende, com o corpo já lido.
pub(super) struct Asked {
    pub(super) st: Arc<AppState>,
    pub(super) groups: Arc<GroupService>,
    pub(super) name: String,
    pub(super) message: MessageContext,
    parts: Parts,
    bytes: Bytes,
}

/// Pedido que chegou pela ponte privada: o Python já autorizou quem pediu. O que a rota repassaria
/// ao Python volta como erro, porque lá ele pediria à ponte de novo.
#[derive(Clone, Copy)]
pub(crate) struct Bridged;

fn relay_refused() -> Response {
    json_response(StatusCode::INTERNAL_SERVER_ERROR, detail_body("erro_grupo_indisponivel",
        UNAVAILABLE_MSG, json!({"detalhe": "groups_bridge_relay"})))
}

impl Asked {
    pub(super) async fn take(st: Arc<AppState>, peer: SocketAddr, req: Request) -> Result<Asked, Response> {
        let bridged = req.extensions().get::<Bridged>().is_some();
        let (_, owner) = match gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return Err(crate::auth::unavailable(e)) };
        // O Python não tem mais estas rotas: quem não é o dono recebe a recusa daqui.
        let Some(name) = session_name(req.uri().path()).filter(|_| owner || bridged) else {
            return Err(crate::routes::refuse_without_python(&st, peer, req, None).await);
        };
        let Some(groups) = st.groups.clone() else {
            if bridged { return Err(relay_refused()); }
            let mut response = json_response(StatusCode::SERVICE_UNAVAILABLE, detail_body("erro_grupo_indisponivel",
                UNAVAILABLE_MSG, json!({"detalhe": "groups_bridge_off"})));
            cors(req.headers(), response.headers_mut());
            return Err(response);
        };
        let mut message = MessageContext::request(&st, &req, owner);
        // A CLI antiga usa o token do dono mesmo em sessões de convidados.
        if matches!(req.uri().path().rsplit('/').next(), Some("pair" | "group-message"))
            && message.wire_source() == "unknown"
            && !crate::telemetry_hooks::terminal::owner_in(&st, &name)
        {
            message = MessageContext::default();
        }
        let (parts, body) = req.into_parts();
        let Ok(bytes) = to_bytes(body, BODY_LIMIT).await else { return Err(too_large(&parts.headers)) };
        Ok(Asked { st, groups, name, message, parts, bytes })
    }

    pub(super) fn automatic(&self) -> MessageContext {
        self.message.with_source(hangar_telemetry::events::MessageSource::Hangar)
    }

    /// Corpo estrito como o `_StrictBody`; o que não casa (campo a mais, tipo errado, surrogate
    /// solto) é 422 daqui: repassar ao Python faria ele pedir a esta rota de novo pela ponte.
    pub(super) fn body<T: DeserializeOwned>(&self) -> Result<T, Response> {
        json_content_type(&self.parts.headers).then(|| serde_json::from_slice(&self.bytes).ok()).flatten()
            .ok_or_else(|| invalid_body(&self.parts.headers))
    }

    pub(super) fn reply(&self, status: StatusCode, body: Value) -> Response {
        let mut response = json_response(status, body);
        cors(&self.parts.headers, response.headers_mut());
        response
    }

    pub(super) fn refuse(&self, status: StatusCode, code: &str, msg: &str, params: Value) -> Response {
        self.reply(status, detail_body(code, msg, params))
    }

    /// `_transfer_guard`/`_transfer_check`: troca de agente em curso recusa com o código do Python.
    /// O passe devolvido segura a porta (rename, troca de conta esperam por ele); sem runtime, nenhum.
    pub(super) async fn enter(&self) -> Result<Option<IngressPass>, Response> {
        let Some(runtime) = self.st.state.runtime.get() else { return Ok(None) };
        match runtime.ingress().enter(&self.name, self.st.write_gate_wait).await {
            Ok(pass) => Ok(Some(pass)),
            Err(_) => Err(self.reply(StatusCode::CONFLICT, busy_body())),
        }
    }

    /// `_recusa_orq` para cada nome; a pergunta que falha nunca vira "não é orquestrador".
    pub(super) async fn orchestrator(&self, names: &[String]) -> Option<Response> {
        match is_orchestrator(&self.st, names).await {
            Ok(found) if found.is_empty() => None,
            Ok(_) => Some(self.refuse(StatusCode::CONFLICT, "erro_sessao_orq", ORQ_MSG, json!({}))),
            Err(failed) => Some(self.reply(StatusCode::SERVICE_UNAVAILABLE, json!({"detail": failed}))),
        }
    }

    /// Erro de disco no grupo: o 500 do FastAPI para exceção não tratada, com a causa no diário.
    pub(super) fn store_failed(&self, error: &GroupError) -> Response {
        tracing::error!(code = "groups_store_failed", session = %self.name, %error, "groups: o grupo não foi lido ou gravado");
        self.st.diag.report("rust.groups_store_failed", &self.name, "groups_store_failed", "o grupo não foi lido ou gravado no disco");
        self.internal_error()
    }

    /// Volta o grupo ao de antes do join. Se o disco falha, o 500 do Python (o `pair.restore` dele
    /// levantava): responder "desfeito" seria mentira.
    pub(super) async fn restore(&self, before: Snapshot) -> Result<(), Response> {
        let Err(error) = self.groups.restore(before).await else { return Ok(()) };
        tracing::error!(code = "groups_restore_failed", session = %self.name, error = &error as &dyn std::error::Error, "groups: o pareamento não foi desfeito por inteiro");
        self.st.diag.report("rust.groups_restore_failed", &self.name, "groups_restore_failed", "o pareamento não voltou ao estado anterior");
        Err(self.internal_error())
    }

    fn internal_error(&self) -> Response {
        let mut response = (StatusCode::INTERNAL_SERVER_ERROR, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], "Internal Server Error").into_response();
        cors(&self.parts.headers, response.headers_mut());
        response
    }
}

/// Provedor de cada sessão viva (`registry.list()`): o retrato de até 2 s e, faltando alguém de
/// `wanted`, uma descoberta nova (como o `_cached_info_sync`).
pub(crate) async fn providers(st: &AppState, wanted: &[String]) -> Result<BTreeMap<String, String>, Value> {
    let failed = |e: crate::list::bridge::ListError| list_unavailable(e.code);
    // Pela ponte do Python, a descoberta local basta: o retrato pediria os fatos a ele.
    let pick = |r: &hangar_api::session::SessionRow| (r.name.clone(), r.provider.clone());
    let mut found: BTreeMap<String, String> = if super::bridge::current().is_some() {
        st.list.discover(None).await.map_err(failed)?.iter().map(pick).collect()
    } else { st.list.snapshot().await.map_err(failed)?.rows.iter().map(pick).collect() };
    if wanted.iter().any(|n| !found.contains_key(n)) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        found.extend(st.list.discover(Some(now)).await.map_err(failed)?.iter().map(|r| (r.name.clone(), r.provider.clone())));
    }
    Ok(found)
}

/// `_erro_texto`: o `msg` do envelope, ou o texto cru.
pub(super) fn error_text(e: &Value) -> String {
    match e {
        Value::Object(map) => map.get("msg").map_or_else(|| "None".to_owned(), py_str),
        other => py_str(other),
    }
}

pub(crate) fn failures_text(errs: &[Value]) -> String {
    errs.iter().map(|x| format!("{}: {}", py_str(&x["sessao"]), error_text(&x["erro"]))).collect::<Vec<_>>().join("; ")
}

pub(super) fn envelope(code: &str, msg: String, params: Value) -> Value { json!({"code": code, "params": params, "msg": msg}) }

/// Endereços dos pares externos; sem as lojas de convite, nenhum (todo remoto é máquina própria).
pub(crate) fn outside_addresses(st: &AppState) -> HashSet<String> {
    st.share.as_ref().map(|s| s.pairs.addresses()).unwrap_or_default()
}

pub(crate) const ORQ_OUTSIDE_CODE: &str = "erro_grupo_orq_par_externo";
pub(crate) const ORQ_OUTSIDE_MSG: &str = "grupo de orquestração não aceita sessão de fora: os executores entram e saem o tempo todo";
/// Árbitro sozinho no `orq`: recusa com aviso próprio, e o grupo dele fica.
pub(crate) const ORQ_ARBITER_CODE: &str = "erro_par_externo_orq";
pub(crate) const ORQ_ARBITER_MSG: &str = "a sessão é árbitra de uma orquestração e não pareia com outra máquina";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairBody {
    #[serde(default)] peer: String,
    #[serde(default)] peers: Vec<String>,
    #[serde(default)] task: String,
    #[serde(default)] replace_task: bool,
    // Sem efeito, como no Python: o corpo estrito ainda o aceita.
    #[serde(default, rename = "notify_members")] _notify_members: bool,
    #[serde(default)] orq: bool,
    /// Os `peers` viram filhas ligadas desta sessão: as que ela acabou de criar ou uma já aberta (`pair` com `link`).
    #[serde(default)] link: bool,
    /// A tarefa da filha já aberta, entregue depois da ligação (só com `link`).
    #[serde(default)] initial_prompt: String,
    /// Os `peers` acabaram de abrir (só a abertura manda): sem isto, `link` liga sessão já aberta.
    #[serde(default)] just_opened: bool,
}

pub(super) async fn pair(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let asked = match Asked::take(st, peer, req).await { Ok(a) => a, Err(response) => return response };
    let body = match asked.body::<PairBody>() { Ok(body) => body, Err(refused) => return refused };
    let raw = if !body.peers.is_empty() { body.peers } else if !body.peer.is_empty() { vec![body.peer] } else { Vec::new() };
    let mut others: Vec<String> = Vec::new();
    for p in raw.into_iter().filter(|p| !p.is_empty()) {
        // Membro de fora não tem sidecar aqui: entrar com ele é entrar no grupo da ponta daqui.
        // Assim ele nunca chega à federação, que é só de máquina própria.
        let p = asked.st.share.as_ref().and_then(|s| s.pairs.by_address(&p)).map_or(p, |r| r.local_session);
        if !others.contains(&p) { others.push(p); }
    }
    let held = match asked.enter().await { Ok(held) => held, Err(busy) => return busy };
    let name = asked.name.clone();
    if others.is_empty() && !body.orq {
        return asked.refuse(StatusCode::BAD_REQUEST, "erro_peer_nao_informado", "informe peer ou peers", json!({}));
    }
    if others.contains(&name) {
        return asked.refuse(StatusCode::BAD_REQUEST, "erro_autopareamento", "não dá pra parear uma sessão com ela mesma", json!({}));
    }
    let prompt = body.initial_prompt.trim().to_owned();
    if !prompt.is_empty() && !body.link {
        return asked.refuse(StatusCode::BAD_REQUEST, "erro_tarefa_sem_link", "a tarefa só vai com a ligação (link)", json!({}));
    }
    if body.link && others.is_empty() {
        return asked.refuse(StatusCode::BAD_REQUEST, "erro_link_sem_alvo", "a ligação precisa da sessão que vira filha", json!({}));
    }
    let everyone: Vec<String> = std::iter::once(name.clone()).chain(others.iter().cloned()).collect();
    if let Some(refused) = asked.orchestrator(&everyone).await { return refused; }
    let mut federated = others.iter().any(|o| is_remote(o));
    let mut legacy = Vec::new();
    for n in &everyone {
        if federated { break; }
        match asked.groups.link(n).await {
            // Sessão daqui num grupo entre máquinas: entrar nele é pedir à dona dele.
            Ok(Some(s)) if s.fed.is_some() => federated = true,
            Ok(Some(s)) if s.peers.iter().any(|p| is_remote(p)) => legacy.push(n.clone()),
            Ok(_) => {}
            // Ilegível não é solta: o par a gravaria por cima.
            Err(error) => return asked.store_failed(&error),
        }
    }
    let mut held = held;
    if !federated && !legacy.is_empty() {
        // Par 1:1 antigo: converte antes, sem o passe (a conversão fala com a outra máquina).
        drop(held);
        super::convert::run(&asked.st, &asked.groups, &legacy).await;
        held = match asked.enter().await { Ok(held) => held, Err(busy) => return busy };
        for n in &legacy {
            match asked.groups.link(n).await {
                Ok(s) => if s.is_some_and(|s| s.fed.is_some()) { federated = true; break; },
                Err(error) => return asked.store_failed(&error),
            }
        }
    }
    let adopting = body.link && !body.just_opened;
    if adopting && federated {
        let msg = if others.iter().any(|o| is_remote(o)) {
            "só sessão desta máquina, já aberta, vira filha ligada; a de outra máquina, abra ligada por new_session"
        } else {
            "o grupo desta sessão ou da filha junta máquinas: ligar sessão já aberta só vale fora dele"
        };
        return asked.refuse(StatusCode::BAD_REQUEST, "erro_link_remoto_existente", msg, json!({}));
    }
    if adopting && let Some(refused) = adoption_refusal(&asked, &others).await { return refused; }
    if federated {
        return super::federation::pair(asked, held, others, body.task, body.replace_task, body.orq, body.link).await;
    }
    let harness = match providers(&asked.st, &everyone).await {
        Ok(h) => h,
        Err(failed) => return asked.reply(StatusCode::SERVICE_UNAVAILABLE, json!({"detail": failed})),
    };
    let missing = everyone.iter().filter(|n| !harness.contains_key(*n)).cloned().collect::<Vec<_>>().join(", ");
    if !missing.is_empty() {
        return asked.refuse(StatusCode::NOT_FOUND, "erro_sessao_nao_encontrada_detalhe", &format!("sessão não encontrada: {missing}"), json!({"detalhe": missing}));
    }
    let outside = outside_addresses(&asked.st);
    let children = if body.link { others.clone() } else { Vec::new() };
    let joined = asked.groups.join(JoinOwned { name, others, task: body.task, replace_task: body.replace_task, harness: harness.clone(),
        orq: body.orq, outside, linked: body.link }).await;
    let JoinOutcome { members, gid, task, orq, newcomers, before, promotion_warning } = match joined {
        Ok(outcome) => outcome,
        Err(GroupError::Refused(JoinRefusal::Mix)) => return asked.refuse(StatusCode::BAD_REQUEST, "erro_pareamento_mistura_cross", MIX_MSG, json!({})),
        Err(GroupError::Refused(JoinRefusal::OrqOutside)) => return asked.refuse(StatusCode::CONFLICT, ORQ_OUTSIDE_CODE, ORQ_OUTSIDE_MSG, json!({})),
        Err(GroupError::Refused(JoinRefusal::TaskConflict { existing })) => return asked.refuse(StatusCode::CONFLICT, "erro_pareamento_tarefa_existente",
            &format!("o grupo já tem tarefa: {} — repita com --substituir-tarefa pra trocar", py_repr(&json!(existing))), json!({"existente": existing})),
        // Só a ligação chega aqui: o `join` local não recusa `orq` de outro jeito.
        Err(GroupError::Refused(JoinRefusal::Orq)) => return asked.refuse(StatusCode::CONFLICT, "erro_link_orq",
            "grupo de orquestração não recebe sessão ligada", json!({})),
        Err(GroupError::Orq(PromoteError::Conflict(text))) => return asked.refuse(StatusCode::CONFLICT, "erro_orq_arquivo_mudou", &text, json!({})),
        Err(GroupError::Orq(PromoteError::ConflictWithRemaining { message, names })) => return asked.refuse(
            StatusCode::CONFLICT, "erro_orq_arquivo_mudou", &message, json!({"nao_sairam": names})),
        Err(GroupError::Orq(PromoteError::Unavailable(code))) => return asked.refuse(StatusCode::SERVICE_UNAVAILABLE,
            "erro_grupo_indisponivel", UNAVAILABLE_MSG, json!({"detalhe": code})),
        Err(error) => return asked.store_failed(&error),
    };
    drop(held);
    if !children.is_empty() {
        super::link_orphans::relinked(&asked.st, &children).await;
        record_linked(&asked.st, children.clone(), adopting).await;
    }
    let undelivered = if prompt.is_empty() { Vec::new() } else { deliver_linked_task(&asked.st, &asked.name, &children, &harness, &prompt).await };
    // Só quem estava solto recebe o protocolo; grupo de orquestração não recebe nada. A ligação também
    // não: o protocolo viraria um turno a mais da filha, pago pelo pai.
    let notices = if orq || body.link { Vec::new() } else { newcomers };
    let contract = asked.groups.contract_path(&gid);
    let inside: BTreeMap<String, String> = harness.into_iter().filter(|(n, _)| members.contains(n)).collect();
    let mut errs = Vec::new();
    for m in &notices {
        let args = TextArgs { me: m.clone(), others: members.iter().filter(|x| *x != m).cloned().collect(), task: task.clone(),
            contract: ContractLine { path: Some(contract.clone()), remote_owner: None }, harness: inside.clone(), ..Default::default() };
        let sent = match protocol_text(Kind::Group, &args) {
            Ok(text) => asked.automatic().scope(deliver_text(&asked.st, m, &text)).await,
            Err(failed) => Err(failed),
        };
        if let Err(e) = sent { errs.push(json!({"sessao": m, "erro": e})); }
    }
    if !notices.is_empty() && errs.len() == notices.len() {
        // Ninguém avisado: grupo fantasma. Volta ao que era antes do join.
        if let Err(failed) = asked.restore(before).await { return failed; }
        let msg = format!("pareamento desfeito: falha ao avisar as sessões ({})", failures_text(&errs));
        return asked.refuse(StatusCode::BAD_GATEWAY, "erro_pareamento_desfeito", &msg, json!({"avisos": errs}));
    }
    // Falhar aqui só deixa o membro novo invisível para quem é de fora: o lado seguro, mas visível.
    let denied = match &asked.st.share { Some(share) => crate::share::pair_routes::grant_members(share, &members).await, None => Vec::new() };
    let warning = if let Some(message) = promotion_warning {
        envelope("erro_orq_promocao_sem_identidade", format!("o grupo ficou, mas o time não foi promovido: {message}"),
            json!({"sessao": asked.name, "grupo": gid, "detalhe": message}))
    } else if errs.is_empty() { access_warning(&denied) } else {
        envelope("erro_pareamento_aviso_parcial", format!("aviso falhou em: {}", failures_text(&errs)), json!({"avisos": errs, "acesso": denied}))
    };
    let warning = if undelivered.is_empty() { warning } else {
        envelope("erro_link_tarefa_nao_entregue", format!("ligada, mas a tarefa não chegou: {}", failures_text(&undelivered)),
            json!({"avisos": undelivered, "anterior": warning}))
    };
    asked.reply(StatusCode::OK, json!({"ok": true, "members": members, "gid": gid, "warning": warning}))
}

/// Sessão já aberta que não vira filha de quem chama: já tem outro pai, ou é ancestral dele (as respostas
/// iriam e voltariam entre as duas sem parar).
async fn adoption_refusal(asked: &Asked, others: &[String]) -> Option<Response> {
    for other in others {
        match asked.groups.link(other).await {
            Ok(s) => if let Some(parent) = s.as_ref().and_then(super::model::Sidecar::linked_parent).filter(|p| *p != asked.name) {
                return Some(asked.refuse(StatusCode::CONFLICT, "erro_link_ja_tem_pai",
                    &format!("'{other}' já é filha ligada de '{parent}'"), json!({"pai": parent})));
            },
            Err(error) => return Some(asked.store_failed(&error)),
        }
    }
    let mut current = asked.name.clone();
    // ponytail: teto de profundidade; cadeia mais longa que isto não existe na prática.
    for _ in 0..32 {
        let parent = match asked.groups.link(&current).await {
            Ok(s) => s.as_ref().and_then(super::model::Sidecar::linked_parent).map(str::to_owned),
            Err(error) => return Some(asked.store_failed(&error)),
        };
        let Some(parent) = parent else { return None };
        if others.contains(&parent) {
            return Some(asked.refuse(StatusCode::CONFLICT, "erro_link_ciclo",
                &format!("'{parent}' é pai (direto ou acima) desta sessão; ligá-la como filha fecharia um ciclo"), json!({"pai": parent})));
        }
        current = parent;
    }
    None
}

/// A tarefa da filha já aberta: com a linha de filha na frente quando o provedor devolve a resposta sozinho,
/// como na abertura (`session_open::prefix_child_line`); sem ela, como recado do pai.
async fn deliver_linked_task(st: &AppState, parent: &str, children: &[String], harness: &BTreeMap<String, String>, prompt: &str) -> Vec<Value> {
    let mut failed = Vec::new();
    for child in children {
        let text = if harness.get(child).is_some_and(|p| super::link_return::returnable(p)) {
            hangar_delegation::guidance::with_child_prefix(parent, prompt)
        } else {
            format!("[de: {parent}] {prompt}")
        };
        if let Err(e) = deliver_text(st, child, &text).await { failed.push(json!({"sessao": child, "erro": e})); }
    }
    failed
}

/// Acesso de fora não gravado ao membro novo; `Null` sem falha.
pub(super) fn access_warning(denied: &[String]) -> Value {
    if denied.is_empty() { return Value::Null; }
    tracing::warn!(code = ACCESS_FAILED, failed = denied.len(), "groups: acesso de fora ao membro novo não gravado");
    envelope(ACCESS_FAILED, format!("o acesso de quem é de fora não foi gravado para: {}", denied.join("; ")), json!({"acesso": denied}))
}

pub(super) const ACCESS_FAILED: &str = "erro_grupo_acesso_externo_falhou";

/// `linked_at` das filhas em `link-returns.json`. Falhar não desfaz a ligação, que já está no grupo.
pub(super) async fn record_linked(st: &AppState, children: Vec<String>, adopted: bool) {
    let dir = st.hangar_dir.clone();
    let now = crate::state::monitor::wall_now();
    let first = children.first().cloned().unwrap_or_default();
    let written = super::link_state::blocking(move || super::link_state::record_linked(&dir, &children, now, adopted)).await;
    if let Err(error) = written {
        tracing::warn!(code = "erro_link_registro", error = &error as &dyn std::error::Error, "groups: linked_at da filha não gravado");
        // Sem `linked_at` o retorno da filha não acha o começo: a falha vai ao diário, visível.
        st.diag.report("rust.groups_link_record_failed", &first, "erro_link_registro", "linked_at da filha não gravado; a ligação vale");
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkedInterruptBody { parent: String }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkedChildStatusBody {
    parent: String,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    answer_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkedChildAnswerBody {
    parent: String,
    interaction_id: String,
    #[serde(default)]
    answers: Option<Vec<Value>>,
    #[serde(default)]
    replies: Option<Vec<String>>,
}

/// `POST /api/sessions/{name}/linked-interrupt`: o pai de outra máquina (`srv::nome`) para o turno da filha
/// daqui. Só o arquivo de grupo desta máquina diz se ela é filha dele; passou, é o `/interrupt` de sempre.
pub(super) async fn linked_interrupt(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let asked = match Asked::take(st, peer, req).await { Ok(a) => a, Err(response) => return response };
    let body = match asked.body::<LinkedInterruptBody>() { Ok(body) => body, Err(refused) => return refused };
    let link = match asked.groups.link(&asked.name).await { Ok(link) => link, Err(error) => return asked.store_failed(&error) };
    // O pai só vale ainda no grupo da filha (`linked_parent`).
    if link.as_ref().and_then(super::model::Sidecar::linked_parent) != Some(body.parent.as_str()) {
        return asked.refuse(StatusCode::FORBIDDEN, "erro_interromper_nao_ligada",
            &format!("'{}' não é filha ligada a '{}' (aberta por ela com new_session `link`)", asked.name, body.parent), json!({}));
    }
    let mut forward = Request::builder().method(axum::http::Method::POST)
        .uri(format!("/api/sessions/{}/interrupt", super::exit::segment(&asked.name)));
    for (key, value) in &asked.parts.headers { forward = forward.header(key, value); }
    let Ok(forward) = forward.body(axum::body::Body::empty()) else { return invalid_body(&asked.parts.headers) };
    crate::session_write::control::interrupt(State(asked.st.clone()), ConnectInfo(peer), forward).await
}

/// `POST /api/sessions/{name}/linked-child-status`: o pai de outra máquina (`srv::nome`) lê o estado e a
/// resposta paginada da filha ligada nesta máquina.
pub(super) async fn linked_child_status(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let asked = match Asked::take(st, peer, req).await { Ok(a) => a, Err(response) => return response };
    let body = match asked.body::<LinkedChildStatusBody>() { Ok(body) => body, Err(refused) => return refused };
    let link = match asked.groups.link(&asked.name).await { Ok(link) => link, Err(error) => return asked.store_failed(&error) };
    if link.as_ref().and_then(super::model::Sidecar::linked_parent) != Some(body.parent.as_str()) {
        return asked.refuse(StatusCode::FORBIDDEN, "erro_nao_ligada",
            &format!("'{}' não é filha ligada a '{}' (aberta por ela com new_session `link`)", asked.name, body.parent), json!({}));
    }
    let st_ev = asked.st.clone();
    let child_ev = asked.name.clone();
    match crate::mcp::tools::local_child_status(
        &asked.st,
        &asked.name,
        body.offset.unwrap_or(0),
        body.answer_key.as_deref(),
        |listed| async move { crate::mcp::tools::direct_child_events(&st_ev, &child_ev, listed, peer).await },
    )
    .await
    {
        Ok(value) => asked.reply(StatusCode::OK, value),
        Err(refusal) => {
            let (code, msg) = refusal.split_once(": ").unwrap_or(("child_status_failed", refusal.as_str()));
            let status = match code {
                "child_status_cursor_expired" => StatusCode::CONFLICT,
                "child_status_list_failed" | "child_status_returns_unreadable" => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::BAD_GATEWAY,
            };
            asked.refuse(status, code, msg, json!({}))
        }
    }
}

/// `POST /api/sessions/{name}/linked-child-answer`: o pai de outra máquina (`srv::nome`) responde a pergunta
/// (`AskUserQuestion`) aberta na filha ligada nesta máquina, por `answers` (MCP) ou `replies` (`hangar-send --responder`).
pub(super) async fn linked_child_answer(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let asked = match Asked::take(st, peer, req).await { Ok(a) => a, Err(response) => return response };
    let body = match asked.body::<LinkedChildAnswerBody>() { Ok(body) => body, Err(refused) => return refused };
    let refuse_unsent = |status: StatusCode, code: &str, msg: &str| {
        let mut payload = detail_body(code, msg, json!({"maybe_sent": false}));
        if let Some(map) = payload.as_object_mut() {
            map.insert("maybe_sent".into(), Value::Bool(false));
        }
        asked.reply(status, payload)
    };
    if body.answers.is_some() == body.replies.is_some() {
        return refuse_unsent(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "informe `answers` ou `replies`, um dos dois");
    }
    let link = match asked.groups.link(&asked.name).await {
        Ok(link) => link,
        Err(error) => return asked.store_failed(&error),
    };
    if link.as_ref().and_then(super::model::Sidecar::linked_parent) != Some(body.parent.as_str()) {
        return refuse_unsent(
            StatusCode::FORBIDDEN,
            "erro_nao_ligada",
            &format!("'{}' não é filha ligada a '{}' (aberta por ela com new_session `link`)", asked.name, body.parent),
        );
    }
    let kind = crate::mcp::tools::interaction_kind_for(&asked.st, &asked.name, &body.interaction_id).await;
    if let Some(refusal) = crate::mcp::tools::answer_refusal(kind.as_ref(), &asked.name) {
        return refuse_unsent(StatusCode::CONFLICT, "erro_permissao_do_dono", &refusal);
    }
    let answers = match (body.answers, body.replies) {
        (Some(answers), None) => answers,
        (None, Some(replies)) => {
            let produced = match asked.st.list.snapshot().await {
                Ok(p) => p,
                Err(_) => return refuse_unsent(StatusCode::SERVICE_UNAVAILABLE, "child_answer_list_failed", "a lista de sessões não respondeu"),
            };
            let row = produced.rows.iter().find(|r| r.name == asked.name);
            let Some(row) = row.filter(|r| super::link_return::open_interaction(r).as_deref() == Some(body.interaction_id.as_str())) else {
                return refuse_unsent(
                    StatusCode::CONFLICT,
                    "erro_interacao_desatualizada",
                    &format!("a pergunta de '{}' mudou ou já fechou; responda com o interaction_id do aviso mais recente", asked.name),
                );
            };
            let options = row.options.clone().unwrap_or_default();
            match hangar_delegation::answer::answers_from_replies(row.ask_form.as_ref(), &options, &replies) {
                Ok(answers) => answers,
                Err(why) => return refuse_unsent(StatusCode::UNPROCESSABLE_ENTITY, "answer_reply_invalid", &why),
            }
        }
        _ => unreachable!(),
    };
    let Some(attempt) = super::link_return::parent_answering(&asked.st, &asked.name, &body.interaction_id).await else {
        return refuse_unsent(
            StatusCode::SERVICE_UNAVAILABLE,
            "link_returns_write_failed",
            &format!("não gravei que a resposta é sua; nada foi enviado a '{}'. Tente de novo.", asked.name),
        );
    };
    let payload = json!({"answers": answers, "interaction_id": body.interaction_id});
    let st_task = asked.st.clone();
    let target = asked.name.clone();
    let headers_in = asked.parts.headers.clone();
    let answered = tokio::spawn(asked.message.scope(async move {
        let mut forward = Request::builder()
            .method(axum::http::Method::POST)
            .uri(format!("/api/sessions/{}/answer", super::exit::segment(&target)))
            .header(header::CONTENT_TYPE, "application/json");
        for (key, value) in &headers_in {
            if key != header::CONTENT_LENGTH && key != header::CONTENT_TYPE {
                forward = forward.header(key, value);
            }
        }
        let Ok(forward) = forward.body(axum::body::Body::from(payload.to_string())) else {
            super::link_return::parent_answer_settled(&st_task, &target, &attempt, false).await;
            return (StatusCode::INTERNAL_SERVER_ERROR.as_u16(), detail_body("child_answer_failed", "pedido inválido", json!({"maybe_sent": false})), false);
        };
        let response = crate::session_write::answer::answer(State(st_task.clone()), ConnectInfo(peer), forward).await;
        let status = response.status().as_u16();
        let raw = to_bytes(response.into_body(), BODY_LIMIT).await.unwrap_or_default();
        let value: Value = serde_json::from_slice(&raw)
            .unwrap_or_else(|_| json!({"detail": String::from_utf8_lossy(&raw)}));
        let sent = super::link_return::answer_maybe_sent(status, &value);
        super::link_return::parent_answer_settled(&st_task, &target, &attempt, sent).await;
        (status, value, sent)
    }));
    let (status, mut value, sent) = match answered.await {
        Ok(res) => res,
        Err(e) => {
            let mut payload = detail_body("child_answer_failed", &format!("a resposta não terminou ({e})"), json!({"maybe_sent": true}));
            if let Some(map) = payload.as_object_mut() { map.insert("maybe_sent".into(), Value::Bool(true)); }
            return asked.reply(StatusCode::INTERNAL_SERVER_ERROR, payload);
        }
    };
    if crate::mcp::tools::unconfirmed(status, &value) {
        let mut out = crate::mcp::tools::answer_unconfirmed();
        if let Some(map) = out.as_object_mut() { map.insert("maybe_sent".into(), Value::Bool(true)); }
        return asked.reply(StatusCode::OK, out);
    }
    if !(200..300).contains(&status)
        && let Some(detail) = value.get_mut("detail").and_then(Value::as_object_mut)
    {
        let params = detail.entry("params").or_insert_with(|| json!({}));
        if let Some(pmap) = params.as_object_mut() {
            pmap.insert("maybe_sent".into(), Value::Bool(sent));
        }
    }
    let mut out = match value {
        Value::Object(map) => map,
        other => serde_json::Map::from_iter([("detail".to_owned(), other)]),
    };
    out.insert("maybe_sent".into(), Value::Bool(sent));
    asked.reply(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), Value::Object(out))
}

pub(super) async fn unpair(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let asked = match Asked::take(st, peer, req).await { Ok(a) => a, Err(response) => return response };
    let held = match asked.enter().await { Ok(held) => held, Err(busy) => return busy };
    if let Some(refused) = asked.orchestrator(std::slice::from_ref(&asked.name)).await { return refused; }
    // Antes da saída, que apaga o `linked_by` das filhas ligadas de quem sai.
    let orphans = super::link_orphans::leaving(&asked.groups, &asked.name, false).await;
    let (ex, tell) = match asked.automatic().scope(super::exit::leave(&asked.st, &asked.groups, &asked.name, None, "route_unpair")).await {
        Ok(left) => left,
        Err(error) => {
            super::link_orphans::mark_after_failed_leave(&asked.st, &asked.groups, &asked.name, orphans).await;
            return asked.store_failed(&error);
        }
    };
    drop(held);
    if ex.is_empty() { return asked.reply(StatusCode::OK, json!({"ok": true, "warning": null})); }
    let mut errs = asked.automatic().scope(super::exit::notify_exit(&asked.st, &asked.groups, &asked.name, &tell)).await;
    super::link_orphans::mark(&asked.st, &asked.name, orphans).await;
    let text = format!("{PREFIX} Você saiu do grupo de trabalho ({}). Volte a operar independente; use hangar-send só quando o usuário pedir.", ex.join(", "));
    if let Err(e) = asked.automatic().scope(deliver_text(&asked.st, &asked.name, &text)).await {
        errs.push(json!({"sessao": asked.name, "erro": e}));
    }
    let warning = if errs.is_empty() { Value::Null } else {
        envelope("erro_pareamento_saida_falhou", format!("aviso de saída falhou: {}", failures_text(&errs)), json!({"avisos": errs}))
    };
    asked.reply(StatusCode::OK, json!({"ok": true, "warning": warning}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupMessageBody {
    text: String,
    // O backend decide o caminho de cada membro; os dois só existem no corpo estrito.
    #[serde(default, rename = "remetente_nativo")] _native_sender: bool,
    #[serde(default, rename = "forcar_tmux")] _force_tmux: bool,
}

/// `_group_estourou`: 5 avisos por grupo em 60 s; o pedido recusado também conta.
// ponytail: mapa do processo que só cresce, um gid por grupo, como o `_group_envios` do Python.
pub(crate) fn storm(gid: &str) -> bool {
    static SENT: LazyLock<Mutex<HashMap<String, Vec<Instant>>>> = LazyLock::new(Mutex::default);
    let now = Instant::now();
    let mut sent = SENT.lock().unwrap_or_else(|e| e.into_inner());
    let times = sent.entry(gid.to_owned()).or_default();
    times.retain(|t| now.duration_since(*t) < STORM_WINDOW);
    times.push(now);
    times.len() > STORM_MAX
}

pub(super) async fn group_message(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let asked = match Asked::take(st, peer, req).await { Ok(a) => a, Err(response) => return response };
    let body = match asked.body::<GroupMessageBody>() { Ok(body) => body, Err(refused) => return refused };
    // `_transfer_check`: só confere; cada entrega passa pela porta do membro.
    if let Err(busy) = asked.enter().await { return busy; }
    let head = body.text.trim_start();
    if head.starts_with('/') {
        return asked.refuse(StatusCode::BAD_REQUEST, "erro_group_message_slash", "group-message não suporta slash-commands", json!({}));
    }
    // `[de fora:` é recado que já atravessou o par: reespalhar faria bate-volta entre máquinas.
    if head.starts_with("[grupo:") || head.starts_with("[de:") || head.starts_with("[de fora:") {
        return asked.refuse(StatusCode::BAD_REQUEST, "erro_group_message_resposta",
            "aviso de grupo não pode reencaminhar um [grupo:]/[de:] — responda 1:1", json!({}));
    }
    let link = match asked.groups.link(&asked.name).await { Ok(link) => link, Err(error) => return asked.store_failed(&error) };
    let Some(link) = link.filter(|l| !l.peers.is_empty()) else {
        return asked.refuse(StatusCode::NOT_FOUND, "erro_sessao_sem_grupo", "sessão não está num grupo", json!({}));
    };
    // Grupo entre máquinas: limite e espalhamento são da dona.
    if link.fed.is_some() { return super::fed_notice::group_message(&asked, &link, body.text).await; }
    if storm(&link.gid) {
        return asked.refuse(StatusCode::TOO_MANY_REQUESTS, "erro_group_message_tempestade",
            &format!("mais de {STORM_MAX} avisos de grupo em {}s — parece loop; espere ou responda 1:1", STORM_WINDOW.as_secs()),
            json!({"max": STORM_MAX, "janela": STORM_WINDOW.as_secs()}));
    }
    // Máquina própria falha com "sessão não encontrada", como no Python: aqui ninguém a procura na
    // lista. Membro de fora recebe pela chave de saída do próprio par.
    let local: Vec<String> = link.peers.iter().filter(|p| !is_remote(p)).cloned().collect();
    let live = match providers(&asked.st, &local).await {
        Ok(live) => live,
        Err(failed) => return asked.reply(StatusCode::SERVICE_UNAVAILABLE, json!({"detail": failed})),
    };
    let text = format!("[grupo: {}] {}", asked.name, body.text);
    // Um id por aviso: dois pares com a mesma máquina mandam dois POSTs e lá cada sessão o recebe uma vez.
    let notice = crate::mods::state::random_hex(8);
    let mut failed = Vec::new();
    for p in &link.peers {
        let outside = asked.st.share.as_ref().and_then(|s| s.pairs.by_address(p).map(|rec| (s, rec)));
        let sent = if let Some((share, rec)) = outside {
            crate::share::pair_routes::notify_outside(&asked.st, share, &crate::share::pair_routes::Direct, &rec, &asked.name, &body.text, &notice).await
        } else if live.contains_key(p) { asked.message.scope(deliver_text(&asked.st, p, &text)).await }
            else { Err(envelope("erro_sessao_inexistente", "sessão não encontrada".into(), json!({}))) };
        if let Err(e) = sent { failed.push(json!({"sessao": p, "erro": e})); }
    }
    let warning = if failed.is_empty() { Value::Null } else {
        envelope("erro_pareamento_grupo_falha", format!("falha em: {}", failures_text(&failed)), json!({"avisos": failed}))
    };
    asked.reply(StatusCode::OK, json!({"ok": true, "peers": link.peers, "pulados": [], "warning": warning}))
}

pub(super) async fn contract(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let asked = match Asked::take(st, peer, req).await { Ok(a) => a, Err(response) => return response };
    let link = match asked.groups.link(&asked.name).await { Ok(link) => link, Err(error) => return asked.store_failed(&error) };
    let Some(link) = link else {
        return asked.refuse(StatusCode::NOT_FOUND, "erro_sessao_nao_pareada", "sessão não está pareada", json!({}));
    };
    // Também o grupo de uma máquina: a leitura leva o `mtime` que a gravação exige.
    super::fed_notice::session_contract(&asked, &link).await
}
