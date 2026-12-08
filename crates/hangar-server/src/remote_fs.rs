//! Leitura remota somente-leitura para peers do dono (`/api/fs/read`, `/api/fs/list`, `/api/fs/status`).
//! Aplica limites de tamanho no destino (respeitando o teto de 1 MiB do `PeerClient`) e bloqueio estrito
//! de arquivos e pastas sensíveis (`.env*`, `*.key`, `*.pem`, `vault`, credenciais/config privada do Hangar e agentes).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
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

/// Pastas pesadas puladas em buscas recursivas com `glob`, exceto quando citadas no padrão.
const DEFAULT_SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    ".next",
    "dist",
    "__pycache__",
    ".venv",
    "venv",
];

/// Diretórios privados de agentes/sistema/nuvem que nunca podem ser lidos nem varridos remotamente.
const SENSITIVE_DIRS: &[&str] = &[
    ".hangar-pair",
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
    ".vault",
    "keyrings",
    "keychains",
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

/// Prefixos de diretórios privados com múltiplas contas (ex.: `.claude-work`, `.codex-alt`, `.antigravity-2`, `.aider*`).
const SENSITIVE_DIR_PREFIXES: &[&str] = &[
    ".claude-",
    ".codex-",
    ".antigravity-",
    ".hangar-",
    ".aider",
    ".vault",
];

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
    "sops",
    "age",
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

/// Nomes exatos de arquivos sensíveis (credenciais, Hangar, agentes, chaves).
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

/// Contexto de diretórios privados conhecidos em tempo de execução nesta máquina.
#[derive(Clone, Debug)]
pub(crate) struct SensitiveGuard {
    protected_dirs: Vec<PathBuf>,
    worktrees_dir: Option<PathBuf>,
}

impl SensitiveGuard {
    pub(crate) fn from_state(st: &AppState) -> Self {
        let mut protected = Vec::new();
        let mut push_dir = |path: &Path| {
            let resolved = real(path);
            if !protected.contains(&resolved) {
                protected.push(resolved);
            }
        };
        push_dir(&st.hangar_dir);
        push_dir(&st.accounts.env.home.join("vault"));
        push_dir(&st.accounts.env.claude_base);
        if let Some(dirs) = &st.list.env().dirs {
            push_dir(&dirs.claude);
            push_dir(&dirs.codex_home);
            push_dir(&dirs.pi_sessions);
            push_dir(&dirs.omp_config);
            push_dir(&dirs.omp_agent);
            push_dir(&dirs.kimi_home);
        }
        let worktrees_dir = Some(real(&st.hangar_dir.join("worktrees")));
        Self { protected_dirs: protected, worktrees_dir }
    }

    #[cfg(test)]
    fn for_test(hangar_dir: &Path) -> Self {
        Self {
            protected_dirs: vec![real(hangar_dir)],
            worktrees_dir: Some(real(&hangar_dir.join("worktrees"))),
        }
    }

    /// Retorna `true` se o caminho (ou qualquer componente dele) é sensível e nunca deve ser exposto.
    pub(crate) fn is_sensitive(&self, path: &Path) -> bool {
        let in_worktrees = self
            .worktrees_dir
            .as_ref()
            .is_some_and(|wt| path.starts_with(wt));

        if !in_worktrees {
            for protected in &self.protected_dirs {
                if path.starts_with(protected) {
                    return true;
                }
            }
        }

        let components: Vec<String> = path
            .components()
            .filter_map(|c| match c {
                Component::Normal(os) => Some(normalize_component(os)),
                _ => None,
            })
            .collect();

        let Some((last, parents)) = components.split_last() else {
            return false;
        };

        for (idx, comp) in components.iter().enumerate() {
            if is_git_component(comp) {
                return true;
            }
            // `.hangar` é sempre privado, exceto `~/.hangar/worktrees/...` (worktrees Git do próprio app).
            if comp == ".hangar" {
                let is_worktree_child = components.get(idx + 1).is_some_and(|next| next == "worktrees");
                if !is_worktree_child {
                    return true;
                }
                continue;
            }
            if comp == ".config"
                && components
                    .get(idx + 1)
                    .is_some_and(|next| is_sensitive_config_subdir(next))
            {
                return true;
            }
            if is_sensitive_dir_name(comp) {
                return true;
            }
        }

        // Qualquer pasta pai chamada `.vault` já foi pega acima; aqui conferimos o nome final do item.
        if is_sensitive_filename(last) {
            return true;
        }
        // Pasta `vault` direta sob `.config` ou com nome `.vault*` já foi bloqueada; se qualquer pasta pai
        // tem nome exato `.vault` ou arquivo tem nome `vault` já retornou true acima.
        let _ = parents;
        false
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
        HashMap::new()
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
        let sid = st.current_server_id();
        if !sid.is_empty() {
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
            out.insert("path".into(), json!(resolved.target.to_string_lossy()));
            out.insert("root".into(), json!(resolved.root.to_string_lossy()));
            let git_info = inspect_git(&resolved.target, max_files)?;
            out.insert("git".into(), git_info);
        }

        if include_ports {
            let (ports, ports_truncated, ports_error) = collect_listening_ports(&session_ports);
            out.insert("ports".into(), json!(ports));
            if ports_truncated {
                out.insert("ports_truncated".into(), json!(true));
            }
            if let Some(err) = ports_error {
                out.insert("ports_error".into(), json!(err));
            }
            let services = hangar_placement::profile::load_services(&st.accounts.env.home);
            out.insert("services".into(), json!(services));
        }

        Ok(Value::Object(out))
    })
    .await
    .map_err(|_| hangar_workspace::unavailable("pânico na leitura"))?
}

fn inspect_git(target: &Path, max_files: usize) -> hangar_workspace::Result<Value> {
    let mut status = git::folder_status(target)?;
    if status["repo"] != true {
        return Ok(status);
    }
    if let Ok(branches) = git::branches(target) {
        let cap_list = |key: &str| -> Value {
            let items = branches[key].as_array().cloned().unwrap_or_default();
            let capped: Vec<Value> = items.into_iter().take(MAX_BRANCHES_PER_KIND).collect();
            Value::Array(capped)
        };
        status["branches"] = json!({
            "local": cap_list("branches"),
            "remote": cap_list("remotes"),
        });
    }
    if let Ok(Value::Array(changed)) = git::changed(target) {
        let truncated = changed.len() > max_files;
        let files: Vec<Value> = changed.into_iter().take(max_files).collect();
        status["files"] = Value::Array(files);
        status["files_truncated"] = json!(truncated);
    }
    Ok(status)
}

async fn collect_session_ports(st: &Arc<AppState>) -> HashMap<u16, (String, u32, String)> {
    let Ok(rows) = st.list.discover(None).await else {
        return HashMap::new();
    };
    let mut by_port = HashMap::new();
    for row in rows.iter() {
        for p in &row.ports {
            by_port
                .entry(p.port)
                .or_insert_with(|| (row.name.clone(), p.pid, p.process.clone()));
        }
    }
    by_port
}

fn collect_listening_ports(
    session_ports: &HashMap<u16, (String, u32, String)>,
) -> (Vec<Value>, bool, Option<String>) {
    let scan = match hangar_session_ports::scan(&[]) {
        Ok(s) => s,
        Err(e) => {
            let fallback: Vec<Value> = session_ports
                .iter()
                .map(|(port, (session, pid, process))| {
                    json!({
                        "port": port,
                        "pid": pid,
                        "process": process,
                        "session": session,
                    })
                })
                .take(MAX_PORTS)
                .collect();
            return (fallback, false, Some(format!("varredura de portas indisponível: {}", e.kind())));
        }
    };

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

    // Deduplica por (porta, endereço) mantendo processo/pid/sessão quando disponíveis.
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
        if let Some((session, _, _)) = session_ports.get(&listener.port) {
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
        if let Some(pid) = outside.inode.and_then(|inode| holder_pids.get(&inode).copied()) {
            entry.insert("pid".into(), json!(pid));
            if let Some(name) = proc_names.get(&pid).filter(|n| !n.is_empty()) {
                entry.insert("process".into(), json!(name));
            }
        }
        if let Some((session, pid, process)) = session_ports.get(&outside.port) {
            entry.insert("session".into(), json!(session));
            entry.entry("pid".to_owned()).or_insert_with(|| json!(pid));
            if !process.is_empty() {
                entry.entry("process".to_owned()).or_insert_with(|| json!(process));
            }
        }
        dedup.entry(key).or_insert(Value::Object(entry));
    }

    let total = dedup.len();
    let truncated = total > MAX_PORTS;
    let ports: Vec<Value> = dedup.into_values().take(MAX_PORTS).collect();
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

    // Se nenhuma raiz foi explicitamente configurada e os padrões não existem (ex.: servidor Linux novo),
    // cai na home do dono (com `SensitiveGuard` bloqueando `.hangar`, `.ssh`, `.claude`, `.codex`, etc.).
    if roots.is_empty() && !has_explicit_scan_roots(st) {
        push_if_dir(&mut roots, st.accounts.env.home.clone());
    }
    Ok(roots)
}

fn has_explicit_scan_roots(st: &AppState) -> bool {
    let Ok(config) = crate::config_sync::runtime::RuntimeConfig::from_state(st) else {
        return false;
    };
    let in_runtime = config
        .get("scan_roots")
        .as_str()
        .is_some_and(|s| !s.trim().is_empty());
    let in_settings = config
        .settings
        .value("CP_SCAN_ROOTS")
        .ok()
        .flatten()
        .is_some_and(|s| !s.trim().is_empty());
    in_runtime || in_settings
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

fn read_bounded_file(
    resolved: &ResolvedTarget,
    start_line: usize,
    max_lines: usize,
    max_bytes: usize,
) -> hangar_workspace::Result<Value> {
    if resolved.target.is_dir() {
        return Err(file_error(400, "erro_arq_e_pasta", "isso é uma pasta"));
    }
    if !resolved.target.is_file() {
        return Err(file_error(400, "erro_arq_nao_e_arquivo", "não é um arquivo comum"));
    }
    let meta = std::fs::metadata(&resolved.target).map_err(io_read_error)?;
    let size = meta.len();

    // Sonda inicial de binário (até 8 KiB) antes de avançar por linhas.
    {
        let mut probe_file = File::open(&resolved.target).map_err(io_read_error)?;
        let mut probe = vec![0u8; BINARY_PROBE_BYTES.min(usize::try_from(size).unwrap_or(BINARY_PROBE_BYTES))];
        let n = probe_file.read(&mut probe).map_err(io_read_error)?;
        if probe[..n].contains(&0) {
            return Err(file_error(415, "erro_arq_binario", "arquivo binário"));
        }
    }

    let file = File::open(&resolved.target).map_err(io_read_error)?;
    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    let mut current_line: usize = 0;
    let mut scanned_before_start: u64 = 0;
    let mut text = String::new();
    let mut raw_collected: usize = 0;
    let mut escaped_collected: usize = 0;
    let mut lines_collected: usize = 0;
    let mut end_line: usize = start_line.saturating_sub(1);
    let mut truncated = false;
    let mut reached_eof = false;

    loop {
        buf.clear();
        let read_n = reader.read_until(b'\n', &mut buf).map_err(io_read_error)?;
        if read_n == 0 {
            reached_eof = true;
            break;
        }
        if buf.contains(&0) {
            return Err(file_error(415, "erro_arq_binario", "arquivo binário"));
        }
        current_line += 1;
        if current_line < start_line {
            scanned_before_start = scanned_before_start.saturating_add(read_n as u64);
            if scanned_before_start > MAX_PRE_SCAN_BYTES {
                return Err(file_error(
                    413,
                    "erro_arq_grande_demais",
                    "start_line está além do limite de varredura do arquivo",
                ));
            }
            continue;
        }

        if lines_collected >= max_lines {
            truncated = true;
            break;
        }

        let line_str = String::from_utf8_lossy(&buf);
        let line_escaped = json_escaped_len(&line_str);
        let fits_raw = raw_collected.saturating_add(line_str.len()) <= max_bytes;
        let fits_escaped = escaped_collected.saturating_add(line_escaped) <= HARD_MAX_JSON_TEXT_BYTES;

        if fits_raw && fits_escaped {
            text.push_str(&line_str);
            raw_collected += line_str.len();
            escaped_collected += line_escaped;
            lines_collected += 1;
            end_line = current_line;
        } else if lines_collected == 0 {
            // Primeira linha sozinha excede o teto: recorta em fronteira UTF-8 para não devolver vazio.
            let clipped = clip_str_by_budget(&line_str, max_bytes, HARD_MAX_JSON_TEXT_BYTES);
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
    let mut entries = Vec::new();
    for root in roots {
        if guard.is_sensitive(root) {
            continue;
        }
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| root.to_string_lossy().into_owned());
        entries.push(json!({
            "name": name,
            "path": root.to_string_lossy(),
            "relative": "",
            "is_dir": true,
            "is_git": root.join(".git").exists(),
        }));
    }
    let truncated = entries.len() > max_entries;
    entries.truncate(max_entries);
    json!({
        "roots": roots.iter().filter(|r| !guard.is_sensitive(r)).map(|r| r.to_string_lossy().into_owned()).collect::<Vec<_>>(),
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
        entries.push(format_entry(&entry_path, &resolved.target, &name));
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
    let mut sensitive_filtered: usize = 0;

    'walk: while let Some((dir, depth)) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<_> = rd.flatten().collect();
        children.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());

        for child in children {
            visited += 1;
            if visited > GLOB_MAX_VISITED {
                truncated = true;
                scan_limited = true;
                break 'walk;
            }
            let name = child.file_name().to_string_lossy().into_owned();
            let path = child.path();
            if has_git_component(&path) {
                continue;
            }
            let Ok(sym_meta) = child.file_type() else {
                continue;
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
                entries.push(format_entry(&path, &resolved.target, &name));
            }

            if is_dir && !is_symlink && depth < GLOB_MAX_DEPTH {
                let lower = name.to_lowercase();
                if !skip_dirs.iter().any(|s| *s == lower) {
                    queue.push_back((path, depth + 1));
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
        || SENSITIVE_DIR_PREFIXES
            .iter()
            .any(|prefix| normalized.starts_with(prefix))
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
    fn sensitive_guard_blocks_env_keys_vault_hangar_and_agent_configs() {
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
            hangar_dir.join("worktrees/repo/feat/.env"),
            hangar_dir.join("worktrees/repo/feat/tls.pem"),
            home.join(".claude/settings.json"),
            home.join(".claude-work/.credentials.json"),
            home.join(".codex/auth.json"),
            home.join(".antigravity/config.json"),
            home.join(".gemini/oauth_creds.json"),
            home.join(".pi/agent/auth.json"),
            home.join(".omp/agent/auth.json"),
            home.join(".kimi-code/config.toml"),
            home.join(".ssh/id_ed25519"),
            home.join(".aws/credentials"),
            home.join(".kube/config"),
            home.join(".config/gh/hosts.yml"),
            home.join(".config/cliproxy/config.yaml"),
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
}
