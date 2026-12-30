//! O que a principal tem e falta numa máquina, e o envio só para ela. A mesma regra do `packages/core/src/machineSend.ts`, presa aos
//! mesmos casos (`machineSend.fixtures.json`).
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Api, Failure, main_machine as rules};
use crate::{app::{ServerEntry, and_list}, i18n::tr_shared};
use rules::{Choice, Group, MachineRole, MachineState, READ_SECS, Read, Reads, SyncState, View, item_of, request_error, text};

/// Os itens da configuração, na ordem da tela.
const ITEMS: [&str; 15] = ["claude_instructions", "claude_skills", "claude_agents", "claude_hooks", "claude_plugins", "claude_mcp", "claude_env", "claude_settings",
    "codex", "engines", "api_keys", "hangar_prefs", "hangar_settings", "claude_accounts", "hangar_appearance"];
/// Não andam sozinhos nem viram diferença: vão pelo pacote, só com o toque.
const EXTRAS: [&str; 2] = ["claude_accounts", "hangar_appearance"];
const FEMININE: [&str; 8] = ["claude_instructions", "claude_skills", "claude_env", "claude_settings", "api_keys", "hangar_prefs", "claude_accounts", "hangar_appearance"];
const LOGIN: &str = "config_sync_marketplace_login";

fn is_extra(item: &str) -> bool { EXTRAS.contains(&item) }
fn item_label(item: &str) -> String { text(&format!("shared_config_item_{item}")) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SendState { Idle, Sending, Failed, Done }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SendKind { New, Changed, Gone }

impl SendKind {
    /// `None`: não é da principal para mandar; espera em "Falta decidir".
    fn of(kind: rules::Kind) -> Option<Self> {
        match kind {
            rules::Kind::OnlyMain => Some(Self::New),
            rules::Kind::Changed => Some(Self::Changed),
            rules::Kind::GoneHere => Some(Self::Gone),
            rules::Kind::OnlyHere | rules::Kind::GoneMain => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SendEntry {
    pub entry: String,
    pub name: String,
    pub about: String,
    pub kind: SendKind,
    pub state: SendState,
    /// Por que não entrou.
    pub reason: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SendRow { pub item: &'static str, pub name: String, pub text: String, pub state: SendState, pub entries: Vec<SendEntry> }

/// `Blocked`: não dá para enviar agora, e `reason` diz por quê.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewState { Main, Apart, Comparing, Blocked, Ready }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MachineSendView {
    pub state: ViewState,
    pub reason: String,
    pub main: String,
    pub machine: String,
    pub rows: Vec<SendRow>,
    /// Os tipos sem nada a enviar nem a decidir.
    pub equal: Vec<String>,
    /// O que só existe nela, ou foi apagado na principal: espera em "Falta decidir".
    pub decide: usize,
    /// Alguma diferença espera: em "Falta decidir" ela também pode ficar como está, ou valer a versão desta máquina.
    pub asks: bool,
    pub kept: usize,
    /// As contas e a aparência não foram comparadas.
    pub missed: bool,
    /// Os sites em que falta o login do Git para algo que falhou.
    pub sites: Vec<String>,
}

/// O que foi mandado daqui; `waiting` até o servidor aceitar.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Sent { pub kind: SendKind, pub waiting: bool, pub failed: String }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Extra { pub entry: String, pub kind: SendKind }

/// O que o app sabe e o servidor não conta.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct SendMemory {
    pub sent: BTreeMap<String, Sent>,
    /// `None`: ainda comparando; vazio também quando não deu para comparar.
    pub extras: Option<Vec<Extra>>,
    /// Por que não deu para comparar as contas e a aparência: sem isso, não são iguais nem diferentes.
    #[serde(default, rename = "extrasError")]
    pub extras_error: String,
}

fn counted(key: &str, count: usize) -> String {
    let number = count.to_string();
    tr_shared(&format!("main_machine_send_{key}_{}", if count == 1 { "one" } else { "many" }), &[("count", number.as_str())])
}

fn row_text(item: &str, state: SendState, entries: &[SendEntry], login: bool) -> String {
    let gender = if FEMININE.contains(&item) { "f" } else { "m" };
    let plugins = item == "claude_plugins";
    let count = |kind: SendKind| entries.iter().filter(|one| one.kind == kind && one.state != SendState::Done).count();
    let line = match state {
        SendState::Sending => return text(if plugins { "main_machine_send_installing" } else { "main_machine_send_sending" }),
        SendState::Failed => return text(if login { "main_machine_send_no_login" } else { "main_machine_send_not_in" }),
        SendState::Done => counted(&if plugins { "installed".to_owned() } else { format!("sent_{gender}") }, entries.len()),
        SendState::Idle => [(format!("new_{gender}"), count(SendKind::New)), ("changed".to_owned(), count(SendKind::Changed)), (format!("gone_{gender}"), count(SendKind::Gone))]
            .into_iter().filter(|(_, count)| *count > 0).map(|(key, count)| counted(&key, count)).collect::<Vec<_>>().join(", "),
    };
    if item == "claude_accounts" { tr_shared("main_machine_send_without_login", &[("text", line.as_str())]) } else { line }
}

/// Cada entrada, com o site sem login quando foi isso que a segurou.
fn entries_of(view: &View, memory: &SendMemory) -> Vec<(SendEntry, Option<String>)> {
    let row = |entry: &str, kind: SendKind, name: Option<&str>, about: &str| {
        let mine = memory.sent.get(entry);
        let sync = view.syncs.iter().find(|one| one.entry == entry);
        let differs = view.differences.iter().any(|one| one.entry == entry);
        let own = mine.map(|sent| sent.failed.as_str()).filter(|failed| !failed.is_empty());
        let waiting = mine.is_some_and(|sent| sent.waiting);
        let synced = sync.map(|sync| sync.state);
        let failed = own.is_some() || (!waiting && synced == Some(SyncState::Failed) && differs);
        let state = if waiting || synced == Some(SyncState::Sending) { SendState::Sending } else if failed { SendState::Failed }
            else if mine.is_some() && (!differs || synced == Some(SyncState::Done)) { SendState::Done } else { SendState::Idle };
        let code = sync.and_then(|sync| sync.code.as_deref()).filter(|_| failed && own.is_none()).unwrap_or_default();
        let told = sync.and_then(|sync| sync.detail.as_deref()).filter(|_| !code.is_empty());
        let item = item_of(entry);
        let found = SendEntry {
            entry: entry.to_owned(), about: about.to_owned(), kind, state,
            name: if is_extra(item) { entry.get(item.len() + 1..).unwrap_or_default().to_owned() } else { rules::entry_name(entry, name) },
            reason: if failed { own.map_or_else(|| rules::tap_text(code), str::to_owned) } else { String::new() },
            detail: rules::failure_detail(code, told),
        };
        (found, told.filter(|site| code == LOGIN && !site.is_empty()).map(str::to_owned))
    };
    let mut found: Vec<(SendEntry, Option<String>)> = view.differences.iter()
        .filter_map(|one| Some(row(&one.entry, SendKind::of(one.kind)?, one.name.as_deref(), one.about.as_deref().unwrap_or_default()))).collect();
    found.extend(memory.extras.iter().flatten().map(|extra| row(&extra.entry, extra.kind, None, "")));
    // Já chegou: sai das diferenças e continua na tela, para a pessoa ver que foi.
    let listed: HashSet<String> = found.iter().map(|(one, _)| one.entry.clone()).collect();
    found.extend(memory.sent.iter().filter(|(entry, _)| !listed.contains(*entry)).map(|(entry, sent)| row(entry, sent.kind, None, "")));
    found
}

/// A tela de uma máquina. `server`: o `ServerEntry::id` dela.
pub(crate) fn machine_send_view(servers: &[ServerEntry], reads: &Reads, remembered: Option<&Choice>, server: &str, memory: &SendMemory) -> Option<MachineSendView> {
    let progress = rules::progress(servers, reads, remembered, &[]);
    let choice = progress.choice.as_ref()?;
    let mine = progress.machines.iter().find(|one| one.server == server)?;
    let main = progress.machines.iter().find(|one| one.role == MachineRole::Main);
    let base = |state: ViewState, reason: String| MachineSendView {
        state, reason, main: main.map_or_else(|| choice.main.clone(), |main| main.name.clone()), machine: mine.name.clone(),
        rows: Vec::new(), equal: Vec::new(), decide: 0, asks: false, kept: 0, missed: !memory.extras_error.is_empty(), sites: Vec::new(),
    };
    let blocked = |reason: String| Some(base(ViewState::Blocked, reason));
    match mine.role {
        MachineRole::Main => return Some(base(ViewState::Main, String::new())),
        MachineRole::Apart => return Some(base(ViewState::Apart, String::new())),
        MachineRole::Receives => {}
    }
    let Some(read) = reads.get(server) else { return Some(base(ViewState::Comparing, String::new())) };
    let Some(view) = read.view().filter(|_| mine.state != MachineState::Unlinked) else { return blocked(mine.reason.clone()) };
    let old = |machine: &str| tr_shared("main_machine_send_old", &[("machine", machine)]);
    if !view.sends { return blocked(old(&mine.name)); }
    if let Some(main) = main && reads.get(&main.server).and_then(Read::view).is_some_and(|lead| !lead.sends) { return blocked(old(&main.name)); }
    if matches!(view.error.as_deref(), Some("main_machine_main_offline" | "main_machine_main_unreachable")) { return blocked(mine.reason.clone()); }
    if !view.compared || memory.extras.is_none() { return Some(base(ViewState::Comparing, String::new())); }
    let entries = entries_of(view, memory);
    let rows: Vec<SendRow> = ITEMS.into_iter().filter_map(|item| {
        let own: Vec<&(SendEntry, Option<String>)> = entries.iter().filter(|(one, _)| item_of(&one.entry) == item).collect();
        if own.is_empty() { return None; }
        let state = [SendState::Sending, SendState::Failed, SendState::Idle].into_iter().find(|state| own.iter().any(|(one, _)| one.state == *state)).unwrap_or(SendState::Done);
        let login = own.iter().any(|(_, site)| site.is_some());
        let entries: Vec<SendEntry> = own.into_iter().map(|(one, _)| one.clone()).collect();
        Some(SendRow { item, name: item_label(item), text: row_text(item, state, &entries, login), state, entries })
    }).collect();
    let waiting: Vec<&str> = view.differences.iter().filter(|one| SendKind::of(one.kind).is_none()).map(|one| one.entry.as_str()).collect();
    let other: HashSet<&str> = rows.iter().map(|row| row.item).chain(waiting.iter().map(|entry| item_of(entry))).chain(view.kept.iter().map(|entry| item_of(entry)))
        .chain(view.failures.iter().map(|failure| item_of(&failure.entry))).chain(EXTRAS.into_iter().filter(|_| !memory.extras_error.is_empty())).collect();
    let equal: Vec<String> = ITEMS.into_iter().filter(|item| !other.contains(item)).map(item_label).collect();
    let sites: BTreeSet<String> = entries.iter().filter_map(|(_, site)| site.clone()).collect();
    Some(MachineSendView { rows, equal, decide: waiting.len(), asks: !view.differences.is_empty(), kept: view.kept.len(), sites: sites.into_iter().collect(), ..base(ViewState::Ready, String::new()) })
}

/// Quantos tipos faltam numa máquina, para a lista: só o que o servidor dela já diz.
pub(crate) fn machine_send_count(reads: &Reads, server: &str) -> usize {
    let view = reads.get(server).and_then(Read::view).filter(|view| view.sends);
    view.into_iter().flat_map(|view| &view.differences).filter(|one| SendKind::of(one.kind).is_some()).map(|one| item_of(&one.entry)).collect::<HashSet<_>>().len()
}

/// Falta decidir algo que não é só mandar: o que só ela tem, o que a principal apagou ou as duas versões de uma coisa.
pub(crate) fn machine_decides(reads: &Reads, server: &str) -> bool {
    reads.get(server).and_then(Read::view).is_some_and(|view| view.differences.iter().any(|one| !view.sends || matches!(SendKind::of(one.kind), None | Some(SendKind::Changed))))
}

/// A última leitura dela diz que nada difere da principal.
pub(crate) fn machine_equal(reads: &Reads, server: &str) -> bool {
    reads.get(server).and_then(Read::view).is_some_and(|view| view.compared && view.differences.is_empty())
}

/// Algo ainda chega a esta máquina.
pub(crate) fn machine_receiving(reads: &Reads, server: &str) -> bool {
    reads.get(server).and_then(Read::view).is_some_and(|view| view.syncs.iter().any(|one| one.state == SyncState::Sending))
}

pub(crate) fn machine_send_count_text(count: usize) -> String { counted("count", count) }

// ---- O que vai ----

/// O que a pessoa marcou ou desmarcou; o resto vale como vem.
pub(crate) type SendPicks = HashMap<String, bool>;

/// O apagado lá e a aparência, que é gosto de cada tela, só vão se a pessoa marcar.
pub(crate) fn send_picked(one: &SendEntry, picks: &SendPicks) -> bool {
    picks.get(&one.entry).copied().unwrap_or(one.kind != SendKind::Gone && item_of(&one.entry) != "hangar_appearance")
}

/// Dá para marcar e enviar agora.
pub(crate) fn sendable(one: &SendEntry) -> bool { matches!(one.state, SendState::Idle | SendState::Failed) }

/// Conta ou aparência: vai pelo pacote, e não pelo pedido das diferenças.
pub(crate) fn send_extra(one: &SendEntry) -> bool { is_extra(item_of(&one.entry)) }

/// O que o botão envia: o que falta e o que falhou, se marcado.
pub(crate) fn send_chosen(view: &MachineSendView, picks: &SendPicks) -> Vec<SendEntry> {
    view.rows.iter().flat_map(|row| &row.entries).filter(|one| sendable(one) && send_picked(one, picks)).cloned().collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SendPhase { Comparing, Pending, Sending, Login, Failed, Done }

/// `logins`: algum login do Git está indo.
pub(crate) fn send_phase(view: &MachineSendView, logins: bool) -> SendPhase {
    let has = |state: SendState| view.rows.iter().any(|row| row.state == state);
    if view.state == ViewState::Comparing { SendPhase::Comparing } else if logins { SendPhase::Login } else if has(SendState::Sending) { SendPhase::Sending }
        else if has(SendState::Failed) { SendPhase::Failed } else if has(SendState::Idle) { SendPhase::Pending } else { SendPhase::Done }
}

/// O título e a frase embaixo dele.
pub(crate) fn send_headline(view: &MachineSendView, phase: SendPhase) -> (String, String) {
    let (main, machine) = (("main", view.main.as_str()), ("machine", view.machine.as_str()));
    match phase {
        SendPhase::Comparing => (text("main_machine_send_comparing"), tr_shared("main_machine_send_comparing_body", &[main, machine])),
        SendPhase::Pending => (counted("pending", view.rows.iter().filter(|row| row.state == SendState::Idle).count()),
            if view.decide > 0 { String::new() } else { tr_shared("main_machine_send_pending_body", &[main]) }),
        SendPhase::Sending => (text("main_machine_send_sending"), text("main_machine_send_sending_body")),
        SendPhase::Login => (text("main_machine_send_login_going"), if view.sites.is_empty() { String::new() } else { text("main_machine_send_login_going_body") }),
        SendPhase::Failed => {
            let failed: Vec<&SendEntry> = view.rows.iter().flat_map(|row| &row.entries).filter(|one| one.state == SendState::Failed).collect();
            let plugin = failed.len() == 1 && item_of(&failed[0].entry) == "claude_plugins";
            let body = if view.sites.is_empty() { text("main_machine_decide_partial_body") }
                else { tr_shared("main_machine_send_login_missing", &[machine, ("sites", and_list(&view.sites).as_str())]) };
            (text(if plugin { "main_machine_send_plugin_failed" } else { "main_machine_decide_partial" }), body)
        }
        SendPhase::Done => {
            let accounts = view.rows.iter().any(|row| row.item == "claude_accounts" && row.entries.iter().any(|one| one.kind == SendKind::New));
            (if view.decide > 0 || view.kept > 0 || view.missed { text("main_machine_send_all_sent") } else { tr_shared("main_machine_send_equal", &[main]) },
                if accounts { text("main_machine_send_account_login") } else if view.kept > 0 { counted("kept", view.kept) } else { String::new() })
        }
    }
}

/// O que a confirmação diz que vai mudar.
pub(crate) fn send_confirm_text(view: &MachineSendView, chosen: &[SendEntry], sites: &[String]) -> String {
    let names = |entries: &[&SendEntry]| {
        let items: Vec<&str> = entries.iter().map(|one| item_of(&one.entry)).collect();
        let count = |group: Group| items.iter().filter(|item| !is_extra(item) && Group::of(item) == group).count();
        let mut names: Vec<String> = Group::ALL.into_iter().filter(|group| count(*group) > 0).map(|group| rules::group_count(group, count(group))).collect();
        let accounts = items.iter().filter(|item| **item == "claude_accounts").count();
        if accounts > 0 { names.push(counted("account", accounts)); }
        if items.contains(&"hangar_appearance") { names.push(text("main_machine_send_appearance")); }
        and_list(&names)
    };
    let (change, enter): (Vec<&SendEntry>, Vec<&SendEntry>) = chosen.iter().partition(|one| one.kind == SendKind::Changed);
    let line = |key: &str, entries: &[&SendEntry]| (!entries.is_empty()).then(|| tr_shared(key, &[("names", names(entries).as_str())]));
    [line("main_machine_send_enter", &enter), line("main_machine_send_change", &change), (!sites.is_empty()).then(|| send_login_text(&view.machine, sites))]
        .into_iter().flatten().collect::<Vec<_>>().join(" ")
}

pub(crate) fn send_login_text(machine: &str, sites: &[String]) -> String {
    tr_shared("main_machine_send_login_body", &[("machine", machine), ("sites", and_list(sites).as_str())])
}

// ---- Pedidos ----

fn key_of(one: &SendEntry) -> &str { one.entry.get(item_of(&one.entry).len() + 1..).unwrap_or_default() }

/// As chaves de cada item do manifesto, com o hash.
fn hashes(manifest: &Value, item: &str) -> BTreeMap<String, String> {
    manifest["items"][item]["hashes"].as_object().into_iter().flatten().filter_map(|(key, hash)| Some((key.clone(), hash.as_str()?.to_owned()))).collect()
}

fn extras_between(from: &Value, to: &Value) -> Vec<Extra> {
    EXTRAS.into_iter().flat_map(|item| {
        let (ours, theirs) = (hashes(from, item), hashes(to, item));
        // Sem aparência guardada lá, não há app de computador para recebê-la.
        let receives = item != "hangar_appearance" || !theirs.is_empty();
        let list = |kind: SendKind| ours.iter().filter(|(key, hash)| match theirs.get(*key) { None => kind == SendKind::New, Some(there) => kind == SendKind::Changed && there != *hash })
            .map(|(key, _)| Extra { entry: format!("{item}/{key}"), kind }).collect::<Vec<_>>();
        if receives { [list(SendKind::New), list(SendKind::Changed)].concat() } else { Vec::new() }
    }).collect()
}

async fn read_manifest(entry: &ServerEntry) -> Result<Value, Failure> {
    let items = EXTRAS.join(",");
    rules::api_of(entry)?.server_read(&["config-sync", "manifest"], &[("items", items.as_str())], 60).await
}

/// As contas e a aparência em que as duas diferem. O que só a máquina tem não conta.
pub(crate) async fn read_send_extras(main: &ServerEntry, machine: &ServerEntry) -> Result<Vec<Extra>, String> {
    let (from, to) = futures::future::try_join(read_manifest(main), read_manifest(machine)).await.map_err(|error| request_error(&error))?;
    Ok(extras_between(&from, &to))
}

const LOST: [&str; 3] = ["config_sync_account_failed", "config_sync_account_not_hangar", "config_sync_invalid_entry"];

/// O motivo de cada escolhida que não entrou. A conta que ficou de fora só aparece no aviso: o item termina bem com as outras.
fn refused_in(report: &Value, chosen: &[&SendEntry]) -> BTreeMap<String, String> {
    chosen.iter().filter_map(|one| {
        let result = &report["items"][item_of(&one.entry)];
        let warnings = || result["warnings"].as_array().into_iter().flatten();
        let told: Vec<String> = if result["status"].as_str().is_some_and(|status| status != "failed") {
            let of_it = |params: &Value| [&params["account"], &params["entry"]].into_iter().any(|name| *name == key_of(one));
            let lost: Vec<String> = warnings().filter(|warning| LOST.iter().any(|code| warning["code"] == *code) && of_it(&warning["params"])).map(super::warning_text).collect();
            if lost.is_empty() { return None; }
            lost
        } else { warnings().map(super::warning_text).collect() };
        Some((one.entry.clone(), if told.is_empty() { text("main_machine_tap_failed") } else { told.join("\n") }))
    }).collect()
}

/// Leva as contas e a aparência escolhidas. Devolve o motivo de cada uma que não foi.
pub(crate) async fn send_extras(main: &ServerEntry, machine: &ServerEntry, chosen: &[SendEntry]) -> BTreeMap<String, String> {
    let extras: Vec<&SendEntry> = chosen.iter().filter(|one| send_extra(one)).collect();
    let mut keys: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for one in &extras { keys.entry(item_of(&one.entry)).or_default().push(key_of(one)); }
    if keys.is_empty() { return BTreeMap::new(); }
    let items = keys.keys().copied().collect::<Vec<_>>().join(",");
    let carry = async {
        let (from, to): (Api, Api) = (rules::api_of(main)?, rules::api_of(machine)?);
        to.config_sync_apply(&items, from.config_sync_bundle(&items, &json!(keys).to_string()).await?).await
    };
    match carry.await {
        Ok(report) => refused_in(&report, &extras),
        Err(error) => { let reason = request_error(&error); extras.iter().map(|one| (one.entry.clone(), reason.clone())).collect() }
    }
}

/// O pedido do que é da principal, com as versões que a pessoa viu. `None`: só contas e aparência, que vão pelo pacote.
pub(crate) fn send_body(reads: &Reads, server: &str, chosen: &[SendEntry]) -> Option<Value> {
    let view = reads.get(server).and_then(Read::view)?;
    let entries: Vec<Value> = chosen.iter().filter(|one| !send_extra(one)).map(|one| {
        let shown = view.differences.iter().find(|row| row.entry == one.entry);
        let mut row = json!({"entry": one.entry, "keep": rules::Keep::Main});
        match shown.and_then(|shown| shown.version.as_ref()) { Some(version) => row["version"] = json!(version), None => row["missing"] = json!(true) }
        if let Some(version) = shown.and_then(|shown| shown.main_version.as_ref()) { row["main_version"] = json!(version); }
        row
    }).collect();
    if entries.is_empty() { return None; }
    let mut body = json!({"entries": entries});
    if view.can_undo && let Some(batch) = rules::new_batch() { body["batch"] = json!(batch); }
    Some(body)
}

/// Manda o que é da principal só para esta máquina. Aceito, volta a leitura que já traz o envio andando.
pub(crate) async fn send_to_machine(machine: &ServerEntry, body: Value) -> Result<Read, String> {
    rules::ask(machine, Method::POST, &["differences", "send"], body).await.map_err(|error| request_error(&error))?;
    Ok(rules::read_one(machine).await)
}

/// O que ficou como estava volta a esperar a pessoa. Aceito, volta a leitura que já traz a pergunta.
pub(crate) async fn ask_kept(machine: &ServerEntry, kept: Vec<String>) -> Result<Read, String> {
    rules::ask(machine, Method::POST, &["differences", "ask"], json!({"entries": kept})).await.map_err(|error| request_error(&error))?;
    Ok(rules::read_one(machine).await)
}

pub(crate) fn kept_entries(reads: &Reads, server: &str) -> Vec<String> {
    reads.get(server).and_then(Read::view).map(|view| view.kept.clone()).unwrap_or_default()
}

/// Cada site e se o Git desta máquina tem login nele. Sem `sites`, os das lojas de plugins dela.
async fn git_sites(entry: &ServerEntry, sites: Option<&[String]>) -> Result<Vec<(String, bool)>, Failure> {
    let asked = sites.map(|sites| sites.join(","));
    let query: Vec<(&str, &str)> = asked.iter().map(|asked| ("sites", asked.as_str())).collect();
    let reply = rules::api_of(entry)?.server_read(&["main-machine", "git-login"], &query, READ_SECS).await?;
    Ok(reply["sites"].as_array().into_iter().flatten().filter_map(|row| Some((row["site"].as_str()?.to_owned(), row["ready"] == true))).collect())
}

/// Os sites em que a principal tem login do Git e a máquina não.
pub(crate) async fn read_git_logins(main: &ServerEntry, machine: &ServerEntry) -> Result<Vec<String>, String> {
    let failed = |error: Failure| request_error(&error);
    let known: Vec<String> = git_sites(main, None).await.map_err(failed)?.into_iter().filter(|(_, ready)| *ready).map(|(site, _)| site).collect();
    if known.is_empty() { return Ok(Vec::new()); }
    Ok(git_sites(machine, Some(&known)).await.map_err(failed)?.into_iter().filter(|(_, ready)| !*ready).map(|(site, _)| site).collect())
}

/// O Git das duas máquinas pode demorar a responder.
const LOGIN_SECS: u64 = 60;

async fn bring_git_login(machine: &ServerEntry, site: &str) -> Result<Value, Failure> {
    rules::api_of(machine)?.server_send(Method::POST, &["main-machine", "git-login"], Some(json!({"site": site})), LOGIN_SECS).await
}

/// A máquina busca os logins na principal; eles não passam por este app. Cada site com o motivo de não ter ido, ou vazio.
pub(crate) async fn bring_git_logins(machine: &ServerEntry, sites: &[String]) -> Vec<(String, String)> {
    let mut jobs = Vec::new();
    for site in sites { jobs.push(bring_git_login(machine, site)); }
    let replies = futures::future::join_all(jobs).await;
    sites.iter().cloned().zip(replies).map(|(site, reply)| (site, reply.err().map(|error| request_error(&error)).unwrap_or_default())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rules::tests::{list, said, setup};

    fn cases() -> Value { serde_json::from_str(include_str!("../../../packages/core/src/machineSend.fixtures.json")).unwrap() }
    fn case_of(name: &str) -> Value { list(&cases()["cases"]).iter().find(|case| case["name"] == name).unwrap().clone() }
    fn memory_of(case: &Value) -> SendMemory { serde_json::from_value(case["memory"].clone()).unwrap() }

    fn view_state(state: ViewState) -> &'static str {
        match state { ViewState::Main => "main", ViewState::Apart => "apart", ViewState::Comparing => "comparing", ViewState::Blocked => "blocked", ViewState::Ready => "ready" }
    }
    fn send_state(state: SendState) -> &'static str {
        match state { SendState::Idle => "idle", SendState::Sending => "sending", SendState::Failed => "failed", SendState::Done => "done" }
    }
    fn phase_name(phase: SendPhase) -> &'static str {
        match phase {
            SendPhase::Comparing => "comparing", SendPhase::Pending => "pending", SendPhase::Sending => "sending", SendPhase::Login => "login",
            SendPhase::Failed => "failed", SendPhase::Done => "done",
        }
    }

    #[test]
    fn what_is_missing_in_one_machine_as_in_core() {
        let or = |value: &Value, other: Value| if value.is_null() { other } else { value.clone() };
        for case in list(&cases()["cases"]) {
            let (name, server) = (&case["name"], case["server"].as_str().unwrap());
            let (servers, reads) = setup(&case["machines"]);
            let view = machine_send_view(&servers, &reads, None, server, &memory_of(case));
            assert_eq!(json!(view.as_ref().map(|view| view_state(view.state))), case["state"], "{name}");
            assert_eq!(json!(machine_send_count(&reads, server)), or(&case["count"], json!(0)), "{name}");
            assert_eq!(json!(machine_decides(&reads, server)), or(&case["decides"], json!(false)), "{name}");
            let Some(view) = view else { continue };
            if !case["reason"].is_null() { assert_eq!(view.reason, said(&case["reason"]), "{name}"); }
            assert_eq!(view.state == ViewState::Blocked, !view.reason.is_empty(), "{name}");
            let rows: Vec<Value> = view.rows.iter().map(|row| json!([row.item, send_state(row.state), row.text])).collect();
            let expected: Vec<Value> = case["rows"].as_array().into_iter().flatten()
                .map(|row| json!([row[0], row[1], list(&row[2]).iter().map(said).collect::<Vec<_>>().join(", ")])).collect();
            assert_eq!(rows, expected, "{name}");
            assert_eq!(json!([view.decide, view.kept, view.sites]), json!([or(&case["decide"], json!(0)), or(&case["kept"], json!(0)), or(&case["sites"], json!([]))]), "{name}");
            let picks: SendPicks = case["picks"].as_object().into_iter().flatten().map(|(entry, on)| (entry.clone(), on == true)).collect();
            let chosen: Vec<String> = send_chosen(&view, &picks).into_iter().map(|one| one.entry).collect();
            assert_eq!(json!(chosen), or(&case["chosen"], json!([])), "{name}");
            if case["phase"].is_null() { continue; }
            let phase = send_phase(&view, case["login"] == true);
            assert_eq!(json!(phase_name(phase)), case["phase"], "{name}");
            if !case["headline"].is_null() { assert_eq!(send_headline(&view, phase), (said(&case["headline"][0]), said(&case["headline"][1])), "{name}"); }
        }
    }

    #[test]
    fn the_confirmation_splits_what_goes_in_from_what_changes_and_names_the_site() {
        let case = case_of("what is missing, by type");
        let (servers, reads) = setup(&case["machines"]);
        let view = machine_send_view(&servers, &reads, None, "mesa", &memory_of(&case)).unwrap();
        let said = send_confirm_text(&view, &send_chosen(&view, &SendPicks::new()), &["git.exemplo.com".to_owned()]);
        assert!(said.contains(&send_login_text("mesa", &["git.exemplo.com".to_owned()])), "{said}");
        assert!(said.split(". ").count() >= 3, "{said}");
    }

    #[test]
    fn the_request_carries_the_versions_the_person_saw() {
        let case = case_of("what is missing, by type");
        let (servers, reads) = setup(&case["machines"]);
        let view = machine_send_view(&servers, &reads, None, "mesa", &memory_of(&case)).unwrap();
        assert_eq!(send_body(&reads, "mesa", &send_chosen(&view, &SendPicks::new())).unwrap()["entries"], json!([
            {"entry": "claude_skills/revisar", "keep": "main", "missing": true, "main_version": "a1"},
            {"entry": "claude_skills/publicar", "keep": "main", "version": "b1", "main_version": "b2"},
            {"entry": "claude_plugins/notas@loja", "keep": "main", "missing": true, "main_version": "c1"},
        ]));
    }

    #[test]
    fn an_account_that_stayed_out_is_named_even_when_the_rest_of_the_item_went_in() {
        let account = |name: &str| SendEntry { entry: format!("claude_accounts/{name}"), name: name.into(), about: String::new(), kind: SendKind::New, state: SendState::Idle, reason: String::new(), detail: String::new() };
        let (work, home) = (account("trabalho"), account("casa"));
        let report = json!({"items": {"claude_accounts": {"status": "applied", "warnings": [
            {"code": "config_sync_account_failed", "params": {"account": "trabalho", "error": "cheio"}}, {"code": "config_sync_account_needs_login", "params": {"account": "casa"}},
        ]}}});
        let refused = refused_in(&report, &[&work, &home]);
        assert_eq!(refused.keys().collect::<Vec<_>>(), ["claude_accounts/trabalho"]);
        assert_eq!(refused_in(&json!({"items": {}}), &[&home]).len(), 1);
    }

    #[test]
    fn appearance_only_shows_where_there_is_an_app_to_receive_it() {
        let from = json!({"items": {"hangar_appearance": {"hashes": {"theme": "a"}}, "claude_accounts": {"hashes": {"trabalho": "a", "casa": "b"}}}});
        let to = json!({"items": {"hangar_appearance": {"hashes": {}}, "claude_accounts": {"hashes": {"casa": "b"}}}});
        assert_eq!(extras_between(&from, &to), [Extra { entry: "claude_accounts/trabalho".into(), kind: SendKind::New }]);
    }
}
