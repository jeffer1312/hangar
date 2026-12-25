//! Provedor do widget "Kubernetes · Saúde do cluster": descobre contextos localmente no kubeconfig
//! e só consulta os contextos que o usuário escolheu explicitamente, mantendo estado neutro quando inacessível.
use chrono::Utc;
use hangar_api::central::{
    K8sContextOption, ListItem, StatusTile, WidgetBlock, WidgetSnapshot, WidgetStatus, WidgetTone,
};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

pub const ID: &str = "kubernetes";
pub const TTL_SECS: u64 = 45;
const CMD_TIMEOUT: Duration = Duration::from_secs(6);
const TOP_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_SELECTED: usize = 4;

#[derive(Deserialize)]
struct KubeConfigFile {
    #[serde(rename = "current-context", default)]
    current_context: Option<String>,
    #[serde(default)]
    contexts: Option<Vec<KubeContextEntry>>,
}

#[derive(Deserialize)]
struct KubeContextEntry {
    name: String,
}

/// Descobre os contextos disponíveis lendo apenas o kubeconfig local — nunca consulta nenhum cluster.
pub fn discover_contexts(home: &Path) -> Vec<K8sContextOption> {
    let paths: Vec<PathBuf> = match std::env::var_os("KUBECONFIG") {
        Some(raw) if !raw.is_empty() => std::env::split_paths(&raw).collect(),
        _ => vec![home.join(".kube").join("config")],
    };
    let mut seen = BTreeSet::new();
    let mut current: Option<String> = None;
    let mut names = Vec::new();
    for path in paths {
        let Ok(content) = std::fs::read_to_string(&path) else { continue };
        parse_kubeconfig_yaml(&content, &mut current, &mut seen, &mut names);
    }
    names
        .into_iter()
        .map(|name| K8sContextOption {
            current: current.as_deref() == Some(name.as_str()),
            name,
        })
        .collect()
}

/// Mesmo critério na descoberta e no PUT: contexto oferecido é contexto que o servidor aceita salvar.
pub(super) fn valid_context_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 160
        && !name.starts_with('-')
        && !name.chars().any(char::is_control)
}

fn parse_kubeconfig_yaml(
    content: &str,
    current: &mut Option<String>,
    seen: &mut BTreeSet<String>,
    names: &mut Vec<String>,
) {
    let Ok(cfg) = serde_saphyr::from_str::<KubeConfigFile>(content) else { return };
    if current.is_none() {
        *current = cfg.current_context.filter(|c| !c.trim().is_empty());
    }
    for entry in cfg.contexts.unwrap_or_default() {
        let name = entry.name;
        if valid_context_name(&name) && seen.insert(name.clone()) {
            names.push(name);
        }
    }
}

#[derive(Deserialize)]
struct NodeList {
    #[serde(default)]
    items: Vec<NodeItem>,
}

#[derive(Deserialize)]
struct NodeItem {
    #[serde(default)]
    status: NodeStatus,
}

#[derive(Default, Deserialize)]
struct NodeStatus {
    #[serde(default)]
    conditions: Vec<NodeCondition>,
}

#[derive(Deserialize)]
struct NodeCondition {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    status: String,
}

#[derive(Deserialize)]
struct PodList {
    #[serde(default)]
    items: Vec<PodItem>,
}

#[derive(Deserialize)]
struct PodItem {
    metadata: PodMeta,
    #[serde(default)]
    status: PodStatus,
}

#[derive(Deserialize)]
struct PodMeta {
    name: String,
    #[serde(default)]
    namespace: String,
}

#[derive(Default, Deserialize)]
struct PodStatus {
    #[serde(default)]
    phase: String,
    #[serde(default)]
    conditions: Vec<NodeCondition>,
    #[serde(rename = "containerStatuses", default)]
    container_statuses: Vec<ContainerStatus>,
    #[serde(rename = "initContainerStatuses", default)]
    init_container_statuses: Vec<ContainerStatus>,
}

#[derive(Deserialize)]
struct ContainerStatus {
    #[serde(default)]
    ready: bool,
    #[serde(default)]
    state: ContainerState,
}

#[derive(Default, Deserialize)]
struct ContainerState {
    waiting: Option<ContainerWaiting>,
    terminated: Option<ContainerTerminated>,
}

#[derive(Deserialize)]
struct ContainerWaiting {
    reason: Option<String>,
}

#[derive(Deserialize)]
struct ContainerTerminated {
    reason: Option<String>,
    #[serde(rename = "exitCode", default)]
    exit_code: i32,
}

struct PodAlert {
    namespace: String,
    name: String,
    reason: String,
    severe: bool,
}

struct ClusterReport {
    context: String,
    nodes_ready: usize,
    nodes_total: usize,
    pods_healthy: usize,
    pods_total: usize,
    metrics: Option<(u32, u32)>,
    alerts: Vec<PodAlert>,
}

enum ContextOutcome {
    Ok(ClusterReport),
    Unreachable,
    InvalidOutput,
    MissingCli,
}

pub async fn fetch(selected: &[String]) -> WidgetSnapshot {
    let now_ts = Utc::now().timestamp();
    if selected.is_empty() {
        return WidgetSnapshot {
            id: ID.to_owned(),
            title: "Kubernetes".to_owned(),
            source: "k8s".to_owned(),
            plugin: false,
            status: WidgetStatus::Unavailable,
            message: Some("Escolha um ou mais contextos do seu kubeconfig para acompanhar o cluster.".to_owned()),
            fetched_at: Some(now_ts),
            ttl_secs: TTL_SECS,
            stale: false,
            refresh_error: None,
            blocks: Vec::new(),
        };
    }

    let targets: Vec<String> = selected.iter().take(MAX_SELECTED).cloned().collect();
    let total_targets = targets.len();
    let mut join_set = tokio::task::JoinSet::new();
    for (idx, ctx) in targets.into_iter().enumerate() {
        join_set.spawn(async move { (idx, probe_context(&ctx).await) });
    }

    let mut ordered = Vec::new();
    let mut missing_cli = false;
    while let Some(res) = join_set.join_next().await {
        let Ok((idx, outcome)) = res else { continue };
        if matches!(outcome, ContextOutcome::MissingCli) {
            missing_cli = true;
            join_set.abort_all();
            break;
        }
        ordered.push((idx, outcome));
    }
    ordered.sort_by_key(|(idx, _)| *idx);

    let mut blocks = Vec::new();
    let mut ok_count = 0usize;
    let mut unreachable_count = 0usize;
    let mut offline_count = 0usize;
    for (_, outcome) in ordered {
        match outcome {
            ContextOutcome::MissingCli => {
                missing_cli = true;
                break;
            }
            ContextOutcome::Unreachable => {
                offline_count += 1;
                unreachable_count += 1;
            }
            ContextOutcome::InvalidOutput => {
                tracing::warn!(code = "central_k8s_output_unreadable", "central kubernetes: resposta inválida do kubectl");
                unreachable_count += 1;
            }
            ContextOutcome::Ok(report) => {
                ok_count += 1;
                let nodes_tone = if report.nodes_total > 0 && report.nodes_ready == report.nodes_total {
                    WidgetTone::Ok
                } else {
                    WidgetTone::Warn
                };
                let pods_tone = if report.alerts.is_empty() {
                    WidgetTone::Ok
                } else if report.alerts.iter().any(|a| a.severe) {
                    WidgetTone::Bad
                } else {
                    WidgetTone::Warn
                };
                let mut tiles = vec![
                    StatusTile {
                        label: format!("{} · nós", report.context),
                        value: format!("{}/{}", report.nodes_ready, report.nodes_total),
                        detail: Some("prontos".to_owned()),
                        tone: nodes_tone,
                    },
                    StatusTile {
                        label: "pods".to_owned(),
                        value: format!("{}/{}", report.pods_healthy, report.pods_total),
                        detail: Some("saudáveis".to_owned()),
                        tone: pods_tone,
                    },
                ];
                if let Some((cpu_pct, mem_pct)) = report.metrics {
                    let tone = if cpu_pct >= 85 || mem_pct >= 85 {
                        WidgetTone::Warn
                    } else {
                        WidgetTone::Accent
                    };
                    tiles.push(StatusTile {
                        label: "uso médio".to_owned(),
                        value: format!("{cpu_pct}% CPU"),
                        detail: Some(format!("{mem_pct}% RAM")),
                        tone,
                    });
                }
                blocks.push(WidgetBlock::StatusGrid { items: tiles });

                if !report.alerts.is_empty() {
                    let alert_items = report
                        .alerts
                        .into_iter()
                        .take(5)
                        .map(|a| ListItem {
                            title: a.name,
                            subtitle: Some(if selected.len() > 1 {
                                format!("{} · {}", report.context, a.namespace)
                            } else {
                                a.namespace
                            }),
                            badge: Some(a.reason),
                            meta: None,
                            url: None,
                            tone: if a.severe { WidgetTone::Bad } else { WidgetTone::Warn },
                        })
                        .collect();
                    blocks.push(WidgetBlock::List { items: alert_items });
                }
            }
        }
    }

    // Fora da VPN é condição passageira: só o log, uma linha por leitura (já limitada pelo TTL), sem nome de contexto.
    if offline_count > 0 && !missing_cli {
        tracing::info!(
            code = "central_k8s_unreachable",
            unreachable = offline_count,
            total = total_targets,
            "central kubernetes: contextos sem resposta"
        );
    }

    if missing_cli {
        return WidgetSnapshot {
            id: ID.to_owned(),
            title: "Kubernetes".to_owned(),
            source: "k8s".to_owned(),
            plugin: false,
            status: WidgetStatus::Unavailable,
            message: Some("CLI `kubectl` não encontrado nesta máquina.".to_owned()),
            fetched_at: Some(now_ts),
            ttl_secs: TTL_SECS,
            stale: false,
            refresh_error: None,
            blocks: Vec::new(),
        };
    }

    if ok_count == 0 {
        return WidgetSnapshot {
            id: ID.to_owned(),
            title: "Kubernetes".to_owned(),
            source: "k8s".to_owned(),
            plugin: false,
            status: WidgetStatus::Unavailable,
            message: Some(format!("0 de {total_targets} contextos acessíveis.")),
            fetched_at: Some(now_ts),
            ttl_secs: TTL_SECS,
            stale: false,
            refresh_error: None,
            blocks: Vec::new(),
        };
    }

    if unreachable_count > 0 {
        blocks.push(WidgetBlock::StatusGrid {
            items: vec![StatusTile {
                label: "contextos".to_owned(),
                value: format!("{ok_count}/{total_targets}"),
                detail: Some("acessíveis".to_owned()),
                tone: WidgetTone::Neutral,
            }],
        });
    }

    WidgetSnapshot {
        id: ID.to_owned(),
        title: "Kubernetes".to_owned(),
        source: "k8s".to_owned(),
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

async fn probe_context(context: &str) -> ContextOutcome {
    let ctx_flag = format!("--context={context}");
    let nodes_fut = tokio::time::timeout(
        CMD_TIMEOUT,
        Command::new("kubectl")
            .kill_on_drop(true)
            .args([ctx_flag.as_str(), "--request-timeout=4s", "get", "nodes", "-o", "json"])
            .output(),
    );
    let pods_fut = tokio::time::timeout(
        CMD_TIMEOUT,
        Command::new("kubectl")
            .kill_on_drop(true)
            .args([
                ctx_flag.as_str(),
                "--request-timeout=4s",
                "get",
                "pods",
                "--all-namespaces",
                "-o",
                "json",
            ])
            .output(),
    );
    let top_fut = tokio::time::timeout(
        TOP_TIMEOUT,
        Command::new("kubectl")
            .kill_on_drop(true)
            .args([ctx_flag.as_str(), "--request-timeout=3s", "top", "nodes", "--no-headers"])
            .output(),
    );

    let (nodes_res, pods_res, top_res) = tokio::join!(nodes_fut, pods_fut, top_fut);

    let nodes_out = match nodes_res {
        Ok(Ok(out)) if out.status.success() => out.stdout,
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => return ContextOutcome::MissingCli,
        _ => return ContextOutcome::Unreachable,
    };
    let pods_out = match pods_res {
        Ok(Ok(out)) if out.status.success() => out.stdout,
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => return ContextOutcome::MissingCli,
        _ => return ContextOutcome::Unreachable,
    };
    let metrics = match top_res {
        Ok(Ok(out)) if out.status.success() => parse_top_nodes(&String::from_utf8_lossy(&out.stdout)),
        _ => None,
    };

    let Ok((nodes_ready, nodes_total)) = parse_nodes(&nodes_out) else {
        return ContextOutcome::InvalidOutput;
    };
    let Ok((pods_healthy, pods_total, alerts)) = parse_pods(&pods_out) else {
        return ContextOutcome::InvalidOutput;
    };

    ContextOutcome::Ok(ClusterReport {
        context: context.to_owned(),
        nodes_ready,
        nodes_total,
        pods_healthy,
        pods_total,
        metrics,
        alerts,
    })
}

fn parse_nodes(bytes: &[u8]) -> Result<(usize, usize), String> {
    let list: NodeList = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let total = list.items.len();
    let ready = list
        .items
        .iter()
        .filter(|n| {
            n.status
                .conditions
                .iter()
                .any(|c| c.kind == "Ready" && c.status == "True")
        })
        .count();
    Ok((ready, total))
}

fn parse_pods(bytes: &[u8]) -> Result<(usize, usize, Vec<PodAlert>), String> {
    let list: PodList = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let total = list.items.len();
    let mut healthy = 0usize;
    let mut alerts = Vec::new();
    for pod in list.items {
        if let Some((reason, severe)) = pod_alert_reason(&pod.status) {
            alerts.push(PodAlert {
                namespace: pod.metadata.namespace,
                name: pod.metadata.name,
                reason,
                severe,
            });
        } else {
            healthy += 1;
        }
    }
    alerts.sort_by(|a, b| b.severe.cmp(&a.severe).then_with(|| a.name.cmp(&b.name)));
    Ok((healthy, total, alerts))
}

fn pod_alert_reason(status: &PodStatus) -> Option<(String, bool)> {
    for cs in status.init_container_statuses.iter().chain(&status.container_statuses) {
        if let Some(w) = &cs.state.waiting
            && let Some(reason) = &w.reason
            && !matches!(reason.as_str(), "ContainerCreating" | "PodInitializing")
        {
            let severe = matches!(
                reason.as_str(),
                "CrashLoopBackOff" | "ImagePullBackOff" | "ErrImagePull" | "CreateContainerConfigError"
            );
            return Some((reason.clone(), severe));
        }
        if let Some(t) = &cs.state.terminated
            && t.exit_code != 0
            && status.phase != "Succeeded"
        {
            let reason = t.reason.clone().unwrap_or_else(|| format!("Exit {}", t.exit_code));
            return Some((reason, true));
        }
    }
    match status.phase.as_str() {
        "Succeeded" => None,
        "Running" => {
            let ready_condition = status
                .conditions
                .iter()
                .find(|c| c.kind == "Ready")
                .map(|c| c.status == "True");
            let containers_ready = status.container_statuses.is_empty()
                || status.container_statuses.iter().all(|c| c.ready);
            let pod_ready = match ready_condition {
                Some(cond) => cond && containers_ready,
                None => containers_ready,
            };
            if pod_ready { None } else { Some(("NotReady".to_owned(), false)) }
        }
        "Failed" => Some(("Failed".to_owned(), true)),
        "Pending" => Some(("Pending".to_owned(), false)),
        other if !other.is_empty() => Some((other.to_owned(), false)),
        _ => None,
    }
}

fn parse_top_nodes(text: &str) -> Option<(u32, u32)> {
    let mut cpu_sum = 0u32;
    let mut mem_sum = 0u32;
    let mut count = 0u32;
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        // NAME  CPU(cores)  CPU%  MEMORY(bytes)  MEMORY%
        if cols.len() >= 5
            && let (Ok(cpu), Ok(mem)) = (
                cols[2].trim_end_matches('%').parse::<u32>(),
                cols[4].trim_end_matches('%').parse::<u32>(),
            )
        {
            cpu_sum += cpu;
            mem_sum += mem;
            count += 1;
        }
    }
    (count > 0).then(|| (cpu_sum / count, mem_sum / count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_contexts_from_kubeconfig_yaml() {
        let yaml = r#"
apiVersion: v1
kind: Config
current-context: prod-cluster
contexts:
  - name: dev-cluster
    context: { cluster: dev }
  - name: prod-cluster
    context: { cluster: prod }
"#;
        let mut cur = None;
        let mut seen = BTreeSet::new();
        let mut names = Vec::new();
        parse_kubeconfig_yaml(yaml, &mut cur, &mut seen, &mut names);
        assert_eq!(cur.as_deref(), Some("prod-cluster"));
        assert_eq!(names, vec!["dev-cluster", "prod-cluster"]);
    }

    #[test]
    fn summarizes_nodes_pods_and_top_metrics() {
        let nodes = br#"{"items":[
          {"status":{"conditions":[{"type":"Ready","status":"True"}]}},
          {"status":{"conditions":[{"type":"Ready","status":"False"}]}}
        ]}"#;
        assert_eq!(parse_nodes(nodes).unwrap(), (1, 2));

        let pods = br#"{"items":[
          {"metadata":{"name":"api-1","namespace":"prod"},"status":{"phase":"Running","conditions":[{"type":"Ready","status":"True"}],"containerStatuses":[{"ready":true,"state":{}}]}},
          {"metadata":{"name":"gated-1","namespace":"prod"},"status":{"phase":"Running","conditions":[{"type":"Ready","status":"False"}],"containerStatuses":[{"ready":true,"state":{}}]}},
          {"metadata":{"name":"job-1","namespace":"prod"},"status":{"phase":"Succeeded"}},
          {"metadata":{"name":"worker-9","namespace":"prod"},"status":{"phase":"Running","containerStatuses":[{"ready":false,"state":{"waiting":{"reason":"CrashLoopBackOff"}}}]}}
        ]}"#;
        let (healthy, total, alerts) = parse_pods(pods).unwrap();
        assert_eq!((healthy, total), (2, 4));
        assert_eq!(alerts.len(), 2);
        assert_eq!(alerts[0].reason, "CrashLoopBackOff");
        assert!(alerts[0].severe);
        assert_eq!(alerts[1].name, "gated-1");
        assert_eq!(alerts[1].reason, "NotReady");
        assert!(!alerts[1].severe);

        // Preserva espaços no nome exato do contexto sem colidir com a versão sem espaços.
        let mut cur = None;
        let mut seen = BTreeSet::new();
        let mut names = Vec::new();
        parse_kubeconfig_yaml("contexts:\n  - name: \"dev \"\n  - name: \"dev\"\n", &mut cur, &mut seen, &mut names);
        assert_eq!(names, vec!["dev ", "dev"]);

        // Contexto que o PUT recusaria não é oferecido.
        let mut names = Vec::new();
        parse_kubeconfig_yaml("contexts:\n  - name: \"-dev\"\n  - name: \"ok\"\n", &mut cur, &mut BTreeSet::new(), &mut names);
        assert_eq!(names, vec!["ok"]);

        let top = "node-1   450m   22%   4096Mi   48%\nnode-2   900m   44%   6144Mi   62%\n";
        assert_eq!(parse_top_nodes(top), Some((33, 55)));
    }
}
