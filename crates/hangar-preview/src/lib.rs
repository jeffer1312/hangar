//! `hangar-server preview`: o `hangar-preview` sem o Node para os verbos do navegador da sessão (`open`, `list`, `tab`,
//! os verbos do app, `batch`, `shot`, `upload`, `folha`, `--cdp`). `objetivo` e `confere` seguem no Node
//! (`scripts/hangar-preview-jev.cjs`), repassados com a mesma saída e o mesmo código. O `scripts/hangar-preview` é só o
//! atalho que acha o binário e passa a raiz da cópia (`--root`), de onde sai o `.env` da máquina não migrada.
//!
//! Contrato: frases, códigos de saída e pedidos HTTP do script antigo; o app e o servidor não mudam.
#![forbid(unsafe_code)]

mod args;
mod commands;
mod identity;
mod text;
mod transport;

pub mod sheet;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use crate::args::Flags;

/// O texto do `help`.
pub const HELP: &str = include_str!("help.txt");

/// Saída de um processo que o comando lê.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Captured {
    pub code: i32,
    pub stdout: Vec<u8>,
}

/// Uma chamada do comando, com o ambiente lido uma vez na largada.
#[derive(Clone, Debug, Default)]
pub struct Invocation {
    /// Os argumentos depois de `preview`, já sem `--root`.
    pub args: Vec<String>,
    /// A raiz da cópia do atalho: `<raiz>/backend/.env` e `<raiz>/scripts/hangar-preview-jev.cjs`.
    pub root: Option<PathBuf>,
    /// `HOME` (ou `USERPROFILE`) de quem chama.
    pub home: PathBuf,
    /// O ambiente de quem chama.
    pub vars: BTreeMap<String, String>,
    /// A pasta de quem chama, contra a qual vale caminho relativo do `shot` e do `upload`.
    pub cwd: PathBuf,
}

/// O que vem do sistema, trocado nos testes.
pub trait Host {
    /// `tmux <args>` com a entrada vazia; `None` quando o programa não roda.
    fn tmux(&self, args: &[&str]) -> Option<Captured>;
    /// `node <script> <args>` com a entrada e a saída deste processo; devolve o código de saída dele. No Unix o processo
    /// vira o Node e só volta com o erro de não ter virado.
    fn node(&self, script: &Path, args: &[String]) -> std::io::Result<i32>;
}

/// A recusa que encerra o comando: a frase vai ao stderr com o prefixo `hangar-preview: `.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Fail {
    pub msg: String,
    pub code: u8,
}

/// O estado de uma chamada: argumentos, ambiente, saídas e o cliente HTTP.
pub(crate) struct Cx<'a> {
    pub inv: &'a Invocation,
    pub host: &'a dyn Host,
    pub flags: Flags,
    pub pos: Vec<String>,
    /// O endereço do `--cdp` (ou `HANGAR_PREVIEW_CDP`); vazio = o navegador da sessão.
    pub external: String,
    pub http: reqwest::Client,
    pub remote: Cell<bool>,
    pub warned_remote: Cell<bool>,
    /// O endereço do navegador da sessão, para a frase de reabertura quando o app cai no meio do comando.
    pub open_url: RefCell<String>,
    pub name: OnceCell<Option<String>>,
    pub token: OnceCell<Option<String>>,
    out: RefCell<&'a mut dyn Write>,
    err: RefCell<&'a mut dyn Write>,
}

struct MachineHost;

impl Fail {
    pub(crate) fn new(msg: impl Into<String>) -> Self { Fail { msg: msg.into(), code: 1 } }
}

impl Cx<'_> {
    /// Variável do ambiente de quem chama, vazia conta como ausente (o `||` do script).
    pub(crate) fn var(&self, key: &str) -> Option<&str> {
        self.inv.vars.get(key).map(String::as_str).filter(|value| !value.is_empty())
    }

    /// Uma linha no stdout (o `console.log` do script).
    pub(crate) fn say(&self, line: &str) {
        let _ = writeln!(self.out.borrow_mut(), "{line}");
    }

    /// Texto cru no stderr.
    pub(crate) fn warn(&self, text: &str) {
        let _ = write!(self.err.borrow_mut(), "{text}");
    }
}

impl Host for MachineHost {
    fn tmux(&self, args: &[&str]) -> Option<Captured> {
        let output = Command::new("tmux").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        Some(Captured { code: output.status.code().unwrap_or(1), stdout: output.stdout })
    }

    fn node(&self, script: &Path, args: &[String]) -> std::io::Result<i32> {
        // Pelo PATH com PATHEXT, como o MCP: no Windows o node pode ser só um `node.cmd`.
        let vars: Vec<(String, String)> = std::env::vars().collect();
        let node = hangar_core::process::resolve_program("node", vars.iter().map(|(k, v)| (k, v)))
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "node não está no PATH"))?;
        let mut command = Command::new(node);
        command.arg(script).args(args);
        // Um processo só, como o script antigo: o sinal a quem abriu chega ao laço do Jev, e o Node nunca fica órfão.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            Err(command.exec())
        }
        #[cfg(not(unix))]
        {
            Ok(command.status()?.code().unwrap_or(1))
        }
    }
}

/// Tira o `--root <dir>` que o atalho põe na frente dos argumentos.
pub fn split_root(args: &[String]) -> (Option<PathBuf>, Vec<String>) {
    match args {
        [flag, root, rest @ ..] if flag == "--root" => (Some(PathBuf::from(root)), rest.to_vec()),
        _ => (None, args.to_vec()),
    }
}

/// Roda o comando e devolve o código de saída do script: 0 feito, 1 recusa ou erro; `objetivo` e `confere` devolvem o
/// do Node.
pub fn run(inv: &Invocation, host: &dyn Host, input: &mut dyn Read, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let (flags, pos) = match args::parse(&inv.args) {
        Ok(parsed) => parsed,
        Err(fail) => return refuse(err, &fail),
    };
    // `??` do script: o flag vence o ambiente, mesmo vazio.
    let external = flags.cdp.clone().or_else(|| inv.vars.get("HANGAR_PREVIEW_CDP").cloned()).unwrap_or_default().trim().to_owned();
    let http = match reqwest::Client::builder().no_proxy().build() {
        Ok(http) => http,
        Err(error) => return refuse(err, &Fail::new(format!("não consegui preparar o cliente HTTP: {error}"))),
    };
    let cx = Cx {
        inv, host, flags, pos, external, http,
        remote: Cell::new(false), warned_remote: Cell::new(false), open_url: RefCell::new(String::new()),
        name: OnceCell::new(), token: OnceCell::new(), out: RefCell::new(out), err: RefCell::new(err),
    };
    match commands::run(&cx, input) {
        Ok(code) => code,
        Err(fail) => refuse(&mut **cx.err.borrow_mut(), &fail),
    }
}

/// `hangar-server preview`, com o sistema de verdade.
pub fn cli(args: &[String]) -> ExitCode {
    let (root, args) = split_root(args);
    let vars: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let home = hangar_core::account_env::AccountEnvironment::from_map(vars.clone()).home;
    let invocation = Invocation { args, root, home, vars, cwd: std::env::current_dir().unwrap_or_default() };
    let code = run(&invocation, &MachineHost, &mut std::io::stdin().lock(), &mut std::io::stdout(), &mut std::io::stderr());
    ExitCode::from(code)
}

fn refuse(err: &mut dyn Write, fail: &Fail) -> u8 {
    let _ = writeln!(err, "hangar-preview: {}", fail.msg);
    fail.code
}
