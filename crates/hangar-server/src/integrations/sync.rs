//! Cópias de uma integração em outras máquinas do dono, com o mesmo login (C4, C5). A cópia leva configuração e
//! segredos pelo canal de segredo entre máquinas; depois, quem renova o token leva-o às outras, e a máquina
//! desligada recebe quando a frota a vê de volta. A fila em disco diz só o que falta enviar e a quem: o token sai
//! do cofre na hora do envio, nunca da fila.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::future::{BoxFuture, join_all};
use hangar_core::http::{detail, json_response};
use hangar_integrations::{
    IntegrationConfig, IntegrationSecrets, LoginSync, OAuthTokens, RegistryError, SecretStoreError, TokenGeneration,
    Transport, ValidationError, config_fingerprint, validate_config_and_secrets,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::http::{invalid_body, not_found_integration, now_unix_secs, registry_error, secret_store_error};
use super::remote::{Entry, encode};
use crate::fleet::FleetMachine;
use crate::groups::peers::{MAX_BODY, PeerError, json_body};
use crate::routes::AppState;

const MAX_TARGETS: usize = 64;
/// O teto de cada `server_id` em `login_members` (`hangar_integrations::model`).
const MAX_MEMBER_BYTES: usize = 128;
/// Teto para perguntar às outras cópias pelo token mais novo: a renovação recusada espera por isso.
const FETCH_NEWER_TIMEOUT: Duration = Duration::from_secs(10);

/// Estado das cópias: uma volta de envio por vez e o contador das voltas terminadas.
pub struct SyncState {
    /// Sobe a cada volta de envio terminada (renovação espalhada ou fila entregue).
    pub rounds: watch::Sender<u64>,
    /// Duas voltas juntas mandariam o mesmo pendente em dobro.
    busy: tokio::sync::Mutex<()>,
}

impl Default for SyncState {
    fn default() -> Self {
        Self { rounds: watch::Sender::new(0), busy: tokio::sync::Mutex::new(()) }
    }
}

impl SyncState {
    fn round_done(&self) {
        self.rounds.send_modify(|n| *n = n.wrapping_add(1));
    }
}

/// O que a cópia deu em cada destino (C4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CopyStatus {
    Copied,
    Queued,
    OldVersion,
    Conflict,
    LocalOnly,
    PresetUnavailable,
    Failed,
}

/// O último resultado da cópia para uma máquina, sem segredo: a cópia que esperava na fila também aparece.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CopyRecord {
    pub status: CopyStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub at: String,
}

/// Por integração, por `server_id`.
type CopyRecords = BTreeMap<String, Entry<BTreeMap<String, Entry<CopyRecord>>>>;

fn records_path(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("integrations").join("copy-results.json")
}

fn record_copy(st: &AppState, id: &str, server_id: &str, status: CopyStatus, message: Option<String>) {
    let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    change_records(&st.hangar_dir, |records| {
        match records.entry(id.to_owned()).or_insert_with(|| Entry::Read(BTreeMap::new())) {
            Entry::Read(by_machine) => {
                by_machine.insert(server_id.to_owned(), Entry::Read(CopyRecord { status, message, at }));
            }
            Entry::Unread { reason, .. } => {
                tracing::warn!(code = "integrations_sync_records_write_failed", integration = %id, machine = %server_id, ?status, %reason, "não gravou o resultado da cópia: os desta integração estão ilegíveis no arquivo");
            }
        }
    });
}

/// Muda o registro das cópias sob a trava; registro ilegível fica como está.
fn change_records(hangar_dir: &Path, change: impl FnOnce(&mut CopyRecords)) {
    let _guard = DISK.lock().unwrap_or_else(PoisonError::into_inner);
    let path = records_path(hangar_dir);
    let Ok(mut records) = super::remote::read_json::<CopyRecords>(&path) else {
        return;
    };
    change(&mut records);
    if let Err(error) = super::remote::write_json(&path, &records) {
        tracing::warn!(code = "integrations_sync_records_write_failed", %error, "não gravou o resultado da cópia");
    }
}

/// A integração `id` saiu daqui: o resultado das cópias e os envios que esperavam saem junto, para a que for criada
/// com o mesmo id não herdar cópia que não tem.
pub(crate) fn forget(hangar_dir: &Path, id: &str) {
    change_records(hangar_dir, |records| {
        records.remove(id);
    });
    // A falha já saiu no log; o envio de uma integração apagada termina sozinho na próxima volta que ler a fila.
    let _ = change_pending(hangar_dir, |queue| {
        queue.retain(|item| match item {
            Entry::Read(item) => item.id != id,
            Entry::Unread { raw, .. } => raw["id"] != id,
        });
    });
}

/// `copies` da integração na visão dos apps: `[{"server_id", "status", "message"?, "at"}]`. O resultado que não se lê
/// aparece como falha, com o motivo.
pub(crate) fn copy_records(hangar_dir: &Path) -> BTreeMap<String, Vec<Value>> {
    let records: CopyRecords = super::remote::read_json(&records_path(hangar_dir)).unwrap_or_default();
    records
        .into_iter()
        .filter_map(|(id, by_machine)| {
            let Entry::Read(by_machine) = by_machine else { return None };
            let list = by_machine
                .into_iter()
                .map(|(server_id, record)| {
                    let record = match record {
                        Entry::Read(record) => record,
                        Entry::Unread { raw, reason } => CopyRecord {
                            status: CopyStatus::Failed,
                            message: Some(format!("não deu para ler o resultado guardado: {reason}")),
                            at: raw["at"].as_str().unwrap_or_default().to_owned(),
                        },
                    };
                    let mut item = serde_json::to_value(&record).unwrap_or_default();
                    item["server_id"] = json!(server_id);
                    item
                })
                .collect();
            Some((id, list))
        })
        .collect()
}

/// Resposta definitiva do destino, ou falha de rede que vale tentar de novo.
enum Delivery {
    Done(CopyStatus, Option<String>),
    Retry,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Copy,
    Token,
}

/// Um envio que espera a máquina `server_id` voltar. Sem segredo.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Pending {
    server_id: String,
    id: String,
    kind: Kind,
}

fn pending_path(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("integrations").join("pending-sync.json")
}

static DISK: Mutex<()> = Mutex::new(());

fn read_pending(hangar_dir: &Path) -> std::io::Result<Vec<Entry<Pending>>> {
    super::remote::read_json(&pending_path(hangar_dir))
}

/// Muda a fila sob a trava; fila ilegível fica como está (quem grava não apaga o que não leu). A falha sai no log
/// aqui e volta a quem precisa responder por ela.
fn change_pending(hangar_dir: &Path, change: impl FnOnce(&mut Vec<Entry<Pending>>)) -> std::io::Result<()> {
    let _guard = DISK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut queue = read_pending(hangar_dir)?;
    change(&mut queue);
    super::remote::write_json(&pending_path(hangar_dir), &queue).inspect_err(|error| {
        tracing::warn!(code = "integrations_sync_queue_write_failed", %error, "não gravou a fila de envios às outras máquinas");
    })
}

fn enqueue(hangar_dir: &Path, server_id: &str, id: &str, kind: Kind) -> std::io::Result<()> {
    let item = Pending { server_id: server_id.to_owned(), id: id.to_owned(), kind };
    change_pending(hangar_dir, |queue| {
        if !queue.iter().any(|saved| saved.read() == Some(&item)) {
            queue.push(Entry::Read(item));
        }
    })
}

/// Transporte que só existe nesta máquina: comando local ou endereço de loopback.
pub(crate) fn local_only(config: &IntegrationConfig) -> bool {
    match &config.transport {
        Transport::LocalStdio { .. } => true,
        Transport::RemoteHttp { url, .. } => points_here(url),
        Transport::Builtin { .. } => false,
    }
}

fn points_here(url: &str) -> bool {
    let Some(host) = reqwest::Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_ascii_lowercase)) else {
        return false;
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
    bare == "localhost"
        || bare.ends_with(".localhost")
        || bare.parse::<IpAddr>().map(|ip| ip.to_canonical()).is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
}

/// As outras máquinas do último retrato da frota, por `server_id`.
pub(super) async fn others(st: &AppState) -> Vec<FleetMachine> {
    let Some(snapshot) = st.fleet.cached(&st.hangar_dir).await else {
        return Vec::new();
    };
    let me = st.current_server_id();
    snapshot
        .machines
        .into_iter()
        .filter(|m| !m.this_machine && m.server_id.as_deref().is_some_and(|id| !id.is_empty() && id != me))
        .collect()
}

fn server_id(machine: &FleetMachine) -> &str {
    machine.server_id.as_deref().unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Na origem: a cópia (C4)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub(crate) struct CopyBody {
    to: Vec<String>,
}

/// `POST /api/integrations/{id}/copy {"to": [server_id]}` → `{"results": [{"server_id", "status", "message"?}]}`.
pub(crate) async fn copy(st: &Arc<AppState>, id: &str, body: CopyBody) -> Response {
    let targets: BTreeSet<String> = body.to.into_iter().collect();
    if targets.is_empty() || targets.len() > MAX_TARGETS || targets.iter().any(|t| t.trim().is_empty()) {
        return invalid_body();
    }
    let config = match st.integrations.registry.get(id) {
        Ok(Some(config)) => config,
        Ok(None) => return not_found_integration(id),
        Err(err) => return registry_error(err),
    };
    let machines = others(st).await;
    let mut chosen = Vec::with_capacity(targets.len());
    for target in &targets {
        let Some(machine) = machines.iter().find(|m| server_id(m) == target) else {
            return unknown_machine(target);
        };
        chosen.push(machine.clone());
    }
    let results: Vec<(String, CopyStatus, Option<String>)> = if local_only(&config) {
        chosen.iter().map(|m| (server_id(m).to_owned(), CopyStatus::LocalOnly, None)).collect()
    } else {
        {
            let _guard = st.integrations.lock_integration(id).await;
            if let Err(err) = st.integrations.registry.ensure_login_group(id, hangar_core::ids::random_hex(16)) {
                return registry_error(err);
            }
        }
        let results = join_all(chosen.iter().map(|machine| async move {
            let target = server_id(machine).to_owned();
            let sent = if machine.online { send_copy(st, &machine.id, id, &target).await } else { Delivery::Retry };
            match sent {
                Delivery::Done(status, message) => (target, status, message),
                Delivery::Retry => match enqueue(&st.hangar_dir, &target, id, Kind::Copy) {
                    Ok(()) => (target, CopyStatus::Queued, None),
                    Err(error) => (target, CopyStatus::Failed, Some(format!("a máquina não atendeu e o envio não ficou guardado: {error}"))),
                },
            }
        }))
        .await;
        // Uma lista final de membros a todos, depois de todos os destinos.
        let copied: Vec<String> =
            results.iter().filter(|(_, status, _)| *status == CopyStatus::Copied).map(|(target, _, _)| target.clone()).collect();
        if !copied.is_empty() {
            joined(st, id, &copied);
        }
        results
    };
    for (target, status, message) in &results {
        record_copy(st, id, target, *status, message.clone());
    }
    let results: Vec<Value> = results
        .into_iter()
        .map(|(server_id, status, message)| {
            let mut item = json!({"server_id": server_id, "status": status});
            if let Some(message) = message {
                item["message"] = json!(message);
            }
            item
        })
        .collect();
    json_response(StatusCode::OK, json!({"results": results}))
}

#[derive(Serialize)]
struct ImportOut<'a> {
    config: &'a IntegrationConfig,
    secrets: &'a IntegrationSecrets,
}

/// Leva a configuração e os segredos de `id`, como estão agora, à máquina `key` (`target`) do `peers.json`. A cópia
/// leva a lista de membros com esta máquina e o destino; copiada, o destino entra no grupo aqui e nos outros membros.
async fn send_copy(st: &AppState, key: &str, id: &str, target: &str) -> Delivery {
    let mut config = match st.integrations.registry.get(id) {
        Ok(Some(config)) => config,
        Ok(None) => return Delivery::Done(CopyStatus::Failed, Some("a integração não existe mais aqui".into())),
        Err(_) => return Delivery::Retry,
    };
    if local_only(&config) {
        return Delivery::Done(CopyStatus::LocalOnly, None);
    }
    let Ok(secrets) = st.integrations.secrets.get(id).await else {
        return Delivery::Retry;
    };
    let secrets = secrets.unwrap_or_default();
    let joining = [st.current_server_id(), target.to_owned()];
    for member in &joining {
        if !member.is_empty() && !config.login_members.contains(member) {
            config.login_members.push(member.clone());
        }
    }
    let Ok(body) = serde_json::to_vec(&ImportOut { config: &config, secrets: &secrets }) else {
        return Delivery::Done(CopyStatus::Failed, Some("cópia que não se serializa".into()));
    };
    let sent = st.peers.send_secret(false, key, Method::PUT, "/api/integrations/import", Some((body, "application/json")), MAX_BODY).await;
    match sent {
        Ok(_) => Delivery::Done(CopyStatus::Copied, None),
        Err(error) => refused(&error, key),
    }
}

/// Membros novos no grupo: grava aqui na hora e manda a lista final aos outros pelo próprio `token-sync`, numa tarefa
/// à parte: quem pediu a cópia (`copy_here` de outra máquina) não espera o envio a cada membro.
fn joined(st: &Arc<AppState>, id: &str, copied: &[String]) {
    let mut members = copied.to_vec();
    members.push(st.current_server_id());
    let config = match st.integrations.registry.add_login_members(id, &members) {
        Ok(config) => config,
        Err(error) => {
            tracing::warn!(code = "integrations_sync_members_failed", integration = %id, %error, "membro novo do login não gravou");
            return;
        }
    };
    let st = st.clone();
    tokio::spawn(async move {
        let _busy = st.integrations.sync.busy.lock().await;
        send_to_members(&st, &config).await;
        st.integrations.sync.round_done();
    });
}

/// A máquina `server_id` saiu do `peers.json` daqui, com certeza: a frota identificou cada máquina dele, nenhuma é
/// ela, e ela já respondeu antes por um apelido daqui (a que só outro membro conhece não conta). Na dúvida (retrato
/// vazio no boot, apelido novo ainda sem sonda, máquina com `enabled: false`), ela fica.
async fn left_peers(st: &AppState, machines: &[FleetMachine], server_id: &str) -> bool {
    let keys = st.peers.addressable().await;
    let me = st.current_server_id();
    let mut known = BTreeSet::new();
    for key in keys.iter().filter(|key| **key != me) {
        match machines.iter().find(|m| m.id == *key).and_then(|m| m.server_id.as_deref()) {
            Some(id) => known.insert(id),
            None => return false,
        };
    }
    !keys.is_empty() && !known.contains(server_id) && super::remote::seen_here(&st.hangar_dir, server_id)
}

/// Leva o token de `config` aos outros membros do grupo; o desligado vai para a fila. Membro que saiu do
/// `peers.json` daqui (`left_peers`) sai também do grupo; o que a frota não alcança agora fica e espera na fila.
async fn send_to_members(st: &AppState, config: &IntegrationConfig) {
    let me = st.current_server_id();
    let machines = others(st).await;
    let mut gone = Vec::new();
    for member in config.login_members.iter().filter(|m| **m != me) {
        let sent = match machines.iter().find(|m| server_id(m) == member) {
            Some(machine) if machine.online => send_token(st, &machine.id, &config.id, member).await,
            Some(_) => Delivery::Retry,
            None if left_peers(st, &machines, member).await => {
                gone.push(member.clone());
                continue;
            }
            None => Delivery::Retry,
        };
        if matches!(sent, Delivery::Retry) {
            // Sem a fila, o membro ainda pega o token daqui antes de renovar o dele (`fetch_newer`).
            let _ = enqueue(&st.hangar_dir, member, &config.id, Kind::Token);
        }
    }
    if !gone.is_empty() {
        tracing::warn!(code = "integrations_sync_member_gone", integration = %config.id, machines = ?gone, "máquina fora do peers.json sai do grupo de login");
        if let Err(error) = st.integrations.registry.remove_login_members(&config.id, &gone) {
            tracing::warn!(code = "integrations_sync_members_failed", integration = %config.id, %error, "grupo de login não gravou");
        }
    }
}

/// A recusa do destino num dos estados do C4; rede é `Retry`.
fn refused(error: &PeerError, key: &str) -> Delivery {
    if error.missing_route() {
        return Delivery::Done(CopyStatus::OldVersion, None);
    }
    if error.is_transport() && !error.is_unreadable_answer() {
        return Delivery::Retry;
    }
    let code = match error {
        PeerError::Refused { detail, .. } => detail.get("code").and_then(Value::as_str).unwrap_or_default(),
        _ => "",
    };
    let status = match code {
        "integration_conflict" => CopyStatus::Conflict,
        "integration_local_only" => CopyStatus::LocalOnly,
        "integration_preset_unavailable" => CopyStatus::PresetUnavailable,
        // O roteador de integrações de antes da cópia: `import` vira id de integração e a rota não existe.
        "integration_old_version" | "not_found" | "method_not_allowed" => CopyStatus::OldVersion,
        _ => {
            let msg = match error {
                PeerError::Refused { detail, .. } => detail.get("msg").and_then(Value::as_str).map(str::to_owned),
                _ => None,
            };
            return Delivery::Done(CopyStatus::Failed, Some(msg.unwrap_or_else(|| error.text(key))));
        }
    };
    Delivery::Done(status, None)
}

// ---------------------------------------------------------------------------
// No destino: a cópia que chega (C4) e o token renovado de outra cópia (C5)
// ---------------------------------------------------------------------------

/// Configuração em `Value`: tipo que esta versão não conhece vira `old_version`, não corpo inválido.
#[derive(Deserialize)]
pub(crate) struct ImportIn {
    config: Value,
    #[serde(default)]
    secrets: IntegrationSecrets,
}

fn old_version() -> Response {
    detail(
        StatusCode::UNPROCESSABLE_ENTITY,
        "integration_old_version",
        "esta versão do Hangar não conhece o tipo desta integração; atualize-a",
        json!({}),
    )
}

fn import_invalid(msg: &str) -> Response {
    detail(StatusCode::UNPROCESSABLE_ENTITY, "integration_import_invalid", msg, json!({}))
}

fn conflict(id: &str) -> Response {
    detail(
        StatusCode::CONFLICT,
        "integration_conflict",
        "já existe aqui outra integração com este id, de outro login",
        json!({"id": id}),
    )
}

/// `PUT /api/integrations/import`: grava a cópia. A mesma cópia de novo (mesmo grupo) só traz o token, se mais novo.
pub(crate) async fn import(st: &AppState, body: ImportIn) -> Response {
    let Ok(mut config) = serde_json::from_value::<IntegrationConfig>(body.config) else {
        return old_version();
    };
    let Some(group) = config.login_group.clone() else {
        return invalid_body();
    };
    if local_only(&config) {
        return detail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "integration_local_only",
            "a integração usa um comando ou endereço que só existe na máquina de origem",
            json!({}),
        );
    }
    // O projeto gravado como caminho ou slug é da casa da origem: aqui fica o nome da pasta, que
    // `path_matches_project` casa com a pasta de mesmo nome. O caminho inteiro ou o hash do slug não casariam sessão
    // nenhuma, e tirar o filtro abriria a integração.
    for project in &mut config.projects {
        if project.contains(['/', '\\'])
            && let Some(name) = project.split(['/', '\\']).filter(|part| !part.trim().is_empty()).next_back()
        {
            *project = name.trim().to_owned();
        } else if let Some(name) = hangar_projects::slug_folder(project.trim()) {
            *project = name.to_owned();
        }
    }
    config.normalize();
    if !config.preset.as_deref().is_none_or(|preset| st.integrations.oauth.offers_preset(preset)) {
        return detail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "integration_preset_unavailable",
            "este build do Hangar não tem o app de login desta integração",
            json!({}),
        );
    }
    // Preset que este catálogo não conhece é versão antiga; o resto da validação diz o motivo.
    match config.validate_for_write(None) {
        Err(ValidationError::InvalidPreset) => return old_version(),
        Err(error) => return import_invalid(&error.to_string()),
        Ok(()) => {}
    }
    if let Err(msg) = validate_config_and_secrets(&config, &body.secrets) {
        return import_invalid(&msg);
    }
    let id = config.id.clone();
    let me = st.current_server_id();
    if !me.is_empty() {
        config.login_members.push(me);
    }
    config.login_members.sort();
    config.login_members.dedup();
    let _guard = st.integrations.lock_integration(&id).await;
    match st.integrations.registry.get(&id) {
        Err(err) => return registry_error(err),
        Ok(Some(existing)) if existing.login_group.as_deref() == Some(group.as_str()) => {
            let existing = match st.integrations.registry.add_login_members(&id, &config.login_members) {
                Ok(existing) => existing,
                Err(err) => return registry_error(err),
            };
            if let Some(oauth) = body.secrets.oauth {
                match adopt(st, &existing, oauth, false).await {
                    Ok(true) => st.integrations.clients.invalidate(&id).await,
                    Ok(false) => {}
                    Err(err) => return secret_store_error(err),
                }
            }
            return json_response(StatusCode::OK, json!({"status": "copied"}));
        }
        Ok(Some(_)) => return conflict(&id),
        Ok(None) => {}
    }
    // Nunca herda segredo órfão de uma remoção que parou no meio.
    if let Err(err) = st.integrations.secrets.delete(&id).await {
        return secret_store_error(err);
    }
    let now = now_unix_secs();
    config.created_at = now;
    config.updated_at = now;
    if let Err(err) = st.integrations.registry.create(config) {
        return match err {
            RegistryError::AlreadyExists(_) => conflict(&id),
            other => registry_error(other),
        };
    }
    if !body.secrets.is_empty()
        && let Err(err) = st.integrations.secrets.set(&id, body.secrets).await
    {
        // Sem o segredo a cópia nunca conecta: desfaz a configuração.
        if let Err(error) = st.integrations.registry.delete(&id) {
            tracing::warn!(code = "integrations_import_undo_failed", integration = %id, %error, "a cópia sem segredo ficou gravada");
        }
        return secret_store_error(err);
    }
    st.integrations.clear_error(&id);
    json_response(StatusCode::OK, json!({"status": "copied"}))
}

/// Troca o token daqui por `incoming`. Token de outra configuração (endereço, escopos, cliente) nunca entra. Sem
/// `force`: só geração mais nova, ou qualquer uma quando o daqui já expirou. Com `force` (o provedor recusou o daqui):
/// qualquer token diferente do daqui. `true` = trocou.
async fn adopt(st: &AppState, config: &IntegrationConfig, incoming: OAuthTokens, force: bool) -> Result<bool, SecretStoreError> {
    let fingerprint = config_fingerprint(config);
    // Acesso vencido só serve com refresh para renovar: sem ele, a cópia ficaria com um token morto.
    let dead = incoming.expires_at.is_some_and(|at| at <= now_unix_secs())
        && incoming.refresh_token.as_ref().is_none_or(|refresh| refresh.trim().is_empty());
    if incoming.config_fingerprint.is_some_and(|fp| fp != fingerprint) || incoming.auth_expired || dead {
        return Ok(false);
    }
    st.integrations
        .secrets
        .update_with(&config.id, move |slot| {
            let secrets = slot.get_or_insert_with(IntegrationSecrets::default);
            let take = match secrets.oauth.as_ref() {
                None => true,
                Some(current) if force => current.access_token.as_str() != incoming.access_token.as_str(),
                Some(current) => current.auth_expired || incoming.generation > current.generation,
            };
            if take {
                secrets.oauth = Some(incoming);
            }
            Ok(take)
        })
        .await
}

#[derive(Deserialize)]
pub(crate) struct TokenSyncIn {
    login_group: String,
    oauth: OAuthTokens,
    /// Os membros que quem envia conhece: um membro novo chega a todos por aqui.
    #[serde(default)]
    members: Vec<String>,
}

/// A integração `id` daqui, se ela é do grupo `group`.
fn member(st: &AppState, id: &str, group: &str) -> Result<IntegrationConfig, Response> {
    match st.integrations.registry.get(id) {
        Ok(Some(config)) if config.login_group.as_deref() == Some(group) => Ok(config),
        Ok(Some(_)) => Err(conflict(id)),
        Ok(None) => Err(not_found_integration(id)),
        Err(err) => Err(registry_error(err)),
    }
}

/// `PUT /api/integrations/{id}/token-sync` → `{"accepted": bool}`: só geração mais nova (ou sobre token expirado) e da
/// mesma configuração substitui.
pub(crate) async fn token_sync(st: &AppState, id: &str, body: TokenSyncIn) -> Response {
    // O mesmo teto do `login_members` gravado: a lista entra na configuração daqui.
    if body.oauth.generation.is_none()
        || body.oauth.access_token.trim().is_empty()
        || body.members.len() > MAX_TARGETS
        || body.members.iter().any(|m| m.trim().is_empty() || m.len() > MAX_MEMBER_BYTES || m.contains('\0'))
    {
        return invalid_body();
    }
    let _guard = st.integrations.lock_integration(id).await;
    if let Err(response) = member(st, id, &body.login_group) {
        return response;
    }
    let config = match st.integrations.registry.add_login_members(id, &body.members) {
        Ok(config) => config,
        Err(err) => return registry_error(err),
    };
    let accepted = match adopt(st, &config, body.oauth, false).await {
        Ok(accepted) => accepted,
        Err(err) => return secret_store_error(err),
    };
    if accepted {
        // A conexão aberta ainda manda o token antigo.
        st.integrations.clients.invalidate(id).await;
        st.integrations.clear_error(id);
    }
    json_response(StatusCode::OK, json!({"accepted": accepted}))
}

#[derive(Serialize)]
struct TokenLatestOut<'a> {
    oauth: &'a OAuthTokens,
}

#[derive(Deserialize)]
struct TokenLatestIn {
    oauth: OAuthTokens,
}

/// `GET /api/integrations/{id}/token-latest?group=<login_group>&for=<server_id>` → `{"oauth": <token com a geração>}`.
/// Só para quem é do grupo de login: a máquina que só usa por repasse nunca leva o token. O corpo sai direto em
/// bytes: o token não passa por `Value`.
pub(crate) async fn token_latest(st: &AppState, id: &str, group: Option<String>, asker: Option<String>) -> Response {
    let (Some(group), Some(asker)) = (group, asker) else {
        return invalid_body();
    };
    let config = match member(st, id, &group) {
        Ok(config) => config,
        Err(response) => return response,
    };
    if !config.login_members.contains(&asker) {
        return detail(
            StatusCode::FORBIDDEN,
            "integration_not_member",
            "a máquina que pede não tem cópia deste login",
            json!({}),
        );
    }
    let oauth = match st.integrations.secrets.get(id).await {
        Ok(secrets) => secrets.and_then(|secrets| secrets.oauth).filter(|oauth| !oauth.auth_expired && !oauth.access_token.trim().is_empty()),
        Err(err) => return secret_store_error(err),
    };
    let Some(oauth) = oauth else {
        return not_found_integration(id);
    };
    match serde_json::to_vec(&TokenLatestOut { oauth: &oauth }) {
        Ok(bytes) => (StatusCode::OK, [(header::CONTENT_TYPE, "application/json")], bytes).into_response(),
        Err(_) => invalid_body(),
    }
}

// ---------------------------------------------------------------------------
// O token renovado aqui vai às cópias; o que a máquina desligada perdeu, quando ela volta
// ---------------------------------------------------------------------------

/// Leva o token de `id` à máquina `key` (`member` no grupo). A que responde que não tem mais a integração sai do
/// grupo e do registro das cópias; a falha que não é rede fica no log.
async fn send_token(st: &AppState, key: &str, id: &str, member: &str) -> Delivery {
    let sent = token_delivery(st, key, id, member).await;
    if let Delivery::Done(CopyStatus::Failed, message) = &sent {
        tracing::warn!(code = "integrations_sync_token_failed", integration = %id, machine = %member, ?message, "o token não chegou à outra cópia");
    }
    sent
}

fn drop_member(st: &AppState, id: &str, member: &str) {
    if let Err(error) = st.integrations.registry.remove_login_members(id, &[member.to_owned()]) {
        tracing::warn!(code = "integrations_sync_members_failed", integration = %id, %error, "grupo de login não gravou");
    }
    change_records(&st.hangar_dir, |records| {
        if let Some(Entry::Read(by_machine)) = records.get_mut(id) {
            by_machine.remove(member);
        }
    });
}

async fn token_delivery(st: &AppState, key: &str, id: &str, member: &str) -> Delivery {
    let config = match st.integrations.registry.get(id) {
        Ok(Some(config)) => config,
        Ok(None) => return Delivery::Done(CopyStatus::Failed, None),
        // Não ler não é ter apagado: o token segue na fila.
        Err(_) => return Delivery::Retry,
    };
    let Some(group) = config.login_group else {
        return Delivery::Done(CopyStatus::Failed, None);
    };
    let oauth = match st.integrations.secrets.get(id).await {
        Ok(secrets) => secrets.and_then(|secrets| secrets.oauth),
        Err(_) => return Delivery::Retry,
    };
    // Login sem OAuth (chave fixa) não tem token a levar.
    let Some(mut oauth) = oauth else {
        return Delivery::Done(CopyStatus::Copied, None);
    };
    // Token gravado antes da geração existir: vale a menor, desta máquina, e a cópia que não tem nenhuma o aceita.
    if oauth.generation.is_none() {
        oauth.generation = Some(TokenGeneration { n: 0, server_id: st.current_server_id() });
    }
    #[derive(Serialize)]
    struct TokenSyncOut<'a> {
        login_group: &'a str,
        oauth: &'a OAuthTokens,
        members: &'a [String],
    }
    let out = TokenSyncOut { login_group: &group, oauth: &oauth, members: &config.login_members };
    let Ok(body) = serde_json::to_vec(&out) else {
        return Delivery::Done(CopyStatus::Failed, None);
    };
    let path = format!("/api/integrations/{}/token-sync", encode(id));
    match st.peers.send_secret(false, key, Method::PUT, &path, Some((body, "application/json")), MAX_BODY).await {
        Ok(_) => Delivery::Done(CopyStatus::Copied, None),
        Err(PeerError::Refused { detail, .. }) if detail.get("code").and_then(Value::as_str) == Some("integration_not_found") => {
            drop_member(st, id, member);
            Delivery::Done(CopyStatus::Failed, Some("a outra máquina apagou a cópia; saiu do grupo de login".into()))
        }
        Err(error) => refused(&error, key),
    }
}

/// Depois de renovar `id` aqui: aos outros membros do grupo de login, só a eles; o desligado vai para a fila.
async fn spread(st: &AppState, id: &str) {
    if let Some(config) = st.integrations.registry.get(id).ok().flatten().filter(|config| config.login_group.is_some()) {
        let _busy = st.integrations.sync.busy.lock().await;
        send_to_members(st, &config).await;
    }
    st.integrations.sync.round_done();
}

/// Na volta da frota: entrega o que espera cada máquina que está ligada agora.
/// Com outra volta entregando, esta pula: a fila fica no disco e a próxima volta da frota a relê.
pub(crate) async fn deliver_pending(st: Arc<AppState>, machines: Vec<FleetMachine>) {
    let Ok(_busy) = st.integrations.sync.busy.try_lock() else {
        return;
    };
    // Fila ilegível: nada sai agora, e a próxima volta da frota a relê.
    let queue: BTreeSet<Pending> =
        read_pending(&st.hangar_dir).unwrap_or_default().iter().filter_map(Entry::read).cloned().collect();
    let online: BTreeMap<&str, &str> = machines
        .iter()
        .filter(|m| m.online && !m.this_machine)
        .filter_map(|m| Some((m.server_id.as_deref()?, m.id.as_str())))
        .collect();
    let known: BTreeSet<&str> = machines.iter().filter_map(|m| m.server_id.as_deref()).collect();
    let mut delivered = Vec::new();
    for item in &queue {
        // Máquina que saiu do peers.json daqui não volta: o envio sai da fila. Sem essa certeza, espera.
        if !known.contains(item.server_id.as_str()) {
            if !left_peers(&st, &machines, &item.server_id).await {
                continue;
            }
            tracing::warn!(code = "integrations_sync_peer_gone", machine = %item.server_id, integration = %item.id, kind = ?item.kind, "envio descartado: a máquina saiu do peers.json");
            if item.kind == Kind::Copy {
                record_copy(&st, &item.id, &item.server_id, CopyStatus::Failed, Some("a máquina saiu do peers.json".into()));
            }
            delivered.push(item.clone());
            continue;
        }
        let Some(key) = online.get(item.server_id.as_str()) else {
            continue;
        };
        let sent = match item.kind {
            Kind::Copy => send_copy(&st, key, &item.id, &item.server_id).await,
            Kind::Token => send_token(&st, key, &item.id, &item.server_id).await,
        };
        match sent {
            Delivery::Retry => {}
            Delivery::Done(status, message) => {
                tracing::info!(code = "integrations_sync_delivered", machine = %item.server_id, integration = %item.id, kind = ?item.kind, ?status, "envio que esperava a máquina voltar");
                if item.kind == Kind::Copy {
                    record_copy(&st, &item.id, &item.server_id, status, message);
                    if status == CopyStatus::Copied {
                        joined(&st, &item.id, std::slice::from_ref(&item.server_id));
                    }
                }
                delivered.push(item.clone());
            }
        }
    }
    if !delivered.is_empty() {
        // Sem gravar, o envio se repete na próxima volta: o destino aceita de novo a mesma cópia e o mesmo token.
        let _ = change_pending(&st.hangar_dir, |queue| {
            queue.retain(|item| item.read().is_none_or(|item| !delivered.contains(item)));
        });
    }
    st.integrations.sync.round_done();
}

/// O token de `id` que cada outro membro do grupo tem agora. `only_online`: só os que a frota viu ligados.
async fn ask_members(st: &AppState, config: &IntegrationConfig, only_online: bool) -> Vec<OAuthTokens> {
    let Some(group) = config.login_group.as_deref() else {
        return Vec::new();
    };
    let keys: Vec<String> = others(st)
        .await
        .into_iter()
        .filter(|m| (m.online || !only_online) && config.login_members.iter().any(|member| member == server_id(m)))
        .map(|m| m.id)
        .collect();
    if keys.is_empty() {
        return Vec::new();
    }
    let path = format!("/api/integrations/{}/token-latest?group={}&for={}", encode(&config.id), encode(group), encode(&st.current_server_id()));
    let asks = keys.iter().map(|key| {
        let path = path.as_str();
        async move {
            let (_, raw) = st.peers.send_secret(false, key, Method::GET, path, json_body(None), MAX_BODY).await.ok()?;
            serde_json::from_slice::<TokenLatestIn>(&raw).ok().map(|answer| answer.oauth)
        }
    });
    let fingerprint = config_fingerprint(config);
    match tokio::time::timeout(FETCH_NEWER_TIMEOUT, join_all(asks)).await {
        Ok(answers) => answers
            .into_iter()
            .flatten()
            .filter(|oauth| oauth.generation.is_some() && oauth.config_fingerprint.is_none_or(|fp| fp == fingerprint))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Um token mais novo de outro membro. Antes da renovação (`refused` falso) pergunta só aos ligados e aceita só
/// geração mais nova; depois de o provedor recusar o daqui, pergunta a todos e aceita o de maior geração entre os
/// diferentes do daqui, mesmo de geração menor (login novo numa máquina atrasada). `true` = gravou um.
async fn fetch_newer(st: &AppState, id: &str, refused: bool) -> bool {
    let Some(config) = st.integrations.registry.get(id).ok().flatten().filter(|config| config.login_group.is_some()) else {
        return false;
    };
    let answers = ask_members(st, &config, !refused).await;
    // O token que o provedor acabou de recusar não serve, venha de quem vier.
    let refused_here = match refused {
        true => st.integrations.secrets.get(id).await.ok().flatten().and_then(|secrets| secrets.oauth).map(|oauth| oauth.access_token),
        false => None,
    };
    let Some(newest) = answers
        .into_iter()
        .filter(|oauth| refused_here.as_ref().is_none_or(|local| local.as_str() != oauth.access_token.as_str()))
        .max_by(|a, b| a.generation.cmp(&b.generation))
    else {
        return false;
    };
    match adopt(st, &config, newest, refused).await {
        Ok(adopted) => adopted,
        Err(error) => {
            tracing::warn!(code = "integrations_sync_adopt_failed", integration = %id, ?error, "token mais novo de outra cópia não gravou");
            false
        }
    }
}

/// A maior geração entre os membros ligados, para o login novo daqui passar dela.
async fn group_generation(st: &AppState, id: &str) -> Option<TokenGeneration> {
    let config = st.integrations.registry.get(id).ok().flatten()?;
    ask_members(st, &config, true).await.into_iter().filter_map(|oauth| oauth.generation.clone()).max()
}

// ---------------------------------------------------------------------------
// "Copiar para esta máquina" e os avisos do crate de integrações
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub(crate) struct CopyHereBody {
    server_id: String,
    id: String,
}

/// `POST /api/integrations/remote/copy-here {"server_id": <dona>, "id"}`: pede à dona a cópia para cá e devolve o
/// resultado dela para esta máquina (`{"server_id", "status", "message"?}`).
pub(crate) async fn copy_here(st: &AppState, body: CopyHereBody) -> Response {
    let me = st.current_server_id();
    if me.is_empty() {
        return detail(StatusCode::CONFLICT, "integration_no_server_id", &super::remote::no_server_id(), json!({}));
    }
    let Some(owner) = others(st).await.into_iter().find(|m| server_id(m) == body.server_id) else {
        return unknown_machine(&body.server_id);
    };
    let path = format!("/api/integrations/{}/copy", encode(&body.id));
    // A dona responde depois de levar a cópia até aqui pelo canal de segredo, que sozinho pode levar 16 s: o caminho
    // longo, como o `wait`, para a resposta não estourar o prazo do `call`.
    let request = json_body(Some(&json!({"to": [me]})));
    match st.peers.send_secret(true, &owner.id, Method::POST, &path, request, MAX_BODY).await {
        Ok((_, raw)) => {
            let mine = serde_json::from_slice::<Value>(&raw)
                .ok()
                .as_ref()
                .and_then(|v| v.get("results"))
                .and_then(Value::as_array)
                .and_then(|results| results.iter().find(|r| r["server_id"] == me.as_str()).cloned());
            match mine {
                Some(result) => json_response(StatusCode::OK, result),
                None => offline(&owner.id, "respondeu fora do contrato da cópia".into()),
            }
        }
        Err(error) if error.missing_route() => outdated(&owner.id),
        Err(PeerError::Refused { status, detail: body }) if status != 401 && !(300..400).contains(&status) => {
            let code = body.get("code").and_then(Value::as_str).unwrap_or_default();
            if matches!(code, "not_found" | "method_not_allowed") {
                return outdated(&owner.id);
            }
            let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
            json_response(status, json!({"detail": body}))
        }
        Err(error) => offline(&owner.id, error.text(&owner.id)),
    }
}

fn unknown_machine(server_id: &str) -> Response {
    detail(
        StatusCode::NOT_FOUND,
        "integration_machine_unknown",
        "máquina fora do peers.json ou ainda não vista pela frota",
        json!({"server_id": server_id}),
    )
}

fn offline(machine: &str, reason: String) -> Response {
    detail(
        StatusCode::SERVICE_UNAVAILABLE,
        "integration_owner_offline",
        &format!("a máquina '{machine}' não atendeu ({reason})"),
        json!({}),
    )
}

fn outdated(machine: &str) -> Response {
    detail(
        StatusCode::CONFLICT,
        "integration_owner_outdated",
        &format!("a máquina '{machine}' está numa versão do Hangar sem cópia de integrações; atualize-a"),
        json!({}),
    )
}

/// O que o crate de integrações avisa e pergunta, ligado a este servidor.
struct Hooks(Weak<AppState>);

impl LoginSync for Hooks {
    fn machine(&self) -> String {
        self.0.upgrade().map(|st| st.current_server_id()).unwrap_or_default()
    }

    fn renewed(&self, integration_id: &str) {
        let Some(st) = self.0.upgrade() else {
            return;
        };
        let id = integration_id.to_owned();
        tokio::spawn(async move { spread(&st, &id).await });
    }

    fn fetch_newer<'a>(&'a self, integration_id: &'a str, refused: bool) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            match self.0.upgrade() {
                Some(st) => fetch_newer(&st, integration_id, refused).await,
                None => false,
            }
        })
    }

    fn group_generation<'a>(&'a self, integration_id: &'a str) -> BoxFuture<'a, Option<TokenGeneration>> {
        Box::pin(async move {
            match self.0.upgrade() {
                Some(st) => group_generation(&st, integration_id).await,
                None => None,
            }
        })
    }
}

/// Liga as cópias deste servidor ao OAuth das integrações.
pub(crate) fn install(state: &Arc<AppState>) {
    state.integrations.oauth.set_login_sync(Arc::new(Hooks(Arc::downgrade(state))));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(path: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn an_unreadable_pending_item_stays_in_the_queue_and_the_others_move() {
        let dir = tempfile::tempdir().unwrap();
        let path = pending_path(dir.path());
        let odd = json!({"server_id": "destino", "id": "mail", "kind": "formato_novo"});
        super::super::remote::write_json(&path, &json!([odd, {"server_id": "destino", "id": "doc", "kind": "copy"}])).unwrap();

        enqueue(dir.path(), "destino", "agenda", Kind::Token).unwrap();
        enqueue(dir.path(), "destino", "agenda", Kind::Token).unwrap();
        let queue = saved(&path);
        assert_eq!(queue.as_array().unwrap().len(), 3, "{queue}");
        assert!(queue.as_array().unwrap().contains(&odd), "{queue}");

        // Apagar a integração leva também o envio dela que não se lê.
        forget(dir.path(), "doc");
        assert!(saved(&path).as_array().unwrap().contains(&odd));
        forget(dir.path(), "mail");
        assert_eq!(saved(&path), json!([{"server_id": "destino", "id": "agenda", "kind": "token"}]));
    }

    #[test]
    fn an_unreadable_queue_is_never_written_over_and_works_again_once_fixed() {
        let dir = tempfile::tempdir().unwrap();
        let path = pending_path(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "[torto").unwrap();
        let error = enqueue(dir.path(), "destino", "mail", Kind::Copy).unwrap_err();
        assert!(error.to_string().contains("pending-sync.json"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[torto");

        std::fs::write(&path, "[]").unwrap();
        enqueue(dir.path(), "destino", "mail", Kind::Copy).unwrap();
        assert_eq!(saved(&path)[0]["id"], "mail");
    }

    #[test]
    fn an_unreadable_copy_result_shows_why_and_stays_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = records_path(dir.path());
        let odd = json!({"status": "formato_novo", "at": "2026-01-01T00:00:00Z"});
        let good = json!({"status": "copied", "at": "2026-01-01T00:00:00Z"});
        super::super::remote::write_json(&path, &json!({"mail": {"nova": odd, "destino": good}, "doc": {"destino": good}})).unwrap();

        let copies = copy_records(dir.path());
        let of = |server_id: &str| copies["mail"].iter().find(|item| item["server_id"] == server_id).unwrap().clone();
        assert_eq!(of("destino")["status"], "copied");
        assert_eq!(of("nova")["status"], "failed");
        assert!(of("nova")["message"].as_str().is_some_and(|message| message.contains("formato_novo")));

        forget(dir.path(), "doc");
        assert_eq!(saved(&path), json!({"mail": {"nova": odd, "destino": good}}));
    }

    #[test]
    fn loopback_addresses_only_exist_on_this_machine() {
        for url in ["http://localhost:3000/mcp", "http://127.0.0.1/mcp", "http://[::1]:8080/mcp", "http://app.localhost/mcp", "http://0.0.0.0:9/mcp", "http://localhost./mcp", "http://[::ffff:127.0.0.1]/mcp"] {
            assert!(points_here(url), "{url}");
        }
        for url in ["https://mcp.example.com/mcp", "http://192.168.0.10/mcp", "não é url"] {
            assert!(!points_here(url), "{url}");
        }
    }
}
