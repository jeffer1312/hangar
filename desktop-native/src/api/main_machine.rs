//! A máquina principal vista do app: quando perguntar, gravar a escolha em todas e juntar o que cada uma responde.
//! A mesma regra do `packages/core/src/mainMachine.ts`, presa aos mesmos casos (`mainMachine.fixtures.json`).
use std::collections::{BTreeMap, HashMap};

use futures::future::join_all;
use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use url::{Host, Url};

use super::{Api, Failure, route_missing};
use crate::{app::{ServerEntry, and_list}, i18n::{tr, tr_shared, tr_web}};

/// `main` e `apart` são identificadores de máquina. Entre duas escolhas vale a de maior `stamp`, e no empate a de maior `origin`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Choice {
    pub main: String,
    #[serde(default)]
    pub apart: Vec<String>,
    pub stamp: i64,
    #[serde(default)]
    pub origin: String,
}

impl Choice {
    fn newer(&self, other: &Choice) -> bool { (self.stamp, self.origin.as_str()) > (other.stamp, other.origin.as_str()) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepState { Sending, Done, Failed, #[default] #[serde(other)] Waiting }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct Steps { pub settings: StepState, pub keys: StepState, pub rules: StepState }

impl Steps {
    fn all(state: StepState) -> Self { Self { settings: state, keys: state, rules: state } }
    fn has(self, state: StepState) -> bool { [self.settings, self.keys, self.rules].contains(&state) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind { OnlyHere, OnlyMain, Changed, GoneHere, GoneMain }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Keep { Here, Main, Delete }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SyncState { Sending, Done, Failed }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct FailureRow { pub(super) entry: String, #[serde(default)] name: Option<String>, code: String, #[serde(default)] detail: Option<String> }
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct ConflictRow { entry: String, #[serde(default)] name: Option<String>, at: i64, #[serde(default)] backup: String,
    /// `both`, `first`, `release` ou `delete`; o servidor antigo não diz.
    #[serde(default)] reason: Option<String>,
    /// Voltou depois de apagado; `source` é quem o traz, quando a máquina descobriu.
    #[serde(default)] returned: bool, #[serde(default)] source: Option<String> }
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct DifferenceRow { pub(super) entry: String, #[serde(default)] pub(super) name: Option<String>, pub(super) kind: Kind, #[serde(default)] can_delete: bool,
    /// Igual em duas máquinas: o mesmo conteúdo. `None`: não existe nela, ou o servidor não disse.
    #[serde(default)] pub(super) version: Option<String>,
    /// A da principal nesta comparação; `None`: ela não tem.
    #[serde(default)] pub(super) main_version: Option<String>,
    /// O que ela faz; ausente quando a máquina não sabe dizer.
    #[serde(default)] pub(super) about: Option<String> }
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct SyncRow { #[serde(default)] id: String, pub(super) entry: String, pub(super) state: SyncState, #[serde(default)] pub(super) code: Option<String>,
    #[serde(default)] pub(super) detail: Option<String> }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BatchState { Applied, Undoing, Undone, Partial }

/// O que esta máquina fez numa confirmação da pessoa.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct BatchRow { id: String, at: i64, state: BatchState, #[serde(default, deserialize_with = "rows")] failures: Vec<FailureRow> }

/// O corpo de `GET /api/main-machine`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct View {
    machine: String,
    #[serde(default)]
    choice: Option<Choice>,
    /// Esta máquina é a principal ou tem a ligação com ela.
    #[serde(default)]
    main_known: bool,
    #[serde(default)]
    steps: Steps,
    #[serde(default)]
    pub(super) error: Option<String>,
    #[serde(default, deserialize_with = "rows")]
    pub(super) failures: Vec<FailureRow>,
    #[serde(default, deserialize_with = "rows")]
    conflicts: Vec<ConflictRow>,
    #[serde(default, deserialize_with = "rows")]
    pub(super) differences: Vec<DifferenceRow>,
    #[serde(default, deserialize_with = "rows")]
    pub(super) syncs: Vec<SyncRow>,
    /// Já comparou desde que o servidor subiu: antes disso, lista vazia não prova nada. O servidor antigo não diz.
    #[serde(default = "yes")]
    pub(super) compared: bool,
    /// O servidor antigo não diz: não sabe desfazer.
    #[serde(default)]
    pub(super) can_undo: bool,
    /// Ela traz da principal só para si.
    #[serde(default)]
    pub(super) sends: bool,
    /// As entradas em "Deixar como está": não são diferença, e também não estão iguais.
    #[serde(default, deserialize_with = "rows")]
    pub(super) kept: Vec<String>,
    /// Do mais novo ao mais velho.
    #[serde(default, deserialize_with = "rows")]
    batches: Vec<BatchRow>,
}

fn yes() -> bool { true }

/// As linhas que esta versão entende: a de um servidor mais novo não derruba a leitura.
fn rows<'de, D: Deserializer<'de>, T: DeserializeOwned>(input: D) -> Result<Vec<T>, D::Error> {
    Ok(Vec::<Value>::deserialize(input)?.into_iter().filter_map(|row| serde_json::from_value(row).ok()).collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Read { Ok(Box<View>), Offline, Refused, Outdated, Failed(String) }

impl Read {
    pub(super) fn view(&self) -> Option<&View> { if let Read::Ok(view) = self { Some(view) } else { None } }
}

/// Pelo `ServerEntry::id`; sem a chave, ainda está lendo.
pub(crate) type Reads = HashMap<String, Read>;

// ---- Motivos ----

fn code_key(code: &str) -> Option<&'static str> {
    Some(match code {
        "main_machine_no_identifier" => "main_machine_err_no_identifier",
        "main_machine_not_linked" => "main_machine_err_not_linked",
        "main_machine_outdated" => "main_machine_err_main_outdated",
        "main_machine_token_refused" => "main_machine_err_token",
        "main_machine_main_offline" => "main_machine_err_main_offline",
        "main_machine_main_unreachable" => "main_machine_err_main_unreachable",
        "main_machine_main_unknown" => "main_machine_err_main_unknown",
        "main_machine_not_main" | "main_machine_apart" => "main_machine_err_settling",
        "main_machine_unavailable" => "main_machine_err_unavailable",
        "main_machine_invalid" => "main_machine_err_invalid",
        "config_sync_busy" => "main_machine_err_busy",
        "main_machine_failed" | "main_machine_not_automatic" | "config_sync_failed" | "config_sync_item_failed" | "config_sync_item_missing"
            | "config_sync_invalid_bundle" | "config_sync_runtime_failed" | "config_sync_account_failed" | "config_sync_unavailable"
            | "config_sync_after_failed" => "main_machine_err_failed",
        "main_machine_no_difference" => "main_machine_err_same",
        "main_machine_batch_undone" => "main_machine_decide_already_undone",
        "main_machine_undo_expired" => "main_machine_decide_undo_expired",
        "main_machine_older_version" | "config_sync_version" | "config_sync_pref_unknown" | "config_sync_unknown_item"
            | "config_sync_entry_unsupported" | "config_sync_hangar_outdated" => "main_machine_err_older",
        "config_sync_unreadable" | "config_sync_invalid_json" | "config_sync_invalid_toml" => "main_machine_err_unreadable",
        "config_sync_broken_link" | "config_sync_link_cycle" | "config_sync_link_target_missing" => "main_machine_err_link",
        "config_sync_pref_rejected" | "config_sync_invalid_entry" | "config_sync_runtime_invalid" | "config_sync_unsupported_value" => "main_machine_err_rejected",
        "config_sync_key_missing" => "main_machine_err_key_missing",
        "config_sync_local_address" | "config_sync_local_only" => "main_machine_err_local",
        "config_sync_changed" | "config_sync_item_changed" | "config_sync_entry_missing" => "main_machine_err_changed",
        "config_sync_io" | "config_sync_rollback_failed" => "main_machine_err_write",
        "config_sync_bundle_too_big" => "main_machine_err_too_big",
        "config_sync_plugin_failed" => "main_machine_err_plugin",
        "config_sync_marketplace_failed" | "config_sync_marketplace_unknown" => "main_machine_err_marketplace",
        "config_sync_marketplace_login" => "main_machine_err_git_login",
        "config_sync_marketplace_key" => "main_machine_err_git_key",
        "main_machine_git_login_missing" => "main_machine_err_git_missing",
        "main_machine_git_login_temporary" => "main_machine_err_git_temporary",
        "main_machine_git_login_not_kept" => "main_machine_err_git_not_kept",
        "main_machine_git_login_unavailable" => "main_machine_err_git_unavailable",
        "config_sync_missing_program" => "main_machine_err_program",
        "config_sync_hangar_skill_kept" => "main_machine_err_kept",
        "config_sync_script_differs" => "main_machine_err_script",
        "config_sync_claude_outdated" => "main_machine_err_claude_old",
        _ => return None,
    })
}

pub(super) fn text(key: &str) -> String { tr_shared(key, &[]) }

/// O que houve e o que fazer. Código que o app não conhece leva a frase geral, nunca o código cru.
fn code_text(code: &str) -> String { text(code_key(code).unwrap_or("main_machine_err_failed")) }

fn undo_text(code: &str) -> String {
    if code == "config_sync_item_changed" { text("main_machine_decide_undo_changed") } else { tap_text(code) }
}

/// `code_text` para o que a pessoa mandou enviar: o servidor não repete o toque, e a frase não pode prometer isso.
pub(super) fn tap_text(code: &str) -> String {
    text(match code_key(code).unwrap_or("main_machine_err_failed") {
        "main_machine_err_failed" => "main_machine_tap_failed",
        "main_machine_err_changed" => "main_machine_tap_changed",
        "main_machine_err_busy" => "main_machine_tap_busy",
        "main_machine_err_main_offline" => "main_machine_tap_main_offline",
        "main_machine_err_settling" => "main_machine_tap_settling",
        other => other,
    })
}

/// O 502 a 504 sem código que o app conheça é de quem está no caminho: a máquina não respondeu.
fn lost(error: &Failure) -> bool {
    match error.status {
        None => matches!(error.detail.as_str(), "network_error" | "delivery_uncertain"),
        Some(status) => (502..=504).contains(&status) && error.code.as_deref().and_then(code_key).is_none(),
    }
}

fn reason_of(error: &Failure) -> String { reason_with(error, code_text) }

/// O motivo de um toque recusado, em frase.
pub(super) fn request_error(error: &Failure) -> String { reason_with(error, tap_text) }

fn reason_with(error: &Failure, code_text: fn(&str) -> String) -> String {
    if let Some(code) = error.code.as_deref().filter(|code| code_key(code).is_some()) { return code_text(code); }
    if matches!(error.status, Some(401 | 403)) { return text("main_machine_refused"); }
    if route_missing(error) { return text("main_machine_outdated"); }
    if lost(error) { return text("main_machine_err_no_answer"); }
    tr(&error.detail)
}

fn failed_read(error: &Failure) -> Read {
    if matches!(error.status, Some(401 | 403)) { return Read::Refused; }
    if route_missing(error) { return Read::Outdated; }
    if lost(error) { return Read::Offline; }
    Read::Failed(reason_of(error))
}

// ---- Leitura ----

/// A primeira conexão por um relay da Tailscale passa dos prazos curtos.
pub(super) const READ_SECS: u64 = 15;
const WRITE_SECS: u64 = 20;

fn parse(value: Value) -> Result<View, Failure> { serde_json::from_value(value).map_err(|_| Failure::local("invalid_response")) }

pub(super) fn api_of(entry: &ServerEntry) -> Result<Api, Failure> { Api::new(&entry.address, &entry.token) }

pub(super) async fn ask(entry: &ServerEntry, method: Method, path: &[&str], body: Value) -> Result<Value, Failure> {
    api_of(entry)?.server_send(method, &[&["main-machine"][..], path].concat(), Some(body), WRITE_SECS).await
}

/// Nunca é erro: a falha é o estado da máquina.
pub(crate) async fn read_one(entry: &ServerEntry) -> Read {
    let read = async { parse(api_of(entry)?.server_read(&["main-machine"], &[], READ_SECS).await?) };
    match read.await { Ok(view) => Read::Ok(Box::new(view)), Err(error) => failed_read(&error) }
}

/// Todas as máquinas da pessoa, ao mesmo tempo.
pub(crate) async fn read_all(servers: &[ServerEntry]) -> Reads {
    let (mut ids, mut jobs) = (Vec::new(), Vec::new());
    for entry in servers.iter().filter(|entry| listed(entry)) {
        ids.push(entry.id.clone());
        jobs.push(read_one(entry));
    }
    ids.into_iter().zip(join_all(jobs).await).collect()
}

fn own(entry: &ServerEntry) -> bool { !entry.invite && !entry.ephemeral }
pub(crate) fn listed(entry: &ServerEntry) -> bool { own(entry) && !entry.disabled }

fn known_id(entry: &ServerEntry) -> &str {
    let lan = entry.lan.as_ref().map(|lan| lan.id.as_str());
    let connect = entry.connect.as_ref().map(|connect| connect.id.as_str());
    [lan, connect].into_iter().flatten().find(|id| !id.is_empty()).unwrap_or_default()
}

#[derive(Clone, Copy)]
struct Machine<'a> { entry: &'a ServerEntry, id: &'a str, read: Option<&'a Read>, view: Option<&'a View> }

/// Uma por máquina: dois endereços da mesma viram um, de preferência o que respondeu.
fn machines_of<'a>(servers: &'a [ServerEntry], reads: &'a Reads) -> Vec<Machine<'a>> {
    let mut machines: Vec<Machine> = Vec::new();
    for entry in servers.iter().filter(|entry| listed(entry)) {
        let read = reads.get(&entry.id);
        let view = read.and_then(Read::view);
        let machine = Machine { entry, id: view.map_or_else(|| known_id(entry), |view| view.machine.as_str()), read, view };
        match machines.iter().position(|other| !other.id.is_empty() && other.id == machine.id) {
            Some(at) if view.is_some() && machines[at].view.is_none() => machines[at] = machine,
            Some(_) => {}
            None => machines.push(machine),
        }
    }
    machines
}

/// A escolha em vigor. A que aponta para uma máquina que ninguém conhece vale como nenhuma. `remembered` é a última que este app viu
/// (`choice_to_remember`): só com quem não a recebeu no ar, é ela que evita perguntar de novo.
pub(crate) fn current_choice<'a>(servers: &'a [ServerEntry], reads: &'a Reads, remembered: Option<&'a Choice>) -> Option<&'a Choice> {
    let views: Vec<&View> = machines_of(servers, reads).into_iter().filter_map(|machine| machine.view).collect();
    let newest = views.iter().filter_map(|view| view.choice.as_ref()).reduce(|best, choice| if choice.newer(best) { choice } else { best });
    let id_of = |entry: &'a ServerEntry| reads.get(&entry.id).and_then(Read::view).map_or_else(|| known_id(entry), |view| view.machine.as_str());
    // Só com a separada no ar, ela pode não ter a ligação: o app ainda reconhece a principal desligada pelo nome.
    let known = |choice: &Choice| !choice.main.is_empty() && (servers.iter().any(|entry| own(entry) && id_of(entry) == choice.main)
        || views.iter().any(|view| view.main_known && view.choice.as_ref().is_some_and(|theirs| theirs.main == choice.main)));
    remembered.filter(|choice| newest.is_none_or(|newest| choice.newer(newest)) && known(choice)).or_else(|| newest.filter(|choice| known(choice)))
}

/// O que guardar em disco a cada leitura e gravação, para passar como `remembered`. Sem escolha à vista, a guardada fica: a que
/// deixou de valer já não conta em `current_choice`.
pub(crate) fn choice_to_remember(servers: &[ServerEntry], reads: &Reads, remembered: Option<&Choice>) -> Option<Choice> {
    current_choice(servers, reads, remembered).or(remembered).cloned()
}

/// A máquina por onde os apps de fora entram: sempre a principal, e não a que está ativa na tela.
#[derive(Clone, Copy)]
pub(crate) enum MainHost<'a> {
    /// Falta uma máquina responder, e é ela que pode ser a principal ou saber qual é.
    Reading,
    Choose,
    /// A principal não está neste app.
    Missing,
    Off(&'a ServerEntry),
    Ready(&'a ServerEntry),
}

/// Com uma máquina só é ela, sem escolha nenhuma.
pub(crate) fn main_host<'a>(servers: &'a [ServerEntry], reads: &'a Reads, remembered: Option<&'a Choice>) -> MainHost<'a> {
    let machines = machines_of(servers, reads);
    let choice = current_choice(servers, reads, remembered);
    let host = match (machines.as_slice(), choice) {
        ([only], _) => Some(only),
        (all, Some(choice)) => all.iter().find(|machine| machine.id == choice.main),
        _ => None,
    };
    if let Some(host) = host { return if matches!(host.read, Some(Read::Offline)) { MainHost::Off(host.entry) } else { MainHost::Ready(host.entry) }; }
    if machines.iter().any(|machine| machine.read.is_none()) { return MainHost::Reading; }
    if choice.is_some() { MainHost::Missing } else { MainHost::Choose }
}

/// Quantas máquinas a pessoa tem neste app, sem contar duas vezes a de dois endereços.
pub(crate) fn machine_count(servers: &[ServerEntry], reads: &Reads) -> usize { machines_of(servers, reads).len() }

/// As outras máquinas da pessoa. `None` enquanto alguma não respondeu; a sem identificador fica de fora, porque pode ser outro
/// endereço da própria `host`.
pub(crate) fn other_machines(servers: &[ServerEntry], reads: &Reads, host: &ServerEntry) -> Option<Vec<ServerEntry>> {
    let machines = machines_of(servers, reads);
    (machines.len() < 2 || machines.iter().all(|machine| machine.read.is_some())).then(|| machines.iter()
        .filter(|machine| machine.entry.id != host.id && !machine.id.is_empty()).map(|machine| machine.entry.clone()).collect())
}

// ---- Quando perguntar ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status { Reading, On, Offline, Refused, Outdated, Unnamed, Failed }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GateMachine {
    /// `ServerEntry::id`; é o que `choose_main` recebe.
    pub server: String,
    pub name: String,
    pub status: Status,
    /// A frase embaixo do nome.
    pub text: String,
    /// Dá para deixá-la separada: o app sabe o identificador dela.
    pub separable: bool,
}

impl GateMachine {
    pub(crate) fn choosable(&self) -> bool { self.status == Status::On }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Gate { pub ask: bool, pub machines: Vec<GateMachine> }

fn gate_machine(machine: Machine) -> GateMachine {
    let (status, line) = match machine.read {
        None => (Status::Reading, text("main_machine_reading")),
        Some(Read::Ok(view)) if view.machine.is_empty() => (Status::Unnamed, text("main_machine_unnamed")),
        Some(Read::Ok(_)) => (Status::On, text("main_machine_on")),
        Some(Read::Offline) => (Status::Offline, text("main_machine_later")),
        Some(Read::Refused) => (Status::Refused, text("main_machine_refused")),
        Some(Read::Outdated) => (Status::Outdated, text("main_machine_outdated")),
        Some(Read::Failed(reason)) => (Status::Failed, reason.clone()),
    };
    GateMachine { server: machine.entry.id.clone(), name: machine.entry.label.clone(), status, text: line, separable: !machine.id.is_empty() }
}

/// A pergunta obrigatória: só com todas já lidas, para não perguntar o que uma delas ia responder. A desligada sem identificador não
/// conta: pode ser outro endereço de uma que respondeu.
pub(crate) fn gate(servers: &[ServerEntry], reads: &Reads, remembered: Option<&Choice>) -> Gate {
    let machines: Vec<GateMachine> = machines_of(servers, reads).into_iter().map(gate_machine).collect();
    let ask = machines.iter().filter(|machine| machine.status != Status::Offline || machine.separable).count() > 1
        && machines.iter().all(|machine| machine.status != Status::Reading)
        && machines.iter().any(GateMachine::choosable) && current_choice(servers, reads, remembered).is_none();
    Gate { ask, machines }
}

// ---- Gravar ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MachineFailure {
    pub server: String,
    pub name: String,
    pub reason: String,
    /// Para mostrar embaixo do motivo: o que o programa respondeu; vazio quando não respondeu.
    pub detail: String,
}

impl MachineFailure {
    fn new(entry: &ServerEntry, reason: String) -> Self { Self { server: entry.id.clone(), name: entry.label.clone(), reason, detail: String::new() } }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// `None`: a principal não gravou, e nada mudou em nenhuma.
    pub choice: Option<Choice>,
    /// As leituras que chegaram, com o que cada máquina respondeu ao gravar.
    pub reads: Reads,
    /// Estavam no ar e não gravaram ou não se ligaram: "Tentar de novo" repete tudo sem estrago.
    pub failed: Vec<MachineFailure>,
}

pub(crate) fn loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => true,
    }
}

/// A senha do dono, se este app a tem. A máquina salva pelo Connect só tem a credencial deste aparelho: gravada no
/// `peers.json` de outra máquina, viraria credencial dela.
fn owner_secret(entry: &ServerEntry) -> Option<&str> {
    let host = Url::parse(entry.address.trim()).ok()?.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    (!host.ends_with(".hangar.dev.br") && !entry.token.trim().is_empty()).then(|| entry.token.trim())
}

/// O endereço por onde as outras máquinas chegam a `entry`: o salvo, ou um que ela mediu quando o salvo é só dela.
async fn owner_address(entry: &ServerEntry) -> Result<String, String> {
    let missing = || text("mobile_machines_no_reachable_address");
    let base = Url::parse(entry.address.trim()).map_err(|_| missing())?;
    let clean = |url: &str| url.trim().trim_end_matches('/').to_owned();
    if !loopback(&base) { return Ok(clean(&entry.address)); }
    let reach = match api_of(entry) { Ok(api) => api.server_read(&["alcance"], &[], 30).await, Err(error) => Err(error) };
    let reach = reach.map_err(|error| reason_of(&error))?;
    let reachable = |address: &&Value| address["estado"] == "ok" && address["tipo"] != "nesta_maquina"
        && address["url"].as_str().and_then(|url| Url::parse(url).ok()).is_some_and(|url| !loopback(&url) && (url.port().is_none() || url.port() == base.port()));
    reach["enderecos"].as_array().into_iter().flatten().filter(reachable)
        .min_by_key(|address| address["tempo_ms"].as_f64().map_or(u64::MAX, |ms| ms as u64))
        .and_then(|address| address["url"].as_str()).map(clean).ok_or_else(missing)
}

/// Os ids que `entry` já tem no `/api/peers`.
async fn peer_ids(entry: &ServerEntry) -> Result<Vec<String>, Failure> {
    let list = api_of(entry)?.server_read(&["peers"], &[], READ_SECS).await?;
    let rows = list.as_array().ok_or_else(|| Failure::local("invalid_response"))?;
    Ok(rows.iter().filter_map(|row| row["id"].as_str()).map(str::to_owned).collect())
}

/// Grava em `entry` o endereço e a senha de `other`, que se apresenta como `id`. `auto`: ninguém pediu, e quem a pessoa tirou de
/// `entry` continua fora, sem ser falha.
async fn register(entry: &ServerEntry, id: &str, other: &ServerEntry, secret: &str, auto: bool) -> Result<(), String> {
    let mut body = json!({"id": id, "base_url": owner_address(other).await?, "token": secret});
    if auto { body["auto"] = json!(true); }
    let api = api_of(entry).map_err(|error| reason_of(&error))?;
    match api.server_send(Method::POST, &["peers"], Some(body), READ_SECS).await {
        Err(error) if !(auto && error.code.as_deref() == Some("peers_removed")) => Err(reason_of(&error)),
        _ => Ok(()),
    }
}

/// Liga `machine` à principal onde falta. A ligação que já existe não se regrava: trocar o endereço dela derruba a rota do
/// Connect. Sem a senha da principal neste app nada é gravado, e a máquina aparece como "Falta ligar".
async fn link(main: &ServerEntry, choice: &Choice, machine: Machine<'_>, main_peers: Option<&[String]>, auto: bool) -> Result<(), String> {
    let known = machine.view.is_some_and(|view| view.main_known && view.choice.as_ref().is_some_and(|theirs| theirs.main == choice.main));
    let linked = known || peer_ids(machine.entry).await.map_err(|error| reason_of(&error))?.contains(&choice.main);
    if !linked && let Some(secret) = owner_secret(main) { register(machine.entry, &choice.main, main, secret, auto).await?; }
    let Some(back) = owner_secret(machine.entry) else { return Ok(()) };
    // O caminho de volta só adianta o aviso da principal: sem ele a máquina ainda a confere a cada minuto.
    if main_peers.is_some_and(|ids| !ids.iter().any(|id| id == machine.id))
        && let Err(reason) = register(main, machine.id, machine.entry, back, auto).await {
        crate::log_line(&format!("main_machine: volta da principal não gravada: {reason}"));
    }
    Ok(())
}

async fn deliver_one(main: Option<Machine<'_>>, main_peers: Option<&[String]>, machine: Machine<'_>, choice: &Choice, auto: bool)
    -> (Option<View>, Option<MachineFailure>) {
    let Some(view) = machine.view.filter(|view| !view.machine.is_empty()) else { return (None, None) };
    let mut reason = None;
    // A ligação vai antes da escolha: é a escolha que começa a primeira sincronização.
    if let Some(main) = main.filter(|main| main.id != machine.id) && !choice.apart.iter().any(|id| id == machine.id) {
        reason = link(main.entry, choice, machine, main_peers, auto).await.err();
    }
    let mut saved = None;
    if view.choice.as_ref().is_none_or(|theirs| choice.newer(theirs)) {
        let body = json!({"main": choice.main, "apart": choice.apart, "version": {"stamp": choice.stamp, "origin": choice.origin}});
        match ask(machine.entry, Method::PUT, &[], body).await.and_then(parse) {
            Ok(view) => saved = Some(view),
            Err(error) => reason = Some(reason_of(&error)),
        }
    }
    (saved, reason.map(|reason| MachineFailure::new(machine.entry, reason)))
}

async fn deliver(servers: &[ServerEntry], mut reads: Reads, choice: Choice, auto: bool) -> Outcome {
    let mut failed = Vec::new();
    let mut saved = Vec::new();
    {
        let machines = machines_of(servers, &reads);
        let main = machines.iter().copied().find(|machine| machine.id == choice.main);
        let main_peers = match main.filter(|main| main.view.is_some()) {
            Some(main) => peer_ids(main.entry).await
                .inspect_err(|error| crate::log_line(&format!("main_machine: ligações da principal não lidas ({:?})", error.status))).ok(),
            None => None,
        };
        let mut jobs = Vec::new();
        for machine in &machines { jobs.push(deliver_one(main, main_peers.as_deref(), *machine, &choice, auto)); }
        for (machine, (view, failure)) in machines.iter().zip(join_all(jobs).await) {
            if let Some(view) = view { saved.push((machine.entry.id.clone(), Read::Ok(Box::new(view)))); }
            failed.extend(failure);
        }
    }
    reads.extend(saved);
    Outcome { choice: Some(choice), reads, failed }
}

/// O pedido à principal escolhida, ou por que ela não pode ser.
fn choice_body(servers: &[ServerEntry], reads: &Reads, remembered: Option<&Choice>, main: &str, apart: &[String]) -> Result<Value, Vec<MachineFailure>> {
    let machines = machines_of(servers, reads);
    let target = machines.iter().copied().find(|machine| machine.entry.id == main).ok_or_else(Vec::new)?;
    if target.view.is_none_or(|view| view.machine.is_empty()) {
        let gate = gate_machine(target);
        // "Recebe quando ligar" vale para as outras: sem a principal, nada é gravado.
        let reason = if gate.status == Status::Offline { text("main_machine_tap_main_offline") } else { gate.text };
        return Err(vec![MachineFailure::new(target.entry, reason)]);
    }
    let known = machines.iter().filter_map(|machine| Some(machine.view?.choice.as_ref()?.stamp)).chain(remembered.map(|choice| choice.stamp)).max().unwrap_or(0).max(0);
    let ids: Vec<&str> = machines.iter().filter(|machine| !machine.id.is_empty() && machine.id != target.id && apart.contains(&machine.entry.id))
        .map(|machine| machine.id).collect();
    // A separada desativada aqui, ou que só outro aparelho conhece, continua separada.
    let unseen = current_choice(servers, reads, remembered).into_iter().flat_map(|choice| choice.apart.iter().map(String::as_str))
        .filter(|id| *id != target.id && !machines.iter().any(|machine| machine.id == *id));
    let apart: Vec<&str> = ids.into_iter().chain(unseen).collect();
    Ok(json!({"main": target.id, "apart": apart, "known": known}))
}

/// Grava a escolha na principal e, com o mesmo carimbo, em toda outra que responde; liga à principal as que recebem.
/// `main` e `apart` são `ServerEntry::id` (`GateMachine::server`).
pub(crate) async fn choose_main(servers: &[ServerEntry], mut reads: Reads, remembered: Option<&Choice>, main: &str, apart: &[String]) -> Outcome {
    let Some(entry) = servers.iter().find(|entry| entry.id == main) else { return Outcome { choice: None, reads, failed: Vec::new() } };
    let body = match choice_body(servers, &reads, remembered, main, apart) { Ok(body) => body, Err(failed) => return Outcome { choice: None, reads, failed } };
    let saved = ask(entry, Method::PUT, &[], body).await.and_then(parse)
        .and_then(|view| view.choice.clone().map(|choice| (view, choice)).ok_or_else(|| Failure::local("invalid_response")));
    match saved {
        Ok((view, choice)) => {
            reads.insert(entry.id.clone(), Read::Ok(Box::new(view)));
            deliver(servers, reads, choice, false).await
        }
        Err(error) => Outcome { choice: None, reads, failed: vec![MachineFailure::new(entry, reason_of(&error))] },
    }
}

/// Quem chegou depois: a que responde sem a escolha, com uma mais velha ou sem ligação com a principal recebe as duas, sem
/// perguntar. Ao abrir o app e ao adicionar máquina. `None`: ainda não há escolha.
pub(crate) async fn settle(servers: &[ServerEntry], reads: Reads, remembered: Option<&Choice>) -> Option<Outcome> {
    let choice = current_choice(servers, &reads, remembered)?.clone();
    Some(deliver(servers, reads, choice, true).await)
}

// ---- Andamento ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MachineRole { Main, Receives, Apart }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MachineState { Waiting, Sending, Done, Failed, Later, Unlinked, Apart }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MachineProgress {
    pub server: String,
    pub name: String,
    pub role: MachineRole,
    pub state: MachineState,
    /// Um pacote parte para esta máquina quando a etapa dela entra em `Sending`; `Done` é a confirmação.
    pub steps: Steps,
    /// Por que falhou, espera ou ficou para depois; vazio quando não há o que dizer.
    pub reason: String,
    pub differences: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Progress {
    pub choice: Option<Choice>,
    pub machines: Vec<MachineProgress>,
    /// As três linhas: cada etapa vista em todas as que recebem agora.
    pub steps: Steps,
    /// Ninguém mais espera nem recebe: falha, "Falta ligar" e desligada já contam como desfecho.
    pub finished: bool,
}

fn receiving(view: &View, choice: &Choice, failure: Option<&MachineFailure>) -> (MachineState, String) {
    let failed = failure.map(|failure| (MachineState::Failed, failure.reason.clone()));
    if view.choice.as_ref().is_none_or(|theirs| choice.newer(theirs)) { return failed.unwrap_or((MachineState::Waiting, String::new())); }
    let error = view.error.as_deref();
    if error == Some("main_machine_not_linked") || (!view.main_known && error != Some("main_machine_main_unknown")) {
        return failed.unwrap_or_else(|| (MachineState::Unlinked, text("main_machine_unlinked_hint")));
    }
    if let Some(error) = error {
        // Passam sozinhos na volta seguinte.
        let passing = matches!(error, "main_machine_main_offline" | "main_machine_not_main" | "main_machine_apart" | "config_sync_busy");
        return (if passing { MachineState::Waiting } else { MachineState::Failed }, code_text(error));
    }
    if view.steps.has(StepState::Sending) { return (MachineState::Sending, String::new()); }
    if view.steps.has(StepState::Failed) { return (MachineState::Failed, code_text(view.failures.first().map_or("", |row| row.code.as_str()))); }
    (if view.steps.has(StepState::Waiting) || !view.compared { MachineState::Waiting } else { MachineState::Done }, String::new())
}

fn machine_progress(machine: Machine, choice: &Choice, failed: &[MachineFailure]) -> MachineProgress {
    let entry = machine.entry;
    let role = if machine.id == choice.main { MachineRole::Main } else if choice.apart.iter().any(|id| id == machine.id) { MachineRole::Apart }
        else { MachineRole::Receives };
    let mut progress = MachineProgress { server: entry.id.clone(), name: entry.label.clone(), role, state: MachineState::Waiting,
        steps: Steps::default(), reason: String::new(), differences: 0 };
    let view = machine.view.filter(|view| !view.machine.is_empty());
    (progress.state, progress.reason) = match (role, machine.read, view) {
        (MachineRole::Apart, ..) => (MachineState::Apart, String::new()),
        (_, None, _) => (MachineState::Waiting, String::new()),
        (MachineRole::Main, Some(Read::Offline), _) => (MachineState::Later, text("main_machine_err_main_offline")),
        (_, Some(Read::Offline), _) => (MachineState::Later, text("main_machine_later")),
        (_, _, None) => (MachineState::Failed, gate_machine(machine).text),
        (MachineRole::Main, ..) => {
            progress.steps = Steps::all(StepState::Done);
            (MachineState::Done, String::new())
        }
        (MachineRole::Receives, _, Some(view)) => {
            (progress.steps, progress.differences) = (view.steps, view.differences.len());
            receiving(view, choice, failed.iter().find(|failure| failure.server == entry.id))
        }
    };
    progress
}

/// `failed` é o da gravação (`Outcome::failed`); a releitura seguinte o vence.
pub(crate) fn progress(servers: &[ServerEntry], reads: &Reads, remembered: Option<&Choice>, failed: &[MachineFailure]) -> Progress {
    let Some(choice) = current_choice(servers, reads, remembered) else {
        return Progress { choice: None, machines: Vec::new(), steps: Steps::default(), finished: false };
    };
    let known = machines_of(servers, reads);
    let cut: Vec<&str> = known.iter().filter(|machine| machine.view.is_some_and(|view| view.error.as_deref() == Some("main_machine_main_unreachable")))
        .map(|machine| machine.entry.label.as_str()).collect();
    let mut machines: Vec<MachineProgress> = known.into_iter().map(|machine| machine_progress(machine, choice, failed)).collect();
    if !cut.is_empty() && let Some(main) = machines.iter_mut().find(|machine| machine.role == MachineRole::Main && machine.reason.is_empty()) {
        main.reason = tr_shared("main_machine_main_unreached", &[("machines", &and_list(&cut))]);
    }
    let receivers: Vec<&MachineProgress> = machines.iter().filter(|machine| machine.role == MachineRole::Receives).collect();
    // Quem falhou por inteiro, sem etapa nenhuma, não segura as três linhas dos outros.
    let counted: Vec<Steps> = receivers.iter().filter(|machine| match machine.state {
        MachineState::Waiting | MachineState::Sending | MachineState::Done => true,
        MachineState::Failed => machine.steps.has(StepState::Failed),
        _ => false,
    }).map(|machine| machine.steps).collect();
    let joined = |step: fn(&Steps) -> StepState| [StepState::Sending, StepState::Waiting, StepState::Failed].into_iter()
        .find(|state| counted.iter().any(|steps| step(steps) == *state))
        .unwrap_or(if counted.is_empty() && !receivers.is_empty() { StepState::Waiting } else { StepState::Done });
    let steps = Steps { settings: joined(|steps| steps.settings), keys: joined(|steps| steps.keys), rules: joined(|steps| steps.rules) };
    let finished = receivers.iter().all(|machine| !matches!(machine.state, MachineState::Waiting | MachineState::Sending));
    Progress { choice: Some(choice.clone()), steps, finished, machines }
}

// ---- Nomes ----

pub(super) fn item_of(entry: &str) -> &str { entry.split('/').next().unwrap_or(entry) }

fn pref_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "service:transcription" => "main_machine_name_transcription",
        "service:organization" => "main_machine_name_organization",
        "service:briefing" => "main_machine_name_briefing",
        "service:jev" => "main_machine_name_jev",
        "service:jev_text" => "main_machine_name_jev_text",
        "service:jev_aux" => "main_machine_name_jev_aux",
        "service:elevenlabs" => "main_machine_name_elevenlabs",
        "upload_retention_days" => "native_server_keep_attachments",
        "notify_finished" => "native_server_notify_finished",
        "finish_min_seconds" => "native_server_short_turn",
        "notify_dead" => "native_server_notify_dead",
        "stall_seconds" => "native_server_stall",
        "automations" => "native_server_automations",
        "codex_sync" => "harness_codex_automatica",
        "codex_extended_context" => "main_machine_name_codex_context",
        "codex_memory_import" => "harness_codex_memoria",
        "claude_statusline_update" => "harness_claude_statusline_atualizar",
        "claude_function_hooks" => "harness_claude_function_hooks",
        "dictation_include_recent_messages" => "native_voice_recent_messages",
        "jev_padrao" => "native_server_jev_default",
        "headless_default" => "main_machine_name_headless",
        "tts_max_chars" => "native_voice_max_chars",
        "tts_stability" => "native_voice_tune_stability",
        "tts_similarity_boost" => "native_voice_tune_similarity",
        "tts_style" => "native_voice_tune_style",
        "tts_speed" => "native_voice_tune_speed",
        "dictation_max_minutes" => "native_voice_dictation_max",
        "ditado_vocabulario" => "native_voice_vocabulary",
        "ditado_estilo" => "native_dictation_style",
        "dictation_claude_model" | "dictation_codex_model" => "main_machine_name_dictation_model",
        "shortcuts" => "native_settings_page_shortcuts",
        "worktrees" => "native_settings_page_worktrees",
        "placement" => "native_settings_page_placement",
        _ => return None,
    })
}

fn setting_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "options" => "main_machine_name_session_options",
        "auto_hide" => "main_machine_name_auto_hide",
        _ => return None,
    })
}

/// `⟦HOME⟧/x` como a pessoa escreveria.
fn readable_path(marked: &str) -> String {
    [("⟦HOME⟧", "~"), ("⟦CLAUDE⟧", "~/.claude"), ("⟦CODEX⟧", "~/.codex"), ("⟦HANGAR⟧", "hangar")].into_iter()
        .fold(marked.to_owned(), |path, (mark, shown)| path.replace(mark, shown))
}

fn default_name(scope: &str) -> String {
    let parts = serde_json::from_str::<Value>(scope).ok();
    let provider = parts.as_ref().and_then(|parts| parts[0].as_str()).unwrap_or(scope);
    tr_shared("main_machine_name_default", &[("name", provider)])
}

/// O nome da entrada para quem lê. `name` é o que o servidor mandou, e vence, menos nos hooks: lá ele é o nome técnico do evento.
pub(crate) fn entry_name(entry: &str, name: Option<&str>) -> String {
    let item = item_of(entry);
    if let Some(name) = name.filter(|name| !name.is_empty() && item != "claude_hooks") { return name.to_owned(); }
    let key = entry[item.len()..].strip_prefix('/').unwrap_or_default();
    // O item inteiro, quando o arquivo dele não se lê.
    if key.is_empty() { return tr_web(&format!("shared_config_item_{item}"), &HashMap::new()).unwrap_or_else(|| item.to_owned()); }
    if let Some(path) = key.strip_prefix("ref:") { return readable_path(path); }
    let known = |found: Option<&str>| found.map_or_else(|| key.to_owned(), text);
    let without = |prefix: &str| key.strip_prefix(prefix).unwrap_or(key).to_owned();
    match item {
        "hangar_prefs" => known(pref_key(key)),
        "hangar_settings" => key.strip_prefix("defaults:").map_or_else(|| known(setting_key(key)), default_name),
        "api_keys" => text(if key == "binding/memory_semantic" { "main_machine_name_memory_key" } else { "main_machine_name_api_key" }),
        "claude_skills" => without("skills/"),
        "claude_hooks" if key == "statusLine" => text("main_machine_name_status_line"),
        "claude_hooks" => key.strip_prefix("hooks:").map_or_else(|| without("hooks/"), |event| tr_shared("main_machine_name_hook", &[("name", event)])),
        "claude_plugins" => key.strip_prefix("plugin:").or_else(|| key.strip_prefix("marketplace:")).unwrap_or(key).to_owned(),
        "codex" => match key {
            "config:mcp_servers" => text("main_machine_name_codex_mcp"),
            "config:shell_environment_policy" => text("main_machine_name_codex_env"),
            _ => without("config:"),
        },
        _ => key.to_owned(),
    }
}

/// O botão da escolha; `receivers`: quantas ficaram marcadas.
pub(crate) fn link_text(main: &str, receivers: usize) -> String {
    match receivers {
        0 => tr_shared("main_machine_link_none", &[("machine", main)]),
        1 => text("main_machine_link_one"),
        count => tr_shared("main_machine_link_many", &[("count", count.to_string().as_str())]),
    }
}

/// A frase do fim, com as desligadas que ainda vão receber.
pub(crate) fn done_text(progress: &Progress) -> String {
    if !progress.machines.iter().any(|machine| machine.role == MachineRole::Receives) { return text("main_machine_done_alone"); }
    let later: Vec<&str> = progress.machines.iter().filter(|machine| machine.state == MachineState::Later).map(|machine| machine.name.as_str()).collect();
    match later.as_slice() {
        [] => text("main_machine_done_body"),
        [machine] => tr_shared("main_machine_done_later_one", &[("machine", machine)]),
        many => tr_shared("main_machine_done_later_many", &[("machines", and_list(many).as_str())]),
    }
}

/// O aviso de quem ainda tem o que decidir.
pub(crate) fn pending_text() -> String { text("main_machine_decide_pending") }

// ---- Diferenças ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MachineDifference {
    pub server: String,
    pub name: String,
    pub kind: Kind,
    pub can_delete: bool,
    pub version: Option<String>,
    /// A da principal quando esta máquina comparou.
    main_version: Option<String>,
}

/// O envio de uma entrada, visto em todas as máquinas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sync { pub state: SyncState, pub failures: Vec<MachineFailure> }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Difference {
    pub entry: String,
    /// O item da configuração (`claude_skills`, …): agrupa a lista.
    pub item: String,
    pub name: String,
    pub about: Option<String>,
    pub machines: Vec<MachineDifference>,
    pub sync: Option<Sync>,
}

/// Os tipos de ajuste, na ordem da tela.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Group { Skills, Plugins, Agents, Keys, Other }

impl Group {
    pub(crate) const ALL: [Self; 5] = [Self::Skills, Self::Plugins, Self::Agents, Self::Keys, Self::Other];

    pub(crate) fn of(item: &str) -> Self {
        match item {
            "api_keys" => Self::Keys,
            "claude_skills" => Self::Skills,
            "claude_plugins" => Self::Plugins,
            "claude_agents" => Self::Agents,
            _ => Self::Other,
        }
    }
}

/// `None`: ninguém mandou. Serve também depois que a diferença já saiu da lista. `old`: as falhas de envios anteriores (`failed_syncs`).
pub(crate) fn sync_of(servers: &[ServerEntry], reads: &Reads, entry: &str, old: &[String]) -> Option<Sync> { sync_in(&machines_of(servers, reads), entry, old) }

/// Os envios desta entrada que já falharam, pelo id.
pub(crate) fn failed_syncs(reads: &Reads, entry: &str) -> Vec<String> {
    reads.values().filter_map(Read::view).flat_map(|view| failed_in(view, entry)).map(str::to_owned).collect()
}

fn failed_in<'a>(view: &'a View, entry: &'a str) -> impl Iterator<Item = &'a str> {
    view.syncs.iter().filter(move |row| row.entry == entry && row.state == SyncState::Failed && !row.id.is_empty()).map(|row| row.id.as_str())
}

/// O que o programa respondeu, para embaixo do motivo.
pub(super) fn failure_detail(code: &str, detail: Option<&str>) -> String {
    // Nestes códigos, o `detail` não é a resposta de um programa: é o caminho do script, ou o site sem login.
    let key = match code {
        "config_sync_script_differs" => "main_machine_failure_script",
        "config_sync_marketplace_login" | "config_sync_marketplace_key" => "main_machine_failure_site",
        _ => "main_machine_failure_detail",
    };
    detail.filter(|detail| !detail.is_empty()).map(|detail| tr_shared(key, &[("detail", detail)])).unwrap_or_default()
}

fn sync_in(machines: &[Machine], entry: &str, old: &[String]) -> Option<Sync> {
    let leads = |view: &View| view.choice.as_ref().is_some_and(|choice| choice.main == view.machine);
    // A ordem que a principal recusou volta como falha também de quem a mandou.
    let refused: Vec<&str> = machines.iter().filter_map(|machine| machine.view).filter(|view| leads(view)).flat_map(|view| failed_in(view, entry)).collect();
    let mut sync: Option<Sync> = None;
    for machine in machines {
        let Some(view) = machine.view else { continue };
        // Terminado numa máquina que ainda a vê diferente: é um envio antigo.
        let differs = || view.differences.iter().any(|row| row.entry == entry);
        for row in view.syncs.iter().filter(|row| row.entry == entry && (row.state != SyncState::Done || !differs())) {
            if row.state == SyncState::Failed && (old.contains(&row.id) || (!leads(view) && refused.contains(&row.id.as_str()))) { continue; }
            let sync = sync.get_or_insert_with(|| Sync { state: SyncState::Done, failures: Vec::new() });
            if row.state == SyncState::Failed {
                let code = row.code.as_deref().unwrap_or_default();
                let detail = failure_detail(code, row.detail.as_deref());
                sync.failures.push(MachineFailure { detail, ..MachineFailure::new(machine.entry, tap_text(code)) });
            }
            sync.state = match (sync.state, row.state) {
                (SyncState::Sending, _) | (_, SyncState::Sending) => SyncState::Sending,
                (SyncState::Failed, _) | (_, SyncState::Failed) => SyncState::Failed,
                _ => SyncState::Done,
            };
        }
    }
    sync
}

/// Uma linha por entrada, juntando as máquinas que a veem diferente da principal.
pub(crate) fn differences(servers: &[ServerEntry], reads: &Reads) -> Vec<Difference> {
    if current_choice(servers, reads, None).is_none() { return Vec::new(); }
    let machines = machines_of(servers, reads);
    let mut entries: BTreeMap<&str, (Option<&str>, Option<&str>, Vec<MachineDifference>)> = BTreeMap::new();
    for machine in &machines {
        for row in machine.view.into_iter().flat_map(|view| &view.differences) {
            let (name, about, found) = entries.entry(row.entry.as_str()).or_default();
            *name = name.or(row.name.as_deref());
            *about = about.or(row.about.as_deref().filter(|about| !about.is_empty()));
            found.push(MachineDifference { server: machine.entry.id.clone(), name: machine.entry.label.clone(), kind: row.kind, can_delete: row.can_delete,
                version: row.version.clone(), main_version: row.main_version.clone() });
        }
    }
    entries.into_iter().map(|(entry, (name, about, machines_with))| Difference {
        entry: entry.to_owned(), item: item_of(entry).to_owned(), name: entry_name(entry, name), about: about.map(str::to_owned), machines: machines_with,
        sync: sync_in(&machines, entry, &[]),
    }).collect()
}

// ---- Decidir ----

/// Um cartão da tela: o que falta na principal, por tipo; o que só ela tem; o que existe em mais de uma e não é igual.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CardKind { Missing(Group), FromMain, Different }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Leave,
    Bring,
    Delete,
    Send,
    Main,
    /// `None`, só no cartão: a única outra versão de cada item.
    There(Option<String>),
}

/// Uma versão que não é a da principal, e quem a tem. O pedido vai ao primeiro servidor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Version { pub servers: Vec<String>, pub names: Vec<String> }

impl Version {
    fn choice(&self) -> Decision { Decision::There(self.servers.first().cloned()) }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecisionItem {
    pub entry: String,
    pub item: String,
    pub name: String,
    pub about: Option<String>,
    pub versions: Vec<Version>,
    pub options: Vec<Decision>,
    pub initial: Decision,
    /// O que não foi no último envio.
    pub failed: Vec<MachineFailure>,
    /// A quem pedir a versão da principal e o apagar, e todas as que veem a diferença.
    main_at: Option<String>,
    delete_at: Option<String>,
    seen: Vec<MachineDifference>,
}

impl DecisionItem {
    /// As máquinas que têm o que a principal não tem, ou tem diferente.
    pub(crate) fn holders(&self) -> Vec<&str> { self.versions.iter().flat_map(|version| version.names.iter().map(String::as_str)).collect() }

    /// As máquinas que o pedido muda. A cópia só vai a quem não tem: a versão própria de outra fica como está.
    pub(crate) fn changed_by(&self, path: TaskPath) -> Vec<String> {
        self.seen.iter().filter(|one| path != TaskPath::Copy || one.kind != Kind::Changed).map(|one| one.server.clone()).collect()
    }

    /// A escolha tocada, como ela se chama agora: quem tem a mesma versão pode ter mudado de ordem. A que deixou de existir não faz nada.
    fn settled(&self, wanted: &Decision) -> Decision {
        let now = match wanted {
            Decision::There(Some(server)) => self.versions.iter().find(|version| version.servers.contains(server)).map(Version::choice),
            other => Some(other.clone()),
        };
        now.filter(|now| self.options.contains(now)).unwrap_or(Decision::Leave)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecisionCard {
    pub kind: CardKind,
    /// Onde está, em ordem de nome; a principal vem primeiro.
    pub machines: Vec<String>,
    pub options: Vec<Decision>,
    pub initial: Decision,
    pub items: Vec<DecisionItem>,
}

/// O que a pessoa marcou. O resto vale como vem marcado.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Choices { pub cards: HashMap<CardKind, Decision>, pub items: HashMap<String, Decision> }

/// Quem tem o mesmo conteúdo é uma versão só; sem `version`, cada máquina é a sua.
fn versions_of(holders: &[&MachineDifference]) -> Vec<Version> {
    let mut versions: Vec<(Option<&str>, Version)> = Vec::new();
    for one in holders {
        let hash = one.version.as_deref();
        match versions.iter_mut().find(|(known, _)| hash.is_some() && *known == hash) {
            Some((_, version)) => { version.servers.push(one.server.clone()); version.names.push(one.name.clone()); }
            None => versions.push((hash, Version { servers: vec![one.server.clone()], names: vec![one.name.clone()] })),
        }
    }
    versions.into_iter().map(|(_, version)| version).collect()
}

fn decision_item(difference: &Difference) -> (CardKind, DecisionItem) {
    let of = |kinds: &[Kind]| difference.machines.iter().filter(|one| kinds.contains(&one.kind)).collect::<Vec<_>>();
    let first = |kinds: &[Kind]| of(kinds).first().map(|one| one.server.clone());
    let in_main = !of(&[Kind::OnlyMain, Kind::Changed, Kind::GoneHere]).is_empty();
    let gone = !of(&[Kind::GoneHere]).is_empty();
    let versions = versions_of(&of(&[Kind::OnlyHere, Kind::Changed, Kind::GoneMain]));
    let there = || versions.iter().map(Version::choice);
    let deletable = difference.machines.iter().find(|one| one.can_delete && one.kind != Kind::Changed).map(|one| one.server.clone());
    let (kind, options, initial) = if in_main && (gone || versions.is_empty()) {
        // Alguém apagou o que a principal ainda tem: mandar de volta é escolha da pessoa.
        (CardKind::FromMain, vec![Decision::Send, Decision::Leave], if gone { Decision::Leave } else { Decision::Send })
    } else if in_main {
        (CardKind::Different, [Decision::Main].into_iter().chain(there()).chain([Decision::Leave]).collect(), Decision::Main)
    } else if versions.len() > 1 {
        (CardKind::Different, there().chain([Decision::Leave]).collect(), Decision::Leave)
    } else {
        let options = [Decision::Leave, Decision::Bring].into_iter().chain(deletable.is_some().then_some(Decision::Delete)).collect();
        (CardKind::Missing(Group::of(&difference.item)), options, Decision::Leave)
    };
    // Copiar só vale onde ela falta: a máquina com outra versão recusaria.
    let main_at = if kind == CardKind::FromMain { first(&[Kind::OnlyMain, Kind::GoneHere]) } else { first(&[Kind::OnlyMain, Kind::Changed]) };
    (kind, DecisionItem {
        entry: difference.entry.clone(), item: difference.item.clone(), name: difference.name.clone(), about: difference.about.clone(), options, initial,
        failed: difference.sync.as_ref().filter(|sync| sync.state == SyncState::Failed).map(|sync| sync.failures.clone()).unwrap_or_default(),
        main_at, delete_at: deletable, seen: difference.machines.clone(), versions,
    })
}

/// Os cartões na ordem da tela; `main` é o nome da principal.
pub(crate) fn decision_cards(differences: &[Difference], main: &str) -> Vec<DecisionCard> {
    let mut sorted: Vec<(CardKind, DecisionItem)> = differences.iter().map(decision_item).collect();
    let kinds = Group::ALL.map(CardKind::Missing).into_iter().chain([CardKind::FromMain, CardKind::Different]);
    kinds.filter_map(|kind| {
        let (items, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut sorted).into_iter().partition(|(card, _)| *card == kind);
        sorted = rest;
        let items: Vec<DecisionItem> = items.into_iter().map(|(_, item)| item).collect();
        if items.is_empty() { return None; }
        let any = |decision: Decision| items.iter().any(|item| item.options.contains(&decision)).then_some(decision);
        let options: Vec<Decision> = match kind {
            CardKind::Missing(_) => [Some(Decision::Leave), Some(Decision::Bring), any(Decision::Delete)].into_iter().flatten().collect(),
            CardKind::FromMain => vec![Decision::Send, Decision::Leave],
            CardKind::Different => {
                let single = items.iter().all(|item| item.versions.len() == 1).then_some(Decision::There(None));
                [any(Decision::Main), single, Some(Decision::Leave)].into_iter().flatten().collect()
            }
        };
        let holders: std::collections::BTreeSet<&str> = items.iter().flat_map(DecisionItem::holders).collect();
        let machines = match kind {
            CardKind::FromMain => vec![main.to_owned()],
            CardKind::Different if items.iter().any(|item| item.options.contains(&Decision::Main)) => {
                [main].into_iter().chain(holders).map(str::to_owned).collect()
            }
            _ => holders.into_iter().map(str::to_owned).collect(),
        };
        let initial = items.iter().map(|item| &item.initial).find(|initial| **initial != Decision::Leave).cloned().unwrap_or(Decision::Leave);
        Some(DecisionCard { kind, machines, options, initial, items })
    }).collect()
}

impl DecisionCard {
    /// O que está marcado no cartão. A escolha tocada que deixou de existir vira "deixar": o que já vem marcado a pessoa não escolheu.
    pub(crate) fn chosen(&self, choices: &Choices) -> &Decision {
        static LEAVE: Decision = Decision::Leave;
        match choices.cards.get(&self.kind) {
            None => &self.initial,
            Some(wanted) => self.options.iter().find(|option| *option == wanted).unwrap_or(&LEAVE),
        }
    }

    /// O que vale para `item`: a escolha dele, a do cartão ou, sem nenhuma, a que já vem marcada.
    pub(crate) fn decided(&self, item: &DecisionItem, choices: &Choices) -> Decision {
        if let Some(own) = choices.items.get(&item.entry) { return item.settled(own); }
        if !choices.cards.contains_key(&self.kind) { return item.initial.clone(); }
        match self.chosen(choices) {
            Decision::There(None) => item.versions.first().map_or(Decision::Leave, Version::choice),
            wanted => item.settled(wanted),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effect { Enter, Remove, Change, Stay }

/// Uma linha de "Vai acontecer isto".
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EffectLine {
    pub effect: Effect,
    /// Entrada, tipo e nome, na ordem dos cartões.
    pub items: Vec<(String, Group, String)>,
    /// De onde sai, em ordem de nome; só no apagar.
    pub machines: Vec<String>,
}

pub(crate) fn decision_summary(cards: &[DecisionCard], choices: &Choices) -> Vec<EffectLine> {
    let decided: Vec<(&DecisionItem, Effect)> = cards.iter().flat_map(|card| card.items.iter().map(move |item| (item, match card.decided(item, choices) {
        Decision::Bring | Decision::Send => Effect::Enter,
        Decision::Delete => Effect::Remove,
        Decision::Main | Decision::There(_) => Effect::Change,
        Decision::Leave => Effect::Stay,
    }))).collect();
    [Effect::Enter, Effect::Remove, Effect::Change, Effect::Stay].into_iter().filter_map(|effect| {
        let found: Vec<&DecisionItem> = decided.iter().filter(|(_, one)| *one == effect).map(|(item, _)| *item).collect();
        let machines: std::collections::BTreeSet<&str> = found.iter().filter(|_| effect == Effect::Remove).flat_map(|item| item.holders()).collect();
        (!found.is_empty()).then(|| EffectLine { effect, machines: machines.into_iter().map(str::to_owned).collect(),
            items: found.iter().map(|item| (item.entry.clone(), Group::of(&item.item), item.name.clone())).collect() })
    }).collect()
}

/// A rota de cada pedido. A cópia tem a dela: um Hangar anterior a recusa, em vez de trocar o que já existe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TaskPath { Copy, Sync, Ignore }

/// Um pedido a uma máquina, com tudo o que é dela. No `Ignore`, sem `Keep`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecisionTask { pub server: String, pub path: TaskPath, pub entries: Vec<(String, Option<Keep>)> }

pub(crate) fn decision_tasks(cards: &[DecisionCard], choices: &Choices) -> Vec<DecisionTask> {
    let mut tasks: BTreeMap<(TaskPath, String), Vec<(String, Option<Keep>)>> = BTreeMap::new();
    let holder = |item: &DecisionItem| item.versions.first().and_then(|version| version.servers.first().cloned());
    for (card, item) in cards.iter().flat_map(|card| card.items.iter().map(move |item| (card, item))) {
        let (path, keep, servers) = match card.decided(item, choices) {
            Decision::Leave => (TaskPath::Ignore, None, item.changed_by(TaskPath::Ignore)),
            Decision::Bring => (TaskPath::Copy, Some(Keep::Here), holder(item).into_iter().collect()),
            Decision::Send => (TaskPath::Copy, Some(Keep::Main), item.main_at.clone().into_iter().collect()),
            Decision::Main => (TaskPath::Sync, Some(Keep::Main), item.main_at.clone().into_iter().collect()),
            Decision::There(server) => (TaskPath::Sync, Some(Keep::Here), server.into_iter().collect()),
            Decision::Delete => (TaskPath::Sync, Some(Keep::Delete), item.delete_at.clone().into_iter().collect()),
        };
        for server in servers { tasks.entry((path, server)).or_default().push((item.entry.clone(), keep)); }
    }
    tasks.into_iter().map(|((path, server), entries)| DecisionTask { server, path, entries }).collect()
}

/// O que vai pela rede; `tasks`: a posição das decisões que ele leva.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecisionRequest { server: String, path: TaskPath, rows: Vec<Value>, tasks: Vec<usize> }

/// Com lote, a cópia e a troca da mesma máquina vão num pedido só, com as versões dela e da principal que a tela mostrou.
/// Sem lote há um Hangar anterior, que só entende os pedidos separados.
pub(crate) fn decision_requests(cards: &[DecisionCard], tasks: &[DecisionTask], batch: bool) -> Vec<DecisionRequest> {
    let mut requests: Vec<DecisionRequest> = Vec::new();
    for (index, task) in tasks.iter().enumerate() {
        let joined = batch && task.path != TaskPath::Ignore;
        let rows: Vec<Value> = task.entries.iter().map(|(entry, keep)| {
            let Some(keep) = keep else { return json!(entry) };
            let mut row = json!({"entry": entry, "keep": keep});
            if joined && task.path == TaskPath::Copy { row["missing"] = json!(true); }
            let shown = cards.iter().filter(|_| joined).flat_map(|card| &card.items).find(|item| item.entry == *entry)
                .and_then(|item| item.seen.iter().find(|one| one.server == task.server));
            for (key, version) in shown.into_iter().flat_map(|one| [("version", &one.version), ("main_version", &one.main_version)]) {
                if let Some(version) = version { row[key] = json!(version); }
            }
            row
        }).collect();
        let path = if joined { TaskPath::Sync } else { task.path };
        match requests.iter_mut().find(|request| joined && request.path == path && request.server == task.server) {
            Some(request) => { request.rows.extend(rows); request.tasks.push(index); }
            None => requests.push(DecisionRequest { server: task.server.clone(), path, rows, tasks: vec![index] }),
        }
    }
    requests
}

// ---- Os textos dela ----

fn counted(key: &str, count: usize, params: &[(&str, &str)]) -> String {
    let number = count.to_string();
    let params: Vec<(&str, &str)> = params.iter().copied().chain([("count", number.as_str())]).collect();
    tr_shared(&format!("main_machine_decide_{key}_{}", if count == 1 { "one" } else { "many" }), &params)
}

/// "2 skills".
pub(super) fn group_count(group: Group, count: usize) -> String {
    counted(match group {
        Group::Skills => "skills",
        Group::Plugins => "plugins",
        Group::Agents => "agents",
        Group::Keys => "keys",
        Group::Other => "other",
    }, count, &[])
}

/// "37 skills", "3 só em Notebook".
pub(crate) fn card_title(card: &DecisionCard, main: &str) -> String {
    match card.kind {
        CardKind::Missing(group) => group_count(group, card.items.len()),
        CardKind::FromMain => counted("from_main", card.items.len(), &[("main", main)]),
        CardKind::Different => counted("different", card.items.len(), &[]),
    }
}

/// Onde está; vazio quando o título já diz.
pub(crate) fn card_where(card: &DecisionCard) -> String {
    if card.kind == CardKind::FromMain { return String::new(); }
    tr_shared("main_machine_decide_where", &[("machines", and_list(&card.machines).as_str())])
}

/// O texto de uma escolha; `item` só para as escolhas dele.
pub(crate) fn decision_text(kind: CardKind, decision: &Decision, main: &str, item: Option<&DecisionItem>) -> String {
    let using = |machine: &str| tr_shared("main_machine_decide_use", &[("machine", machine)]);
    match decision {
        Decision::Leave => text(match kind {
            CardKind::Missing(_) => "main_machine_decide_leave",
            CardKind::FromMain => "main_machine_decide_stay",
            CardKind::Different => "main_machine_decide_each",
        }),
        Decision::Bring => text("main_machine_decide_bring"),
        Decision::Delete => text("main_machine_decide_delete"),
        Decision::Send => text("main_machine_decide_send"),
        Decision::Main => using(main),
        Decision::There(server) => item.zip(server.as_ref()).and_then(|(item, server)| item.versions.iter().find(|version| version.servers.contains(server)))
            .map_or_else(|| text("main_machine_decide_use_there"), |version| using(&and_list(&version.names))),
    }
}

/// A linha embaixo das escolhas: o que a marcada faz, ou a conta quando nem todos os itens vão pelo mesmo caminho.
pub(crate) fn card_hint(card: &DecisionCard, choices: &Choices, main: &str) -> String {
    let lines = decision_summary(std::slice::from_ref(card), choices);
    let counts = || lines.iter().map(|line| format!("{}.", line_title(line, false))).collect::<Vec<_>>().join(" ");
    let card_only = Choices { cards: choices.cards.clone(), items: HashMap::new() };
    if card.items.iter().any(|item| card.decided(item, choices) != card.decided(item, &card_only)) {
        return format!("{} {}", text("main_machine_decide_mixed"), counts());
    }
    let machines = and_list(&card.machines);
    let picked = card.chosen(choices);
    if *picked == Decision::Delete {
        let hint = tr_shared("main_machine_decide_delete_hint", &[("machines", machines.as_str())]);
        return match lines.iter().find(|line| line.effect == Effect::Stay) {
            Some(kept) => format!("{hint} {}", counted("cannot_delete", kept.items.len(), &[])),
            None => hint,
        };
    }
    if lines.len() > 1 { return counts(); }
    match picked {
        Decision::Bring => tr_shared("main_machine_decide_bring_hint", &[("main", main)]),
        Decision::Send => text("main_machine_decide_send_hint"),
        Decision::Main => tr_shared("main_machine_decide_use_hint", &[("machine", main)]),
        Decision::There(_) | Decision::Delete => {
            let holders: std::collections::BTreeSet<&str> = card.items.iter().flat_map(DecisionItem::holders).collect();
            tr_shared("main_machine_decide_use_hint", &[("machine", and_list(&holders.into_iter().collect::<Vec<_>>()).as_str())])
        }
        Decision::Leave => match card.kind {
            CardKind::Missing(_) => tr_shared("main_machine_decide_leave_hint", &[("machines", machines.as_str())]),
            CardKind::FromMain => tr_shared("main_machine_decide_stay_hint", &[("main", main)]),
            CardKind::Different => text("main_machine_decide_each_hint"),
        },
    }
}

pub(crate) fn line_title(line: &EffectLine, done: bool) -> String {
    let effect = match line.effect { Effect::Enter => "enter", Effect::Remove => "leave", Effect::Change => "change", Effect::Stay => "stay" };
    counted(&format!("{}_{effect}", if done { "did" } else { "will" }), line.items.len(), &[("machines", and_list(&line.machines).as_str())])
}

/// Até quantos a linha chama pelo nome; acima disto, conta por tipo.
const NAMED: usize = 3;

pub(crate) fn line_detail(line: &EffectLine) -> String {
    let names: Vec<String> = if line.items.len() <= NAMED { line.items.iter().map(|(_, _, name)| name.clone()).collect() } else {
        Group::ALL.into_iter().filter_map(|group| {
            let count = line.items.iter().filter(|(_, of, _)| *of == group).count();
            (count > 0).then(|| group_count(group, count))
        }).collect()
    };
    let names = and_list(&names);
    match line.effect {
        Effect::Enter => names,
        Effect::Stay => tr_shared("main_machine_decide_nothing_changes", &[("names", names.as_str())]),
        Effect::Remove | Effect::Change => tr_shared("main_machine_decide_copy_kept", &[("names", names.as_str())]),
    }
}

// ---- Desfazer ----

/// A principal e as que recebem dela: a decisão chega a todas.
fn involved<'a>(servers: &'a [ServerEntry], reads: &'a Reads) -> Option<(&'a Choice, Vec<Machine<'a>>)> {
    let choice = current_choice(servers, reads, None)?;
    Some((choice, machines_of(servers, reads).into_iter().filter(|machine| machine.id.is_empty() || !choice.apart.iter().any(|id| id == machine.id)).collect()))
}

/// O nome da principal no app; fora da lista do app, o identificador dela.
pub(crate) fn main_name(servers: &[ServerEntry], reads: &Reads) -> String {
    let Some((choice, machines)) = involved(servers, reads) else { return String::new() };
    machines.iter().find(|machine| machine.id == choice.main).map_or_else(|| choice.main.clone(), |machine| machine.entry.label.clone())
}

/// As ligadas que não sabem desfazer: com alguma, a confirmação vai sem lote. A desligada não conta.
pub(crate) fn cannot_undo(servers: &[ServerEntry], reads: &Reads) -> Vec<String> {
    involved(servers, reads).into_iter().flat_map(|(_, machines)| machines).filter(|machine| machine.view.is_some_and(|view| !view.can_undo))
        .map(|machine| machine.entry.label.clone()).collect()
}

/// As ligadas que ainda não compararam: o que falta na leitura delas não quer dizer que terminou.
pub(crate) fn comparing(servers: &[ServerEntry], reads: &Reads) -> Vec<String> {
    involved(servers, reads).into_iter().flat_map(|(_, machines)| machines).filter(|machine| machine.view.is_some_and(|view| !view.compared))
        .map(|machine| machine.entry.id.clone()).collect()
}

/// O que mudou depois, ou já não tem cópia, não volta nem pedindo de novo.
fn retriable(failure: &FailureRow) -> bool { !matches!(failure.code.as_str(), "config_sync_item_changed" | "main_machine_undo_expired") }

/// Uma confirmação vista em todas as máquinas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Batch {
    pub id: String,
    pub at: i64,
    pub state: BatchState,
    /// Desligadas: desfazem quando ligarem.
    pub later: Vec<String>,
    /// Ligadas que ainda não desfizeram.
    pub waiting: Vec<String>,
    pub failures: Vec<EntryFailure>,
    /// O que falhou nas máquinas em que pedir de novo ainda resolve, pelo servidor.
    pub again: BTreeMap<String, Vec<EntryFailure>>,
    /// Pedir para desfazer ainda muda algo.
    pub undoable: bool,
}

/// Sem `id`, a última. `None`: a principal não a guarda mais, ou não dá para desfazer.
pub(crate) fn batch(servers: &[ServerEntry], reads: &Reads, id: Option<&str>) -> Option<Batch> {
    let (choice, machines) = involved(servers, reads)?;
    let row = machines.iter().find(|machine| machine.id == choice.main)?.view?.batches.iter().find(|row| id.is_none_or(|id| row.id == id))?;
    if !cannot_undo(servers, reads).is_empty() { return None; }
    let mut batch = Batch { id: row.id.clone(), at: row.at, state: BatchState::Applied, later: Vec::new(), waiting: Vec::new(), failures: Vec::new(), again: BTreeMap::new(),
        undoable: true };
    if row.state == BatchState::Applied { return Some(batch); }
    let found: Vec<(&ServerEntry, &BatchRow)> = machines.iter()
        .flat_map(|machine| machine.view.into_iter().flat_map(|view| &view.batches).filter(move |one| one.id == row.id).map(move |one| (machine.entry, one))).collect();
    let failed = |entry: &ServerEntry, one: &BatchRow| one.failures.iter().map(|failure| entry_failure(entry, failure, undo_text)).collect::<Vec<_>>();
    batch.failures = found.iter().flat_map(|(entry, one)| failed(entry, one)).collect();
    batch.again = found.iter().filter(|(_, one)| one.state == BatchState::Partial && one.failures.iter().any(retriable))
        .map(|(entry, one)| (entry.id.clone(), failed(entry, one))).collect();
    batch.waiting = found.iter().filter(|(_, one)| matches!(one.state, BatchState::Applied | BatchState::Undoing)).map(|(entry, _)| entry.label.clone()).collect();
    batch.state = if !batch.waiting.is_empty() { BatchState::Undoing }
        else if !batch.failures.is_empty() || found.iter().any(|(_, one)| one.state == BatchState::Partial) { BatchState::Partial } else { BatchState::Undone };
    batch.undoable = batch.state == BatchState::Partial && !batch.again.is_empty();
    batch.later = machines.iter().filter(|machine| machine.read == Some(&Read::Offline)).map(|machine| machine.entry.label.clone()).collect();
    Some(batch)
}

/// "Desfazer": quem manda é a principal; as outras desfazem na volta seguinte de cada uma. A frase, quando ela não aceitou.
pub(crate) async fn undo_batch(servers: &[ServerEntry], reads: &Reads, batch: &str) -> Result<Reads, String> {
    let failed = tr_shared("main_machine_decide_undo_failed", &[("main", main_name(servers, reads).as_str())]);
    let main = involved(servers, reads).and_then(|(choice, machines)| machines.into_iter().find(|machine| machine.id == choice.main)).ok_or_else(|| failed.clone())?.entry;
    match ask(main, Method::POST, &["undo"], json!({"batch": batch})).await.and_then(parse) {
        Ok(view) => Ok(Reads::from([(main.id.clone(), Read::Ok(Box::new(view)))])),
        Err(error) => Err(match error.code.as_deref().filter(|code| code_key(code).is_some()) {
            Some(code) => format!("{failed} {}", tap_text(code)),
            None => failed,
        }),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EntryFailure { pub machine: MachineFailure, pub entry: String, pub label: String }

fn entry_failure(entry: &ServerEntry, row: &FailureRow, code_text: fn(&str) -> String) -> EntryFailure {
    let detail = failure_detail(&row.code, row.detail.as_deref());
    EntryFailure { machine: MachineFailure { detail, ..MachineFailure::new(entry, code_text(&row.code)) }, entry: row.entry.clone(),
        label: entry_name(&row.entry, row.name.as_deref()) }
}

/// Cada entrada que não foi, com a máquina e o motivo.
pub(crate) fn failures(servers: &[ServerEntry], reads: &Reads) -> Vec<EntryFailure> {
    machines_of(servers, reads).into_iter()
        .flat_map(|Machine { entry, view, .. }| view.into_iter().flat_map(|view| &view.failures).map(move |row| entry_failure(entry, row, code_text))).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Conflict { pub server: String, pub entry: String, pub at: i64, pub text: String, pub backup: String }

/// O que foi trocado ou apagado numa máquina sem ela ter mandado, até o "Entendi".
pub(crate) fn conflicts(servers: &[ServerEntry], reads: &Reads) -> Vec<Conflict> {
    let mut conflicts = Vec::new();
    for Machine { entry, view, .. } in machines_of(servers, reads) {
        let machine = entry.label.as_str();
        for row in view.into_iter().flat_map(|view| &view.conflicts) {
            let name = entry_name(&row.entry, row.name.as_deref());
            let backup = if row.backup.is_empty() { String::new() }
                else { tr_shared("main_machine_conflict_backup", &[("machine", machine), ("path", row.backup.as_str())]) };
            let source = row.source.as_deref().filter(|source| row.returned && !source.is_empty());
            let key = match row.reason.as_deref() {
                _ if source.is_some() => "main_machine_conflict_returned_by",
                _ if row.returned => "main_machine_conflict_returned",
                Some("first") => "main_machine_conflict_first",
                Some("release") => "main_machine_conflict_release",
                Some("delete") => "main_machine_conflict_delete",
                _ => "main_machine_conflict",
            };
            conflicts.push(Conflict { server: entry.id.clone(), entry: row.entry.clone(), at: row.at,
                text: tr_shared(key, &[("name", name.as_str()), ("machine", machine), ("path", source.unwrap_or_default())]), backup });
        }
    }
    conflicts
}

// ---- Toques ----

/// O que cada máquina respondeu, para juntar às leituras, e as que não aceitaram.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reply { pub reads: Reads, pub failed: Vec<MachineFailure> }

/// O que as máquinas responderam às decisões; em `failed`, a posição de cada decisão que não foi aceita.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Decided { pub reads: Reads, pub failed: Vec<(usize, MachineFailure)> }

async fn decide_one(entry: &ServerEntry, request: &DecisionRequest, batch: Option<&str>) -> Result<Option<Read>, Failure> {
    let path = match request.path { TaskPath::Copy => "copy", TaskPath::Sync => "sync", TaskPath::Ignore => "ignore" };
    let mut body = json!({"entries": request.rows});
    if let Some(batch) = batch { body["batch"] = json!(batch); }
    let reply = ask(entry, Method::POST, &["differences", path], body).await?;
    if request.path == TaskPath::Ignore { return parse(reply).map(|view| Some(Read::Ok(Box::new(view)))); }
    // A releitura já traz o envio andando; se ela falhar, a volta seguinte da tela mostra.
    Ok(Some(read_one(entry).await).filter(|read| read.view().is_some()))
}

/// Manda as decisões, cada pedido à máquina dele. O andamento sai em `sync_of`; o `Ignore` já volta feito.
pub(crate) async fn send_decisions(servers: &[ServerEntry], requests: &[DecisionRequest], batch: Option<&str>) -> Decided {
    let (mut sent, mut jobs) = (Vec::new(), Vec::new());
    for request in requests {
        let Some(entry) = servers.iter().find(|entry| entry.id == request.server) else { continue };
        sent.push((request, entry));
        jobs.push(decide_one(entry, request, batch));
    }
    let mut decided = Decided::default();
    // De trás para a frente: a resposta do `Ignore` pode ser de antes de o envio da mesma máquina começar.
    for ((request, entry), result) in sent.into_iter().zip(join_all(jobs).await).rev() {
        match result {
            Ok(read) => decided.reads.extend(read.map(|read| (entry.id.clone(), read))),
            Err(error) => {
                let failure = MachineFailure::new(entry, request_error(&error));
                decided.failed.extend(request.tasks.iter().map(|index| (*index, failure.clone())));
            }
        }
    }
    decided
}

/// Dezesseis bytes em hexadecimal: o que a rota aceita como lote.
pub(crate) fn new_batch() -> Option<String> {
    let mut raw = [0u8; 16];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut raw).ok()?;
    Some(raw.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Descrição original e a que veio no idioma da tela. `None`: a máquina não traduziu, e vale o original.
pub(crate) async fn translate(entry: &ServerEntry, texts: Vec<String>, english: bool) -> Option<HashMap<String, String>> {
    let lang = if english { "en" } else { "pt" };
    let reply = api_of(entry).ok()?.server_send(Method::POST, &["config-sync", "translate"], Some(json!({"texts": texts, "lang": lang})), 300).await
        .inspect_err(|error| crate::log_line(&format!("main_machine: descrições não traduzidas ({:?})", error.status))).ok()?;
    let translated = reply["texts"].as_array()?;
    Some(texts.into_iter().zip(translated).filter_map(|(text, translated)| Some((text, translated.as_str()?.to_owned()))).collect())
}

/// "Entendi": o conflito novo que chegou depois da leitura continua na tela.
pub(crate) async fn acknowledge_conflict(servers: &[ServerEntry], conflict: &Conflict) -> Reply {
    let mut reply = Reply { reads: Reads::new(), failed: Vec::new() };
    let Some(entry) = servers.iter().find(|entry| entry.id == conflict.server) else { return reply };
    match ask(entry, Method::POST, &["conflicts", "seen"], json!({"seen": [{"entry": conflict.entry, "at": conflict.at}]})).await.and_then(parse) {
        Ok(view) => { reply.reads.insert(entry.id.clone(), Read::Ok(Box::new(view))); }
        Err(error) => reply.failed.push(MachineFailure::new(entry, request_error(&error))),
    }
    reply
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    fn fixtures() -> Value { serde_json::from_str(include_str!("../../../packages/core/src/mainMachine.fixtures.json")).unwrap() }
    pub(in crate::api) fn list(value: &Value) -> &[Value] { value.as_array().unwrap() }
    fn word(value: &Value) -> String { value.as_str().unwrap().to_owned() }

    /// A frase esperada: o caso guarda a chave, para o teste não depender da redação.
    pub(in crate::api) fn said(expected: &Value) -> String {
        let Some(parts) = expected.as_array() else { return expected.as_str().unwrap_or_default().to_owned() };
        let params: Vec<(&str, String)> = parts.get(1).and_then(Value::as_object).into_iter().flatten().map(|(name, value)| (name.as_str(), said(value))).collect();
        let params: Vec<(&str, &str)> = params.iter().map(|(name, value)| (*name, value.as_str())).collect();
        let key = parts[0].as_str().unwrap();
        let said = tr_shared(key, &params);
        assert_ne!(said, key, "sem tradução");
        said
    }

    fn read_of(read: &Value) -> Read {
        match read.as_str() {
            Some("offline") => Read::Offline,
            Some("refused") => Read::Refused,
            Some("outdated") => Read::Outdated,
            Some(other) => panic!("leitura desconhecida: {other}"),
            None => Read::Ok(Box::new(parse(read.clone()).unwrap())),
        }
    }

    pub(in crate::api) fn setup(machines: &Value) -> (Vec<ServerEntry>, Reads) {
        let (mut servers, mut reads) = (Vec::new(), Reads::new());
        for machine in list(machines) {
            let server = word(&machine["server"]);
            servers.push(ServerEntry {
                id: server.clone(), label: server.clone(), address: "http://192.0.2.1:8765".into(), token: "fixture-token".into(),
                invite: machine["invite"] == true, disabled: machine["disabled"] == true,
                lan: machine["id"].as_str().map(|id| super::super::route::Lan { url: String::new(), id: id.to_owned() }), ..Default::default()
            });
            if !machine["read"].is_null() { reads.insert(server, read_of(&machine["read"])); }
        }
        (servers, reads)
    }

    #[test]
    fn outside_apps_always_enter_by_the_main_machine_as_in_core() {
        for case in list(&fixtures()["hosts"]) {
            let (servers, reads) = setup(&case["machines"]);
            let (state, host) = match main_host(&servers, &reads, None) {
                MainHost::Reading => ("reading", None),
                MainHost::Choose => ("choose", None),
                MainHost::Missing => ("missing", None),
                MainHost::Off(entry) => ("off", Some(&entry.id)),
                MainHost::Ready(entry) => ("ready", Some(&entry.id)),
            };
            assert_eq!(json!([state, host]), json!([case["state"], case["host"]]), "{}", case["name"]);
        }
    }

    #[test]
    fn the_other_machines_wait_for_every_answer_and_leave_out_the_unknown_one() {
        let (servers, mut reads) = setup(&json!([
            { "server": "a", "id": "id-a", "read": "offline" }, { "server": "b", "id": "id-b" }, { "server": "c", "read": "outdated" },
        ]));
        let others = |reads: &Reads| other_machines(&servers, reads, &servers[0]).map(|others| others.into_iter().map(|entry| entry.id).collect::<Vec<_>>());
        assert_eq!(others(&reads), None, "a que falta responder ainda pode ser a própria principal");
        reads.insert("b".into(), Read::Offline);
        assert_eq!(others(&reads), Some(vec!["b".to_owned()]));
    }

    fn status_name(status: Status) -> &'static str {
        match status {
            Status::Reading => "reading", Status::On => "on", Status::Offline => "offline", Status::Refused => "refused",
            Status::Outdated => "outdated", Status::Unnamed => "unnamed", Status::Failed => "failed",
        }
    }

    #[test]
    fn asks_only_when_nobody_answers_for_the_main_as_in_core() {
        for case in list(&fixtures()["gates"]) {
            let (servers, reads) = setup(&case["machines"]);
            let remembered: Option<Choice> = serde_json::from_value(case["remembered"].clone()).unwrap();
            let gate = gate(&servers, &reads, remembered.as_ref());
            let statuses: Vec<Value> = gate.machines.iter().map(|machine| json!([machine.server, status_name(machine.status)])).collect();
            assert_eq!(json!(statuses), case["statuses"], "{}", case["name"]);
            assert_eq!(json!(gate.ask), case["ask"], "{}", case["name"]);
            assert_eq!(json!(current_choice(&servers, &reads, remembered.as_ref()).map(|choice| &choice.main)), case["main"], "{}", case["name"]);
            let kept = if case["main"].is_null() { &case["remembered"]["main"] } else { &case["main"] };
            assert_eq!(json!(choice_to_remember(&servers, &reads, remembered.as_ref()).map(|choice| choice.main)), *kept, "{}", case["name"]);
        }
    }

    #[test]
    fn a_new_choice_keeps_apart_who_this_app_does_not_see_as_in_core() {
        for case in list(&fixtures()["choices"]) {
            let (servers, reads) = setup(&case["machines"]);
            let remembered: Option<Choice> = serde_json::from_value(case["remembered"].clone()).unwrap();
            let apart: Vec<String> = list(&case["apart"]).iter().map(word).collect();
            assert_eq!(choice_body(&servers, &reads, remembered.as_ref(), &word(&case["main"]), &apart), Ok(case["body"].clone()), "{}", case["name"]);
        }
    }

    #[test]
    fn progress_of_each_machine_and_step_as_in_core() {
        let step = |state: StepState| match state {
            StepState::Waiting => "waiting", StepState::Sending => "sending", StepState::Done => "done", StepState::Failed => "failed",
        };
        for case in list(&fixtures()["progress"]) {
            let (servers, reads) = setup(&case["machines"]);
            let failed: Vec<MachineFailure> = case["failed"].as_array().into_iter().flatten()
                .map(|row| MachineFailure { server: word(&row[0]), name: word(&row[0]), reason: word(&row[1]), detail: String::new() }).collect();
            let remembered: Option<Choice> = serde_json::from_value(case["remembered"].clone()).unwrap();
            let progress = progress(&servers, &reads, remembered.as_ref(), &failed);
            let rows: Vec<Value> = progress.machines.iter().map(|machine| {
                let role = match machine.role { MachineRole::Main => "main", MachineRole::Receives => "receives", MachineRole::Apart => "apart" };
                let state = match machine.state {
                    MachineState::Waiting => "waiting", MachineState::Sending => "sending", MachineState::Done => "done", MachineState::Failed => "failed",
                    MachineState::Later => "later", MachineState::Unlinked => "unlinked", MachineState::Apart => "apart",
                };
                json!({"server": machine.server, "role": role, "state": state, "reason": machine.reason})
            }).collect();
            let expected: Vec<Value> = list(&case["rows"]).iter().map(|row| {
                let mut row = row.clone();
                row["reason"] = json!(said(&row["reason"]));
                row
            }).collect();
            assert_eq!(rows, expected, "{}", case["name"]);
            let steps = json!({"settings": step(progress.steps.settings), "keys": step(progress.steps.keys), "rules": step(progress.steps.rules)});
            assert_eq!(steps, case["steps"], "{}", case["name"]);
            assert_eq!(json!(progress.finished), case["finished"], "{}", case["name"]);
            if !case["done"].is_null() { assert_eq!(done_text(&progress), said(&case["done"]), "{}", case["name"]); }
        }
    }

    #[test]
    fn one_line_per_difference_as_in_core() {
        let kind_name = |kind: Kind| match kind {
            Kind::OnlyHere => "only_here", Kind::OnlyMain => "only_main", Kind::Changed => "changed", Kind::GoneHere => "gone_here", Kind::GoneMain => "gone_main",
        };
        for case in list(&fixtures()["differences"]) {
            let (servers, reads) = setup(&case["machines"]);
            let found: Vec<Value> = differences(&servers, &reads).iter().map(|one| json!({
                "entry": one.entry, "item": one.item, "label": one.name,
                "machines": one.machines.iter().map(|machine| json!([machine.server, kind_name(machine.kind)])).collect::<Vec<_>>(),
                "sync": one.sync.as_ref().map(|sync| json!({
                    "state": match sync.state { SyncState::Sending => "sending", SyncState::Done => "done", SyncState::Failed => "failed" },
                    "failed": sync.failures.iter().map(|failure| json!([failure.server, failure.reason, failure.detail])).collect::<Vec<_>>(),
                })),
            })).collect();
            let expected: Vec<Value> = list(&case["rows"]).iter().map(|row| {
                let mut sync = row["sync"].clone();
                for failure in sync.get_mut("failed").and_then(Value::as_array_mut).into_iter().flatten() {
                    for at in [1, 2] { failure[at] = json!(said(&failure[at])); }
                }
                json!({"entry": row["entry"], "item": row["item"], "label": row["label"], "machines": row["machines"], "sync": sync})
            }).collect();
            assert_eq!(found, expected, "{}", case["name"]);
        }
    }

    /// A principal e, em cada uma das outras, a lista de diferenças dela; `extra` entra na leitura da máquina.
    fn fleet(main: &str, differences: &Value, extra: &Value) -> (Vec<ServerEntry>, Reads) {
        let others = differences.as_object().unwrap().keys().map(String::as_str);
        let machines: Vec<Value> = [main].into_iter().chain(others).map(|machine| {
            let mut read = json!({"machine": machine, "choice": {"main": main, "apart": [], "stamp": 10, "origin": main}, "main_known": true, "can_undo": true});
            if let Some(rows) = differences.get(machine) { read["differences"] = rows.clone(); }
            for (key, value) in extra.get(machine).and_then(Value::as_object).into_iter().flatten() { read[key.as_str()] = value.clone(); }
            json!({"server": machine, "id": machine, "read": if extra[machine] == "offline" { json!("offline") } else { read }})
        }).collect();
        setup(&json!(machines))
    }

    fn decision_name(decision: &Decision) -> String {
        match decision {
            Decision::Leave => "leave".into(), Decision::Bring => "bring".into(), Decision::Delete => "delete".into(), Decision::Send => "send".into(),
            Decision::Main => "main".into(), Decision::There(None) => "there".into(), Decision::There(Some(server)) => format!("there:{server}"),
        }
    }
    fn decision_of(name: &Value) -> Decision {
        match name.as_str().unwrap() {
            "leave" => Decision::Leave, "bring" => Decision::Bring, "delete" => Decision::Delete, "send" => Decision::Send, "main" => Decision::Main,
            "there" => Decision::There(None),
            other => Decision::There(Some(other.strip_prefix("there:").unwrap().to_owned())),
        }
    }
    const CARDS: [(&str, CardKind); 7] = [("skills", CardKind::Missing(Group::Skills)), ("plugins", CardKind::Missing(Group::Plugins)), ("agents", CardKind::Missing(Group::Agents)),
        ("keys", CardKind::Missing(Group::Keys)), ("other", CardKind::Missing(Group::Other)), ("from_main", CardKind::FromMain), ("different", CardKind::Different)];
    fn card_of(name: &str) -> CardKind { CARDS.iter().find(|(known, _)| *known == name).unwrap().1 }

    #[test]
    fn cards_choices_summary_and_requests_as_in_core() {
        for case in list(&fixtures()["decisions"]) {
            let (servers, reads) = fleet(case["main"].as_str().unwrap(), &case["differences"], &json!({}));
            let cards = decision_cards(&differences(&servers, &reads), &main_name(&servers, &reads));
            let names = |options: &[Decision]| options.iter().map(decision_name).collect::<Vec<_>>();
            let shown: Vec<Value> = cards.iter().map(|card| json!({
                "kind": CARDS.iter().find(|(_, kind)| *kind == card.kind).unwrap().0, "machines": card.machines, "options": names(&card.options), "initial": decision_name(&card.initial),
                "items": card.items.iter().map(|item| json!({"entry": item.entry, "options": names(&item.options), "initial": decision_name(&item.initial)})).collect::<Vec<_>>(),
            })).collect();
            assert_eq!(json!(shown), case["cards"], "{}", case["name"]);

            let choices = Choices {
                cards: case["choices"]["cards"].as_object().unwrap().iter().map(|(kind, decision)| (card_of(kind), decision_of(decision))).collect(),
                items: case["choices"]["items"].as_object().unwrap().iter().map(|(entry, decision)| (entry.clone(), decision_of(decision))).collect(),
            };
            let summary: Vec<Value> = decision_summary(&cards, &choices).iter().map(|line| json!({
                "effect": match line.effect { Effect::Enter => "enter", Effect::Remove => "remove", Effect::Change => "change", Effect::Stay => "stay" },
                "entries": line.items.iter().map(|(entry, ..)| entry).collect::<Vec<_>>(), "machines": line.machines,
            })).collect();
            assert_eq!(json!(summary), case["summary"], "{}", case["name"]);

            let tasks: Vec<Value> = decision_tasks(&cards, &choices).iter().map(|task| json!({
                "server": task.server, "path": match task.path { TaskPath::Copy => "copy", TaskPath::Sync => "sync", TaskPath::Ignore => "ignore" },
                "entries": task.entries.iter().map(|(entry, keep)| keep.map_or_else(|| json!(entry), |keep| json!({"entry": entry, "keep": keep}))).collect::<Vec<_>>(),
            })).collect();
            assert_eq!(json!(tasks), case["tasks"], "{}", case["name"]);
        }
    }

    #[test]
    fn a_touched_choice_follows_its_version_or_leaves_everything_as_it_is() {
        let changed = |version: &str| json!([{"entry": "claude_skills/skills/foto", "kind": "changed", "version": version}]);
        let card = |differences: Value| { let (servers, reads) = fleet("casa", &differences, &json!({})); super::differences(&servers, &reads) };
        let item = |server: &str| Choices { items: HashMap::from([("claude_skills/skills/foto".to_owned(), Decision::There(Some(server.to_owned())))]), ..Default::default() };
        let decided = |differences: Value, choices: &Choices| { let cards = decision_cards(&card(differences), "casa"); cards[0].decided(&cards[0].items[0], choices) };

        let same = json!({"mesa": changed("aaaaaaaaaaaa"), "sala": changed("aaaaaaaaaaaa")});
        assert_eq!(decided(same, &item("sala")), Decision::There(Some("mesa".into())), "outra máquina com a mesma versão entrou antes na lista");
        assert_eq!(decided(json!({"mesa": changed("aaaaaaaaaaaa")}), &item("sala")), Decision::Leave, "a versão escolhida sumiu");

        let there = Choices { cards: HashMap::from([(CardKind::Different, Decision::There(None))]), ..Default::default() };
        let third = json!({"mesa": changed("aaaaaaaaaaaa"), "sala": changed("bbbbbbbbbbbb")});
        assert_eq!(decision_cards(&card(third.clone()), "casa")[0].chosen(&there), &Decision::Leave);
        assert_eq!(decided(third, &there), Decision::Leave, "com uma terceira versão, o cartão não sabe mais qual é a de lá");
    }

    #[test]
    fn the_card_says_what_the_marked_choice_does() {
        let skill = |name: &str, can_delete: bool| json!({"entry": format!("claude_skills/skills/{name}"), "kind": "only_here", "can_delete": can_delete, "version": name});
        let (servers, reads) = fleet("casa", &json!({"mesa": [skill("a", true), skill("b", false)], "sala": [skill("b", false)]}), &json!({}));
        let cards = decision_cards(&differences(&servers, &reads), "casa");
        let mut choices = Choices::default();
        let say = |key: &str, params: Value| said(&json!([key, params]));
        assert_eq!(card_title(&cards[0], "casa"), say("main_machine_decide_skills_many", json!({"count": "2"})));
        assert_eq!(card_where(&cards[0]), say("main_machine_decide_where", json!({"machines": "mesa e sala"})));
        assert_eq!(card_hint(&cards[0], &choices, "casa"), say("main_machine_decide_leave_hint", json!({"machines": "mesa e sala"})));
        choices.cards.insert(cards[0].kind, Decision::Delete);
        assert_eq!(card_hint(&cards[0], &choices, "casa"), format!("{} {}", say("main_machine_decide_delete_hint", json!({"machines": "mesa e sala"})),
            say("main_machine_decide_cannot_delete_one", json!({}))));
        choices.items.insert("claude_skills/skills/b".into(), Decision::Bring);
        assert!(card_hint(&cards[0], &choices, "casa").starts_with(&say("main_machine_decide_mixed", json!({}))));

        let lines = decision_summary(&cards, &choices);
        assert_eq!((line_title(&lines[0], false), line_detail(&lines[0])), (say("main_machine_decide_will_enter_one", json!({})), "b".to_owned()));
        assert_eq!((line_title(&lines[1], true), line_detail(&lines[1])),
            (say("main_machine_decide_did_leave_one", json!({"machines": "mesa"})), say("main_machine_decide_copy_kept", json!({"names": "a"}))));
    }

    #[test]
    fn the_last_batch_is_followed_on_every_machine() {
        let row = |state: &str| json!({"batches": [{"id": "b2", "at": 20, "state": state}, {"id": "b1", "at": 10, "state": "undone"}]});
        let none = json!({"mesa": [], "sala": []});
        let seen = |extra: Value| { let (servers, reads) = fleet("casa", &none, &extra); batch(&servers, &reads, None) };
        assert_eq!(seen(json!({})), None, "a principal não guarda nenhum");
        let applied = seen(json!({"casa": row("applied"), "mesa": row("applied")})).unwrap();
        assert_eq!((applied.id.as_str(), applied.at, applied.state), ("b2", 20, BatchState::Applied));
        assert_eq!(seen(json!({"casa": row("undone"), "mesa": row("applied")})).unwrap().state, BatchState::Undoing, "a outra ainda não desfez");
        let ended = seen(json!({"casa": row("undone"), "mesa": row("undone"), "sala": "offline"})).unwrap();
        assert_eq!((ended.state, ended.later), (BatchState::Undone, vec!["sala".to_owned()]));

        let failed = json!({"batches": [{"id": "b2", "at": 21, "state": "partial", "failures": [{"entry": "claude_skills/skills/foto", "code": "config_sync_item_changed"}]}]});
        let partial = seen(json!({"casa": row("undone"), "mesa": failed})).unwrap();
        assert_eq!((partial.state, partial.failures[0].label.as_str(), partial.failures[0].machine.name.as_str()), (BatchState::Partial, "foto", "mesa"));
        assert!(applied.undoable && !partial.undoable, "o que mudou depois não volta nem pedindo de novo");
        let busy = json!({"batches": [{"id": "b2", "at": 21, "state": "partial", "failures": [{"entry": "claude_skills/skills/foto", "code": "config_sync_io"}]}]});
        assert!(seen(json!({"casa": row("undone"), "mesa": busy})).unwrap().undoable);

        // Uma ligada que não sabe desfazer esconde o Desfazer; a desligada, não.
        assert_eq!(seen(json!({"casa": row("applied"), "mesa": {"can_undo": false}})), None);
        let (servers, reads) = fleet("casa", &none, &json!({"mesa": {"can_undo": false}, "sala": "offline"}));
        assert_eq!(cannot_undo(&servers, &reads), ["mesa"]);
    }

    #[test]
    fn a_machine_that_just_started_has_nothing_to_prove_yet() {
        let seen = |extra: Value| { let (servers, reads) = fleet("casa", &json!({"mesa": []}), &extra); comparing(&servers, &reads) };
        assert!(seen(json!({})).is_empty(), "o servidor antigo não diz");
        assert!(seen(json!({"mesa": {"compared": true}})).is_empty());
        assert_eq!(seen(json!({"mesa": {"compared": false}})), ["mesa"]);
        let state = |extra: Value| {
            let (servers, reads) = fleet("casa", &json!({"mesa": []}), &extra);
            progress(&servers, &reads, None, &[]).machines.into_iter().find(|machine| machine.server == "mesa").unwrap().state
        };
        let done = json!({"settings": "done", "keys": "done", "rules": "done"});
        assert_eq!(state(json!({"mesa": {"steps": done}})), MachineState::Done);
        assert_eq!(state(json!({"mesa": {"steps": done, "compared": false}})), MachineState::Waiting);
    }

    #[test]
    fn a_batch_id_fits_what_the_route_accepts() {
        let id = new_batch().unwrap();
        assert!((1..=32).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric()));
        assert_ne!(new_batch().unwrap(), id);
    }

    #[test]
    fn names_and_codes_as_in_core() {
        let all = fixtures();
        for case in list(&all["labels"]) {
            assert_eq!(entry_name(case["entry"].as_str().unwrap(), case["name"].as_str()), said(&case["text"]), "{}", case["entry"]);
        }
        for (code, key) in all["codes"].as_object().unwrap() { assert_eq!(code_text(code), said(&json!([key])), "{code}"); }
        for (code, key) in all["tap_codes"].as_object().unwrap() { assert_eq!(tap_text(code), said(&json!([key])), "{code}"); }
    }

    #[test]
    fn each_conflict_says_why_as_in_core() {
        for case in list(&fixtures()["conflicts"]) {
            let (servers, reads) = setup(&case["machines"]);
            let found: Vec<String> = conflicts(&servers, &reads).into_iter().map(|conflict| conflict.text).collect();
            assert_eq!(found, list(&case["texts"]).iter().map(said).collect::<Vec<_>>());
        }
    }

    /// A credencial do Connect é deste aparelho: noutra máquina, viraria credencial dela.
    #[test]
    fn only_the_owner_password_becomes_a_link() {
        let entry = |address: &str| ServerEntry { address: address.into(), token: "fixture-token".into(), ..Default::default() };
        assert_eq!(owner_secret(&entry("https://casa--user.hangar.dev.br")), None);
        assert_eq!(owner_secret(&entry("https://casa.example.ts.net")), Some("fixture-token"));
        assert_eq!(owner_secret(&ServerEntry { token: " ".into(), ..entry("http://192.0.2.1:8765") }), None);
    }

    type Requests = Arc<Mutex<Vec<(String, Value)>>>;

    /// Uma máquina de mentira: `replies` responde por "MÉTODO /caminho", e o resto do `main-machine` leva `view`.
    struct Fake { entry: ServerEntry, requests: Requests, task: tokio::task::JoinHandle<()> }

    impl Drop for Fake { fn drop(&mut self) { self.task.abort(); } }

    impl Fake {
        async fn start(server: &str, view: Value, replies: Vec<(&'static str, &'static str, Value)>) -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            let requests = Requests::default();
            let seen = requests.clone();
            let reach = json!({"loopback": true, "bind": "", "enderecos": [
                {"tipo": "nesta_maquina", "url": address, "estado": "ok", "tempo_ms": 0, "motivo": ""},
                {"tipo": "tailscale", "url": format!("https://{server}.example.ts.net"), "estado": "ok", "tempo_ms": 12, "motivo": ""},
            ]});
            let task = tokio::spawn(async move {
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let mut stream = BufReader::new(stream);
                    let mut head = String::new();
                    loop {
                        let mut line = String::new();
                        if stream.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" { break; }
                        head.push_str(&line);
                    }
                    // Conexão aberta e largada sem pedido.
                    let Some(first) = head.lines().next() else { continue };
                    let request = first.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
                    let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:")
                        .map(|n| n.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                    seen.lock().unwrap().push((request.clone(), serde_json::from_slice(&body).unwrap_or(Value::Null)));
                    let (status, reply) = replies.iter().find(|(wanted, ..)| *wanted == request).map_or_else(|| ("200 OK", match request.as_str() {
                        "GET /api/peers" | "POST /api/peers" => json!([]),
                        "GET /api/alcance" => reach.clone(),
                        _ => view.clone(),
                    }), |(_, status, reply)| (*status, reply.clone()));
                    let reply = reply.to_string();
                    stream.get_mut().write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()).as_bytes()).await.unwrap();
                }
            });
            let entry = ServerEntry { id: server.into(), label: server.into(), address, token: format!("token-{server}"), ..Default::default() };
            Self { entry, requests, task }
        }

        fn sent(&self) -> Vec<(String, Value)> { self.requests.lock().unwrap().clone() }
        fn lines(&self) -> Vec<String> { self.sent().into_iter().map(|(request, _)| request).collect() }
    }

    fn view(machine: &str) -> Value {
        json!({"machine": machine, "choice": {"main": "casa", "apart": ["sala"], "stamp": 11, "origin": "casa"}, "main_known": true})
    }
    fn blank(machine: &str) -> Value { json!({"machine": machine, "choice": null, "main_known": false}) }
    fn reads(views: &[Value]) -> Reads { views.iter().map(|view| (word(&view["machine"]), read_of(view))).collect() }
    fn refusal(code: &str) -> Value { json!({"detail": {"code": code, "params": {}, "msg": "x"}}) }

    #[tokio::test]
    async fn saves_on_the_main_first_links_who_receives_and_gives_the_others_the_same_version() {
        let (casa, mesa, sala) = (Fake::start("casa", view("casa"), vec![]).await, Fake::start("mesa", view("mesa"), vec![]).await,
            Fake::start("sala", view("sala"), vec![]).await);
        let servers = [casa.entry.clone(), mesa.entry.clone(), sala.entry.clone()];
        let mut old = blank("mesa");
        old["choice"] = json!({"main": "velha", "apart": [], "stamp": 7, "origin": "velha"});
        let outcome = choose_main(&servers, reads(&[blank("casa"), old, blank("sala")]), None, "casa", &["sala".to_owned()]).await;

        assert_eq!(outcome.failed, []);
        assert_eq!(outcome.choice.as_ref().map(|choice| choice.stamp), Some(11));
        assert_eq!(casa.sent()[0], ("PUT /api/main-machine".to_owned(), json!({"main": "casa", "apart": ["sala"], "known": 7})));
        let sent: Vec<_> = mesa.sent().into_iter().filter(|(request, _)| request != "GET /api/alcance").collect();
        assert_eq!(sent, [
            ("GET /api/peers".to_owned(), Value::Null),
            ("POST /api/peers".to_owned(), json!({"id": "casa", "base_url": "https://casa.example.ts.net", "token": "token-casa"})),
            ("PUT /api/main-machine".to_owned(), json!({"main": "casa", "apart": ["sala"], "version": {"stamp": 11, "origin": "casa"}})),
        ]);
        // A separada só guarda a escolha.
        assert_eq!(sala.lines(), ["PUT /api/main-machine"]);
        assert!(!gate(&servers, &outcome.reads, None).ask);
    }

    #[tokio::test]
    async fn nothing_changes_anywhere_when_the_main_does_not_save() {
        let casa = Fake::start("casa", view("casa"), vec![("PUT /api/main-machine", "503 Service Unavailable", refusal("main_machine_unavailable"))]).await;
        let mesa = Fake::start("mesa", view("mesa"), vec![]).await;
        let servers = [casa.entry.clone(), mesa.entry.clone()];
        let outcome = choose_main(&servers, reads(&[blank("casa"), blank("mesa")]), None, "casa", &[]).await;
        assert_eq!(outcome.choice, None);
        assert_eq!(outcome.failed, [MachineFailure::new(&casa.entry, text("main_machine_err_unavailable"))]);
        assert_eq!(mesa.lines(), [""; 0]);
    }

    #[tokio::test]
    async fn a_main_that_is_off_asks_to_be_turned_on() {
        let servers = ["casa", "mesa"].map(|id| ServerEntry { id: id.into(), label: id.into(), ..Default::default() });
        let reads = Reads::from([("casa".to_owned(), Read::Offline), ("mesa".to_owned(), read_of(&blank("mesa")))]);
        let outcome = choose_main(&servers, reads, None, "casa", &[]).await;
        assert_eq!(outcome.choice, None);
        assert_eq!(outcome.failed, [MachineFailure::new(&servers[0], text("main_machine_tap_main_offline"))]);
    }

    #[tokio::test]
    async fn who_arrives_later_gets_the_choice_and_an_existing_link_is_not_rewritten() {
        let casa = Fake::start("casa", view("casa"), vec![]).await;
        let mesa = Fake::start("mesa", view("mesa"), vec![("GET /api/peers", "200 OK", json!([{"id": "casa", "base_url": "https://other-path.test", "token": "***"}]))]).await;
        let servers = [casa.entry.clone(), mesa.entry.clone()];
        let outcome = settle(&servers, reads(&[view("casa"), blank("mesa")]), None).await.unwrap();
        assert_eq!(outcome.failed, []);
        let sent: Vec<_> = mesa.lines().into_iter().filter(|request| request != "GET /api/alcance").collect();
        assert_eq!(sent, ["GET /api/peers", "PUT /api/main-machine"]);
        // A principal ganha o caminho de volta, sem PUT: a escolha dela já é a em vigor.
        assert_eq!(casa.lines(), ["GET /api/peers", "POST /api/peers"]);
        assert_eq!(settle(&servers, reads(&[blank("casa"), blank("mesa")]), None).await, None);
    }

    #[tokio::test]
    async fn who_was_removed_stays_out_without_being_a_failure() {
        let removed = || vec![("POST /api/peers", "409 Conflict", refusal("peers_removed"))];
        let (casa, mesa) = (Fake::start("casa", view("casa"), removed()).await, Fake::start("mesa", view("mesa"), removed()).await);
        let servers = [casa.entry.clone(), mesa.entry.clone()];
        let outcome = settle(&servers, reads(&[view("casa"), blank("mesa")]), None).await.unwrap();
        assert_eq!(outcome.failed, []);
        for machine in [&casa, &mesa] {
            let sent = machine.sent();
            assert!(sent.iter().any(|(request, body)| request == "POST /api/peers" && body["auto"] == true), "{sent:?}");
        }
        // A pessoa escolhendo de novo é pedido dela.
        let outcome = choose_main(&servers, reads(&[blank("casa"), blank("mesa")]), None, "casa", &[]).await;
        assert_eq!(outcome.failed.iter().map(|failure| failure.server.as_str()).collect::<Vec<_>>(), ["mesa"]);
        assert!(mesa.sent().iter().rev().find(|(request, _)| request == "POST /api/peers").unwrap().1.get("auto").is_none());
    }

    #[tokio::test]
    async fn the_remembered_choice_reaches_who_missed_it_while_the_main_is_off() {
        let mesa = Fake::start("mesa", view("mesa"), vec![]).await;
        let casa = ServerEntry { id: "casa".into(), label: "casa".into(), address: "http://192.0.2.1:8765".into(), token: "token-casa".into(),
            lan: Some(super::super::route::Lan { url: String::new(), id: "casa".into() }), ..Default::default() };
        let mut before = reads(&[blank("mesa")]);
        before.insert("casa".into(), Read::Offline);
        let remembered = Choice { main: "casa".into(), apart: vec![], stamp: 11, origin: "casa".into() };
        let outcome = settle(&[casa, mesa.entry.clone()], before, Some(&remembered)).await.unwrap();
        assert_eq!(outcome.failed, []);
        assert_eq!(mesa.sent(), [
            ("GET /api/peers".to_owned(), Value::Null),
            ("POST /api/peers".to_owned(), json!({"id": "casa", "base_url": "http://192.0.2.1:8765", "token": "token-casa", "auto": true})),
            ("PUT /api/main-machine".to_owned(), json!({"main": "casa", "apart": [], "version": {"stamp": 11, "origin": "casa"}})),
        ]);
    }

    #[tokio::test]
    async fn each_failure_is_the_state_of_the_machine() {
        for (status, reply, expected) in [("404 Not Found", json!({"detail": "Not Found"}), Read::Outdated), ("403 Forbidden", json!({"detail": "x"}), Read::Refused),
            ("502 Bad Gateway", json!({"detail": "x"}), Read::Offline), ("504 Gateway Timeout", json!({}), Read::Offline),
            ("503 Service Unavailable", refusal("main_machine_unavailable"), Read::Failed(text("main_machine_err_unavailable")))] {
            let casa = Fake::start("casa", Value::Null, vec![("GET /api/main-machine", status, reply)]).await;
            assert_eq!(read_one(&casa.entry).await, expected);
        }
        let odd = Fake::start("casa", json!({"unexpected": true}), vec![]).await;
        assert!(matches!(read_one(&odd.entry).await, Read::Failed(_)));
        // Porta que acabou de ser solta: ninguém atende.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gone = ServerEntry { address: format!("http://{}", listener.local_addr().unwrap()), ..odd.entry.clone() };
        drop(listener);
        assert_eq!(read_one(&gone).await, Read::Offline);
    }

    #[test]
    fn with_a_batch_a_machine_gets_one_request_with_what_the_screen_showed() {
        let row = |name: &str, kind: &str, version: Option<&str>, main: Option<&str>| {
            json!({"entry": format!("claude_skills/skills/{name}"), "kind": kind, "version": version, "main_version": main})
        };
        let (servers, reads) = fleet("casa", &json!({"mesa": [row("a", "only_here", Some("aaaaaaaaaaaa"), None), row("b", "only_main", None, Some("bbbbbbbbbbbb")),
            row("c", "changed", Some("cccccccccccc"), Some("eeeeeeeeeeee")), row("d", "only_here", Some("dddddddddddd"), None)]}), &json!({}));
        let cards = decision_cards(&differences(&servers, &reads), "casa");
        let choices = Choices { items: HashMap::from([("claude_skills/skills/a".to_owned(), Decision::Bring)]), ..Default::default() };
        let tasks = decision_tasks(&cards, &choices);
        let requests = |batch: bool| decision_requests(&cards, &tasks, batch).into_iter().map(|request| (request.path, json!(request.rows), request.tasks)).collect::<Vec<_>>();
        assert_eq!(requests(true), [
            (TaskPath::Sync, json!([
                {"entry": "claude_skills/skills/a", "keep": "here", "missing": true, "version": "aaaaaaaaaaaa"},
                {"entry": "claude_skills/skills/b", "keep": "main", "missing": true, "main_version": "bbbbbbbbbbbb"},
                {"entry": "claude_skills/skills/c", "keep": "main", "version": "cccccccccccc", "main_version": "eeeeeeeeeeee"},
            ]), vec![0, 1]),
            (TaskPath::Ignore, json!(["claude_skills/skills/d"]), vec![2]),
        ]);
        assert_eq!(requests(false), [
            (TaskPath::Copy, json!([{"entry": "claude_skills/skills/a", "keep": "here"}, {"entry": "claude_skills/skills/b", "keep": "main"}]), vec![0]),
            (TaskPath::Sync, json!([{"entry": "claude_skills/skills/c", "keep": "main"}]), vec![1]),
            (TaskPath::Ignore, json!(["claude_skills/skills/d"]), vec![2]),
        ]);
    }

    #[tokio::test]
    async fn each_request_goes_to_its_machine_with_the_batch() {
        let mesa = Fake::start("mesa", view("mesa"), vec![("POST /api/main-machine/differences/sync", "200 OK", json!({"id": "1"}))]).await;
        let torre = Fake::start("torre", view("torre"), vec![("POST /api/main-machine/differences/sync", "503 Service Unavailable", refusal("config_sync_busy"))]).await;
        let servers = [mesa.entry.clone(), torre.entry.clone()];
        let task = |server: &str, path: TaskPath, entries: &[(&str, Option<Keep>)]| DecisionTask { server: server.into(), path,
            entries: entries.iter().map(|(entry, keep)| ((*entry).to_owned(), *keep)).collect() };
        let tasks = [task("mesa", TaskPath::Copy, &[("claude_skills/skills/a", Some(Keep::Here)), ("claude_skills/skills/b", Some(Keep::Main))]),
            task("torre", TaskPath::Copy, &[("claude_skills/skills/e", Some(Keep::Main))]),
            task("torre", TaskPath::Sync, &[("claude_skills/skills/c", Some(Keep::Delete))]), task("torre", TaskPath::Ignore, &[("claude_skills/skills/d", None)])];
        let reply = send_decisions(&servers, &decision_requests(&[], &tasks, true), Some("lote1")).await;
        assert_eq!(mesa.sent(), [
            ("POST /api/main-machine/differences/sync".to_owned(), json!({"entries": [{"entry": "claude_skills/skills/a", "keep": "here", "missing": true},
                {"entry": "claude_skills/skills/b", "keep": "main", "missing": true}], "batch": "lote1"})),
            ("GET /api/main-machine".to_owned(), Value::Null),
        ]);
        assert!(torre.sent().contains(&("POST /api/main-machine/differences/ignore".to_owned(), json!({"entries": ["claude_skills/skills/d"], "batch": "lote1"}))));
        let busy = MachineFailure::new(&torre.entry, text("main_machine_tap_busy"));
        assert_eq!(reply.failed, [(1, busy.clone()), (2, busy)], "tudo o que ia no pedido recusado, e só isso");
        assert!(reply.reads.contains_key("mesa") && reply.reads.contains_key("torre"));

        send_decisions(&servers, &decision_requests(&[], &tasks[3..], false), None).await;
        assert_eq!(torre.sent().last().unwrap().1, json!({"entries": ["claude_skills/skills/d"]}), "sem lote, nada para desfazer");
    }

    #[tokio::test]
    async fn only_the_main_machine_undoes() {
        let casa = Fake::start("casa", view("casa"), vec![]).await;
        let mesa = Fake::start("mesa", view("mesa"), vec![]).await;
        let servers = [casa.entry.clone(), mesa.entry.clone()];
        let known = reads(&[view("casa"), view("mesa")]);
        assert!(undo_batch(&servers, &known, "lote1").await.unwrap().contains_key("casa"));
        assert_eq!(casa.sent(), [("POST /api/main-machine/undo".to_owned(), json!({"batch": "lote1"}))]);
        assert!(mesa.sent().is_empty());

        let refused = Fake::start("casa", view("casa"), vec![("POST /api/main-machine/undo", "409 Conflict", refusal("main_machine_batch_undone"))]).await;
        let error = undo_batch(&[refused.entry.clone(), mesa.entry.clone()], &known, "lote1").await.unwrap_err();
        assert_eq!(error, format!("{} {}", tr_shared("main_machine_decide_undo_failed", &[("main", "casa")]), text("main_machine_decide_already_undone")));
    }

    #[tokio::test]
    async fn the_seen_conflict_goes_only_to_its_machine() {
        let mesa = Fake::start("mesa", view("mesa"), vec![]).await;
        let mut here = view("mesa");
        here["conflicts"] = json!([{"entry": "claude_agents/x", "at": 5, "backup": "/b"}]);
        let servers = [mesa.entry.clone()];
        let found = conflicts(&servers, &reads(&[here]));
        assert_eq!(acknowledge_conflict(&servers, &found[0]).await.failed, []);
        assert_eq!(mesa.sent(), [("POST /api/main-machine/conflicts/seen".to_owned(), json!({"seen": [{"entry": "claude_agents/x", "at": 5}]}))]);
    }
}
