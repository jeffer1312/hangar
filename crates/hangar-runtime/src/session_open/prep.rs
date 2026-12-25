//! O que a abertura pede à instalação dos agentes: hooks, regras globais e skills. Quem os grava fica no servidor.
use std::path::Path;

use crate::accounts::environment::AccountEnvironment;

/// Tudo bloqueante: quem chama sai da thread do runtime.
pub trait AgentPrep: Send + Sync {
    /// O hook de estado do Antigravity no `hooks.json` da conta; `true` quando mudou.
    fn agy_hooks(&self, home: &Path, hooks: &Path) -> Result<bool, String>;
    /// A statusline do Hangar na conta padrão do Antigravity, conforme a versão do `agy` desta máquina.
    fn agy_status_line(&self, env: &AccountEnvironment, account: &hangar_antigravity::Account) -> Result<bool, String>;
    /// As regras globais (`AGENTS.md`) do Antigravity.
    fn agy_rules(&self, home: &Path);
    /// As regras globais (`AGENTS.md`) do Kimi.
    fn kimi_rules(&self, home: &Path, kimi: &Path);
    /// Espelha as skills da instalação nas pastas dos agentes; devolve a fonte e o erro de cada uma que falhou.
    fn mirror_skills(&self, env: &AccountEnvironment, repo: &Path) -> Vec<(String, String)>;
}
