//! Provedor do widget "Pipelines & CI": consulta últimos workflow runs do GitHub Actions (`gh`)
//! e pipelines do GitLab CI (`glab`) dos projetos recentes, sem vazar credenciais ou stderr.
use chrono::{DateTime, Utc};
use futures_util::future::join_all;
use hangar_api::central::{
    ListItem, StatusTile, WidgetBlock, WidgetSnapshot, WidgetStatus, WidgetTone,
};
use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::process::Command;

pub const ID: &str = "ci-pipelines";
pub const TTL_SECS: u64 = 90;
const GIT_TIMEOUT: Duration = Duration::from_secs(2);
const CLI_TIMEOUT: Duration = Duration::from_secs(6);
const TOTAL_BUDGET: Duration = Duration::from_secs(11);
const MAX_LOCAL_REPOS: usize = 6;
const MAX_PER_PROVIDER: usize = 3;
const LIST_LIMIT: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
enum RemoteRepo {
    GitHub(String),
    GitLab { host: String, path: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PipelineEntry {
    provider: &'static str,
    repo: String,
    label: String,
    branch: String,
    badge: &'static str,
    tone: WidgetTone,
    updated_ts: i64,
    url: String,
}

#[derive(Debug)]
enum ProviderOutcome {
    Ok(Vec<PipelineEntry>),
    Unavailable,
    Failed,
}

#[derive(Deserialize)]
struct GhUserRepo {
    full_name: String,
}

#[derive(Deserialize)]
struct GhRunsResponse {
    #[serde(default)]
    workflow_runs: Vec<GhWorkflowRun>,
}

#[derive(Deserialize)]
struct GhWorkflowRun {
    #[serde(default)]
    name: String,
    #[serde(default)]
    head_branch: Option<String>,
    #[serde(default)]
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    html_url: String,
}

#[derive(Deserialize)]
struct GlProject {
    id: u64,
    #[serde(default)]
    path_with_namespace: String,
}

#[derive(Deserialize)]
struct GlPipeline {
    id: u64,
    #[serde(rename = "ref", default)]
    git_ref: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    web_url: String,
}

pub async fn fetch(candidate_dirs: Vec<PathBuf>) -> WidgetSnapshot {
    let now_ts = Utc::now().timestamp();
    let deadline = Instant::now() + TOTAL_BUDGET;
    let Some((gh_repos, gl_repos)) = discover_remotes(candidate_dirs, deadline).await else {
        return error_snapshot("Não foi possível ler os repositórios recentes agora.");
    };
    let (gh_out, gl_out) = tokio::join!(
        fetch_github_runs(&gh_repos, deadline),
        fetch_gitlab_pipelines(&gl_repos, deadline),
    );

    let both_unavailable = matches!(gh_out, ProviderOutcome::Unavailable)
        && matches!(gl_out, ProviderOutcome::Unavailable);
    if both_unavailable {
        return WidgetSnapshot {
            id: ID.to_owned(),
            title: "Pipelines & CI".to_owned(),
            source: "ci".to_owned(),
            plugin: false,
            status: WidgetStatus::Unavailable,
            message: Some("Autentique `gh` ou `glab` para acompanhar runs e pipelines.".to_owned()),
            fetched_at: Some(now_ts),
            ttl_secs: TTL_SECS,
            stale: false,
            refresh_error: None,
            blocks: Vec::new(),
        };
    }

    let mut entries = Vec::new();
    let mut any_ok = false;
    if let ProviderOutcome::Ok(list) = gh_out {
        any_ok = true;
        entries.extend(list);
    }
    if let ProviderOutcome::Ok(list) = gl_out {
        any_ok = true;
        entries.extend(list);
    }

    if !any_ok {
        return error_snapshot("Não foi possível consultar pipelines no GitHub nem no GitLab agora.");
    }

    entries.sort_by(|a, b| b.updated_ts.cmp(&a.updated_ts).then_with(|| a.repo.cmp(&b.repo)));
    build_snapshot(now_ts, entries)
}

/// Falha da coleta: o serviço guarda o último retrato bom e só marca a tentativa.
pub fn error_snapshot(message: &str) -> WidgetSnapshot {
    WidgetSnapshot {
        id: ID.to_owned(),
        title: "Pipelines & CI".to_owned(),
        source: "ci".to_owned(),
        plugin: false,
        status: WidgetStatus::Error,
        message: Some(message.to_owned()),
        fetched_at: Some(Utc::now().timestamp()),
        ttl_secs: TTL_SECS,
        stale: false,
        refresh_error: None,
        blocks: Vec::new(),
    }
}

fn build_snapshot(now_ts: i64, entries: Vec<PipelineEntry>) -> WidgetSnapshot {
    let running_count = entries.iter().filter(|e| e.badge == "rodando").count();
    let ok_count = entries.iter().filter(|e| e.badge == "verde").count();
    let fail_count = entries.iter().filter(|e| e.badge == "falhou").count();

    let blocks = if entries.is_empty() {
        Vec::new()
    } else {
        let tiles = vec![
            StatusTile {
                label: "Rodando".to_owned(),
                value: running_count.to_string(),
                detail: None,
                tone: if running_count > 0 { WidgetTone::Accent } else { WidgetTone::Neutral },
            },
            StatusTile {
                label: "Verdes".to_owned(),
                value: ok_count.to_string(),
                detail: None,
                tone: if ok_count > 0 { WidgetTone::Ok } else { WidgetTone::Neutral },
            },
            StatusTile {
                label: "Falhas".to_owned(),
                value: fail_count.to_string(),
                detail: None,
                tone: if fail_count > 0 { WidgetTone::Bad } else { WidgetTone::Ok },
            },
        ];

        let items: Vec<ListItem> = entries
            .into_iter()
            .take(LIST_LIMIT)
            .map(|e| {
                let rel = relative_age(now_ts, e.updated_ts);
                let subtitle = if e.branch.is_empty() {
                    rel
                } else {
                    format!("{} · {rel}", e.branch)
                };
                ListItem {
                    title: format!("{} · {}", e.repo, e.label),
                    subtitle: Some(subtitle),
                    badge: Some(e.badge.to_owned()),
                    meta: Some(e.provider.to_owned()),
                    url: (!e.url.is_empty()).then_some(e.url),
                    tone: e.tone,
                }
            })
            .collect();

        vec![WidgetBlock::StatusGrid { items: tiles }, WidgetBlock::List { items }]
    };

    WidgetSnapshot {
        id: ID.to_owned(),
        title: "Pipelines & CI".to_owned(),
        source: "ci".to_owned(),
        plugin: false,
        status: WidgetStatus::Ready,
        message: None,
        fetched_at: Some(now_ts),
        ttl_secs: TTL_SECS,
        stale: false,
        refresh_error: None,
        blocks,
    }
}

/// Resolve os repositórios principais (normalizando worktrees ligadas) fora das threads do executor Tokio.
fn resolve_main_repos_blocking(candidate_dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen_roots: HashSet<PathBuf> = HashSet::new();
    let mut repos: Vec<PathBuf> = Vec::new();
    for dir in candidate_dirs {
        if repos.len() >= MAX_LOCAL_REPOS {
            break;
        }
        if !dir.is_dir() {
            continue;
        }
        let Some(dir_str) = dir.to_str() else {
            continue;
        };
        let Some(root) = hangar_workspace::worktrees::repo_root_of(dir_str) else {
            continue;
        };
        let main_root = hangar_workspace::worktrees::main_repo_of(&root);
        let root_path = PathBuf::from(&main_root);
        let canon = std::fs::canonicalize(&root_path).unwrap_or(root_path);
        if seen_roots.insert(canon.clone()) {
            repos.push(canon);
        }
    }
    repos
}

async fn discover_remotes(
    candidate_dirs: Vec<PathBuf>,
    deadline: Instant,
) -> Option<(Vec<String>, Vec<(String, String)>)> {
    // Pasta em disco que não responde seguraria a resposta: a espera cabe no orçamento, e o vencimento é falha.
    let Ok(joined) = tokio::time::timeout(
        deadline.saturating_duration_since(Instant::now()),
        tokio::task::spawn_blocking(move || resolve_main_repos_blocking(candidate_dirs)),
    )
    .await
    else {
        tracing::warn!(code = "central_repo_discovery_timeout", "central ci_pipelines: leitura dos repositórios expirou");
        return None;
    };
    let repos = joined.unwrap_or_default();
    let timeout = deadline.saturating_duration_since(Instant::now()).min(GIT_TIMEOUT);
    let urls = join_all(repos.iter().map(|repo| git_origin_url(repo, timeout))).await;

    let mut gh_repos: Vec<String> = Vec::new();
    let mut gl_repos: Vec<(String, String)> = Vec::new();
    let mut seen_gh: HashSet<String> = HashSet::new();
    let mut seen_gl: HashSet<String> = HashSet::new();

    for url in urls.into_iter().flatten() {
        match parse_remote_url(&url) {
            Some(RemoteRepo::GitHub(slug)) if seen_gh.insert(slug.clone()) => gh_repos.push(slug),
            Some(RemoteRepo::GitLab { host, path }) if seen_gl.insert(format!("{host}/{path}")) => {
                gl_repos.push((host, path));
            }
            _ => {}
        }
    }
    Some((gh_repos, gl_repos))
}

async fn git_origin_url(repo: &Path, timeout: Duration) -> Option<String> {
    if timeout.is_zero() {
        return None;
    }
    let out = tokio::time::timeout(
        timeout,
        Command::new("git")
            .env("GIT_TERMINAL_PROMPT", "0")
            .kill_on_drop(true)
            .arg("-C")
            .arg(repo)
            .args(["remote", "get-url", "origin"])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!url.is_empty()).then_some(url)
}

async fn gh_api(endpoint: &str, timeout: Duration) -> Result<Vec<u8>, CliErr> {
    if timeout.is_zero() {
        return Err(CliErr::Failed);
    }
    let output = match tokio::time::timeout(
        timeout,
        Command::new("gh")
            .env("GH_PROMPT_DISABLED", "1")
            .kill_on_drop(true)
            .args(["api", "--", endpoint])
            .output(),
    )
    .await
    {
        Ok(Ok(out)) => out,
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => return Err(CliErr::Unavailable),
        Ok(Err(_)) | Err(_) => return Err(CliErr::Failed),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
        if stderr.contains("not logged")
            || stderr.contains("gh auth login")
            || stderr.contains("401")
            || stderr.contains("unauthorized")
        {
            return Err(CliErr::Unavailable);
        }
        return Err(CliErr::Failed);
    }
    Ok(output.stdout)
}

async fn glab_api(endpoint: &str, hostname: Option<&str>, timeout: Duration) -> Result<Vec<u8>, CliErr> {
    if timeout.is_zero() {
        return Err(CliErr::Failed);
    }
    let mut cmd = Command::new("glab");
    cmd.env("GLAB_CHECK_UPDATE", "false")
        .env("NO_PROMPT", "1")
        .kill_on_drop(true)
        .arg("api");
    if let Some(host) = hostname.filter(|h| is_valid_host(h)) {
        cmd.args(["--hostname", host]);
    }
    cmd.args(["--", endpoint]);

    let output = match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => return Err(CliErr::Unavailable),
        Ok(Err(_)) | Err(_) => return Err(CliErr::Failed),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
        if stderr.contains("not logged")
            || stderr.contains("glab auth login")
            || stderr.contains("401")
            || stderr.contains("unauthorized")
            || stderr.contains("no token")
            || stderr.contains("not configured")
        {
            return Err(CliErr::Unavailable);
        }
        return Err(CliErr::Failed);
    }
    Ok(output.stdout)
}

#[derive(Debug)]
enum CliErr {
    Unavailable,
    Failed,
}

async fn fetch_github_runs(local_repos: &[String], deadline: Instant) -> ProviderOutcome {
    let repos: Vec<String> = if !local_repos.is_empty() {
        local_repos.iter().take(MAX_PER_PROVIDER).cloned().collect()
    } else {
        let timeout = deadline.saturating_duration_since(Instant::now()).min(CLI_TIMEOUT);
        match gh_api("user/repos?sort=pushed&per_page=3", timeout).await {
            Ok(bytes) => serde_json::from_slice::<Vec<GhUserRepo>>(&bytes)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|r| parse_github_slug(&r.full_name))
                .collect(),
            Err(CliErr::Unavailable) => return ProviderOutcome::Unavailable,
            Err(CliErr::Failed) => return ProviderOutcome::Failed,
        }
    };

    if repos.is_empty() {
        return ProviderOutcome::Ok(Vec::new());
    }

    let timeout = deadline.saturating_duration_since(Instant::now()).min(CLI_TIMEOUT);
    let results = join_all(repos.into_iter().map(|slug| async move {
        let ep = format!("repos/{slug}/actions/runs?per_page=3");
        (slug, gh_api(&ep, timeout).await)
    }))
    .await;

    let mut entries = Vec::new();
    let mut any_ok = false;
    let mut any_unavailable = false;
    for (slug, res) in results {
        match res {
            Ok(bytes) => {
                any_ok = true;
                if let Ok(resp) = serde_json::from_slice::<GhRunsResponse>(&bytes) {
                    let short = slug.rsplit('/').next().unwrap_or(&slug).to_owned();
                    for run in resp.workflow_runs {
                        entries.push(map_gh_run(&short, run));
                    }
                }
            }
            Err(CliErr::Unavailable) => any_unavailable = true,
            Err(CliErr::Failed) => {}
        }
    }

    if any_ok {
        ProviderOutcome::Ok(entries)
    } else if any_unavailable {
        ProviderOutcome::Unavailable
    } else {
        ProviderOutcome::Failed
    }
}

async fn fetch_gitlab_pipelines(
    local_repos: &[(String, String)],
    deadline: Instant,
) -> ProviderOutcome {
    let targets: Vec<(Option<String>, String, String)> = if !local_repos.is_empty() {
        local_repos
            .iter()
            .take(MAX_PER_PROVIDER)
            .map(|(host, path)| (Some(host.clone()), encode_gl_path(path), short_repo_name(path)))
            .collect()
    } else {
        let timeout = deadline.saturating_duration_since(Instant::now()).min(CLI_TIMEOUT);
        match glab_api(
            "projects?membership=true&order_by=last_activity_at&per_page=3",
            None,
            timeout,
        )
        .await
        {
            Ok(bytes) => serde_json::from_slice::<Vec<GlProject>>(&bytes)
                .unwrap_or_default()
                .into_iter()
                .map(|p| (None, p.id.to_string(), short_repo_name(&p.path_with_namespace)))
                .collect(),
            Err(CliErr::Unavailable) => return ProviderOutcome::Unavailable,
            Err(CliErr::Failed) => return ProviderOutcome::Failed,
        }
    };

    if targets.is_empty() {
        return ProviderOutcome::Ok(Vec::new());
    }

    let timeout = deadline.saturating_duration_since(Instant::now()).min(CLI_TIMEOUT);
    let results = join_all(targets.into_iter().map(|(host, proj_ref, short)| async move {
        let ep = format!("projects/{proj_ref}/pipelines?per_page=3");
        (short, glab_api(&ep, host.as_deref(), timeout).await)
    }))
    .await;

    let mut entries = Vec::new();
    let mut any_ok = false;
    let mut any_unavailable = false;
    for (short, res) in results {
        match res {
            Ok(bytes) => {
                any_ok = true;
                if let Ok(list) = serde_json::from_slice::<Vec<GlPipeline>>(&bytes) {
                    for pipe in list {
                        entries.push(map_gl_pipeline(&short, pipe));
                    }
                }
            }
            Err(CliErr::Unavailable) => any_unavailable = true,
            Err(CliErr::Failed) => {}
        }
    }

    if any_ok {
        ProviderOutcome::Ok(entries)
    } else if any_unavailable {
        ProviderOutcome::Unavailable
    } else {
        ProviderOutcome::Failed
    }
}

fn map_gh_run(repo: &str, run: GhWorkflowRun) -> PipelineEntry {
    let (badge, tone) = classify_gh_status(&run.status, run.conclusion.as_deref());
    let updated_ts = parse_iso_ts(&run.updated_at).unwrap_or(0);
    let label = if run.name.trim().is_empty() {
        "Workflow".to_owned()
    } else {
        run.name.trim().to_owned()
    };
    PipelineEntry {
        provider: "GitHub",
        repo: repo.to_owned(),
        label,
        branch: run.head_branch.unwrap_or_default(),
        badge,
        tone,
        updated_ts,
        url: run.html_url,
    }
}

fn map_gl_pipeline(repo: &str, pipe: GlPipeline) -> PipelineEntry {
    let (badge, tone) = classify_gl_status(&pipe.status);
    let updated_ts = parse_iso_ts(&pipe.updated_at).unwrap_or(0);
    PipelineEntry {
        provider: "GitLab",
        repo: repo.to_owned(),
        label: format!("#{}", pipe.id),
        branch: pipe.git_ref,
        badge,
        tone,
        updated_ts,
        url: pipe.web_url,
    }
}

fn classify_gh_status(status: &str, conclusion: Option<&str>) -> (&'static str, WidgetTone) {
    match status {
        "queued" | "in_progress" | "waiting" | "pending" | "requested" => {
            ("rodando", WidgetTone::Accent)
        }
        "completed" => match conclusion.unwrap_or("") {
            "success" => ("verde", WidgetTone::Ok),
            "failure" | "timed_out" | "startup_failure" | "action_required" => {
                ("falhou", WidgetTone::Bad)
            }
            "cancelled" | "skipped" | "neutral" | "stale" => ("cancelado", WidgetTone::Neutral),
            _ => ("pendente", WidgetTone::Warn),
        },
        _ => ("pendente", WidgetTone::Neutral),
    }
}

fn classify_gl_status(status: &str) -> (&'static str, WidgetTone) {
    match status {
        "success" => ("verde", WidgetTone::Ok),
        "failed" => ("falhou", WidgetTone::Bad),
        "running" | "pending" | "preparing" | "created" | "waiting_for_resource" => {
            ("rodando", WidgetTone::Accent)
        }
        "canceled" | "skipped" | "manual" => ("cancelado", WidgetTone::Neutral),
        _ => ("pendente", WidgetTone::Warn),
    }
}

fn is_valid_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

fn is_valid_github_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn is_valid_gitlab_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@'))
}

fn parse_github_slug(raw: &str) -> Option<String> {
    let mut parts = raw.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if !is_valid_github_segment(owner) || !is_valid_github_segment(repo) {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

fn parse_remote_url(raw: &str) -> Option<RemoteRepo> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let without_slash = trimmed.trim_end_matches('/');
    let cleaned = without_slash.strip_suffix(".git").unwrap_or(without_slash);

    let (host, path) = if let Some(rest) = cleaned.strip_prefix("git@") {
        let (h, p) = rest.split_once(':')?;
        (h.to_ascii_lowercase(), p.trim_start_matches('/').to_owned())
    } else if let Some(rest) = cleaned
        .strip_prefix("https://")
        .or_else(|| cleaned.strip_prefix("http://"))
        .or_else(|| cleaned.strip_prefix("ssh://"))
    {
        // Separa primeiro autoridade e caminho para nunca confundir `@` no caminho do repositório.
        let (authority, p) = rest.split_once('/')?;
        let host_port = authority.rsplit_once('@').map_or(authority, |(_, after)| after);
        let h = host_port
            .split(':')
            .next()
            .unwrap_or(host_port)
            .to_ascii_lowercase();
        (h, p.trim_start_matches('/').to_owned())
    } else {
        return None;
    };

    if !is_valid_host(&host) || path.is_empty() {
        return None;
    }
    if host == "github.com" {
        return parse_github_slug(&path).map(RemoteRepo::GitHub);
    }
    // Restringe a detecção de GitLab a hosts que claramente sejam GitLab para não sequestrar remotes Bitbucket/Gitea.
    if host == "gitlab.com" || host.contains("gitlab") {
        let segments: Vec<&str> = path.split('/').collect();
        if segments.len() >= 2 && segments.iter().all(|s| is_valid_gitlab_segment(s)) {
            return Some(RemoteRepo::GitLab { host, path });
        }
    }
    None
}

fn encode_gl_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 8);
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

fn short_repo_name(path: &str) -> String {
    path.rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_owned()
}

fn parse_iso_ts(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw).ok().map(|dt| dt.timestamp())
}

fn relative_age(now_ts: i64, ts: i64) -> String {
    if ts <= 0 {
        return "—".to_owned();
    }
    let diff = now_ts.saturating_sub(ts);
    if diff < 60 {
        "agora".to_owned()
    } else if diff < 3600 {
        format!("há {} min", diff / 60)
    } else if diff < 86400 {
        format!("há {} h", diff / 3600)
    } else {
        format!("há {} d", diff / 86400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_and_gitlab_remotes_from_ssh_and_https() {
        assert_eq!(
            parse_remote_url("git@github.com:org/hangar.git"),
            Some(RemoteRepo::GitHub("org/hangar".into()))
        );
        assert_eq!(
            parse_remote_url("https://github.com/org/hangar.git"),
            Some(RemoteRepo::GitHub("org/hangar".into()))
        );
        assert_eq!(
            parse_remote_url("git@gitlab.example.com:team/sub/service.git"),
            Some(RemoteRepo::GitLab {
                host: "gitlab.example.com".into(),
                path: "team/sub/service".into(),
            })
        );
        assert_eq!(
            parse_remote_url("ssh://git@gitlab.example.com:2222/team/@scope/app.git"),
            Some(RemoteRepo::GitLab {
                host: "gitlab.example.com".into(),
                path: "team/@scope/app".into(),
            })
        );
    }

    #[test]
    fn rejects_path_traversal_queries_extra_segments_and_non_gitlab_hosts() {
        assert_eq!(parse_remote_url("https://github.com/../../user/keys"), None);
        assert_eq!(parse_remote_url("https://github.com/org/repo?param=1"), None);
        assert_eq!(parse_remote_url("https://github.com/org/repo#frag"), None);
        assert_eq!(parse_remote_url("https://github.com/org/repo/extra"), None);
        assert_eq!(parse_remote_url("https://github.com/org/repo%2Fkeys"), None);
        assert_eq!(parse_remote_url("https://bitbucket.org/team/repo.git"), None);
        assert_eq!(parse_remote_url("https://codeberg.org/team/repo.git"), None);
        assert_eq!(parse_github_slug("../evil"), None);
        assert_eq!(parse_github_slug("org/repo?x=1"), None);
    }

    #[test]
    fn classifies_github_and_gitlab_statuses() {
        assert_eq!(classify_gh_status("in_progress", None), ("rodando", WidgetTone::Accent));
        assert_eq!(classify_gh_status("completed", Some("success")), ("verde", WidgetTone::Ok));
        assert_eq!(classify_gh_status("completed", Some("failure")), ("falhou", WidgetTone::Bad));
        assert_eq!(classify_gl_status("running"), ("rodando", WidgetTone::Accent));
        assert_eq!(classify_gl_status("success"), ("verde", WidgetTone::Ok));
        assert_eq!(classify_gl_status("failed"), ("falhou", WidgetTone::Bad));
    }

    #[test]
    fn encodes_gitlab_project_path_for_api() {
        assert_eq!(encode_gl_path("team/sub/api"), "team%2Fsub%2Fapi");
    }
}
