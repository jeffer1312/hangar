//! Provedor do widget "GitLab · Meus commits e MRs" (#838): autodetectado via `glab`, sem token manual.
use chrono::{Duration as ChronoDuration, Utc};
use hangar_api::central::{ListItem, WidgetBlock, WidgetSnapshot, WidgetStatus, WidgetTone};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::process::Command;

pub const ID: &str = "gitlab-activity";
pub const TTL_SECS: u64 = 4 * 60;
const CMD_TIMEOUT: Duration = Duration::from_secs(9);

#[derive(Deserialize)]
struct GitLabUser {
    username: String,
}

#[derive(Deserialize)]
struct GitLabEvent {
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    push_data: Option<GitLabPushData>,
}

#[derive(Deserialize)]
struct GitLabPushData {
    #[serde(default)]
    commit_count: u64,
}

#[derive(Deserialize)]
struct GitLabMr {
    iid: u64,
    title: String,
    web_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    work_in_progress: bool,
    #[serde(default)]
    has_conflicts: bool,
    #[serde(default)]
    detailed_merge_status: Option<String>,
    #[serde(default)]
    references: Option<GitLabRefs>,
}

#[derive(Deserialize)]
struct GitLabRefs {
    #[serde(default)]
    full: Option<String>,
}

enum GlabError {
    Unavailable(String),
    Failed(String),
}

async fn glab_api(endpoint: &str) -> Result<Vec<u8>, GlabError> {
    let output = match tokio::time::timeout(
        CMD_TIMEOUT,
        Command::new("glab")
            .env("GLAB_CHECK_UPDATE", "false")
            .env("NO_PROMPT", "1")
            .kill_on_drop(true)
            .args(["api", endpoint])
            .output(),
    )
    .await
    {
        Ok(Ok(out)) => out,
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(GlabError::Unavailable("CLI `glab` não encontrado nesta máquina.".to_owned()));
        }
        Ok(Err(err)) => return Err(GlabError::Failed(format!("falha ao chamar `glab`: {err}"))),
        Err(_) => return Err(GlabError::Failed("tempo esgotado ao consultar GitLab via `glab`.".to_owned())),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let low = stderr.to_lowercase();
        if low.contains("not logged")
            || low.contains("glab auth login")
            || low.contains("401")
            || low.contains("unauthorized")
            || low.contains("no token")
            || low.contains("not configured")
        {
            return Err(GlabError::Unavailable(
                "Autentique o CLI `glab` (`glab auth login`) para ver seus commits e MRs.".to_owned(),
            ));
        }
        let msg = if stderr.is_empty() {
            "não foi possível consultar o GitLab agora.".to_owned()
        } else {
            stderr.lines().next().unwrap_or(&stderr).chars().take(180).collect()
        };
        return Err(GlabError::Failed(msg));
    }
    Ok(output.stdout)
}

pub async fn fetch() -> WidgetSnapshot {
    let now = Utc::now();
    let now_ts = now.timestamp();
    let after = (now - ChronoDuration::days(7)).format("%Y-%m-%d").to_string();
    let events_ep = format!("events?action=pushed&after={after}&per_page=100");
    let mrs_ep = "merge_requests?scope=created_by_me&state=opened&order_by=updated_at&per_page=20";

    let user_bytes = match glab_api("user").await {
        Ok(bytes) => bytes,
        Err(GlabError::Unavailable(msg)) => return unavailable(msg, now_ts),
        Err(GlabError::Failed(msg)) => return errored(msg, now_ts),
    };
    let user: GitLabUser = match serde_json::from_slice(&user_bytes) {
        Ok(u) => u,
        Err(e) => return errored(format!("resposta inesperada do GitLab: {e}"), now_ts),
    };

    let (events_res, mrs_res) = tokio::join!(glab_api(&events_ep), glab_api(mrs_ep));
    let events_bytes = match events_res {
        Ok(b) => b,
        Err(GlabError::Unavailable(msg)) => return unavailable(msg, now_ts),
        Err(GlabError::Failed(msg)) => return errored(msg, now_ts),
    };
    let mrs_bytes = match mrs_res {
        Ok(b) => b,
        Err(GlabError::Unavailable(msg)) => return unavailable(msg, now_ts),
        Err(GlabError::Failed(msg)) => return errored(msg, now_ts),
    };

    match build_snapshot(&user.username, &events_bytes, &mrs_bytes, now.date_naive(), now_ts) {
        Ok(snap) => snap,
        Err(err) => errored(err, now_ts),
    }
}

fn build_snapshot(
    username: &str,
    events_bytes: &[u8],
    mrs_bytes: &[u8],
    today: chrono::NaiveDate,
    now_ts: i64,
) -> Result<WidgetSnapshot, String> {
    let events: Vec<GitLabEvent> =
        serde_json::from_slice(events_bytes).map_err(|e| format!("eventos inválidos do GitLab: {e}"))?;
    let mrs: Vec<GitLabMr> =
        serde_json::from_slice(mrs_bytes).map_err(|e| format!("MRs inválidos do GitLab: {e}"))?;

    let mut by_day: BTreeMap<String, u64> = BTreeMap::new();
    for ev in events {
        let count = ev.push_data.map_or(0, |p| p.commit_count);
        if count > 0
            && let Some(day) = ev.created_at.get(0..10)
        {
            *by_day.entry(day.to_owned()).or_default() += count;
        }
    }
    let series: Vec<f64> = (0..7)
        .rev()
        .map(|offset| {
            let key = (today - ChronoDuration::days(offset)).format("%Y-%m-%d").to_string();
            by_day.get(&key).copied().unwrap_or(0) as f64
        })
        .collect();
    let total_commits: u64 = series.iter().map(|v| *v as u64).sum();
    let mr_label = if mrs.len() >= 20 {
        "20+ MRs abertos".to_owned()
    } else {
        format!("{} MRs abertos", mrs.len())
    };

    let mut blocks = vec![WidgetBlock::MetricSpark {
        value: format!("{total_commits} commits"),
        secondary: Some(format!("@{username}")),
        series,
        footer: vec!["últimos 7 dias".to_owned(), mr_label],
    }];

    if mrs.is_empty() {
        blocks.push(WidgetBlock::Notice {
            text: "Nenhum MR aberto seu no momento.".to_owned(),
            tone: WidgetTone::Neutral,
        });
    } else {
        let items = mrs
            .into_iter()
            .take(5)
            .map(|mr| {
                let (badge, tone) = mr_badge(&mr);
                let project = mr
                    .references
                    .and_then(|r| r.full)
                    .and_then(|full| full.split('!').next().map(str::to_owned))
                    .map(|p| p.rsplit('/').next().unwrap_or(&p).to_owned());
                let subtitle = match project {
                    Some(p) if !p.is_empty() => format!("{p} !{}", mr.iid),
                    _ => format!("!{}", mr.iid),
                };
                ListItem {
                    title: mr.title,
                    subtitle: Some(subtitle),
                    badge: Some(badge),
                    meta: None,
                    url: Some(mr.web_url),
                    tone,
                }
            })
            .collect();
        blocks.push(WidgetBlock::List { items });
    }

    Ok(WidgetSnapshot {
        id: ID.to_owned(),
        title: "GitLab · Atividade".to_owned(),
        source: "gitlab".to_owned(),
        plugin: false,
        status: WidgetStatus::Ready,
        message: None,
        fetched_at: Some(now_ts),
        ttl_secs: TTL_SECS,
        stale: false,
        blocks,
    })
}

fn mr_badge(mr: &GitLabMr) -> (String, WidgetTone) {
    if mr.draft || mr.work_in_progress {
        return ("rascunho".to_owned(), WidgetTone::Neutral);
    }
    if mr.has_conflicts {
        return ("conflito".to_owned(), WidgetTone::Bad);
    }
    match mr.detailed_merge_status.as_deref() {
        Some("mergeable") => ("pronto".to_owned(), WidgetTone::Ok),
        Some("ci_still_running") => ("pipeline".to_owned(), WidgetTone::Warn),
        Some("ci_must_pass") => ("CI falhou".to_owned(), WidgetTone::Bad),
        Some("not_approved") => ("revisão".to_owned(), WidgetTone::Accent),
        Some("discussions_not_resolved") => ("discussões".to_owned(), WidgetTone::Warn),
        _ => ("aberto".to_owned(), WidgetTone::Accent),
    }
}

fn unavailable(msg: String, now_ts: i64) -> WidgetSnapshot {
    WidgetSnapshot {
        id: ID.to_owned(),
        title: "GitLab · Atividade".to_owned(),
        source: "gitlab".to_owned(),
        plugin: false,
        status: WidgetStatus::Unavailable,
        message: Some(msg),
        fetched_at: Some(now_ts),
        ttl_secs: TTL_SECS,
        stale: false,
        blocks: Vec::new(),
    }
}

fn errored(msg: String, now_ts: i64) -> WidgetSnapshot {
    WidgetSnapshot {
        id: ID.to_owned(),
        title: "GitLab · Atividade".to_owned(),
        source: "gitlab".to_owned(),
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
    fn builds_gitlab_sparkline_and_mr_list() {
        let events = br#"[
          {"created_at": "2026-12-06T10:00:00Z", "push_data": {"commit_count": 3}},
          {"created_at": "2026-12-07T14:00:00Z", "push_data": {"commit_count": 5}}
        ]"#;
        let mrs = br#"[
          {
            "iid": 128,
            "title": "Ajusta cache de fila",
            "web_url": "https://gitlab.example.com/group/api/-/merge_requests/128",
            "draft": false,
            "has_conflicts": false,
            "detailed_merge_status": "mergeable",
            "references": {"full": "group/api!128"}
          }
        ]"#;
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let snap = build_snapshot("dev", events, mrs, today, 1_700_000_000).unwrap();
        assert_eq!(snap.status, WidgetStatus::Ready);
        match &snap.blocks[0] {
            WidgetBlock::MetricSpark { value, series, .. } => {
                assert_eq!(value, "8 commits");
                assert_eq!(series[5], 3.0);
                assert_eq!(series[6], 5.0);
            }
            other => panic!("esperava MetricSpark, veio {other:?}"),
        }
        match &snap.blocks[1] {
            WidgetBlock::List { items } => {
                assert_eq!(items[0].subtitle.as_deref(), Some("api !128"));
                assert_eq!(items[0].badge.as_deref(), Some("pronto"));
                assert_eq!(items[0].tone, WidgetTone::Ok);
            }
            other => panic!("esperava List, veio {other:?}"),
        }
    }
}
