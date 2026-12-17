//! A rodada do Assistente: um `claude -p` enxuto (sem perfil, sem ferramenta própria) que só fala com o
//! `/mcp/assistant/`, pelo token da rodada num arquivo de `--mcp-config` 0600 apagado ao fim.
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use futures_util::future::BoxFuture;
use hangar_api::assistant::{MessageKind, Round, RoundCall, RoundStatus, RoundTrigger};
use hangar_assistant::prompt::{Context, is_morning, prompt};
use hangar_assistant::{Dispatcher, Error, Host, HostFuture, RoundOutcome, Store, parse_stamp};
use hangar_dream::run::ModelError;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{blocking, with_store};
use crate::claude_p::Output;
use crate::dream::cli::{self, Failure, Login, Spec};
use crate::routes::AppState;

pub const ROUND_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Freio de segurança por rodada (o gasto que o `claude -p` informa), longe do que uma rodada normal usa.
pub(crate) const ROUND_SAFETY_USD: f64 = 5.0;
/// Imagens do dono que seguem por rodada: o resto vira nota no pedido.
const IMAGES_MAX: usize = 5;
const MESSAGES_IN_PROMPT: usize = 30;
const FOLDERS_IN_PROMPT: usize = 20;
/// Dispensadas que o pedido lembra ao modelo.
const DISMISSED_IN_PROMPT: usize = 30;
/// Nome do servidor no `--mcp-config`: as ferramentas chegam ao modelo como `mcp__assistant__<nome>`.
const MCP_PREFIX: &str = "mcp__assistant__";

/// Uma tentativa numa conta.
pub struct Attempt<'a> {
    pub model: &'a str,
    /// O pedido; com imagem do dono, o turno `stream-json` que as leva.
    pub input: cli::Input<'a>,
    /// Pasta de config da conta (`claude_p::order`); `None` é a padrão.
    pub account: Option<&'a str>,
    pub mcp_config: &'a Path,
    pub on_line: &'a (dyn Fn(&str) + Sync),
    /// Muda quando o Assistente pede a parada (`Assistant::stop_round`): a tentativa morre como `Failure::Stopped`.
    pub stop: watch::Receiver<u64>,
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
    /// Linhas de cota Claude; `fresh` relê em vez de usar o cache.
    fn quotas(&self, fresh: bool) -> BoxFuture<'_, Result<Vec<Value>, String>>;
    fn machine(&self) -> BoxFuture<'_, Machine>;
}

/// O `claude` desta máquina.
pub struct Cli {
    pub st: Arc<AppState>,
}

impl Executor for Cli {
    fn run<'a>(&'a self, attempt: Attempt<'a>) -> BoxFuture<'a, Result<Output, Failure>> {
        Box::pin(async move {
            let workdir = attempt.mcp_config.parent().unwrap_or(attempt.mcp_config);
            let spec = Spec {
                model: attempt.model,
                input: attempt.input,
                workdir,
                // A rodada usa a cota da conta e quem a segura é o teto de uso (`under_ceiling`); este freio só para a
                // rodada que dispara em conta sem leitura de cota.
                budget_usd: Some(ROUND_SAFETY_USD),
                login: Login::Account(attempt.account.map(Path::new)),
                tools: "",
                mcp_config: Some(attempt.mcp_config),
                allowed_tools: Some("mcp__assistant"),
                permission_mode: None,
                timeout: ROUND_TIMEOUT,
                // Sem `HANGAR_*` o `hangar-mcp-headers` não acha um pane, e o servidor não toma a rodada por sessão viva.
                env_prefixes: &["ANTHROPIC_", "CLAUDE_", "CP_", "HANGAR_", "TMUX"],
                on_line: attempt.on_line,
            };
            let mut stop = attempt.stop;
            cli::run(&self.st.accounts, spec, async move {
                let _ = stop.changed().await;
            })
            .await
        })
    }

    fn quotas(&self, fresh: bool) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let bridge = crate::accounts::http::bridge(&self.st).ok();
            let rows = self.st.accounts.quotas(bridge, false, !fresh).await.map_err(|e| e.code.to_owned())?;
            Ok(rows.as_array().cloned().unwrap_or_default())
        })
    }

    fn machine(&self) -> BoxFuture<'_, Machine> {
        let st = self.st.clone();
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
                let agents = crate::placement::facts::AGENTS
                    .into_iter()
                    .filter(|(_, cli)| crate::cli_probe::resolve_program(cli, &st.accounts.env).is_some())
                    .map(|(name, _)| name.to_owned())
                    .collect();
                Machine { folders, agents: Some(agents), owner: owner_name() }
            })
            .await
            .unwrap_or_else(|_| {
                tracing::warn!(code = "assistant_machine_failed", "leitura da máquina caiu; a rodada do Assistente segue sem pastas e agentes");
                Machine::default()
            })
        })
    }
}

/// As pastas onde o dono trabalhou nesta máquina dentro da janela `RECENT_SECS`, da mais nova para a mais velha:
/// as mesmas da lista de worktrees e do balanceamento. Lê o disco: fora do executor.
fn recent_folders(st: &AppState) -> Result<Vec<String>, &'static str> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let bases = crate::worktree_context::project_bases(st)?;
    let mut recent = crate::archive_list::worktree_activities(st, &bases, now);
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
    let clock = Instant::now();
    // O relógio pode ter voltado depois da última rodada.
    let since = since.map(|since| since.min(now));
    // Antes de abrir: um `stop_round` daqui em diante já para esta rodada.
    let stop = st.assistant.stop_signal();
    let (store, round) = with_store(st, move |store| Ok((store.clone(), store.start_round(trigger, since, now)?))).await?;
    let token = st.assistant.begin_round(&round.id, trigger);
    // A lista avisa que a rodada começou (`ListEvent::running`).
    st.assistant.mark_changed();
    let _grant = EndRound { assistant: &st.assistant, round_id: &round.id };
    let calls = Mutex::new(Vec::new());
    let cost = Mutex::new(None);
    let mut account = None;
    let run = Run { store: &store, round: &round, token: &token, calls: &calls, cost: &cost, stop: &stop, now };
    let outcome = attempt(st, executor, &run, &mut account).await;
    let stopped = matches!(outcome, Outcome::Stopped);
    let mut writes = st.assistant.end_round(&round.id).unwrap_or_default();
    let end = now + chrono::Duration::from_std(clock.elapsed()).unwrap_or_default();
    // Decidido pelo que a rodada deixou na conversa, já no banco: sem nada dela, "nada novo" ou o que não leu.
    let quiet = (matches!(outcome, Outcome::Done) && !writes.acted).then(|| unwritten(&writes));
    let (status, note) = match outcome {
        Outcome::Done => (RoundStatus::Done, None),
        Outcome::Limited => (RoundStatus::Limited, Some((MessageKind::System,
            "Todas as contas Claude estão no limite de uso. O Assistente tenta de novo no próximo horário.".to_owned()))),
        Outcome::OverCeiling(pct) => (RoundStatus::Limited, Some((MessageKind::System, format!(
            "Todas as contas Claude estão acima de {pct}% de uso, o teto do Assistente. Ele tenta de novo no próximo horário.")))),
        Outcome::NotLoggedIn(accounts) => (RoundStatus::Failed, Some((MessageKind::System, format!(
            "Nenhuma conta Claude com login ({}). Entre numa delas em Configurações › Contas.", accounts.join(", "))))),
        Outcome::Stopped => (RoundStatus::Failed, Some((MessageKind::System, "Rodada interrompida.".to_owned()))),
        Outcome::Failed(reason) => {
            let reason = reason.replace(&token, "[token]");
            tracing::warn!(code = "assistant_round_failed", round = %round.id, %reason, "rodada do Assistente falhou");
            (RoundStatus::Failed, Some((MessageKind::System, format!("A rodada falhou: {reason}"))))
        }
    };
    let calls: Vec<RoundCall> = calls.into_inner().unwrap_or_else(PoisonError::into_inner).into_iter()
        .map(|(_, mut call)| {
            if call.tool == "assistant_media" {
                call.file = writes.media_file(&call.arguments);
            }
            call
        })
        .collect();
    let recorded = RoundOutcome { actions: std::mem::take(&mut writes.actions), cost_usd: cost.into_inner().unwrap_or_else(PoisonError::into_inner) };
    let account = account.map(|a: Option<String>| a.unwrap_or_else(|| "padrão".to_owned()));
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
    if !stopped && let Some((id, text)) = &writes.notify {
        match crate::push::send::Sender::from_state(st.clone()) {
            Ok(sender) => sender.assistant(&st.current_server_id(), id, text),
            Err(code) => tracing::warn!(code, "push do Assistente sem configuração"),
        }
    }
    finished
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
    /// O gasto somado das tentativas, pela linha `result` de cada `claude -p`.
    cost: &'a Mutex<Option<f64>>,
    stop: &'a watch::Receiver<u64>,
    now: DateTime<Utc>,
}

/// Roda na conta da vez e, no limite, uma segunda vez noutra. `account` fica com a última usada.
async fn attempt(st: &AppState, executor: &dyn Executor, run: &Run<'_>, account: &mut Option<Option<String>>) -> Outcome {
    let Run { store, round, token, calls, cost, stop, now } = *run;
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
            store.later_suggest_titles(DISMISSED_IN_PROMPT)?))
    });
    let (read, machine, rows) = tokio::join!(read, executor.machine(), executor.quotas(false));
    let (settings, messages, names, left_out, cards, last_summary, pendings, dismissed, never_suggest, later_suggest) = match read {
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
    let text = prompt(&Context {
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
    });
    let dir = match tempfile::Builder::new().prefix("hangar-assistant-").tempdir() {
        Ok(dir) => dir,
        Err(e) => return Outcome::Failed(format!("pasta temporária da rodada: {}", e.kind())),
    };
    let config = match mcp_config(dir.path(), st.cfg.listen.port(), token) {
        Ok(path) => path,
        Err(e) => return Outcome::Failed(format!("arquivo do MCP da rodada: {}", e.kind())),
    };
    // Sem o registro, o "lendo …" mostra o id da integração no lugar do nome.
    let names: HashMap<String, String> = st.integrations.registry.list()
        .map(|configs| configs.iter().map(|config| (config.id.clone(), config.name.clone())).collect())
        .unwrap_or_default();
    let on_line = |line: &str| {
        let found = tool_calls(line);
        if let Some(source) = found.iter().rev().find_map(|(_, call)| hangar_assistant::reading_source(call, &names)) {
            st.assistant.set_reading(Some(source));
        }
        let answered = tool_results(line);
        if !found.is_empty() || !answered.is_empty() {
            let mut calls = calls.lock().unwrap_or_else(PoisonError::into_inner);
            calls.extend(found);
            for (id, error) in answered {
                if let Some((_, call)) = calls.iter_mut().find(|(call_id, _)| *call_id == id) {
                    call.failed = error.is_some();
                    call.unread = call.tool == "assistant_media" && error.as_deref().is_some_and(super::media::unread);
                }
            }
        }
        if let Some(spent) = result_cost(line) {
            let mut total = cost.lock().unwrap_or_else(PoisonError::into_inner);
            *total = Some(total.unwrap_or_default() + spent);
        }
    };
    // Montado uma vez: as tentativas em outra conta levam a mesma linha.
    let turn = (!attached.blocks.is_empty()).then(|| cli::Turn::new(std::mem::take(&mut attached.blocks), &text));
    let input = turn.as_ref().map_or(cli::Input::Text(&text), cli::Input::Turn);
    let mut candidates = under_ceiling(&rows, settings.quota_ceiling_pct);
    let Some(mut current) = candidates.first().cloned() else {
        return Outcome::OverCeiling(settings.quota_ceiling_pct);
    };
    let mut tried: Vec<Option<String>> = Vec::new();
    let mut logged_out = Vec::new();
    let mut limited = false;
    loop {
        tried.push(current.clone());
        *account = Some(current.clone());
        let result = executor
            .run(Attempt {
                model: &settings.model,
                input,
                account: current.as_deref(),
                mcp_config: &config,
                on_line: &on_line,
                stop: stop.clone(),
            })
            .await;
        let hit_limit = match classify(result) {
            Outcome::Limited => true,
            Outcome::NotLoggedIn(_) => {
                logged_out.push(account_label(current.as_deref()));
                false
            }
            outcome => return outcome,
        };
        limited |= hit_limit;
        // Conta no limite pesa mais que a sem login: a rodada volta no próximo horário.
        let exhausted = |logged_out: Vec<String>| if limited { Outcome::Limited } else { Outcome::NotLoggedIn(logged_out) };
        if stop.has_changed().unwrap_or(false) {
            return Outcome::Stopped;
        }
        // O que já foi gravado pelo MCP sairia repetido na outra conta.
        if st.assistant.writes(&round.id).is_some_and(|w| w.messages > 0) {
            return exhausted(logged_out);
        }
        // Só o limite pede reler: a leitura em cache pode ser velha. Conta sem login não muda a cota das outras.
        if hit_limit {
            candidates = match executor.quotas(true).await {
                Ok(rows) => under_ceiling(&rows, settings.quota_ceiling_pct),
                Err(e) => {
                    tracing::warn!(code = "assistant_quotas_failed", round = %round.id, "cotas ilegíveis ({e}) ao trocar de conta");
                    return Outcome::Failed(format!("cotas ilegíveis: {e}"));
                }
            };
        }
        let Some(next) = candidates.iter().find(|a| !tried.contains(a)).cloned() else { return exhausted(logged_out) };
        current = next;
    }
}

/// O nome que a mensagem mostra: a pasta da conta ou "padrão".
fn account_label(account: Option<&str>) -> String {
    account.map_or_else(|| "padrão".to_owned(), str::to_owned)
}

/// As contas na ordem de `claude_p::order` cujo uso (a janela geral mais cheia: 5 h ou semana) está abaixo do teto do
/// dono. A conta sem leitura de cota passa: sem número, nada prova que ela passou do teto.
fn under_ceiling(rows: &[Value], ceiling: u32) -> Vec<Option<String>> {
    let now = crate::accounts::quotas::now();
    let usage = |account: &Option<String>| {
        let row = rows.iter().filter(|r| r["provedor"] == "claude").find(|r| match account {
            None => r["ativa"] == true,
            Some(id) => r["id"].as_str().map(|v| v.strip_prefix("claude:").unwrap_or(v)) == Some(id.as_str()),
        })?;
        hangar_quota_priority::general_usage(row["janelas"].as_array()?, now)
    };
    crate::claude_p::order(rows).into_iter().filter(|account| usage(account).is_none_or(|u| u < f64::from(ceiling))).collect()
}

fn classify(result: Result<Output, Failure>) -> Outcome {
    match result {
        Err(Failure::Start(reason)) => Outcome::Failed(reason),
        Err(Failure::Timeout) => Outcome::Failed(format!("passou de {} min e foi interrompida.", ROUND_TIMEOUT.as_secs() / 60)),
        Err(Failure::Stopped) => Outcome::Stopped,
        Ok(out) => match cli::classify(&out) {
            Ok(_) => Outcome::Done,
            Err(ModelError::Limited) => Outcome::Limited,
            Err(ModelError::Budget { .. }) => Outcome::Failed(format!("passou do freio de segurança de US$ {ROUND_SAFETY_USD:.0} numa rodada.")),
            Err(ModelError::NoCredit) => Outcome::Failed("a conta está sem crédito.".into()),
            Err(ModelError::NotLoggedIn) => Outcome::NotLoggedIn(Vec::new()),
            Err(ModelError::Other(reason)) if reason == "dream_unparsed_output" => {
                Outcome::Failed(format!("o claude -p saiu sem resultado (código {}): {}", out.code, cli::last_line(&out.stderr)))
            }
            Err(ModelError::Other(reason)) => Outcome::Failed(reason),
            Err(ModelError::Timeout { .. } | ModelError::Stopped { .. }) => Outcome::Failed("foi interrompida.".into()),
        },
    }
}

/// O `total_cost_usd` da linha final do `claude -p`.
fn result_cost(line: &str) -> Option<f64> {
    if !line.starts_with("{\"type\":\"result\"") {
        return None;
    }
    serde_json::from_str::<Value>(line).ok()?["total_cost_usd"].as_f64()
}

/// Só a ferramenta e os argumentos das chamadas do modelo, nunca o que as ferramentas devolveram; com o `id` do
/// `tool_use`, que o resultado cita. Nasce `failed`: a chamada que fica sem resultado (rodada interrompida) não foi feita.
fn tool_calls(line: &str) -> Vec<(String, RoundCall)> {
    if !line.starts_with("{\"type\":\"assistant\"") {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    value["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "tool_use")
        .filter_map(|block| {
            let name = block["name"].as_str()?;
            let id = block["id"].as_str().unwrap_or_default().to_owned();
            Some((id, RoundCall { tool: name.strip_prefix(MCP_PREFIX).unwrap_or(name).to_owned(), arguments: block["input"].clone(), failed: true,
                unread: false, file: None }))
        })
        .collect()
}

/// O `tool_use_id` de cada resultado e, no que voltou com erro (`is_error`), o código que abre o texto dele
/// (`código: frase`, como o MCP do Assistente responde), sem ler o resto.
fn tool_results(line: &str) -> Vec<(String, Option<String>)> {
    if !line.starts_with("{\"type\":\"user\"") {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    value["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "tool_result")
        .filter_map(|block| {
            let id = block["tool_use_id"].as_str()?.to_owned();
            Some((id, (block["is_error"] == true).then(|| error_code(&block["content"]))))
        })
        .collect()
}

/// O código antes do primeiro `:` do texto do erro; vazio quando o texto não abre com um.
fn error_code(content: &Value) -> String {
    let text = match content {
        Value::String(text) => text.as_str(),
        Value::Array(blocks) => blocks.iter().find_map(|block| block["text"].as_str()).unwrap_or_default(),
        _ => "",
    };
    let code = text.split_once(':').map_or("", |(code, _)| code);
    let is_code = code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if is_code { code.to_owned() } else { String::new() }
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
fn mcp_config(dir: &Path, port: u16, token: &str) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    let path = dir.join("mcp.json");
    let body = json!({"mcpServers": {"assistant": {
        "type": "http",
        "url": format!("http://127.0.0.1:{port}/mcp/assistant/"),
        "headers": {"Authorization": format!("Bearer {token}")},
    }}});
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(&path)?.write_all(body.to_string().as_bytes())?;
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

    fn run_round(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>) -> HostFuture<'_, Result<Round, Error>> {
        Box::pin(async move { run_round(&self.st, &self.executor, trigger, since, self.now()).await })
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
        let host = Arc::new(ServerHost { st: st.clone(), executor: Cli { st: st.clone() } });
        let (handle, dispatcher) = Dispatcher::new(store, host);
        let _ = st.assistant.dispatch.set(handle);
        dispatcher.run().await;
    })
}
