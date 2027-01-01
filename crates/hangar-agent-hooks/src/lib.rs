//! Hooks de marcador dos agentes (Claude e Codex) como subcomandos do `hangar-server`: leem o evento
//! JSON no stdin e gravam `<config>/.hangar-{state,active,prompt,preview,askq}` sem servidor, sem
//! interpretador. A memória privada consulta o servidor local e só o Jev do `nav-hook` usa a rede externa. Um hook nosso nunca
//! barra o agente.
#![deny(unsafe_code)]

pub mod askq;
pub mod coord_stop;
mod input;
mod integrations;
pub mod log;
mod marker;
mod memory;
pub mod nav;
pub mod night;
pub mod origin;
pub mod preview;
mod sessions;
pub mod state;
pub mod tree;

pub use integrations::line as integrations_line;
pub use memory::{brief as memory_brief, context_text, message as memory_message, message_for as memory_message_for, drop_previous as drop_previous_recall, recall, recall_request};

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

/// Os subcomandos deste crate, na forma gravada nos `settings.json`/`hooks.json`.
pub const MODES: &[&str] = &["state-hook", "preview-hook", "nav-hook", "askq-capture", "coord-stop-hook"];
/// `~/.hangar/<ROSTER>/<session_id>.json`: a lista de sessões que cada conversa Claude já recebeu. Fica fora
/// da pasta da conta porque a conversa muda de conta no limite e volta.
pub const ROSTER: &str = "roster";
/// `~/.hangar/<INTEGRATIONS_INDEX>`: as integrações que os agentes podem chamar (contrato C6), gravado pelo servidor.
pub const INTEGRATIONS_INDEX: &str = "integrations-index.json";
/// `~/.hangar/<INTEGRATIONS_SENT>/<session_id>.json`: a linha de integrações que cada conversa Claude já recebeu.
pub const INTEGRATIONS_SENT: &str = "integrations-sent";
/// `~/.hangar/<NIGHT_SENT>/<session_id>.json`: a regra do modo noite que cada conversa Claude já recebeu.
pub const NIGHT_SENT: &str = "night-sent";
/// As pastas do que já foi enviado a cada conversa: somem ao recomeçar o contexto e quando a conversa morre.
pub const SENT_FOLDERS: [&str; 3] = [ROSTER, INTEGRATIONS_SENT, NIGHT_SENT];

pub fn is_mode(name: &str) -> bool {
    MODES.contains(&name)
}

/// O que o hook lê do processo, separado para o teste montar o seu.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// A casa do usuário (`HOME`; no Windows, `USERPROFILE`).
    pub home: Option<PathBuf>,
    /// Variáveis que os hooks consultam; ausente e vazia valem o mesmo onde o Python usava `or`.
    pub vars: BTreeMap<String, String>,
}

/// As variáveis que algum hook lê. `PATH` vai junto para o `tmux` do `nav-hook` ser achado pelo mesmo.
const VARS: &[&str] = &[
    "CP_PROVIDER", "CP_SESSION_NAME", "HANGAR_MEMORY_BETA",
    "CLAUDE_CONFIG_DIR", "CP_SESSION_KEY", "HANGAR_CANO_KEY", "TMUX", "TMUX_PANE", "HANGAR_JEV", "TYPESAFE_API_KEY",
    "JEV_ENDPOINT", "JEV_MODEL", "LOCALAPPDATA", "PATH",
];

impl Context {
    pub fn from_process() -> Self {
        let vars = VARS.iter()
            .filter_map(|key| std::env::var_os(key).map(|value| ((*key).to_owned(), value.to_string_lossy().into_owned())))
            .collect();
        Self { home: std::env::home_dir(), vars }
    }

    /// O valor não vazio: o `os.environ.get(x) or …` do Python.
    pub fn var(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str).filter(|value| !value.is_empty())
    }

    /// A chave de registro desta sessão, que não muda no rename.
    pub fn session_key(&self) -> Option<&str> {
        self.var("CP_SESSION_KEY").or_else(|| self.var("HANGAR_CANO_KEY"))
    }

    /// Pasta base dos marcadores: `CLAUDE_CONFIG_DIR` não vazio, senão `~/.claude`.
    pub fn config_base(&self) -> Option<PathBuf> {
        self.var("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| Some(self.home.as_ref()?.join(".claude")))
    }
}

/// O que o processo do hook devolve ao agente.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub code: u8,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Um hook pelo nome, com stdin e contexto dados. `None` = nome que não é deste crate.
pub fn handle(mode: &str, stdin: &[u8], context: &Context) -> Option<Outcome> {
    Some(match mode {
        "state-hook" => state::handle(stdin, context, &tree::System, tree::parent_pid()),
        "preview-hook" => preview::handle(stdin, context),
        "nav-hook" => nav_hook(stdin, context),
        "askq-capture" => askq::handle(stdin, context),
        "coord-stop-hook" => coord_stop::handle_codex(stdin, context),
        _ => return None,
    })
}

/// O `nav-hook` registrado: a dica do navegador e a lista de sessões vivas numa saída só, porque o
/// agente lê um JSON por hook. A lista não depende do app desktop no ar; a dica, sim.
fn nav_hook(stdin: &[u8], context: &Context) -> Outcome {
    let panes = nav::Panes::new(context);
    let hint = nav::hint_or_log(stdin, context, &panes);
    let roster = sessions::text(stdin, context, &panes);
    let origin = origin_text(stdin, context, &panes);
    let integrations = integrations::text(stdin, context);
    let night = night::text(stdin, context);
    let text = [origin, hint, roster, integrations, night].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
    nav::output(Some(text.as_str()).filter(|text| !text.is_empty()))
}

/// A origem da mensagem do dono (`origin`); aviso automático não tem dono.
fn origin_text(stdin: &[u8], context: &Context, panes: &nav::Panes<'_>) -> Option<String> {
    let prompt = sessions::person_prompt(stdin)?;
    origin::text(&prompt, || sessions::own_name(context, panes), context.home.as_ref()?, input::now())
}

/// O subcomando inteiro: stdin do agente, ambiente do processo, saídas e código.
pub fn run(mode: &str, local_server: impl FnOnce() -> Result<(String, String), String>) -> ExitCode {
    let mut stdin = Vec::new();
    let read = std::io::stdin().lock().read_to_end(&mut stdin);
    let outcome = match read {
        Ok(_) => {
            let context = Context::from_process();
            let mut outcome = handle(mode, &stdin, &context).unwrap_or_else(|| Outcome { code: 2, ..Outcome::default() });
            if mode == "state-hook" && let Some(output) = memory::output(&stdin, &context, local_server) {
                outcome.stdout = output;
            }
            outcome
        }
        // Só a prévia avisava a falha de leitura; os outros calavam.
        Err(_) if mode == "preview-hook" => preview::failure("OSError"),
        Err(_) => Outcome::default(),
    };
    if !outcome.stdout.is_empty() {
        let _ = std::io::stdout().lock().write_all(&outcome.stdout);
    }
    if !outcome.stderr.is_empty() {
        let _ = std::io::stderr().lock().write_all(&outcome.stderr);
    }
    ExitCode::from(outcome.code)
}
