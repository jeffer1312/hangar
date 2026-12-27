//! O lançador de terminal de todo provedor: `tmux new-session` (o psmux no Windows) com o `-e`
//! completo, a conta, o escopo do systemd e o comando no dialeto do multiplexador. Port do
//! `tmux.new_session` do Python; quem monta o comando do agente é o plano de cada provedor.
#![deny(unsafe_code)]

mod scope;

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::future::BoxFuture;

use hangar_session_open_policy::AgentProvider;

pub use hangar_core::terminal_process::SERVER_SECRETS;
pub use scope::{SCOPE_RETRY, SCOPE_UNIT_MISSING, free_mib, runtime_dir_free, runtime_dir_full, scope_unit_missing, scope_wait};

/// Variável do Code Mode experimental do Claude Code: valor `1` liga.
pub const CODE_MODE_ENV: &str = "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE";

/// Variável que desliga a tela "This session belongs to another account" do Claude Code: valor `1` desliga.
pub const ACCOUNT_DIALOG_ENV: &str = "CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG";

/// A receita de relançamento distingue a escolha anterior da que a beta aplicou.
pub const AUTO_MEMORY_ENV: &str = "CLAUDE_CODE_DISABLE_AUTO_MEMORY";
pub const MEMORY_BETA_ENV: &str = "HANGAR_MEMORY_BETA";
pub const PREVIOUS_AUTO_MEMORY_ENV: &str = "HANGAR_PREVIOUS_AUTO_MEMORY";

/// Saída de um comando do multiplexador ou de um programa da abertura; `code: None` = não terminou no prazo ou não rodou.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MuxOutput { pub code: Option<i32>, pub stdout: String, pub stderr: String }

impl MuxOutput {
    fn ok(&self) -> bool { self.code == Some(0) }
}

/// Programa da abertura, pelo PATH do servidor e sem os segredos dele no ambiente.
pub async fn run_program(env: &std::collections::BTreeMap<String, String>, argv: Vec<String>, timeout: Duration) -> MuxOutput {
    let failed = |stderr: String| MuxOutput { code: None, stdout: String::new(), stderr };
    let Some((program, args)) = argv.split_first() else { return failed("comando vazio".into()) };
    let Some(exe) = hangar_core::process::resolve_program(program, env) else { return failed(format!("{program} não está no PATH")) };
    let mut command = tokio::process::Command::new(exe);
    command.args(args).env_clear().stdin(std::process::Stdio::null()).kill_on_drop(true)
        .envs(env.iter().filter(|(k, _)| !matches!(k.as_str(), "CP_AUTH_TOKEN" | "HANGAR_INTERNAL_SECRET" | "HANGAR_RUNTIME_INSTANCE" | "HANGAR_AUTH_CONTEXT")));
    match tokio::time::timeout(timeout, command.output()).await {
        Ok(Ok(out)) => MuxOutput { code: out.status.code(), stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned() },
        Ok(Err(e)) => failed(e.to_string()),
        Err(_) => failed(format!("{program} não respondeu no prazo")),
    }
}

/// O pane pedido pode estar de pé, mas o multiplexador não respondeu: quem chama não desfaz nada em volta dele.
pub const UNCERTAIN: &str = "terminal_incerto";

/// O que o multiplexador disse de uma sessão. Sem resposta (`code: None`) não é ausência.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence { Present, Absent, Unknown }

/// `has-session` em três estados, com a última linha do stderr.
pub async fn presence(mux: &dyn Mux, env: &TerminalEnv, name: &str) -> (Presence, String) {
    let out = mux.run(vec![env.program.clone(), "has-session".into(), "-t".into(), format!("={name}")]).await;
    let presence = match out.code { Some(0) => Presence::Present, Some(_) => Presence::Absent, None => Presence::Unknown };
    (presence, tail(&out.stderr))
}

/// Quem roda o multiplexador: o processo de verdade ou o falso dos testes e do harness.
pub trait Mux: Send + Sync {
    /// Prefixo do escopo transiente do systemd (`systemd-run … --`); vazio sem ele.
    fn scope(&self) -> BoxFuture<'_, Vec<String>>;
    fn run(&self, argv: Vec<String>) -> BoxFuture<'_, MuxOutput>;
    /// Uma linha do diário exportável sobre o próprio multiplexador.
    fn diary(&self, line: serde_json::Value);
}

/// O que vem da máquina e não do pedido.
#[derive(Clone, Debug)]
pub struct TerminalEnv {
    pub windows: bool,
    /// O `tmux` (psmux no Windows).
    pub program: String,
    /// As variáveis de tela (`display_env::KEYS`): as do servidor e as que faltam nele, achadas.
    pub display: Vec<(String, String)>,
    /// `CLAUDE_CONFIG_DIR` do servidor, quando ele tem um.
    pub server_config_dir: Option<String>,
    /// `~/.claude`: a conta padrão, que para o Claude Code é a ausência da variável.
    pub default_config_dir: PathBuf,
    /// Quanto o pane precisa ficar de pé depois de criado para não contar como morto ao nascer.
    pub birth: Duration,
}

impl TerminalEnv {
    /// A máquina de quem chama: o servidor ou o comando de terminal.
    pub fn local(home: &Path, env: &std::collections::BTreeMap<String, String>) -> Self {
        let var = |name: &str| env.get(name).filter(|v| !v.is_empty()).cloned();
        let display = hangar_core::display_env::for_launch(var);
        // ponytail: janela fixa; um CLI que cai depois dela passa como vivo. Prova por provedor (o
        // agente com o id da conversa no pane) quando a reabertura vier para cá.
        let birth = Duration::from_millis(if cfg!(windows) { 1500 } else { 500 });
        Self { windows: cfg!(windows), program: "tmux".into(), display, server_config_dir: var("CLAUDE_CONFIG_DIR"),
            default_config_dir: home.join(".claude"), birth }
    }
}

/// O pane que se pede: a identidade, a conta e o que roda nele.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneSpec {
    pub name: String,
    pub cwd: String,
    pub provider: AgentProvider,
    /// `CP_SESSION_KEY`: a chave do spec, a mesma em toda vida da sessão.
    pub key: String,
    /// `-e` da sessão, depois dos de todo provedor, na ordem.
    pub env: Vec<(String, String)>,
    /// Conta Claude que o pane lê; `None` = a padrão.
    pub config_dir: Option<String>,
    /// argv do que roda no pane.
    pub command: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnError {
    /// O `detalhe` do diário.
    pub code: &'static str,
    /// Última linha do stderr do multiplexador, cortada; escopo recusado com o `XDG_RUNTIME_DIR` cheio traz essa causa.
    pub stderr: String,
}

impl SpawnError {
    /// Texto próprio, que pode ir à tela; o resto do `stderr` é saída crua.
    pub fn runtime_dir_full(&self) -> Option<&str> { (self.stderr == scope::RUNTIME_DIR_FULL).then_some(&self.stderr) }
}

impl std::fmt::Display for SpawnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}: {}", self.code, self.stderr) }
}

/// `_mesmo_dir`: mesma pasta escrita de jeitos diferentes (barra, maiúscula no Windows).
fn same_dir(a: &str, b: &Path, windows: bool) -> bool {
    let norm = |p: &str| {
        let p = p.trim_end_matches(['/', '\\']).to_owned();
        if windows { p.replace('/', "\\").to_lowercase() } else { p }
    };
    norm(a) == norm(&b.to_string_lossy())
}

/// A beta só muda o ambiente do Claude. Até um relançamento da mesma receita deve
/// devolver o valor pessoal, inclusive o zero que força a memória automática.
pub fn memory_pairs<'a>(enabled: bool, get: impl Fn(&str) -> Option<&'a str>) -> Vec<(String, String)> {
    let previous = if get(MEMORY_BETA_ENV) == Some("1") { get(PREVIOUS_AUTO_MEMORY_ENV) } else { get(AUTO_MEMORY_ENV) };
    let mut pairs = Vec::new();
    if enabled {
        pairs.push((MEMORY_BETA_ENV.into(), "1".into()));
        pairs.push((AUTO_MEMORY_ENV.into(), "1".into()));
    }
    if let Some(value) = previous {
        let name = if enabled { PREVIOUS_AUTO_MEMORY_ENV } else { AUTO_MEMORY_ENV };
        pairs.push((name.into(), value.into()));
    }
    pairs
}

/// O `-e CLAUDE_CONFIG_DIR` vai quando a conta não é a padrão ou o servidor tem a variável (omitir
/// não apagaria a herança). A padrão é a ausência: exportar `~/.claude` faz o CLI ler outro `.claude.json`.
pub fn exports_config_dir(env: &TerminalEnv, config_dir: Option<&str>) -> Option<String> {
    config_dir_to_export(env.server_config_dir.as_deref(), &env.default_config_dir, env.windows, config_dir)
}

/// A regra de `exports_config_dir` sem o resto do ambiente do terminal: vale também para o sem terminal.
pub fn config_dir_to_export(server: Option<&str>, default: &Path, windows: bool, config_dir: Option<&str>) -> Option<String> {
    let chosen = config_dir.or(server).map_or_else(|| default.to_string_lossy().into_owned(), str::to_owned);
    (server.is_some() || !same_dir(&chosen, default, windows)).then_some(chosen)
}

/// `join_cmd`: o argv numa string só, no dialeto do multiplexador (POSIX: `shlex.join`; psmux:
/// aspas simples com o apóstrofo dobrado).
pub fn join(argv: &[String], windows: bool) -> String {
    argv.iter().map(|arg| quote(arg, windows)).collect::<Vec<_>>().join(" ")
}

/// O agente dentro do envelope do só leitura (`bwrap …`), por um `/bin/sh -c` lá dentro. O `exec` troca o
/// shell pelo agente: no dash ele ficaria de pai, e a restauração veria o shell em vez do agente.
pub fn sandboxed(prefix: &[String], command: &[String], windows: bool) -> Vec<String> {
    let inner = if windows { join(command, windows) } else { format!("exec {}", join(command, windows)) };
    prefix.iter().cloned().chain(["/bin/sh".into(), "-c".into(), inner]).collect()
}

/// O que só a sessão põe (ou a configuração do servidor, relida na abertura) e o que é
/// segredo do servidor. Servidor tmux subido de dentro de outra sessão teria os dela; o pane sai sem
/// os que esta não pôs por `-e`. As do motor são as que o `hangar-engine` exporta (`engines.env_de`).
pub const NOT_INHERITED: [&str; 54] = [
    "CLAUDE_CODE_SUBAGENT_MODEL", CODE_MODE_ENV, ACCOUNT_DIALOG_ENV, "CLAUDE_CODE_ENABLE_FUNCTION_HOOKS",
    AUTO_MEMORY_ENV, MEMORY_BETA_ENV, PREVIOUS_AUTO_MEMORY_ENV,
    "CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "HANGAR_PLUGIN_URL", "HANGAR_PLUGIN_TOKEN",
    "HANGAR_CLAUDE_SETTINGS", "HANGAR_JEV", "TYPESAFE_API_KEY", "JEV_ENDPOINT", "JEV_MODEL",
    "JEV_TEXTO_BASE_URL", "JEV_TEXTO_API_KEY", "JEV_TEXTO_MODELO", "JEV_TEXTO_CMD",
    "JEV_AUX_BASE_URL", "JEV_AUX_API_KEY", "JEV_AUX_MODELO", "JEV_AUX_ESFORCO", "JEV_AUX_MODE",
    "CP_ENGINE", "CP_ENGINE_ACCOUNT", "CP_ENGINE_BINDING", "CP_ENGINE_CREDENTIAL_ID", "CP_ENGINE_ACCOUNT_BASE_URL", "CP_ENGINE_SERVICE_TIER",
    "CLAUDE_CODE_MAX_CONTEXT_TOKENS", "HANGAR_ORQ_READ_ONLY", "HANGAR_CANO_KEY", "HANGAR_CANO_OWNER",
    "CP_PI_SESSION", "OMP_PROFILE",
    "ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_CUSTOM_HEADERS", "ANTHROPIC_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL", "ANTHROPIC_DEFAULT_SONNET_MODEL", "ANTHROPIC_DEFAULT_HAIKU_MODEL", "ANTHROPIC_DEFAULT_FABLE_MODEL",
    "CLAUDE_CODE_EXTRA_BODY", "CLAUDE_CODE_AUTO_COMPACT_WINDOW", "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
    "CLAUDE_CODE_DISABLE_BUNDLED_SKILLS", "CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS", "CLAUDE_CODE_DISABLE_ADAPTIVE_THINKING",
    "CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY", "CLAUDE_CODE_ENABLE_FINE_GRAINED_TOOL_STREAMING",
    "ENABLE_TOOL_SEARCH", "DISABLE_PROMPT_CACHING",
];
/// O argv do `new-session`, sem o escopo.
pub fn new_session_argv(env: &TerminalEnv, pane: &PaneSpec) -> Vec<String> {
    let mut argv: Vec<String> = [env.program.as_str(), "new-session", "-d", "-s", &pane.name, "-c", &pane.cwd, "-x", "200", "-y", "50"]
        .map(str::to_owned).into();
    let mut e = |key: &str, value: &str| argv.extend(["-e".to_owned(), format!("{key}={value}")]);
    e("COLORTERM", "truecolor");
    e("CLAUDE_CODE_TMUX_TRUECOLOR", "1");
    e("KIMI_CODE_TUI_FULL_SCREEN", "1");
    e("CP_SESSION_NAME", &pane.name);
    e("CP_PROVIDER", pane.provider.name());
    e("CP_SESSION_KEY", &pane.key);
    for (key, value) in &env.display { e(key, value); }
    for (key, value) in &pane.env { e(key, value); }
    let exported = exports_config_dir(env, pane.config_dir.as_deref());
    if let Some(dir) = &exported { e("CLAUDE_CONFIG_DIR", dir); }
    let command = join(&pane.command, env.windows);
    // `exec`: o agente vira o processo do pane e recebe o teclado. No psmux o comando roda sem shell
    // no meio, e `exec` mataria o pane ao nascer; lá o pane herda de quem chama (`client_command`).
    if env.windows {
        argv.push(command);
        return argv;
    }
    // O pane herda o ambiente do servidor tmux, de quem o subiu: a conta padrão é a ausência.
    let own = |var: &&str| pane.env.iter().any(|(key, _)| key == var);
    let unset: Vec<&str> = exported.is_none().then_some("CLAUDE_CONFIG_DIR").into_iter()
        .chain(NOT_INHERITED.iter().copied().filter(|var| !own(var))).chain(SERVER_SECRETS).collect();
    // Em argumentos separados o tmux roda direto, sem o `default-shell`: o fish carrega o `conf.d` até
    // com `-c`, e o que trava lá segura a sessão sem prazo.
    argv.extend(["/bin/sh".to_owned(), "-c".to_owned()]);
    argv.push(format!("exec env {} {command}", unset.iter().map(|var| format!("-u {var}")).collect::<Vec<_>>().join(" ")));
    argv
}

/// Última linha não vazia, cortada: vai ao diário sem trazer a saída inteira.
fn tail(stderr: &str) -> String {
    stderr.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or("").chars().take(200).collect()
}

/// Cria o pane. Escopo que o systemd recusa (o gerenciador parou de criar escopo depois da sonda)
/// repete uma vez sem ele, como o `_scope_lost` do Python.
pub async fn spawn(mux: &dyn Mux, env: &TerminalEnv, pane: &PaneSpec) -> Result<(), SpawnError> {
    let argv = new_session_argv(env, pane);
    let scope = if env.windows { Vec::new() } else { mux.scope().await };
    let mut scoped = scope.clone();
    scoped.extend(argv.iter().cloned());
    let mut output = mux.run(scoped.clone()).await;
    // Escopos criados juntos (o `orq` cria em rajada) recebem do systemd uma recusa passageira;
    // ela se repete, com o escopo e com espera; esgotada, é erro com o código dela.
    let mut waits = SCOPE_RETRY.iter();
    while !scope.is_empty() && !output.ok() && scope_unit_missing(output.stderr.as_bytes()).is_some() {
        let Some(wait) = waits.next() else {
            return Err(SpawnError { code: SCOPE_UNIT_MISSING, stderr: runtime_dir_full().map_or_else(|| tail(&output.stderr), str::to_owned) });
        };
        tokio::time::sleep(scope_wait(*wait)).await;
        output = mux.run(scoped.clone()).await;
    }
    if !scope.is_empty() && !output.ok() && output.stderr.trim_start().starts_with("Failed to ") {
        tracing::warn!(code = "systemd_scope_refused", cause = %tail(&output.stderr), "escopo do systemd recusado; o terminal sobe sem ele");
        mux.diary(serde_json::json!({"evento": "mux.scope_perdido", "nivel": "aviso", "retorno": output.code, "comando": "new-session"}));
        output = mux.run(argv).await;
    }
    // Sem resposta, a sessão pode ter nascido (e o psmux devolve diferente de zero com ela de
    // pé). Só vale se for esta: outra de mesmo nome ganhou a corrida e o pedido é recusado.
    if !output.ok() {
        match is_this_one(mux, env, pane).await {
            Presence::Present => {}
            Presence::Absent => return Err(SpawnError { code: "terminal_nao_criado", stderr: tail(&output.stderr) }),
            Presence::Unknown => return Err(SpawnError { code: UNCERTAIN, stderr: tail(&output.stderr) }),
        }
    }
    born(mux, env, &pane.name).await
}

/// O `new-session` devolve 0 com o comando morto ao nascer (binário ausente, flag recusada).
/// A janela é de relógio. Com o pid do pane (Linux), a saída do processo chega como sinal pelo
/// `pidfd`; sem ele (psmux), o `has-session` é conferido a cada 100 ms até o prazo. Sem resposta até
/// o fim é incerto, nunca "morreu".
async fn born(mux: &dyn Mux, env: &TerminalEnv, name: &str) -> Result<(), SpawnError> {
    let deadline = tokio::time::Instant::now() + env.birth;
    let died = |stderr: String| SpawnError { code: "terminal_morreu_ao_nascer", stderr };
    if let Some(pid) = pane_pid(mux, env, name).await && let Some(exited) = wait_exit(pid, deadline).await {
        return if exited { Err(died("o comando do terminal saiu logo depois de abrir".into())) } else { Ok(()) };
    }
    let mut unanswered = None;
    loop {
        tokio::time::sleep_until((tokio::time::Instant::now() + Duration::from_millis(100)).min(deadline)).await;
        match presence(mux, env, name).await {
            (Presence::Absent, stderr) => return Err(died(stderr)),
            (Presence::Unknown, stderr) => unanswered = Some(stderr),
            (Presence::Present, _) => unanswered = None,
        }
        if tokio::time::Instant::now() >= deadline { break; }
    }
    unanswered.map_or(Ok(()), |stderr| Err(SpawnError { code: UNCERTAIN, stderr }))
}

/// O pid do processo do pane; `None` fora do Linux (sem `pidfd` para esperar por ele) ou sem resposta.
async fn pane_pid(mux: &dyn Mux, env: &TerminalEnv, name: &str) -> Option<i32> {
    if !cfg!(target_os = "linux") || env.windows { return None; }
    let out = mux.run(vec![env.program.clone(), "display-message".into(), "-p".into(), "-t".into(), format!("={name}"), "#{pane_pid}".into()]).await;
    out.ok().then(|| out.stdout.trim().parse().ok()).flatten().filter(|pid| *pid > 0)
}

/// Espera o processo sair até o prazo: `Some(true)` saiu, `Some(false)` vivo no prazo, `None` sem como esperar.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
async fn wait_exit(pid: i32, deadline: tokio::time::Instant) -> Option<bool> {
    use std::os::fd::FromRawFd;
    // SAFETY: syscall sem ponteiros; o descritor devolvido passa a ser só deste `OwnedFd`.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return (std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)).then_some(true);
    }
    let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as i32) };
    let fd = tokio::io::unix::AsyncFd::with_interest(fd, tokio::io::Interest::READABLE).ok()?;
    match tokio::time::timeout_at(deadline, fd.readable()).await {
        Ok(Ok(_)) => Some(true),
        Ok(Err(_)) => None,
        Err(_) => Some(false),
    }
}

#[cfg(not(target_os = "linux"))]
async fn wait_exit(_pid: i32, _deadline: tokio::time::Instant) -> Option<bool> { None }

/// O alvo da sessão: `=nome` casa exato (sem ele o tmux cai em prefixo).
pub fn target(windows: bool, name: &str) -> String { if windows { name.into() } else { format!("={name}") } }

/// A sessão `pane.name` existe e carrega a chave deste pedido. `Absent` também quando a de mesmo nome é outra.
async fn is_this_one(mux: &dyn Mux, env: &TerminalEnv, pane: &PaneSpec) -> Presence {
    let (exists, _) = presence(mux, env, &pane.name).await;
    if exists != Presence::Present { return exists; }
    let key = mux.run(vec![env.program.clone(), "show-environment".into(), "-t".into(), target(env.windows, &pane.name), "CP_SESSION_KEY".into()]).await;
    match key.code {
        None => Presence::Unknown,
        Some(0) if key.stdout.trim() == format!("CP_SESSION_KEY={}", pane.key) => Presence::Present,
        Some(_) => Presence::Absent,
    }
}

pub fn quote(arg:&str,windows:bool)->String {
    if !arg.is_empty() && arg.chars().all(|c|c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c)) {return arg.into();}
    if !windows {return format!("'{}'",arg.replace('\'',"'\"'\"'"));}
    // O PowerShell também fecha a string nas aspas simples curvas.
    let doubled:String = arg.chars().flat_map(|c|std::iter::repeat_n(c,if "'‘’‚‛".contains(c) {2} else {1})).collect();
    format!("'{doubled}'")
}

/// O cliente do multiplexador: no psmux o pane herda o ambiente dele, e no tmux ele vira o do
/// servidor quando é ele quem o sobe. A conta vai só pelo `-e`.
pub fn client_command(program: &str) -> tokio::process::Command {
    let mut command = hangar_core::terminal_process::child_command(program);
    for var in ["CLAUDE_CONFIG_DIR"].into_iter().chain(NOT_INHERITED).chain(SERVER_SECRETS) { command.env_remove(var); }
    command
}

#[cfg(test)]
mod tests;
