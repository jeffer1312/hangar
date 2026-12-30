//! Rotas do dono para compartilhar uma sessão (`share_api.py`) e a varredura de convites e Funnel.
//!
//! Só o dono chega aqui: quem monta o roteador põe a checagem de dono na frente.
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use axum::{Router, extract::{Path, RawQuery, State}, http::StatusCode, response::{IntoResponse, Response}, routing::{delete, get}};
use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use hangar_api::session::PairPerson;
use serde_json::{Value, json};

use super::store::Kind;
use super::tunnel::{self, GUEST_PORT, TunnelError};
use super::{ShareState, life};
use crate::connect::certificate::CertificateFailure;
use crate::query::bool_param;
use crate::session_write::{detail, json_response};
use crate::share_reach::{InviteLink, Probe, check_until};

/// O Funnel sobrevive um pouco ao último convite: o convidado ainda conectado precisa alcançar
/// o servidor para receber o "encerrado" em vez de parecer que a máquina caiu.
pub const ENDED_GRACE: Duration = Duration::from_secs(120);
pub const SWEEP_EVERY: Duration = Duration::from_secs(60);

/// Rede da casa: os testes trocam por um falso, a 8766 desta máquina pode estar em uso.
pub trait LocalNet: Send + Sync {
    fn lan_ip(&self) -> String;
    fn listening<'a>(&'a self, ip: &'a str, port: u16) -> BoxFuture<'a, bool>;
}

pub struct RealNet;

impl LocalNet for RealNet {
    // Nenhum pacote sai: o `connect` em UDP só escolhe a interface de saída.
    fn lan_ip(&self) -> String {
        std::net::UdpSocket::bind("0.0.0.0:0")
            .and_then(|s| { s.connect("8.8.8.8:80")?; s.local_addr() })
            .map(|a| a.ip().to_string()).unwrap_or_else(|_| "127.0.0.1".into())
    }
    fn listening<'a>(&'a self, ip: &'a str, port: u16) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            matches!(tokio::time::timeout(Duration::from_secs(1), tokio::net::TcpStream::connect((ip, port))).await, Ok(Ok(_)))
        })
    }
}

pub struct Reach { pub probe: Probe, pub every: Duration, pub deadline: Duration }

impl Reach {
    // Mesmos valores da rota `/api/share/reachability`.
    pub fn production() -> Self {
        Self { probe: Probe::production(), every: Duration::from_secs(5), deadline: Duration::from_secs(180) }
    }

    /// Só a primeira prévia espera, e quem pediu está olhando a tela.
    pub fn preview() -> Self {
        Self { probe: Probe::production(), every: Duration::from_secs(2), deadline: Duration::from_secs(45) }
    }
}

pub struct OwnerShareState {
    pub share: Arc<ShareState>,
    /// Porta da API do dono: igual à do convite, o Funnel exporia a API na internet.
    pub owner_port: u16,
    /// Endereço de escuta configurado (`CP_LAN_BIND_IP`).
    pub bind_ip: String,
    pub net: Arc<dyn LocalNet>,
    pub reach: Reach,
}

type St = State<Arc<OwnerShareState>>;

// O Python não tratava falha de disco: virava o 500 cru do servidor.
pub(super) fn io_failed(e: impl std::fmt::Display) -> Response {
    tracing::warn!(%e, "[share] gravar shares.json falhou");
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

/// Espera `path` abrir pela internet no endereço desta máquina; no prazo sem abrir, devolve a recusa com a etapa e,
/// quando o Connect está sem certificado, o motivo.
pub(super) async fn unreached(st: &OwnerShareState, base: &str, path: String) -> Option<Response> {
    let authority = base.strip_prefix("https://").unwrap_or("");
    let host = authority.rsplit_once(':').map_or(authority, |(h, _)| h);
    let target = InviteLink { host: host.into(), path };
    let failure = check_until(&st.reach.probe, &target, st.reach.every, st.reach.deadline).await.err()?;
    let mut params = serde_json::to_value(&failure).unwrap_or_default();
    if let Some(supervisor) = &st.share.connect && let Some(cause) = supervisor.certificate_failure(&target.host).await {
        params["cause"] = cause.code.into();
    }
    let msg = format!("o link não abriu pela internet: {}", params["detail"].as_str().unwrap_or(""));
    Some(detail(StatusCode::CONFLICT, "share_reach_failed", &msg, params))
}

/// O link só sai depois de abrir pela internet; falhou, o convite `id` é revogado e a recusa volta.
pub(super) async fn reach_or_revoke(st: &OwnerShareState, base: &str, path: String, id: &str) -> Option<Response> {
    let refusal = unreached(st, base, path).await?;
    if let Err(e) = st.share.store.revoke(id) { return Some(io_failed(e)) }
    Some(refusal)
}

pub(super) fn prereq_error(e: TunnelError) -> Response {
    let mut params = json!({"missing": e.missing, "fix": e.fix});
    if let Some(url) = e.enable_url {
        params["enable_url"] = url.into();
    }
    let msg = format!("falta preparar o compartilhamento: {}", e.fix);
    detail(StatusCode::CONFLICT, "erro_compartilhar_pre_requisito", &msg, params)
}

/// Revogar nunca falha por causa do túnel: o registro já saiu e a varredura tenta de novo.
/// Quem nunca compartilhou pela internet não passa pelo tailscale: o Funnel da 8443 pode ser dele.
pub async fn sync_tunnel(share: &ShareState) {
    let store = &share.store;
    if share.tunnel.held() || !(store.has_any(true) || share.tunnel.borrowed()) {
        return;
    }
    // O site do Connect fica de pé, e o `tailscale` ausente viraria um aviso por minuto.
    if share.connect_entrance().await.is_some() {
        return;
    }
    let active = store.has_active(true) || store.recently_ended(ENDED_GRACE.as_secs_f64(), true);
    // Já desligado e nada a ligar: não abre um `tailscale` por minuto durante os dias em que o revogado fica guardado.
    if !active && share.tunnel.applied() == Some(false) {
        return;
    }
    match tunnel::sync(&*share.tailscale, active).await {
        Ok(known) => {
            share.tunnel.set_applied(known.then_some(active));
            if known { share.tunnel.set_borrowed(false); }
        }
        Err(e) => {
            share.tunnel.set_applied(None);
            tracing::warn!(fix = %e.fix, "[share] sincronizar funnel falhou");
        }
    }
}

/// Varredura completa no servidor: revoga convites mortos/renascidos, desvincula e poda pares
/// externos cuja raiz já foi revogada (mantendo coerência com os sidecars de grupo) e sincroniza o
/// túnel.
pub async fn sweep_once_for_app(
    app: &crate::routes::AppState,
    share: &ShareState,
    remote: Arc<dyn super::pair_routes::Remote>,
) {
    if let Err(e) = life::sweep(&share.store, &share.lives).await {
        tracing::warn!(%e, "[share] varredura de convites falhou");
    }
    if let Err(e) = super::pair_routes::prune_revoked_pairs(app, share, remote).await {
        tracing::warn!(%e, "[share] poda de pares externos revogados incompleta");
    }
    sync_tunnel(share).await;
}

/// Convite publicado sem certificado não abre para ninguém, e o motivo só existe no log do Caddy desta máquina.
/// `reported`: a última recusa já anotada, para o diário não repetir a mesma a cada volta.
async fn report_guest_certificate(app: &crate::routes::AppState, share: &ShareState, reported: &mut Option<CertificateFailure>) {
    let Some(supervisor) = &share.connect else { return };
    let Some(linked) = supervisor.linked().await.filter(|linked| linked.guest_published) else { return };
    let Some(cause) = supervisor.certificate_failure(&linked.guest_host).await else { return };
    if reported.as_ref() == Some(&cause) { return }
    app.diag.report_with("connect.guest_certificate_failed", "", cause.code, "o endereço do convite está sem certificado",
        json!({"detalhe": &cause.detail}));
    *reported = Some(cause);
}

pub async fn sweep_loop(app: Arc<crate::routes::AppState>, share: Arc<ShareState>, every: Duration) {
    let remote: Arc<dyn super::pair_routes::Remote> = Arc::new(super::pair_routes::Direct);
    let mut reported = None;
    loop {
        // Uma rodada ruim não mata o laço.
        if AssertUnwindSafe(sweep_once_for_app(&app, &share, remote.clone())).catch_unwind().await.is_err() {
            tracing::error!("[share] varredura entrou em pânico");
        }
        report_guest_certificate(&app, &share, &mut reported).await;
        tokio::time::sleep(every).await;
    }
}

async fn create(State(st): St, Path(name): Path<String>, RawQuery(query): RawQuery) -> Response {
    let query: HashMap<String, String> = form_urlencoded::parse(query.unwrap_or_default().as_bytes()).into_owned().collect();
    let local = match bool_param(&query, "local") { Ok(v) => v, Err(r) => return *r };
    let share = &st.share;
    let Some(life) = share.lives.life(&name, true).await else {
        return detail(StatusCode::NOT_FOUND, "erro_sessao_inexistente", "sessão não encontrada", json!({}));
    };
    if st.owner_port == GUEST_PORT {
        let msg = format!("o app roda na porta do convite ({GUEST_PORT}): troque CP_PORT no backend/.env e reinicie");
        return detail(StatusCode::CONFLICT, "erro_compartilhar_porta_do_convite", &msg, json!({"port": GUEST_PORT}));
    }
    if local {
        // Mesma rede, sem Tailscale: só com a porta do convite de fato escutando no IP da rede.
        let ip = st.net.lan_ip();
        if !matches!(st.bind_ip.as_str(), "0.0.0.0" | "::") || !st.net.listening(&ip, GUEST_PORT).await {
            return detail(StatusCode::CONFLICT, "erro_compartilhar_sem_rede_local",
                "esta máquina só escuta em 127.0.0.1: grave CP_LAN_BIND_IP=0.0.0.0 no backend/.env e reinicie", json!({}));
        }
        let (s, code) = match share.store.create(&name, Some(life), Kind::Share, true) { Ok(v) => v, Err(e) => return io_failed(e) };
        let link = format!("http://{ip}:{GUEST_PORT}/convite/{code}");
        return json_response(StatusCode::OK, json!({"id": s.id, "link": link, "expires_at": s.code_expires_at}));
    }
    let base = match share.open_guest_url().await { Ok(b) => b, Err(e) => return prereq_error(e) };
    let (s, code) = match share.store.create(&name, Some(life), Kind::Share, false) { Ok(v) => v, Err(e) => return io_failed(e) };
    if let Some(refusal) = reach_or_revoke(&st, &base, format!("/convite/{code}"), &s.id).await { return refusal }
    json_response(StatusCode::OK, json!({"id": s.id, "link": format!("{base}/convite/{code}"), "expires_at": s.code_expires_at}))
}

/// Convite de compartilhamento forçando a entrada `--guest` do Connect (para a caixa da empresa),
/// gravado já com a pessoa convidada.
pub(crate) async fn create_connect_share(st: &OwnerShareState, name: &str, ttl: f64, person: Option<PairPerson>) -> Result<(String, String, f64), Response> {
    let share = &st.share;
    let Some(life) = share.lives.life(name, true).await else {
        return Err(detail(StatusCode::NOT_FOUND, "erro_sessao_inexistente", "sessão não encontrada", json!({})));
    };
    if st.owner_port == GUEST_PORT {
        let msg = format!("o app roda na porta do convite ({GUEST_PORT}): troque CP_PORT no backend/.env e reinicie");
        return Err(detail(StatusCode::CONFLICT, "erro_compartilhar_porta_do_convite", &msg, json!({"port": GUEST_PORT})));
    }
    let base = share.open_connect_guest_url().await.map_err(prereq_error)?;
    let (s, code) = share.store.create_with_ttl(name, Some(life), Kind::Share, false, ttl, person).map_err(io_failed)?;
    if let Some(refusal) = reach_or_revoke(st, &base, format!("/convite/{code}"), &s.id).await {
        return Err(refusal);
    }
    Ok((s.id, format!("{base}/convite/{code}"), s.code_expires_at))
}

async fn list(State(st): St, Path(name): Path<String>) -> Response {
    let shares: Vec<Value> = st.share.store.list_for(&name).into_iter().map(|s| {
        let mut row = json!({
            "id": s.id, "device": s.device, "created_at": s.created_at, "redeemed_at": s.redeemed_at,
            "expires_at": s.code_expires_at, "pending": s.redeemed_at.is_none(),
        });
        // Só o convite que veio da empresa tem pessoa; sem ela o campo não vai.
        if let Some(person) = s.person { row["person"] = json!(person); }
        row
    }).collect();
    json_response(StatusCode::OK, json!({"shares": shares}))
}

async fn revoke_one(State(st): St, Path((name, id)): Path<(String, String)>) -> Response {
    let store = &st.share.store;
    let revoked = if store.list_for(&name).iter().any(|s| s.id == id) {
        match store.revoke(&id) { Ok(v) => v, Err(e) => return io_failed(e) }
    } else { false };
    if !revoked {
        return detail(StatusCode::NOT_FOUND, "erro_compartilhamento_inexistente", "compartilhamento não encontrado", json!({}));
    }
    sync_tunnel(&st.share).await;
    json_response(StatusCode::OK, json!({"ok": true}))
}

async fn revoke_all(State(st): St, Path(name): Path<String>) -> Response {
    // O botão não derruba um par.
    let n = match st.share.store.revoke_session(&name, Some(Kind::Share)) { Ok(n) => n, Err(e) => return io_failed(e) };
    sync_tunnel(&st.share).await;
    json_response(StatusCode::OK, json!({"ok": true, "revoked": n}))
}

async fn prereqs(State(st): St) -> Response {
    if st.share.connect_entrance().await.is_some() {
        return json_response(StatusCode::OK, json!({"missing": [], "fix": "", "enable_url": null}));
    }
    match tunnel::prereqs(&*st.share.tailscale).await {
        Ok(p) => json_response(StatusCode::OK, json!({"missing": p.missing, "fix": p.fix, "enable_url": p.enable_url})),
        // Sem tailscale ou deslogado: mesma resposta do gerar, e quem confere segue esperando.
        Err(fix) => prereq_error(TunnelError { missing: vec![], fix, enable_url: None }),
    }
}

pub fn owner_router(state: Arc<OwnerShareState>) -> Router {
    Router::new()
        .route("/api/share/prereqs", get(prereqs))
        .route("/api/sessions/{name}/share", get(list).post(create).delete(revoke_all))
        .route("/api/sessions/{name}/share/{id}", delete(revoke_one))
        .with_state(state)
}

