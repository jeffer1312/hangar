//! Tools MCP de busca e leitura somente-leitura na frota do dono (`fleet_search` e `session_read`).
//! Ambas exigem sessão privada do dono (`shared_guard::FLEET`) e nunca acordam nem escrevem na sessão destino.

use std::time::Duration;

use axum::http::{HeaderMap, Method};
use hangar_api::chat::{ChatEvent, ChatKind};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::shared_guard;
use super::tools::{ARGUMENTS_REJECTED, Outcome, PeerTarget, Tools, coded, dict, peer_failed, remote_target, transcript_only};
use crate::groups::exit::segment;
use crate::groups::peers::PeerError;

const SEARCH_TIMEOUT: Duration = Duration::from_millis(3000);
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_SEARCH_LIMIT: usize = 20;
const MAX_SEARCH_LIMIT: usize = 50;
const DEFAULT_READ_LIMIT: usize = 12;
const MAX_READ_LIMIT: usize = 50;
const DEFAULT_MAX_CHARS: usize = 12_000;
const MAX_MAX_CHARS: usize = 40_000;
const ARCHIVE_PROVIDERS: [&str; 7] = ["claude", "codex", "antigravity", "pi", "omp", "kimi", "opencode"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FleetSearchArgs {
    pub(super) query: String,
    #[serde(default)]
    pub(super) machine: Option<String>,
    #[serde(default)]
    pub(super) limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SessionReadArgs {
    pub(super) alvo: String,
    #[serde(default)]
    pub(super) limit: Option<usize>,
    #[serde(default)]
    pub(super) max_chars: Option<usize>,
    #[serde(default)]
    pub(super) provider: Option<String>,
    #[serde(default)]
    pub(super) project: Option<String>,
    #[serde(default)]
    pub(super) codex_account: Option<String>,
    #[serde(default)]
    pub(super) config_dir: Option<String>,
}

struct RankedHit {
    whole: bool,
    mtime: f64,
    value: Value,
}

#[derive(Clone, Debug, PartialEq)]
struct ExtractedMessage {
    role: &'static str,
    text: String,
    ts: Option<f64>,
}

#[derive(Clone, Debug)]
struct ArchiveLocator {
    project: String,
    session_id: String,
    provider: String,
    config_dir: Option<String>,
    codex_account: Option<String>,
    session_name: Option<String>,
    cwd: Option<String>,
}

#[derive(Deserialize)]
struct PeekPayload {
    events: Vec<ChatEvent>,
    #[serde(default)]
    total_messages: Option<usize>,
    has_more: bool,
    #[serde(default)]
    truncated: Option<bool>,
}

enum FetchOutcome {
    Response(u16, Value),
    MissingRoute,
}

/// Busca paralela em `/api/search?q=...` nas máquinas online do dono + correspondências na frota conhecida.
pub(super) async fn fleet_search(tools: &Tools, headers: &HeaderMap, a: FleetSearchArgs) -> Outcome {
    let (me, voice) = tools.caller(headers).await?;
    if !voice {
        shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
    }
    let query = a.query.trim();
    if query.is_empty() {
        let _ = ARGUMENTS_REJECTED.try_with(|rejected| rejected.set(true));
        return Err("fleet_search: informe `query` com os termos a buscar".into());
    }
    let limit = a.limit.unwrap_or(DEFAULT_SEARCH_LIMIT).clamp(1, MAX_SEARCH_LIMIT);
    let requested_machine = a.machine.as_deref().map(str::trim).filter(|m| !m.is_empty());
    let own_server = tools.st.current_server_id();
    let own_label = if own_server.is_empty() { "local" } else { own_server.as_str() };

    let (fetch_local, remote_peers): (bool, Vec<String>) = if let Some(machine) = requested_machine {
        match tools.resolve_peer_or_local(machine).await? {
            None => (true, Vec::new()),
            Some(peer_id) => (false, vec![peer_id]),
        }
    } else {
        let peers = tools.st.peers.clone();
        let keys = tokio::task::spawn_blocking(move || peers.enabled_ids()).await.unwrap_or_default();
        let filtered = keys.into_iter().filter(|k| own_server.is_empty() || k != &own_server).collect();
        (true, filtered)
    };

    let search_path = format!(
        "/api/search?{}",
        form_urlencoded::Serializer::new(String::new()).append_pair("q", query).finish()
    );
    let single_explicit = requested_machine.is_some();

    // Executa busca local, fan-out remoto e leitura do cache da frota no mesmo escopo concorrente,
    // antes da revalidação final da guarda (nenhum `.await` permanece após o último `ensure_unshared`).
    let local_fut = async {
        if fetch_local {
            Some(tokio::time::timeout(SEARCH_TIMEOUT, tools.route(Method::GET, &search_path, None)).await)
        } else {
            None
        }
    };
    let remote_fut = futures_util::future::join_all(remote_peers.iter().cloned().map(|peer_id| {
        let peers = tools.st.peers.clone();
        let path = search_path.clone();
        async move {
            let res = tokio::time::timeout(
                SEARCH_TIMEOUT,
                peers.call(&peer_id, reqwest::Method::GET, &path, None),
            )
            .await;
            (peer_id, res)
        }
    }));
    let cached_fleet_fut = tools.st.fleet.cached(&tools.st.hangar_dir);

    let (local_res, remote_results, cached_snap) = tokio::join!(local_fut, remote_fut, cached_fleet_fut);

    let mut ranked: Vec<RankedHit> = Vec::new();
    let mut errors: Vec<Value> = Vec::new();

    match local_res {
        Some(Ok((status, value))) if (200..300).contains(&status) => {
            if let Some(items) = value.as_array() {
                for item in items {
                    ranked.push(normalize_hit(item, own_label, true));
                }
            }
        }
        Some(Ok((status, value))) if single_explicit => return Err(coded(status, &value)),
        Some(Ok((status, value))) => errors.push(json!({"server": own_label, "error": coded(status, &value)})),
        Some(Err(_)) if single_explicit => {
            return Err(format!("{own_label}: sem resposta em {} ms", SEARCH_TIMEOUT.as_millis()));
        }
        Some(Err(_)) => errors.push(json!({
            "server": own_label,
            "error": format!("sem resposta em {} ms", SEARCH_TIMEOUT.as_millis()),
        })),
        None => {}
    }

    for (peer_id, res) in remote_results {
        match res {
            Ok(Ok(Some(Value::Array(items)))) => {
                for item in &items {
                    ranked.push(normalize_hit(item, &peer_id, false));
                }
            }
            Ok(Ok(_)) => {}
            Ok(Err(e)) if single_explicit => return Err(peer_failed(&e, &peer_id)),
            Err(_) if single_explicit => {
                return Err(format!("{peer_id}: sem resposta em {} ms", SEARCH_TIMEOUT.as_millis()));
            }
            Ok(Err(e)) => errors.push(json!({"server": peer_id, "error": peer_failed(&e, &peer_id)})),
            Err(_) => errors.push(json!({
                "server": peer_id,
                "error": format!("sem resposta em {} ms", SEARCH_TIMEOUT.as_millis()),
            })),
        }
    }

    // Revalida guarda após todos os `.await`s (evita TOCTOU tanto em `hits` quanto em `machines`).
    if !voice {
        shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
    }

    ranked.sort_by(|a, b| {
        b.whole
            .cmp(&a.whole)
            .then_with(|| b.mtime.total_cmp(&a.mtime))
    });
    let total = ranked.len();
    let hits: Vec<Value> = ranked.into_iter().take(limit).map(|h| h.value).collect();

    let matched_machines = match cached_snap {
        Some(snap) => {
            let scope: Vec<crate::fleet::FleetMachine> = snap
                .machines
                .into_iter()
                .filter(|m| {
                    if !single_explicit {
                        true
                    } else if fetch_local {
                        m.this_machine
                    } else {
                        remote_peers.iter().any(|p| p == &m.id)
                    }
                })
                .collect();
            crate::fleet::filter_machines(&scope, query)
                .into_iter()
                .map(compact_machine_match)
                .collect()
        }
        None => Vec::new(),
    };

    let mut out = json!({
        "query": query,
        "total": total,
        "hits": hits,
        "machines": matched_machines,
    });
    if !errors.is_empty() {
        out["errors"] = Value::Array(errors);
    }
    Ok(dict(out))
}

/// Leitura somente-leitura das últimas mensagens de uma sessão viva ou arquivada (local ou `servidor::sessao`),
/// sem acordar nem reabrir a sessão destino.
pub(super) async fn session_read(tools: &Tools, headers: &HeaderMap, a: SessionReadArgs) -> Outcome {
    let (me, voice) = tools.caller(headers).await?;
    if !voice {
        shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
    }
    let alvo = a.alvo.trim();
    if alvo.is_empty() {
        let _ = ARGUMENTS_REJECTED.try_with(|rejected| rejected.set(true));
        return Err("session_read: informe `alvo` (nome da sessão, `session_id` ou `servidor::sessao`)".into());
    }
    let limit = a.limit.unwrap_or(DEFAULT_READ_LIMIT).clamp(1, MAX_READ_LIMIT);
    let max_chars = a.max_chars.unwrap_or(DEFAULT_MAX_CHARS).clamp(1, MAX_MAX_CHARS);
    let explicit_provider = a.provider.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let explicit_project = a.project.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let explicit_codex_account = a.codex_account.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let explicit_config_dir = a.config_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);

    let (remote_server, target_name) = match remote_target(alvo)? {
        Some((server, name)) => match tools.resolve_peer_target(&server).await? {
            PeerTarget::Local => (None, name),
            PeerTarget::Remote(peer_id) => (Some(peer_id), name),
        },
        None => (None, alvo.to_owned()),
    };

    let own_server = tools.st.current_server_id();
    let server_label = remote_server
        .as_deref()
        .unwrap_or_else(|| if own_server.is_empty() { "local" } else { own_server.as_str() });
    let canonical_target = match remote_server.as_deref() {
        Some(srv) => format!("{srv}::{target_name}"),
        None => target_name.clone(),
    };

    // 1. Tenta leitura silenciosa de sessão viva via `/api/sessions/{name}/peek?tail={limit}&max_chars={max_chars}`
    //    (rota dedicada que nunca chama `request_reopen`, lê incrementalmente da cauda e corta no orçamento antes de responder).
    let peek_path = format!(
        "/api/sessions/{}/peek?tail={limit}&max_chars={max_chars}",
        segment(&target_name)
    );
    match fetch_json(tools, remote_server.as_deref(), &peek_path).await? {
        FetchOutcome::Response(status, body) if (200..300).contains(&status) => {
            let peek: PeekPayload = serde_json::from_value(body)
                .map_err(|e| format!("session_read: histórico de '{alvo}' ilegível ({e})"))?;
            let (messages, _, char_truncated) = select_messages(&peek.events, limit, max_chars);
            let truncated = peek.truncated.unwrap_or(false) || peek.has_more || char_truncated;

            let meta = match fetch_json(tools, remote_server.as_deref(), "/api/sessions").await {
                Ok(FetchOutcome::Response(st, Value::Array(rows))) if (200..300).contains(&st) => {
                    rows.into_iter().find(|r| r["name"].as_str() == Some(target_name.as_str()))
                }
                _ => None,
            };

            if !voice {
                shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
            }

            let mut out = Map::from_iter([
                ("alvo".into(), json!(canonical_target)),
                ("server".into(), json!(server_label)),
                ("live".into(), json!(true)),
                ("session_name".into(), json!(target_name)),
                ("truncated".into(), json!(truncated)),
                ("messages".into(), messages_to_json(&messages)),
            ]);
            if let Some(total) = peek.total_messages {
                out.insert("total_messages".into(), json!(total));
            }
            if let Some(m) = meta {
                for field in ["state", "cwd", "provider", "branch", "description"] {
                    if let Some(val) = m.get(field).filter(|v| !v.is_null() && v.as_str() != Some("")) {
                        out.insert(field.into(), val.clone());
                    }
                }
            }
            return Ok(dict(Value::Object(out)));
        }
        FetchOutcome::Response(404, _) => {
            // Sessão não está viva: segue para leitura do Arquivo abaixo.
        }
        FetchOutcome::Response(status, body) => {
            return Err(coded(status, &body));
        }
        FetchOutcome::MissingRoute => {
            // Peer numa versão anterior sem `/peek`: nunca cai em `/history` (que dispara `request_reopen`).
            // Confere na lista somente-leitura se `target_name` é sessão viva; se for, pede atualização do peer.
            let is_live_on_old_peer = match fetch_json(tools, remote_server.as_deref(), "/api/sessions").await? {
                FetchOutcome::Response(st, Value::Array(rows)) if (200..300).contains(&st) => {
                    rows.iter().any(|r| r["name"].as_str() == Some(target_name.as_str()))
                }
                _ => false,
            };
            if is_live_on_old_peer {
                return Err(format!(
                    "{server_label} está numa versão do Hangar sem leitura silenciosa de sessão viva (`/peek`); atualize o Hangar lá"
                ));
            }
        }
    }

    // 2. Sessão não está viva: localiza no Arquivo (hints explícitos -> recentes -> busca -> probe por provedor).
    let (archive_status, archive_body, resolved) = read_archived_session(
        tools,
        remote_server.as_deref(),
        &target_name,
        limit,
        max_chars,
        explicit_provider,
        explicit_project,
        explicit_codex_account,
        explicit_config_dir,
    )
    .await?;

    if (200..300).contains(&archive_status) {
        let (messages, total_messages, truncated) = if archive_body.is_object() {
            // Peer atualizado com `max_chars` no destino: payload já recortado sem transportar a sentinela inteira.
            let payload: PeekPayload = serde_json::from_value(archive_body)
                .map_err(|e| format!("session_read: histórico arquivado de '{alvo}' ilegível ({e})"))?;
            let (messages, _, select_truncated) = select_messages(&payload.events, limit, max_chars);
            let truncated = payload.truncated.unwrap_or(payload.has_more) || select_truncated;
            (messages, payload.total_messages, truncated)
        } else {
            // Peer antigo sem `max_chars`: array cru pedido com `tail = limit + 1` para detectar corte por quantidade.
            let events: Vec<ChatEvent> = serde_json::from_value(archive_body)
                .map_err(|e| format!("session_read: histórico arquivado de '{alvo}' ilegível ({e})"))?;
            let raw_hit_cap = events.len() > limit;
            let (messages, window_messages, select_truncated) = select_messages(&events, limit, max_chars);
            let archive_has_more = window_messages > limit || raw_hit_cap;
            let truncated = select_truncated || archive_has_more;
            (messages, (!archive_has_more).then_some(window_messages), truncated)
        };

        if !voice {
            shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
        }

        let sid = resolved.as_ref().map_or(target_name.as_str(), |r| r.session_id.as_str());
        let mut out = Map::from_iter([
            ("alvo".into(), json!(canonical_target)),
            ("server".into(), json!(server_label)),
            ("live".into(), json!(false)),
            ("session_id".into(), json!(sid)),
            ("truncated".into(), json!(truncated)),
            ("messages".into(), messages_to_json(&messages)),
        ]);
        if let Some(total) = total_messages {
            out.insert("total_messages".into(), json!(total));
        }
        if let Some(loc) = resolved {
            out.insert("project".into(), json!(loc.project));
            out.insert("provider".into(), json!(loc.provider));
            if let Some(name) = loc.session_name {
                out.insert("session_name".into(), json!(name));
            }
            if let Some(cwd) = loc.cwd {
                out.insert("cwd".into(), json!(cwd));
            }
        }
        return Ok(dict(Value::Object(out)));
    }

    if archive_status == 404 {
        return Err(format!(
            "sessão '{alvo}' não encontrada (nem viva nem no arquivo) — consulte `sessions` ou `fleet_search`"
        ));
    }
    Err(coded(archive_status, &archive_body))
}

#[allow(clippy::too_many_arguments)]
async fn read_archived_session(
    tools: &Tools,
    remote_server: Option<&str>,
    target_name: &str,
    limit: usize,
    max_chars: usize,
    explicit_provider: Option<String>,
    explicit_project: Option<String>,
    explicit_codex_account: Option<String>,
    explicit_config_dir: Option<String>,
) -> Result<(u16, Value, Option<ArchiveLocator>), String> {
    if let Some(provider) = explicit_provider {
        if looks_like_session_id(target_name) {
            let loc = ArchiveLocator {
                project: explicit_project.clone().unwrap_or_else(|| "-".into()),
                session_id: target_name.to_owned(),
                provider: provider.clone(),
                config_dir: explicit_config_dir.clone(),
                codex_account: explicit_codex_account.clone(),
                session_name: None,
                cwd: None,
            };
            let path = archive_history_path(&loc, limit, max_chars);
            match fetch_json(tools, remote_server, &path).await? {
                FetchOutcome::Response(status, body) if status != 400 && status != 404 => {
                    return Ok((status, body, Some(loc)));
                }
                _ => {}
            }
        }
        // Nome fechado (ou ID não achado direto): resolve pelo índice restringindo ao provedor informado.
        if let Some(mut loc) = locate_archived(tools, remote_server, target_name, Some(&provider)).await? {
            if let Some(project) = explicit_project { loc.project = project; }
            if let Some(acc) = explicit_codex_account { loc.codex_account = Some(acc); }
            if let Some(dir) = explicit_config_dir { loc.config_dir = Some(dir); }
            let path = archive_history_path(&loc, limit, max_chars);
            return match fetch_json(tools, remote_server, &path).await? {
                FetchOutcome::Response(status, body) => Ok((status, body, Some(loc))),
                FetchOutcome::MissingRoute => Ok((404, Value::Null, None)),
            };
        }
        return Ok((404, Value::Null, None));
    }

    if let Some(mut loc) = locate_archived(tools, remote_server, target_name, None).await? {
        if let Some(project) = explicit_project { loc.project = project; }
        if let Some(acc) = explicit_codex_account { loc.codex_account = Some(acc); }
        if let Some(dir) = explicit_config_dir { loc.config_dir = Some(dir); }
        let path = archive_history_path(&loc, limit, max_chars);
        return match fetch_json(tools, remote_server, &path).await? {
            FetchOutcome::Response(status, body) => Ok((status, body, Some(loc))),
            FetchOutcome::MissingRoute => Ok((404, Value::Null, None)),
        };
    }

    // Conversa fora dos 100 mais recentes cujo UUID não aparece no texto: testa cada provedor por UUID.
    let project = explicit_project.unwrap_or_else(|| "-".into());
    for provider in ARCHIVE_PROVIDERS {
        let loc = ArchiveLocator {
            project: project.clone(),
            session_id: target_name.to_owned(),
            provider: provider.to_owned(),
            config_dir: explicit_config_dir.clone(),
            codex_account: if provider == "codex" { explicit_codex_account.clone() } else { None },
            session_name: None,
            cwd: None,
        };
        let path = archive_history_path(&loc, limit, max_chars);
        match fetch_json(tools, remote_server, &path).await? {
            FetchOutcome::Response(status, body) if (200..300).contains(&status) => {
                return Ok((status, body, Some(loc)));
            }
            FetchOutcome::Response(400 | 404, _) | FetchOutcome::MissingRoute => continue,
            FetchOutcome::Response(status, body) => return Ok((status, body, Some(loc))),
        }
    }
    Ok((404, Value::Null, None))
}

/// Reconhece UUID canônico ou identificador longo de sessão (ex.: `session_<uuid>`), distinguindo de nomes curtos fechados.
fn looks_like_session_id(raw: &str) -> bool {
    let candidate = raw.strip_prefix("session_").unwrap_or(raw);
    let parts: Vec<&str> = candidate.split('-').collect();
    parts.len() == 5
        && parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

async fn fetch_json(tools: &Tools, remote_server: Option<&str>, path: &str) -> Result<FetchOutcome, String> {
    match remote_server {
        None => {
            let (status, value) = tools.route(Method::GET, path, None).await;
            Ok(FetchOutcome::Response(status, value))
        }
        Some(server) => match tokio::time::timeout(
            READ_TIMEOUT,
            tools.st.peers.call_status(server, reqwest::Method::GET, path, None),
        )
        .await
        {
            Ok(Ok((status, val))) => Ok(FetchOutcome::Response(status, val.unwrap_or(Value::Null))),
            Ok(Err(error)) if error.missing_route() => Ok(FetchOutcome::MissingRoute),
            Ok(Err(PeerError::Refused { status, detail })) => Ok(FetchOutcome::Response(status, json!({"detail": detail}))),
            Ok(Err(e)) => Err(peer_failed(&e, server)),
            Err(_) => Err(format!("{server}: sem resposta em {} s", READ_TIMEOUT.as_secs())),
        },
    }
}

async fn locate_archived(
    tools: &Tools,
    remote_server: Option<&str>,
    needle: &str,
    provider_filter: Option<&str>,
) -> Result<Option<ArchiveLocator>, String> {
    if let Ok(FetchOutcome::Response(status, Value::Array(items))) =
        fetch_json(tools, remote_server, "/api/archive/recent?cap=100").await
        && (200..300).contains(&status)
        && let Some(loc) = match_archive_entry(&items, needle, provider_filter)
    {
        return Ok(Some(loc));
    }
    let search_path = format!(
        "/api/search?{}",
        form_urlencoded::Serializer::new(String::new()).append_pair("q", needle).finish()
    );
    if let Ok(FetchOutcome::Response(status, Value::Array(items))) =
        fetch_json(tools, remote_server, &search_path).await
        && (200..300).contains(&status)
        && let Some(loc) = match_archive_entry(&items, needle, provider_filter)
    {
        return Ok(Some(loc));
    }
    Ok(None)
}

fn match_archive_entry(items: &[Value], needle: &str, provider_filter: Option<&str>) -> Option<ArchiveLocator> {
    let provider_ok = |item: &Value| {
        provider_filter.is_none_or(|wanted| {
            item["provider"].as_str().filter(|s| !s.is_empty()).unwrap_or("claude") == wanted
        })
    };
    let to_locator = |item: &Value| -> Option<ArchiveLocator> {
        if !provider_ok(item) {
            return None;
        }
        let project = item["project"].as_str().filter(|s| !s.is_empty())?.to_owned();
        let session_id = item["session_id"].as_str().filter(|s| !s.is_empty())?.to_owned();
        let provider = item["provider"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("claude")
            .to_owned();
        Some(ArchiveLocator {
            project,
            session_id,
            provider,
            config_dir: item["config_dir"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
            codex_account: item["codex_account"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
            session_name: item["session_name"]
                .as_str()
                .or_else(|| item["name"].as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            cwd: item["cwd"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        })
    };

    // 1. Correspondência exata por `session_id`.
    if let Some(found) = items
        .iter()
        .find(|i| provider_ok(i) && i["session_id"].as_str() == Some(needle))
        .and_then(to_locator)
    {
        return Some(found);
    }
    // 2. Correspondência exata por nome de sessão (`session_name` ou `name` de sessão fechada).
    if let Some(found) = items
        .iter()
        .find(|i| provider_ok(i) && (i["session_name"].as_str() == Some(needle) || i["name"].as_str() == Some(needle)))
        .and_then(to_locator)
    {
        return Some(found);
    }
    // 3. Fallback case-insensitive no nome quando houver match único.
    let lower = needle.to_lowercase();
    let ci: Vec<ArchiveLocator> = items
        .iter()
        .filter(|i| {
            provider_ok(i)
                && (i["name"].as_str().is_some_and(|n| n.to_lowercase() == lower)
                    || i["session_name"].as_str().is_some_and(|n| n.to_lowercase() == lower))
        })
        .filter_map(to_locator)
        .collect();
    if ci.len() == 1 {
        ci.into_iter().next()
    } else {
        None
    }
}

fn archive_history_path(loc: &ArchiveLocator, limit: usize, max_chars: usize) -> String {
    let mut query = form_urlencoded::Serializer::new(String::new());
    query.append_pair("tail", &limit.saturating_add(1).to_string());
    query.append_pair("max_messages", &limit.to_string());
    query.append_pair("max_chars", &max_chars.to_string());
    query.append_pair("provider", &loc.provider);
    if let Some(dir) = &loc.config_dir {
        query.append_pair("config_dir", dir);
    }
    if let Some(acc) = &loc.codex_account {
        query.append_pair("codex_account", acc);
    }
    format!(
        "/api/archive/{}/{}/history?{}",
        segment(&loc.project),
        segment(&loc.session_id),
        query.finish()
    )
}

fn normalize_hit(item: &Value, server: &str, is_local: bool) -> RankedHit {
    let live = item["live"].as_bool().unwrap_or(false);
    let session_name = item["session_name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| item["name"].as_str().filter(|s| !s.is_empty()));
    let session_id = item["session_id"].as_str().unwrap_or_default();
    let key = if live {
        session_name.unwrap_or(session_id)
    } else if !session_id.is_empty() {
        session_id
    } else {
        session_name.unwrap_or_default()
    };
    let target = if is_local {
        key.to_owned()
    } else {
        format!("{server}::{key}")
    };
    let whole = item["whole"].as_bool().unwrap_or(false);
    let mtime = item["mtime"].as_f64().unwrap_or(0.0);

    let mut out = Map::from_iter([
        ("server".into(), json!(server)),
        ("target".into(), json!(target)),
        ("live".into(), json!(live)),
        ("session_id".into(), json!(session_id)),
        ("project".into(), item["project"].clone()),
        ("mtime".into(), json!(mtime)),
        ("line".into(), item["line"].clone()),
    ]);
    if let Some(name) = session_name {
        out.insert("session_name".into(), json!(name));
    }
    for field in ["cwd", "provider", "role", "preview", "codex_account", "config_dir"] {
        if let Some(v) = item.get(field).filter(|v| !v.is_null() && v.as_str() != Some("")) {
            out.insert(field.into(), v.clone());
        }
    }
    RankedHit { whole, mtime, value: Value::Object(out) }
}

fn compact_machine_match(m: crate::fleet::FleetMachine) -> Value {
    let mut out = Map::from_iter([
        ("id".into(), json!(m.id)),
        ("this_machine".into(), json!(m.this_machine)),
        ("online".into(), json!(m.online)),
    ]);
    if let Some(os) = m.os {
        out.insert("os".into(), json!(os));
    }
    if let Some(label) = m.profile.as_ref().and_then(|p| p.label.clone()) {
        out.insert("label".into(), json!(label));
    }
    if !m.repos.is_empty() {
        let repos: Vec<String> = m
            .repos
            .iter()
            .map(|r| {
                let norm = r.root.replace('\\', "/");
                norm.trim_end_matches('/').rsplit('/').next().unwrap_or(&r.project.0).to_owned()
            })
            .collect();
        out.insert("repos".into(), json!(repos));
    }
    if !m.services.is_empty() {
        let services: Vec<String> = m.services.into_iter().map(|s| s.name).collect();
        out.insert("services".into(), json!(services));
    }
    Value::Object(out)
}

fn select_messages(
    events: &[ChatEvent],
    limit: usize,
    max_chars: usize,
) -> (Vec<ExtractedMessage>, usize, bool) {
    let all: Vec<ExtractedMessage> = events
        .iter()
        .filter(|e| transcript_only(e))
        .filter_map(|e| {
            let role = match e.kind {
                ChatKind::UserMsg => "user",
                ChatKind::AssistantMsg => "assistant",
                _ => return None,
            };
            let text = e.text.as_deref()?.trim();
            if text.is_empty() {
                return None;
            }
            Some(ExtractedMessage { role, text: text.to_owned(), ts: e.ts })
        })
        .collect();

    let total = all.len();
    let mut truncated = total > limit;
    let slice = &all[total.saturating_sub(limit)..];

    // Preenche de trás para frente (mensagens mais novas têm prioridade) dentro do orçamento de `max_chars`.
    let mut kept_rev: Vec<ExtractedMessage> = Vec::with_capacity(slice.len());
    let mut used = 0usize;
    for msg in slice.iter().rev() {
        let len = msg.text.chars().count();
        if used + len <= max_chars {
            used += len;
            kept_rev.push(msg.clone());
        } else if kept_rev.is_empty() {
            // Mesmo a mensagem mais recente ultrapassa `max_chars`: trunca com reticências para nunca devolver vazio.
            let budget = max_chars.saturating_sub(1);
            let mut clipped: String = msg.text.chars().take(budget).collect();
            clipped.push('…');
            kept_rev.push(ExtractedMessage { role: msg.role, text: clipped, ts: msg.ts });
            truncated = true;
            break;
        } else {
            truncated = true;
            break;
        }
    }
    kept_rev.reverse();
    (kept_rev, total, truncated)
}

fn messages_to_json(messages: &[ExtractedMessage]) -> Value {
    Value::Array(
        messages
            .iter()
            .map(|m| {
                let mut obj = Map::from_iter([
                    ("role".into(), json!(m.role)),
                    ("text".into(), json!(m.text)),
                ]);
                if let Some(ts) = m.ts {
                    obj.insert("ts".into(), json!(ts));
                }
                Value::Object(obj)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(kind: ChatKind, id: &str, text: &str, ts: f64) -> ChatEvent {
        ChatEvent { kind, id: id.into(), text: Some(text.into()), ts: Some(ts), ..ChatEvent::default() }
    }

    #[test]
    fn select_messages_filters_noise_and_respects_limit_and_char_budget() {
        let events = vec![
            msg(ChatKind::UserMsg, "u1", "primeira", 1.0),
            msg(ChatKind::ToolUse, "t1", "ignored", 2.0),
            msg(ChatKind::UserMsg, "local-1", "queued ignored", 3.0),
            msg(ChatKind::AssistantMsg, "a1", "resposta 1", 4.0),
            msg(ChatKind::UserMsg, "u2", "segunda", 5.0),
            msg(ChatKind::AssistantMsg, "a2", "resposta final", 6.0),
        ];
        let (kept, total, truncated) = select_messages(&events, 2, 1000);
        assert_eq!(total, 4);
        assert!(truncated);
        assert_eq!(kept.len(), 2);
        assert_eq!((kept[0].role, kept[0].text.as_str()), ("user", "segunda"));
        assert_eq!((kept[1].role, kept[1].text.as_str()), ("assistant", "resposta final"));

        // Orçamento menor que a última mensagem: mantém a última truncada com reticências.
        let (clipped, _, clipped_flag) = select_messages(&events, 10, 6);
        assert!(clipped_flag);
        assert_eq!(clipped.len(), 1);
        assert_eq!(clipped[0].text, "respo…");
    }

    #[test]
    fn normalize_hit_builds_ready_targets_for_local_and_remote_live_and_archived() {
        let live_remote = normalize_hit(
            &json!({"project": "p1", "session_id": "sid-1", "session_name": "task-101", "live": true, "mtime": 100.0, "whole": true, "line": "achei"}),
            "workstation-02",
            false,
        );
        assert_eq!(live_remote.value["target"], "workstation-02::task-101");
        assert_eq!(live_remote.value["server"], "workstation-02");

        let archived_remote = normalize_hit(
            &json!({"project": "p1", "session_id": "sid-2", "name": "fechada", "live": false, "mtime": 90.0, "whole": false, "line": "old", "provider": "codex", "codex_account": "work"}),
            "workstation-02",
            false,
        );
        assert_eq!(archived_remote.value["target"], "workstation-02::sid-2");
        assert_eq!(archived_remote.value["session_name"], "fechada");
        assert_eq!(archived_remote.value["provider"], "codex");
        assert_eq!(archived_remote.value["codex_account"], "work");

        let live_local = normalize_hit(
            &json!({"project": "p1", "session_id": "sid-3", "session_name": "local-s", "live": true, "mtime": 80.0, "whole": true, "line": "ok"}),
            "laptop-main",
            true,
        );
        assert_eq!(live_local.value["target"], "local-s");
    }

    #[test]
    fn match_archive_entry_finds_by_session_id_and_closed_name() {
        let rows = vec![
            json!({"project": "-home-u-app", "session_id": "11111111-1111-1111-1111-111111111111", "provider": "claude", "name": "deploy-api", "cwd": "/home/u/app"}),
            json!({"project": "codex", "session_id": "22222222-2222-2222-2222-222222222222", "provider": "codex", "codex_account": "work"}),
        ];
        let by_id = match_archive_entry(&rows, "22222222-2222-2222-2222-222222222222", None).unwrap();
        assert_eq!(by_id.provider, "codex");
        assert_eq!(by_id.codex_account.as_deref(), Some("work"));

        let by_name = match_archive_entry(&rows, "deploy-api", Some("claude")).unwrap();
        assert_eq!(by_name.session_id, "11111111-1111-1111-1111-111111111111");
        assert_eq!(by_name.project, "-home-u-app");
        assert!(match_archive_entry(&rows, "deploy-api", Some("codex")).is_none());

        assert!(looks_like_session_id("11111111-1111-1111-1111-111111111111"));
        assert!(looks_like_session_id("session_11111111-1111-1111-1111-111111111111"));
        assert!(!looks_like_session_id("antiga-win"));
    }
}
