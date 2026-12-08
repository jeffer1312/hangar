//! Tools MCP de leitura remota somente-leitura entre máquinas do dono (`remote_read`, `remote_list`, `remote_status`).
//! Exigem sessão privada do dono (`shared_guard::FLEET` antes e depois dos `.await`), respeitam limites de tamanho
//! no destino e bloqueiam arquivos/pastas sensíveis sem precisar abrir nem acordar sessão na máquina alvo.

use std::time::Duration;

use axum::http::{HeaderMap, Method};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::shared_guard;
use super::tools::{ARGUMENTS_REJECTED, Outcome, Tools, coded, dict, peer_failed};
use crate::groups::peers::PeerError;
use crate::remote_fs::{
    DEFAULT_MAX_BYTES, DEFAULT_MAX_ENTRIES, DEFAULT_MAX_FILES, DEFAULT_MAX_LINES, HARD_MAX_BYTES,
    HARD_MAX_ENTRIES, HARD_MAX_FILES, HARD_MAX_LINES,
};

const REMOTE_FS_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RemoteReadArgs {
    pub(super) machine: String,
    pub(super) path: String,
    #[serde(default)]
    pub(super) root: Option<String>,
    #[serde(default)]
    pub(super) start_line: Option<usize>,
    #[serde(default)]
    pub(super) max_lines: Option<usize>,
    #[serde(default)]
    pub(super) max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RemoteListArgs {
    pub(super) machine: String,
    #[serde(default)]
    pub(super) path: Option<String>,
    #[serde(default)]
    pub(super) root: Option<String>,
    #[serde(default)]
    pub(super) glob: Option<String>,
    #[serde(default)]
    pub(super) limit: Option<usize>,
    #[serde(default)]
    pub(super) include_hidden: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RemoteStatusArgs {
    pub(super) machine: String,
    #[serde(default)]
    pub(super) path: Option<String>,
    #[serde(default)]
    pub(super) root: Option<String>,
    #[serde(default)]
    pub(super) include_ports: Option<bool>,
    #[serde(default)]
    pub(super) max_files: Option<usize>,
}

enum FetchResult {
    Response(u16, Value),
    MissingRoute,
}

/// Lê um arquivo de texto (paginado e limitado em bytes) em qualquer máquina online do dono.
pub(super) async fn remote_read(tools: &Tools, headers: &HeaderMap, a: RemoteReadArgs) -> Outcome {
    let (me, voice) = tools.caller(headers).await?;
    if !voice {
        shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
    }
    let machine = a.machine.trim();
    let raw_path = a.path.trim();
    if machine.is_empty() || raw_path.is_empty() {
        let _ = ARGUMENTS_REJECTED.try_with(|rejected| rejected.set(true));
        return Err("remote_read: informe `machine` e `path`".into());
    }
    let remote_server = tools.resolve_peer_or_local(machine).await?;
    let server_label = server_label_for(tools, remote_server.as_deref());

    let raw_root = a.root.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let (resolved_root, resolved_path) =
        resolve_short_repo_args(tools, remote_server.as_deref(), raw_root, Some(raw_path)).await;

    let start_line = a.start_line.unwrap_or(1).max(1);
    let max_lines = a.max_lines.unwrap_or(DEFAULT_MAX_LINES).clamp(1, HARD_MAX_LINES);
    let max_bytes = a.max_bytes.unwrap_or(DEFAULT_MAX_BYTES).clamp(1, HARD_MAX_BYTES);

    let url = {
        let mut q = form_urlencoded::Serializer::new(String::new());
        match (resolved_root.as_deref(), resolved_path.as_deref()) {
            (Some(root), Some(path)) => {
                q.append_pair("root", root);
                q.append_pair("path", path);
            }
            (Some(root), None) => {
                q.append_pair("path", root);
            }
            (None, Some(path)) => {
                q.append_pair("path", path);
            }
            (None, None) => {
                q.append_pair("path", raw_path);
            }
        }
        q.append_pair("start_line", &start_line.to_string());
        q.append_pair("max_lines", &max_lines.to_string());
        q.append_pair("max_bytes", &max_bytes.to_string());
        format!("/api/fs/read?{}", q.finish())
    };

    let fetched = fetch_json(tools, remote_server.as_deref(), &url).await?;
    if !voice {
        shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
    }

    match fetched {
        FetchResult::Response(status, body) if (200..300).contains(&status) => {
            Ok(dict(with_server(body, &server_label)))
        }
        FetchResult::Response(status, body) => Err(coded(status, &body)),
        FetchResult::MissingRoute => Err(format!(
            "{server_label} está numa versão do Hangar sem leitura remota de arquivos (`/api/fs/read`); atualize o Hangar lá"
        )),
    }
}

/// Lista pastas/arquivos ou busca por glob em qualquer máquina online do dono.
pub(super) async fn remote_list(tools: &Tools, headers: &HeaderMap, a: RemoteListArgs) -> Outcome {
    let (me, voice) = tools.caller(headers).await?;
    if !voice {
        shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
    }
    let machine = a.machine.trim();
    if machine.is_empty() {
        let _ = ARGUMENTS_REJECTED.try_with(|rejected| rejected.set(true));
        return Err("remote_list: informe `machine` (id, `local` ou apelido da tool `machines`)".into());
    }
    let remote_server = tools.resolve_peer_or_local(machine).await?;
    let server_label = server_label_for(tools, remote_server.as_deref());

    let raw_root = a.root.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let raw_path = a.path.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let (resolved_root, resolved_path) =
        resolve_short_repo_args(tools, remote_server.as_deref(), raw_root, raw_path).await;

    let max_entries = a.limit.unwrap_or(DEFAULT_MAX_ENTRIES).clamp(1, HARD_MAX_ENTRIES);
    let url = {
        let mut q = form_urlencoded::Serializer::new(String::new());
        if let Some(root) = resolved_root.as_deref() {
            q.append_pair("root", root);
        }
        if let Some(path) = resolved_path.as_deref() {
            q.append_pair("path", path);
        }
        if let Some(glob) = a.glob.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            q.append_pair("glob", glob);
        }
        q.append_pair("max_entries", &max_entries.to_string());
        if let Some(hidden) = a.include_hidden {
            q.append_pair("include_hidden", if hidden { "true" } else { "false" });
        }
        format!("/api/fs/list?{}", q.finish())
    };

    let fetched = fetch_json(tools, remote_server.as_deref(), &url).await?;
    if !voice {
        shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
    }

    match fetched {
        FetchResult::Response(status, body) if (200..300).contains(&status) => {
            Ok(dict(with_server(body, &server_label)))
        }
        FetchResult::Response(status, body) => Err(coded(status, &body)),
        FetchResult::MissingRoute => Err(format!(
            "{server_label} está numa versão do Hangar sem listagem remota (`/api/fs/list`); atualize o Hangar lá"
        )),
    }
}

/// Inspeciona `git status`/branch/arquivos alterados e/ou portas abertas e serviços em qualquer máquina online do dono.
pub(super) async fn remote_status(tools: &Tools, headers: &HeaderMap, a: RemoteStatusArgs) -> Outcome {
    let (me, voice) = tools.caller(headers).await?;
    if !voice {
        shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
    }
    let machine = a.machine.trim();
    if machine.is_empty() {
        let _ = ARGUMENTS_REJECTED.try_with(|rejected| rejected.set(true));
        return Err("remote_status: informe `machine` (id, `local` ou apelido da tool `machines`)".into());
    }
    let remote_server = tools.resolve_peer_or_local(machine).await?;
    let server_label = server_label_for(tools, remote_server.as_deref());

    let raw_root = a.root.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let raw_path = a.path.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let (resolved_root, resolved_path) =
        resolve_short_repo_args(tools, remote_server.as_deref(), raw_root, raw_path).await;

    let include_ports = a.include_ports.unwrap_or(true);
    let max_files = a.max_files.unwrap_or(DEFAULT_MAX_FILES).clamp(1, HARD_MAX_FILES);

    let url = {
        let mut q = form_urlencoded::Serializer::new(String::new());
        if let Some(root) = resolved_root.as_deref() {
            q.append_pair("root", root);
        }
        if let Some(path) = resolved_path.as_deref() {
            q.append_pair("path", path);
        }
        q.append_pair("include_ports", if include_ports { "true" } else { "false" });
        q.append_pair("max_files", &max_files.to_string());
        format!("/api/fs/status?{}", q.finish())
    };

    let fetched = fetch_json(tools, remote_server.as_deref(), &url).await?;
    let result = match fetched {
        FetchResult::Response(status, body) if (200..300).contains(&status) => {
            Ok(with_server(body, &server_label))
        }
        FetchResult::Response(status, body) => Err(coded(status, &body)),
        FetchResult::MissingRoute => {
            // Peer antigo sem `/api/fs/status`: reaproveita `/api/fs/git` + `/api/fs/branches` se houver pasta.
            fallback_legacy_status(
                tools,
                remote_server.as_deref(),
                &server_label,
                resolved_root.as_deref(),
                resolved_path.as_deref(),
                include_ports,
            )
            .await
        }
    };

    if !voice {
        shared_guard::ensure_unshared(&tools.st, &tools.api, &me, shared_guard::FLEET).await?;
    }
    result.map(dict)
}

async fn fallback_legacy_status(
    tools: &Tools,
    remote_server: Option<&str>,
    server_label: &str,
    root: Option<&str>,
    path: Option<&str>,
    include_ports: bool,
) -> Result<Value, String> {
    let Some(target) = root.or(path) else {
        return Err(format!(
            "{server_label} está numa versão do Hangar sem `/api/fs/status`; atualize o Hangar lá"
        ));
    };
    let full_subpath = match (root, path) {
        (Some(r), Some(sub)) => Some(join_destination_path(r, sub)),
        _ => None,
    };
    let query = {
        let mut q = form_urlencoded::Serializer::new(String::new());
        q.append_pair("root", target);
        if let Some(ref abs_sub) = full_subpath {
            q.append_pair("path", abs_sub);
        }
        q.finish()
    };
    let git_res = fetch_json(tools, remote_server, &format!("/api/fs/git?{query}")).await?;
    let mut git_body = match git_res {
        FetchResult::Response(status, body) if (200..300).contains(&status) => body,
        FetchResult::Response(status, body) => return Err(coded(status, &body)),
        FetchResult::MissingRoute => {
            return Err(format!(
                "{server_label} está numa versão do Hangar sem inspeção remota de status; atualize o Hangar lá"
            ));
        }
    };
    if git_body["repo"] == true
        && let Ok(FetchResult::Response(status, branches)) =
            fetch_json(tools, remote_server, &format!("/api/fs/branches?{query}")).await
        && (200..300).contains(&status)
    {
        git_body["branches"] = json!({
            "local": branches["branches"],
            "remote": branches["remotes"],
        });
    }
    let mut out = Map::from_iter([
        ("server".into(), json!(server_label)),
        ("path".into(), json!(full_subpath.as_deref().unwrap_or(target))),
        ("git".into(), git_body),
    ]);
    if include_ports {
        out.insert(
            "ports_unavailable".into(),
            json!("versão antiga do Hangar no destino (sem /api/fs/status)"),
        );
    }
    Ok(Value::Object(out))
}

/// Traduz nomes curtos de repositório (ex.: `acme-api` ou `acme-api/src/lib.rs`) usando o catálogo da frota
/// para a máquina destino, preservando caminhos absolutos, relativos com `root` já absoluto e caminhos com `~`.
async fn resolve_short_repo_args(
    tools: &Tools,
    remote_server: Option<&str>,
    raw_root: Option<&str>,
    raw_path: Option<&str>,
) -> (Option<String>, Option<String>) {
    if let Some(root) = raw_root {
        if crate::fleet::is_short_repo_name(root)
            && let Some(repo_root) = lookup_machine_repo(tools, remote_server, root).await
        {
            return (Some(repo_root), raw_path.map(str::to_owned));
        }
        return (Some(root.to_owned()), raw_path.map(str::to_owned));
    }

    let Some(path) = raw_path else {
        return (None, None);
    };
    if !crate::fleet::is_short_repo_name(path) {
        return (None, Some(path.to_owned()));
    }

    // 1. Tenta o nome inteiro como repositório conhecido (ex.: `acme-api` ou `acme/acme-api`).
    if let Some(repo_root) = lookup_machine_repo(tools, remote_server, path).await {
        return (Some(repo_root), None);
    }
    // 2. Tenta `<repo>/<subcaminho>` (ex.: `acme-api/Cargo.toml` ou `acme-api/src/lib.rs`).
    let normalized = path.replace('\\', "/");
    if let Some((head, tail)) = normalized.split_once('/')
        && !head.is_empty()
        && !tail.is_empty()
        && let Some(repo_root) = lookup_machine_repo(tools, remote_server, head).await
    {
        return (Some(repo_root), Some(tail.to_owned()));
    }
    (None, Some(path.to_owned()))
}

async fn lookup_machine_repo(tools: &Tools, remote_server: Option<&str>, name: &str) -> Option<String> {
    if let Some(snap) = tools.st.fleet.cached(&tools.st.hangar_dir).await
        && let Some(found) = find_repo_on_machine(&snap, remote_server, name)
    {
        return Some(found);
    }
    let snap = tools.st.fleet.snapshot(&tools.st, false).await;
    find_repo_on_machine(&snap, remote_server, name)
}

fn find_repo_on_machine(
    snap: &crate::fleet::FleetSnapshot,
    remote_server: Option<&str>,
    name: &str,
) -> Option<String> {
    let machine = match remote_server {
        None => snap.machines.iter().find(|m| m.this_machine)?,
        Some(server) => snap
            .machines
            .iter()
            .find(|m| !m.this_machine && (m.id == server || m.server_id.as_deref() == Some(server)))?,
    };
    crate::fleet::find_repo_root(&machine.repos, name)
}

fn server_label_for(tools: &Tools, remote_server: Option<&str>) -> String {
    match remote_server {
        Some(srv) => srv.to_owned(),
        None => {
            let own = tools.st.current_server_id();
            if own.is_empty() { "local".into() } else { own }
        }
    }
}

fn with_server(mut body: Value, server: &str) -> Value {
    if let Value::Object(ref mut map) = body {
        map.entry("server".to_owned()).or_insert_with(|| json!(server));
    }
    body
}

/// Combina `root` e `sub` no estilo do SO do destino para o endpoint legado `/api/fs/git`,
/// que resolve `path` diretamente sem concatenar com `root`.
fn join_destination_path(root: &str, sub: &str) -> String {
    let trimmed_sub = sub.trim();
    if trimmed_sub.is_empty() {
        return root.to_owned();
    }
    let sub_bytes = trimmed_sub.as_bytes();
    let sub_is_abs = trimmed_sub.starts_with('/')
        || trimmed_sub.starts_with('~')
        || trimmed_sub.starts_with('\\')
        || (sub_bytes.len() >= 2 && sub_bytes[0].is_ascii_alphabetic() && sub_bytes[1] == b':');
    if sub_is_abs {
        return trimmed_sub.to_owned();
    }
    let root_bytes = root.as_bytes();
    let windows_style = root.contains('\\')
        || (root_bytes.len() >= 2 && root_bytes[0].is_ascii_alphabetic() && root_bytes[1] == b':');
    if windows_style {
        let base = root.trim_end_matches(['\\', '/']);
        let rel = trimmed_sub.trim_start_matches(['\\', '/']).replace('/', "\\");
        format!("{base}\\{rel}")
    } else {
        let base = root.trim_end_matches('/');
        let rel = trimmed_sub.trim_start_matches('/').replace('\\', "/");
        format!("{base}/{rel}")
    }
}

async fn fetch_json(tools: &Tools, remote_server: Option<&str>, path: &str) -> Result<FetchResult, String> {
    match remote_server {
        None => {
            let (status, value) = tools.route(Method::GET, path, None).await;
            Ok(FetchResult::Response(status, value))
        }
        Some(server) => match tokio::time::timeout(
            REMOTE_FS_TIMEOUT,
            tools.st.peers.call_status(server, reqwest::Method::GET, path, None),
        )
        .await
        {
            Ok(Ok((status, val))) => Ok(FetchResult::Response(status, val.unwrap_or(Value::Null))),
            Ok(Err(error)) if error.missing_route() => Ok(FetchResult::MissingRoute),
            Ok(Err(PeerError::Refused { status, detail })) => {
                Ok(FetchResult::Response(status, json!({"detail": detail})))
            }
            Ok(Err(e)) => Err(peer_failed(&e, server)),
            Err(_) => Err(format!("{server}: sem resposta em {} s", REMOTE_FS_TIMEOUT.as_secs())),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::join_destination_path;

    #[test]
    fn join_destination_path_handles_unix_windows_and_absolute_paths() {
        assert_eq!(join_destination_path("/srv/repos/app", ""), "/srv/repos/app");
        assert_eq!(join_destination_path("/srv/repos/app/", "src/main.rs"), "/srv/repos/app/src/main.rs");
        assert_eq!(join_destination_path("/srv/repos/app", "/etc/other"), "/etc/other");
        assert_eq!(join_destination_path(r"C:\work\app\", "src/lib.rs"), r"C:\work\app\src\lib.rs");
        assert_eq!(join_destination_path(r"C:\work\app", r"D:\other"), r"D:\other");
    }
}
