//! As entradas (`item/chave`) que a comparação entre máquinas enxerga, o que cada versão conhece e o pacote só do pedido.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use hangar_config_bundle::{
    apply::{placement_hash, worktrees_hash},
    rules,
    source::Context,
};
pub use hangar_config_bundle::apply::{can_delete, landing, mirrored, place, put_back};
use hangar_core::path_markers::HEAVY_DIRS;
use hangar_main_machine::{Entry, Pair, Plan, Release, Side, Sides, load_state, update_state};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    bundle::{Bundle, Error, hash},
    describe, export,
    portable::{self, Portable, SERVICES},
    runtime,
};

const PREFS: &str = "hangar_prefs";
const KEYS: &str = "api_keys";
const SETTINGS: &str = "hangar_settings";
pub(super) const BINDING: &str = "binding/";
const SEMANTIC: &str = "binding/memory_semantic";
const SERVICE: &str = "service:";

/// O que esta máquina tem agora. Vai à outra ponta e volta para `compare`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub sides: Sides,
    /// O hash sem a permissão de execução, só das entradas em que ele é outro.
    pub plain: BTreeMap<Entry, String>,
    /// As preferências e os ajustes que esta versão conhece, tenham valor ou não.
    pub known: BTreeSet<Entry>,
    /// Os campos que cada serviço leva: serviço com campo que o outro lado não conhece fica retido.
    pub fields: BTreeMap<Entry, BTreeSet<Entry>>,
    /// Os scripts que cada hook e cada MCP leva junto.
    pub carries: BTreeMap<Entry, BTreeSet<Entry>>,
    /// O código do que não deu para ler, por entrada ou item.
    pub unread: BTreeMap<Entry, String>,
    /// O nome que a pessoa deu a cada chave de API: o id não diz nada na tela.
    pub names: BTreeMap<Entry, String>,
    /// O que cada entrada faz, quando ela diz.
    pub about: BTreeMap<Entry, String>,
    /// Variáveis, MCP e tabelas do Codex com endereço que só existe nesta máquina ou na rede dela.
    pub local: BTreeSet<Entry>,
    pub exec_unknown: bool,
}

impl Snapshot {
    fn unread(&mut self, entry: &str, code: &str) {
        self.sides.insert(entry.to_owned(), Side::Unread);
        self.unread.insert(entry.to_owned(), code.to_owned());
    }
    fn present(&mut self, entry: String, hash: String) {
        self.sides.insert(entry, Side::Present(hash));
    }
    fn hash(&self, entry: &str, plain: bool) -> Option<&String> {
        match self.sides.get(entry) {
            Some(Side::Present(full)) => Some(self.plain.get(entry).filter(|_| plain).unwrap_or(full)),
            _ => None,
        }
    }
}

/// Lê os itens pedidos. Falha de leitura vira `Unread` na entrada (ou no item), nunca ausência. Lê disco e pode
/// migrar o cadastro de chaves: fora da thread assíncrona.
pub fn snapshot(ctx: &Context, items: &[&str]) -> Snapshot {
    let mut snapshot = Snapshot { exec_unknown: ctx.exec_unknown, ..Default::default() };
    for item in items {
        let read = match *item {
            PREFS => preferences(ctx, &mut snapshot),
            "engines" => export::read_json(&ctx.engines)
                .map(|values| values_of(ctx, item, values.as_object().cloned().unwrap_or_default(), &mut snapshot)),
            KEYS | SETTINGS => owned_values(ctx, item).map(|values| values_of(ctx, item, values, &mut snapshot)),
            "claude_instructions" | "claude_skills" | "claude_agents" => files(ctx, item, &mut snapshot),
            _ => others(ctx, item, &mut snapshot),
        };
        if let Err(error) = read {
            snapshot.unread(item, error.code);
        }
    }
    if items.contains(&SETTINGS)
        && let Some(owners) = &ctx.owners
    {
        snapshot.known.extend(owners.known_settings().into_iter().map(|key| format!("{SETTINGS}/{key}")));
    }
    snapshot
}

fn preferences(ctx: &Context, snapshot: &mut Snapshot) -> Result<(), Error> {
    snapshot.known.extend(portable::known_prefs().map(|key| format!("{PREFS}/{key}")));
    // Antes das preferências: a migração do cadastro pode regravá-las.
    let bindings = bindings(ctx);
    let current = read_file(&ctx.preferences)?;
    let resets = resets(ctx)?;
    // Quem grava por fora de `POST /api/config` não limpa o registro: velho, ele mandaria o padrão se o arquivo fosse recriado.
    let chosen: Map<String, Value> = resets
        .iter()
        .filter_map(|entry| current.get_key_value(entry.strip_prefix("hangar_prefs/")?))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    if !chosen.is_empty() {
        note_resets(Path::new(&ctx.roots.home), &ctx.preferences, &chosen, &BTreeSet::new())?;
    }
    for (key, value) in current.iter().filter(|(key, _)| portable::plain_pref(key)) {
        snapshot.present(format!("{PREFS}/{key}"), hash(&portable::canon_pref(key, value, &ctx.roots)));
    }
    for entry in resets {
        if entry.strip_prefix("hangar_prefs/").is_some_and(|key| portable::plain_pref(key) && !current.contains_key(key)) {
            snapshot.present(entry, portable::reset_hash());
        }
    }
    for service in &SERVICES {
        let entry = service_entry(service.name);
        let bindings = match &bindings {
            Ok(bindings) => bindings,
            Err(error) => {
                snapshot.unread(&entry, error.code);
                continue;
            }
        };
        match portable::portable(service, &current, binding_of(service, bindings), &ctx.roots) {
            Portable::Absent => {}
            Portable::Stays => {
                snapshot.sides.insert(entry, Side::Retained);
            }
            Portable::Value(value) => {
                snapshot.fields.insert(entry.clone(), portable::recorded_fields(&value));
                snapshot.present(entry, hash(&value));
            }
        }
    }
    for (key, read) in [("worktrees", worktrees_hash(ctx)), ("placement", placement_hash(ctx))] {
        let entry = format!("{PREFS}/{key}");
        match read {
            Ok(Some(hash)) => snapshot.present(entry, hash),
            Ok(None) => {}
            Err(error) => snapshot.unread(&entry, error.code),
        }
    }
    Ok(())
}

fn values_of(ctx: &Context, item: &str, values: Map<String, Value>, snapshot: &mut Snapshot) {
    for (key, value) in values {
        let entry = format!("{item}/{key}");
        if let Some(name) = value["name"].as_str().filter(|_| item == KEYS) {
            snapshot.names.insert(entry.clone(), name.to_owned());
        }
        if portable::stays(item, &key, &value) {
            snapshot.sides.insert(entry, Side::Retained);
        } else {
            snapshot.present(entry, hash(&export::canon(&value, &ctx.roots)));
        }
    }
}

/// Um item de pastas e arquivos aberto, para ler só as entradas que interessam.
pub struct Folder<'a> {
    ctx: &'a Context,
    item: &'a str,
    members: export::Members,
}

impl<'a> Folder<'a> {
    pub fn open(ctx: &'a Context, item: &'a str) -> Result<Self, Error> {
        Ok(Self { ctx, item, members: export::members(ctx, item)? })
    }
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.members.names()
    }
    /// O retrato só desta entrada.
    pub fn read(&self, name: &str) -> Snapshot {
        let mut snapshot = Snapshot::default();
        self.read_into(name, &mut snapshot);
        snapshot
    }
    fn read_into(&self, name: &str, snapshot: &mut Snapshot) {
        let entry = format!("{}/{name}", self.item);
        match self.members.fingerprint(self.ctx, self.item, name) {
            Ok(Some(print)) => {
                if print.plain != print.full {
                    snapshot.plain.insert(entry.clone(), print.plain);
                }
                if let Some(about) = self.members.about(name) {
                    snapshot.about.insert(entry.clone(), about);
                }
                snapshot.present(entry, print.full);
            }
            Ok(None) => {}
            Err(error) => snapshot.unread(&entry, error.code),
        }
    }
}

fn files(ctx: &Context, item: &str, snapshot: &mut Snapshot) -> Result<(), Error> {
    let folder = Folder::open(ctx, item)?;
    for name in folder.names() {
        folder.read_into(name, snapshot);
    }
    Ok(())
}

/// O script que uma entrada de arquivos já leva: seria a mesma coisa duas vezes na lista.
fn has_own_entry(ctx: &Context, key: &str) -> bool {
    let key = key.replace('\\', "/");
    let Some(path) = key.strip_prefix("ref:⟦CLAUDE⟧/").filter(|path| !path.split('/').any(|part| HEAVY_DIRS.contains(&part))) else {
        return false;
    };
    let item = match path.split('/').next() {
        Some("hooks") => "claude_hooks",
        Some("skills") => "claude_skills",
        Some("agents" | "commands" | "output-styles") => "claude_agents",
        Some(folder) if rules::FOLDERS.contains(&folder) => rules::ITEM,
        _ => return false,
    };
    let inside = |name: &String| path.strip_prefix(name.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    export::members(ctx, item).is_ok_and(|members| members.names().any(inside))
}

/// Tira das diferenças o script que só um lado tem e que chega junto com quem o usa. Sozinho, ele seria gravado onde
/// ninguém o usa, e a conferência não o acharia. Vale também para o que viria sozinho da principal.
pub fn hide_carried(plan: &mut Plan, here: &Snapshot, main: &Snapshot, compared: &Compared, ignored: &BTreeMap<Entry, Pair>) {
    let listed = plan.differences.iter().map(|found| &found.entry);
    let returned = plan.returned.iter().map(|(entry, _)| entry);
    let coming = plan.releases.iter().map(|(entry, ..)| entry).chain(&plan.led).chain(returned);
    let open: BTreeSet<Entry> = listed.chain(coming).chain(ignored.keys()).cloned().collect();
    let alone = |entry: &Entry| {
        let of = match (compared.here.get(entry), compared.main.get(entry)) {
            (Some(_), None) => here,
            (None, Some(_)) => main,
            _ => return true,
        };
        // A pessoa já decidiu sobre o próprio script: é nesta linha que ela volta atrás.
        if ignored.contains_key(entry) {
            return true;
        }
        let mut users = of.carries.iter().filter(|(_, scripts)| scripts.contains(entry)).map(|(user, _)| user).peekable();
        users.peek().is_none() || !users.all(|user| compared.here.get(user) != compared.main.get(user) && open.contains(user))
    };
    plan.differences.retain(|found| alone(&found.entry));
    plan.led.retain(alone);
}

/// Os itens que saem só da principal: valem os hashes do manifesto da cópia manual.
fn others(ctx: &Context, item: &str, snapshot: &mut Snapshot) -> Result<(), Error> {
    let bundle = export::export(ctx, &[item.to_owned()], None, false)?;
    for entry in &bundle.unread {
        snapshot.unread(entry, "config_sync_unreadable");
    }
    let Some(data) = bundle.items.get(item) else { return Ok(()) };
    for (key, full) in data["hashes"].as_object().into_iter().flatten() {
        if key.starts_with("ref:") && has_own_entry(ctx, key) {
            continue;
        }
        let entry = format!("{item}/{key}");
        let Some(full) = full.as_str().filter(|_| !snapshot.unread.contains_key(&entry)) else { continue };
        if let Some(plain) = data["entries"][key]["plain"].as_str().filter(|plain| *plain != full) {
            snapshot.plain.insert(entry.clone(), plain.to_owned());
        }
        if let Some(about) = data["descriptions"][key].as_str().and_then(describe::about) {
            snapshot.about.insert(entry.clone(), about);
        }
        let value = match item {
            "claude_env" => &data["env"][key],
            "claude_mcp" => &data["servers"][key],
            "codex" => &data["config"][key.strip_prefix("config:").unwrap_or(key)],
            _ => &Value::Null,
        };
        if has_local_url(value) {
            snapshot.local.insert(entry.clone());
        }
        snapshot.present(entry, full.to_owned());
    }
    if item == "claude_plugins" {
        export::without_missing_plugins(ctx, &mut snapshot.sides)?;
    }
    if data["refs"].as_object().is_some_and(|refs| !refs.is_empty()) {
        let users = data["hashes"].as_object().into_iter().flatten().map(|(key, _)| key);
        for key in users.filter(|key| !key.starts_with("ref:") && !key.starts_with("hooks/")) {
            let only = Map::from_iter([(item.to_owned(), json!([key]))]);
            let alone = export::export(ctx, &[item.to_owned()], Some(&only), false)?;
            let Some(alone) = alone.items.get(item) else { continue };
            let scripts = alone["refs"].as_object().into_iter().flatten();
            let scripts: BTreeSet<Entry> = scripts.map(|(marked, _)| format!("{item}/ref:{marked}")).collect();
            // O hook e o MCP não se descrevem: vale o que o script deles diz.
            let told = alone["descriptions"].as_object().into_iter().flatten().filter(|(of, _)| of.starts_with("ref:"));
            if let Some(about) = told.filter_map(|(_, text)| describe::about(text.as_str()?)).next() {
                snapshot.about.entry(format!("{item}/{key}")).or_insert(about);
            }
            if !scripts.is_empty() {
                snapshot.carries.insert(format!("{item}/{key}"), scripts);
            }
        }
    }
    Ok(())
}

fn has_local_url(value: &Value) -> bool {
    match value {
        Value::String(text) => {
            // `--url=http://localhost:3000` e `HTTPS_PROXY=127.0.0.1:8080` também são endereços.
            let value = text.split_once('=').map_or(text.as_str(), |(_, value)| value);
            let port = value.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_ok());
            [text, value].into_iter().any(portable::local_url) || port && portable::local_url(&format!("http://{value}"))
        }
        Value::Array(all) => all.iter().any(has_local_url),
        Value::Object(all) => all.values().any(has_local_url),
        _ => false,
    }
}

/// O que cada lado tem, já nos termos que os dois entendem.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compared {
    pub here: Sides,
    pub main: Sides,
    pub released: BTreeMap<Entry, Release>,
}

/// Acerta os dois retratos para `hangar_main_machine::plan`: sem a permissão de execução quando um dos lados não a
/// enxerga, e retido o que a versão de um deles não conhece.
pub fn compare(here: &Snapshot, main: &Snapshot, released: &BTreeMap<Entry, Release>) -> Compared {
    let plain = here.exec_unknown || main.exec_unknown;
    let sides = |of: &Snapshot, other: &Snapshot| -> Sides {
        of.sides
            .iter()
            .map(|(entry, side)| {
                let side = match (side, of.hash(entry, plain)) {
                    (Side::Present(_), _) if unknown(entry, of.fields.get(entry), &other.known) => Side::Retained,
                    (Side::Present(_), Some(hash)) => Side::Present(hash.clone()),
                    (side, _) => side.clone(),
                };
                (entry.clone(), side)
            })
            .collect()
    };
    let released = released
        .iter()
        .map(|(entry, release)| {
            let mut release = release.clone();
            if release.hash.is_some() && release.hash.as_ref() == main.hash(entry, false) {
                release.hash = main.hash(entry, plain).cloned();
            }
            // Quem mandou apagar pode ter o mesmo conteúdo com outra permissão de execução.
            let forms = [here.hash(entry, false), here.hash(entry, true)];
            if forms.iter().flatten().any(|hash| release.seen.contains(*hash)) {
                release.seen.extend(forms.into_iter().flatten().cloned());
            }
            (entry.clone(), release)
        })
        .collect();
    Compared { here: sides(here, main), main: sides(main, here), released }
}

fn unknown(entry: &str, fields: Option<&BTreeSet<Entry>>, known: &BTreeSet<Entry>) -> bool {
    if let Some(fields) = fields {
        return !fields.is_subset(known);
    }
    // O escopo de um padrão de sessão é livre: quem recebe confere o valor.
    let listed = entry.starts_with("hangar_prefs/")
        || entry.strip_prefix("hangar_settings/").is_some_and(|key| !key.starts_with("defaults:"));
    listed && !known.contains(entry)
}

/// Os itens e as chaves de um pedido de entradas, no formato de `GET /api/config-sync/bundle`.
pub fn request<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> (Vec<String>, Map<String, Value>) {
    let mut keys = Map::new();
    for (item, key) in entries.into_iter().filter_map(|entry| entry.split_once('/')) {
        keys.entry(item).or_insert_with(|| json!([])).as_array_mut().unwrap().push(json!(key));
    }
    (keys.keys().cloned().collect(), keys)
}

/// O pacote só com as entradas pedidas. A que sumiu depois do retrato fica fora dele, ou vai marcada em `defaults`, e
/// `run_entries` a recusa. A chave de API e os serviços que a usam vão no mesmo pacote: o serviço que não veio recebe o
/// segredo novo na hora, e o hash dele muda.
pub fn pack(ctx: &Context, entries: &BTreeSet<Entry>) -> Result<Bundle, Error> {
    let (items, keys) = request(entries);
    export::export(ctx, &items, Some(&keys), true)
}

/// O pacote de uma entrada só, para esta máquina guardar e devolver depois. O teto é o de abrir, e não o da rede.
pub fn keep(ctx: &Context, entry: &str) -> Result<Bundle, Error> {
    let entries = [entry.to_owned()];
    let (items, keys) = request(&entries);
    let bundle = export::export(ctx, &items, Some(&keys), false)?;
    if !bundle.unread.is_empty() {
        return Err(Error::new("config_sync_unreadable", "entrada ilegível", json!({"entry":entry})));
    }
    if bundle.files.values().map(|blob| blob.data.len() as u64).sum::<u64>() > super::bundle::MAX_UNPACKED {
        return Err(Error::new("config_sync_bundle_too_big", "entrada maior que o teto", json!({"entry":entry})));
    }
    Ok(bundle)
}

/// Na primeira comparação com uma principal, antes dela: a chave que as duas têm passa a usar o id de lá. `bundle` traz
/// o item `api_keys` da principal.
pub fn adopt_keys(ctx: &Context, bundle: &Bundle) -> Result<(), Error> {
    match bundle.items.get(KEYS).and_then(|data| data["values"].as_object()) {
        Some(keys) => ctx.owners()?.adopt_key_ids(keys),
        None => Ok(()),
    }
}

/// As preferências que a pessoa devolveu ao padrão (`remove`) ou voltou a escolher (`changes`), pelo que ficou no disco:
/// a gravação pode falhar antes ou depois dele. Serviço com chave nunca entra.
pub fn note_resets(
    home: &Path,
    preferences: &Path,
    changes: &Map<String, Value>,
    remove: &BTreeSet<String>,
) -> Result<(), Error> {
    let touched: BTreeSet<&String> = changes.keys().chain(remove).filter(|key| portable::plain_pref(key)).collect();
    let resetting = touched.iter().any(|key| remove.contains(*key));
    if touched.is_empty() || (!resetting && load_state(home)?.resets.is_empty()) {
        return Ok(());
    }
    update_state(home, |state| -> Result<(), Error> {
        let saved = read_file(preferences)?;
        for key in touched {
            let entry = format!("{PREFS}/{key}");
            if saved.contains_key(key) {
                state.resets.remove(&entry);
            } else if remove.contains(key) {
                state.resets.insert(entry);
            }
        }
        Ok(())
    })?
}

pub(super) fn service_entry(name: &str) -> Entry {
    format!("{PREFS}/{SERVICE}{name}")
}
pub(super) fn service_of(key: &str) -> Option<&'static portable::Service> {
    key.strip_prefix(SERVICE).and_then(portable::service)
}
pub(super) fn binding_of<'a>(service: &portable::Service, bindings: &'a Map<String, Value>) -> Option<&'a str> {
    bindings.get(&format!("{BINDING}{}", service.feature?))?.as_str()
}
pub(super) fn resets(ctx: &Context) -> Result<BTreeSet<Entry>, Error> {
    load_state(Path::new(&ctx.roots.home)).map(|state| state.resets).map_err(Into::into)
}
fn read_file(path: &Path) -> Result<Map<String, Value>, Error> {
    runtime::read_file(path)
        .map_err(|error| Error::new("config_sync_unreadable", error.message, json!({"entry":"runtime-config.json"})))
}
/// Fora do servidor não há cadastro, e nenhum serviço tem vínculo.
fn bindings(ctx: &Context) -> Result<Map<String, Value>, Error> {
    ctx.owners.as_ref().map_or_else(|| Ok(Map::new()), |owners| owners.read(KEYS))
}
/// `api_keys` e `hangar_settings` com o que pode sair daqui; os outros vínculos vão com o serviço ou são desta máquina.
pub(super) fn owned_values(ctx: &Context, item: &str) -> Result<Map<String, Value>, Error> {
    let mut values = ctx.owners()?.read(item)?;
    if item == KEYS {
        values.retain(|key, _| !key.starts_with(BINDING) || key == SEMANTIC);
    }
    Ok(values)
}

/// Os vínculos, quando o pedido leva algum serviço.
pub(super) fn requested_services(ctx: &Context, keep: &[String]) -> Result<Option<Map<String, Value>>, Error> {
    if keep.iter().any(|key| service_of(key).is_some()) { bindings(ctx).map(Some) } else { Ok(None) }
}
/// O que o pacote leva a mais quando o pedido nomeia as entradas: serviços inteiros e preferências devolvidas ao padrão.
pub(super) fn add_requested(
    ctx: &Context,
    keep: &[String],
    bindings: Option<Map<String, Value>>,
    current: &Map<String, Value>,
    data: &mut Value,
) -> Result<(), Error> {
    if let Some(bindings) = bindings {
        for service in keep.iter().filter_map(|key| service_of(key)) {
            if let Portable::Value(value) =
                portable::portable(service, current, binding_of(service, &bindings), &ctx.roots)
            {
                data["services"][service.name] = value;
            }
        }
    }
    let absent: Vec<_> = keep.iter().filter(|key| portable::plain_pref(key) && !current.contains_key(*key)).collect();
    if !absent.is_empty() {
        let resets = resets(ctx)?;
        let absent: Vec<_> = absent.into_iter().filter(|key| resets.contains(&format!("{PREFS}/{key}"))).collect();
        data["resets"] = json!(absent);
    }
    Ok(())
}
