//! Rotas `/api/orgs*` do dono no `hangar-server`: empresas no Hangar Connect e caixa efêmera de convites
//! ligada ao `Share`/`Pair` da porta 8766. Nunca montado na 8766 (convidado nunca enxerga).
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{delete, get, patch, post};
use hangar_connect::state::{machine_session, service_client};
use hangar_connect_client::{AccountSession, Code, ConnectClient, Error as ConnectClientError, NewOrgSessionInvite, ReqwestTransport};
use hangar_org::{
    InviteLevel, ORG_INVITE_TTL_SECS, OrgValidationError, normalize_display_name, normalize_join_code,
    normalize_note, normalize_org_name, normalize_slug, resolve_agent_pair_level,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mcp::shared_guard;
use crate::routes::AppState;
use crate::session_write::json_response;
use crate::share::owner_routes::create_connect_share;
use crate::share::pair_routes::{PairState, check_connect_pair_prereqs, check_pair_session_eligible, create_connect_pair_invite, execute_pair_accept_with_base};
use crate::share::store::Kind;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_LOCAL_SHARES: usize = 256;

pub struct OrgState {
    pub app: Arc<AppState>,
    pub pair: Option<Arc<PairState>>,
    /// Fila limitada `(org_invite_id, share_id)` para revogar o convite local na 8766 ao cancelar.
    local_shares: Mutex<VecDeque<(String, String)>>,
}

impl OrgState {
    pub fn new(app: Arc<AppState>, pair: Option<Arc<PairState>>) -> Self {
        Self { app, pair, local_shares: Mutex::new(VecDeque::new()) }
    }

    fn remember_share(&self, org_invite_id: String, share_id: String) {
        let mut queue = self.local_shares.lock().unwrap_or_else(|e| e.into_inner());
        queue.retain(|(k, _)| k != &org_invite_id);
        while queue.len() >= MAX_LOCAL_SHARES {
            queue.pop_front();
        }
        queue.push_back((org_invite_id, share_id));
    }

    fn take_share(&self, org_invite_id: &str) -> Option<String> {
        let mut queue = self.local_shares.lock().unwrap_or_else(|e| e.into_inner());
        let pos = queue.iter().position(|(k, _)| k == org_invite_id)?;
        queue.remove(pos).map(|(_, share_id)| share_id)
    }
}

async fn guard_caller_session(st: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    let Some(me) = headers
        .get("x-hangar-session")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    shared_guard::ensure_unshared_http(st, me, shared_guard::ORGS)
        .await
        .map_err(|msg| detail(StatusCode::FORBIDDEN, "erro_org_sessao_compartilhada", &msg))
}

type St = State<Arc<OrgState>>;

fn detail(status: StatusCode, code: &str, msg: &str) -> Response {
    json_response(status, json!({"detail": {"code": code, "params": {}, "msg": msg}}))
}

fn validation_err(err: OrgValidationError) -> Response {
    let status = match err {
        OrgValidationError::AgentFullForbidden => StatusCode::FORBIDDEN,
        OrgValidationError::NoOrg | OrgValidationError::OrgAmbiguous(_) => StatusCode::CONFLICT,
        _ => StatusCode::BAD_REQUEST,
    };
    detail(status, err.code(), &err.message())
}

fn parse_body<T: serde::de::DeserializeOwned>(bytes: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(bytes).map_err(|_| detail(StatusCode::BAD_REQUEST, "erro_corpo_invalido", "corpo inválido"))
}

fn map_connect_err(err: ConnectClientError) -> Response {
    match (err.code(), err.status()) {
        (Code::ConnectOrgTaken, _) => detail(StatusCode::CONFLICT, "erro_org_ja_existe", "já existe uma empresa com esse identificador"),
        (Code::ConnectLastAdmin, _) => detail(StatusCode::CONFLICT, "erro_org_ultimo_admin", "a empresa precisa ter pelo menos um administrador"),
        (Code::ConnectAlreadyMember, _) => detail(StatusCode::CONFLICT, "erro_org_ja_membro", "esta conta já faz parte da empresa"),
        (Code::ConnectInviteExpired, _) => detail(StatusCode::GONE, "erro_org_convite_vencido", "este convite expirou ou atingiu o limite de usos"),
        (Code::ConnectDevicePending, _) => detail(StatusCode::FORBIDDEN, "connect_account_machine_pending", "este computador espera liberação na conta"),
        (Code::ConnectDeviceRevoked, _) => detail(StatusCode::FORBIDDEN, "connect_account_machine_revoked", "a conta revogou este computador"),
        (Code::ConnectDeviceRequired, _) => detail(StatusCode::FORBIDDEN, "connect_account_machine_pending", "credencial de aparelho exigida"),
        (Code::NetworkFailed, _) => detail(StatusCode::BAD_GATEWAY, "connect_service_unreachable", "o serviço do Connect não respondeu"),
        (_, Some(401)) => detail(StatusCode::CONFLICT, "connect_account_machine_unknown", "a conta não reconhece este computador"),
        (_, Some(403)) => detail(StatusCode::FORBIDDEN, "erro_org_sem_permissao", "sem permissão para esta operação na empresa"),
        (_, Some(404)) => detail(StatusCode::NOT_FOUND, "erro_org_nao_encontrado", "empresa, membro ou convite não encontrado"),
        (_, Some(409)) => detail(StatusCode::CONFLICT, "erro_org_conflito", "conflito ao atualizar o registro da empresa"),
        (_, Some(422)) => detail(StatusCode::BAD_REQUEST, "erro_corpo_invalido", "dados inválidos"),
        (_, Some(429)) => detail(StatusCode::TOO_MANY_REQUESTS, "connect_service_busy", "muitas tentativas; aguarde um pouco"),
        (_, Some(st)) => detail(StatusCode::BAD_GATEWAY, "connect_service_failed", &format!("o serviço do Connect falhou (HTTP {st})")),
        (_, None) => detail(StatusCode::BAD_GATEWAY, "connect_service_failed", "resposta inválida do serviço do Connect"),
    }
}

async fn connect_for(app: &AppState) -> Result<(ConnectClient<ReqwestTransport>, AccountSession), Response> {
    let linked = match app.connect_supervisor.read_linked().await {
        Ok(Some(linked)) => linked,
        Ok(None) => return Err(detail(StatusCode::CONFLICT, "connect_not_linked", "esta máquina não está ligada ao Connect")),
        Err(e) => return Err(detail(e.status, e.code, &e.msg)),
    };
    let session = machine_session(&linked).map_err(|e| detail(e.status, e.code, &e.msg))?;
    let client = service_client(CONNECT_TIMEOUT)
        .ok_or_else(|| detail(StatusCode::BAD_GATEWAY, "connect_service_unreachable", "cliente HTTP indisponível"))?;
    Ok((client, session))
}

fn require_pair(st: &OrgState) -> Result<&Arc<PairState>, Response> {
    st.pair.as_ref().ok_or_else(|| detail(StatusCode::SERVICE_UNAVAILABLE, "erro_compartilhar_indisponivel", "compartilhamento indisponível neste servidor"))
}

// --- Perfil e empresas ---

async fn profile_get(State(st): St, headers: HeaderMap) -> Response {
    if let Err(r) = guard_caller_session(&st.app, &headers).await { return r; }
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.get_profile(&session).await {
        Ok(profile) => json_response(StatusCode::OK, serde_json::to_value(profile).unwrap_or_default()),
        Err(e) => map_connect_err(e),
    }
}

#[derive(Deserialize)]
struct ProfilePutBody {
    display_name: Option<String>,
}

async fn profile_put(State(st): St, bytes: Bytes) -> Response {
    let body: ProfilePutBody = match parse_body(&bytes) { Ok(b) => b, Err(r) => return r };
    let display_name = match normalize_display_name(body.display_name.as_deref()) { Ok(v) => v, Err(e) => return validation_err(e) };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.update_profile(&session, display_name.as_deref()).await {
        Ok(profile) => json_response(StatusCode::OK, serde_json::to_value(profile).unwrap_or_default()),
        Err(e) => map_connect_err(e),
    }
}

async fn list_orgs(State(st): St, headers: HeaderMap) -> Response {
    if let Err(r) = guard_caller_session(&st.app, &headers).await { return r; }
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.list_orgs(&session).await {
        Ok(orgs) => json_response(StatusCode::OK, json!({"orgs": orgs})),
        Err(e) => map_connect_err(e),
    }
}

#[derive(Deserialize)]
struct CreateOrgBody {
    slug: String,
    name: String,
}

async fn create_org(State(st): St, bytes: Bytes) -> Response {
    let body: CreateOrgBody = match parse_body(&bytes) { Ok(b) => b, Err(r) => return r };
    let slug = match normalize_slug(&body.slug) { Ok(v) => v, Err(e) => return validation_err(e) };
    let name = match normalize_org_name(&body.name) { Ok(v) => v, Err(e) => return validation_err(e) };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.create_org(&session, &slug, &name).await {
        Ok(org) => json_response(StatusCode::CREATED, serde_json::to_value(org).unwrap_or_default()),
        Err(e) => map_connect_err(e),
    }
}

#[derive(Deserialize)]
struct JoinOrgBody {
    code: String,
}

async fn join_org(State(st): St, bytes: Bytes) -> Response {
    let body: JoinOrgBody = match parse_body(&bytes) { Ok(b) => b, Err(r) => return r };
    let code = match normalize_join_code(&body.code) { Ok(v) => v, Err(e) => return validation_err(e) };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.join_org(&session, &code).await {
        Ok(org) => json_response(StatusCode::OK, serde_json::to_value(org).unwrap_or_default()),
        Err(e) => map_connect_err(e),
    }
}

async fn list_members(State(st): St, headers: HeaderMap, Path(slug): Path<String>) -> Response {
    if let Err(r) = guard_caller_session(&st.app, &headers).await { return r; }
    let slug = match normalize_slug(&slug) { Ok(v) => v, Err(e) => return validation_err(e) };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.list_org_members(&session, &slug).await {
        Ok(resp) => json_response(StatusCode::OK, serde_json::to_value(resp).unwrap_or_default()),
        Err(e) => map_connect_err(e),
    }
}

#[derive(Deserialize)]
struct UpdateRoleBody {
    role: String,
}

async fn update_member_role(State(st): St, Path((slug, account)): Path<(String, String)>, bytes: Bytes) -> Response {
    let slug = match normalize_slug(&slug) { Ok(v) => v, Err(e) => return validation_err(e) };
    let account = match normalize_slug(&account) { Ok(v) => v, Err(e) => return validation_err(e) };
    let body: UpdateRoleBody = match parse_body(&bytes) { Ok(b) => b, Err(r) => return r };
    if !matches!(body.role.as_str(), "admin" | "member") {
        return validation_err(OrgValidationError::InvalidRole);
    }
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.update_org_member_role(&session, &slug, &account, &body.role).await {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true})),
        Err(e) => map_connect_err(e),
    }
}

async fn remove_member(State(st): St, Path((slug, account)): Path<(String, String)>) -> Response {
    let slug = match normalize_slug(&slug) { Ok(v) => v, Err(e) => return validation_err(e) };
    let account = match normalize_slug(&account) { Ok(v) => v, Err(e) => return validation_err(e) };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.remove_org_member(&session, &slug, &account).await {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true})),
        Err(e) => map_connect_err(e),
    }
}

// --- Convites de entrada na empresa ---

async fn list_join_invites(State(st): St, Path(slug): Path<String>) -> Response {
    let slug = match normalize_slug(&slug) { Ok(v) => v, Err(e) => return validation_err(e) };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.list_org_join_invites(&session, &slug).await {
        Ok(invites) => json_response(StatusCode::OK, json!({"invites": invites})),
        Err(e) => map_connect_err(e),
    }
}

#[derive(Deserialize, Default)]
struct CreateJoinInviteBody {
    max_uses: Option<u32>,
    ttl_days: Option<u32>,
}

async fn create_join_invite(State(st): St, Path(slug): Path<String>, bytes: Bytes) -> Response {
    let slug = match normalize_slug(&slug) { Ok(v) => v, Err(e) => return validation_err(e) };
    let body: CreateJoinInviteBody = if bytes.is_empty() {
        CreateJoinInviteBody::default()
    } else {
        match parse_body(&bytes) { Ok(b) => b, Err(r) => return r }
    };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.create_org_join_invite(&session, &slug, body.max_uses, body.ttl_days).await {
        Ok(inv) => json_response(StatusCode::CREATED, serde_json::to_value(inv).unwrap_or_default()),
        Err(e) => map_connect_err(e),
    }
}

async fn revoke_join_invite(State(st): St, Path((slug, id)): Path<(String, String)>) -> Response {
    let slug = match normalize_slug(&slug) { Ok(v) => v, Err(e) => return validation_err(e) };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.revoke_org_join_invite(&session, &slug, &id).await {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true})),
        Err(e) => map_connect_err(e),
    }
}

// --- Caixa efêmera de convites de sessão (Share / Pair) ---

#[derive(Deserialize)]
struct OrgShareBody {
    org: String,
    to_account: String,
    note: Option<String>,
}

async fn send_org_share(State(st): St, Path(session_name): Path<String>, bytes: Bytes) -> Response {
    let body: OrgShareBody = match parse_body(&bytes) { Ok(b) => b, Err(r) => return r };
    let org = match normalize_slug(&body.org) { Ok(v) => v, Err(e) => return validation_err(e) };
    let to_account = match normalize_slug(body.to_account.trim().trim_start_matches('@')) { Ok(v) => v, Err(e) => return validation_err(e) };
    let note = match normalize_note(body.note.as_deref()) { Ok(v) => v, Err(e) => return validation_err(e) };
    let pair = match require_pair(&st) { Ok(p) => p, Err(r) => return r };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };

    let (share_id, link, _) = match create_connect_share(&pair.owner, &session_name, ORG_INVITE_TTL_SECS).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let req = NewOrgSessionInvite {
        to_account: &to_account,
        kind: "share",
        session_name: &session_name,
        link: &link,
        level: Some("full"),
        note: note.as_deref(),
    };
    match client.create_org_session_invite(&session, &org, &req).await {
        Ok(created) => {
            st.remember_share(created.id.clone(), share_id);
            json_response(StatusCode::CREATED, serde_json::to_value(created).unwrap_or_default())
        }
        Err(e) => {
            let _ = pair.owner.share.store.revoke(&share_id);
            map_connect_err(e)
        }
    }
}

#[derive(Deserialize)]
struct OrgPairBody {
    org: String,
    to_account: String,
    level: Option<String>,
    note: Option<String>,
}

async fn send_org_pair(State(st): St, Path(session_name): Path<String>, bytes: Bytes) -> Response {
    send_org_pair_impl(st, session_name, bytes, false).await
}

/// Rota dedicada para agentes (MCP / `hangar-send`): força nível `view` e trava fail-closed de sessão compartilhada na borda HTTP.
async fn send_org_pair_agent(State(st): St, Path(session_name): Path<String>, bytes: Bytes) -> Response {
    if let Err(msg) = shared_guard::ensure_unshared_http(&st.app, &session_name, shared_guard::ORGS).await {
        return detail(StatusCode::FORBIDDEN, "erro_org_sessao_compartilhada", &msg);
    }
    send_org_pair_impl(st, session_name, bytes, true).await
}

async fn send_org_pair_impl(st: Arc<OrgState>, session_name: String, bytes: Bytes, agent_only_view: bool) -> Response {
    let body: OrgPairBody = match parse_body(&bytes) { Ok(b) => b, Err(r) => return r };
    let org = match normalize_slug(&body.org) { Ok(v) => v, Err(e) => return validation_err(e) };
    let to_account = match normalize_slug(body.to_account.trim().trim_start_matches('@')) { Ok(v) => v, Err(e) => return validation_err(e) };
    let note = match normalize_note(body.note.as_deref()) { Ok(v) => v, Err(e) => return validation_err(e) };
    let level = if agent_only_view {
        match resolve_agent_pair_level(body.level.as_deref()) {
            Ok(l) => l,
            Err(e) => return validation_err(e),
        }
    } else {
        match body.level.as_deref() {
            None | Some("view") => InviteLevel::View,
            Some("full") => InviteLevel::Full,
            Some(_) => return detail(StatusCode::BAD_REQUEST, "erro_corpo_invalido", "nível inválido: use view ou full"),
        }
    };
    let pair = match require_pair(&st) { Ok(p) => p, Err(r) => return r };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };

    let kind_level = match level { InviteLevel::Full => Kind::Share, InviteLevel::View => Kind::Pair };
    let (share_id, link, _) = match create_connect_pair_invite(pair, &session_name, kind_level, ORG_INVITE_TTL_SECS).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let req = NewOrgSessionInvite {
        to_account: &to_account,
        kind: "pair",
        session_name: &session_name,
        link: &link,
        level: Some(level.as_str()),
        note: note.as_deref(),
    };
    match client.create_org_session_invite(&session, &org, &req).await {
        Ok(created) => {
            st.remember_share(created.id.clone(), share_id);
            json_response(StatusCode::CREATED, serde_json::to_value(created).unwrap_or_default())
        }
        Err(e) => {
            let _ = pair.owner.share.store.revoke(&share_id);
            map_connect_err(e)
        }
    }
}

async fn list_session_invites(State(st): St) -> Response {
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.list_org_session_invites(&session).await {
        Ok(resp) => json_response(StatusCode::OK, serde_json::to_value(resp).unwrap_or_default()),
        Err(e) => map_connect_err(e),
    }
}

async fn get_session_invite_link(State(st): St, Path(id): Path<String>) -> Response {
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.get_org_session_invite_link(&session, &id).await {
        Ok(resp) => json_response(StatusCode::OK, serde_json::to_value(resp).unwrap_or_default()),
        Err(e) => map_connect_err(e),
    }
}

async fn complete_session_invite(State(st): St, Path(id): Path<String>) -> Response {
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.complete_org_session_invite(&session, &id).await {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true})),
        Err(e) => map_connect_err(e),
    }
}

async fn decline_session_invite(State(st): St, Path(id): Path<String>) -> Response {
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.decline_org_session_invite(&session, &id).await {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true})),
        Err(e) => map_connect_err(e),
    }
}

async fn cancel_session_invite(State(st): St, Path(id): Path<String>) -> Response {
    // Revoga o share local na 8766 sempre (mesmo se o Connect já tiver expirado/removido ou falhar).
    let local_share = st.take_share(&id);
    if let Some(share_id) = local_share
        && let Some(pair) = &st.pair
    {
        let _ = pair.owner.share.store.revoke(&share_id);
    }
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    if let Err(e) = client.cancel_org_session_invite(&session, &id).await {
        return map_connect_err(e);
    }
    json_response(StatusCode::OK, json!({"ok": true}))
}

#[derive(Deserialize)]
struct AcceptPairBody {
    session: Option<String>,
    new_session: Option<Value>,
    level: Option<String>,
}

/// Aceita um pedido de par da empresa: valida entrada Connect, destino e convite no Connect **antes**
/// de abrir qualquer nova sessão local (evitando sessões órfãs), e só finaliza (`complete`) após sucesso.
async fn accept_pair(State(st): St, Path(id): Path<String>, bytes: Bytes) -> Response {
    let body: AcceptPairBody = match parse_body(&bytes) { Ok(b) => b, Err(r) => return r };
    let level = match body.level.as_deref() {
        None | Some("view") => Kind::Pair,
        Some("full") => Kind::Share,
        Some(_) => return detail(StatusCode::BAD_REQUEST, "erro_corpo_invalido", "nível inválido: use view ou full"),
    };
    let pair = match require_pair(&st) { Ok(p) => p, Err(r) => return r };
    let (client, session_conn) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };

    enum TargetPlan {
        Existing(String),
        OpenNew(crate::session_open::SessionOpenRequest),
    }

    let plan = match (body.session.as_deref().map(str::trim).filter(|s| !s.is_empty()), body.new_session) {
        (Some(name), None) => {
            if let Err(r) = check_pair_session_eligible(pair, name).await {
                return r;
            }
            TargetPlan::Existing(name.to_owned())
        }
        (None, Some(new_spec)) => {
            let Ok(raw) = serde_json::to_vec(&new_spec) else {
                return detail(StatusCode::BAD_REQUEST, "erro_corpo_invalido", "corpo inválido");
            };
            let req = match crate::session_open::server::parse_local_open_request(&st.app, &raw) {
                Ok(req) => req,
                Err(r) => return r,
            };
            TargetPlan::OpenNew(req)
        }
        _ => return detail(StatusCode::BAD_REQUEST, "erro_corpo_invalido", "informe session ou new_session"),
    };

    let my_base = match check_connect_pair_prereqs(pair).await {
        Ok(base) => base,
        Err(r) => return r,
    };

    let fetched = match client.get_org_session_invite_link(&session_conn, &id).await {
        Ok(v) => v,
        Err(e) => return map_connect_err(e),
    };
    if fetched.kind != "pair" {
        return detail(StatusCode::BAD_REQUEST, "erro_org_tipo_convite", "este convite não é um pedido de par");
    }

    let target_session = match plan {
        TargetPlan::Existing(name) => name,
        TargetPlan::OpenNew(req) => {
            match crate::session_open::server::open_parsed_local_for_owner(&st.app, req).await {
                Ok(name) => name,
                Err(r) => return r,
            }
        }
    };

    let resp = execute_pair_accept_with_base(pair, target_session, &fetched.link, level, Some(my_base)).await;
    if resp.status().is_success() {
        if let Err(e) = client.complete_org_session_invite(&session_conn, &id).await {
            tracing::warn!(code = "org_invite_complete_failed", error = %e, "falha ao finalizar convite de empresa no Connect");
        }
    }
    resp
}

pub fn router(state: Arc<OrgState>) -> Router {
    Router::new()
        .route("/api/orgs/profile", get(profile_get).put(profile_put))
        .route("/api/orgs", get(list_orgs).post(create_org))
        .route("/api/orgs/join", post(join_org))
        .route("/api/orgs/{slug}/members", get(list_members))
        .route("/api/orgs/{slug}/members/{account}", patch(update_member_role).delete(remove_member))
        .route("/api/orgs/{slug}/join-invites", get(list_join_invites).post(create_join_invite))
        .route("/api/orgs/{slug}/join-invites/{id}", delete(revoke_join_invite))
        .route("/api/sessions/{name}/org-share", post(send_org_share))
        .route("/api/sessions/{name}/org-pair", post(send_org_pair))
        .route("/api/sessions/{name}/org-pair-request", post(send_org_pair_agent))
        .route("/api/orgs/invites", get(list_session_invites))
        .route("/api/orgs/invites/{id}/link", get(get_session_invite_link))
        .route("/api/orgs/invites/{id}/complete", post(complete_session_invite))
        .route("/api/orgs/invites/{id}/decline", post(decline_session_invite))
        .route("/api/orgs/invites/{id}", delete(cancel_session_invite))
        .route("/api/orgs/invites/{id}/accept-pair", post(accept_pair))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Method, Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    #[tokio::test]
    async fn agent_pair_request_route_refuses_full_level() {
        let home = tempfile::tempdir().unwrap();
        let app = crate::telemetry_hooks::test_state(home.path(), false);
        let router = router(Arc::new(OrgState::new(app, None)));
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/sessions/api/org-pair-request")
            .header("content-type", "application/json")
            .body(Body::from(json!({"org": "promedico", "to_account": "jefferson", "level": "full"}).to_string()))
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["detail"]["code"], "erro_org_agente_so_view");
    }

    #[tokio::test]
    async fn unlinked_machine_returns_connect_not_linked() {
        let home = tempfile::tempdir().unwrap();
        let mut app = crate::routes::AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "s".into(),
            auth_token: "owner".into(),
            log_path: None,
            trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        let connect_dir = home.path().join("connect");
        let devices = Arc::new(crate::connect::devices::Store::new(connect_dir.clone(), None));
        app.connect_supervisor = Arc::new(crate::connect::supervisor::Supervisor::new(connect_dir, home.path().join("logs"), devices, 0));
        let router = router(Arc::new(OrgState::new(Arc::new(app), None)));
        let req = Request::builder().method(Method::GET).uri("/api/orgs").body(Body::empty()).unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["detail"]["code"], "connect_not_linked");
    }

    #[tokio::test]
    async fn open_local_for_owner_refuses_auto_and_remote_machine() {
        let home = tempfile::tempdir().unwrap();
        let app = crate::telemetry_hooks::test_state(home.path(), false);
        let body = json!({"name": "nova", "machine": "auto"}).to_string();
        let resp = crate::session_open::server::open_local_for_owner(&app, body.as_bytes()).await.unwrap_err();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let parsed: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed["detail"]["code"], "erro_org_accept_maquina_remota");
    }
}
