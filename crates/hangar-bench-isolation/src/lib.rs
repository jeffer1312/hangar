//! Envelope de leitura de uma execução da bancada (`hangar-bench`): o agente vê a própria cópia e o que precisa
//! para rodar (ferramentas, dependências, login do harness), e não as outras execuções, a suíte, os registros da
//! bancada, os clones de origem nem o histórico das outras conversas. A bancada pede pelo `bench_isolation` da
//! abertura; o servidor monta o envelope em volta do harness: `bwrap` no Linux, `sandbox-exec` no macOS. O Windows
//! não tem envelope.
#![forbid(unsafe_code)]

mod bwrap;
mod history;
mod seatbelt;

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use history::{claude_own_project, codex_own_home, history};

/// O pedido da bancada, no corpo da abertura e no sidecar da sessão. Caminhos absolutos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// A cópia do agente: leitura e escrita.
    pub copy: PathBuf,
    /// `/tmp` (`tmp/`) e `/var/tmp` (`var-tmp/`) da execução; sai com a cópia.
    pub scratch: PathBuf,
    /// Histórico do harness desta execução (o `CODEX_HOME` dela); fica com o registro.
    pub history: PathBuf,
    /// O que some: as outras execuções, a suíte, os registros da bancada, os clones e as worktrees deles.
    #[serde(default)]
    pub hide: Vec<PathBuf>,
}

impl Request {
    /// Caminho relativo, ou pasta escondida que cobre a pasta do usuário (some o login do harness com ela).
    ///
    /// # Errors
    ///
    /// O primeiro campo que não serve, para o humano.
    pub fn check(&self, home: &Path) -> Result<(), String> {
        let fixed = [("copy", &self.copy), ("scratch", &self.scratch), ("history", &self.history)];
        for (field, path) in fixed.into_iter().chain(self.hide.iter().map(|path| ("hide", path))) {
            if !path.is_absolute() {
                return Err(format!("bench_isolation.{field}: caminho relativo {}", path.display()));
            }
        }
        let home = real(home).map_err(|error| format!("pasta do usuário: {error}"))?;
        for path in &self.hide {
            if home.starts_with(real(path).map_err(|error| format!("bench_isolation.hide: {error}"))?) {
                return Err(format!("bench_isolation.hide: {} cobre a pasta do usuário", path.display()));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    Bwrap,
    SandboxExec,
}

impl Mechanism {
    /// O nome gravado no `record.json` (`isolation`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bwrap => "bwrap",
            Self::SandboxExec => "sandbox-exec",
        }
    }
}

/// Por que esta máquina não isola e como resolver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable {
    pub reason: String,
    pub fix: &'static str,
}

const BWRAP_MISSING_FIX: &str = "instale o bubblewrap pelo gerenciador de pacotes (apt install bubblewrap, dnf install \
    bubblewrap, pacman -S bubblewrap)";
const USERNS_FIX: &str = "libere user namespaces sem privilégio: no Ubuntu 24.04 ou mais novo, um perfil do AppArmor \
    para o bwrap ou sysctl kernel.apparmor_restrict_unprivileged_userns=0; nos outros, sysctl \
    kernel.unprivileged_userns_clone=1 e user.max_user_namespaces maior que 0";
const SANDBOX_EXEC_FIX: &str = "confira se /usr/bin/sandbox-exec existe e roda nesta versão do macOS";
const NO_MECHANISM_FIX: &str = "rode a bancada no Linux (bwrap) ou no macOS (sandbox-exec) para isolar";

/// Confere se esta máquina monta o envelope, rodando um igual ao de verdade em volta de `true`.
///
/// # Errors
///
/// O motivo e como resolver.
pub fn probe() -> Result<Mechanism, Unavailable> {
    if cfg!(target_os = "linux") {
        let argv = bwrap::probe_argv();
        run_probe(&argv, Mechanism::Bwrap, BWRAP_MISSING_FIX, USERNS_FIX)
    } else if cfg!(target_os = "macos") {
        let argv = seatbelt::probe_argv();
        run_probe(&argv, Mechanism::SandboxExec, SANDBOX_EXEC_FIX, SANDBOX_EXEC_FIX)
    } else {
        Err(Unavailable { reason: "este sistema não tem envelope de leitura para a bancada".to_owned(), fix: NO_MECHANISM_FIX })
    }
}

fn run_probe(argv: &[String], mechanism: Mechanism, missing: &'static str, refused: &'static str) -> Result<Mechanism, Unavailable> {
    let output = std::process::Command::new(&argv[0]).args(&argv[1..]).stdin(std::process::Stdio::null()).output();
    match output {
        Ok(output) if output.status.success() => Ok(mechanism),
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let last = stderr.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("sem mensagem");
            Err(Unavailable { reason: format!("{} recusou o envelope: {}", argv[0], last.trim()), fix: refused })
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(Unavailable { reason: format!("{} não está instalado", argv[0]), fix: missing })
        }
        Err(error) => Err(Unavailable { reason: format!("{} não rodou: {error}", argv[0]), fix: missing }),
    }
}

/// O envelope de uma sessão: o pedido mais o histórico do harness, resolvido por quem conhece a conta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    pub request: Request,
    /// Histórico das outras conversas do harness: some como o `hide` do pedido.
    pub hide_history: Vec<PathBuf>,
    /// Volta por cima do que sumiu, no mesmo caminho: a pasta da conversa desta execução.
    pub keep: Vec<PathBuf>,
    /// Só dentro do envelope (o `CODEX_HOME` da execução).
    pub env: Vec<(String, String)>,
}

impl Envelope {
    #[must_use]
    pub const fn new(request: Request) -> Self {
        Self { request, hide_history: Vec::new(), keep: Vec::new(), env: Vec::new() }
    }

    /// O que some, real (sem atalho) e sem o que já está dentro de outro que some; só o inexistente sai, e o que não
    /// se resolve por outro motivo é erro. Sem pasta vazia por cima (`blank_over` falso), o que o Claude lê de volta do
    /// que grava fica.
    fn hidden(&self, blank_over: bool) -> io::Result<Vec<PathBuf>> {
        let history = self.hide_history.iter().filter(|path| blank_over || !history::claude_rereads(path));
        let mut out = Vec::new();
        for path in self.request.hide.iter().chain(history) {
            if path.try_exists()? {
                out.push(real(path)?);
            }
        }
        out.sort();
        out.dedup();
        let mut kept: Vec<PathBuf> = Vec::new();
        for path in out {
            if !kept.iter().any(|parent| path.starts_with(parent)) {
                kept.push(path);
            }
        }
        Ok(kept)
    }

    /// O que volta, real (o `--bind` cai no mesmo caminho que o que some cobriu), na ordem: a cópia, as pastas da
    /// execução e as da conversa dela.
    fn visible(&self) -> io::Result<Vec<PathBuf>> {
        [&self.request.copy, &self.request.scratch, &self.request.history].into_iter().chain(&self.keep).map(|path| real(path)).collect()
    }
}

/// O comando do harness dentro do envelope. Cria as pastas da execução (`tmp`, `var-tmp`, os arquivos vazios que
/// cobrem histórico) antes de devolver.
///
/// # Errors
///
/// Pasta da execução que não cria.
pub fn wrap(mechanism: Mechanism, envelope: &Envelope, program: &[String]) -> io::Result<Vec<String>> {
    for dir in [&envelope.request.copy, &envelope.request.history].into_iter().chain(&envelope.keep) {
        std::fs::create_dir_all(dir)?;
    }
    let hidden = envelope.hidden(mechanism == Mechanism::Bwrap)?;
    match mechanism {
        Mechanism::Bwrap => bwrap::argv(envelope, &hidden, program),
        Mechanism::SandboxExec => seatbelt::argv(envelope, &hidden, program),
    }
}

/// O comando de um `bwrap` vivo é o de um envelope montado aqui: separa a bancada do só leitura da orquestração.
#[must_use]
pub fn is_bwrap_envelope(argv: &[std::ffi::OsString]) -> bool {
    bwrap::mounted(argv)
}

/// O caminho sem atalho; o que ainda não existe fica como veio, e outro erro (permissão, laço de atalho) sobe.
fn real(path: &Path) -> io::Result<PathBuf> {
    match std::fs::canonicalize(path) {
        Ok(real) => Ok(real),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path.to_owned()),
        Err(error) => Err(io::Error::new(error.kind(), format!("{}: {error}", path.display()))),
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(all(test, unix))]
mod tests;
