//! Página Configurações › Webhooks (nível 1: lista + criação; nível 2: inspetor ao vivo com SSE e Reenviar)
//! e suporte ao atalho rápido da seção Portas na aba Contexto.
use eventsource_stream::Eventsource;
use futures::{FutureExt, StreamExt};

use super::server_config::chip;
use super::settings::{Page, PageHeader, SettingsPage, settings_alert_banner, settings_box};
use super::*;
use crate::api::webhooks::{
    CapturedWebhookRequest, CreateWebhookBody, WebhookBridge, WebhooksList, WebhooksStatus, build_curl,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum WebhooksRead {
    #[default]
    Loading,
    Failed(String),
    Ready(WebhooksList),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum StatusFilter {
    #[default]
    All,
    S2xx,
    S4xx,
    S5xx,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DetailTab {
    #[default]
    Request,
    Response,
    Curl,
}

struct WebhookCreateInputs {
    name: Entity<InputState>,
    port: Entity<InputState>,
    target_path: Entity<InputState>,
    methods: Entity<InputState>,
    rate_limit: Entity<InputState>,
    max_body_kb: Entity<InputState>,
    allowed_ips: Entity<InputState>,
}

const REMOTE_PORTS_TTL: std::time::Duration = std::time::Duration::from_secs(15);
const REMOTE_PORTS_RETRY: std::time::Duration = std::time::Duration::from_secs(5);

struct RemotePortsCache {
    identity: String,
    fetched_at: std::time::Instant,
    /// `None` quando a última leitura falhou sem snapshot prévio; preserva o último snapshot válido ao revalidar.
    snapshot: Option<Vec<WebhookBridge>>,
}

#[derive(Default)]
pub(in crate::app) struct WebhooksSettings {
    generation: u64,
    connection: u64,
    opened: bool,
    refreshing: bool,
    pub(super) read: WebhooksRead,
    pub(super) busy: bool,
    action_error: Option<String>,
    action_ok: Option<String>,
    show_create: bool,
    show_advanced: bool,
    create_scope_session: bool,
    inputs: Option<WebhookCreateInputs>,
    // Nível 2: Inspetor ao vivo
    inspecting_id: Option<String>,
    requests: Vec<CapturedWebhookRequest>,
    requests_capacity: usize,
    requests_loading: bool,
    requests_error: Option<String>,
    selected_req_id: Option<String>,
    status_filter: StatusFilter,
    detail_tab: DetailTab,
    replaying_id: Option<String>,
    sse_live: bool,
    sse_generation: u64,
    sse_abort: Option<tokio::task::AbortHandle>,
    _sse_task: Option<Task<()>>,
    // Cache separado para a aba Portas quando a sessão aberta pertence a outra máquina, com TTL e backoff em erro.
    remote_ports_cache: Option<RemotePortsCache>,
    remote_ports_loading: Option<String>,
    remote_ports_gen: u64,
}

impl Drop for WebhooksSettings {
    fn drop(&mut self) {
        if let Some(abort) = self.sse_abort.take() {
            abort.abort();
        }
    }
}

impl WebhooksSettings {
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Hangar>) {
        if self.inputs.is_some() {
            return;
        }
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("webhooks_field_name_ph", &[])));
        let port = cx.new(|cx| InputState::new(window, cx).placeholder("3000"));
        let target_path = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("webhooks_field_path_ph", &[])));
        let methods = cx.new(|cx| InputState::new(window, cx).placeholder("POST, GET"));
        let rate_limit = cx.new(|cx| InputState::new(window, cx).placeholder("60"));
        let max_body_kb = cx.new(|cx| InputState::new(window, cx).placeholder("1024"));
        let allowed_ips = cx.new(|cx| InputState::new(window, cx).placeholder("54.187.205.0/24"));
        self.inputs = Some(WebhookCreateInputs {
            name,
            port,
            target_path,
            methods,
            rate_limit,
            max_body_kb,
            allowed_ips,
        });
    }

    pub(super) fn bridges(&self) -> &[WebhookBridge] {
        match &self.read {
            WebhooksRead::Ready(list) => &list.webhooks,
            _ => &[],
        }
    }

    pub(super) fn close_inspector(&mut self) {
        self.inspecting_id = None;
        self.selected_req_id = None;
        self.requests.clear();
        self.requests_error = None;
        self.replaying_id = None;
        self.sse_live = false;
        self.sse_generation += 1;
        if let Some(abort) = self.sse_abort.take() {
            abort.abort();
        }
        self._sse_task = None;
    }

    pub(in crate::app) fn reset(&mut self) {
        self.close_inspector();
        self.generation += 1;
        self.opened = false;
        self.refreshing = false;
        self.read = WebhooksRead::Loading;
        self.busy = false;
        self.action_error = None;
        self.action_ok = None;
        self.show_create = false;
        self.remote_ports_cache = None;
        self.remote_ports_loading = None;
        self.remote_ports_gen += 1;
    }
}

pub(crate) fn status_pill(status: Option<u16>) -> Div {
    let (label, fg, bg) = match status {
        Some(s @ 200..=299) => (s.to_string(), theme::success(), theme::success().opacity(0.14)),
        Some(s @ 400..=499) => (s.to_string(), theme::warning(), theme::warning().opacity(0.14)),
        Some(s @ 500..=599) => (s.to_string(), theme::danger(), theme::danger().opacity(0.14)),
        Some(s) => (s.to_string(), theme::muted(), theme::inset()),
        None => ("---".to_owned(), theme::muted(), theme::inset()),
    };
    chip(label, fg, bg)
}

/// Peça visual reutilizada na lista de Webhooks e na animação da novidade.
pub(crate) fn webhook_bridge_card_view(
    name: String,
    target: String,
    url: String,
    paused: bool,
    reqs: u64,
    last_status: Option<u16>,
    session_chip: Option<String>,
) -> Div {
    let state_chip = if paused {
        chip(tr_shared("webhooks_state_paused", &[]), theme::warning(), theme::warning().opacity(0.14))
    } else {
        chip(tr_shared("webhooks_state_active", &[]), theme::success(), theme::success().opacity(0.14))
    };
    let reqs_label = tr_shared("webhooks_reqs_count", &[("n", &reqs.to_string())]);
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(state_chip)
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(name))
                        .when_some(session_chip, |el, s| {
                            el.child(chip(tr_shared("webhooks_session_chip", &[("name", &s)]), theme::accent(), theme::accent().opacity(0.14)))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(chip(reqs_label, theme::muted(), theme::inset()))
                        .when(last_status.is_some(), |el| el.child(status_pill(last_status))),
                ),
        )
        .child(
            div()
                .text_xs()
                .font_family(crate::theme::MONO)
                .text_color(theme::muted())
                .child(target),
        )
        .child(
            div()
                .px_2()
                .py(px(4.))
                .rounded(px(6.))
                .bg(theme::inset())
                .border_1()
                .border_color(theme::border())
                .text_xs()
                .font_family(crate::theme::MONO)
                .text_color(theme::muted())
                .truncate()
                .child(url),
        )
}

/// Linha do inspetor ao vivo (reutilizada na tela real e na animação da novidade).
pub(crate) fn webhook_inspector_row_view(
    method: &str,
    subpath: &str,
    status: Option<u16>,
    duration_ms: u64,
    size_bytes: usize,
    is_replay: bool,
    selected: bool,
) -> Div {
    let bg = if selected { theme::selected_row() } else { theme::boxed() };
    div()
        .px_3()
        .py_2()
        .bg(bg)
        .border_b_1()
        .border_color(theme::border())
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .flex_1()
                        .child(div().text_xs().font_family(crate::theme::MONO).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent()).child(method.to_owned()))
                        .child(div().text_xs().font_family(crate::theme::MONO).text_color(theme::text()).truncate().child(subpath.to_owned())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .when(is_replay, |el| {
                            el.child(chip(tr_shared("webhooks_inspector_replay_badge", &[]), theme::accent(), theme::accent().opacity(0.14)))
                        })
                        .child(status_pill(status)),
                ),
        )
        .child(
            div()
                .text_xs()
                .font_family(crate::theme::MONO)
                .text_color(theme::faint())
                .child(format!("{duration_ms} ms · {}", format_bytes(size_bytes))),
        )
}

fn format_bytes(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

fn pretty_body(raw: &str) -> String {
    if raw.is_empty() {
        return tr_shared("webhooks_inspector_body_empty", &[]);
    }
    serde_json::from_str::<serde_json::Value>(raw)
        .and_then(|v| serde_json::to_string_pretty(&v))
        .unwrap_or_else(|_| raw.to_owned())
}

fn matches_filter(filter: StatusFilter, status: Option<u16>) -> bool {
    match filter {
        StatusFilter::All => true,
        StatusFilter::S2xx => matches!(status, Some(200..=299)),
        StatusFilter::S4xx => matches!(status, Some(400..=499)),
        StatusFilter::S5xx => matches!(status, Some(500..=599)),
    }
}

fn failure_text(err: &Failure) -> String {
    if !err.detail.is_empty() {
        err.detail.clone()
    } else {
        err.code.clone().unwrap_or_else(|| "falha na operação".to_owned())
    }
}

impl Hangar {
    pub(in crate::app) fn webhooks_opened(&mut self, cx: &mut Context<Self>) {
        let same_conn = self.webhooks.opened && self.webhooks.connection == self.connection;
        let keep = same_conn && matches!(self.webhooks.read, WebhooksRead::Ready(_));
        self.load_webhooks_inner(keep, cx);
    }

    pub(in crate::app) fn webhooks_page_left(&mut self) {
        self.webhooks.close_inspector();
    }

    pub(in crate::app) fn load_webhooks_for_session_api(&mut self, api: &Api, cx: &mut Context<Self>) {
        if self.api.as_ref().is_some_and(|main| main.identity() == api.identity()) {
            if !self.webhooks.opened || self.webhooks.connection != self.connection {
                self.load_webhooks_inner(true, cx);
            }
            return;
        }
        let identity = api.identity().to_owned();
        if self.webhooks.remote_ports_loading.as_deref() == Some(identity.as_str()) {
            return;
        }
        if let Some(cache) = self.webhooks.remote_ports_cache.as_ref().filter(|c| c.identity == identity) {
            let ttl = if cache.snapshot.is_some() { REMOTE_PORTS_TTL } else { REMOTE_PORTS_RETRY };
            if cache.fetched_at.elapsed() < ttl {
                return;
            }
        }
        self.webhooks.remote_ports_gen += 1;
        let load_gen = self.webhooks.remote_ports_gen;
        self.webhooks.remote_ports_loading = Some(identity.clone());
        let api_clone = api.clone();
        let task = self.runtime.spawn(async move { api_clone.list_webhooks().await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("task_cancelled")));
            let _ = this.update(cx, |this, cx| {
                if this.webhooks.remote_ports_gen != load_gen {
                    return;
                }
                this.webhooks.remote_ports_loading = None;
                let now = std::time::Instant::now();
                match result {
                    Ok(list) => {
                        this.webhooks.remote_ports_cache = Some(RemotePortsCache {
                            identity,
                            fetched_at: now,
                            snapshot: Some(list.webhooks),
                        });
                    }
                    Err(_) => {
                        let prev = this
                            .webhooks
                            .remote_ports_cache
                            .take()
                            .filter(|c| c.identity == identity)
                            .and_then(|c| c.snapshot);
                        this.webhooks.remote_ports_cache = Some(RemotePortsCache {
                            identity,
                            fetched_at: now,
                            snapshot: prev,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::app) fn webhooks_for_session_api(&self, api: &Api) -> Vec<WebhookBridge> {
        if self.api.as_ref().is_some_and(|main| main.identity() == api.identity()) {
            return self.webhooks.bridges().to_vec();
        }
        let identity = api.identity();
        self.webhooks
            .remote_ports_cache
            .as_ref()
            .filter(|c| c.identity == identity)
            .and_then(|c| c.snapshot.as_ref())
            .cloned()
            .unwrap_or_default()
    }

    fn load_webhooks_inner(&mut self, keep_snapshot: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let conn_changed = self.webhooks.connection != self.connection;
        let generation = self.webhooks.generation + 1;
        self.webhooks.generation = generation;
        self.webhooks.connection = self.connection;
        self.webhooks.opened = true;
        self.webhooks.refreshing = true;
        if conn_changed {
            self.webhooks.close_inspector();
            self.webhooks.busy = false;
        }
        if !keep_snapshot || conn_changed {
            self.webhooks.read = WebhooksRead::Loading;
        }
        let task = self.runtime.spawn(async move { api.list_webhooks().await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("task_cancelled")));
            let _ = this.update(cx, |this, cx| {
                if this.webhooks.generation != generation {
                    return;
                }
                this.webhooks.refreshing = false;
                match result {
                    Ok(list) => this.webhooks.read = WebhooksRead::Ready(list),
                    Err(err) => this.webhooks.read = WebhooksRead::Failed(failure_text(&err)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::app) fn open_webhook_inspector(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Page::Webhooks, window, cx);
        self.start_webhook_inspector(id, cx);
    }

    fn start_webhook_inspector(&mut self, id: String, cx: &mut Context<Self>) {
        self.webhooks.close_inspector();
        self.webhooks.inspecting_id = Some(id.clone());
        self.webhooks.requests_loading = true;
        self.webhooks.requests_error = None;
        self.webhooks.status_filter = StatusFilter::All;
        self.webhooks.detail_tab = DetailTab::Request;
        let sse_gen = self.webhooks.sse_generation;

        let Some(api) = self.api.clone() else { return };
        let api_list = api.clone();
        let id_list = id.clone();
        let list_task = self.runtime.spawn(async move { api_list.list_webhook_requests(&id_list, 50).await });
        cx.spawn(async move |this, cx| {
            let res = list_task.await.unwrap_or_else(|_| Err(Failure::local("task_cancelled")));
            let _ = this.update(cx, |this, cx| {
                if this.webhooks.sse_generation != sse_gen {
                    return;
                }
                this.webhooks.requests_loading = false;
                match res {
                    Ok(resp) => {
                        this.webhooks.requests_error = None;
                        this.webhooks.requests_capacity = resp.capacity;
                        // Mescla o histórico inicial com capturas já recebidas via SSE sem perdê-las.
                        let mut merged = std::mem::take(&mut this.webhooks.requests);
                        for item in resp.requests {
                            if !merged.iter().any(|existing| existing.id == item.id) {
                                merged.push(item);
                            }
                        }
                        merged.sort_by(|a, b| b.received_at_ms.cmp(&a.received_at_ms).then_with(|| b.id.cmp(&a.id)));
                        merged.truncate(50);
                        this.webhooks.requests = merged;
                        if this.webhooks.selected_req_id.is_none() {
                            this.webhooks.selected_req_id = this.webhooks.requests.first().map(|r| r.id.clone());
                        }
                    }
                    Err(err) => {
                        this.webhooks.requests_error = Some(failure_text(&err));
                    }
                }
                cx.notify();
            });
        })
        .detach();

        // Stream SSE ao vivo enquanto o inspetor estiver aberto.
        let (tx, rx) = async_channel::unbounded::<CapturedWebhookRequest>();
        let (live_tx, live_rx) = async_channel::bounded::<bool>(4);
        let sse_handle = self.runtime.spawn(async move {
            if let Ok(resp) = api.webhook_events(&id).await {
                let _ = live_tx.send(true).await;
                let mut stream = resp.bytes_stream().eventsource();
                while let Some(item) = stream.next().await {
                    let Ok(ev) = item else { break };
                    if ev.event == "request"
                        && let Ok(captured) = serde_json::from_str::<CapturedWebhookRequest>(&ev.data)
                        && tx.send(captured).await.is_err()
                    {
                        break;
                    }
                }
            }
            let _ = live_tx.send(false).await;
        });
        let sse_abort = sse_handle.abort_handle();

        let task = cx.spawn(async move |this, cx| {
            loop {
                futures::select! {
                    live = live_rx.recv().fuse() => {
                        let Ok(on) = live else { break };
                        let keep = this.update(cx, |this, cx| {
                            if this.webhooks.sse_generation != sse_gen { return false; }
                            this.webhooks.sse_live = on;
                            cx.notify();
                            true
                        }).unwrap_or(false);
                        if !keep || !on { break; }
                    }
                    req = rx.recv().fuse() => {
                        let Ok(captured) = req else { break };
                        let keep = this.update(cx, |this, cx| {
                            if this.webhooks.sse_generation != sse_gen { return false; }
                            if !this.webhooks.requests.iter().any(|r| r.id == captured.id) {
                                let req_id = captured.id.clone();
                                let status = captured.status;
                                let webhook_id = captured.webhook_id.clone();
                                this.webhooks.requests.insert(0, captured);
                                if this.webhooks.requests.len() > 50 {
                                    this.webhooks.requests.truncate(50);
                                }
                                if this.webhooks.selected_req_id.is_none() {
                                    this.webhooks.selected_req_id = Some(req_id);
                                }
                                if let WebhooksRead::Ready(list) = &mut this.webhooks.read
                                    && let Some(b) = list.webhooks.iter_mut().find(|w| w.id == webhook_id)
                                {
                                    b.request_count += 1;
                                    b.last_status = status;
                                }
                            }
                            cx.notify();
                            true
                        }).unwrap_or(false);
                        if !keep { break; }
                    }
                }
            }
            sse_handle.abort();
        });
        self.webhooks.sse_abort = Some(sse_abort);
        self.webhooks._sse_task = Some(task);
    }

    pub(in crate::app) fn create_webhook_quick(
        &mut self,
        target_api: Api,
        name: String,
        port: u16,
        target_path: String,
        session_name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let body = CreateWebhookBody {
            name,
            port,
            target_path,
            scope: if session_name.is_some() { "session".to_owned() } else { "machine".to_owned() },
            session_name,
            allowed_methods: Vec::new(),
            rate_limit_per_min: None,
            max_body_bytes: None,
            allowed_ips: Vec::new(),
        };
        self.submit_create_webhook(target_api, body, cx);
    }

    fn submit_create_from_form(&mut self, cx: &mut Context<Self>) {
        let Some(inputs) = self.webhooks.inputs.as_ref() else { return };
        let name = inputs.name.read(cx).value().trim().to_owned();
        let port_raw = inputs.port.read(cx).value().trim().to_owned();
        let target_path = inputs.target_path.read(cx).value().trim().to_owned();
        let methods_raw = inputs.methods.read(cx).value().trim().to_owned();
        let rate_raw = inputs.rate_limit.read(cx).value().trim().to_owned();
        let body_kb_raw = inputs.max_body_kb.read(cx).value().trim().to_owned();
        let ips_raw = inputs.allowed_ips.read(cx).value().trim().to_owned();

        let Ok(port) = port_raw.parse::<u16>() else {
            self.webhooks.action_error = Some("Informe uma porta local válida (1–65535).".to_owned());
            cx.notify();
            return;
        };
        let allowed_methods = methods_raw
            .split([',', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let rate_limit_per_min = if rate_raw.is_empty() {
            None
        } else {
            match rate_raw.parse::<u32>() {
                Ok(n) => Some(n),
                Err(_) => {
                    self.webhooks.action_error = Some("Limite por minuto inválido.".to_owned());
                    cx.notify();
                    return;
                }
            }
        };
        let max_body_bytes = if body_kb_raw.is_empty() {
            None
        } else {
            match body_kb_raw.parse::<usize>() {
                Ok(kb) => Some(kb.saturating_mul(1024)),
                Err(_) => {
                    self.webhooks.action_error = Some("Teto do corpo em KB inválido.".to_owned());
                    cx.notify();
                    return;
                }
            }
        };
        let allowed_ips = ips_raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();

        let session_name = if self.webhooks.create_scope_session {
            self.selected.as_ref().map(|s| s.name.clone())
        } else {
            None
        };
        let body = CreateWebhookBody {
            name,
            port,
            target_path,
            scope: if session_name.is_some() { "session".to_owned() } else { "machine".to_owned() },
            session_name,
            allowed_methods,
            rate_limit_per_min,
            max_body_bytes,
            allowed_ips,
        };
        let Some(api) = self.api.clone() else { return };
        self.submit_create_webhook(api, body, cx);
    }

    fn submit_create_webhook(&mut self, api: Api, body: CreateWebhookBody, cx: &mut Context<Self>) {
        let conn = self.connection;
        let target_identity = api.identity().to_owned();
        let is_main = self.api.as_ref().is_some_and(|main| main.identity() == target_identity);
        self.webhooks.busy = true;
        self.webhooks.action_error = None;
        self.webhooks.action_ok = None;
        cx.notify();
        let api_reload = api.clone();
        let task = self.runtime.spawn(async move { api.create_webhook(&body).await });
        cx.spawn(async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(Failure::local("task_cancelled")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != conn {
                    return;
                }
                this.webhooks.busy = false;
                match res {
                    Ok((webhook, status)) => {
                        this.webhooks.show_create = false;
                        this.ports.webhook_pop = None;
                        this.webhooks.action_ok = Some(format!("Webhook \"{}\" pronto.", webhook.name));
                        if is_main {
                            match &mut this.webhooks.read {
                                WebhooksRead::Ready(list) => {
                                    list.status = status;
                                    list.webhooks.push(webhook);
                                }
                                _ => {
                                    this.webhooks.read = WebhooksRead::Ready(WebhooksList { status, webhooks: vec![webhook] });
                                }
                            }
                        } else {
                            this.webhooks.remote_ports_gen += 1;
                            this.webhooks.remote_ports_loading = None;
                            if let Some(cache) = &mut this.webhooks.remote_ports_cache
                                && cache.identity == target_identity
                                && let Some(hooks) = &mut cache.snapshot
                            {
                                hooks.push(webhook);
                                cache.fetched_at = std::time::Instant::now();
                            } else {
                                this.webhooks.remote_ports_cache = None;
                                this.load_webhooks_for_session_api(&api_reload, cx);
                            }
                        }
                    }
                    Err(err) => {
                        this.webhooks.action_error = Some(failure_text(&err));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::app) fn toggle_webhook_pause_on(&mut self, api: Api, id: String, paused: bool, cx: &mut Context<Self>) {
        let conn = self.connection;
        let target_identity = api.identity().to_owned();
        let is_main = self.api.as_ref().is_some_and(|main| main.identity() == target_identity);
        self.webhooks.busy = true;
        self.webhooks.action_error = None;
        cx.notify();
        let task = self.runtime.spawn(async move {
            if paused { api.resume_webhook(&id).await } else { api.pause_webhook(&id).await }
        });
        cx.spawn(async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(Failure::local("task_cancelled")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != conn {
                    return;
                }
                this.webhooks.busy = false;
                match res {
                    Ok(updated) => {
                        if is_main {
                            if let WebhooksRead::Ready(list) = &mut this.webhooks.read
                                && let Some(slot) = list.webhooks.iter_mut().find(|w| w.id == updated.id)
                            {
                                *slot = updated;
                            }
                        } else if let Some(cache) = &mut this.webhooks.remote_ports_cache
                            && cache.identity == target_identity
                            && let Some(hooks) = &mut cache.snapshot
                            && let Some(slot) = hooks.iter_mut().find(|w| w.id == updated.id)
                        {
                            *slot = updated;
                            cache.fetched_at = std::time::Instant::now();
                        }
                    }
                    Err(err) => this.webhooks.action_error = Some(failure_text(&err)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::app) fn toggle_webhook_pause(&mut self, id: String, paused: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        self.toggle_webhook_pause_on(api, id, paused, cx);
    }

    fn rotate_webhook(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let conn = self.connection;
        self.webhooks.busy = true;
        self.webhooks.action_error = None;
        self.webhooks.action_ok = None;
        cx.notify();
        let task = self.runtime.spawn(async move { api.rotate_webhook(&id).await });
        cx.spawn(async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(Failure::local("task_cancelled")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != conn {
                    return;
                }
                this.webhooks.busy = false;
                match res {
                    Ok(updated) => {
                        this.webhooks.action_ok = Some(tr_shared("webhooks_rotated", &[]));
                        if let WebhooksRead::Ready(list) = &mut this.webhooks.read
                            && let Some(slot) = list.webhooks.iter_mut().find(|w| w.id == updated.id)
                        {
                            *slot = updated;
                        }
                    }
                    Err(err) => this.webhooks.action_error = Some(failure_text(&err)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_delete_webhook(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let title = tr_shared("webhooks_delete_confirm_title", &[]);
        let body = tr_shared("webhooks_delete_confirm_body", &[]);
        let action = tr_shared("webhooks_delete", &[]);
        let entity = cx.entity().clone();
        chrome::confirm_alert(window, cx, title, body, action, ButtonVariant::Danger, move |_, cx| {
            entity.update(cx, |this, cx| this.delete_webhook(id.clone(), cx));
            true
        });
    }

    fn delete_webhook(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let conn = self.connection;
        self.webhooks.busy = true;
        self.webhooks.action_error = None;
        cx.notify();
        let id_req = id.clone();
        let task = self.runtime.spawn(async move { api.delete_webhook(&id_req).await });
        cx.spawn(async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(Failure::local("task_cancelled")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != conn {
                    return;
                }
                this.webhooks.busy = false;
                match res {
                    Ok(()) => {
                        if this.webhooks.inspecting_id.as_deref() == Some(id.as_str()) {
                            this.webhooks.close_inspector();
                        }
                        if let WebhooksRead::Ready(list) = &mut this.webhooks.read {
                            list.webhooks.retain(|w| w.id != id);
                        }
                    }
                    Err(err) => this.webhooks.action_error = Some(failure_text(&err)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_webhook_requests(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let sse_gen = self.webhooks.sse_generation;
        let expected_id = id.clone();
        let task = self.runtime.spawn(async move { api.clear_webhook_requests(&id).await });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(())) = task.await {
                let _ = this.update(cx, |this, cx| {
                    if this.webhooks.sse_generation != sse_gen
                        || this.webhooks.inspecting_id.as_deref() != Some(expected_id.as_str())
                    {
                        return;
                    }
                    this.webhooks.requests.clear();
                    this.webhooks.selected_req_id = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn replay_webhook_request(&mut self, webhook_id: String, req_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let sse_gen = self.webhooks.sse_generation;
        let expected_id = webhook_id.clone();
        self.webhooks.replaying_id = Some(req_id.clone());
        self.webhooks.action_error = None;
        cx.notify();
        let task = self.runtime.spawn(async move { api.replay_webhook_request(&webhook_id, &req_id).await });
        cx.spawn(async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(Failure::local("task_cancelled")));
            let _ = this.update(cx, |this, cx| {
                if this.webhooks.sse_generation != sse_gen
                    || this.webhooks.inspecting_id.as_deref() != Some(expected_id.as_str())
                {
                    return;
                }
                this.webhooks.replaying_id = None;
                match res {
                    Ok(replayed) => {
                        let new_id = replayed.id.clone();
                        if !this.webhooks.requests.iter().any(|r| r.id == new_id) {
                            this.webhooks.requests.insert(0, replayed);
                            if this.webhooks.requests.len() > 50 {
                                this.webhooks.requests.truncate(50);
                            }
                        }
                        this.webhooks.selected_req_id = Some(new_id);
                        this.webhooks.action_ok = Some(tr_shared("webhooks_inspector_replayed", &[]));
                    }
                    Err(err) => this.webhooks.action_error = Some(failure_text(&err)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_webhooks(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        self.webhooks.ensure_inputs(window, cx);
        if let Some(id) = self.webhooks.inspecting_id.clone() {
            return self.render_webhooks_inspector(id, cx);
        }
        self.render_webhooks_list(cx)
    }

    fn render_webhooks_list(&mut self, cx: &mut Context<Self>) -> SettingsPage {
        let refreshing = self.webhooks.refreshing;
        let busy = self.webhooks.busy;
        let show_create = self.webhooks.show_create;

        let header = PageHeader::new(Page::Webhooks.title())
            .badge(chip(tr("server_scope"), theme::muted(), theme::inset()))
            .lead(tr_shared("webhooks_subtitle", &[]))
            .action(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("webhooks-refresh")
                            .ghost()
                            .small()
                            .label(tr_shared("webhooks_refresh", &[]))
                            .disabled(refreshing)
                            .on_click(cx.listener(|this, _, _, cx| this.load_webhooks_inner(true, cx))),
                    )
                    .child(
                        Button::new("webhooks-new-btn")
                            .primary()
                            .small()
                            .icon(IconName::Plus)
                            .label(tr_shared("webhooks_new", &[]))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.webhooks.show_create = !this.webhooks.show_create;
                                this.webhooks.action_error = None;
                                cx.notify();
                            })),
                    ),
            );

        let mut body = div().flex().flex_col().gap_4();
        if let Some(err) = self.webhooks.action_error.clone() {
            body = body.child(settings_alert_banner(theme::Alert::Danger, err));
        }
        if let Some(ok) = self.webhooks.action_ok.clone() {
            body = body.child(settings_alert_banner(theme::Alert::Info, ok));
        }

        if show_create {
            body = body.child(self.render_create_form(cx));
        }

        match self.webhooks.read.clone() {
            WebhooksRead::Loading => {
                body = body.child(settings_box().p_4().child(div().text_sm().text_color(theme::muted()).child(tr("ports_loading"))));
            }
            WebhooksRead::Failed(err) => {
                body = body.child(
                    settings_box()
                        .p_4()
                        .gap_3()
                        .child(div().text_sm().text_color(theme::danger()).whitespace_normal().child(err))
                        .child(div().child(
                            Button::new("webhooks-retry").outline().small().label(tr_shared("webhooks_refresh", &[]))
                                .on_click(cx.listener(|this, _, _, cx| this.load_webhooks_inner(false, cx))),
                        )),
                );
            }
            WebhooksRead::Ready(list) => {
                body = body.child(self.render_status_banner(&list.status, cx));

                let (machine, session): (Vec<WebhookBridge>, Vec<WebhookBridge>) =
                    list.webhooks.into_iter().partition(|w| w.scope == "machine");

                body = body
                    .child(chrome::section_label(tr_shared("webhooks_section_machine", &[])))
                    .child(self.render_bridge_group("machine", machine, tr_shared("webhooks_empty_machine", &[]), cx))
                    .child(chrome::section_label(tr_shared("webhooks_section_session", &[])))
                    .child(self.render_bridge_group("session", session, tr_shared("webhooks_empty_session", &[]), cx));
            }
        }

        SettingsPage::new(header, body)
    }

    fn render_status_banner(&self, status: &WebhooksStatus, cx: &mut Context<Self>) -> Div {
        if !status.connect_linked {
            return settings_box()
                .p_4()
                .gap_2()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr_shared("webhooks_connect_off_title", &[])))
                .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("webhooks_connect_off_body", &[])))
                .child(div().pt_1().flex().child(
                    Button::new("webhooks-open-connect").primary().small().label(tr_shared("webhooks_open_connect", &[]))
                        .on_click(cx.listener(|this, _, window, cx| this.open_settings(Page::Connect, window, cx))),
                ));
        }

        let host_text = status.hook_host.clone().map(|h| format!("https://{h}")).unwrap_or_default();
        let mut box_el = settings_box().p_4().gap_2().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(chip(
                            tr_shared("webhooks_status_ready", &[]),
                            if status.connect_enabled && status.listener_open { theme::success() } else { theme::warning() },
                            if status.connect_enabled && status.listener_open { theme::success().opacity(0.14) } else { theme::warning().opacity(0.14) },
                        ))
                        .child(div().text_xs().font_family(crate::theme::MONO).text_color(theme::text()).child(host_text)),
                )
                .child(chip("127.0.0.1:8770".to_string(), theme::muted(), theme::inset())),
        );
        if !status.hook_published {
            box_el = box_el.child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("webhooks_status_first", &[])));
        }
        if let Some(err) = status.listener_error.as_deref() {
            box_el = box_el.child(div().text_xs().text_color(theme::danger()).whitespace_normal().child(
                tr_shared("webhooks_status_listener_err", &[("error", err)]),
            ));
        }
        box_el
    }

    fn render_create_form(&self, cx: &mut Context<Self>) -> Div {
        let inputs = self.webhooks.inputs.as_ref().expect("inputs inicializados");
        let busy = self.webhooks.busy;
        let show_adv = self.webhooks.show_advanced;
        let has_session = self.selected.is_some();
        let scope_session = self.webhooks.create_scope_session && has_session;

        settings_box()
            .p_4()
            .gap_3()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr_shared("webhooks_new", &[])))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(theme::muted()).child(tr_shared("webhooks_field_name", &[])))
                            .child(Input::new(&inputs.name).disabled(busy)),
                    )
                    .child(
                        div()
                            .w(px(140.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(theme::muted()).child(tr_shared("webhooks_field_port", &[])))
                            .child(Input::new(&inputs.port).disabled(busy)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xs().text_color(theme::muted()).child(tr_shared("webhooks_field_path", &[])))
                    .child(Input::new(&inputs.target_path).disabled(busy)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_xs().text_color(theme::muted()).child(tr_shared("webhooks_field_scope", &[])))
                    .child(
                        Button::new("wh-scope-machine")
                            .xsmall()
                            .when(!scope_session, |b| b.primary())
                            .when(scope_session, |b| b.outline())
                            .label(tr_shared("webhooks_scope_machine", &[]))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.webhooks.create_scope_session = false;
                                cx.notify();
                            })),
                    )
                    .when(has_session, |el| {
                        el.child(
                            Button::new("wh-scope-session")
                                .xsmall()
                                .when(scope_session, |b| b.primary())
                                .when(!scope_session, |b| b.outline())
                                .label(tr_shared("webhooks_scope_session", &[]))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.webhooks.create_scope_session = true;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div().flex().child(
                    Button::new("wh-toggle-advanced")
                        .ghost()
                        .xsmall()
                        .label(tr_shared("webhooks_advanced", &[]))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.webhooks.show_advanced = !this.webhooks.show_advanced;
                            cx.notify();
                        })),
                ),
            )
            .when(show_adv, |el| {
                el.child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_xs().text_color(theme::muted()).child(tr_shared("webhooks_field_methods", &[])))
                                .child(Input::new(&inputs.methods).disabled(busy)),
                        )
                        .child(
                            div()
                                .w(px(140.))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_xs().text_color(theme::muted()).child(tr_shared("webhooks_field_rate", &[])))
                                .child(Input::new(&inputs.rate_limit).disabled(busy)),
                        )
                        .child(
                            div()
                                .w(px(150.))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_xs().text_color(theme::muted()).child(tr_shared("webhooks_field_max_body", &[])))
                                .child(Input::new(&inputs.max_body_kb).disabled(busy)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_xs().text_color(theme::muted()).child(tr_shared("webhooks_field_ips", &[])))
                        .child(Input::new(&inputs.allowed_ips).disabled(busy)),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("wh-cancel-create")
                            .ghost()
                            .small()
                            .label(tr_shared("comum_cancelar", &[]))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.webhooks.show_create = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("wh-submit-create")
                            .primary()
                            .small()
                            .loading(busy)
                            .disabled(busy)
                            .label(if busy { tr_shared("webhooks_creating", &[]) } else { tr_shared("webhooks_create", &[]) })
                            .on_click(cx.listener(|this, _, _, cx| this.submit_create_from_form(cx))),
                    ),
            )
    }

    fn render_bridge_group(&self, prefix: &'static str, items: Vec<WebhookBridge>, empty_text: String, cx: &mut Context<Self>) -> Div {
        if items.is_empty() {
            return settings_box().p_4().child(div().text_sm().text_color(theme::muted()).child(empty_text));
        }
        let busy = self.webhooks.busy;
        let mut container = settings_box();
        for (i, bridge) in items.into_iter().enumerate() {
            let id_inspect = bridge.id.clone();
            let id_pause = bridge.id.clone();
            let id_rotate = bridge.id.clone();
            let id_delete = bridge.id.clone();
            let paused = bridge.paused;
            let url = bridge.url.clone().unwrap_or_else(|| format!("/{}", bridge.token));
            let url_copy = url.clone();
            let target = format!("127.0.0.1:{}{}", bridge.port, bridge.target_path);

            let card = webhook_bridge_card_view(
                bridge.name.clone(),
                target,
                url,
                paused,
                bridge.request_count,
                bridge.last_status,
                bridge.session_name.clone(),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new((SharedString::from(format!("wh-copy-{prefix}")), i))
                            .outline()
                            .xsmall()
                            .icon(IconName::Copy)
                            .label(tr_shared("webhooks_copy_url", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url_copy.clone()));
                                this.webhooks.action_ok = Some(tr_shared("webhooks_copied", &[]));
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new((SharedString::from(format!("wh-inspect-{prefix}")), i))
                            .primary()
                            .xsmall()
                            .label(tr_shared("webhooks_inspect", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.start_webhook_inspector(id_inspect.clone(), cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new((SharedString::from(format!("wh-pause-{prefix}")), i))
                            .outline()
                            .xsmall()
                            .disabled(busy)
                            .label(if paused { tr_shared("webhooks_resume", &[]) } else { tr_shared("webhooks_pause", &[]) })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_webhook_pause(id_pause.clone(), paused, cx);
                            })),
                    )
                    .child(
                        Button::new((SharedString::from(format!("wh-rotate-{prefix}")), i))
                            .ghost()
                            .xsmall()
                            .disabled(busy)
                            .label(tr_shared("webhooks_rotate", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.rotate_webhook(id_rotate.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new((SharedString::from(format!("wh-delete-{prefix}")), i))
                            .ghost()
                            .xsmall()
                            .disabled(busy)
                            .label(tr_shared("webhooks_delete", &[]))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_delete_webhook(id_delete.clone(), window, cx);
                            })),
                    ),
            );

            container = container.child(
                div()
                    .p_4()
                    .when(i > 0, |el| el.border_t_1().border_color(theme::border()))
                    .child(card),
            );
        }
        container
    }

    fn render_webhooks_inspector(&self, id: String, cx: &mut Context<Self>) -> SettingsPage {
        let bridge = self.webhooks.bridges().iter().find(|w| w.id == id).cloned();
        let title = bridge.as_ref().map_or_else(|| tr_shared("webhooks_title", &[]), |b| b.name.clone());
        let subtitle = bridge
            .as_ref()
            .map(|b| format!("127.0.0.1:{}{}", b.port, b.target_path))
            .unwrap_or_default();
        let url_copy = bridge.as_ref().and_then(|b| b.url.clone()).unwrap_or_default();
        let id_clear = id.clone();
        let id_rotate = id.clone();

        let header = PageHeader::new(title)
            .badge(if self.webhooks.sse_live {
                chip(tr_shared("webhooks_inspector_live", &[]), theme::success(), theme::success().opacity(0.14))
            } else {
                chip("SSE".to_string(), theme::muted(), theme::inset())
            })
            .lead(subtitle)
            .action(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("wh-insp-back")
                            .ghost()
                            .small()
                            .icon(IconName::ArrowLeft)
                            .label(tr_shared("webhooks_back_list", &[]))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.webhooks.close_inspector();
                                cx.notify();
                            })),
                    )
                    .when(!url_copy.is_empty(), |el| {
                        el.child(
                            Button::new("wh-insp-copy")
                                .outline()
                                .small()
                                .icon(IconName::Copy)
                                .label(tr_shared("webhooks_copy_url", &[]))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(url_copy.clone()));
                                    this.webhooks.action_ok = Some(tr_shared("webhooks_copied", &[]));
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("wh-insp-clear")
                            .ghost()
                            .small()
                            .label(tr_shared("webhooks_inspector_clear", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.clear_webhook_requests(id_clear.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new("wh-insp-rotate")
                            .outline()
                            .small()
                            .label(tr_shared("webhooks_rotate", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.rotate_webhook(id_rotate.clone(), cx);
                            })),
                    ),
            );

        let filter = self.webhooks.status_filter;
        let filtered: Vec<CapturedWebhookRequest> = self
            .webhooks
            .requests
            .iter()
            .filter(|r| matches_filter(filter, r.status))
            .cloned()
            .collect();
        let selected = self
            .webhooks
            .selected_req_id
            .as_deref()
            .and_then(|sid| filtered.iter().find(|r| r.id == sid))
            .or_else(|| filtered.first())
            .cloned();

        let cap = if self.webhooks.requests_capacity == 0 { 50 } else { self.webhooks.requests_capacity };
        let filter_bar = div()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .flex()
                    .gap_1()
                    .children([
                        (StatusFilter::All, tr_shared("webhooks_inspector_filter_all", &[])),
                        (StatusFilter::S2xx, "2xx".to_owned()),
                        (StatusFilter::S4xx, "4xx".to_owned()),
                        (StatusFilter::S5xx, "5xx".to_owned()),
                    ].into_iter().enumerate().map(|(i, (f, label))| {
                        let active = filter == f;
                        Button::new(("wh-filter", i))
                            .xsmall()
                            .when(active, |b| b.primary())
                            .when(!active, |b| b.outline())
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.webhooks.status_filter = f;
                                cx.notify();
                            }))
                    })),
            )
            .child(div().text_xs().font_family(crate::theme::MONO).text_color(theme::faint()).child(
                tr_shared("webhooks_inspector_memory_cap", &[("n", &self.webhooks.requests.len().to_string()), ("cap", &cap.to_string())]),
            ));

        let left_list = if let Some(err) = self.webhooks.requests_error.clone().filter(|_| filtered.is_empty()) {
            let retry_id = id.clone();
            div()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_xs().text_color(theme::danger()).whitespace_normal().child(err))
                .child(
                    div().flex().child(
                        Button::new("wh-insp-retry")
                            .outline()
                            .xsmall()
                            .label(tr_shared("webhooks_refresh", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| this.start_webhook_inspector(retry_id.clone(), cx))),
                    ),
                )
        } else if filtered.is_empty() {
            div()
                .p_4()
                .text_xs()
                .text_color(theme::muted())
                .whitespace_normal()
                .child(tr_shared("webhooks_inspector_empty", &[]))
        } else {
            div().flex().flex_col().children(filtered.iter().enumerate().map(|(i, req)| {
                let is_sel = selected.as_ref().is_some_and(|s| s.id == req.id);
                let rid = req.id.clone();
                div()
                    .id(("wh-req-row", i))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.webhooks.selected_req_id = Some(rid.clone());
                        cx.notify();
                    }))
                    .child(webhook_inspector_row_view(
                        &req.method,
                        &req.subpath,
                        req.status,
                        req.duration_ms,
                        req.request_size,
                        req.is_replay,
                        is_sel,
                    ))
            }))
        };

        let right_detail = if let Some(req) = selected {
            let tab = self.webhooks.detail_tab;
            let replaying = self.webhooks.replaying_id.as_deref() == Some(req.id.as_str());
            let wh_id = id.clone();
            let req_id_replay = req.id.clone();
            let curl_cmd = build_curl(&req);
            let curl_copy = curl_cmd.clone();

            let mut detail = div()
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(status_pill(req.status))
                                .child(div().text_sm().font_family(crate::theme::MONO).font_weight(FontWeight::SEMIBOLD).child(format!("{} {}", req.method, req.subpath))),
                        )
                        .child(
                            Button::new("wh-replay-btn")
                                .primary()
                                .small()
                                .loading(replaying)
                                .disabled(self.webhooks.replaying_id.is_some())
                                .label(if replaying {
                                    tr_shared("webhooks_inspector_replaying", &[])
                                } else {
                                    tr_shared("webhooks_inspector_replay", &[])
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.replay_webhook_request(wh_id.clone(), req_id_replay.clone(), cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family(crate::theme::MONO)
                        .text_color(theme::faint())
                        .child(format!(
                            "{} · {} · {} · {} ms",
                            req.id,
                            req.source_ip.as_deref().unwrap_or("local"),
                            format_bytes(req.request_size),
                            req.duration_ms
                        )),
                )
                .when_some(req.error.clone(), |el, err| {
                    el.child(settings_alert_banner(theme::Alert::Warning, err))
                })
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .border_b_1()
                        .border_color(theme::border())
                        .pb_2()
                        .children([
                            (DetailTab::Request, tr_shared("webhooks_inspector_tab_req", &[])),
                            (DetailTab::Response, tr_shared("webhooks_inspector_tab_res", &[])),
                            (DetailTab::Curl, tr_shared("webhooks_inspector_tab_curl", &[])),
                        ].into_iter().enumerate().map(|(i, (t, label))| {
                            let active = tab == t;
                            Button::new(("wh-det-tab", i))
                                .xsmall()
                                .when(active, |b| b.primary())
                                .when(!active, |b| b.ghost())
                                .label(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.webhooks.detail_tab = t;
                                    cx.notify();
                                }))
                        })),
                );

            match tab {
                DetailTab::Request => {
                    detail = detail
                        .child(render_headers_block(&req.request_headers))
                        .when(req.request_body_truncated, |el| {
                            el.child(div().text_xs().text_color(theme::warning()).child(tr_shared("webhooks_inspector_body_truncated", &[])))
                        })
                        .child(render_code_block(pretty_body(&req.request_body)));
                }
                DetailTab::Response => {
                    detail = detail
                        .child(render_headers_block(&req.response_headers))
                        .when(req.response_body_truncated, |el| {
                            el.child(div().text_xs().text_color(theme::warning()).child(tr_shared("webhooks_inspector_body_truncated", &[])))
                        })
                        .child(render_code_block(pretty_body(&req.response_body)));
                }
                DetailTab::Curl => {
                    detail = detail
                        .child(
                            div().flex().child(
                                Button::new("wh-copy-curl")
                                    .outline()
                                    .xsmall()
                                    .icon(IconName::Copy)
                                    .label(tr_shared("webhooks_inspector_copy_curl", &[]))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(curl_copy.clone()));
                                        this.webhooks.action_ok = Some(tr_shared("webhooks_inspector_curl_copied", &[]));
                                        cx.notify();
                                    })),
                            ),
                        )
                        .child(render_code_block(curl_cmd));
                }
            }
            detail
        } else {
            div().p_4().text_xs().text_color(theme::muted()).child(tr_shared("webhooks_inspector_empty", &[]))
        };

        let mut body = div().flex().flex_col().gap_3();
        if let Some(err) = self.webhooks.action_error.clone() {
            body = body.child(settings_alert_banner(theme::Alert::Danger, err));
        }
        if let Some(ok) = self.webhooks.action_ok.clone() {
            body = body.child(settings_alert_banner(theme::Alert::Info, ok));
        }
        body = body.child(filter_bar).child(
            settings_box().child(
                div()
                    .flex()
                    .min_h(px(460.))
                    .child(
                        div()
                            .w(px(360.))
                            .flex_shrink_0()
                            .border_r_1()
                            .border_color(theme::border())
                            .bg(theme::chrome())
                            .child(left_list),
                    )
                    .child(div().flex_1().min_w_0().child(right_detail)),
            ),
        );

        SettingsPage::new(header, body)
    }
}

fn render_headers_block(headers: &[(String, String)]) -> Div {
    let mut box_el = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(tr_shared("webhooks_inspector_headers", &[])));
    if headers.is_empty() {
        return box_el.child(div().text_xs().text_color(theme::faint()).child("—"));
    }
    let mut table = div()
        .rounded(px(6.))
        .bg(theme::inset())
        .border_1()
        .border_color(theme::border())
        .p_2()
        .flex()
        .flex_col()
        .gap(px(3.));
    for (k, v) in headers {
        table = table.child(
            div()
                .flex()
                .gap_2()
                .text_xs()
                .font_family(crate::theme::MONO)
                .child(div().w(px(160.)).flex_shrink_0().text_color(theme::muted()).truncate().child(k.clone()))
                .child(div().flex_1().min_w_0().text_color(theme::text()).whitespace_normal().child(v.clone())),
        );
    }
    box_el = box_el.child(table);
    box_el
}

fn render_code_block(text: String) -> Div {
    div()
        .rounded(px(6.))
        .bg(theme::inset())
        .border_1()
        .border_color(theme::border())
        .p_3()
        .text_xs()
        .font_family(crate::theme::MONO)
        .text_color(theme::text())
        .whitespace_normal()
        .child(text)
}
