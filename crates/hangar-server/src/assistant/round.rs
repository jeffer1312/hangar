//! A rodada do Assistente: o motor da vez (`engine`) enxuto, sem perfil nem ferramenta própria, que só fala com o
//! `/mcp/assistant/` pelo token da rodada; no Claude ele vai num arquivo de `--mcp-config` 0600 apagado ao fim.
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use futures_util::future::BoxFuture;
use hangar_api::assistant::{AgentMessage, EngineProvider, FollowUpEvent, MessageKind, Round, RoundCall, RoundOrigin, RoundStatus, RoundTrigger};
use hangar_assistant::prompt::{Context, FollowUpContext, followup_prompt, is_morning, prompt};
use hangar_assistant::{Dispatcher, Error, Host, HostFuture, RoundOutcome, Store, parse_stamp};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::engine::{self, Classified, Engine, Skip, Skipped};
use super::followup::Followed;
use super::{blocking, with_store};
use crate::claude_p::Output;
use crate::dream::cli::{self, Failure, Login, Spec};
use crate::routes::AppState;

pub const ROUND_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Freio de segurança por rodada (o gasto que o `claude -p` informa), longe do que uma rodada normal usa.
pub(crate) const ROUND_SAFETY_USD: f64 = 5.0;
/// O modelo do Claude quando a entrada não diz nenhum.
const DEFAULT_CLAUDE_MODEL: &str = "sonnet";
/// Imagens do dono que seguem por rodada: o resto vira nota no pedido.
const IMAGES_MAX: usize = 5;
const MESSAGES_IN_PROMPT: usize = 30;
const FOLDERS_IN_PROMPT: usize = 20;
/// Dispensadas que o pedido lembra ao modelo.
const DISMISSED_IN_PROMPT: usize = 30;

/// Uma tentativa num motor.
pub struct Attempt<'a> {
    pub engine: &'a Engine,
    pub effort: Option<&'a str>,
    pub prompt: Prompt<'a>,
    pub mcp: &'a RoundMcp<'a>,
    /// Cada linha que o motor escreve, na ordem.
    pub on_line: &'a (dyn Fn(&str) + Sync),
    /// Muda quando o Assistente pede a parada (`Assistant::stop_round`): a tentativa morre como `Failure::Stopped`.
    pub stop: watch::Receiver<u64>,
}

/// O pedido da rodada: o texto e as imagens do dono, como blocos `image` em base64.
#[derive(Clone, Copy)]
pub struct Prompt<'a> {
    pub text: &'a str,
    pub images: &'a [Value],
}

/// Por onde o motor fala com o `/mcp/assistant/`: a pasta da rodada, o `--mcp-config` do Claude, o endereço e o token.
pub struct RoundMcp<'a> {
    pub dir: &'a Path,
    pub config: &'a Path,
    pub url: &'a str,
    pub token: &'a str,
}

/// O que a rodada sabe da máquina para o cartão sugerir `cwd` e `provider`.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    /// `None` = a leitura falhou: o pedido diz ao modelo que não há a lista.
    pub folders: Option<Vec<String>>,
    pub agents: Option<Vec<String>>,
    /// O nome do dono, para a saudação do resumo da manhã.
    pub owner: Option<String>,
}

/// O CLI, as cotas e a máquina; o teste troca os três.
pub trait Executor: Send + Sync {
    fn run<'a>(&'a self, attempt: Attempt<'a>) -> BoxFuture<'a, Result<Output, Failure>>;
    /// As linhas de cota de todas as contas; `fresh` relê em vez de usar o cache.
    fn quotas(&self, fresh: bool) -> BoxFuture<'_, Result<Vec<Value>, String>>;
    fn machine(&self) -> BoxFuture<'_, Machine>;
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
        cli::run(&self.st.accounts, spec, stopped(attempt.stop)).await
    }

    async fn codex(&self, attempt: Attempt<'_>) -> Result<Output, Failure> {
        let st = &self.st;
        let start = Failure::Start;
        let wanted = attempt.engine.account.as_deref();
        let accounts = st.accounts.visible_codex_accounts().map_err(|error| start(format!("contas Codex ilegíveis ({})", error.code)))?;
        let account = accounts
            .into_iter()
            .find(|account| match wanted {
                None => account.is_default,
                Some(id) => account.id == id,
            })
            .ok_or_else(|| start(format!("a conta Codex {} não existe nesta máquina", wanted.unwrap_or("padrão"))))?;
        let context = crate::dictation::context::account("codex", &account.home, &st.accounts.env).map_err(|code| start(codex_reason(code)))?;
        // A conta em login ou troca (trava exclusiva) não roda agora.
        let _guard = crate::dictation::harness::account_guard(st, &context).map_err(|code| start(codex_reason(code)))?;
        let mut command = st.accounts.codex_command().ok_or_else(|| start("codex CLI não encontrado".to_owned()))?;
        // Uma pasta por tentativa: a conta seguinte grava as mesmas imagens sem esbarrar nas da anterior.
        let images_dir = tempfile::Builder::new().prefix("imagens-").tempdir_in(attempt.mcp.dir).map_err(|e| start(format!("imagem do dono: {}", e.kind())))?;
        let images = image_files(images_dir.path(), attempt.prompt.images).map_err(|e| start(format!("imagem do dono: {}", e.kind())))?;
        // O `--ignore-user-config` deixa de fora o modelo da conta: sem escolha na lista, vale o dela.
        let model = attempt.engine.model.clone().or_else(|| {
            crate::dictation::catalog::codex_configuration(&context.home).ok()?.get("model")?.as_str().map(str::to_owned)
        });
        command.args(engine::codex::args(model.as_deref(), attempt.effort, attempt.mcp.url, attempt.mcp.dir, &images));
        let mut environment = context.env.clone();
        crate::dictation::harness::codex_account_overrides(&mut command, st, &context, &mut environment).map_err(|code| start(codex_reason(code)))?;
        command.arg("-");
        environment.insert(engine::codex::TOKEN_ENV.to_owned(), attempt.mcp.token.to_owned());
        command.current_dir(attempt.mcp.dir).env_clear().envs(environment);
        cli::stream(command, attempt.prompt.text, ROUND_TIMEOUT, attempt.on_line, &|_| true, stopped(attempt.stop), "codex exec").await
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

fn private_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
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

enum Outcome {
    Done,
    Limited,
    /// Nenhuma conta com login, com as que foram tentadas.
    NotLoggedIn(Vec<String>),
    /// Nenhuma conta abaixo de `Settings::quota_ceiling_pct`, com ele.
    OverCeiling(u32),
    /// Nenhum motor da lista pôde rodar, cada um com o motivo.
    NoEngine(Vec<String>),
    /// O motor nem subiu (conta que sumiu, em login, sem o programa): a rodada segue para o próximo.
    Unavailable(String),
    Failed(String),
    Stopped,
}

/// Fecha o MCP da rodada em qualquer saída de `run_round`, até por pânico: o token não sobrevive à rodada.
struct EndRound<'a> {
    assistant: &'a super::Assistant,
    round_id: &'a str,
}

impl Drop for EndRound<'_> {
    fn drop(&mut self) {
        self.assistant.end_round(self.round_id);
    }
}

/// Abre, roda e fecha a rodada no store. `Err` só quando nem a abertura ou o fim dela se gravam; o
/// resto (falha, limite) volta `Ok` com esse estado e uma mensagem à vista no Assistente.
///
/// # Errors
///
/// O erro do store ao abrir ou fechar a rodada.
pub async fn run_round(
    st: &Arc<AppState>,
    executor: &dyn Executor,
    trigger: RoundTrigger,
    since: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Result<Round, Error> {
    run_round_from(st, executor, trigger, since, None, now).await
}

/// `run_round` atendendo também o lote de `origin`, que vai gravado na rodada e entra no pedido.
///
/// # Errors
///
/// Os mesmos de `run_round`.
pub async fn run_round_from(
    st: &Arc<AppState>,
    executor: &dyn Executor,
    trigger: RoundTrigger,
    since: Option<DateTime<Utc>>,
    origin: Option<RoundOrigin>,
    now: DateTime<Utc>,
) -> Result<Round, Error> {
    let clock = Instant::now();
    // O relógio pode ter voltado depois da última rodada.
    let since = since.map(|since| since.min(now));
    // Antes de abrir: um `stop_round` daqui em diante já para esta rodada.
    let stop = st.assistant.stop_signal();
    let (store, round) = with_store(st, move |store| Ok((store.clone(), store.start_round_from(trigger, since, origin, now)?))).await?;
    let token = st.assistant.begin_round(&round.id, trigger);
    // O lote vai no pedido: a rodada já começa tendo lido texto de terceiros.
    if let Some(RoundOrigin::Whatsapp { messages }) = &round.origin
        && !messages.is_empty()
    {
        st.assistant.mark_third_party_read(&round.id);
        st.assistant.attach_whatsapp(&round.id, messages.clone());
    }
    let followed = match &round.origin {
        Some(RoundOrigin::SessionFollowUp { followup, .. }) => load_followed(st, followup).await,
        _ => None,
    };
    if let Some(followed) = &followed {
        st.assistant.attach_followup(&round.id, followed.clone());
    }
    // A lista avisa que a rodada começou (`ListEvent::running`).
    st.assistant.mark_changed();
    let _grant = EndRound { assistant: &st.assistant, round_id: &round.id };
    let calls = Mutex::new(Vec::new());
    let cost = Mutex::new(None);
    let mut account = None;
    let run = Run { store: &store, round: &round, token: &token, calls: &calls, cost: &cost, stop: &stop, followed: followed.as_ref(), now };
    let outcome = if followed.is_none() && matches!(round.origin, Some(RoundOrigin::SessionFollowUp { .. })) {
        Outcome::Failed("o acompanhamento da sessão não se leu".to_owned())
    } else {
        attempt(st, executor, &run, &mut account).await
    };
    let stopped = matches!(outcome, Outcome::Stopped);
    let mut writes = st.assistant.end_round(&round.id).unwrap_or_default();
    let end = now + chrono::Duration::from_std(clock.elapsed()).unwrap_or_default();
    // Decidido pelo que a rodada deixou na conversa, já no banco: sem nada dela, "nada novo" ou o que não leu.
    let quiet = match &followed {
        // O dono sempre fica sabendo que a sessão parou.
        Some(followed) => matches!(outcome, Outcome::Done).then(|| (MessageKind::System, followed.headline())),
        None => (matches!(outcome, Outcome::Done) && !writes.acted).then(|| unwritten(&writes)),
    };
    let (status, note) = match outcome {
        Outcome::Done => (RoundStatus::Done, None),
        Outcome::Limited => (RoundStatus::Limited, Some((MessageKind::System,
            "As contas que o Assistente usa estão no limite de uso. Ele tenta de novo no próximo horário.".to_owned()))),
        Outcome::OverCeiling(pct) => (RoundStatus::Limited, Some((MessageKind::System, format!(
            "As contas que o Assistente usa estão acima de {pct}% de uso, o teto dele. Ele tenta de novo no próximo horário.")))),
        Outcome::NotLoggedIn(accounts) => (RoundStatus::Failed, Some((MessageKind::System, format!(
            "Nenhuma conta com login ({}). Entre numa delas em Configurações › Contas.", accounts.join(", "))))),
        Outcome::Unavailable(reason) => (RoundStatus::Failed, Some((MessageKind::System, format!("A rodada falhou: {reason}")))),
        Outcome::NoEngine(skipped) => (RoundStatus::Failed, Some((MessageKind::System, format!(
            "Nenhum motor do Assistente pode rodar aqui: {}.", skipped.join(", "))))),
        Outcome::Stopped => (RoundStatus::Failed, Some((MessageKind::System, "Rodada interrompida.".to_owned()))),
        Outcome::Failed(reason) => {
            let reason = reason.replace(&token, "[token]");
            tracing::warn!(code = "assistant_round_failed", round = %round.id, %reason, "rodada do Assistente falhou");
            (RoundStatus::Failed, Some((MessageKind::System, format!("A rodada falhou: {reason}"))))
        }
    };
    let (note, alert) = match &followed {
        Some(followed) if !stopped => {
            let round_id = round.id.clone();
            // Como o despachante decide se repete a rodada.
            let told = status == RoundStatus::Done
                || with_store(st, move |store| store.round_told_owner(&round_id)).await.unwrap_or_else(|error| {
                    tracing::warn!(code = error.code, detail = ?error.detail, "conversa da rodada de acompanhamento ilegível");
                    false
                });
            followup_end(followed, status, told, writes.cards, note)
        }
        _ => (note, None),
    };
    // O erro do motor pode trazer o cabeçalho com o token da rodada.
    let note = note.map(|(kind, text)| (kind, text.replace(&token, "[token]")));
    let calls: Vec<RoundCall> = calls.into_inner().unwrap_or_else(PoisonError::into_inner).into_iter()
        .map(|(_, mut call)| {
            if call.tool == "assistant_media" {
                call.file = writes.media_file(&call.arguments);
            }
            call
        })
        .collect();
    let recorded = RoundOutcome {
        actions: std::mem::take(&mut writes.actions),
        cost_usd: cost.into_inner().unwrap_or_else(PoisonError::into_inner),
        stopped,
    };
    let round_id = round.id.clone();
    let finished = blocking(move || {
        let note = match quiet.map(|quiet| (store.round_wrote(&round_id), quiet)) {
            None => note,
            Some((Ok(wrote), quiet)) => (!wrote).then_some(quiet),
            Some((Err(error), _)) => {
                tracing::warn!(code = error.code, detail = ?error.detail, round = %round_id, "rodada do Assistente sem saber se escreveu; sem linha de fim");
                None
            }
        };
        if let Some((kind, text)) = note
            && let Err(error) = store.add_message(kind, &text, Some(&round_id), None, end)
        {
            tracing::warn!(code = error.code, detail = ?error.detail, "mensagem do fim da rodada do Assistente não gravada");
        }
        let finished = store.finish_round_with(&round_id, status, account.as_deref(), calls, recorded, end);
        if let Err(error) = &finished {
            tracing::warn!(code = error.code, detail = ?error.detail, round = %round_id, "fim da rodada do Assistente não gravado");
            // Sem isso ela ficaria `running` até a próxima subida.
            if let Err(error) = store.fail_running(end) {
                tracing::warn!(code = error.code, detail = ?error.detail, round = %round_id, "rodada do Assistente ficou running");
            }
        }
        finished
    })
    .await;
    st.assistant.mark_changed();
    let finished = finished.map(|round| super::http::with_steps(st, round));
    // O push sai mesmo com o fim não gravado: a mensagem dele já está no banco.
    let notify = match (writes.notify, alert) {
        (None, Some(headline)) => {
            let round_id = round.id.clone();
            let last = with_store(st, move |store| store.round_last_message(&round_id)).await.unwrap_or_else(|error| {
                tracing::warn!(code = error.code, detail = ?error.detail, "mensagem da rodada de acompanhamento ilegível; sem push");
                None
            });
            last.map(|(id, text)| (id, if text.trim().is_empty() { headline } else { text }))
        }
        (notify, _) => notify,
    };
    if !stopped && let Some((id, text)) = &notify {
        match crate::push::send::Sender::from_state(st.clone()) {
            Ok(sender) => sender.assistant(&st.current_server_id(), id, text),
            Err(code) => tracing::warn!(code, "push do Assistente sem configuração"),
        }
        drop(super::zap::forward_post(st, id, text));
    }
    finished
}

/// A linha do fim da rodada de acompanhamento e o aviso ao dono: pergunta, permissão, queda, limite e cartão chamam mesmo
/// sem o modelo pedir; a conclusão normal, não. A rodada que ainda vai tentar de novo não deixa nenhum dos dois.
/// `told`: ela terminou ou já falou com o dono.
fn followup_end(followed: &Followed, status: RoundStatus, told: bool, cards: bool, note: Option<(MessageKind, String)>)
    -> (Option<(MessageKind, String)>, Option<String>) {
    if !told && !followed.follow.last_try() {
        return (None, None);
    }
    let headline = followed.headline();
    let note = note.filter(|_| !told).map(|(kind, text)| {
        let why = if status == RoundStatus::Limited { "As contas que o Assistente usa estão no limite de uso." } else { &text };
        (kind, format!("{headline} Não consegui ler o resultado. {why}"))
    });
    let alert = if cards {
        Some(format!("{headline} Há um cartão para você aprovar."))
    } else {
        (followed.event() != FollowUpEvent::Finished).then_some(headline)
    };
    (note, alert)
}

/// O acompanhamento e o item do diário dele, para a rodada que o atende.
async fn load_followed(st: &Arc<AppState>, id: &str) -> Option<Followed> {
    let id = id.to_owned();
    let read = with_store(st, move |store| {
        let Some(follow) = store.followup(&id)? else { return Ok(None) };
        // O item apagado do diário não impede a rodada: ela só perde a ordem do dono.
        let journal = follow.journal_id.as_deref().and_then(|journal| store.journal_entry(journal).ok());
        Ok(Some(Followed { follow, journal }))
    })
    .await;
    read.unwrap_or_else(|error| {
        tracing::warn!(code = error.code, detail = ?error.detail, "acompanhamento da sessão ilegível");
        None
    })
}

/// A rodada que terminou sem gravar: "Nada novo.", ou o que ela não conseguiu ler.
fn unwritten(writes: &super::RoundWrites) -> (MessageKind, String) {
    let Some((_, reason)) = writes.read_failures.last() else {
        return (MessageKind::Quiet, "Nada novo.".to_owned());
    };
    let names: Vec<&str> = writes.read_failures.iter().map(|(id, _)| id.as_str()).collect();
    (MessageKind::System, format!("Não consegui ler {}: {reason}", names.join(", ")))
}

/// O que as tentativas de uma rodada dividem.
struct Run<'a> {
    store: &'a Arc<Store>,
    round: &'a Round,
    token: &'a str,
    /// Cada chamada com o `id` do `tool_use` dela.
    calls: &'a Mutex<Vec<(String, RoundCall)>>,
    /// O gasto somado das tentativas que o informam (só o `claude -p`).
    cost: &'a Mutex<Option<f64>>,
    stop: &'a watch::Receiver<u64>,
    /// A rodada só acompanha esta sessão.
    followed: Option<&'a Followed>,
    now: DateTime<Utc>,
}

/// Roda no motor da vez e, no limite ou sem login, segue para o próximo da lista. `account` fica com o último usado.
async fn attempt(st: &AppState, executor: &dyn Executor, run: &Run<'_>, account: &mut Option<String>) -> Outcome {
    let Run { store, round, token, calls, cost, stop, followed, now } = *run;
    let store = store.clone();
    let by_owner = round.trigger == RoundTrigger::Owner;
    // `last_summary`, não as mensagens do pedido: um dia movimentado as empurra para fora da janela.
    let round_id = round.id.clone();
    let read = blocking(move || {
        let messages = store.messages(None, MESSAGES_IN_PROMPT)?;
        let (pending, left_out) = if by_owner {
            // A última do dono que este pedido leva: com a rodada `done`, o que veio até ela fica respondido.
            let last = messages.iter().rev().find(|m| m.kind == MessageKind::Owner);
            if let Some(last) = last {
                store.set_last_owner_message(&round_id, &last.id)?;
            }
            let answered = store.answered_owner_message(&round_id)?;
            // Até a última mensagem lida: a imagem que chegou depois vai com o texto dela, na rodada seguinte.
            let until = messages.last().map(|m| m.id.as_str());
            let (pending, left_out) = store.owner_attachments_after(answered.as_deref(), until, MESSAGES_IN_PROMPT)?;
            // Da mensagem mais nova para a mais velha: passando do teto de imagens, quem fica de fora é a mais antiga.
            (pending.into_iter().rev().flat_map(|m| m.attachments).collect::<Vec<String>>(), left_out)
        } else {
            (Vec::new(), 0)
        };
        Ok((store.settings()?, messages, pending, left_out, store.open_cards()?, store.last_summary()?, store.tracked_pendings(now)?,
            store.dismissed_pendings(DISMISSED_IN_PROMPT)?, store.never_suggest_titles(DISMISSED_IN_PROMPT)?,
            store.later_suggest_titles(DISMISSED_IN_PROMPT)?, store.journal_index(hangar_assistant::JOURNAL_INDEX_MAX)?))
    });
    let (read, machine, rows) = tokio::join!(read, executor.machine(), executor.quotas(false));
    let (settings, messages, names, left_out, cards, last_summary, pendings, dismissed, never_suggest, later_suggest, journal) = match read {
        Ok(read) => read,
        Err(error) => {
            tracing::warn!(code = error.code, detail = ?error.detail, round = %round.id, "contexto da rodada do Assistente ilegível");
            return Outcome::Failed(error.message);
        }
    };
    let rows = rows.unwrap_or_else(|e| {
        tracing::warn!(code = "assistant_quotas_failed", "cotas ilegíveis ({e}); a rodada vai na conta padrão");
        Vec::new()
    });
    let mut attached = if by_owner {
        let vault = super::uploads(st);
        let unopened = |names: &[String]| Attached {
            unopened: names.iter().map(|name| format!("{name}: {UNOPENED}")).collect(),
            ..Attached::default()
        };
        let loading = names.clone();
        match tokio::task::spawn_blocking(move || match vault {
            Ok(vault) => load_attachments(&vault, &loading),
            Err(_) => unopened(&loading),
        })
        .await
        {
            Ok(attached) => attached,
            // A leitura caiu: o modelo precisa saber que não viu os anexos, não achar que não havia nenhum.
            Err(error) => {
                tracing::warn!(code = "assistant_attachments_failed", round = %round.id, %error, "leitura dos anexos do dono caiu");
                unopened(&names)
            }
        }
    } else {
        Attached::default()
    };
    // A marca passa das cortadas e elas não voltam: o modelo diz ao dono que não as viu.
    if left_out > 0 {
        attached.unopened.push(format!("os anexos de {left_out} mensagens mais antigas: só os das {MESSAGES_IN_PROMPT} mais novas seguem por rodada"));
    }
    let since = round.since.as_deref().and_then(parse_stamp);
    let local_now = now.with_timezone(&local_zone());
    // Os canais marcados só valem com o Slack deles ligado e dentro do Assistente, como a lista da página.
    let slack_ids: Vec<String> = st.integrations.registry.list().map(|configs| configs.into_iter().filter(|config| config.enabled
        && super::http::logo_of(config) == Some(hangar_api::assistant::IntegrationLogo::Slack) && !settings.excluded_integrations.contains(&config.id))
        .map(|config| config.id).collect()).unwrap_or_default();
    let slack: Vec<&str> = slack_ids.iter().map(String::as_str).collect();
    let text = if let Some(followed) = followed {
        followup_prompt(&FollowUpContext {
            now: local_now,
            session: &followed.follow.target(),
            event: followed.event(),
            answered_by_message: followed.answered_by_message(),
            journal: followed.journal.as_ref(),
            resumes_left: followed.follow.resumes_left(),
            instructions: &settings.instructions,
        })
    } else {
        prompt(&Context {
            trigger: round.trigger,
            since,
            now: local_now,
            settings: &settings,
            messages: &messages,
            cards: &cards,
            folders: machine.folders.as_deref(),
            agents: machine.agents.as_deref(),
            owner: machine.owner.as_deref(),
            morning: is_morning(round.trigger, last_summary.as_slice(), local_now),
            images: &attached.images,
            unopened: &attached.unopened,
            pendings: &pendings,
            dismissed: &dismissed,
            never_suggest: &never_suggest,
            later_suggest: &later_suggest,
            slack: &slack,
            journal: &journal,
            origin: round.origin.as_ref(),
        })
    };
    let dir = match tempfile::Builder::new().prefix("hangar-assistant-").tempdir() {
        Ok(dir) => dir,
        Err(e) => return Outcome::Failed(format!("pasta temporária da rodada: {}", e.kind())),
    };
    let url = format!("http://127.0.0.1:{}/mcp/assistant/", st.cfg.listen.port());
    let config = match mcp_config(dir.path(), &url, token) {
        Ok(path) => path,
        Err(e) => return Outcome::Failed(format!("arquivo do MCP da rodada: {}", e.kind())),
    };
    let mcp = RoundMcp { dir: dir.path(), config: &config, url: &url, token };
    // Sem o registro, o "lendo …" mostra o id da integração no lugar do nome.
    let names: HashMap<String, String> = st.integrations.registry.list()
        .map(|configs| configs.iter().map(|config| (config.id.clone(), config.name.clone())).collect())
        .unwrap_or_default();
    let prompt = Prompt { text: &text, images: &attached.blocks };
    let installed = machine.agents.as_deref();
    let (mut candidates, skipped) = engine::candidates(&settings, &rows, installed, crate::accounts::quotas::now());
    let Some(mut current) = candidates.first().cloned() else {
        return nothing_runs(&skipped, settings.quota_ceiling_pct);
    };
    let mut tried: Vec<Engine> = Vec::new();
    let mut logged_out = Vec::new();
    let mut unavailable = Vec::new();
    let mut limited = false;
    loop {
        tried.push(current.clone());
        *account = Some(current.label());
        let provider = current.provider;
        let on_line = |line: &str| {
            // O turno do `agy` começou (ferramenta, texto ou pedido de permissão, que vem antes de qualquer chamada ao
            // MCP): a pesquisa na web dele roda sem pedir permissão e traz texto de terceiros sem o servidor saber, então
            // toda ação dele vira cartão, até a que cita a ordem do dono.
            if provider == EngineProvider::Antigravity && engine::antigravity::turn_started(line) {
                st.assistant.mark_third_party_read(&round.id);
                st.assistant.set_cards_only(&round.id, true);
            }
            let found = engine::tool_calls(provider, line);
            if let Some(source) = found.iter().rev().find_map(|(_, call)| hangar_assistant::reading_source(call, &names)) {
                st.assistant.set_reading(Some(source));
            }
            let answered = engine::tool_results(provider, line);
            if !found.is_empty() || !answered.is_empty() {
                let mut calls = calls.lock().unwrap_or_else(PoisonError::into_inner);
                calls.extend(found);
                for (id, error) in answered {
                    // A última com o id: o `codex exec` recomeça a contagem (`item_0`, `item_1`) a cada tentativa.
                    if let Some((_, call)) = calls.iter_mut().rfind(|(call_id, _)| *call_id == id) {
                        call.failed = error.is_some();
                        call.unread = call.tool == "assistant_media" && error.as_deref().is_some_and(super::media::unread);
                    }
                }
            }
            if let Some(spent) = engine::cost(provider, line) {
                let mut total = cost.lock().unwrap_or_else(PoisonError::into_inner);
                *total = Some(total.unwrap_or_default() + spent);
            }
        };
        // Desde antes da primeira chamada ao MCP: o motor que carrega dado do dono sem o servidor ver já o leu, e a
        // resposta a outra pessoa vira cartão.
        if engine::carries_owner_data(provider) {
            st.assistant.mark_owner_data_read(&round.id);
        }
        let result = executor.run(Attempt { engine: &current, effort: settings.effort.as_deref(), prompt, mcp: &mcp, on_line: &on_line, stop: stop.clone() }).await;
        st.assistant.set_cards_only(&round.id, false);
        let hit_limit = match classify(provider, result) {
            Outcome::Limited => true,
            Outcome::NotLoggedIn(_) => {
                logged_out.push(current.label());
                false
            }
            Outcome::Unavailable(reason) => {
                unavailable.push(format!("{} ({reason})", current.label()));
                false
            }
            outcome => return outcome,
        };
        limited |= hit_limit;
        // Conta no limite pesa mais que as outras: a rodada volta no próximo horário. Só "sem login" tem o aviso próprio.
        let exhausted = |logged_out: Vec<String>, unavailable: Vec<String>| match (limited, unavailable.is_empty()) {
            (true, _) => Outcome::Limited,
            (false, true) => Outcome::NotLoggedIn(logged_out),
            (false, false) => Outcome::NoEngine(logged_out.into_iter().map(|label| format!("{label} (sem login)")).chain(unavailable).collect()),
        };
        if stop.has_changed().unwrap_or(false) {
            return Outcome::Stopped;
        }
        // O que já foi gravado pelo MCP sairia repetido na outra conta.
        if st.assistant.writes(&round.id).is_some_and(|w| w.messages > 0) {
            return exhausted(logged_out, unavailable);
        }
        // Só o limite pede reler: a leitura em cache pode ser velha. Conta sem login não muda a cota das outras, e a lista
        // do dono já toda tentada não ganha motor novo com a releitura.
        let listed_tried = !settings.engines.is_empty()
            && settings.engines.iter().all(|slot| tried.iter().any(|e| e.provider == slot.provider && e.account == slot.account));
        if hit_limit && !listed_tried {
            candidates = match executor.quotas(true).await {
                Ok(rows) => engine::candidates(&settings, &rows, installed, crate::accounts::quotas::now()).0,
                Err(e) => {
                    tracing::warn!(code = "assistant_quotas_failed", round = %round.id, "cotas ilegíveis ({e}) ao trocar de conta");
                    return Outcome::Failed(format!("cotas ilegíveis: {e}"));
                }
            };
        }
        let Some(next) = candidates.iter().find(|engine| !tried.contains(engine)).cloned() else { return exhausted(logged_out, unavailable) };
        current = next;
    }
}

/// O código do ditado que a abertura da conta Codex devolve, dito para a conversa.
fn codex_reason(code: &str) -> String {
    match code {
        "dictation_account_busy" => "a conta está em login ou troca de conta".into(),
        "dictation_target_missing" => "a pasta da conta não existe".into(),
        "dictation_harness_unsupported" => "a configuração da conta não é suportada".into(),
        other => other.to_owned(),
    }
}

/// Nenhum motor da lista pôde rodar: acima do teto de uso quando foi esse o motivo de todos, senão a lista do porquê.
fn nothing_runs(skipped: &[Skipped], ceiling: u32) -> Outcome {
    if !skipped.is_empty() && skipped.iter().all(|s| s.why == Skip::OverCeiling) {
        return Outcome::OverCeiling(ceiling);
    }
    let why = |skip: Skip| match skip {
        Skip::NotInstalled => "programa não instalado nesta máquina",
        Skip::NoLogin => "sem login",
        Skip::OverCeiling => "acima do teto de uso",
    };
    let list: Vec<String> = skipped.iter().map(|s| format!("{} ({})", s.label, why(s.why))).collect();
    Outcome::NoEngine(list)
}

fn classify(provider: EngineProvider, result: Result<Output, Failure>) -> Outcome {
    match result {
        Err(Failure::Start(reason)) => Outcome::Unavailable(reason),
        Err(Failure::Timeout) => Outcome::Failed(format!("passou de {} min e foi interrompida.", ROUND_TIMEOUT.as_secs() / 60)),
        Err(Failure::Stopped) => Outcome::Stopped,
        Ok(out) => match engine::classify(provider, &out) {
            Classified::Done => Outcome::Done,
            Classified::Limited => Outcome::Limited,
            Classified::NotLoggedIn => Outcome::NotLoggedIn(Vec::new()),
            Classified::Budget => Outcome::Failed(format!("passou do freio de segurança de US$ {ROUND_SAFETY_USD:.0} numa rodada.")),
            Classified::Unavailable(reason) => Outcome::Unavailable(reason),
            Classified::Failed(reason) => Outcome::Failed(reason),
        },
    }
}

/// Os anexos que a rodada leva: as imagens, os nomes delas e o que ficou de fora, com o motivo.
#[derive(Default)]
struct Attached {
    blocks: Vec<Value>,
    images: Vec<String>,
    unopened: Vec<String>,
}

/// O motivo do anexo que não abriu, inclusive com o cofre ilegível.
const UNOPENED: &str = "o arquivo não abriu";

/// Lê cada imagem do cofre, reduzida como a do `claude -p` sem terminal (`local_policy::image_block`). O que não é
/// imagem, passa do teto ou não abre vai para o pedido só pelo nome: o modelo diz ao dono que não viu.
fn load_attachments(vault: &crate::uploads::store::UploadStore, names: &[String]) -> Attached {
    use crate::runtime::local_policy::{IMAGE_CAP, ImageSkip, image_block, image_mime};
    let mut out = Attached::default();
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
            Err(ImageSkip::Unreadable(_)) => out.unopened.push(format!("{name}: {UNOPENED}")),
            Err(ImageSkip::TooLarge(_)) => out.unopened.push(format!("{name}: passa de {} MB", IMAGE_CAP / (1024 * 1024))),
            Ok(block) => {
                out.blocks.push(block);
                out.images.push(name.clone());
            }
        }
    }
    out
}

/// O `--mcp-config` com o token no cabeçalho: nunca na linha de comando, que outro usuário lê.
fn mcp_config(dir: &Path, url: &str, token: &str) -> std::io::Result<std::path::PathBuf> {
    let path = dir.join("mcp.json");
    let body = json!({"mcpServers": {"assistant": {
        "type": "http",
        "url": url,
        "headers": {"Authorization": format!("Bearer {token}")},
    }}});
    private_write(&path, body.to_string().as_bytes())?;
    Ok(path)
}

pub(crate) fn local_zone() -> Tz {
    hangar_scheduled_tasks::zone_or_utc(iana_time_zone::get_timezone().ok().as_deref())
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

struct ServerHost {
    st: Arc<AppState>,
    executor: Cli,
}

impl Host for ServerHost {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }

    fn timezone(&self) -> Tz {
        local_zone()
    }

    fn run_round(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>, origin: Option<RoundOrigin>) -> HostFuture<'_, Result<Round, Error>> {
        Box::pin(async move { run_round_from(&self.st, &self.executor, trigger, since, origin, self.now()).await })
    }

    fn followup_waiting<'a>(&'a self, follow: &'a hangar_assistant::FollowUp) -> HostFuture<'a, bool> {
        Box::pin(super::followup::still_waiting(&self.st, follow))
    }

    fn refuse_messages(&self, messages: Vec<AgentMessage>) {
        let seqs: Vec<i64> = messages.iter().map(|message| message.seq).collect();
        tracing::warn!(code = "assistant_messages_refused", ?seqs, "Assistente desligado: mensagens do WhatsApp do agente sem rodada");
    }
}

/// Teto da espera pelo próximo fim de adiamento: o relógio da máquina pode mudar no meio.
const SNOOZE_WAIT_MAX: Duration = Duration::from_secs(60 * 60);
const SNOOZE_RETRY: Duration = Duration::from_secs(60);

/// O adiamento vence mesmo sem ninguém ler as pendências: acorda no próximo `snooze_until` e roda o vencimento, que
/// avisa as telas. Uma pendência que muda (outro adiamento) refaz a conta.
async fn wake_snoozed(st: Arc<AppState>, store: Arc<Store>) {
    let mut changed = st.assistant.pendings_changed();
    loop {
        let read = store.clone();
        let wait = match blocking(move || read.next_snooze_end()).await {
            Ok(next) => next.map_or(SNOOZE_WAIT_MAX, |at| (at - Utc::now()).to_std().unwrap_or_default().min(SNOOZE_WAIT_MAX)),
            Err(error) => {
                tracing::warn!(code = "assistant_snooze_wake_failed", detail = ?error.detail, "próximo fim de adiamento ilegível; tenta de novo depois");
                SNOOZE_RETRY
            }
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            _ = changed.changed() => continue,
        }
        let expire = store.clone();
        if let Err(error) = blocking(move || expire.expire_due(Utc::now())).await {
            tracing::warn!(code = "assistant_snooze_wake_failed", detail = ?error.detail, "adiamento vencido não voltou a aberto");
            // O vencido segue no passado: sem a pausa, a volta seguinte tentaria na hora, sem fim.
            tokio::time::sleep(SNOOZE_RETRY).await;
        }
    }
}

/// Cartões de ação vencem no prazo mesmo sem nova interação ou rodada: acorda no próximo `expires_at` e avisa as telas.
async fn wake_due_cards(st: Arc<AppState>, store: Arc<Store>) {
    let mut changed = st.assistant.changed();
    loop {
        let read = store.clone();
        let wait = match blocking(move || read.next_card_expiry()).await {
            Ok(next) => next.map_or(SNOOZE_WAIT_MAX, |at| (at - Utc::now()).to_std().unwrap_or_default().min(SNOOZE_WAIT_MAX)),
            Err(error) => {
                tracing::warn!(code = "assistant_card_expiry_wake_failed", detail = ?error.detail, "próximo vencimento de cartão ilegível; tenta de novo depois");
                SNOOZE_RETRY
            }
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            _ = changed.changed() => continue,
        }
        let expire = store.clone();
        match blocking(move || expire.expire_due_cards(Utc::now())).await {
            Ok(expired) if expired > 0 => st.assistant.mark_changed(),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(code = "assistant_card_expiry_wake_failed", detail = ?error.detail, "cartões vencidos não foram encerrados");
                tokio::time::sleep(SNOOZE_RETRY).await;
            }
        }
    }
}

/// Espera entre as tentativas de abrir o banco na subida: começa em 5 s e dobra até 5 min.
const OPEN_RETRY_FIRST: Duration = Duration::from_secs(5);
const OPEN_RETRY_MAX: Duration = Duration::from_secs(5 * 60);

/// Sobe o despachante. Com o banco que não abre (disco cheio, pasta sem permissão), tenta de novo até abrir.
pub fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // A recuperação da parada anterior é da primeira abertura do banco (`Store::open`), seja daqui ou de uma
        // rota: as rotas já servem quando esta subida roda.
        let mut wait = OPEN_RETRY_FIRST;
        let store = loop {
            match with_store(&st, |store| Ok(store.clone())).await {
                Ok(store) => break store,
                Err(error) => {
                    tracing::warn!(code = error.code, detail = ?error.detail, retry_secs = wait.as_secs(), "banco do Assistente não abriu; o despachante tenta de novo");
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(OPEN_RETRY_MAX);
                }
            }
        };
        tokio::spawn(wake_snoozed(st.clone(), store.clone()));
        tokio::spawn(wake_due_cards(st.clone(), store.clone()));
        let bridge = super::zap::ZapBridge::new(Arc::new(super::zap::ServerNotice { st: Arc::downgrade(&st) }), hangar_zap::real_pause());
        bridge.set_desk(Arc::new(super::zap::ServerDesk { st: Arc::downgrade(&st) }));
        bridge.set_asks(Arc::new(super::zap::ServerAsks { st: Arc::downgrade(&st) }));
        bridge.set_ledger(Arc::new(super::zap::ServerLedger { st: Arc::downgrade(&st) }));
        st.assistant.set_zap(&bridge);
        let host = Arc::new(super::zap::WithZap { inner: ServerHost { st: st.clone(), executor: Cli { st: st.clone() } }, bridge: bridge.clone() });
        // Pedido entregue esperando desfecho segura a atualização automática do zap; fraco, para o zap guardado no
        // estado não prender a ponte.
        let weak = Arc::downgrade(&bridge);
        crate::zap_update::manager(&st).add_in_use(Arc::new(move || weak.upgrade().is_some_and(|bridge| bridge.in_use())));
        let (handle, dispatcher) = Dispatcher::new(store, host);
        let _ = st.assistant.dispatch.set(handle.clone());
        tokio::spawn(super::followup::watch(st.clone()));
        tokio::spawn(super::zap::supervise(st.clone(), bridge, handle));
        dispatcher.run().await;
    })
}
