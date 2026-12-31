//! Máquinas da mesma conta: descoberta pelo serviço e ligação com credencial por direção.
//!
//! A pede um aparelho em B, que nasce aprovado quando a conta liberou A (bilhete pré-aprovado) ou espera
//! o dono aprovar o cartão em B (serviço antigo), e A entrega a B um aparelho que ela mesma emitiu. Aqui
//! nada conhece o `peers.json`: quem liga passa `save`, e o `hangar-server` grava.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use hangar_core::credentials;
use reqwest::header::CONTENT_TYPE;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use super::ConnectError;
use super::config::{valid_host, valid_label};
use super::devices::{PENDING_TTL, Refusal, Store};
use super::state::{Linked, PreviousName, service_base};
use super::supervisor::off_thread;

/// A descoberta segura uma tela aberta: serviço fora não pode prender o Tailscale junto.
const LIST_TIMEOUT: Duration = Duration::from_secs(5);
const LINK_TIMEOUT: Duration = Duration::from_secs(15);
const POLL_EVERY: Duration = Duration::from_secs(1);
const HANDOVER_WAITS: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(5), Duration::from_secs(15)];
/// Passa do prazo do cartão em B, que responde `denied`; quem vence aqui é B fora do ar até o fim.
const APPROVAL_PATIENCE: Duration = Duration::from_secs(PENDING_TTL + 60);
/// Domínio das máquinas do serviço padrão: máquina sem ligação não tem de onde tirar outro.
const DEFAULT_DOMAIN: &str = "hangar.dev.br";

/// Uma linha de `GET /v1/machines`. `last_seen` e `city`: serviço antigo não manda.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct AccountMachine {
    pub machine_id: String,
    pub name: String,
    pub host: String,
    pub online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_status: Option<String>,
}

enum Failure {
    Unreachable,
    Refused(u16),
    /// O serviço não fala por uma máquina que a conta não liberou: `this` é esta, senão a outra.
    NotReleased { this: bool, revoked: bool },
    /// A outra máquina respondeu `connect_store_failed`: esperar não conserta o disco dela.
    Store,
    Invalid,
}

impl Failure {
    fn error(&self, who: &str) -> ConnectError {
        match self {
            Failure::Unreachable => ConnectError::new(StatusCode::BAD_GATEWAY, "connect_peer_unreachable", format!("{who} não respondeu")),
            // Recusa não é queda: quem chama só insiste sozinho em 5xx.
            Failure::Refused(status) => ConnectError::new(
                match status { 429 => StatusCode::TOO_MANY_REQUESTS, 400..500 => StatusCode::FORBIDDEN, _ => StatusCode::BAD_GATEWAY },
                "connect_peer_refused", format!("{who} recusou o pedido (HTTP {status})")),
            Failure::NotReleased { this, revoked } => not_released(*this, *revoked),
            Failure::Store => ConnectError::new(StatusCode::BAD_GATEWAY, "connect_peer_store_failed", format!("{who} não conseguiu gravar os aparelhos dela")),
            Failure::Invalid => ConnectError::new(StatusCode::BAD_GATEWAY, "connect_peer_invalid", format!("{who} devolveu uma resposta inválida")),
        }
    }
}

fn not_released(this: bool, revoked: bool) -> ConnectError {
    let (code, msg) = match (this, revoked) {
        (true, false) => ("connect_account_machine_pending",
            "este computador espera liberação na conta: libere-o em \"Aparelhos da conta\" num aparelho ou PC já liberado"),
        (false, false) => ("connect_peer_pending",
            "a outra máquina espera liberação na conta: libere-a em \"Aparelhos da conta\" num aparelho ou PC já liberado"),
        (true, true) => ("connect_account_machine_revoked", "a conta revogou este computador: ligue-o de novo ao Connect"),
        (false, true) => ("connect_peer_revoked", "a conta revogou a outra máquina: ligue-a de novo ao Connect"),
    };
    ConnectError::new(StatusCode::FORBIDDEN, code, msg)
}

const SERVICE: &str = "o serviço do Connect";
const MACHINE: &str = "a outra máquina";

fn client(timeout: Duration) -> Result<reqwest::Client, ConnectError> {
    // Sem seguir redirecionamento: segredo e credencial iriam junto para outro endereço.
    hangar_core::net::http_client().redirect(reqwest::redirect::Policy::none()).timeout(timeout).build()
        .map_err(|_| ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_peer_unreachable", "cliente HTTP indisponível"))
}

fn post(http: &reqwest::Client, url: impl reqwest::IntoUrl, body: &Value) -> reqwest::RequestBuilder {
    http.post(url).header(CONTENT_TYPE, "application/json").body(body.to_string())
}

async fn fetch<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T, Failure> {
    let response = request.send().await.map_err(|_| Failure::Unreachable)?;
    let status = response.status();
    if !status.is_success() {
        let body = response.bytes().await.ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()).unwrap_or_default();
        if body["detail"]["code"] == "connect_store_failed" {
            return Err(Failure::Store);
        }
        // Sem o motivo do serviço a tela só diria "HTTP 403", e ninguém saberia qual máquina liberar.
        return Err(match body["reason"].as_str() {
            Some("device_pending") => Failure::NotReleased { this: true, revoked: false },
            Some("machine_pending") => Failure::NotReleased { this: false, revoked: false },
            Some("device_revoked") => Failure::NotReleased { this: true, revoked: true },
            Some("machine_revoked") => Failure::NotReleased { this: false, revoked: true },
            _ => Failure::Refused(status.as_u16()),
        });
    }
    let bytes = response.bytes().await.map_err(|_| Failure::Unreachable)?;
    serde_json::from_slice(&bytes).map_err(|_| Failure::Invalid)
}

fn service_url(linked: &Linked, path: &str) -> Result<reqwest::Url, ConnectError> {
    service_base(&linked.service_url)?.join(path).map_err(|_| Linked::invalid())
}

/// As outras máquinas da conta, com a chave desta. A própria fica de fora.
pub async fn account_machines(linked: &Linked) -> Result<Vec<AccountMachine>, ConnectError> {
    Ok(all_machines(linked).await?.into_iter().filter(|m| m.machine_id != linked.machine_id).collect())
}

/// As máquinas da conta com esta junto: a tela mostra a cidade e quando ela foi vista.
pub async fn all_machines(linked: &Linked) -> Result<Vec<AccountMachine>, ConnectError> {
    let request = client(LIST_TIMEOUT)?.get(service_url(linked, "/v1/machines")?).bearer_auth(&linked.machine_key);
    let machines: Vec<AccountMachine> = fetch(request).await.map_err(|failure| failure.error(SERVICE))?;
    Ok(machines.into_iter().filter(|m| valid_label(&m.machine_id) && valid_host(&m.host)).collect())
}

/// `<id>.<conta>.<domínio>`: o host é fixo pelo nome da máquina.
pub fn expected_host(linked: &Linked, id: &str) -> Option<String> {
    linked.host.split_once('.').map(|(_, rest)| format!("{id}.{rest}"))
}

/// O nome que esta máquina tinha nesta conta até sair dela pela última vez; religada, ela pode ter voltado com outro.
#[derive(Clone)]
pub struct FormerName { host: String, now: String, until: u64 }

impl FormerName {
    pub fn of(linked: &Linked, previous: &PreviousName) -> Option<Self> {
        let host = expected_host(linked, &previous.machine_id).filter(|_| previous.account == linked.account)?;
        Some(Self { host, now: linked.host.clone(), until: previous.until })
    }

    /// A linha que outra máquina guarda desta (`GET /api/peers` de lá) ainda no nome antigo. A que o dono desligou lá não conta.
    pub fn held_by(&self, row: &Value) -> bool {
        self.host != self.now && row["enabled"] != false && row["base_url"].as_str().and_then(host_of).as_deref() == Some(self.host.as_str())
    }

    /// A ligação é de antes da saída, e pode ter caído com ela. Numa feita depois, a recusa é de quem a revogou, e nada religa sozinho.
    pub fn covers(&self, issued_at: u64) -> bool { issued_at <= self.until }
}

/// O nome na conta de uma máquina do `peers.json` que fala com esta só pela credencial da conta. A desligada pelo dono, a de
/// outra conta e a própria ficam de fora.
pub fn account_peer(linked: &Linked, entry: &Value) -> Option<String> {
    if entry["connect"] != true || entry["enabled"] == false { return None; }
    let host = host_of(entry["base_url"].as_str()?)?;
    let (id, _) = host.split_once('.')?;
    (id != linked.machine_id && valid_label(id) && expected_host(linked, id).as_deref() == Some(host.as_str())).then(|| id.to_owned())
}

// Host com ponto final é o mesmo host para o DNS.
fn host_of(raw: &str) -> Option<String> {
    reqwest::Url::parse(raw).ok()?.host_str().map(|host| host.trim_end_matches('.').to_lowercase())
}

fn domain_of(host: &str) -> Option<&str> {
    host.split_once('.')?.1.split_once('.').map(|(_, domain)| domain)
}

/// `url` é endereço de máquina do Connect? `link` é o endereço desta máquina, se ela estiver ligada.
pub fn on_connect_host(link: Option<&str>, url: &str) -> bool {
    let Some(host) = host_of(url) else { return false };
    let under = |domain: &str| host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'));
    under(DEFAULT_DOMAIN) || link.and_then(host_of).is_some_and(|own| domain_of(&own).is_some_and(under))
}

fn label(text: &str) -> String {
    text.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// As duas fontes não têm identificador em comum: o que junta é o nome da máquina.
fn same_machine(row: &Value, machine: &AccountMachine) -> bool {
    let names = [label(&machine.machine_id), label(&machine.name)];
    let hosts = row["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(|host| host.split('.').next());
    std::iter::once(row["nome"].as_str().unwrap_or("")).chain(hosts).any(|seen| names.contains(&label(seen)))
}

/// `rows` são as linhas do Tailscale, que não mudam de endereço. Máquina vista só pela conta entra
/// se estiver no ar, como as do Tailscale.
pub fn join_discovery(mut rows: Vec<Value>, machines: Vec<AccountMachine>) -> Vec<Value> {
    for machine in machines {
        match rows.iter().position(|row| same_machine(row, &machine)) {
            Some(at) => rows[at]["connect"] = json!(machine),
            None if machine.online => rows.push(json!({"nome": machine.name, "base_url": format!("https://{}", machine.host),
                "hosts": [machine.host], "connect": machine})),
            None => {}
        }
    }
    rows
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Requesting,
    WaitingApproval,
    Linked,
    Failed,
}

/// Uma linha de `GET /api/connect/peers`. `peer` é a chave no `peers.json` depois de ligar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LinkRow {
    pub machine_id: String,
    pub stage: Stage,
    pub peer: Option<String>,
    pub code: Option<&'static str>,
    pub message: Option<String>,
}

/// shortcut: só em memória; reiniciar no meio perde o segredo, e o dono liga de novo. O cartão vence sozinho em B.
#[derive(Clone, Default)]
pub struct Links(Arc<Mutex<HashMap<String, LinkRow>>>);

impl Links {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, LinkRow>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn begin(&self, id: &str) -> bool {
        let mut links = self.lock();
        if links.get(id).is_some_and(|row| matches!(row.stage, Stage::Requesting | Stage::WaitingApproval)) {
            return false;
        }
        links.insert(id.to_owned(), LinkRow { machine_id: id.to_owned(), stage: Stage::Requesting, peer: None, code: None, message: None });
        true
    }

    fn waiting(&self, id: &str) {
        if let Some(row) = self.lock().get_mut(id) {
            row.stage = Stage::WaitingApproval;
        }
    }

    fn finish(&self, id: &str, outcome: &Result<Value, ConnectError>) {
        let mut links = self.lock();
        let Some(row) = links.get_mut(id) else { return };
        match outcome {
            Ok(entry) => {
                row.stage = Stage::Linked;
                row.peer = entry["id"].as_str().map(str::to_owned);
            }
            Err(error) => {
                row.stage = Stage::Failed;
                row.code = Some(error.code);
                row.message = Some(error.msg.clone());
            }
        }
    }

    pub fn in_progress(&self, id: &str) -> bool {
        self.lock().get(id).is_some_and(|row| matches!(row.stage, Stage::Requesting | Stage::WaitingApproval))
    }

    pub fn list(&self) -> Vec<LinkRow> {
        let mut rows: Vec<LinkRow> = self.lock().values().cloned().collect();
        rows.sort_by(|a, b| a.machine_id.cmp(&b.machine_id));
        rows
    }
}

/// O bilhete da conta para entrar em outra máquina dela.
#[derive(Deserialize, Serialize)]
pub struct Issued { url: String, ticket: String, signature: String }

impl Issued {
    /// A conta já liberou quem pede: do outro lado não aparece cartão.
    fn preapproved(&self) -> bool {
        serde_json::from_str::<Value>(&self.ticket).is_ok_and(|ticket| ticket["preapproved"] == true)
    }
}

/// Pedido com a chave desta máquina. O segredo de `verifier` fica com quem vai entrar: a credencial que nasce lá é dele.
pub async fn issue_ticket(linked: &Linked, id: &str, device_name: &str, verifier: &str) -> Result<Issued, ConnectError> {
    let asked = json!({"device_name": device_name, "verifier": verifier});
    let endpoint = service_url(linked, &format!("/v1/machines/{id}/devices"))?;
    fetch(post(&client(LINK_TIMEOUT)?, endpoint, &asked).bearer_auth(&linked.machine_key)).await.map_err(|failure| failure.error(SERVICE))
}

/// `status` ausente: máquina antiga, que sempre espera o cartão.
#[derive(Deserialize)]
struct Redeemed { device_id: String, #[serde(default)] status: String }

#[derive(Deserialize)]
struct Polled { status: String, token: Option<String> }

#[derive(Deserialize)]
struct Identity { #[serde(default)] identificador: String }

/// Por onde falar com a outra máquina durante a ligação. Endereço de outro lugar levaria o segredo e,
/// depois, a credencial desta máquina. `http` só com o próprio serviço em loopback.
fn machine_base(linked: &Linked, machine: &AccountMachine, raw: &str) -> Result<String, ConnectError> {
    let url = service_base(raw).map_err(|_| Linked::invalid())?;
    let named = expected_host(linked, &machine.machine_id).as_deref() == Some(machine.host.as_str());
    let allowed = if url.scheme() == "https" {
        url.host_str() == Some(machine.host.as_str()) && url.port().is_none()
    } else {
        linked.service_url.starts_with("http://")
    };
    if !named || !allowed || url.path() != "/" || url.query().is_some() {
        return Err(Linked::invalid());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn store_failed(_: Refusal) -> ConnectError {
    ConnectError::new(StatusCode::SERVICE_UNAVAILABLE, "connect_store_failed", "os aparelhos do Connect não foram gravados")
}

/// Entrega recíproca cuja resposta se perdeu na rede: o token local fica vivo até confirmar ou recusar na outra máquina.
#[derive(Clone)]
pub struct PendingHandover {
    pub reach: String,
    pub device_id: String,
    pub token: String,
    pub handed: Value,
    pub entry: Value,
}

/// Resultado de reconciliar uma entrega recíproca pendente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandoverOutcome { Done, StillUnreachable, RolledBack }

/// O que a ligação precisa do servidor.
pub struct PeerLinker {
    pub linked: Linked,
    pub devices: Arc<Store>,
    /// O `CP_SERVER_ID` desta máquina: a chave dela no `peers.json` da outra.
    pub server_id: String,
    pub links: Links,
    pub former: Option<FormerName>,
    /// Ninguém pediu esta ligação: a outra máquina recusa se o dono de lá tirou esta.
    pub auto: bool,
    /// Grava a entrada no `peers.json` desta máquina. Roda fora do executor assíncrono.
    pub save: Arc<dyn Fn(&Value) -> Result<(), ConnectError> + Send + Sync>,
    /// Sinal de cancelamento cooperativo: evita interromper gravação de disco ou limpeza de credenciais.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Desfaz a entrada gravada por `save` se a entrega recíproca falhar com recusa definitiva ou for cancelada após gravar.
    pub rollback: Option<Arc<dyn Fn(&Value) + Send + Sync>>,
    /// Registra uma entrega cuja resposta se perdeu sem confirmação de B, para reconciliar sem revogar um token possivelmente salvo lá.
    pub on_ambiguous_handover: Option<Arc<dyn Fn(PendingHandover) + Send + Sync>>,
}

impl PeerLinker {
    fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire))
    }

    fn cancelled_error() -> ConnectError {
        ConnectError::new(StatusCode::CONFLICT, "connect_peer_cancelled", "a ligação automática foi cancelada")
    }

    async fn undo(&self, http: &reqwest::Client, reach: &str, device_id: &str, token: &str, entry: &Value) {
        if let Some(rollback) = self.rollback.clone() {
            let entry = entry.clone();
            let _ = off_thread(move || { rollback(&entry); Ok::<(), ConnectError>(()) }).await;
        }
        if let Some(device) = entry["connect_return_device"].as_str().map(str::to_owned) {
            let devices = self.devices.clone();
            if let Err(kept) = off_thread(move || devices.remove(&device).map_err(store_failed)).await {
                tracing::warn!(code = kept.code, "credencial emitida para outra máquina ficou sem uso: {}", kept.msg);
            }
        }
        revoke_on_peer(http, reach, device_id, token).await;
    }
    /// Em tarefa própria: o cartão leva minutos. `false`: esta ligação já está em curso. O andamento
    /// sai em `Links::list`.
    pub fn start(self, id: String) -> bool { self.run(id).is_some() }

    /// Como [`Self::start`], com o desfecho.
    pub fn run(self, id: String) -> Option<JoinHandle<Result<Value, ConnectError>>> {
        if !self.links.begin(&id) {
            return None;
        }
        let (links, watched) = (self.links.clone(), id.clone());
        Some(watch_link(links, watched, tokio::spawn(async move { self.link_account_machine(&id).await })))
    }

    /// Devolve a entrada gravada, com a forma do `peers.json` mais o `id` que é a chave dela.
    pub async fn link_account_machine(&self, id: &str) -> Result<Value, ConnectError> {
        let machines = account_machines(&self.linked).await?;
        let machine = machines.iter().find(|machine| machine.machine_id == id)
            .ok_or_else(|| ConnectError::new(StatusCode::NOT_FOUND, "connect_peer_unknown", "essa máquina não está nesta conta"))?;
        self.link_machine(machine).await
    }

    /// Como [`Self::link_account_machine`], aproveitando a máquina já lida da conta.
    pub async fn link_machine(&self, machine: &AccountMachine) -> Result<Value, ConnectError> {
        let id = machine.machine_id.as_str();
        let http = client(LINK_TIMEOUT)?;
        let secret = credentials::token();
        let issued = issue_ticket(&self.linked, id, &self.linked.machine_id, &credentials::hash(secret.as_bytes())).await?;
        if self.auto && !issued.preapproved() {
            return Err(ConnectError::new(StatusCode::FORBIDDEN, "connect_peer_pending", "a outra máquina pediria a aprovação do dono: ligue-a pela tela"));
        }
        if self.cancelled() {
            return Err(Self::cancelled_error());
        }
        let (reach, redeemed) = redeem(&http, &self.linked, machine, &issued, &secret).await?;
        if redeemed.status != "approved" {
            if self.auto {
                return Err(ConnectError::new(StatusCode::FORBIDDEN, "connect_peer_pending", "a outra máquina pede a aprovação do dono: ligue-a pela tela"));
            }
            self.links.waiting(id);
        }
        let token = approved_token(&http, &reach, &redeemed.device_id, &secret, redeemed.status == "approved", self.cancel.as_deref()).await?;
        if self.cancelled() {
            revoke_on_peer(&http, &reach, &redeemed.device_id, &token).await;
            return Err(Self::cancelled_error());
        }
        let (entry, back) = match self.keep(&http, &reach, id, machine, &token).await {
            Ok(kept) => kept,
            Err(error) => {
                // O token de B não foi guardado: revogado lá, não sobra credencial aprovada sem dono.
                revoke_on_peer(&http, &reach, &redeemed.device_id, &token).await;
                return Err(error);
            }
        };
        if self.cancelled() {
            self.undo(&http, &reach, &redeemed.device_id, &token, &entry).await;
            return Err(Self::cancelled_error());
        }
        let handed = json!({"id": self.server_id, "base_url": format!("https://{}", self.linked.host), "token": back, "connect": true, "auto": self.auto});
        match self.hand_over(&http, &reach, &token, &handed).await {
            Ok(()) => {}
            Err(Failure::Unreachable) if !self.cancelled() && self.on_ambiguous_handover.is_some() => {
                if let Some(record) = &self.on_ambiguous_handover {
                    record(PendingHandover {
                        reach: reach.clone(),
                        device_id: redeemed.device_id.clone(),
                        token: token.clone(),
                        handed,
                        entry: entry.clone(),
                    });
                }
                if self.cancelled() {
                    self.undo(&http, &reach, &redeemed.device_id, &token, &entry).await;
                    return Err(Self::cancelled_error());
                }
                return Err(ConnectError::new(StatusCode::BAD_GATEWAY, "connect_peer_handover_failed", "a outra máquina não respondeu à entrega da credencial de volta; será reconciliada na próxima tentativa"));
            }
            Err(_) => {
                if self.rollback.is_some() {
                    self.undo(&http, &reach, &redeemed.device_id, &token, &entry).await;
                }
                return Err(ConnectError::new(StatusCode::BAD_GATEWAY, "connect_peer_handover_failed", "a outra máquina não recebeu a credencial de volta; anuncie de novo para repetir"));
            }
        }
        if self.cancelled() {
            self.undo(&http, &reach, &redeemed.device_id, &token, &entry).await;
            return Err(Self::cancelled_error());
        }
        Ok(entry)
    }

    /// Reconcilia uma entrega cuja resposta se perdeu: reenvia a mesma credencial; só desfaz e revoga diante de recusa definitiva (4xx) ou cancelamento.
    pub async fn reconcile_handover(&self, pending: &PendingHandover) -> HandoverOutcome {
        let Ok(http) = client(LINK_TIMEOUT) else { return HandoverOutcome::StillUnreachable };
        if self.cancelled() {
            self.undo(&http, &pending.reach, &pending.device_id, &pending.token, &pending.entry).await;
            return HandoverOutcome::RolledBack;
        }
        match self.hand_over(&http, &pending.reach, &pending.token, &pending.handed).await {
            Ok(()) if self.cancelled() => {
                self.undo(&http, &pending.reach, &pending.device_id, &pending.token, &pending.entry).await;
                HandoverOutcome::RolledBack
            }
            Ok(()) => HandoverOutcome::Done,
            // 5xx ou queda após um POST ambíguo não provam que B não gravou: mantém pendente para reconciliar sem revogar.
            Err(Failure::Unreachable) if !self.cancelled() => HandoverOutcome::StillUnreachable,
            Err(Failure::Refused(status)) if status >= 500 && !self.cancelled() => HandoverOutcome::StillUnreachable,
            Err(_) => {
                self.undo(&http, &pending.reach, &pending.device_id, &pending.token, &pending.entry).await;
                HandoverOutcome::RolledBack
            }
        }
    }

    /// Entrega a B a credencial de volta. B não deixa um aparelho trocar o endereço de uma máquina salva (409): a entrada com
    /// o endereço que esta teve antes sai de lá e entra de novo com o de agora.
    async fn hand_over(&self, http: &reqwest::Client, reach: &str, token: &str, handed: &Value) -> Result<(), Failure> {
        let peers = format!("{reach}/api/peers");
        let send = || fetch::<Value>(post(http, peers.as_str(), handed).bearer_auth(token));
        let first = match send().await {
            Err(Failure::Unreachable) if !self.cancelled() => match send().await {
                // O primeiro POST já pode ter gravado em B; um 5xx transitório na repetição não prova ausência de gravação.
                Err(Failure::Refused(status)) if status >= 500 => Err(Failure::Unreachable),
                other => other,
            },
            other => other,
        };
        match first {
            Err(Failure::Refused(409)) => {}
            sent => return sent.map(drop),
        }
        let rows: Vec<Value> = fetch(http.get(&peers).bearer_auth(token)).await?;
        let old = |row: &Value| row["id"] == self.server_id.as_str() && self.former.as_ref().is_some_and(|former| former.held_by(row));
        if !rows.iter().any(old) { return Err(Failure::Refused(409)); }
        fetch::<Value>(http.delete(format!("{peers}/{}?renamed=true", self.server_id)).bearer_auth(token)).await?;
        // Sem a entrada antiga nem a nova, B deixaria de conhecer esta máquina.
        for wait in HANDOVER_WAITS {
            if self.cancelled() { return Err(Failure::Unreachable); }
            if send().await.is_ok() { return Ok(()); }
            if self.cancelled() { return Err(Failure::Unreachable); }
            tokio::time::sleep(wait).await;
        }
        if self.cancelled() { return Err(Failure::Unreachable); }
        send().await.map(drop)
    }

    /// Guarda o token de B no `peers.json` desta máquina e emite a credencial de volta.
    async fn keep(&self, http: &reqwest::Client, reach: &str, id: &str, machine: &AccountMachine, token: &str) -> Result<(Value, String), ConnectError> {
        let identity: Identity = fetch(http.get(format!("{reach}/api/peers/identificador")).bearer_auth(token)).await
            .map_err(|failure| failure.error(MACHINE))?;
        let peer = if identity.identificador.is_empty() { id.to_owned() } else { identity.identificador };
        // Outra máquina com o mesmo nome apagaria a própria entrada no `peers.json` de lá.
        if peer == self.server_id {
            return Err(ConnectError::new(StatusCode::CONFLICT, "connect_peer_same_identity", format!("a outra máquina também se chama '{peer}'")));
        }
        // Sem cartão aqui: quem pediu já tem acesso a esta máquina, e o cartão aprovado é o da outra.
        let (devices, name) = (self.devices.clone(), format!("máquina {id}"));
        let (device, back) = off_thread(move || devices.enroll(&name).map_err(store_failed)).await?;
        let entry = json!({"id": peer, "base_url": format!("https://{}", machine.host), "token": token, "connect": true, "connect_return_device": device});
        // Antes de entregar: o token de B só sai uma vez, e o anúncio refaz a entrega que falhar.
        let (save, saved) = (self.save.clone(), entry.clone());
        if let Err(error) = off_thread(move || save(&saved)).await {
            let devices = self.devices.clone();
            if let Err(kept) = off_thread(move || devices.remove(&device).map_err(store_failed)).await {
                tracing::warn!(code = kept.code, "credencial emitida para outra máquina ficou sem uso: {}", kept.msg);
            }
            return Err(error);
        }
        Ok((entry, back))
    }
}

/// Resgata o bilhete em `machine`; devolve também por onde falar com ela.
async fn redeem(http: &reqwest::Client, linked: &Linked, machine: &AccountMachine, issued: &Issued, secret: &str) -> Result<(String, Redeemed), ConnectError> {
    let reach = machine_base(linked, machine, &issued.url)?;
    let ticket = json!({"ticket": issued.ticket, "signature": issued.signature, "secret": secret});
    let redeemed = fetch(post(http, format!("{reach}/api/connect/redeem"), &ticket)).await.map_err(|failure| failure.error(MACHINE))?;
    Ok((reach, redeemed))
}

/// A credencial que outra máquina da conta emitiu para esta.
pub struct AccountRoute { pub url: String, pub token: String, pub device: String }

/// Entra em `machine` pela conta, para somar o Connect a `peer`, já salva por um endereço que daqui não abre. Ninguém pediu: só
/// com a liberação da conta, sem cartão do outro lado, e só enquanto ela ainda guarda esta (`server_id`).
pub async fn account_route(linked: &Linked, machine: &AccountMachine, peer: &str, server_id: &str) -> Result<AccountRoute, ConnectError> {
    let http = client(LINK_TIMEOUT)?;
    let secret = credentials::token();
    let issued = issue_ticket(linked, &machine.machine_id, &linked.machine_id, &credentials::hash(secret.as_bytes())).await?;
    if !issued.preapproved() {
        return Err(ConnectError::new(StatusCode::FORBIDDEN, "connect_peer_pending", "a outra máquina pediria a aprovação do dono: ligue-a pela tela"));
    }
    let (reach, redeemed) = redeem(&http, linked, machine, &issued, &secret).await?;
    // Hangar antigo lá não conhece a liberação e mostra o cartão: ninguém espera por ele aqui.
    if redeemed.status != "approved" {
        return Err(ConnectError::new(StatusCode::FORBIDDEN, "connect_peer_pending", "a outra máquina pede a aprovação do dono: ligue-a pela tela"));
    }
    let token = approved_token(&http, &reach, &redeemed.device_id, &secret, true, None).await?;
    if let Err(error) = knows_both(&http, &reach, &token, peer, server_id).await {
        revoke_on_peer(&http, &reach, &redeemed.device_id, &token).await;
        return Err(error);
    }
    Ok(AccountRoute { url: format!("https://{}", machine.host), token, device: redeemed.device_id })
}

/// Quem respondeu é `peer`, e o dono de lá não tirou nem desligou esta máquina.
async fn knows_both(http: &reqwest::Client, reach: &str, token: &str, peer: &str, server_id: &str) -> Result<(), ConnectError> {
    let identity: Identity = fetch(http.get(format!("{reach}/api/peers/identificador")).bearer_auth(token)).await.map_err(|failure| failure.error(MACHINE))?;
    if identity.identificador != peer {
        return Err(ConnectError::new(StatusCode::CONFLICT, "connect_peer_unknown", format!("a máquina da conta não é '{peer}'")));
    }
    let rows: Vec<Value> = fetch(http.get(format!("{reach}/api/peers")).bearer_auth(token)).await.map_err(|failure| failure.error(MACHINE))?;
    if !rows.iter().any(|row| row["id"] == server_id && row["enabled"] != false) {
        return Err(ConnectError::new(StatusCode::CONFLICT, "connect_peer_unknown", format!("'{peer}' não guarda esta máquina")));
    }
    Ok(())
}

async fn revoke_on_peer(http: &reqwest::Client, reach: &str, device_id: &str, token: &str) {
    let outcome = http.delete(format!("{reach}/api/connect/devices/{device_id}")).bearer_auth(token).send().await;
    let failure = match &outcome {
        Ok(response) if response.status().is_success() => return,
        Ok(response) => response.status().to_string(),
        Err(error) => error.to_string(),
    };
    tracing::warn!(code = "connect_peer_revoke_failed", device = device_id, "credencial aprovada na outra máquina ficou sem uso: {failure}");
}

/// Tarefa que entra em pânico não chega ao `finish`: a linha ficaria em `Requesting`, e `begin` recusaria ligar de novo.
fn watch_link(links: Links, id: String, link: JoinHandle<Result<Value, ConnectError>>) -> JoinHandle<Result<Value, ConnectError>> {
    tokio::spawn(async move {
        let outcome = link.await.unwrap_or_else(|_| {
            Err(ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_peer_interrupted", "a ligação com a outra máquina parou no meio; ligue de novo"))
        });
        links.finish(&id, &outcome);
        outcome
    })
}

async fn approved_token(http: &reqwest::Client, base: &str, device_id: &str, secret: &str, immediate: bool, cancel: Option<&AtomicBool>) -> Result<String, ConnectError> {
    let deadline = Instant::now() + APPROVAL_PATIENCE;
    let asked = json!({"device_id": device_id, "secret": secret});
    let mut first = immediate;
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return Err(PeerLinker::cancelled_error());
        }
        if !std::mem::take(&mut first) {
            tokio::time::sleep(POLL_EVERY).await;
            if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                return Err(PeerLinker::cancelled_error());
            }
        }
        match fetch::<Polled>(post(http, format!("{base}/api/connect/redeem/status"), &asked)).await {
            Ok(Polled { status, token: Some(token) }) if status == "approved" => return Ok(token),
            Ok(Polled { status, .. }) if status == "denied" => {
                return Err(ConnectError::new(StatusCode::FORBIDDEN, "connect_peer_denied", "o pedido foi recusado ou venceu na outra máquina"));
            }
            Ok(Polled { status, .. }) if status == "pending" => {}
            // O token sai uma vez só: quem o recebeu perdeu a resposta no caminho.
            Ok(Polled { status, .. }) if status == "approved" => {
                return Err(ConnectError::new(StatusCode::BAD_GATEWAY, "connect_peer_token_lost", "a outra máquina já entregou o token desta ligação e a resposta se perdeu; ligue de novo"));
            }
            Ok(_) => return Err(Failure::Invalid.error(MACHINE)),
            // Máquina reiniciando ou túnel caído não decidem nada: quem decide é o prazo.
            Err(Failure::Unreachable) => {}
            Err(Failure::Refused(status)) if status >= 500 => {}
            Err(failure) => return Err(failure.error(MACHINE)),
        }
        if Instant::now() >= deadline {
            return Err(ConnectError::new(StatusCode::GATEWAY_TIMEOUT, "connect_peer_expired", "a outra máquina não respondeu até o fim do prazo"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linked(service_url: &str) -> Linked {
        Linked { service_url: service_url.into(), machine_key: String::new(), ..Linked::sample() }
    }

    #[test]
    fn machine_address_is_fixed_by_its_name() {
        let real = linked("https://connect.hangar.dev.br");
        let b = machine("pc-b", true);
        assert_eq!(machine_base(&real, &b, "https://pc-b.acme.hangar.dev.br").unwrap(), "https://pc-b.acme.hangar.dev.br");
        for wrong in ["https://evil.test", "https://pc-c.acme.hangar.dev.br", "https://pc-b.outra.hangar.dev.br", "https://pc-b.acme.hangar.dev.br:8443",
            "https://pc-b.acme.hangar.dev.br/x", "http://127.0.0.1:9", "http://pc-b.acme.hangar.dev.br"] {
            assert!(machine_base(&real, &b, wrong).is_err(), "{wrong}");
        }
        let lying = AccountMachine { host: "evil.test".into(), ..machine("pc-b", true) };
        assert!(machine_base(&real, &lying, "https://evil.test").is_err(), "a lista do serviço não muda o host");
        assert_eq!(machine_base(&linked("http://127.0.0.1:1"), &b, "http://127.0.0.1:9").unwrap(), "http://127.0.0.1:9");
    }

    #[test]
    fn connect_hosts_are_told_by_their_domain() {
        let own = Some("https://pc-a.acme.conn.example.com");
        assert!(on_connect_host(own, "https://pc-b.acme.conn.example.com/"));
        assert!(on_connect_host(own, "https://pc-b.outra.conn.example.com"), "outra conta também é Connect");
        assert!(on_connect_host(None, "https://pc-b.acme.hangar.dev.br"), "máquina sem ligação conhece o domínio padrão");
        assert!(on_connect_host(None, "https://pc-b.acme.hangar.dev.br."), "ponto final não tira do Connect");
        assert!(on_connect_host(own, "https://pc-b.acme.conn.example.com."));
        for other in ["https://pc-b.tail.ts.net", "http://100.64.0.1:8765", "https://nothangar.dev.br", "sem-endereco"] {
            assert!(!on_connect_host(own, other), "{other}");
        }
    }

    fn former(account: &str, machine_id: &str) -> Option<FormerName> {
        FormerName::of(&linked("https://connect.hangar.dev.br"), &PreviousName { account: account.into(), machine_id: machine_id.into(), until: 100 })
    }

    #[test]
    fn only_what_was_linked_under_the_old_name_is_linked_again() {
        let same = former("acme", "pc-a").unwrap();
        assert!(same.covers(100) && !same.held_by(&json!({"id": "pc", "base_url": "https://pc-a.acme.hangar.dev.br"})), "voltou com o mesmo nome: a credencial caiu, o endereço não");
        assert!(former("outra", "nome-antigo").is_none());
        let old = former("acme", "nome-antigo").unwrap();
        assert!(old.covers(100) && !old.covers(101), "ligada depois, a recusa é de quem a revogou");
        let row = |url: &str| json!({"id": "pc", "base_url": url});
        assert!(old.held_by(&row("https://nome-antigo.acme.hangar.dev.br")));
        for other in ["https://pc-a.acme.hangar.dev.br", "https://pc-c.acme.hangar.dev.br", "https://nome-antigo.outra.hangar.dev.br", "sem-endereco"] {
            assert!(!old.held_by(&row(other)), "{other}");
        }
        assert!(!old.held_by(&json!({"base_url": "https://nome-antigo.acme.hangar.dev.br", "enabled": false})), "desligada pelo dono de lá");
    }

    #[test]
    fn only_machines_reached_by_the_account_credential_are_linked_again() {
        let own = linked("https://connect.hangar.dev.br");
        let entry = |url: &str| json!({"base_url": url, "token": "t", "connect": true});
        assert_eq!(account_peer(&own, &entry("https://pc-b.acme.hangar.dev.br")).as_deref(), Some("pc-b"));
        for other in ["https://pc-a.acme.hangar.dev.br", "https://pc-b.outra.hangar.dev.br", "https://pc-b.tail.ts.net"] {
            assert_eq!(account_peer(&own, &entry(other)), None, "{other}");
        }
        assert_eq!(account_peer(&own, &json!({"base_url": "https://pc-b.acme.hangar.dev.br", "token": "senha"})), None, "senha do dono não é credencial da conta");
        assert_eq!(account_peer(&own, &json!({"base_url": "https://pc-b.acme.hangar.dev.br", "connect": true, "enabled": false})), None);
    }

    /// Religada com outro nome, esta máquina troca a entrada antiga dela em B; a de outra máquina fica, e a entrega falha.
    #[tokio::test]
    async fn the_handover_replaces_the_entry_with_the_old_address() {
        use axum::extract::Path;
        use axum::response::IntoResponse;
        use axum::routing::{delete, get};
        for (saved, delivered) in [("https://nome-antigo.acme.hangar.dev.br", true), ("https://pc-c.acme.hangar.dev.br", false)] {
            let book = Arc::new(Mutex::new(Some(saved.to_owned())));
            let (read, put, gone) = (book.clone(), book.clone(), book.clone());
            let app = axum::Router::new()
                .route("/api/peers", get(move || async move {
                    json!([{"id": "pc", "base_url": *read.lock().unwrap()}]).to_string()
                }).post(move |body: String| async move {
                    let asked = serde_json::from_str::<Value>(&body).unwrap()["base_url"].as_str().unwrap().to_owned();
                    let mut saved = put.lock().unwrap();
                    if saved.as_ref().is_some_and(|known| *known != asked) { return StatusCode::CONFLICT.into_response(); }
                    *saved = Some(asked);
                    "[]".into_response()
                }))
                .route("/api/peers/{id}", delete(move |Path(id): Path<String>| async move {
                    assert_eq!(id, "pc");
                    *gone.lock().unwrap() = None;
                    "[]"
                }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let reach = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let dir = tempfile::tempdir().unwrap();
            let linker = PeerLinker { linked: linked("https://connect.hangar.dev.br"), devices: Arc::new(Store::new(dir.path().to_path_buf(), None)),
                server_id: "pc".into(), links: Links::default(), former: former("acme", "nome-antigo"), auto: false, save: Arc::new(|_| Ok(())),
                cancel: None, rollback: None, on_ambiguous_handover: None };
            let handed = json!({"id": "pc", "base_url": "https://pc-a.acme.hangar.dev.br", "token": "volta", "connect": true});
            let sent = linker.hand_over(&client(LINK_TIMEOUT).unwrap(), &reach, "credencial", &handed).await;
            server.abort();
            assert_eq!(sent.is_ok(), delivered, "{saved}");
            let kept = if delivered { "https://pc-a.acme.hangar.dev.br" } else { saved };
            assert_eq!(book.lock().unwrap().as_deref(), Some(kept));
        }
    }

    fn machine(id: &str, online: bool) -> AccountMachine {
        AccountMachine { machine_id: id.into(), name: id.into(), host: format!("{id}.acme.hangar.dev.br"), online, last_seen: None, city: None, device_status: None }
    }

    /// Outra máquina que responde sempre a mesma coisa à consulta do cartão.
    async fn answering(status: &'static str, body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0u8; 4096]).await;
                let reply = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        format!("http://{addr}")
    }

    async fn polled(status: &'static str, body: &'static str) -> Result<String, ConnectError> {
        let base = answering(status, body).await;
        approved_token(&client(LINK_TIMEOUT).unwrap(), &base, "aparelho", "segredo", false, None).await
    }

    #[tokio::test]
    async fn auto_link_refuses_unpreapproved_ticket_without_redeeming() {
        use axum::routing::{get, post};
        let redeemed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let redeemed_flag = redeemed.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let host = format!("http://{addr}");
        let ticket = json!({"account": "acme"}).to_string();
        let app = axum::Router::new()
            .route("/v1/machines", get(|| async { json!([{"machine_id": "pc-b", "name": "pc-b", "host": "pc-b.acme.hangar.dev.br", "online": true}]).to_string() }))
            .route("/v1/machines/pc-b/devices", post(move || {
                let (url, ticket) = (host.clone(), ticket.clone());
                async move { json!({"url": url, "ticket": ticket, "signature": "sig"}).to_string() }
            }))
            .route("/api/connect/redeem", post(move || {
                redeemed_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                async { json!({"device_id": "d1", "status": "pending"}).to_string() }
            }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let linker = PeerLinker { linked: linked(&format!("http://{addr}")), devices: Arc::new(Store::new(dir.path().to_path_buf(), None)),
            server_id: "pc-a".into(), links: Links::default(), former: None, auto: true, save: Arc::new(|_| Ok(())),
            cancel: None, rollback: None, on_ambiguous_handover: None };
        let err = linker.link_account_machine("pc-b").await.unwrap_err();
        server.abort();
        assert_eq!(err.code, "connect_peer_pending");
        assert!(!redeemed.load(std::sync::atomic::Ordering::SeqCst), "sem bilhete pré-aprovado o auto-link não aciona a outra máquina");
    }

    #[tokio::test]
    async fn a_store_failure_on_the_other_machine_ends_the_wait() {
        let refused = polled("503 Service Unavailable", r#"{"detail":{"code":"connect_store_failed"}}"#).await.unwrap_err();
        assert_eq!(refused.code, "connect_peer_store_failed");
    }

    #[tokio::test]
    async fn an_ordinary_503_keeps_waiting() {
        let waiting = polled("503 Service Unavailable", r#"{"detail":"reiniciando"}"#);
        assert!(tokio::time::timeout(POLL_EVERY * 3, waiting).await.is_err(), "máquina reiniciando não decide nada");
    }

    #[tokio::test]
    async fn the_service_says_which_machine_the_account_has_not_released() {
        for (body, code) in [
            (r#"{"error":"este aparelho espera a liberação da conta","reason":"device_pending"}"#, "connect_account_machine_pending"),
            (r#"{"error":"esta máquina espera a liberação da conta","reason":"machine_pending"}"#, "connect_peer_pending"),
            (r#"{"error":"este aparelho perdeu o acesso","reason":"device_revoked"}"#, "connect_account_machine_revoked"),
            (r#"{"error":"esta máquina perdeu o acesso","reason":"machine_revoked"}"#, "connect_peer_revoked"),
            (r#"{"error":"sem permissão","reason":null}"#, "connect_peer_refused"),
        ] {
            let base = answering("403 Forbidden", body).await;
            let refused = fetch::<Value>(client(LINK_TIMEOUT).unwrap().post(base)).await.unwrap_err();
            assert_eq!(refused.error(SERVICE).code, code, "{body}");
        }
    }

    #[tokio::test]
    async fn approved_without_a_token_is_a_lost_token() {
        let lost = polled("200 OK", r#"{"status":"approved"}"#).await.unwrap_err();
        assert_eq!(lost.code, "connect_peer_token_lost");
    }

    #[tokio::test]
    async fn a_panic_in_the_link_ends_it_as_failed() {
        let links = Links::default();
        assert!(links.begin("pc-b"));
        watch_link(links.clone(), "pc-b".into(), tokio::spawn(async { panic!("ligação caiu") })).await.unwrap().unwrap_err();
        assert_eq!(links.list()[0].stage, Stage::Failed, "a linha sai de `Requesting`");
        assert_eq!(links.list()[0].code, Some("connect_peer_interrupted"));
        assert!(links.begin("pc-b"), "dá para ligar de novo");
    }

    #[test]
    fn a_machine_seen_by_both_sources_appears_once_with_the_tailscale_address() {
        let rows = vec![json!({"nome": "Note Book", "base_url": "http://100.64.0.1:8765", "hosts": ["100.64.0.1", "note-book.tail.ts.net"]})];
        let joined = join_discovery(rows, vec![machine("note-book", false), machine("pc-b", true), machine("pc-c", false)]);
        assert_eq!(joined.len(), 2, "{joined:?}");
        assert_eq!(joined[0]["base_url"], "http://100.64.0.1:8765");
        assert_eq!(joined[0]["connect"]["online"], false);
        assert_eq!(joined[1]["base_url"], "https://pc-b.acme.hangar.dev.br");
    }
}
