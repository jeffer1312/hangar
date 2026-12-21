//! O `agy` da ligação do número de agente: uma pasta própria com o agente `ligacao`, sem terminal, sem arquivos e
//! sem a web, cujo único MCP é a ponte `hangar-server mcp-stdio --call` na identidade limitada da ligação. Roda
//! num tmux próprio (`-L`, sem a configuração da pessoa), sem janela, com o ambiente limpo e o microfone falso pelo
//! `ANTIGRAVITY_MIC`. Duas camadas fecham as ferramentas: o agente (`tools: []`, `excludeDefaultComponents`,
//! `inheritCustomizations: false`) e as regras do `--settings` desta sessão.
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

/// O nome do agente, da sessão do tmux e do servidor MCP da ligação.
pub const AGENT: &str = "ligacao";
/// O soquete do tmux da ligação, separado do tmux das sessões.
pub const SOCKET: &str = "hangar-agent-call";
/// O que o ambiente limpo leva do ambiente de quem lança.
const KEPT: [&str; 5] = ["HOME", "PATH", "LANG", "USER", "SHELL"];

/// O programa e os argumentos que o `agy` roda para falar com o MCP da ligação.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// O arquivo do agente na pasta da ligação.
#[must_use]
pub fn agent_path(dir: &Path) -> PathBuf {
    dir.join(".agents").join("agents").join(format!("{AGENT}.md"))
}

/// O `.agents/agents/ligacao.md`. Com `excludeDefaultComponents` o `agy` não mostra os MCP ao modelo: o corpo
/// diz o servidor e as ferramentas, senão o modelo nunca as chama.
#[must_use]
pub fn agent_markdown(mcp: &McpCommand, instructions: &str, tools: &[&str]) -> String {
    let quote = |text: &str| Value::String(text.to_owned()).to_string();
    let tools_section = if tools.is_empty() {
        "Nesta ligação você não tem nenhuma ferramenta: só converse.".to_owned()
    } else {
        format!("Suas ferramentas são as do servidor MCP \"{AGENT}\": chame cada uma pelo call_mcp_tool com ServerName \"{AGENT}\" e \
ToolName uma destas: {}. Você não tem terminal, arquivos nem a web.", tools.join(", "))
    };
    format!("---\nname: {AGENT}\ndescription: {}\nmainAgent: true\nsubagent: false\ntools: []\nexcludeDefaultComponents: true\n\
inheritCustomizations: false\nmcpServers:\n  - name: {}\n    command: {}\n    args: {}\n---\n\n# Ligação do agente\n\n{}\n\n\
## Ferramentas\n\n{tools_section}\n",
        quote("A voz do Assistente do Hangar na ligação do WhatsApp do agente."), quote(AGENT),
        quote(&mcp.program.to_string_lossy()), Value::from(mcp.args.clone()), instructions.trim())
}

/// As regras do `--settings` da sessão: nenhum comando, arquivo ou URL; só o MCP da ligação.
#[must_use]
pub fn settings() -> String {
    json!({"permissions": {"deny": ["command(*)", "read_file(*)", "write_file(*)", "url(*)"], "allow": [format!("mcp({AGENT}/*)")]}})
        .to_string()
}

/// O comando do pane: `env -i` com o mínimo do ambiente de quem lança, o login no arquivo da conta padrão, sem
/// navegador, e o `agy` no agente da ligação.
#[must_use]
pub fn pane_command(agy: &Path, inherited: &dyn Fn(&str) -> Option<String>, mic: &str) -> Vec<String> {
    let mut argv = vec!["env".to_owned(), "-i".to_owned()];
    for key in KEPT {
        if let Some(value) = inherited(key) {
            argv.push(format!("{key}={value}"));
        }
    }
    if inherited("LANG").is_none() {
        argv.push("LANG=C.UTF-8".to_owned());
    }
    argv.extend(["TERM=xterm-256color".to_owned(), "COLORTERM=truecolor".to_owned()]);
    let process = crate::env::process_env(&crate::Account::default(), std::iter::empty()).without_browser();
    argv.extend(process.set.into_iter().map(|(key, value)| format!("{key}={value}")));
    argv.push(format!("ANTIGRAVITY_MIC={mic}"));
    argv.push(agy.to_string_lossy().into_owned());
    argv.extend(["--agent".to_owned(), AGENT.to_owned(), "--no-server".to_owned(), "--settings".to_owned(), settings()]);
    argv
}

/// O tmux da ligação. `program` e `env` são do tmux em si; o `agy` recebe só o ambiente do `pane_command`.
#[derive(Clone, Debug)]
pub struct CallTmux {
    pub program: PathBuf,
    pub socket: String,
    pub env: Vec<(String, String)>,
}

impl Default for CallTmux {
    fn default() -> Self {
        Self { program: PathBuf::from("tmux"), socket: SOCKET.to_owned(), env: Vec::new() }
    }
}

impl CallTmux {
    fn tmux(&self) -> Command {
        let mut command = Command::new(&self.program);
        // Dentro de outro tmux o cliente leva o TMUX dele adiante; a ligação não é do tmux de ninguém.
        command.env_remove("TMUX").env_remove("TMUX_PANE");
        command.envs(self.env.iter().map(|(k, v)| (k, v)));
        command.args(["-L", &self.socket, "-f", "/dev/null"]);
        command
    }

    /// Abre o pane, sem janela, na pasta da ligação; um tmux da ligação que sobrou de antes cai primeiro.
    ///
    /// # Errors
    ///
    /// O tmux que não roda ou recusa a sessão.
    pub fn start(&self, dir: &Path, command: &[String]) -> io::Result<()> {
        self.stop()?;
        let dir = dir.to_string_lossy();
        run(self.tmux().args(["new-session", "-d", "-s", AGENT, "-x", "200", "-y", "50", "-c", &dir]).args(command))
    }

    /// Digita `text` e Enter no `agy`.
    ///
    /// # Errors
    ///
    /// O tmux que não roda ou sem a sessão.
    pub fn send_line(&self, text: &str) -> io::Result<()> {
        run(self.tmux().args(["send-keys", "-t", AGENT, "-l", text]))?;
        run(self.tmux().args(["send-keys", "-t", AGENT, "Enter"]))
    }

    /// O pane da ligação existe.
    #[must_use]
    pub fn alive(&self) -> bool {
        self.tmux().args(["has-session", "-t", AGENT]).output().is_ok_and(|out| out.status.success())
    }

    /// Fecha o tmux da ligação, e o `agy` com ele; sem tmux vivo não há o que fechar.
    ///
    /// # Errors
    ///
    /// O tmux que não roda.
    pub fn stop(&self) -> io::Result<()> {
        let out = self.tmux().arg("kill-server").output()?;
        if out.status.success() || !self.alive() {
            return Ok(());
        }
        Err(io::Error::other(format!("tmux kill-server saiu com {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim())))
    }
}

fn run(command: &mut Command) -> io::Result<()> {
    let out = command.output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!("tmux saiu com {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim())))
}
