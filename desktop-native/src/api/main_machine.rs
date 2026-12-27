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
struct FailureRow { entry: String, #[serde(default)] name: Option<String>, code: String }
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct ConflictRow { entry: String, #[serde(default)] name: Option<String>, at: i64, #[serde(default)] backup: String,
    /// `both`, `first`, `release` ou `delete`; o servidor antigo não diz.
    #[serde(default)] reason: Option<String> }
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct DifferenceRow { entry: String, #[serde(default)] name: Option<String>, kind: Kind, #[serde(default)] can_delete: bool,
    /// Igual em duas máquinas: o mesmo conteúdo. `None`: não existe nela, ou o servidor não disse.
    #[serde(default)] version: Option<String> }
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct SyncRow { #[serde(default)] id: String, entry: String, state: SyncState, #[serde(default)] code: Option<String>, #[serde(default)] detail: Option<String> }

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
    error: Option<String>,
    #[serde(default, deserialize_with = "rows")]
    failures: Vec<FailureRow>,
    #[serde(default, deserialize_with = "rows")]
    conflicts: Vec<ConflictRow>,
    #[serde(default, deserialize_with = "rows")]
    differences: Vec<DifferenceRow>,
    #[serde(default, deserialize_with = "rows")]
    syncs: Vec<SyncRow>,
}

/// As linhas que esta versão entende: a de um servidor mais novo não derruba a leitura.
fn rows<'de, D: Deserializer<'de>, T: DeserializeOwned>(input: D) -> Result<Vec<T>, D::Error> {
    Ok(Vec::<Value>::deserialize(input)?.into_iter().filter_map(|row| serde_json::from_value(row).ok()).collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Read { Ok(Box<View>), Offline, Refused, Outdated, Failed(String) }

impl Read {
    fn view(&self) -> Option<&View> { if let Read::Ok(view) = self { Some(view) } else { None } }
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
        "config_sync_missing_program" => "main_machine_err_program",
        "config_sync_hangar_skill_kept" => "main_machine_err_kept",
        "config_sync_script_differs" => "main_machine_err_script",
        "config_sync_claude_outdated" => "main_machine_err_claude_old",
        _ => return None,
    })
}

fn text(key: &str) -> String { tr_shared(key, &[]) }

/// O que houve e o que fazer. Código que o app não conhece leva a frase geral, nunca o código cru.
fn code_text(code: &str) -> String { text(code_key(code).unwrap_or("main_machine_err_failed")) }

/// `code_text` para o que a pessoa mandou enviar: o servidor não repete o toque, e a frase não pode prometer isso.
fn tap_text(code: &str) -> String {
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
const READ_SECS: u64 = 15;
const WRITE_SECS: u64 = 20;

fn parse(value: Value) -> Result<View, Failure> { serde_json::from_value(value).map_err(|_| Failure::local("invalid_response")) }

fn api_of(entry: &ServerEntry) -> Result<Api, Failure> { Api::new(&entry.address, &entry.token) }

async fn ask(entry: &ServerEntry, method: Method, path: &[&str], body: Value) -> Result<Value, Failure> {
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

/// Grava em `entry` o endereço e a senha de `other`, que se apresenta como `id`.
async fn register(entry: &ServerEntry, id: &str, other: &ServerEntry, secret: &str) -> Result<(), String> {
    let body = json!({"id": id, "base_url": owner_address(other).await?, "token": secret});
    let api = api_of(entry).map_err(|error| reason_of(&error))?;
    api.server_send(Method::POST, &["peers"], Some(body), READ_SECS).await.map(|_| ()).map_err(|error| reason_of(&error))
}

/// Liga `machine` à principal onde falta. A ligação que já existe não se regrava: trocar o endereço dela derruba a rota do
/// Connect. Sem a senha da principal neste app nada é gravado, e a máquina aparece como "Falta ligar".
async fn link(main: &ServerEntry, choice: &Choice, machine: Machine<'_>, main_peers: Option<&[String]>) -> Result<(), String> {
    let known = machine.view.is_some_and(|view| view.main_known && view.choice.as_ref().is_some_and(|theirs| theirs.main == choice.main));
    let linked = known || peer_ids(machine.entry).await.map_err(|error| reason_of(&error))?.contains(&choice.main);
    if !linked && let Some(secret) = owner_secret(main) { register(machine.entry, &choice.main, main, secret).await?; }
    let Some(back) = owner_secret(machine.entry) else { return Ok(()) };
    // O caminho de volta só adianta o aviso da principal: sem ele a máquina ainda a confere a cada minuto.
    if main_peers.is_some_and(|ids| !ids.iter().any(|id| id == machine.id))
        && let Err(reason) = register(main, machine.id, machine.entry, back).await {
        crate::log_line(&format!("main_machine: volta da principal não gravada: {reason}"));
    }
    Ok(())
}

async fn deliver_one(main: Option<Machine<'_>>, main_peers: Option<&[String]>, machine: Machine<'_>, choice: &Choice) -> (Option<View>, Option<MachineFailure>) {
    let Some(view) = machine.view.filter(|view| !view.machine.is_empty()) else { return (None, None) };
    let mut reason = None;
    // A ligação vai antes da escolha: é a escolha que começa a primeira sincronização.
    if let Some(main) = main.filter(|main| main.id != machine.id) && !choice.apart.iter().any(|id| id == machine.id) {
        reason = link(main.entry, choice, machine, main_peers).await.err();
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

async fn deliver(servers: &[ServerEntry], mut reads: Reads, choice: Choice) -> Outcome {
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
        for machine in &machines { jobs.push(deliver_one(main, main_peers.as_deref(), *machine, &choice)); }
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
            deliver(servers, reads, choice).await
        }
        Err(error) => Outcome { choice: None, reads, failed: vec![MachineFailure::new(entry, reason_of(&error))] },
    }
}

/// Quem chegou depois: a que responde sem a escolha, com uma mais velha ou sem ligação com a principal recebe as duas, sem
/// perguntar. Ao abrir o app e ao adicionar máquina. `None`: ainda não há escolha.
pub(crate) async fn settle(servers: &[ServerEntry], reads: Reads, remembered: Option<&Choice>) -> Option<Outcome> {
    let choice = current_choice(servers, &reads, remembered)?.clone();
    Some(deliver(servers, reads, choice).await)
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
    (if view.steps.has(StepState::Waiting) { MachineState::Waiting } else { MachineState::Done }, String::new())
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

fn item_of(entry: &str) -> &str { entry.split('/').next().unwrap_or(entry) }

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
pub(crate) fn readable_path(marked: &str) -> String {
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

pub(crate) fn equal_text(equal: bool) -> String { text(if equal { "main_machine_all_equal" } else { "main_machine_unequal" }) }

// ---- Diferenças ----

/// Um botão da diferença: a quem mandar o pedido e o que fica valendo em todas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DifferenceOption {
    pub keep: Keep,
    pub server: String,
    pub text: String,
    /// Só copia para quem não tem: outra versão, mesmo a de uma máquina desligada, fica como está.
    pub missing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MachineDifference { pub server: String, pub name: String, pub kind: Kind }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangeKind { New, Changed, Gone }

/// O envio de uma entrada, visto em todas as máquinas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sync { pub state: SyncState, pub failures: Vec<MachineFailure> }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Difference {
    pub entry: String,
    /// O item da configuração (`claude_skills`, …): agrupa a lista.
    pub item: String,
    pub name: String,
    pub kind: ChangeKind,
    pub title: String,
    pub detail: String,
    pub machines: Vec<MachineDifference>,
    /// Mais de uma: a pessoa escolhe. Apagar em todas vem por último, e as telas pedem confirmação.
    pub options: Vec<DifferenceOption>,
    pub sync: Option<Sync>,
}

impl Difference {
    /// Só tem um caminho além de apagar, o primeiro da lista. O apagado numa máquina sempre espera a escolha.
    pub(crate) fn simple(&self) -> bool {
        self.options.iter().filter(|option| option.keep != Keep::Delete).count() == 1 && (self.kind != ChangeKind::Gone || self.options.len() == 1)
    }

    /// Só falta em alguma: vai em "Deixar todas iguais" pela primeira opção. As outras esperam a pessoa escolher.
    pub(crate) fn missing(&self) -> bool { self.options.first().is_some_and(|option| option.missing) }
}

/// Os tipos de ajuste, na ordem da tela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group { Keys, Skills, Plugins, Agents, Other }

impl Group {
    pub(crate) const ALL: [Self; 5] = [Self::Keys, Self::Skills, Self::Plugins, Self::Agents, Self::Other];

    pub(crate) fn of(item: &str) -> Self {
        match item {
            "api_keys" => Self::Keys,
            "claude_skills" => Self::Skills,
            "claude_plugins" => Self::Plugins,
            "claude_agents" => Self::Agents,
            _ => Self::Other,
        }
    }

    pub(crate) fn text(self) -> String {
        text(match self {
            Self::Keys => "main_machine_group_keys",
            Self::Skills => "main_machine_group_skills",
            Self::Plugins => "main_machine_group_plugins",
            Self::Agents => "main_machine_group_agents",
            Self::Other => "main_machine_group_other",
        })
    }
}

/// As máquinas que têm o que falta em outras; `main` é o nome da principal.
pub(crate) fn missing_sources(differences: &[&Difference], main: &str) -> String {
    let mut names = std::collections::BTreeSet::new();
    for difference in differences {
        if difference.options.first().is_some_and(|option| option.keep == Keep::Main) { names.insert(main); continue; }
        names.extend(difference.machines.iter().filter(|machine| machine.kind == Kind::OnlyHere).map(|machine| machine.name.as_str()));
    }
    and_list(&names.into_iter().collect::<Vec<_>>())
}

fn new_key(item: &str) -> &'static str {
    match item {
        "claude_instructions" => "main_machine_new_claude_instructions",
        "claude_skills" => "main_machine_new_claude_skills",
        "claude_agents" => "main_machine_new_claude_agents",
        "claude_hooks" => "main_machine_new_claude_hooks",
        "claude_plugins" => "main_machine_new_claude_plugins",
        "claude_mcp" => "main_machine_new_claude_mcp",
        "claude_env" => "main_machine_new_claude_env",
        "claude_settings" => "main_machine_new_claude_settings",
        "codex" => "main_machine_new_codex",
        "engines" => "main_machine_new_engines",
        "api_keys" => "main_machine_new_api_keys",
        "hangar_prefs" => "main_machine_new_hangar_prefs",
        "hangar_settings" => "main_machine_new_hangar_settings",
        _ => "main_machine_new_other",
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
                // No script diferente, o `detail` é o caminho dele, e não a resposta de um programa.
                let key = if code == "config_sync_script_differs" { "main_machine_failure_script" } else { "main_machine_failure_detail" };
                let detail = row.detail.as_deref().filter(|detail| !detail.is_empty()).map(|detail| tr_shared(key, &[("detail", detail)])).unwrap_or_default();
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

struct Found<'a> { entry: &'a ServerEntry, kind: Kind, can_delete: bool, version: Option<&'a str> }

/// Quem tem o mesmo conteúdo é uma versão só; sem `version`, cada máquina é a sua.
fn versions_of<'a>(holders: &[&Found<'a>]) -> Vec<(Option<&'a str>, Vec<&'a ServerEntry>)> {
    let mut versions: Vec<(Option<&str>, Vec<&ServerEntry>)> = Vec::new();
    for one in holders {
        match versions.iter().position(|(version, _)| version.is_some() && *version == one.version) {
            Some(at) => versions[at].1.push(one.entry),
            None => versions.push((one.version, vec![one.entry])),
        }
    }
    versions
}

fn merged(id: &str, given: Option<&str>, found: &[Found], main: &str, sync: Option<Sync>) -> Difference {
    let of = |kinds: &[Kind]| found.iter().filter(|one| kinds.contains(&one.kind)).collect::<Vec<_>>();
    let has = |kind: Kind| found.iter().any(|one| one.kind == kind);
    let kind = if has(Kind::GoneHere) || has(Kind::GoneMain) { ChangeKind::Gone }
        else if has(Kind::Changed) || (has(Kind::OnlyHere) && has(Kind::OnlyMain)) { ChangeKind::Changed } else { ChangeKind::New };
    let in_main = of(&[Kind::OnlyMain, Kind::Changed, Kind::GoneHere]).first().map(|one| one.entry);
    let holders = of(&[Kind::OnlyHere, Kind::Changed, Kind::GoneMain]);
    // Apagada numa, o que resta para manter é a da principal, se ela ainda a tem.
    let versions = if kind == ChangeKind::Gone && in_main.is_some() { Vec::new() } else { versions_of(&holders) };
    let single = versions.len() + usize::from(in_main.is_some()) == 1;
    let label = |keep: Keep, machine: &str| match (kind, keep, single) {
        (ChangeKind::Gone, Keep::Main, _) => text("main_machine_bring_back"),
        (_, _, false) => tr_shared("main_machine_version_of", &[("machine", machine)]),
        (ChangeKind::Gone, ..) => text("main_machine_keep"),
        _ => text("main_machine_sync"),
    };
    let missing = kind == ChangeKind::New && single;
    let option = |keep: Keep, entry: &ServerEntry, text: String| DifferenceOption { keep, server: entry.id.clone(), text, missing: missing && keep != Keep::Delete };
    let mut options = Vec::new();
    if let Some(entry) = in_main { options.push(option(Keep::Main, entry, label(Keep::Main, main))); }
    options.extend(versions.iter().map(|(_, same)| {
        let machines: Vec<&str> = same.iter().map(|entry| entry.label.as_str()).collect();
        option(Keep::Here, same[0], label(Keep::Here, &and_list(&machines)))
    }));
    // Existe num lado e falta no outro: a que só mudou não se apaga por aqui.
    if let Some(one) = found.iter().find(|one| one.can_delete && one.kind != Kind::Changed) {
        options.push(option(Keep::Delete, one.entry, text("main_machine_delete_all")));
    }

    let place = if kind == ChangeKind::Gone {
        let mut gone: Vec<&str> = of(&[Kind::GoneHere]).into_iter().map(|one| one.entry.label.as_str()).collect();
        if has(Kind::GoneMain) { gone.push(main); }
        and_list(&gone)
    } else if in_main.is_some() { main.to_owned() } else { and_list(&holders.iter().map(|one| one.entry.label.as_str()).collect::<Vec<_>>()) };
    let name = entry_name(id, given);
    let item = item_of(id);
    let (title, detail) = match kind {
        ChangeKind::Gone => (tr_shared("main_machine_gone_title", &[("machine", place.as_str())]), text("main_machine_gone_detail")),
        ChangeKind::Changed => (tr_shared("main_machine_changed_title", &[("name", name.as_str())]), text("main_machine_changed_detail")),
        ChangeKind::New => (tr_shared(new_key(item), &[("machine", place.as_str())]), tr_shared("main_machine_only_in", &[("machine", place.as_str())])),
    };
    let machines = found.iter().map(|one| MachineDifference { server: one.entry.id.clone(), name: one.entry.label.clone(), kind: one.kind }).collect();
    Difference { entry: id.to_owned(), item: item.to_owned(), name, kind, title, detail, machines, options, sync }
}

/// Uma linha por entrada, juntando as máquinas que a veem diferente da principal.
pub(crate) fn differences(servers: &[ServerEntry], reads: &Reads) -> Vec<Difference> {
    let Some(choice) = current_choice(servers, reads, None) else { return Vec::new() };
    let machines = machines_of(servers, reads);
    // Fora da lista do app, o identificador dela.
    let main = machines.iter().find(|machine| machine.id == choice.main).map_or(choice.main.as_str(), |machine| machine.entry.label.as_str());
    let mut entries: BTreeMap<&str, (Option<&str>, Vec<Found>)> = BTreeMap::new();
    for machine in &machines {
        for row in machine.view.into_iter().flat_map(|view| &view.differences) {
            let (name, found) = entries.entry(row.entry.as_str()).or_default();
            *name = name.or(row.name.as_deref());
            found.push(Found { entry: machine.entry, kind: row.kind, can_delete: row.can_delete, version: row.version.as_deref() });
        }
    }
    entries.into_iter().map(|(entry, (name, found))| merged(entry, name, &found, main, sync_in(&machines, entry, &[]))).collect()
}

/// "Skills só vão para as outras quando você manda."
pub(crate) fn manual_text(item: &str) -> String {
    text(if item == "claude_skills" { "main_machine_manual_skills" } else { "main_machine_manual_other" })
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
            let key = match row.reason.as_deref() {
                Some("first") => "main_machine_conflict_first",
                Some("release") => "main_machine_conflict_release",
                Some("delete") => "main_machine_conflict_delete",
                _ => "main_machine_conflict",
            };
            conflicts.push(Conflict { server: entry.id.clone(), entry: row.entry.clone(), at: row.at,
                text: tr_shared(key, &[("name", name.as_str()), ("machine", machine)]), backup });
        }
    }
    conflicts
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EntryFailure { pub machine: MachineFailure, pub entry: String, pub label: String }

/// Cada entrada que não foi, com a máquina e o motivo.
pub(crate) fn failures(servers: &[ServerEntry], reads: &Reads) -> Vec<EntryFailure> {
    let mut failures = Vec::new();
    for Machine { entry, view, .. } in machines_of(servers, reads) {
        failures.extend(view.into_iter().flat_map(|view| &view.failures).map(|row| EntryFailure {
            machine: MachineFailure::new(entry, code_text(&row.code)), entry: row.entry.clone(), label: entry_name(&row.entry, row.name.as_deref()),
        }));
    }
    failures
}

// ---- Toques ----

/// O que cada máquina respondeu, para juntar às leituras, e as que não aceitaram.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reply { pub reads: Reads, pub failed: Vec<MachineFailure> }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tap { Sync, Copy, Leave, Understood }

async fn tap(entry: &ServerEntry, tap: Tap, rows: Vec<Value>) -> Result<Option<Read>, Failure> {
    let (path, field): (&[&str], _) = match tap {
        Tap::Sync => (&["differences", "sync"], "entries"),
        // Rota própria: um Hangar anterior a recusa, em vez de trocar o que já existe.
        Tap::Copy => (&["differences", "copy"], "entries"),
        Tap::Leave => (&["differences", "ignore"], "entries"),
        Tap::Understood => (&["conflicts", "seen"], "seen"),
    };
    let reply = ask(entry, Method::POST, path, json!({field: rows})).await?;
    if !matches!(tap, Tap::Sync | Tap::Copy) { return parse(reply).map(|view| Some(Read::Ok(Box::new(view)))); }
    // A releitura já traz o envio andando; se ela falhar, a volta seguinte da tela mostra.
    Ok(Some(read_one(entry).await).filter(|read| read.view().is_some()))
}

/// Um pedido por máquina, com tudo o que é dela.
async fn tap_each(servers: &[ServerEntry], kind: Tap, picks: Vec<(&str, Value)>) -> Reply {
    let (mut entries, mut jobs) = (Vec::new(), Vec::new());
    for entry in servers {
        let rows: Vec<Value> = picks.iter().filter(|(server, _)| *server == entry.id).map(|(_, row)| row.clone()).collect();
        if rows.is_empty() { continue; }
        entries.push(entry);
        jobs.push(tap(entry, kind, rows));
    }
    let mut reply = Reply { reads: Reads::new(), failed: Vec::new() };
    for (entry, result) in entries.into_iter().zip(join_all(jobs).await) {
        match result {
            Ok(read) => reply.reads.extend(read.map(|read| (entry.id.clone(), read))),
            Err(error) => reply.failed.push(MachineFailure::new(entry, reason_with(&error, tap_text))),
        }
    }
    reply
}

/// "Sincronizar", "Apagar em todas", "Trazer de volta", "Manter": uma ou várias, como (entrada, botão). O andamento sai em `sync_of`.
pub(crate) async fn sync_differences(servers: &[ServerEntry], picks: &[(String, DifferenceOption)]) -> Reply {
    let rows = |missing: bool| picks.iter().filter(|(_, option)| option.missing == missing)
        .map(|(entry, option)| (option.server.as_str(), json!({"entry": entry, "keep": option.keep}))).collect();
    let (mut reply, chosen) = tokio::join!(tap_each(servers, Tap::Copy, rows(true)), tap_each(servers, Tap::Sync, rows(false)));
    reply.reads.extend(chosen.reads);
    reply.failed.extend(chosen.failed);
    reply
}

/// "Deixar como está": vale em cada máquina que vê a diferença, até um dos lados mudar.
pub(crate) async fn leave_differences(servers: &[ServerEntry], differences: &[Difference]) -> Reply {
    let mut rows = Vec::new();
    for difference in differences { rows.extend(difference.machines.iter().map(|machine| (machine.server.as_str(), json!(difference.entry)))); }
    tap_each(servers, Tap::Leave, rows).await
}

/// "Entendi": o conflito novo que chegou depois da leitura continua na tela.
pub(crate) async fn acknowledge_conflicts(servers: &[ServerEntry], conflicts: &[Conflict]) -> Reply {
    let rows = conflicts.iter().map(|conflict| (conflict.server.as_str(), json!({"entry": conflict.entry, "at": conflict.at}))).collect();
    tap_each(servers, Tap::Understood, rows).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    fn fixtures() -> Value { serde_json::from_str(include_str!("../../../packages/core/src/mainMachine.fixtures.json")).unwrap() }
    fn list(value: &Value) -> &[Value] { value.as_array().unwrap() }
    fn word(value: &Value) -> String { value.as_str().unwrap().to_owned() }

    /// A frase esperada: o caso guarda a chave, para o teste não depender da redação.
    fn said(expected: &Value) -> String {
        let Some(parts) = expected.as_array() else { return expected.as_str().unwrap_or_default().to_owned() };
        let params: Vec<(&str, &str)> = parts.get(1).and_then(Value::as_object).into_iter().flatten()
            .map(|(name, value)| (name.as_str(), value.as_str().unwrap())).collect();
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

    fn setup(machines: &Value) -> (Vec<ServerEntry>, Reads) {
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
    fn one_line_per_difference_with_its_buttons_as_in_core() {
        let kind_name = |kind: Kind| match kind {
            Kind::OnlyHere => "only_here", Kind::OnlyMain => "only_main", Kind::Changed => "changed", Kind::GoneHere => "gone_here", Kind::GoneMain => "gone_main",
        };
        for case in list(&fixtures()["differences"]) {
            let (servers, reads) = setup(&case["machines"]);
            let found: Vec<Value> = differences(&servers, &reads).iter().map(|one| json!({
                "entry": one.entry, "item": one.item, "label": one.name, "simple": one.simple(), "missing": one.missing(), "title": one.title, "detail": one.detail,
                "kind": match one.kind { ChangeKind::New => "new", ChangeKind::Changed => "changed", ChangeKind::Gone => "gone" },
                "options": one.options.iter().map(|option| json!([option.keep, option.server, option.text])).collect::<Vec<_>>(),
                "machines": one.machines.iter().map(|machine| json!([machine.server, kind_name(machine.kind)])).collect::<Vec<_>>(),
                "sync": one.sync.as_ref().map(|sync| json!({
                    "state": match sync.state { SyncState::Sending => "sending", SyncState::Done => "done", SyncState::Failed => "failed" },
                    "failed": sync.failures.iter().map(|failure| json!([failure.server, failure.reason, failure.detail])).collect::<Vec<_>>(),
                })),
            })).collect();
            let expected: Vec<Value> = list(&case["rows"]).iter().map(|row| {
                let mut row = row.clone();
                for field in ["title", "detail"] { row[field] = json!(said(&row[field])); }
                for option in row["options"].as_array_mut().unwrap() { option[2] = json!(said(&option[2])); }
                for failure in row["sync"].get_mut("failed").and_then(Value::as_array_mut).into_iter().flatten() {
                    for at in [1, 2] { failure[at] = json!(said(&failure[at])); }
                }
                row
            }).collect();
            assert_eq!(found, expected, "{}", case["name"]);
        }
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
            ("POST /api/peers".to_owned(), json!({"id": "casa", "base_url": "http://192.0.2.1:8765", "token": "token-casa"})),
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

    #[tokio::test]
    async fn each_machine_is_asked_once_with_all_of_its_entries() {
        let mesa = Fake::start("mesa", view("mesa"), vec![("POST /api/main-machine/differences/copy", "200 OK", json!({"id": "1"}))]).await;
        let torre = Fake::start("torre", view("torre"), vec![("POST /api/main-machine/differences/copy", "503 Service Unavailable", refusal("config_sync_busy"))]).await;
        let servers = [mesa.entry.clone(), torre.entry.clone()];
        let (mut here, mut there) = (view("mesa"), view("torre"));
        here["differences"] = json!([{"entry": "claude_skills/skills/a", "kind": "only_here"}, {"entry": "claude_skills/skills/b", "kind": "only_main"}]);
        here["conflicts"] = json!([{"entry": "claude_agents/x", "at": 5, "backup": "/b"}]);
        there["differences"] = json!([{"entry": "claude_skills/skills/b", "kind": "only_main"}, {"entry": "claude_skills/skills/c", "kind": "only_here"}]);
        let reads = reads(&[here, there]);
        let found = differences(&servers, &reads);
        let picks: Vec<_> = found.iter().map(|one| (one.entry.clone(), one.options[0].clone())).collect();
        let reply = sync_differences(&servers, &picks).await;
        assert_eq!(mesa.sent(), [
            ("POST /api/main-machine/differences/copy".to_owned(),
                json!({"entries": [{"entry": "claude_skills/skills/a", "keep": "here"}, {"entry": "claude_skills/skills/b", "keep": "main"}]})),
            ("GET /api/main-machine".to_owned(), Value::Null),
        ]);
        assert_eq!(torre.sent()[0].1, json!({"entries": [{"entry": "claude_skills/skills/c", "keep": "here"}]}));
        assert_eq!(reply.reads.keys().collect::<Vec<_>>(), ["mesa"]);
        assert_eq!(reply.failed, [MachineFailure::new(&torre.entry, text("main_machine_tap_busy"))]);

        let left = leave_differences(&servers, &found[1..2]).await;
        assert_eq!(left.failed, []);
        for machine in [&mesa, &torre] {
            assert_eq!(machine.sent().last(), Some(&("POST /api/main-machine/differences/ignore".to_owned(), json!({"entries": ["claude_skills/skills/b"]}))));
        }
        let before = torre.sent().len();
        acknowledge_conflicts(&servers, &conflicts(&servers, &reads)).await;
        assert_eq!(mesa.sent().last(), Some(&("POST /api/main-machine/conflicts/seen".to_owned(), json!({"seen": [{"entry": "claude_agents/x", "at": 5}]}))));
        assert_eq!(torre.sent().len(), before);
    }
}
