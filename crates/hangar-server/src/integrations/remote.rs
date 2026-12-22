//! Integrações de outras máquinas do dono vistas daqui, de quem chama (C1, C1b, C2, C3b e C7). A dona atende
//! pelo `peers.json`; o token nunca sai de lá. O que viaja é o `server_id`; o apelido do `peers.json` só aparece
//! para o agente (`gmail@notebook`) e na tela.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::join_all;
use hangar_integrations::ToolSummary;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::fleet::FleetMachine;
use crate::groups::peers::{MAX_BODY, PeerClient, PeerError, json_body};
use crate::routes::AppState;

/// Prazo do cartão na dona (600 s), mais a chamada externa (60 s) e folga.
pub(crate) const CALL_DEADLINE: Duration = Duration::from_secs(12 * 60);
/// Como o retrato da frota: a lista de uma máquina lenta não segura as outras.
const SHARED_TIMEOUT: Duration = Duration::from_secs(3);
/// Falhas de rede seguidas na espera antes de dar a dona como fora do ar.
const WAIT_NETWORK_RETRIES: u32 = 3;
const WAIT_RETRY_PAUSE: Duration = Duration::from_secs(2);
/// Campos do C2 que ficam guardados aqui; o resto que a dona mande fica de fora.
const SHARED_FIELDS: [&str; 10] =
    ["id", "name", "preset", "brand", "status", "policy", "account_label", "login_group", "project_bound", "projects"];
const MAX_HIDDEN_KEY_BYTES: usize = 256;

/// Por que a dona não atendeu. Nenhuma variante leva segredo: o texto vem da rede ou da recusa da dona.
#[derive(Debug)]
pub(crate) enum RemoteError {
    /// Rede ou prazo: vale tentar de novo. Leva o motivo.
    Unreachable(String),
    /// Recusou o token, caiu noutra porta ou respondeu fora do contrato: tentar de novo não muda. Leva o motivo.
    Offline(String),
    /// Parou de responder depois de aceitar a chamada: o efeito lá é desconhecido.
    Dropped(String),
    /// Hangar de lá sem as rotas de integração entre máquinas.
    Outdated,
    /// O apelido não está no `peers.json`.
    UnknownMachine,
    /// A dona não conhece mais a chamada (reiniciou ou o resultado expirou).
    Lost,
    /// A dona recusou com um código do contrato (`integration_not_shared`, `auth_required`…).
    Refused { code: String, msg: String },
    /// A chamada não terminou dentro de `CALL_DEADLINE`.
    TimedOut,
}

impl RemoteError {
    /// A frase para o agente, começando pelo código.
    pub(crate) fn message(&self, machine: &str) -> String {
        match self {
            Self::Unreachable(reason) | Self::Offline(reason) => {
                format!("integration_owner_offline: a máquina '{machine}' não atendeu ({reason})")
            }
            Self::Dropped(reason) => format!(
                "integration_owner_offline: a máquina '{machine}' parou de responder no meio da chamada ({reason}); o efeito remoto é desconhecido, confira antes de repetir"
            ),
            Self::Outdated => format!(
                "integration_owner_outdated: a máquina '{machine}' está numa versão do Hangar sem integrações entre máquinas; atualize-a"
            ),
            Self::UnknownMachine => format!("integration_not_found: a máquina '{machine}' não está no peers.json"),
            Self::Lost => format!(
                "integration_call_lost: a máquina '{machine}' não conhece mais esta chamada (reiniciou ou o resultado expirou); confira o efeito antes de repetir"
            ),
            Self::Refused { code, msg } => format!("{code}: {msg}"),
            Self::TimedOut => format!(
                "integration_owner_timeout: a chamada na máquina '{machine}' não terminou em {} min; confira o efeito antes de repetir",
                CALL_DEADLINE.as_secs() / 60
            ),
        }
    }
}

/// Sem `CP_SERVER_ID` a dona não sabe quem pede: o repasse e o cartão dependem dele.
pub(crate) fn no_server_id() -> String {
    "integration_no_server_id: esta máquina não tem CP_SERVER_ID; defina-o para usar integrações de outras máquinas".to_owned()
}

/// A máquina dona da integração, pelo apelido (`key`) do `peers.json`.
pub(crate) struct Owner<'a> {
    pub peers: &'a PeerClient,
    pub key: &'a str,
}

impl Owner<'_> {
    /// C2: as integrações que a dona repassa a `me`. `local=1`: a dona não repassa o que ela mesma usa por repasse.
    pub(crate) async fn shared(&self, me: &str) -> Result<Vec<Value>, RemoteError> {
        let path = format!("/api/integrations/shared?for={}&local=1", encode(me));
        let answer = self.peers.call(self.key, Method::GET, &path, None).await.map_err(|e| self.fail(e))?;
        let list = answer.as_ref().and_then(|v| v.get("integrations")).and_then(Value::as_array).ok_or_else(|| self.unreadable())?;
        Ok(list.iter().filter(|item| item.get("id").and_then(Value::as_str).is_some()).map(keep_shared_fields).collect())
    }

    /// C1b: as ferramentas, conferidas na dona contra o repasse e o projeto (`paths`). Pelo caminho longo: com o
    /// cache frio a dona conecta ao serviço antes de responder, e isso passa dos 16 s do `call`.
    pub(crate) async fn tools(&self, id: &str, me: &str, paths: &[String]) -> Result<Vec<ToolSummary>, RemoteError> {
        let query = {
            let mut query = form_urlencoded::Serializer::new(String::new());
            query.append_pair("for", me);
            for path in paths {
                query.append_pair("paths", path);
            }
            query.finish()
        };
        let path = format!("/api/integrations/{}/tools?{query}", encode(id));
        let (_, raw) = self
            .peers
            .send_secret(true, self.key, Method::GET, &path, json_body(None), MAX_BODY)
            .await
            .map_err(|e| self.fail(e))?;
        #[derive(Deserialize)]
        struct Reply {
            tools: Vec<ToolSummary>,
        }
        serde_json::from_slice::<Reply>(&raw).map(|reply| reply.tools).map_err(|_| self.unreadable())
    }

    /// C1: abre a chamada na dona e devolve o `request_id`. O mesmo `call_id` nunca executa duas vezes, então
    /// uma falha de rede no envio é repetida uma vez. Se algum envio chegou a sair (a resposta é que se perdeu), a
    /// dona pode estar executando: o erro é de efeito desconhecido, não de máquina fora do ar.
    pub(crate) async fn open(&self, id: &str, body: &Value) -> Result<String, RemoteError> {
        let path = format!("/api/integrations/{}/calls", encode(id));
        let mut sent = self.peers.call_unsent(self.key, Method::POST, &path, Some(body)).await;
        let mut reached = matches!(&sent, Err((error, false)) if error.is_transport());
        if matches!(&sent, Err((error, _)) if error.is_transport()) {
            sent = self.peers.call_unsent(self.key, Method::POST, &path, Some(body)).await;
            reached |= matches!(&sent, Err((error, false)) if error.is_transport());
        }
        let answer = match sent {
            Ok(answer) => answer,
            Err((error, _)) if reached && error.is_transport() && !error.is_unreadable_answer() => {
                return Err(RemoteError::Dropped(error.text(self.key)));
            }
            Err((error, _)) => return Err(self.fail(error)),
        };
        answer
            .as_ref()
            .and_then(|v| v.get("request_id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 128)
            .map(str::to_owned)
            .ok_or_else(|| self.unreadable())
    }

    /// Uma consulta longa do `wait`: a dona segura até 25 s e responde `pending` sem novidade.
    pub(crate) async fn wait(&self, request_id: &str) -> Result<Value, RemoteError> {
        let path = format!("/api/integrations/calls/{}/wait", encode(request_id));
        let (_, raw) = self
            .peers
            .send_secret(true, self.key, Method::GET, &path, json_body(None), MAX_BODY)
            .await
            .map_err(|e| self.fail(e))?;
        let reply: Value = serde_json::from_slice(&raw).map_err(|_| self.unreadable())?;
        if reply.get("status").and_then(Value::as_str).is_none() {
            return Err(self.unreadable());
        }
        Ok(reply)
    }

    fn unreadable(&self) -> RemoteError {
        RemoteError::Offline(format!("{} respondeu fora do contrato das integrações", self.key))
    }

    fn fail(&self, error: PeerError) -> RemoteError {
        if matches!(error, PeerError::Unknown) {
            return RemoteError::UnknownMachine;
        }
        if error.missing_route() {
            return RemoteError::Outdated;
        }
        if error.is_transport() && !error.is_unreadable_answer() {
            return RemoteError::Unreachable(error.text(self.key));
        }
        let PeerError::Refused { status, detail } = error else {
            return RemoteError::Offline(error.text(self.key));
        };
        let code = detail.get("code").and_then(Value::as_str).map(str::to_owned);
        match (status, code) {
            (404, Some(code)) if code == "call_not_found" => RemoteError::Lost,
            // O roteador de integrações de uma dona sem estas rotas responde assim; a dona nova nunca, nelas.
            (404, Some(code)) if code == "not_found" => RemoteError::Outdated,
            (405, Some(code)) if code == "method_not_allowed" => RemoteError::Outdated,
            (401, _) => RemoteError::Offline(format!("{} recusou o token do peers.json", self.key)),
            (403, Some(code)) if code == "integration_owner_only" => {
                RemoteError::Offline(format!("o endereço de {} no peers.json cai na porta do convidado", self.key))
            }
            (300..=399, _) => {
                RemoteError::Offline(format!("o endereço de {} no peers.json responde com redirect (HTTP {status})", self.key))
            }
            (_, Some(code)) => {
                let msg = detail.get("msg").and_then(Value::as_str).unwrap_or(code.as_str()).to_owned();
                RemoteError::Refused { code, msg }
            }
            (_, None) => RemoteError::Offline(PeerError::Refused { status, detail }.text(self.key)),
        }
    }
}

/// Espera o fim da chamada na dona por consultas longas, até `CALL_DEADLINE`. Algumas falhas de rede seguidas são
/// toleradas: a consulta de 25 s cai de vez em quando sem a dona ter caído.
pub(crate) async fn finish(owner: &Owner<'_>, request_id: &str) -> Result<Value, RemoteError> {
    let deadline = tokio::time::Instant::now() + CALL_DEADLINE;
    let mut network_failures = 0;
    while tokio::time::Instant::now() < deadline {
        match owner.wait(request_id).await {
            Ok(reply) if matches!(reply["status"].as_str(), Some("pending" | "awaiting_approval")) => network_failures = 0,
            Ok(reply) => return Ok(reply),
            Err(RemoteError::Unreachable(_)) if network_failures < WAIT_NETWORK_RETRIES => {
                network_failures += 1;
                tokio::time::sleep(WAIT_RETRY_PAUSE).await;
            }
            Err(RemoteError::Unreachable(reason) | RemoteError::Offline(reason)) => return Err(RemoteError::Dropped(reason)),
            Err(error) => return Err(error),
        }
    }
    Err(RemoteError::TimedOut)
}

pub(super) fn encode(raw: &str) -> String {
    utf8_percent_encode(raw, NON_ALPHANUMERIC).to_string()
}

fn keep_shared_fields(item: &Value) -> Value {
    let kept = SHARED_FIELDS.iter().filter_map(|field| item.get(*field).map(|v| ((*field).to_owned(), v.clone())));
    Value::Object(kept.collect())
}

/// O que a última volta da frota viu de uma máquina, por `server_id`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Seen {
    #[serde(default)]
    last_seen: Option<String>,
    #[serde(default)]
    outdated: bool,
    #[serde(default)]
    integrations: Vec<Value>,
}

type Cache = BTreeMap<String, Entry<Seen>>;

fn cache_path(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("integrations").join("remote-cache.json")
}

/// A volta da frota já viu `server_id` responder por um apelido do `peers.json` daqui.
pub(super) fn seen_here(hangar_dir: &Path, server_id: &str) -> bool {
    read_json::<Cache>(&cache_path(hangar_dir)).is_ok_and(|cache| cache.contains_key(server_id))
}

fn hidden_path(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("integrations").join("remote-hidden.json")
}

/// Entrada de um arquivo daqui. A que não se lê (de uma versão mais nova, editada à mão) sai sozinha e fica crua,
/// para voltar ao arquivo como estava.
#[derive(Clone, Debug)]
pub(super) enum Entry<T> {
    Read(T),
    Unread { raw: Value, reason: String },
}

impl<T> Entry<T> {
    pub(super) fn read(&self) -> Option<&T> {
        match self {
            Self::Read(value) => Some(value),
            Self::Unread { .. } => None,
        }
    }
}

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for Entry<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        let reason = match serde_json::from_value(raw.clone()) {
            Ok(value) => return Ok(Self::Read(value)),
            Err(error) => error.to_string(),
        };
        if crate::warn_limit::allow(Some(&reason), "integrations_remote_entry_unreadable") {
            let id = raw.get("id").and_then(Value::as_str);
            tracing::warn!(code = "integrations_remote_entry_unreadable", id, error = %reason, "entrada ilegível fica de fora e intacta no arquivo");
        }
        Ok(Self::Unread { raw, reason })
    }
}

impl<T: Serialize> Serialize for Entry<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Read(value) => value.serialize(serializer),
            Self::Unread { raw, .. } => raw.serialize(serializer),
        }
    }
}

/// Só arquivo ausente vale vazio; o que não se leu volta com o motivo, para quem grava não apagar por cima.
pub(super) fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> std::io::Result<T> {
    let read = match hangar_core::fs::read_replaced(path) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(std::io::Error::from),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(error) => Err(error),
    };
    read.map_err(|error| {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        if crate::warn_limit::allow(Some(&file), "integrations_remote_file_unreadable") {
            tracing::warn!(code = "integrations_remote_file_unreadable", path = %path.display(), %error, "arquivo ilegível; fica como está até ser corrigido");
        }
        std::io::Error::other(format!("não leu {file}: {error}"))
    })
}

pub(super) fn write_json(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    hangar_core::fs::atomic_write(path, &bytes)
}

/// O C2 que cada máquina do `peers.json` (`keys`) respondeu nesta volta da frota.
pub(crate) type Shared = Vec<(String, Result<Vec<Value>, RemoteError>)>;

/// Busca o C2 de todas as máquinas de uma vez, em paralelo com a sonda da frota: teto de `SHARED_TIMEOUT` no total.
pub(crate) async fn fetch_shared(st: &AppState, keys: &[String]) -> Shared {
    let me = st.current_server_id();
    if me.is_empty() {
        return Vec::new();
    }
    join_all(keys.iter().map(|key| {
        let owner = Owner { peers: &st.peers, key };
        let me = me.as_str();
        async move {
            let answer = tokio::time::timeout(SHARED_TIMEOUT, owner.shared(me)).await;
            let answer = answer.unwrap_or_else(|_| Err(RemoteError::Unreachable(format!("sem resposta em {} s", SHARED_TIMEOUT.as_secs()))));
            (key.clone(), answer)
        }
    }))
    .await
}

/// Grava o que `fetch_shared` trouxe, por `server_id`, com a hora em que a máquina respondeu. Máquina que não
/// respondeu o C2 guarda o que já se sabia dela.
pub(crate) fn record(hangar_dir: &Path, machines: &[FleetMachine], fetched: Shared) {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let path = cache_path(hangar_dir);
    let _guard = DISK.lock().unwrap_or_else(PoisonError::into_inner);
    let Ok(mut cache) = read_json::<Cache>(&path) else {
        return;
    };
    for (key, result) in fetched {
        let Some(server_id) = machines.iter().find(|m| !m.this_machine && m.id == key).and_then(|m| m.server_id.clone()) else {
            continue;
        };
        let seen = match result {
            Ok(integrations) => Seen { last_seen: Some(now.clone()), outdated: false, integrations },
            Err(RemoteError::Outdated) => Seen { last_seen: Some(now.clone()), outdated: true, integrations: Vec::new() },
            Err(error) => {
                tracing::debug!(code = "integrations_remote_shared_failed", machine = %server_id, ?error, "lista compartilhada não veio");
                continue;
            }
        };
        cache.insert(server_id, Entry::Read(seen));
    }
    if let Err(error) = write_json(&path, &cache) {
        tracing::warn!(code = "integrations_remote_cache_write_failed", %error, "não gravou a lista das outras máquinas");
    }
}

/// Uma gravação por vez nos dois arquivos daqui.
static DISK: Mutex<()> = Mutex::new(());

/// Uma máquina do dono com o que ela repassa a esta (C7), do disco quando ela está desligada.
pub(crate) struct RemoteMachine {
    pub server_id: String,
    /// Apelido no `peers.json`.
    pub name: String,
    pub online: bool,
    pub last_seen: Option<String>,
    pub outdated: bool,
    pub integrations: Vec<Value>,
}

/// As outras máquinas do último retrato da frota (sem rede), com o que a última volta viu de cada uma. A integração
/// do mesmo grupo de login de uma que já existe aqui fica de fora: é a mesma conta, e a daqui atende. Duas donas do
/// mesmo login aparecem uma vez só: a ligada, e no empate a de menor `server_id`.
pub(crate) async fn machines(st: &AppState) -> Vec<RemoteMachine> {
    let others = super::sync::others(st).await;
    let cache: Cache = read_json(&cache_path(&st.hangar_dir)).unwrap_or_default();
    let here: BTreeSet<String> =
        st.integrations.registry.list().unwrap_or_default().into_iter().filter_map(|config| config.login_group).collect();
    let copied_here = |item: &Value| item["login_group"].as_str().is_some_and(|group| here.contains(group));
    let mut machines: Vec<RemoteMachine> = others
        .into_iter()
        .filter_map(|m| {
            let server_id = m.server_id?;
            let seen = cache.get(&server_id).and_then(Entry::read).cloned().unwrap_or_default();
            Some(RemoteMachine {
                server_id,
                name: m.id,
                online: m.online,
                last_seen: seen.last_seen,
                outdated: seen.outdated,
                integrations: seen.integrations.into_iter().filter(|item| !copied_here(item)).collect(),
            })
        })
        .collect();
    let mut owner: BTreeMap<String, (bool, String)> = BTreeMap::new();
    for machine in &machines {
        for group in machine.integrations.iter().filter_map(|item| item["login_group"].as_str()) {
            let candidate = (!machine.online, machine.server_id.clone());
            let best = owner.entry(group.to_owned()).or_insert_with(|| candidate.clone());
            if candidate < *best {
                *best = candidate;
            }
        }
    }
    for machine in &mut machines {
        let server_id = machine.server_id.clone();
        machine.integrations.retain(|item| {
            item["login_group"].as_str().is_none_or(|group| owner.get(group).is_none_or(|(_, best)| *best == server_id))
        });
    }
    machines
}

#[derive(Default, Deserialize, Serialize)]
struct Hidden {
    #[serde(default)]
    remote_hidden: Vec<Entry<String>>,
}

impl Hidden {
    fn keys(&self) -> BTreeSet<String> {
        self.remote_hidden.iter().filter_map(Entry::read).cloned().collect()
    }
}

fn hidden_key(id: &str, server_id: &str) -> String {
    format!("{id}@{server_id}")
}

/// C3b: `<id>@<server_id>` que esta máquina usa daqui mesmo, escondidas da lista do MCP e da linha dos agentes.
/// `Err` = não se sabe quais: quem chama não libera nenhuma.
fn hidden(hangar_dir: &Path) -> Result<BTreeSet<String>, String> {
    read_json::<Hidden>(&hidden_path(hangar_dir)).map(|file| file.keys()).map_err(|error| hidden_unreadable(&error))
}

fn hidden_unreadable(error: &std::io::Error) -> String {
    format!(
        "integration_hidden_unreadable: não deu para ler quais integrações de outras máquinas estão com \"Usar daqui\" desligado ({error}); nenhuma delas é usada até o arquivo ser corrigido"
    )
}

/// C3b na chamada: com "Usar daqui" desligado, a integração de `machine` (apelido) não é chamada daqui. Máquina que
/// a frota ainda não identificou passa: a dona confere o resto.
pub(crate) async fn ensure_usable_here(st: &AppState, id: &str, machine: &str) -> Result<(), String> {
    let hidden = hidden(&st.hangar_dir)?;
    if hidden.is_empty() {
        return Ok(());
    }
    let others = super::sync::others(st).await;
    let Some(server_id) = others.iter().find(|m| m.id == machine).and_then(|m| m.server_id.as_deref()) else {
        return Ok(());
    };
    if hidden.contains(&hidden_key(id, server_id)) {
        return Err(format!(
            "integration_hidden_here: a integração '{id}@{machine}' está com \"Usar daqui\" desligado nesta máquina; ligue-o em Integrações para chamá-la"
        ));
    }
    Ok(())
}

/// Liga ou desliga "Usar daqui" para `key` (`<id>@<server_id>`); `None` = chave inválida.
pub(crate) fn set_hidden(hangar_dir: &Path, key: &str, hide: bool) -> Option<std::io::Result<BTreeSet<String>>> {
    let valid = key.len() <= MAX_HIDDEN_KEY_BYTES
        && !key.contains('\0')
        && key.rsplit_once('@').is_some_and(|(id, machine)| !id.trim().is_empty() && !machine.trim().is_empty());
    if !valid {
        return None;
    }
    let _guard = DISK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut file = match read_json::<Hidden>(&hidden_path(hangar_dir)) {
        Ok(file) => file,
        Err(error) => return Some(Err(error)),
    };
    file.remote_hidden.retain(|entry| entry.read().is_none_or(|saved| saved != key));
    if hide {
        file.remote_hidden.push(Entry::Read(key.to_owned()));
    }
    Some(write_json(&hidden_path(hangar_dir), &file).map(|()| file.keys()))
}

/// C7: as outras máquinas para os apps, cada integração com `hidden_here`. Sem ler as escondidas, todas vêm como
/// desligadas, que é o que vale nas chamadas; ligar uma na tela responde o motivo.
pub(crate) async fn view(st: &AppState) -> Value {
    let hidden = hidden(&st.hangar_dir).ok();
    let machines = machines(st).await.into_iter().map(|m| {
        let integrations: Vec<Value> = m
            .integrations
            .into_iter()
            .map(|mut item| {
                let key = hidden_key(item["id"].as_str().unwrap_or_default(), &m.server_id);
                item["hidden_here"] = json!(hidden.as_ref().is_none_or(|hidden| hidden.contains(&key)));
                item
            })
            .collect();
        json!({
            "server_id": m.server_id,
            "name": m.name,
            "online": m.online,
            "last_seen": m.last_seen,
            "outdated": m.outdated,
            "integrations": integrations,
        })
    });
    Value::Array(machines.collect())
}

/// As remotas que o agente vê (`<id>@<apelido>`): sem as escondidas aqui e sem as desligadas na dona. Dona fora
/// do ar aparece como `offline`; sem ler as escondidas, todas aparecem com erro e o motivo.
pub(crate) async fn agent_entries(st: &AppState) -> Vec<Value> {
    let (hidden, unread) = match hidden(&st.hangar_dir) {
        Ok(hidden) => (hidden, None),
        Err(reason) => (BTreeSet::new(), Some(reason)),
    };
    let mut out = Vec::new();
    for machine in machines(st).await {
        for item in machine.integrations {
            let id = item["id"].as_str().unwrap_or_default();
            if hidden.contains(&hidden_key(id, &machine.server_id)) || item["status"] == "disabled" {
                continue;
            }
            let status = match (&unread, machine.online) {
                (Some(_), _) => json!("error"),
                (None, true) => item["status"].clone(),
                (None, false) => json!("offline"),
            };
            let mut entry = json!({
                "id": format!("{id}@{}", agent_alias(&machine.name)),
                "name": item["name"],
                "status": status,
                "policy": item["policy"],
                "where": machine.name,
                "project_bound": item["project_bound"].as_bool().unwrap_or(false),
                "projects": item["projects"],
            });
            if let Some(reason) = &unread {
                entry["last_error"] = json!(reason);
            }
            out.push(entry);
        }
    }
    out
}

/// O apelido como entra no id do agente: o hook descarta id fora de `[A-Za-z0-9._@-]`, e `@` separa a máquina.
fn agent_alias(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' }).collect()
}

/// A chave do `peers.json` de `machine`, vinda de um id do agente: o apelido como está, ou o que tem esse
/// `agent_alias`. Nenhum casa: segue como veio, e a recusa da frota diz o motivo.
// ponytail: dois apelidos que dão o mesmo alias ficam com o primeiro; renomear um deles resolve.
pub(crate) async fn peer_key(st: &AppState, machine: &str) -> String {
    let others = super::sync::others(st).await;
    if others.iter().any(|m| m.id == machine) {
        return machine.to_owned();
    }
    others.into_iter().map(|m| m.id).find(|key| agent_alias(key) == machine).unwrap_or_else(|| machine.to_owned())
}

/// `gmail@notebook` → `("gmail", "notebook")`. Id de integração não tem `@`.
pub(crate) fn split_remote(integration: &str) -> Option<(&str, &str)> {
    integration.rsplit_once('@').filter(|(id, machine)| !id.is_empty() && !machine.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_id_splits_on_the_last_at_and_rejects_empty_sides() {
        assert_eq!(split_remote("gmail@notebook"), Some(("gmail", "notebook")));
        assert_eq!(split_remote("gmail"), None);
        assert_eq!(split_remote("@notebook"), None);
        assert_eq!(split_remote("gmail@"), None);
    }

    #[test]
    fn only_a_missing_file_counts_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = hidden_path(dir.path());
        assert!(hidden(dir.path()).unwrap().is_empty());
        // Uma pasta no lugar do arquivo: existe e não se lê.
        std::fs::create_dir_all(&path).unwrap();
        assert!(hidden(dir.path()).unwrap_err().starts_with("integration_hidden_unreadable"));
        assert!(set_hidden(dir.path(), "gmail@dona", true).unwrap().is_err());

        std::fs::remove_dir(&path).unwrap();
        assert_eq!(set_hidden(dir.path(), "gmail@dona", true).unwrap().unwrap(), BTreeSet::from(["gmail@dona".to_owned()]));
        std::fs::write(&path, "{torto").unwrap();
        assert!(set_hidden(dir.path(), "docs@dona", true).unwrap().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{torto");
    }

    #[test]
    fn an_unreadable_hidden_entry_stays_in_the_file_and_the_others_count() {
        let dir = tempfile::tempdir().unwrap();
        let path = hidden_path(dir.path());
        let odd = json!({"key": "docs@dona", "until": 12});
        write_json(&path, &json!({"remote_hidden": [odd, "gmail@dona"]})).unwrap();

        assert_eq!(hidden(dir.path()).unwrap(), BTreeSet::from(["gmail@dona".to_owned()]));
        set_hidden(dir.path(), "gmail@dona", false).unwrap().unwrap();
        set_hidden(dir.path(), "mail@dona", true).unwrap().unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["remote_hidden"], json!([odd, "mail@dona"]));
    }

    #[test]
    fn an_unreadable_machine_in_the_cache_survives_the_round() {
        let dir = tempfile::tempdir().unwrap();
        let path = cache_path(dir.path());
        let odd = json!({"integrations": "formato novo"});
        write_json(&path, &json!({"nova": odd, "dona": {"last_seen": "2026-01-01T00:00:00Z", "integrations": [{"id": "gmail"}]}})).unwrap();

        record(dir.path(), &[], Vec::new());
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((&saved["nova"], &saved["dona"]["integrations"][0]["id"]), (&odd, &json!("gmail")));
        assert!(seen_here(dir.path(), "nova") && seen_here(dir.path(), "dona"));
    }

    #[test]
    fn agent_alias_keeps_the_hook_charset() {
        assert_eq!(agent_alias("note-1.casa_2"), "note-1.casa_2");
        assert_eq!(agent_alias("Note Ção@x"), "Note---o-x");
    }
}
