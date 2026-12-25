//! Pasta pessoal de teste do Jev: o `.claude.json`, a conta `~/.claude-x` e a configuração do servidor.
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use hangar_accounts_service::accounts::environment::AccountEnvironment;
use hangar_harness_setup::config_sync::{jev_startup, runtime::RuntimeConfig};
use hangar_session_base::machine_peers::dotenv::{SettingsEnvironment, SettingsSnapshot};

pub const MAIN: &str = ".claude.json";
pub const ACCOUNT: &str = ".claude-x/.claude.json";
pub const RUNTIME: &str = ".claude/runtime-config.json";
pub const PARKED: &str = ".hangar/computer-control.json";
pub const MARKER: &str = ".hangar/jev-migrated";
pub const OLD_KEYS: &str = ".hangar/jev-chave-antiga-computer-use.json";
pub const OLD_LLM: &str = ".hangar/computer-use-llm-antigo.json";
const TOKEN: &str = "token-do-servidor";

/// O auxiliar que o MCP recebe: endereço e senha do proxy do servidor, com o modelo e o esforço gravados.
pub fn proxied(model: &str, effort: Option<&str>) -> Value {
    let proxy = hangar_jev_aux_usage::ProxyAccess::new(8765, TOKEN).expect("proxy");
    let mut env = json!({"LLM_PROXY_URL": proxy.chat_completions_url(), "LLM_MODEL": model, "LLM_PROXY_KEY": proxy.token});
    if let Some(effort) = effort { env["LLM_EFFORT"] = json!(effort); }
    env
}

pub struct Home {
    dir: tempfile::TempDir,
    extra: Vec<(String, String)>,
}

impl Home {
    pub fn new() -> Self {
        Self::with_env(&[])
    }
    pub fn with_env(extra: &[(&str, &str)]) -> Self {
        let extra = extra.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        Self { dir: tempfile::tempdir().expect("pasta temporária"), extra }
    }
    pub fn at(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }
    /// O caminho como o escritor o monta: um componente por vez (no Windows, com `\`).
    pub fn source(&self, rel: &str) -> String {
        rel.split('/').fold(self.dir.path().to_owned(), |path, part| path.join(part)).to_string_lossy().into_owned()
    }
    /// O catálogo de contas dá a pasta da conta já resolvida, pela mesma função da produção.
    pub fn account_source(&self) -> String {
        let dir = hangar_accounts_service::accounts::catalog::resolved(&self.at(".claude-x"));
        dir.join(".claude.json").to_string_lossy().into_owned()
    }
    pub fn text(&self, rel: &str, text: &str) {
        let path = self.at(rel);
        std::fs::create_dir_all(path.parent().expect("pasta")).expect("pasta criada");
        std::fs::write(path, text).expect("arquivo escrito");
    }
    pub fn put(&self, rel: &str, value: &Value) {
        self.text(rel, &value.to_string());
    }
    pub fn bytes(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.at(rel)).expect(rel)
    }
    pub fn json(&self, rel: &str) -> Value {
        serde_json::from_slice(&self.bytes(rel)).expect(rel)
    }
    pub fn exists(&self, rel: &str) -> bool {
        self.at(rel).exists()
    }
    pub fn command(&self) -> String {
        self.at(".hangar/computer-control/hangar-computer-control").to_string_lossy().into_owned()
    }
    pub fn entry(&self, env: Value) -> Value {
        json!({"command": self.command(), "args": [], "env": env})
    }
    pub fn main_doc(&self, env: Value) -> Value {
        json!({"numStartups": 3, "mcpServers": {"outro": {"command": "x"}, "hangar-computer-control": self.entry(env)}})
    }
    pub fn account_doc(&self, env: Value) -> Value {
        json!({"oauthAccount": {"a": 1}, "mcpServers": {"hangar-computer-control": self.entry(env)}})
    }
    pub fn main(&self, env: Value) {
        self.put(MAIN, &self.main_doc(env));
    }
    /// Conta `~/.claude-x` que o catálogo acha: credencial e um projeto.
    pub fn account_text(&self, text: &str) {
        self.text(ACCOUNT, text);
        self.text(".claude-x/.credentials.json", "{}");
        self.text(".claude-x/projects/p/s.jsonl", "{}\n");
    }
    pub fn account(&self, env: Value) {
        self.account_text(&self.account_doc(env).to_string());
    }
    pub fn mark(&self) {
        self.text(MARKER, "");
    }
    fn env(&self) -> AccountEnvironment {
        let home = self.dir.path().to_string_lossy().into_owned();
        let mut pairs = vec![("HOME".to_owned(), home.clone()), ("USERPROFILE".to_owned(), home), ("PATH".to_owned(), String::new()),
            ("CP_AUTH_TOKEN".to_owned(), TOKEN.to_owned())];
        pairs.extend(self.extra.iter().cloned());
        AccountEnvironment::from_pairs(pairs)
    }
    pub fn config(&self) -> RuntimeConfig {
        let env = self.env();
        let settings = SettingsSnapshot::capture(self.dir.path(), None, SettingsEnvironment::from_pairs(env.ordered_pairs()))
            .expect("configuração do servidor");
        RuntimeConfig::from_snapshot(env, Arc::new(settings)).expect("runtime-config")
    }
    /// A gravação da página: `changes` e os campos a remover.
    pub fn apply(&self, changes: Value, remove: &[&str]) -> Result<Map<String, Value>, String> {
        let changes = changes.as_object().cloned().unwrap_or_default();
        let remove: BTreeSet<String> = remove.iter().map(|key| (*key).to_owned()).collect();
        self.config().apply(&changes, &remove)
    }
    pub fn start(&self) {
        self.config().startup_jev_migration(true);
    }
    pub fn active_env(&self, rel: &str) -> Value {
        self.json(rel)["mcpServers"]["hangar-computer-control"]["env"].clone()
    }
    /// Todo o texto do diário desta pasta.
    pub fn diary_text(&self) -> String {
        let Some(dir) = hangar_core::diag::diary_dir_in(&self.env()) else { return String::new() };
        let Ok(files) = std::fs::read_dir(dir) else { return String::new() };
        files.map(|file| std::fs::read_to_string(file.expect("arquivo do diário").path()).expect("diário")).collect()
    }
    /// Etapas registradas no diário com o código da migração.
    pub fn failures(&self) -> Vec<String> {
        self.diary_text()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("linha do diário"))
            .filter(|line| line["codigo"] == jev_startup::FAILURE)
            .map(|line| line["etapa"].as_str().unwrap_or("").to_owned())
            .collect()
    }
    pub fn mode(&self, rel: &str) -> u32 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(self.at(rel)).expect(rel).permissions().mode() & 0o777
        }
        #[cfg(not(unix))]
        {
            let _ = rel;
            0o600
        }
    }
}

/// O que o repasse acrescenta ao `env` com a chave da Typesafe.
pub fn with_jev(mut env: Value, key: &str) -> Value {
    env["TYPESAFE_API_KEY"] = json!(key);
    env["JEV_ENDPOINT"] = json!("https://api.typesafe.ai/v1/systemone");
    env["JEV_MODEL"] = json!("jev-latest");
    env
}
