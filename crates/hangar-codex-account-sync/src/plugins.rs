//! Replica apenas os plugins gerenciados pela conta de origem.
use crate::{Paths, hash, issue};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub use crate::ConfigPlan;
pub use futures_util::future::BoxFuture;
/// Trecho do stderr do Codex quando o marketplace já existe com outra origem.
pub const ORPHAN_MARKETPLACE: &str = "is already added from a different source";

#[derive(Debug, Clone)]
pub struct NativeError {
    pub kind: String,
    pub stderr: String,
}
pub struct Inventory {
    pub plugins: Vec<Value>,
    pub marketplaces: Vec<Value>,
}

/// A implementação isola cada comando na conta indicada e conserva o escritor nativo do TOML.
pub trait PluginsNative: Sync {
    fn inventory<'a>(&'a self, account: &'a Path) -> BoxFuture<'a, Result<Inventory, NativeError>>;
    fn plugins<'a>(&'a self, account: &'a Path) -> BoxFuture<'a, Result<Vec<Value>, NativeError>>;
    fn marketplaces<'a>(
        &'a self,
        account: &'a Path,
    ) -> BoxFuture<'a, Result<Vec<Value>, NativeError>>;
    fn cli<'a>(
        &'a self,
        account: &'a Path,
        args: &'a [String],
    ) -> BoxFuture<'a, Result<Value, NativeError>>;
    fn install<'a>(
        &'a self,
        account: &'a Path,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Value, NativeError>>;
    fn parse_toml(&self, text: &str) -> Result<Value, String>;
    fn edit_config<'a>(
        &'a self,
        path: &'a Path,
        backups: &'a Path,
        work: &'a Path,
        plan: &'a mut ConfigPlan<'_>,
    ) -> BoxFuture<'a, Result<(), String>>;
    fn adapt_hooks<'a>(
        &'a self,
        account: &'a Path,
        root: &'a Path,
        backups: &'a Path,
    ) -> BoxFuture<'a, Result<(), String>>;
    fn trust<'a>(
        &'a self,
        account: &'a Path,
        approve: bool,
    ) -> BoxFuture<'a, Result<Option<bool>, String>>;
}

fn text<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}
fn bundled_path(raw: &str) -> bool {
    let parts: Vec<_> = Path::new(raw).components().map(|p| p.as_os_str()).collect();
    parts.contains(&std::ffi::OsStr::new(".tmp"))
        && parts.contains(&std::ffi::OsStr::new("bundled-marketplaces"))
}
fn bundled_name(raw: &str, item: &Value) -> Option<String> {
    for field in ["marketplace", "marketplaceName", "name"] {
        if let Some(value) = text(item, field) {
            return Some(value.into());
        }
    }
    let mut parts = Path::new(raw).components();
    parts.find(|p| p.as_os_str() == "bundled-marketplaces")?;
    parts
        .next()
        .map(|p| p.as_os_str().to_string_lossy().into_owned())
}
fn normalized_manifest(previous: &Value) -> Value {
    let previous = previous.get("manifest").unwrap_or(previous);
    let mut result = json!({"marketplaces":{},"plugins":{}});
    for field in ["marketplaces", "plugins"] {
        let Some(items) = previous.get(field).and_then(Value::as_object) else {
            continue;
        };
        let mut items = items.clone();
        for item in items.values_mut() {
            if !item.is_object() {
                continue;
            }
            if let Some(raw) = item
                .pointer("/marketplaceSource/source")
                .and_then(Value::as_str)
                .filter(|p| bundled_path(p))
            {
                item["marketplaceSource"] =
                    json!({"sourceType":"bundled","name":bundled_name(raw,item)});
            }
            if item.pointer("/origem/type").and_then(Value::as_str) == Some("local") {
                if let Some(raw) = item
                    .pointer("/origem/source")
                    .and_then(Value::as_str)
                    .filter(|p| bundled_path(p))
                {
                    item["origem"] = json!({"type":"bundled","source":bundled_name(raw,item)});
                }
            }
            if text(item, "root").is_some_and(bundled_path) {
                item.as_object_mut().unwrap().remove("root");
            }
        }
        result[field] = Value::Object(items);
    }
    result
}

fn resolved(path: &Path) -> Result<PathBuf, String> {
    if let Ok(path) = std::fs::canonicalize(path) {
        return Ok(hangar_core::fs::without_verbatim(path));
    }
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut tail = Vec::new();
    let mut parent = absolute.as_path();
    while !parent.exists() {
        let name = parent.file_name().ok_or("Caminho inválido")?;
        tail.push(name.to_owned());
        parent = parent.parent().ok_or("Caminho inválido")?;
    }
    let mut result = hangar_core::fs::without_verbatim(
        std::fs::canonicalize(parent).map_err(|e| e.to_string())?,
    );
    for name in tail.into_iter().rev() {
        result.push(name);
    }
    Ok(result)
}
fn local_identity(path: PathBuf) -> String {
    let path = hangar_core::fs::without_verbatim(path)
        .to_string_lossy()
        .into_owned();
    if cfg!(windows) {
        path.replace('/', "\\").to_lowercase()
    } else {
        path
    }
}
fn origin(value: &Value, home: &Path) -> Option<(String, String)> {
    let source = value
        .get("marketplaceSource")
        .filter(|v| v.is_object())
        .unwrap_or(value);
    let Some(kind) = text(source, "sourceType").or_else(|| text(source, "source_type")) else {
        return root_origin(value);
    };
    if kind == "bundled" {
        return text(source, "name")
            .or_else(|| text(value, "marketplaceName"))
            .or_else(|| text(value, "name"))
            .map(|name| ("bundled".into(), name.into()));
    }
    let raw = text(source, "source")?;
    if bundled_path(raw) {
        return Some((
            "bundled".into(),
            text(value, "marketplaceName")
                .or_else(|| text(value, "name"))
                .unwrap_or("")
                .into(),
        ));
    }
    if matches!(kind, "local" | "directory") {
        let path = if raw == "~" {
            home.to_owned()
        } else if let Some(suffix) = raw.strip_prefix("~/") {
            home.join(suffix)
        } else {
            PathBuf::from(raw)
        };
        return Some(("local".into(), local_identity(resolved(&path).ok()?)));
    }
    if matches!(kind, "git" | "github") {
        let pair = if let Some(raw) = raw.strip_prefix("git@") {
            raw.split_once(':')
                .map(|(h, p)| (h.to_owned(), p.to_owned()))
        } else {
            reqwest::Url::parse(raw).ok().and_then(|url| {
                Some((
                    url.host_str()?.to_owned(),
                    url.path().trim_start_matches('/').to_owned(),
                ))
            })
        };
        if let Some((host, repo)) = pair.filter(|(h, p)| !h.is_empty() && !p.is_empty()) {
            return Some((
                "git".into(),
                format!(
                    "{}/{}",
                    host.to_lowercase(),
                    repo.trim_end_matches('/').trim_end_matches(".git")
                ),
            ));
        }
    }
    Some((kind.into(), raw.into()))
}
// No Windows, o Codex lista os catálogos dele só com a pasta. A pasta `.tmp` é privada da conta e não identifica a origem.
fn root_origin(value: &Value) -> Option<(String, String)> {
    let raw = text(value, "root")?;
    if bundled_path(raw) {
        return Some(("bundled".into(), bundled_name(raw, value)?));
    }
    let path = Path::new(raw);
    if !path.is_absolute() || path.components().any(|part| part.as_os_str() == ".tmp") {
        return None;
    }
    Some(("local".into(), local_identity(resolved(path).ok()?)))
}
fn plugin_origin(value: &Value, home: &Path) -> Option<(String, String)> {
    origin(value, home).or_else(|| {
        let source = value.get("source")?;
        (text(source, "source") == Some("remote"))
            .then(|| text(source, "id").map(|id| ("remote".into(), id.into())))
            .flatten()
    })
}
fn old_origin(value: &Value, home: &Path) -> Option<(String, String)> {
    if let (Some(kind), Some(raw)) = (
        value.pointer("/origem/type").and_then(Value::as_str),
        value.pointer("/origem/source").and_then(Value::as_str),
    ) {
        if kind == "local" && bundled_path(raw) {
            return bundled_name(raw, value).map(|n| ("bundled".into(), n));
        }
        if kind == "local" {
            return Some((kind.into(), local_identity(PathBuf::from(raw))));
        }
        return Some((kind.into(), raw.into()));
    }
    origin(value, home)
}
fn market_name<'a>(id: &'a str, value: &'a Value) -> &'a str {
    text(value, "marketplaceName")
        .unwrap_or_else(|| id.rsplit_once('@').map(|(_, m)| m).unwrap_or("unknown"))
}
fn plugin_name<'a>(id: &'a str, value: &'a Value) -> &'a str {
    text(value, "name").unwrap_or_else(|| id.split_once('@').map(|(n, _)| n).unwrap_or(id))
}
fn plugin_map(items: Vec<Value>) -> Result<BTreeMap<String, Value>, NativeError> {
    let mut result = BTreeMap::new();
    for item in items {
        let id = text(&item, "pluginId").filter(|id| id.contains('@'));
        if id.is_none() || text(&item, "version").is_none() || !item["enabled"].is_boolean() {
            return Err(invalid_inventory());
        }
        if result.insert(id.unwrap().into(), item).is_some() {
            return Err(invalid_inventory());
        }
    }
    Ok(result)
}
fn marketplace_map(items: Vec<Value>) -> Result<BTreeMap<String, Value>, NativeError> {
    let mut result = BTreeMap::new();
    for item in items {
        let name = text(&item, "name")
            .ok_or_else(invalid_inventory)?
            .to_owned();
        if result.insert(name, item).is_some() {
            return Err(invalid_inventory());
        }
    }
    Ok(result)
}
fn invalid_inventory() -> NativeError {
    NativeError {
        kind: "ValueError".into(),
        stderr: String::new(),
    }
}
fn config(native: &impl PluginsNative, account: &Path) -> Result<Value, String> {
    let path = account.join("config.toml");
    if !path.is_file() {
        return Ok(json!({}));
    }
    native.parse_toml(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
}
// Mesma pasta do `estado.json`; recusada (link simbólico, caminho que não resolve) vira pendência.
fn private_dir(paths: &Paths<'_>) -> Result<PathBuf, String> {
    crate::storage::private(*paths, false).map_err(|_| "Pasta privada da conta inválida".into())
}
fn cache_path(account: &Path, item: &Value) -> PathBuf {
    if let Some(raw) = item.pointer("/source/path").and_then(Value::as_str) {
        if let (Ok(path), Ok(cache)) = (
            resolved(Path::new(raw)),
            resolved(&account.join("plugins/cache")),
        ) {
            if path.starts_with(cache) {
                return PathBuf::from(raw);
            }
        }
    }
    let id = text(item, "pluginId").unwrap_or("plugin@unknown");
    account
        .join("plugins/cache")
        .join(market_name(id, item))
        .join(plugin_name(id, item))
        .join(text(item, "version").unwrap_or(""))
}
fn bundled(item: &Value) -> bool {
    text(item, "root").is_some_and(bundled_path)
        || item
            .pointer("/marketplaceSource/source")
            .and_then(Value::as_str)
            .is_some_and(bundled_path)
}
fn market_manifest(item: &Value) -> Value {
    if bundled(item) {
        json!({"name":item["name"],"marketplaceSource":{"sourceType":"bundled","name":item["name"]}})
    } else {
        json!({"name":item["name"],"marketplaceSource":item.get("marketplaceSource").filter(|v|v.is_object()).cloned().unwrap_or(json!({})),"root":item.get("root").filter(|v|v.is_string()).cloned().unwrap_or(Value::Null)})
    }
}
fn edit(key: &[&str], value: Value) -> Value {
    json!({"keyPath":key.iter().map(|part|serde_json::to_string(part).unwrap()).collect::<Vec<_>>().join("."),"value":value,"mergeStrategy":"replace"})
}
async fn write_enabled(
    paths: &Paths<'_>,
    choices: &BTreeMap<String, bool>,
    native: &impl PluginsNative,
    issues: &mut Vec<Value>,
) -> bool {
    if choices.is_empty() {
        return true;
    }
    let private = private_dir(paths);
    let mut plan = |current: &Value| {
        let empty = json!({});
        let plugins = current
            .get("plugins")
            .unwrap_or(&empty)
            .as_object()
            .ok_or("Plugins inválidos")?;
        Ok(choices
            .iter()
            .filter(|(id, enabled)| {
                plugins
                    .get(*id)
                    .and_then(|p| p.get("enabled"))
                    .and_then(Value::as_bool)
                    != Some(**enabled)
            })
            .map(|(id, enabled)| edit(&["plugins", id, "enabled"], json!(enabled)))
            .collect())
    };
    let edited = match &private {
        Ok(private) => native
            .edit_config(
                &paths.destination.join("config.toml"),
                &private.join("backups"),
                private,
                &mut plan,
            )
            .await
            .is_ok(),
        Err(_) => false,
    };
    if !edited {
        issues.push(issue(
            "codex_account_plugin_config_failed",
            json!({"error":"RuntimeError"}),
        ));
    }
    edited
}
fn copy_tree(source: &Path, target: &Path) -> Result<(), String> {
    if source.is_symlink() {
        return Err("Link no marketplace embutido".into());
    }
    if source.is_file() {
        std::fs::create_dir_all(target.parent().ok_or("Destino inválido")?)
            .map_err(|e| e.to_string())?;
        std::fs::copy(source, target).map_err(|e| e.to_string())?;
    } else {
        std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
        for item in std::fs::read_dir(source).map_err(|e| e.to_string())? {
            let item = item.map_err(|e| e.to_string())?;
            copy_tree(&item.path(), &target.join(item.file_name()))?;
        }
    }
    Ok(())
}
/// Cópia fiel do catálogo guardado, com os links dele: serve só para desfazer.
fn clone_tree(source: &Path, target: &Path) -> std::io::Result<()> {
    if source.is_symlink() {
        let link = std::fs::read_link(source)?;
        #[cfg(unix)]
        return std::os::unix::fs::symlink(link, target);
        #[cfg(windows)]
        return if source.is_dir() {
            std::os::windows::fs::symlink_dir(link, target)
        } else {
            std::os::windows::fs::symlink_file(link, target)
        };
    }
    if !source.is_dir() {
        return std::fs::copy(source, target).map(drop);
    }
    std::fs::create_dir_all(target)?;
    for item in std::fs::read_dir(source)? {
        let item = item?;
        clone_tree(&item.path(), &target.join(item.file_name()))?;
    }
    Ok(())
}
fn verify_tree(source: &Path) -> Result<(), String> {
    if source.is_symlink() {
        return Err("Link no marketplace embutido".into());
    }
    if source.is_dir() {
        for item in std::fs::read_dir(source).map_err(|e| e.to_string())? {
            verify_tree(&item.map_err(|e| e.to_string())?.path())?;
        }
    }
    Ok(())
}
/// Nome que cabe num só componente de caminho.
fn path_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().any(|c| c != b'.')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}
async fn materialize(
    paths: &Paths<'_>,
    entry: &Value,
    plugin: &Value,
    native: &impl PluginsNative,
    issues: &mut Vec<Value>,
) -> bool {
    let name = text(entry, "name").unwrap_or("?");
    let raw = entry.get("root").and_then(Value::as_str).or_else(|| {
        entry
            .pointer("/marketplaceSource/source")
            .and_then(Value::as_str)
    });
    if !path_name(name) || raw.is_none()
    {
        issues.push(issue(
            "codex_account_plugin_marketplace_invalid",
            json!({"marketplace":name}),
        ));
        return false;
    }
    let target_root = paths
        .destination
        .join(".tmp/bundled-marketplaces")
        .join(name);
    let copy = || -> Result<(), String> {
        let source_root = std::fs::canonicalize(raw.unwrap()).map_err(|e| e.to_string())?;
        let allowed = std::fs::canonicalize(paths.source.join(".tmp/bundled-marketplaces"))
            .map_err(|e| e.to_string())?;
        let plugin_name = plugin_name(text(plugin, "pluginId").unwrap_or("plugin@unknown"), plugin);
        let source_manifest = source_root.join(".agents/plugins/marketplace.json");
        let source_plugin = source_root.join("plugins").join(plugin_name);
        if !source_root.is_dir()
            || !source_root.starts_with(allowed)
            || !source_manifest.is_file()
            || !source_plugin.is_dir()
        {
            return Err("Marketplace inválido".into());
        }
        verify_tree(&source_manifest)?;
        verify_tree(&source_plugin)?;
        let target_manifest = target_root.join(".agents/plugins/marketplace.json");
        if std::fs::read(&target_manifest).ok()
            != Some(std::fs::read(&source_manifest).map_err(|e| e.to_string())?)
        {
            copy_tree(&source_manifest, &target_manifest)?;
        }
        let target_plugin = target_root.join("plugins").join(plugin_name);
        let source_version = std::fs::read(source_plugin.join(".codex-plugin/plugin.json"))
            .map_err(|e| e.to_string())?;
        if std::fs::read(target_plugin.join(".codex-plugin/plugin.json")).ok()
            != Some(source_version)
        {
            copy_tree(&source_plugin, &target_plugin)?;
        }
        Ok(())
    };
    if copy().is_err() {
        issues.push(issue(
            "codex_account_plugin_marketplace_unavailable",
            json!({"marketplace":name}),
        ));
        return false;
    }
    let private = private_dir(paths);
    let mut plan = |current: &Value| {
        let empty = json!({});
        let markets = current
            .get("marketplaces")
            .unwrap_or(&empty)
            .as_object()
            .ok_or("Marketplaces inválidos")?;
        let desired = json!({"source_type":"local","source":target_root});
        if markets.get(name) == Some(&desired) {
            return Ok(Vec::new());
        }
        Ok(vec![
            edit(&["marketplaces", name, "source_type"], json!("local")),
            edit(&["marketplaces", name, "source"], json!(target_root)),
        ])
    };
    let edited = match &private {
        Ok(private) => native
            .edit_config(
                &paths.destination.join("config.toml"),
                &private.join("backups"),
                private,
                &mut plan,
            )
            .await
            .is_ok(),
        Err(_) => false,
    };
    if !edited {
        issues.push(issue(
            "codex_account_plugin_config_failed",
            json!({"error":"RuntimeError"}),
        ));
        return false;
    }
    true
}

/// Catálogo trocado e ainda não reinstalado: os plugins que a conta tinha nele e se estavam ligados.
type Pending = BTreeMap<String, BTreeMap<String, bool>>;
fn pending_path(paths: &Paths<'_>) -> Result<PathBuf, String> {
    Ok(private_dir(paths)?.join("replaced-marketplaces.json"))
}
/// Ausente = nenhuma troca; ilegível é erro, para não gravar por cima do que faltava reinstalar.
fn read_pending(paths: &Paths<'_>) -> Result<Pending, String> {
    match crate::read(&pending_path(paths)?).map_err(|e| e.kind().to_string())? {
        None => Ok(Pending::new()),
        Some(raw) => serde_json::from_slice(&raw).map_err(|e| e.to_string()),
    }
}
fn write_pending(paths: &Paths<'_>, pending: &Pending) -> Result<(), String> {
    let path = pending_path(paths)?;
    let previous = crate::read(&path).map_err(|e| e.kind().to_string())?;
    crate::write(&path, &crate::json_bytes(&json!(pending)), previous.as_deref(), None)
        .map_err(|e| e.kind().to_string())
}

/// Os inventários de antes e os catálogos trocados pela origem da conta padrão.
struct Swap<'a> {
    source: &'a BTreeMap<String, Value>,
    target: &'a BTreeMap<String, Value>,
    pending: Pending,
    /// O registro ilegível não autoriza troca nem escrita.
    readable: bool,
    /// Troca desfeita nesta passada: repetir por plugin só repetiria o download.
    failed: BTreeSet<String>,
}
impl Swap<'_> {
    fn put_back(&mut self, market: &str, prior: Option<BTreeMap<String, bool>>) {
        match prior {
            Some(prior) => self.pending.insert(market.to_owned(), prior),
            None => self.pending.remove(market),
        };
    }
    /// O catálogo trocado em que este plugin espera reinstalação.
    fn market_of(&self, id: &str) -> Option<String> {
        self.pending
            .iter()
            .find(|(_, plugins)| plugins.contains_key(id))
            .map(|(market, _)| market.clone())
    }
    /// Plugins do catálogo que só a conta de destino tem.
    fn only_in_target(&self, market: &str) -> Vec<&String> {
        self.target
            .iter()
            .filter(|(id, item)| market_name(id, item) == market && !self.source.contains_key(*id))
            .map(|(id, _)| id)
            .collect()
    }
}
fn offers(root: &Path, plugin: &str) -> bool {
    [".agents/plugins/marketplace.json", ".claude-plugin/marketplace.json"]
        .iter()
        .filter_map(|name| std::fs::read(root.join(name)).ok())
        .filter_map(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .any(|value| {
            value["plugins"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|item| item["name"] == plugin)
        })
}
/// O que desfaz a troca sem rede: a seção do catálogo e a cópia que o Codex guardou dele.
struct Saved {
    /// O que já esperava reinstalação neste catálogo.
    prior: Option<BTreeMap<String, bool>>,
    section: Map<String, Value>,
    root: Option<(PathBuf, PathBuf)>,
}
impl Saved {
    /// O erro leva os parâmetros do aviso: o que impede a troca.
    fn new(
        paths: &Paths<'_>,
        entry: &Value,
        current: &Value,
        swap: &Swap<'_>,
        native: &impl PluginsNative,
    ) -> Result<Self, Value> {
        let name = text(entry, "name").unwrap_or("?");
        let refused = json!({"marketplace":name});
        let replaceable = |item: &Value| {
            !bundled(item) && origin(item, paths.home).is_some_and(|o| matches!(o.0.as_str(), "git" | "local"))
        };
        // O nome vira pasta da cópia.
        if !swap.readable || !path_name(name) || !replaceable(entry) || !replaceable(current) {
            return Err(refused);
        }
        for id in swap.only_in_target(name) {
            let root = text(entry, "root").map(Path::new);
            if !root.is_some_and(|root| offers(root, plugin_name(id, &swap.target[id]))) {
                return Err(json!({"marketplace":name,"plugin":id}));
            }
        }
        let save = || -> Result<Self, String> {
            let raw = std::fs::read(paths.destination.join("config.toml")).map_err(|e| e.to_string())?;
            let section = config(native, paths.destination)?
                .get("marketplaces")
                .and_then(|markets| markets.get(name))
                .and_then(Value::as_object)
                .cloned()
                .ok_or("Catálogo não declarado")?;
            let digest = hash(&raw);
            let directory = private_dir(paths)?.join("backups");
            std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
            std::fs::write(directory.join(format!("config.toml.{digest}.bak")), &raw).map_err(|e| e.to_string())?;
            let account = resolved(paths.destination)?;
            let stored = text(current, "root")
                .map(PathBuf::from)
                .filter(|root| root.is_dir() && resolved(root).is_ok_and(|root| root.starts_with(&account)));
            let root = match stored {
                Some(root) => {
                    let copy = directory.join(format!("marketplace-{name}-{digest}"));
                    if copy.exists() {
                        std::fs::remove_dir_all(&copy).map_err(|e| e.to_string())?;
                    }
                    clone_tree(&root, &copy).map_err(|e| e.to_string())?;
                    Some((root, copy))
                }
                None => None,
            };
            Ok(Self { prior: swap.pending.get(name).cloned(), section, root })
        };
        save().map_err(|error| json!({"marketplace":name,"error":error}))
    }
    /// Só a seção do catálogo volta: o resto do `config.toml` pode ter mudado durante a troca.
    async fn restore(&self, paths: &Paths<'_>, name: &str, native: &impl PluginsNative) -> Result<(), String> {
        if let Some((root, copy)) = &self.root {
            // Pastas de nome único ao lado do catálogo: nada que já exista ali é apagado.
            let parent = root.parent().ok_or("Catálogo sem pasta")?;
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            let temporary = |prefix: &str| tempfile::Builder::new().prefix(prefix).tempdir_in(parent).map_err(|e| e.to_string());
            let fresh = temporary(".hangar-restore-")?;
            clone_tree(copy, &fresh.path().join("catalog")).map_err(|e| e.to_string())?;
            let aside = temporary(".hangar-replaced-")?;
            let old = aside.path().join("catalog");
            let moved = root.exists();
            if moved {
                std::fs::rename(root, &old).map_err(|e| e.to_string())?;
            }
            if let Err(error) = std::fs::rename(fresh.path().join("catalog"), root) {
                // Sem volta, a cópia antiga fica onde está em vez de sumir com a pasta temporária.
                if moved && std::fs::rename(&old, root).is_err() {
                    return Err(format!("{error}; a cópia anterior ficou em {}", aside.keep().join("catalog").display()));
                }
                return Err(error.to_string());
            }
        }
        let private = private_dir(paths)?;
        let mut plan = |current: &Value| {
            // O `add` pode ter criado campos que a seção anterior não tinha.
            let added = current
                .get("marketplaces")
                .and_then(|markets| markets.get(name))
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(Map::keys)
                .filter(|field| !self.section.contains_key(*field));
            Ok(self
                .section
                .iter()
                .map(|(field, value)| edit(&["marketplaces", name, field], value.clone()))
                .chain(added.map(|field| edit(&["marketplaces", name, field], Value::Null)))
                .collect())
        };
        native
            .edit_config(&paths.destination.join("config.toml"), &private.join("backups"), &private, &mut plan)
            .await?;
        self.forget();
        Ok(())
    }
    fn forget(&self) {
        if let Some((_, copy)) = &self.root {
            let _ = std::fs::remove_dir_all(copy);
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn ensure_marketplace(
    paths: &Paths<'_>,
    entry: &Value,
    plugin: &Value,
    target_plugin: Option<&Value>,
    target: &mut BTreeMap<String, Value>,
    source_config: &Value,
    swap: &mut Swap<'_>,
    native: &impl PluginsNative,
    issues: &mut Vec<Value>,
) -> bool {
    let name = text(entry, "name").unwrap_or("?");
    let Some(expected) = origin(entry, paths.home) else {
        issues.push(issue(
            "codex_account_plugin_marketplace_invalid",
            json!({"marketplace":name}),
        ));
        return false;
    };
    if bundled(entry) {
        if target
            .get(name)
            .is_some_and(|v| origin(v, paths.home).as_ref() == Some(&expected))
            && target_plugin.is_some_and(|p| p["version"] == plugin["version"])
        {
            return true;
        }
        if !materialize(paths, entry, plugin, native, issues).await {
            return false;
        }
        if let Some(current) = target.get(name) {
            if origin(current, paths.home).as_ref() != Some(&expected) {
                issues.push(issue(
                    "codex_account_plugin_origin_conflict",
                    json!({"marketplace":name}),
                ));
                return false;
            }
            return true;
        }
        match native
            .marketplaces(paths.destination)
            .await
            .and_then(marketplace_map)
        {
            Ok(refreshed) => target.extend(refreshed),
            Err(_) => {
                issues.push(issue(
                    "codex_account_plugin_marketplace_unavailable",
                    json!({"marketplace":name}),
                ));
                return false;
            }
        }
        if !target
            .get(name)
            .is_some_and(|v| origin(v, paths.home).as_ref() == Some(&expected))
        {
            issues.push(issue(
                "codex_account_plugin_marketplace_unavailable",
                json!({"marketplace":name}),
            ));
            return false;
        }
        return true;
    }
    let current = target.get(name).cloned();
    if current
        .as_ref()
        .is_some_and(|current| origin(current, paths.home).as_ref() == Some(&expected))
    {
        return true;
    }
    if swap.failed.contains(name) {
        return false;
    }
    let source = entry
        .pointer("/marketplaceSource/source")
        .and_then(Value::as_str)
        .or_else(|| text(entry, "root"))
        .unwrap_or("");
    if source.is_empty() || (expected.0 == "local" && !Path::new(source).is_dir()) {
        issues.push(issue(
            "codex_account_plugin_marketplace_unavailable",
            json!({"marketplace":name}),
        ));
        return false;
    }
    let mut args: Vec<String> = ["plugin", "marketplace", "add", source]
        .map(String::from)
        .to_vec();
    if let Some(sparse) = source_config
        .get("marketplaces")
        .and_then(|m| m.get(name))
        .and_then(|m| m.get("sparse_paths"))
        .and_then(Value::as_array)
    {
        for path in sparse
            .iter()
            .filter_map(Value::as_str)
            .filter(|p| !p.is_empty())
        {
            args.extend(["--sparse".into(), path.into()]);
        }
    }
    args.push("--json".into());
    let mut saved = None;
    if let Some(current) = &current {
        match Saved::new(paths, entry, current, swap, native) {
            Ok(value) => saved = Some(value),
            Err(params) => {
                issues.push(issue("codex_account_plugin_origin_conflict", params));
                return false;
            }
        }
        // Gravado antes do primeiro efeito: parada no meio ainda reinstala na passada seguinte.
        let owned: Vec<_> = swap
            .target
            .iter()
            .filter(|(id, item)| market_name(id, item) == name)
            .map(|(id, item)| (id.clone(), item["enabled"] == true))
            .collect();
        let prior = swap.pending.get(name).cloned();
        let entry = swap.pending.entry(name.to_owned()).or_default();
        // O plugin que ainda espera reinstalação não está no inventário de agora.
        for (id, enabled) in owned {
            entry.entry(id).or_insert(enabled);
        }
        if write_pending(paths, &swap.pending).is_err() {
            swap.put_back(name, prior);
            issues.push(issue("codex_account_plugin_config_failed", json!({"error":"OSError"})));
            return false;
        }
        let remove = ["plugin", "marketplace", "remove", name, "--json"].map(String::from);
        if native.cli(paths.destination, &remove).await.is_err() {
            undo(saved.as_ref(), paths, name, swap, native, issues).await;
            return false;
        }
    }
    let mut added = native.cli(paths.destination, &args).await;
    if added.as_ref().is_err_and(|e| {
        e.stderr
            .contains(ORPHAN_MARKETPLACE)
    }) {
        let undeclared = config(native, paths.destination)
            .ok()
            .and_then(|v| v.get("marketplaces").cloned().or(Some(json!({}))))
            .and_then(|v| v.as_object().map(|m| !m.contains_key(name)))
            .unwrap_or(false);
        if undeclared {
            let path = paths.destination.join("config.toml");
            let backup = (|| -> Result<(), String> {
                if path.is_file() {
                    let raw = std::fs::read(&path).map_err(|e| e.to_string())?;
                    let directory = private_dir(paths)?.join("backups");
                    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
                    let digest = hash(&raw);
                    std::fs::write(directory.join(format!("config.toml.{digest}.bak")), raw)
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            })();
            if backup.is_ok() {
                let remove = ["plugin", "marketplace", "remove", name, "--json"].map(String::from);
                added = match native.cli(paths.destination, &remove).await {
                    Ok(_) => native.cli(paths.destination, &args).await,
                    Err(error) => Err(error),
                };
            }
        }
    }
    if added.is_err() {
        undo(saved.as_ref(), paths, name, swap, native, issues).await;
        issues.push(issue(
            "codex_account_plugin_marketplace_add_failed",
            json!({"marketplace":name}),
        ));
        return false;
    }
    match native
        .marketplaces(paths.destination)
        .await
        .and_then(marketplace_map)
    {
        Ok(current)
            if current
                .get(name)
                .is_some_and(|v| origin(v, paths.home).as_ref() == Some(&expected)) =>
        {
            target.extend(current);
            if let Some(saved) = &saved {
                saved.forget();
            }
            true
        }
        Ok(_) => {
            undo(saved.as_ref(), paths, name, swap, native, issues).await;
            issues.push(issue(
                "codex_account_plugin_marketplace_unavailable",
                json!({"marketplace":name}),
            ));
            false
        }
        Err(_) => {
            undo(saved.as_ref(), paths, name, swap, native, issues).await;
            issues.push(issue(
                "codex_account_plugin_marketplace_add_failed",
                json!({"marketplace":name}),
            ));
            false
        }
    }
}

async fn undo(
    saved: Option<&Saved>,
    paths: &Paths<'_>,
    name: &str,
    swap: &mut Swap<'_>,
    native: &impl PluginsNative,
    issues: &mut Vec<Value>,
) {
    let Some(saved) = saved else { return };
    swap.failed.insert(name.to_owned());
    let restore = saved.restore(paths, name, native).await;
    let restored = restore.is_ok();
    if restored {
        swap.put_back(name, saved.prior.clone());
        if write_pending(paths, &swap.pending).is_err() {
            issues.push(issue("codex_account_plugin_config_failed", json!({"error":"OSError"})));
        }
    }
    issues.push(match restore {
        Ok(()) => issue("codex_account_plugin_origin_conflict", json!({"marketplace":name})),
        // O motivo diz onde ficou a cópia anterior quando nem a volta deu certo.
        Err(error) => issue("codex_account_plugin_marketplace_unavailable", json!({"marketplace":name,"error":error})),
    });
}

/// O inventário é relido depois das instalações e das habilitações; sucesso da CLI não prova o efeito.
pub async fn sync(paths: Paths<'_>, previous: &Value, native: &impl PluginsNative) -> Value {
    let manifest = normalized_manifest(previous);
    if resolved(paths.source).ok() == resolved(paths.destination).ok() {
        return json!({"manifest":manifest,"issues":[issue("codex_account_source_destination_conflict",json!({}))],"trust_pending":false});
    }
    let (source_inventory, target_inventory) = futures_util::join!(
        native.inventory(paths.source),
        native.inventory(paths.destination)
    );
    let inventory = (|| {
        let source = source_inventory?;
        let target = target_inventory?;
        Ok::<_, NativeError>((
            plugin_map(source.plugins)?,
            plugin_map(target.plugins)?,
            marketplace_map(source.marketplaces)?,
            marketplace_map(target.marketplaces)?,
            config(native, paths.source).map_err(|_| invalid_inventory())?,
        ))
    })();
    let (source_items, mut target_items, source_markets, mut target_markets, source_config) =
        match inventory {
            Ok(value) => value,
            Err(error) => {
                return json!({"manifest":manifest,"issues":[issue("codex_account_plugin_inventory_failed",json!({"error":error.kind}))],"trust_pending":null});
            }
        };
    let before = target_items.clone();
    let mut issues = Vec::new();
    let pending = read_pending(&paths);
    if pending.is_err() {
        issues.push(issue("codex_account_state_invalid", json!({})));
    }
    let readable = pending.is_ok();
    let mut swap = Swap { source: &source_items, target: &before, pending: pending.unwrap_or_default(), readable, failed: BTreeSet::new() };
    let mut unconfirmed = BTreeSet::new();
    let previous_plugins = manifest["plugins"].as_object().unwrap();
    let mut desired = BTreeMap::new();
    let mut managed = Map::new();
    let mut installs = BTreeMap::new();
    let preserve = |id: &str, managed: &mut Map<String, Value>| {
        if let Some(value) = previous_plugins.get(id) {
            managed.insert(id.into(), value.clone());
        }
    };
    for (id, plugin) in &source_items {
        let target_item = target_items.get(id);
        let source_origin = plugin_origin(plugin, paths.home);
        if source_origin.as_ref().is_some_and(|o| o.0 == "remote") && target_item.is_some() {
            let target_item = target_item.unwrap();
            if plugin_origin(target_item, paths.home) != source_origin {
                issues.push(issue(
                    "codex_account_plugin_origin_conflict",
                    json!({"plugin":id}),
                ));
                preserve(id, &mut managed);
            } else {
                desired.insert(id.clone(), plugin["enabled"].as_bool().unwrap());
            }
            continue;
        }
        let name = market_name(id, plugin);
        let fallback = plugin
            .get("marketplaceSource")
            .filter(|v| v.is_object())
            .map(|s| json!({"name":name,"marketplaceSource":s}));
        let Some(market) = source_markets.get(name).or(fallback.as_ref()) else {
            issues.push(issue(
                "codex_account_plugin_marketplace_missing",
                json!({"plugin":id}),
            ));
            preserve(id, &mut managed);
            continue;
        };
        let expected = origin(market, paths.home);
        if expected.is_none() || origin(plugin, paths.home).is_some_and(|o| Some(o) != expected) {
            issues.push(issue(
                "codex_account_plugin_origin_conflict",
                json!({"plugin":id}),
            ));
            preserve(id, &mut managed);
            continue;
        }
        if !ensure_marketplace(
            &paths,
            market,
            plugin,
            target_item,
            &mut target_markets,
            &source_config,
            &mut swap,
            native,
            &mut issues,
        )
        .await
        {
            if swap.pending.contains_key(name) {
                unconfirmed.insert(name.to_owned());
            }
            preserve(id, &mut managed);
            continue;
        }
        let swapped = swap.pending.contains_key(name);
        if let Some(item) = target_item
            && !swapped
        {
            let current = origin(item, paths.home);
            if current.is_none() || current != expected {
                issues.push(issue(
                    if current.is_none() {
                        "codex_account_plugin_origin_unknown"
                    } else {
                        "codex_account_plugin_origin_conflict"
                    },
                    json!({"plugin":id}),
                ));
                preserve(id, &mut managed);
                continue;
            }
        }
        // Origem trocada: a cópia instalada é da origem antiga, mesmo com a versão igual.
        if swapped || target_item.is_none_or(|p| p["version"] != plugin["version"]) {
            match native.install(paths.destination, id).await {
                Ok(value) => {
                    installs.insert(id.clone(), value);
                }
                Err(error) => {
                    unconfirmed.insert(name.to_owned());
                    issues.push(issue(
                        if target_item.is_none() {
                            "codex_account_plugin_install_failed"
                        } else {
                            "codex_account_plugin_update_failed"
                        },
                        json!({"plugin":id,"error":error.kind}),
                    ));
                    preserve(id, &mut managed);
                    continue;
                }
            }
        }
        desired.insert(id.clone(), plugin["enabled"].as_bool().unwrap());
    }
    // Os que só esta conta tem no catálogo trocado voltam como estavam.
    let mut own = BTreeMap::new();
    for (market, plugins) in &swap.pending {
        for (id, enabled) in plugins.iter().filter(|(id, _)| !source_items.contains_key(*id)) {
            match native.install(paths.destination, id).await {
                Ok(_) => {
                    own.insert(id.clone(), *enabled);
                }
                Err(error) => {
                    unconfirmed.insert(market.clone());
                    issues.push(issue(
                        "codex_account_plugin_install_failed",
                        json!({"plugin":id,"error":error.kind}),
                    ));
                }
            }
        }
    }
    target_items = match native.plugins(paths.destination).await.and_then(plugin_map) {
        Ok(items) => items,
        Err(error) => {
            issues.push(issue(
                "codex_account_plugin_inventory_failed",
                json!({"error":error.kind}),
            ));
            BTreeMap::new()
        }
    };
    for id in desired.keys() {
        let plugin = &source_items[id];
        let Some(item) = target_items.get(id) else {
            issues.push(issue(
                "codex_account_plugin_not_installed",
                json!({"plugin":id}),
            ));
            preserve(id, &mut managed);
            continue;
        };
        // A versão do plugin remoto é a que a OpenAI serve a cada conta.
        let remote = plugin_origin(plugin, paths.home).is_some_and(|o| o.0 == "remote");
        if !remote && item["version"] != plugin["version"] {
            issues.push(issue(
                "codex_account_plugin_version_conflict",
                json!({"plugin":id}),
            ));
            preserve(id, &mut managed);
            continue;
        }
        let Some(source_origin) = plugin_origin(plugin, paths.home).or_else(|| {
            source_markets
                .get(market_name(id, plugin))
                .and_then(|m| origin(m, paths.home))
        }) else {
            issues.push(issue(
                "codex_account_plugin_origin_unknown",
                json!({"plugin":id}),
            ));
            preserve(id, &mut managed);
            continue;
        };
        let source_info = if source_origin.0 == "bundled" {
            json!({"sourceType":"bundled","name":market_name(id,plugin)})
        } else {
            plugin
                .get("marketplaceSource")
                .cloned()
                .unwrap_or(json!({}))
        };
        let target_path = installs
            .get(id)
            .and_then(|i| i.get("installedPath"))
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| cache_path(paths.destination, item));
        managed.insert(id.clone(),json!({"pluginId":id,"version":item["version"],"enabled":plugin["enabled"],"marketplace":market_name(id,plugin),"marketplaceSource":source_info,"origem":{"type":source_origin.0,"source":source_origin.1},"cache_fonte":cache_path(paths.source,plugin),"cache_destino":target_path}));
        let root = cache_path(paths.destination, item);
        let failed = root.is_dir()
            && match private_dir(&paths) {
                Ok(private) => native
                    .adapt_hooks(paths.destination, &root, &private.join("backups"))
                    .await
                    .is_err(),
                Err(_) => true,
            };
        if failed {
            issues.push(issue(
                "codex_account_plugin_hooks_failed",
                json!({"error":"RuntimeError"}),
            ));
        }
    }
    // Catálogo trocado muda a origem do plugin que já era gerenciado.
    let ours = |id: &str, old: &Value, current: &Option<(String, String)>| {
        current.is_some()
            && (*current == old_origin(old, paths.home)
                || *current
                    == source_markets
                        .get(market_name(id, old))
                        .and_then(|market| origin(market, paths.home)))
    };
    for (id, old) in previous_plugins
        .iter()
        .filter(|(id, _)| !source_items.contains_key(*id))
    {
        // A intenção permanece até o inventário confirmar a desativação ou a ausência.
        preserve(id, &mut managed);
        if let Some(item) = target_items.get(id) {
            let current = origin(item, paths.home);
            if ours(id, old, &current) {
                desired.insert(id.clone(), false);
            } else {
                issues.push(issue(
                    "codex_account_plugin_origin_conflict",
                    json!({"plugin":id}),
                ));
            }
        }
    }
    // Gerenciado que a origem deixou de ter: a desativação vence a volta ao estado anterior.
    own.retain(|id, _| !desired.contains_key(id));
    write_enabled(&paths, &desired, native, &mut issues).await;
    if !write_enabled(&paths, &own, native, &mut issues).await {
        unconfirmed.extend(own.keys().filter_map(|id| swap.market_of(id)));
    }
    if !swap.pending.is_empty() {
        swap.pending.retain(|market, _| unconfirmed.contains(market));
        if write_pending(&paths, &swap.pending).is_err() {
            issues.push(issue("codex_account_plugin_config_failed", json!({"error":"OSError"})));
        }
    }
    match native.plugins(paths.destination).await.and_then(plugin_map) {
        Ok(items) => {
            for (id, old) in previous_plugins
                .iter()
                .filter(|(id, _)| !source_items.contains_key(*id))
            {
                let confirmed = items.get(id).is_none_or(|item| {
                    item["enabled"] == false && ours(id, old, &origin(item, paths.home))
                });
                if confirmed {
                    managed.remove(id);
                }
            }
            target_items = items;
        }
        Err(error) => issues.push(issue(
            "codex_account_plugin_inventory_failed",
            json!({"error":error.kind}),
        )),
    }
    for (id, entry) in &mut managed {
        if let Some(enabled) = target_items
            .get(id)
            .and_then(|i| i.get("enabled"))
            .filter(|v| v.is_boolean())
        {
            entry["enabled"] = enabled.clone();
        }
    }
    let trust = native.trust(paths.destination, true).await.ok().flatten();
    if trust.is_none() {
        issues.push(issue("codex_account_plugin_trust_unavailable", json!({})));
    }
    let markets: Map<String, Value> = source_markets
        .iter()
        .filter(|(name, _)| {
            source_items
                .iter()
                .any(|(id, p)| market_name(id, p) == name.as_str())
        })
        .map(|(name, item)| (name.clone(), market_manifest(item)))
        .collect();
    json!({"manifest":{"marketplaces":markets,"plugins":managed},"issues":issues,"trust_pending":trust})
}

#[cfg(test)]
#[path = "plugins_tests.rs"]
mod tests;
