//! Provedor do widget "Worktrees & Branches": lê repositórios recentes do Hangar via `git`
//! para listar worktrees ativas, branch, arquivos modificados e diferença de commits vs upstream.
use chrono::Utc;
use hangar_api::central::{
    ListItem, StatusTile, WidgetBlock, WidgetSnapshot, WidgetStatus, WidgetTone,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::process::Command;

pub const ID: &str = "git-worktrees";
pub const TTL_SECS: u64 = 45;
const CMD_TIMEOUT: Duration = Duration::from_secs(4);
const TOTAL_BUDGET: Duration = Duration::from_secs(10);
const MAX_REPOS: usize = 8;
const MAX_WORKTREES: usize = 16;
const LIST_LIMIT: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedWorktree {
    path: PathBuf,
    branch: String,
    detached: bool,
    bare: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ParsedStatus {
    branch: Option<String>,
    ahead: u32,
    behind: u32,
    dirty_count: usize,
}

#[derive(Clone, Debug)]
struct WorktreeEntry {
    repo_name: String,
    wt_name: String,
    is_main: bool,
    branch: String,
    ahead: u32,
    behind: u32,
    dirty_count: usize,
    status_failed: bool,
}

impl WorktreeEntry {
    fn pending(&self) -> bool {
        self.dirty_count > 0 || self.ahead > 0 || self.behind > 0
    }
}

/// Descobre repositórios principais (normalizando worktrees ligadas) fora das threads do executor Tokio.
fn resolve_main_repos_blocking(candidate_dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut repos: Vec<PathBuf> = Vec::new();
    let mut seen_repos: HashSet<PathBuf> = HashSet::new();
    for dir in candidate_dirs {
        if repos.len() >= MAX_REPOS {
            break;
        }
        if !dir.is_dir() {
            continue;
        }
        let Some(dir_str) = dir.to_str() else {
            continue;
        };
        if let Some(root) = hangar_workspace::worktrees::repo_root_of(dir_str) {
            let main_root = hangar_workspace::worktrees::main_repo_of(&root);
            let root_path = PathBuf::from(&main_root);
            let canonical = std::fs::canonicalize(&root_path).unwrap_or(root_path);
            if seen_repos.insert(canonical.clone()) {
                repos.push(canonical);
            }
        }
    }
    repos
}

pub async fn fetch(candidate_dirs: Vec<PathBuf>) -> WidgetSnapshot {
    let now_ts = Utc::now().timestamp();
    let deadline = Instant::now() + TOTAL_BUDGET;
    // Pasta em disco que não responde seguraria a resposta: a espera cabe no orçamento, e o vencimento é falha.
    let Ok(joined) = tokio::time::timeout(
        deadline.saturating_duration_since(Instant::now()),
        tokio::task::spawn_blocking(move || resolve_main_repos_blocking(candidate_dirs)),
    )
    .await
    else {
        tracing::warn!(code = "central_repo_discovery_timeout", "central git_worktrees: leitura dos repositórios expirou");
        return error_snapshot("Não foi possível ler os repositórios recentes agora.");
    };
    let repos = joined.unwrap_or_default();

    if repos.is_empty() {
        return build_snapshot(now_ts, 0, Vec::new());
    }

    let mut entries: Vec<WorktreeEntry> = Vec::new();
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let mut git_missing = false;
    let mut listed_any = false;
    let mut status_failures = 0usize;

    for repo_root in &repos {
        if entries.len() >= MAX_WORKTREES || Instant::now() >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let out = match run_git(repo_root, &["worktree", "list", "--porcelain"], remaining.min(CMD_TIMEOUT)).await {
            Ok(text) => text,
            Err(GitErr::NotFound) => {
                git_missing = true;
                break;
            }
            Err(GitErr::Other) => {
                tracing::warn!(code = "central_git_worktree_list_failed", "central git_worktrees: git worktree list falhou ou expirou");
                continue;
            }
        };
        listed_any = true;

        let repo_name = folder_name(repo_root);
        let parsed = parse_worktree_list_porcelain(&out);
        for (idx, wt) in parsed.into_iter().enumerate() {
            if wt.bare || entries.len() >= MAX_WORKTREES || Instant::now() >= deadline {
                continue;
            }
            // Worktree em disco que não responde: a espera também cabe no orçamento, e o vencimento é falha.
            let probe = async {
                let canon = tokio::fs::canonicalize(&wt.path)
                    .await
                    .unwrap_or_else(|_| wt.path.clone());
                let is_dir = tokio::fs::metadata(&canon)
                    .await
                    .is_ok_and(|m| m.is_dir());
                (canon, is_dir)
            };
            let Ok((canon, is_dir)) =
                tokio::time::timeout(deadline.saturating_duration_since(Instant::now()), probe).await
            else {
                tracing::warn!(code = "central_repo_discovery_timeout", "central git_worktrees: leitura da worktree expirou");
                return error_snapshot("Não foi possível ler as worktrees agora.");
            };
            if !is_dir || !seen_paths.insert(canon.clone()) {
                continue;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let (status, status_failed) = match run_git(
                &canon,
                &["status", "--porcelain=v1", "--branch", "--untracked-files=normal"],
                remaining.min(CMD_TIMEOUT),
            )
            .await
            {
                Ok(text) => (parse_git_status_porcelain(&text), false),
                Err(_) => {
                    status_failures += 1;
                    (ParsedStatus::default(), true)
                }
            };

            let branch = status
                .branch
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| if wt.detached { "HEAD (solto)".to_owned() } else { wt.branch });
            entries.push(WorktreeEntry {
                repo_name: repo_name.clone(),
                wt_name: folder_name(&canon),
                is_main: idx == 0,
                branch,
                ahead: status.ahead,
                behind: status.behind,
                dirty_count: status.dirty_count,
                status_failed,
            });
        }
    }

    if git_missing {
        return WidgetSnapshot {
            id: ID.to_owned(),
            title: "Worktrees & Branches".to_owned(),
            source: "git".to_owned(),
            plugin: false,
            status: WidgetStatus::Unavailable,
            message: Some("CLI `git` não encontrado nesta máquina.".to_owned()),
            fetched_at: Some(now_ts),
            ttl_secs: TTL_SECS,
            stale: false,
            refresh_error: None,
            blocks: Vec::new(),
        };
    }

    if !listed_any {
        // Nenhuma listagem terminou: `Error` preserva o último retrato bom em vez de gravar uma lista vazia.
        return error_snapshot("Não foi possível listar as worktrees agora.");
    }
    if status_failures > 0 {
        tracing::warn!(
            code = "central_git_status_failed",
            count = status_failures,
            "central git_worktrees: git status falhou ou expirou"
        );
    }

    entries.sort_by(|a, b| {
        b.pending()
            .cmp(&a.pending())
            .then_with(|| a.status_failed.cmp(&b.status_failed))
            .then_with(|| b.dirty_count.cmp(&a.dirty_count))
            .then_with(|| a.repo_name.cmp(&b.repo_name))
            .then_with(|| a.wt_name.cmp(&b.wt_name))
    });

    build_snapshot(now_ts, repos.len(), entries)
}

/// Falha da coleta: o serviço guarda o último retrato bom e só marca a tentativa.
pub fn error_snapshot(message: &str) -> WidgetSnapshot {
    WidgetSnapshot {
        id: ID.to_owned(),
        title: "Worktrees & Branches".to_owned(),
        source: "git".to_owned(),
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

fn build_snapshot(now_ts: i64, repo_count: usize, entries: Vec<WorktreeEntry>) -> WidgetSnapshot {
    let total = entries.len();
    let pending_total = entries.iter().filter(|e| e.pending()).count();

    let blocks = if entries.is_empty() {
        Vec::new()
    } else {
        let tiles = vec![
            StatusTile {
                label: "Worktrees".to_owned(),
                value: total.to_string(),
                detail: None,
                tone: WidgetTone::Neutral,
            },
            StatusTile {
                label: "Pendentes".to_owned(),
                value: pending_total.to_string(),
                detail: None,
                tone: if pending_total > 0 { WidgetTone::Warn } else { WidgetTone::Ok },
            },
            StatusTile {
                label: "Repos".to_owned(),
                value: repo_count.to_string(),
                detail: None,
                tone: WidgetTone::Accent,
            },
        ];

        let items: Vec<ListItem> = entries
            .into_iter()
            .take(LIST_LIMIT)
            .map(entry_to_list_item)
            .collect();

        vec![WidgetBlock::StatusGrid { items: tiles }, WidgetBlock::List { items }]
    };

    WidgetSnapshot {
        id: ID.to_owned(),
        title: "Worktrees & Branches".to_owned(),
        source: "git".to_owned(),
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

fn entry_to_list_item(e: WorktreeEntry) -> ListItem {
    let title = if e.is_main || e.wt_name == e.repo_name {
        e.repo_name.clone()
    } else {
        format!("{} / {}", e.repo_name, e.wt_name)
    };
    // Sem leitura do `git status` a linha mostra só a branch: falha de acompanhamento vai ao log, não à tela.
    let (badge, tone, meta) = if e.status_failed {
        (None, WidgetTone::Neutral, None)
    } else {
        let mut parts: Vec<String> = Vec::new();
        if e.dirty_count > 0 {
            parts.push(format!("{} arq.", e.dirty_count));
        }
        if e.ahead > 0 {
            parts.push(format!("↑{}", e.ahead));
        }
        if e.behind > 0 {
            parts.push(format!("↓{}", e.behind));
        }
        if e.dirty_count > 0 {
            (Some("pendente".to_owned()), WidgetTone::Warn, Some(parts.join(" · ")))
        } else if e.ahead > 0 || e.behind > 0 {
            (Some("pendente".to_owned()), WidgetTone::Accent, Some(parts.join(" · ")))
        } else {
            (Some("limpa".to_owned()), WidgetTone::Ok, Some("sincronizada".to_owned()))
        }
    };
    ListItem {
        title,
        subtitle: Some(e.branch),
        badge,
        meta,
        url: None,
        tone,
    }
}

enum GitErr {
    NotFound,
    Other,
}

async fn run_git(dir: &Path, args: &[&str], timeout: Duration) -> Result<String, GitErr> {
    if timeout.is_zero() {
        return Err(GitErr::Other);
    }
    let output = match tokio::time::timeout(
        timeout,
        Command::new("git")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .kill_on_drop(true)
            .arg("-C")
            .arg(dir)
            .args(args)
            .output(),
    )
    .await
    {
        Ok(Ok(out)) => out,
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => return Err(GitErr::NotFound),
        Ok(Err(_)) | Err(_) => return Err(GitErr::Other),
    };
    if !output.status.success() {
        return Err(GitErr::Other);
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn parse_worktree_list_porcelain(raw: &str) -> Vec<ParsedWorktree> {
    let mut out = Vec::new();
    let mut current: Option<ParsedWorktree> = None;
    for line in raw.lines() {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.is_empty() {
            if let Some(wt) = current.take() {
                out.push(wt);
            }
            continue;
        }
        if let Some(path) = trimmed.strip_prefix("worktree ") {
            if let Some(wt) = current.take() {
                out.push(wt);
            }
            current = Some(ParsedWorktree {
                path: PathBuf::from(path),
                branch: String::new(),
                detached: false,
                bare: false,
            });
        } else if let Some(wt) = current.as_mut() {
            if let Some(branch) = trimmed.strip_prefix("branch ") {
                wt.branch = branch
                    .strip_prefix("refs/heads/")
                    .unwrap_or(branch)
                    .to_owned();
            } else if trimmed == "detached" {
                wt.detached = true;
            } else if trimmed == "bare" {
                wt.bare = true;
            }
        }
    }
    if let Some(wt) = current {
        out.push(wt);
    }
    out
}

fn parse_git_status_porcelain(raw: &str) -> ParsedStatus {
    let mut result = ParsedStatus::default();
    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(header) = line.strip_prefix("## ") {
            let (branch_part, bracket) = match header.split_once(" [") {
                Some((left, right)) => (left, Some(right.trim_end_matches(']'))),
                None => (header, None),
            };
            let clean_branch = branch_part
                .strip_prefix("No commits yet on ")
                .unwrap_or(branch_part)
                .split("...")
                .next()
                .unwrap_or(branch_part)
                .trim();
            if !clean_branch.is_empty() && !clean_branch.starts_with("HEAD (") {
                result.branch = Some(clean_branch.to_owned());
            }
            if let Some(meta) = bracket {
                for chunk in meta.split(',') {
                    let chunk = chunk.trim();
                    if let Some(n) = chunk.strip_prefix("ahead ") {
                        result.ahead = n.trim().parse().unwrap_or(0);
                    } else if let Some(n) = chunk.strip_prefix("behind ") {
                        result.behind = n.trim().parse().unwrap_or(0);
                    }
                }
            }
        } else if !line.trim().is_empty() {
            result.dirty_count += 1;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_worktree_list_with_main_linked_detached_and_bare() {
        let sample = "\
worktree /repo/main
HEAD 1111111111111111111111111111111111111111
branch refs/heads/main

worktree /repo/feat-a
HEAD 2222222222222222222222222222222222222222
branch refs/heads/feat/widgets

worktree /repo/detached
HEAD 3333333333333333333333333333333333333333
detached

worktree /repo/bare.git
bare
";
        let list = parse_worktree_list_porcelain(sample);
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].branch, "main");
        assert!(!list[0].detached);
        assert_eq!(list[1].branch, "feat/widgets");
        assert!(list[2].detached);
        assert!(list[3].bare);
    }

    #[test]
    fn parses_git_status_porcelain_ahead_behind_and_dirty_files() {
        let sample = "\
## feat/849-pack...origin/feat/849-pack [ahead 3, behind 1]
 M src/main.rs
A  src/new.rs
?? notes.txt
";
        let st = parse_git_status_porcelain(sample);
        assert_eq!(st.branch.as_deref(), Some("feat/849-pack"));
        assert_eq!(st.ahead, 3);
        assert_eq!(st.behind, 1);
        assert_eq!(st.dirty_count, 3);
    }

    #[test]
    fn parses_git_status_porcelain_initial_branch_without_upstream() {
        let sample = "## No commits yet on main\n?? README.md\n";
        let st = parse_git_status_porcelain(sample);
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert_eq!(st.ahead, 0);
        assert_eq!(st.behind, 0);
        assert_eq!(st.dirty_count, 1);
    }

    #[test]
    fn failed_status_is_never_marked_clean() {
        let item = entry_to_list_item(WorktreeEntry {
            repo_name: "hangar".into(),
            wt_name: "hangar".into(),
            is_main: true,
            branch: "main".into(),
            ahead: 0,
            behind: 0,
            dirty_count: 0,
            status_failed: true,
        });
        assert_eq!(item.badge, None);
        assert_eq!(item.meta, None);
        assert_eq!(item.subtitle.as_deref(), Some("main"));
        assert_eq!(item.tone, WidgetTone::Neutral);
    }
}
