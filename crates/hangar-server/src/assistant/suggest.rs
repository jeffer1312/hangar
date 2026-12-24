//! A frase de abertura do cartão de tarefa (`assistant_suggest_task`) conferida antes de gravar, e o destino do Mandar
//! (`send_to`, também o que o dono troca no `POST /cards/{id}/send`). O modelo erra nome de máquina, de pasta e de conta:
//! o cartão que chega ao dono abre como a frase mostra ou é recusado aqui com o código, para a rodada corrigir.
use std::sync::Arc;

use hangar_api::assistant::{CARD_SESSION_MAX, CardBody, TASK_MODEL_MAX, TASK_REASON_MAX, TaskReasons};
use hangar_session_open_policy::{AgentProvider, check_effort, valid_model_of};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use crate::fleet::ResolveResult;
use crate::harness_setup::commands;
use crate::mcp::identity::{self, Local};
use crate::routes::AppState;
use crate::visual::home;

/// Os argumentos de `assistant_suggest_task`. O opcional mandado como `null` conta como não dito: o modelo manda assim.
#[derive(Deserialize)]
pub(crate) struct TaskArgs {
    title: String,
    context: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    links: Vec<String>,
    #[serde(default)]
    machine: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    send_to: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    reasons: TaskReasons,
}

fn null_as_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(deserializer: D) -> Result<T, D::Error> {
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

/// O cartão com cada parte conferida: a máquina vira o id do peer (`None` = esta), a conta vira o identificador que a criação
/// de sessão aceita (Claude: o config dir; Codex: o id), e cada motivo fica em até `TASK_REASON_MAX` caracteres.
///
/// # Errors
///
/// A frase com o código (`assistant_invalid_*`) que diz ao modelo o que corrigir.
pub(crate) async fn task_card(st: &Arc<AppState>, a: TaskArgs) -> Result<CardBody, String> {
    let machine = match blank(a.machine) {
        None => None,
        Some(raw) => match st.fleet.resolve_machine(st, &raw).await {
            ResolveResult::Local => None,
            ResolveResult::Peer(id) => Some(id),
            ResolveResult::Ambiguous(ids) => {
                return Err(format!("assistant_invalid_machine: '{raw}' é ambígua entre {}; use o id exato (machines)", ids.join(", ")));
            }
            ResolveResult::NotFound => return Err(format!("assistant_invalid_machine: a máquina '{raw}' não existe (machines)")),
        },
    };
    let here = machine.is_none();
    let cwd = blank(a.cwd);
    if here && let Some(cwd) = &cwd {
        let full = crate::list::bridge::expand_home(cwd, &home(st));
        if !full.is_dir() {
            return Err(format!("assistant_invalid_cwd: a pasta '{cwd}' não existe nesta máquina"));
        }
    }
    let agent = agent_of(blank(a.provider))?;
    let model = check_model(agent, blank(a.model))?;
    let effort = blank(a.effort);
    if let Some(effort) = effort.as_deref() {
        check_effort(agent, effort).map_err(|error| format!("assistant_invalid_effort: {}", error.msg))?;
    }
    let account = match (blank(a.account), &machine) {
        (Some(account), None) => Some(local_account(st, agent, &account).await?),
        // A conta vai à criação como identificador da máquina de lá: o rótulo que a lista mostra não abre.
        (Some(account), Some(peer)) => Some(peer_account(st, peer, agent, &account).await?),
        (None, _) => None,
    };
    let send_to = match blank(a.send_to) {
        Some(raw) => {
            let target = session_target(st, &raw).await?;
            match target.split_once("::") {
                Some((peer, name)) => peer_session_alive(st, peer, name).await?,
                None if !identity::exists(&Local { home: &home(st), mux: &st.list.env().mux }, &target).await => {
                    return Err(format!("assistant_invalid_send_to: a sessão '{target}' não está viva nesta máquina (sessions)"));
                }
                None => refuse_bench(st, &target).await?,
            }
            Some(target)
        }
        None => None,
    };
    Ok(CardBody::Task {
        title: a.title,
        context: a.context,
        cwd,
        // Gravado sempre: a frase mostra o agente, e o Iniciar manda o mesmo, sem cair no lembrado da máquina.
        provider: Some(agent.name().to_owned()),
        links: a.links,
        machine,
        model,
        effort,
        account,
        send_to,
        reasons: clip_reasons(a.reasons),
    })
}

/// O agente da frase; o omitido é o Claude.
fn agent_of(provider: Option<String>) -> Result<AgentProvider, String> {
    match provider.as_deref() {
        None => Ok(AgentProvider::Claude),
        Some(name) => AgentProvider::parse(name)
            .ok_or_else(|| format!("assistant_invalid_provider: '{name}' não é agente do Hangar ({})", commands::NAMES.join(", "))),
    }
}

/// A sessão `name` está viva no peer `peer`, pela lista de sessões de lá. O Mandar confere de novo na entrega: esta é a
/// conferência da sugestão, como a da sessão desta máquina.
async fn peer_session_alive(st: &Arc<AppState>, peer: &str, name: &str) -> Result<(), String> {
    const WAIT: std::time::Duration = std::time::Duration::from_millis(2500);
    match tokio::time::timeout(WAIT, st.peers.call(peer, reqwest::Method::GET, "/api/sessions", None)).await {
        Ok(Ok(Some(Value::Array(rows)))) => match rows.iter().find(|row| row["name"].as_str() == Some(name)) {
            Some(row) if row["bench_env"].is_string() => Err(bench_refusal(&format!("{peer}::{name}"))),
            Some(_) => Ok(()),
            None => Err(format!("assistant_invalid_send_to: a sessão '{peer}::{name}' não está viva em {peer} (sessions)")),
        },
        Ok(Ok(_)) => Err(format!("assistant_unavailable: {peer} respondeu sem a lista de sessões; abra uma sessão nova")),
        Ok(Err(error)) => Err(format!("assistant_unavailable: {peer} não respondeu ({}); abra uma sessão nova", error.text(peer))),
        Err(_) => Err(format!("assistant_unavailable: {peer} não respondeu em {} ms; abra uma sessão nova", WAIT.as_millis())),
    }
}

fn bench_refusal(target: &str) -> String {
    format!("assistant_invalid_send_to: a sessão '{target}' é da bancada e só se acompanha; escolha outra")
}

/// Um recado no meio mudaria o que a bancada mede. Sem ler a marca não dá para saber, e o Mandar espera.
///
/// # Errors
///
/// `assistant_invalid_send_to` na sessão da bancada, `assistant_unavailable` com a marca que não se leu.
pub(crate) async fn refuse_bench(st: &Arc<AppState>, target: &str) -> Result<(), String> {
    let unread = |reason: String| format!("assistant_unavailable: não deu para conferir a sessão '{target}' ({reason}); tente de novo");
    let bench = match target.split_once("::") {
        Some((peer, name)) => super::followup::remote_rows(&super::shared(st), peer).await.map_err(|code| unread(code.to_owned()))?.iter().any(|row| row.name == name && row.bench_env.is_some()),
        None => {
            let (home, name) = (home(st), target.to_owned());
            tokio::task::spawn_blocking(move || crate::session_write::relaunch::bench_env_checked(&home, &name)).await
                .map_err(|error| unread(error.to_string()))?.map_err(|error| unread(error.to_string()))?.is_some()
        }
    };
    if bench { Err(bench_refusal(target)) } else { Ok(()) }
}

/// A sessão que recebe o Mandar, `nome` desta máquina ou `servidor::nome` com o id do peer. Não confere se ela está
/// viva: o cartão confere ao ser sugerido, e o envio pela tool `send` na hora do Mandar.
///
/// # Errors
///
/// `assistant_invalid_send_to` com o motivo.
pub(crate) async fn session_target(st: &Arc<AppState>, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let (server, name) = match raw.split_once("::") {
        Some((server, name)) => (Some(server), name),
        None => (None, raw),
    };
    if raw.chars().count() > CARD_SESSION_MAX || !hangar_core::ids::valid_session_name(name) {
        return Err(format!("assistant_invalid_send_to: '{raw}' não é nome de sessão"));
    }
    if let Some(server) = server {
        match st.fleet.resolve_machine(st, server).await {
            ResolveResult::Peer(id) => return Ok(format!("{id}::{name}")),
            ResolveResult::Local => {}
            ResolveResult::Ambiguous(_) | ResolveResult::NotFound => {
                return Err(format!("assistant_invalid_send_to: a máquina '{server}' não existe (machines)"));
            }
        }
    }
    Ok(name.to_owned())
}

/// A conta desta máquina pelo nome que a lista mostra ou pelo identificador: Claude pelo rótulo ou pelo config dir,
/// Codex pelo id (que é também o nome), Antigravity pelo id (`default` ou nome da conta adicional) ou pela pasta.
async fn local_account(st: &Arc<AppState>, agent: AgentProvider, asked: &str) -> Result<String, String> {
    if agent == AgentProvider::Antigravity {
        return match crate::accounts::antigravity::resolve_account_arg(&st.accounts.env.home, asked) {
            Ok(Some(dir)) => Ok(dir.to_string_lossy().into_owned()),
            Ok(None) => Ok(crate::accounts::antigravity::DEFAULT_ID.to_owned()),
            Err(error) => Err(format!("assistant_invalid_account: {error}")),
        };
    }
    let list = match agent {
        AgentProvider::Claude => {
            let accounts = st.accounts.clone();
            tokio::task::spawn_blocking(move || accounts.claude_catalog()).await.map_err(|error| error.to_string())
                .and_then(|read| read.map_err(|error| format!("{error:?}")))
        }
        AgentProvider::Codex => st.accounts.visible_codex_accounts().map_err(|error| format!("{error:?}"))
            .map(|accounts| accounts.into_iter().map(|account| json!({"path": account.id, "label": account.id})).collect()),
        other => return Err(format!("assistant_invalid_account: o {} não escolhe conta; omita account", other.name())),
    };
    let list = list.map_err(|reason| format!("assistant_unavailable: a lista de contas do {} não abriu ({reason}); omita account", agent.name()))?;
    account_in(&list, ("path", "label"), agent, asked, "desta máquina")
}

/// A conta do peer `peer` pela lista de contas de lá, com as regras da desta máquina. Sem a lista, recusa: o rótulo gravado
/// sem conferir faria o Iniciar falhar na abertura.
async fn peer_account(st: &Arc<AppState>, peer: &str, agent: AgentProvider, asked: &str) -> Result<String, String> {
    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    let (path, fields) = match agent {
        AgentProvider::Claude => ("/api/claude-configs", ("path", "label")),
        AgentProvider::Codex => ("/api/codex-contas", ("id", "name")),
        AgentProvider::Antigravity => ("/api/antigravity-contas", ("pasta", "id")),
        other => return Err(format!("assistant_invalid_account: o {} não escolhe conta; omita account", other.name())),
    };
    let list = match tokio::time::timeout(WAIT, st.peers.call(peer, reqwest::Method::GET, path, None)).await {
        Ok(Ok(Some(list @ Value::Array(_)))) => list,
        Ok(Ok(Some(Value::Object(mut obj)))) if agent == AgentProvider::Antigravity => {
            match obj.remove("contas") {
                Some(list @ Value::Array(_)) => list,
                _ => return Err(format!("assistant_unavailable: {peer} respondeu sem a lista de contas; omita account")),
            }
        }
        Ok(Ok(_)) => return Err(format!("assistant_unavailable: {peer} respondeu sem a lista de contas; omita account")),
        Ok(Err(error)) => return Err(format!("assistant_unavailable: {peer} não respondeu ({}); omita account", error.text(peer))),
        Err(_) => return Err(format!("assistant_unavailable: {peer} não respondeu em {} ms; omita account", WAIT.as_millis())),
    };
    if agent == AgentProvider::Antigravity {
        let rows = list.as_array().map(Vec::as_slice).unwrap_or_default();
        let trimmed = asked.trim();
        let stripped = trimmed.strip_prefix(hangar_antigravity::paths::ACCOUNT_PREFIX).unwrap_or(trimmed);
        let wants_default = trimmed.eq_ignore_ascii_case(crate::accounts::antigravity::DEFAULT_ID)
            || trimmed.eq_ignore_ascii_case("padrao")
            || trimmed.eq_ignore_ascii_case("padrão");
        if wants_default {
            return Ok(crate::accounts::antigravity::DEFAULT_ID.to_owned());
        }
        for row in rows {
            let id = row["id"].as_str().unwrap_or_default();
            let pasta = row["pasta"].as_str().unwrap_or_default();
            let is_default = row["padrao"] == true;
            if id.eq_ignore_ascii_case(trimmed)
                || id.eq_ignore_ascii_case(stripped)
                || (!pasta.is_empty() && pasta == trimmed)
            {
                return Ok(if is_default { crate::accounts::antigravity::DEFAULT_ID.to_owned() } else { pasta.to_owned() });
            }
        }
        let ids: Vec<&str> = rows.iter().filter_map(|r| r["id"].as_str()).collect();
        let avail = if ids.is_empty() { crate::accounts::antigravity::DEFAULT_ID.to_owned() } else { ids.join(", ") };
        return Err(format!("assistant_invalid_account: conta '{trimmed}' não existe no Antigravity de {peer} — disponíveis: {avail}"));
    }
    account_in(&list, fields, agent, asked, &format!("de {peer}"))
}

/// O identificador de `asked` na lista de contas (`fields`: o campo do identificador e o do nome), ou a recusa que diz ao
/// modelo o que corrigir; `place` diz de que máquina é a lista.
fn account_in(list: &Value, (id, label): (&str, &str), agent: AgentProvider, asked: &str, place: &str) -> Result<String, String> {
    find_account(list, id, label, asked)
        .map_err(|ids| format!("assistant_invalid_account: o nome '{asked}' é de mais de uma conta; use o identificador ({})", ids.join(", ")))?
        .ok_or_else(|| {
            let names: Vec<&str> = rows(list).filter_map(|row| row[label].as_str()).collect();
            format!("assistant_invalid_account: a conta '{asked}' não existe no {} {place} (há: {})", agent.name(), names.join(", "))
        })
}

/// O modelo que a criação de sessão aceita para o agente (`valid_model_of`), no teto do cartão.
fn check_model(agent: AgentProvider, model: Option<String>) -> Result<Option<String>, String> {
    match model {
        Some(model) if model.chars().count() > TASK_MODEL_MAX => {
            Err(format!("assistant_invalid_model: o modelo passa de {TASK_MODEL_MAX} caracteres"))
        }
        Some(model) if agent == AgentProvider::OpenCode && !valid_model_of(agent, &model) =>
            Err(format!("assistant_invalid_model: no OpenCode o modelo vai como provedor/modelo, e veio '{model}'")),
        Some(model) if !valid_model_of(agent, &model) => Err(format!(
            "assistant_invalid_model: '{model}' não é id de modelo (letras, números e . _ : / - ~ [ ], sem começar com -)"
        )),
        other => Ok(other),
    }
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// O identificador da conta cujo id é `asked`, ou então cujo rótulo é `asked` (sem diferença de maiúscula). O id vence: o
/// rótulo de uma conta pode ser o caminho de outra. Rótulo de mais de uma conta é `Err` com os ids.
fn find_account(list: &Value, id: &str, label: &str, asked: &str) -> Result<Option<String>, Vec<String>> {
    let asked = asked.trim();
    if let Some(found) = rows(list).find_map(|row| row[id].as_str().filter(|value| *value == asked)) {
        return Ok(Some(found.to_owned()));
    }
    let labeled: Vec<String> = rows(list)
        .filter(|row| row[label].as_str().is_some_and(|l| l.eq_ignore_ascii_case(asked)))
        .filter_map(|row| row[id].as_str().map(str::to_owned))
        .collect();
    match labeled.len() {
        0 | 1 => Ok(labeled.into_iter().next()),
        _ => Err(labeled),
    }
}

fn clip_reasons(reasons: TaskReasons) -> TaskReasons {
    let clip = |reason: Option<String>| {
        blank(reason).map(|reason| reason.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(TASK_REASON_MAX).collect())
    };
    TaskReasons { machine: clip(reasons.machine), cwd: clip(reasons.cwd), agent: clip(reasons.agent), account: clip(reasons.account) }
}

/// Vazio ou só espaço conta como não dito.
fn blank(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_account_is_found_by_label_or_id_and_stored_by_id() {
        let claude = json!([{"path": "/h/.claude", "label": "Felizardo"}, {"path": "/h/.claude-b", "label": "junior-2"}]);
        assert_eq!(find_account(&claude, "path", "label", "felizardo"), Ok(Some("/h/.claude".into())));
        assert_eq!(find_account(&claude, "path", "label", "/h/.claude-b"), Ok(Some("/h/.claude-b".into())));
        assert_eq!(find_account(&claude, "path", "label", "outra"), Ok(None));
        assert_eq!(find_account(&json!({"x": 1}), "path", "label", "felizardo"), Ok(None));
    }

    #[test]
    fn a_peer_codex_account_is_found_by_name_and_stored_by_id() {
        let codex = json!([{"id": "default", "name": "default"}, {"id": "work", "name": "Work"}]);
        assert_eq!(account_in(&codex, ("id", "name"), AgentProvider::Codex, "work", "de notebook"), Ok("work".into()));
        let missing = account_in(&codex, ("id", "name"), AgentProvider::Codex, "casa", "de notebook").unwrap_err();
        assert!(missing.starts_with("assistant_invalid_account:") && missing.contains("de notebook") && missing.contains("Work"), "{missing}");
    }

    #[test]
    fn the_exact_id_wins_over_a_label_and_an_ambiguous_label_is_refused() {
        let tricky = json!([{"path": "/h/.claude-a", "label": "/h/.claude-b"}, {"path": "/h/.claude-b", "label": "b"}]);
        assert_eq!(find_account(&tricky, "path", "label", "/h/.claude-b"), Ok(Some("/h/.claude-b".into())));
        let twins = json!([{"path": "/h/.claude-a", "label": "Casa"}, {"path": "/h/.claude-b", "label": "casa"}]);
        assert_eq!(find_account(&twins, "path", "label", "casa"), Err(vec!["/h/.claude-a".to_owned(), "/h/.claude-b".to_owned()]));
    }

    #[test]
    fn the_omitted_agent_is_claude_and_is_written_on_the_card() {
        assert_eq!(agent_of(None), Ok(AgentProvider::Claude));
        assert_eq!(agent_of(Some("codex".into())), Ok(AgentProvider::Codex));
        assert!(agent_of(Some("gpt".into())).unwrap_err().starts_with("assistant_invalid_provider:"));
    }

    #[test]
    fn the_model_must_be_one_the_session_launch_accepts() {
        assert_eq!(check_model(AgentProvider::Claude, None), Ok(None));
        assert_eq!(check_model(AgentProvider::Claude, Some("claude-opus-4-1[1m]".into())), Ok(Some("claude-opus-4-1[1m]".into())));
        for bad in ["--dangerously-skip-permissions", "opus; rm", "opus 4", &"o".repeat(TASK_MODEL_MAX + 1)] {
            let error = check_model(AgentProvider::Claude, Some(bad.into())).unwrap_err();
            assert!(error.starts_with("assistant_invalid_model:"), "{bad}: {error}");
        }
    }

    #[test]
    fn null_optionals_count_as_not_given() {
        let args: TaskArgs = serde_json::from_value(json!({"title": "t", "context": "c", "links": null, "reasons": null,
            "machine": null, "cwd": null, "provider": null, "model": null, "effort": null, "account": null, "send_to": null}))
            .unwrap();
        assert!(args.links.is_empty() && args.reasons.is_empty());
        assert!([args.machine, args.cwd, args.provider, args.model, args.effort, args.account, args.send_to].iter().all(Option::is_none));
        let args: TaskArgs = serde_json::from_value(json!({"title": "t", "context": "c", "reasons": {"machine": null, "cwd": "só lá"}}))
            .unwrap();
        assert_eq!((args.reasons.machine, args.reasons.cwd.as_deref()), (None, Some("só lá")));
    }

    #[test]
    fn reasons_are_one_line_up_to_the_limit_and_blank_is_dropped() {
        let long = "a ".repeat(300);
        let clipped = clip_reasons(TaskReasons { machine: Some(long), cwd: Some("  ".into()), agent: Some("linha\nduas".into()), account: None });
        assert_eq!(clipped.machine.as_ref().map(|r| r.chars().count()), Some(TASK_REASON_MAX));
        assert_eq!(clipped.cwd, None);
        assert_eq!(clipped.agent.as_deref(), Some("linha duas"));
    }
}
