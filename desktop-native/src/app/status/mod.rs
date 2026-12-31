//! Status: o retrato do servidor selecionado (`GET /api/status/events`, só do dono). Uma conexão só, a do
//! `StatusFeed`, ligada enquanto há servidor, não é convite e a janela está à vista: o ícone da barra e a página
//! leem o último retrato dela. Esconder na bandeja fecha; voltar reabre; trocar de servidor fecha e reabre.
mod agent_fix;
mod agent_view;
mod down;
mod model;
mod peers;
mod pulse;
mod pulse_view;
mod view;

/// As partes da página que a animação da novidade desenha com dados de amostra.
pub(crate) mod parts {
    pub(crate) use super::agent_fix::{Action, Step, StepState, clock};
    pub(crate) use super::agent_view::{fix_bar, fix_button, fixed_head, fixed_sub, see_status_button, single_agent, stop_button,
        working_head, working_steps, working_sub};
    pub(crate) use super::down::{down_head, silent_for, start_button};
    pub(crate) use super::model::{Block, Pc, view_model};
    pub(crate) use super::pulse::{Badge, Glow, Reach, icon, panel, rail};
    pub(crate) use super::pulse_view::{HEALTH_WIDE_WIDTH, health_body, health_glyph, rail_column, rail_item, serious};
    pub(crate) use super::view::{health_card, status_days, status_hangar_parts};
}

use hangar_api::status::{AttentionTarget, StatusSnapshot};

pub(super) use down::restart_local_server;
pub(super) use model::date_time;
pub(super) use pulse_view::HEALTH_WIDE_WIDTH;

use super::*;
use super::device::{DeviceReply, Remote};
use super::settings::Page;

/// O que a conexão manda ao `StatusFeed`.
pub(super) enum Feed {
    Snapshot(Box<StatusSnapshot>),
    Ping,
    /// A conexão caiu depois de aberta; a tarefa tenta de novo sozinha.
    Lost,
    /// Não abriu (ou mandou um retrato que este app não lê). Recusa que não muda sozinha (rota ausente, sem
    /// permissão) encerra a tarefa; o resto ela tenta de novo.
    Failed(Failure),
    /// Do servidor desta máquina parado (`down.rs`), com a geração da leitura dele: não depende da conexão do retrato.
    Local(u64, down::LocalReply),
    /// Das outras máquinas (`peers.rs`), com a geração do relógio delas.
    Peer(u64, peers::PeerReply),
}

/// A conexão do retrato e o último que chegou, guardados no `Hangar`: vivem com ou sem a página aberta.
#[derive(Default)]
pub(super) struct StatusFeed {
    generation: u64,
    stream: Option<JoinHandle<()>>,
    /// A conexão aberta pede o retrato completo (página aberta) e não o leve, sem as séries longas.
    full: bool,
    snapshot: Option<Box<StatusSnapshot>>,
    /// O último retrato veio da conexão aberta agora.
    live: bool,
    /// A última notícia da conexão aberta foi a queda ou a recusa: o servidor de outra máquina não responde.
    failed: bool,
    /// Com retrato válido, só o pedido explícito sem resposta nova pode mostrar aviso.
    manual_refresh: bool,
    error: Option<Failure>,
    /// O ícone da última vez que a barra foi avisada: retrato que não o muda não redesenha a barra.
    drawn: Option<pulse::Icon>,
    /// Os retratos das outras máquinas próprias do app, lidos direto em cada uma.
    peers: peers::Peers,
    /// O trilho das máquinas, remontado a cada retrato; quem desenha só o lê.
    rail: Vec<pulse::RailItem>,
}

impl Drop for StatusFeed {
    fn drop(&mut self) { self.stop(); }
}

impl StatusFeed {
    /// Fecha a conexão; o que ainda chegar dela é descartado. O último retrato fica.
    fn stop(&mut self) {
        self.generation = next_generation();
        if let Some(task) = self.stream.take() { task.abort(); }
        (self.live, self.failed, self.manual_refresh) = (false, false, false);
    }

    /// Geração de uma conexão nova, que substitui a anterior. A falha da anterior continua até a nova responder: só a
    /// troca leve↔completo reabre com uma conexão aberta, e o servidor fora não pode parecer de pé nessa troca. A bandeja
    /// (`stop`) e o `status_feed_reset` zeram.
    fn begin(&mut self) -> u64 {
        let failed = self.failed;
        self.stop();
        self.failed = failed;
        self.generation
    }

    fn begin_refresh(&mut self) -> u64 {
        let generation = self.begin();
        self.manual_refresh = true;
        self.error = None;
        generation
    }

    fn refresh_failed(&self) -> bool { self.manual_refresh && self.error.is_some() }

    /// Aplica um evento da conexão atual; devolve se mudou algo que a tela mostra. Evento de conexão anterior não conta.
    fn accept(&mut self, generation: u64, feed: Feed) -> bool {
        if generation != self.generation { return false; }
        match feed {
            Feed::Snapshot(snapshot) => {
                self.manual_refresh = false;
                (self.snapshot, self.error, self.live, self.failed) = (Some(snapshot), None, true, false);
            }
            // Só prova que a conexão vive: muda a tela só quando desfaz uma queda.
            Feed::Ping => return std::mem::take(&mut self.failed),
            Feed::Lost => {
                (self.live, self.failed) = (false, true);
                // Caiu antes do primeiro retrato: sem o erro, a página ficaria no esqueleto a cada reconexão.
                if self.snapshot.is_none() || self.manual_refresh { self.error = Some(Failure::local("stream_lost")); }
            }
            Feed::Failed(error) => {
                // Só falha de rede (ou o proxy dizendo que não alcança) prova o servidor fora: um 404 ou 403 é
                // resposta dele, e o painel de parado esconderia a rota ausente. Retrato ilegível também é resposta.
                let unreachable = error.detail != "invalid_response" && error.status.is_none_or(|code| matches!(code, 502..=504));
                (self.live, self.failed) = (false, unreachable);
                self.error = Some(error);
            }
            Feed::Local(..) | Feed::Peer(..) => return false,
        }
        true
    }

    /// Conexão aberta: `Some(falhou)`; sem conexão, `None` (não se sabe).
    fn reach(&self) -> Option<bool> { self.stream.as_ref().map(|_| self.failed) }
}

/// Retrato resumido de processamento, memória e disco para o widget nativo da Central,
/// lido direto do `StatusFeed` vivo sem abrir nenhuma conexão extra.
pub(super) struct CentralMachineStatus {
    pub ring_memory: pulse::Bands,
    pub ring_cpu: pulse::Bands,
    pub cpu_value: String,
    pub cpu_total: String,
    pub cpu_bands: pulse::Bands,
    pub mem_value: String,
    pub mem_note: String,
    pub mem_total: String,
    pub mem_bands: pulse::Bands,
    pub disk_pct: Option<f64>,
    pub disk_used: String,
    pub disk_total: String,
    pub disk_free: String,
    pub disk_hangar: Option<String>,
    pub disk_cache: Option<String>,
    pub tmp_pct: Option<f64>,
    pub tmp_used: String,
    pub tmp_total: String,
}

/// Estado do widget "Processamento e disco" na Central: trata carregando, erro e sucesso.
pub(super) enum CentralMachineState {
    Loading,
    Error(String),
    Ready(CentralMachineStatus),
}

pub(super) fn central_band_colors() -> [Hsla; 3] {
    pulse_view::band_colors()
}

pub(super) fn central_health_glyph(side: f32, memory: &[f32], cpu: &[f32]) -> Div {
    pulse_view::health_glyph_clean(side, memory, cpu)
}

impl Hangar {
    /// Lê o último snapshot do `StatusFeed` (ou a falha antes dele) para o widget "Processamento e disco" da Central.
    pub(super) fn central_machine_status(&self, cx: &App) -> CentralMachineState {
        let Some(snapshot) = self.status_snapshot() else {
            return match &self.status_feed.error {
                Some(error) => CentralMachineState::Error(failure_text(&self.server_label(cx), error).0),
                None => CentralMachineState::Loading,
            };
        };
        let ic = pulse::icon(Some(snapshot), false);
        let p = pulse::panel(snapshot);
        let host = snapshot.host.as_ref();

        let (cpu_value, cpu_total, cpu_bands) = match p.cpu {
            Some(tile) => (tile.value, tile.total, tile.bands),
            None => (
                host.and_then(|h| h.cpu_pct).map_or_else(|| "—".into(), model::pct_text),
                host.map(|h| format!("{} CPUs", h.cpus)).unwrap_or_default(),
                ic.cpu,
            ),
        };
        let (mem_value, mem_note, mem_total, mem_bands) = match p.memory {
            Some(tile) => (tile.value, tile.note, tile.total, tile.bands),
            None => match host {
                Some(h) if h.mem_total > 0 => {
                    let used = h.mem_total.saturating_sub(h.mem_available) as f64;
                    let pct = used * 100. / h.mem_total as f64;
                    (
                        model::mb(used),
                        format!("{}%", pct.round()),
                        format!("{} GB", model::gb_number(h.mem_total)),
                        ic.memory,
                    )
                }
                _ => ("—".into(), String::new(), String::new(), ic.memory),
            },
        };

        let (disk_pct, disk_used, disk_total, disk_free, disk_hangar, disk_cache, tmp_pct, tmp_used, tmp_total) = match host {
            Some(h) if h.disk_home.total > 0 => {
                let pct = h.disk_home.used as f64 * 100. / h.disk_home.total as f64;
                let free = h.disk_home.total.saturating_sub(h.disk_home.used);
                let dir_gb = |bytes: Option<u64>| bytes.filter(|&b| b > 0).map(|b| format!("{} GB", model::gb_number(b)));
                let (tp, tu, tt) = match h.disk_tmp {
                    Some(t) if t.total > 0 => (
                        Some(t.used as f64 * 100. / t.total as f64),
                        format!("{} GB", model::gb_number(t.used)),
                        format!("{} GB", model::gb_number(t.total)),
                    ),
                    _ => (None, String::new(), String::new()),
                };
                (
                    Some(pct),
                    format!("{} GB", model::gb_number(h.disk_home.used)),
                    format!("{} GB", model::gb_number(h.disk_home.total)),
                    format!("{} GB", model::gb_number(free)),
                    dir_gb(h.dir_hangar.bytes),
                    dir_gb(h.dir_build_cache.bytes),
                    tp,
                    tu,
                    tt,
                )
            }
            _ => (None, String::new(), String::new(), String::new(), None, None, None, String::new(), String::new()),
        };

        CentralMachineState::Ready(CentralMachineStatus {
            ring_memory: ic.memory,
            ring_cpu: ic.cpu,
            cpu_value,
            cpu_total,
            cpu_bands,
            mem_value,
            mem_note,
            mem_total,
            mem_bands,
            disk_pct,
            disk_used,
            disk_total,
            disk_free,
            disk_hangar,
            disk_cache,
            tmp_pct,
            tmp_used,
            tmp_total,
        })
    }
}

/// A conexão do retrato pode existir: há servidor, não é convite (a rota responde 403) e a janela está à vista.
fn feed_wanted(has_api: bool, invite: bool, hidden: bool) -> bool { has_api && !invite && !hidden }

/// O que fazer com a conexão: `wanted` de `feed_wanted`, `open` com a completude da aberta e `full` com a página aberta.
#[derive(Debug, PartialEq, Eq)]
enum FeedAction { Keep, Open, Stop }

fn feed_action(wanted: bool, open: Option<bool>, full: bool) -> FeedAction {
    match (wanted, open) {
        (false, Some(_)) => FeedAction::Stop,
        (false, None) => FeedAction::Keep,
        (true, None) => FeedAction::Open,
        // A página abriu ou fechou: o retrato completo só com ela à vista, o leve no resto do tempo.
        (true, Some(open)) if open != full => FeedAction::Open,
        (true, Some(_)) => FeedAction::Keep,
    }
}

/// Os anéis da página indo do valor anterior ao novo: `epoch` muda a cada retrato que os muda e recomeça a animação.
#[derive(Default)]
struct Rings { from: Vec<f32>, to: Vec<f32>, epoch: u64 }

impl Rings {
    fn aim(&mut self, values: Vec<f32>) {
        if values == self.to { return; }
        // A primeira vez enche do zero.
        let from = if self.to.len() == values.len() { std::mem::take(&mut self.to) } else { vec![0.; values.len()] };
        (self.from, self.to, self.epoch) = (from, values, self.epoch + 1);
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum StatusTab { #[default] Overview, Sessions, Diagnostics }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StatusDetail { Memory, Machines, Alerts, Components }

#[derive(Default)]
pub(super) struct StatusPage {
    tab: StatusTab,
    detail_page: Option<StatusDetail>,
    view: Remote<Vec<model::Block>>,
    /// O que "Copiar detalhe" leva quando a leitura falhou.
    detail: Option<String>,
    /// Ordem e filtro da tabela de sessões, e o período do gráfico de CPU (1 h em vez de 5 min).
    sort: model::SessionOrder,
    search: Option<(Entity<InputState>, Subscription)>,
    rail_scroll: ScrollHandle,
    popover_scroll: ScrollHandle,
    filter: model::Filter,
    cpu_hour: bool,
    day: Option<usize>,
    hour: Option<usize>,
    rings: Rings,
    /// Bloco que acabou de receber o pulo de um ponto de atenção.
    flash: Option<AttentionTarget>,
    flash_task: Option<Task<()>>,
    /// O servidor selecionado fora do ar; com ele nesta máquina, a leitura do serviço e as ações.
    down: Option<down::Down>,
    /// Os agentes no PATH e a conta de cada um; `None` antes da primeira leitura.
    agents: Option<Vec<agent_fix::Choice>>,
    detecting: bool,
    agent_pick: usize,
    /// O "Consertar com agente" em curso ou acabado; sobrevive à volta do servidor até "Ver Status".
    fix: Option<agent_view::AgentRun>,
}

impl StatusPage {
    pub(super) fn has_tabs(&self) -> bool { self.down.is_none() && self.fix.is_none() }

    fn show_snapshot(&mut self, snapshot: &StatusSnapshot) {
        let blocks = model::view_model(snapshot);
        self.rings.aim(model::ring_values(&blocks));
        self.view.set(Ok(blocks));
        self.detail = None;
    }

    fn clear_session_search(&mut self) {
        self.search = None;
        self.filter = model::Filter::All;
    }

    fn change_machine(&mut self, selected: &mut Option<String>, next: Option<String>) {
        // A máquina local abre a lista, inclusive quando a remota sai sem um clique.
        if next.is_none() { self.rail_scroll = ScrollHandle::default(); }
        if *selected == next { return; }
        *selected = next;
        self.clear_session_search();
        self.view.reset();
        self.rings = Rings::default();
        (self.detail, self.flash, self.flash_task, self.day, self.hour) = (None, None, None, None, None);
        if self.detail_page.take().is_some() { self.tab = StatusTab::Overview; }
    }

    fn show_target(&mut self, target: AttentionTarget) {
        self.detail_page = match target {
            AttentionTarget::Server => Some(StatusDetail::Memory),
            AttentionTarget::Machines => Some(StatusDetail::Machines),
            AttentionTarget::Sessions => { self.clear_session_search(); self.tab = StatusTab::Sessions; None }
            AttentionTarget::Exits | AttentionTarget::Slow | AttentionTarget::Host | AttentionTarget::Outside => {
                self.tab = StatusTab::Diagnostics;
                None
            }
        };
    }
}

impl Hangar {
    /// O último retrato, para o ícone e a página. `None` antes do primeiro desta conexão.
    pub(in crate::app) fn status_snapshot(&self) -> Option<&StatusSnapshot> { self.status_feed.snapshot.as_deref() }

    fn status_reading(&self, peer: Option<&str>, full: bool) -> Option<&StatusSnapshot> {
        match peer { Some(id) => self.status_peer_reading(id, full).1, None => self.status_snapshot() }
    }

    fn status_all_sessions(&mut self, cx: &mut Context<Self>) {
        self.device.status.show_target(AttentionTarget::Sessions);
        self.settings_ui.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn status_select(&mut self, tab: StatusTab, detail: Option<StatusDetail>, cx: &mut Context<Self>) {
        self.device.status.tab = tab;
        self.device.status.detail_page = detail;
        self.settings_ui.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// A busca das Configurações usa as mesmas marcas que os avisos, inclusive com a página já aberta.
    pub(super) fn status_search_result(&mut self, key: &str) {
        use AttentionTarget::*;
        if let Some(target) = [Server, Exits, Machines, Sessions, Slow, Host, Outside].into_iter().find(|&t| target_key(t) == key) {
            self.device.status.show_target(target);
        } else if key == "status_cpu" {
            self.device.status.detail_page = Some(StatusDetail::Components);
        }
    }

    /// O último retrato veio da conexão aberta agora (o "ao vivo").
    pub(in crate::app) fn status_live(&self) -> bool { self.status_feed.live }

    /// Página aberta pela navegação ou pela busca: mostra o último retrato da conexão, que já vinha aberta.
    pub(super) fn status_opened(&mut self, cx: &mut Context<Self>) {
        self.status_left();
        self.device.status.detail_page = None;
        self.status_page_peer();
        self.status_ensure();
        self.status_page_sync(cx);
    }

    /// Fora da página (outra página, fechada ou janela na bandeja): o estado da página sai e a conexão segue, leve.
    pub(super) fn status_left(&mut self) {
        let page = &mut self.device.status;
        (page.flash, page.flash_task, page.agent_pick) = (None, None, 0);
        page.change_machine(&mut self.status_feed.peers.page, None);
        self.status_ensure();
    }

    /// Liga, desliga ou troca a conexão pelo estado da janela, do servidor e da página. Conexão aberta na completude
    /// certa fica como está, inclusive a que parou por recusa (rota ausente, sem permissão): ela só volta com um
    /// "Tentar de novo", outra conexão ou a página abrindo ou fechando.
    pub(in crate::app) fn status_ensure(&mut self) {
        let wanted = feed_wanted(self.api.is_some(), self.active_invite(), self.window_tray.hidden);
        let feed = &self.status_feed;
        match feed_action(wanted, feed.stream.as_ref().map(|_| feed.full), self.settings == Some(Page::Status)) {
            FeedAction::Open => self.status_connect(false),
            FeedAction::Stop => self.status_feed.stop(),
            FeedAction::Keep => {}
        }
        self.status_rail_refresh();
        self.status_peers_ensure();
        self.status_peers_poll();
    }

    /// Conexão nova (outro servidor, o mesmo religado ou nenhum): nada do anterior fica.
    pub(super) fn status_feed_reset(&mut self) {
        self.status_feed = StatusFeed::default();
        self.status_ensure();
    }

    /// Abre a conexão. O retrato que já está na tela fica até o próximo chegar.
    fn status_connect(&mut self, manual: bool) {
        #[cfg(debug_assertions)]
        if PREVIEW_UP.load(std::sync::atomic::Ordering::Relaxed) { return; }
        let Some(api) = self.api.clone() else { return };
        let full = self.settings == Some(Page::Status);
        let generation = if manual { self.status_feed.begin_refresh() } else { self.status_feed.begin() };
        let done = self.device_send_later();
        self.status_feed.full = full;
        self.status_feed.stream = Some(self.runtime.spawn(stream(api, generation, full, done)));
    }

    /// A página a partir do que a conexão tem: o retrato, a falha antes dele ou o carregando.
    fn status_page_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.status_page_peer() { return self.status_peer_page_sync(&id); }
        let failure = match (&self.status_feed.snapshot, &self.status_feed.error) {
            (None, Some(error)) => Some(failure_text(&self.server_label(cx), error)),
            _ => None,
        };
        let page = &mut self.device.status;
        match (&self.status_feed.snapshot, failure) {
            (Some(snapshot), _) => {
                page.show_snapshot(snapshot);
            }
            (None, Some((text, detail))) => { page.view.set(Err(text)); page.detail = Some(detail); }
            (None, None) => { page.view.reset(); page.view.loading = true; page.detail = None; }
        }
    }

    /// A outra máquina escolhida na página, enquanto ela continua nos servidores próprios do app (mesmo se o ativo cair
    /// ou for um convite, quando existem máquinas próprias cadastradas).
    pub(super) fn status_page_peer(&mut self) -> Option<String> {
        let id = match self.status_feed.peers.page.clone() {
            Some(id) => id,
            None if self.active_invite() && !self.status_is_preview() => {
                let first = self.status_own_servers().into_iter().next()?.id;
                self.device.status.change_machine(&mut self.status_feed.peers.page, Some(first.clone()));
                self.status_peer_page_sync(&first);
                return Some(first);
            }
            None => return None,
        };
        let keeps = if self.status_is_preview() {
            pulse::page_keeps(self.status_snapshot(), &id, self.server_down())
        } else {
            self.status_own_servers().iter().any(|s| !s.this && s.id == id)
        };
        if !keeps {
            let fallback = (!self.status_is_preview() && self.active_invite())
                .then(|| self.status_own_servers().into_iter().next().map(|s| s.id))
                .flatten();
            self.device.status.change_machine(&mut self.status_feed.peers.page, fallback.clone());
            match &fallback {
                Some(next) => self.status_peer_page_sync(next),
                None => if let Some(local) = self.status_feed.snapshot.as_deref() { self.device.status.show_snapshot(local); }
            }
            return fallback;
        }
        Some(id)
    }

    /// A página com o retrato completo de outra máquina: os mesmos blocos, o carregando ou a falha com o nome dela.
    fn status_peer_page_sync(&mut self, id: &str) {
        let label = self.status_peer_label(id);
        let up = self.status_peer_up(id);
        let error = self.status_feed.peers.error(id).filter(|_| up).cloned();
        let reading = if up { self.status_feed.peers.reading(id, std::time::Instant::now(), true) } else { (pulse::Reach::Unreachable, None) };
        let snapshot = reading.1.cloned();
        let reach = reading.0;
        let page = &mut self.device.status;
        match (reach, snapshot) {
            (_, Some(snapshot)) => {
                page.show_snapshot(&snapshot);
            }
            (reach @ (pulse::Reach::Failed | pulse::Reach::Unreachable), _) => {
                let key = if reach == pulse::Reach::Failed { "status_peer_failed" } else { "status_peer_down_page" };
                page.view.set(Err(model::fill(tr(key), &[("machine", &label)])));
                page.detail = error.map(|e| format!("GET /api/status · {} · {}",
                    e.status.map_or_else(|| "—".to_owned(), |code| code.to_string()), e.detail));
            }
            _ => { page.view.reset(); page.view.loading = true; page.detail = None; }
        }
    }

    /// Troca a máquina da página; a outra é pedida já, completa. `retry`: o tentar de novo, que volta ao carregando.
    fn status_page_pick(&mut self, id: Option<String>, retry: bool, cx: &mut Context<Self>) {
        if self.status_feed.peers.page != id {
            self.device.status.change_machine(&mut self.status_feed.peers.page, id.clone());
            self.settings_ui.scroll.set_offset(point(px(0.), px(0.)));
            if let Some(i) = self.health_rail().iter().position(|m| if m.this { id.is_none() } else { Some(&m.id) == id.as_ref() }) {
                self.device.status.rail_scroll.scroll_to_item(i);
            }
        }
        if let Some(id) = &id { self.status_peer_now(id, retry); }
        self.status_page_sync(cx);
        cx.notify();
    }

    pub(super) fn status_retry(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.status_page_peer().filter(|_| self.settings == Some(Page::Status)) {
            return self.status_page_pick(Some(id), true, cx);
        }
        self.status_feed_reset();
        self.status_page_sync(cx);
        cx.notify();
    }

    /// Clique num ponto de atenção: rola até o bloco e o contorna por um instante.
    fn status_jump(&mut self, target: AttentionTarget, cx: &mut Context<Self>) {
        self.device.status.show_target(target);
        self.jump_to(target_key(target));
        self.device.status.flash = Some(target);
        self.device.status.flash_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1200)).await;
            let _ = this.update(cx, |this, cx| { this.device.status.flash = None; cx.notify(); });
        }));
        cx.notify();
    }

    pub(super) fn receive_status(&mut self, generation: u64, feed: Feed, cx: &mut Context<Self>) {
        // A leitura do servidor parado é do painel de queda e vale sem a conexão do retrato.
        let feed = match feed {
            Feed::Local(generation, reply) => return self.receive_local(generation, reply, cx),
            Feed::Peer(generation, reply) => return self.receive_peer(generation, reply, cx),
            feed => feed,
        };
        if generation != self.status_feed.generation { return; }
        // Na bandeja a conexão fecha sem esperar quem a fecharia; o `ping` de 10 s traz a notícia.
        if self.window_tray.hidden { self.status_feed.stop(); return; }
        let changed = self.status_feed.accept(generation, feed);
        // A queda de outra máquina só a conexão do retrato confirma: o ícone a vê com as configurações fechadas.
        let down = self.status_down_sync();
        if !changed && !down { return; }
        self.status_rail_refresh();
        // A lista desta pode ter ganhado ou perdido a outra máquina de pé que o relógio pede.
        self.status_peers_ensure();
        let page = self.settings == Some(Page::Status);
        // A outra máquina na página se atualiza pela resposta dela; aqui só quando saiu da lista ou deixou de estar de pé,
        // para mostrar a falha sem pedir nada.
        if page && self.status_page_peer().is_none_or(|id| !self.status_peer_up(&id)) { self.status_page_sync(cx); }
        // Fora da página, só o ícone (valor arredondado, selo e brilho), o popover aberto e o widget da Central pedem desenho.
        let central_machine = self.new_chat_screen() && self.central_enabled() && appearance::get().central_widgets.machine;
        self.status_redraw(page || down || self.health_open || central_machine, cx);
    }

    /// O ponto na linha "Status" da navegação: só o estado do servidor selecionado. Vermelho quando ele não responde,
    /// âmbar subindo, nada de pé; nesta máquina quem diz é a leitura do serviço.
    pub(super) fn status_nav_dot(&mut self) -> Option<(Hsla, String)> {
        self.status_down_sync();
        self.device.status.down.as_ref()?;
        self.local_dot().unwrap_or_else(|| Some((theme::danger(), tr("status_nav_down"))))
    }
}

/// `HANGAR_NATIVE_PREVIEW=status-page` e `=health-popover`: o servidor conta como de pé e a conexão não abre, só o
/// retrato da fixture fica na tela.
#[cfg(debug_assertions)]
pub(super) static PREVIEW_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(debug_assertions)]
impl Hangar {
    /// `HANGAR_NATIVE_PREVIEW=status-page|health-popover|health-popover-down` (build de debug): a página e o popover com o
    /// retrato completo da fixture. O caído vale com o servidor da conexão fora do ar (endereço que não responde).
    pub(in crate::app) fn status_preview(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot: StatusSnapshot =
            serde_json::from_str(include_str!("../../../../crates/hangar-api/tests/fixtures/status.json")).expect("fixture");
        // `status-page@sessions`: rola até o bloco de um ponto de atenção, para fotografar a parte de baixo.
        let (name, jump) = name.split_once('@').map_or((name, None), |(name, key)| (name, Some(key)));
        let down = name == "health-popover-down";
        PREVIEW_UP.store(!down, std::sync::atomic::Ordering::Relaxed);
        if !down { self.status_feed.stop(); }
        self.status_preview_peers(&snapshot);
        (self.status_feed.snapshot, self.status_feed.live) = (Some(Box::new(snapshot)), !down);
        self.status_rail_refresh();
        // `health-popover@<id>` e `status-page@peer:<id>`: abre já na outra máquina.
        let peer = match (name, jump) {
            ("status-page", Some(key)) => key.strip_prefix("peer:"),
            ("health-popover", key) => key,
            _ => None,
        }.map(str::to_owned);
        if name == "status-page" {
            self.open_settings(Page::Status, window, cx);
            if peer.is_some() { self.status_page_pick(peer, false, cx); }
            let target = match jump {
                Some("machines") => Some(AttentionTarget::Machines),
                Some("sessions") => Some(AttentionTarget::Sessions),
                Some("host") => Some(AttentionTarget::Host),
                Some("memory") => Some(AttentionTarget::Server),
                _ => None,
            };
            if let Some(target) = target { self.status_jump(target, cx); }
        } else {
            self.close_popups();
            self.health_open = true;
            self.status_feed.peers.selected = peer;
        }
        cx.notify();
    }

    /// As outras máquinas de pé da fixture com retratos de amostra, cada uma de um jeito: a primeira com a memória a
    /// 94 % e um problema sério, as outras normais. A fora do ar segue apagada; nada é pedido de verdade.
    fn status_preview_peers(&mut self, base: &StatusSnapshot) {
        use hangar_api::status::{Attention, Severity};
        let ids: Vec<String> = pulse::peer_ids(base).map(|m| m.id.clone()).collect();
        for (i, id) in ids.iter().enumerate() {
            let mut snapshot = base.clone();
            snapshot.machines = None;
            let hot = i == 0;
            if let Some(host) = snapshot.host.as_mut() {
                let free = if hot { 0.06 } else { 0.55 };
                (host.mem_available, host.cpu_pct) = ((host.mem_total as f64 * free) as u64, Some(if hot { 61. } else { 12. }));
                // O resto do PC fecha a conta da memória usada, para o anel mostrar o mesmo número.
                if let Some(pc) = snapshot.pc.as_mut() {
                    let used = host.mem_total.saturating_sub(host.mem_available);
                    pc.rest.rss_bytes = used.saturating_sub(pc.hangar.rss_bytes + pc.agents.rss_bytes);
                    pc.rest.cpu_pct = Some(if hot { 40. } else { 6. });
                }
            }
            snapshot.attention = if hot {
                vec![Attention { severity: Severity::Bad, code: "host_memory_full".to_owned(), target: AttentionTarget::Host,
                    args: vec!["94".to_owned(), "chrome".to_owned(), "4294967296".to_owned()] }]
            } else { Vec::new() };
            self.status_feed.peers.preview_fill(id, snapshot);
        }
    }
}

/// Geração nova da conexão do retrato ou da leitura local. Um contador só, que nunca volta: a troca de servidor recria
/// a página, e um número que recomeçasse do zero deixaria passar evento da conexão anterior.
fn next_generation() -> u64 {
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// A linha marcada de cada bloco: o pulo da lista de atenção e a busca das Configurações rolam até ela.
fn target_key(target: AttentionTarget) -> &'static str {
    match target {
        AttentionTarget::Server => "status_memory",
        AttentionTarget::Exits => "status_days_title",
        AttentionTarget::Machines => "status_machines_title",
        AttentionTarget::Sessions => "status_sessions_title",
        AttentionTarget::Slow => "status_slow_title",
        AttentionTarget::Host => "status_host_title",
        AttentionTarget::Outside => "status_outside_title",
    }
}

/// A frase da falha e o detalhe técnico que vai para a área de transferência.
fn failure_text(server: &str, error: &Failure) -> (String, String) {
    let text = match error.status {
        Some(code) => tr("status_error_http").replace("{server}", server).replace("{code}", &code.to_string()),
        None if error.detail == "invalid_response" => tr("status_error_invalid").replace("{server}", server),
        None => tr("status_error_network").replace("{server}", server),
    };
    let code = error.status.map_or_else(|| "—".to_owned(), |code| code.to_string());
    (text, format!("GET /api/status/events · {code} · {}", error.detail))
}

/// Lê os eventos até a conexão cair e reabre com espera crescente; recusa que não muda sozinha encerra.
async fn stream<F>(api: Api, generation: u64, full: bool, done: F)
where F: Fn(DeviceReply) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync + 'static {
    use eventsource_stream::Eventsource;
    use futures::StreamExt;
    let mut delay = 1u64;
    loop {
        api::route::ensure(&api).await;
        // Leve: sem o histórico das faixas nem as séries das partes; servidor antigo ignora o parâmetro.
        let query: &[(&str, &str)] = if full { &[] } else { &[("light", "1")] };
        match api.server_events_query(&["status", "events"], query).await {
            Ok(response) => {
                // O servidor manda `ping` a cada 10 s: sem bytes por 25 s, a conexão está morta.
                let bytes = futures::stream::unfold(Box::pin(response.bytes_stream()), |mut stream| async move {
                    match tokio::time::timeout(Duration::from_secs(25), stream.next()).await {
                        Ok(Some(chunk)) => Some((chunk, stream)),
                        _ => None,
                    }
                });
                let mut events = Box::pin(bytes.eventsource());
                while let Some(Ok(item)) = events.next().await {
                    let feed = match item.event.as_str() {
                        "status" => match serde_json::from_str::<StatusSnapshot>(&item.data) {
                            Ok(snapshot) => Feed::Snapshot(Box::new(snapshot)),
                            Err(_) => Feed::Failed(Failure::local("invalid_response")),
                        },
                        "ping" => Feed::Ping,
                        _ => continue,
                    };
                    // A espera curta volta só com um evento válido: um 200 que fecha na hora reconectaria a cada segundo.
                    if !matches!(feed, Feed::Failed(_)) { delay = 1; }
                    done(DeviceReply::Status(generation, feed)).await;
                }
                api::route::forget(&api);
                done(DeviceReply::Status(generation, Feed::Lost)).await;
            }
            Err(error) => {
                let lasting = matches!(error.status, Some(code) if (400..500).contains(&code) && code != 408 && code != 429);
                done(DeviceReply::Status(generation, Feed::Failed(error))).await;
                if lasting { return; }
            }
        }
        tokio::time::sleep(Duration::from_secs(delay)).await;
        delay = (delay * 2).min(30);
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn snapshot() -> Box<StatusSnapshot> {
        Box::new(serde_json::from_str(include_str!("../../../../crates/hangar-api/tests/fixtures/status.json")).expect("fixture"))
    }

    fn http(code: u16) -> Failure { Failure { status: Some(code), ..Failure::local("http") } }

    #[test]
    fn status_alerts_open_the_tab_or_detail_containing_the_target() {
        use AttentionTarget::*;
        let mut page = StatusPage::default();
        page.filter = model::Filter::Headless;
        page.show_target(Sessions);
        assert_eq!((page.tab, page.filter), (StatusTab::Sessions, model::Filter::All));
        page.show_target(Machines);
        assert_eq!(page.detail_page, Some(StatusDetail::Machines));
        assert_eq!(page.tab, StatusTab::Sessions);
        page.show_target(Server);
        assert_eq!(page.detail_page, Some(StatusDetail::Memory));
        for target in [Exits, Host, Outside, Slow] {
            page.tab = StatusTab::Overview;
            page.detail_page = Some(StatusDetail::Alerts);
            page.show_target(target);
            assert_eq!((page.tab, page.detail_page), (StatusTab::Diagnostics, None));
        }
    }

    #[test]
    fn changing_status_machine_discards_the_previous_reading_and_filter() {
        let mut page = StatusPage::default();
        page.show_snapshot(&snapshot());
        page.filter = model::Filter::Terminal;
        let mut machine = Some("casa".to_owned());
        page.rail_scroll.set_offset(point(px(0.), px(-360.)));
        page.change_machine(&mut machine, Some("casa".to_owned()));
        assert_eq!(page.rail_scroll.offset().y, px(-360.));
        assert!(page.view.value.is_some());
        assert_eq!(page.filter, model::Filter::Terminal);
        page.change_machine(&mut machine, None);
        assert_eq!(page.rail_scroll.offset().y, px(0.));
        assert!(page.view.value.is_none() && machine.is_none());
        assert_eq!(page.filter, model::Filter::All);
    }

    #[test]
    fn the_feed_stays_on_with_the_page_closed_and_off_for_invite_tray_or_no_server() {
        assert!(feed_wanted(true, false, false));
        assert!(!feed_wanted(true, true, false), "convite: a rota responde 403");
        assert!(!feed_wanted(true, false, true), "janela na bandeja");
        assert!(!feed_wanted(false, false, false), "sem servidor");
    }

    #[test]
    fn the_page_opening_or_closing_swaps_between_full_and_light() {
        assert_eq!(feed_action(true, None, false), FeedAction::Open);
        assert_eq!(feed_action(true, Some(false), false), FeedAction::Keep, "página fechada, conexão leve");
        assert_eq!(feed_action(true, Some(false), true), FeedAction::Open, "página abriu: reabre completa");
        assert_eq!(feed_action(true, Some(true), false), FeedAction::Open, "página fechou: reabre leve");
        assert_eq!(feed_action(true, Some(true), true), FeedAction::Keep);
        assert_eq!(feed_action(false, Some(true), true), FeedAction::Stop, "bandeja ou convite");
        assert_eq!(feed_action(false, None, false), FeedAction::Keep);
    }

    #[test]
    fn a_new_connection_discards_events_of_the_previous_one() {
        let mut feed = StatusFeed::default();
        let old = feed.begin();
        let new = feed.begin();
        assert_ne!(old, new);
        assert!(!feed.accept(old, Feed::Snapshot(snapshot())));
        assert!(feed.snapshot.is_none());
        assert!(feed.accept(new, Feed::Snapshot(snapshot())));
        assert!(feed.snapshot.is_some() && feed.live);
    }

    #[test]
    fn stopping_keeps_the_last_snapshot_but_not_the_live_mark() {
        let mut feed = StatusFeed::default();
        let generation = feed.begin();
        feed.accept(generation, Feed::Snapshot(snapshot()));
        feed.stop();
        assert!(feed.snapshot.is_some());
        assert!(!feed.live && !feed.failed);
        assert!(!feed.accept(generation, Feed::Ping), "a conexão fechada não muda mais nada");
    }

    #[test]
    fn cached_status_warns_only_after_manual_refresh_failure() {
        let mut feed = StatusFeed::default();
        let first = feed.begin();
        feed.accept(first, Feed::Snapshot(snapshot()));
        feed.accept(first, Feed::Failed(http(404)));
        assert!(!feed.refresh_failed());
        assert!(!feed.live && feed.snapshot.is_some() && feed.error.is_some());
        let request = feed.begin_refresh();
        assert!(!feed.refresh_failed());
        feed.accept(request, Feed::Lost);
        assert!(feed.refresh_failed());
        feed.accept(request, Feed::Ping);
        assert!(feed.refresh_failed() && !feed.live);
        feed.accept(request, Feed::Snapshot(snapshot()));
        assert!(!feed.refresh_failed() && feed.live);
        feed.accept(request, Feed::Lost);
        assert!(!feed.refresh_failed() && !feed.live);
    }

    #[test]
    fn lost_before_the_first_snapshot_is_an_error_and_after_it_only_a_drop() {
        let mut feed = StatusFeed::default();
        let generation = feed.begin();
        assert!(feed.accept(generation, Feed::Lost));
        assert_eq!(feed.error.as_ref().map(|e| e.detail.as_str()), Some("stream_lost"));
        assert!(feed.failed);

        let mut feed = StatusFeed::default();
        let generation = feed.begin();
        feed.accept(generation, Feed::Snapshot(snapshot()));
        assert!(feed.accept(generation, Feed::Lost));
        assert!(feed.error.is_none() && feed.snapshot.is_some());
        assert!(feed.failed && !feed.live);
    }

    #[test]
    fn only_a_network_failure_says_the_server_is_unreachable() {
        let cases = [(Failure::local("network_error"), true), (http(502), true), (http(504), true), (http(404), false),
            (http(403), false), (Failure::local("invalid_response"), false)];
        for (error, unreachable) in cases {
            let detail = format!("{:?}", error.status);
            let mut feed = StatusFeed::default();
            let generation = feed.begin();
            feed.accept(generation, Feed::Failed(error));
            assert_eq!(feed.failed, unreachable, "{detail}");
        }
    }

    #[test]
    fn the_light_full_swap_keeps_the_failure_and_the_tray_clears_it() {
        let mut feed = StatusFeed::default();
        let generation = feed.begin();
        feed.accept(generation, Feed::Failed(Failure::local("network_error")));
        // A página abriu ou fechou: conexão nova, a queda continua valendo até ela responder.
        let swapped = feed.begin();
        assert!(feed.failed, "a troca leve↔completo não apaga a queda");
        assert!(feed.accept(swapped, Feed::Snapshot(snapshot())));
        assert!(!feed.failed, "o retrato da conexão nova desfaz a queda");
        feed.accept(swapped, Feed::Lost);
        feed.stop();
        assert!(!feed.failed, "bandeja: zera");
        feed.begin();
        assert!(!feed.failed);
    }

    #[test]
    fn a_ping_redraws_only_when_it_undoes_a_drop() {
        let mut feed = StatusFeed::default();
        let generation = feed.begin();
        assert!(!feed.accept(generation, Feed::Ping));
        feed.accept(generation, Feed::Lost);
        assert!(feed.accept(generation, Feed::Ping));
        assert!(!feed.failed);
    }

    #[test]
    fn rings_fill_from_zero_then_go_from_the_last_value() {
        let mut rings = Rings::default();
        rings.aim(vec![0.5, 0.25]);
        assert_eq!((rings.from.as_slice(), rings.to.as_slice(), rings.epoch), (&[0., 0.][..], &[0.5, 0.25][..], 1));
        rings.aim(vec![0.5, 0.25]);
        assert_eq!(rings.epoch, 1, "o mesmo valor não anima de novo");
        rings.aim(vec![0.75, 0.]);
        assert_eq!((rings.from.as_slice(), rings.to.as_slice(), rings.epoch), (&[0.5, 0.25][..], &[0.75, 0.][..], 2));
    }

    #[test]
    fn a_remote_server_down_is_known_with_the_page_closed() {
        // A conexão do retrato é a do feed, aberta com ou sem a página: a falha de rede dela confirma a queda.
        let mut feed = StatusFeed::default();
        let generation = feed.begin();
        feed.accept(generation, Feed::Failed(Failure::local("network_error")));
        assert!(down::is_down(false, true, false, Some(feed.failed)));
        // Resposta do servidor (404 da rota) não é queda, mesmo com a lista caída.
        feed.accept(generation, Feed::Failed(http(404)));
        assert!(!down::is_down(false, true, false, Some(feed.failed)));
        // Sem a conexão (bandeja, convite), de outra máquina não se sabe.
        assert_eq!(StatusFeed::default().reach(), None);
    }
}
