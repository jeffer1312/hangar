//! Dados e regras portáveis da origem e do destino.
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Map, Value, json};

use crate::{
    bundle::{Error, hash},
    paths::{self, Roots},
};

pub const OWNED_SETTINGS: [&str; 5] = [
    "hooks",
    "statusLine",
    "enabledPlugins",
    "extraKnownMarketplaces",
    "env",
];
pub const MACHINE_MCP: [&str; 2] = ["hangar", "hangar-computer-control"];
pub const ACCOUNT_SKIPPED: [&str; 6] = [
    "apiKeyHelper",
    "awsAuthRefresh",
    "awsCredentialExport",
    "otelHeadersHelper",
    "permissions",
    "skipDangerousModePermissionPrompt",
];
pub const NATIVE_LOCAL: [&str; 11] = [
    "sidebar_width",
    "live_corner",
    "side_width",
    "side_browser_width",
    "terminal_height",
    "language",
    "currency",
    "hands_free",
    "skip_chat_confirmations",
    "keep_in_tray",
    "chrome_autofill",
];
/// Os hooks do Hangar (ficam no destino, não viajam): os subcomandos de hoje e os scripts Python que
/// máquinas ainda não atualizadas gravam. Lista fixa: a pasta `backend/hooks` sai do pacote.
pub const OWN_HOOKS: &[&str] = &[
    "state-hook",
    "preview-hook",
    "nav-hook",
    "askq-capture",
    "coord-stop-hook",
    "pair-context",
    "guard-tmux",
    "kimi-state-hook",
    "agy-state-hook",
    "state_hook.py",
    "preview_hook.py",
    "nav_hook.py",
    "askq_capture.py",
    "subagent_hook.py",
    "guard_tmux.py",
    "kimi_state_hook.py",
];

/// Muda as entradas lidas sob a trava de quem é dono do arquivo; com erro, nada é gravado.
pub type Edit<'a> = &'a mut dyn FnMut(&mut Map<String, Value>) -> Result<(), Error>;

/// Os itens cujo arquivo é de outro crate do servidor (`api_keys` e `hangar_settings`), como `chave → valor`.
/// Em `api_keys` a chave é o id do cadastro ou `binding/<recurso>`.
pub trait Owners: Send + Sync {
    fn read(&self, item: &str) -> Result<Map<String, Value>, Error>;
    /// `arriving`: os recursos cujo serviço vem no mesmo pacote. O que não vem acompanha a chave trocada.
    fn edit(&self, item: &str, arriving: &BTreeSet<&str>, change: Edit) -> Result<(), Error>;
    /// O valor como esta versão o guarda, ou o código da recusa. `entries` são as que já estão no arquivo.
    fn accept(
        &self,
        item: &str,
        key: &str,
        value: &Value,
        entries: &Map<String, Value>,
    ) -> Result<Value, &'static str>;
    /// As chaves de `hangar_settings` que esta versão conhece.
    fn known_settings(&self) -> Vec<String>;
    /// Dá às chaves daqui o id que a mesma chave tem na outra máquina.
    fn adopt_key_ids(&self, incoming: &Map<String, Value>) -> Result<(), Error>;
    /// Solta os vínculos do cadastro que a mudança das preferências deixou para trás.
    fn reconcile(&self, changes: &Map<String, Value>) -> Result<(), Error>;
}

#[derive(Clone)]
pub struct Context {
    pub roots: Roots,
    pub engines: PathBuf,
    pub preferences: PathBuf,
    pub worktree_home: PathBuf,
    pub aliases: PathBuf,
    pub native: PathBuf,
    /// O `.claude.json` que a conta padrão lê (`AccountEnvironment::default_claude_json`): de onde saem e
    /// para onde vão os `mcpServers` compartilhados.
    pub claude_json: PathBuf,
    pub progress: Option<tokio::sync::mpsc::UnboundedSender<Value>>,
    /// `None` fora do servidor: `api_keys` e `hangar_settings` falham com o motivo.
    pub owners: Option<Arc<dyn Owners>>,
    /// O sistema de arquivos daqui não guarda a permissão de execução.
    pub exec_unknown: bool,
}
impl Context {
    pub fn new(roots: Roots) -> Self {
        Self {
            progress: None,
            owners: None,
            exec_unknown: cfg!(windows),
            engines: Path::new(&roots.claude).join("engines.json"),
            preferences: Path::new(&roots.claude).join("runtime-config.json"),
            worktree_home: PathBuf::from(&roots.home),
            claude_json: Path::new(&roots.home).join(".claude.json"),
            aliases: Path::new(&roots.claude).join(".hangar-apelidos.json"),
            native: Path::new(&roots.home).join(if cfg!(windows) {
                "AppData/Roaming/hangar-native"
            } else {
                ".config/hangar-native"
            }),
            roots,
        }
    }
    pub fn owners(&self) -> Result<&Arc<dyn Owners>, Error> {
        self.owners.as_ref().ok_or_else(|| {
            Error::new("config_sync_unavailable", "item indisponível fora do servidor", json!({}))
        })
    }
    /// Os arquivos de um item `chave → valor`, para o backup.
    pub fn value_files(&self, item: &str) -> Vec<PathBuf> {
        let hangar = Path::new(&self.roots.home).join(".hangar");
        match item {
            "engines" => vec![self.engines.clone()],
            // A chave trocada pode mudar um serviço das preferências.
            "api_keys" => vec![hangar.join("api-keys.json"), self.preferences.clone()],
            "hangar_settings" => ["session-defaults.json", "session-options.json", "session-auto-hide.json"]
                .map(|name| hangar.join(name))
                .to_vec(),
            _ => Vec::new(),
        }
    }
    pub fn worktree_roots(&self) -> Roots {
        Roots {
            home: self.worktree_home.to_string_lossy().into_owned(),
            ..self.roots.clone()
        }
    }
    pub fn emit(&self, event: Value) {
        if let Some(progress) = &self.progress {
            let _ = progress.send(event);
        }
    }
}

pub fn read_json(path: &Path) -> Result<Value, Error> {
    let data = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(e.into()),
    };
    let value: Value = serde_json::from_slice(&data)
        .map_err(|e| Error::new("config_sync_invalid_json", e.to_string(), json!({})))?;
    if !value.is_object() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        return Err(Error::new(
            "config_sync_invalid_json",
            format!("{name} não é um objeto JSON"),
            json!({"file":name}),
        ));
    }
    Ok(value)
}
pub fn canon(value: &Value, roots: &Roots) -> Value {
    paths::map_strings(value, &|v| paths::canonicalize(v, roots))
}
pub fn uncanon(value: &Value, roots: &Roots) -> Value {
    paths::map_strings(value, &|v| paths::resolve(v, roots))
}

pub fn read_names(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = std::fs::read_dir(path)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    paths.sort();
    Ok(paths)
}
pub fn optional_names(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    match read_names(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !path.try_exists()? => {
            Ok(Vec::new())
        }
        result => result,
    }
}
pub fn own_skills(roots: &Roots) -> std::io::Result<BTreeSet<String>> {
    Ok(optional_names(&Path::new(&roots.hangar).join("skills"))?
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect())
}
/// O registro também lista a instalação que só vale dentro de um projeto; o que se compara e se apaga é a da pessoa.
pub fn installed_for_user(installed: &Value, plugin: &str) -> bool {
    installed["plugins"][plugin].as_array().into_iter().flatten().any(|one| one["scope"] == "user")
}
/// O hash da loja de plugins como está aqui, no registro do programa ou só nos ajustes; `None` = não existe.
pub fn marketplace_hash(roots: &Roots, name: &str) -> Result<Option<String>, Error> {
    let claude = Path::new(&roots.claude);
    let known = read_json(&claude.join("plugins/known_marketplaces.json"))?;
    let settings = read_json(&claude.join("settings.json"))?;
    let sources = [&known[name]["source"], &settings["extraKnownMarketplaces"][name]["source"]];
    Ok(sources.into_iter().find(|source| source.is_object()).map(|source| hash(&canon(source, roots))))
}
/// O plugin já está instalado, ou a loja já está registrada, mesmo fora dos ajustes. Sem conseguir ler, conta como já estando.
pub fn already_installed(roots: &Roots, key: &str) -> bool {
    let folder = Path::new(&roots.claude).join("plugins");
    if let Some(plugin) = key.strip_prefix("plugin:") {
        return read_json(&folder.join("installed_plugins.json")).map_or(true, |installed| installed_for_user(&installed, plugin));
    }
    let Some(name) = key.strip_prefix("marketplace:") else { return false };
    read_json(&folder.join("known_marketplaces.json")).map_or(true, |known| known.get(name).is_some())
}
pub fn own_hooks(_roots: &Roots) -> BTreeSet<String> {
    OWN_HOOKS.iter().map(|name| (*name).to_owned()).collect()
}

pub fn split_hooks(
    groups: &Value,
    own: &BTreeSet<String>,
    hangar: bool,
    is_own_hook: impl Fn(&str, &BTreeSet<String>) -> bool,
) -> Value {
    Value::Array(
        groups
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|group| {
                let mut group = group.as_object()?.clone();
                let hooks: Vec<_> = group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|h| {
                        h.is_object()
                            && is_own_hook(h["command"].as_str().unwrap_or(""), own) == hangar
                    })
                    .cloned()
                    .collect();
                if hooks.is_empty() {
                    None
                } else {
                    group.insert("hooks".into(), Value::Array(hooks));
                    Some(Value::Object(group))
                }
            })
            .collect(),
    )
}

pub fn never_ref(marked: &str) -> bool {
    let normalized = marked.replace('\\', "/").to_lowercase();
    let mut parts = Vec::new();
    for part in normalized.split('/') {
        match part {
            "." | "" => (),
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let path = parts.join("/");
    let name = parts.last().copied().unwrap_or("");
    [".credentials.json", "auth.json", "claude.local.md"].contains(&name)
        || name.starts_with(".claude.json")
        || parts.iter().any(|p| p.starts_with(".hangar"))
        || path.starts_with("⟦claude⟧/projects/")
        || [
            "⟦claude⟧/settings.json",
            "⟦codex⟧/config.toml",
            "⟦claude⟧/engines.json",
        ]
        .contains(&path.as_str())
}

pub fn background_name(name: &str) -> String {
    if name.chars().count() <= 255 && !name.contains('\n') {
        name.to_owned()
    } else {
        String::new()
    }
}
