//! Tela inicial Central (Beta): layout HUD modular com logo Túnel 3D do Hangar e widgets nativos configuráveis.
//! Só entra quando ligada em Configurações › Beta (`appearance::get().central_beta`); desligada, a tela inicial
//! continua sendo a de sempre.
mod blocks;
mod clock;
mod sparkline;
mod tunnel_logo;

use super::accounts::{CentralAccountQuota, CentralQuotasState};
use super::costs::{Report, dec, money2, tok, web, web_with};
use super::device::Remote;
use super::scheduled::CentralScheduledState;
use super::status::CentralMachineState;
use super::*;
use crate::appearance::CentralWidgets;
use blocks::hud_button;
use chrono::{Duration as ChronoDuration, Local, NaiveDate};
use gpui_kit::component::switch::Switch;
use hangar_api::central::{
    CentralConfigPatch, CentralWidgetsResponse, K8sContextOption, WidgetSnapshot, WidgetStatus,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use tunnel_logo::{TunnelLogo, TunnelLook};

/// Peças reutilizadas pelas animações de novidade (`src/news/central_*.rs`).
pub(crate) mod parts {
    pub(crate) use super::blocks::{hud_button, render_blocks};
    pub(crate) use super::hud_card;
    pub(crate) use super::sparkline::sparkline;
    pub(crate) use super::tunnel_logo::{TunnelLogo, TunnelLook};
}

/// Tempo de cache do resumo de 7 dias na Central antes de reler do servidor.
const USAGE_TTL: Duration = Duration::from_secs(60);
/// Intervalo mínimo entre revalidações automáticas dos widgets remotos com a Central aberta.
const REMOTE_MIN_REFRESH: Duration = Duration::from_secs(45);

const DEFAULT_WIDGET_ORDER: [&str; 9] = [
    "quotas",
    "machine",
    "usage",
    "github-trending",
    "github-activity",
    "gitlab-activity",
    "kubernetes",
    "fleet",
    "scheduled",
];

#[derive(Default)]
pub(super) struct Central {
    catalog_open: bool,
    quick_input: Option<(Entity<InputState>, Subscription)>,
    usage_connection: Option<u64>,
    usage_report: Remote<WeekUsage>,
    usage_warming: Option<(u64, u64)>,
    usage_tries: u32,
    usage_refreshed_at: Option<Instant>,
    accounts_loaded_conn: Option<u64>,
    scheduled_loaded_conn: Option<u64>,
    remote_widgets: Remote<CentralWidgetsResponse>,
    remote_last_ok: Option<CentralWidgetsResponse>,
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
    pending_config_patch: Option<CentralConfigPatch>,
    pending_config_refreshes: Vec<&'static str>,
    local_k8s_selected: Option<Vec<String>>,
    local_trending_since: Option<String>,
    local_widget_order: Option<Vec<String>>,
    local_hidden_widgets: Option<Vec<String>>,
}

struct WeekUsage {
    tokens: f64,
    cost: f64,
    sessions: f64,
    rate: Option<f64>,
    series: Vec<f64>,
}

impl WeekUsage {
    fn parse(value: Value) -> Result<Self, String> {
        if !value.get("totals").is_some_and(Value::is_object) {
            return Err(tr("invalid_response"));
        }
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
        Ok(Self {
            tokens: report.totals.raw(),
            cost: report.totals.cost,
            sessions: report.totals.sessions,
            rate: report.usd_brl,
            series,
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
        if self.mission.open { self.close_mission(window, cx); }
        self.go_home(window, cx);
    }

    /// Devolve o texto enviado ao campo rápido da Central quando a criação falha (sem perder o que foi digitado).
    pub(super) fn restore_central_quick(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((input, _)) = self.central.quick_input.as_ref()
            && input.read(cx).value().is_empty()
        {
            input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        }
    }

    fn central_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.central.usage_connection != Some(self.connection) {
            self.central.usage_connection = Some(self.connection);
            self.central.usage_report.reset();
            self.central.usage_warming = None;
            self.central.usage_refreshed_at = None;
            self.central.remote_widgets.reset();
            self.central.remote_last_ok = None;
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
            self.central.pending_config_patch = None;
            self.central.pending_config_refreshes.clear();
            self.central.local_k8s_selected = None;
            self.central.local_trending_since = None;
            self.central.local_widget_order = None;
            self.central.local_hidden_widgets = None;
        }
        let widgets = appearance::get().central_widgets;
        if widgets.usage {
            let stale = self.central.usage_refreshed_at.is_some_and(|at| at.elapsed() >= USAGE_TTL);
            if self.api.is_some() && (self.central.usage_report.value.is_none() || stale) && !self.central.usage_report.loading {
                self.load_central_usage(cx);
            }
        }
        if widgets.quotas && self.central.accounts_loaded_conn != Some(self.connection) && self.api.is_some() {
            self.central.accounts_loaded_conn = Some(self.connection);
            self.refresh_default_account(cx);
        }
        if widgets.scheduled && self.central.scheduled_loaded_conn != Some(self.connection) && self.api.is_some() {
            self.central.scheduled_loaded_conn = Some(self.connection);
            self.scheduled_opened(cx);
        }
        let wanted_remote = remote_widget_ids(widgets);
        let sig = wanted_remote.join(",");
        let remote_stale = self.central.remote_refreshed_at.is_some_and(|at| at.elapsed() >= REMOTE_MIN_REFRESH);
        if self.api.is_some() && !self.central.remote_widgets.loading {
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
        if self.central.quick_input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("central_quick_placeholder")));
            let sub = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_central_quick(window, cx);
                }
            });
            self.central.quick_input = Some((input, sub));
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
                let merged = result.map(|mut incoming| {
                    // Preserva mutações locais que aconteceram enquanto o GET estava em voo.
                    if this.central.remote_config_seq != start_cfg_seq || this.central.config_put_in_flight {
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
                    } else {
                        this.central.local_k8s_selected = None;
                        this.central.local_trending_since = None;
                        this.central.local_widget_order = None;
                        this.central.local_hidden_widgets = None;
                    }
                    // Valida geração de configuração por widget e evita regressão por GET atrasado.
                    let trending_stale_gen = this.central.remote_trending_cfg_seq != start_trending_seq;
                    let k8s_stale_gen = this.central.remote_k8s_cfg_seq != start_k8s_seq;
                    if let Some(prev) = &this.central.remote_last_ok {
                        incoming.widgets.retain_mut(|snap| {
                            let stale_gen = (snap.id == "github-trending" && trending_stale_gen)
                                || (snap.id == "kubernetes" && k8s_stale_gen);
                            if let Some(prev_snap) = prev.widgets.iter().find(|w| w.id == snap.id) {
                                if stale_gen {
                                    *snap = prev_snap.clone();
                                    return true;
                                }
                                let prev_ts = prev_snap.fetched_at.unwrap_or(0);
                                let next_ts = snap.fetched_at.unwrap_or(0);
                                if prev_ts > next_ts && !prev_snap.stale {
                                    *snap = prev_snap.clone();
                                }
                            } else if stale_gen {
                                return false;
                            }
                            true
                        });
                    } else if trending_stale_gen || k8s_stale_gen {
                        incoming.widgets.retain(|snap| {
                            !(snap.id == "github-trending" && trending_stale_gen)
                                && !(snap.id == "kubernetes" && k8s_stale_gen)
                        });
                    }
                    incoming
                });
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
                if central_visible && !this.central.remote_widgets.loading {
                    let ids = remote_widget_ids(appearance::get().central_widgets);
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
                // Só aplica a resposta se nenhum refresh mais novo do mesmo widget foi disparado.
                if this.central.remote_refresh_seq.get(&id) != Some(&seq) {
                    return;
                }
                this.central.remote_refresh_seq.remove(&id);
                if let Some(snap) = reply {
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

    fn update_central_config(&mut self, patch: CentralConfigPatch, refresh_id: Option<&'static str>, cx: &mut Context<Self>) {
        if self.api.is_none() {
            return;
        }
        self.central.remote_config_seq = self.central.remote_config_seq.wrapping_add(1);
        if patch.trending_since.is_some() {
            self.central.remote_trending_cfg_seq = self.central.remote_trending_cfg_seq.wrapping_add(1);
        }
        if patch.k8s_selected.is_some() {
            self.central.remote_k8s_cfg_seq = self.central.remote_k8s_cfg_seq.wrapping_add(1);
        }
        // Aplica otimisticamente no estado local e em memória para feedback instantâneo.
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
        for resp in self
            .central
            .remote_last_ok
            .iter_mut()
            .chain(self.central.remote_widgets.value.as_mut().and_then(|r| r.as_mut().ok()))
        {
            if let Some(sel) = &patch.k8s_selected {
                resp.k8s_selected = sel.clone();
            }
            if let Some(since) = &patch.trending_since {
                resp.trending_since = since.clone();
            }
            if let Some(order) = &patch.widget_order {
                resp.widget_order = order.clone();
            }
            if let Some(hidden) = &patch.hidden_widgets {
                resp.hidden_widgets = hidden.clone();
            }
        }
        cx.notify();

        if self.central.config_put_in_flight {
            let pending = self.central.pending_config_patch.get_or_insert_with(CentralConfigPatch::default);
            if patch.k8s_selected.is_some() {
                pending.k8s_selected = patch.k8s_selected;
            }
            if patch.trending_since.is_some() {
                pending.trending_since = patch.trending_since;
            }
            if patch.widget_order.is_some() {
                pending.widget_order = patch.widget_order;
            }
            if patch.hidden_widgets.is_some() {
                pending.hidden_widgets = patch.hidden_widgets;
            }
            if let Some(id) = refresh_id
                && !self.central.pending_config_refreshes.contains(&id)
            {
                self.central.pending_config_refreshes.push(id);
            }
            return;
        }

        let refreshes = refresh_id.into_iter().collect();
        self.dispatch_central_config_put(patch, refreshes, cx);
    }

    fn dispatch_central_config_put(
        &mut self,
        patch: CentralConfigPatch,
        refreshes: Vec<&'static str>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else { return };
        self.central.config_put_in_flight = true;
        let connection = self.connection;
        let sent_patch = patch.clone();
        let body = serde_json::to_value(&patch).ok();
        let task = self.runtime.spawn(async move {
            api.server_send(reqwest::Method::PUT, &["central", "config"], body, 15).await
        });
        cx.spawn(async move |this, cx| {
            let ok = matches!(task.await, Ok(Ok(_)));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection { return; }
                this.central.config_put_in_flight = false;
                if !ok {
                    this.central.config_reconcile_needed = true;
                }
                if let Some(next_patch) = this.central.pending_config_patch.take() {
                    let mut next_refreshes = std::mem::take(&mut this.central.pending_config_refreshes);
                    if ok {
                        for id in refreshes {
                            if !next_refreshes.contains(&id) {
                                next_refreshes.push(id);
                            }
                        }
                    }
                    this.dispatch_central_config_put(next_patch, next_refreshes, cx);
                    return;
                }
                if this.central.config_reconcile_needed {
                    this.central.config_reconcile_needed = false;
                    // Reconcilia com o servidor preservando apenas campos confirmados pelo último PUT bem-sucedido.
                    if !ok || sent_patch.k8s_selected.is_none() {
                        this.central.local_k8s_selected = None;
                    }
                    if !ok || sent_patch.trending_since.is_none() {
                        this.central.local_trending_since = None;
                    }
                    if !ok || sent_patch.widget_order.is_none() {
                        this.central.local_widget_order = None;
                    }
                    if !ok || sent_patch.hidden_widgets.is_none() {
                        this.central.local_hidden_widgets = None;
                    }
                    let ids = remote_widget_ids(appearance::get().central_widgets);
                    this.load_central_remote(ids, false, false, cx);
                    if ok {
                        for id in refreshes {
                            this.refresh_central_widget(id.to_owned(), cx);
                        }
                    }
                } else if ok {
                    for id in refreshes {
                        this.refresh_central_widget(id.to_owned(), cx);
                    }
                }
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

    fn toggle_central_k8s_context(&mut self, ctx_name: String, cx: &mut Context<Self>) {
        let mut selected = self
            .central
            .local_k8s_selected
            .clone()
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.k8s_selected.clone()))
            .unwrap_or_default();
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
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.hidden_widgets.clone()))
            .unwrap_or_default()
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
            .or_else(|| self.central.remote_last_ok.as_ref().map(|r| r.widget_order.as_slice()))
            .unwrap_or(&[]);
        merge_widget_order(saved, &available)
    }

    fn move_central_widget(&mut self, id: &str, delta: isize, cx: &mut Context<Self>) {
        let mut order = self.current_widget_order();
        let Some(pos) = order.iter().position(|x| x == id) else { return };
        let next_pos = pos.saturating_add_signed(delta);
        if next_pos >= order.len() || next_pos == pos {
            return;
        }
        order.swap(pos, next_pos);
        self.update_central_config(
            CentralConfigPatch {
                widget_order: Some(order),
                ..Default::default()
            },
            None,
            cx,
        );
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

    fn submit_central_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = self.central.quick_input.as_ref().map(|(i, _)| (i.clone(), ())) else { return };
        let text = input.read(cx).value().to_string();
        if text.trim().is_empty() {
            self.open_new_session(None, window, cx);
            return;
        }
        let Some(api) = self.api.clone() else { return };
        let view = self.ensure_new_chat(api, window, cx);
        // Se a criação ainda não pode iniciar (ex.: padrões/pasta ainda carregando), preserva o texto e abre o diálogo completo.
        if !view.read(cx).can_create(cx) {
            self.composer.update(cx, |composer, cx| composer.set_value(text, window, cx));
            self.open_new_session(None, window, cx);
            return;
        }
        self.composer.update(cx, |composer, cx| composer.set_value(text.clone(), window, cx));
        self.submit(false, false, window, cx);
        let started = view.read(cx).creating || self.opening.is_some() || self.agy_resend.is_some();
        if started {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    fn toggle_central_widget(&mut self, which: &str, cx: &mut Context<Self>) {
        let mut next = appearance::get();
        match which {
            "quotas" => next.central_widgets.quotas = !next.central_widgets.quotas,
            "machine" => next.central_widgets.machine = !next.central_widgets.machine,
            "usage" => next.central_widgets.usage = !next.central_widgets.usage,
            "fleet" => next.central_widgets.fleet = !next.central_widgets.fleet,
            "scheduled" => next.central_widgets.scheduled = !next.central_widgets.scheduled,
            "github-trending" => next.central_widgets.github_trending = !next.central_widgets.github_trending,
            "github-activity" => next.central_widgets.github_activity = !next.central_widgets.github_activity,
            "gitlab-activity" => next.central_widgets.gitlab_activity = !next.central_widgets.gitlab_activity,
            "kubernetes" => next.central_widgets.kubernetes = !next.central_widgets.kubernetes,
            other if other.starts_with("connector:") => {
                let mut hidden = self.current_hidden_widgets();
                if let Some(pos) = hidden.iter().position(|h| h == other) {
                    hidden.remove(pos);
                } else {
                    hidden.push(other.to_owned());
                }
                self.update_central_config(
                    CentralConfigPatch {
                        hidden_widgets: Some(hidden),
                        ..Default::default()
                    },
                    None,
                    cx,
                );
                return;
            }
            _ => return,
        }
        self.apply_appearance(next, true, cx);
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
                match s.state.as_str() {
                    "working" => working += 1,
                    "awaiting_input" => waiting += 1,
                    _ => idle += 1,
                }
                live_sessions.push((key.clone(), s.clone()));
            }
            machines.push(FleetMachine { name, online, working, waiting, idle });
        }
        live_sessions.sort_by(|a, b| {
            let rank = |s: &SessionInfo| match s.state.as_str() {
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
        self.central_opened(window, cx);

        let app_look = appearance::get();
        let viewport_size = window.viewport_size();
        let viewport = f32::from(viewport_size.width);
        let viewport_h = f32::from(viewport_size.height);
        let sidebar = if app_look.navigation.tabs() { 0. }
            else if self.rail() { sidebar::RAIL_WIDTH } else { app_look.full_sidebar_width() };
        let side = self.side_width(window).unwrap_or(0.);
        let avail_w = (viewport - sidebar - side).max(320.);
        let pad_x = (avail_w * 0.022).clamp(14., 36.);
        let pad_y = 14.;
        let top_h = topbar::height();
        let tabs_h = if app_look.navigation.tabs() { session_tabs::bar_height() } else { 0. };
        let min_stage_h = (viewport_h - top_h - tabs_h - pad_y * 2.).max(440.);
        let inner_w = (avail_w - pad_x * 2.).max(280.);
        let max_cols: usize = (inner_w / 390.).floor().clamp(1., 4.) as usize;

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

        let quick_error = view.read(cx).error.clone();
        let hero = self.render_central_hero(avail_w, tunnel_look, state_text, online_count, machines.len(), voice_live, app_look.central_motion_paused, quick_error, cx);
        let catalog = self.central.catalog_open.then(|| self.render_central_catalog(widgets, cx));

        let spark_h = if inner_w >= 1200. { 84. } else { 58. };

        let order = self.current_widget_order();
        let hidden_widgets = self.current_hidden_widgets();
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

        let mut cards: Vec<AnyElement> = Vec::new();
        for id in &order {
            match id.as_str() {
                "quotas" if widgets.quotas => cards.push(self.render_central_quotas(cx)),
                "machine" if widgets.machine => cards.push(self.render_central_machine(cx)),
                "usage" if widgets.usage => cards.push(self.render_central_usage(spark_h, cx)),
                "fleet" if widgets.fleet => cards.push(self.render_central_fleet(&machines, &live_sessions, cx)),
                "scheduled" if widgets.scheduled => cards.push(self.render_central_scheduled(window, cx)),
                "github-trending" if widgets.github_trending => {
                    cards.push(self.render_central_remote_card(
                        "github-trending",
                        &tr("central_widget_github_trending"),
                        "github",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ));
                }
                "github-activity" if widgets.github_activity => {
                    cards.push(self.render_central_remote_card(
                        "github-activity",
                        &tr("central_widget_github_activity"),
                        "github",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ));
                }
                "gitlab-activity" if widgets.gitlab_activity => {
                    cards.push(self.render_central_remote_card(
                        "gitlab-activity",
                        &tr("central_widget_gitlab_activity"),
                        "gitlab",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ));
                }
                "kubernetes" if widgets.kubernetes => {
                    cards.push(self.render_central_remote_card(
                        "kubernetes",
                        &tr("central_widget_kubernetes"),
                        "k8s",
                        remote_resp.as_ref(),
                        remote_loading,
                        remote_error.as_deref(),
                        cx,
                    ));
                }
                plugin_id if plugin_id.starts_with("connector:") => {
                    if !hidden_widgets.iter().any(|h| h == plugin_id)
                        && let Some(resp) = &remote_resp
                        && let Some(snap) = resp.widgets.iter().find(|w| w.plugin && w.id == plugin_id)
                    {
                        cards.push(self.render_central_snapshot_card(snap, resp, cx));
                    }
                }
                _ => {}
            }
        }

        let grid = if cards.is_empty() {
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
            // Balanceia as linhas para a janela atual sem deixar 1 card solto numa linha quando dá para dividir melhor.
            let n = cards.len();
            let row_plan: Vec<usize> = balanced_row_sizes(n, max_cols);
            let mut rows = Vec::with_capacity(row_plan.len());
            let mut iter = cards.into_iter();
            for take in row_plan {
                let row: Vec<AnyElement> = iter.by_ref().take(take).collect();
                if row.is_empty() { break; }
                rows.push(
                    div()
                        .w_full()
                        .flex_1()
                        .flex()
                        .gap(px(14.))
                        .items_stretch()
                        .children(row),
                );
            }
            div()
                .w_full()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(14.))
                .children(rows)
                .into_any_element()
        };

        div()
            .id("central-screen")
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("central-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(pad_x))
                    .py(px(pad_y))
                    .child(
                        div()
                            .w_full()
                            .min_h(px(min_stage_h))
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .child(hero)
                            .children(catalog)
                            .child(grid),
                    ),
            )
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
        quick_error: Option<String>,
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

        // Barra de comando unificada: fundo escuro recuado, prompt vivo e ações embutidas dentro da cápsula
        // com largura contida (evita um campo esticado de 1800px em monitores grandes).
        let command_bar = div()
            .w_full()
            .when(!compact, |el| el.max_w(px(740.)))
            .h(px(38.))
            .pl(px(12.))
            .pr(px(5.))
            .rounded(px(7.))
            .bg(theme::inset())
            .border_1()
            .border_color(theme::border_strong())
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(theme::MONO)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tunnel_look.color)
                    .child(">"),
            )
            .children(self.central.quick_input.as_ref().map(|(input, _)| {
                Input::new(input).appearance(false).small().flex_1().min_w_0()
            }))
            .when(voice_available, |el| {
                let voice_tip = tr("central_quick_voice");
                el.child(
                    hud_button("central-quick-voice", Some(IconName::Mic), None, voice_live, true)
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(voice_tip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_voice_panel(window, cx))),
                )
            })
            .child(
                div()
                    .id("central-quick-open")
                    .flex_shrink_0()
                    .h(px(28.))
                    .px(px(12.))
                    .rounded(px(5.))
                    .bg(tunnel_look.color.opacity(0.18))
                    .border_1()
                    .border_color(tunnel_look.color.opacity(0.45))
                    .cursor_pointer()
                    .hover(move |s| s.bg(tunnel_look.color.opacity(0.28)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text())
                    .child(tr("central_quick_open"))
                    .on_click(cx.listener(|this, _, window, cx| this.submit_central_quick(window, cx))),
            );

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

        let logo = TunnelLogo::new("central-tunnel-logo-view", logo_w, logo_h, tunnel_look);

        let command_block = div()
            .w_full()
            .when(!compact, |el| el.max_w(px(740.)))
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(command_bar)
            .when_some(quick_error, |el, err| {
                el.child(div().text_xs().text_color(theme::danger()).child(err))
            });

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

    fn render_central_catalog(&self, widgets: CentralWidgets, cx: &mut Context<Self>) -> AnyElement {
        let hidden = self.current_hidden_widgets();
        let plugin_snaps = self.central.remote_last_ok.as_ref().map(|r| r.widgets.as_slice()).unwrap_or(&[]);
        let meta = |id: &str| -> Option<(String, String, String, bool)> {
            match id {
                "quotas" => Some((id.to_owned(), tr("central_widget_quotas"), tr("central_widget_quotas_hint"), widgets.quotas)),
                "machine" => Some((id.to_owned(), tr("central_widget_machine"), tr("central_widget_machine_hint"), widgets.machine)),
                "usage" => Some((id.to_owned(), tr("central_widget_usage"), tr("central_widget_usage_hint"), widgets.usage)),
                "github-trending" => Some((id.to_owned(), tr("central_widget_github_trending"), tr("central_widget_github_trending_hint"), widgets.github_trending)),
                "github-activity" => Some((id.to_owned(), tr("central_widget_github_activity"), tr("central_widget_github_activity_hint"), widgets.github_activity)),
                "gitlab-activity" => Some((id.to_owned(), tr("central_widget_gitlab_activity"), tr("central_widget_gitlab_activity_hint"), widgets.gitlab_activity)),
                "kubernetes" => Some((id.to_owned(), tr("central_widget_kubernetes"), tr("central_widget_kubernetes_hint"), widgets.kubernetes)),
                "fleet" => Some((id.to_owned(), tr("central_widget_fleet"), tr("central_widget_fleet_hint"), widgets.fleet)),
                "scheduled" => Some((id.to_owned(), tr("central_widget_scheduled"), tr("central_widget_scheduled_hint"), widgets.scheduled)),
                plugin_id => plugin_snaps
                    .iter()
                    .find(|w| w.plugin && w.id == plugin_id)
                    .map(|snap| {
                        let visible = !hidden.iter().any(|h| h == plugin_id);
                        (snap.id.clone(), snap.title.clone(), snap.source.clone(), visible)
                    }),
            }
        };
        let order = self.current_widget_order();
        let items: Vec<_> = order.iter().filter_map(|id| meta(id)).collect();
        let total = items.len();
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
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(items.into_iter().enumerate().map(|(idx, (id, title, hint, checked))| {
                        let up_tip = tr("central_move_up");
                        let down_tip = tr("central_move_down");
                        let id_up = id.clone();
                        let id_dn = id.clone();
                        let id_sw = id.clone();
                        div()
                            .flex_1()
                            .min_w(px(260.))
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(5.))
                            .bg(theme::inset())
                            .border_1()
                            .border_color(theme::border())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title))
                                    .child(div().text_size(px(11.)).text_color(theme::muted()).child(hint)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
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
                                    })
                                    .child(
                                        Switch::new(SharedString::from(format!("central-w-{id}")))
                                            .checked(checked)
                                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_central_widget(&id_sw, cx))),
                                    ),
                            )
                    })),
            )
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
        let header = widget_header(fallback_title.to_owned(), fallback_source.to_owned(), None);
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
                            let ids = remote_widget_ids(appearance::get().central_widgets);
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
        widget_shell(false).child(header).child(body).into_any_element()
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
            let daily = resp.trending_since != "weekly";
            controls = controls
                .child(
                    hud_button("central-trending-daily", None, Some(tr("central_trending_daily")), daily, true)
                        .on_click(cx.listener(|this, _, _, cx| this.set_central_trending_since("daily", cx))),
                )
                .child(
                    hud_button("central-trending-weekly", None, Some(tr("central_trending_weekly")), !daily, true)
                        .on_click(cx.listener(|this, _, _, cx| this.set_central_trending_since("weekly", cx))),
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

        let header = widget_header_tagged(
            snap.title.clone(),
            snap.source.clone(),
            snap.plugin,
            Some(controls.into_any_element()),
        );

        let k8s_picker = (snap.id == "kubernetes").then(|| {
            render_k8s_context_picker(&resp.k8s_contexts, &resp.k8s_selected, cx)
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
                        .children(blocks::render_blocks(snap, &snap.id))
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

        widget_shell(snap.plugin).child(header).child(body).into_any_element()
    }

    fn render_central_quotas(&self, cx: &mut Context<Self>) -> AnyElement {
        let header = widget_header(tr("central_widget_quotas"), tr("central_source_native"), Some(
            hud_button("central-quotas-open", None, Some(tr("central_quotas_manage")), false, true)
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(settings::Page::Accounts, window, cx)))
                .into_any_element(),
        ));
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
                            .id("central-quotas-list")
                            .max_h(px(360.))
                            .overflow_y_scroll()
                            .pr(px(4.))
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
        widget_shell(true).child(header).child(body).into_any_element()
    }

    fn render_central_machine(&self, cx: &mut Context<Self>) -> AnyElement {
        let header = widget_header(tr("central_widget_machine"), tr("central_source_native"), Some(
            hud_button("central-machine-open", None, Some(tr("central_machine_open")), false, true)
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(settings::Page::Status, window, cx)))
                .into_any_element(),
        ));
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
                                    .child(super::status::central_health_glyph(64., m.glow, &m.ring_memory, &m.ring_cpu))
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
        widget_shell(false).child(header).child(body).into_any_element()
    }

    fn render_central_usage(&self, spark_h: f32, cx: &mut Context<Self>) -> AnyElement {
        let header = widget_header(tr("central_widget_usage"), tr("central_source_native"), Some(
            hud_button("central-usage-open", None, Some(tr("central_usage_open")), false, true)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_costs(window, cx)))
                .into_any_element(),
        ));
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
        widget_shell(false).child(header).child(body).into_any_element()
    }

    fn render_central_fleet(&self, machines: &[FleetMachine], live_sessions: &[(String, SessionInfo)], cx: &mut Context<Self>) -> AnyElement {
        let header = widget_header(tr("central_widget_fleet"), tr("central_source_native"), None);
        let body = if machines.is_empty() {
            div().text_xs().text_color(theme::muted()).child(tr("central_fleet_empty")).into_any_element()
        } else {
            let active_list: Vec<_> = live_sessions.iter().take(6).enumerate().collect();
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
                                let dot = match session.state.as_str() {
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
        widget_shell(false).child(header).child(body).into_any_element()
    }

    fn render_central_scheduled(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let header = widget_header(tr("central_widget_scheduled"), tr("central_source_native"), Some(
            hud_button("central-sched-all", None, Some(tr("central_scheduled_open")), false, true)
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(settings::Page::Scheduled, window, cx)))
                .into_any_element(),
        ));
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
                        .children(items.into_iter().take(4).map(|item| {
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
        widget_shell(false).child(header).child(body).into_any_element()
    }
}

/// Divide `total` widgets em linhas equilibradas sem exceder `max_cols`, evitando deixar 1 card solto
/// na última linha quando é possível repartir melhor (ex.: 5 cards em 4 colunas -> 3 + 2 em vez de 4 + 1).
fn balanced_row_sizes(total: usize, max_cols: usize) -> Vec<usize> {
    if total == 0 { return Vec::new(); }
    let cols = max_cols.max(1).min(total);
    let rows = total.div_ceil(cols);
    let base = total / rows;
    let extra = total % rows;
    (0..rows).map(|i| base + usize::from(i < extra)).collect()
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
        .flex_1()
        .min_w_0()
        .p(px(15.))
        .flex()
        .flex_col()
        .gap(px(12.))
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

fn remote_widget_ids(widgets: CentralWidgets) -> Vec<String> {
    let mut ids = Vec::with_capacity(5);
    if widgets.github_trending { ids.push("github-trending".to_owned()); }
    if widgets.github_activity { ids.push("github-activity".to_owned()); }
    if widgets.gitlab_activity { ids.push("gitlab-activity".to_owned()); }
    if widgets.kubernetes { ids.push("kubernetes".to_owned()); }
    ids.push("connectors".to_owned());
    ids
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

fn widget_header(title: String, source: String, trailing: Option<AnyElement>) -> Div {
    widget_header_tagged(title, source, false, trailing)
}

fn widget_header_tagged(title: String, source: String, accent_tag: bool, trailing: Option<AnyElement>) -> Div {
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
                .truncate()
                .font_family(theme::MONO)
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(title.to_uppercase()),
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
    use super::{DEFAULT_WIDGET_ORDER, WeekUsage, balanced_row_sizes, merge_widget_order};
    use serde_json::json;

    #[test]
    fn balanced_rows_avoid_lonely_trailing_cards() {
        assert_eq!(balanced_row_sizes(0, 3), Vec::<usize>::new());
        assert_eq!(balanced_row_sizes(1, 3), vec![1]);
        assert_eq!(balanced_row_sizes(5, 1), vec![1, 1, 1, 1, 1]);
        assert_eq!(balanced_row_sizes(5, 2), vec![2, 2, 1]);
        assert_eq!(balanced_row_sizes(5, 3), vec![3, 2]);
        assert_eq!(balanced_row_sizes(5, 4), vec![3, 2]);
        assert_eq!(balanced_row_sizes(6, 3), vec![3, 3]);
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
