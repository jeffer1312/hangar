//! Rotas `/api/orgs*` do dono no `hangar-server`: empresas no Hangar Connect e caixa efêmera de convites
//! ligada ao `Share`/`Pair` da porta 8766. Nunca montado na 8766 (convidado nunca enxerga).
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{delete, get, patch, post, put};
use hangar_connect::state::{machine_session, service_client};
use hangar_api::session::PairPerson;
use hangar_connect_client::{
    AccountSession, Code, ConnectClient, Error as ConnectClientError, NewOrgSessionInvite, OrgMembersResponse, OrgProfilePatch,
    ReqwestTransport,
};
use hangar_org::{
    InviteLevel, ORG_INVITE_TTL_SECS, OrgValidationError, normalize_display_name, normalize_join_code,
    normalize_note, normalize_org_name, normalize_slug, resolve_agent_pair_level,
};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::mcp::shared_guard;
use crate::routes::AppState;
use crate::session_write::json_response;
use crate::share::owner_routes::create_connect_share;
use crate::share::pair_routes::{
    PairState, check_connect_pair_prereqs, check_pair_session_eligible, create_connect_pair_invite,
    execute_pair_accept_with_base, probe_pair_link,
};
use crate::share::store::{Kind, ShareStore};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// O mesmo teto de corpo do Connect para a foto (imagem de 128 KiB em base64 mais o JSON).
const AVATAR_BODY_MAX: usize = 192 * 1024;

type St = State<Arc<OrgState>>;

#[derive(Default)]
struct LocalShareState {
    entries: BTreeMap<String, String>,
    /// `org_invite_id -> unix_secs` da revogação local, podado após `ORG_INVITE_TTL_SECS`.
    revoked: BTreeMap<String, u64>,
    unreadable: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLocalShares {
    entries: BTreeMap<String, String>,
    #[serde(default)]
    revoked: BTreeMap<String, u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLocalSharesV1 {
    entries: BTreeMap<String, String>,
    #[serde(default)]
    revoked: HashSet<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum ShareLookup {
    Active(String),
    AlreadyRevoked,
    Absent,
}

/// Mapa persistido `org_invite_id -> local_share_id` para revogar o convite local na 8766 ao cancelar,
/// preservado entre entradas do servidor e entre reinícios enquanto o link puder ser usado.
pub struct LocalShareStore {
    path: PathBuf,
    state: Mutex<LocalShareState>,
}

pub struct OrgState {
    pub app: Arc<AppState>,
    pub pair: Option<Arc<PairState>>,
    local_shares: Arc<LocalShareStore>,
}

/// Campo ausente mantém o valor no Connect; `null` apaga. Os dois chegam distintos: ausente fica `None`
/// pelo `default`, presente passa por [`crate::tags::present`] e vira `Some`.
#[derive(Deserialize)]
struct ProfilePutBody {
    #[serde(default, deserialize_with = "crate::tags::present")]
    display_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::tags::present")]
    avatar_url: Option<Option<String>>,
}

#[derive(Deserialize)]
struct AvatarPutBody {
    content_type: String,
    data_base64: String,
}

#[derive(Deserialize)]
struct CreateOrgBody {
    slug: String,
    name: String,
}

#[derive(Deserialize)]
struct JoinOrgBody {
    code: String,
}

#[derive(Deserialize)]
struct UpdateRoleBody {
    role: String,
}

#[derive(Deserialize, Default)]
struct CreateJoinInviteBody {
    max_uses: Option<u32>,
    ttl_days: Option<u32>,
}

#[derive(Deserialize)]
struct OrgShareBody {
    org: String,
    to_account: String,
    note: Option<String>,
}

#[derive(Deserialize)]
struct OrgPairBody {
    org: String,
    to_account: String,
    level: Option<String>,
    note: Option<String>,
}

#[derive(Deserialize)]
struct AcceptPairBody {
    session: Option<String>,
    new_session: Option<Value>,
    level: Option<String>,
}

impl LocalShareStore {
    pub fn open(path: PathBuf) -> Self {
        let now = unix_now_secs();
        let state = match std::fs::read(&path) {
            Ok(raw) => {
                if let Ok(mut stored) = serde_json::from_slice::<StoredLocalShares>(&raw) {
                    prune_revoked(&mut stored.revoked, now);
                    LocalShareState { entries: stored.entries, revoked: stored.revoked, unreadable: false }
                } else if let Ok(v1) = serde_json::from_slice::<StoredLocalSharesV1>(&raw) {
                    let revoked = v1.revoked.into_iter().map(|id| (id, now)).collect();
                    LocalShareState { entries: v1.entries, revoked, unreadable: false }
                } else if let Ok(legacy) = serde_json::from_slice::<BTreeMap<String, String>>(&raw) {
                    LocalShareState { entries: legacy, revoked: BTreeMap::new(), unreadable: false }
                } else {
                    tracing::warn!(path = %path.display(), "arquivo de vínculos locais da empresa inválido; preservado sem sobrescrever");
                    LocalShareState { unreadable: true, ..Default::default() }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => LocalShareState::default(),
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "falha ao ler vínculos locais da empresa; preservado sem sobrescrever");
                LocalShareState { unreadable: true, ..Default::default() }
            }
        };
        Self { path, state: Mutex::new(state) }
    }

    fn is_unreadable(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).unreadable
    }

    fn write_snapshot(&self, entries: &BTreeMap<String, String>, revoked: &BTreeMap<String, u64>) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let stored = StoredLocalShares { entries: entries.clone(), revoked: revoked.clone() };
        let bytes = serde_json::to_vec(&stored).map_err(std::io::Error::other)?;
        crate::runtime::queue::atomic_write(&self.path, &bytes)
    }

    /// Retém vínculo apenas em memória quando tanto a gravação em disco quanto a revogação de compensação falham,
    /// permitindo revogar durante o tempo de vida do processo sem tocar no arquivo em disco.
    fn remember_in_memory(&self, org_invite_id: String, share_id: String) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.insert(org_invite_id.clone(), share_id);
        guard.revoked.remove(&org_invite_id);
    }

    fn remember(&self, org_invite_id: String, share_id: String, share_store: Option<&ShareStore>) -> std::io::Result<()> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.unreadable {
            return Err(std::io::Error::other("arquivo de vínculos locais da empresa ilegível"));
        }
        let now_secs = unix_now_secs();
        let mut next_entries = guard.entries.clone();
        let mut next_revoked = guard.revoked.clone();
        if let Some(store) = share_store {
            let live_ids = store.live_ids();
            // Vínculo cujo share local já foi revogado e persistido (ex.: ao fechar a sessão) migra para `revoked`,
            // preservando a prova de revogação local até o cancelamento no Connect ou expiração do TTL.
            next_entries.retain(|oid, sid| {
                if live_ids.contains(sid) {
                    true
                } else {
                    next_revoked.insert(oid.clone(), now_secs);
                    false
                }
            });
        }
        next_entries.insert(org_invite_id.clone(), share_id);
        next_revoked.remove(&org_invite_id);
        prune_revoked(&mut next_revoked, now_secs);
        self.write_snapshot(&next_entries, &next_revoked)?;
        guard.entries = next_entries;
        guard.revoked = next_revoked;
        Ok(())
    }

    fn lookup(&self, org_invite_id: &str) -> std::io::Result<ShareLookup> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.unreadable {
            return Err(std::io::Error::other("arquivo de vínculos locais da empresa ilegível"));
        }
        if let Some(share_id) = guard.entries.get(org_invite_id) {
            Ok(ShareLookup::Active(share_id.clone()))
        } else if guard.revoked.contains_key(org_invite_id) {
            Ok(ShareLookup::AlreadyRevoked)
        } else {
            Ok(ShareLookup::Absent)
        }
    }

    fn mark_revoked(&self, org_invite_id: &str) -> std::io::Result<()> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.unreadable {
            return Err(std::io::Error::other("arquivo de vínculos locais da empresa ilegível"));
        }
        let now = unix_now_secs();
        let mut next_entries = guard.entries.clone();
        next_entries.remove(org_invite_id);
        let mut next_revoked = guard.revoked.clone();
        prune_revoked(&mut next_revoked, now);
        next_revoked.insert(org_invite_id.to_owned(), now);
        self.write_snapshot(&next_entries, &next_revoked)?;
        guard.entries = next_entries;
        guard.revoked = next_revoked;
        Ok(())
    }

    fn forget_revoked(&self, org_invite_id: &str) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.unreadable {
            return;
        }
        if !guard.revoked.contains_key(org_invite_id) && !guard.entries.contains_key(org_invite_id) {
            return;
        }
        let mut next_entries = guard.entries.clone();
        next_entries.remove(org_invite_id);
        let mut next_revoked = guard.revoked.clone();
        next_revoked.remove(org_invite_id);
        if let Err(err) = self.write_snapshot(&next_entries, &next_revoked) {
            tracing::warn!(path = %self.path.display(), error = %err, "falha ao limpar vínculo local revogado após cancelamento");
            return;
        }
        guard.entries = next_entries;
        guard.revoked = next_revoked;
    }
}

impl OrgState {
    pub fn new(app: Arc<AppState>, pair: Option<Arc<PairState>>) -> Self {
        let local_shares = app.org_shares.clone();
        Self { app, pair, local_shares }
    }
}

fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn prune_revoked(revoked: &mut BTreeMap<String, u64>, now: u64) {
    let ttl = ORG_INVITE_TTL_SECS.max(1.0) as u64;
    revoked.retain(|_, ts| now.saturating_sub(*ts) <= ttl);
}

pub fn router(state: Arc<OrgState>) -> Router {
    Router::new()
        .route("/api/orgs/profile", get(profile_get).put(profile_put))
        .route("/api/orgs/profile/avatar", put(avatar_put).delete(avatar_delete))
        .route("/api/orgs", get(list_orgs).post(create_org))
        .route("/api/orgs/join", post(join_org))
        .route("/api/orgs/{slug}/members", get(list_members))
        .route("/api/orgs/{slug}/members/{account}", patch(update_member_role).delete(remove_member))
        .route("/api/orgs/{slug}/members/{account}/avatar", get(member_avatar))
        .route("/api/orgs/{slug}/join-invites", get(list_join_invites).post(create_join_invite))
        .route("/api/orgs/{slug}/join-invites/{id}", delete(revoke_join_invite))
        .route("/api/sessions/{name}/org-share", post(send_org_share))
        .route("/api/sessions/{name}/org-pair", post(send_org_pair))
        .route("/api/sessions/{name}/org-pair-request", post(send_org_pair_agent))
        .route("/api/orgs/invites", get(list_session_invites))
        .route("/api/orgs/invites/{id}/link", get(get_session_invite_link))
        .route("/api/orgs/invites/{id}/complete", post(complete_session_invite))
        .route("/api/orgs/invites/{id}/decline", post(decline_session_invite))
        .route("/api/orgs/invites/{id}/revoke-local", post(revoke_local_session_invite))
        .route("/api/orgs/invites/{id}", delete(cancel_session_invite))
        .route("/api/orgs/invites/{id}/accept-pair", post(accept_pair))
        .with_state(state)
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
        .map(|_| ())
        .map_err(|msg| detail(StatusCode::FORBIDDEN, "erro_org_sessao_compartilhada", &msg))
}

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

fn is_deterministic_invite_refusal(code: &str) -> bool {
    matches!(
        code,
        "erro_convite_revogado"
            | "erro_convite_vencido"
            | "erro_convite_usado"
            | "erro_convite_inexistente"
            | "erro_par_link_invalido"
            | "erro_par_repetido"
            | "erro_par_externo_orq"
            | "erro_sessao_inexistente"
    )
}

// --- Perfil e empresas ---

async fn profile_get(State(st): St, headers: HeaderMap) -> Response {
    if let Err(r) = guard_caller_session(&st.app, &headers).await { return r; }
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    let result = client.get_profile(&session).await;
    if let Err(r) = guard_caller_session(&st.app, &headers).await { return r; }
    match result {
        Ok(profile) => json_response(StatusCode::OK, serde_json::to_value(profile).unwrap_or_default()),
        Err(e) => map_connect_err(e),
    }
}

async fn profile_put(State(st): St, bytes: Bytes) -> Response {
    let body: ProfilePutBody = match parse_body(&bytes) { Ok(b) => b, Err(r) => return r };
    let display_name = match body.display_name {
        None => None,
        Some(raw) => match normalize_display_name(raw.as_deref()) { Ok(v) => Some(v), Err(e) => return validation_err(e) },
    };
    // A regra do endereço (https, tamanho) é do Connect: aqui só o vazio vira apagar.
    let avatar_url = body.avatar_url.map(|raw| raw.map(|url| url.trim().to_owned()).filter(|url| !url.is_empty()));
    let patch = OrgProfilePatch {
        display_name: display_name.as_ref().map(|name| name.as_deref()),
        avatar_url: avatar_url.as_ref().map(|url| url.as_deref()),
    };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.update_profile(&session, &patch).await {
        Ok(profile) => json_response(StatusCode::OK, serde_json::to_value(profile).unwrap_or_default()),
        Err(e) if e.status() == Some(422) => {
            detail(StatusCode::UNPROCESSABLE_ENTITY, "erro_org_perfil_invalido", "o Connect recusou o nome ou o endereço da foto")
        }
        Err(e) => map_connect_err(e),
    }
}

async fn avatar_put(State(st): St, body: axum::body::Body) -> Response {
    let too_large = || detail(StatusCode::PAYLOAD_TOO_LARGE, "erro_org_foto_grande", "a foto passa do tamanho aceito");
    let bytes = match axum::body::to_bytes(body, AVATAR_BODY_MAX).await {
        Ok(bytes) => bytes,
        Err(e) if crate::http_body_limit::is_limit(&e) => return too_large(),
        Err(_) => return detail(StatusCode::BAD_REQUEST, "erro_corpo_invalido", "corpo inválido"),
    };
    let body: AvatarPutBody = match parse_body(&bytes) { Ok(b) => b, Err(r) => return r };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.put_profile_avatar(&session, &body.content_type, &body.data_base64).await {
        Ok(saved) => json_response(StatusCode::OK, serde_json::to_value(saved).unwrap_or_default()),
        // 413 do Connect vem com `reason` (imagem) ou sem (corpo, recusado antes do serviço): os dois são grande demais.
        Err(e) if e.status() == Some(413) => too_large(),
        Err(e) if e.status() == Some(422) => {
            detail(StatusCode::UNPROCESSABLE_ENTITY, "erro_org_foto_tipo", "o tipo da imagem não confere com o conteúdo")
        }
        Err(e) => map_connect_err(e),
    }
}

async fn avatar_delete(State(st): St) -> Response {
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.delete_profile_avatar(&session).await {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true})),
        Err(e) => map_connect_err(e),
    }
}

async fn member_avatar(State(st): St, headers: HeaderMap, Path((slug, account)): Path<(String, String)>) -> Response {
    if let Err(r) = guard_caller_session(&st.app, &headers).await { return r; }
    let slug = match normalize_slug(&slug) { Ok(v) => v, Err(e) => return validation_err(e) };
    let account = match normalize_slug(&account) { Ok(v) => v, Err(e) => return validation_err(e) };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    match client.get_member_avatar(&session, &slug, &account).await {
        Ok(avatar) => json_response(StatusCode::OK, serde_json::to_value(avatar).unwrap_or_default()),
        // Recusa de aparelho também é 403, com código próprio: só a recusa sem motivo é "fora da empresa".
        Err(e) if e.code() == Code::ConnectRequestFailed && e.status() == Some(403) => {
            detail(StatusCode::FORBIDDEN, "erro_org_foto_sem_acesso", "só quem é da empresa vê a foto dos colegas")
        }
        // 404 sem o corpo do serviço é rota ausente no caminho (Connect antigo), não "sem miniatura".
        Err(e) if e.status() == Some(404) && e.from_service() => {
            detail(StatusCode::NOT_FOUND, "erro_org_foto_inexistente", "este colega não tem miniatura")
        }
        Err(e) => map_connect_err(e),
    }
}

async fn list_orgs(State(st): St, headers: HeaderMap) -> Response {
    if let Err(r) = guard_caller_session(&st.app, &headers).await { return r; }
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    let result = client.list_orgs(&session).await;
    if let Err(r) = guard_caller_session(&st.app, &headers).await { return r; }
    match result {
        Ok(orgs) => json_response(StatusCode::OK, json!({"orgs": orgs})),
        Err(e) => map_connect_err(e),
    }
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
    let result = client.list_org_members(&session, &slug).await;
    if let Err(r) = guard_caller_session(&st.app, &headers).await { return r; }
    match result {
        Ok(resp) => json_response(StatusCode::OK, serde_json::to_value(resp).unwrap_or_default()),
        Err(e) => map_connect_err(e),
    }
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

async fn send_org_share(State(st): St, Path(session_name): Path<String>, bytes: Bytes) -> Response {
    let body: OrgShareBody = match parse_body(&bytes) { Ok(b) => b, Err(r) => return r };
    let org = match normalize_slug(&body.org) { Ok(v) => v, Err(e) => return validation_err(e) };
    let to_account = match normalize_slug(body.to_account.trim().trim_start_matches('@')) { Ok(v) => v, Err(e) => return validation_err(e) };
    let note = match normalize_note(body.note.as_deref()) { Ok(v) => v, Err(e) => return validation_err(e) };
    let pair = match require_pair(&st) { Ok(p) => p, Err(r) => return r };
    if st.local_shares.is_unreadable() {
        return detail(StatusCode::INTERNAL_SERVER_ERROR, "erro_org_gravar_compartilhamento", "arquivo de vínculos locais da empresa ilegível");
    }
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };

    let invited = invited_person(&org, &to_account);
    let (created, members) = tokio::join!(
        create_connect_share(&pair.owner, &session_name, ORG_INVITE_TTL_SECS, Some(invited.clone())),
        client.list_org_members(&session, &org),
    );
    let (share_id, link, _) = match created {
        Ok(v) => v,
        Err(r) => return r,
    };
    name_invited_person(&pair.owner.share.store, &share_id, invited, members);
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
            if let Err(err) = st.local_shares.remember(created.id.clone(), share_id.clone(), Some(&pair.owner.share.store)) {
                let revoke_err = pair.owner.share.store.revoke(&share_id).err();
                let cancel_err = client.cancel_org_session_invite(&session, &created.id).await.err();
                if let Some(r_err) = &revoke_err {
                    st.local_shares.remember_in_memory(created.id.clone(), share_id.clone());
                    tracing::error!(invite_id = %created.id, share_id = %share_id, error = %r_err, "falha ao revogar share local na compensação após erro ao persistir vínculo");
                }
                if let Some(c_err) = &cancel_err {
                    tracing::warn!(invite_id = %created.id, error = %c_err, "falha ao cancelar convite no Connect na compensação após erro ao persistir vínculo");
                }
                let msg = if revoke_err.is_some() {
                    format!("falha ao salvar vínculo local e revogar o share criado ({err}); revogue o compartilhamento manualmente")
                } else {
                    format!("falha ao salvar vínculo local do convite: {err}")
                };
                return detail(StatusCode::INTERNAL_SERVER_ERROR, "erro_org_gravar_compartilhamento", &msg);
            }
            json_response(StatusCode::CREATED, serde_json::to_value(created).unwrap_or_default())
        }
        Err(e) => {
            let _ = pair.owner.share.store.revoke(&share_id);
            map_connect_err(e)
        }
    }
}

async fn send_org_pair(State(st): St, Path(session_name): Path<String>, bytes: Bytes) -> Response {
    send_org_pair_impl(st, session_name, bytes, false, None).await
}

/// Rota dedicada para agentes (MCP / `hangar-send`): força nível `view` e trava fail-closed de sessão compartilhada na borda HTTP.
async fn send_org_pair_agent(State(st): St, Path(session_name): Path<String>, bytes: Bytes) -> Response {
    let (verified_life, _) = match shared_guard::ensure_unshared_http(&st.app, &session_name, shared_guard::ORGS).await {
        Ok(res) => res,
        Err(msg) => return detail(StatusCode::FORBIDDEN, "erro_org_sessao_compartilhada", &msg),
    };
    send_org_pair_impl(st, session_name, bytes, true, Some(verified_life)).await
}

async fn send_org_pair_impl(
    st: Arc<OrgState>,
    session_name: String,
    bytes: Bytes,
    agent_only_view: bool,
    verified_life: Option<Option<String>>,
) -> Response {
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
    if st.local_shares.is_unreadable() {
        return detail(StatusCode::INTERNAL_SERVER_ERROR, "erro_org_gravar_compartilhamento", "arquivo de vínculos locais da empresa ilegível");
    }
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };

    let (expected_life, unshared_members) = if let Some(initial_life) = verified_life {
        match shared_guard::ensure_unshared_http(&st.app, &session_name, shared_guard::ORGS).await {
            Ok((current_life, members)) if current_life == initial_life => (current_life, Some(members)),
            Ok(_) => {
                return detail(
                    StatusCode::FORBIDDEN,
                    "erro_org_sessao_compartilhada",
                    "a sessão mudou durante a verificação de segurança",
                );
            }
            Err(msg) => return detail(StatusCode::FORBIDDEN, "erro_org_sessao_compartilhada", &msg),
        }
    } else {
        (None, None)
    };

    let kind_level = match level { InviteLevel::Full => Kind::Share, InviteLevel::View => Kind::Pair };
    let invited = invited_person(&org, &to_account);
    let (created, members) = tokio::join!(
        create_connect_pair_invite(
            pair,
            &session_name,
            kind_level,
            ORG_INVITE_TTL_SECS,
            expected_life.as_deref(),
            unshared_members.as_deref(),
            Some(invited.clone()),
        ),
        client.list_org_members(&session, &org),
    );
    let (share_id, link, _) = match created {
        Ok(v) => v,
        Err(r) => return r,
    };
    name_invited_person(&pair.owner.share.store, &share_id, invited, members);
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
            if let Err(err) = st.local_shares.remember(created.id.clone(), share_id.clone(), Some(&pair.owner.share.store)) {
                let revoke_err = pair.owner.share.store.revoke(&share_id).err();
                let cancel_err = client.cancel_org_session_invite(&session, &created.id).await.err();
                if let Some(r_err) = &revoke_err {
                    st.local_shares.remember_in_memory(created.id.clone(), share_id.clone());
                    tracing::error!(invite_id = %created.id, share_id = %share_id, error = %r_err, "falha ao revogar share local na compensação após erro ao persistir vínculo");
                }
                if let Some(c_err) = &cancel_err {
                    tracing::warn!(invite_id = %created.id, error = %c_err, "falha ao cancelar convite no Connect na compensação após erro ao persistir vínculo");
                }
                let msg = if revoke_err.is_some() {
                    format!("falha ao salvar vínculo local e revogar o share criado ({err}); revogue o compartilhamento manualmente")
                } else {
                    format!("falha ao salvar vínculo local do convite: {err}")
                };
                return detail(StatusCode::INTERNAL_SERVER_ERROR, "erro_org_gravar_compartilhamento", &msg);
            }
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

/// Quando um convite de par da empresa já havia sido resgatado, desvincula o endereço dos grupos
/// antes de remover de `external_pairs.json`, avisa o outro lado em segundo plano e sincroniza o
/// túnel.
async fn cleanup_revoked_pair(st: &OrgState, pair: &PairState, share_id: &str) {
    if let Err(error) = crate::share::pair_routes::cleanup_revoked_pair(
        &st.app,
        &pair.owner.share,
        pair.remote.clone(),
        share_id,
    ).await {
        tracing::warn!(
            code = "external_pair_prune_failed",
            share_id = %share_id,
            %error,
            "empresa: limpeza completa do par externo revogado falhou; próxima varredura tentará de novo"
        );
    }
    crate::share::owner_routes::sync_tunnel(&pair.owner.share).await;
}

/// Revoga apenas o vínculo local na porta 8766 desta máquina (usado pelo app quando o cancelamento parte de outra máquina).
async fn revoke_local_session_invite(State(st): St, Path(id): Path<String>) -> Response {
    match st.local_shares.lookup(&id) {
        Err(err) => detail(StatusCode::INTERNAL_SERVER_ERROR, "erro_org_gravar_compartilhamento", &err.to_string()),
        Ok(ShareLookup::Absent) => json_response(StatusCode::OK, json!({"found": false, "revoked": false})),
        Ok(ShareLookup::AlreadyRevoked) => json_response(StatusCode::OK, json!({"found": true, "revoked": true})),
        Ok(ShareLookup::Active(share_id)) => {
            let Some(pair) = &st.pair else {
                return detail(StatusCode::SERVICE_UNAVAILABLE, "erro_compartilhar_indisponivel", "compartilhamento indisponível neste servidor");
            };
            if let Err(err) = pair.owner.share.store.revoke(&share_id) {
                return detail(StatusCode::INTERNAL_SERVER_ERROR, "erro_org_gravar_compartilhamento", &format!("falha ao revogar convite local: {err}"));
            }
            cleanup_revoked_pair(&st, pair, &share_id).await;
            if let Err(err) = st.local_shares.mark_revoked(&id) {
                return detail(StatusCode::INTERNAL_SERVER_ERROR, "erro_org_gravar_compartilhamento", &format!("falha ao registrar revogação local: {err}"));
            }
            json_response(StatusCode::OK, json!({"found": true, "revoked": true}))
        }
    }
}

async fn cancel_session_invite(State(st): St, Path(id): Path<String>) -> Response {
    // Revoga primeiro o share local na 8766; se a leitura ou gravação falhar, preserva o estado e não responde sucesso.
    let local_revoked = match st.local_shares.lookup(&id) {
        Err(err) => return detail(StatusCode::INTERNAL_SERVER_ERROR, "erro_org_gravar_compartilhamento", &err.to_string()),
        Ok(ShareLookup::Active(share_id)) => {
            let Some(pair) = &st.pair else {
                return detail(StatusCode::SERVICE_UNAVAILABLE, "erro_compartilhar_indisponivel", "compartilhamento indisponível neste servidor");
            };
            if let Err(err) = pair.owner.share.store.revoke(&share_id) {
                return detail(StatusCode::INTERNAL_SERVER_ERROR, "erro_org_gravar_compartilhamento", &format!("falha ao revogar convite local: {err}"));
            }
            cleanup_revoked_pair(&st, pair, &share_id).await;
            if let Err(err) = st.local_shares.mark_revoked(&id) {
                return detail(StatusCode::INTERNAL_SERVER_ERROR, "erro_org_gravar_compartilhamento", &format!("falha ao registrar revogação local: {err}"));
            }
            true
        }
        Ok(ShareLookup::AlreadyRevoked) => true,
        Ok(ShareLookup::Absent) => false,
    };
    let (client, session) = match connect_for(&st.app).await { Ok(v) => v, Err(r) => return r };
    if let Err(e) = client.cancel_org_session_invite(&session, &id).await {
        return map_connect_err(e);
    }
    st.local_shares.forget_revoked(&id);
    json_response(StatusCode::OK, json!({"ok": true, "local_revoked": local_revoked}))
}

/// O nome do colega na lista de membros; ausente ou sem nome = vazio (o cliente mostra a conta).
fn member_display_name(members: &OrgMembersResponse, account: &str) -> String {
    members.members.iter().find(|m| m.account.eq_ignore_ascii_case(account))
        .and_then(|m| m.display_name.clone()).unwrap_or_default()
}

/// A pessoa convidada como nasce no convite: conta e empresa, o nome ainda vazio.
fn invited_person(org: &str, account: &str) -> PairPerson {
    PairPerson { account: account.to_owned(), display_name: String::new(), org_slug: org.to_owned() }
}

/// Põe no convite `share_id` o nome do colega, lido da lista de membros pedida junto com a criação.
/// Consulta que falha ou colega sem nome deixa só a conta, que o cliente mostra no lugar do nome.
pub fn name_invited_person<E: std::fmt::Display>(
    store: &ShareStore,
    share_id: &str,
    mut person: PairPerson,
    members: Result<OrgMembersResponse, E>,
) {
    let display_name = match members {
        Ok(members) => member_display_name(&members, &person.account),
        Err(e) => {
            tracing::warn!(code = "org_member_name_unavailable", error = %e, "empresa: nome do colega indisponível; convite fica só com a conta");
            return;
        }
    };
    if display_name.is_empty() { return; }
    person.display_name = display_name;
    if let Err(e) = store.set_person(share_id, person) {
        tracing::warn!(code = "org_pair_person_unsaved", error = &e as &dyn std::error::Error, "empresa: nome do colega não gravado");
    }
}

/// Aceita um pedido de par da empresa: valida entrada Connect, destino e disponibilidade do link
/// **antes** de abrir qualquer nova sessão local (evitando sessões órfãs), e sinaliza explicitamente
/// quando `complete` no Connect não confirmar.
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
        Existing { name: String, life: String },
        OpenNew(crate::session_open::SessionOpenRequest),
    }

    let plan = match (body.session.as_deref().map(str::trim).filter(|s| !s.is_empty()), body.new_session) {
        (Some(name), None) => {
            let life = match check_pair_session_eligible(pair, name).await {
                Ok(life) => life,
                Err(r) => return r,
            };
            TargetPlan::Existing { name: name.to_owned(), life }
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

    let opened_new = matches!(plan, TargetPlan::OpenNew(_));
    if opened_new && let Err(r) = probe_pair_link(pair, &fetched.link).await {
        return r;
    }

    let (target_session, opened_life) = match plan {
        TargetPlan::Existing { name, life } => (name, Some(life)),
        TargetPlan::OpenNew(req) => {
            match crate::session_open::server::open_parsed_local_for_owner(&st.app, req).await {
                Ok((name, life)) => (name, life),
                Err(r) => return r,
            }
        }
    };

    let inviter = PairPerson {
        account: fetched.from_account.clone(),
        display_name: fetched.from_display_name.clone().unwrap_or_default(),
        org_slug: fetched.org_slug.clone(),
    };
    let resp = execute_pair_accept_with_base(
        pair,
        target_session.clone(),
        &fetched.link,
        level,
        Some(my_base),
        opened_life.as_deref(),
        Some(inviter),
    )
    .await;
    let status = resp.status();
    let raw = resp.into_body().collect().await.map(|b| b.to_bytes()).unwrap_or_default();
    let mut payload: Value = serde_json::from_slice(&raw).unwrap_or_else(|_| json!({}));

    if !status.is_success() {
        if opened_new {
            let code = payload
                .get("detail")
                .and_then(|d| d.get("code"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let keep_created_session = if is_deterministic_invite_refusal(code) {
                match crate::session_write::bridge::close_opened_local(&st.app, &target_session, opened_life.as_deref()).await {
                    Ok(()) => false,
                    Err(err) => {
                        tracing::warn!(session = %target_session, error = %err, "falha ao encerrar sessão recém-aberta após recusa de par");
                        true
                    }
                }
            } else {
                true
            };
            if keep_created_session
                && let Some(params) = payload
                    .get_mut("detail")
                    .and_then(Value::as_object_mut)
                    .and_then(|d| d.entry("params").or_insert_with(|| json!({})).as_object_mut())
            {
                params.insert("created_session".into(), json!(target_session));
            }
        }
        return json_response(status, payload);
    }

    let mut complete_err = client.complete_org_session_invite(&session_conn, &id).await.err();
    if complete_err.is_some() {
        complete_err = client.complete_org_session_invite(&session_conn, &id).await.err();
    }
    if let Some(err) = complete_err {
        tracing::warn!(code = "org_invite_complete_failed", error = %err, "falha ao finalizar convite de empresa no Connect");
        crate::diag::record(
            crate::diag::diary_dir(),
            vec![json!({"event": "org_invite_complete_failed", "invite_id": id})],
            "empresa",
        );
        if let Some(map) = payload.as_object_mut() {
            map.insert("complete_pending".into(), json!(true));
            map.insert("complete_error".into(), json!(err.to_string()));
        }
    }
    json_response(status, payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Method, Request};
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

    /// As rotas da empresa sobre o Connect da pasta `home/connect`: sem arquivo de ligação, a máquina não está ligada.
    fn org_router(home: &std::path::Path) -> Router {
        let mut app = crate::routes::AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "s".into(),
            auth_token: "owner".into(),
            log_path: None,
            trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        let connect_dir = home.join("connect");
        let devices = Arc::new(crate::connect::devices::Store::new(connect_dir.clone(), None));
        app.connect_supervisor = Arc::new(crate::connect::supervisor::Supervisor::new(connect_dir, home.join("logs"), devices, 0));
        router(Arc::new(OrgState::new(Arc::new(app), None)))
    }

    #[tokio::test]
    async fn unlinked_machine_returns_connect_not_linked() {
        let home = tempfile::tempdir().unwrap();
        let (status, body) = call(&org_router(home.path()), Method::GET, "/api/orgs", None).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["detail"]["code"], "connect_not_linked");
    }

    /// Connect de mentira: grava o corpo de cada `PUT /v1/profile` e responde as rotas da foto pelo contrato.
    #[derive(Default)]
    struct FakeConnect {
        profile_puts: Mutex<Vec<Value>>,
        /// `None`: o `GET /v1/profile` sai sem os campos da foto, como no Connect antigo.
        profile_version: Mutex<Option<u64>>,
    }

    async fn fake_connect() -> (Arc<FakeConnect>, std::net::SocketAddr) {
        use axum::body::Bytes;
        use axum::response::IntoResponse;
        type F = State<Arc<FakeConnect>>;
        // O servidor compila o axum sem o recurso `json`: corpo lido como bytes, resposta pelo `json_response`.
        fn body_json(bytes: &Bytes) -> Value { serde_json::from_slice(bytes).unwrap_or(Value::Null) }
        async fn connect_profile_get(State(f): F) -> Response {
            match *f.profile_version.lock().unwrap() {
                None => json_response(StatusCode::OK, json!({"account": "ana", "display_name": "Ana"})),
                Some(version) => json_response(StatusCode::OK, json!({"account": "ana", "display_name": "Ana", "avatar_url": null, "avatar_version": version})),
            }
        }
        async fn connect_profile_put(State(f): F, bytes: Bytes) -> Response {
            f.profile_puts.lock().unwrap().push(body_json(&bytes));
            json_response(StatusCode::OK, json!({"account": "ana", "display_name": null, "avatar_url": "https://x.test/ana.png", "avatar_version": 3}))
        }
        async fn connect_avatar_put(bytes: Bytes) -> Response {
            let body = body_json(&bytes);
            match body["data_base64"].as_str() {
                Some("grande") => json_response(StatusCode::PAYLOAD_TOO_LARGE, json!({"error": "too large", "reason": "avatar_too_large"})),
                Some("enorme") => (StatusCode::PAYLOAD_TOO_LARGE, "length limit exceeded").into_response(),
                Some("tipo") => json_response(StatusCode::UNPROCESSABLE_ENTITY, json!({"error": "type mismatch", "reason": null})),
                _ => json_response(StatusCode::OK, json!({"account": "ana", "avatar_version": 4})),
            }
        }
        async fn connect_member_avatar(Path((_, account)): Path<(String, String)>) -> Response {
            match account.as_str() {
                "bia" => json_response(StatusCode::OK, json!({"content_type": "image/png", "data_base64": "iVBORw0KGgo="})),
                "zed" => json_response(StatusCode::FORBIDDEN, json!({"error": "forbidden", "reason": null})),
                _ => json_response(StatusCode::NOT_FOUND, json!({"error": "not found", "reason": null})),
            }
        }
        async fn connect_members() -> Response {
            json_response(StatusCode::OK, json!({"org": {"slug": "acme", "name": "Acme", "role": "member"},
                "members": [{"account": "bia", "role": "member", "online": true, "avatar_url": null, "avatar_version": 2}]}))
        }
        let fake = Arc::new(FakeConnect::default());
        let app = Router::new()
            .route("/v1/profile", get(connect_profile_get).put(connect_profile_put))
            .route("/v1/profile/avatar", put(connect_avatar_put).delete(|| async { json_response(StatusCode::OK, json!({"ok": true})) }))
            .route("/v1/orgs/{slug}/members", get(connect_members))
            .route("/v1/orgs/{slug}/members/{account}/avatar", get(connect_member_avatar))
            .with_state(fake.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (fake, addr)
    }

    /// As rotas da empresa numa máquina ligada ao Connect de mentira em `service`.
    fn linked_router(home: &std::path::Path, service: std::net::SocketAddr) -> Router {
        use base64::Engine as _;
        let linked = hangar_connect::state::Linked {
            service_url: format!("http://{service}"), account: "ana".into(), machine_id: "pc1".into(),
            machine_key: "chave-de-maquina-de-teste".into(), host: "pc1.ana.hangar.dev.br".into(),
            guest_host: "pc1--guest.ana.hangar.dev.br".into(), preview_host: "pc1--preview.ana.hangar.dev.br".into(),
            hook_host: None, frps_addr: "frps.hangar.dev.br:443".into(), frps_token: "token-do-frps-de-teste".into(),
            service_public_key: base64::engine::general_purpose::STANDARD.encode([7u8; 32]),
            guest_published: false, preview_published: false, hook_published: false,
        };
        hangar_connect::state::write(&home.join("connect"), &linked).unwrap();
        org_router(home)
    }

    async fn call(router: &Router, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder().method(method).uri(uri).header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let resp = router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn profile_put_forwards_only_the_fields_present_and_null_erases() {
        let home = tempfile::tempdir().unwrap();
        let (fake, service) = fake_connect().await;
        let router = linked_router(home.path(), service);

        let (status, body) = call(&router, Method::PUT, "/api/orgs/profile", Some(json!({"avatar_url": " https://x.test/ana.png "}))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!((body["avatar_url"].as_str(), body["avatar_version"].as_u64()), (Some("https://x.test/ana.png"), Some(3)));
        call(&router, Method::PUT, "/api/orgs/profile", Some(json!({"display_name": null}))).await;
        call(&router, Method::PUT, "/api/orgs/profile", Some(json!({"display_name": "  Ana  ", "avatar_url": ""}))).await;

        let sent = fake.profile_puts.lock().unwrap().clone();
        assert_eq!(sent[0], json!({"avatar_url": "https://x.test/ana.png"}), "sem display_name: o nome fica como está");
        assert_eq!(sent[1], json!({"display_name": null}), "null apaga o nome e não mexe na foto");
        assert_eq!(sent[2], json!({"display_name": "Ana", "avatar_url": null}), "vazio apaga");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn profile_get_answers_avatar_version_only_when_the_connect_does() {
        let home = tempfile::tempdir().unwrap();
        let (fake, service) = fake_connect().await;
        let router = linked_router(home.path(), service);
        let (status, body) = call(&router, Method::GET, "/api/orgs/profile", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body, json!({"account": "ana", "display_name": "Ana", "avatar_url": null}), "Connect sem foto: sem avatar_version");
        *fake.profile_version.lock().unwrap() = Some(0);
        let (_, body) = call(&router, Method::GET, "/api/orgs/profile", None).await;
        assert_eq!(body, json!({"account": "ana", "display_name": "Ana", "avatar_url": null, "avatar_version": 0}), "0 também vai");
        let (_, members) = call(&router, Method::GET, "/api/orgs/acme/members", None).await;
        assert_eq!(members["members"][0]["avatar_version"], 2, "a lista de membros leva os campos da foto: {members}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn avatar_put_maps_the_connect_refusals_to_their_own_codes() {
        let home = tempfile::tempdir().unwrap();
        let (_fake, service) = fake_connect().await;
        let router = linked_router(home.path(), service);
        let photo = |data: &str| json!({"content_type": "image/png", "data_base64": data});

        let (status, body) = call(&router, Method::PUT, "/api/orgs/profile/avatar", Some(photo("iVBORw0KGgo="))).await;
        assert_eq!((status, body), (StatusCode::OK, json!({"account": "ana", "avatar_version": 4})));
        for data in ["grande", "enorme"] {
            let (status, body) = call(&router, Method::PUT, "/api/orgs/profile/avatar", Some(photo(data))).await;
            assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{data}: {body}");
            assert_eq!(body["detail"]["code"], "erro_org_foto_grande", "{data}: 413 com ou sem reason");
        }
        let (status, body) = call(&router, Method::PUT, "/api/orgs/profile/avatar", Some(photo("tipo"))).await;
        assert_eq!((status, body["detail"]["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("erro_org_foto_tipo")));
        let (status, body) = call(&router, Method::PUT, "/api/orgs/profile/avatar", Some(photo("A".repeat(AVATAR_BODY_MAX).as_str()))).await;
        assert_eq!((status, body["detail"]["code"].as_str()), (StatusCode::PAYLOAD_TOO_LARGE, Some("erro_org_foto_grande")),
            "corpo acima do teto nem sai daqui");
        let (status, body) = call(&router, Method::DELETE, "/api/orgs/profile/avatar", None).await;
        assert_eq!((status, body), (StatusCode::OK, json!({"ok": true})));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn member_avatar_passes_the_thumbnail_and_names_403_and_404() {
        let home = tempfile::tempdir().unwrap();
        let (_fake, service) = fake_connect().await;
        let router = linked_router(home.path(), service);
        let (status, body) = call(&router, Method::GET, "/api/orgs/acme/members/bia/avatar", None).await;
        assert_eq!((status, body), (StatusCode::OK, json!({"content_type": "image/png", "data_base64": "iVBORw0KGgo="})));
        let (status, body) = call(&router, Method::GET, "/api/orgs/acme/members/zed/avatar", None).await;
        assert_eq!((status, body["detail"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("erro_org_foto_sem_acesso")));
        let (status, body) = call(&router, Method::GET, "/api/orgs/acme/members/caio/avatar", None).await;
        assert_eq!((status, body["detail"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("erro_org_foto_inexistente")));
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

    #[test]
    fn local_share_store_persists_across_restarts_without_fifo_eviction() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("org_local_shares.json");
        let store = LocalShareStore::open(path.clone());
        for i in 0..300 {
            store.remember(format!("inv-{i}"), format!("share-{i}"), None).unwrap();
        }
        let reopened = LocalShareStore::open(path.clone());
        assert_eq!(reopened.lookup("inv-0").unwrap(), ShareLookup::Active("share-0".into()));
        assert_eq!(reopened.lookup("inv-299").unwrap(), ShareLookup::Active("share-299".into()));
        reopened.mark_revoked("inv-0").unwrap();
        let reopened_after_revoke = LocalShareStore::open(path);
        assert_eq!(reopened_after_revoke.lookup("inv-0").unwrap(), ShareLookup::AlreadyRevoked);
        reopened_after_revoke.forget_revoked("inv-0");
        assert_eq!(reopened_after_revoke.lookup("inv-0").unwrap(), ShareLookup::Absent);
    }

    #[test]
    fn local_share_store_blocks_operations_and_preserves_corrupted_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("org_local_shares.json");
        std::fs::write(&path, b"{corrompido").unwrap();
        let store = LocalShareStore::open(path.clone());
        assert!(store.is_unreadable());
        assert!(store.lookup("inv-1").is_err());
        assert!(store.remember("inv-2".into(), "share-2".into(), None).is_err());
        assert!(store.mark_revoked("inv-1").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{corrompido");
    }
}
