//! Os arquivos onde cada agente desta máquina guarda os próprios MCPs, conta por conta.
use std::path::{Path, PathBuf};

use hangar_integrations::agent_import::{Agent, AgentConfigFile, ConfigFormat};

use crate::accounts::AccountService;
use crate::harness_setup::files::directory;

const DEFAULT_ACCOUNT: &str = "default";

/// Claude e Codex de todas as contas do Hangar, Antigravity de todas as contas dele, e Pi, omp e Kimi.
/// Conta ilegível no catálogo some da lista sem derrubar as outras.
pub fn agent_config_files(accounts: &AccountService) -> Vec<AgentConfigFile> {
    let env = &accounts.env;
    let home = env.home.as_path();
    let mut files = Vec::new();
    let mut push = |agent, account: &str, path: PathBuf, format| {
        if files.iter().any(|file: &AgentConfigFile| hangar_core::fs::same_file(&file.path, &path) || file.path == path) {
            return;
        }
        files.push(AgentConfigFile { agent, account: account.to_owned(), display: tilde(home, &path), path, format });
    };

    push(Agent::Claude, DEFAULT_ACCOUNT, env.default_claude_json(), ConfigFormat::ClaudeJson);
    push(Agent::Claude, DEFAULT_ACCOUNT, home.join(".claude.json"), ConfigFormat::ClaudeJson);
    push(Agent::Codex, DEFAULT_ACCOUNT, env.codex_default.join("config.toml"), ConfigFormat::CodexToml);
    // Como o registro do MCP hangar: toda pasta `~/.claude-*`/`~/.codex-*` com configuração, com ou sem a marca do Hangar.
    for (prefix, agent, name, format) in [
        (".claude-", Agent::Claude, ".claude.json", ConfigFormat::ClaudeJson),
        (".codex-", Agent::Codex, "config.toml", ConfigFormat::CodexToml),
    ] {
        for (account, dir) in account_dirs(home, prefix) {
            push(agent, &account, dir.join(name), format);
        }
    }
    for account in hangar_antigravity::paths::known_accounts(home) {
        let name = account
            .gemini_home
            .as_deref()
            .and_then(|dir| dir.file_name()?.to_str()?.strip_prefix(hangar_antigravity::paths::ACCOUNT_PREFIX))
            .unwrap_or(DEFAULT_ACCOUNT)
            .to_owned();
        push(Agent::Antigravity, &name, account.mcp_config_path(home), ConfigFormat::McpServersJson);
    }
    push(Agent::Pi, DEFAULT_ACCOUNT, directory(env, "pi").join("mcp.json"), ConfigFormat::McpServersJson);
    if let Ok(omp) = env.omp_directories() {
        push(Agent::Omp, DEFAULT_ACCOUNT, omp.agent_dir.join("mcp.json"), ConfigFormat::McpServersJson);
    }
    push(Agent::Kimi, DEFAULT_ACCOUNT, directory(env, "kimi").join("config.toml"), ConfigFormat::KimiToml);
    files
}

fn account_dirs(home: &Path, prefix: &str) -> Vec<(String, PathBuf)> {
    let mut dirs: Vec<(String, PathBuf)> = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let account = name.strip_prefix(prefix).filter(|rest| !rest.is_empty() && !rest.ends_with(".lock"))?;
            Some((account.to_owned(), entry.path()))
        })
        .collect();
    dirs.sort();
    dirs
}

fn tilde(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}
