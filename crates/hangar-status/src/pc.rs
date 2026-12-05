//! As três faixas da máquina: Hangar (servidor, app nativo desta máquina, canos e tmux), Agentes (as
//! sessões, menos os canos) e o Resto do PC (a memória usada menos as duas). O RSS somado conta memória
//! compartilhada duas vezes, por isso o resto tem piso zero.
use std::collections::{HashMap, HashSet};

use hangar_api::status::{AppReport, HostBlock, NamedUse, Part, PcBlock, ServerBlock, Share, Usage};

use crate::sessions::{Children, ProcessReading};

/// Programas de fora mostrados.
pub const REST_TOP: usize = 3;

/// Os executáveis do Hangar, para achar pelo nome as raízes dos ajudantes (o app não manda pid). `hangar` é o app
/// no Windows (`Hangar.exe`) e no macOS.
const HANGAR_EXECUTABLES: [&str; 5] = ["hangar-native", "hangar", "hangar-cano", "hangar-server", "hangar-launcher"];
/// O app nativo: a memória dele já vem na parte `app`.
const APP_EXECUTABLES: [&str; 2] = ["hangar-native", "hangar"];

/// O nome sem o `.exe` do Windows, em qualquer caixa.
fn exe_base(name: &str) -> &str {
    name.len().checked_sub(4).filter(|&cut| name.get(cut..).is_some_and(|ext| ext.eq_ignore_ascii_case(".exe"))).map_or(name, |cut| &name[..cut])
}

/// O processo é do Hangar pelo nome. `Some(false)`: o app nativo, que já tem parte própria.
pub fn hangar_process(name: &str) -> Option<bool> {
    let base = exe_base(name);
    let is = |list: &[&str]| list.iter().any(|own| base.eq_ignore_ascii_case(own));
    is(&HANGAR_EXECUTABLES).then(|| !is(&APP_EXECUTABLES))
}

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
/// primeira amostra, ou sem `helpers`) a parte não sai e o Hangar soma as outras. CPU das partes em
/// porcentagem de um núcleo; a das faixas, da máquina. `rest_top` e as séries ficam vazios: quem chama completa.
pub fn bands(host: &HostBlock, server: Option<&ServerBlock>, app: Option<&AppReport>, helpers: Option<&Part>, by_provider: &[Usage],
    by_process: &[Usage]) -> PcBlock {
    let group = |key: &str| by_process.iter().find(|u| u.key == key);
    let mut hangar_parts = Vec::new();
    if let Some(server) = server { hangar_parts.push(part("server", 1, Some(server.rss_bytes), server.cpu_pct)); }
    if let Some(app) = app { hangar_parts.push(part("app", 1, Some(app.rss_bytes), Some(app.cpu_pct))); }
    for key in ["cano", "tmux"] {
        if let Some(u) = group(key) { hangar_parts.push(part(key, u.count, u.rss_bytes, u.cpu_pct)); }
    }
    hangar_parts.extend(helpers.cloned());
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

/// Raízes de `helpers`: o servidor (só empresta os filhos), o app nativo pelo nome e, dos outros executáveis do
/// Hangar, só os deste servidor: os ancestrais dele (o lançador) e os canos que ele conhece (`bound`: sidecars e
/// reservas). Outro servidor do mesmo usuário (de teste, de outra worktree) e os canos dele ficam no resto do PC.
/// `procs` = (pid, nome) dos processos do usuário do servidor.
pub fn helper_roots<'a>(server_pid: u32, parent: impl Fn(u32) -> Option<u32>, procs: impl IntoIterator<Item = (u32, &'a str)>,
    bound: &HashSet<u32>) -> Vec<(u32, bool)> {
    let mut ancestors = HashSet::new();
    let mut pid = server_pid;
    // O conjunto também para um ciclo de pais (pid reaproveitado no meio da leitura).
    while let Some(up) = parent(pid).filter(|up| *up != 0 && ancestors.insert(*up)) { pid = up; }
    let mut roots = vec![(server_pid, false)];
    roots.extend(procs.into_iter().filter(|(pid, _)| *pid != server_pid).filter_map(|(pid, name)| match hangar_process(name)? {
        false => Some((pid, false)),
        true => (ancestors.contains(&pid) || bound.contains(&pid)).then_some((pid, true)),
    }));
    roots
}

/// Parte `helpers`: o que o Hangar abriu fora das sessões (o Chromium do app, o WebView2, o que o servidor
/// e as reservas pré-aquecidas lançaram). `roots` = (pid, conta o próprio processo): a raiz que não conta
/// (servidor e app, que já têm parte) só empresta os filhos. Pid em `taken` (as sessões) fica de fora, e
/// os visitados entram nele: o resto do PC não os vê de novo. Sem processo, a parte não sai.
pub fn helpers(roots: &[(u32, bool)], children: &Children, taken: &mut HashSet<u32>, procs: &dyn ProcessReading) -> Option<Part> {
    let kids = |pid: u32| children.get(&i64::from(pid)).into_iter().flatten().filter_map(|child| u32::try_from(*child).ok());
    let mut stack = Vec::new();
    // As que não contam entram em `taken` antes da descida: o servidor filho do lançador não conta duas vezes.
    for &(pid, own) in roots {
        if own { stack.push(pid); } else if taken.insert(pid) { stack.extend(kids(pid)); }
    }
    let (mut count, mut rss, mut cpu) = (0u32, 0u64, None::<f64>);
    while let Some(pid) = stack.pop() {
        if !taken.insert(pid) { continue; }
        let Some(stat) = procs.read(pid) else { continue };
        count += 1;
        rss += stat.rss_bytes;
        if let Some(value) = stat.cpu_pct { cpu = Some(cpu.unwrap_or(0.0) + value); }
        stack.extend(kids(pid));
    }
    (count > 0).then(|| part("helpers", count, Some(rss), cpu))
}

/// Os programas de fora que mais gastam memória, somados por nome de executável (o Chrome com vários
/// processos vira um item). Fora: os pids do Hangar deste servidor (`taken`: sessões, ajudantes, app e lançador) e o
/// do servidor. Pelo pid, não pelo nome: o Hangar de outro usuário ou de outro servidor está no resto do PC e aparece
/// aqui. `procs` = (pid, nome, RSS).
pub fn rest_top<'a>(procs: impl IntoIterator<Item = (u32, &'a str, u64)>, taken: &HashSet<u32>, server_pid: u32) -> Vec<NamedUse> {
    let mut by_name: HashMap<&str, u64> = HashMap::new();
    for (pid, name, rss) in procs {
        if rss == 0 || pid == server_pid || taken.contains(&pid) { continue; }
        *by_name.entry(exe_base(name)).or_default() += rss;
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
    use crate::sessions::ProcStat;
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
        let pc = bands(&host(16_000, 6_000, Some(50.0)), Some(&server()), Some(&app()), None, &providers(), &processes());
        assert_eq!(pc.hangar, Share { rss_bytes: 400 + 300 + 100 + 50, cpu_pct: Some(2.0) }, "(4 + 2 + 1 + 1) / 4 núcleos");
        assert_eq!(pc.agents, Share { rss_bytes: 4000 - 100, cpu_pct: Some(14.75) }, "(60 - 1) / 4: o cano é do Hangar");
        assert_eq!(pc.rest, Share { rss_bytes: 10_000 - 850 - 3900, cpu_pct: Some(33.25) });
        let keys: Vec<(&str, u32)> = pc.hangar_parts.iter().map(|p| (p.key.as_str(), p.count)).collect();
        assert_eq!(keys, [("server", 1), ("app", 1), ("cano", 2), ("tmux", 1)]);
        assert_eq!(pc.hangar_parts[0].cpu_pct, Some(4.0), "parte em porcentagem de um núcleo");
    }

    #[test]
    fn rest_never_goes_below_zero() {
        let pc = bands(&host(16_000, 15_000, Some(5.0)), Some(&server()), Some(&app()), None, &providers(), &processes());
        assert_eq!(pc.rest, Share { rss_bytes: 0, cpu_pct: Some(0.0) });
    }

    #[test]
    fn without_the_app_its_part_is_absent_and_hangar_sums_the_rest() {
        let pc = bands(&host(16_000, 6_000, None), Some(&server()), None, None, &providers(), &processes());
        assert_eq!(pc.hangar_parts.iter().map(|p| p.key.as_str()).collect::<Vec<_>>(), ["server", "cano", "tmux"]);
        assert_eq!(pc.hangar, Share { rss_bytes: 400 + 100 + 50, cpu_pct: Some(1.5) });
        assert_eq!(pc.rest.cpu_pct, None, "sem a CPU da máquina, o resto não se mede");
        let empty = bands(&host(16_000, 6_000, Some(10.0)), None, None, None, &[], &[]);
        assert_eq!((empty.hangar, empty.agents), (Share { rss_bytes: 0, cpu_pct: Some(0.0) }, Share { rss_bytes: 0, cpu_pct: Some(0.0) }),
            "sem sessão, agentes em zero conhecido");
    }

    #[test]
    fn outside_programs_sum_by_name_and_leave_the_hangar_out() {
        // 21 (app) e 22 (cano) o coletor já atribuiu a este servidor; 60 é o servidor de outro usuário.
        let seen = HashSet::from([21, 22, 30]);
        let procs = [(10, "chrome", 500), (11, "chrome", 300), (12, "chrome", 200), (20, "code", 700), (21, "hangar-native", 900),
            (22, "hangar-cano", 50), (30, "claude", 2000), (40, "hangar-server", 400), (41, "firefox", 100), (42, "kworker", 0),
            (50, "slack", 600), (60, "hangar-server", 650)];
        let top = rest_top(procs, &seen, 40);
        let got: Vec<(&str, u64)> = top.iter().map(|u| (u.name.as_str(), u.rss_bytes)).collect();
        assert_eq!(got, [("chrome", 1000), ("code", 700), ("hangar-server", 650)],
            "app, cano e agente atribuídos e o servidor não entram; o servidor de outro usuário entra");
        assert_eq!(rest_top([(1, "Chrome.Exe", 5), (2, "Chrome.EXE", 4), (3, "Hangar.exe", 7)], &HashSet::from([3]), 0),
            vec![NamedUse { name: "Chrome".into(), rss_bytes: 9 }], "o .exe sai em qualquer caixa");
        assert_eq!(hangar_process("Hangar.Exe"), Some(false), "o app no Windows com o .exe em outra caixa");
    }

    struct Fake(HashMap<u32, ProcStat>);

    impl ProcessReading for Fake {
        fn read(&self, pid: u32) -> Option<ProcStat> { self.0.get(&pid).cloned() }
    }

    fn fake(items: &[(u32, &str, u64, f64)]) -> Fake {
        Fake(items.iter().map(|(pid, name, rss, cpu)| (*pid, ProcStat { name: (*name).into(), rss_bytes: *rss, cpu_pct: Some(*cpu) })).collect())
    }

    #[test]
    fn helpers_are_what_the_hangar_opened_outside_the_sessions() {
        // lançador(60) → servidor(7) → whisper(70) → filho(72), e 71 que sumiu; servidor → cano de sessão(100) → claude(101);
        // app(80) → chromium(81) → renderer(82); cano da reserva(90) → claude(91).
        let procs = fake(&[(60, "hangar-launcher", 5, 0.0), (7, "hangar-server", 400, 4.0), (70, "whisper", 50, 1.0), (72, "sh", 10, 0.5),
            (80, "hangar-native", 300, 2.0), (81, "chromium", 200, 2.0), (82, "chromium", 100, 1.0), (90, "hangar-cano", 20, 0.0),
            (91, "claude", 150, 3.0), (100, "hangar-cano", 30, 0.0), (101, "claude", 900, 9.0)]);
        let children: Children = HashMap::from([(60, vec![7]), (7, vec![70, 71, 100]), (70, vec![72]), (100, vec![101]), (80, vec![81]),
            (81, vec![82]), (90, vec![91])]);
        let roots = [(60, true), (7, false), (7, true), (80, false), (90, true), (100, true)];
        let mut taken = HashSet::from([100, 101]);
        let part = helpers(&roots, &children, &mut taken, &procs).expect("ajudantes");
        assert_eq!((part.key.as_str(), part.count, part.rss_bytes, part.cpu_pct), ("helpers", 7, Some(5 + 50 + 10 + 200 + 100 + 20 + 150), Some(7.5)),
            "lançador, whisper e filho, chromium e renderer, cano da reserva e o claude dele; servidor, app e sessão fora");
        for pid in [7, 80, 60, 70, 72, 81, 82, 90, 91] { assert!(taken.contains(&pid), "{pid} sai do resto do PC"); }

        let mut alone = HashSet::new();
        assert_eq!(helpers(&[(7, false)], &HashMap::new(), &mut alone, &procs), None, "sem processo, a parte não sai");
    }

    #[test]
    fn another_hangar_server_of_the_same_user_and_its_canos_stay_out_of_helpers() {
        // systemd(1) → lançador(60) → servidor(7) → cano(100); outro servidor(200) → cano(201) → claude(202); cano da
        // reserva(300, conhecido) → claude(301); cano solto(400) de ninguém; app(80).
        let parents = HashMap::from([(60, 1), (7, 60), (100, 7), (201, 200), (202, 201), (301, 300)]);
        let names = [(1, "systemd"), (60, "hangar-launcher"), (7, "hangar-server"), (100, "hangar-cano"), (200, "hangar-server"),
            (201, "hangar-cano"), (202, "claude"), (300, "hangar-cano"), (301, "claude"), (400, "hangar-cano"), (80, "hangar-native")];
        let roots = helper_roots(7, |pid| parents.get(&pid).copied(), names, &HashSet::from([300]));
        assert_eq!(roots, [(7, false), (60, true), (300, true), (80, false)], "o lançador, a reserva conhecida e o app; o outro servidor não");

        let procs = fake(&[(60, "hangar-launcher", 5, 0.0), (7, "hangar-server", 400, 4.0), (100, "hangar-cano", 30, 1.0),
            (200, "hangar-server", 700, 9.0), (201, "hangar-cano", 40, 1.0), (202, "claude", 900, 20.0), (300, "hangar-cano", 20, 0.5),
            (301, "claude", 150, 3.0), (400, "hangar-cano", 10, 0.0), (80, "hangar-native", 300, 2.0)]);
        let children: Children = HashMap::from([(1, vec![60]), (60, vec![7]), (7, vec![100]), (200, vec![201]), (201, vec![202]),
            (300, vec![301])]);
        let mut taken = HashSet::new();
        let part = helpers(&roots, &children, &mut taken, &procs).expect("ajudantes");
        assert_eq!((part.count, part.rss_bytes), (4, Some(5 + 30 + 20 + 150)), "lançador, cano do servidor, reserva e o claude dela");
        for pid in [200, 201, 202, 400] { assert!(!taken.contains(&pid), "{pid} é de outro servidor ou de ninguém: resto do PC"); }
    }

    #[test]
    fn helpers_count_in_the_hangar_band() {
        let extra = Part { key: "helpers".into(), count: 3, rss_bytes: Some(200), cpu_pct: Some(4.0), cpu_series: vec![] };
        let pc = bands(&host(16_000, 6_000, Some(50.0)), Some(&server()), Some(&app()), Some(&extra), &providers(), &processes());
        assert_eq!(pc.hangar, Share { rss_bytes: 400 + 300 + 100 + 50 + 200, cpu_pct: Some(3.0) }, "(4 + 2 + 1 + 1 + 4) / 4 núcleos");
        assert_eq!(pc.rest, Share { rss_bytes: 10_000 - 1050 - 3900, cpu_pct: Some(32.25) }, "o resto não conta os ajudantes");
        assert_eq!(pc.hangar_parts.last().map(|p| p.key.as_str()), Some("helpers"));
    }
}
