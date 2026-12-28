//! Tela inicial Central (Beta): layout HUD modular com logo Túnel 3D do Hangar e widgets nativos configuráveis.
//! Só entra quando ligada em Configurações › Beta (`appearance::get().central_beta`); desligada, a tela inicial
//! continua sendo a de sempre.
mod bento;
mod blocks;
mod clock;
mod map_card;
mod shortcuts;
mod sparkline;
mod composer_glow;
mod tunnel_logo;

use super::accounts::{CentralAccountQuota, CentralQuotasState};
use super::costs::{
    Report, chart as cost_chart, dec, money2, project_label, source_color, source_name, tok, web,
    web_with,
};
use super::device::Remote;
use super::scheduled::CentralScheduledState;
use super::status::CentralMachineState;
use super::*;
use crate::api::dto::WorkReviewState;
use crate::appearance::CentralWidgets;
use blocks::hud_button;
use chrono::{Duration as ChronoDuration, Local, NaiveDate};
use gpui_kit::component::switch::Switch;
use hangar_api::central::{
    CentralConfigPatch, CentralProfile, CentralProfileRename, CentralShortcut, CentralWidgetsResponse,
    K8sContextOption, WidgetSnapshot, WidgetSpan, WidgetStatus, WidgetTone,
};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use tunnel_logo::TunnelLook;

/// Peças da Central usadas fora dela: nas animações de novidade (`src/news/central_*.rs`) e no que `panes.rs` pinta por fora da área.
pub(crate) mod parts {
    pub(crate) use super::blocks::{hud_button, render_blocks};
    pub(crate) use super::composer_glow::{ComposerGlow, GlowLook};
    pub(crate) use super::hud_card;
    pub(crate) use super::sparkline::sparkline;
    pub(crate) use super::tunnel_logo::{TunnelLogo, TunnelLook};
}

/// Tempo de cache do resumo de 7 dias na Central antes de reler do servidor.
const USAGE_TTL: Duration = Duration::from_secs(60);
/// Intervalo mínimo entre revalidações automáticas dos widgets remotos com a Central aberta.
const REMOTE_MIN_REFRESH: Duration = Duration::from_secs(45);

const DEFAULT_WIDGET_ORDER: [&str; 15] = [
    "quotas",
    "machine",
    "attention-inbox",
    "usage",
    "usage-breakdown",
    "memory-map",
    "git-worktrees",
    "docker-ports",
    "ci-pipelines",
    "github-trending",
    "github-activity",
    "gitlab-activity",
    "kubernetes",
    "fleet",
    "scheduled",
];

#[derive(Clone)]
pub(super) struct CentralCardDrag {
    id: String,
    title: String,
}

struct CentralCardDragGhost {
    title: String,
}

impl Render for CentralCardDragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(theme::boxed())
            .border_1()
            .border_color(theme::accent())
            .shadow_md()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(chrome::small_icon(IconName::GripVertical, 12., theme::accent()))
            .child(
                div()
                    .font_family(theme::MONO)
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(self.title.to_uppercase()),
            )
    }
}

/// Versão mínima da API do servidor que suporta grade Bento 2D e perfis salvos.
const CENTRAL_BENTO_MIN_API: u32 = 38;
/// Versão mínima da API do servidor que traz os coletores `git-worktrees`, `docker-ports` e `ci-pipelines`.
const CENTRAL_PACK_MIN_API: u32 = 39;
/// Versão mínima da API do servidor que guarda atalhos fixos por perfil (`add_shortcut`/`remove_shortcut`).
const CENTRAL_SHORTCUTS_MIN_API: u32 = 41;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AttentionFilter {
    #[default]
    All,
    Questions,
    Reviews,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BreakdownTab {
    #[default]
    Projects,
    Agents,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum WorktreesFilter {
    #[default]
    All,
    Pending,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DockerPortsTab {
    #[default]
    Containers,
    Ports,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CiFilter {
    #[default]
    All,
    Failed,
}

#[derive(Clone, Debug)]
struct CentralResizeDrag {
    id: String,
    origin_x: f32,
    origin_y: f32,
    saved_cols: u8,
    start_span: WidgetSpan,
    preview_span: WidgetSpan,
    col_pitch: f32,
    row_pitch: f32,
    max_cols: usize,
}

#[derive(Clone, Debug)]
struct QueuedConfigPut {
    expected_profile_id: Option<String>,
    patch: CentralConfigPatch,
    refreshes: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ProfileFormMode {
    Create,
    Rename(String),
}

#[derive(Clone, Debug, Deserialize)]
struct CentralConfigReply {
    #[serde(default)]
    k8s_selected: Vec<String>,
    #[serde(default)]
    trending_since: String,
    #[serde(default)]
    widget_order: Vec<String>,
    #[serde(default)]
    hidden_widgets: Vec<String>,
    #[serde(default)]
    widget_spans: BTreeMap<String, WidgetSpan>,
    #[serde(default)]
    grid_columns: u8,
    #[serde(default)]
    active_profile_id: String,
    #[serde(default)]
    profiles: Vec<CentralProfile>,
    #[serde(default)]
    native_visibility_migrated: bool,
}

impl From<&CentralWidgetsResponse> for CentralConfigReply {
    fn from(resp: &CentralWidgetsResponse) -> Self {
        Self {
            k8s_selected: resp.k8s_selected.clone(),
            trending_since: resp.trending_since.clone(),
            widget_order: resp.widget_order.clone(),
            hidden_widgets: resp.hidden_widgets.clone(),
            widget_spans: resp.widget_spans.clone(),
            grid_columns: resp.grid_columns,
            active_profile_id: resp.active_profile_id.clone(),
            profiles: resp.profiles.clone(),
            native_visibility_migrated: resp.native_visibility_migrated,
        }
    }
}

#[derive(Default)]
pub(super) struct Central {
    /// A rolagem da tela: diz se um cartão está à vista.
    pub(super) scroll: ScrollHandle,
    catalog_open: bool,
    /// O campo de conversa já ganhou o foco nesta visita à Central.
    composer_focused: bool,
    /// O estado do túnel que o logo do campo de conversa repete.
    composer_look: Option<TunnelLook>,
    usage_connection: Option<u64>,
    usage_report: Remote<WeekUsage>,
    usage_warming: Option<(u64, u64)>,
    usage_tries: u32,
    usage_refreshed_at: Option<Instant>,
    accounts_loaded_conn: Option<u64>,
    scheduled_loaded_conn: Option<u64>,
    remote_widgets: Remote<CentralWidgetsResponse>,
    remote_last_ok: Option<CentralWidgetsResponse>,
    confirmed_config: Option<CentralConfigReply>,
    snapshot_cfg_gen: HashMap<String, u64>,
    snapshot_filter_key: HashMap<String, String>,
    remote_manual_error: bool,
    remote_manual_refresh_failed: HashSet<String>,
    remote_ids_sig: String,
    remote_refreshed_at: Option<Instant>,
    remote_refresh_seq: HashMap<String, u64>,
    remote_refresh_counter: u64,
    remote_timer_seq: u64,
    remote_timer_armed: bool,
    remote_config_seq: u64,
    remote_trending_cfg_seq: u64,
    remote_k8s_cfg_seq: u64,
    config_put_in_flight: bool,
    config_reconcile_needed: bool,
    pending_profile_reload: bool,
    pending_config_queue: VecDeque<QueuedConfigPut>,
    local_k8s_selected: Option<Vec<String>>,
    local_trending_since: Option<String>,
    local_widget_order: Option<Vec<String>>,
    local_hidden_widgets: Option<Vec<String>>,
    local_widget_spans: Option<BTreeMap<String, WidgetSpan>>,
    local_grid_columns: Option<u8>,
    local_active_profile_id: Option<String>,
    local_native_visibility_migrated: Option<bool>,
    /// Atalhos fixos do perfil ativo enquanto a gravação não volta do servidor.
    local_shortcuts: Option<Vec<CentralShortcut>>,
    dragged_id: Option<String>,
    drag_over_id: Option<String>,
    resize_drag: Option<CentralResizeDrag>,
    profile_form_mode: Option<ProfileFormMode>,
    profile_input: Option<(Entity<InputState>, Subscription)>,
    profile_action_error: Option<String>,
    attention_filter: AttentionFilter,
    breakdown_tab: BreakdownTab,
    worktrees_filter: WorktreesFilter,
    docker_ports_tab: DockerPortsTab,
    ci_filter: CiFilter,
    copied_port_row: Option<(u64, String)>,
    copied_port_seq: u64,
}

#[derive(Clone, Debug)]
struct BreakdownRow {
    key: String,
    label: String,
    tokens: f64,
    cost: f64,
}

struct WeekUsage {
    tokens: f64,
    cost: f64,
    sessions: f64,
    rate: Option<f64>,
    series: Vec<f64>,
    by_project: Vec<BreakdownRow>,
    by_source: Vec<BreakdownRow>,
    prev_tokens: Option<f64>,
    prev_cost: Option<f64>,
    /// Servidor anterior à API 39 manda o resumo sem `by_project`: o detalhamento não tem dado, não está vazio.
    breakdown: bool,
}

impl WeekUsage {
    fn parse(value: Value) -> Result<Self, String> {
        if !value.get("totals").is_some_and(Value::is_object) {
            return Err(tr("invalid_response"));
        }
        let breakdown = value.get("by_project").is_some();
        if value.pointer("/applied/period").and_then(Value::as_str) != Some("7d") {
            return Err(web("home_usage_period_unsupported"));
        }
        let report: Report = serde_json::from_value(value).map_err(|_| tr("invalid_response"))?;
        let mut by_day: BTreeMap<NaiveDate, f64> = BTreeMap::new();
        for bucket in report.by_day {
            if let Ok(day) = NaiveDate::parse_from_str(&bucket.key, "%Y-%m-%d") {
                *by_day.entry(day).or_default() += bucket.raw();
            }
        }
        // Preenche os últimos 7 dias contínuos para o sparkline não pular dias sem uso.
        let today = Local::now().date_naive();
        let series: Vec<f64> = (0..7)
            .rev()
            .map(|offset| {
                let day = today - ChronoDuration::days(offset);
                by_day.get(&day).copied().unwrap_or(0.)
            })
            .collect();
        let mut by_project: Vec<BreakdownRow> = report
            .by_project
            .into_iter()
            .filter(|b| b.raw() > 0. || b.cost > 0.)
            .map(|b| {
                let tokens = b.raw();
                let label = project_label(b.label.as_deref().unwrap_or(&b.key));
                BreakdownRow {
                    label,
                    key: b.key,
                    tokens,
                    cost: b.cost,
                }
            })
            .collect();
        by_project.sort_by(|a, b| {
            b.cost
                .total_cmp(&a.cost)
                .then_with(|| b.tokens.total_cmp(&a.tokens))
                .then_with(|| a.label.cmp(&b.label))
        });
        let mut by_source: Vec<BreakdownRow> = report
            .by_source
            .into_iter()
            .filter(|b| b.raw() > 0. || b.cost > 0.)
            .map(|b| {
                let tokens = b.raw();
                let label = source_name(&b.key);
                BreakdownRow {
                    label,
                    key: b.key,
                    tokens,
                    cost: b.cost,
                }
            })
            .collect();
        by_source.sort_by(|a, b| {
            b.cost
                .total_cmp(&a.cost)
                .then_with(|| b.tokens.total_cmp(&a.tokens))
                .then_with(|| a.label.cmp(&b.label))
        });
        let prev_tokens = report.anterior.as_ref().map(|a| a.raw()).filter(|&v| v > 0.);
        let prev_cost = report.anterior.as_ref().map(|a| a.cost).filter(|&v| v > 0.);
        Ok(Self {
            tokens: report.totals.raw(),
            cost: report.totals.cost,
            sessions: report.totals.sessions,
            rate: report.usd_brl,
            series,
            by_project,
            by_source,
            prev_tokens,
            prev_cost,
            breakdown,
        })
    }
}

/// Resumo ao vivo da frota (máquinas + sessões) calculado da memória sem chamada de rede.
struct FleetMachine {
    name: String,
    online: bool,
    working: usize,
    waiting: usize,
    idle: usize,
}

impl Hangar {
    /// A Central (Beta) só fica ativa quando ligada em Beta e fora de conexões de convite (onde rotas de dono dão 403).
    pub(super) fn central_enabled(&self) -> bool {
        appearance::get().central_beta && !self.active_invite()
    }

    /// Volta para a Central de qualquer tela (fecha páginas sobrepostas pelos métodos próprios e desmarca a sessão).
    pub(super) fn open_central(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.central_enabled() || self.create_blocked(window, cx) {
            return;
        }
        if self.settings.is_some() && !self.settings_live() {
            self.close_settings(window, cx);
        }
        if self.costs.view.is_some() { self.close_costs(window, cx); }
        if self.worktrees.view.is_some() { self.close_worktrees(window, cx); }
        if self.reviews.view.is_some() { self.close_reviews(window, cx); }
        self.close_night(window, cx);
        self.close_memory_map(window, cx);
        if self.mission.open { self.close_mission(window, cx); }
        self.go_home(window, cx);
    }

    /// Fora da Central: a próxima visita volta com o foco no campo de conversa.
    pub(super) fn central_left(&mut self) {
        self.central.composer_focused = false;
    }

    /// O logo do túnel no começo do campo de conversa da Central, no mesmo estado do logo grande.
    pub(super) fn central_composer_logo(&self) -> Option<AnyElement> {
        let look = self.central.composer_look?;
        Some(div().mt(px(-1.)).child(self.tunnel_slot("central-composer-logo", 26., 26., look)).into_any_element())
    }

    /// Os pontinhos da borda do campo de conversa da Central, que acendem conforme o texto cresce.
    pub(super) fn central_composer_glow(&self, chars: usize, focused: bool) -> Option<AnyElement> {
        let look = self.central.composer_look?;
        let glow = composer_glow::GlowLook { base: look.color, warm: theme::warning(), chars, focused, paused: look.paused };
        Some(self.glow_slot("central-composer-glow", glow))
    }

    fn central_opened(&mut self, cx: &mut Context<Self>) {
        if self.central.usage_connection != Some(self.connection) {
            self.central.usage_connection = Some(self.connection);
            self.central.usage_report.reset();
            self.central.usage_warming = None;
            self.central.usage_refreshed_at = None;
            self.central.remote_widgets.reset();
            self.central.remote_last_ok = None;
            self.central.confirmed_config = None;
            self.central.snapshot_cfg_gen.clear();
            self.central.snapshot_filter_key.clear();
            self.central.remote_manual_error = false;
            self.central.remote_manual_refresh_failed.clear();
            self.central.remote_ids_sig.clear();
            self.central.remote_refreshed_at = None;
            self.central.remote_refresh_seq.clear();
            self.central.remote_refresh_counter = self.central.remote_refresh_counter.wrapping_add(1);
            self.central.remote_timer_seq = self.central.remote_timer_seq.wrapping_add(1);
            self.central.remote_timer_armed = false;
            self.central.remote_config_seq = self.central.remote_config_seq.wrapping_add(1);
            self.central.remote_trending_cfg_seq = self.central.remote_trending_cfg_seq.wrapping_add(1);
            self.central.remote_k8s_cfg_seq = self.central.remote_k8s_cfg_seq.wrapping_add(1);
            self.central.config_put_in_flight = false;
            self.central.config_reconcile_needed = false;
            self.central.pending_profile_reload = false;
            self.central.pending_config_queue.clear();
            self.central.local_k8s_selected = None;
            self.central.local_trending_since = None;
            self.central.local_widget_order = None;
            self.central.local_hidden_widgets = None;
            self.central.local_widget_spans = None;
            self.central.local_grid_columns = None;
            self.central.local_active_profile_id = None;
            self.central.local_native_visibility_migrated = None;
            self.central.dragged_id = None;
            self.central.drag_over_id = None;
            self.central.resize_drag = None;
            self.central.profile_form_mode = None;
            self.central.profile_action_error = None;
        }
        let widgets = appearance::get().central_widgets;
        if self.widget_visible("usage", widgets) || self.widget_visible("usage-breakdown", widgets) {
            let stale = self.central.usage_refreshed_at.is_some_and(|at| at.elapsed() >= USAGE_TTL);
            if self.api.is_some() && (self.central.usage_report.value.is_none() || stale) && !self.central.usage_report.loading {
                self.load_central_usage(cx);
            }
        }
        if self.widget_visible("quotas", widgets) && self.central.accounts_loaded_conn != Some(self.connection) && self.api.is_some() {
            self.central.accounts_loaded_conn = Some(self.connection);
            self.refresh_default_account(cx);
        }
        if self.widget_visible("scheduled", widgets) && self.central.scheduled_loaded_conn != Some(self.connection) && self.api.is_some() {
            self.central.scheduled_loaded_conn = Some(self.connection);
            self.scheduled_opened(cx);
        }
        // O catálogo só lista o mapa depois que o servidor mostra que o conhece, mesmo com o cartão desligado.
        if self.central.catalog_open || self.widget_visible("memory-map", widgets) { self.memory_map_wanted(cx); }
        let wanted_remote = self.current_remote_widget_ids(widgets, cx);
        let sig = wanted_remote.join(",");
        let remote_stale = self.central.remote_refreshed_at.is_some_and(|at| at.elapsed() >= REMOTE_MIN_REFRESH);
        if self.api.is_some() && !self.central.remote_widgets.loading && !self.central.config_put_in_flight {
            if self.central.remote_last_ok.is_none() && self.central.remote_widgets.value.is_none()
                || self.central.remote_ids_sig != sig
                || remote_stale
            {
                self.central.remote_ids_sig = sig;
                self.load_central_remote(wanted_remote, false, false, cx);
            } else if !self.central.remote_timer_armed && self.central.remote_last_ok.is_some() {
                // Restabelece o agendamento periódico se ele foi pausado enquanto outra página ocultava a Central.
                self.schedule_central_remote_refresh(self.connection, REMOTE_MIN_REFRESH, false, cx);
            }
        }
    }

    fn load_central_remote(&mut self, ids: Vec<String>, sync: bool, manual: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.central.remote_widgets.start();
        let start_cfg_seq = self.central.remote_config_seq;
        let start_trending_seq = self.central.remote_trending_cfg_seq;
        let start_k8s_seq = self.central.remote_k8s_cfg_seq;
        let connection = self.connection;
        let ids_param = ids.join(",");
        let task = self.runtime.spawn(async move {
            let mut query: Vec<(&str, &str)> = vec![("ids", ids_param.as_str())];
            if sync {
                query.push(("sync", "1"));
            }
            api.server_read(&["central", "widgets"], &query, 30).await
        });
        cx.spawn(async move |this, cx| {
            let result = match task.await {
                Ok(Ok(value)) => serde_json::from_value::<CentralWidgetsResponse>(value)
                    .map_err(|_| tr("invalid_response")),
                Ok(Err(error)) => Err(Self::failure(&error)),
                Err(_) => Err(tr("invalid_response")),
            };
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.central.remote_widgets.seq != seq { return; }
                this.central.remote_refreshed_at = Some(Instant::now());
                let mut sync_hidden_after_get: Option<Vec<String>> = None;
                let merged = result.map(|mut incoming| {
                    // Captura os filtros efetivamente usados pelo servidor nesta resposta antes de
                    // reaplicar eventuais edições locais mais novas.
                    let server_trending = incoming.trending_since.clone();
                    let server_k8s = serde_json::to_string(&incoming.k8s_selected).unwrap_or_default();
                    let filter_key_for = |id: &str| -> String {
                        match id {
                            "github-trending" => server_trending.clone(),
                            "kubernetes" => server_k8s.clone(),
                            _ => String::new(),
                        }
                    };
                    // Preserva configuração mais nova se algum PUT iniciou ou concluiu enquanto este GET estava em voo.
                    let cfg_changed_during_get =
                        this.central.remote_config_seq != start_cfg_seq || this.central.config_put_in_flight;
                    if cfg_changed_during_get {
                        if let Some(confirmed) = &this.central.confirmed_config {
                            apply_config_reply_to_response(&mut incoming, confirmed);
                        }
                        if let Some(sel) = &this.central.local_k8s_selected {
                            incoming.k8s_selected = sel.clone();
                        }
                        if let Some(since) = &this.central.local_trending_since {
                            incoming.trending_since = since.clone();
                        }
                        if let Some(order) = &this.central.local_widget_order {
                            incoming.widget_order = order.clone();
                        }
                        if let Some(hidden) = &this.central.local_hidden_widgets {
                            incoming.hidden_widgets = hidden.clone();
                        }
                        if let Some(spans) = &this.central.local_widget_spans {
                            incoming.widget_spans = spans.clone();
                        }
                        if let Some(cols) = this.central.local_grid_columns {
                            incoming.grid_columns = cols;
                        }
                        if let Some(active) = &this.central.local_active_profile_id {
                            incoming.active_profile_id = active.clone();
                        }
                    } else {
                        this.central.confirmed_config = Some(CentralConfigReply::from(&incoming));
                        this.clear_central_local_overrides();
                        if incoming.native_visibility_migrated {
                            sync_hidden_after_get = Some(incoming.hidden_widgets.clone());
                        }
                    }
                    // Valida geração de configuração e filtro por widget, evitando regressão por GET atrasado
                    // sem descartar dados válidos quando o filtro mudou (inclusive por outro cliente).
                    let trending_stale_gen = this.central.remote_trending_cfg_seq != start_trending_seq;
                    let k8s_stale_gen = this.central.remote_k8s_cfg_seq != start_k8s_seq;
                    let mut accepted_meta: Vec<(String, u64, String)> = Vec::new();
                    if let Some(prev) = &this.central.remote_last_ok {
                        incoming.widgets.retain_mut(|snap| {
                            let (stale_gen, widget_gen) = match snap.id.as_str() {
                                "github-trending" => (trending_stale_gen, start_trending_seq),
                                "kubernetes" => (k8s_stale_gen, start_k8s_seq),
                                _ => (false, 0),
                            };
                            let widget_filter = filter_key_for(&snap.id);
                            if let Some(prev_snap) = prev.widgets.iter().find(|w| w.id == snap.id) {
                                if stale_gen {
                                    *snap = prev_snap.clone();
                                    return true;
                                }
                                let same_gen = this.central.snapshot_cfg_gen.get(&snap.id).copied() == Some(widget_gen);
                                let same_filter = this
                                    .central
                                    .snapshot_filter_key
                                    .get(&snap.id)
                                    .is_some_and(|k| k == &widget_filter);
                                let prev_ts = prev_snap.fetched_at.unwrap_or(0);
                                let next_ts = snap.fetched_at.unwrap_or(0);
                                if same_gen && same_filter && prev_ts > next_ts && !prev_snap.stale {
                                    *snap = prev_snap.clone();
                                    return true;
                                }
                            } else if stale_gen {
                                return false;
                            }
                            accepted_meta.push((snap.id.clone(), widget_gen, widget_filter));
                            true
                        });
                    } else if trending_stale_gen || k8s_stale_gen {
                        incoming.widgets.retain(|snap| {
                            let keep = !(snap.id == "github-trending" && trending_stale_gen)
                                && !(snap.id == "kubernetes" && k8s_stale_gen);
                            if keep {
                                let widget_gen = match snap.id.as_str() {
                                    "github-trending" => start_trending_seq,
                                    "kubernetes" => start_k8s_seq,
                                    _ => 0,
                                };
                                accepted_meta.push((snap.id.clone(), widget_gen, filter_key_for(&snap.id)));
                            }
                            keep
                        });
                    } else {
                        for snap in &incoming.widgets {
                            let widget_gen = match snap.id.as_str() {
                                "github-trending" => start_trending_seq,
                                "kubernetes" => start_k8s_seq,
                                _ => 0,
                            };
                            accepted_meta.push((snap.id.clone(), widget_gen, filter_key_for(&snap.id)));
                        }
                    }
                    for (id, cfg_gen, filter_key) in accepted_meta {
                        this.central.snapshot_cfg_gen.insert(id.clone(), cfg_gen);
                        this.central.snapshot_filter_key.insert(id, filter_key);
                    }
                    incoming
                });
                if let Some(hidden) = sync_hidden_after_get {
                    this.sync_appearance_widgets_from_hidden(&hidden, cx);
                }
                let (any_stale, min_ttl) = match &merged {
                    Ok(resp) => {
                        // Dado novo depois da falha manual: o aviso dela deixa de valer.
                        if let Some(prev) = &this.central.remote_last_ok {
                            for w in &resp.widgets {
                                let newer = prev
                                    .widgets
                                    .iter()
                                    .find(|p| p.id == w.id)
                                    .is_none_or(|p| w.fetched_at.unwrap_or(0) > p.fetched_at.unwrap_or(0));
                                if newer && w.status == WidgetStatus::Ready && w.refresh_error.is_none() {
                                    this.central.remote_manual_refresh_failed.remove(&w.id);
                                }
                            }
                        }
                        this.central.remote_last_ok = Some(resp.clone());
                        this.central.remote_manual_error = false;
                        let stale = resp.widgets.iter().any(|w| w.stale);
                        let ttl = resp
                            .widgets
                            .iter()
                            .filter(|w| w.ttl_secs > 0)
                            .map(|w| w.ttl_secs)
                            .min()
                            .unwrap_or(180);
                        (stale, ttl)
                    }
                    Err(_) => {
                        crate::log_line(&format!(
                            "central: consulta remota de widgets falhou (manual={manual})"
                        ));
                        this.central.remote_manual_error = manual;
                        (false, 180)
                    }
                };
                // Em falha de revalidação automática após leitura válida, mantém o último retrato em cache.
                if merged.is_err() && !manual && this.central.remote_last_ok.is_some() {
                    this.central.remote_widgets.loading = false;
                } else {
                    this.central.remote_widgets.finish(seq, merged);
                }
                // Revalida só enquanto a Central continuar visível (sem polling em segundo plano fora dela).
                let wait = if any_stale {
                    Duration::from_secs(3)
                } else {
                    Duration::from_secs(min_ttl.max(45))
                };
                this.schedule_central_remote_refresh(connection, wait, any_stale, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn schedule_central_remote_refresh(&mut self, connection: u64, wait: Duration, sync: bool, cx: &mut Context<Self>) {
        self.central.remote_timer_seq = self.central.remote_timer_seq.wrapping_add(1);
        self.central.remote_timer_armed = true;
        let timer_seq = self.central.remote_timer_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.central.remote_timer_seq != timer_seq {
                    return;
                }
                this.central.remote_timer_armed = false;
                let central_visible = this.new_chat_screen()
                    && this.central_enabled()
                    && !this.page_open()
                    && this.reopen.is_none();
                if central_visible && !this.central.remote_widgets.loading && !this.central.config_put_in_flight {
                    let ids = this.current_remote_widget_ids(appearance::get().central_widgets, cx);
                    this.load_central_remote(ids, sync, false, cx);
                }
            });
        })
        .detach();
    }

    fn refresh_central_widget(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        self.central.remote_refresh_counter = self.central.remote_refresh_counter.wrapping_add(1);
        let seq = self.central.remote_refresh_counter;
        let start_gen = match id.as_str() {
            "github-trending" => self.central.remote_trending_cfg_seq,
            "kubernetes" => self.central.remote_k8s_cfg_seq,
            _ => 0,
        };
        let start_filter_key = match id.as_str() {
            "github-trending" => self.current_trending_since(),
            "kubernetes" => serde_json::to_string(&self.current_k8s_selected()).unwrap_or_default(),
            _ => String::new(),
        };
        self.central.remote_refresh_seq.insert(id.clone(), seq);
        cx.notify();
        let connection = self.connection;
        let id_req = id.clone();
        let task = self.runtime.spawn(async move {
            api.server_post(&["central", "widgets", &id_req, "refresh"], 30).await
        });
        cx.spawn(async move |this, cx| {
            let reply = match task.await {
                Ok(Ok(value)) => serde_json::from_value::<WidgetSnapshot>(value).ok(),
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection { return; }
                // Só aplica a resposta se nenhum refresh mais novo ou mudança de filtro ocorreu enquanto estava em voo.
                if this.central.remote_refresh_seq.get(&id) != Some(&seq) {
                    return;
                }
                let current_gen = match id.as_str() {
                    "github-trending" => this.central.remote_trending_cfg_seq,
                    "kubernetes" => this.central.remote_k8s_cfg_seq,
                    _ => 0,
                };
                this.central.remote_refresh_seq.remove(&id);
                if current_gen != start_gen {
                    cx.notify();
                    return;
                }
                if let Some(snap) = reply {
                    this.central.snapshot_cfg_gen.insert(snap.id.clone(), start_gen);
                    this.central.snapshot_filter_key.insert(snap.id.clone(), start_filter_key);
                    if snap.status == WidgetStatus::Error || snap.refresh_error.is_some() {
                        this.central.remote_manual_refresh_failed.insert(snap.id.clone());
                    } else {
                        this.central.remote_manual_refresh_failed.remove(&snap.id);
                    }
                    if let Some(resp) = this.central.remote_last_ok.as_mut() {
                        if let Some(slot) = resp.widgets.iter_mut().find(|w| w.id == snap.id) {
                            *slot = snap.clone();
                        } else {
                            resp.widgets.push(snap.clone());
                        }
                    }
                    if let Some(Ok(resp)) = this.central.remote_widgets.value.as_mut() {
                        if let Some(slot) = resp.widgets.iter_mut().find(|w| w.id == snap.id) {
                            *slot = snap;
                        } else {
                            resp.widgets.push(snap);
                        }
                    }
                } else {
                    // Pedido manual sem resposta legível: o cartão mantém o retrato e diz que a ação falhou.
                    this.central.remote_manual_refresh_failed.insert(id.clone());
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_central_local_overrides(&mut self) {
        self.central.local_k8s_selected = None;
        self.central.local_trending_since = None;
        self.central.local_widget_order = None;
        self.central.local_hidden_widgets = None;
        self.central.local_widget_spans = None;
        self.central.local_grid_columns = None;
        self.central.local_active_profile_id = None;
        self.central.local_native_visibility_migrated = None;
        self.central.local_shortcuts = None;
    }

    pub(super) fn end_central_drag(&mut self, cx: &mut Context<Self>) {
        if self.central.dragged_id.take().is_some() || self.central.drag_over_id.take().is_some() {
            cx.notify();
        }
    }

    fn sync_appearance_widgets_from_hidden(&mut self, hidden: &[String], cx: &mut Context<Self>) {
        let mut next = appearance::get();
        let updated = central_widgets_from_hidden(hidden);
        if next.central_widgets != updated {
            next.central_widgets = updated;
            self.apply_appearance(next, true, cx);
        }
    }

    fn central_bento_supported(&self, cx: &App) -> bool {
        if let Some(api) = cx
            .try_global::<crate::update::Handle>()
            .and_then(|h| h.0.read(cx).active_api())
        {
            return api >= CENTRAL_BENTO_MIN_API;
        }
        self.central
            .confirmed_config
            .as_ref()
            .is_some_and(|c| !c.profiles.is_empty())
            || self
                .central
                .remote_last_ok
                .as_ref()
                .is_some_and(|r| !r.profiles.is_empty())
    }

    /// Quantos ids da ordem o servidor guarda: 64 com a API 39 confirmada, 32 antes ou sem saber.
    fn central_order_limit(&self, cx: &App) -> usize {
        if self.central_v39_supported(cx) { 64 } else { 32 }
    }

    /// Só a API confirmada abaixo de 39 dispensa pedir os três coletores: com a versão desconhecida eles vão no
    /// pedido (servidor antigo ignora id que não conhece) e aparecem quando a resposta os traz.
    fn central_pack_unsupported(&self, cx: &App) -> bool {
        cx.try_global::<crate::update::Handle>()
            .and_then(|h| h.0.read(cx).active_api())
            .is_some_and(|api| api < CENTRAL_PACK_MIN_API)
    }

    fn central_v39_supported(&self, cx: &App) -> bool {
        if let Some(api) = cx
            .try_global::<crate::update::Handle>()
            .and_then(|h| h.0.read(cx).active_api())
        {
            return api >= CENTRAL_PACK_MIN_API;
        }
        self.central.remote_last_ok.as_ref().is_some_and(|r| {
            r.widgets.iter().any(|w| {
                matches!(w.id.as_str(), "git-worktrees" | "docker-ports" | "ci-pipelines")
            })
        })
    }

    fn record_confirmed_config(&mut self, reply: &CentralConfigReply) -> (bool, bool, bool) {
        let prev = self.central.confirmed_config.as_ref();
        let trending_changed = prev.is_some_and(|p| p.trending_since != reply.trending_since);
        let k8s_changed = prev.is_some_and(|p| p.k8s_selected != reply.k8s_selected);
        let profile_changed = prev.is_some_and(|p| p.active_profile_id != reply.active_profile_id);

        if trending_changed {
            self.central.remote_trending_cfg_seq = self.central.remote_trending_cfg_seq.wrapping_add(1);
            self.central.remote_refresh_seq.remove("github-trending");
        }
        if k8s_changed {
            self.central.remote_k8s_cfg_seq = self.central.remote_k8s_cfg_seq.wrapping_add(1);
            self.central.remote_refresh_seq.remove("kubernetes");
        }
        if profile_changed {
            self.central.remote_refresh_seq.clear();
        }

        // Avança `remote_config_seq` na confirmação para invalidar qualquer GET iniciado durante o PUT.
        self.central.remote_config_seq = self.central.remote_config_seq.wrapping_add(1);
        self.central.confirmed_config = Some(reply.clone());
        for resp in self
            .central
            .remote_last_ok
            .iter_mut()
            .chain(self.central.remote_widgets.value.as_mut().and_then(|r| r.as_mut().ok()))
        {
            apply_config_reply_to_response(resp, reply);
        }
        (profile_changed, trending_changed, k8s_changed)
    }

    fn update_central_config(&mut self, patch: CentralConfigPatch, refresh_id: Option<&'static str>, cx: &mut Context<Self>) {
        if self.api.is_none() {
            return;
        }
        let structural = is_structural_profile_patch(&patch);
        // Atalho não se junta a outro pedido: dois acréscimos na fila virariam um só.
        let mergeable = !structural && !is_shortcut_patch(&patch);
        // Atalho com perfil de destino vale mesmo se outro aparelho trocar o ativo no meio: o servidor acha o perfil pelo id.
        let expected_profile_id = if is_profile_switch_or_mutation(&patch) || patch.shortcut_profile.is_some() {
            None
        } else {
            Some(self.current_active_profile_id())
        };
        self.central.profile_action_error = None;
        self.central.remote_config_seq = self.central.remote_config_seq.wrapping_add(1);
        if patch.trending_since.is_some() {
            self.central.remote_trending_cfg_seq = self.central.remote_trending_cfg_seq.wrapping_add(1);
            self.central.remote_refresh_seq.remove("github-trending");
        }
        if patch.k8s_selected.is_some() {
            self.central.remote_k8s_cfg_seq = self.central.remote_k8s_cfg_seq.wrapping_add(1);
            self.central.remote_refresh_seq.remove("kubernetes");
        }
        // Aplica otimisticamente apenas nos campos `local_*`, mantendo `confirmed_config` e `remote_last_ok`
        // com o último estado confirmado pelo servidor para detecção precisa de mudanças.
        if let Some(sel) = &patch.k8s_selected {
            self.central.local_k8s_selected = Some(sel.clone());
        }
        if let Some(since) = &patch.trending_since {
            self.central.local_trending_since = Some(since.clone());
        }
        if let Some(order) = &patch.widget_order {
            self.central.local_widget_order = Some(order.clone());
        }
        if let Some(hidden) = &patch.hidden_widgets {
            self.central.local_hidden_widgets = Some(hidden.clone());
        }
        if let Some(migrated) = patch.native_visibility_migrated {
            self.central.local_native_visibility_migrated = Some(migrated);
        }
        if let Some(spans) = &patch.widget_spans {
            self.central.local_widget_spans = Some(spans.clone());
        }
        if let Some(cols) = patch.grid_columns {
            self.central.local_grid_columns = Some(cols);
        }
        if is_shortcut_patch(&patch) {
            let mut list = self.current_shortcuts();
            if let Some(id) = &patch.remove_shortcut {
                list.retain(|s| &s.id != id);
            }
            if let Some(shortcut) = &patch.add_shortcut {
                list.push(shortcut.clone());
            }
            self.central.local_shortcuts = Some(list);
        }
        if patch.reset_layout == Some(true) {
            self.central.local_widget_order = Some(Vec::new());
            self.central.local_widget_spans = Some(BTreeMap::new());
            self.central.local_grid_columns = Some(0);
        }
        if let Some(target_id) = &patch.active_profile_id
            && let Some(profile) = self.current_profiles().into_iter().find(|p| &p.id == target_id)
        {
            if self.current_trending_since() != profile.trending_since {
                self.central.remote_trending_cfg_seq = self.central.remote_trending_cfg_seq.wrapping_add(1);
            }
            if self.current_k8s_selected() != profile.k8s_selected {
                self.central.remote_k8s_cfg_seq = self.central.remote_k8s_cfg_seq.wrapping_add(1);
            }
            self.central.local_active_profile_id = Some(profile.id.clone());
            self.central.local_k8s_selected = Some(profile.k8s_selected.clone());
            self.central.local_trending_since = Some(profile.trending_since.clone());
            self.central.local_widget_order = Some(profile.widget_order.clone());
            self.central.local_hidden_widgets = Some(profile.hidden_widgets.clone());
            self.central.local_widget_spans = Some(profile.widget_spans.clone());
            self.central.local_grid_columns = Some(profile.grid_columns);
            self.central.local_shortcuts = Some(profile.shortcuts.clone());
        }
        cx.notify();

        let item = QueuedConfigPut {
            expected_profile_id,
            patch,
            refreshes: refresh_id.into_iter().collect(),
        };
        if self.central.config_put_in_flight {
            if mergeable
                && let Some(last) = self.central.pending_config_queue.back_mut()
                && !is_structural_profile_patch(&last.patch)
                && !is_shortcut_patch(&last.patch)
                && last.expected_profile_id == item.expected_profile_id
            {
                merge_field_patch(&mut last.patch, item.patch);
                for id in item.refreshes {
                    if !last.refreshes.contains(&id) {
                        last.refreshes.push(id);
                    }
                }
            } else {
                self.central.pending_config_queue.push_back(item);
            }
            return;
        }

        self.dispatch_central_config_put(item, cx);
    }

    fn dispatch_central_config_put(&mut self, queued: QueuedConfigPut, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        // Garante que uma edição de campo vinculada a um perfil nunca grave em outro perfil ativo.
        if let Some(expected) = &queued.expected_profile_id
            && let Some(confirmed) = &self.central.confirmed_config
            && !confirmed.active_profile_id.is_empty()
            && confirmed.active_profile_id != *expected
        {
            self.central.pending_config_queue.clear();
            self.central.config_reconcile_needed = false;
            self.central.pending_profile_reload = false;
            self.clear_central_local_overrides();
            let ids = self.current_remote_widget_ids(appearance::get().central_widgets, cx);
            self.central.remote_ids_sig = ids.join(",");
            self.load_central_remote(ids, false, false, cx);
            cx.notify();
            return;
        }
        self.central.config_put_in_flight = true;
        let connection = self.connection;
        let was_structural = is_structural_profile_patch(&queued.patch);
        let refreshes = queued.refreshes;
        let body = serde_json::to_value(&queued.patch).ok();
        let task = self.runtime.spawn(async move {
            api.server_send(reqwest::Method::PUT, &["central", "config"], body, 15).await
        });
        cx.spawn(async move |this, cx| {
            let outcome = match task.await {
                Ok(Ok(value)) => Ok(serde_json::from_value::<CentralConfigReply>(value).ok()),
                Ok(Err(error)) => Err(Self::failure(&error)),
                Err(_) => Err(tr("invalid_response")),
            };
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection { return; }
                this.central.config_put_in_flight = false;
                let ok = outcome.is_ok();
                match outcome {
                    Ok(Some(reply)) => {
                        let (profile_changed, trending_changed, k8s_changed) =
                            this.record_confirmed_config(&reply);
                        if profile_changed || trending_changed || k8s_changed {
                            this.central.pending_profile_reload = true;
                        }
                        if reply.native_visibility_migrated && this.central.pending_config_queue.is_empty() {
                            this.sync_appearance_widgets_from_hidden(&reply.hidden_widgets, cx);
                        }
                    }
                    Ok(None) => {
                        this.central.config_reconcile_needed = true;
                    }
                    Err(err) => {
                        this.central.config_reconcile_needed = true;
                        // Toda escrita de configuração da Central vem de ação explícita da pessoa.
                        this.central.profile_action_error = Some(err);
                        if was_structural {
                            // Se a troca/criação/exclusão de perfil falhou, descarta edições dependentes
                            // para nunca gravar ajustes do perfil alvo no perfil anterior.
                            this.central.pending_config_queue.clear();
                        }
                    }
                }
                if let Some(mut next_item) = this.central.pending_config_queue.pop_front() {
                    if ok {
                        for id in refreshes {
                            if !next_item.refreshes.contains(&id) {
                                next_item.refreshes.push(id);
                            }
                        }
                    }
                    this.dispatch_central_config_put(next_item, cx);
                    return;
                }
                this.clear_central_local_overrides();
                let need_reload = this.central.config_reconcile_needed || this.central.pending_profile_reload;
                this.central.config_reconcile_needed = false;
                this.central.pending_profile_reload = false;
                if need_reload {
                    let ids = this.current_remote_widget_ids(appearance::get().central_widgets, cx);
                    this.central.remote_ids_sig = ids.join(",");
                    this.load_central_remote(ids, false, false, cx);
                }
                if ok {
                    for id in refreshes {
                        this.refresh_central_widget(id.to_owned(), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_central_trending_since(&mut self, since: &'static str, cx: &mut Context<Self>) {
        self.update_central_config(
            CentralConfigPatch {
                trending_since: Some(since.to_owned()),
                ..Default::default()
            },
            Some("github-trending"),
            cx,
        );
    }

    fn current_k8s_selected(&self) -> Vec<String> {
        self.central
            .local_k8s_selected
            .clone()
            .or_else(|| self.central.confirmed_config.as_ref().map(|c| c.k8s_selected.clone()))
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.k8s_selected.clone()))
            .unwrap_or_default()
    }

    fn current_trending_since(&self) -> String {
        self.central
            .local_trending_since
            .clone()
            .or_else(|| self.central.confirmed_config.as_ref().map(|c| c.trending_since.clone()))
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.trending_since.clone()))
            .unwrap_or_else(|| "daily".to_owned())
    }

    fn toggle_central_k8s_context(&mut self, ctx_name: String, cx: &mut Context<Self>) {
        let mut selected = self.current_k8s_selected();
        if let Some(pos) = selected.iter().position(|c| c == &ctx_name) {
            selected.remove(pos);
        } else if selected.len() < 4 {
            selected.push(ctx_name);
        } else {
            return;
        }
        self.update_central_config(
            CentralConfigPatch {
                k8s_selected: Some(selected),
                ..Default::default()
            },
            Some("kubernetes"),
            cx,
        );
    }

    fn current_hidden_widgets(&self) -> Vec<String> {
        self.central
            .local_hidden_widgets
            .clone()
            .or_else(|| self.central.confirmed_config.as_ref().map(|c| c.hidden_widgets.clone()))
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.hidden_widgets.clone()))
            .unwrap_or_default()
    }

    fn server_owns_visibility(&self) -> bool {
        if let Some(migrated) = self.central.local_native_visibility_migrated {
            return migrated;
        }
        if let Some(cfg) = &self.central.confirmed_config {
            return cfg.native_visibility_migrated;
        }
        self.central
            .remote_last_ok
            .as_ref()
            .is_some_and(|r| r.native_visibility_migrated)
    }

    fn widget_visible(&self, id: &str, fallback: CentralWidgets) -> bool {
        if self.server_owns_visibility() || id.starts_with("connector:") {
            return !self.current_hidden_widgets().iter().any(|h| h == id);
        }
        native_widget_enabled(fallback, id)
    }

    fn current_remote_widget_ids(&self, fallback: CentralWidgets, cx: &App) -> Vec<String> {
        let mut ids = Vec::with_capacity(8);
        for id in ["github-trending", "github-activity", "gitlab-activity", "kubernetes"] {
            if self.widget_visible(id, fallback) {
                ids.push(id.to_owned());
            }
        }
        if !self.central_pack_unsupported(cx) {
            for id in ["git-worktrees", "docker-ports", "ci-pipelines"] {
                if self.widget_visible(id, fallback) {
                    ids.push(id.to_owned());
                }
            }
        }
        ids.push("connectors".to_owned());
        ids
    }

    fn current_profiles(&self) -> Vec<CentralProfile> {
        let list = self
            .central
            .confirmed_config
            .as_ref()
            .map(|c| c.profiles.clone())
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.profiles.clone()))
            .unwrap_or_default();
        if list.is_empty() {
            vec![CentralProfile {
                id: "default".to_owned(),
                name: tr("central_profile_default"),
                ..Default::default()
            }]
        } else {
            list
        }
    }

    fn current_active_profile_id(&self) -> String {
        let id = self
            .central
            .local_active_profile_id
            .clone()
            .or_else(|| self.central.confirmed_config.as_ref().map(|c| c.active_profile_id.clone()))
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.active_profile_id.clone()))
            .unwrap_or_default();
        if id.is_empty() { "default".to_owned() } else { id }
    }

    fn current_grid_columns(&self) -> u8 {
        self.central
            .local_grid_columns
            .or_else(|| self.central.confirmed_config.as_ref().map(|c| c.grid_columns))
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.grid_columns))
            .unwrap_or(0)
    }

    fn current_widget_spans(&self) -> BTreeMap<String, WidgetSpan> {
        self.central
            .local_widget_spans
            .clone()
            .or_else(|| self.central.confirmed_config.as_ref().map(|c| c.widget_spans.clone()))
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.widget_spans.clone()))
            .unwrap_or_default()
    }

    fn span_for_widget(&self, id: &str) -> WidgetSpan {
        if let Some(drag) = &self.central.resize_drag
            && drag.id == id
        {
            return drag.preview_span;
        }
        self.current_widget_spans()
            .get(id)
            .copied()
            .unwrap_or_else(|| bento::default_span(id))
    }

    fn set_central_widget_span(&mut self, id: &str, span: WidgetSpan, cx: &mut Context<Self>) {
        if !self.central_bento_supported(cx) {
            return;
        }
        let mut spans = self.current_widget_spans();
        spans.insert(id.to_owned(), span);
        self.update_central_config(
            CentralConfigPatch {
                widget_spans: Some(spans),
                ..Default::default()
            },
            None,
            cx,
        );
    }

    fn adjust_central_widget_span(
        &mut self,
        id: &str,
        d_cols: i8,
        d_rows: i8,
        cx: &mut Context<Self>,
    ) {
        if !self.central_bento_supported(cx) {
            return;
        }
        let cur = self.span_for_widget(id);
        // Edita o span salvo em `1..=8 × 1..=4` e deixa a grade Bento limitar apenas a exibição na janela atual.
        let next_cols = (cur.cols as i16 + d_cols as i16).clamp(1, 8) as u8;
        let next_rows = (cur.rows as i16 + d_rows as i16).clamp(1, bento::MAX_ROWS as i16) as u8;
        let next = WidgetSpan::new(next_cols, next_rows);
        if next != cur {
            self.set_central_widget_span(id, next, cx);
        }
    }

    fn set_central_grid_columns(&mut self, cols: u8, cx: &mut Context<Self>) {
        if !self.central_bento_supported(cx) || self.current_grid_columns() == cols {
            return;
        }
        self.update_central_config(
            CentralConfigPatch {
                grid_columns: Some(cols),
                ..Default::default()
            },
            None,
            cx,
        );
    }

    fn reset_central_layout(&mut self, cx: &mut Context<Self>) {
        if !self.central_bento_supported(cx) {
            return;
        }
        self.update_central_config(
            CentralConfigPatch {
                reset_layout: Some(true),
                ..Default::default()
            },
            None,
            cx,
        );
    }

    fn switch_central_profile(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.central_bento_supported(cx) || self.current_active_profile_id() == id {
            return;
        }
        self.central.profile_form_mode = None;
        self.central.resize_drag = None;
        self.central.dragged_id = None;
        self.central.drag_over_id = None;
        self.central.remote_refresh_seq.clear();
        self.update_central_config(
            CentralConfigPatch {
                active_profile_id: Some(id),
                ..Default::default()
            },
            None,
            cx,
        );
    }

    fn open_profile_form(&mut self, mode: ProfileFormMode, window: &mut Window, cx: &mut Context<Self>) {
        self.central.profile_action_error = None;
        let initial_value = match &mode {
            ProfileFormMode::Create => String::new(),
            ProfileFormMode::Rename(id) => self
                .current_profiles()
                .into_iter()
                .find(|p| &p.id == id)
                .map(|p| p.name)
                .unwrap_or_default(),
        };
        let input = match &self.central.profile_input {
            Some((existing, _)) => existing.clone(),
            None => {
                let created = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(tr("central_profile_new_placeholder"))
                });
                let sub = cx.subscribe_in(&created, window, |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit_profile_form(cx);
                    }
                });
                self.central.profile_input = Some((created.clone(), sub));
                created
            }
        };
        input.update(cx, |i, cx| {
            i.set_value(initial_value, window, cx);
            i.focus(window, cx);
        });
        self.central.profile_form_mode = Some(mode);
        cx.notify();
    }

    fn close_profile_form(&mut self, cx: &mut Context<Self>) {
        self.central.profile_form_mode = None;
        self.central.profile_action_error = None;
        cx.notify();
    }

    fn submit_profile_form(&mut self, cx: &mut Context<Self>) {
        if !self.central_bento_supported(cx) {
            self.central.profile_form_mode = None;
            return;
        }
        let Some(mode) = self.central.profile_form_mode.clone() else { return };
        let Some((input, _)) = &self.central.profile_input else { return };
        let name = input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.central.profile_form_mode = None;
        match mode {
            ProfileFormMode::Create => {
                let mut hidden = self.effective_hidden_widgets(appearance::get().central_widgets);
                hidden.sort();
                hidden.dedup();
                self.update_central_config(
                    CentralConfigPatch {
                        hidden_widgets: Some(hidden),
                        create_profile: Some(name),
                        native_visibility_migrated: Some(true),
                        ..Default::default()
                    },
                    None,
                    cx,
                );
            }
            ProfileFormMode::Rename(id) => {
                self.update_central_config(
                    CentralConfigPatch {
                        rename_profile: Some(CentralProfileRename { id, name }),
                        ..Default::default()
                    },
                    None,
                    cx,
                );
            }
        }
    }

    fn delete_active_profile(&mut self, cx: &mut Context<Self>) {
        if !self.central_bento_supported(cx) {
            return;
        }
        let profiles = self.current_profiles();
        if profiles.len() <= 1 {
            return;
        }
        let active_id = self.current_active_profile_id();
        self.central.profile_form_mode = None;
        self.update_central_config(
            CentralConfigPatch {
                delete_profile: Some(active_id),
                ..Default::default()
            },
            None,
            cx,
        );
    }

    fn effective_hidden_widgets(&self, fallback: CentralWidgets) -> Vec<String> {
        let mut hidden = self.current_hidden_widgets();
        if !self.server_owns_visibility() {
            for id in DEFAULT_WIDGET_ORDER {
                if !native_widget_enabled(fallback, id) && !hidden.iter().any(|h| h == id) {
                    hidden.push(id.to_owned());
                }
            }
        }
        hidden
    }

    fn drop_central_widget(
        &mut self,
        dragged_id: &str,
        target_id: &str,
        visible_ids: &[String],
        grid_cols: usize,
        cx: &mut Context<Self>,
    ) {
        self.central.dragged_id = None;
        self.central.drag_over_id = None;
        let order = self.current_widget_order();
        let spans = self.current_widget_spans();
        if let Some(next_order) = bento::reorder_widget_in_bento(
            &order,
            &spans,
            visible_ids,
            grid_cols,
            dragged_id,
            target_id,
        ) && order_change_fits(&order, &next_order, self.central_order_limit(cx))
        {
            self.update_central_config(
                CentralConfigPatch {
                    widget_order: Some(next_order),
                    ..Default::default()
                },
                None,
                cx,
            );
        } else {
            cx.notify();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn start_central_resize(
        &mut self,
        id: String,
        origin: Point<Pixels>,
        start_span: WidgetSpan,
        col_pitch: f32,
        row_pitch: f32,
        max_cols: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.central_bento_supported(cx) {
            return;
        }
        let saved_cols = self
            .current_widget_spans()
            .get(&id)
            .copied()
            .unwrap_or_else(|| bento::default_span(&id))
            .cols
            .clamp(1, 8);
        self.central.resize_drag = Some(CentralResizeDrag {
            id,
            origin_x: f32::from(origin.x),
            origin_y: f32::from(origin.y),
            saved_cols,
            start_span,
            preview_span: start_span,
            col_pitch,
            row_pitch,
            max_cols,
        });
        cx.notify();
    }

    fn update_central_resize(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.central.resize_drag.as_mut() else { return };
        let dx = f32::from(position.x) - drag.origin_x;
        let dy = f32::from(position.y) - drag.origin_y;
        let next = bento::resize_delta_to_span(
            drag.start_span,
            dx,
            dy,
            drag.col_pitch,
            drag.row_pitch,
            drag.max_cols,
        );
        if next != drag.preview_span {
            drag.preview_span = next;
            cx.notify();
        }
    }

    fn commit_central_resize(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.central.resize_drag.take() else { return };
        if drag.preview_span != drag.start_span {
            // Se apenas a altura mudou numa janela estreita, preserva a largura salva no perfil.
            let final_cols = if drag.preview_span.cols == drag.start_span.cols {
                drag.saved_cols
            } else {
                drag.preview_span.cols
            };
            self.set_central_widget_span(&drag.id, WidgetSpan::new(final_cols, drag.preview_span.rows), cx);
        } else {
            cx.notify();
        }
    }

    fn current_widget_order(&self) -> Vec<String> {
        let mut available: Vec<String> = DEFAULT_WIDGET_ORDER.iter().map(|&s| s.to_owned()).collect();
        if let Some(resp) = &self.central.remote_last_ok {
            for snap in resp.widgets.iter().filter(|w| w.plugin) {
                if !available.contains(&snap.id) {
                    available.push(snap.id.clone());
                }
            }
        }
        let saved = self
            .central
            .local_widget_order
            .as_deref()
            .or_else(|| self.central.confirmed_config.as_ref().map(|c| c.widget_order.as_slice()))
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.widget_order.as_slice()))
            .unwrap_or(&[]);
        merge_widget_order(saved, &available)
    }

    fn move_central_widget(&mut self, id: &str, delta: isize, cx: &mut Context<Self>) {
        let mut order = self.current_widget_order();
        let v39_ok = self.central_v39_supported(cx);
        let map_ok = self.memory_map_offered();
        let visible_in_catalog = |wid: &str| match wid {
            "git-worktrees" | "docker-ports" | "ci-pipelines" => v39_ok,
            "memory-map" => map_ok,
            _ => true,
        };
        let Some(pos) = order.iter().position(|x| x == id) else { return };
        let step: isize = if delta < 0 { -1 } else if delta > 0 { 1 } else { return };
        let mut candidate = pos as isize + step;
        while candidate >= 0 && (candidate as usize) < order.len() {
            if visible_in_catalog(&order[candidate as usize]) {
                if pos.max(candidate as usize) >= self.central_order_limit(cx) {
                    return;
                }
                order.swap(pos, candidate as usize);
                self.update_central_config(
                    CentralConfigPatch {
                        widget_order: Some(order),
                        ..Default::default()
                    },
                    None,
                    cx,
                );
                return;
            }
            candidate += step;
        }
    }

    fn load_central_usage(&mut self, cx: &mut Context<Self>) {
        let seq = self.central.usage_report.start();
        self.central.usage_warming = None;
        self.central.usage_tries = 0;
        self.fetch_central_usage(seq, cx);
    }

    fn fetch_central_usage(&mut self, seq: u64, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            self.central.usage_report.finish(seq, Err(tr("choose_session")));
            cx.notify();
            return;
        };
        let connection = self.connection;
        let task = self.runtime.spawn(async move {
            api.server_read(&["costs"], &[("period", "7d"), ("view", "summary")], 120).await
        });
        cx.spawn(async move |this, cx| {
            let result = match task.await {
                Ok(res) => res.map_err(|error| Self::failure(&error)),
                Err(_) => Err(web("home_usage_load_failed")),
            };
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.central.usage_report.seq != seq { return; }
                this.central.usage_refreshed_at = Some(Instant::now());
                match result {
                    Ok(value) if value.get("aquecendo") == Some(&Value::Bool(true)) => {
                        let read = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
                        this.central.usage_warming = Some((read("lidos"), read("total")));
                        if this.central.usage_tries >= 60 || !this.new_chat_screen() || !this.central_enabled() {
                            this.central.usage_warming = None;
                            this.central.usage_report.finish(seq, Err(web("home_usage_warming_timeout")));
                        } else {
                            this.central.usage_tries += 1;
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(Duration::from_secs(3)).await;
                                let _ = this.update(cx, |this, cx| {
                                    if this.connection == connection && this.central.usage_report.seq == seq {
                                        if this.new_chat_screen() && this.central_enabled() {
                                            this.fetch_central_usage(seq, cx);
                                        } else {
                                            this.central.usage_report.reset();
                                            this.central.usage_warming = None;
                                        }
                                    }
                                });
                            })
                            .detach();
                        }
                    }
                    result => {
                        this.central.usage_warming = None;
                        this.central.usage_report.finish(seq, result.and_then(WeekUsage::parse));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_central_widget(&mut self, which: &str, cx: &mut Context<Self>) {
        let is_known = DEFAULT_WIDGET_ORDER.contains(&which) || which.starts_with("connector:");
        if !is_known {
            return;
        }
        let bento_ok = self.central_bento_supported(cx);
        if !bento_ok && !which.starts_with("connector:") {
            let mut next = appearance::get();
            match which {
                "quotas" => next.central_widgets.quotas = !next.central_widgets.quotas,
                "machine" => next.central_widgets.machine = !next.central_widgets.machine,
                "attention-inbox" => next.central_widgets.attention_inbox = !next.central_widgets.attention_inbox,
                "usage" => next.central_widgets.usage = !next.central_widgets.usage,
                "usage-breakdown" => next.central_widgets.usage_breakdown = !next.central_widgets.usage_breakdown,
                "git-worktrees" => next.central_widgets.git_worktrees = !next.central_widgets.git_worktrees,
                "docker-ports" => next.central_widgets.docker_ports = !next.central_widgets.docker_ports,
                "ci-pipelines" => next.central_widgets.ci_pipelines = !next.central_widgets.ci_pipelines,
                "fleet" => next.central_widgets.fleet = !next.central_widgets.fleet,
                "scheduled" => next.central_widgets.scheduled = !next.central_widgets.scheduled,
                "github-trending" => next.central_widgets.github_trending = !next.central_widgets.github_trending,
                "github-activity" => next.central_widgets.github_activity = !next.central_widgets.github_activity,
                "gitlab-activity" => next.central_widgets.gitlab_activity = !next.central_widgets.gitlab_activity,
                "kubernetes" => next.central_widgets.kubernetes = !next.central_widgets.kubernetes,
                "memory-map" => next.central_widgets.memory_map = !next.central_widgets.memory_map,
                _ => return,
            }
            self.apply_appearance(next, true, cx);
            return;
        }
        let fallback = appearance::get().central_widgets;
        let mut hidden = self.effective_hidden_widgets(fallback);
        if let Some(pos) = hidden.iter().position(|h| h == which) {
            hidden.remove(pos);
        } else {
            hidden.push(which.to_owned());
        }
        if bento_ok {
            self.sync_appearance_widgets_from_hidden(&hidden, cx);
        }
        self.update_central_config(
            CentralConfigPatch {
                hidden_widgets: Some(hidden),
                native_visibility_migrated: bento_ok.then_some(true),
                ..Default::default()
            },
            None,
            cx,
        );
    }

    fn collect_fleet(&self, cx: &App) -> (Vec<FleetMachine>, Vec<(String, SessionInfo)>) {
        let active_key = self.active_key();
        let mut machines = Vec::new();
        let mut live_sessions = Vec::new();
        let entries: Vec<(String, String, bool)> = if self.servers.is_empty() {
            vec![(active_key.clone(), self.server_label(cx), self.api.is_some())]
        } else {
            self.servers
                .iter()
                .filter(|s| !s.disabled && !s.invite)
                .map(|s| {
                    let key = servers::norm(&s.address);
                    let online = key == active_key && self.api.is_some()
                        || self.remote.get(&key).is_some_and(|r| r.error.is_none());
                    let label = self.machine_tag_of(&key).name;
                    (key, label, online)
                })
                .collect()
        };
        for (key, name, online) in entries {
            let list = self.sessions_of(&key);
            let (mut working, mut waiting, mut idle) = (0usize, 0usize, 0usize);
            for s in list {
                if s.state == "dead" { continue; }
                match s.shown_state() {
                    "working" => working += 1,
                    "awaiting_input" => waiting += 1,
                    _ => idle += 1,
                }
                live_sessions.push((key.clone(), s.clone()));
            }
            machines.push(FleetMachine { name, online, working, waiting, idle });
        }
        live_sessions.sort_by(|a, b| {
            let rank = |s: &SessionInfo| match s.shown_state() {
                "awaiting_input" => 0,
                "working" => 1,
                _ => 2,
            };
            rank(&a.1).cmp(&rank(&b.1)).then_with(|| a.1.name.cmp(&b.1.name))
        });
        (machines, live_sessions)
    }

    pub(super) fn render_central(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(api) = self.api.clone() else {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::muted())
                .child(tr("choose_session"))
                .into_any_element();
        };
        let view = self.ensure_new_chat(api, window, cx);
        view.update(cx, |v, _| v.reopen_config = None);
        if self.opening.is_some() && view.read(cx).creating {
            return self.render_opening(view, window, cx);
        }
        self.central_opened(cx);
        if !cx.has_active_drag() {
            self.central.dragged_id = None;
            self.central.drag_over_id = None;
        }

        let app_look = appearance::get();
        let viewport_size = window.viewport_size();
        let viewport = f32::from(viewport_size.width);
        let viewport_h = f32::from(viewport_size.height);
        let sidebar = if app_look.navigation.tabs() { 0. }
            else if self.rail() { sidebar::RAIL_WIDTH } else { app_look.full_sidebar_width() };
        let side = self.side_width(window).unwrap_or(0.);
        // No modo flutuante o container aplica padding de 10 px em cada lado e gaps de 10 px entre painéis.
        let floating_pad = if theme::is_floating() {
            22. + if !app_look.navigation.tabs() { 10. } else { 0. } + if side > 0. { 10. } else { 0. }
        } else {
            0.
        };
        let avail_w = (viewport - sidebar - side - floating_pad).max(320.);
        let pad_x = (avail_w * 0.022).clamp(14., 36.);
        let pad_y = 14.;
        let top_h = topbar::height();
        let tabs_h = if app_look.navigation.tabs() { session_tabs::bar_height() } else { 0. };
        let min_stage_h = (viewport_h - top_h - tabs_h - pad_y * 2.).max(440.);
        let inner_w = (avail_w - pad_x * 2.).max(280.);
        let grid_cols = bento::effective_columns(inner_w, self.current_grid_columns());

        let widgets = app_look.central_widgets;
        let (machines, live_sessions) = self.collect_fleet(cx);

        let total_working: usize = machines.iter().map(|m| m.working).sum();
        let total_waiting: usize = machines.iter().map(|m| m.waiting).sum();
        let online_count = machines.iter().filter(|m| m.online).count();
        let voice_live = self.voice.call.is_some();

        let (state_text, tunnel_color, tunnel_speed, tunnel_pulse) = if voice_live {
            (tr("central_state_voice"), theme::info(), 1.35, 0.13)
        } else if total_waiting > 0 {
            (format!("{} · {total_waiting}", tr("central_state_attention")), theme::warning(), 1.15, 0.11)
        } else if total_working > 0 {
            (format!("{} · {total_working}", tr("central_state_working")), theme::accent(), 1.0, 0.08)
        } else {
            (tr("central_state_idle"), theme::accent(), 0.45, 0.03)
        };

        let tunnel_look = TunnelLook {
            color: tunnel_color,
            speed: tunnel_speed,
            pulse: tunnel_pulse,
            paused: app_look.central_motion_paused,
        };

        let bento_supported = self.central_bento_supported(cx);
        if !self.central.composer_focused {
            self.central.composer_focused = true;
            self.composer.update(cx, |input, cx| input.focus(window, cx));
        }
        self.central.composer_look = Some(tunnel_look);
        let composer = self.render_central_new_chat(window, cx);
        let hero = self.render_central_hero(avail_w, tunnel_look, state_text, online_count, machines.len(), voice_live, app_look.central_motion_paused, composer, cx);
        let profile_bar = bento_supported.then(|| self.render_central_profile_bar(grid_cols, cx));
        let legacy_error = (!bento_supported)
            .then(|| self.central_notice())
            .flatten()
            .map(|msg| div().text_xs().text_color(theme::warning()).child(msg));
        let v39_supported = self.central_v39_supported(cx);
        let catalog = self
            .central
            .catalog_open
            .then(|| self.render_central_catalog(widgets, inner_w, bento_supported, v39_supported, cx));

        let order = self.current_widget_order();
        let remote_resp = self.central.remote_last_ok.clone();
        let remote_loading = self.central.remote_widgets.loading && remote_resp.is_none();
        let remote_error = if remote_resp.is_some() {
            None
        } else {
            self.central
                .remote_widgets
                .value
                .as_ref()
                .and_then(|r| r.as_ref().err())
                .cloned()
        };

        let mut visible_items: Vec<(String, WidgetSpan)> = Vec::new();
        for id in &order {
            let show = match id.as_str() {
                "quotas" | "machine" | "attention-inbox" | "usage" | "usage-breakdown" | "fleet"
                | "scheduled" | "github-trending" | "github-activity" | "gitlab-activity"
                | "kubernetes" => self.widget_visible(id, widgets),
                "git-worktrees" | "docker-ports" | "ci-pipelines" => {
                    v39_supported && self.widget_visible(id, widgets)
                }
                "memory-map" => self.memory_map_offered() && self.widget_visible(id, widgets),
                plugin_id if plugin_id.starts_with("connector:") => {
                    self.widget_visible(plugin_id, widgets)
                        && remote_resp
                            .as_ref()
                            .is_some_and(|r| r.widgets.iter().any(|w| w.plugin && w.id == plugin_id))
                }
                _ => false,
            };
            if show {
                visible_items.push((id.clone(), self.span_for_widget(id)));
            }
        }
        let visible_ids: Vec<String> = visible_items.iter().map(|(id, _)| id.clone()).collect();

        let grid = if visible_items.is_empty() {
            div()
                .w_full()
                .p_6()
                .rounded(px(6.))
                .bg(theme::boxed())
                .border_1()
                .border_color(theme::border())
                .text_sm()
                .text_color(theme::muted())
                .child(tr("central_all_hidden"))
                .into_any_element()
        } else {
            let layout = bento::pack_bento(
                &visible_items,
                grid_cols,
                inner_w,
                bento::ROW_HEIGHT,
                bento::GRID_GAP,
            );
            // Prévia visual da célula resultante durante o arraste de um cartão sobre outro.
            let drop_preview_card = if cx.has_active_drag()
                && let (Some(dragged), Some(target)) =
                    (self.central.dragged_id.as_deref(), self.central.drag_over_id.as_deref())
            {
                let spans = self.current_widget_spans();
                bento::reorder_widget_in_bento(&order, &spans, &visible_ids, grid_cols, dragged, target)
                    .and_then(|next_order| {
                        let preview_items: Vec<(String, WidgetSpan)> = next_order
                            .iter()
                            .filter(|id| visible_ids.iter().any(|v| v == *id))
                            .map(|id| (id.clone(), self.span_for_widget(id)))
                            .collect();
                        let preview_layout = bento::pack_bento(
                            &preview_items,
                            grid_cols,
                            inner_w,
                            bento::ROW_HEIGHT,
                            bento::GRID_GAP,
                        );
                        preview_layout.placed.into_iter().find(|c| c.id == dragged)
                    })
            } else {
                None
            };
            let col_pitch = layout.col_pitch;
            let row_pitch = layout.row_pitch;
            let max_cols = layout.cols;
            let stage_h = drop_preview_card
                .as_ref()
                .map_or(layout.stage_height, |c| layout.stage_height.max(c.y + c.height));
            let mut slots: Vec<AnyElement> = Vec::with_capacity(layout.placed.len());
            for card in layout.placed {
                let spark_h = match card.row_span {
                    1 => 42.,
                    2 => 76.,
                    _ => 124.,
                };
                let content = match card.id.as_str() {
                    "quotas" => self.render_central_quotas(cx),
                    "machine" => self.render_central_machine(cx),
                    "attention-inbox" => {
                        self.render_central_attention_inbox(&live_sessions, cx)
                    }
                    "usage" => self.render_central_usage(spark_h, cx),
                    "usage-breakdown" => self.render_central_usage_breakdown(card.row_span, cx),
                    "git-worktrees" => self.render_central_remote_card(
                        "git-worktrees",
                        &tr("central_widget_git_worktrees"),
                        "git",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ),
                    "docker-ports" => self.render_central_remote_card(
                        "docker-ports",
                        &tr("central_widget_docker_ports"),
                        "local",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ),
                    "ci-pipelines" => self.render_central_remote_card(
                        "ci-pipelines",
                        &tr("central_widget_ci_pipelines"),
                        "ci",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ),
                    "fleet" => self.render_central_fleet(&machines, &live_sessions, card.row_span, cx),
                    "scheduled" => self.render_central_scheduled(window, card.row_span, cx),
                    "memory-map" => self.render_central_memory_map(cx),
                    "github-trending" => self.render_central_remote_card(
                        "github-trending",
                        &tr("central_widget_github_trending"),
                        "github",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ),
                    "github-activity" => self.render_central_remote_card(
                        "github-activity",
                        &tr("central_widget_github_activity"),
                        "github",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ),
                    "gitlab-activity" => self.render_central_remote_card(
                        "gitlab-activity",
                        &tr("central_widget_gitlab_activity"),
                        "gitlab",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ),
                    "kubernetes" => self.render_central_remote_card(
                        "kubernetes",
                        &tr("central_widget_kubernetes"),
                        "k8s",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ),
                    plugin_id => {
                        let Some(resp) = &remote_resp else { continue };
                        let Some(snap) = resp.widgets.iter().find(|w| w.plugin && w.id == plugin_id) else {
                            continue;
                        };
                        self.render_central_snapshot_card(snap, resp, cx)
                    }
                };
                slots.push(self.render_central_bento_slot(
                    card,
                    content,
                    col_pitch,
                    row_pitch,
                    max_cols,
                    bento_supported,
                    visible_ids.clone(),
                    cx,
                ));
            }
            div()
                .relative()
                .w_full()
                .h(px(stage_h))
                .children(slots)
                .when_some(drop_preview_card, |el, preview| {
                    el.child(
                        div()
                            .absolute()
                            .left(px(preview.x))
                            .top(px(preview.y))
                            .w(px(preview.width))
                            .h(px(preview.height))
                            .rounded(px(6.))
                            .bg(theme::accent().opacity(0.10))
                            .border_2()
                            .border_color(theme::accent().opacity(0.75)),
                    )
                })
                .into_any_element()
        };

        let resizing = self.central.resize_drag.is_some();
        div()
            .id("central-screen")
            .size_full()
            .flex()
            .flex_col()
            .when(resizing, |el| {
                el.cursor_nwse_resize()
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        if event.pressed_button != Some(MouseButton::Left) {
                            this.commit_central_resize(cx);
                        } else {
                            this.update_central_resize(event.position, cx);
                        }
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                        this.commit_central_resize(cx);
                    }))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                        this.commit_central_resize(cx);
                    }))
            })
            .on_drop(cx.listener(|this, _: &CentralCardDrag, _, cx| {
                this.central.dragged_id = None;
                this.central.drag_over_id = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("central-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.central.scroll)
                    .px(px(pad_x))
                    .py(px(pad_y))
                    .child(
                        div()
                            .w_full()
                            .min_h(px(min_stage_h))
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(hero)
                            .children(profile_bar)
                            .children(legacy_error)
                            .children(catalog)
                            .child(grid),
                    ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_central_bento_slot(
        &self,
        card: bento::PlacedCard,
        content: AnyElement,
        col_pitch: f32,
        row_pitch: f32,
        max_cols: usize,
        bento_supported: bool,
        visible_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = card.id;
        let dragging = cx.has_active_drag();
        let is_dragged = dragging && self.central.dragged_id.as_deref() == Some(id.as_str());
        let is_drag_over = dragging && self.central.drag_over_id.as_deref() == Some(id.as_str()) && !is_dragged;
        let is_resizing = self
            .central
            .resize_drag
            .as_ref()
            .is_some_and(|d| d.id == id);

        let moved_id = id.clone();
        let drop_id = id.clone();
        let resize_id = id.clone();
        let start_span = WidgetSpan::new(card.col_span as u8, card.row_span as u8);
        let resize_tip = tr("central_resize_tip");

        let resize_handle = bento_supported.then(|| {
            div()
                .id(SharedString::from(format!("central-resize-{id}")))
                .absolute()
                .bottom(px(3.))
                .right(px(3.))
                .size(px(18.))
                .rounded(px(4.))
                .cursor_nwse_resize()
                .hover(|s| s.bg(theme::accent().opacity(0.18)))
                .flex()
                .items_end()
                .justify_end()
                .p(px(3.))
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(resize_tip.clone()).build(w, cx)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.start_central_resize(
                            resize_id.clone(),
                            event.position,
                            start_span,
                            col_pitch,
                            row_pitch,
                            max_cols,
                            cx,
                        );
                    }),
                )
                .child(
                    // Dois marcadores discretos em degrau para sinalizar a alça de redimensionamento do canto.
                    div()
                        .relative()
                        .size(px(9.))
                        .child(
                            div()
                                .absolute()
                                .bottom(px(0.))
                                .right(px(0.))
                                .w(px(7.))
                                .h(px(1.5))
                                .bg(if is_resizing { theme::accent() } else { theme::faint() }),
                        )
                        .child(
                            div()
                                .absolute()
                                .bottom(px(0.))
                                .right(px(0.))
                                .w(px(1.5))
                                .h(px(7.))
                                .bg(if is_resizing { theme::accent() } else { theme::faint() }),
                        )
                        .child(
                            div()
                                .absolute()
                                .bottom(px(3.5))
                                .right(px(3.5))
                                .size(px(2.))
                                .rounded_full()
                                .bg(if is_resizing { theme::accent() } else { theme::faint() }),
                        ),
                )
        });

        div()
            .id(SharedString::from(format!("central-slot-{id}")))
            .absolute()
            .left(px(card.x))
            .top(px(card.y))
            .w(px(card.width))
            .h(px(card.height))
            .rounded(px(6.))
            .when(is_dragged, |el| el.opacity(0.5))
            .when(is_drag_over || is_resizing, |el| {
                el.border_2().border_color(theme::accent())
            })
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<CentralCardDrag>, _, cx| {
                if event.drag(cx).id == moved_id {
                    return;
                }
                let inside = event.bounds.contains(&event.event.position);
                let next = if inside {
                    Some(moved_id.clone())
                } else if this.central.drag_over_id.as_deref() == Some(moved_id.as_str()) {
                    None
                } else {
                    return;
                };
                if this.central.drag_over_id != next {
                    this.central.drag_over_id = next;
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(move |this, drag: &CentralCardDrag, _, cx| {
                cx.stop_propagation();
                this.drop_central_widget(&drag.id, &drop_id, &visible_ids, max_cols, cx);
            }))
            .child(content)
            .when(is_resizing, |el| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(24.))
                        .right(px(8.))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(theme::accent())
                        .font_family(theme::MONO)
                        .text_size(px(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::on_accent())
                        .child(format!("{}×{}", card.col_span, card.row_span)),
                )
            })
            .children(resize_handle)
            .into_any_element()
    }

    /// O aviso da configuração da Central. A que o servidor não leu explica também a gravação recusada.
    fn central_notice(&self) -> Option<String> {
        self.central.remote_last_ok.as_ref().and_then(config_unread_text).or_else(|| self.central.profile_action_error.clone())
    }

    fn render_central_profile_bar(&self, effective_cols: usize, cx: &mut Context<Self>) -> AnyElement {
        let profiles = self.current_profiles();
        let active_id = self.current_active_profile_id();
        let pref_cols = self.current_grid_columns();
        let can_delete = profiles.len() > 1;
        let form_mode = self.central.profile_form_mode.clone();
        let rename_tip = tr("central_profile_rename");
        let delete_tip = tr("central_profile_delete");
        let reset_tip = tr("central_grid_reset");
        let new_tip = tr("central_profile_new");

        let mut left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .font_family(theme::MONO)
                    .text_size(px(10.))
                    .text_color(theme::faint())
                    .child(tr("central_profiles_label").to_uppercase()),
            );

        for (idx, profile) in profiles.iter().enumerate() {
            let active = profile.id == active_id;
            let pid = profile.id.clone();
            let label = if profile.id == "default" && profile.name == "Padrão" {
                tr("central_profile_default")
            } else {
                profile.name.clone()
            };
            left = left.child(
                hud_button(
                    SharedString::from(format!("central-profile-{idx}")),
                    None,
                    Some(label),
                    active,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.switch_central_profile(pid.clone(), cx);
                })),
            );
        }

        if form_mode.is_some() {
            let form = div()
                .flex()
                .items_center()
                .gap(px(4.))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.close_profile_form(cx);
                    }
                }))
                .children(self.central.profile_input.as_ref().map(|(input, _)| {
                    div()
                        .w(px(164.))
                        .h(px(24.))
                        .px(px(7.))
                        .rounded(px(5.))
                        .bg(theme::inset())
                        .border_1()
                        .border_color(theme::accent().opacity(0.6))
                        .flex()
                        .items_center()
                        .child(Input::new(input).appearance(false).xsmall().w_full())
                }))
                .child(
                    hud_button(
                        "central-profile-form-save",
                        Some(IconName::Check),
                        Some(tr("central_profile_save")),
                        true,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.submit_profile_form(cx))),
                )
                .child(
                    hud_button("central-profile-form-cancel", Some(IconName::Close), None, false, true)
                        .on_click(cx.listener(|this, _, _, cx| this.close_profile_form(cx))),
                );
            left = left.child(form);
        } else {
            left = left.child(
                hud_button("central-profile-new", Some(IconName::Plus), None, false, true)
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(new_tip.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_profile_form(ProfileFormMode::Create, window, cx);
                    })),
            );
        }

        if let Some(shortcuts) = self.render_central_shortcuts(cx) {
            left = left.children(shortcuts);
        }

        let active_for_rename = active_id.clone();
        let right = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.))
            .child(
                div()
                    .font_family(theme::MONO)
                    .text_size(px(10.))
                    .text_color(theme::faint())
                    .child(format!("{} ({effective_cols})", tr("central_grid_columns").to_uppercase())),
            )
            .children([(0u8, tr("central_grid_auto")), (4, "4".into()), (6, "6".into()), (8, "8".into())].into_iter().map(|(cols, label)| {
                hud_button(
                    SharedString::from(format!("central-cols-{cols}")),
                    None,
                    Some(label),
                    pref_cols == cols,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_central_grid_columns(cols, cx)))
            }))
            .child(div().w(px(1.)).h(px(14.)).mx(px(2.)).bg(theme::border()))
            .child(
                hud_button(
                    "central-profile-rename",
                    Some(IconName::Pencil),
                    None,
                    matches!(form_mode, Some(ProfileFormMode::Rename(_))),
                    true,
                )
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(rename_tip.clone()).build(w, cx)
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_profile_form(ProfileFormMode::Rename(active_for_rename.clone()), window, cx);
                })),
            )
            .when(can_delete, |el| {
                el.child(
                    hud_button("central-profile-delete", Some(IconName::Trash), None, false, true)
                        .tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(delete_tip.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.delete_active_profile(cx))),
                )
            })
            .child(
                hud_button("central-grid-reset", Some(IconName::RotateCcw), None, false, true)
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(reset_tip.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.reset_central_layout(cx))),
            );

        let err = self.central_notice();
        hud_card(None, false)
            .px(px(12.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(left)
                    .child(right),
            )
            .when_some(err, |el, msg| {
                el.child(div().text_xs().text_color(theme::warning()).child(msg))
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_central_hero(
        &self,
        avail_w: f32,
        tunnel_look: TunnelLook,
        state_text: String,
        online_count: usize,
        total_machines: usize,
        voice_live: bool,
        motion_paused: bool,
        composer: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = avail_w < 860.;
        let (logo_w, logo_h) = if avail_w >= 1400. {
            (152., 104.)
        } else if avail_w >= 960. {
            (138., 96.)
        } else {
            (116., 82.)
        };
        let voice_available = self.voice.enabled || voice_live;
        let pause_label = tr(if motion_paused { "central_resume_motion" } else { "central_pause_motion" });

        let identity = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(21.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(tr("brand")),
                    )
                    .child(hud_tag(tr("central_beta_badge"), false)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .font_family(theme::MONO)
                    .text_size(px(11.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(theme::text())
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(tunnel_look.color)
                                    .shadow(vec![BoxShadow {
                                        color: tunnel_look.color.opacity(0.65),
                                        offset: point(px(0.), px(0.)),
                                        blur_radius: px(6.),
                                        spread_radius: px(0.),
                                        inset: false,
                                    }]),
                            )
                            .child(state_text),
                    )
                    .child(div().w(px(1.)).h(px(11.)).bg(theme::border_strong()))
                    .child(
                        div()
                            .text_color(theme::muted())
                            .child(
                                tr("central_fleet_online")
                                    .replace("{on}", &online_count.to_string())
                                    .replace("{total}", &total_machines.to_string()),
                            ),
                    ),
            );

        let controls = div()
            .h(px(38.))
            .flex()
            .items_center()
            .gap(px(6.))
            .when(voice_available, |el| {
                let voice_tip = tr("central_quick_voice");
                el.child(
                    hud_button("central-quick-voice", Some(IconName::Mic), None, voice_live, false)
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(voice_tip.clone()).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_voice_panel(window, cx))),
                )
            })
            .child(
                hud_button(
                    "central-toggle-motion",
                    Some(if motion_paused { IconName::Play } else { IconName::Pause }),
                    None,
                    motion_paused,
                    false,
                )
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(pause_label.clone()).build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    let mut next = appearance::get();
                    next.central_motion_paused = !next.central_motion_paused;
                    this.apply_appearance(next, true, cx);
                })),
            )
            .child(
                hud_button(
                    "central-widgets-toggle",
                    Some(IconName::LayoutDashboard),
                    Some(tr("central_widgets_btn")),
                    self.central.catalog_open,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.central.catalog_open = !this.central.catalog_open;
                    cx.notify();
                })),
            );

        let logo = self.tunnel_slot("central-tunnel-logo-view", logo_w, logo_h, tunnel_look);

        // Âncora própria por fora: o compositor já registra a dele (`COMPOSER`) no quadro de dentro.
        let command_block = popup::anchor(
            div().relative().w_full().when(!compact, |el| el.max_w(px(1040.))).pt(px(4.)),
            crate::tour::anchors::CENTRAL_COMPOSER,
        )
        .child(composer);

        if compact {
            hud_card(Some(tunnel_look.color.opacity(0.68)), true)
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(logo)
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .items_end()
                                .gap(px(6.))
                                .child(clock::LiveClock::new("central-live-clock"))
                                .child(controls),
                        ),
                )
                .child(identity)
                .child(command_block)
                .into_any_element()
        } else {
            // Três zonas de mesma altura (`logo_h`): portal à esquerda, identidade + barra de comando no centro
            // e relógio + controles ancorados topo-a-topo e base-a-base na direita.
            hud_card(Some(tunnel_look.color.opacity(0.68)), true)
                .px(px(20.))
                .py(px(16.))
                .flex()
                .items_stretch()
                .gap(px(20.))
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .child(logo),
                )
                .child(div().w(px(1.)).my(px(4.)).flex_shrink_0().bg(theme::border()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h(px(logo_h))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .gap(px(12.))
                        .child(identity)
                        .child(command_block),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .min_h(px(logo_h))
                        .flex()
                        .flex_col()
                        .items_end()
                        .justify_between()
                        .gap(px(12.))
                        .child(clock::LiveClock::new("central-live-clock"))
                        .child(controls),
                )
                .into_any_element()
        }
    }

    fn render_central_catalog(
        &self,
        widgets: CentralWidgets,
        inner_w: f32,
        bento_supported: bool,
        v39_supported: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let plugin_snaps = self.central.remote_last_ok.as_ref().map(|r| r.widgets.as_slice()).unwrap_or(&[]);
        let meta = |id: &str| -> Option<(String, String, String, bool)> {
            let visible = self.widget_visible(id, widgets);
            match id {
                "quotas" => Some((id.to_owned(), tr("central_widget_quotas"), tr("central_widget_quotas_hint"), visible)),
                "machine" => Some((id.to_owned(), tr("central_widget_machine"), tr("central_widget_machine_hint"), visible)),
                "attention-inbox" => Some((id.to_owned(), tr("central_widget_attention_inbox"), tr("central_widget_attention_inbox_hint"), visible)),
                "usage" => Some((id.to_owned(), tr("central_widget_usage"), tr("central_widget_usage_hint"), visible)),
                "usage-breakdown" => Some((id.to_owned(), tr("central_widget_usage_breakdown"), tr("central_widget_usage_breakdown_hint"), visible)),
                "git-worktrees" if v39_supported => Some((id.to_owned(), tr("central_widget_git_worktrees"), tr("central_widget_git_worktrees_hint"), visible)),
                "docker-ports" if v39_supported => Some((id.to_owned(), tr("central_widget_docker_ports"), tr("central_widget_docker_ports_hint"), visible)),
                "ci-pipelines" if v39_supported => Some((id.to_owned(), tr("central_widget_ci_pipelines"), tr("central_widget_ci_pipelines_hint"), visible)),
                "github-trending" => Some((id.to_owned(), tr("central_widget_github_trending"), tr("central_widget_github_trending_hint"), visible)),
                "github-activity" => Some((id.to_owned(), tr("central_widget_github_activity"), tr("central_widget_github_activity_hint"), visible)),
                "gitlab-activity" => Some((id.to_owned(), tr("central_widget_gitlab_activity"), tr("central_widget_gitlab_activity_hint"), visible)),
                "kubernetes" => Some((id.to_owned(), tr("central_widget_kubernetes"), tr("central_widget_kubernetes_hint"), visible)),
                "fleet" => Some((id.to_owned(), tr("central_widget_fleet"), tr("central_widget_fleet_hint"), visible)),
                "scheduled" => Some((id.to_owned(), tr("central_widget_scheduled"), tr("central_widget_scheduled_hint"), visible)),
                "memory-map" if self.memory_map_offered() => Some((id.to_owned(), tr("memory_map_title"), tr("central_widget_memory_map_hint"), visible)),
                plugin_id if plugin_id.starts_with("connector:") => plugin_snaps
                    .iter()
                    .find(|w| w.plugin && w.id == plugin_id)
                    .map(|snap| (snap.id.clone(), snap.title.clone(), snap.source.clone(), visible)),
                _ => None,
            }
        };
        let order = self.current_widget_order();
        let items: Vec<_> = order.iter().filter_map(|id| meta(id)).collect();
        let total = items.len();
        let cols: usize = ((inner_w - 28.).max(260.) / 340.).floor().clamp(1., 3.) as usize;
        let mut cards: Vec<AnyElement> = items
            .into_iter()
            .enumerate()
            .map(|(idx, (id, title, hint, checked))| {
                let up_tip = tr("central_move_up");
                let down_tip = tr("central_move_down");
                let w_tip = tr("central_span_width");
                let h_tip = tr("central_span_height");
                let span = self.span_for_widget(&id);
                let id_up = id.clone();
                let id_dn = id.clone();
                let id_sw = id.clone();
                let id_w_dec = id.clone();
                let id_w_inc = id.clone();
                let id_h_dec = id.clone();
                let id_h_inc = id.clone();
                let w_tip2 = w_tip.clone();
                let h_tip2 = h_tip.clone();
                let show_order = total > 1;
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(6.))
                    .bg(theme::inset())
                    .border_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                                    .child(div().text_size(px(11.)).text_color(theme::muted()).whitespace_normal().child(hint)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .pt(px(1.))
                                    .child(
                                        Switch::new(SharedString::from(format!("central-w-{id}")))
                                            .checked(checked)
                                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_central_widget(&id_sw, cx))),
                                    ),
                            ),
                    )
                    .when(bento_supported || show_order, |el| {
                        el.child(
                            div()
                                .w_full()
                                .pt(px(6.))
                                .border_t_1()
                                .border_color(theme::border())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .when(bento_supported, |el| {
                                            el.child(
                                                hud_button(SharedString::from(format!("central-w-dec-{id}")), Some(IconName::Minus), None, false, true)
                                                    .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(w_tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| this.adjust_central_widget_span(&id_w_dec, -1, 0, cx))),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::MONO)
                                                    .text_size(px(10.))
                                                    .text_color(theme::muted())
                                                    .px(px(4.))
                                                    .child(format!("{}×{}", span.cols, span.rows)),
                                            )
                                            .child(
                                                hud_button(SharedString::from(format!("central-w-inc-{id}")), Some(IconName::Plus), None, false, true)
                                                    .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(w_tip2.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| this.adjust_central_widget_span(&id_w_inc, 1, 0, cx))),
                                            )
                                            .child(div().w(px(1.)).h(px(12.)).mx(px(2.)).bg(theme::border()))
                                            .child(
                                                hud_button(SharedString::from(format!("central-h-dec-{id}")), None, Some("−H".into()), false, true)
                                                    .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(h_tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| this.adjust_central_widget_span(&id_h_dec, 0, -1, cx))),
                                            )
                                            .child(
                                                hud_button(SharedString::from(format!("central-h-inc-{id}")), None, Some("+H".into()), false, true)
                                                    .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(h_tip2.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| this.adjust_central_widget_span(&id_h_inc, 0, 1, cx))),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .when(idx > 0, |el| {
                                            el.child(
                                                hud_button(SharedString::from(format!("central-up-{id}")), Some(IconName::ChevronUp), None, false, true)
                                                    .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(up_tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| this.move_central_widget(&id_up, -1, cx))),
                                            )
                                        })
                                        .when(idx + 1 < total, |el| {
                                            el.child(
                                                hud_button(SharedString::from(format!("central-dn-{id}")), Some(IconName::ChevronDown), None, false, true)
                                                    .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(down_tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| this.move_central_widget(&id_dn, 1, cx))),
                                            )
                                        }),
                                ),
                        )
                    })
                    .into_any_element()
            })
            .collect();

        let mut rows: Vec<AnyElement> = Vec::new();
        while !cards.is_empty() {
            let take = cols.min(cards.len());
            let mut row_items: Vec<AnyElement> = cards.drain(..take).collect();
            for _ in take..cols {
                row_items.push(div().flex_1().min_w_0().into_any_element());
            }
            rows.push(
                div()
                    .w_full()
                    .flex()
                    .items_stretch()
                    .gap(px(8.))
                    .children(row_items)
                    .into_any_element(),
            );
        }

        hud_card(None, false)
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("central_widgets_title")))
                            .child(div().text_xs().text_color(theme::muted()).child(tr("central_widgets_intro"))),
                    )
                    .child(
                        hud_button("central-catalog-close", Some(IconName::Close), None, false, true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.central.catalog_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().w_full().flex().flex_col().gap(px(8.)).children(rows))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_central_remote_card(
        &self,
        id: &'static str,
        fallback_title: &str,
        fallback_source: &str,
        resp: Option<&CentralWidgetsResponse>,
        loading: bool,
        error: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(resp) = resp
            && let Some(snap) = resp.widgets.iter().find(|w| w.id == id)
        {
            return self.render_central_snapshot_card(snap, resp, cx);
        }
        let header = widget_header_draggable(
            id,
            fallback_title.to_owned(),
            fallback_source.to_owned(),
            false,
            None,
            cx,
        );
        let body = if loading {
            div().text_xs().text_color(theme::muted()).child(tr("loading")).into_any_element()
        } else if let Some(err) = error {
            let msg = if self.central.remote_manual_error {
                err.to_owned()
            } else {
                tr("central_widget_unavailable")
            };
            let color = if self.central.remote_manual_error { theme::warning() } else { theme::muted() };
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(div().text_xs().text_color(color).child(msg))
                .child(
                    hud_button(SharedString::from(format!("central-retry-{id}")), Some(IconName::RefreshCw), Some(tr("retry")), false, true)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let ids = this.current_remote_widget_ids(appearance::get().central_widgets, cx);
                            this.load_central_remote(ids, true, true, cx);
                        })),
                )
                .into_any_element()
        } else if resp.is_some() {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(div().text_xs().text_color(theme::muted()).child(tr("central_widget_unavailable")))
                .child(
                    hud_button(SharedString::from(format!("central-missing-retry-{id}")), Some(IconName::RefreshCw), Some(tr("retry")), false, true)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.refresh_central_widget(id.to_owned(), cx);
                        })),
                )
                .into_any_element()
        } else {
            div().text_xs().text_color(theme::muted()).child(tr("loading")).into_any_element()
        };
        widget_shell(false)
            .child(header)
            .child(widget_body_scroll(id, body))
            .into_any_element()
    }

    fn render_central_snapshot_card(
        &self,
        snap: &WidgetSnapshot,
        resp: &CentralWidgetsResponse,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let refreshing = self.central.remote_refresh_seq.contains_key(&snap.id);
        let age = blocks::fetched_age_label(snap.fetched_at);
        let refresh_id = snap.id.clone();
        let refresh_tip = tr("central_refresh_tip");

        let mut controls = div().flex().items_center().gap(px(6.));
        if snap.id == "github-trending" {
            let daily = self.current_trending_since() != "weekly";
            controls = controls
                .child(
                    hud_button("central-trending-daily", None, Some(tr("central_trending_daily")), daily, true)
                        .on_click(cx.listener(|this, _, _, cx| this.set_central_trending_since("daily", cx))),
                )
                .child(
                    hud_button("central-trending-weekly", None, Some(tr("central_trending_weekly")), !daily, true)
                        .on_click(cx.listener(|this, _, _, cx| this.set_central_trending_since("weekly", cx))),
                );
        } else if snap.id == "git-worktrees" {
            controls = controls.child(
                hud_button("central-wt-open", None, Some(tr("central_worktrees_open")), false, true)
                    .on_click(cx.listener(|this, _, window, cx| this.open_worktrees(window, cx))),
            );
        }
        if let Some(age_text) = age {
            controls = controls.child(
                div()
                    .font_family(theme::MONO)
                    .text_size(px(9.5))
                    .text_color(theme::faint())
                    .whitespace_nowrap()
                    .child(age_text),
            );
        }
        controls = controls.child(
            hud_button(
                SharedString::from(format!("central-refresh-{}", snap.id)),
                Some(IconName::RefreshCw),
                None,
                refreshing,
                true,
            )
            .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(refresh_tip.clone()).build(w, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.refresh_central_widget(refresh_id.clone(), cx))),
        );

        let header = widget_header_draggable(
            &snap.id,
            snap.title.clone(),
            snap.source.clone(),
            snap.plugin,
            Some(controls.into_any_element()),
            cx,
        );

        let k8s_selected = self.current_k8s_selected();
        let k8s_picker = (snap.id == "kubernetes").then(|| {
            render_k8s_context_picker(&resp.k8s_contexts, &k8s_selected, cx)
        });

        let manual_error = self.central.remote_manual_refresh_failed.contains(&snap.id);
        let body = if let Some(fallback) = blocks::status_fallback(snap, manual_error) {
            let retry_id = snap.id.clone();
            div()
                .flex_1()
                .flex()
                .flex_col()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(8.))
                        .child(fallback)
                        .when(snap.status == WidgetStatus::Error, |el| {
                            el.child(
                                hud_button(
                                    SharedString::from(format!("central-err-retry-{}", snap.id)),
                                    Some(IconName::RefreshCw),
                                    Some(tr("retry")),
                                    false,
                                    true,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| this.refresh_central_widget(retry_id.clone(), cx))),
                            )
                        }),
                )
                .children(k8s_picker)
                .into_any_element()
        } else {
            let sub_bar: Option<AnyElement> = match snap.id.as_str() {
                "git-worktrees" => {
                    let all = self.central.worktrees_filter == WorktreesFilter::All;
                    Some(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                hud_button("central-wt-all", None, Some(tr("central_filter_all")), all, true)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.central.worktrees_filter = WorktreesFilter::All;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                hud_button("central-wt-pending", None, Some(tr("central_filter_pending")), !all, true)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.central.worktrees_filter = WorktreesFilter::Pending;
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                    )
                }
                "docker-ports" => {
                    let show_containers = self.central.docker_ports_tab == DockerPortsTab::Containers;
                    Some(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                hud_button("central-dp-containers", None, Some(tr("central_docker_tab_containers")), show_containers, true)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.central.docker_ports_tab = DockerPortsTab::Containers;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                hud_button("central-dp-ports", None, Some(tr("central_docker_tab_ports")), !show_containers, true)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.central.docker_ports_tab = DockerPortsTab::Ports;
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                    )
                }
                "ci-pipelines" => {
                    let all = self.central.ci_filter == CiFilter::All;
                    Some(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                hud_button("central-ci-all", None, Some(tr("central_filter_all")), all, true)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.central.ci_filter = CiFilter::All;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                hud_button("central-ci-failed", None, Some(tr("central_ci_failed")), !all, true)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.central.ci_filter = CiFilter::Failed;
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                    )
                }
                _ => None,
            };
            let rendered_blocks = if snap.id == "git-worktrees"
                && self.central.worktrees_filter == WorktreesFilter::Pending
            {
                blocks::render_blocks_filtered(
                    snap,
                    &snap.id,
                    |item| item.badge.as_deref() == Some("pendente"),
                    Some(tr("central_worktrees_none_pending")),
                    None,
                )
            } else if snap.id == "docker-ports" {
                let show_containers = self.central.docker_ports_tab == DockerPortsTab::Containers;
                let docker_down = blocks::docker_unavailable(snap);
                let copied_now = self
                    .central
                    .copied_port_row
                    .as_ref()
                    .map(|(_, row)| row.clone());
                let entity = cx.entity().downgrade();
                let on_copy: std::sync::Arc<dyn Fn(String, String, &mut Window, &mut App) + Send + Sync> =
                    std::sync::Arc::new(move |row, url, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(url));
                        let ent = entity.clone();
                        let seq = entity
                            .update(cx, |this, cx| {
                                this.central.copied_port_seq =
                                    this.central.copied_port_seq.wrapping_add(1);
                                let seq = this.central.copied_port_seq;
                                this.central.copied_port_row = Some((seq, row));
                                cx.notify();
                                seq
                            })
                            .ok();
                        if let Some(seq) = seq {
                            cx.spawn(async move |cx| {
                                cx.background_executor().timer(Duration::from_secs(2)).await;
                                let _ = ent.update(cx, |this, cx| {
                                    if this
                                        .central
                                        .copied_port_row
                                        .as_ref()
                                        .is_some_and(|(cur, _)| *cur == seq)
                                    {
                                        this.central.copied_port_row = None;
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                        }
                    });
                // Servidor de outra máquina: `localhost` lá não é este computador, a linha fica só com o endereço.
                let remote_view = (!self.api.as_ref().is_some_and(|api| api.is_loopback()))
                    .then(|| blocks::without_loopback_urls(snap));
                blocks::render_blocks_filtered(
                    remote_view.as_ref().unwrap_or(snap),
                    &snap.id,
                    move |item| {
                        let is_port = item.badge.as_deref() == Some("porta");
                        if show_containers { !is_port } else { is_port }
                    },
                    Some(tr(if !show_containers {
                        "central_docker_empty_ports"
                    } else if docker_down {
                        "central_docker_unavailable"
                    } else {
                        "central_docker_empty_containers"
                    })),
                    Some((copied_now, on_copy)),
                )
            } else if snap.id == "ci-pipelines" && self.central.ci_filter == CiFilter::Failed {
                blocks::render_blocks_filtered(
                    snap,
                    &snap.id,
                    |item| item.tone == WidgetTone::Bad,
                    Some(tr("central_ci_none_failed")),
                    None,
                )
            } else {
                blocks::render_blocks(snap, &snap.id)
            };
            div()
                .flex_1()
                .flex()
                .flex_col()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .children(sub_bar)
                        .children(rendered_blocks)
                        .when(manual_error, |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(theme::warning())
                                    .child(tr("central_widget_refresh_failed")),
                            )
                        }),
                )
                .children(k8s_picker)
                .into_any_element()
        };

        widget_shell(snap.plugin)
            .child(header)
            .child(widget_body_scroll(&snap.id, body))
            .into_any_element()
    }

    fn render_central_quotas(&self, cx: &mut Context<Self>) -> AnyElement {
        let header = widget_header_draggable(
            "quotas",
            tr("central_widget_quotas"),
            tr("central_source_native"),
            false,
            Some(
                hud_button("central-quotas-open", None, Some(tr("central_quotas_manage")), false, true)
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(settings::Page::Accounts, window, cx)))
                    .into_any_element(),
            ),
            cx,
        );
        let body = match self.central_account_quotas() {
            CentralQuotasState::Loading => div().text_xs().text_color(theme::muted()).child(tr("loading")).into_any_element(),
            CentralQuotasState::Error(err) => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(div().text_xs().text_color(theme::warning()).child(err))
                .child(
                    hud_button("central-quotas-retry", None, Some(tr("retry")), false, true)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_default_account(cx))),
                )
                .into_any_element(),
            CentralQuotasState::Ready(accounts) if accounts.is_empty() => {
                div().text_xs().text_color(theme::muted()).child(tr("central_quotas_empty")).into_any_element()
            }
            CentralQuotasState::Ready(accounts) => {
                let best_id = accounts
                    .iter()
                    .filter_map(|a| a.week_pct().map(|p| (a.id.as_str(), p)))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(id, _)| id.to_owned());
                let count = accounts.len();
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .children(accounts.into_iter().map(|acc| {
                                let is_best = best_id.as_deref() == Some(acc.id.as_str()) && count > 1;
                                render_quota_account_row(&acc, is_best)
                            })),
                    )
                    .child(
                        div()
                            .font_family(theme::MONO)
                            .text_size(px(10.))
                            .text_color(theme::faint())
                            .child(tr("central_quotas_count").replace("{n}", &count.to_string())),
                    )
                    .into_any_element()
            }
        };
        widget_shell(true)
            .child(header)
            .child(widget_body_scroll("quotas", body))
            .into_any_element()
    }

    fn render_central_machine(&self, cx: &mut Context<Self>) -> AnyElement {
        let header = widget_header_draggable(
            "machine",
            tr("central_widget_machine"),
            tr("central_source_native"),
            false,
            Some(
                hud_button("central-machine-open", None, Some(tr("central_machine_open")), false, true)
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(settings::Page::Status, window, cx)))
                    .into_any_element(),
            ),
            cx,
        );
        let body = match self.central_machine_status(cx) {
            CentralMachineState::Loading => div().text_xs().text_color(theme::muted()).child(tr("central_machine_waiting")).into_any_element(),
            CentralMachineState::Error(err) => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(div().text_xs().text_color(theme::warning()).child(err))
                .child(
                    hud_button("central-machine-retry", None, Some(tr("retry")), false, true)
                        .on_click(cx.listener(|this, _, _, cx| this.status_retry(cx))),
                )
                .into_any_element(),
            CentralMachineState::Ready(m) => {
                let colors = super::status::central_band_colors();
                let band_bar = |bands: [f32; 3]| {
                    let sum: f32 = bands.iter().copied().sum();
                    let scale = if sum > 1. { 1. / sum } else { 1. };
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .bg(theme::border().opacity(0.65))
                        .overflow_hidden()
                        .flex()
                        .children(bands.into_iter().zip(colors).filter(|(v, _)| *v > 0.002).map(|(v, color)| {
                            div().h_full().bg(color).w(relative((v * scale).clamp(0., 1.)))
                        }))
                };
                let legend = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .font_family(theme::MONO)
                    .text_size(px(9.5))
                    .text_color(theme::faint())
                    .children([
                        (colors[0], tr("status_pulse_band_hangar")),
                        (colors[1], tr("status_pulse_band_agents")),
                        (colors[2], tr("status_pulse_band_rest")),
                    ].into_iter().map(|(color, label)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(div().size(px(6.)).rounded_full().bg(color))
                            .child(label)
                    }));

                let disk_section = m.disk_pct.map(|pct| {
                    let fill_pct = (pct.clamp(0., 100.) as f32) / 100.;
                    let bar_color = quota_bar_color(pct);
                    let mut details: Vec<String> = vec![
                        tr("central_machine_free").replace("{size}", &m.disk_free),
                    ];
                    if let Some(hg) = &m.disk_hangar {
                        details.push(format!("~/.hangar {hg}"));
                    }
                    if let Some(cache) = &m.disk_cache {
                        details.push(format!("cache {cache}"));
                    }
                    div()
                        .pt(px(10.))
                        .border_t_1()
                        .border_color(theme::border())
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .justify_between()
                                .gap(px(8.))
                                .font_family(theme::MONO)
                                .child(
                                    div()
                                        .flex()
                                        .items_baseline()
                                        .gap(px(6.))
                                        .child(div().text_size(px(10.5)).text_color(theme::faint()).child(tr("central_machine_disk").to_uppercase()))
                                        .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(format!("{} / {}", m.disk_used, m.disk_total))),
                                )
                                .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(bar_color).child(format!("{}%", pct.round()))),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(6.))
                                .rounded_full()
                                .bg(theme::border().opacity(0.65))
                                .overflow_hidden()
                                .child(div().h_full().rounded_full().bg(bar_color).w(relative(fill_pct))),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(10.))
                                .font_family(theme::MONO)
                                .text_size(px(10.))
                                .text_color(theme::muted())
                                .children(details.into_iter().map(|d| div().child(d))),
                        )
                        .when_some(m.tmp_pct, |el, tp| {
                            let tmp_fill = (tp.clamp(0., 100.) as f32) / 100.;
                            let tmp_color = quota_bar_color(tp);
                            el.child(
                                div()
                                    .mt(px(2.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .font_family(theme::MONO)
                                    .text_size(px(10.))
                                    .text_color(theme::faint())
                                    .child(tr("central_machine_tmp"))
                                    .child(
                                        div()
                                            .flex_1()
                                            .h(px(4.))
                                            .rounded_full()
                                            .bg(theme::border().opacity(0.65))
                                            .overflow_hidden()
                                            .child(div().h_full().rounded_full().bg(tmp_color).w(relative(tmp_fill))),
                                    )
                                    .child(div().text_color(theme::muted()).child(format!("{} / {} ({}%)", m.tmp_used, m.tmp_total, tp.round()))),
                            )
                        })
                });

                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(16.))
                                    .child(super::status::central_health_glyph(64., &m.ring_memory, &m.ring_cpu))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_baseline()
                                                            .justify_between()
                                                            .gap(px(6.))
                                                            .font_family(theme::MONO)
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_baseline()
                                                                    .gap(px(6.))
                                                                    .child(div().text_size(px(10.)).text_color(theme::faint()).child(tr("central_machine_cpu")))
                                                                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(m.cpu_value)),
                                                            )
                                                            .child(div().text_size(px(10.)).text_color(theme::muted()).child(m.cpu_total)),
                                                    )
                                                    .child(band_bar(m.cpu_bands)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_baseline()
                                                            .justify_between()
                                                            .gap(px(6.))
                                                            .font_family(theme::MONO)
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_baseline()
                                                                    .gap(px(6.))
                                                                    .child(div().text_size(px(10.)).text_color(theme::faint()).child(tr("central_machine_memory")))
                                                                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(m.mem_value)),
                                                            )
                                                            .child(div().text_size(px(10.)).text_color(theme::muted()).child(format!("{} {}", m.mem_note, m.mem_total))),
                                                    )
                                                    .child(band_bar(m.mem_bands)),
                                            ),
                                    ),
                            )
                            .child(legend),
                    )
                    .children(disk_section)
                    .into_any_element()
            }
        };
        widget_shell(false)
            .child(header)
            .child(widget_body_scroll("machine", body))
            .into_any_element()
    }

    fn render_central_usage(&self, spark_h: f32, cx: &mut Context<Self>) -> AnyElement {
        let header = widget_header_draggable(
            "usage",
            tr("central_widget_usage"),
            tr("central_source_native"),
            false,
            Some(
                hud_button("central-usage-open", None, Some(tr("central_usage_open")), false, true)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_costs(window, cx)))
                    .into_any_element(),
            ),
            cx,
        );
        let body = if self.central.usage_report.loading && self.central.usage_report.value.is_none() {
            let text = self.central.usage_warming.map_or_else(
                || tr("loading"),
                |(read, total)| web_with("home_usage_warming", &[("read", read.to_string()), ("total", total.to_string())]),
            );
            div().text_xs().text_color(theme::muted()).child(text).into_any_element()
        } else {
            match &self.central.usage_report.value {
                Some(Ok(summary)) if summary.sessions == 0. && summary.tokens == 0. => {
                    div().text_xs().text_color(theme::muted()).child(web("home_usage_empty")).into_any_element()
                }
                Some(Ok(summary)) => {
                    let avg_day = if summary.series.is_empty() { 0. } else { summary.tokens / summary.series.len() as f64 };
                    let peak_day = summary.series.iter().copied().fold(0.0_f64, f64::max);
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .font_family(theme::MONO)
                                        .text_size(px(26.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text())
                                        .child(tok(summary.tokens)),
                                )
                                .child(
                                    div()
                                        .font_family(theme::MONO)
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::accent_text())
                                        .child(money2(summary.cost, summary.rate)),
                                ),
                        )
                        .child(sparkline::sparkline(summary.series.clone(), theme::accent(), spark_h))
                        .child(
                            div()
                                .pt(px(6.))
                                .border_t_1()
                                .border_color(theme::border())
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .font_family(theme::MONO)
                                .text_size(px(10.5))
                                .text_color(theme::muted())
                                .child(tr("central_usage_sessions").replace("{n}", &dec(summary.sessions, 0)))
                                .child(tr("central_usage_daily_avg").replace("{v}", &tok(avg_day)))
                                .child(tr("central_usage_peak").replace("{v}", &tok(peak_day))),
                        )
                        .into_any_element()
                }
                Some(Err(err)) => div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(8.))
                    .child(div().text_xs().text_color(theme::warning()).child(err.clone()))
                    .child(
                        hud_button("central-usage-retry", None, Some(tr("retry")), false, true)
                            .on_click(cx.listener(|this, _, _, cx| this.load_central_usage(cx))),
                    )
                    .into_any_element(),
                None => div().text_xs().text_color(theme::muted()).child(tr("loading")).into_any_element(),
            }
        };
        widget_shell(false)
            .child(header)
            .child(widget_body_scroll("usage", body))
            .into_any_element()
    }

    fn render_central_attention_inbox(
        &self,
        live_sessions: &[(String, SessionInfo)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        struct AttentionItem {
            is_review: bool,
            target: sidebar::Target,
            title: String,
            machine: String,
            detail: String,
            badge: String,
        }

        let mut questions: Vec<AttentionItem> = Vec::new();
        for (server_key, session) in live_sessions {
            if session.waits_for_user() {
                let machine = self.machine_tag_of(server_key).name;
                let detail = session
                    .question
                    .as_deref()
                    .map(str::trim)
                    .filter(|q| !q.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| tr("central_attention_question_default"));
                let badge = if session.pending_questions > 1 {
                    format!("{} {}", session.pending_questions, tr("central_attention_badge_questions"))
                } else {
                    tr("central_attention_badge_question")
                };
                questions.push(AttentionItem {
                    is_review: false,
                    target: sidebar::Target::new(server_key, &session.name),
                    title: session.name.clone(),
                    machine,
                    detail,
                    badge,
                });
            }
        }

        let live_set: HashSet<(&str, &str)> = live_sessions
            .iter()
            .map(|(server, session)| (server.as_str(), session.name.as_str()))
            .collect();
        let mut reviews: Vec<(String, AttentionItem)> = Vec::new();
        for (server_key, per_session) in &self.work_reviews {
            let machine = self.machine_tag_of(server_key).name;
            for (sess_name, summary) in per_session {
                if summary.state != WorkReviewState::Waiting
                    || !live_set.contains(&(server_key.as_str(), sess_name.as_str()))
                {
                    continue;
                }
                let badge = summary
                    .badge
                    .as_ref()
                    .map(|b| b.text.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| tr("central_attention_badge_review"));
                reviews.push((
                    summary.updated_at.clone(),
                    AttentionItem {
                        is_review: true,
                        target: sidebar::Target::new(server_key, sess_name),
                        title: sess_name.clone(),
                        machine: machine.clone(),
                        detail: tr("central_attention_review_waiting"),
                        badge,
                    },
                ));
            }
        }
        reviews.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
        let reviews: Vec<AttentionItem> = reviews.into_iter().map(|(_, item)| item).collect();

        let q_count = questions.len();
        let r_count = reviews.len();
        let total_count = q_count + r_count;
        let filter = self.central.attention_filter;

        let header = widget_header_draggable(
            "attention-inbox",
            tr("central_widget_attention_inbox"),
            tr("central_source_native"),
            false,
            Some(
                hud_button("central-att-open-rev", None, Some(tr("central_attention_open_reviews")), false, true)
                    .on_click(cx.listener(|this, _, window, cx| this.open_reviews(window, cx)))
                    .into_any_element(),
            ),
            cx,
        );

        let filter_bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(
                hud_button(
                    "central-att-all",
                    None,
                    Some(format!("{} ({total_count})", tr("central_filter_all"))),
                    filter == AttentionFilter::All,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.central.attention_filter = AttentionFilter::All;
                    cx.notify();
                })),
            )
            .child(
                hud_button(
                    "central-att-q",
                    None,
                    Some(format!("{} ({q_count})", tr("central_attention_questions"))),
                    filter == AttentionFilter::Questions,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.central.attention_filter = AttentionFilter::Questions;
                    cx.notify();
                })),
            )
            .child(
                hud_button(
                    "central-att-r",
                    None,
                    Some(format!("{} ({r_count})", tr("central_attention_reviews"))),
                    filter == AttentionFilter::Reviews,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.central.attention_filter = AttentionFilter::Reviews;
                    cx.notify();
                })),
            );

        // A altura do cartão limita a área visível; o resto se alcança pela rolagem, nunca some da lista.
        let shown: Vec<AttentionItem> = match filter {
            AttentionFilter::All => questions.into_iter().chain(reviews).collect(),
            AttentionFilter::Questions => questions,
            AttentionFilter::Reviews => reviews,
        };
        let empty_text = tr(if total_count == 0 { "central_attention_empty" } else { "central_attention_empty_filter" });

        let list_area = if shown.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(5.))
                .bg(theme::inset())
                .border_1()
                .border_color(theme::border())
                .when(total_count == 0, |el| el.child(div().size(px(8.)).rounded_full().bg(theme::success())))
                .child(div().text_xs().text_color(theme::muted()).child(empty_text))
                .into_any_element()
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.))
                .children(shown.into_iter().enumerate().map(|(idx, item)| {
                    let accent = if item.is_review { theme::accent() } else { theme::warning() };
                    let target = item.target;
                    let is_review = item.is_review;
                    div()
                        .id(SharedString::from(format!("central-att-item-{idx}")))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(5.))
                        .bg(theme::inset())
                        .border_1()
                        .border_color(theme::border())
                        .cursor_pointer()
                        .hover(|s| s.border_color(theme::border_strong()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if is_review {
                                this.open_work_review(&target, window, cx);
                            } else {
                                let _ = this.select_target(&target, window, cx);
                            }
                        }))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(accent))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::text())
                                                .child(item.title),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .font_family(theme::MONO)
                                        .text_size(px(10.))
                                        .text_color(theme::faint())
                                        .child(div().flex_shrink_0().text_color(theme::muted()).child(item.machine))
                                        .child(div().min_w_0().truncate().child(item.detail)),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(accent.opacity(0.14))
                                .border_1()
                                .border_color(accent.opacity(0.38))
                                .font_family(theme::MONO)
                                .text_size(px(9.5))
                                .text_color(accent)
                                .whitespace_nowrap()
                                .child(item.badge),
                        )
                }))
                .into_any_element()
        };

        let body = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(filter_bar)
            .child(list_area)
            .into_any_element();

        widget_shell(false)
            .child(header)
            .child(widget_body_scroll("attention-inbox", body))
            .into_any_element()
    }

    fn render_central_usage_breakdown(&self, row_span: usize, cx: &mut Context<Self>) -> AnyElement {
        let projects_tab = self.central.breakdown_tab == BreakdownTab::Projects;
        let header = widget_header_draggable(
            "usage-breakdown",
            tr("central_widget_usage_breakdown"),
            tr("central_source_native"),
            false,
            Some(
                hud_button("central-bd-costs", None, Some(tr("central_usage_open")), false, true)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_costs(window, cx)))
                    .into_any_element(),
            ),
            cx,
        );
        let tab_bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(
                hud_button("central-bd-projects", None, Some(tr("central_breakdown_projects")), projects_tab, true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.central.breakdown_tab = BreakdownTab::Projects;
                        cx.notify();
                    })),
            )
            .child(
                hud_button("central-bd-agents", None, Some(tr("central_breakdown_agents")), !projects_tab, true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.central.breakdown_tab = BreakdownTab::Agents;
                        cx.notify();
                    })),
            );
        let max_rows = match row_span {
            1 => 3,
            2 => 5,
            3 => 8,
            _ => 10,
        };
        let body = if self.central.usage_report.loading && self.central.usage_report.value.is_none() {
            let text = self.central.usage_warming.map_or_else(
                || tr("loading"),
                |(read, total)| web_with("home_usage_warming", &[("read", read.to_string()), ("total", total.to_string())]),
            );
            div().text_xs().text_color(theme::muted()).child(text).into_any_element()
        } else {
            match &self.central.usage_report.value {
                Some(Ok(summary)) if !summary.breakdown => div()
                    .text_xs()
                    .text_color(theme::muted())
                    .child(tr("central_breakdown_needs_update"))
                    .into_any_element(),
                Some(Ok(summary)) => {
                    let rows = if projects_tab { &summary.by_project } else { &summary.by_source };
                    let displayed: Vec<&BreakdownRow> = rows.iter().take(max_rows).collect();
                    if displayed.is_empty() {
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(tab_bar)
                            .child(div().text_xs().text_color(theme::muted()).child(web("home_usage_empty")))
                            .into_any_element()
                    } else {
                        // Usa uma única unidade em todas as barras: custo só quando todas as linhas exibidas são tarifadas.
                        let use_cost = displayed.iter().all(|r| r.cost > 0.);
                        let max_val = displayed
                            .iter()
                            .map(|r| if use_cost { r.cost } else { r.tokens })
                            .fold(0.0_f64, f64::max)
                            .max(1e-9);
                        let delta_text = summary.prev_cost.and_then(|prev| {
                            if prev <= 0. {
                                return None;
                            }
                            let pct = (summary.cost - prev) / prev * 100.;
                            let sign = if pct >= 0. { "+" } else { "" };
                            Some(
                                tr("central_breakdown_delta")
                                    .replace("{v}", &format!("{sign}{}%", dec(pct, 0))),
                            )
                        }).or_else(|| {
                            summary.prev_tokens.and_then(|prev| {
                                if prev <= 0. {
                                    return None;
                                }
                                let pct = (summary.tokens - prev) / prev * 100.;
                                let sign = if pct >= 0. { "+" } else { "" };
                                Some(
                                    tr("central_breakdown_delta")
                                        .replace("{v}", &format!("{sign}{}%", dec(pct, 0))),
                                )
                            })
                        });
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .child(tab_bar)
                                    .children(displayed.into_iter().enumerate().map(|(idx, row)| {
                                        let metric = if use_cost { row.cost } else { row.tokens };
                                        let fill = (metric / max_val).clamp(0.04, 1.0) as f32;
                                        let color = if projects_tab {
                                            cost_chart((idx % 4) + 1)
                                        } else {
                                            source_color(&row.key)
                                        };
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_baseline()
                                                    .justify_between()
                                                    .gap(px(8.))
                                                    .font_family(theme::MONO)
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .flex_1()
                                                            .truncate()
                                                            .text_xs()
                                                            .text_color(theme::text())
                                                            .child(row.label.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(8.))
                                                            .text_size(px(10.5))
                                                            .child(div().text_color(theme::muted()).child(tok(row.tokens)))
                                                            .child(
                                                                div()
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(color)
                                                                    .child(money2(row.cost, summary.rate)),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(px(5.))
                                                    .rounded_full()
                                                    .bg(theme::border().opacity(0.65))
                                                    .overflow_hidden()
                                                    .child(div().h_full().rounded_full().bg(color).w(relative(fill))),
                                            )
                                    })),
                            )
                            .child(
                                div()
                                    .pt(px(6.))
                                    .border_t_1()
                                    .border_color(theme::border())
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .font_family(theme::MONO)
                                    .text_size(px(10.5))
                                    .text_color(theme::muted())
                                    .child(format!("7d · {}", money2(summary.cost, summary.rate)))
                                    .when_some(delta_text, |el, delta| {
                                        el.child(div().text_color(theme::accent_text()).child(delta))
                                    }),
                            )
                            .into_any_element()
                    }
                }
                Some(Err(err)) => div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(8.))
                    .child(div().text_xs().text_color(theme::warning()).child(err.clone()))
                    .child(
                        hud_button("central-bd-retry", None, Some(tr("retry")), false, true)
                            .on_click(cx.listener(|this, _, _, cx| this.load_central_usage(cx))),
                    )
                    .into_any_element(),
                None => div().text_xs().text_color(theme::muted()).child(tr("loading")).into_any_element(),
            }
        };
        widget_shell(false)
            .child(header)
            .child(widget_body_scroll("usage-breakdown", body))
            .into_any_element()
    }

    fn render_central_fleet(
        &self,
        machines: &[FleetMachine],
        live_sessions: &[(String, SessionInfo)],
        row_span: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let header = widget_header_draggable(
            "fleet",
            tr("central_widget_fleet"),
            tr("central_source_native"),
            false,
            None,
            cx,
        );
        let max_sessions = match row_span {
            1 => 3,
            2 => 6,
            3 => 10,
            _ => 14,
        };
        let body = if machines.is_empty() {
            div().text_xs().text_color(theme::muted()).child(tr("central_fleet_empty")).into_any_element()
        } else {
            let active_list: Vec<_> = live_sessions.iter().take(max_sessions).enumerate().collect();
            div()
                .flex_1()
                .flex()
                .flex_col()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .children(machines.iter().map(|m| {
                            let dot_color = if !m.online {
                                theme::danger()
                            } else if m.waiting > 0 {
                                theme::warning()
                            } else if m.working > 0 {
                                theme::accent()
                            } else {
                                theme::success()
                            };
                            let detail = if !m.online {
                                tr("central_fleet_offline")
                            } else if m.waiting > 0 {
                                tr("central_fleet_waiting").replace("{n}", &m.waiting.to_string())
                            } else if m.working > 0 {
                                tr("central_fleet_working").replace("{n}", &m.working.to_string())
                            } else {
                                tr("central_fleet_idle").replace("{n}", &m.idle.to_string())
                            };
                            div()
                                .px(px(10.))
                                .py(px(7.))
                                .rounded_md()
                                .bg(theme::inset())
                                .border_1()
                                .border_color(theme::border())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.))
                                        .child(div().size(px(7.)).rounded_full().flex_shrink_0().bg(dot_color))
                                        .child(div().min_w_0().truncate().font_family(theme::MONO).text_xs().text_color(theme::text()).child(m.name.clone())),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_family(theme::MONO)
                                        .text_size(px(10.5))
                                        .text_color(if m.online { theme::muted() } else { theme::danger() })
                                        .child(detail),
                                )
                        })),
                )
                .when(!active_list.is_empty(), |el| {
                    el.child(
                        div()
                            .pt(px(8.))
                            .border_t_1()
                            .border_color(theme::border())
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .font_family(theme::MONO)
                                    .text_size(px(10.))
                                    .text_color(theme::faint())
                                    .child(tr("central_fleet_sessions_title").to_uppercase()),
                            )
                            .children(active_list.into_iter().map(|(idx, (server_key, session))| {
                                let dot = match session.shown_state() {
                                    "awaiting_input" => theme::warning(),
                                    "working" => theme::accent(),
                                    _ => theme::faint(),
                                };
                                let machine = self.machine_tag_of(server_key).name;
                                let target = sidebar::Target { server: server_key.clone(), name: session.name.clone() };
                                div()
                                    .id(SharedString::from(format!("central-fleet-sess-{idx}")))
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::inset()))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select_target(&target, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(div().size(px(6.)).rounded_full().flex_shrink_0().bg(dot))
                                            .child(div().min_w_0().truncate().font_family(theme::MONO).text_size(px(11.)).text_color(theme::text()).child(session.name.clone())),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(theme::MONO)
                                            .text_size(px(10.))
                                            .text_color(theme::faint())
                                            .child(machine),
                                    )
                            })),
                    )
                })
                .into_any_element()
        };
        widget_shell(false)
            .child(header)
            .child(widget_body_scroll("fleet", body))
            .into_any_element()
    }

    fn render_central_scheduled(&mut self, window: &mut Window, row_span: usize, cx: &mut Context<Self>) -> AnyElement {
        let header = widget_header_draggable(
            "scheduled",
            tr("central_widget_scheduled"),
            tr("central_source_native"),
            false,
            Some(
                hud_button("central-sched-all", None, Some(tr("central_scheduled_open")), false, true)
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(settings::Page::Scheduled, window, cx)))
                    .into_any_element(),
            ),
            cx,
        );
        let max_tasks = match row_span {
            1 => 2,
            2 => 5,
            3 => 8,
            _ => 12,
        };
        let body = match self.central_scheduled_state(window, cx) {
            CentralScheduledState::Loading => div().text_xs().text_color(theme::muted()).child(tr("loading")).into_any_element(),
            CentralScheduledState::Error(err) => div().text_xs().text_color(theme::warning()).child(err).into_any_element(),
            CentralScheduledState::Ready(items) if items.is_empty() => div()
                .flex_1()
                .flex()
                .flex_col()
                .justify_center()
                .items_start()
                .gap(px(10.))
                .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("central_scheduled_empty")))
                .child(
                    hud_button("central-sched-add-empty", Some(IconName::Plus), Some(tr("central_scheduled_add")), false, false)
                        .on_click(cx.listener(|this, _, window, cx| this.open_central_schedule(window, cx))),
                )
                .into_any_element(),
            CentralScheduledState::Ready(items) => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .children(items.into_iter().take(max_tasks).map(|item| {
                            let right = if !item.enabled {
                                tr("central_scheduled_paused")
                            } else {
                                item.next_run.unwrap_or_else(|| "—".into())
                            };
                            div()
                                .px(px(8.))
                                .py(px(5.))
                                .rounded_md()
                                .bg(theme::inset())
                                .border_1()
                                .border_color(theme::border())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .font_family(theme::MONO)
                                        .text_xs()
                                        .text_color(if item.enabled { theme::text() } else { theme::faint() })
                                        .child(item.name),
                                )
                                .child(div().flex_shrink_0().font_family(theme::MONO).text_size(px(10.5)).text_color(theme::muted()).child(right))
                        })),
                )
                .child(
                    hud_button("central-sched-add", Some(IconName::Plus), Some(tr("central_scheduled_add")), false, true)
                        .on_click(cx.listener(|this, _, window, cx| this.open_central_schedule(window, cx))),
                )
                .into_any_element(),
        };
        widget_shell(false)
            .child(header)
            .child(widget_body_scroll("scheduled", body))
            .into_any_element()
    }
}

fn config_unread_text(resp: &CentralWidgetsResponse) -> Option<String> {
    resp.config_error.as_ref().map(|reason| tr("central_config_unread").replace("{reason}", reason))
}

fn apply_config_reply_to_response(resp: &mut CentralWidgetsResponse, cfg: &CentralConfigReply) {
    resp.k8s_selected = cfg.k8s_selected.clone();
    resp.trending_since = cfg.trending_since.clone();
    resp.widget_order = cfg.widget_order.clone();
    resp.hidden_widgets = cfg.hidden_widgets.clone();
    resp.widget_spans = cfg.widget_spans.clone();
    resp.grid_columns = cfg.grid_columns;
    resp.active_profile_id = cfg.active_profile_id.clone();
    resp.profiles = cfg.profiles.clone();
    resp.native_visibility_migrated = cfg.native_visibility_migrated;
}

fn is_profile_switch_or_mutation(patch: &CentralConfigPatch) -> bool {
    patch.active_profile_id.is_some()
        || patch.create_profile.is_some()
        || patch.rename_profile.is_some()
        || patch.delete_profile.is_some()
}

fn is_structural_profile_patch(patch: &CentralConfigPatch) -> bool {
    is_profile_switch_or_mutation(patch) || patch.reset_layout == Some(true)
}

fn is_shortcut_patch(patch: &CentralConfigPatch) -> bool {
    patch.add_shortcut.is_some() || patch.remove_shortcut.is_some()
}

fn merge_field_patch(dst: &mut CentralConfigPatch, src: CentralConfigPatch) {
    if src.k8s_selected.is_some() {
        dst.k8s_selected = src.k8s_selected;
    }
    if src.trending_since.is_some() {
        dst.trending_since = src.trending_since;
    }
    if src.widget_order.is_some() {
        dst.widget_order = src.widget_order;
    }
    if src.hidden_widgets.is_some() {
        dst.hidden_widgets = src.hidden_widgets;
    }
    if src.widget_spans.is_some() {
        dst.widget_spans = src.widget_spans;
    }
    if src.grid_columns.is_some() {
        dst.grid_columns = src.grid_columns;
    }
    if src.native_visibility_migrated.is_some() {
        dst.native_visibility_migrated = src.native_visibility_migrated;
    }
}

fn native_widget_enabled(widgets: CentralWidgets, id: &str) -> bool {
    match id {
        "quotas" => widgets.quotas,
        "machine" => widgets.machine,
        "attention-inbox" => widgets.attention_inbox,
        "usage" => widgets.usage,
        "usage-breakdown" => widgets.usage_breakdown,
        "git-worktrees" => widgets.git_worktrees,
        "docker-ports" => widgets.docker_ports,
        "ci-pipelines" => widgets.ci_pipelines,
        "fleet" => widgets.fleet,
        "scheduled" => widgets.scheduled,
        "github-trending" => widgets.github_trending,
        "github-activity" => widgets.github_activity,
        "gitlab-activity" => widgets.gitlab_activity,
        "kubernetes" => widgets.kubernetes,
        "memory-map" => widgets.memory_map,
        _ => true,
    }
}

fn central_widgets_from_hidden(hidden: &[String]) -> CentralWidgets {
    let shown = |id: &str| !hidden.iter().any(|h| h == id);
    CentralWidgets {
        quotas: shown("quotas"),
        machine: shown("machine"),
        attention_inbox: shown("attention-inbox"),
        usage: shown("usage"),
        usage_breakdown: shown("usage-breakdown"),
        git_worktrees: shown("git-worktrees"),
        docker_ports: shown("docker-ports"),
        ci_pipelines: shown("ci-pipelines"),
        fleet: shown("fleet"),
        scheduled: shown("scheduled"),
        github_trending: shown("github-trending"),
        github_activity: shown("github-activity"),
        gitlab_activity: shown("gitlab-activity"),
        kubernetes: shown("kubernetes"),
        memory_map: shown("memory-map"),
    }
}

fn widget_body_scroll(id: &str, body: AnyElement) -> AnyElement {
    div()
        .id(SharedString::from(format!("central-card-body-{id}")))
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .pr(px(2.))
        .flex()
        .flex_col()
        .child(body)
        .into_any_element()
}

pub(crate) fn hud_card(corner_accent: Option<Hsla>, is_hero: bool) -> Div {
    let radius = px(if is_hero { 8. } else { 6. });
    let corner_size = px(if is_hero { 10. } else { 7. });
    let corner_color = corner_accent.unwrap_or_else(theme::border_strong);
    let border_color = if is_hero { theme::border_strong() } else { theme::border() };

    div()
        .relative()
        .rounded(radius)
        .bg(theme::boxed())
        .border_1()
        .border_color(border_color)
        // Cantos HUD em "L" no topo esquerdo e base direita, no estilo do mock.
        .child(
            div()
                .absolute()
                .top(px(-1.))
                .left(px(-1.))
                .size(corner_size)
                .rounded_tl(radius)
                .border_t(px(1.5))
                .border_l(px(1.5))
                .border_color(corner_color),
        )
        .child(
            div()
                .absolute()
                .bottom(px(-1.))
                .right(px(-1.))
                .size(corner_size)
                .rounded_br(radius)
                .border_b(px(1.5))
                .border_r(px(1.5))
                .border_color(corner_color),
        )
}

fn widget_shell(featured: bool) -> Div {
    let corner = featured.then(|| theme::accent().opacity(0.60));
    hud_card(corner, false)
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
}

fn hud_tag(label: String, accent: bool) -> Div {
    div()
        .px(px(6.))
        .py(px(1.5))
        .rounded(px(4.))
        .border_1()
        .border_color(if accent { theme::accent().opacity(0.4) } else { theme::border() })
        .font_family(theme::MONO)
        .text_size(px(9.5))
        .text_color(if accent { theme::accent_text() } else { theme::faint() })
        .child(label)
}

/// A mudança cabe no que o servidor guarda: a última posição alterada fica abaixo do limite da ordem.
fn order_change_fits(before: &[String], after: &[String], limit: usize) -> bool {
    (0..before.len().max(after.len()))
        .rev()
        .find(|&i| before.get(i) != after.get(i))
        .is_none_or(|last| last < limit)
}

fn merge_widget_order(saved: &[String], available: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(available.len());
    for id in saved {
        if available.contains(id) && !out.contains(id) {
            out.push(id.clone());
        }
    }
    for id in available {
        if !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

fn render_k8s_context_picker(
    contexts: &[K8sContextOption],
    selected: &[String],
    cx: &mut Context<Hangar>,
) -> Div {
    div()
        .pt(px(8.))
        .border_t_1()
        .border_color(theme::border())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .font_family(theme::MONO)
                .text_size(px(9.5))
                .text_color(theme::faint())
                .child(tr("central_k8s_pick").to_uppercase()),
        )
        .map(|el| {
            // Inclui contextos selecionados anteriormente mesmo se foram removidos do kubeconfig,
            // permitindo desmarcá-los para liberar a vaga.
            let mut names: Vec<String> = contexts.iter().map(|c| c.name.clone()).collect();
            for sel in selected {
                if !names.contains(sel) {
                    names.push(sel.clone());
                }
            }
            if names.is_empty() {
                el.child(div().text_xs().text_color(theme::muted()).child(tr("central_k8s_no_contexts")))
            } else {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(names.into_iter().enumerate().map(|(idx, name)| {
                            let active = selected.iter().any(|s| s == &name);
                            let click_name = name.clone();
                            hud_button(
                                SharedString::from(format!("central-k8s-ctx-{idx}")),
                                None,
                                Some(name),
                                active,
                                true,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_central_k8s_context(click_name.clone(), cx);
                            }))
                        })),
                )
            }
        })
}

fn widget_header_draggable(
    id: &str,
    title: String,
    source: String,
    accent_tag: bool,
    trailing: Option<AnyElement>,
    cx: &mut Context<Hangar>,
) -> Div {
    let drag_tip = tr("central_drag_tip");
    let weak = cx.entity().downgrade();
    let drag_payload = CentralCardDrag {
        id: id.to_owned(),
        title: title.clone(),
    };
    let grip = div()
        .id(SharedString::from(format!("central-drag-{id}")))
        .flex_shrink_0()
        .p(px(2.))
        .rounded(px(4.))
        .cursor_grab()
        .hover(|s| s.bg(theme::hover()))
        .tooltip(move |w, cx| {
            gpui_kit::component::tooltip::Tooltip::new(drag_tip.clone()).build(w, cx)
        })
        .child(chrome::small_icon(IconName::GripVertical, 12., theme::faint()))
        .on_drag(drag_payload, move |drag, _, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.central.dragged_id = Some(drag.id.clone());
                this.central.drag_over_id = None;
                cx.notify();
            });
            cx.new(|_| CentralCardDragGhost {
                title: drag.title.clone(),
            })
        });

    div()
        .pb(px(6.))
        .border_b_1()
        .border_color(theme::border())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(grip)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::MONO)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child(title.to_uppercase()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .children(trailing)
                .child(hud_tag(source, accent_tag)),
        )
}

fn quota_bar_color(pct: f64) -> Hsla {
    if pct >= 90. {
        theme::danger()
    } else if pct >= 75. {
        theme::warning()
    } else if pct <= 30. {
        theme::success()
    } else {
        theme::accent()
    }
}

fn render_quota_account_row(acc: &CentralAccountQuota, is_best: bool) -> Div {
    let fill_pct = acc.pct_7d.unwrap_or(0.).clamp(0., 100.) as f32 / 100.;
    let bar_color = acc.pct_7d.map_or_else(theme::faint, quota_bar_color);
    let pct_text = acc.pct_7d.map(|p| format!("{}%", p.round())).unwrap_or_else(|| "—".into());
    let reset_text = acc.reset_days.clone().unwrap_or_else(|| "—".into());

    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(chrome::provider_glyph(&acc.kind, 12.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text())
                                .child(acc.name.clone()),
                        )
                        .when(acc.active, |el| el.child(hud_tag(tr("central_quotas_active"), true))),
                )
                .when(is_best, |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .font_family(theme::MONO)
                            .text_size(px(10.))
                            .text_color(theme::success())
                            .child(tr("central_quotas_most_free")),
                    )
                }),
        )
        .map(|el| match &acc.note {
            Some(note) if acc.pct_7d.is_none() => {
                el.child(div().text_size(px(10.5)).text_color(theme::muted()).child(note.clone()))
            }
            _ => el.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_family(theme::MONO)
                    .text_size(px(10.5))
                    .text_color(theme::faint())
                    .child(div().min_w(px(18.)).flex_shrink_0().child(acc.window_label.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(60.))
                            .h(px(6.))
                            .rounded_full()
                            .bg(theme::border().opacity(0.65))
                            .overflow_hidden()
                            .child(div().h_full().rounded_full().bg(bar_color).w(relative(fill_pct))),
                    )
                    .child(div().w(px(36.)).flex_shrink_0().text_right().whitespace_nowrap().text_color(theme::text()).child(pct_text))
                    .child(div().w(px(94.)).flex_shrink_0().text_right().whitespace_nowrap().text_color(theme::muted()).child(reset_text)),
            ),
        })
}

#[cfg(test)]
mod tests {
    use super::{
        CentralConfigPatch, DEFAULT_WIDGET_ORDER, WeekUsage, central_widgets_from_hidden,
        config_unread_text, merge_field_patch, merge_widget_order, order_change_fits,
    };
    use hangar_api::central::WidgetSpan;
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn unread_config_says_why_and_older_servers_say_nothing() {
        let read = |body| config_unread_text(&serde_json::from_value(body).unwrap());
        assert!(read(json!({"config_error": "central.json: linha 3"})).is_some_and(|text| text.contains("central.json: linha 3")));
        assert_eq!(read(json!({})), None);
    }

    #[test]
    fn central_widgets_from_hidden_reflects_profile_visibility() {
        let hidden = vec![
            "usage".to_owned(),
            "kubernetes".to_owned(),
            "docker-ports".to_owned(),
            "memory-map".to_owned(),
            "connector:a:b".to_owned(),
        ];
        let w = central_widgets_from_hidden(&hidden);
        assert!(w.quotas);
        assert!(w.machine);
        assert!(w.attention_inbox);
        assert!(!w.usage);
        assert!(w.usage_breakdown);
        assert!(w.git_worktrees);
        assert!(!w.docker_ports);
        assert!(w.ci_pipelines);
        assert!(!w.kubernetes);
        assert!(!w.memory_map);
        assert!(w.fleet);
    }

    #[test]
    fn week_usage_parses_breakdown_by_project_source_and_previous_week() {
        let payload = json!({
            "applied": { "period": "7d" },
            "totals": { "input": 1000.0, "output": 500.0, "cost": 12.5, "sessions": 4.0 },
            "by_day": [],
            "by_project": [
                { "key": "/repo/beta", "input": 300.0, "output": 100.0, "cost": 2.5 },
                { "key": "/repo/alpha", "input": 700.0, "output": 400.0, "cost": 10.0 }
            ],
            "by_source": [
                { "key": "codex", "input": 400.0, "output": 100.0, "cost": 3.0 },
                { "key": "claude", "input": 600.0, "output": 400.0, "cost": 9.5 }
            ],
            "anterior": { "input": 800.0, "output": 200.0, "cost": 10.0 }
        });
        let parsed = WeekUsage::parse(payload).expect("deveria parsear 7d");
        assert_eq!(parsed.by_project.len(), 2);
        assert_eq!(parsed.by_project[0].label, "alpha");
        assert_eq!(parsed.by_source.len(), 2);
        assert_eq!(parsed.by_source[0].key, "claude");
        assert_eq!(parsed.prev_cost, Some(10.0));
        assert_eq!(parsed.prev_tokens, Some(1000.0));
    }

    #[test]
    fn merge_field_patch_coalesces_bento_spans_and_columns() {
        let mut a = CentralConfigPatch {
            grid_columns: Some(6),
            ..Default::default()
        };
        let mut spans = BTreeMap::new();
        spans.insert("usage".to_owned(), WidgetSpan::new(4, 3));
        merge_field_patch(
            &mut a,
            CentralConfigPatch {
                widget_spans: Some(spans.clone()),
                ..Default::default()
            },
        );
        assert_eq!(a.grid_columns, Some(6));
        assert_eq!(a.widget_spans, Some(spans));
    }

    #[test]
    fn order_change_beyond_the_saved_limit_is_refused() {
        let ids = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let before = ids(&["a", "b", "c", "d"]);
        assert!(order_change_fits(&before, &ids(&["b", "a", "c", "d"]), 3));
        assert!(!order_change_fits(&before, &ids(&["a", "b", "d", "c"]), 3));
        assert!(order_change_fits(&before, &before, 3));
    }

    #[test]
    fn merge_widget_order_preserves_custom_and_external_widgets() {
        let mut available: Vec<String> = DEFAULT_WIDGET_ORDER.iter().map(|&s| s.to_owned()).collect();
        available.push("connector:notes:recent".to_owned());
        let saved = vec![
            "connector:notes:recent".to_owned(),
            "kubernetes".to_owned(),
            "unknown".to_owned(),
            "quotas".to_owned(),
            "kubernetes".to_owned(),
        ];
        let merged = merge_widget_order(&saved, &available);
        assert_eq!(merged[0], "connector:notes:recent");
        assert_eq!(merged[1], "kubernetes");
        assert_eq!(merged[2], "quotas");
        assert_eq!(merged.len(), available.len());
    }

    #[test]
    fn week_usage_rejects_unapplied_period() {
        let payload = json!({
            "applied": { "period": "all" },
            "totals": { "input": 10.0, "output": 5.0, "cost": 1.0, "sessions": 2.0 },
            "by_day": []
        });
        assert!(WeekUsage::parse(payload).is_err());
    }

    #[test]
    fn empty_ready_snapshot_and_empty_plugin_list_have_no_visible_content() {
        use hangar_api::central::{WidgetBlock, WidgetTone};
        assert!(!super::blocks::has_visible_content(&[]));
        assert!(!super::blocks::has_visible_content(&[
            WidgetBlock::List { items: Vec::new() },
            WidgetBlock::Meters { items: Vec::new() },
            WidgetBlock::StatusGrid { items: Vec::new() },
        ]));
        assert!(super::blocks::has_visible_content(&[WidgetBlock::Notice {
            text: "ok".into(),
            tone: WidgetTone::Neutral,
        }]));
        let spark = |secondary: Option<&str>| WidgetBlock::MetricSpark {
            value: String::new(),
            secondary: secondary.map(str::to_owned),
            series: Vec::new(),
            footer: Vec::new(),
        };
        assert!(super::blocks::has_visible_content(&[spark(Some("Saudável"))]));
        assert!(!super::blocks::has_visible_content(&[spark(Some("  ")), spark(None)]));
    }
}
