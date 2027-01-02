//! A rodada do Assistente (`service::round`) neste servidor: os motores rodando com as contas daqui e o que o pedido
//! leva desta máquina.
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures_util::future::BoxFuture;
use hangar_api::assistant::{EngineProvider, Round, RoundOrigin, RoundTrigger};
use hangar_assistant::Error;
use hangar_dream::run::ModelError;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::engine::{self, Classified, Failure};
use super::service::host::Attachments;
use super::service::round::private_write;
use super::{service, shared};
use crate::accounts::AccountGuard;
use crate::claude_p::Output;
use crate::dictation::context::Context;
use crate::dream::cli::{self, Login, Spec};
use crate::routes::AppState;

pub use super::service::round::{Attempt, Executor, Machine, Prompt, ROUND_TIMEOUT, RoundMcp};
pub(crate) use super::service::round::{ROUND_SAFETY_USD, local_zone};

/// O modelo do Claude quando a entrada não diz nenhum.
const DEFAULT_CLAUDE_MODEL: &str = "sonnet";
/// Imagens do dono que seguem por rodada: o resto vira nota no pedido.
const IMAGES_MAX: usize = 5;
const FOLDERS_IN_PROMPT: usize = 20;
/// A falha de `open_codex` na conta cuja pasta não existe.
pub(super) const NO_ACCOUNT_FOLDER: &str = "a pasta da conta não existe";

/// [`service::round::run_round_from`] neste servidor.
///
/// # Errors
///
/// O erro do store ao abrir ou fechar a rodada.
pub async fn run_round_from(
    st: &Arc<AppState>,
    executor: &dyn Executor,
    trigger: RoundTrigger,
    since: Option<DateTime<Utc>>,
    origin: Option<RoundOrigin>,
    now: DateTime<Utc>,
) -> Result<Round, Error> {
    service::round::run_round_from(&shared(st), executor, trigger, since, origin, now).await
}

/// Sobe o despachante com os motores desta máquina.
pub fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    service::round::spawn(st.clone(), Box::new(Cli { st }))
}

/// Como o fim do `claude -p` da rodada se lê.
pub(super) fn claude_outcome(out: &Output) -> Classified {
    match cli::classify(out) {
        Ok(_) => Classified::Done,
        Err(ModelError::Limited) => Classified::Limited,
        Err(ModelError::NotLoggedIn) => Classified::NotLoggedIn,
        Err(ModelError::Budget { .. }) => Classified::Budget,
        Err(ModelError::NoCredit) => Classified::Failed("a conta está sem crédito.".into()),
        Err(ModelError::Other(reason)) if reason == "dream_unparsed_output" => {
            Classified::Failed(format!("o claude -p saiu sem resultado (código {}): {}", out.code, cli::last_line(&out.stderr)))
        }
        Err(ModelError::Other(reason)) => Classified::Failed(reason),
        Err(ModelError::Timeout { .. } | ModelError::Stopped { .. }) => Classified::Failed("foi interrompida.".into()),
    }
}

/// Os programas dos motores desta máquina.
pub struct Cli {
    pub st: Arc<AppState>,
}

impl Executor for Cli {
    fn run<'a>(&'a self, attempt: Attempt<'a>) -> BoxFuture<'a, Result<Output, Failure>> {
        Box::pin(async move {
            match attempt.engine.provider {
                EngineProvider::Claude => self.claude(attempt).await,
                EngineProvider::Codex => self.codex(attempt).await,
                EngineProvider::Antigravity => self.antigravity(attempt).await,
            }
        })
    }

    fn quotas(&self, fresh: bool) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let bridge = crate::accounts::http::bridge(&self.st).ok();
            let rows = self.st.accounts.quotas(bridge, false, !fresh).await.map_err(|e| e.code.to_owned())?;
            let mut rows = rows.as_array().cloned().unwrap_or_default();
            let st = self.st.clone();
            let ids = tokio::task::spawn_blocking(move || account_ids(&st)).await.unwrap_or_default();
            for row in &mut rows {
                if let Some(conta) = row["id"].as_str().and_then(|id| ids.get(id)) {
                    row["conta"] = json!(conta);
                }
            }
            Ok(rows)
        })
    }

    fn machine(&self) -> BoxFuture<'_, Machine> {
        machine(self.st.clone())
    }
}

impl Cli {
    async fn claude(&self, attempt: Attempt<'_>) -> Result<Output, Failure> {
        let turn = (!attempt.prompt.images.is_empty()).then(|| cli::Turn::new(attempt.prompt.images.to_vec(), attempt.prompt.text));
        let spec = Spec {
            model: attempt.engine.model.as_deref().unwrap_or(DEFAULT_CLAUDE_MODEL),
            effort: attempt.effort,
            input: turn.as_ref().map_or(cli::Input::Text(attempt.prompt.text), cli::Input::Turn),
            workdir: attempt.mcp.dir,
            // A rodada usa a cota da conta e quem a segura é o teto de uso (`engine::candidates`); este freio só para a
            // rodada que dispara em conta sem leitura de cota.
            budget_usd: Some(ROUND_SAFETY_USD),
            login: Login::Account(attempt.engine.account.as_deref().map(Path::new)),
            tools: "",
            mcp_config: Some(attempt.mcp.config),
            allowed_tools: Some("mcp__assistant"),
            permission_mode: None,
            timeout: ROUND_TIMEOUT,
            // Sem `HANGAR_*` o `hangar-mcp-headers` não acha um pane, e o servidor não toma a rodada por sessão viva.
            env_prefixes: &["ANTHROPIC_", "CLAUDE_", "CP_", "HANGAR_", "TMUX"],
            on_line: attempt.on_line,
        };
        cli::run(self.st.accounts.claude_command(), spec, stopped(attempt.stop)).await.map_err(failure)
    }

    async fn codex(&self, attempt: Attempt<'_>) -> Result<Output, Failure> {
        let st = &self.st;
        let start = Failure::Start;
        let (context, _guard, mut command) = open_codex(st, attempt.engine.account.as_deref()).map_err(start)?;
        // Uma pasta por tentativa: a conta seguinte grava as mesmas imagens sem esbarrar nas da anterior.
        let images_dir = tempfile::Builder::new().prefix("imagens-").tempdir_in(attempt.mcp.dir).map_err(|e| start(format!("imagem do dono: {}", e.kind())))?;
        let images = image_files(images_dir.path(), attempt.prompt.images).map_err(|e| start(format!("imagem do dono: {}", e.kind())))?;
        // O `--ignore-user-config` deixa de fora o modelo da conta: sem escolha na lista, vale o dela.
        let model = attempt.engine.model.clone().or_else(|| {
            crate::dictation::catalog::codex_configuration(&context.home).ok()?.get("model")?.as_str().map(str::to_owned)
        });
        command.args(engine::codex::args(crate::dictation::catalog::codex_minimal_config(), model.as_deref(), attempt.effort, attempt.mcp.url, attempt.mcp.dir, &images));
        let exec = CodexExec {
            dir: attempt.mcp.dir,
            env: &[(engine::codex::TOKEN_ENV, attempt.mcp.token)],
            text: attempt.prompt.text,
            timeout: ROUND_TIMEOUT,
            openai_only: false,
            on_line: attempt.on_line,
        };
        codex_exec(st, &context, command, exec, stopped(attempt.stop)).await
    }

    async fn antigravity(&self, attempt: Attempt<'_>) -> Result<Output, Failure> {
        let env = &self.st.accounts.env;
        let account = match attempt.engine.account.as_deref() {
            None => hangar_antigravity::paths::Account::default(),
            Some(id) => crate::accounts::antigravity::account(&env.home, id)
                .ok_or_else(|| Failure::Start(format!("a conta do Antigravity {id} não existe nesta máquina")))?,
        };
        let program = crate::cli_probe::resolve_program("agy", env).ok_or_else(|| Failure::Start("agy não encontrado".to_owned()))?;
        let mut command = tokio::process::Command::new(program);
        command.arg("acp");
        if let Some(dir) = &account.gemini_home {
            command.arg("--gemini-dir").arg(dir);
        }
        // O ambiente da conta, não o do servidor: nada da autoridade dele nem a identidade de um pane para o
        // `hangar-mcp-stdio` do perfil da conta. Sem tela e com `BROWSER` mudo: sem login o `agy` abriria o login do
        // Google na máquina, numa rodada agendada.
        let process = hangar_antigravity::env::process_env(&account, env.base.keys().cloned()).without_browser();
        let mut vars = env.base.clone();
        vars.retain(|key, _| !["CP_", "HANGAR_", "TMUX"].iter().any(|p| key.starts_with(p)));
        for key in crate::terminal_process::PRIVATE_ENV_KEYS.iter().copied().map(str::to_owned).chain(process.unset.iter().cloned()) {
            vars.remove(&key);
        }
        vars.extend(process.set.iter().map(|(k, v)| (k.clone(), v.clone())));
        command.env_clear().envs(vars);
        command.current_dir(attempt.mcp.dir);
        let driver = engine::antigravity::Driver::new(
            attempt.mcp.dir,
            attempt.mcp.url,
            attempt.mcp.token,
            attempt.engine.model.as_deref(),
            attempt.prompt.text,
            attempt.prompt.images,
        );
        engine::antigravity::run(command, driver, ROUND_TIMEOUT, attempt.on_line, stopped(attempt.stop)).await
    }
}

/// A conta Codex (`None` = a padrão), presa enquanto a guarda viver, e o `codex` ainda sem argumentos.
pub(super) fn open_codex(st: &AppState, wanted: Option<&str>) -> Result<(Context, AccountGuard, tokio::process::Command), String> {
    let accounts = st.accounts.visible_codex_accounts().map_err(|error| format!("contas Codex ilegíveis ({})", error.code))?;
    let account = accounts
        .into_iter()
        .find(|account| match wanted {
            None => account.is_default,
            Some(id) => account.id == id,
        })
        .ok_or_else(|| format!("a conta Codex {} não existe nesta máquina", wanted.unwrap_or("padrão")))?;
    let context = crate::dictation::context::account("codex", &account.home, &st.accounts.env).map_err(codex_reason)?;
    // A conta em login ou troca (trava exclusiva) não roda agora.
    let guard = crate::dictation::harness::account_guard(st, &context).map_err(codex_reason)?;
    let command = st.accounts.codex_command().ok_or_else(|| "codex CLI não encontrado".to_owned())?;
    Ok((context, guard, command))
}

/// O que uma execução do `codex exec` leva além dos argumentos.
pub(super) struct CodexExec<'a> {
    pub(super) dir: &'a Path,
    /// Somado ao ambiente da conta.
    pub(super) env: &'a [(&'a str, &'a str)],
    pub(super) text: &'a str,
    pub(super) timeout: Duration,
    /// Só a OpenAI, também se a conta trocar de provedor depois de escolhida.
    pub(super) openai_only: bool,
    pub(super) on_line: &'a (dyn Fn(&str) + Sync),
}

/// Roda o `command` de `open_codex`, já com os argumentos, no ambiente da conta.
pub(super) async fn codex_exec(
    st: &Arc<AppState>,
    context: &Context,
    mut command: tokio::process::Command,
    exec: CodexExec<'_>,
    stop: impl std::future::Future<Output = ()>,
) -> Result<Output, Failure> {
    let mut environment = context.env.clone();
    crate::dictation::harness::codex_account_overrides(&mut command, st, context, &mut environment).map_err(|code| Failure::Start(codex_reason(code)))?;
    if exec.openai_only {
        // Por último: no `-c` repetido, o `codex` fica com o fim.
        command.args(["-c", r#"model_provider="openai""#]);
    }
    command.arg("-");
    environment.extend(exec.env.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())));
    command.current_dir(exec.dir).env_clear().envs(environment);
    cli::stream(command, exec.text, exec.timeout, exec.on_line, &|_| true, stop, "codex exec").await.map_err(failure)
}

/// A falha do `claude -p` (`dream::cli`) como a da rodada.
fn failure(failure: cli::Failure) -> Failure {
    match failure {
        cli::Failure::Start(reason) => Failure::Start(reason),
        cli::Failure::Timeout => Failure::Timeout,
        cli::Failure::Stopped => Failure::Stopped,
    }
}

/// Termina quando o Assistente pede a parada (`Assistant::stop_round`).
async fn stopped(mut stop: watch::Receiver<u64>) {
    let _ = stop.changed().await;
}

/// A conta de cada linha de cota Codex e Antigravity, pelo `id` dela (o mesmo formato de `accounts::quotas`): a
/// linha não traz o id da conta, e a padrão fica `null`. Lê o disco.
fn account_ids(st: &AppState) -> HashMap<String, Option<String>> {
    let mut ids = HashMap::new();
    match st.accounts.visible_codex_accounts() {
        Ok(accounts) => ids.extend(accounts.into_iter().map(|account| {
            let path = crate::accounts::catalog::resolved(&account.home);
            (format!("codex:{}", path.to_string_lossy()), (!account.is_default).then_some(account.id))
        })),
        Err(error) => tracing::warn!(code = error.code, "contas Codex ilegíveis; a rodada do Assistente usa só a padrão delas"),
    }
    let home = &st.accounts.env.home;
    ids.extend(hangar_antigravity::paths::used_accounts(home).into_iter().map(|agy| {
        let dir = crate::accounts::catalog::resolved(&agy.gemini_dir(home));
        (format!("antigravity:{}", dir.to_string_lossy()), (!agy.is_default()).then(|| crate::accounts::antigravity::id_of(&agy)))
    }));
    ids
}

/// As imagens do dono (blocos `image` em base64) como arquivos 0600 na pasta da rodada, que some com ela.
fn image_files(dir: &Path, images: &[Value]) -> std::io::Result<Vec<std::path::PathBuf>> {
    use base64::Engine as _;
    let mut paths = Vec::new();
    for (index, block) in images.iter().enumerate() {
        let source = &block["source"];
        let Some(data) = source["data"].as_str() else { continue };
        let ext = match source["media_type"].as_str() {
            Some("image/jpeg") => "jpg",
            Some("image/gif") => "gif",
            Some("image/webp") => "webp",
            _ => "png",
        };
        let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
        let path = dir.join(format!("imagem-{index}.{ext}"));
        private_write(&path, &bytes)?;
        paths.push(path);
    }
    Ok(paths)
}

/// As pastas recentes, os agentes instalados e o nome do dono. Lê o disco: fora do executor.
fn machine(st: Arc<AppState>) -> BoxFuture<'static, Machine> {
    Box::pin(async move {
        tokio::task::spawn_blocking(move || {
            let folders = match recent_folders(&st) {
                Ok(mut folders) => {
                    folders.truncate(FOLDERS_IN_PROMPT);
                    Some(folders)
                }
                Err(code) => {
                    tracing::warn!(code, "pastas recentes ilegíveis; a rodada do Assistente segue sem elas");
                    None
                }
            };
            let agents = crate::placement::facts::installed_agents(&st.accounts.env).into_iter().map(str::to_owned).collect();
            Machine { folders, agents: Some(agents), owner: owner_name() }
        })
        .await
        .unwrap_or_else(|_| {
            tracing::warn!(code = "assistant_machine_failed", "leitura da máquina caiu; a rodada do Assistente segue sem pastas e agentes");
            Machine::default()
        })
    })
}

/// As pastas onde o dono trabalhou nesta máquina dentro da janela `RECENT_SECS`, da mais nova para a mais velha:
/// as mesmas da lista de worktrees e do balanceamento. Lê o disco: fora do executor.
fn recent_folders(st: &AppState) -> Result<Vec<String>, &'static str> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let bases = crate::worktree_context::project_bases(st)?;
    let mut recent = crate::archive_list::worktree_activities(&st.archive_machine(), &bases, now);
    recent.retain(|(_, mtime)| *mtime >= now - crate::worktree_context::RECENT_SECS);
    recent.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(recent.into_iter().map(|(cwd, _)| cwd).collect())
}

/// O código do ditado que a abertura da conta Codex devolve, dito para a conversa.
fn codex_reason(code: &str) -> String {
    match code {
        "dictation_account_busy" => "a conta está em login ou troca de conta".into(),
        "dictation_target_missing" => NO_ACCOUNT_FOLDER.into(),
        "dictation_harness_unsupported" => "a configuração da conta não é suportada".into(),
        other => other.to_owned(),
    }
}

/// Lê cada imagem do cofre, reduzida como a do `claude -p` sem terminal (`local_policy::image_block`). O que não é
/// imagem, passa do teto ou não abre vai para o pedido só pelo nome: o modelo diz ao dono que não viu.
pub(super) fn load_attachments(vault: &crate::uploads::store::UploadStore, names: &[String]) -> Attachments {
    use crate::runtime::local_policy::{IMAGE_CAP, ImageSkip, image_block, image_mime};
    let mut out = Attachments::default();
    for name in names {
        let Some(mime) = image_mime(Path::new(name)) else {
            out.unopened.push(format!("{name}: não é imagem"));
            continue;
        };
        if out.images.len() >= IMAGES_MAX {
            // A marca passa dela ao fim da rodada: o modelo precisa avisar o dono, que ela não volta.
            out.unopened.push(format!("{name}: só {IMAGES_MAX} imagens seguem por rodada, e esta não volta; peça que ele a mande de novo"));
            continue;
        }
        let opened = vault.open(super::UPLOADS_PROJECT, super::UPLOADS_FOLDER, name).map_err(ImageSkip::Unreadable);
        match opened.and_then(|(_, file)| image_block(file, mime, true)) {
            Err(ImageSkip::Unreadable(_)) => out.unopened.push(format!("{name}: {}", Attachments::UNOPENED)),
            Err(ImageSkip::TooLarge(_)) => out.unopened.push(format!("{name}: passa de {} MB", IMAGE_CAP / (1024 * 1024))),
            Ok(block) => {
                out.blocks.push(block);
                out.images.push(name.clone());
            }
        }
    }
    out
}

/// O nome do dono: o campo GECOS do usuário do sistema ou, sem ele, o `user.name` do git global. Lido uma vez
/// por processo: o git roda como processo filho.
fn owner_name() -> Option<String> {
    static OWNER: OnceLock<Option<String>> = OnceLock::new();
    OWNER.get_or_init(|| gecos_name().or_else(git_name)).clone()
}

#[cfg(unix)]
fn gecos_name() -> Option<String> {
    // SAFETY: sem efeito colateral.
    let uid = unsafe { libc::getuid() }.to_string();
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    let fields: Vec<&str> = passwd.lines().map(|line| line.split(':').collect::<Vec<_>>()).find(|f| f.get(2) == Some(&uid.as_str()))?;
    // O GECOS é "nome,sala,telefone,...": só o primeiro campo é o nome.
    let name = fields.get(4)?.split(',').next()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(not(unix))]
fn gecos_name() -> Option<String> {
    None
}

fn git_name() -> Option<String> {
    let mut command = std::process::Command::new("git");
    command.args(["config", "--global", "user.name"]).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = command.output().ok()?;
    let name = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !name.is_empty()).then_some(name)
}
