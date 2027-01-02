//! Página Comandos pesados: o que cada máquina do dono faz pelas outras (`/api/remote-runs/config`), lido e gravado direto
//! em cada uma. A lógica é a de `packages/core/src/remoteRuns.ts`; aqui ficam também a releitura e a ordem das respostas.
use super::*;
use super::settings::{Page, PageHeader, SettingsPage, page_column_width};
use serde::{Deserialize, Serialize};
use std::rc::Rc;

mod card;
pub(crate) use card::{Face, FaceRun, machine_card, machine_head};
use card::{Pick, Unlock, code_of, loading_card, soft_button, unable_list};

const WAIT: u64 = 8;
/// A batida da página: os prazos abaixo são contados nela, e o tempo de cada comando anda com ela.
const BEAT: Duration = Duration::from_secs(1);
const READ_EVERY: u64 = 3;
/// Quem não pode ajudar agora não enche o registro de falhas no ritmo das outras.
const AWAY_EVERY: u64 = 10;
/// Abaixo desta largura útil os cartões ficam numa coluna só.
const TWO_COLUMNS: f32 = 640.;
const GB: f64 = 1_073_741_824.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum HeavyRole { Off, Help, Sandbox }

impl HeavyRole {
    const ALL: [HeavyRole; 3] = [HeavyRole::Off, HeavyRole::Help, HeavyRole::Sandbox];

    fn name(self) -> String {
        match self {
            HeavyRole::Off => tr_shared("heavy_role_off", &[]),
            HeavyRole::Help => tr_shared("heavy_role_help", &[]),
            HeavyRole::Sandbox => tr_shared("heavy_role_sandbox", &[]),
        }
    }

    fn text(self) -> String {
        match self {
            HeavyRole::Off => tr_shared("heavy_role_off_desc", &[]),
            HeavyRole::Help => tr_shared("heavy_role_help_desc", &[]),
            HeavyRole::Sandbox => tr_shared("heavy_role_sandbox_desc", &[]),
        }
    }
}

/// `from`: o identificador da máquina que pediu; `started_at` em segundos.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Run { id: String, command: String, from: String, started_at: f64 }

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Report {
    role: HeavyRole,
    packages_ready: bool,
    packages_command: String,
    running: Vec<Run>,
    last_at: Option<f64>,
    disk_free: Option<f64>,
    disk_needed: f64,
    cpu_pct: Option<f64>,
    mem_total: f64,
    mem_available: f64,
}

/// Por que a máquina fica no fim da tela, sem a escolha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Away { Mac, Windows, Offline, Outdated, Failed }

impl Away {
    /// Não disse como está: ligada ou não, falta saber o que roda nela.
    fn silent(self) -> bool { matches!(self, Away::Offline | Away::Failed) }

    fn text(self) -> String {
        match self {
            Away::Mac => tr_shared("heavy_not_linux_mac", &[]),
            Away::Windows => tr_shared("heavy_not_linux_windows", &[]),
            Away::Offline => tr_shared("heavy_offline", &[]),
            Away::Outdated => tr_shared("heavy_outdated", &[]),
            Away::Failed => tr_shared("heavy_failed_read", &[]),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Reading { Ready(Report), Away(Away) }

/// `now`: a hora daqui quando a resposta chegou.
fn reading(value: Value, now: f64) -> Reading {
    // A versão que já tinha a rota, mas não dizia o que está rodando.
    if !value["running"].is_array() { return Reading::Away(Away::Outdated); }
    if value["supported"] != json!(true) { return Reading::Away(if value["os"] == json!("macos") { Away::Mac } else { Away::Windows }); }
    // As horas passam para o relógio daqui, que é o que conta o tempo na tela.
    let shift = value["now"].as_f64().map_or(0., |there| now - there);
    let Ok(mut report) = serde_json::from_value::<Report>(value) else { return Reading::Away(Away::Failed) };
    report.last_at = report.last_at.map(|at| at + shift);
    for run in &mut report.running { run.started_at += shift; }
    Reading::Ready(report)
}

/// Nunca falha: a máquina que não respondeu também aparece, com o motivo.
fn answered(answer: Result<Value, Failure>, now: f64) -> Reading {
    match answer {
        Ok(value) => reading(value, now),
        Err(error) => Reading::Away(match error.status {
            Some(404) => Away::Outdated,
            Some(_) => Away::Failed,
            // Respondeu, mas não em JSON.
            None if error.detail == "invalid_response" => Away::Failed,
            None => Away::Offline,
        }),
    }
}

/// Os GB livres e os necessários, quando faltam para receber um comando; só importa para quem ajuda.
fn short_disk(report: &Report) -> Option<(u64, u64)> {
    let free = report.disk_free.filter(|free| report.role != HeavyRole::Off && *free < report.disk_needed)?;
    Some(((free / GB).floor() as u64, (report.disk_needed / GB).round() as u64))
}

/// A linha embaixo do nome quando nada roda. Ontem às 16:28 pareceria hoje: a hora do último só no mesmo dia.
fn idle_text(report: &Report, now: f64, hour: impl Fn(f64) -> String) -> String {
    if short_disk(report).is_some() { return tr_shared("heavy_no_room", &[]); }
    let day = |seconds| local_time(seconds).map(|at| at.date_naive());
    match report.last_at.filter(|at| day(*at) == day(now)) {
        Some(at) => tr_shared("heavy_free_last", &[("time", hour(at).as_str())]),
        None => tr_shared("heavy_free", &[]),
    }
}

fn local_time(seconds: f64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::from_timestamp(seconds as i64, 0).map(|at| at.with_timezone(&chrono::Local))
}

fn local_hour(seconds: f64) -> String { local_time(seconds).map(|at| at.format("%H:%M").to_string()).unwrap_or_default() }

/// `0:07`, `12:30`, `1:02:05`. Relógio adiantado da outra máquina não vira tempo negativo.
pub(crate) fn elapsed(started_at: f64, now: f64) -> String {
    let all = (now - started_at).max(0.) as u64;
    let (hours, minutes, seconds) = (all / 3600, all / 60 % 60, all % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

fn memory_pct(report: &Report) -> Option<f32> {
    (report.mem_total > 0.).then(|| (100. * (1. - report.mem_available / report.mem_total)).round() as f32)
}

/// Quantos comandos rodam.
pub(crate) fn headline(running: usize) -> String {
    match running {
        0 => tr_shared("heavy_running_none", &[]),
        1 => tr_shared("heavy_running_one", &[]),
        n => tr_shared("heavy_running_many", &[("n", n.to_string().as_str())]),
    }
}

/// A frase do topo; vazia quando nenhuma máquina disse o que está rodando.
fn top_line<'a>(seen: impl Iterator<Item = &'a Reading>) -> String {
    let (mut known, mut running) = (false, 0);
    for one in seen {
        match one {
            Reading::Ready(report) => (known, running) = (true, running + report.running.len()),
            Reading::Away(away) => known |= matches!(away, Away::Mac | Away::Windows),
        }
    }
    if known { headline(running) } else { String::new() }
}

struct Machine {
    key: String,
    label: String,
    icon: IconName,
    api: Api,
    ident: Option<String>,
    seen: Option<Reading>,
    /// O último pedido desta máquina, leitura ou gravação: só a resposta dele vale.
    turn: u64,
    busy: bool,
    /// A última leitura se perdeu, e `seen` ainda é a boa de antes dela.
    missed: bool,
    /// Leitura pedida no "Tentar".
    asked: bool,
    /// A batida do último pedido.
    tried: Option<u64>,
    saving: Option<HeavyRole>,
    /// A escolha que não gravou.
    failed: Option<HeavyRole>,
}

impl Machine {
    fn new(key: String, label: String, icon: IconName, api: Api) -> Self {
        Self { key, label, icon, api, ident: None, seen: None, turn: 0, busy: false, missed: false, asked: false, tried: None, saving: None, failed: None }
    }

    fn due(&self, beat: u64) -> bool {
        let every = if matches!(self.seen, Some(Reading::Away(_))) { AWAY_EVERY } else { READ_EVERY };
        !self.busy && self.saving.is_none() && self.tried.is_none_or(|at| beat.saturating_sub(at) >= every)
    }

    fn start_read(&mut self, turn: u64, beat: u64) { (self.turn, self.busy, self.tried) = (turn, true, Some(beat)); }

    /// Leitura pedida antes de a pessoa escolher não conta: desfaria a escolha dela.
    fn finish_read(&mut self, turn: u64, reading: Reading, beat: u64) -> bool {
        if turn != self.turn { return false; }
        (self.busy, self.asked) = (false, false);
        // Compilando, a máquina pode passar do prazo: só a segunda falha seguida tira o cartão do lugar.
        let lost = matches!(&reading, Reading::Away(away) if away.silent());
        if lost && !self.missed && self.report().is_some() {
            (self.missed, self.tried) = (true, Some(beat));
            return true;
        }
        self.missed = false;
        // A gravação que pareceu falhar chegou lá.
        if let Reading::Ready(report) = &reading && self.failed == Some(report.role) { self.failed = None; }
        self.seen = Some(reading);
        true
    }

    /// `false`: nada a gravar, ou outra gravação ainda sem resposta.
    fn start_save(&mut self, turn: u64, role: HeavyRole) -> bool {
        let Some(current) = self.report().map(|report| report.role).filter(|_| self.saving.is_none()) else { return false };
        self.failed = None;
        if current == role { return false; }
        (self.turn, self.busy, self.asked, self.saving) = (turn, false, false, Some(role));
        true
    }

    /// Falhou: `seen` não mudou, e a escolha volta sozinha à que a máquina disse por último.
    fn finish_save(&mut self, turn: u64, answer: Result<Reading, Failure>, beat: u64) -> bool {
        if turn != self.turn { return false; }
        let wanted = self.saving.take();
        self.tried = Some(beat);
        match answer {
            Ok(reading) => (self.seen, self.missed) = (Some(reading), false),
            Err(_) => self.failed = wanted,
        }
        true
    }

    fn report(&self) -> Option<&Report> { match &self.seen { Some(Reading::Ready(report)) => Some(report), _ => None } }

    fn face(&self, name_of: impl Fn(&str) -> String, now: f64) -> Option<Face> {
        let report = self.report()?;
        Some(Face {
            key: self.key.clone().into(),
            name: self.label.clone(),
            icon: self.icon,
            idle: idle_text(report, now, local_hour),
            runs: report.running.iter().map(|run| FaceRun { id: run.id.clone().into(), command: run.command.clone(), from: name_of(&run.from),
                time: elapsed(run.started_at, now) }).collect(),
            cpu: report.cpu_pct.map(|pct| pct.round() as f32),
            memory: memory_pct(report),
            role: self.saving.unwrap_or(report.role),
            saving: self.saving.is_some(),
            kept: self.failed.map(|wanted| (report.role, wanted)),
            // Gravando, seguem os da escolha em que a máquina ainda está.
            disk: short_disk(report),
            unlock: (report.role == HeavyRole::Sandbox)
                .then(|| if report.packages_ready { Unlock::Done } else { Unlock::Missing(report.packages_command.clone()) }),
        })
    }
}

/// Uma por máquina: cadastrada duas vezes, fica a entrada que responde com a escolha.
fn distinct(machines: &[Machine]) -> Vec<&Machine> {
    let mut out: Vec<&Machine> = Vec::new();
    for machine in machines {
        match out.iter().position(|other| other.ident.is_some() && other.ident == machine.ident) {
            Some(at) => if out[at].report().is_none() && machine.report().is_some() { out[at] = machine; },
            None => out.push(machine),
        }
    }
    out
}

/// Gravação e falha moram aqui, fora do ciclo de abrir e sair da página: quem volta vê como ficou.
#[derive(Default)]
pub(super) struct HeavyCommands {
    machines: Vec<Machine>,
    turns: u64,
    beat: u64,
    /// Só existe com a página aberta; largado, a releitura para.
    clock: Option<Task<()>>,
}

impl HeavyCommands {
    fn next_turn(&mut self) -> u64 { self.turns += 1; self.turns }

    fn find(&mut self, key: &str) -> Option<&mut Machine> { self.machines.iter_mut().find(|machine| machine.key == key) }
}

impl Hangar {
    pub(super) fn heavy_commands_opened(&mut self, cx: &mut Context<Self>) {
        self.sync_heavy_machines();
        // Abrir relê já, por baixo do que está na tela.
        for machine in &mut self.heavy_commands.machines { machine.tried = None; }
        self.heavy_commands.clock = Some(cx.spawn(async move |this, cx| loop {
            if this.update(cx, |this, cx| this.heavy_commands_beat(cx)).is_err() { break; }
            cx.background_executor().timer(BEAT).await;
        }));
        cx.notify();
    }

    pub(super) fn heavy_commands_left(&mut self) { self.heavy_commands.clock = None; }

    /// As máquinas do dono de agora, com o que já se sabe de cada uma. Credencial trocada recomeça do zero.
    fn sync_heavy_machines(&mut self) {
        let mut before: HashMap<String, Machine> = self.heavy_commands.machines.drain(..).map(|machine| (machine.key.clone(), machine)).collect();
        let machines: Vec<Machine> = self.worktree_sources().into_iter().map(|(key, label, api)| {
            let label = if label.trim().is_empty() { servers::default_label(&api.identity()) } else { label };
            let icon = self.machine_icon_at(&key);
            let known = self.server_entry(&key).and_then(|entry| self.known_id(&entry.id)).filter(|id| !id.is_empty()).map(str::to_owned);
            let mut machine = match before.remove(&key).filter(|machine| machine.api.same_credential(&api)) {
                Some(machine) => Machine { label, icon, api, ..machine },
                None => Machine::new(key, label, icon, api),
            };
            machine.ident = machine.ident.take().or(known);
            machine
        }).collect();
        self.heavy_commands.machines = machines;
    }

    fn heavy_commands_beat(&mut self, cx: &mut Context<Self>) {
        if self.settings != Some(Page::HeavyCommands) || self.window_tray.hidden { return; }
        self.sync_heavy_machines();
        self.heavy_commands.beat += 1;
        let beat = self.heavy_commands.beat;
        let due: Vec<String> = self.heavy_commands.machines.iter().filter(|machine| machine.due(beat)).map(|machine| machine.key.clone()).collect();
        for key in due { self.read_heavy_machine(&key, cx); }
        if self.heavy_commands.machines.iter().any(|machine| machine.report().is_some_and(|report| !report.running.is_empty())) { cx.notify(); }
    }

    fn read_heavy_machine(&mut self, key: &str, cx: &mut Context<Self>) {
        let (turn, beat) = (self.heavy_commands.next_turn(), self.heavy_commands.beat);
        let Some(machine) = self.heavy_commands.find(key) else { return };
        machine.start_read(turn, beat);
        let (api, known) = (machine.api.clone(), machine.ident.clone());
        let task = self.runtime.spawn(async move {
            api::route::ensure(&api).await;
            let answer = api.server_read(&["remote-runs", "config"], &[], WAIT).await;
            // Máquina fora do ar não responde o identificador também.
            let silent = answer.as_ref().is_err_and(|error| error.status.is_none());
            // O relógio é o da chegada: perguntar o identificador demora.
            let reading = answered(answer, wall_now());
            let ident = if known.is_some() || silent { known } else { super::placement::ident(&api).await };
            (ident, reading)
        });
        let key = key.to_owned();
        cx.spawn(async move |this, cx| {
            let (ident, reading) = task.await.unwrap_or((None, Reading::Away(Away::Offline)));
            let _ = this.update(cx, |this, cx| {
                let beat = this.heavy_commands.beat;
                let Some(machine) = this.heavy_commands.find(&key) else { return };
                if !machine.finish_read(turn, reading, beat) { return; }
                if ident.is_some() { machine.ident = ident; }
                cx.notify();
            });
        }).detach();
    }

    /// O "Tentar" de quem não respondeu: lê já, sem esperar a vez.
    fn retry_heavy_machine(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(machine) = self.heavy_commands.find(key) else { return };
        if machine.asked { return; }
        machine.asked = true;
        self.read_heavy_machine(key, cx);
        cx.notify();
    }

    fn save_heavy_role(&mut self, key: &str, role: HeavyRole, cx: &mut Context<Self>) {
        let turn = self.heavy_commands.next_turn();
        let Some(machine) = self.heavy_commands.find(key) else { return };
        let started = machine.start_save(turn, role);
        cx.notify();
        if !started { return; }
        let api = machine.api.clone();
        let task = self.runtime.spawn(async move {
            api.server_send(reqwest::Method::PUT, &["remote-runs", "config"], Some(json!({"role": role})), WAIT).await.map(|value| reading(value, wall_now()))
        });
        let key = key.to_owned();
        cx.spawn(async move |this, cx| {
            let answer = task.await.unwrap_or_else(|error| Err(Failure::local(error.to_string())));
            if let Err(error) = &answer { crate::log_line(&format!("heavy_commands: save failed: {:?} {}", error.status, error.detail)); }
            let _ = this.update(cx, |this, cx| {
                let beat = this.heavy_commands.beat;
                let Some(machine) = this.heavy_commands.find(&key) else { return };
                if machine.finish_save(turn, answer, beat) { cx.notify(); }
            });
        }).detach();
    }

    /// A máquina antiga se atualiza em Servidores: abre a página nela.
    fn update_heavy_machine(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.server_entry(key).map(|entry| entry.id.clone());
        self.open_settings(Page::Servers, window, cx);
        if let Some(entry) = entry { self.open_saved_machine(&entry, window, cx); }
    }

    pub(super) fn render_heavy_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let header = PageHeader::new(Page::HeavyCommands.title()).lead(tr_shared("heavy_subtitle", &[]));
        let hangar = cx.entity().downgrade();
        let (now, wide) = (wall_now(), page_column_width(f32::from(window.viewport_size().width)) >= TWO_COLUMNS);
        let machines = distinct(&self.heavy_commands.machines);
        if machines.is_empty() {
            return SettingsPage::new(header, div().id("heavy-empty").role(Role::Status).text_size(px(13.5)).text_color(theme::muted())
                .child(tr("central_fleet_empty")));
        }
        let name_of = |ident: &str| machines.iter().find(|machine| machine.ident.as_deref() == Some(ident))
            .map_or_else(|| ident.to_owned(), |machine| machine.label.clone());
        let (mut cards, mut unable) = (Vec::new(), Vec::new());
        for (at, machine) in machines.iter().enumerate() {
            let (key, weak) = (machine.key.clone(), hangar.clone());
            match &machine.seen {
                None => cards.push(loading_card(at)),
                Some(Reading::Away(away)) => {
                    let action = match away {
                        Away::Offline | Away::Failed => Some(soft_button(format!("heavy-try-{key}"), tr_shared("heavy_try", &[]), &machine.label, cx)
                            .loading(machine.asked).disabled(machine.asked)
                            .on_click(move |_, _, cx| { let _ = weak.update(cx, |this, cx| this.retry_heavy_machine(&key, cx)); })),
                        Away::Outdated => Some(soft_button(format!("heavy-update-{key}"), tr_shared("heavy_update", &[]), &machine.label, cx)
                            .on_click(move |_, window, cx| { let _ = weak.update(cx, |this, cx| this.update_heavy_machine(&key, window, cx)); })),
                        Away::Mac | Away::Windows => None,
                    };
                    unable.push((machine.label.clone(), machine.icon, *away, action));
                }
                Some(Reading::Ready(_)) => {
                    let Some(face) = machine.face(&name_of, now) else { continue };
                    let pick: Pick = Rc::new(move |role: HeavyRole, cx: &mut App| { let _ = weak.update(cx, |this, cx| this.save_heavy_role(&key, role, cx)); });
                    cards.push(machine_card(&face, Some(pick), window, cx).into_any_element());
                }
            }
        }
        let line = top_line(machines.iter().filter_map(|machine| machine.seen.as_ref()));
        let waiting = line.is_empty() && machines.iter().any(|machine| machine.seen.is_none());
        let shown = waiting || !line.is_empty();
        let changed = super::settings::page_kit::since_change("heavy-headline-swap", code_of(&line), motion::HEAVY_LIGHT, window, cx);
        let top = div().id("heavy-headline").role(Role::Status).min_h(px(28.)).mb(px(14.)).text_size(px(20.)).font_weight(FontWeight::SEMIBOLD)
            .map(|el| if waiting { el.child(chrome::Skeleton::new("heavy-headline-loading").w(px(260.)).h(px(18.)).rounded(px(6.))) }
                else { el.opacity(changed).child(line) });
        let body = div().flex().flex_col().when(shown, |el| el.child(top))
            .when(!cards.is_empty(), |el| el.child(div().grid().grid_cols(if wide { 2 } else { 1 }).items_start().gap(px(12.)).children(cards)))
            .when(!unable.is_empty(), |el| el.child(unable_list(unable, wide)));
        SettingsPage::new(header, body)
    }
}

#[cfg(test)]
mod tests {
    // Itens nomeados: o `*` traria o `test` do gpui, que toma o lugar do `#[test]`.
    use super::{AWAY_EVERY, Away, GB, HeavyRole, Machine, READ_EVERY, Reading, Report, Unlock, answered, distinct, elapsed, headline, idle_text, memory_pct,
        reading, short_disk, top_line};
    use chrono::TimeZone;
    use crate::api::{Api, Failure};
    use gpui_kit::assets::IconName;
    use serde_json::{Value, json};

    fn wire() -> Value {
        json!({"role": "help", "supported": true, "os": "linux", "packages_ready": false, "packages_command": "sudo x", "running": [],
            "last_at": null, "disk_free": 9. * GB + 5., "disk_needed": 15. * GB, "cpu_pct": 7.4, "mem_total": 100, "mem_available": 78})
    }

    fn with(change: impl FnOnce(&mut Value)) -> Report {
        let mut value = wire();
        change(&mut value);
        match reading(value, 0.) { Reading::Ready(report) => report, other => panic!("{other:?}") }
    }

    fn machine(key: &str, ident: Option<&str>, seen: Option<Reading>) -> Machine {
        let api = Api::new(&format!("http://{key}:8765"), "t").expect("endereço válido");
        Machine { ident: ident.map(str::to_owned), seen, ..Machine::new(key.into(), key.into(), IconName::Laptop, api) }
    }

    fn ready(role: HeavyRole) -> Reading { Reading::Ready(Report { role, ..with(|_| {}) }) }

    #[test]
    fn each_answer_says_if_the_machine_can_help_or_why_not() {
        assert!(matches!(reading(wire(), 0.), Reading::Ready(_)));
        let changed = |change: fn(&mut Value)| { let mut value = wire(); change(&mut value); reading(value, 0.) };
        assert_eq!(changed(|v| v["running"] = Value::Null), Reading::Away(Away::Outdated));
        assert_eq!(changed(|v| { v["supported"] = json!(false); v["os"] = json!("macos"); }), Reading::Away(Away::Mac));
        assert_eq!(changed(|v| { v["supported"] = json!(false); v["os"] = json!("windows"); }), Reading::Away(Away::Windows));
        assert_eq!(changed(|v| v["role"] = json!("outra")), Reading::Away(Away::Failed));
        let refused = |status, detail: &str| answered(Err(Failure { status, ..Failure::local(detail) }), 0.);
        assert_eq!(refused(Some(404), "not found"), Reading::Away(Away::Outdated));
        for (status, detail) in [(Some(401), "token"), (Some(500), "disco"), (None, "invalid_response")] {
            assert_eq!(refused(status, detail), Reading::Away(Away::Failed), "{detail}");
        }
        assert_eq!(refused(None, "network_error"), Reading::Away(Away::Offline));
    }

    #[test]
    fn the_hours_come_to_the_clock_here() {
        let mut value = wire();
        (value["now"], value["last_at"]) = (json!(960.), json!(950.));
        value["running"] = json!([{"id": "1", "command": "cargo test", "from": "nb", "started_at": 100}]);
        let Reading::Ready(report) = reading(value.clone(), 1000.) else { panic!("devia ler") };
        assert_eq!((report.last_at, report.running[0].started_at), (Some(990.), 140.));
        value["now"] = Value::Null;
        let Reading::Ready(report) = reading(value, 1000.) else { panic!("devia ler") };
        assert_eq!((report.last_at, report.running[0].started_at), (Some(950.), 100.), "sem a hora dela, ficam como vieram");
    }

    #[test]
    fn short_disk_only_matters_to_who_helps() {
        crate::i18n::english_in_this_thread(false);
        let hour = |_: f64| "16:28".to_owned();
        let now = chrono::Local.with_ymd_and_hms(2027, 1, 2, 16, 30, 0).single().expect("hora").timestamp() as f64;
        let short = with(|_| {});
        assert_eq!(short_disk(&short), Some((9, 15)));
        assert_eq!(idle_text(&short, now, hour), "Sem espaço para receber");
        let off = with(|v| v["role"] = json!("off"));
        assert_eq!(short_disk(&off), None);
        assert_eq!(idle_text(&off, now, hour), "Livre");
        let last = |at: f64| with(|v| { v["disk_free"] = Value::Null; v["last_at"] = json!(at); });
        assert_eq!(idle_text(&last(now - 120.), now, hour), "Livre, último às 16:28");
        assert_eq!(idle_text(&last(now - 86_400.), now, hour), "Livre", "a hora de ontem pareceria de hoje");
        assert_eq!(memory_pct(&short), Some(22.));
        assert_eq!(memory_pct(&with(|v| v["mem_total"] = json!(0))), None);
    }

    #[test]
    fn time_and_headline_read_like_the_mock() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!([elapsed(10., 17.9), elapsed(0., 750.), elapsed(0., 3725.), elapsed(100., 40.)], ["0:07", "12:30", "1:02:05", "0:00"]);
        assert_eq!([headline(0), headline(1), headline(2)],
            ["Nada rodando em outra máquina", "1 comando em outra máquina", "2 comandos em outras máquinas"]);
        let (offline, failed, mac) = (Reading::Away(Away::Offline), Reading::Away(Away::Failed), Reading::Away(Away::Mac));
        assert_eq!(top_line([&offline, &failed].into_iter()), "", "ninguém respondeu");
        assert_eq!(top_line([&offline, &Reading::Away(Away::Outdated)].into_iter()), "", "a versão antiga não diz o que roda");
        assert_eq!(top_line([&offline, &mac].into_iter()), headline(0));
        assert_eq!(top_line([&failed, &ready(HeavyRole::Help)].into_iter()), headline(0));
    }

    #[test]
    fn an_old_reading_never_undoes_the_choice() {
        let mut m = machine("oficina", Some("of"), Some(ready(HeavyRole::Off)));
        m.start_read(1, 1);
        assert!(m.start_save(2, HeavyRole::Help));
        assert!(!m.finish_read(1, ready(HeavyRole::Off), 1), "a leitura saiu antes da escolha");
        assert!(!m.due(100), "gravando, não lê");
        assert!(!m.start_save(3, HeavyRole::Sandbox), "uma gravação por vez");
        assert!(m.finish_save(2, Ok(ready(HeavyRole::Help)), 2));
        assert_eq!(m.report().map(|report| report.role), Some(HeavyRole::Help));
    }

    #[test]
    fn a_failed_save_goes_back_and_the_notice_leaves_when_it_had_arrived() {
        let mut m = machine("oficina", Some("of"), Some(ready(HeavyRole::Off)));
        assert!(!m.start_save(1, HeavyRole::Off), "a mesma escolha não grava");
        assert!(m.start_save(2, HeavyRole::Help));
        m.finish_save(2, Err(Failure::local("network_error")), 1);
        let face = m.face(|id| id.to_owned(), 0.).expect("cartão");
        assert_eq!((face.role, face.kept), (HeavyRole::Off, Some((HeavyRole::Off, HeavyRole::Help))));
        m.start_read(3, 4);
        assert!(m.finish_read(3, ready(HeavyRole::Off), 4));
        assert_eq!(m.failed, Some(HeavyRole::Help), "segue valendo o Tentar de novo");
        m.start_read(4, 7);
        assert!(m.finish_read(4, ready(HeavyRole::Help), 7));
        assert_eq!(m.failed, None);
    }

    #[test]
    fn reads_do_not_overlap_and_slow_down_for_who_is_away() {
        let mut m = machine("sala", None, None);
        assert!(m.due(1));
        m.start_read(1, 1);
        assert!(!m.due(1 + 10 * AWAY_EVERY), "um pedido por vez");
        m.finish_read(1, ready(HeavyRole::Off), 1);
        assert!(!m.due(READ_EVERY) && m.due(1 + READ_EVERY));
        for away in [Away::Mac, Away::Windows, Away::Outdated, Away::Offline, Away::Failed] {
            let mut m = machine("sala", None, None);
            m.start_read(1, 1);
            m.finish_read(1, Reading::Away(away), 1);
            assert!(!m.due(AWAY_EVERY) && m.due(1 + AWAY_EVERY), "{away:?}");
        }
    }

    #[test]
    fn the_card_only_leaves_on_the_second_lost_reading_in_a_row() {
        let mut m = machine("sala", None, Some(ready(HeavyRole::Help)));
        m.start_read(1, 1);
        assert!(m.finish_read(1, Reading::Away(Away::Offline), 9));
        assert!(m.report().is_some(), "compilando, ela demorou mais que o prazo");
        assert!(!m.due(8 + READ_EVERY) && m.due(9 + READ_EVERY), "a nova tentativa sai no ritmo normal");
        m.start_read(2, 12);
        m.finish_read(2, ready(HeavyRole::Help), 12);
        m.start_read(3, 15);
        m.finish_read(3, Reading::Away(Away::Failed), 15);
        assert!(m.report().is_some(), "a boa no meio recomeça a conta");
        m.start_read(4, 18);
        m.finish_read(4, Reading::Away(Away::Offline), 18);
        assert_eq!(m.seen, Some(Reading::Away(Away::Offline)));
    }

    #[test]
    fn while_saving_the_notices_are_the_ones_of_the_choice_before() {
        let notices = |m: &Machine| { let face = m.face(|id| id.to_owned(), 0.).expect("cartão"); (face.role, face.disk, face.unlock) };
        let missing = Some(Unlock::Missing("sudo x".into()));
        let mut m = machine("quintal", None, Some(ready(HeavyRole::Sandbox)));
        assert!(m.start_save(1, HeavyRole::Off));
        assert_eq!(notices(&m), (HeavyRole::Off, Some((9, 15)), missing));
        m.finish_save(1, Ok(ready(HeavyRole::Off)), 1);
        assert_eq!(notices(&m), (HeavyRole::Off, None, None));
    }

    #[test]
    fn the_same_machine_registered_twice_shows_once() {
        let list = [machine("lan", Some("casa"), Some(Reading::Away(Away::Offline))), machine("ts", Some("casa"), Some(ready(HeavyRole::Help))),
            machine("a", None, None), machine("b", None, None)];
        let keys: Vec<&str> = distinct(&list).iter().map(|m| m.key.as_str()).collect();
        assert_eq!(keys, ["ts", "a", "b"], "sem identificador ainda, as duas ficam");
    }

    #[test]
    fn the_sandbox_asks_to_unlock_until_it_is_done() {
        let unlock = |role, packages_ready| machine("quintal", None, Some(Reading::Ready(Report { packages_ready, role, ..with(|_| {}) })))
            .face(|id| id.to_owned(), 0.).expect("cartão").unlock;
        assert_eq!(unlock(HeavyRole::Help, false), None);
        assert_eq!(unlock(HeavyRole::Sandbox, false), Some(Unlock::Missing("sudo x".into())));
        assert_eq!(unlock(HeavyRole::Sandbox, true), Some(Unlock::Done));
    }

    #[test]
    fn each_command_gets_its_line_with_the_name_of_who_asked() {
        let seen = Reading::Ready(with(|v| v["running"] = json!([{"id": "1", "command": "cargo test", "from": "nb", "started_at": 10.0},
            {"id": "2", "command": "cargo clippy", "from": "x", "started_at": 60}])));
        let face = machine("oficina", None, Some(seen)).face(|id| if id == "nb" { "notebook".into() } else { id.to_owned() }, 70.).expect("cartão");
        let lines: Vec<_> = face.runs.iter().map(|run| (run.command.as_str(), run.from.as_str(), run.time.as_str())).collect();
        assert_eq!(lines, [("cargo test", "notebook", "1:00"), ("cargo clippy", "x", "0:10")]);
    }
}
