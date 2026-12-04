//! As três faixas da máquina: Hangar (servidor, app nativo desta máquina, canos e tmux), Agentes (as
//! sessões, menos os canos) e o Resto do PC (a memória usada menos as duas). O RSS somado conta memória
//! compartilhada duas vezes, por isso o resto tem piso zero.
use std::collections::{HashMap, HashSet};

use hangar_api::status::{AppReport, HostBlock, NamedUse, Part, PcBlock, ServerBlock, Share, Usage};

/// Programas de fora mostrados.
pub const REST_TOP: usize = 3;

/// O app não manda pid: os executáveis do Hangar saem dos programas de fora pelo nome.
const HANGAR_EXECUTABLES: [&str; 4] = ["hangar-native", "hangar-cano", "hangar-server", "hangar-launcher"];

/// Soma das CPUs conhecidas; `None` só quando há parcelas e nenhuma tem leitura.
fn cpu_sum(values: impl IntoIterator<Item = Option<f64>>) -> Option<f64> {
    let mut empty = true;
    let mut sum: Option<f64> = None;
    for value in values {
        empty = false;
        if let Some(value) = value { sum = Some(sum.unwrap_or(0.0) + value); }
    }
    if empty { Some(0.0) } else { sum }
}

fn part(key: &str, count: u32, rss_bytes: Option<u64>, cpu_pct: Option<f64>) -> Part {
    Part { key: key.to_owned(), count, rss_bytes, cpu_pct, cpu_series: Vec::new() }
}

/// As faixas sobre o retrato. `app` é o app nativo desta máquina; sem ele (ou sem o servidor, antes da
/// primeira amostra) a parte não sai e o Hangar soma as outras. CPU das partes em porcentagem de um
/// núcleo; a das faixas, da máquina. `rest_top` e as séries ficam vazios: quem chama completa.
pub fn bands(host: &HostBlock, server: Option<&ServerBlock>, app: Option<&AppReport>, by_provider: &[Usage], by_process: &[Usage]) -> PcBlock {
    let group = |key: &str| by_process.iter().find(|u| u.key == key);
    let mut hangar_parts = Vec::new();
    if let Some(server) = server { hangar_parts.push(part("server", 1, Some(server.rss_bytes), server.cpu_pct)); }
    if let Some(app) = app { hangar_parts.push(part("app", 1, Some(app.rss_bytes), Some(app.cpu_pct))); }
    for key in ["cano", "tmux"] {
        if let Some(u) = group(key) { hangar_parts.push(part(key, u.count, u.rss_bytes, u.cpu_pct)); }
    }
    let machine = |core_pct: Option<f64>| core_pct.filter(|_| host.cpus > 0).map(|pct| (pct / f64::from(host.cpus)).max(0.0));

    let hangar_rss: u64 = hangar_parts.iter().filter_map(|p| p.rss_bytes).sum();
    let hangar_cpu = machine(cpu_sum(hangar_parts.iter().map(|p| p.cpu_pct)));
    let cano = group("cano");
    let agents_rss = by_provider.iter().filter_map(|u| u.rss_bytes).sum::<u64>()
        .saturating_sub(cano.and_then(|u| u.rss_bytes).unwrap_or(0));
    let agents_cpu = machine(cpu_sum(by_provider.iter().map(|u| u.cpu_pct))
        .map(|pct| pct - cano.and_then(|u| u.cpu_pct).unwrap_or(0.0)));

    let used = host.mem_total.saturating_sub(host.mem_available);
    let rest_rss = used.saturating_sub(hangar_rss).saturating_sub(agents_rss);
    let rest_cpu = host.cpu_pct.map(|total| (total - hangar_cpu.unwrap_or(0.0) - agents_cpu.unwrap_or(0.0)).max(0.0));
    PcBlock {
        hangar: Share { rss_bytes: hangar_rss, cpu_pct: hangar_cpu },
        agents: Share { rss_bytes: agents_rss, cpu_pct: agents_cpu },
        rest: Share { rss_bytes: rest_rss, cpu_pct: rest_cpu },
        hangar_parts,
        rest_top: Vec::new(),
        cpu_history: Vec::new(),
    }
}

/// Os programas de fora que mais gastam memória, somados por nome de executável (o Chrome com vários
/// processos vira um item). Fora: os pids que as sessões alcançaram (`seen`), o do servidor e os
/// executáveis do Hangar. `procs` = (pid, nome, RSS).
pub fn rest_top<'a>(procs: impl IntoIterator<Item = (u32, &'a str, u64)>, seen: &HashSet<u32>, server_pid: u32) -> Vec<NamedUse> {
    let mut by_name: HashMap<&str, u64> = HashMap::new();
    for (pid, name, rss) in procs {
        if rss == 0 || pid == server_pid || seen.contains(&pid) { continue; }
        let base = name.strip_suffix(".exe").or_else(|| name.strip_suffix(".EXE")).unwrap_or(name);
        if HANGAR_EXECUTABLES.iter().any(|own| base.eq_ignore_ascii_case(own)) { continue; }
        *by_name.entry(base).or_default() += rss;
    }
    let mut top: Vec<NamedUse> = by_name.into_iter().map(|(name, rss_bytes)| NamedUse { name: name.to_owned(), rss_bytes }).collect();
    // Empate pelo nome: a ordem não pula entre rodadas.
    top.sort_by(|a, b| b.rss_bytes.cmp(&a.rss_bytes).then_with(|| a.name.cmp(&b.name)));
    top.truncate(REST_TOP);
    top
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_api::status::{DirSize, DiskUse};

    fn host(total: u64, available: u64, cpu_pct: Option<f64>) -> HostBlock {
        let none = DirSize { bytes: None, computing: false };
        HostBlock { mem_total: total, mem_available: available, swap_total: 0, swap_used: 0, load: None, cpus: 4,
            disk_home: DiskUse { used: 1, total: 2 }, disk_tmp: None, dir_hangar: none, dir_build_cache: none, cpu_pct }
    }

    fn server() -> ServerBlock {
        ServerBlock { version: "1".into(), commit: None, pid: 7, started_at: "x".into(), rss_bytes: 400, cpu_pct: Some(4.0),
            rss_series: vec![], cpu_series: vec![], rss_avg_bytes: None, cpu_avg_pct: None }
    }

    fn app() -> AppReport {
        AppReport { version: "1".into(), rss_bytes: 300, cpu_pct: 2.0, platform: "linux".into(), host: "pc".into() }
    }

    fn usage(key: &str, count: u32, rss: u64, cpu: f64) -> Usage {
        Usage { key: key.into(), count, rss_bytes: Some(rss), cpu_pct: Some(cpu) }
    }

    fn providers() -> Vec<Usage> { vec![usage("claude", 2, 3000, 41.0), usage("codex", 1, 1000, 19.0)] }

    fn processes() -> Vec<Usage> { vec![usage("claude", 3, 2000, 30.0), usage("cano", 2, 100, 1.0), usage("tmux", 1, 50, 1.0)] }

    #[test]
    fn three_bands_with_cpu_over_the_cores_and_the_cano_out_of_agents() {
        let pc = bands(&host(16_000, 6_000, Some(50.0)), Some(&server()), Some(&app()), &providers(), &processes());
        assert_eq!(pc.hangar, Share { rss_bytes: 400 + 300 + 100 + 50, cpu_pct: Some(2.0) }, "(4 + 2 + 1 + 1) / 4 núcleos");
        assert_eq!(pc.agents, Share { rss_bytes: 4000 - 100, cpu_pct: Some(14.75) }, "(60 - 1) / 4: o cano é do Hangar");
        assert_eq!(pc.rest, Share { rss_bytes: 10_000 - 850 - 3900, cpu_pct: Some(33.25) });
        let keys: Vec<(&str, u32)> = pc.hangar_parts.iter().map(|p| (p.key.as_str(), p.count)).collect();
        assert_eq!(keys, [("server", 1), ("app", 1), ("cano", 2), ("tmux", 1)]);
        assert_eq!(pc.hangar_parts[0].cpu_pct, Some(4.0), "parte em porcentagem de um núcleo");
    }

    #[test]
    fn rest_never_goes_below_zero() {
        let pc = bands(&host(16_000, 15_000, Some(5.0)), Some(&server()), Some(&app()), &providers(), &processes());
        assert_eq!(pc.rest, Share { rss_bytes: 0, cpu_pct: Some(0.0) });
    }

    #[test]
    fn without_the_app_its_part_is_absent_and_hangar_sums_the_rest() {
        let pc = bands(&host(16_000, 6_000, None), Some(&server()), None, &providers(), &processes());
        assert_eq!(pc.hangar_parts.iter().map(|p| p.key.as_str()).collect::<Vec<_>>(), ["server", "cano", "tmux"]);
        assert_eq!(pc.hangar, Share { rss_bytes: 400 + 100 + 50, cpu_pct: Some(1.5) });
        assert_eq!(pc.rest.cpu_pct, None, "sem a CPU da máquina, o resto não se mede");
        let empty = bands(&host(16_000, 6_000, Some(10.0)), None, None, &[], &[]);
        assert_eq!((empty.hangar, empty.agents), (Share { rss_bytes: 0, cpu_pct: Some(0.0) }, Share { rss_bytes: 0, cpu_pct: Some(0.0) }),
            "sem sessão, agentes em zero conhecido");
    }

    #[test]
    fn outside_programs_sum_by_name_and_leave_the_hangar_out() {
        let seen = HashSet::from([30]);
        let procs = [(10, "chrome", 500), (11, "chrome", 300), (12, "chrome", 200), (20, "code", 700), (21, "hangar-native", 900),
            (22, "hangar-cano", 50), (30, "claude", 2000), (40, "hangar-server", 400), (41, "firefox", 100), (42, "kworker", 0),
            (50, "slack", 600)];
        let top = rest_top(procs, &seen, 40);
        let got: Vec<(&str, u64)> = top.iter().map(|u| (u.name.as_str(), u.rss_bytes)).collect();
        assert_eq!(got, [("chrome", 1000), ("code", 700), ("slack", 600)], "app, cano fora de sessão, servidor e agente da sessão não entram");
        assert_eq!(rest_top([(1, "Chrome.exe", 5), (2, "HANGAR-NATIVE.EXE", 9)], &HashSet::new(), 0),
            vec![NamedUse { name: "Chrome".into(), rss_bytes: 5 }]);
    }
}
