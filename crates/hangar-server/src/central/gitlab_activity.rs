//! Provedor do widget "GitLab · Atividade": autodetectado via `glab`, sem token manual.
use chrono::{Duration as ChronoDuration, Utc};
use hangar_api::central::{ListItem, WidgetBlock, WidgetSnapshot, WidgetStatus, WidgetTone};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tokio::process::Command;

pub const ID: &str = "gitlab-activity";
pub const TTL_SECS: u64 = 4 * 60;
const CMD_TIMEOUT: Duration = Duration::from_secs(9);
const EVENTS_BUDGET: Duration = Duration::from_secs(12);
const EVENTS_PER_PAGE: usize = 100;
const MAX_EVENT_PAGES: usize = 5;
const MRS_SHOWN: usize = 5;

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
    /// Só vem em push de muitas refs de uma vez, em que o GitLab não informa os commits.
    #[serde(default)]
    ref_count: Option<u64>,
}

#[derive(Deserialize)]
struct GitLabPipeline {
    #[serde(default)]
    status: Option<String>,
}

#[derive(Deserialize)]
struct GitLabMr {
    iid: u64,
    #[serde(default)]
    project_id: Option<u64>,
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
    head_pipeline: Option<GitLabPipeline>,
    #[serde(default)]
    references: Option<GitLabRefs>,
}

/// Detalhe do MR: só ele traz `head_pipeline`; a listagem não.
#[derive(Deserialize)]
struct GitLabMrDetail {
    #[serde(default)]
    head_pipeline: Option<GitLabPipeline>,
}

#[derive(Deserialize)]
struct GitLabRefs {
    #[serde(default)]
    full: Option<String>,
}

#[derive(Debug)]
enum GlabError {
    Unavailable(String),
    Transient,
    Failed(String),
}

async fn glab_api(endpoint: &str, timeout: Duration) -> Result<Vec<u8>, GlabError> {
    let output = match tokio::time::timeout(
        timeout,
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
        Ok(Err(err)) => {
            tracing::warn!(kind = ?err.kind(), "central gitlab_activity falhou ao executar glab");
            return Err(GlabError::Failed("Não foi possível executar o CLI `glab` agora.".to_owned()));
        }
        Err(_) => {
            tracing::warn!(timeout_secs = timeout.as_secs(), "central gitlab_activity expirou");
            return Err(GlabError::Transient);
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(classify_glab_failure(&stderr, output.status.code()));
    }
    Ok(output.stdout)
}

fn classify_glab_failure(stderr: &str, exit_code: Option<i32>) -> GlabError {
    let low = stderr.to_lowercase();
    if low.contains("not logged")
        || low.contains("glab auth login")
        || low.contains("401")
        || low.contains("unauthorized")
        || low.contains("no token")
        || low.contains("not configured")
    {
        return GlabError::Unavailable(
            "Autentique o CLI `glab` (`glab auth login`) para ver seus commits e MRs.".to_owned(),
        );
    }
    tracing::warn!(exit_code = ?exit_code, "central gitlab_activity falhou na chamada glab");
    let msg = match exit_code {
        Some(code) => format!("Falha ao consultar GitLab via `glab` (código de saída {code})."),
        None => "Falha ao consultar GitLab via `glab`.".to_owned(),
    };
    GlabError::Failed(msg)
}

async fn fetch_events_paginated(after: &str) -> Result<(Vec<GitLabEvent>, bool), GlabError> {
    let deadline = Instant::now() + EVENTS_BUDGET;
    let mut all = Vec::new();
    let mut partial = false;

    for page in 1..=MAX_EVENT_PAGES {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            partial = true;
            break;
        }
        let ep = format!("events?action=pushed&after={after}&per_page={EVENTS_PER_PAGE}&page={page}");
        let bytes = match glab_api(&ep, remaining.min(CMD_TIMEOUT)).await {
            Ok(b) => b,
            Err(GlabError::Transient) if !all.is_empty() => {
                partial = true;
                break;
            }
            Err(err) => return Err(err),
        };
        let batch: Vec<GitLabEvent> = serde_json::from_slice(&bytes)
            .map_err(|_| GlabError::Failed("Eventos inválidos retornados pelo GitLab.".to_owned()))?;
        let batch_len = batch.len();
        all.extend(batch);
        if batch_len < EVENTS_PER_PAGE {
            break;
        }
        if page == MAX_EVENT_PAGES {
            partial = true;
        }
    }

    Ok((all, partial))
}

pub async fn fetch() -> WidgetSnapshot {
    let now = Utc::now();
    let now_ts = now.timestamp();
    let after = (now - ChronoDuration::days(7)).format("%Y-%m-%d").to_string();
    let mrs_ep = "merge_requests?scope=created_by_me&state=opened&order_by=updated_at&per_page=20";

    let user_bytes = match glab_api("user", CMD_TIMEOUT).await {
        Ok(bytes) => bytes,
        Err(GlabError::Unavailable(msg)) => return unavailable(msg, now_ts),
        Err(GlabError::Transient) => return transient_unavailable(now_ts),
        Err(GlabError::Failed(msg)) => return errored(msg, now_ts),
    };
    let user: GitLabUser = match serde_json::from_slice(&user_bytes) {
        Ok(u) => u,
        Err(_) => {
            tracing::warn!("central gitlab_activity payload de usuário inválido");
            return errored("Resposta inesperada do GitLab.".to_owned(), now_ts);
        }
    };

    let deadline = Instant::now() + EVENTS_BUDGET;
    let (events_res, mrs_res) = tokio::join!(fetch_events_paginated(&after), fetch_mrs(mrs_ep, deadline));
    let (events, partial) = match events_res {
        Ok(res) => res,
        Err(GlabError::Unavailable(msg)) => return unavailable(msg, now_ts),
        Err(GlabError::Transient) => return transient_unavailable(now_ts),
        Err(GlabError::Failed(msg)) => return errored(msg, now_ts),
    };
    let mrs = match mrs_res {
        Ok(list) => list,
        Err(GlabError::Unavailable(msg)) => return unavailable(msg, now_ts),
        Err(GlabError::Transient) => return transient_unavailable(now_ts),
        Err(GlabError::Failed(msg)) => return errored(msg, now_ts),
    };

    build_snapshot_from_parsed(&user.username, events, partial, mrs, now.date_naive(), now_ts)
}

async fn fetch_mrs(endpoint: &str, deadline: Instant) -> Result<Vec<GitLabMr>, GlabError> {
    let bytes = glab_api(endpoint, CMD_TIMEOUT).await?;
    let mut mrs: Vec<GitLabMr> = serde_json::from_slice(&bytes).map_err(|_| {
        tracing::warn!("central gitlab_activity payload de MRs inválido");
        GlabError::Failed("Resposta inesperada do GitLab.".to_owned())
    })?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Ok(mrs);
    }
    // Só os MRs exibidos que dependem do pipeline: falha aqui mantém o selo neutro, sem derrubar o cartão.
    let lookups = mrs.iter().take(MRS_SHOWN).enumerate().filter_map(|(idx, mr)| {
        let project = mr.project_id.filter(|_| needs_pipeline_detail(mr))?;
        let ep = format!("projects/{project}/merge_requests/{}", mr.iid);
        Some(async move {
            let detail = glab_api(&ep, remaining.min(CMD_TIMEOUT))
                .await
                .ok()
                .and_then(|b| serde_json::from_slice::<GitLabMrDetail>(&b).ok());
            (idx, detail)
        })
    });
    let details = futures_util::future::join_all(lookups).await;
    for (idx, detail) in details {
        if let Some(detail) = detail {
            mrs[idx].head_pipeline = detail.head_pipeline;
        }
    }
    Ok(mrs)
}

fn needs_pipeline_detail(mr: &GitLabMr) -> bool {
    !mr.draft
        && !mr.work_in_progress
        && !mr.has_conflicts
        && mr.head_pipeline.is_none()
        && mr.detailed_merge_status.as_deref() == Some("ci_must_pass")
}

fn build_snapshot_from_parsed(
    username: &str,
    events: Vec<GitLabEvent>,
    partial: bool,
    mrs: Vec<GitLabMr>,
    today: chrono::NaiveDate,
    now_ts: i64,
) -> WidgetSnapshot {
    let mut by_day: BTreeMap<String, u64> = BTreeMap::new();
    let bulk_push = events
        .iter()
        .any(|ev| ev.push_data.as_ref().is_some_and(|p| p.ref_count.is_some_and(|n| n > 0)));
    let partial = partial || bulk_push;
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
    let commits_label = if partial {
        format!("{total_commits}+ commits")
    } else {
        format!("{total_commits} commits")
    };
    let window_label = if partial {
        "últimos 7 dias (parcial)".to_owned()
    } else {
        "últimos 7 dias".to_owned()
    };
    let mr_label = if mrs.len() >= 20 {
        "20+ MRs abertos".to_owned()
    } else {
        format!("{} MRs abertos", mrs.len())
    };

    let mut blocks = vec![WidgetBlock::MetricSpark {
        value: commits_label,
        secondary: Some(format!("@{username}")),
        series,
        footer: vec![window_label, mr_label],
    }];

    if mrs.is_empty() {
        blocks.push(WidgetBlock::Notice {
            text: "Nenhum MR aberto seu no momento.".to_owned(),
            tone: WidgetTone::Neutral,
        });
    } else {
        let items = mrs
            .into_iter()
            .take(MRS_SHOWN)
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

    WidgetSnapshot {
        id: ID.to_owned(),
        title: "GitLab · Atividade".to_owned(),
        source: "gitlab".to_owned(),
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

fn mr_badge(mr: &GitLabMr) -> (String, WidgetTone) {
    if mr.draft || mr.work_in_progress {
        return ("rascunho".to_owned(), WidgetTone::Neutral);
    }
    if mr.has_conflicts {
        return ("conflito".to_owned(), WidgetTone::Bad);
    }
    let pipeline_status = mr
        .head_pipeline
        .as_ref()
        .and_then(|p| p.status.as_deref());
    match mr.detailed_merge_status.as_deref() {
        Some("mergeable") => ("pronto".to_owned(), WidgetTone::Ok),
        Some("ci_still_running") => ("pipeline".to_owned(), WidgetTone::Warn),
        Some("ci_must_pass") => match pipeline_status {
            Some("failed" | "canceled") => ("CI falhou".to_owned(), WidgetTone::Bad),
            Some("running" | "pending" | "preparing" | "created") => ("pipeline".to_owned(), WidgetTone::Warn),
            _ => ("pipeline obrigatório".to_owned(), WidgetTone::Neutral),
        },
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
        refresh_error: None,
        blocks: Vec::new(),
    }
}

fn transient_unavailable(now_ts: i64) -> WidgetSnapshot {
    WidgetSnapshot {
        id: ID.to_owned(),
        title: "GitLab · Atividade".to_owned(),
        source: "gitlab".to_owned(),
        plugin: false,
        status: WidgetStatus::Unavailable,
        message: Some("GitLab indisponível no momento.".to_owned()),
        fetched_at: Some(now_ts),
        ttl_secs: 90,
        stale: false,
        refresh_error: None,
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
        refresh_error: None,
        blocks: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_gitlab_sparkline_and_mr_list() {
        let events: Vec<GitLabEvent> = serde_json::from_slice(br#"[
          {"created_at": "2026-12-06T10:00:00Z", "push_data": {"commit_count": 3}},
          {"created_at": "2026-12-07T14:00:00Z", "push_data": {"commit_count": 5}},
          {"created_at": "2026-12-07T15:00:00Z", "push_data": {"commit_count": 0}}
        ]"#)
        .unwrap();
        let mrs: Vec<GitLabMr> = serde_json::from_slice(br#"[
          {
            "iid": 128,
            "title": "Ajusta cache de fila",
            "web_url": "https://gitlab.example.com/group/api/-/merge_requests/128",
            "draft": false,
            "has_conflicts": false,
            "detailed_merge_status": "mergeable",
            "references": {"full": "group/api!128"}
          },
          {
            "iid": 129,
            "title": "Sem pipeline ainda",
            "web_url": "https://gitlab.example.com/group/api/-/merge_requests/129",
            "draft": false,
            "has_conflicts": false,
            "detailed_merge_status": "ci_must_pass",
            "head_pipeline": null,
            "references": {"full": "group/api!129"}
          },
          {
            "iid": 130,
            "title": "Com pipeline quebrada",
            "web_url": "https://gitlab.example.com/group/api/-/merge_requests/130",
            "draft": false,
            "has_conflicts": false,
            "detailed_merge_status": "ci_must_pass",
            "head_pipeline": {"status": "failed"},
            "references": {"full": "group/api!130"}
          }
        ]"#)
        .unwrap();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let snap = build_snapshot_from_parsed("dev", events, false, mrs, today, 1_700_000_000);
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
                assert_eq!(items[1].badge.as_deref(), Some("pipeline obrigatório"));
                assert_eq!(items[1].tone, WidgetTone::Neutral);
                assert_eq!(items[2].badge.as_deref(), Some("CI falhou"));
                assert_eq!(items[2].tone, WidgetTone::Bad);
            }
            other => panic!("esperava List, veio {other:?}"),
        }
    }

    #[test]
    fn bulk_push_marks_count_as_partial_but_plain_zero_push_does_not() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let plain: Vec<GitLabEvent> = serde_json::from_slice(br#"[
          {"created_at": "2026-12-07T10:00:00Z", "push_data": {"commit_count": 0, "ref_count": null}}
        ]"#)
        .unwrap();
        let snap = build_snapshot_from_parsed("dev", plain, false, Vec::new(), today, 1_700_000_000);
        match &snap.blocks[0] {
            WidgetBlock::MetricSpark { value, .. } => assert_eq!(value, "0 commits"),
            other => panic!("esperava MetricSpark, veio {other:?}"),
        }

        let bulk: Vec<GitLabEvent> = serde_json::from_slice(br#"[
          {"created_at": "2026-12-07T10:00:00Z", "push_data": {"commit_count": 0, "ref_count": 4}}
        ]"#)
        .unwrap();
        let snap = build_snapshot_from_parsed("dev", bulk, false, Vec::new(), today, 1_700_000_000);
        match &snap.blocks[0] {
            WidgetBlock::MetricSpark { value, footer, .. } => {
                assert_eq!(value, "0+ commits");
                assert!(footer.iter().any(|f| f.contains("parcial")));
            }
            other => panic!("esperava MetricSpark, veio {other:?}"),
        }
    }

    #[test]
    fn only_displayed_ci_must_pass_mrs_need_the_pipeline_detail() {
        let mrs: Vec<GitLabMr> = serde_json::from_slice(br#"[
          {"iid": 1, "project_id": 7, "title": "a", "web_url": "https://g/a", "detailed_merge_status": "ci_must_pass"},
          {"iid": 2, "project_id": 7, "title": "b", "web_url": "https://g/b", "detailed_merge_status": "mergeable"},
          {"iid": 3, "project_id": 7, "title": "c", "web_url": "https://g/c", "detailed_merge_status": "ci_must_pass", "draft": true}
        ]"#)
        .unwrap();
        let wanted: Vec<bool> = mrs.iter().map(needs_pipeline_detail).collect();
        assert_eq!(wanted, vec![true, false, false]);

        let detail: GitLabMrDetail = serde_json::from_slice(br#"{"iid": 1, "head_pipeline": {"status": "failed"}}"#).unwrap();
        let mut mr = mrs.into_iter().next().unwrap();
        mr.head_pipeline = detail.head_pipeline;
        assert_eq!(mr_badge(&mr), ("CI falhou".to_owned(), WidgetTone::Bad));

        let none: GitLabMrDetail = serde_json::from_slice(br#"{"iid": 1, "head_pipeline": null}"#).unwrap();
        mr.head_pipeline = none.head_pipeline;
        assert_eq!(mr_badge(&mr), ("pipeline obrigatório".to_owned(), WidgetTone::Neutral));
    }

    #[test]
    fn partial_events_are_marked_explicitly_and_stderr_never_leaks() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let snap = build_snapshot_from_parsed("dev", Vec::new(), true, Vec::new(), today, 1_700_000_000);
        match &snap.blocks[0] {
            WidgetBlock::MetricSpark { value, footer, .. } => {
                assert_eq!(value, "0+ commits");
                assert!(footer.iter().any(|f| f.contains("parcial")));
            }
            other => panic!("esperava MetricSpark, veio {other:?}"),
        }

        let err = classify_glab_failure("detalhe_interno_privado_xyz failed", Some(2));
        match err {
            GlabError::Failed(msg) => {
                assert!(!msg.contains("detalhe_interno_privado_xyz"));
            }
            other => panic!("esperava Failed, veio {other:?}"),
        }
    }
}
