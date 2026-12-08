//! Provedor do widget "Docker & Portas": lista containers Docker locais (quando instalado)
//! e portas TCP em escuta nesta máquina, com endereço clicável para copiar.
use chrono::Utc;
use hangar_api::central::{
    ListItem, StatusTile, WidgetBlock, WidgetSnapshot, WidgetStatus, WidgetTone,
};
use serde::Deserialize;
use std::collections::HashSet;
use std::time::Duration;
use tokio::process::Command;

pub const ID: &str = "docker-ports";
pub const TTL_SECS: u64 = 30;
const DOCKER_TIMEOUT: Duration = Duration::from_secs(5);
const PORTS_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_CONTAINERS: usize = 10;
const MAX_PORTS: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ContainerItem {
    name: String,
    image: String,
    state: String,
    status: String,
    host_port: Option<u16>,
    host_bind: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PortItem {
    port: u16,
    bind: String,
    process: String,
}

#[derive(Deserialize)]
struct DockerPsLine {
    #[serde(rename = "Names", default)]
    names: String,
    #[serde(rename = "Image", default)]
    image: String,
    #[serde(rename = "State", default)]
    state: String,
    #[serde(rename = "Status", default)]
    status: String,
    #[serde(rename = "Ports", default)]
    ports: String,
}

pub async fn fetch() -> WidgetSnapshot {
    let now_ts = Utc::now().timestamp();
    let (docker_res, ports_res) = tokio::join!(collect_docker(), collect_ports());

    let containers = docker_res.as_ref().ok().cloned().unwrap_or_default();
    let ports = ports_res.as_ref().ok().cloned().unwrap_or_default();

    if docker_res.is_err() && ports_res.is_err() {
        return WidgetSnapshot {
            id: ID.to_owned(),
            title: "Docker & Portas".to_owned(),
            source: "local".to_owned(),
            plugin: false,
            status: WidgetStatus::Unavailable,
            message: Some("Docker e leitor de portas indisponíveis nesta máquina.".to_owned()),
            fetched_at: Some(now_ts),
            ttl_secs: TTL_SECS,
            stale: false,
            refresh_error: None,
            blocks: Vec::new(),
        };
    }

    let running = containers
        .iter()
        .filter(|c| c.state.eq_ignore_ascii_case("running"))
        .count();
    let total_containers = containers.len();
    let total_ports = ports.len();

    let mut blocks = Vec::new();
    if total_containers > 0 || total_ports > 0 {
        let docker_tile_value = if docker_res.is_ok() {
            format!("{running}/{total_containers}")
        } else {
            "—".to_owned()
        };
        let ports_tile_value = if ports_res.is_ok() {
            total_ports.to_string()
        } else {
            "—".to_owned()
        };
        blocks.push(WidgetBlock::StatusGrid {
            items: vec![
                StatusTile {
                    label: "Containers".to_owned(),
                    value: docker_tile_value,
                    detail: None,
                    tone: if running > 0 { WidgetTone::Ok } else { WidgetTone::Neutral },
                },
                StatusTile {
                    label: "Portas".to_owned(),
                    value: ports_tile_value,
                    detail: None,
                    tone: if ports_res.is_ok() && total_ports > 0 {
                        WidgetTone::Accent
                    } else {
                        WidgetTone::Neutral
                    },
                },
            ],
        });

        let mut list_items: Vec<ListItem> = Vec::with_capacity(
            total_containers.min(MAX_CONTAINERS) + total_ports.min(MAX_PORTS),
        );
        for c in containers.into_iter().take(MAX_CONTAINERS) {
            let state_low = c.state.to_ascii_lowercase();
            let (badge, tone) = match state_low.as_str() {
                "running" => ("ativo".to_owned(), WidgetTone::Ok),
                "restarting" | "dead" => ("erro".to_owned(), WidgetTone::Bad),
                "paused" => ("pausado".to_owned(), WidgetTone::Warn),
                _ => ("parado".to_owned(), WidgetTone::Neutral),
            };
            let subtitle = if c.status.is_empty() {
                c.image.clone()
            } else {
                format!("{} · {}", c.image, c.status)
            };
            let url = c
                .host_port
                .and_then(|p| url_host(&c.host_bind).map(|host| format!("http://{host}:{p}")));
            // Sem URL (IPv6 com zona) o endereço segue como texto, para a linha não perder o bind.
            let meta = c.host_port.map(|p| {
                if url.is_some() { format!(":{p}") } else { format!("{}:{p}", c.host_bind) }
            });
            list_items.push(ListItem {
                title: c.name,
                subtitle: Some(subtitle),
                badge: Some(badge),
                meta,
                url,
                tone,
            });
        }

        for p in ports.into_iter().take(MAX_PORTS) {
            let subtitle = if p.process.is_empty() {
                p.bind.clone()
            } else {
                format!("{} · {}", p.process, p.bind)
            };
            let host = url_host(&p.bind);
            let shown_host = host.clone().unwrap_or_else(|| p.bind.clone());
            list_items.push(ListItem {
                title: format!(":{}", p.port),
                subtitle: Some(subtitle),
                badge: Some("porta".to_owned()),
                meta: Some(format!("{shown_host}:{}", p.port)),
                url: host.map(|host| format!("http://{host}:{}", p.port)),
                tone: WidgetTone::Accent,
            });
        }

        if !list_items.is_empty() {
            blocks.push(WidgetBlock::List { items: list_items });
        }
    }

    WidgetSnapshot {
        id: ID.to_owned(),
        title: "Docker & Portas".to_owned(),
        source: "local".to_owned(),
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

async fn collect_docker() -> Result<Vec<ContainerItem>, ()> {
    let output = tokio::time::timeout(
        DOCKER_TIMEOUT,
        Command::new("docker")
            .kill_on_drop(true)
            .args(["ps", "-a", "--format", "{{json .}}"])
            .output(),
    )
    .await
    .map_err(|_| ())?
    .map_err(|_| ())?;
    if !output.status.success() {
        return Err(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_docker_ps_lines(&stdout))
}

async fn collect_ports() -> Result<Vec<PortItem>, ()> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(Ok(out)) = tokio::time::timeout(
            PORTS_TIMEOUT,
            Command::new("ss")
                .kill_on_drop(true)
                .args(["-tlnpH"])
                .output(),
        )
        .await
            && out.status.success()
        {
            return Ok(parse_ss_tlnp(&String::from_utf8_lossy(&out.stdout)));
        }
        if let Ok(Ok(out)) = tokio::time::timeout(
            PORTS_TIMEOUT,
            Command::new("ss")
                .kill_on_drop(true)
                .args(["-tlnH"])
                .output(),
        )
        .await
            && out.status.success()
        {
            return Ok(parse_ss_tlnp(&String::from_utf8_lossy(&out.stdout)));
        }
    }
    #[cfg(unix)]
    {
        if let Ok(Ok(out)) = tokio::time::timeout(
            PORTS_TIMEOUT,
            Command::new("lsof")
                .kill_on_drop(true)
                .args(["-nP", "-iTCP", "-sTCP:LISTEN"])
                .output(),
        )
        .await
            && out.status.success()
        {
            return Ok(parse_lsof_listen(&String::from_utf8_lossy(&out.stdout)));
        }
    }
    #[cfg(windows)]
    {
        if let Ok(Ok(out)) = tokio::time::timeout(
            PORTS_TIMEOUT,
            Command::new("netstat")
                .kill_on_drop(true)
                .args(["-ano", "-p", "tcp"])
                .output(),
        )
        .await
            && out.status.success()
        {
            return Ok(parse_windows_netstat(&String::from_utf8_lossy(&out.stdout)));
        }
    }
    Err(())
}

fn parse_docker_ps_lines(raw: &str) -> Vec<ContainerItem> {
    let mut items = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(row) = serde_json::from_str::<DockerPsLine>(trimmed) else {
            continue;
        };
        let name = row.names.trim().trim_start_matches('/').to_owned();
        if name.is_empty() {
            continue;
        }
        let host = extract_first_host_port(&row.ports);
        items.push(ContainerItem {
            name,
            image: row.image.trim().to_owned(),
            state: row.state.trim().to_owned(),
            status: row.status.trim().to_owned(),
            host_port: host.as_ref().map(|(_, port)| *port),
            host_bind: host.map(|(bind, _)| bind).unwrap_or_default(),
        });
    }
    items.sort_by(|a, b| {
        let a_run = a.state.eq_ignore_ascii_case("running");
        let b_run = b.state.eq_ignore_ascii_case("running");
        b_run.cmp(&a_run).then_with(|| a.name.cmp(&b.name))
    });
    items
}

fn extract_first_host_port(ports: &str) -> Option<(String, u16)> {
    for part in ports.split(',') {
        let Some((left, _)) = part.split_once("->") else {
            continue;
        };
        let host_side = left.trim();
        let (host, port_str) = host_side.rsplit_once(':').unwrap_or(("", host_side));
        let first = port_str.split('-').next().unwrap_or(port_str);
        if let Ok(port) = first.parse::<u16>()
            && port > 0
        {
            return Some((normalize_bind(host), port));
        }
    }
    None
}

fn parse_ss_tlnp(raw: &str) -> Vec<PortItem> {
    let mut seen: HashSet<(u16, String)> = HashSet::new();
    let mut items = Vec::new();
    for line in raw.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let local_addr = cols[3];
        let Some((bind, port)) = split_host_port(local_addr) else {
            continue;
        };
        if !is_interesting_port(port) {
            continue;
        }
        let process = cols
            .get(5..)
            .map(|rest| extract_ss_process(&rest.join(" ")))
            .unwrap_or_default();
        if seen.insert((port, process.clone())) {
            items.push(PortItem { port, bind, process });
        }
    }
    items.sort_by_key(|p| (p.port, p.process.clone()));
    items
}

#[cfg(any(unix, test))]
fn parse_lsof_listen(raw: &str) -> Vec<PortItem> {
    let mut seen: HashSet<(u16, String)> = HashSet::new();
    let mut items = Vec::new();
    for line in raw.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 9 {
            continue;
        }
        let process = cols[0].to_owned();
        let addr = cols
            .iter()
            .rev()
            .find(|c| c.contains(':') && !c.starts_with('('))
            .copied()
            .unwrap_or("");
        let Some((bind, port)) = split_host_port(addr) else {
            continue;
        };
        if !is_interesting_port(port) {
            continue;
        }
        if seen.insert((port, process.clone())) {
            items.push(PortItem { port, bind, process });
        }
    }
    items.sort_by_key(|p| (p.port, p.process.clone()));
    items
}

#[cfg(any(windows, test))]
fn parse_windows_netstat(raw: &str) -> Vec<PortItem> {
    let mut seen: HashSet<(u16, String)> = HashSet::new();
    let mut items = Vec::new();
    for line in raw.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 || !cols[0].eq_ignore_ascii_case("TCP") {
            continue;
        }
        if !cols[3].eq_ignore_ascii_case("LISTENING") {
            continue;
        }
        let Some((bind, port)) = split_host_port(cols[1]) else {
            continue;
        };
        if !is_interesting_port(port) {
            continue;
        }
        let pid = format!("pid {}", cols[4]);
        if seen.insert((port, pid.clone())) {
            items.push(PortItem { port, bind, process: pid });
        }
    }
    items.sort_by_key(|p| (p.port, p.process.clone()));
    items
}

fn split_host_port(addr: &str) -> Option<(String, u16)> {
    let (host, port_raw) = addr.rsplit_once(':')?;
    let port: u16 = port_raw.parse().ok()?;
    Some((normalize_bind(host), port))
}

fn normalize_bind(host: &str) -> String {
    // `[fe80::1]%eth0` (ss) e `[fe80::1%5]` (netstat): sem colchetes, a zona fica depois do `%`.
    let bare = host.replace(['[', ']'], "");
    let (addr, scope) = bare.split_once('%').map_or((bare.as_str(), None), |(a, s)| (a, Some(s)));
    match addr {
        "" | "*" | "0.0.0.0" | "::" => "0.0.0.0".to_owned(),
        "::1" | "127.0.0.1" => "127.0.0.1".to_owned(),
        other => match scope {
            Some(scope) => format!("{other}%{scope}"),
            None => other.to_owned(),
        },
    }
}

/// Host da URL: o próprio IP quando o serviço escuta só nele; `localhost` quando escuta em todos ou no loopback.
/// IPv6 com zona (`fe80::1%eth0`) não forma URL que o navegador abra: fica só o endereço, sem cópia.
fn url_host(bind: &str) -> Option<String> {
    match bind {
        "" | "0.0.0.0" | "127.0.0.1" => Some("localhost".to_owned()),
        ip if ip.contains('%') => None,
        ip if ip.contains(':') => Some(format!("[{ip}]")),
        ip => Some(ip.to_owned()),
    }
}

fn extract_ss_process(tail: &str) -> String {
    let Some(start) = tail.find("((\"") else {
        return String::new();
    };
    let rest = &tail[start + 3..];
    rest.split('"').next().unwrap_or("").to_owned()
}

fn is_interesting_port(port: u16) -> bool {
    // Abaixo de 1024 só HTTP/HTTPS: o resto são serviços do sistema. Porta alta em escuta é serviço, não conexão efêmera.
    matches!(port, 80 | 443) || port >= 1024
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_docker_ps_json_lines_and_sorts_running_first() {
        let sample = r#"
{"Names":"pg-old","Image":"postgres:15","State":"exited","Status":"Exited (0) 2 days ago","Ports":""}
{"Names":"redis-dev","Image":"redis:7","State":"running","Status":"Up 3 hours","Ports":"0.0.0.0:6379->6379/tcp, [::]:6379->6379/tcp"}
{"Names":"web-app","Image":"node:22","State":"running","Status":"Up 10 minutes","Ports":"127.0.0.1:3000->3000/tcp"}
"#;
        let items = parse_docker_ps_lines(sample);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].name, "redis-dev");
        assert_eq!(items[0].host_port, Some(6379));
        assert_eq!(items[0].host_bind, "0.0.0.0");
        assert_eq!(items[1].name, "web-app");
        assert_eq!(items[1].host_port, Some(3000));
        assert_eq!(items[1].host_bind, "127.0.0.1");
        assert_eq!(items[2].name, "pg-old");
        assert_eq!(items[2].host_port, None);
    }

    #[test]
    fn parses_ss_tlnp_ipv4_ipv6_scoped_and_process_names() {
        let sample = "\
LISTEN 0 511 127.0.0.1:5173 0.0.0.0:* users:((\"vite\",pid=1234,fd=21))
LISTEN 0 128 [::]:3000 [::]:* users:((\"node\",pid=5678,fd=19))
LISTEN 0 128 [fe80::1]%eth0:8080 [::]:* users:((\"caddy\",pid=77,fd=8))
LISTEN 0 128 127.0.0.1:54321 0.0.0.0:* users:((\"ephemeral\",pid=9,fd=5))
LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=1,fd=3))
";
        let ports = parse_ss_tlnp(sample);
        assert_eq!(ports.len(), 4);
        assert_eq!(ports[0], PortItem { port: 3000, bind: "0.0.0.0".into(), process: "node".into() });
        assert_eq!(ports[1], PortItem { port: 5173, bind: "127.0.0.1".into(), process: "vite".into() });
        assert_eq!(ports[2], PortItem { port: 8080, bind: "fe80::1%eth0".into(), process: "caddy".into() });
        assert_eq!(ports[3], PortItem { port: 54321, bind: "127.0.0.1".into(), process: "ephemeral".into() });
    }

    #[test]
    fn url_uses_the_listening_address_when_it_is_not_every_interface() {
        assert_eq!(url_host("0.0.0.0").as_deref(), Some("localhost"));
        assert_eq!(url_host("127.0.0.1").as_deref(), Some("localhost"));
        assert_eq!(url_host("192.168.1.10").as_deref(), Some("192.168.1.10"));
        assert_eq!(url_host("2001:db8::5").as_deref(), Some("[2001:db8::5]"));
        assert_eq!(url_host("fe80::1%eth0"), None);
        assert_eq!(extract_first_host_port(":::6379->6379/tcp"), Some(("0.0.0.0".into(), 6379)));
        assert_eq!(extract_first_host_port("192.168.1.20:8080->80/tcp"), Some(("192.168.1.20".into(), 8080)));
    }

    #[test]
    fn parses_lsof_listen_output() {
        let sample = "\
COMMAND   PID USER   FD   TYPE DEVICE SIZE/OFF NODE NAME
node    12345 user   22u  IPv6 0x1234      0t0  TCP *:3000 (LISTEN)
postgres 9999 user    7u  IPv4 0x5678      0t0  TCP 127.0.0.1:5432 (LISTEN)
";
        let ports = parse_lsof_listen(sample);
        assert_eq!(ports.len(), 2);
        assert_eq!(ports[0].port, 3000);
        assert_eq!(ports[0].process, "node");
        assert_eq!(ports[1].port, 5432);
        assert_eq!(ports[1].bind, "127.0.0.1");
    }

    #[test]
    fn parses_windows_netstat_listening_tcp() {
        let sample = "\
  Proto  Local Address          Foreign Address        State           PID
  TCP    0.0.0.0:3000           0.0.0.0:0              LISTENING       4321
  TCP    127.0.0.1:5432         0.0.0.0:0              ESTABLISHED     9999
  TCP    [::1]:8080             [::]:0                 LISTENING       1234
";
        let ports = parse_windows_netstat(sample);
        assert_eq!(ports.len(), 2);
        assert_eq!(ports[0], PortItem { port: 3000, bind: "0.0.0.0".into(), process: "pid 4321".into() });
        assert_eq!(ports[1], PortItem { port: 8080, bind: "127.0.0.1".into(), process: "pid 1234".into() });
    }
}
