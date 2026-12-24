//! O que a página Status mostra, montado na chegada do retrato e nunca no desenho. Cada bloco existe só
//! quando o servidor mandou a fonte dele: bloco ausente some da tela. Os tempos relativos ("há 2 h") contam
//! do `generated_at` do retrato, não do relógio deste computador.
use chrono::{DateTime, Datelike, NaiveDateTime, TimeZone, Timelike, Utc};

use hangar_api::status::{
    Attention, AttentionTarget, ConnectState, ConnectStep, DirSize, DiskUse, Exit, ExitKind, HostBlock, LeftoversBlock, Machine, MachineState,
    OutsideBlock, Part, PcBlock, ServerBlock, SessionUse, SessionsBlock, Severity, SlowBlock, StatusSnapshot, UpdateBlock, WatchdogKind,
};

use crate::i18n::{tr, tr_shared, tr_web};
use super::super::costs::dec;
use super::super::side::ago;

pub(super) const MIB: f64 = (1u64 << 20) as f64;
pub(super) const GIB: f64 = (1u64 << 30) as f64;
const WEEK_SECS: f64 = 7. * 86_400.;

/// Papel da cor; a vista troca pelo token do tema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone { Ok, Warn, Bad, Faint, Accent }

pub(crate) enum Block {
    Health(Health),
    Pc(Pc),
    SessionsKind(SessionsKind),
    HangarParts(HangarParts),
    CpuLive(CpuLive),
    Machines(Machines),
    Memory(Memory),
    SessionTable(SessionTable),
    Slow(Slow),
    Host(Host),
    Outside(Outside),
}

/// `connect`: o aviso de erro do Connect se resolve na página dele, não no bloco do Status.
pub(crate) struct AttentionItem { pub tone: Tone, pub text: String, pub target: AttentionTarget, pub connect: bool }

pub(crate) struct Health {
    pub title: String,
    /// "De pé há 3 d 4 h"; ausente sem o bloco do servidor.
    pub uptime: Option<String>,
    pub version: Option<String>,
    pub items: Vec<AttentionItem>,
}

/// As três faixas de consumo, na ordem em que enchem os anéis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Band { Hangar, Agents, Rest }

pub(crate) const BANDS: [Band; 3] = [Band::Hangar, Band::Agents, Band::Rest];

pub(crate) struct BandRow { pub band: Band, pub name: String, pub memory: String, pub cpu: String }

/// O PC agora: frações dos anéis (memória do total, CPU da máquina) e a tabela das faixas.
pub(crate) struct PcNow {
    pub mem: [f32; 3],
    pub cpu: [f32; 3],
    /// Memória usada da máquina, "24 %".
    pub used: String,
    pub memory_total: String,
    pub cpu_value: String,
    pub cores: String,
    pub rows: Vec<BandRow>,
    pub free_memory: String,
    pub free_cpu: String,
}

/// "Este PC agora": anéis e faixas (com `pc` e `host`), os 7 dias e a atualização (com `exits` ou `update`).
pub(crate) struct Pc { pub now: Option<PcNow>, pub days: Option<Days>, pub chips: Vec<String> }

pub(crate) struct SessionsKind { pub total: u32, pub terminal: u32, pub headless: u32, pub asleep: u32 }

pub(crate) struct PartRow {
    pub key: String,
    pub name: String,
    pub sub: String,
    pub slot: usize,
    pub memory: String,
    /// "3,1 % de 1 núcleo".
    pub cpu: String,
    /// Porcentagem de um núcleo, mais antigo primeiro; vazia no retrato leve.
    pub series: Vec<f64>,
}

pub(crate) struct HangarParts { pub hint: Option<String>, pub parts: Vec<PartRow> }

pub(crate) struct BandSample { pub hangar: f64, pub agents: f64, pub rest: f64, pub ago: String }

pub(crate) struct CpuLive { pub points: Vec<BandSample>, pub label: Option<String> }

/// Pontos de 15 s em 5 min.
pub(crate) const FIVE_MIN_POINTS: usize = 20;

pub(crate) struct Event { pub pos: f32, pub kind: ExitKind, pub title: String, pub detail: Option<String> }

pub(crate) struct Timeline { pub days: Vec<String>, pub events: Vec<Event>, pub has_restart: bool }

pub(crate) struct UpdateLine { pub title: String, pub meta: String }

pub(crate) struct Days { pub hint: Option<String>, pub timeline: Option<Timeline>, pub update: Option<UpdateLine> }

pub(crate) struct MachineCard {
    pub id: String,
    pub tone: Tone,
    pub name: String,
    pub tag: Option<String>,
    /// "42 ms" e quantos tracinhos do sinal acendem (1 a 3).
    pub latency: Option<(String, u8)>,
    /// Sem latência: "De pé", "Fora há 2 h", "Sem resposta".
    pub state: Option<(String, Tone)>,
    pub server: String,
    pub outdated: bool,
    pub app: Option<String>,
}

pub(crate) struct Machines { pub cards: Vec<MachineCard>, pub alone: bool, pub summary: String }

pub(crate) struct Cell { pub label: String, pub size: String, pub weight: f32 }

pub(crate) struct MemGroup { pub band: Band, pub title: String, pub weight: f32, pub cells: Vec<Cell> }

pub(crate) struct Memory { pub hint: String, pub groups: Vec<MemGroup> }

/// Pedaço de uma barra dividida; `slot` é a cor de série (0 = espaço livre).
pub(crate) struct Seg { pub label: String, pub count: Option<String>, pub weight: f32, pub inside: Option<String>, pub tip: String, pub slot: usize }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChipIcon { None, Clean, Check }

pub(crate) struct Chip { pub icon: ChipIcon, pub bold: Option<String>, pub text: String, pub tone: Tone, pub tip: Option<String> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StateLook { Working, Idle, Waiting, Asleep }

pub(crate) struct SessionRow {
    pub name: String,
    pub provider: String,
    /// "Claude · terminal".
    pub kind: String,
    pub headless: bool,
    pub state: String,
    pub look: StateLook,
    /// Porcentagem de um núcleo.
    pub cpu: Option<f64>,
    pub cpu_text: String,
    pub series: Vec<f64>,
    pub memory: Option<u64>,
    pub memory_text: String,
    /// Segundos desde a criação, contados do retrato.
    pub age: Option<i64>,
    pub age_text: String,
    /// Gasta muito: a linha ganha a faixa amarela.
    pub hot: bool,
}

/// Coluna da ordem da tabela; números do maior para o menor, textos em ordem alfabética.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Column { Name, State, #[default] Cpu, Memory, Age }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Filter { #[default] All, Terminal, Headless }

/// `rows` ausente: servidor sem `items`, só os sinais.
pub(crate) struct SessionTable { pub hint: String, pub rows: Option<Vec<SessionRow>>, pub chips: Vec<Chip> }

pub(crate) struct Hour { pub slow: u32, pub errors: u32, pub label: Option<String>, pub tip: String, pub when: String }

pub(crate) struct Route { pub route: String, pub share: f32, pub bad: bool, pub value: String, pub tip: String }

pub(crate) struct Slow { pub hint: String, pub hours: Vec<Hour>, pub max: u32, pub watchdog: Option<String>, pub routes: Vec<Route> }

pub(crate) struct Meter { pub name: String, pub pct: f32, pub tone: Tone, pub figure: String, pub tip: String }

pub(crate) struct Host { pub hint: String, pub meters: Vec<Meter>, pub disk: Vec<Seg> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TileIcon { Globe, Tunnel, Key }

pub(crate) struct Tile { pub icon: TileIcon, pub tone: Tone, pub title: String, pub value: String }

pub(crate) struct Outside { pub tiles: Vec<Tile>, pub chips: Vec<Chip> }

impl SessionsKind {
    /// Fração de cada tipo: com terminal, sem terminal e dormindo.
    pub(crate) fn shares(&self) -> [f32; 3] {
        let sum = self.terminal + self.headless + self.asleep;
        if sum == 0 { return [0.; 3]; }
        [self.terminal, self.headless, self.asleep].map(|n| n as f32 / sum as f32)
    }
}

/// Os valores dos anéis da página, para a animação da troca: memória e CPU por faixa, e os tipos de sessão.
pub(crate) fn ring_values(blocks: &[Block]) -> Vec<f32> {
    let mut values = vec![0.; 9];
    for block in blocks {
        match block {
            Block::Pc(Pc { now: Some(now), .. }) => { values[..3].copy_from_slice(&now.mem); values[3..6].copy_from_slice(&now.cpu); }
            Block::SessionsKind(kind) => values[6..].copy_from_slice(&kind.shares()),
            _ => {}
        }
    }
    values
}

/// Os blocos da tela, na ordem do mock, no fuso deste computador.
pub(crate) fn view_model(snapshot: &StatusSnapshot) -> Vec<Block> { view_model_in(snapshot, &chrono::Local) }

pub(crate) fn view_model_in<Tz: TimeZone>(snapshot: &StatusSnapshot, tz: &Tz) -> Vec<Block> {
    let now = snapshot_now(snapshot);
    let items = snapshot.sessions.as_ref().and_then(|s| s.items.as_deref());
    let mut blocks = vec![Block::Health(health(snapshot, now))];
    if let Some(pc) = pc_block(snapshot, now, tz) { blocks.push(Block::Pc(pc)); }
    if let (Some(sessions), Some(items)) = (&snapshot.sessions, items) { blocks.push(Block::SessionsKind(sessions_kind(sessions.open, items))); }
    if let Some(parts) = hangar_parts(snapshot.pc.as_ref(), snapshot.server.as_ref()) { blocks.push(Block::HangarParts(parts)); }
    if let Some(pc) = &snapshot.pc { blocks.push(Block::CpuLive(cpu_live(pc, now))); }
    if let Some(machines) = &snapshot.machines { blocks.push(Block::Machines(machine_cards(machines, now))); }
    if let (Some(pc), Some(host)) = (&snapshot.pc, &snapshot.host) { blocks.push(Block::Memory(memory(pc, host, items))); }
    // Servidor antigo, sem as linhas: o bloco fica com os sinais (abertas, caídas, fila), destino dos avisos de sessão.
    if let Some(sessions) = &snapshot.sessions { blocks.push(Block::SessionTable(session_table(sessions, items, now))); }
    if let Some(slow) = &snapshot.slow { blocks.push(Block::Slow(slow_block(slow, tz))); }
    if let Some(host) = &snapshot.host { blocks.push(Block::Host(host_block(host))); }
    if let Some(outside) = outside_block(snapshot.outside.as_ref(), snapshot.leftovers.as_ref()) { blocks.push(Block::Outside(outside)); }
    blocks
}

// ---------------------------------------------------------------------------------------------
// Texto

pub(super) fn fill(text: String, params: &[(&str, &str)]) -> String {
    params.iter().fold(text, |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
}

/// Memória de processo: "412 MB" até mil, depois "2,1 GB".
pub(crate) fn mb(bytes: f64) -> String {
    let mib = bytes / MIB;
    if mib < 1000. { format!("{} MB", mib.round()) } else { format!("{} GB", dec(bytes / GIB, 1)) }
}

/// Duração curta: "4 min", "2 h", "3 d 4 h".
pub(crate) fn span(secs: i64) -> String {
    let secs = secs.max(0);
    match secs {
        s if s < 60 => tr("status_under_minute"),
        s if s < 3_600 => format!("{} min", s / 60),
        s if s < 86_400 => format!("{} h", s / 3_600),
        s => match (s % 86_400) / 3_600 { 0 => format!("{} d", s / 86_400), h => format!("{} d {h} h", s / 86_400) },
    }
}

fn parse(ts: &str) -> Option<DateTime<Utc>> { DateTime::parse_from_rfc3339(ts).ok().map(|d| d.with_timezone(&Utc)) }

fn count(n: u64, one: String, many: String) -> String { if n == 1 { one } else { fill(many, &[("n", &n.to_string())]) } }

/// Gigabytes de disco e memória da máquina: uma casa abaixo de 100 (sem ",0"), inteiro acima.
pub(super) fn gb_number(bytes: u64) -> String {
    let gib = bytes as f64 / GIB;
    if gib >= 100. { return format!("{}", gib.round()); }
    let text = format!("{gib:.1}");
    let text = text.strip_suffix(".0").unwrap_or(&text).to_owned();
    text.replace('.', &tr("decimal"))
}

pub(crate) fn pct_text(pct: f64) -> String { format!("{} %", dec(pct, 1)) }

fn local<Tz: TimeZone>(at: DateTime<Utc>, tz: &Tz) -> NaiveDateTime { at.with_timezone(tz).naive_local() }

fn list_item(key_text: String, index: usize) -> String { key_text.split(',').nth(index).unwrap_or_default().trim().to_owned() }

/// "15 nov, 03:12" (en "Nov 15, 03:12").
fn date_time(at: NaiveDateTime) -> String {
    fill(tr("status_date"), &[("day", &at.day().to_string()), ("month", &list_item(tr("status_months"), at.month0() as usize)),
        ("time", &format!("{:02}:{:02}", at.hour(), at.minute()))])
}

/// Mesmos códigos e chaves do Expo (`status_exit_cause_*`); o que não tem frase própria vai em "Causa: <código>".
fn cause_text(cause: &str) -> String {
    tr_web(&format!("status_exit_cause_{cause}"), &Default::default())
        .unwrap_or_else(|| tr_shared("status_exit_cause_other", &[("code", cause)]))
}

// ---------------------------------------------------------------------------------------------
// Saúde

pub(super) fn attention_text(item: &Attention, now: DateTime<Utc>) -> String {
    let names: &[&str] = match item.code.as_str() {
        "machine_down" => &["name", "since"],
        "exits_crash" | "server_errors" | "watchdog" => &["count"],
        "machine_outdated" => &["name", "version"],
        "app_version_differs" => &["host", "version", "server"],
        "disk_full" | "tmp_full" => &["pct"],
        "session_dead" => &["name"],
        "queue_stuck" => &["minutes"],
        "host_memory_full" => &["pct", "name", "size"],
        "connect_failed" => &["error"],
        _ => &[],
    };
    let mut values = item.args.clone();
    // O tamanho vem em bytes; sem programa de fora a frase é outra.
    let no_top = item.code == "host_memory_full" && values.get(1).is_none_or(String::is_empty);
    if item.code == "host_memory_full" && let Some(size) = values.get_mut(2) && let Ok(bytes) = size.parse::<u64>() {
        *size = mb(bytes as f64);
    }
    // A ligação que parou num passo manda o código do passo; a frase é a mesma da tela do Connect.
    if item.code == "connect_failed" && let Some(cause) = values.get_mut(0) && let Some(key) = super::super::connect::stage_failure(cause) {
        *cause = tr_shared(key, &[]);
    }
    // A queda vem como horário; a frase diz há quanto tempo.
    if item.code == "machine_down" && let Some(since) = values.get_mut(1) {
        *since = parse(since).map(|at| span((now - at).num_seconds())).unwrap_or_else(|| "—".into());
    }
    let params: Vec<(&str, &str)> = names.iter().copied().zip(values.iter().map(String::as_str)).collect();
    let key = if no_top { "status_attention_host_memory_full_no_top".to_owned() } else { format!("status_attention_{}", item.code) };
    let text = tr_shared(&key, &params);
    // Código que esta versão não conhece aparece cru, nunca some.
    if text == key { item.code.clone() } else { text }
}

/// O "agora" do retrato: os tempos relativos contam dele, não do relógio deste computador.
pub(super) fn snapshot_now(snapshot: &StatusSnapshot) -> DateTime<Utc> { parse(&snapshot.generated_at).unwrap_or_else(Utc::now) }

/// O relógio da máquina pode estar adiantado. Uma data inválida não comprova que a leitura é nova.
pub(super) fn reading_age(snapshot: &StatusSnapshot, now: DateTime<Utc>) -> Option<String> {
    let generated = parse(&snapshot.generated_at)?;
    if generated > now { return None; }
    let seconds = (now - generated).num_seconds();
    if seconds == 0 { return Some(tr_shared("status_updated_now", &[])); }
    let time = if seconds < 60 { tr_shared("status_updated_seconds", &[("n", &seconds.to_string())]) } else { span(seconds) };
    Some(tr_shared("status_updated_ago", &[("time", &time)]))
}

/// "De pé há …", pelo início do servidor.
pub(super) fn uptime(snapshot: &StatusSnapshot, now: DateTime<Utc>) -> Option<String> {
    let at = parse(&snapshot.server.as_ref()?.started_at)?;
    Some(fill(tr("status_uptime"), &[("span", &span((now - at).num_seconds()))]))
}

pub(super) fn attention_item(item: &Attention, now: DateTime<Utc>) -> AttentionItem {
    AttentionItem {
        tone: if item.severity == Severity::Bad { Tone::Bad } else { Tone::Warn },
        text: attention_text(item, now),
        target: item.target,
        connect: item.code == "connect_failed",
    }
}

fn health(snapshot: &StatusSnapshot, now: DateTime<Utc>) -> Health {
    let items: Vec<AttentionItem> = snapshot.attention.iter().map(|item| attention_item(item, now)).collect();
    let title = if items.is_empty() { tr("status_all_ok") } else { count(items.len() as u64, tr("status_points_one"), tr("status_points_many")) };
    Health {
        title,
        uptime: uptime(snapshot, now),
        version: snapshot.server.as_ref().map(|s| s.version.clone()),
        items,
    }
}

// ---------------------------------------------------------------------------------------------
// Este PC: as três faixas

fn dash() -> String { "—".into() }

pub(crate) fn band_name(band: Band) -> String {
    tr_shared(match band { Band::Hangar => "status_band_hangar", Band::Agents => "status_band_agents", Band::Rest => "status_band_rest" }, &[])
}

/// Frações que somam no máximo uma volta: o RSS somado conta memória compartilhada e pode passar do total. As bordas
/// vão a passos de 0,5 %: o ruído de uma leitura para outra não reanima o anel, e a soma nunca passa da volta.
pub(super) fn fit(parts: [f64; 3]) -> [f32; 3] {
    let parts = parts.map(|p| if p.is_finite() { p.max(0.) } else { 0. });
    let sum: f64 = parts.iter().sum();
    let k = if sum > 1. { 1. / sum } else { 1. };
    let (mut end, mut edge) = (0., 0.);
    let mut shares = [0f32; 3];
    for (share, p) in shares.iter_mut().zip(parts) {
        end += p * k;
        let next = (end * 200.).round() / 200.;
        *share = (next - edge) as f32;
        edge = next;
    }
    shares
}

/// Memória de cada faixa sobre o total da máquina; a página e o ícone usam esta mesma conta.
pub(super) fn memory_bands(pc: &PcBlock, host: &HostBlock) -> [f32; 3] {
    let total = host.mem_total.max(1) as f64;
    fit([pc.hangar, pc.agents, pc.rest].map(|s| s.rss_bytes as f64 / total))
}

/// CPU de cada faixa, que já vem em porcentagem da máquina.
pub(super) fn cpu_bands(pc: &PcBlock) -> [f32; 3] { fit([pc.hangar, pc.agents, pc.rest].map(|s| s.cpu_pct.unwrap_or(0.) / 100.)) }

fn pc_now(pc: &PcBlock, host: &HostBlock) -> PcNow {
    let total = host.mem_total.max(1) as f64;
    let shares = [pc.hangar, pc.agents, pc.rest];
    let used = host.mem_total.saturating_sub(host.mem_available);
    let rows = BANDS.into_iter().zip(shares).map(|(band, s)| BandRow {
        band, name: band_name(band), memory: mb(s.rss_bytes as f64), cpu: s.cpu_pct.map(pct_text).unwrap_or_else(dash),
    }).collect();
    let cpu_used = super::pulse::cpu_used(pc, Some(host));
    PcNow {
        mem: memory_bands(pc, host),
        cpu: cpu_bands(pc),
        used: if host.mem_total == 0 { dash() } else { format!("{} %", (used as f64 * 100. / total).round()) },
        memory_total: tr_shared("status_memory_hint", &[("used", &mb(used as f64)), ("total", &format!("{} GB", gb_number(host.mem_total)))]),
        cpu_value: cpu_used.map(pct_text).unwrap_or_else(dash),
        cores: fill(tr("status_pulse_cores"), &[("n", &host.cpus.to_string())]),
        rows,
        free_memory: mb(host.mem_available as f64),
        free_cpu: cpu_used.map(|c| pct_text((100. - c).max(0.))).unwrap_or_else(dash),
    }
}

fn pc_block<Tz: TimeZone>(snapshot: &StatusSnapshot, now: DateTime<Utc>, tz: &Tz) -> Option<Pc> {
    let live = match (&snapshot.pc, &snapshot.host) { (Some(pc), Some(host)) => Some(pc_now(pc, host)), _ => None };
    let days = (snapshot.exits.is_some() || snapshot.update.is_some())
        .then(|| days(snapshot.exits.as_ref().map(|e| e.items.as_slice()), snapshot.update.as_ref(), now, tz));
    if live.is_none() && days.is_none() { return None; }
    let mut chips = Vec::new();
    // Os leves como o resumo do ícone conta: a queda já passada é aviso, não problema sério.
    let soft = super::pulse::health(snapshot).warn;
    if soft == 1 { chips.push(tr_shared("status_pop_soft_one", &[])); }
    if soft > 1 { chips.push(tr_shared("status_pop_soft", &[("count", &soft.to_string())])); }
    if let Some(server) = &snapshot.server { chips.push(server.version.clone()); }
    if let Some(host) = &snapshot.host {
        chips.push(fill(tr("status_pc_disk"), &[("used", &gb_number(host.disk_home.used)), ("total", &gb_number(host.disk_home.total))]));
    }
    Some(Pc { now: live, days, chips })
}

/// O total é o `open` do servidor (dormindo incluídas), o mesmo número do popover; os tipos vêm das linhas.
fn sessions_kind(open: u32, items: &[SessionUse]) -> SessionsKind {
    let n = |pick: fn(&SessionUse) -> bool| items.iter().filter(|s| pick(s)).count() as u32;
    SessionsKind { total: open, terminal: n(|s| !s.asleep && !s.headless), headless: n(|s| !s.asleep && s.headless), asleep: n(|s| s.asleep) }
}

/// CPU de uma parte ou sessão, que vem em porcentagem de um núcleo.
fn core_text(pct: f64) -> String { tr_shared("status_part_cpu", &[("value", &pct_text(pct))]) }

fn part_row(part: &Part) -> PartRow {
    let shared = |key: &str| tr_shared(key, &[]);
    let (name, sub, slot) = match part.key.as_str() {
        "server" => (shared("status_part_server"), "hangar-server".to_owned(), 1),
        "app" => (shared("status_part_app"), shared("status_part_app_sub"), 4),
        "cano" => (shared("status_part_cano"), tr_shared("status_part_cano_sub", &[("count", &part.count.to_string())]), 3),
        "tmux" => (shared("status_part_tmux"), shared("status_part_tmux_sub"), 5),
        "helpers" => (shared("status_part_helpers"), shared("status_part_helpers_sub"), 5),
        other => (other.to_owned(), String::new(), 5),
    };
    PartRow {
        key: part.key.clone(), name, sub, slot,
        memory: part.rss_bytes.map(|b| mb(b as f64)).unwrap_or_else(dash),
        cpu: part.cpu_pct.map(core_text).unwrap_or_else(dash),
        series: part.cpu_series.clone(),
    }
}

fn hangar_parts(pc: Option<&PcBlock>, server: Option<&ServerBlock>) -> Option<HangarParts> {
    if let Some(pc) = pc.filter(|pc| !pc.hangar_parts.is_empty()) {
        let size = mb(pc.hangar.rss_bytes as f64);
        let hint = Some(match pc.hangar.cpu_pct { Some(cpu) => format!("{size} · {}", pct_text(cpu)), None => size });
        return Some(HangarParts { hint, parts: pc.hangar_parts.iter().map(part_row).collect() });
    }
    // Servidor sem as faixas (antigo, ou antes da primeira amostra): só o processo dele, com a curva da última hora.
    let server = server?;
    Some(HangarParts { hint: None, parts: vec![PartRow {
        key: "server".into(), name: tr_shared("status_part_server", &[]), sub: "hangar-server".into(), slot: 1,
        memory: mb(server.rss_bytes as f64), cpu: server.cpu_pct.map(core_text).unwrap_or_else(dash),
        series: server.cpu_series.iter().map(|p| p.v).collect(),
    }] })
}

fn cpu_live(pc: &PcBlock, now: DateTime<Utc>) -> CpuLive {
    let points = pc.cpu_history.iter().map(|p| BandSample {
        hangar: p.hangar, agents: p.agents, rest: p.rest,
        ago: parse(&p.ts).map(|at| ago((now - at).num_seconds() as f64)).unwrap_or_default(),
    }).collect();
    let label = pc.cpu_history.last().map(|p| tr_shared("status_cpu_chart", &[("hangar", &pct_text(p.hangar)), ("agents", &pct_text(p.agents)),
        ("rest", &pct_text(p.rest))]));
    CpuLive { points, label }
}

impl CpuLive {
    /// Os pontos do período escolhido: os últimos 5 min ou a hora inteira.
    pub(crate) fn window(&self, hour: bool) -> &[BandSample] {
        if hour { &self.points } else { &self.points[self.points.len().saturating_sub(FIVE_MIN_POINTS)..] }
    }
}

// ---------------------------------------------------------------------------------------------
// Onde está a memória

fn cell(label: String, bytes: u64) -> Cell { Cell { label, size: mb(bytes as f64), weight: bytes as f32 } }

/// As três sessões que mais gastam e o resto somado numa célula.
fn agent_cells(items: Option<&[SessionUse]>) -> Vec<Cell> {
    let mut with: Vec<&SessionUse> = items.unwrap_or_default().iter().filter(|s| s.rss_bytes.is_some_and(|b| b > 0)).collect();
    with.sort_by_key(|s| std::cmp::Reverse(s.rss_bytes));
    let mut cells: Vec<Cell> = with.iter().take(3).map(|s| cell(format!("{} · {}", s.name, provider_name(&s.provider)), s.rss_bytes.unwrap_or(0))).collect();
    let more = &with[with.len().min(3)..];
    if !more.is_empty() {
        cells.push(cell(tr_shared("status_memory_more", &[("count", &more.len().to_string())]), more.iter().filter_map(|s| s.rss_bytes).sum()));
    }
    cells
}

fn memory(pc: &PcBlock, host: &HostBlock, items: Option<&[SessionUse]>) -> Memory {
    let mut hangar: Vec<Cell> = pc.hangar_parts.iter().filter_map(|p| Some(cell(part_row(p).name, p.rss_bytes.filter(|b| *b > 0)?))).collect();
    hangar.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    let mut rest: Vec<Cell> = pc.rest_top.iter().map(|n| cell(n.name.clone(), n.rss_bytes)).collect();
    let named: u64 = pc.rest_top.iter().map(|n| n.rss_bytes).sum();
    if pc.rest.rss_bytes > named { rest.push(cell(tr_shared("status_memory_others", &[]), pc.rest.rss_bytes - named)); }
    let total = (pc.hangar.rss_bytes + pc.agents.rss_bytes + pc.rest.rss_bytes).max(1) as f32;
    let groups = [(Band::Hangar, pc.hangar.rss_bytes, hangar), (Band::Agents, pc.agents.rss_bytes, agent_cells(items)), (Band::Rest, pc.rest.rss_bytes, rest)]
        .into_iter().filter(|(_, bytes, _)| *bytes > 0).map(|(band, bytes, mut cells)| {
            // Faixa sem detalhe vira uma célula só, com o total dela.
            if cells.is_empty() { cells.push(cell(band_name(band), bytes)); }
            // Um piso de largura: a faixa pequena ainda mostra o nome.
            MemGroup { band, title: format!("{} · {}", band_name(band), mb(bytes as f64)), weight: (bytes as f32 / total).max(0.2), cells }
        }).collect();
    let used = host.mem_total.saturating_sub(host.mem_available);
    Memory { hint: tr_shared("status_memory_hint", &[("used", &mb(used as f64)), ("total", &format!("{} GB", gb_number(host.mem_total)))]), groups }
}

// ---------------------------------------------------------------------------------------------
// Últimos 7 dias

fn kind_label(kind: ExitKind) -> String {
    match kind { ExitKind::Crash => tr("status_legend_crash"), ExitKind::Update => tr("status_legend_update"), ExitKind::Requested => tr("status_legend_restart") }
}

fn event_detail(exit: &Exit) -> Option<String> {
    match exit.kind {
        ExitKind::Update => match (&exit.from, &exit.to) {
            (Some(from), Some(to)) => Some(format!("{from} → {to}")),
            (None, Some(to)) => Some(to.clone()),
            _ => exit.cause.as_deref().map(cause_text),
        },
        // Sem causa gravada, a última linha de erro explica o que der.
        _ => exit.cause.as_deref().map(cause_text).or_else(|| exit.error_lines.last().cloned()),
    }
}

fn days<Tz: TimeZone>(exits: Option<&[Exit]>, update: Option<&UpdateBlock>, now: DateTime<Utc>, tz: &Tz) -> Days {
    let timeline = exits.map(|items| {
        let today = local(now, tz).date();
        let first = today - chrono::Duration::days(6);
        let start = first.and_hms_opt(0, 0, 0).expect("meia-noite é uma hora válida");
        let weekdays = tr("status_weekdays");
        let days = (0..7).map(|i| {
            let day = first + chrono::Duration::days(i);
            fill(tr("status_day_label"), &[("weekday", &list_item(weekdays.clone(), day.weekday().num_days_from_sunday() as usize)),
                ("day", &day.day().to_string())])
        }).collect();
        let events: Vec<Event> = items.iter().filter_map(|exit| {
            let at = local(parse(&exit.ts)?, tz);
            let pos = (at - start).num_seconds() as f64 / WEEK_SECS;
            (0. ..=1.).contains(&pos).then(|| Event {
                pos: pos as f32, kind: exit.kind,
                title: format!("{} · {}", kind_label(exit.kind), date_time(at)),
                detail: event_detail(exit),
            })
        }).collect();
        Timeline { has_restart: events.iter().any(|e| e.kind == ExitKind::Requested), days, events }
    });
    // A janela do servidor é móvel (7 × 24 h) e a linha começa à meia-noite: o resumo conta só o que a linha desenha.
    let hint = timeline.as_ref().map(|line| {
        let n = |kind: ExitKind| line.events.iter().filter(|e| e.kind == kind).count() as u64;
        let (crashes, updates, restarts) = (n(ExitKind::Crash), n(ExitKind::Update), n(ExitKind::Requested));
        let mut parts = vec![if crashes == 0 { tr("status_crashes_none") } else { count(crashes, tr("status_crashes_one"), tr("status_crashes_many")) }];
        if updates > 0 { parts.push(count(updates, tr("status_updates_one"), tr("status_updates_many"))); }
        if restarts > 0 { parts.push(count(restarts, tr("status_restarts_one"), tr("status_restarts_many"))); }
        parts.join(" · ")
    });
    Days { hint, timeline, update: update.map(|u| update_line(u, now)) }
}

fn update_line(update: &UpdateBlock, now: DateTime<Utc>) -> UpdateLine {
    let title = match update.available.as_deref().filter(|v| *v != update.installed) {
        Some(version) => fill(tr("status_update_available"), &[("version", version)]),
        None => tr("status_update_latest"),
    };
    let channel = match update.channel.as_str() {
        "stable" => tr("status_channel_stable"),
        "beta" => tr("status_channel_beta"),
        other => fill(tr("status_channel_other"), &[("name", other)]),
    };
    let mut meta = vec![channel];
    if let Some(at) = update.last_check.as_deref().and_then(parse) {
        meta.push(fill(tr("status_checked"), &[("span", &span((now - at).num_seconds()))]));
    }
    if let Some(result) = &update.last_result {
        meta.push(match (result.ok, result.step.as_deref()) {
            (true, _) => tr("status_last_update_ok"),
            (false, Some(step)) => fill(tr("status_last_update_failed_step"), &[("step", step)]),
            (false, None) => tr("status_last_update_failed"),
        });
    }
    UpdateLine { title, meta: meta.join(" · ") }
}

// ---------------------------------------------------------------------------------------------
// Máquinas

fn platform(name: &str) -> String {
    match name { "linux" => "Linux".into(), "windows" => "Windows".into(), "macos" | "darwin" => "macOS".into(), other => other.to_owned() }
}

fn machine_cards(machines: &[Machine], now: DateTime<Utc>) -> Machines {
    let cards = machines.iter().map(|m| {
        let tone = match m.state { MachineState::Ok => Tone::Ok, MachineState::Down => Tone::Warn, MachineState::Unknown => Tone::Faint };
        let tag = if m.this_machine { Some(tr("status_machine_this")) } else if m.lan { Some(tr("status_machine_lan")) }
            else { m.app.as_ref().map(|a| platform(&a.platform)) };
        let latency = m.latency_ms.filter(|_| m.state != MachineState::Down)
            .map(|ms| (format!("{ms} ms"), match ms { 0..60 => 3, 60..150 => 2, _ => 1 }));
        let state = latency.is_none().then(|| match m.state {
            MachineState::Ok => (tr("status_machine_up"), Tone::Faint),
            MachineState::Down => match m.down_since.as_deref().and_then(parse) {
                Some(at) => (fill(tr("status_machine_down_for"), &[("span", &span((now - at).num_seconds()))]), Tone::Warn),
                None => (tr("status_machine_down"), Tone::Warn),
            },
            MachineState::Unknown => (tr("status_machine_unknown"), Tone::Faint),
        });
        MachineCard {
            id: m.id.clone(), tone, name: m.label.clone(), tag, latency, state,
            server: m.server_version.clone().unwrap_or_else(|| "—".into()),
            outdated: m.outdated,
            app: m.app.as_ref().map(|a| format!("{} · {}", mb(a.rss_bytes as f64), pct_text(a.cpu_pct))),
        }
    }).collect::<Vec<_>>();
    let up = machines.iter().filter(|m| m.state == MachineState::Ok).count();
    let summary = fill(tr("status_machines_up"), &[("up", &up.to_string()), ("total", &machines.len().to_string())]);
    Machines { alone: machines.iter().all(|m| m.this_machine), cards, summary }
}

// ---------------------------------------------------------------------------------------------
// Sessões

fn provider_name(key: &str) -> String {
    match key {
        "claude" => "Claude".into(), "codex" => "Codex".into(), "pi" => "Pi".into(), "kimi" => "Kimi".into(),
        "omp" => "oh-my-pi".into(), "antigravity" => "Antigravity".into(), "opencode" => "OpenCode".into(), other => other.to_owned(),
    }
}

/// Acima disto (CPU em porcentagem de um núcleo, memória em bytes) a linha ganha a faixa amarela.
const HOT_CPU: f64 = 50.;
const HOT_RSS: u64 = 1 << 30;

fn session_row(s: &SessionUse, now: DateTime<Utc>) -> SessionRow {
    let shared = |key: &str| tr_shared(key, &[]);
    let provider = provider_name(&s.provider);
    let kind = format!("{provider} · {}", if s.headless { shared("status_kind_headless") } else { shared("status_table_terminal") });
    let (state, look) = if s.asleep { (shared("status_state_asleep"), StateLook::Asleep) } else {
        match s.state.as_str() {
            "working" => (shared("status_state_working"), StateLook::Working),
            "idle" => (shared("status_state_idle"), StateLook::Idle),
            "awaiting_input" => (shared("status_state_awaiting"), StateLook::Waiting),
            // Estado que esta versão não conhece aparece cru, nunca some.
            other => (other.to_owned(), StateLook::Idle),
        }
    };
    let age = s.created_at.as_deref().and_then(parse).map(|at| (now - at).num_seconds());
    SessionRow {
        name: s.name.clone(), provider, kind, headless: s.headless, state, look,
        cpu: s.cpu_pct, cpu_text: s.cpu_pct.map(pct_text).unwrap_or_else(dash), series: s.cpu_series.clone(),
        memory: s.rss_bytes, memory_text: s.rss_bytes.map(|b| mb(b as f64)).unwrap_or_else(dash),
        age, age_text: age.map(span).unwrap_or_else(dash),
        hot: s.cpu_pct.is_some_and(|c| c > HOT_CPU) || s.rss_bytes.is_some_and(|b| b > HOT_RSS),
    }
}

fn session_table(s: &SessionsBlock, items: Option<&[SessionUse]>, now: DateTime<Utc>) -> SessionTable {
    // Só soma quando todos os provedores trazem a memória: um faltando daria um total menor que o real.
    let memory: Option<u64> = if s.by_provider.is_empty() { None } else { s.by_provider.iter().map(|u| u.rss_bytes).sum() };
    let hint = if s.open == 0 { tr("status_sessions_none") } else {
        let open = count(u64::from(s.open), tr("status_sessions_open_one"), tr("status_sessions_open_many"));
        match memory { Some(bytes) => format!("{open} · {}", mb(bytes as f64)), None => open }
    };
    let mut chips = Vec::new();
    if !s.dead.is_empty() {
        let names = s.dead.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ");
        let text = if s.dead.len() == 1 { tr("status_chip_dead_one") } else { tr("status_chip_dead_many") };
        chips.push(Chip { icon: ChipIcon::None, bold: Some(s.dead.len().to_string()), text: fill(text, &[("names", &names)]), tone: Tone::Bad, tip: None });
    }
    if s.queued > 0 {
        let text = match s.oldest_queued_secs { Some(secs) => fill(tr("status_chip_queued_for"), &[("span", &span(secs as i64))]), None => tr("status_chip_queued") };
        let stuck = s.oldest_queued_secs.is_some_and(|secs| secs >= 600);
        chips.push(Chip { icon: ChipIcon::None, bold: Some(s.queued.to_string()), text, tone: if stuck { Tone::Warn } else { Tone::Faint }, tip: None });
    }
    SessionTable { hint, rows: items.map(|items| items.iter().map(|item| session_row(item, now)).collect()), chips }
}

#[derive(Default)]
pub(super) struct SessionOrder {
    pub(super) column: Column,
    pub(super) ascending: bool,
}

impl SessionOrder {
    pub(super) fn choose(&mut self, column: Column) {
        self.ascending = if self.column == column { !self.ascending } else { matches!(column, Column::Name | Column::State) };
        self.column = column;
    }

    /// A busca encontra o nome e o agente. Empates ficam na ordem da lista e leituras ausentes ficam no fim.
    pub(super) fn rows<'a>(&self, rows: &'a [SessionRow], filter: Filter, query: &str) -> Vec<&'a SessionRow> {
        let query = query.trim().to_lowercase();
        let mut out: Vec<_> = rows.iter().filter(|r| match filter {
            Filter::All => true, Filter::Terminal => !r.headless, Filter::Headless => r.headless,
        }).filter(|r| query.is_empty() || r.name.to_lowercase().contains(&query) || r.provider.to_lowercase().contains(&query)).collect();
        out.sort_by(|a, b| {
            let order = |cmp: std::cmp::Ordering| if self.ascending { cmp } else { cmp.reverse() };
            let number = |a: Option<f64>, b: Option<f64>| match (a, b) {
                (Some(a), Some(b)) => order(a.total_cmp(&b)),
                _ => b.is_some().cmp(&a.is_some()),
            };
            match self.column {
                Column::Name => order(a.name.to_lowercase().cmp(&b.name.to_lowercase())),
                Column::State => order(a.state.cmp(&b.state)),
                Column::Cpu => number(a.cpu, b.cpu),
                Column::Memory => number(a.memory.map(|m| m as f64), b.memory.map(|m| m as f64)),
                Column::Age => number(a.age.map(|s| s as f64), b.age.map(|s| s as f64)),
            }
        });
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Lentidão e erros

fn seconds_text(ms: u64) -> String { if ms >= 1000 { format!("{} s", dec(ms as f64 / 1000., 1)) } else { format!("{ms} ms") } }

fn slow_block<Tz: TimeZone>(slow: &SlowBlock, tz: &Tz) -> Slow {
    let total_slow: u64 = slow.hours.iter().map(|h| u64::from(h.slow)).sum();
    let total_errors: u64 = slow.hours.iter().map(|h| u64::from(h.errors)).sum();
    let hint = format!("24 h · {} · {}", count(total_slow, tr("status_slow_one"), tr("status_slow_many")),
        count(total_errors, tr("status_errors_one"), tr("status_errors_many")));
    let last = slow.hours.len().saturating_sub(1);
    let hours = slow.hours.iter().enumerate().map(|(i, h)| {
        let when = parse(&h.hour_start).map(|at| fill(tr("status_hour"), &[("h", &format!("{:02}", local(at, tz).hour()))])).unwrap_or_default();
        let label = if i == last { Some(tr("status_now")) } else { (i % 6 == 0).then(|| when.clone()) };
        let mut tip = Vec::new();
        if h.slow > 0 { tip.push(count(u64::from(h.slow), tr("status_slow_one"), tr("status_slow_many"))); }
        if h.errors > 0 { tip.push(count(u64::from(h.errors), tr("status_hour_errors_one"), tr("status_hour_errors_many"))); }
        let tip = if tip.is_empty() { tr("status_hour_quiet") } else { tip.join(" · ") };
        Hour { slow: h.slow, errors: h.errors, label, tip, when }
    }).collect();
    let max = slow.hours.iter().map(|h| h.slow + h.errors).max().unwrap_or(0).max(3);
    let late = slow.watchdog.iter().filter(|w| w.kind == WatchdogKind::Late).count() as u64;
    let withheld = slow.watchdog.iter().filter(|w| w.kind == WatchdogKind::Withheld).count() as u64;
    let watchdog = (late + withheld > 0).then(|| {
        let mut parts = Vec::new();
        if late > 0 { parts.push(count(late, tr("status_watchdog_late_one"), tr("status_watchdog_late_many"))); }
        if withheld > 0 { parts.push(count(withheld, tr("status_watchdog_withheld_one"), tr("status_watchdog_withheld_many"))); }
        fill(tr("status_watchdog"), &[("text", &parts.join(" · "))])
    });
    let top = slow.top_routes.iter().map(|r| r.count).max().unwrap_or(0).max(1);
    let routes = slow.top_routes.iter().map(|r| {
        let bad = r.last_code >= 500;
        let worst = r.worst_ms.map(seconds_text);
        let value = if bad { r.last_code.to_string() } else { worst.clone().unwrap_or_else(|| format!("{}×", r.count)) };
        let tip = fill(tr("status_route_tip"), &[("count", &r.count.to_string()), ("worst", &worst.unwrap_or_else(|| "—".into())),
            ("code", &r.last_code.to_string())]);
        Route { route: r.route.clone(), share: r.count as f32 / top as f32, bad, value, tip }
    }).collect();
    Slow { hint, hours, max, watchdog, routes }
}

// ---------------------------------------------------------------------------------------------
// Esta máquina

fn meter(name: String, used: u64, total: u64) -> Meter {
    let pct = if total == 0 { 0. } else { used as f64 * 100. / total as f64 };
    let tone = if pct >= 90. { Tone::Bad } else if pct >= 75. { Tone::Warn } else { Tone::Accent };
    let (used, total) = (gb_number(used), gb_number(total));
    Meter {
        name, pct: pct as f32, tone,
        figure: format!("{used} / {total} GB"),
        tip: fill(tr("status_meter_tip"), &[("pct", &format!("{}", pct.round())), ("used", &used), ("total", &total)]),
    }
}

fn dir_part(label: String, dir: DirSize, slot: usize) -> Option<Seg> {
    let size = match (dir.bytes, dir.computing) {
        (Some(bytes), _) => format!("{} GB", gb_number(bytes)),
        (None, true) => tr("status_disk_computing"),
        (None, false) => return None,
    };
    Some(Seg { label, count: Some(size.clone()), weight: dir.bytes.unwrap_or(0) as f32, inside: None, tip: size, slot })
}

fn disk_parts(home: DiskUse, hangar: DirSize, cache: DirSize) -> Vec<Seg> {
    let mut parts: Vec<Seg> = [dir_part("~/.hangar".into(), hangar, 1), dir_part(tr("status_disk_build_cache"), cache, 3)].into_iter().flatten().collect();
    // A medida das pastas tem até uma hora e o cache pode estar noutro volume: na barra elas nunca passam do usado
    // agora, senão o livre encolheria. O texto continua com a medida real.
    let mut budget = home.used;
    for seg in &mut parts {
        let bytes = (seg.weight as u64).min(budget);
        (seg.weight, budget) = (bytes as f32, budget - bytes);
    }
    let other = budget;
    let free = home.total.saturating_sub(home.used);
    // Pasta ainda sem medida: o saldo inclui ela, então não é "Outros" e encolheria quando a conta terminasse.
    let pending = |dir: DirSize| dir.bytes.is_none() && dir.computing;
    let rest = if pending(hangar) || pending(cache) { tr("status_disk_unclassified") } else { tr("status_disk_other") };
    for (label, bytes, slot) in [(rest, other, 5), (tr("status_disk_free"), free, 0)] {
        let size = format!("{} GB", gb_number(bytes));
        parts.push(Seg { label, count: Some(size.clone()), weight: bytes as f32, inside: None, tip: size, slot });
    }
    for seg in &mut parts { seg.tip = format!("{} · {}", seg.tip, seg.label); }
    parts
}

fn host_block(host: &HostBlock) -> Host {
    let cpus = count(u64::from(host.cpus), tr("status_host_cpus_one"), tr("status_host_cpus_many"));
    let hint = match host.load { Some([one, ..]) => format!("{} · {cpus}", fill(tr("status_host_load"), &[("load", &dec(one, 2))])), None => cpus };
    let mut meters = vec![meter(tr("status_meter_memory"), host.mem_total.saturating_sub(host.mem_available), host.mem_total)];
    if host.swap_total > 0 { meters.push(meter(tr("status_meter_swap"), host.swap_used, host.swap_total)); }
    meters.push(meter(tr("status_meter_disk"), host.disk_home.used, host.disk_home.total));
    if let Some(tmp) = host.disk_tmp { meters.push(meter(tr("status_meter_tmp"), tmp.used, tmp.total)); }
    Host { hint, meters, disk: disk_parts(host.disk_home, host.dir_hangar, host.dir_build_cache) }
}

// ---------------------------------------------------------------------------------------------
// Acesso de fora e limpeza

fn connect_tile(state: &ConnectState) -> Tile {
    let step = state.stage.as_ref().map(|stage| stage.step);
    // Passo em andamento tem nome; pronto, parado e desconhecido ficam com a frase de antes.
    let linking = step.filter(|step| !matches!(step, ConnectStep::Ready | ConnectStep::Failed)).and_then(super::super::connect::step_label);
    let (tone, value) = match (state.enabled, state.running, linking) {
        // A mesma regra do aviso `connect_failed`: com os dois filhos de pé o erro é passageiro. A ligação que parou num
        // passo é erro mesmo assim (certificado, conferência de fora).
        (enabled, running, _) if (state.error.is_some() && !(enabled && running)) || step == Some(ConnectStep::Failed) =>
            (Tone::Bad, tr_shared("status_connect_failed", &[])),
        (_, _, Some(step)) => (Tone::Warn, tr_shared("connect_step_now", &[("step", &step)])),
        (true, true, None) => (Tone::Ok, tr("status_on")),
        (true, false, None) => (Tone::Warn, tr("status_connect_stopped")),
        (false, _, None) => (Tone::Faint, tr("status_off")),
    };
    Tile { icon: TileIcon::Globe, tone, title: "Connect".into(), value }
}

fn outside_block(outside: Option<&OutsideBlock>, leftovers: Option<&LeftoversBlock>) -> Option<Outside> {
    let mut tiles = Vec::new();
    if let Some(o) = outside {
        if let Some(state) = &o.connect { tiles.push(connect_tile(state)); }
        if let Some(on) = o.funnel {
            tiles.push(Tile { icon: TileIcon::Tunnel, tone: if on { Tone::Ok } else { Tone::Faint }, title: "Funnel".into(),
                value: if on { tr("status_on") } else { tr("status_off") } });
        }
        if let Some(locked) = o.keyring_locked {
            tiles.push(Tile { icon: TileIcon::Key, tone: if locked { Tone::Warn } else { Tone::Ok }, title: tr("status_keyring"),
                value: if locked { tr("status_keyring_locked") } else { tr("status_keyring_unlocked") } });
        }
    }
    let mut chips = Vec::new();
    if let Some(l) = leftovers {
        match l.tmux_orphans.as_deref() {
            Some([]) => chips.push(Chip { icon: ChipIcon::Check, bold: None, text: tr("status_tmux_none"), tone: Tone::Faint, tip: None }),
            Some(names) => chips.push(Chip { icon: ChipIcon::Clean, bold: Some(names.len().to_string()), text: tr("status_tmux_orphans"),
                tone: Tone::Faint, tip: Some(names.join(", ")) }),
            None => {}
        }
        match l.cano_orphans {
            Some(0) => chips.push(Chip { icon: ChipIcon::Check, bold: None, text: tr("status_cano_none"), tone: Tone::Faint, tip: None }),
            Some(n) => chips.push(Chip { icon: ChipIcon::Clean, bold: Some(n.to_string()),
                text: if n == 1 { tr("status_cano_one") } else { tr("status_cano_many") }, tone: Tone::Faint, tip: None }),
            None => {}
        }
    }
    (!tiles.is_empty() || !chips.is_empty()).then_some(Outside { tiles, chips })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn fixture() -> StatusSnapshot {
        serde_json::from_str(include_str!("../../../../crates/hangar-api/tests/fixtures/status.json")).expect("fixture do retrato")
    }

    /// São Paulo, sem horário de verão: o fuso do mock.
    fn brt() -> FixedOffset { FixedOffset::west_opt(3 * 3600).unwrap() }

    fn kinds(blocks: &[Block]) -> Vec<&'static str> {
        blocks.iter().map(|b| match b {
            Block::Health(_) => "health", Block::Pc(_) => "pc", Block::SessionsKind(_) => "kind", Block::HangarParts(_) => "parts",
            Block::CpuLive(_) => "cpu", Block::Machines(_) => "machines", Block::Memory(_) => "memory", Block::SessionTable(_) => "table",
            Block::Slow(_) => "slow", Block::Host(_) => "host", Block::Outside(_) => "outside",
        }).collect()
    }

    #[test]
    fn status_refresh_omits_the_age_of_a_future_reading() {
        let mut snapshot = fixture();
        let now = parse("2026-12-14T01:00:00Z").expect("hora do cliente");
        for timestamp in ["2026-12-14T01:02:00Z", "2026-12-14T01:00:00.001Z", "invalid"] {
            snapshot.generated_at = timestamp.to_owned();
            assert_eq!(reading_age(&snapshot, now), None);
        }
        snapshot.generated_at = "2026-12-14T01:00:00Z".to_owned();
        assert_eq!(reading_age(&snapshot, now), Some(tr_shared("status_updated_now", &[])));
    }

    #[test]
    fn every_block_of_the_fixture_shows_in_the_mock_order() {
        crate::i18n::english_in_this_thread(false);
        let blocks = view_model_in(&fixture(), &brt());
        assert_eq!(kinds(&blocks), ["health", "pc", "kind", "parts", "cpu", "machines", "memory", "table", "slow", "host", "outside"]);
    }

    #[test]
    fn missing_block_disappears_and_health_stays() {
        crate::i18n::english_in_this_thread(false);
        let mut snapshot = fixture();
        (snapshot.machines, snapshot.sessions, snapshot.outside, snapshot.leftovers) = (None, None, None, None);
        let blocks = view_model_in(&snapshot, &brt());
        assert_eq!(kinds(&blocks), ["health", "pc", "parts", "cpu", "memory", "slow", "host"]);
        let bare = StatusSnapshot { generated_at: snapshot.generated_at.clone(), server: None, exits: None, update: None, machines: None,
            sessions: None, slow: None, host: None, outside: None, leftovers: None, pc: None, attention: Vec::new() };
        let blocks = view_model_in(&bare, &brt());
        assert_eq!(kinds(&blocks), ["health"]);
        let Block::Health(health) = &blocks[0] else { unreachable!() };
        assert_eq!(health.title, tr("status_all_ok"));
        assert!(health.uptime.is_none() && health.version.is_none(), "sem o bloco do servidor não há versão nem tempo de pé");
    }

    #[test]
    fn attention_text_comes_from_the_shared_key_with_named_args() {
        crate::i18n::english_in_this_thread(false);
        let blocks = view_model_in(&fixture(), &brt());
        let Block::Health(health) = &blocks[0] else { unreachable!() };
        let texts: Vec<&str> = health.items.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, ["Quedas do servidor em 7 dias: 1", "A sessão hangar-3 caiu", "VPS fora há 2 h", "Casa com versão antiga (0.1.0.10790)", "Disco 76% cheio"]);
        assert_eq!(health.items[0].tone, Tone::Bad);
        assert_eq!(health.items[2].tone, Tone::Warn, "máquina remota fora é aviso");
        assert_eq!(health.items[4].target, AttentionTarget::Host);
        assert_eq!(health.title, fill(tr("status_points_many"), &[("n", "5")]));
        assert_eq!(health.uptime.as_deref(), Some(fill(tr("status_uptime"), &[("span", "3 d 4 h")]).as_str()));
    }

    #[test]
    fn connect_error_names_the_cause_and_opens_the_connect_page() {
        crate::i18n::english_in_this_thread(false);
        let mut snapshot = fixture();
        let cause = "porta do Connect 8768 indisponível (Address already in use (os error 98))";
        snapshot.attention = vec![Attention { severity: Severity::Bad, code: "connect_failed".into(), target: AttentionTarget::Outside, args: vec![cause.into()] }];
        let blocks = view_model_in(&snapshot, &brt());
        let Block::Health(health) = &blocks[0] else { unreachable!() };
        assert_eq!(health.items[0].text, format!("Connect com erro: {cause}"));
        assert!(health.items[0].connect);
    }

    #[test]
    fn connect_attention_with_a_stage_code_reads_as_its_phrase() {
        crate::i18n::english_in_this_thread(false);
        let mut snapshot = fixture();
        snapshot.attention = vec![Attention { severity: Severity::Bad, code: "connect_failed".into(), target: AttentionTarget::Outside, args: vec!["connect_certificate_timeout".into()] }];
        let blocks = view_model_in(&snapshot, &brt());
        let Block::Health(health) = &blocks[0] else { unreachable!() };
        assert_eq!(health.items[0].text, format!("Connect com erro: {}", tr_shared("connect_failed_certificate", &[])));
    }

    /// Ligando, o bloco diz o passo; a ligação que parou num passo é erro mesmo com os dois filhos de pé.
    #[test]
    fn connect_tile_shows_the_linking_step() {
        use hangar_api::status::{ConnectStage, ConnectStep};
        crate::i18n::english_in_this_thread(false);
        let tile = |enabled, running, stage| connect_tile(&ConnectState { enabled, running, error: None, stage });
        let linking = tile(true, false, Some(ConnectStage::downloading(1, Some(2))));
        assert_eq!((linking.tone, linking.value.as_str()), (Tone::Warn, "Ligando: Baixando o Caddy…"));
        assert_eq!(tile(true, true, Some(ConnectStage::at(ConnectStep::Certificate))).value, "Ligando: Emitindo o certificado…");
        let failed = tile(true, true, Some(ConnectStage::failed("connect_outside_unreachable")));
        assert_eq!((failed.tone, failed.value), (Tone::Bad, tr_shared("status_connect_failed", &[])));
        assert_eq!(tile(true, true, Some(ConnectStage::at(ConnectStep::Ready))).tone, Tone::Ok);
        assert_eq!(tile(true, false, Some(ConnectStage::at(ConnectStep::Unknown))).value, tr("status_connect_stopped"), "passo desconhecido: o de antes");
    }

    #[test]
    fn unknown_attention_code_shows_raw() {
        crate::i18n::english_in_this_thread(false);
        let mut snapshot = fixture();
        snapshot.attention = vec![Attention { severity: Severity::Warn, code: "brand_new".into(), target: AttentionTarget::Server, args: vec![] }];
        let blocks = view_model_in(&snapshot, &brt());
        let Block::Health(health) = &blocks[0] else { unreachable!() };
        assert_eq!(health.items[0].text, "brand_new");
    }

    #[test]
    fn timeline_places_events_in_the_local_week() {
        crate::i18n::english_in_this_thread(false);
        let blocks = view_model_in(&fixture(), &brt());
        let Some(Block::Pc(Pc { days: Some(days), .. })) = blocks.iter().find(|b| matches!(b, Block::Pc(_))) else { panic!("sem o bloco dos 7 dias") };
        let timeline = days.timeline.as_ref().expect("linha do tempo");
        assert_eq!(timeline.days.first().map(String::as_str), Some("qua 11"));
        assert_eq!(timeline.days.last().map(String::as_str), Some("ter 17"));
        let crash = timeline.events.iter().find(|e| e.kind == ExitKind::Crash).expect("a queda");
        // 15/11 03:12 no fuso de Brasília: 4 dias e 3,2 h depois do começo da semana.
        assert!((crash.pos - 4.133 / 7.).abs() < 0.001, "posição {}", crash.pos);
        assert!(crash.title.ends_with("15 nov, 03:12"), "{}", crash.title);
        assert_eq!(crash.detail.as_deref(), Some(tr_shared("status_exit_cause_out_of_memory", &[]).as_str()));
        assert_eq!(cause_text("restart_only"), tr_shared("status_exit_cause_other", &[("code", "restart_only")]));
        let update = timeline.events.iter().find(|e| e.kind == ExitKind::Update).expect("a atualização");
        assert_eq!(update.detail.as_deref(), Some("0.1.0.10751 → 0.1.0.10790"));
        assert!(!timeline.has_restart);
        let line = days.update.as_ref().expect("linha da atualização");
        assert_eq!(line.title, fill(tr("status_update_available"), &[("version", "0.1.0.10833")]));
        assert!(line.meta.contains(&fill(tr("status_checked"), &[("span", "12 min")])), "{}", line.meta);
    }

    #[test]
    fn disk_rest_is_other_only_when_every_folder_was_measured() {
        crate::i18n::english_in_this_thread(false);
        let home = DiskUse { used: 60 << 30, total: 100 << 30 };
        let measured = DirSize { bytes: Some(20 << 30), computing: false };
        let rest = |cache: DirSize| disk_parts(home, measured, cache).into_iter().find(|s| s.slot == 5).expect("o saldo").label;
        assert_eq!(rest(DirSize { bytes: None, computing: true }), tr("status_disk_unclassified"));
        assert_eq!(rest(DirSize { bytes: Some(15 << 30), computing: true }), tr("status_disk_other"));
        // Sem pasta de cache não há o que esperar.
        assert_eq!(rest(DirSize { bytes: None, computing: false }), tr("status_disk_other"));
    }

    #[test]
    fn folders_never_take_more_bar_than_the_used_space() {
        crate::i18n::english_in_this_thread(false);
        // Medidas antigas (ou o cache noutro volume) maiores que o usado de agora.
        let home = DiskUse { used: 20 << 30, total: 100 << 30 };
        let parts = disk_parts(home, DirSize { bytes: Some(60 << 30), computing: false }, DirSize { bytes: Some(10 << 30), computing: false });
        let weight = |slot: usize| parts.iter().find(|s| s.slot == slot).map(|s| s.weight as u64).unwrap_or(0);
        assert_eq!((weight(1), weight(3), weight(5), weight(0)), (20 << 30, 0, 0, 80 << 30));
        // O texto segue com a medida real.
        assert_eq!(parts.iter().find(|s| s.slot == 1).and_then(|s| s.count.clone()).as_deref(), Some("60 GB"));
    }

    #[test]
    fn hint_counts_only_the_exits_the_timeline_draws() {
        crate::i18n::english_in_this_thread(false);
        let hint_of = |snapshot: &StatusSnapshot| {
            let blocks = view_model_in(snapshot, &brt());
            let Some(Block::Pc(Pc { days: Some(days), .. })) = blocks.iter().find(|b| matches!(b, Block::Pc(_))) else { panic!("sem o bloco dos 7 dias") };
            days.hint.clone()
        };
        let mut snapshot = fixture();
        let before = hint_of(&snapshot);
        // Dentro das 168 h do servidor, mas antes da meia-noite em que a linha começa (qua 11).
        let exits = snapshot.exits.as_mut().expect("saídas na fixture");
        let mut early = exits.items.iter().find(|e| e.kind == ExitKind::Crash).expect("a queda").clone();
        early.ts = "2026-11-10T22:00:00-03:00".into();
        exits.items.push(early);
        assert_eq!(hint_of(&snapshot), before);
    }

    #[test]
    fn machines_sessions_and_host_read_the_fixture() {
        crate::i18n::english_in_this_thread(false);
        let blocks = view_model_in(&fixture(), &brt());
        let Some(Block::Machines(machines)) = blocks.iter().find(|b| matches!(b, Block::Machines(_))) else { panic!() };
        assert!(!machines.alone);
        let vps = machines.cards.iter().find(|c| c.id == "vps").expect("VPS");
        assert_eq!(vps.tone, Tone::Warn);
        assert_eq!(vps.state.as_ref().map(|s| s.0.clone()), Some(fill(tr("status_machine_down_for"), &[("span", "2 h")])));
        assert!(vps.app.is_none());
        let casa = machines.cards.iter().find(|c| c.id == "casa").expect("Casa");
        assert_eq!(casa.latency, Some(("42 ms".to_owned(), 3u8)));
        assert!(casa.outdated);
        assert_eq!(casa.tag.as_deref(), Some("Linux"));

        assert_eq!(machines.summary, fill(tr("status_machines_up"), &[("up", "3"), ("total", "4")]));

        let Some(Block::SessionTable(table)) = blocks.iter().find(|b| matches!(b, Block::SessionTable(_))) else { panic!() };
        let rows = table.rows.as_deref().expect("linhas");
        assert_eq!(rows.len(), 4);
        assert_eq!(table.chips.len(), 2, "caída e fila; as adormecidas estão na rosca");
        assert_eq!(table.chips[0].tone, Tone::Bad);
        let first = &rows[0];
        assert_eq!((first.cpu_text.as_str(), first.memory_text.as_str(), first.age_text.as_str()), ("3,2 %", "584 MB", "5 h"));
        assert_eq!(first.look, StateLook::Working);
        let asleep = rows.iter().find(|r| r.name == "antiga").expect("a adormecida");
        assert_eq!((asleep.look, asleep.cpu_text.as_str(), asleep.memory_text.as_str()), (StateLook::Asleep, "—", "—"));
        assert_eq!(rows.iter().find(|r| r.name == "cx-revisao").map(|r| r.age_text.as_str()), Some("—"), "sem spec, sem idade");

        let Some(Block::Host(host)) = blocks.iter().find(|b| matches!(b, Block::Host(_))) else { panic!() };
        assert_eq!(host.meters.len(), 4);
        assert_eq!(host.meters[0].figure, "21,2 / 31 GB");
        assert_eq!(host.meters[2].tone, Tone::Warn, "disco a 76 %");
        assert_eq!(host.disk.len(), 4);

        let Some(Block::Slow(slow)) = blocks.iter().find(|b| matches!(b, Block::Slow(_))) else { panic!() };
        assert_eq!(slow.hours.len(), 24);
        assert_eq!(slow.hours[23].label.as_deref(), Some(tr("status_now").as_str()));
        assert!(slow.routes.iter().any(|r| r.bad && r.value == "502"));
        assert!(slow.watchdog.is_some());
    }

    fn names(rows: &[&SessionRow]) -> Vec<String> { rows.iter().map(|r| r.name.clone()).collect() }

    fn table() -> SessionTable {
        let blocks = view_model_in(&fixture(), &brt());
        blocks.into_iter().find_map(|b| match b { Block::SessionTable(t) => Some(t), _ => None }).expect("a tabela")
    }

    #[test]
    fn bands_fill_the_rings_by_share_of_the_machine() {
        crate::i18n::english_in_this_thread(false);
        let blocks = view_model_in(&fixture(), &brt());
        let Some(Block::Pc(Pc { now: Some(now), chips, .. })) = blocks.iter().find(|b| matches!(b, Block::Pc(_))) else { panic!("sem o PC") };
        // 1 GB, 3,4 GB e 18,3 GB de 33,3 GB (3,04 %, 10,24 %, 55,11 %); CPU já em porcentagem da máquina (0,9, 0,8 e 21,7).
        // Bordas em passos de 0,5 %: 3,04 → 3; 13,28 → 13,5; 68,39 → 68,5. CPU: 0,9 → 1; 1,7 → 1,5; 23,4 → 23,5.
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        assert!(close(now.mem, [0.03, 0.105, 0.55]), "{:?}", now.mem);
        assert!(close(now.cpu, [0.01, 0.005, 0.22]), "{:?}", now.cpu);
        assert_eq!(now.used, "68 %");
        let memory: Vec<&str> = now.rows.iter().map(|r| r.memory.as_str()).collect();
        assert_eq!(memory, ["966 MB", "3,2 GB", "17,1 GB"]);
        assert_eq!(now.rows[2].cpu, "21,7 %");
        assert_eq!((now.free_memory.as_str(), now.free_cpu.as_str()), ("9,8 GB", "76,6 %"));
        assert_eq!(chips[0], tr_shared("status_pop_soft", &[("count", "4")]), "três avisos (a máquina remota fora é um) e a queda já passada");
        assert_eq!(chips[1], "0.1.0.10824");
    }

    #[test]
    fn rss_past_the_total_is_scaled_into_one_turn() {
        let shares = fit([0.6, 0.6, 0.3]);
        assert!((shares.iter().sum::<f32>() - 1.).abs() < 1e-5);
        assert!((shares[0] - 0.4).abs() < 1e-5 && (shares[2] - 0.2).abs() < 1e-5);
        assert_eq!(fit([0.1, -0.2, 0.3]), [0.1, 0., 0.3]);
        assert_eq!(fit([f64::NAN, f64::INFINITY, 0.2]), [0., 0., 0.2], "leitura inválida não entra no anel");
    }

    #[test]
    fn bands_round_to_half_a_percent_and_never_pass_one_turn() {
        // Um terço cada: as bordas 33,3 % e 66,7 % vão a 33,5 % e 66,5 %; a soma fica numa volta, nunca 100,5 %.
        let thirds = fit([0.6, 0.6, 0.6]);
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(close(thirds, [0.335, 0.33, 0.335]), "{thirds:?}");
        assert!(thirds.iter().sum::<f32>() <= 1. + 1e-6);
        // O ruído abaixo de meio ponto dá as mesmas frações: o anel não reanima.
        assert_eq!(fit([0.101, 0.25, 0.15]), fit([0.1, 0.25, 0.15]));
        assert_ne!(fit([0.11, 0.25, 0.15]), fit([0.1, 0.25, 0.15]));
    }

    #[test]
    fn sessions_by_kind_and_the_ring_values() {
        let blocks = view_model_in(&fixture(), &brt());
        let Some(Block::SessionsKind(kind)) = blocks.iter().find(|b| matches!(b, Block::SessionsKind(_))) else { panic!() };
        assert_eq!((kind.total, kind.terminal, kind.headless, kind.asleep), (12, 2, 1, 1), "o total é o `open`, como no popover");
        let values = ring_values(&blocks);
        assert_eq!(values.len(), 9);
        assert_eq!(&values[6..], &[0.5, 0.25, 0.25]);
    }

    #[test]
    fn table_sorts_by_the_chosen_column_and_filters_by_kind() {
        crate::i18n::english_in_this_thread(false);
        let table = table();
        let rows = table.rows.as_deref().expect("linhas");
        let table_rows = |rows, column, filter| {
            let mut order = SessionOrder::default();
            if order.column != column { order.choose(column); }
            order.rows(rows, filter, "")
        };
        assert_eq!(names(&table_rows(rows, Column::default(), Filter::default())), ["hangar-status", "cx-revisao", "pi-notas", "antiga"],
            "CPU do maior para o menor, empate na ordem da lista, sem leitura no fim");
        assert_eq!(names(&table_rows(rows, Column::Memory, Filter::All)), ["hangar-status", "cx-revisao", "pi-notas", "antiga"]);
        assert_eq!(names(&table_rows(rows, Column::Age, Filter::All)), ["antiga", "pi-notas", "hangar-status", "cx-revisao"]);
        assert_eq!(names(&table_rows(rows, Column::Name, Filter::All)), ["antiga", "cx-revisao", "hangar-status", "pi-notas"]);
        assert_eq!(names(&table_rows(rows, Column::Cpu, Filter::Headless)), ["cx-revisao", "antiga"]);
        assert_eq!(names(&table_rows(rows, Column::Cpu, Filter::Terminal)), ["hangar-status", "pi-notas"]);
    }

    #[test]
    fn session_search_combines_agent_name_and_mode_with_column_direction() {
        let table = table();
        let rows = table.rows.as_deref().expect("linhas");
        let mut order = SessionOrder::default();
        assert_eq!(names(&order.rows(rows, Filter::Terminal, " ClAuDe ")), ["hangar-status"]);
        assert_eq!(names(&order.rows(rows, Filter::Headless, "CLAUDE")), ["antiga"]);
        assert_eq!(names(&order.rows(rows, Filter::Headless, "REVIS")), ["cx-revisao"]);
        assert!(order.rows(rows, Filter::Terminal, "REVIS").is_empty());
        order.choose(Column::Name);
        assert_eq!(names(&order.rows(rows, Filter::All, "claude")), ["antiga", "hangar-status"]);
        order.choose(Column::Name);
        assert_eq!(names(&order.rows(rows, Filter::All, "claude")), ["hangar-status", "antiga"]);
        order.choose(Column::Cpu);
        assert_eq!(names(&order.rows(rows, Filter::All, "")), ["hangar-status", "cx-revisao", "pi-notas", "antiga"]);
        order.choose(Column::Cpu);
        assert_eq!(names(&order.rows(rows, Filter::All, "")), ["cx-revisao", "pi-notas", "hangar-status", "antiga"]);
    }

    #[test]
    fn a_heavy_session_is_hot() {
        let now = parse("2026-11-17T14:23:05Z").unwrap();
        let session = |cpu: f64, rss: u64| SessionUse { name: "s".into(), provider: "claude".into(), headless: false, asleep: false,
            state: "working".into(), rss_bytes: Some(rss), cpu_pct: Some(cpu), created_at: None, cpu_series: vec![] };
        assert!(!session_row(&session(50., 1 << 30), now).hot, "no limite ainda não");
        assert!(session_row(&session(50.1, 1 << 20), now).hot);
        assert!(session_row(&session(1., (1 << 30) + 1), now).hot);
    }

    #[test]
    fn hangar_parts_come_from_the_bands_or_from_the_old_server_block() {
        crate::i18n::english_in_this_thread(false);
        let blocks = view_model_in(&fixture(), &brt());
        let Some(Block::HangarParts(parts)) = blocks.iter().find(|b| matches!(b, Block::HangarParts(_))) else { panic!() };
        let keys: Vec<&str> = parts.parts.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(keys, ["server", "app", "cano", "tmux", "helpers"]);
        assert_eq!(parts.parts[0].cpu, tr_shared("status_part_cpu", &[("value", "3,1 %")]));
        assert_eq!(parts.hint.as_deref(), Some("966 MB · 0,9 %"));
        // Servidor antigo: sem `pc`, só o processo do servidor com a curva dele.
        let mut old = fixture();
        old.pc = None;
        old.sessions.as_mut().expect("sessões").items = None;
        let blocks = view_model_in(&old, &brt());
        assert_eq!(kinds(&blocks), ["health", "pc", "parts", "machines", "table", "slow", "host", "outside"]);
        let Some(Block::HangarParts(parts)) = blocks.iter().find(|b| matches!(b, Block::HangarParts(_))) else { panic!() };
        assert_eq!(parts.parts.len(), 1);
        assert_eq!(parts.parts[0].series.len(), 60);
        let Some(Block::Pc(pc)) = blocks.iter().find(|b| matches!(b, Block::Pc(_))) else { panic!() };
        assert!(pc.now.is_none() && pc.days.is_some(), "os 7 dias continuam sem as faixas");
    }

    #[test]
    fn memory_groups_split_each_band() {
        crate::i18n::english_in_this_thread(false);
        let blocks = view_model_in(&fixture(), &brt());
        let Some(Block::Memory(memory)) = blocks.iter().find(|b| matches!(b, Block::Memory(_))) else { panic!() };
        let bands: Vec<Band> = memory.groups.iter().map(|g| g.band).collect();
        assert_eq!(bands, BANDS);
        assert_eq!(memory.groups[0].weight, 0.2, "a faixa pequena tem largura mínima");
        let labels = |i: usize| memory.groups[i].cells.iter().map(|c| c.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels(1), ["hangar-status · Claude", "cx-revisao · Codex", "pi-notas · Pi"]);
        assert_eq!(labels(2), ["chrome".to_owned(), "code".into(), "slack".into(), tr_shared("status_memory_others", &[])]);
        assert_eq!(memory.groups[2].cells[3].weight, (18_342_530_253u64 - 9_395_240_960) as f32);
        assert_eq!(memory.groups[0].cells[0].label, tr_shared("status_part_server", &[]), "a maior parte primeiro");
    }

    #[test]
    fn light_snapshot_has_no_history_to_draw() {
        let mut snapshot = fixture();
        let pc = snapshot.pc.as_mut().expect("faixas");
        pc.cpu_history.clear();
        for part in &mut pc.hangar_parts { part.cpu_series.clear(); }
        let blocks = view_model_in(&snapshot, &brt());
        let Some(Block::CpuLive(cpu)) = blocks.iter().find(|b| matches!(b, Block::CpuLive(_))) else { panic!() };
        assert!(cpu.window(true).is_empty() && cpu.label.is_none());
        let Some(Block::HangarParts(parts)) = blocks.iter().find(|b| matches!(b, Block::HangarParts(_))) else { panic!() };
        assert!(parts.parts.iter().all(|p| p.series.is_empty()));
    }

    #[test]
    fn five_minutes_are_the_last_twenty_points() {
        let points = (0..30).map(|i| BandSample { hangar: f64::from(i), agents: 0., rest: 0., ago: String::new() }).collect();
        let cpu = CpuLive { points, label: None };
        assert_eq!(cpu.window(false).len(), FIVE_MIN_POINTS);
        assert_eq!(cpu.window(false)[0].hangar, 10.);
        assert_eq!(cpu.window(true).len(), 30);
    }
}
