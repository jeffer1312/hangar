//! Liga o catálogo de contas e o ambiente do servidor à leitura dos MCPs dos agentes (`hangar-integrations`).
use hangar_integrations::agent_import::{AgentConfigFile, AgentHomes, config_files};

use crate::accounts::AccountService;
use crate::harness_setup::files::directory;

pub fn agent_config_files(accounts: &AccountService) -> Vec<AgentConfigFile> {
    let env = &accounts.env;
    let home = env.home.as_path();
    let antigravity = hangar_antigravity::paths::known_accounts(home)
        .into_iter()
        .map(|account| {
            let name = account
                .gemini_home
                .as_deref()
                .and_then(|dir| dir.file_name()?.to_str()?.strip_prefix(hangar_antigravity::paths::ACCOUNT_PREFIX))
                .unwrap_or("default")
                .to_owned();
            (name, account.mcp_config_path(home))
        })
        .collect();
    config_files(&AgentHomes {
        home: home.to_path_buf(),
        claude_default_json: env.default_claude_json(),
        codex_default: env.codex_default.clone(),
        antigravity,
        pi_dir: directory(env, "pi"),
        omp_agent_dir: env.omp_directories().ok().map(|omp| omp.agent_dir),
        kimi_dir: directory(env, "kimi"),
    })
}
