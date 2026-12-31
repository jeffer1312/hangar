//! O ícone vivo da marca do Hangar e o popover de saúde, a partir do último retrato do Status: as três faixas (Hangar,
//! Agentes e o resto do PC) nos dois anéis, o brilho e o número de problemas sérios. Montado no desenho, que só acontece
//! com dado novo; o desenho fica em `pulse_view.rs`.
use hangar_api::status::{Attention, HostBlock, Machine, MachineState, PcBlock, Severity, StatusSnapshot};

use crate::i18n::tr;
use super::model::{cpu_bands, fill, fit, gb_number, mb, memory_bands, pct_text};
use super::super::costs::dec;

/// Memória usada ou CPU da máquina a partir daqui acendem o brilho amarelo (`HEALTH_WARN_PCT` do core).
pub(crate) const WARN_PCT: f64 = 85.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Glow { Ok, Warn, Bad }

/// A mesma regra do `healthOf` do core, presa aos mesmos casos (`statusHealth.fixtures.json`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Health { pub bad: usize, pub warn: usize, pub glow: Glow }

/// Problema sério que acontece agora. A queda do servidor que já passou (`exits_crash`) é aviso, nunca o número.
pub(crate) fn is_current(item: &Attention) -> bool { item.severity == Severity::Bad && item.code != "exits_crash" }

fn memory_pct(host: &HostBlock) -> Option<f64> {
    (host.mem_total > 0).then(|| host.mem_total.saturating_sub(host.mem_available) as f64 * 100. / host.mem_total as f64)
}

pub(crate) fn health(snapshot: &StatusSnapshot) -> Health {
    let bad = snapshot.attention.iter().filter(|item| is_current(item)).count();
    let warn = snapshot.attention.len() - bad;
    let host = snapshot.host.as_ref();
    let hot = host.and_then(memory_pct).is_some_and(|pct| pct >= WARN_PCT) || host.and_then(|h| h.cpu_pct).is_some_and(|pct| pct >= WARN_PCT);
    Health { bad, warn, glow: if bad > 0 { Glow::Bad } else if hot { Glow::Warn } else { Glow::Ok } }
}

/// Fração de cada faixa (Hangar, Agentes, Resto) no anel, de 0 a 1, na ordem em que enchem.
pub(crate) type Bands = [f32; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Badge { None, Count(usize), Down }

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Icon { pub memory: Bands, pub cpu: Bands, pub glow: Glow, pub badge: Badge }

/// CPU usada da máquina; sem a leitura dela, a soma das faixas.
pub(super) fn cpu_used(pc: &PcBlock, host: Option<&HostBlock>) -> Option<f64> {
    host.and_then(|h| h.cpu_pct).or_else(|| [pc.hangar, pc.agents, pc.rest].iter().map(|s| s.cpu_pct).sum::<Option<f64>>())
}

/// O ícone, com as frações da página (passos de 0,5 %): igual ao anterior, nada redesenha nem reanima. Servidor sem faixas
/// (versão antiga): a memória usada e a CPU da máquina entram no Resto, como o `statusBands` do core. Servidor fora do ar:
/// anéis vazios e o "!", com o brilho vermelho; sem retrato, só a marca.
pub(crate) fn icon(snapshot: Option<&StatusSnapshot>, down: bool) -> Icon {
    const EMPTY: Bands = [0.; 3];
    if down { return Icon { memory: EMPTY, cpu: EMPTY, glow: Glow::Bad, badge: Badge::Down }; }
    let Some(snapshot) = snapshot else { return Icon { memory: EMPTY, cpu: EMPTY, glow: Glow::Ok, badge: Badge::None } };
    let health = health(snapshot);
    let (memory, cpu) = match (&snapshot.pc, &snapshot.host) {
        (Some(pc), Some(host)) => (memory_bands(pc, host), cpu_bands(pc)),
        (Some(pc), None) => (EMPTY, cpu_bands(pc)),
        (None, Some(host)) if host.mem_total > 0 =>
            (fit([0., 0., memory_pct(host).unwrap_or(0.) / 100.]), fit([0., 0., host.cpu_pct.unwrap_or(0.) / 100.])),
        _ => (EMPTY, EMPTY),
    };
    Icon { memory, cpu, glow: health.glow, badge: if health.bad > 0 { Badge::Count(health.bad) } else { Badge::None } }
}

/// Bloco "Memória do PC" ou "CPU do PC" do popover: valor grande, nota, total à direita, barra e legenda das faixas.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tile {
    pub value: String,
    pub note: String,
    pub total: String,
    pub memory_percent: Option<String>,
    pub free: String,
    pub bands: Bands,
    pub legend: [String; 3],
}

/// Uma das sessões que mais gastam; CPU em porcentagem de um núcleo, no texto da tabela da página.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Top { pub name: String, pub provider: String, pub cpu: f64, pub text: String, pub series: Vec<f64> }

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Panel { pub machine: String, pub health: Health, pub sessions: Option<u32>, pub memory: Option<Tile>, pub cpu: Option<Tile>, pub top: Vec<Top> }

/// Se o retrato de uma máquina está na tela: o desta sempre; o de outra chegou, vem a caminho, a leitura falhou (ela
/// segue de pé na lista desta) ou ela está fora do ar na lista desta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach { Ready, Loading, Failed, Unreachable }

/// Uma máquina no trilho do popover e nos chips da página: os anéis e o número dela, como no ícone.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RailItem { pub id: String, pub label: String, pub this: bool, pub reach: Reach, pub icon: Icon }

/// As máquinas da pessoa no retrato, na ordem dele; os apps (`app:`) não são máquina.
pub(crate) fn listed(snapshot: &StatusSnapshot) -> impl Iterator<Item = &Machine> {
    snapshot.machines.iter().flatten().filter(|m| !m.id.starts_with("app:"))
}

/// As outras máquinas de pé na lista desta: as que se pede o retrato.
pub(crate) fn peer_ids(snapshot: &StatusSnapshot) -> impl Iterator<Item = &Machine> {
    listed(snapshot).filter(|m| !m.this_machine && m.state == MachineState::Ok)
}

/// O estado de outra máquina no corpo do popover e na página, o mesmo do trilho: fora do ar na lista desta (ou fora
/// dela) é fora de alcance, sem o retrato guardado; de pé, o que a leitura dela diz.
pub(crate) fn peer_view<'a>(local: &StatusSnapshot, id: &str, reading: (Reach, Option<&'a StatusSnapshot>)) -> (Reach, Option<&'a StatusSnapshot>) {
    if peer_ids(local).any(|m| m.id == id) { reading } else { (Reach::Unreachable, None) }
}

/// A página continua na outra máquina enquanto ela está na lista desta e o servidor desta está de pé: fora do ar, a
/// página volta ao painel de queda dele.
pub(crate) fn page_keeps(local: Option<&StatusSnapshot>, id: &str, server_down: bool) -> bool {
    !server_down && local.is_some_and(|s| listed(s).any(|m| !m.this_machine && m.id == id))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pill { pub label: String, pub this: bool, pub state: MachineState, pub latency: Option<String> }

/// As máquinas do popover com o servidor fora, na ordem do último retrato; fora do ar não mostra latência.
pub(crate) fn pills(snapshot: &StatusSnapshot) -> Vec<Pill> {
    snapshot.machines.iter().flatten().map(|m| Pill {
        label: m.label.clone(),
        this: m.this_machine,
        state: m.state,
        latency: m.latency_ms.filter(|_| m.state == MachineState::Ok).map(|ms| format!("{ms} ms")),
    }).collect()
}

/// Uma máquina própria cadastrada no app, para montar o trilho sem depender do `peers.json` de um servidor.
pub(crate) struct RailServer { pub id: String, pub label: String, pub this: bool, pub unreachable: bool }

/// O trilho a partir dos servidores próprios do app, só com dois ou mais. Funciona mesmo sem retrato do servidor ativo
/// ou com ele fora do ar: os outros continuam clicáveis.
pub(crate) fn rail_servers<'a>(
    servers: &[RailServer],
    local: Option<&'a StatusSnapshot>,
    local_down: bool,
    remote: impl Fn(&str) -> (Reach, Option<&'a StatusSnapshot>),
) -> Vec<RailItem> {
    if servers.len() < 2 { return Vec::new(); }
    servers.iter().map(|s| {
        let (reach, snapshot) = if s.this {
            if local_down { (Reach::Unreachable, None) }
            else if let Some(snap) = local { (Reach::Ready, Some(snap)) }
            else { (Reach::Loading, None) }
        } else if s.unreachable {
            (Reach::Unreachable, None)
        } else {
            remote(&s.id)
        };
        RailItem { id: s.id.clone(), label: s.label.clone(), this: s.this, reach, icon: icon(snapshot, false) }
    }).collect()
}

/// O trilho, só com duas máquinas ou mais. Fora do ar na lista desta, ou sem resposta, os anéis ficam vazios.
pub(crate) fn rail<'a>(local: &StatusSnapshot, remote: impl Fn(&str) -> (Reach, Option<&'a StatusSnapshot>)) -> Vec<RailItem> {
    if listed(local).nth(1).is_none() { return Vec::new(); }
    listed(local).map(|m| {
        let (reach, snapshot) = if m.this_machine { (Reach::Ready, Some(local)) }
            else if m.state != MachineState::Ok { (Reach::Unreachable, None) }
            else { remote(&m.id) };
        RailItem { id: m.id.clone(), label: m.label.clone(), this: m.this_machine, reach, icon: icon(snapshot, false) }
    }).collect()
}

/// Os problemas sérios de agora das outras máquinas com retrato válido, por nome.
pub(crate) fn remote_bad(rail: &[RailItem]) -> Vec<(String, usize)> {
    rail.iter().filter(|item| !item.this).filter_map(|item| match item.icon.badge {
        Badge::Count(n) => Some((item.label.clone(), n)),
        _ => None,
    }).collect()
}

/// O ícone desta máquina com os problemas das outras somados ao número; os anéis seguem os desta.
pub(crate) fn merged(mut icon: Icon, remote: &[(String, usize)]) -> Icon {
    let more: usize = remote.iter().map(|(_, n)| n).sum();
    if more == 0 || icon.badge == Badge::Down { return icon; }
    let mine = match icon.badge { Badge::Count(n) => n, _ => 0 };
    (icon.badge, icon.glow) = (Badge::Count(mine + more), Glow::Bad);
    icon
}

pub(crate) fn panel(snapshot: &StatusSnapshot) -> Panel {
    let (pc, host) = (snapshot.pc.as_ref(), snapshot.host.as_ref());
    let memory = pc.zip(host).map(|(pc, host)| {
        let used = host.mem_total.saturating_sub(host.mem_available) as f64;
        Tile {
            value: mb(used),
            memory_percent: Some(memory_pct(host).map_or_else(|| "—".to_owned(), |p| format!("{} %", p.round()))),
            free: mb(host.mem_available as f64),
            note: fill(tr("status_pulse_memory_used"), &[("pct", &dec(memory_pct(host).unwrap_or(0.), 0))]),
            total: fill(tr("status_pulse_of"), &[("size", &format!("{} GB", gb_number(host.mem_total)))]),
            bands: memory_bands(pc, host),
            legend: [pc.hangar, pc.agents, pc.rest].map(|share| mb(share.rss_bytes as f64)),
        }
    });
    let cpu = pc.map(|pc| {
        let shares = [pc.hangar, pc.agents, pc.rest];
        Tile {
            value: cpu_used(pc, host).map_or_else(|| "—".to_owned(), pct_text),
            memory_percent: None,
            free: cpu_used(pc, host).map_or_else(|| "—".to_owned(), |p| pct_text((100. - p).max(0.))),
            note: tr("status_pulse_cpu_now"),
            total: host.map(|h| fill(tr("status_pulse_cores"), &[("n", &h.cpus.to_string())])).unwrap_or_default(),
            bands: cpu_bands(pc),
            legend: shares.map(|share| share.cpu_pct.map_or_else(|| "—".to_owned(), pct_text)),
        }
    });
    Panel {
        machine: listed(snapshot).find(|m| m.this_machine).map(|m| m.label.clone()).unwrap_or_default(),
        health: health(snapshot),
        // O `open` conta as dormindo, como a rosca da página.
        sessions: snapshot.sessions.as_ref().map(|s| s.open),
        memory,
        cpu,
        top: top_sessions(snapshot),
    }
}

/// As três que mais gastam CPU agora; dormindo e sem leitura ficam fora.
pub(super) fn top_sessions(snapshot: &StatusSnapshot) -> Vec<Top> {
    let mut items: Vec<_> = snapshot.sessions.iter().flat_map(|s| s.items.iter().flatten())
        .filter(|item| !item.asleep).filter_map(|item| item.cpu_pct.map(|cpu| (item, cpu))).collect();
    items.sort_by(|a, b| b.1.total_cmp(&a.1));
    items.into_iter().take(3).map(|(item, cpu)| Top {
        name: item.name.clone(), provider: item.provider.clone(), cpu, text: pct_text(cpu), series: item.cpu_series.clone(),
    }).collect()
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use hangar_api::status::{AttentionTarget, Machine, SessionUse, SessionsBlock, Share};

    use super::*;

    fn base() -> StatusSnapshot {
        serde_json::from_str(include_str!("../../../../crates/hangar-api/tests/fixtures/status.json")).expect("fixture")
    }

    #[test]
    fn health_follows_the_shared_cases_of_the_core() {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../../../packages/core/src/statusHealth.fixtures.json")).expect("casos");
        assert!(!cases.is_empty());
        for case in cases {
            let name = case["name"].as_str().unwrap_or_default().to_owned();
            let snapshot: StatusSnapshot = serde_json::from_value(case["snapshot"].clone()).expect(&name);
            let glow = match case["expected"]["glow"].as_str() { Some("bad") => Glow::Bad, Some("warn") => Glow::Warn, _ => Glow::Ok };
            let expected = Health {
                bad: case["expected"]["bad"].as_u64().unwrap_or(99) as usize,
                warn: case["expected"]["warn"].as_u64().unwrap_or(99) as usize,
                glow,
            };
            assert_eq!(health(&snapshot), expected, "{name}");
        }
    }

    fn close(a: Bands, b: Bands) -> bool { a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6) }

    fn with_pc(mem_total: u64, rss: [u64; 3], cpu: [Option<f64>; 3]) -> StatusSnapshot {
        let mut snapshot = base();
        let host = snapshot.host.as_mut().expect("host na fixture");
        (host.mem_total, host.mem_available, host.cpu_pct) = (mem_total, mem_total / 2, Some(30.));
        let share = |n: usize| Share { rss_bytes: rss[n], cpu_pct: cpu[n] };
        snapshot.pc = Some(PcBlock { hangar: share(0), agents: share(1), rest: share(2), hangar_parts: Vec::new(), rest_top: Vec::new(),
            cpu_history: Vec::new() });
        snapshot.attention.clear();
        snapshot
    }

    #[test]
    fn rings_fill_by_band_over_the_machine() {
        let icon = icon(Some(&with_pc(1000, [100, 250, 150], [Some(2.), Some(20.), Some(8.)])), false);
        assert!(close(icon.memory, [0.1, 0.25, 0.15]), "{:?}", icon.memory);
        assert!(close(icon.cpu, [0.02, 0.2, 0.08]), "{:?}", icon.cpu);
        assert_eq!((icon.glow, icon.badge), (Glow::Ok, Badge::None));
    }

    #[test]
    fn bands_never_pass_the_full_ring_and_missing_cpu_is_empty() {
        // O mesmo corte da página (`fit`): passou da volta, as faixas encolhem na proporção, bordas a 0,5 %.
        let icon = icon(Some(&with_pc(1000, [600, 600, 600], [None, Some(90.), Some(50.)])), false);
        assert!(close(icon.memory, [0.335, 0.33, 0.335]), "{:?}", icon.memory);
        assert!(close(icon.cpu, [0., 0.645, 0.355]), "{:?}", icon.cpu);
    }

    #[test]
    fn noise_below_half_a_percent_keeps_the_same_icon() {
        let icon_of = |rss| icon(Some(&with_pc(1000, rss, [Some(2.), Some(20.), Some(8.)])), false);
        assert_eq!(icon_of([101, 250, 150]), icon_of([100, 250, 150]), "0,1 % a mais não muda o ícone");
        assert_ne!(icon_of([110, 250, 150]), icon_of([100, 250, 150]));
    }

    #[test]
    fn without_the_bands_the_rest_ring_takes_the_machine_use() {
        let mut snapshot = with_pc(1000, [0; 3], [None; 3]);
        snapshot.pc = None;
        let host = snapshot.host.as_mut().expect("host na fixture");
        (host.mem_available, host.cpu_pct) = (400, Some(33.3));
        let icon = icon(Some(&snapshot), false);
        assert!(close(icon.memory, [0., 0., 0.6]), "{:?}", icon.memory);
        assert!(close(icon.cpu, [0., 0., 0.335]), "passos de 0,5 %: {:?}", icon.cpu);
        snapshot.host = None;
        assert_eq!((super::icon(Some(&snapshot), false).memory, super::icon(Some(&snapshot), false).cpu), ([0.; 3], [0.; 3]), "sem máquina, vazio");
    }

    #[test]
    fn the_popover_shows_the_numbers_of_the_page() {
        crate::i18n::english_in_this_thread(false);
        let snapshot = base();
        let panel = panel(&snapshot);
        let (pc, host) = (snapshot.pc.as_ref().expect("faixas"), snapshot.host.as_ref().expect("host"));
        let memory = panel.memory.expect("bloco de memória");
        assert_eq!(memory.bands, memory_bands(pc, host), "o mesmo corte das faixas da página");
        assert_eq!(memory.legend, ["966 MB", "3,2 GB", "17,1 GB"], "os mesmos textos da tabela das faixas");
        let cpu = panel.cpu.expect("bloco de CPU");
        assert_eq!(cpu.bands, cpu_bands(pc));
        assert_eq!(cpu.legend[2], "21,7 %");
        assert_eq!(panel.sessions, Some(12), "o `open`, dormindo incluídas");
    }

    #[test]
    fn server_down_empties_the_rings_and_shows_the_mark() {
        let snapshot = with_pc(1000, [100, 250, 150], [Some(2.), Some(20.), Some(8.)]);
        let icon = icon(Some(&snapshot), true);
        assert_eq!((icon.memory, icon.cpu, icon.glow, icon.badge), ([0.; 3], [0.; 3], Glow::Bad, Badge::Down));
        assert_eq!(super::icon(None, false).badge, Badge::None);
    }

    #[test]
    fn the_badge_counts_only_serious_problems_happening_now() {
        let mut snapshot = with_pc(1000, [0; 3], [None; 3]);
        let item = |severity, code: &str| Attention { severity, code: code.to_owned(), target: AttentionTarget::Host, args: Vec::new() };
        snapshot.attention = vec![item(Severity::Bad, "exits_crash"), item(Severity::Warn, "disk_full")];
        assert_eq!(icon(Some(&snapshot), false).badge, Badge::None, "queda passada e aviso leve não acendem o número");
        snapshot.attention.push(item(Severity::Bad, "host_memory_full"));
        snapshot.attention.push(item(Severity::Bad, "session_dead"));
        let icon = icon(Some(&snapshot), false);
        assert_eq!((icon.badge, icon.glow), (Badge::Count(2), Glow::Bad));
    }

    fn session(name: &str, cpu: Option<f64>, asleep: bool) -> SessionUse {
        SessionUse { name: name.to_owned(), provider: "claude".to_owned(), headless: false, asleep, state: "idle".to_owned(),
            rss_bytes: None, cpu_pct: cpu, created_at: None, cpu_series: vec![1., 2.] }
    }

    #[test]
    fn top_sessions_are_the_three_that_spend_more_cpu() {
        let mut snapshot = base();
        snapshot.sessions = Some(SessionsBlock { open: 5, by_provider: Vec::new(), by_process: Vec::new(), dead: Vec::new(), asleep: 1,
            queued: 0, oldest_queued_secs: None, items: Some(vec![session("a", Some(1.), false), session("b", Some(62.), false),
            session("c", None, false), session("d", Some(9.), false), session("e", Some(18.), false), session("z", Some(99.), true)]) });
        let top: Vec<_> = panel(&snapshot).top.into_iter().map(|t| t.name).collect();
        assert_eq!(top, ["b", "e", "d"]);
        // Servidor antigo, sem `items`: a lista some.
        snapshot.sessions.as_mut().unwrap().items = None;
        assert!(panel(&snapshot).top.is_empty());
    }

    #[test]
    fn tiles_need_the_bands() {
        let mut snapshot = base();
        snapshot.pc = None;
        let panel_old = panel(&snapshot);
        assert!(panel_old.memory.is_none() && panel_old.cpu.is_none(), "servidor antigo: sem blocos das faixas");
        let panel = panel(&with_pc(1000, [100, 250, 150], [Some(2.), Some(20.), Some(8.)]));
        assert!(panel.memory.as_ref().is_some_and(|t| close(t.bands, [0.1, 0.25, 0.15])));
        assert!(panel.cpu.as_ref().is_some_and(|t| close(t.bands, [0.02, 0.2, 0.08])));
    }

    fn machine(id: &str, this: bool, state: MachineState) -> Machine {
        Machine { id: id.to_owned(), label: id.to_owned(), this_machine: this, state, down_since: None, latency_ms: None, server_version: None,
            outdated: false, lan: false, app: None }
    }

    fn bad(n: usize) -> Vec<Attention> {
        (0..n).map(|_| Attention { severity: Severity::Bad, code: "session_dead".to_owned(), target: AttentionTarget::Sessions, args: Vec::new() })
            .collect()
    }

    #[test]
    fn one_machine_has_no_rail_and_apps_are_not_machines() {
        let mut local = with_pc(1000, [100, 250, 150], [Some(2.), Some(20.), Some(8.)]);
        local.machines = Some(vec![machine("pc", true, MachineState::Ok), machine("app:phone", false, MachineState::Ok)]);
        assert!(rail(&local, |_| (Reach::Loading, None)).is_empty(), "uma máquina e um app: sem trilho");
        local.machines.as_mut().unwrap().push(machine("mac", false, MachineState::Ok));
        let ids: Vec<_> = rail(&local, |_| (Reach::Loading, None)).into_iter().map(|item| item.id).collect();
        assert_eq!(ids, ["pc", "mac"]);
    }

    #[test]
    fn the_rail_takes_each_machine_rings_and_count() {
        let mut local = with_pc(1000, [100, 250, 150], [Some(2.), Some(20.), Some(8.)]);
        local.attention = bad(1);
        local.machines = Some(vec![machine("pc", true, MachineState::Ok), machine("mac", false, MachineState::Ok),
            machine("vm", false, MachineState::Down), machine("nb", false, MachineState::Ok), machine("srv", false, MachineState::Ok)]);
        let mut mac = with_pc(1000, [200, 100, 100], [Some(5.), Some(5.), Some(5.)]);
        mac.attention = bad(2);
        let items = rail(&local, |id| match id {
            "mac" => (Reach::Ready, Some(&mac)),
            "nb" => (Reach::Unreachable, None),
            "vm" => panic!("máquina fora do ar na lista desta não é pedida"),
            _ => (Reach::Loading, None),
        });
        let look: Vec<_> = items.iter().map(|item| (item.id.as_str(), item.reach, item.icon.badge)).collect();
        assert_eq!(look, [("pc", Reach::Ready, Badge::Count(1)), ("mac", Reach::Ready, Badge::Count(2)), ("vm", Reach::Unreachable, Badge::None),
            ("nb", Reach::Unreachable, Badge::None), ("srv", Reach::Loading, Badge::None)]);
        assert!(close(items[1].icon.memory, [0.2, 0.1, 0.1]), "os anéis da outra máquina");
        assert_eq!(items[2].icon.memory, [0.; 3], "fora do ar: anéis vazios");
    }

    #[test]
    fn the_icon_sums_the_serious_problems_of_every_machine() {
        let items = |counts: [usize; 2]| {
            let mut local = with_pc(1000, [0; 3], [None; 3]);
            local.attention = bad(counts[0]);
            local.machines = Some(vec![machine("pc", true, MachineState::Ok), machine("notebook", false, MachineState::Ok)]);
            let mut remote = with_pc(1000, [0; 3], [None; 3]);
            remote.attention = bad(counts[1]);
            (icon(Some(&local), false), rail(&local, |_| (Reach::Ready, Some(&remote))))
        };
        let (local, rail) = items([1, 2]);
        let remote = remote_bad(&rail);
        assert_eq!(remote, [("notebook".to_owned(), 2)], "esta máquina não entra nas outras");
        assert_eq!(merged(local, &remote).badge, Badge::Count(3));
        let (local, rail) = items([0, 1]);
        let icon = merged(local, &remote_bad(&rail));
        assert_eq!((icon.badge, icon.glow), (Badge::Count(1), Glow::Bad), "só a outra com problema: o brilho também");
        let (local, rail) = items([0, 0]);
        assert_eq!(merged(local, &remote_bad(&rail)), local);
        assert_eq!(merged(super::icon(None, true), &[("notebook".to_owned(), 2)]).badge, Badge::Down, "servidor fora: o \"!\" fica");
    }

    #[test]
    fn a_machine_down_in_this_list_is_unreachable_even_with_a_cached_snapshot() {
        let mut local = with_pc(1000, [0; 3], [None; 3]);
        local.machines = Some(vec![machine("pc", true, MachineState::Ok), machine("mac", false, MachineState::Ok),
            machine("vm", false, MachineState::Down)]);
        let cached = with_pc(1000, [100, 100, 100], [None; 3]);
        assert!(matches!(peer_view(&local, "mac", (Reach::Ready, Some(&cached))), (Reach::Ready, Some(_))));
        assert_eq!(peer_view(&local, "mac", (Reach::Loading, None)).0, Reach::Loading);
        assert!(matches!(peer_view(&local, "vm", (Reach::Ready, Some(&cached))), (Reach::Unreachable, None)), "fora do ar: nem o retrato guardado");
        assert!(matches!(peer_view(&local, "vm", (Reach::Loading, None)), (Reach::Unreachable, None)), "nunca carregando para sempre");
        assert!(matches!(peer_view(&local, "gone", (Reach::Ready, Some(&cached))), (Reach::Unreachable, None)), "saiu da lista");
    }

    #[test]
    fn the_page_leaves_the_other_machine_when_this_server_is_down_or_it_left_the_list() {
        let mut local = with_pc(1000, [0; 3], [None; 3]);
        local.machines = Some(vec![machine("pc", true, MachineState::Ok), machine("vm", false, MachineState::Down)]);
        assert!(page_keeps(Some(&local), "vm", false), "a máquina fora do ar segue na página, como fora de alcance");
        assert!(!page_keeps(Some(&local), "vm", true), "servidor desta fora: painel de queda");
        assert!(!page_keeps(Some(&local), "gone", false));
        assert!(!page_keeps(Some(&local), "pc", false), "esta máquina não é outra");
        assert!(!page_keeps(None, "vm", false));
    }

    #[test]
    fn the_down_popover_keeps_the_machines_and_hides_the_latency_of_the_down_one() {
        let mut local = with_pc(1000, [0; 3], [None; 3]);
        let mut mac = machine("mac", false, MachineState::Down);
        mac.latency_ms = Some(40);
        let mut pc = machine("pc", true, MachineState::Ok);
        pc.latency_ms = Some(0);
        local.machines = Some(vec![pc, mac]);
        let pills: Vec<_> = pills(&local).into_iter().map(|p| (p.label, p.state, p.latency)).collect();
        assert_eq!(pills, [("pc".to_owned(), MachineState::Ok, Some("0 ms".to_owned())), ("mac".to_owned(), MachineState::Down, None)]);
    }

    #[test]
    fn rail_servers_shows_every_app_server_even_when_active_is_down_or_has_no_peers() {
        let mut local = with_pc(1000, [100, 250, 150], [Some(2.), Some(20.), Some(8.)]);
        local.machines = Some(vec![machine("pc", true, MachineState::Ok)]);
        let mut note = with_pc(1000, [200, 100, 100], [Some(5.), Some(5.), Some(5.)]);
        note.attention = bad(2);
        let one = [RailServer { id: "https://a.test".into(), label: "Casa".into(), this: true, unreachable: false }];
        assert!(rail_servers(&one, Some(&local), false, |_| (Reach::Loading, None)).is_empty());
        let servers = [
            RailServer { id: "https://a.test".into(), label: "Casa".into(), this: true, unreachable: false },
            RailServer { id: "https://b.test".into(), label: "Notebook".into(), this: false, unreachable: false },
            RailServer { id: "https://c.test".into(), label: "VPS".into(), this: false, unreachable: true },
        ];
        let items = rail_servers(&servers, None, true, |id| match id {
            "https://b.test" => (Reach::Ready, Some(&note)),
            "https://c.test" => panic!("servidor offline não é lido"),
            _ => (Reach::Loading, None),
        });
        let look: Vec<_> = items.iter().map(|i| (i.label.as_str(), i.this, i.reach, i.icon.badge)).collect();
        assert_eq!(look, [
            ("Casa", true, Reach::Unreachable, Badge::None),
            ("Notebook", false, Reach::Ready, Badge::Count(2)),
            ("VPS", false, Reach::Unreachable, Badge::None),
        ]);
    }
}
