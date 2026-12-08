//! Provedor do widget "GitHub · Meus commits e PRs" (#837): autodetectado via `gh`, sem token manual.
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
      contributionCalendar {
        weeks {
          contributionDays {
            date
            contributionCount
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
    #[serde(rename = "contributionCalendar")]
    calendar: ContributionCalendar,
}

#[derive(Deserialize)]
struct ContributionCalendar {
    #[serde(default)]
    weeks: Vec<ContributionWeek>,
}

#[derive(Deserialize)]
struct ContributionWeek {
    #[serde(rename = "contributionDays", default)]
    days: Vec<ContributionDay>,
}

#[derive(Deserialize)]
struct ContributionDay {
    date: String,
    #[serde(rename = "contributionCount", default)]
    count: u64,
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
        Ok(Err(err)) => return errored(format!("falha ao chamar `gh`: {err}"), now_ts),
        Err(_) => return errored("tempo esgotado ao consultar GitHub via `gh`.".to_owned(), now_ts),
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let low = stderr.to_lowercase();
        if low.contains("not logged")
            || low.contains("gh auth login")
            || low.contains("authentication")
            || low.contains("401")
            || low.contains("no github hosts")
        {
            return unavailable("Autentique o CLI `gh` (`gh auth login`) para ver seus commits e PRs.", now_ts);
        }
        let msg = if stderr.is_empty() {
            "não foi possível consultar sua conta do GitHub agora.".to_owned()
        } else {
            stderr.lines().next().unwrap_or(&stderr).chars().take(180).collect()
        };
        return errored(msg, now_ts);
    }

    match parse_graphql(&output.stdout, now.date_naive(), now_ts) {
        Ok(snap) => snap,
        Err(err) => errored(err, now_ts),
    }
}

fn parse_graphql(bytes: &[u8], today: chrono::NaiveDate, now_ts: i64) -> Result<WidgetSnapshot, String> {
    let env: GraphQlEnvelope = serde_json::from_slice(bytes)
        .map_err(|e| format!("resposta inesperada do GitHub: {e}"))?;
    let viewer = env
        .data
        .and_then(|d| d.viewer)
        .ok_or_else(|| "não foi possível identificar o usuário autenticado no GitHub.".to_owned())?;

    let mut by_day: BTreeMap<String, f64> = BTreeMap::new();
    for week in &viewer.contributions.calendar.weeks {
        for day in &week.days {
            by_day.insert(day.date.clone(), day.count as f64);
        }
    }
    let series: Vec<f64> = (0..7)
        .rev()
        .map(|offset| {
            let key = (today - ChronoDuration::days(offset)).format("%Y-%m-%d").to_string();
            by_day.get(&key).copied().unwrap_or(0.)
        })
        .collect();
    let commits_val = viewer.contributions.total_commits;

    let mut blocks = vec![WidgetBlock::MetricSpark {
        value: format!("{commits_val} commits"),
        secondary: Some(format!("@{}", viewer.login)),
        series,
        footer: vec![
            "últimos 7 dias".to_owned(),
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
                "totalCommitContributions": 14,
                "contributionCalendar": {
                  "weeks": [{
                    "contributionDays": [
                      {"date": "2026-12-06", "contributionCount": 4},
                      {"date": "2026-12-07", "contributionCount": 6}
                    ]
                  }]
                }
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
                assert_eq!(value, "14 commits");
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
}
