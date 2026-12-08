//! Provedor do widget "GitHub · Atividade": autodetectado via `gh`, sem token manual.
use chrono::{Duration as ChronoDuration, Utc};
use hangar_api::central::{ListItem, WidgetBlock, WidgetSnapshot, WidgetStatus, WidgetTone};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::process::Command;

pub const ID: &str = "github-activity";
pub const TTL_SECS: u64 = 4 * 60;
const CMD_TIMEOUT: Duration = Duration::from_secs(9);

const GRAPHQL_QUERY: &str = r#"
query($from: DateTime!, $to: DateTime!) {
  viewer {
    login
    contributionsCollection(from: $from, to: $to) {
      totalCommitContributions
      totalRepositoriesWithContributedCommits
      commitContributionsByRepository(maxRepositories: 50) {
        contributions(first: 100) {
          nodes {
            occurredAt
            commitCount
          }
        }
      }
    }
    pullRequests(states: OPEN, first: 6, orderBy: {field: UPDATED_AT, direction: DESC}) {
      totalCount
      nodes {
        number
        title
        url
        isDraft
        reviewDecision
        repository { nameWithOwner }
        commits(last: 1) {
          nodes {
            commit {
              statusCheckRollup { state }
            }
          }
        }
      }
    }
  }
}
"#;

#[derive(Deserialize)]
struct GraphQlEnvelope {
    data: Option<GraphQlData>,
}

#[derive(Deserialize)]
struct GraphQlData {
    viewer: Option<Viewer>,
}

#[derive(Deserialize)]
struct Viewer {
    login: String,
    #[serde(rename = "contributionsCollection")]
    contributions: ContributionsCollection,
    #[serde(rename = "pullRequests")]
    pull_requests: PullRequests,
}

#[derive(Deserialize)]
struct ContributionsCollection {
    #[serde(rename = "totalCommitContributions", default)]
    total_commits: u64,
    #[serde(rename = "totalRepositoriesWithContributedCommits", default)]
    total_repos: u64,
    #[serde(rename = "commitContributionsByRepository", default)]
    by_repo: Vec<RepoCommitContributions>,
}

#[derive(Deserialize)]
struct RepoCommitContributions {
    contributions: CommitConnection,
}

#[derive(Deserialize)]
struct CommitConnection {
    #[serde(default)]
    nodes: Vec<Option<CommitNode>>,
}

#[derive(Deserialize)]
struct CommitNode {
    #[serde(rename = "occurredAt")]
    occurred_at: String,
    #[serde(rename = "commitCount", default)]
    commit_count: u64,
}

#[derive(Deserialize)]
struct PullRequests {
    #[serde(rename = "totalCount", default)]
    total_count: u64,
    #[serde(default)]
    nodes: Vec<Option<PullRequestNode>>,
}

#[derive(Deserialize)]
struct PullRequestNode {
    number: u64,
    title: String,
    url: String,
    #[serde(rename = "isDraft", default)]
    is_draft: bool,
    #[serde(rename = "reviewDecision")]
    review_decision: Option<String>,
    repository: RepoRef,
    commits: Option<PrCommits>,
}

#[derive(Deserialize)]
struct RepoRef {
    #[serde(rename = "nameWithOwner")]
    name_with_owner: String,
}

#[derive(Deserialize)]
struct PrCommits {
    #[serde(default)]
    nodes: Vec<Option<PrCommitNode>>,
}

#[derive(Deserialize)]
struct PrCommitNode {
    commit: PrCommitInner,
}

#[derive(Deserialize)]
struct PrCommitInner {
    #[serde(rename = "statusCheckRollup")]
    rollup: Option<StatusRollup>,
}

#[derive(Deserialize)]
struct StatusRollup {
    state: Option<String>,
}

pub async fn fetch() -> WidgetSnapshot {
    let now = Utc::now();
    let now_ts = now.timestamp();
    let from = (now - ChronoDuration::days(6)).format("%Y-%m-%dT00:00:00Z").to_string();
    let to = now.format("%Y-%m-%dT23:59:59Z").to_string();

    let output = match tokio::time::timeout(
        CMD_TIMEOUT,
        Command::new("gh")
            .env("GH_PROMPT_DISABLED", "1")
            .kill_on_drop(true)
            .args([
                "api",
                "graphql",
                "-f",
                &format!("query={GRAPHQL_QUERY}"),
                "-f",
                &format!("from={from}"),
                "-f",
                &format!("to={to}"),
            ])
            .output(),
    )
    .await
    {
        Ok(Ok(out)) => out,
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            return unavailable("CLI `gh` não encontrado nesta máquina.", now_ts);
        }
        Ok(Err(err)) => {
            tracing::warn!(kind = ?err.kind(), "central github_activity falhou ao executar gh");
            return errored("Não foi possível executar o CLI `gh` agora.".to_owned(), now_ts);
        }
        Err(_) => {
            tracing::warn!(timeout_secs = CMD_TIMEOUT.as_secs(), "central github_activity expirou");
            return errored("Consulta ao GitHub expirou.".to_owned(), now_ts);
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return classify_gh_failure(&stderr, output.status.code(), now_ts);
    }

    match parse_graphql(&output.stdout, now.date_naive(), now_ts) {
        Ok(snap) => snap,
        Err(reason) => {
            tracing::warn!(reason = reason, "central github_activity resposta inválida");
            errored("Resposta inesperada do GitHub.".to_owned(), now_ts)
        }
    }
}

fn classify_gh_failure(stderr: &str, exit_code: Option<i32>, now_ts: i64) -> WidgetSnapshot {
    let low = stderr.to_lowercase();
    if low.contains("not logged")
        || low.contains("gh auth login")
        || low.contains("authentication")
        || low.contains("401")
        || low.contains("no github hosts")
    {
        return unavailable(
            "Autentique o CLI `gh` (`gh auth login`) para ver seus commits e PRs.",
            now_ts,
        );
    }
    tracing::warn!(exit_code = ?exit_code, "central github_activity falhou na chamada gh");
    let msg = match exit_code {
        Some(code) => format!("Falha ao consultar GitHub via `gh` (código de saída {code})."),
        None => "Falha ao consultar GitHub via `gh`.".to_owned(),
    };
    errored(msg, now_ts)
}

fn parse_graphql(bytes: &[u8], today: chrono::NaiveDate, now_ts: i64) -> Result<WidgetSnapshot, &'static str> {
    let env: GraphQlEnvelope = serde_json::from_slice(bytes).map_err(|_| "json_invalid")?;
    let viewer = env.data.and_then(|d| d.viewer).ok_or("viewer_missing")?;

    let mut by_day: BTreeMap<String, u64> = BTreeMap::new();
    for repo in &viewer.contributions.by_repo {
        for node in repo.contributions.nodes.iter().flatten() {
            if let Some(day) = node.occurred_at.get(0..10) {
                *by_day.entry(day.to_owned()).or_default() += node.commit_count;
            }
        }
    }
    let series: Vec<f64> = (0..7)
        .rev()
        .map(|offset| {
            let key = (today - ChronoDuration::days(offset)).format("%Y-%m-%d").to_string();
            by_day.get(&key).copied().unwrap_or(0) as f64
        })
        .collect();
    let commits_val = viewer.contributions.total_commits;
    // A série cobre só os repositórios que a consulta trouxe; o total é global.
    let window_label = if viewer.contributions.total_repos > viewer.contributions.by_repo.len() as u64 {
        "últimos 7 dias (parcial)".to_owned()
    } else {
        "últimos 7 dias".to_owned()
    };

    let mut blocks = vec![WidgetBlock::MetricSpark {
        value: format!("{commits_val} commits"),
        secondary: Some(format!("@{}", viewer.login)),
        series,
        footer: vec![
            window_label,
            format!("{} PRs abertos", viewer.pull_requests.total_count),
        ],
    }];

    let open_prs: Vec<PullRequestNode> = viewer.pull_requests.nodes.into_iter().flatten().collect();
    if open_prs.is_empty() {
        blocks.push(WidgetBlock::Notice {
            text: "Nenhum PR aberto seu no momento.".to_owned(),
            tone: WidgetTone::Neutral,
        });
    } else {
        let items = open_prs
            .into_iter()
            .take(5)
            .map(|pr| {
                let ci_state = pr
                    .commits
                    .and_then(|c| c.nodes.into_iter().flatten().last())
                    .and_then(|n| n.commit.rollup)
                    .and_then(|r| r.state);
                let (badge, tone) = pr_badge(pr.is_draft, pr.review_decision.as_deref(), ci_state.as_deref());
                let short_repo = pr
                    .repository
                    .name_with_owner
                    .split('/')
                    .next_back()
                    .unwrap_or(&pr.repository.name_with_owner);
                ListItem {
                    title: pr.title,
                    subtitle: Some(format!("{short_repo} #{}", pr.number)),
                    badge: Some(badge),
                    meta: None,
                    url: Some(pr.url),
                    tone,
                }
            })
            .collect();
        blocks.push(WidgetBlock::List { items });
    }

    Ok(WidgetSnapshot {
        id: ID.to_owned(),
        title: "GitHub · Atividade".to_owned(),
        source: "github".to_owned(),
        plugin: false,
        status: WidgetStatus::Ready,
        message: None,
        fetched_at: Some(now_ts),
        ttl_secs: TTL_SECS,
        stale: false,
        refresh_error: None,
        blocks,
    })
}

fn pr_badge(is_draft: bool, review: Option<&str>, ci: Option<&str>) -> (String, WidgetTone) {
    if is_draft {
        return ("rascunho".to_owned(), WidgetTone::Neutral);
    }
    match ci {
        Some("FAILURE" | "ERROR") => return ("CI falhou".to_owned(), WidgetTone::Bad),
        Some("PENDING" | "EXPECTED") => return ("CI rodando".to_owned(), WidgetTone::Warn),
        _ => {}
    }
    match review {
        Some("APPROVED") => ("aprovado".to_owned(), WidgetTone::Ok),
        Some("CHANGES_REQUESTED") => ("ajustes".to_owned(), WidgetTone::Warn),
        _ => match ci {
            Some("SUCCESS") => ("CI ok".to_owned(), WidgetTone::Ok),
            _ => ("aberto".to_owned(), WidgetTone::Accent),
        },
    }
}

fn unavailable(msg: &str, now_ts: i64) -> WidgetSnapshot {
    WidgetSnapshot {
        id: ID.to_owned(),
        title: "GitHub · Atividade".to_owned(),
        source: "github".to_owned(),
        plugin: false,
        status: WidgetStatus::Unavailable,
        message: Some(msg.to_owned()),
        fetched_at: Some(now_ts),
        ttl_secs: TTL_SECS,
        stale: false,
        refresh_error: None,
        blocks: Vec::new(),
    }
}

fn errored(msg: String, now_ts: i64) -> WidgetSnapshot {
    WidgetSnapshot {
        id: ID.to_owned(),
        title: "GitHub · Atividade".to_owned(),
        source: "github".to_owned(),
        plugin: false,
        status: WidgetStatus::Error,
        message: Some(msg),
        fetched_at: Some(now_ts),
        ttl_secs: 90,
        stale: false,
        refresh_error: None,
        blocks: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_viewer_contributions_and_prs() {
        let payload = br#"{
          "data": {
            "viewer": {
              "login": "octocat",
              "contributionsCollection": {
                "totalCommitContributions": 10,
                "commitContributionsByRepository": [
                  {
                    "contributions": {
                      "nodes": [
                        {"occurredAt": "2026-12-06T12:00:00Z", "commitCount": 4},
                        {"occurredAt": "2026-12-07T09:00:00Z", "commitCount": 3}
                      ]
                    }
                  },
                  {
                    "contributions": {
                      "nodes": [
                        {"occurredAt": "2026-12-07T15:00:00Z", "commitCount": 3}
                      ]
                    }
                  }
                ]
              },
              "pullRequests": {
                "totalCount": 2,
                "nodes": [
                  {
                    "number": 42,
                    "title": "Add widget cache",
                    "url": "https://github.com/acme/app/pull/42",
                    "isDraft": false,
                    "reviewDecision": "APPROVED",
                    "repository": {"nameWithOwner": "acme/app"},
                    "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]}
                  },
                  {
                    "number": 43,
                    "title": "Fix flaky build",
                    "url": "https://github.com/acme/app/pull/43",
                    "isDraft": false,
                    "reviewDecision": null,
                    "repository": {"nameWithOwner": "acme/app"},
                    "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "FAILURE"}}}]}
                  }
                ]
              }
            }
          }
        }"#;
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let snap = parse_graphql(payload, today, 1_700_000_000).unwrap();
        assert_eq!(snap.status, WidgetStatus::Ready);
        assert_eq!(snap.blocks.len(), 2);
        match &snap.blocks[0] {
            WidgetBlock::MetricSpark { value, secondary, series, .. } => {
                assert_eq!(value, "10 commits");
                assert_eq!(secondary.as_deref(), Some("@octocat"));
                assert_eq!(series.len(), 7);
                assert_eq!(series[5], 4.0);
                assert_eq!(series[6], 6.0);
            }
            other => panic!("esperava MetricSpark, veio {other:?}"),
        }
        match &snap.blocks[1] {
            WidgetBlock::List { items } => {
                assert_eq!(items.len(), 2);
                assert_eq!(items[0].badge.as_deref(), Some("aprovado"));
                assert_eq!(items[0].tone, WidgetTone::Ok);
                assert_eq!(items[1].badge.as_deref(), Some("CI falhou"));
                assert_eq!(items[1].tone, WidgetTone::Bad);
            }
            other => panic!("esperava List, veio {other:?}"),
        }
    }

    #[test]
    fn non_commit_activity_keeps_daily_commit_series_at_zero() {
        let payload = br#"{
          "data": {
            "viewer": {
              "login": "octocat",
              "contributionsCollection": {
                "totalCommitContributions": 0,
                "commitContributionsByRepository": []
              },
              "pullRequests": { "totalCount": 0, "nodes": [] }
            }
          }
        }"#;
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let snap = parse_graphql(payload, today, 1_700_000_000).unwrap();
        match &snap.blocks[0] {
            WidgetBlock::MetricSpark { value, series, .. } => {
                assert_eq!(value, "0 commits");
                assert!(series.iter().all(|&v| v == 0.0));
            }
            other => panic!("esperava MetricSpark, veio {other:?}"),
        }
    }

    #[test]
    fn series_is_marked_partial_when_repositories_were_cut() {
        let payload = br#"{
          "data": {
            "viewer": {
              "login": "octocat",
              "contributionsCollection": {
                "totalCommitContributions": 51,
                "totalRepositoriesWithContributedCommits": 51,
                "commitContributionsByRepository": [
                  {"contributions": {"nodes": [{"occurredAt": "2026-12-07T12:00:00Z", "commitCount": 1}]}}
                ]
              },
              "pullRequests": { "totalCount": 0, "nodes": [] }
            }
          }
        }"#;
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let snap = parse_graphql(payload, today, 1_700_000_000).unwrap();
        match &snap.blocks[0] {
            WidgetBlock::MetricSpark { value, footer, .. } => {
                assert_eq!(value, "51 commits");
                assert_eq!(footer[0], "últimos 7 dias (parcial)");
            }
            other => panic!("esperava MetricSpark, veio {other:?}"),
        }
    }

    #[test]
    fn failure_message_never_leaks_raw_stderr() {
        let snap = classify_gh_failure("detalhe_interno_privado_abc internal error", Some(1), 1_700_000_000);
        assert_eq!(snap.status, WidgetStatus::Error);
        let msg = snap.message.unwrap_or_default();
        assert!(!msg.contains("detalhe_interno_privado_abc"));
    }
}
