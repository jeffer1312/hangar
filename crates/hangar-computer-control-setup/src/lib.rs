//! Computer Use (MCP `hangar-computer-control`): caminhos, leitura dos `.claude.json`, alvos, SSH, o
//! escritor único da entrada do MCP (ligar, desligar e o repasse do Jev no Claude e no OpenCode), o
//! registro sozinho e a instalação/atualização do binário.
//! Nada aqui lê `$HOME` nem a lista de contas: o servidor passa os dois em `Paths`.
#![forbid(unsafe_code)]

mod files;
mod install;
mod opencode;
mod register;
mod save;
mod ssh;
mod state;
mod targets;
mod writer;

use std::path::{Path, PathBuf};

use hangar_core::warn_cause::WarnCause;
use serde_json::{Value, json};

pub use files::{FileEntry, installed, known_entry, parked_entry, read_entries, read_entry};
pub use install::{Github, Policy, REPO, Swapped, client_failed, install_if_missing, update_tick};
pub use register::{Registered, hyprland_found, hyprland_running, register_failed, try_register};
pub use save::{Aux, Mode, SaveRequest, save};
pub use ssh::{ssh_hosts, test_host, windows_setup};
pub use state::{Facts, state};
pub use targets::{TargetRequest, Transport, create_target, targets};
pub use writer::{Entry, remove_entry, sync_jev, write_entry, write_json};

/// Nome da entrada em `mcpServers` e do binário.
pub const NAME: &str = "hangar-computer-control";

/// Erro de domínio no envelope `{"detail": {code, msg, params}}`.
#[derive(Debug)]
pub struct Error {
    pub status: u16,
    pub code: &'static str,
    pub msg: String,
    pub params: Value,
    /// Causa fechada para telemetria/log (`WARN_CAUSES`), decidida onde o erro nasce.
    pub cause: Option<WarnCause>,
}

/// Caminhos de uma máquina. `accounts` são as pastas de conta Claude fora de `~/.claude`, mais a pasta do
/// `CLAUDE_CONFIG_DIR` cujo `.claude.json` a conta padrão lê (pode ser o próprio `~/.claude`).
#[derive(Clone, Debug)]
pub struct Paths {
    pub home: PathBuf,
    pub accounts: Vec<PathBuf>,
    /// A pasta de `accounts` cujo `.claude.json` a conta padrão lê: entra mesmo antes de o CLI criá-lo.
    pub default_account: Option<PathBuf>,
    /// Arquivo de configuração do OpenCode quando `OPENCODE_CONFIG` aponta um; vence a pasta.
    pub opencode_config: Option<PathBuf>,
    /// Pasta de configuração global do OpenCode quando `OPENCODE_CONFIG_DIR` ou `XDG_CONFIG_HOME` a
    /// mudam; `None` usa `~/.config/opencode`.
    pub opencode_dir: Option<PathBuf>,
    /// Ambiente com o PATH do dono para achar o `opencode` instalado; `None` usa o do processo.
    pub opencode_env: Option<std::collections::BTreeMap<String, String>>,
    /// Quanto o escritor espera cada trava: a do Claude Code (`config_lock::WAIT`), salvo quem pede outra.
    pub lock_wait: std::time::Duration,
}

impl Error {
    /// Falha de disco ou de ambiente fora do previsto: 500 com código, nunca o texto cru do servidor.
    pub fn io(error: impl std::fmt::Display) -> Self {
        let error = error.to_string();
        Self { status: 500, code: "erro_computer_control_io", msg: error.clone(), params: json!({"error": error}), cause: None }
    }

    pub fn io_caused(cause: WarnCause, error: impl std::fmt::Display) -> Self {
        Self { cause: Some(cause), ..Self::io(error) }
    }

    pub fn warn_cause(&self) -> WarnCause {
        self.cause.unwrap_or_else(|| match self.code {
            "erro_computer_control_unavailable" | "erro_computer_control_local_only_windows" => WarnCause::new("target_unavailable"),
            _ => WarnCause::new("other"),
        })
    }

    pub(crate) fn at(path: &Path, error: &std::io::Error) -> Self {
        let cause = WarnCause::from_io_kind(error.kind());
        let error = strerror(error);
        Self {
            status: 500,
            code: "erro_computer_control_io",
            msg: format!("{}: {error}", path.display()),
            params: json!({"file": path.to_string_lossy(), "error": error}),
            cause: Some(cause),
        }
    }

    pub(crate) fn read(path: &Path, error: &str, msg: String, cause: WarnCause) -> Self {
        Self {
            status: 500,
            code: "erro_computer_control_read",
            msg,
            params: json!({"file": path.to_string_lossy(), "error": error}),
            cause: Some(cause),
        }
    }

    pub(crate) fn plain(status: u16, code: &'static str, msg: &str) -> Self {
        Self { status, code, msg: msg.into(), params: json!({}), cause: None }
    }
}

impl Paths {
    pub fn new(home: PathBuf, accounts: Vec<PathBuf>) -> Self {
        Self { home, accounts, default_account: None, opencode_config: None, opencode_dir: None, opencode_env: None, lock_wait: hangar_core::config_lock::WAIT }
    }
    /// Onde o OpenCode guarda a configuração global nesta conta.
    pub fn opencode_dir(&self) -> PathBuf {
        self.opencode_dir.clone().filter(|path| path.is_absolute())
            .unwrap_or_else(|| self.home.join(".config").join("opencode"))
    }
    pub fn main_file(&self) -> PathBuf {
        self.home.join(".claude.json")
    }
    /// Arquivo de uma conta que ganha a entrada pelo espelho quando nunca foi aberta. O principal e o
    /// da conta padrão, não: a sessão os lê como estão.
    pub fn is_mirrored_account(&self, path: &Path) -> bool {
        path != self.main_file() && self.default_account.as_ref().is_none_or(|dir| dir.join(".claude.json") != path)
    }
    /// Entrada guardada ao desligar: a marca de "desligado à mão".
    pub fn parked_file(&self) -> PathBuf {
        self.home.join(".hangar").join("computer-control.json")
    }
    /// O modelo do Computer Use de antes do auxiliar do Jev, por arquivo de origem.
    pub fn old_llm_file(&self) -> PathBuf {
        self.home.join(".hangar").join("computer-use-llm-antigo.json")
    }
    pub fn install_dir(&self) -> PathBuf {
        self.home.join(".hangar").join("computer-control")
    }
    pub fn targets_dir(&self) -> PathBuf {
        self.install_dir().join("targets")
    }
    pub fn install_json(&self) -> PathBuf {
        self.install_dir().join("install.json")
    }
    /// Marca de que o Hangar já ligou o MCP no principal: sem a entrada lá, ela foi tirada à mão.
    pub fn registered_marker(&self) -> PathBuf {
        self.install_dir().join("registered")
    }
    /// A última instalação automática que falhou; some quando uma dá certo.
    pub fn install_error_file(&self) -> PathBuf {
        self.install_dir().join("install-error.json")
    }
    /// Alvo que não regravou na migração: a próxima passada repete, sem esperar outra release.
    pub fn migration_pending_file(&self) -> PathBuf {
        self.install_dir().join("migration-pending")
    }
    pub fn exe(&self) -> PathBuf {
        self.install_dir().join("windows-agent.exe")
    }
    /// No Windows o MCP é o próprio `windows-agent.exe`.
    pub fn binary(&self) -> PathBuf {
        if cfg!(windows) { self.exe() } else { self.install_dir().join(NAME) }
    }
    pub fn ssh_config(&self) -> PathBuf {
        self.home.join(".ssh").join("config")
    }
    /// O principal sempre; de cada conta, só o `.claude.json` que já existe (o da conta padrão, mesmo
    /// antes) e não é o próprio principal (`CLAUDE_CONFIG_DIR` apontando para o HOME).
    pub fn config_files(&self) -> Vec<PathBuf> {
        let main = self.main_file();
        let main_real = identity(&main);
        let default_file = self.default_account.as_ref().filter(|dir| dir.is_dir()).map(|dir| dir.join(".claude.json"));
        let accounts: Vec<PathBuf> = self.accounts.iter().map(|dir| dir.join(".claude.json"))
            .filter(|p| (p.is_file() || Some(p) == default_file.as_ref()) && identity(p) != main_real)
            .collect();
        std::iter::once(main).chain(accounts).collect()
    }
}

/// Caminho físico de um `.claude.json`: o canônico ou, antes de o arquivo existir, a pasta canônica mais o nome.
fn identity(file: &Path) -> Option<PathBuf> {
    file.canonicalize().ok().or_else(|| Some(file.parent()?.canonicalize().ok()?.join(file.file_name()?)))
}

/// Há release do hcu para esta plataforma (Windows e Linux x86_64).
pub fn supported() -> bool {
    cfg!(windows) || (cfg!(target_os = "linux") && cfg!(target_arch = "x86_64"))
}

/// O `strerror` do Python: a mensagem do sistema sem o " (os error N)" do Rust.
fn strerror(error: &std::io::Error) -> String {
    hangar_core::fs::os_error_parts(error).0
}
