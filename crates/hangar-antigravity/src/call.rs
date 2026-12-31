//! O `agy` da ligação do número de agente: uma pasta própria com o agente `ligacao`, sem terminal, sem arquivos e
//! sem a web, cujo único MCP é a ponte `hangar-server mcp-stdio --call` na identidade limitada da ligação. Roda
//! num tmux próprio (`-L`, sem a configuração da pessoa), sem janela, com o ambiente limpo e o microfone falso pelo
//! `ANTIGRAVITY_MIC`. A voz do Google na Voz ao vivo usa o mesmo agente, com outra pasta e outro soquete; no Windows ela abre
//! sem tmux, pelos mesmos argumentos e ambiente. Duas camadas fecham as ferramentas: o agente (`tools: []`, `excludeDefaultComponents`,
//! `inheritCustomizations: false`) e as regras do `--settings` desta sessão.
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// O nome do agente, da sessão do tmux e do servidor MCP da ligação.
pub const AGENT: &str = "ligacao";
/// O soquete do tmux da ligação, separado do tmux das sessões.
pub const SOCKET: &str = "hangar-agent-call";
/// O que o ambiente limpo leva do ambiente de quem lança.
const KEPT: [&str; 5] = ["HOME", "PATH", "LANG", "USER", "SHELL"];
/// O mesmo no Windows: sem elas o `agy` não acha a casa da pessoa nem abre soquete.
const KEPT_WINDOWS: [&str; 18] = ["USERPROFILE", "HOMEDRIVE", "HOMEPATH", "USERNAME", "PATH", "PATHEXT", "SYSTEMROOT", "WINDIR", "SYSTEMDRIVE",
    "COMSPEC", "TEMP", "TMP", "APPDATA", "LOCALAPPDATA", "PROGRAMDATA", "PROGRAMFILES", "PROCESSOR_ARCHITECTURE", "NUMBER_OF_PROCESSORS"];
/// Quanto o agy tem para sair depois do SIGTERM, antes do SIGKILL.
const GRACE: Duration = Duration::from_secs(3);
/// Quanto se espera o agy sair depois do SIGKILL.
const KILL_WAIT: Duration = Duration::from_secs(5);
/// Intervalo entre as consultas ao processo enquanto ele sai: não é filho do servidor, e sem `pidfd` não há aviso.
const POLL: Duration = Duration::from_millis(50);

/// As teclas que esvaziam a caixa do `agy`: cada `C-u` apaga uma linha ou junta a vazia à de cima.
const CLEAR_INPUT: [&str; 4] = ["C-u"; 4];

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
        quote("A voz do Assistente do Hangar numa conversa falada."), quote(AGENT),
        quote(&mcp.program.to_string_lossy()), Value::from(mcp.args.clone()), instructions.trim())
}

/// As regras do `--settings` da sessão: nenhum comando, arquivo ou URL; só o MCP da ligação.
#[must_use]
pub fn settings() -> String {
    json!({"permissions": {"deny": ["command(*)", "read_file(*)", "write_file(*)", "url(*)"], "allow": [format!("mcp({AGENT}/*)")]}})
        .to_string()
}

/// O comando do pane: `env -i` com o mínimo do ambiente de quem lança, o login no arquivo da conta padrão, sem
/// navegador, e o `agy` no agente da ligação, já com `opening` como primeira mensagem: a voz não lê o corpo do agente, só
/// a conversa.
#[must_use]
pub fn pane_command(agy: &Path, inherited: &dyn Fn(&str) -> Option<String>, mic: &str, opening: &str) -> Vec<String> {
    let mut argv = clean_env(agy, &call_env(false, inherited, mic));
    argv.extend(call_args(None, &settings()));
    argv.extend(["--prompt-interactive".to_owned(), opening.to_owned()]);
    argv
}

/// Como o [`pane_command`], com o modelo escolhido e a primeira mensagem lida de `opening`: a da Voz ao vivo leva a lista das
/// ferramentas, e o tmux recusa um comando desse tamanho.
#[must_use]
pub fn pane_command_from_file(agy: &Path, inherited: &dyn Fn(&str) -> Option<String>, mic: &str, model: &str, opening: &Path) -> Vec<String> {
    let mut argv = vec!["sh".to_owned(), "-c".to_owned(), r#"opening=$(cat "$0") && exec "$@" --prompt-interactive "$opening""#.to_owned(),
        opening.to_string_lossy().into_owned()];
    argv.extend(clean_env(agy, &call_env(false, inherited, mic)));
    argv.extend(call_args(Some(model), &settings()));
    argv
}

/// `env -i` com `env` e o programa.
fn clean_env(agy: &Path, env: &[(String, String)]) -> Vec<String> {
    ["env".to_owned(), "-i".to_owned()].into_iter().chain(env.iter().map(|(key, value)| format!("{key}={value}")))
        .chain([agy.to_string_lossy().into_owned()]).collect()
}

/// O ambiente inteiro do `agy` da ligação: o mínimo de quem lança e o login no arquivo da conta padrão, sem navegador.
#[must_use]
pub fn call_env(windows: bool, inherited: &dyn Fn(&str) -> Option<String>, mic: &str) -> Vec<(String, String)> {
    let kept: &[&str] = if windows { &KEPT_WINDOWS } else { &KEPT };
    let mut env: Vec<(String, String)> = kept.iter().filter_map(|key| Some(((*key).to_owned(), inherited(key)?))).collect();
    if !windows && inherited("LANG").is_none() {
        env.push(("LANG".to_owned(), "C.UTF-8".to_owned()));
    }
    env.extend([("TERM".to_owned(), "xterm-256color".to_owned()), ("COLORTERM".to_owned(), "truecolor".to_owned())]);
    env.extend(crate::env::process_env(&crate::Account::default(), std::iter::empty()).without_browser().set);
    env.push(("ANTIGRAVITY_MIC".to_owned(), mic.to_owned()));
    env
}

/// Os argumentos do `agy` da ligação, menos a primeira mensagem. `settings`: as regras de [`settings`] ou o arquivo com elas.
#[must_use]
pub fn call_args(model: Option<&str>, settings: &str) -> Vec<String> {
    let mut args = vec!["--agent".to_owned(), AGENT.to_owned(), "--no-server".to_owned(), "--settings".to_owned(), settings.to_owned()];
    if let Some(model) = model { args.extend(["--model".to_owned(), model.to_owned()]); }
    args
}

/// O tmux da ligação. `program` e `env` são do tmux em si; o `agy` recebe só o ambiente do `pane_command`.
#[derive(Clone, Debug)]
pub struct CallTmux {
    pub program: PathBuf,
    pub socket: String,
    pub env: Vec<(String, String)>,
    /// Quanto o agy tem para sair depois do SIGTERM do `stop`, antes do SIGKILL.
    pub grace: Duration,
}

impl Default for CallTmux {
    fn default() -> Self {
        Self { program: PathBuf::from("tmux"), socket: SOCKET.to_owned(), env: Vec::new(), grace: GRACE }
    }
}

/// O processo do pane, guardado na abertura: o `kill-server` só manda SIGHUP, que o agy pode ignorar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pane {
    pub pid: u32,
    /// O começo do processo (Linux): pid reaproveitado por outro processo não recebe sinal.
    start: Option<u64>,
}

impl Pane {
    fn of(pid: u32) -> Self {
        Self { pid, start: proc_stat(pid).and_then(|(_, start)| start) }
    }

    /// Uma linha para guardar em disco, lida por [`Pane::from_line`]; `None` sem o começo do processo, que é o que garante depois
    /// que o pid ainda é dele.
    #[must_use]
    pub fn to_line(&self) -> Option<String> {
        self.start.map(|start| format!("{} {start}", self.pid))
    }

    #[must_use]
    pub fn from_line(line: &str) -> Option<Self> {
        let (pid, start) = line.trim().split_once(' ')?;
        Some(Self { pid: pid.parse().ok()?, start: Some(start.parse().ok()?) })
    }

    /// O mesmo processo segue vivo; o zumbi já saiu, só falta quem o recolha.
    fn running(&self) -> bool {
        if cfg!(target_os = "linux") {
            return proc_stat(self.pid).is_some_and(|(state, start)| {
                !matches!(state, 'Z' | 'X') && self.start.is_none_or(|expected| start == Some(expected))
            });
        }
        Command::new("kill").args(["-0", &self.pid.to_string()]).output().is_ok_and(|out| out.status.success())
    }

    /// SIGTERM ao grupo do pane e, se ele não sair em `grace`, SIGKILL.
    fn end(&self, grace: Duration) -> io::Result<()> {
        if !self.running() {
            return Ok(());
        }
        // O tmux faz do pane o líder de um grupo: o sinal ao grupo alcança o agy e os filhos dele.
        signal_group(self.pid, "TERM")?;
        if self.exited_within(grace) {
            return Ok(());
        }
        signal_group(self.pid, "KILL")?;
        if self.exited_within(KILL_WAIT) {
            return Ok(());
        }
        Err(io::Error::other(format!("o agy da ligação (pid {}) não saiu nem com SIGKILL", self.pid)))
    }

    fn exited_within(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if !self.running() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(POLL);
        }
    }
}

/// O estado e o começo do processo em `/proc/<pid>/stat`; `None` sem o processo ou fora do Linux.
fn proc_stat(pid: u32) -> Option<(char, Option<u64>)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // O nome do programa (entre parênteses) pode ter espaço: os campos contam depois do último ')'.
    let (_, rest) = stat.rsplit_once(')')?;
    let mut fields = rest.split_whitespace();
    let state = fields.next()?.chars().next()?;
    // O campo 22 (`starttime`), contado a partir do estado, que é o 3.
    Some((state, fields.nth(18).and_then(|start| start.parse().ok())))
}

/// O sinal ao grupo inteiro; o grupo que já acabou não é erro.
fn signal_group(pgid: u32, signal: &str) -> io::Result<()> {
    Command::new("kill").args(["-s", signal, "--", &format!("-{pgid}")]).output().map(drop)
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

    /// Abre o pane, sem janela, na pasta da ligação; um tmux da ligação que sobrou de antes cai primeiro. Devolve o
    /// processo do pane para o `stop`, se o tmux o informou.
    ///
    /// # Errors
    ///
    /// O tmux que não roda ou recusa a sessão.
    pub fn start(&self, dir: &Path, command: &[String]) -> io::Result<Option<Pane>> {
        self.stop(None)?;
        let dir = dir.to_string_lossy();
        let printed = output(self.tmux().args(["new-session", "-d", "-P", "-F", "#{pane_pid}", "-s", AGENT, "-x", "200", "-y", "50",
            "-c", &dir]).args(command))?;
        Ok(String::from_utf8_lossy(&printed).trim().parse().ok().map(Pane::of))
    }

    /// Limpa a caixa do `agy` e digita `text` e Enter. O `agy` que ainda sobe pode perder o começo do texto e guardar o
    /// Enter como quebra de linha: a sobra entraria no envio seguinte.
    ///
    /// # Errors
    ///
    /// O tmux que não roda ou sem a sessão.
    pub fn send_line(&self, text: &str) -> io::Result<()> {
        run(self.tmux().args(["send-keys", "-t", AGENT]).args(CLEAR_INPUT))?;
        run(self.tmux().args(["send-keys", "-t", AGENT, "-l", text]))?;
        run(self.tmux().args(["send-keys", "-t", AGENT, "Enter"]))
    }

    /// O pane da ligação existe.
    #[must_use]
    pub fn alive(&self) -> bool {
        self.tmux().args(["has-session", "-t", AGENT]).output().is_ok_and(|out| out.status.success())
    }

    /// Fecha o tmux da ligação e, com `pane`, o grupo do `agy` que sobreviveu ao SIGHUP; sem tmux vivo não há o que
    /// fechar.
    ///
    /// # Errors
    ///
    /// O tmux que não roda, ou o `agy` que não sai nem com SIGKILL.
    pub fn stop(&self, pane: Option<&Pane>) -> io::Result<()> {
        let out = self.tmux().arg("kill-server").output()?;
        if !out.status.success() && self.alive() {
            return Err(io::Error::other(format!("tmux kill-server saiu com {}: {}", out.status,
                String::from_utf8_lossy(&out.stderr).trim())));
        }
        pane.map_or(Ok(()), |pane| pane.end(self.grace))
    }
}

fn run(command: &mut Command) -> io::Result<()> {
    output(command).map(drop)
}

fn output(command: &mut Command) -> io::Result<Vec<u8>> {
    let out = command.output()?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    Err(io::Error::other(format!("tmux saiu com {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim())))
}
