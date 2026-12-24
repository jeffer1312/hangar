//! Leitura remota somente-leitura para peers do dono (`/api/fs/read`, `/api/fs/list`, `/api/fs/status`).
//! Aplica limites de tamanho no destino (respeitando o teto de 1 MiB do `PeerClient`) e bloqueio estrito
//! só do que é segredo em si (`.env*`, `*.key`, `*.pem`, cofres, arquivos de credencial do Hangar e dos agentes).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use serde_json::{Map, Value, json};

use hangar_workspace::{WorkspaceError, file_error, git, real};

use crate::routes::AppState;

pub(crate) const DEFAULT_MAX_LINES: usize = 400;
pub(crate) const HARD_MAX_LINES: usize = 2000;
pub(crate) const DEFAULT_MAX_BYTES: usize = 64 * 1024;
pub(crate) const HARD_MAX_BYTES: usize = 160 * 1024;
/// Teto do texto após escape JSON para que o envelope inteiro fique sempre bem abaixo de 1 MiB (`PeerClient::MAX_BODY`).
const HARD_MAX_JSON_TEXT_BYTES: usize = 256 * 1024;
/// Limite de leitura antes de `start_line` para evitar varrer arquivos gigantes (ex.: logs de centenas de MB).
const MAX_PRE_SCAN_BYTES: u64 = 16 * 1024 * 1024;
const BINARY_PROBE_BYTES: usize = 8192;

pub(crate) const DEFAULT_MAX_ENTRIES: usize = 200;
pub(crate) const HARD_MAX_ENTRIES: usize = 500;
const GLOB_MAX_DEPTH: usize = 12;
const GLOB_MAX_VISITED: usize = 20_000;
const GLOB_MAX_PATTERN_LEN: usize = 256;

pub(crate) const DEFAULT_MAX_FILES: usize = 200;
pub(crate) const HARD_MAX_FILES: usize = 500;
const MAX_BRANCHES_PER_KIND: usize = 100;
const MAX_PORTS: usize = 200;
const MAX_SERVICES: usize = 200;
/// Tetos de bytes serializados em JSON para manter `/api/fs/list` e `/api/fs/status` sempre bem abaixo de 1 MiB.
const MAX_LIST_JSON_BYTES: usize = 512 * 1024;
const MAX_STATUS_JSON_BYTES: usize = 512 * 1024;
const MAX_GIT_FILES_JSON_BYTES: usize = 200 * 1024;
const MAX_BRANCHES_JSON_BYTES: usize = 64 * 1024;
const MAX_PORTS_JSON_BYTES: usize = 128 * 1024;
const MAX_SERVICES_JSON_BYTES: usize = 128 * 1024;

/// Pastas pesadas puladas em buscas recursivas com `glob`, exceto quando citadas no padrão.
const DEFAULT_SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    ".next",
    "dist",
    "__pycache__",
    ".venv",
    "venv",
    ".cache",
    ".rustup",
    ".npm",
];

/// Cofres de credencial do sistema e da nuvem que nunca podem ser lidos nem varridos remotamente.
const SENSITIVE_DIRS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".gpg",
    ".aws",
    ".azure",
    ".gcloud",
    ".kube",
    ".docker",
    ".password-store",
    ".pki",
    "keyrings",
    "keychains",
    ".cliproxyapi",
    ".mozilla",
    ".thunderbird",
];

/// Prefixos de pastas que só guardam configuração e login (`.hangar-*`, `.aider*`, `.vault*`).
const SENSITIVE_DIR_PREFIXES: &[&str] = &[".hangar-", ".aider", ".vault"];

/// Pastas de agente: a configuração delas leva chave e o token do dono; só as conversas se leem.
const AGENT_DIRS: &[&str] = &[
    ".claude",
    ".codex",
    ".antigravity",
    ".gemini",
    ".pi",
    ".omp",
    ".kimi",
    ".kimi-code",
    ".cursor",
    ".opencode",
];
const AGENT_DIR_PREFIXES: &[&str] = &[".claude-", ".codex-", ".antigravity-"];
const AGENT_CONVERSATION_DIRS: &[&str] = &["projects", "sessions"];

/// O que se lê dentro de `~/.hangar`: o resto guarda chaves (sonho, Connect, Jev, logins).
const HANGAR_READABLE_DIRS: &[&str] = &["worktrees", "logs", "session-specs"];

/// Subpastas sensíveis dentro de `.config/`.
const SENSITIVE_CONFIG_SUBDIRS: &[&str] = &[
    "gh",
    "gcloud",
    "helm",
    "op",
    "1password",
    "bitwarden",
    "bitwarden cli",
    "cliproxy",
    "cliproxyapi",
    "hangar",
    "claude",
    "codex",
    "antigravity",
    "kimi",
    "pi",
    "omp",
    "opencode",
    "sops",
    "age",
    "google-chrome",
    "chromium",
    "bravesoftware",
    "microsoft-edge",
    "slack",
    "discord",
];

/// Extensões de chave privada / keystore / segredos.
const SENSITIVE_EXTENSIONS: &[&str] = &[
    "key",
    "pem",
    "p12",
    "pfx",
    "jks",
    "keystore",
    "kdbx",
    "ppk",
    "gpg",
    "age",
    "sec",
    "env",
    "p8",
];

/// Extensões de dados/config para arquivos chamados `vault.<ext>`.
const VAULT_DATA_EXTENSIONS: &[&str] = &[
    "json",
    "db",
    "sqlite",
    "sqlite3",
    "enc",
    "bin",
    "dat",
    "bak",
    "txt",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "key",
    "pem",
    "age",
    "gpg",
    "pass",
    "secret",
    "token",
    "store",
];

/// Nomes exatos de arquivos que guardam senha, token ou chave (do Hangar, dos agentes e de terceiros).
const SENSITIVE_FILENAMES: &[&str] = &[
    ".env",
    ".envrc",
    ".netrc",
    "_netrc",
    ".npmrc",
    ".pypirc",
    ".pgpass",
    ".my.cnf",
    ".htpasswd",
    ".git-credentials",
    ".dockerconfigjson",
    "credentials",
    "credentials.json",
    ".credentials.json",
    "secrets.json",
    "secrets.yaml",
    "secrets.yml",
    "secrets.toml",
    "secrets.env",
    "secret.json",
    "auth.json",
    "tokens.json",
    "token.json",
    "peers.json",
    "shares.json",
    "guests.json",
    "external_pairs.json",
    "runtime-config.json",
    "connect-credentials.json",
    "credentials.toml",
    "sync-vault.json",
    "guest-accounts.json",
    "engines.json",
    "oauth_creds.json",
    "whatsapp.db",
    "integrations.json",
    "webhooks.json",
    "control.key",
    "vault",
    "shadow",
    "gshadow",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
];

/// A máquina é do dono: a home inteira se lê, menos o que guarda segredo. Do Hangar e dos agentes entram
/// só diário, fichas de sessão, worktrees e conversas; a configuração deles leva chaves e o token do dono.
#[derive(Clone, Debug)]
pub(crate) struct SensitiveGuard {
    protected_dirs: Vec<PathBuf>,
}

impl SensitiveGuard {
    pub(crate) fn from_state(st: &AppState) -> Self {
        Self {
            protected_dirs: vec![
                real(&st.hangar_dir.join("vault")),
                real(&st.accounts.env.home.join("vault")),
            ],
        }
    }

    #[cfg(test)]
    fn for_test(hangar_dir: &Path) -> Self {
        Self { protected_dirs: vec![real(&hangar_dir.join("vault"))] }
    }

    /// Retorna `true` se o caminho (ou qualquer componente dele) é sensível e nunca deve ser exposto.
    pub(crate) fn is_sensitive(&self, path: &Path) -> bool {
        if self.protected_dirs.iter().any(|protected| path.starts_with(protected)) {
            return true;
        }

        let components: Vec<String> = path
            .components()
            .filter_map(|c| match c {
                Component::Normal(os) => Some(normalize_component(os)),
                _ => None,
            })
            .collect();

        let Some(last) = components.last() else {
            return false;
        };

        for (idx, comp) in components.iter().enumerate() {
            if is_git_component(comp) {
                return true;
            }
            if comp == ".hangar" {
                if components.get(idx + 1).is_some_and(|next| HANGAR_READABLE_DIRS.contains(&next.as_str())) {
                    continue;
                }
                return true;
            }
            if is_agent_dir_name(comp) {
                // Conversas ficam logo abaixo da pasta (`.claude/projects`) ou de `agent/` (`.pi/agent/sessions`).
                let below = match components.get(idx + 1).map(String::as_str) {
                    Some("agent") => components.get(idx + 2),
                    _ => components.get(idx + 1),
                };
                if below.is_some_and(|c| AGENT_CONVERSATION_DIRS.contains(&c.as_str())) {
                    continue;
                }
                return true;
            }
            if comp == ".config"
                && components
                    .get(idx + 1)
                    .is_some_and(|next| is_sensitive_config_subdir(next))
            {
                return true;
            }
            // `service.json` traz a senha do serviço; `auth.json`, os logins dos provedores.
            if comp == ".local"
                && matches!(components.get(idx + 1).map(String::as_str), Some("state" | "share"))
                && components.get(idx + 2).is_some_and(|next| next == "opencode")
            {
                return true;
            }
            if is_sensitive_dir_name(comp) {
                return true;
            }
        }

        is_sensitive_filename(last)
    }
}

struct ResolvedTarget {
    root: PathBuf,
    target: PathBuf,
    relative: String,
}

/// Despacha `/api/fs/read`, `/api/fs/list` e `/api/fs/status` (somente dono, já validado pelo porteiro).
pub(crate) async fn handle(
    st: &Arc<AppState>,
    tail: &str,
    params: &HashMap<String, String>,
) -> hangar_workspace::Result<Value> {
    match tail {
        "/api/fs/read" => read_file_route(st, params).await,
        "/api/fs/list" => list_dir_route(st, params).await,
        "/api/fs/status" => status_route(st, params).await,
        _ => Err(hangar_workspace::error(404, "rota de leitura remota inexistente")),
    }
}

async fn read_file_route(
    st: &Arc<AppState>,
    params: &HashMap<String, String>,
) -> hangar_workspace::Result<Value> {
    let raw_path = params
        .get("path")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| file_error(400, "erro_arq_caminho_invalido", "caminho ausente"))?
        .to_owned();
    let raw_root = params
        .get("root")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned);
    let start_line = parse_usize(params.get("start_line"), 1)?.max(1);
    let max_lines = parse_usize(params.get("max_lines"), DEFAULT_MAX_LINES)?.clamp(1, HARD_MAX_LINES);
    let max_bytes = parse_usize(params.get("max_bytes"), DEFAULT_MAX_BYTES)?.clamp(1, HARD_MAX_BYTES);

    let permit = st
        .workspace_read_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| hangar_workspace::busy())?;
    let st = st.clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let roots = allowed_roots(&st)?;
        let guard = SensitiveGuard::from_state(&st);
        let resolved = resolve_target(&st, &roots, &guard, raw_root.as_deref(), &raw_path)?;
        read_bounded_file(&resolved, start_line, max_lines, max_bytes)
    })
    .await
    .map_err(|_| hangar_workspace::unavailable("pânico na leitura"))?
}

async fn list_dir_route(
    st: &Arc<AppState>,
    params: &HashMap<String, String>,
) -> hangar_workspace::Result<Value> {
    let raw_root = params
        .get("root")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned);
    let raw_path = params
        .get("path")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned);
    let glob = params
        .get("glob")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(ref pat) = glob
        && (pat.contains('\0') || pat.len() > GLOB_MAX_PATTERN_LEN)
    {
        return Err(file_error(400, "erro_arq_caminho_invalido", "padrão glob inválido"));
    }
    let max_entries = parse_usize(params.get("max_entries"), DEFAULT_MAX_ENTRIES)?.clamp(1, HARD_MAX_ENTRIES);
    let include_hidden = parse_bool(params.get("include_hidden"), false)?;

    let permit = st
        .workspace_read_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| hangar_workspace::busy())?;
    let st = st.clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let roots = allowed_roots(&st)?;
        let guard = SensitiveGuard::from_state(&st);
        if raw_root.is_none() && raw_path.is_none() {
            return Ok(list_roots_response(&roots, &guard, max_entries));
        }
        let target_arg = raw_path.as_deref().unwrap_or("");
        let resolved = resolve_target(&st, &roots, &guard, raw_root.as_deref(), target_arg)?;
        if !resolved.target.is_dir() {
            return Err(file_error(400, "erro_arq_nao_e_pasta", "não é uma pasta"));
        }
        match glob.as_deref() {
            Some(pattern) => glob_dir(&resolved, &guard, pattern, max_entries, include_hidden),
            None => list_dir(&resolved, &guard, max_entries, include_hidden),
        }
    })
    .await
    .map_err(|_| hangar_workspace::unavailable("pânico na leitura"))?
}

async fn status_route(
    st: &Arc<AppState>,
    params: &HashMap<String, String>,
) -> hangar_workspace::Result<Value> {
    let raw_root = params
        .get("root")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned);
    let raw_path = params
        .get("path")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned);
    let include_ports = parse_bool(params.get("include_ports"), true)?;
    let max_files = parse_usize(params.get("max_files"), DEFAULT_MAX_FILES)?.clamp(1, HARD_MAX_FILES);

    let session_ports = if include_ports {
        collect_session_ports(st).await
    } else {
        Vec::new()
    };

    let permit = st
        .workspace_read_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| hangar_workspace::busy())?;
    let st = st.clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut out = Map::new();
        let mut used_bytes: usize = 256;
        let sid = st.current_server_id();
        if !sid.is_empty() {
            used_bytes += sid.len() + 16;
            out.insert("server_id".into(), json!(sid));
        }
        out.insert("os".into(), json!(std::env::consts::OS));

        if raw_root.is_some() || raw_path.is_some() {
            let roots = allowed_roots(&st)?;
            let guard = SensitiveGuard::from_state(&st);
            let target_arg = raw_path.as_deref().unwrap_or("");
            let resolved = resolve_target(&st, &roots, &guard, raw_root.as_deref(), target_arg)?;
            if !resolved.target.is_dir() {
                return Err(file_error(400, "erro_arq_nao_e_pasta", "não é uma pasta"));
            }
            let path_val = json!(resolved.target.to_string_lossy());
            let root_val = json!(resolved.root.to_string_lossy());
            used_bytes += json_size(&path_val) + json_size(&root_val) + 24;
            out.insert("path".into(), path_val);
            out.insert("root".into(), root_val);
            let git_info = inspect_git(&resolved.target, &resolved.root, &guard, max_files)?;
            used_bytes += json_size(&git_info) + 16;
            out.insert("git".into(), git_info);
        }

        if include_ports {
            let ports_budget = MAX_STATUS_JSON_BYTES
                .saturating_sub(used_bytes)
                .min(MAX_PORTS_JSON_BYTES);
            let (ports, ports_truncated, ports_error) =
                collect_listening_ports(&session_ports, ports_budget);
            let ports_val = Value::Array(ports);
            used_bytes += json_size(&ports_val) + 16;
            out.insert("ports".into(), ports_val);
            if ports_truncated {
                out.insert("ports_truncated".into(), json!(true));
            }
            if let Some(err) = ports_error {
                used_bytes += err.len() + 24;
                out.insert("ports_error".into(), json!(err));
            }
            let services_budget = MAX_STATUS_JSON_BYTES
                .saturating_sub(used_bytes)
                .min(MAX_SERVICES_JSON_BYTES);
            let all_services = hangar_placement::profile::load_services(&st.accounts.env.home);
            let (services, services_truncated) = cap_json_items(
                all_services
                    .into_iter()
                    .filter_map(|svc| serde_json::to_value(svc).ok()),
                MAX_SERVICES,
                services_budget,
            );
            out.insert("services".into(), Value::Array(services));
            if services_truncated {
                out.insert("services_truncated".into(), json!(true));
            }
        }

        Ok(Value::Object(out))
    })
    .await
    .map_err(|_| hangar_workspace::unavailable("pânico na leitura"))?
}

fn inspect_git(
    target: &Path,
    authorized_root: &Path,
    guard: &SensitiveGuard,
    max_files: usize,
) -> hangar_workspace::Result<Value> {
    let top_out = git::command(target, &["rev-parse", "--show-toplevel"])?;
    if top_out.code != 0 {
        if top_out.stderr.contains("not a git repository") {
            return Ok(json!({ "repo": false }));
        }
        return git::folder_status(target);
    }
    let top_raw = PathBuf::from(top_out.stdout.trim());
    let top_real = real(&top_raw);
    if !top_real.starts_with(authorized_root) {
        return Err(file_error(
            403,
            "erro_arq_fora_da_raiz",
            "repositório git fora da raiz autorizada",
        ));
    }
    if guard.is_sensitive(&top_raw) || guard.is_sensitive(&top_real) {
        return Err(sensitive_error());
    }

    let mut status = git::folder_status(target)?;
    if status["repo"] != true {
        return Ok(status);
    }
    if let Ok(branches) = git::branches(target) {
        let half_budget = MAX_BRANCHES_JSON_BYTES / 2;
        let (local, local_truncated) = cap_json_items(
            branches["branches"].as_array().cloned().unwrap_or_default(),
            MAX_BRANCHES_PER_KIND,
            half_budget,
        );
        let (remote, remote_truncated) = cap_json_items(
            branches["remotes"].as_array().cloned().unwrap_or_default(),
            MAX_BRANCHES_PER_KIND,
            half_budget,
        );
        let mut br = Map::from_iter([
            ("local".into(), Value::Array(local)),
            ("remote".into(), Value::Array(remote)),
        ]);
        if local_truncated || remote_truncated {
            br.insert("truncated".into(), json!(true));
        }
        status["branches"] = Value::Object(br);
    }
    if let Ok(Value::Array(changed)) = git::changed(target) {
        let mut sensitive_files_filtered: usize = 0;
        let mut filtered = Vec::new();
        for item in changed {
            let Some(rel_path) = item["path"].as_str() else {
                continue;
            };
            let logical_full = top_real.join(rel_path);
            let physical_full = real(&logical_full);
            if has_git_component(&logical_full) || has_git_component(&physical_full) {
                continue;
            }
            if !physical_full.starts_with(&top_real) || !physical_full.starts_with(authorized_root) {
                continue;
            }
            if guard.is_sensitive(&logical_full) || guard.is_sensitive(&physical_full) {
                sensitive_files_filtered += 1;
                continue;
            }
            filtered.push(item);
        }
        let (files, files_truncated) =
            cap_json_items(filtered, max_files, MAX_GIT_FILES_JSON_BYTES);
        status["files"] = Value::Array(files);
        status["files_truncated"] = json!(files_truncated);
        if sensitive_files_filtered > 0 {
            status["sensitive_files_filtered"] = json!(sensitive_files_filtered);
        }
    }
    Ok(status)
}

#[derive(Clone)]
struct SessionPortInfo {
    port: u16,
    session: String,
    pid: u32,
    process: String,
}

async fn collect_session_ports(st: &Arc<AppState>) -> Vec<SessionPortInfo> {
    let Ok(rows) = st.list.discover(None).await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in rows.iter() {
        for p in &row.ports {
            out.push(SessionPortInfo {
                port: p.port,
                session: row.name.clone(),
                pid: p.pid,
                process: p.process.clone(),
            });
        }
    }
    out
}

fn format_fallback_ports(
    session_ports: &[SessionPortInfo],
    max_ports: usize,
    max_bytes: usize,
) -> (Vec<Value>, bool) {
    let mut sorted = session_ports.to_vec();
    sorted.sort_by(|a, b| {
        (a.port, a.pid, a.session.as_str()).cmp(&(b.port, b.pid, b.session.as_str()))
    });
    sorted.dedup_by(|a, b| a.port == b.port && a.pid == b.pid && a.session == b.session);
    cap_json_items(
        sorted.into_iter().map(|info| {
            json!({
                "port": info.port,
                "pid": info.pid,
                "process": info.process,
                "session": info.session,
            })
        }),
        max_ports,
        max_bytes,
    )
}

fn lookup_session_by_port_pid<'a>(
    by_port_pid: &'a HashMap<(u16, u32), &'a str>,
    port: u16,
    live_pid: Option<u32>,
) -> Option<&'a str> {
    let pid = live_pid.filter(|&p| p != 0)?;
    by_port_pid.get(&(port, pid)).copied()
}

fn collect_listening_ports(
    session_ports: &[SessionPortInfo],
    max_bytes: usize,
) -> (Vec<Value>, bool, Option<String>) {
    let scan = match hangar_session_ports::scan(&[]) {
        Ok(s) => s,
        Err(e) => {
            let (fallback, truncated) = format_fallback_ports(session_ports, MAX_PORTS, max_bytes);
            return (
                fallback,
                truncated,
                Some(format!("varredura de portas indisponível: {}", e.kind())),
            );
        }
    };

    let mut by_port_pid: HashMap<(u16, u32), &str> = HashMap::new();
    for info in session_ports {
        if info.pid != 0 {
            by_port_pid
                .entry((info.port, info.pid))
                .or_insert(info.session.as_str());
        }
    }

    let inodes: HashSet<u64> = scan.outside.iter().filter_map(|o| o.inode).collect();
    let holder_pids = if inodes.is_empty() {
        HashMap::new()
    } else {
        hangar_session_ports::holders(&inodes, hangar_session_ports::owners::FD_BUDGET)
    };
    let mut proc_names: HashMap<u32, String> = HashMap::new();
    for &pid in holder_pids.values() {
        proc_names
            .entry(pid)
            .or_insert_with(|| hangar_session_ports::process_info(pid).process);
    }

    // Deduplica por (porta, endereço) atribuindo sessão apenas quando o PID vivo coincide.
    let mut dedup: BTreeMap<(u16, String), Value> = BTreeMap::new();
    for listener in &scan.listeners {
        let key = (listener.port, listener.addr.to_string());
        let mut entry = Map::from_iter([
            ("port".into(), json!(listener.port)),
            ("addr".into(), json!(listener.addr.to_string())),
            ("pid".into(), json!(listener.pid)),
        ]);
        if !listener.process.is_empty() {
            entry.insert("process".into(), json!(listener.process));
        }
        if let Some(session) =
            lookup_session_by_port_pid(&by_port_pid, listener.port, Some(listener.pid))
        {
            entry.insert("session".into(), json!(session));
        }
        dedup.entry(key).or_insert(Value::Object(entry));
    }
    for outside in &scan.outside {
        let key = (outside.port, outside.addr.to_string());
        let mut entry = Map::from_iter([
            ("port".into(), json!(outside.port)),
            ("addr".into(), json!(outside.addr.to_string())),
        ]);
        let live_pid = outside
            .inode
            .and_then(|inode| holder_pids.get(&inode).copied());
        if let Some(pid) = live_pid {
            entry.insert("pid".into(), json!(pid));
            if let Some(name) = proc_names.get(&pid).filter(|n| !n.is_empty()) {
                entry.insert("process".into(), json!(name));
            }
            if let Some(session) = lookup_session_by_port_pid(&by_port_pid, outside.port, Some(pid))
            {
                entry.insert("session".into(), json!(session));
            }
        }
        dedup.entry(key).or_insert(Value::Object(entry));
    }

    let (ports, truncated) = cap_json_items(dedup.into_values(), MAX_PORTS, max_bytes);
    (ports, truncated, None)
}

fn allowed_roots(st: &AppState) -> hangar_workspace::Result<Vec<PathBuf>> {
    let mut roots: Vec<PathBuf> = crate::worktree_context::roots(st)
        .map_err(|why| hangar_workspace::unavailable(format!("raízes indisponíveis: {why}")))?
        .into_iter()
        .map(|r| real(Path::new(&r)))
        .collect();

    let push_if_dir = |roots: &mut Vec<PathBuf>, p: PathBuf| {
        let r = real(&p);
        if r.is_dir() && !roots.contains(&r) {
            roots.push(r);
        }
    };

    // Inclui `clone_dir` configurado para esta máquina e pastas de serviços de `projects.json`.
    let sid = st.current_server_id();
    if let Ok(cfg) = hangar_placement::store::load(&st.accounts.env.home)
        && let Some(dir) = cfg.clone_dirs.get(&sid)
    {
        push_if_dir(&mut roots, crate::worktree_context::expanded(dir, &st.accounts.env));
    }
    for svc in hangar_placement::profile::load_services(&st.accounts.env.home) {
        if !svc.cwd.trim().is_empty() {
            push_if_dir(&mut roots, crate::worktree_context::expanded(&svc.cwd, &st.accounts.env));
        }
    }
    let worktrees = st.hangar_dir.join("worktrees");
    if worktrees.is_dir() {
        push_if_dir(&mut roots, worktrees);
    }

    // Por último: as raízes de projeto, mais específicas, continuam valendo como raiz do caminho.
    push_if_dir(&mut roots, st.accounts.env.home.clone());
    Ok(roots)
}

fn resolve_target(
    st: &AppState,
    roots: &[PathBuf],
    guard: &SensitiveGuard,
    raw_root: Option<&str>,
    raw_path: &str,
) -> hangar_workspace::Result<ResolvedTarget> {
    if raw_path.contains('\0') || raw_root.is_some_and(|r| r.contains('\0')) {
        return Err(file_error(400, "erro_arq_caminho_invalido", "caminho inválido"));
    }
    validate_windows_path(raw_path)?;
    if let Some(root) = raw_root {
        validate_windows_path(root)?;
    }

    let (matched_root, logical_candidate) = if let Some(root_str) = raw_root {
        let expanded_root = crate::worktree_context::expanded(root_str.trim(), &st.accounts.env);
        if !expanded_root.is_absolute() {
            return Err(file_error(400, "erro_arq_caminho_invalido", "raiz deve ser absoluta"));
        }
        let real_root = real(&expanded_root);
        let authorized_root = find_containing_root(roots, &real_root)
            .ok_or_else(|| file_error(403, "erro_arq_fora_da_raiz", "raiz não autorizada"))?;
        if guard.is_sensitive(&expanded_root) || guard.is_sensitive(&real_root) {
            return Err(sensitive_error());
        }
        let trimmed_path = raw_path.trim();
        let candidate = if trimmed_path.is_empty() {
            real_root.clone()
        } else {
            let expanded = crate::worktree_context::expanded(trimmed_path, &st.accounts.env);
            if expanded.is_absolute() {
                expanded
            } else {
                if trimmed_path.starts_with('-') {
                    return Err(file_error(400, "erro_arq_caminho_invalido", "caminho inválido"));
                }
                real_root.join(trimmed_path)
            }
        };
        let _ = authorized_root;
        (real_root, candidate)
    } else {
        let trimmed = raw_path.trim();
        let expanded = crate::worktree_context::expanded(trimmed, &st.accounts.env);
        if !expanded.is_absolute() {
            return Err(file_error(
                400,
                "erro_arq_caminho_invalido",
                "informe caminho absoluto, com `~`, nome de repositório conhecido ou `root`",
            ));
        }
        if guard.is_sensitive(&expanded) {
            return Err(sensitive_error());
        }
        let pre_real = real(&expanded);
        let authorized_root = find_containing_root(roots, &pre_real)
            .ok_or_else(|| file_error(403, "erro_arq_fora_da_raiz", "caminho fora das raízes autorizadas"))?;
        (authorized_root.clone(), expanded)
    };

    if has_git_component(&logical_candidate) {
        return Err(file_error(403, "erro_arq_area_do_git", "área interna do git"));
    }
    if guard.is_sensitive(&logical_candidate) {
        return Err(sensitive_error());
    }

    let real_target = real(&logical_candidate);
    if !real_target.starts_with(&matched_root) {
        return Err(file_error(400, "erro_arq_fora_da_raiz", "caminho sai da raiz autorizada"));
    }
    if has_git_component(&real_target) {
        return Err(file_error(403, "erro_arq_area_do_git", "área interna do git"));
    }
    if guard.is_sensitive(&real_target) {
        return Err(sensitive_error());
    }
    if !real_target.exists() {
        return Err(file_error(404, "erro_arq_inexistente", "caminho não existe"));
    }

    let relative = real_target
        .strip_prefix(&matched_root)
        .ok()
        .map(normalize_rel_path)
        .unwrap_or_default();
    Ok(ResolvedTarget { root: matched_root, target: real_target, relative })
}

fn open_regular_nofollow(path: &Path) -> hangar_workspace::Result<(File, std::fs::Metadata)> {
    #[cfg(windows)]
    if path.is_dir() {
        return Err(file_error(400, "erro_arq_e_pasta", "isso é uma pasta"));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(path).map_err(|e| {
        #[cfg(unix)]
        if e.raw_os_error() == Some(libc::ELOOP) {
            return file_error(400, "erro_arq_fora_da_raiz", "symlink não permitido na leitura");
        }
        io_read_error(e)
    })?;
    let meta = file.metadata().map_err(io_read_error)?;
    if meta.is_dir() {
        return Err(file_error(400, "erro_arq_e_pasta", "isso é uma pasta"));
    }
    if !meta.is_file() {
        return Err(file_error(400, "erro_arq_nao_e_arquivo", "não é um arquivo comum"));
    }
    Ok((file, meta))
}

fn read_bounded_file(
    resolved: &ResolvedTarget,
    start_line: usize,
    max_lines: usize,
    max_bytes: usize,
) -> hangar_workspace::Result<Value> {
    let (file, meta) = open_regular_nofollow(&resolved.target)?;
    let size = meta.len();

    // Um único descritor para sonda inicial de binário (8 KiB) e leitura em fluxo limitado.
    let mut reader = BufReader::with_capacity(BINARY_PROBE_BYTES, file);
    {
        let probe = reader.fill_buf().map_err(io_read_error)?;
        if probe.contains(&0) {
            return Err(file_error(415, "erro_arq_binario", "arquivo binário"));
        }
    }

    // Fase 1: avança até `start_line` sem alocar linhas completas, respeitando `MAX_PRE_SCAN_BYTES`.
    let mut skipped_lines: usize = 0;
    let mut scanned_before_start: u64 = 0;
    let mut reached_eof = false;
    while skipped_lines + 1 < start_line {
        let chunk = reader.fill_buf().map_err(io_read_error)?;
        if chunk.is_empty() {
            reached_eof = true;
            break;
        }
        if chunk.contains(&0) {
            return Err(file_error(415, "erro_arq_binario", "arquivo binário"));
        }
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            scanned_before_start = scanned_before_start.saturating_add(take as u64);
            if scanned_before_start > MAX_PRE_SCAN_BYTES {
                return Err(file_error(
                    413,
                    "erro_arq_grande_demais",
                    "start_line está além do limite de varredura do arquivo",
                ));
            }
            reader.consume(take);
            skipped_lines += 1;
        } else {
            let take = chunk.len();
            scanned_before_start = scanned_before_start.saturating_add(take as u64);
            if scanned_before_start > MAX_PRE_SCAN_BYTES {
                return Err(file_error(
                    413,
                    "erro_arq_grande_demais",
                    "start_line está além do limite de varredura do arquivo",
                ));
            }
            reader.consume(take);
        }
    }

    // Fase 2: lê linhas limitando cada acumulação a `max_bytes + 4` para impedir OOM em linhas gigantes.
    let line_cap = max_bytes
        .saturating_add(4)
        .min(HARD_MAX_JSON_TEXT_BYTES.saturating_add(4));
    let mut line_buf = Vec::new();
    let mut current_line: usize = skipped_lines;
    let mut text = String::new();
    let mut raw_collected: usize = 0;
    let mut escaped_collected: usize = 0;
    let mut lines_collected: usize = 0;
    let mut end_line: usize = start_line.saturating_sub(1);
    let mut truncated = false;

    while !reached_eof {
        if lines_collected >= max_lines {
            let more = !reader.fill_buf().map_err(io_read_error)?.is_empty();
            if more {
                truncated = true;
            } else {
                reached_eof = true;
            }
            break;
        }

        line_buf.clear();
        let mut line_overflowed = false;
        let mut saw_newline = false;
        loop {
            let chunk = reader.fill_buf().map_err(io_read_error)?;
            if chunk.is_empty() {
                if line_buf.is_empty() {
                    reached_eof = true;
                }
                break;
            }
            if chunk.contains(&0) {
                return Err(file_error(415, "erro_arq_binario", "arquivo binário"));
            }
            if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
                let take = pos + 1;
                let room = line_cap.saturating_sub(line_buf.len());
                if take <= room {
                    line_buf.extend_from_slice(&chunk[..take]);
                } else {
                    line_buf.extend_from_slice(&chunk[..room]);
                    line_overflowed = true;
                }
                reader.consume(take);
                saw_newline = true;
                break;
            } else {
                let take = chunk.len();
                let room = line_cap.saturating_sub(line_buf.len());
                if take <= room {
                    line_buf.extend_from_slice(chunk);
                    reader.consume(take);
                } else {
                    line_buf.extend_from_slice(&chunk[..room]);
                    line_overflowed = true;
                    break;
                }
            }
        }

        if reached_eof {
            break;
        }

        current_line += 1;
        let line_str = String::from_utf8_lossy(&line_buf);
        let line_escaped = json_escaped_len(&line_str);
        let fits_raw = !line_overflowed && raw_collected.saturating_add(line_str.len()) <= max_bytes;
        let fits_escaped = !line_overflowed
            && escaped_collected.saturating_add(line_escaped) <= HARD_MAX_JSON_TEXT_BYTES;

        if fits_raw && fits_escaped {
            text.push_str(&line_str);
            raw_collected += line_str.len();
            escaped_collected += line_escaped;
            lines_collected += 1;
            end_line = current_line;
            if !saw_newline {
                reached_eof = true;
                break;
            }
        } else if lines_collected == 0 {
            // Primeira linha sozinha excede o teto: recorta em fronteira UTF-8 ou devolve 422 se não couber nem 1 caractere.
            let clipped = clip_str_by_budget(&line_str, max_bytes, HARD_MAX_JSON_TEXT_BYTES);
            if clipped.is_empty() {
                return Err(file_error(
                    422,
                    "erro_arq_grande_demais",
                    "max_bytes pequeno demais para o primeiro caractere da linha",
                ));
            }
            text.push_str(clipped);
            lines_collected = 1;
            end_line = current_line;
            truncated = true;
            break;
        } else {
            truncated = true;
            break;
        }
    }

    let next_line = if !reached_eof && truncated {
        Some(end_line.saturating_add(1))
    } else {
        None
    };

    Ok(json!({
        "path": resolved.target.to_string_lossy(),
        "root": resolved.root.to_string_lossy(),
        "relative": resolved.relative,
        "text": text,
        "size": size,
        "start_line": start_line,
        "end_line": if lines_collected == 0 { start_line.saturating_sub(1) } else { end_line },
        "lines": lines_collected,
        "truncated": truncated,
        "next_line": next_line,
    }))
}

fn list_roots_response(roots: &[PathBuf], guard: &SensitiveGuard, max_entries: usize) -> Value {
    list_roots_response_with_budget(roots, guard, max_entries, MAX_LIST_JSON_BYTES)
}

fn list_roots_response_with_budget(
    roots: &[PathBuf],
    guard: &SensitiveGuard,
    max_entries: usize,
    max_json_bytes: usize,
) -> Value {
    let mut visible_roots = Vec::new();
    let mut entries = Vec::new();
    let mut used_bytes: usize = 64;
    let mut truncated = false;

    for root in roots {
        if guard.is_sensitive(root) {
            continue;
        }
        let root_str = root.to_string_lossy().into_owned();
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| root_str.clone());
        let entry = json!({
            "name": name,
            "path": root_str,
            "relative": "",
            "is_dir": true,
            "is_git": root.join(".git").exists(),
        });
        let item_bytes = json_size(&entry) + json_size(&json!(&root_str)) + 4;
        if entries.len() >= max_entries || used_bytes.saturating_add(item_bytes) > max_json_bytes {
            truncated = true;
            break;
        }
        used_bytes = used_bytes.saturating_add(item_bytes);
        visible_roots.push(root_str);
        entries.push(entry);
    }
    json!({
        "roots": visible_roots,
        "entries": entries,
        "truncated": truncated,
    })
}

fn list_dir(
    resolved: &ResolvedTarget,
    guard: &SensitiveGuard,
    max_entries: usize,
    include_hidden: bool,
) -> hangar_workspace::Result<Value> {
    list_dir_with_budget(resolved, guard, max_entries, include_hidden, MAX_LIST_JSON_BYTES)
}

fn list_dir_with_budget(
    resolved: &ResolvedTarget,
    guard: &SensitiveGuard,
    max_entries: usize,
    include_hidden: bool,
    max_json_bytes: usize,
) -> hangar_workspace::Result<Value> {
    let mut raw = std::fs::read_dir(&resolved.target)
        .map_err(io_read_error)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(io_read_error)?;
    raw.sort_by_key(|e| {
        (
            !e.path().is_dir(),
            e.file_name().to_string_lossy().to_lowercase(),
        )
    });

    let mut entries = Vec::new();
    let mut truncated = false;
    let mut sensitive_filtered: usize = 0;
    let mut used_bytes: usize = resolved.target.to_string_lossy().len()
        + resolved.root.to_string_lossy().len()
        + resolved.relative.len()
        + 160;

    for entry in raw {
        let name = entry.file_name().to_string_lossy().into_owned();
        let entry_path = entry.path();
        let physical = real(&entry_path);

        if has_git_component(&entry_path) || has_git_component(&physical) {
            continue;
        }
        if !physical.starts_with(&resolved.root) {
            continue;
        }
        if guard.is_sensitive(&entry_path) || guard.is_sensitive(&physical) {
            sensitive_filtered += 1;
            continue;
        }
        if !include_hidden && name.starts_with('.') {
            continue;
        }
        if entries.len() >= max_entries {
            truncated = true;
            break;
        }
        let formatted = format_entry(&entry_path, &resolved.target, &name);
        let item_bytes = json_size(&formatted) + 2;
        if used_bytes.saturating_add(item_bytes) > max_json_bytes {
            truncated = true;
            break;
        }
        used_bytes = used_bytes.saturating_add(item_bytes);
        entries.push(formatted);
    }

    let mut out = json!({
        "path": resolved.target.to_string_lossy(),
        "root": resolved.root.to_string_lossy(),
        "relative": resolved.relative,
        "entries": entries,
        "truncated": truncated,
    });
    if sensitive_filtered > 0 {
        out["sensitive_filtered"] = json!(sensitive_filtered);
    }
    Ok(out)
}

fn glob_dir(
    resolved: &ResolvedTarget,
    guard: &SensitiveGuard,
    pattern: &str,
    max_entries: usize,
    include_hidden: bool,
) -> hangar_workspace::Result<Value> {
    glob_dir_with_limits(
        resolved,
        guard,
        pattern,
        max_entries,
        include_hidden,
        GLOB_MAX_DEPTH,
        GLOB_MAX_VISITED,
        MAX_LIST_JSON_BYTES,
    )
}

#[allow(clippy::too_many_arguments)]
fn glob_dir_with_limits(
    resolved: &ResolvedTarget,
    guard: &SensitiveGuard,
    pattern: &str,
    max_entries: usize,
    include_hidden: bool,
    max_depth: usize,
    max_visited: usize,
    max_json_bytes: usize,
) -> hangar_workspace::Result<Value> {
    let norm_pattern = pattern.replace('\\', "/");
    let norm_pattern = norm_pattern.trim_start_matches("./");
    let has_slash = norm_pattern.contains('/');
    let pattern_mentions_hidden = norm_pattern.split('/').any(|seg| seg.starts_with('.'));
    let allow_hidden = include_hidden || pattern_mentions_hidden;
    let skip_dirs: Vec<&str> = DEFAULT_SKIP_DIRS
        .iter()
        .copied()
        .filter(|dir| !norm_pattern.split('/').any(|seg| seg.eq_ignore_ascii_case(dir)))
        .collect();

    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((resolved.target.clone(), 0));

    let mut entries = Vec::new();
    let mut visited: usize = 0;
    let mut truncated = false;
    let mut scan_limited = false;
    let mut depth_limited = false;
    let mut read_errors: usize = 0;
    let mut sensitive_filtered: usize = 0;
    let mut used_bytes: usize = resolved.target.to_string_lossy().len()
        + resolved.root.to_string_lossy().len()
        + resolved.relative.len()
        + pattern.len()
        + 200;

    'walk: while let Some((dir, depth)) = queue.pop_front() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if depth == 0 => return Err(io_read_error(e)),
            Err(_) => {
                read_errors += 1;
                truncated = true;
                continue;
            }
        };
        let mut children = Vec::new();
        for item in rd {
            match item {
                Ok(entry) => children.push(entry),
                Err(_) => {
                    read_errors += 1;
                    truncated = true;
                }
            }
        }
        children.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());

        for child in children {
            visited += 1;
            if visited > max_visited {
                truncated = true;
                scan_limited = true;
                break 'walk;
            }
            let name = child.file_name().to_string_lossy().into_owned();
            let path = child.path();
            if has_git_component(&path) {
                continue;
            }
            let sym_meta = match child.file_type() {
                Ok(ft) => ft,
                Err(_) => {
                    read_errors += 1;
                    truncated = true;
                    continue;
                }
            };
            let is_symlink = sym_meta.is_symlink();
            let physical = real(&path);
            if !physical.starts_with(&resolved.root) || has_git_component(&physical) {
                continue;
            }
            if guard.is_sensitive(&path) || guard.is_sensitive(&physical) {
                sensitive_filtered += 1;
                continue;
            }
            if !allow_hidden && name.starts_with('.') {
                continue;
            }

            let is_dir = sym_meta.is_dir();
            let rel = path
                .strip_prefix(&resolved.target)
                .ok()
                .map(normalize_rel_path)
                .unwrap_or_else(|| name.clone());

            let matched = if has_slash {
                glob_match(norm_pattern, &rel)
            } else {
                glob_match(norm_pattern, &name) || glob_match(norm_pattern, &rel)
            };

            if matched {
                if entries.len() >= max_entries {
                    truncated = true;
                    break 'walk;
                }
                let formatted = format_entry(&path, &resolved.target, &name);
                let item_bytes = json_size(&formatted) + 2;
                if used_bytes.saturating_add(item_bytes) > max_json_bytes {
                    truncated = true;
                    break 'walk;
                }
                used_bytes = used_bytes.saturating_add(item_bytes);
                entries.push(formatted);
            }

            if is_dir && !is_symlink {
                let lower = name.to_lowercase();
                if !skip_dirs.iter().any(|s| *s == lower) {
                    if depth < max_depth {
                        queue.push_back((path, depth + 1));
                    } else {
                        truncated = true;
                        depth_limited = true;
                    }
                }
            }
        }
    }

    let mut out = json!({
        "path": resolved.target.to_string_lossy(),
        "root": resolved.root.to_string_lossy(),
        "relative": resolved.relative,
        "glob": pattern,
        "entries": entries,
        "truncated": truncated,
    });
    if scan_limited {
        out["scan_limited"] = json!(true);
    }
    if depth_limited {
        out["depth_limited"] = json!(true);
    }
    if read_errors > 0 {
        out["partial"] = json!(true);
        out["read_errors"] = json!(read_errors);
    }
    if sensitive_filtered > 0 {
        out["sensitive_filtered"] = json!(sensitive_filtered);
    }
    Ok(out)
}

fn format_entry(path: &Path, base: &Path, name: &str) -> Value {
    let meta = std::fs::metadata(path).ok();
    let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
    let size = if is_dir { 0 } else { meta.as_ref().map_or(0, |m| m.len()) };
    let mtime = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let relative = path
        .strip_prefix(base)
        .ok()
        .map(normalize_rel_path)
        .unwrap_or_else(|| name.to_owned());
    let mut obj = Map::from_iter([
        ("name".into(), json!(name)),
        ("path".into(), json!(path.to_string_lossy())),
        ("relative".into(), json!(relative)),
        ("is_dir".into(), json!(is_dir)),
        ("size".into(), json!(size)),
    ]);
    if let Some(m) = mtime {
        obj.insert("mtime".into(), json!(m));
    }
    if is_dir {
        obj.insert("is_git".into(), json!(path.join(".git").exists()));
    }
    Value::Object(obj)
}

fn find_containing_root<'a>(roots: &'a [PathBuf], candidate: &Path) -> Option<&'a PathBuf> {
    roots
        .iter()
        .filter(|root| candidate.starts_with(root))
        .max_by_key(|root| root.as_os_str().len())
}

fn normalize_rel_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn normalize_component(os: &OsStr) -> String {
    os.to_string_lossy()
        .trim_end_matches(['.', ' '])
        .to_ascii_lowercase()
}

fn is_git_component(normalized: &str) -> bool {
    normalized == ".git"
}

fn has_git_component(path: &Path) -> bool {
    path.components().any(|c| match c {
        Component::Normal(os) => is_git_component(&normalize_component(os)),
        _ => false,
    })
}

fn is_sensitive_dir_name(normalized: &str) -> bool {
    SENSITIVE_DIRS.contains(&normalized)
        || SENSITIVE_DIR_PREFIXES.iter().any(|prefix| normalized.starts_with(prefix))
}

fn is_agent_dir_name(normalized: &str) -> bool {
    AGENT_DIRS.contains(&normalized) || AGENT_DIR_PREFIXES.iter().any(|prefix| normalized.starts_with(prefix))
}

fn is_sensitive_config_subdir(normalized: &str) -> bool {
    SENSITIVE_CONFIG_SUBDIRS
        .iter()
        .any(|sub| normalized == *sub || normalized.starts_with(&format!("{sub}-")))
}

fn is_sensitive_filename(normalized: &str) -> bool {
    if SENSITIVE_FILENAMES.contains(&normalized) {
        return true;
    }
    // Login e MCPs do Claude, inclusive as cópias de segurança (`.claude.json.backup`).
    if normalized.starts_with(".claude.json") {
        return true;
    }
    // `.env` e qualquer `.env.*` / `.env-*` / `.env_*`.
    if normalized.starts_with(".env") {
        return true;
    }
    // `.vault*` e `vault.<ext de dados/segredo>`.
    if normalized.starts_with(".vault") {
        return true;
    }
    if let Some(ext) = normalized.strip_prefix("vault.")
        && VAULT_DATA_EXTENSIONS.contains(&ext)
    {
        return true;
    }
    if normalized.contains("vault")
        && ["pass", "token", "secret", "key"]
            .iter()
            .any(|kw| normalized.contains(kw))
    {
        return true;
    }
    // Chaves SSH privadas (id_rsa, id_ed25519, id_ecdsa, id_dsa) e variantes sem `.pub`.
    if ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"]
        .iter()
        .any(|prefix| normalized.starts_with(prefix) && !normalized.ends_with(".pub"))
    {
        return true;
    }
    // `service-account*.json` / `service_account*.json`.
    if (normalized.starts_with("service-account") || normalized.starts_with("service_account"))
        && normalized.ends_with(".json")
    {
        return true;
    }
    // Extensões sensíveis (`*.key`, `*.pem`, `*.p12`, `*.pfx`, `*.env`, etc.).
    if let Some((_, ext)) = normalized.rsplit_once('.')
        && SENSITIVE_EXTENSIONS.contains(&ext)
    {
        return true;
    }
    false
}

fn sensitive_error() -> WorkspaceError {
    file_error(
        403,
        "erro_arq_sensivel",
        "acesso bloqueado: arquivo ou pasta sensível não pode ser lido remotamente",
    )
}

fn io_read_error(e: std::io::Error) -> WorkspaceError {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            file_error(403, "erro_arq_sem_permissao", "sem permissão de leitura")
        }
        std::io::ErrorKind::NotFound => file_error(404, "erro_arq_inexistente", "caminho não existe"),
        _ => file_error(500, "erro_arq_lista_falhou", "não deu para ler esse arquivo ou pasta"),
    }
}

fn validate_windows_path(raw: &str) -> hangar_workspace::Result<()> {
    if !cfg!(windows) {
        return Ok(());
    }
    for comp in Path::new(raw).components() {
        if let Component::Normal(os) = comp {
            let Some(name) = os.to_str() else {
                return Err(file_error(400, "erro_arq_caminho_invalido", "caminho inválido"));
            };
            let stem = name
                .split('.')
                .next()
                .unwrap_or(name)
                .trim_end_matches(' ')
                .to_ascii_uppercase();
            let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || (stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && matches!(stem.as_bytes()[3], b'1'..=b'9'));
            if name.contains(':') || device {
                return Err(file_error(400, "erro_arq_caminho_invalido", "caminho inválido"));
            }
        }
    }
    Ok(())
}

fn parse_usize(raw: Option<&String>, default: usize) -> hangar_workspace::Result<usize> {
    match raw.map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(default),
        Some(s) => s
            .parse::<usize>()
            .map_err(|_| file_error(422, "erro_arq_caminho_invalido", "parâmetro numérico inválido")),
    }
}

fn parse_bool(raw: Option<&String>, default: bool) -> hangar_workspace::Result<bool> {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") => Ok(default),
        Some("1" | "true" | "on" | "yes") => Ok(true),
        Some("0" | "false" | "off" | "no") => Ok(false),
        _ => Err(file_error(422, "erro_arq_caminho_invalido", "parâmetro booleano inválido")),
    }
}

/// Calcula o tamanho aproximado em bytes de um valor JSON serializado.
fn json_size(value: &Value) -> usize {
    serde_json::to_vec(value).map_or(0, |buf| buf.len())
}

/// Limita uma sequência de itens JSON por contagem (`max_items`) e por orçamento total de bytes serializados.
fn cap_json_items<I>(items: I, max_items: usize, max_bytes: usize) -> (Vec<Value>, bool)
where
    I: IntoIterator<Item = Value>,
{
    let mut out = Vec::new();
    let mut used_bytes: usize = 2; // `[]`
    let mut truncated = false;
    for item in items {
        if out.len() >= max_items {
            truncated = true;
            break;
        }
        let item_bytes = json_size(&item) + usize::from(!out.is_empty());
        if used_bytes.saturating_add(item_bytes) > max_bytes {
            truncated = true;
            break;
        }
        used_bytes = used_bytes.saturating_add(item_bytes);
        out.push(item);
    }
    (out, truncated)
}

/// Calcula o tamanho aproximado de `s` quando serializado como string JSON (sem aspas externas).
fn json_escaped_len(s: &str) -> usize {
    let mut total = 0usize;
    for ch in s.chars() {
        total += match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\x08' | '\x0c' => 2,
            c if (c as u32) < 0x20 => 6,
            c => c.len_utf8(),
        };
    }
    total
}

fn clip_str_by_budget(s: &str, max_raw: usize, max_escaped: usize) -> &str {
    let mut raw = 0usize;
    let mut escaped = 0usize;
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let ch_raw = ch.len_utf8();
        let ch_esc = match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\x08' | '\x0c' => 2,
            c if (c as u32) < 0x20 => 6,
            _ => ch_raw,
        };
        if raw + ch_raw > max_raw || escaped + ch_esc > max_escaped {
            break;
        }
        raw += ch_raw;
        escaped += ch_esc;
        end = idx + ch_raw;
    }
    &s[..end]
}

/// Matcher de glob iterativo (DP, sem backtracking exponencial): suporta `*` (dentro do segmento),
/// `**` (zero ou mais segmentos), `?` (um caractere != `/`) e classes `[abc]` / `[a-z]` / `[!a-z]`.
pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    let pat_owned;
    let txt_owned;
    let (pat, txt) = if cfg!(windows) {
        pat_owned = pattern.to_ascii_lowercase();
        txt_owned = text.to_ascii_lowercase();
        (pat_owned.as_str(), txt_owned.as_str())
    } else {
        (pattern, text)
    };
    let tokens = parse_glob_tokens(pat);
    let chars: Vec<char> = txt.chars().collect();
    let m = tokens.len();
    let n = chars.len();
    // `dp[j]` indica se `tokens[..i]` casa com `chars[..j]`.
    let mut prev = vec![false; n + 1];
    prev[0] = true;
    for token in &tokens {
        let mut curr = vec![false; n + 1];
        match token {
            GlobToken::DoubleStarSlash => {
                // Zero segmentos (pula `**/`) ou consome qualquer prefixo terminando em `/`.
                let mut seen_prefix = false;
                for j in 0..=n {
                    if prev[j] {
                        curr[j] = true;
                        seen_prefix = true;
                    } else if seen_prefix && j > 0 && chars[j - 1] == '/' {
                        curr[j] = true;
                    }
                }
            }
            GlobToken::DoubleStar => {
                let mut any = false;
                for j in 0..=n {
                    if prev[j] {
                        any = true;
                    }
                    curr[j] = any;
                }
            }
            GlobToken::Star => {
                for j in 0..=n {
                    if prev[j] {
                        curr[j] = true;
                    } else if j > 0 && curr[j - 1] && chars[j - 1] != '/' {
                        curr[j] = true;
                    }
                }
            }
            GlobToken::Question => {
                for j in 1..=n {
                    if prev[j - 1] && chars[j - 1] != '/' {
                        curr[j] = true;
                    }
                }
            }
            GlobToken::Literal(expected) => {
                for j in 1..=n {
                    if prev[j - 1] && chars[j - 1] == *expected {
                        curr[j] = true;
                    }
                }
            }
            GlobToken::Class { negated, items } => {
                for j in 1..=n {
                    if prev[j - 1] && chars[j - 1] != '/' && match_class(chars[j - 1], *negated, items) {
                        curr[j] = true;
                    }
                }
            }
        }
        prev = curr;
        if !prev.iter().any(|&v| v) {
            return false;
        }
    }
    let _ = m;
    prev[n]
}

#[derive(Debug)]
enum GlobToken {
    DoubleStarSlash,
    DoubleStar,
    Star,
    Question,
    Literal(char),
    Class { negated: bool, items: Vec<ClassItem> },
}

#[derive(Debug)]
enum ClassItem {
    Single(char),
    Range(char, char),
}

fn parse_glob_tokens(pattern: &str) -> Vec<GlobToken> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '*' {
            if i + 1 < chars.len() && chars[i + 1] == '*' {
                while i + 1 < chars.len() && chars[i + 1] == '*' {
                    i += 1;
                }
                if i + 1 < chars.len() && chars[i + 1] == '/' {
                    tokens.push(GlobToken::DoubleStarSlash);
                    i += 2;
                } else {
                    tokens.push(GlobToken::DoubleStar);
                    i += 1;
                }
            } else {
                tokens.push(GlobToken::Star);
                i += 1;
            }
        } else if chars[i] == '?' {
            tokens.push(GlobToken::Question);
            i += 1;
        } else if chars[i] == '['
            && let Some((token, next_i)) = parse_char_class(&chars, i)
        {
            tokens.push(token);
            i = next_i;
        } else {
            tokens.push(GlobToken::Literal(chars[i]));
            i += 1;
        }
    }
    tokens
}

fn parse_char_class(chars: &[char], start: usize) -> Option<(GlobToken, usize)> {
    let mut i = start + 1;
    if i >= chars.len() {
        return None;
    }
    let negated = matches!(chars[i], '!' | '^');
    if negated {
        i += 1;
    }
    let mut items = Vec::new();
    while i < chars.len() {
        if chars[i] == ']' && !items.is_empty() {
            return Some((GlobToken::Class { negated, items }, i + 1));
        }
        let ch = chars[i];
        if i + 2 < chars.len() && chars[i + 1] == '-' && chars[i + 2] != ']' {
            items.push(ClassItem::Range(ch, chars[i + 2]));
            i += 3;
        } else {
            items.push(ClassItem::Single(ch));
            i += 1;
        }
    }
    None
}

fn match_class(ch: char, negated: bool, items: &[ClassItem]) -> bool {
    let found = items.iter().any(|item| match item {
        ClassItem::Single(c) => *c == ch,
        ClassItem::Range(lo, hi) => ch >= *lo && ch <= *hi,
    });
    if negated { !found } else { found }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_guard_blocks_secrets_but_not_hangar_or_agent_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let hangar_dir = home.join(".hangar");
        let guard = SensitiveGuard::for_test(&hangar_dir);

        let blocked = [
            home.join("proj/.env"),
            home.join("proj/.env.local"),
            home.join("proj/.env.production"),
            home.join("proj/.ENV.bak"),
            home.join("proj/prod.env"),
            home.join("proj/.envrc"),
            home.join("proj/server.key"),
            home.join("proj/cert.PEM"),
            home.join("proj/keystore.p12"),
            home.join("proj/cert.pfx"),
            home.join("proj/vault"),
            home.join("proj/vault.json"),
            home.join("proj/vault.enc"),
            home.join("proj/vault.db"),
            home.join("proj/.vault/token"),
            home.join("proj/ansible_vault_pass.txt"),
            home.join("proj/.git/config"),
            home.join("proj/credentials.json"),
            home.join("proj/auth.json"),
            home.join("proj/service-account-prod.json"),
            home.join("proj/peers.json"),
            home.join("proj/shares.json"),
            home.join("proj/guests.json"),
            hangar_dir.join("peers.json"),
            hangar_dir.join("vault/items.json"),
            hangar_dir.join("runtime-config.json"),
            hangar_dir.join("dream/config.json"),
            hangar_dir.join("connect/connect.json"),
            hangar_dir.join("auth/openai-codex.json"),
            hangar_dir.join("worktrees/repo/feat/.env"),
            hangar_dir.join("worktrees/repo/feat/tls.pem"),
            home.join(".claude/settings.json"),
            home.join(".claude-work/.credentials.json"),
            home.join(".claude/engines.json"),
            home.join(".codex/config.toml"),
            home.join(".codex/auth.json"),
            home.join(".gemini/oauth_creds.json"),
            home.join(".pi/agent/auth.json"),
            home.join(".omp/agent/auth.json"),
            home.join(".kimi-code/config.toml"),
            home.join(".cliproxyapi/codex-conta.json"),
            home.join(".cargo/credentials.toml"),
            home.join(".config/hangar-native/connection.json"),
            home.join(".config/hangar/AuthKey_X.p8"),
            home.join(".config/kimi-key"),
            home.join(".ssh/id_ed25519"),
            home.join(".claude.json"),
            home.join(".claude.json.backup"),
            home.join(".claude/plugins/cache/x/sessions/state.json"),
            home.join(".mozilla/firefox/x.default/logins.json"),
            home.join(".config/google-chrome/Default/Preferences"),
            home.join(".aws/credentials"),
            home.join(".kube/config"),
            home.join(".config/gh/hosts.yml"),
            home.join(".config/cliproxy/config.yaml"),
            home.join(".local/state/opencode/service.json"),
            home.join(".local/share/opencode/auth.json"),
        ];
        for path in blocked {
            assert!(guard.is_sensitive(&path), "esperava bloquear: {}", path.display());
        }

        let allowed = [
            home.join("proj/Cargo.toml"),
            home.join("proj/src/main.rs"),
            home.join("proj/src/vault/config.rs"),
            home.join("proj/README.md"),
            home.join("proj/docs/env-guide.md"),
            home.join("proj/id_ed25519.pub"),
            hangar_dir.join("worktrees/repo/feat/src/lib.rs"),
            hangar_dir.join("logs/diario/2026-12-08.jsonl"),
            hangar_dir.join("session-specs/abc.json"),
            home.join(".claude-work/projects/-home-dono-proj/0b1c.jsonl"),
            home.join(".codex/sessions/2026/12/08/rollout.jsonl"),
            home.join(".pi/agent/sessions/abc.jsonl"),
            home.join("Downloads/notas.txt"),
        ];
        for path in allowed {
            assert!(!guard.is_sensitive(&path), "não deveria bloquear: {}", path.display());
        }
    }

    #[test]
    fn glob_matcher_supports_wildcards_double_star_and_char_classes() {
        assert!(glob_match("*.rs", "main.rs"));
        assert!(!glob_match("*.rs", "src/main.rs"));
        assert!(glob_match("**/*.rs", "main.rs"));
        assert!(glob_match("**/*.rs", "src/main.rs"));
        assert!(glob_match("**/*.rs", "a/b/c/main.rs"));
        assert!(glob_match("src/**/mod.rs", "src/mod.rs"));
        assert!(glob_match("src/**/mod.rs", "src/a/b/mod.rs"));
        assert!(!glob_match("src/**/mod.rs", "tests/mod.rs"));
        assert!(glob_match("file_[0-9].txt", "file_7.txt"));
        assert!(!glob_match("file_[0-9].txt", "file_a.txt"));
        assert!(glob_match("file_[!0-9].txt", "file_a.txt"));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "a/c"));
        // Padrão patológico não trava nem explode exponencialmente.
        assert!(!glob_match("********************z", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    }

    #[test]
    fn read_bounded_file_paginates_truncates_and_rejects_binary() {
        let dir = tempfile::tempdir().unwrap();
        let root = real(dir.path());
        let file_path = root.join("sample.txt");
        std::fs::write(&file_path, "l1\nl2\nl3\nl4\nl5\n").unwrap();
        let resolved = ResolvedTarget {
            root: root.clone(),
            target: file_path.clone(),
            relative: "sample.txt".into(),
        };

        let page1 = read_bounded_file(&resolved, 1, 2, 1024).unwrap();
        assert_eq!(page1["text"], "l1\nl2\n");
        assert_eq!(page1["start_line"], 1);
        assert_eq!(page1["end_line"], 2);
        assert_eq!(page1["truncated"], true);
        assert_eq!(page1["next_line"], 3);

        let page2 = read_bounded_file(&resolved, 3, 10, 1024).unwrap();
        assert_eq!(page2["text"], "l3\nl4\nl5\n");
        assert_eq!(page2["truncated"], false);
        assert!(page2["next_line"].is_null());

        let byte_capped = read_bounded_file(&resolved, 1, 10, 4).unwrap();
        assert_eq!(byte_capped["text"], "l1\n");
        assert_eq!(byte_capped["truncated"], true);
        assert_eq!(byte_capped["next_line"], 2);

        // Linha única maior que `max_bytes` recorta em fronteira UTF-8.
        let long_path = root.join("long.txt");
        std::fs::write(&long_path, "ééééé").unwrap();
        let long_resolved = ResolvedTarget {
            root: root.clone(),
            target: long_path,
            relative: "long.txt".into(),
        };
        let clipped = read_bounded_file(&long_resolved, 1, 10, 5).unwrap();
        assert_eq!(clipped["text"], "éé");
        assert_eq!(clipped["truncated"], true);

        // Binário é recusado com 415.
        let bin_path = root.join("bin.dat");
        std::fs::write(&bin_path, b"abc\0def").unwrap();
        let bin_resolved = ResolvedTarget {
            root,
            target: bin_path,
            relative: "bin.dat".into(),
        };
        let err = read_bounded_file(&bin_resolved, 1, 10, 1024).unwrap_err();
        assert_eq!((err.status, err.code.as_deref()), (415, Some("erro_arq_binario")));
    }

    #[cfg(unix)]
    #[test]
    fn list_and_glob_skip_sensitive_files_and_escaping_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = real(dir.path());
        std::fs::write(root.join("lib.rs"), "fn main() {}").unwrap();
        std::fs::write(root.join(".env"), "SECRET=1").unwrap();
        std::fs::write(root.join("private.key"), "KEY").unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/mod.rs"), "// ok").unwrap();
        std::fs::write(outside.path().join("leak.rs"), "// outside").unwrap();
        std::os::unix::fs::symlink(outside.path().join("leak.rs"), root.join("escape.rs")).unwrap();

        let guard = SensitiveGuard::for_test(&root.join(".hangar"));
        let resolved = ResolvedTarget { root: root.clone(), target: root, relative: String::new() };

        let listed = list_dir(&resolved, &guard, 100, true).unwrap();
        let names: Vec<&str> = listed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["name"].as_str())
            .collect();
        assert_eq!(names, vec!["sub", "lib.rs"]);
        assert_eq!(listed["sensitive_filtered"], 2);

        let globbed = glob_dir(&resolved, &guard, "**/*.rs", 100, false).unwrap();
        let rels: Vec<&str> = globbed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["relative"].as_str())
            .collect();
        assert_eq!(rels, vec!["lib.rs", "sub/mod.rs"]);
    }

    #[test]
    fn read_bounded_file_rejects_unrepresentable_max_bytes_and_handles_huge_single_line() {
        let dir = tempfile::tempdir().unwrap();
        let root = real(dir.path());

        // 1 byte não comporta o primeiro caractere UTF-8 de 2 bytes (`é`): deve devolver 422.
        let utf8_path = root.join("utf8.txt");
        std::fs::write(&utf8_path, "éé\n").unwrap();
        let utf8_resolved = ResolvedTarget {
            root: root.clone(),
            target: utf8_path,
            relative: "utf8.txt".into(),
        };
        let err = read_bounded_file(&utf8_resolved, 1, 10, 1).unwrap_err();
        assert_eq!((err.status, err.code.as_deref()), (422, Some("erro_arq_grande_demais")));

        // Linha única grande (128 KiB sem `\n`) é recortada em fluxo limitado sem acumular a linha inteira.
        let huge_path = root.join("huge.txt");
        std::fs::write(&huge_path, "a".repeat(128 * 1024)).unwrap();
        let huge_resolved = ResolvedTarget {
            root: root.clone(),
            target: huge_path,
            relative: "huge.txt".into(),
        };
        let res = read_bounded_file(&huge_resolved, 1, 10, 32).unwrap();
        assert_eq!(res["text"].as_str().unwrap().len(), 32);
        assert_eq!(res["truncated"], true);
        assert_eq!(res["lines"], 1);

        // Quando `max_lines` bate exatamente no fim do arquivo, `truncated` deve ser `false`.
        let exact_path = root.join("exact.txt");
        std::fs::write(&exact_path, "a\nb\n").unwrap();
        let exact_resolved = ResolvedTarget {
            root,
            target: exact_path,
            relative: "exact.txt".into(),
        };
        let exact = read_bounded_file(&exact_resolved, 1, 2, 1024).unwrap();
        assert_eq!(exact["text"], "a\nb\n");
        assert_eq!(exact["truncated"], false);
        assert!(exact["next_line"].is_null());
    }

    #[test]
    fn list_and_glob_enforce_json_byte_budget_and_depth_limit() {
        let dir = tempfile::tempdir().unwrap();
        let root = real(dir.path());
        for i in 0..8 {
            std::fs::write(root.join(format!("item_{i:02}_with_a_longer_name.txt")), "x").unwrap();
        }
        std::fs::create_dir_all(root.join("d1/d2/d3")).unwrap();
        std::fs::write(root.join("d1/d2/d3/deep.txt"), "deep").unwrap();

        let guard = SensitiveGuard::for_test(&root.join(".hangar"));
        let resolved = ResolvedTarget { root: root.clone(), target: root.clone(), relative: String::new() };

        // Orçamento apertado de bytes força truncamento antes de `max_entries`.
        let small = list_dir_with_budget(&resolved, &guard, 100, false, 700).unwrap();
        assert_eq!(small["truncated"], true);
        assert!(small["entries"].as_array().unwrap().len() < 8);

        // `list_roots_response_with_budget` também trunca quando excede o teto de bytes.
        let many_roots = vec![root.clone(), root.join("d1"), root.join("d1/d2")];
        let roots_resp = list_roots_response_with_budget(&many_roots, &guard, 100, 350);
        assert_eq!(roots_resp["truncated"], true);
        assert!(roots_resp["entries"].as_array().unwrap().len() < 3);

        // Profundidade limitada marca `truncated: true` e `depth_limited: true`.
        let shallow = glob_dir_with_limits(&resolved, &guard, "**/*.txt", 100, false, 1, 1000, MAX_LIST_JSON_BYTES).unwrap();
        assert_eq!(shallow["truncated"], true);
        assert_eq!(shallow["depth_limited"], true);
    }

    #[test]
    fn inspect_git_filters_sensitive_files_and_rejects_repo_outside_root() {
        let outer = tempfile::tempdir().unwrap();
        let outer_real = real(outer.path());
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&outer_real)
            .status()
            .unwrap();
        assert!(init.success());

        let sub = outer_real.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(outer_real.join("visible.txt"), "ok\n").unwrap();
        std::fs::write(outer_real.join(".env"), "SECRET=1\n").unwrap();
        std::fs::write(outer_real.join("tls.key"), "KEY\n").unwrap();
        std::fs::write(sub.join("inside.txt"), "ok\n").unwrap();

        let guard = SensitiveGuard::for_test(&outer_real.join(".hangar"));

        // Quando a raiz autorizada é o próprio repo, arquivos sensíveis são filtrados de `files`.
        let ok = inspect_git(&outer_real, &outer_real, &guard, 100).unwrap();
        assert_eq!(ok["repo"], true);
        let paths: Vec<&str> = ok["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["path"].as_str())
            .collect();
        assert!(paths.contains(&"visible.txt"), "{ok}");
        assert!(!paths.contains(&".env") && !paths.contains(&"tls.key"), "{ok}");
        assert_eq!(ok["sensitive_files_filtered"], 2);

        // Quando a raiz autorizada é `sub` mas o `.git` está em `outer` (ancestral fora da raiz), recusa com 403.
        let err = inspect_git(&sub, &sub, &guard, 100).unwrap_err();
        assert_eq!((err.status, err.code.as_deref()), (403, Some("erro_arq_fora_da_raiz")));
    }

    #[test]
    fn listening_ports_helpers_sort_truncate_fallback_and_require_matching_pid() {
        let sessions = vec![
            SessionPortInfo { port: 8080, session: "b".into(), pid: 200, process: "node".into() },
            SessionPortInfo { port: 3000, session: "a".into(), pid: 100, process: "vite".into() },
            SessionPortInfo { port: 9000, session: "c".into(), pid: 300, process: "api".into() },
        ];
        let (fallback, truncated) = format_fallback_ports(&sessions, 2, 64 * 1024);
        assert!(truncated);
        assert_eq!(fallback.len(), 2);
        assert_eq!(fallback[0]["port"], 3000);
        assert_eq!(fallback[1]["port"], 8080);

        let mut map: HashMap<(u16, u32), &str> = HashMap::new();
        for s in &sessions {
            map.insert((s.port, s.pid), s.session.as_str());
        }
        assert_eq!(lookup_session_by_port_pid(&map, 3000, Some(100)), Some("a"));
        assert_eq!(lookup_session_by_port_pid(&map, 3000, Some(999)), None);
        assert_eq!(lookup_session_by_port_pid(&map, 3000, None), None);
        assert_eq!(lookup_session_by_port_pid(&map, 3000, Some(0)), None);
    }
}
