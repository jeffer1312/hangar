//! Catálogo e cache em segundo plano da frota de máquinas do dono (`~/.hangar/fleet-snapshot.json`),
//! perfil da máquina (`GET`/`PUT /api/machine/profile`) e resumo compacto para injeção nos agentes.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::json;

use hangar_placement::profile::{self, MachineCapabilities, MachineProfile, MachineService, normalize_machine_token};
use hangar_placement::store::SaveError;
use hangar_placement::{KnownRepo, MachineFacts};

use crate::placement::facts;
use crate::routes::{AppState, owner_gate};
use crate::session_write::{detail_body, json_response};

const INITIAL_DELAY: Duration = Duration::from_secs(2);
const REFRESH_EVERY: Duration = Duration::from_secs(120);
const CACHE_TTL_SECS: i64 = 60;
const PEER_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PROFILE_BODY: usize = 32 * 1024;
const MAX_REPOS_SUMMARY: usize = 5;
const MAX_NOTES_SUMMARY_CHARS: usize = 90;

/// Retrato consolidado das máquinas do dono (esta + peers de `peers.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FleetSnapshot {
    pub updated_at: i64,
    pub local_id: String,
    pub machines: Vec<FleetMachine>,
}

/// Estado, perfil, carga, repositórios e serviços de uma máquina da frota.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FleetMachine {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    pub this_machine: bool,
    pub online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<MachineProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mem_total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mem_available: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_pct: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<KnownRepo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<MachineService>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<MachineCapabilities>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Resultado da resolução de um nome/apelido de máquina.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveResult {
    Local,
    Peer(String),
    Ambiguous(Vec<String>),
    NotFound,
}

/// Serviço em memória + disco da frota de máquinas do dono.
#[derive(Default)]
pub struct Fleet {
    cache: RwLock<Option<FleetSnapshot>>,
    refresh_lock: tokio::sync::Mutex<()>,
}

impl Fleet {
    /// Último retrato em memória (ou carregado do disco sem tocar na rede).
    pub fn cached(&self, hangar_dir: &Path) -> Option<FleetSnapshot> {
        if let Some(snap) = self.cache.read().unwrap_or_else(|e| e.into_inner()).clone() {
            return Some(snap);
        }
        let disk = load_snapshot(hangar_dir)?;
        *self.cache.write().unwrap_or_else(|e| e.into_inner()) = Some(disk.clone());
        Some(disk)
    }

    /// Devolve o retrato recente (cache < 60 s) ou atualiza em paralelo com prazo curto por peer.
    pub async fn snapshot(&self, st: &Arc<AppState>, force_refresh: bool) -> FleetSnapshot {
        if !force_refresh
            && let Some(snap) = self.cached(&st.hangar_dir)
            && now_secs().saturating_sub(snap.updated_at) < CACHE_TTL_SECS
        {
            return snap;
        }
        self.refresh(st).await
    }

    /// Atualiza a máquina local e todos os peers ativos em paralelo e persiste `~/.hangar/fleet-snapshot.json`.
    pub async fn refresh(&self, st: &Arc<AppState>) -> FleetSnapshot {
        let _guard = self.refresh_lock.lock().await;
        let previous = self.cached(&st.hangar_dir);
        let snap = collect_snapshot(st, previous.as_ref()).await;
        *self.cache.write().unwrap_or_else(|e| e.into_inner()) = Some(snap.clone());
        let dir = st.hangar_dir.clone();
        let to_save = snap.clone();
        let _ = tokio::task::spawn_blocking(move || save_snapshot(&dir, &to_save)).await;
        snap
    }

    /// Resolve `raw` para a máquina local ou para uma chave do `peers.json` (aceita id, server_id, rótulo, apelido e grafia tolerante).
    pub async fn resolve_machine(&self, st: &Arc<AppState>, raw: &str) -> ResolveResult {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return ResolveResult::NotFound;
        }
        let local_id = st.current_server_id();
        if trimmed.eq_ignore_ascii_case("local") || (!local_id.is_empty() && trimmed == local_id) {
            return ResolveResult::Local;
        }
        let peer_keys = st.peers.addressable().await;
        if peer_keys.contains(trimmed) {
            return ResolveResult::Peer(trimmed.to_owned());
        }
        if let Some(snap) = self.cached(&st.hangar_dir) {
            let found = resolve_machine_in(&snap, &local_id, trimmed);
            if found != ResolveResult::NotFound {
                return found;
            }
        }
        // Cache vazio ou desatualizado: atualiza uma vez antes de declarar desconhecida.
        let fresh = self.refresh(st).await;
        resolve_machine_in(&fresh, &local_id, trimmed)
    }
}

/// Tarefa periódica de atualização da frota na subida do servidor.
pub fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(INITIAL_DELAY).await;
        loop {
            let _ = st.fleet.refresh(&st).await;
            tokio::time::sleep(REFRESH_EVERY).await;
        }
    })
}

/// Caminho do cache em disco: `~/.hangar/fleet-snapshot.json`.
pub fn snapshot_path(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("fleet-snapshot.json")
}

/// Lê `~/.hangar/fleet-snapshot.json` direto do disco (sem rede; seguro para hooks de SessionStart).
pub fn load_snapshot(hangar_dir: &Path) -> Option<FleetSnapshot> {
    let raw = hangar_core::fs::read_replaced(&snapshot_path(hangar_dir)).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn save_snapshot(hangar_dir: &Path, snap: &FleetSnapshot) -> std::io::Result<()> {
    std::fs::create_dir_all(hangar_dir)?;
    let bytes = serde_json::to_vec_pretty(snap).map_err(std::io::Error::other)?;
    hangar_core::fs::atomic_write(&snapshot_path(hangar_dir), &bytes)
}

/// `GET /api/fleet[?refresh=1]`: só do dono.
pub async fn fleet_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return response;
    }
    let refresh = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
        .any(|(k, v)| k == "refresh" && matches!(v.as_ref(), "1" | "true"));
    let snap = st.fleet.snapshot(&st, refresh).await;
    json_response(StatusCode::OK, json!(snap))
}

/// `GET`/`PUT /api/machine/profile`: lê ou salva `~/.hangar/machine-profile.json` (só do dono).
pub async fn profile_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return response;
    }
    let home = st.accounts.env.home.clone();
    if req.method() != Method::PUT {
        return match tokio::task::spawn_blocking(move || profile::load_profile(&home)).await {
            Ok(Ok(p)) => json_response(StatusCode::OK, json!(p)),
            _ => json_response(
                StatusCode::SERVICE_UNAVAILABLE,
                detail_body("machine_profile_unavailable", "não foi possível ler o perfil desta máquina", json!({})),
            ),
        };
    }
    let parsed = to_bytes(req.into_body(), MAX_PROFILE_BODY)
        .await
        .ok()
        .and_then(|raw| serde_json::from_slice::<MachineProfile>(&raw).ok());
    let Some(incoming) = parsed else {
        return json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            detail_body("erro_corpo_invalido", "perfil da máquina inválido", json!({})),
        );
    };
    match tokio::task::spawn_blocking(move || profile::save_profile(&home, &incoming)).await {
        Ok(Ok(saved)) => {
            let st_refresh = st.clone();
            tokio::spawn(async move {
                let _ = st_refresh.fleet.refresh(&st_refresh).await;
            });
            json_response(StatusCode::OK, json!(saved))
        }
        Ok(Err(SaveError::Invalid(invalid))) => json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            detail_body("machine_profile_invalid", "perfil da máquina inválido", json!({"field": invalid.field})),
        ),
        _ => json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            detail_body("machine_profile_unavailable", "não foi possível salvar o perfil desta máquina", json!({})),
        ),
    }
}

/// Filtra a lista de máquinas por termos (AND case-insensitive em id, perfil, SO, repos, serviços, providers e capacidades).
pub fn filter_machines(machines: &[FleetMachine], query: &str) -> Vec<FleetMachine> {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).filter(|t| !t.is_empty()).collect();
    if terms.is_empty() {
        return machines.to_vec();
    }
    let norm_query = normalize_machine_token(query);
    machines
        .iter()
        .filter(|m| machine_matches(m, &terms, &norm_query))
        .cloned()
        .collect()
}

/// Resolução pura sobre um [`FleetSnapshot`].
pub fn resolve_machine_in(snap: &FleetSnapshot, local_id: &str, raw: &str) -> ResolveResult {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ResolveResult::NotFound;
    }
    if trimmed.eq_ignore_ascii_case("local") || (!local_id.is_empty() && trimmed == local_id) {
        return ResolveResult::Local;
    }
    // 1. Chave exata (`id`).
    if let Some(m) = snap.machines.iter().find(|m| m.id == trimmed) {
        return result_for(m);
    }
    // 2. `server_id` exato.
    if let Some(m) = snap.machines.iter().find(|m| m.server_id.as_deref() == Some(trimmed)) {
        return result_for(m);
    }
    // 3. Rótulo ou apelido exato (case-insensitive).
    let lower = trimmed.to_lowercase();
    let by_label: Vec<&FleetMachine> = snap
        .machines
        .iter()
        .filter(|m| {
            m.id.to_lowercase() == lower
                || m.server_id.as_deref().is_some_and(|s| s.to_lowercase() == lower)
                || m.profile.as_ref().is_some_and(|p| {
                    p.label.as_deref().is_some_and(|l| l.to_lowercase() == lower)
                        || p.aliases.iter().any(|a| a.to_lowercase() == lower)
                })
        })
        .collect();
    if let Some(resolved) = pick_unique(&by_label) {
        return resolved;
    }
    // 4. Token normalizado (`"workstation 2"` == `"workstation-02"`).
    let target_norm = normalize_machine_token(trimmed);
    if target_norm.is_empty() {
        return ResolveResult::NotFound;
    }
    let by_norm: Vec<&FleetMachine> = snap
        .machines
        .iter()
        .filter(|m| normalized_names(m).iter().any(|n| n == &target_norm))
        .collect();
    pick_unique(&by_norm).unwrap_or(ResolveResult::NotFound)
}

/// Resumo compacto da frota (~150–250 tokens) para injeção no `SessionStart` e no `who_am_i`.
/// Retorna `None` quando o usuário tem só esta máquina sem perfil nem `server_id`.
pub fn render_context_summary(snap: &FleetSnapshot) -> Option<String> {
    let local = snap.machines.iter().find(|m| m.this_machine);
    let others: Vec<&FleetMachine> = snap.machines.iter().filter(|m| !m.this_machine).collect();
    let has_local_identity = !snap.local_id.is_empty()
        || local.and_then(|m| m.profile.as_ref()).is_some_and(|p| !p.is_empty());
    if others.is_empty() && !has_local_identity {
        return None;
    }
    let mut lines = Vec::new();
    let local_name = if !snap.local_id.is_empty() {
        snap.local_id.as_str()
    } else {
        local.map_or("local", |m| m.id.as_str())
    };
    let local_os = local.and_then(|m| m.os.as_deref()).unwrap_or(std::env::consts::OS);
    let local_desc = local.and_then(|m| format_profile_brief(m.profile.as_ref()));
    let head = match local_desc {
        Some(desc) => format!("[hangar: frota] Esta máquina: {local_name} ({local_os}) — {desc}"),
        None => format!("[hangar: frota] Esta máquina: {local_name} ({local_os})"),
    };
    lines.push(head);
    if !others.is_empty() {
        lines.push("Outras máquinas do dono:".into());
        for m in &others {
            lines.push(format_peer_line(m));
        }
        lines.push(
            "Antes de perguntar em qual PC um projeto, serviço ou conversa está — ou dizer que algo não existe aqui — consulte as tools MCP `machines` (projetos, pastas, SO e notas de cada PC) e `sessions` (sessões vivas em todos os PCs).".into(),
        );
    }
    Some(lines.join("\n"))
}

/// Linha curta de uma máquina para `render_context_summary`.
fn format_peer_line(m: &FleetMachine) -> String {
    let state = if m.online { "online" } else { "offline" };
    let status = match m.os.as_deref() {
        Some(os) => format!("[{state}, {os}]"),
        None => format!("[{state}]"),
    };
    let mut parts = vec![format!("- {} {status}", m.id)];
    if let Some(desc) = format_profile_brief(m.profile.as_ref()) {
        parts.push(format!("({desc})"));
    }
    if !m.repos.is_empty() {
        let mut names: Vec<String> = m.repos.iter().map(repo_short_name).collect();
        names.sort();
        names.dedup();
        let shown: Vec<&str> = names.iter().take(MAX_REPOS_SUMMARY).map(String::as_str).collect();
        let extra = names.len().saturating_sub(MAX_REPOS_SUMMARY);
        let list = if extra > 0 {
            format!("repos: {} (+{extra})", shown.join(", "))
        } else {
            format!("repos: {}", shown.join(", "))
        };
        parts.push(format!("| {list}"));
    }
    if let Some(open) = m.open
        && m.online
    {
        let label = if open == 1 { "1 sessão" } else { "sessões" };
        if open == 1 {
            parts.push(format!("| {label}"));
        } else {
            parts.push(format!("| {open} {label}"));
        }
    }
    parts.join(" ")
}

fn format_profile_brief(profile: Option<&MachineProfile>) -> Option<String> {
    let p = profile?;
    let label = p.label.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let notes = p.notes.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(truncate_notes);
    match (label, notes) {
        (Some(l), Some(n)) => Some(format!("\"{l}\" — {n}")),
        (Some(l), None) => Some(format!("\"{l}\"")),
        (None, Some(n)) => Some(n),
        (None, None) => None,
    }
}

fn truncate_notes(notes: &str) -> String {
    let single_line: String = notes.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single_line.chars();
    let taken: String = chars.by_ref().take(MAX_NOTES_SUMMARY_CHARS).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

fn repo_short_name(repo: &KnownRepo) -> String {
    let from_root = repo.root.replace('\\', "/");
    let leaf = from_root.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    if !leaf.is_empty() {
        return leaf.to_owned();
    }
    repo.project.0.rsplit('/').next().unwrap_or(&repo.project.0).to_owned()
}

fn machine_matches(m: &FleetMachine, terms: &[String], norm_query: &str) -> bool {
    if !norm_query.is_empty() && normalized_names(m).iter().any(|n| n == norm_query) {
        return true;
    }
    let mut haystack = Vec::new();
    haystack.push(m.id.to_lowercase());
    if let Some(sid) = &m.server_id {
        haystack.push(sid.to_lowercase());
    }
    if let Some(os) = &m.os {
        haystack.push(os.to_lowercase());
    }
    if let Some(arch) = &m.arch {
        haystack.push(arch.to_lowercase());
    }
    if let Some(p) = &m.profile {
        if let Some(label) = &p.label {
            haystack.push(label.to_lowercase());
        }
        for alias in &p.aliases {
            haystack.push(alias.to_lowercase());
        }
        if let Some(notes) = &p.notes {
            haystack.push(notes.to_lowercase());
        }
    }
    for repo in &m.repos {
        haystack.push(repo.project.0.to_lowercase());
        haystack.push(repo.root.to_lowercase());
    }
    for svc in &m.services {
        haystack.push(svc.name.to_lowercase());
        haystack.push(svc.cwd.to_lowercase());
        if let Some(port) = svc.port {
            haystack.push(port.to_string());
        }
    }
    for provider in &m.providers {
        haystack.push(provider.to_lowercase());
    }
    if let Some(cap) = &m.capabilities {
        if cap.desktop {
            haystack.push("desktop".into());
        }
        if cap.whatsapp {
            haystack.push("whatsapp".into());
        }
        if cap.vault_owner {
            haystack.push("vault".into());
        }
    }
    let norm_haystack = normalized_names(m);
    terms.iter().all(|term| {
        let term_norm = normalize_machine_token(term);
        haystack.iter().any(|h| h.contains(term))
            || (!term_norm.is_empty() && norm_haystack.iter().any(|n| n.contains(&term_norm)))
    })
}

fn normalized_names(m: &FleetMachine) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |raw: &str| {
        let n = normalize_machine_token(raw);
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    };
    push(&m.id);
    if let Some(sid) = &m.server_id {
        push(sid);
    }
    if let Some(p) = &m.profile {
        if let Some(label) = &p.label {
            push(label);
        }
        for alias in &p.aliases {
            push(alias);
        }
    }
    out
}

fn result_for(m: &FleetMachine) -> ResolveResult {
    if m.this_machine {
        ResolveResult::Local
    } else {
        ResolveResult::Peer(m.id.clone())
    }
}

fn pick_unique(matches: &[&FleetMachine]) -> Option<ResolveResult> {
    match matches {
        [] => None,
        [only] => Some(result_for(only)),
        many => Some(ResolveResult::Ambiguous(many.iter().map(|m| m.id.clone()).collect())),
    }
}

async fn collect_snapshot(st: &Arc<AppState>, previous: Option<&FleetSnapshot>) -> FleetSnapshot {
    let local_id = st.current_server_id();
    let prev_by_id: HashMap<&str, &FleetMachine> = previous
        .map(|s| s.machines.iter().map(|m| (m.id.as_str(), m)).collect())
        .unwrap_or_default();

    let local_facts = facts::local(st, None, true).await;
    let local_entry = match local_facts {
        Ok(f) => machine_from_facts(
            if local_id.is_empty() { "local".into() } else { local_id.clone() },
            true,
            Some(0),
            f,
        ),
        Err(code) => {
            let id = if local_id.is_empty() { "local".into() } else { local_id.clone() };
            let mut m = prev_by_id.get(id.as_str()).copied().cloned().unwrap_or_default();
            m.id = id;
            m.server_id = (!local_id.is_empty()).then(|| local_id.clone());
            m.this_machine = true;
            m.online = true;
            m.os = Some(std::env::consts::OS.to_owned());
            m.arch = Some(std::env::consts::ARCH.to_owned());
            m.error = Some(code.to_owned());
            m
        }
    };

    let peers = st.peers.clone();
    let keys = tokio::task::spawn_blocking(move || peers.enabled_ids()).await.unwrap_or_default();
    let remote_futures = keys
        .into_iter()
        .filter(|key| local_id.is_empty() || key != &local_id)
        .map(|key| {
            let prev = prev_by_id.get(key.as_str()).copied().cloned();
            let st = st.clone();
            async move { probe_peer(&st, key, prev).await }
        });
    let mut remotes: Vec<FleetMachine> = join_all(remote_futures)
        .await
        .into_iter()
        .filter(|m| local_id.is_empty() || m.server_id.as_deref() != Some(local_id.as_str()))
        .collect();
    remotes.sort_by(|a, b| a.id.cmp(&b.id));

    let mut machines = Vec::with_capacity(1 + remotes.len());
    machines.push(local_entry);
    machines.extend(remotes);
    FleetSnapshot { updated_at: now_secs(), local_id, machines }
}

async fn probe_peer(st: &Arc<AppState>, key: String, previous: Option<FleetMachine>) -> FleetMachine {
    let start = Instant::now();
    let call = tokio::time::timeout(
        PEER_TIMEOUT,
        st.peers.call(&key, reqwest::Method::GET, "/api/placement/facts", None),
    )
    .await;
    let latency = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    match call {
        Ok(Ok(Some(value))) => match serde_json::from_value::<MachineFacts>(value) {
            Ok(f) => machine_from_facts(key, false, Some(latency), f),
            Err(error) => offline_machine(key, previous, format!("resposta inválida: {error}")),
        },
        Ok(Ok(None)) => offline_machine(key, previous, "resposta vazia".into()),
        Ok(Err(error)) if error.missing_route() => {
            // Peer numa versão anterior sem `/api/placement/facts`: tenta `/api/peers/identificador`.
            match tokio::time::timeout(
                PEER_TIMEOUT,
                st.peers.call(&key, reqwest::Method::GET, "/api/peers/identificador", None),
            )
            .await
            {
                Ok(Ok(Some(val))) => {
                    let mut m = previous.unwrap_or_default();
                    m.id = key;
                    m.this_machine = false;
                    m.online = true;
                    m.latency_ms = Some(latency);
                    m.server_id = val["id"].as_str().filter(|s| !s.is_empty()).map(str::to_owned).or(m.server_id);
                    m.error = None;
                    m
                }
                _ => offline_machine(key, previous, error.text("")),
            }
        }
        Ok(Err(error)) => {
            let reason = error.text(&key);
            offline_machine(key, previous, reason)
        }
        Err(_) => offline_machine(key, previous, format!("sem resposta em {} s", PEER_TIMEOUT.as_secs())),
    }
}

fn machine_from_facts(id: String, this_machine: bool, latency_ms: Option<u64>, f: MachineFacts) -> FleetMachine {
    let server_id = (!f.server_id.is_empty()).then_some(f.server_id);
    FleetMachine {
        id,
        server_id,
        this_machine,
        online: true,
        latency_ms,
        version: (!f.version.is_empty()).then_some(f.version),
        os: f.os,
        arch: f.arch,
        profile: f.profile.filter(|p| !p.is_empty()),
        mem_total: (f.mem_total > 0).then_some(f.mem_total),
        mem_available: (f.mem_total > 0).then_some(f.mem_available),
        cpu_pct: f.cpu_pct,
        open: f.open,
        working: Some(f.working),
        clone_dir: f.clone_dir,
        repos: f.repos,
        services: f.services,
        providers: f.providers,
        capabilities: f.capabilities,
        error: None,
    }
}

/// Preserva os últimos metadados conhecidos (SO, perfil, repos, serviços) quando o peer fica offline.
fn offline_machine(id: String, previous: Option<FleetMachine>, error: String) -> FleetMachine {
    let mut m = previous.unwrap_or_default();
    m.id = id;
    m.this_machine = false;
    m.online = false;
    m.latency_ms = None;
    m.cpu_pct = None;
    m.open = None;
    m.working = None;
    m.error = Some(error);
    m
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_core::project::ProjectId;

    fn sample_snapshot() -> FleetSnapshot {
        FleetSnapshot {
            updated_at: 1000,
            local_id: "laptop-main".into(),
            machines: vec![
                FleetMachine {
                    id: "laptop-main".into(),
                    server_id: Some("laptop-main".into()),
                    this_machine: true,
                    online: true,
                    os: Some("linux".into()),
                    profile: Some(MachineProfile {
                        label: Some("Notebook principal".into()),
                        aliases: vec!["note".into()],
                        notes: None,
                    }),
                    repos: vec![KnownRepo {
                        project: ProjectId("git:github.com/acme/hangar".into()),
                        root: "/home/user/projects/hangar".into(),
                    }],
                    ..Default::default()
                },
                FleetMachine {
                    id: "workstation-02".into(),
                    server_id: Some("workstation-02".into()),
                    this_machine: false,
                    online: true,
                    os: Some("windows".into()),
                    open: Some(2),
                    working: Some(1),
                    profile: Some(MachineProfile {
                        label: Some("Workstation 2".into()),
                        aliases: vec!["pc trabalho".into()],
                        notes: Some("Windows build server com GPU".into()),
                    }),
                    repos: vec![KnownRepo {
                        project: ProjectId("git:github.com/acme/acme-api".into()),
                        root: r"C:\Projects\acme-api".into(),
                    }],
                    services: vec![MachineService {
                        name: "api-svc".into(),
                        cwd: r"C:\Projects\api-svc".into(),
                        port: Some(8116),
                    }],
                    capabilities: Some(MachineCapabilities { desktop: true, whatsapp: false, vault_owner: false }),
                    ..Default::default()
                },
                FleetMachine {
                    id: "laptop-home".into(),
                    server_id: Some("laptop-home".into()),
                    this_machine: false,
                    online: false,
                    os: Some("windows".into()),
                    ..Default::default()
                },
            ],
        }
    }

    #[test]
    fn resolve_machine_matches_key_alias_label_and_human_spacing() {
        let snap = sample_snapshot();
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "local"), ResolveResult::Local);
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "laptop-main"), ResolveResult::Local);
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "note"), ResolveResult::Local);
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "workstation-02"), ResolveResult::Peer("workstation-02".into()));
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "Workstation 2"), ResolveResult::Peer("workstation-02".into()));
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "workstation 2"), ResolveResult::Peer("workstation-02".into()));
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "pc trabalho"), ResolveResult::Peer("workstation-02".into()));
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "Laptop Home"), ResolveResult::Peer("laptop-home".into()));
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "desconhecido"), ResolveResult::NotFound);
    }

    #[test]
    fn resolve_machine_reports_ambiguity_when_two_machines_share_alias() {
        let mut snap = sample_snapshot();
        snap.machines[2].profile = Some(MachineProfile {
            label: None,
            aliases: vec!["pc trabalho".into()],
            notes: None,
        });
        assert_eq!(
            resolve_machine_in(&snap, "laptop-main", "pc trabalho"),
            ResolveResult::Ambiguous(vec!["workstation-02".into(), "laptop-home".into()])
        );
    }

    #[test]
    fn filter_machines_searches_repos_services_os_and_profile() {
        let snap = sample_snapshot();
        let by_repo = filter_machines(&snap.machines, "acme-api");
        assert_eq!(by_repo.len(), 1);
        assert_eq!(by_repo[0].id, "workstation-02");

        let by_service_port = filter_machines(&snap.machines, "8116");
        assert_eq!(by_service_port.len(), 1);
        assert_eq!(by_service_port[0].id, "workstation-02");

        let by_notes_and_os = filter_machines(&snap.machines, "windows gpu");
        assert_eq!(by_notes_and_os.len(), 1);
        assert_eq!(by_notes_and_os[0].id, "workstation-02");

        let by_human_name = filter_machines(&snap.machines, "workstation 2");
        assert_eq!(by_human_name.len(), 1);
        assert_eq!(by_human_name[0].id, "workstation-02");
    }

    #[test]
    fn render_context_summary_is_compact_and_skips_bare_single_machine() {
        let bare = FleetSnapshot {
            updated_at: 1,
            local_id: String::new(),
            machines: vec![FleetMachine { id: "local".into(), this_machine: true, online: true, ..Default::default() }],
        };
        assert!(render_context_summary(&bare).is_none());

        let text = render_context_summary(&sample_snapshot()).expect("summary");
        assert!(text.contains("Esta máquina: laptop-main (linux)"));
        assert!(text.contains("- workstation-02 [online, windows]"));
        assert!(text.contains("repos: acme-api"));
        assert!(text.contains("| 2 sessões"));
        assert!(text.contains("- laptop-home [offline, windows]"));
        assert!(text.contains("`machines`"));
    }

    #[test]
    fn offline_machine_preserves_last_known_repos_and_profile() {
        let snap = sample_snapshot();
        let prev = snap.machines[1].clone();
        let down = offline_machine("workstation-02".into(), Some(prev.clone()), "timeout".into());
        assert!(!down.online);
        assert_eq!(down.os, prev.os);
        assert_eq!(down.profile, prev.profile);
        assert_eq!(down.repos, prev.repos);
        assert_eq!(down.services, prev.services);
        assert!(down.open.is_none());
        assert_eq!(down.error.as_deref(), Some("timeout"));
    }
}
