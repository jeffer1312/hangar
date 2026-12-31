//! Cartões dos anéis do compositor. O de contexto mostra a ocupação e o uso da sessão. O de uso (o `account_usage` do
//! Zeron) mostra as contas dos agentes agrupadas por harness, com ícone da marca, filtro rápido, plano e as janelas
//! compactas de sessão e semana. Lê a mesma lista da página Contas e só quando abre: o servidor devolve a cota guardada,
//! sem releitura periódica daqui.
use super::*;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UsageBarView {
    pub label: String,
    pub pct: f64,
    pub short_reset: String,
    pub tooltip: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum UsageQuotaView {
    Bars { bars: Vec<UsageBarView>, stale: Option<String>, cause: Option<String> },
    Note(String),
    Nothing,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UsageRowView {
    pub id: String,
    pub provider: String,
    pub title: String,
    pub email: Option<String>,
    pub plan: Option<String>,
    pub in_use: bool,
    pub exhausted: bool,
    /// Lugar na ordem do dono; `None` segue a escolha automática.
    pub position: Option<usize>,
    pub quota: UsageQuotaView,
}

const HARNESS_ORDER: [&str; 5] = ["chatgpt", "claude", "codex", "antigravity", "other"];

fn usage_group_key(c: &Credential, proxy: bool) -> &'static str {
    if proxy && matches!(c.kind.as_str(), "codex" | "cliproxy") {
        "chatgpt"
    } else {
        match c.kind.as_str() {
            "claude" => "claude",
            "codex" => "codex",
            "antigravity" => "antigravity",
            _ => "other",
        }
    }
}

fn usage_group_icon(group: &str) -> &'static str {
    match group {
        "chatgpt" | "codex" => "codex",
        "claude" => "claude",
        "antigravity" => "antigravity",
        _ => "",
    }
}

fn usage_group_label(group: &str) -> String {
    match group {
        "chatgpt" => "ChatGPT".to_owned(),
        "claude" | "codex" | "antigravity" => side::agent_label(group),
        _ => tr("accounts_list_filter_other"),
    }
}

fn effective_quota(c: &Credential, proxy: bool) -> Option<&Quota> {
    if proxy && c.kind == "codex" { c.cliproxy_quota.as_ref() } else { c.quota.as_ref() }
}

/// Maior uso nas janelas gerais da cota (alinhado ao servidor: exclui janelas por modelo).
fn general_quota_max_pct(quota: Option<&Quota>) -> Option<f64> {
    let quota = quota.filter(|q| q.state == "lida")?;
    quota.windows.iter()
        .filter(|w| !w.por_modelo && w.pct.is_finite())
        .map(|w| w.pct)
        .reduce(f64::max)
}

fn account_available(c: &Credential, quota: Option<&Quota>, max_pct: Option<f64>) -> bool {
    let login_ok = c.login.as_ref().is_none_or(|l| {
        l.logged_in != Some(false) && l.reason.as_deref() != Some("cli-ausente")
    });
    let quota_ok = quota.is_none_or(|q| !matches!(q.state.as_str(), "expirada" | "sem_credencial"));
    login_ok && quota_ok && max_pct.is_none_or(|p| p < 99.)
}

/// Agrupa as credenciais por harness na ordem canônica, promovendo o grupo da conta em uso para o topo.
fn group_credentials<'a>(list: Vec<&'a Credential>, current: Option<&str>, proxy: bool) -> Vec<(&'static str, Vec<&'a Credential>)> {
    let mut buckets: HashMap<&'static str, Vec<&'a Credential>> = HashMap::new();
    for c in list {
        buckets.entry(usage_group_key(c, proxy)).or_default().push(c);
    }
    let active_group = current.and_then(|id| {
        buckets.iter().find_map(|(key, items)| items.iter().any(|c| c.id == id).then_some(*key))
    });
    let mut ordered = Vec::with_capacity(buckets.len());
    if let Some(active) = active_group && let Some(mut items) = buckets.remove(active) {
        items.sort_by_key(|c| Some(c.id.as_str()) != current);
        ordered.push((active, items));
    }
    for key in HARNESS_ORDER {
        if let Some(items) = buckets.remove(key) {
            ordered.push((key, items));
        }
    }
    // A ordem do dono vem antes da conta em uso; a das contas ChatGPT do proxy não é essa.
    for (_, items) in ordered.iter_mut().filter(|(key, _)| *key != "chatgpt") {
        items.sort_by_key(|c| c.pin.unwrap_or(u32::MAX));
    }
    ordered
}

fn account_in_use<'a>(list: &'a [Credential], session: Option<&SessionInfo>) -> Option<&'a Credential> {
    let provider = session.map(|s| s.provider.as_str()).filter(|p| !p.is_empty()).unwrap_or("claude");
    let account = session.and_then(|s| s.conta.as_deref());
    if let Some(binding) = session.and_then(|s| s.engine_binding.as_deref()) {
        let id = format!("cliproxy-binding:{binding}");
        return list.iter().find(|c| c.id == id);
    }
    if session.is_some_and(SessionInfo::uses_engine_account) {
        return list.iter().find(|c| matches!(c.kind.as_str(), "codex" | "cliproxy") && account == Some(c.id.as_str()));
    }
    if provider == "claude" && session.is_some_and(|s| s.engine.as_deref().is_some_and(|e| !e.is_empty())) { return None; }
    list.iter().find(|c| c.kind == provider && account.map_or(c.active, |id| id == c.id))
}

/// Nome, plano e janelas (rótulo como o servidor manda, "5h", "7d" ou o modelo, e % usada) da conta que atende a sessão.
pub(in crate::app) struct SideAccount { pub name: String, pub plan: Option<String>, pub limits: Vec<(String, f64)> }

fn proxy_windows(credential: &Credential) -> Option<&[QuotaWindow]> {
    let quota = if credential.kind == "cliproxy" { credential.quota.as_ref() } else { credential.cliproxy_quota.as_ref() }?;
    (quota.state == "lida" && !quota.windows.is_empty()).then_some(quota.windows.as_slice())
}

/// A ocupação do contexto em número grande; sem leitura, um traço.
fn big_percent(level: Option<chrome::ContextLevel>) -> Div {
    div().flex_shrink_0().text_size(px(28.)).line_height(px(32.)).font_weight(FontWeight::SEMIBOLD).text_color(chrome::level_text(level, theme::text()))
        .child(level.map(|l| format!("{}%", l.pct.round())).unwrap_or_else(|| "—".into()))
}

/// O número grande, a barra com o risco e a linha de onde o Claude compacta.
pub(crate) fn context_gauge(level: Option<chrome::ContextLevel>, window: Option<String>, line: Option<String>, change: Option<AnyElement>) -> Div {
    let number = div().px(px(8.)).flex().items_baseline().gap(px(8.))
        .child(big_percent(level))
        .child(div().min_w_0().truncate().text_xs().text_color(theme::faint())
            .child(window.map_or_else(|| tr("side_ctx_label"), |w| format!("{} · {w}", tr("side_ctx_label")))));
    let gauge = match level {
        Some(level) => div().px(px(8.)).pt(px(8.)).pb(px(6.)).child(chrome::context_meter(level))
            .when(line.is_some() || change.is_some(), |el| el.child(div().pt(px(6.)).flex().items_center().justify_between().gap(px(8.))
                .child(div().flex_1().min_w_0().text_xs().text_color(theme::muted()).whitespace_normal().children(line)).children(change))),
        None => div().px(px(8.)).pt(px(4.)).pb(px(6.)).text_xs().text_color(theme::muted()).whitespace_normal().child(tr("side_ctx_unknown")),
    };
    div().w_full().flex().flex_col().gap(px(2.)).child(number).child(gauge)
}

/// O cartão do anel de contexto: a régua até a compactação, cache e custo lado a lado, e o uso da sessão em barras.
struct ContextCard<'a> {
    level: Option<chrome::ContextLevel>,
    window: Option<String>,
    status: Option<&'a crate::status::StatusFields>,
    line: Option<String>,
    change: Option<AnyElement>,
    limit: Option<Div>,
    cost: Option<String>,
    cache: Option<crate::chat::LastCache>,
    stats: Option<&'a crate::api::dto::Stats>,
}

/// Onde fica o rótulo da compactação sob a régua, e se o zero e o total cabem ao lado dele.
fn ruler_labels(at: f64) -> (f32, bool, bool) {
    ((at / 100.).clamp(0.2, 0.8) as f32, at >= 30., at <= 70.)
}

fn context_ruler(level: chrome::ContextLevel, total: Option<f64>, compact_at: Option<f64>) -> Div {
    let used = level.pct.clamp(0., 100.);
    let mark = level.compact.zip(compact_at);
    let track = div().relative().h(px(8.)).w_full().rounded_full().bg(theme::quiet_fill())
        .children(mark.filter(|(at, _)| *at > used).map(|(at, _)| div().absolute().top_0().bottom_0().left(relative((used / 100.) as f32))
            .w(relative(((at - used) / 100.) as f32)).bg(gpui::pattern_slash(level.color().opacity(0.4), 2., 4.))))
        .child(div().h_full().rounded_full().bg(level.color()).w(relative((used / 100.) as f32)))
        .children(mark.map(|(at, _)| chrome::compact_tick(at)));
    let (place, zero, full) = mark.map_or((0.5, true, true), |(at, _)| ruler_labels(at));
    let labels = div().relative().h(px(16.)).flex().justify_between().text_size(px(11.)).line_height(px(16.)).text_color(theme::muted())
        .child(div().when(zero, |el| el.child("0")))
        .child(div().when(full, |el| el.children(total.map(side::quantity))))
        .children(mark.map(|(_, tokens)| div().absolute().top_0().left(relative(place)).ml(px(-80.)).w(px(160.)).text_center().whitespace_nowrap()
            .font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr("ctx_card_compacts_about").replace("{at}", &side::quantity(tokens)))));
    div().w_full().flex().flex_col().gap(px(4.)).child(track).child(labels)
}

/// Uma medida com o total à direita, a barra das partes e a legenda.
fn split_metric(name: String, headline: Option<String>, parts: Vec<(f64, Hsla, [Div; 2])>) -> Div {
    let bar = costs::stack_bar(parts.iter().map(|(share, color, _)| (*share, *color)).collect()).h(px(5.)).gap(px(1.)).rounded_full();
    let legend = div().flex().flex_wrap().gap_x(px(12.)).gap_y(px(2.)).children(parts.into_iter().map(|(_, color, label)| div().flex().items_center().gap(px(4.))
        .whitespace_nowrap().child(costs::swatch(color).size(px(7.))).children(label)));
    div().flex().flex_col().gap(px(5.)).text_size(px(11.5)).text_color(theme::muted())
        .child(div().flex().items_center().justify_between().gap(px(8.)).text_size(px(12.)).text_color(theme::text())
            .child(div().min_w_0().truncate().child(name)).children(headline.map(|text| div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).child(text))))
        .child(bar).child(legend)
}

fn session_metrics(stats: &crate::api::dto::Stats) -> Vec<Div> {
    let strong = |text: String| div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(text);
    let plain = |text: String| div().child(text);
    let time = |ms: f64| side::duration(ms).replace('.', &tr("decimal"));
    let positive = |value: Option<f64>| value.filter(|v| *v > 0.);
    let mut groups = Vec::new();
    let tokens = side::token_parts(stats);
    let sum = tokens.iter().sum::<u64>();
    if sum > 0 {
        let parts = tokens.into_iter().zip([(theme::success(), "ctx_card_cell_cache"), (theme::accent(), "ctx_card_cell_in"), (theme::warning(), "ctx_card_cell_out")])
            .filter(|(count, _)| *count > 0)
            .map(|(count, (color, label))| (count as f64, color, [strong(side::quantity(count as f64)), plain(tr(label))])).collect();
        groups.push(split_metric(tr("ctx_card_tokens"), Some(tr("ctx_card_tokens_total").replace("{n}", &side::quantity(sum as f64))), parts));
    }
    let first = positive(stats.ttft_ms).map(|ms| tr("ctx_card_first_reply").replace("{t}", &time(ms)));
    let parts = [(stats.llm_ms, theme::accent(), "ctx_card_llm"), (stats.tool_ms, theme::muted().opacity(0.45), "ctx_card_tools")].into_iter()
        .filter_map(|(ms, color, label)| positive(ms).map(|ms| (ms, color, [plain(tr(label)), strong(time(ms))]))).collect::<Vec<_>>();
    if !parts.is_empty() { groups.push(split_metric(tr("ctx_card_time"), first, parts)); }
    let rate = |value: Option<f64>, exact: bool| positive(value).map(|v| format!("{}{}", if exact { "" } else { "~" }, v.round()));
    let now = rate(stats.tok_s_now, stats.tok_s_exact);
    let others = [(rate(stats.tok_s_recent, stats.tok_s_exact), "ctx_card_cell_recent"), (rate(stats.tok_s, false), "ctx_card_cell_average")].into_iter()
        .filter_map(|(value, label)| value.map(|value| div().flex().gap(px(4.)).whitespace_nowrap().child(tr(label)).child(strong(value)))).collect::<Vec<_>>();
    if now.is_some() || !others.is_empty() {
        let unit = tr(if now.is_some() { "ctx_card_rate_unit" } else { "ctx_card_rate_unit_only" });
        groups.push(div().pt(px(10.)).border_t_1().border_color(theme::border()).flex().items_baseline().justify_between().gap(px(8.)).text_size(px(11.5)).text_color(theme::muted())
            .child(div().flex().items_baseline().gap(px(4.)).children(now.map(|now| strong(now).text_size(px(15.)))).child(unit))
            .child(div().flex().gap(px(12.)).children(others)));
    }
    groups
}

fn context_card(ContextCard { level, window, status, line, change, limit, cost, cache, stats }: ContextCard) -> Div {
    let note = |text: String| div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(text);
    let head = div().flex().items_center().justify_between().gap(px(8.)).min_h(px(24.))
        .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(tr("accounts_engine_window").to_uppercase()))
        .children(change.map(|change| div().mr(px(-6.)).child(change)));
    let (total, compact_at) = (status.and_then(|s| s.ctx_total), status.and_then(|s| s.ctx_compact_at));
    let left = compact_at.zip(status.and_then(|s| s.ctx_used)).map(|(at, used)| at - used).filter(|left| *left > 0.);
    let number = div().flex().items_end().justify_between().gap(px(10.))
        .child(div().min_w_0().flex().items_baseline().gap(px(8.)).child(big_percent(level))
            .children(window.map(|window| div().min_w_0().truncate().text_size(px(12.)).text_color(theme::muted()).child(window))))
        .children(left.map(|left| div().flex_shrink_0().flex().flex_col().items_end().text_size(px(11.5)).line_height(px(15.)).text_color(theme::muted())
            .child(div().text_size(px(13.)).line_height(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(chrome::level_text(level, theme::text())).child(side::quantity(left)))
            .child(tr("ctx_card_until_compact"))));
    let hero = div().px(px(18.)).pt(px(10.)).pb(px(12.)).flex().flex_col().child(head).child(number)
        .map(|el| match level {
            Some(level) => el.child(context_ruler(level, total, compact_at).mt(px(10.))).children(line.filter(|_| left.is_none()).map(|line| note(line).pt(px(4.)))),
            None => el.child(note(tr("side_ctx_unknown")).pt(px(4.))),
        })
        .children(limit.map(|limit| limit.mt(px(10.))));

    let cell = |label: String, value: Div, under: Option<String>| div().flex_1().min_w_0().px(px(18.)).py(px(11.)).flex().flex_col().gap(px(3.))
        .child(div().truncate().text_size(px(12.)).text_color(theme::muted()).child(label))
        .child(value.min_w_0().text_size(px(17.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()))
        .children(under.map(|text| div().whitespace_normal().text_size(px(11.5)).text_color(theme::muted()).child(text)));
    let lasts = cache.map(|cache| crate::chat::cache_left(cache, side::now_seconds()));
    let expired = lasts.as_ref().is_some_and(|(_, _, label)| label.is_none());
    let pill = lasts.map(|(_, ending, label)| {
        let (text, tone, ink) = match label {
            None => (tr("ctx_card_cache_expired"), theme::muted(), theme::muted()),
            Some(label) if ending => (tr("ctx_card_cache_ending").replace("{label}", &label), theme::warning(), theme::warning_text()),
            Some(label) => (tr("ctx_card_cache_lasts").replace("{label}", &label), theme::success(), theme::success_text()),
        };
        div().min_w_0().px(px(7.)).rounded_full().bg(tone.opacity(0.13)).flex().items_center().gap(px(5.)).text_size(px(11.5)).line_height(px(18.)).text_color(ink)
            .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(tone)).child(div().min_w_0().truncate().child(text))
    });
    let share = stats.and_then(|s| s.cache_pct).map(|pct| format!("{}%", pct.round()));
    let read = stats.map(|s| s.cache_read_tok).filter(|n| *n > 0).map(|n| tr("ctx_card_cache_read").replace("{n}", &side::quantity(n as f64)));
    let cache_cell = (share.is_some() || pill.is_some()).then(|| cell(tr("ctx_card_prompt_cache"),
        div().flex().items_center().gap(px(7.)).children(share.map(|share| div().flex_shrink_0().child(share))).children(pill), read));
    let count = |n: u64, one: String, many: String| format!("{} {}", harness::grouped_number(n), if n == 1 { one } else { many });
    let turns = stats.map(|s| count(s.turns, tr_shared("usage_tile_turn", &[]), tr_shared("uso_num_turnos", &[])));
    let calls = stats.map(|s| count(s.steps, tr("ctx_card_cell_call"), tr_shared("uso_num_chamadas", &[])));
    let cost_cell = match (cost, turns.zip(calls)) {
        (Some(cost), uses) => Some(cell(tr("row_layout_item_cost"), div().truncate().child(cost), uses.map(|(turns, calls)| format!("{turns} · {calls}")))),
        (None, Some((turns, calls))) => Some(cell(tr("usage_card_session"), div().truncate().child(turns), Some(calls))),
        (None, None) => None,
    };
    let split = cache_cell.is_some() && cost_cell.is_some();
    let metrics = stats.map(session_metrics).unwrap_or_default();
    // Sem nada embaixo, a faixa é o pé do cartão e acompanha o canto dele.
    let last = metrics.is_empty() && !expired;
    let strip = (cache_cell.is_some() || cost_cell.is_some()).then(|| div().border_t_1().border_color(theme::border()).bg(theme::quiet_fill().opacity(0.5)).flex()
        .map(|el| if last { el.rounded_b(px(11.)) } else { el.border_b_1() })
        .children(cache_cell).children(cost_cell.map(|el| el.when(split, |el| el.border_l_1().border_color(theme::border())))));
    div().rounded(px(11.)).bg(theme::boxed()).flex().flex_col().child(hero).children(strip)
        .when(expired, |el| el.child(note(tr("ctx_card_cache_expired_note")).px(px(18.)).pt(px(10.)).when(metrics.is_empty(), |el| el.pb(px(12.)))))
        .when(!metrics.is_empty(), |el| el.child(div().px(px(18.)).pt(px(12.)).pb(px(14.)).flex().flex_col().gap(px(12.)).children(metrics)))
}

struct UsageActionCtx<'a> {
    session: Option<&'a SessionInfo>,
    proxy: bool,
    movable: bool,
    idle: bool,
    transfer: Option<(super::sidebar::Target, String, String)>,
    fill: f32,
    stacked: bool,
}

impl Hangar {
    /// Abre ou fecha o cartão, fechando o painel que estiver aberto sobre o compositor.
    pub(in crate::app) fn toggle_usage_card(&mut self, cx: &mut Context<Self>) {
        let open = !self.accounts.card || self.accounts.card_top;
        self.close_popups();
        (self.accounts.card, self.accounts.card_top) = (open, false);
        if open {
            (self.accounts.card_filter, self.accounts.order_error) = (None, None);
            self.accounts.card_since = Some(Instant::now());
            self.load_session_accounts(cx);
        }
        cx.notify();
    }

    /// O anel de contexto abre o cartão dele pela mesma regra do de contas.
    pub(in crate::app) fn toggle_context_card(&mut self, cx: &mut Context<Self>) {
        let open = !self.context_card;
        self.close_popups();
        self.context_card = open;
        cx.notify();
    }

    /// Cartão do anel de contexto, no padrão do de contas. No visual anterior, o uso da sessão vem numa grade de duas colunas.
    pub(in crate::app) fn render_context_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut status = self.status();
        // O risco acompanha o slider antes de salvar.
        if let (Some(status), Some(at)) = (status.as_mut(), self.picked_compact_point()) { (status.ctx_compact_at, status.ctx_compact_auto) = (at, at.is_none()); }
        let level = status.as_ref().and_then(chrome::ContextLevel::of);
        let before = theme::before_themes();
        let amount: fn(f64) -> String = if before { side::tokens } else { side::quantity };
        let window = match (status.as_ref().and_then(|s| s.ctx_used), status.as_ref().and_then(|s| s.ctx_total)) {
            (Some(used), Some(total)) => Some(tr("side_ctx_of").replace("{used}", &amount(used)).replace("{total}", &amount(total))),
            (None, Some(total)) => Some(amount(total)),
            _ => None,
        };
        let open = self.compact_limit.open_at(&compact_limit::Place::Card);
        let change = (level.is_some() && self.compact_limit_editable()).then(|| popup::anchor(div().flex_shrink_0(), crate::tour::anchors::COMPACT_LIMIT)
            .child(compact_limit::change_button("compact-limit-open", if open { "compact_limit_close" } else if before { "compact_limit_change" } else { "compact_limit_change_limit" })
                .on_click(cx.listener(|this, _, window, cx| this.toggle_compact_limit(compact_limit::Place::Card, window, cx)))).into_any_element());
        let line = side::compact_line(status.as_ref(), amount).or_else(|| (change.is_some() && status.as_ref().is_some_and(|s| s.ctx_compact_auto)).then(|| tr_shared("ctx_compacts_auto", &[])));
        let limit = (open && change.is_some()).then(|| div().mb(px(6.)).pt(px(10.)).border_t_1().border_color(theme::border())
            .child(self.render_compact_limit(cx)));
        if !before {
            let cost = status.as_ref().and_then(|s| s.cost_usd).map(|usd| self.money(usd));
            return context_card(ContextCard { level, window, status: status.as_ref(), line, change, limit, cost,
                cache: crate::chat::last_cache(&self.chat.events), stats: self.stats.as_ref() }).into_any_element();
        }
        let cells = self.stats.as_ref().map(side::stats_cells).unwrap_or_default();
        let grid = (!cells.is_empty()).then(|| div().px(px(8.)).pb(px(4.)).flex().flex_wrap().gap_y(px(6.))
            .children(cells.into_iter().map(|(label, value)| div().w(relative(0.5)).pr(px(12.)).flex().items_baseline().justify_between().gap(px(8.))
                .text_size(px(12.))
                .child(div().min_w_0().truncate().text_color(theme::muted()).child(label))
                .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(value)))));
        div().p(px(popup::INSET)).rounded_md().bg(theme::popup_content_fill()).flex().flex_col().gap(px(2.))
            .child(popup::title(tr("ring_context"), None))
            .child(context_gauge(level, window, line, change))
            .children(limit.map(|limit| limit.mx(px(8.))))
            .when_some(grid, |el, grid| el.child(popup::separator()).child(popup::title(tr("ctx_card_usage"), None)).child(grid))
            .into_any_element()
    }

    /// A pílula da barra do topo abre o mesmo cartão, só que preso a ela.
    pub(in crate::app) fn toggle_top_usage_card(&mut self, cx: &mut Context<Self>) {
        let open = !(self.accounts.card && self.accounts.card_top);
        self.close_popups();
        (self.accounts.card, self.accounts.card_top) = (open, open);
        if open {
            (self.accounts.card_filter, self.accounts.order_error) = (None, None);
            self.accounts.card_since = Some(Instant::now());
            self.load_session_accounts(cx);
        }
        cx.notify();
    }

    /// Relê a lista de contas (com a cota guardada do servidor), para a pílula da barra do topo.
    pub(in crate::app) fn refresh_default_account(&mut self, cx: &mut Context<Self>) {
        self.load_session_accounts(cx);
    }

    /// A conta da sessão em foco para a pílula da barra do topo: provider, nome e a janela mais cheia, com o rótulo dela
    /// (o `piorJanela` do web). Sem sessão, o Claude; conta ausente (servidor sem o campo) é a padrão do provider.
    /// `None` antes da lista chegar ou sem conta daquele provider.
    pub(in crate::app) fn focused_account(&self) -> Option<(String, String, Option<(String, f64)>)> {
        let c = account_in_use(self.session_accounts().ok()?, self.selected.as_ref())?;
        let login = c.login.as_ref().filter(|l| l.logged_in == Some(true));
        let title = c.alias.clone().filter(|a| !a.is_empty()).or_else(|| login.and_then(|l| l.email.clone())).unwrap_or_else(|| c.name.clone());
        let model = self.status().and_then(|s| s.model).map(|m| m.to_lowercase());
        let window = if self.has_proxy_session() {
            proxy_windows(c).and_then(|windows| windows.iter().filter(|w| !w.por_modelo).max_by(|a, b| a.pct.total_cmp(&b.pct)))
                .map(|w| (w.label.clone(), w.pct))
        } else {
            match build_row(c, &HashMap::new(), false, now()).quota {
                QuotaView::Bars { bars, .. } if c.kind == "antigravity" => {
                    let bars = agy_group(bars, model.as_deref());
                    fullest(&bars, None).map(|b| (b.label.clone(), b.pct))
                }
                QuotaView::Bars { bars, .. } => fullest(&bars, model.as_deref()).map(|b| (b.label.clone(), b.pct)),
                _ => None,
            }
        };
        Some((c.kind.clone(), title, window))
    }

    /// A conta da sessão e as janelas dela para o painel lateral, na ordem da lista de contas.
    pub(in crate::app) fn side_account(&self) -> Option<SideAccount> {
        let c = account_in_use(self.session_accounts().ok()?, self.selected.as_ref())?;
        let login = c.login.as_ref().filter(|l| l.logged_in == Some(true));
        let name = c.alias.clone().filter(|a| !a.is_empty()).unwrap_or_else(|| c.name.clone());
        let limits = if self.has_proxy_session() {
            proxy_windows(c).into_iter().flatten().map(|w| (w.label.clone(), w.pct)).collect()
        } else if c.kind == "antigravity" {
            match build_row(c, &HashMap::new(), false, now()).quota {
                QuotaView::Bars { bars, .. } => agy_group(bars, self.status().and_then(|s| s.model).map(|m| m.to_lowercase()).as_deref())
                    .into_iter().map(|b| (b.label, b.pct)).collect(),
                _ => Vec::new(),
            }
        } else {
            c.quota.as_ref().filter(|q| q.state == "lida").map(|q| q.windows.iter().filter(|w| w.pct.is_finite()).map(|w| (w.label.clone(), w.pct)).collect()).unwrap_or_default()
        };
        Some(SideAccount { name, plan: login.and_then(|l| l.plan.clone()).filter(|p| !p.is_empty()), limits })
    }

    pub(in crate::app) fn has_proxy_session(&self) -> bool {
        self.selected.as_ref().is_some_and(SessionInfo::uses_engine_account)
            || self.session_engine().is_some_and(|e| e.cliproxy_accounts.is_some())
    }

    pub(in crate::app) fn focused_proxy_pct(&self) -> Option<f64> {
        let session = self.selected.as_ref().filter(|s| s.uses_engine_account())?;
        let c = account_in_use(self.session_accounts().ok()?, Some(session))?;
        let windows = proxy_windows(c)?;
        windows.iter().find(|w| w.label == "5h").or_else(|| windows.iter().find(|w| w.label == "7d")).map(|w| w.pct)
    }

    pub(in crate::app) fn focused_proxy_quota(&self) -> String {
        let Some(c) = self.selected.as_ref().filter(|s| s.uses_engine_account())
            .and_then(|s| account_in_use(self.session_accounts().ok()?, Some(s))) else { return String::new() };
        proxy_windows(c).into_iter().flatten().filter(|w| matches!(w.label.as_str(), "5h" | "7d"))
            .map(|w| format!("{} {}%", w.label, w.pct.round())).collect::<Vec<_>>().join(" · ")
    }

    fn render_usage_filter_bar(&self, groups: &[(&'static str, Vec<&Credential>)], total_count: usize,
        active_filter: Option<&str>, cx: &mut Context<Self>) -> Div
    {
        let all_active = active_filter.is_none();
        let all_label = tr("accounts_list_filter_all");
        let all_btn = Button::new("usage-filter-all").ghost().small().h_auto().p_0().rounded_full()
            .toggled(all_active).accessibility_label(format!("{all_label} ({total_count})"))
            .child(usage_filter_chip(None, all_label, total_count, all_active))
            .on_click(cx.listener(|this, _, _, cx| {
                this.accounts.card_filter = None;
                cx.notify();
            }));
        let group_btns = groups.iter().map(|(key, items)| {
            let key = *key;
            let label = usage_group_label(key);
            let icon = usage_group_icon(key);
            let active = active_filter == Some(key);
            let count = items.len();
            Button::new(SharedString::from(format!("usage-filter-{key}"))).ghost().small().h_auto().p_0().rounded_full()
                .toggled(active).accessibility_label(format!("{label} ({count})"))
                .child(usage_filter_chip((!icon.is_empty()).then_some(icon), label, count, active))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.accounts.card_filter = Some(key.to_owned());
                    cx.notify();
                }))
        });
        div().px(px(6.)).pb(px(6.)).flex().flex_wrap().items_center().gap(px(5.))
            .child(all_btn)
            .children(group_btns)
    }

    fn render_usage_action_row(&self, c: &Credential, view: &UsageRowView, pct: Option<f64>,
        action: &UsageActionCtx<'_>, cx: &mut Context<Self>) -> AnyElement
    {
        let target = c.id.strip_prefix("claude:").map(str::to_owned)
            .filter(|_| action.movable && action.idle && c.kind == "claude" && !view.in_use && pct.is_none_or(|p| p < 99.));
        let chatgpt = action.proxy && matches!(c.kind.as_str(), "codex" | "cliproxy");
        let row = usage_account_row_view(view, action.fill, action.stacked);
        if chatgpt && action.movable && !view.in_use {
            let account = self.session_engine().filter(|e| e.cliproxy_error.is_none()).and_then(|e|
                e.cliproxy_accounts.as_ref()?.iter().find(|a| a.credential_id == c.id
                    && (e.cliproxy_binding.is_none() || e.cliproxy_bound_account.as_ref().is_some_and(|bound| bound.account == a.account))))
                .map(|a| a.account.clone());
            let available = action.idle && account.is_some() && pct.is_none_or(|p| p < 99.);
            let label = c.alias.clone().filter(|a| !a.is_empty()).unwrap_or_else(|| c.name.clone());
            let aria = tr("sidebar_proxy_title").replace("{n}", &label);
            let warn = pct.filter(|p| *p >= 95.);
            return Button::new(SharedString::from(format!("usage-proxy-{}", c.id))).ghost().w_full().h_auto().p_0().rounded(px(9.))
                .disabled(!available).accessibility_label(aria).child(row)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let (Some(owner), Some(account)) = (this.selected_target(), account.as_ref()) {
                        this.close_popups();
                        this.confirm_engine_account(owner, account.clone(), label.clone(), warn, window, cx);
                    }
                })).into_any_element();
        }
        if action.movable && !action.proxy && (c.kind == "codex" || (c.kind == "claude" && action.session.is_some_and(|s| s.provider == "antigravity"))) {
            let account = if c.kind == "claude" { Some(c.id.clone()) } else { c.codex_account.clone() };
            let connected = c.login.as_ref().is_some_and(|l| l.logged_in == Some(true));
            let source = action.transfer.clone();
            let available = source.is_some() && account.is_some() && connected && (c.id.starts_with("codex:") || c.id.starts_with("claude:"));
            let title = tr("session_transfer_account_aria").replace("{name}", &action.session.map(|s| s.name.clone()).unwrap_or_default())
                .replace("{account}", c.alias.as_deref().filter(|a| !a.is_empty()).unwrap_or(&c.name));
            return Button::new(SharedString::from(format!("usage-transfer-{}", c.id))).ghost().w_full().h_auto().p_0().rounded(px(9.))
                .disabled(!available).accessibility_label(title).child(row)
                .when(!connected, |b| b.tooltip(tr("create_codex_disconnected")))
                .when(!available && connected, |b| b.tooltip(tr("session_transfer_unavailable")))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if cx.has_active_drag() { return; }
                    let (Some((target, life, jsonl)), Some(account)) = (&source, &account) else { return };
                    this.close_popups();
                    this.open_transfer(target.clone(), life.clone(), jsonl.clone(), account.clone(), window, cx);
                })).into_any_element();
        }
        match target {
            Some(path) => {
                let label = c.alias.clone().filter(|a| !a.is_empty()).unwrap_or_else(|| c.name.clone());
                let warn = pct.filter(|p| *p >= 95.);
                let aria = tr(if action.proxy { "sidebar_return_claude_account" } else { "sidebar_same_title" }).replace("{n}", &label);
                Button::new(SharedString::from(format!("usage-move-{path}"))).ghost().w_full().h_auto().p_0().rounded(px(9.))
                    .accessibility_label(aria).child(row)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // Soltar a conta de volta no lugar dela não é clique.
                        if cx.has_active_drag() { return; }
                        this.close_popups();
                        if let Some(owner) = this.selected_target() {
                            this.confirm_account(owner, path.clone(), label.clone(), warn, window, cx);
                        }
                    })).into_any_element()
            }
            None => row.into_any_element(),
        }
    }

    pub(in crate::app) fn render_usage_card(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let session = self.selected.as_ref();
        let current = self.session_accounts().ok().and_then(|list| account_in_use(list, session)).map(|c| c.id.as_str());
        let in_use = |c: &Credential| current == Some(c.id.as_str());
        let proxy = self.has_proxy_session();
        let engine_session = session.is_some_and(|s| s.engine.as_deref().is_some_and(|e| !e.is_empty()) || s.uses_engine_account());
        let note = |text: String, color: Hsla| div().px(px(8.)).py(px(4.)).text_sm().text_color(color).whitespace_normal().child(text).into_any_element();
        let list = self.session_accounts();
        let fill = if cx.reduce_motion() { 1. } else { self.accounts.card_since.map_or(1., |at| motion::BAR_FILL.ease(motion::BAR_FILL.raw(at))) };
        // Aberto pelo anel de uma sessão Claude na conta Anthropic: as outras contas Claude levam esta conversa para elas.
        let movable = (!self.accounts.card_top || proxy) && session.is_some_and(|s| (s.provider == "antigravity" || (s.provider == "claude"
            && (proxy || (s.engine.as_deref().is_none_or(|e| e.is_empty()) && s.conta.as_deref().is_some_and(|c| c.starts_with("claude:"))))))
            && !s.read_only() && !self.selected_target().is_some_and(|t| self.sidebar.moving.contains_key(&t)));
        let idle = session.is_some_and(|s| s.state == "idle");
        let transfer = session.and_then(super::sidebar::transfer_source).zip(self.selected_target())
            .filter(|(_, target)| !self.accounts.card_top && !self.sidebar.moving.contains_key(target))
            .map(|((life, jsonl), target)| (target, life.to_owned(), jsonl.to_owned()));
        let stacked = window.viewport_size().width < px(440.);
        let action_ctx = UsageActionCtx { session, proxy, movable, idle, transfer, fill, stacked };

        let mut filter_bar: Option<Div> = None;
        let mut footer_summary: Option<String> = None;

        let body = match (&list.value, list.ok()) {
            (_, Some(list)) => {
                let mut mine: Vec<&Credential> = list.iter().filter(|c| c.kind == "claude" || c.kind == "antigravity" || (c.kind == "codex" && !proxy)
                    || (proxy && matches!(c.kind.as_str(), "codex" | "cliproxy") && (in_use(c)
                        || self.session_engine().and_then(|e| e.cliproxy_accounts.as_ref()).is_some_and(|accounts| accounts.iter().any(|a| a.credential_id == c.id))))).collect();
                if session.is_some_and(|s| s.engine_binding.is_some()) {
                    mine.retain(|c| session.and_then(|s| s.conta.as_deref()) != Some(c.id.as_str()));
                }
                if mine.is_empty() {
                    note(tr("usage_card_empty"), theme::muted())
                } else {
                    let (engines, current_ts) = (HashMap::new(), now());
                    let total_count = mine.len();
                    let groups = group_credentials(mine, current, proxy);
                    let active_filter = self.accounts.card_filter.as_deref()
                        .filter(|selected| groups.iter().any(|(key, _)| key == selected));

                    if groups.len() > 1 {
                        filter_bar = Some(self.render_usage_filter_bar(&groups, total_count, active_filter, cx));
                    }

                    let mut total_free = 0usize;
                    let mut group_elements = Vec::new();
                    let mut pointed = false;
                    for (group_key, items) in groups {
                        let group_total = items.len();
                        let pcts: Vec<Option<f64>> = items.iter()
                            .map(|c| general_quota_max_pct(effective_quota(c, proxy)))
                            .collect();
                        let group_free = items.iter().zip(&pcts)
                            .filter(|(c, pct)| account_available(c, effective_quota(c, proxy), **pct))
                            .count();
                        total_free += group_free;

                        if active_filter.is_some_and(|selected| selected != group_key) {
                            continue;
                        }

                        let icon = usage_group_icon(group_key);
                        let order = matches!(group_key, "claude" | "codex" | "antigravity").then(|| std::rc::Rc::new(super::order::AccountOrder {
                            provider: group_key, shown: items.iter().map(|c| c.id.clone()).collect(),
                            pinned: items.iter().filter(|c| c.pin.is_some()).count(),
                        }));
                        let rows = items.into_iter().zip(pcts).enumerate().map(|(at, (c, pct))| {
                            let proxy_credential;
                            let effective = if proxy && c.kind == "codex" {
                                proxy_credential = Credential { quota: c.cliproxy_quota.clone(), ..c.clone() };
                                &proxy_credential
                            } else { c };
                            let quota = build_row(effective, &engines, false, current_ts).quota;
                            let mut view = build_usage_row_view(c, icon, in_use(c), pct, quota, current_ts);
                            view.position = order.as_ref().filter(|order| at < order.pinned).map(|_| at + 1);
                            let row = self.render_usage_action_row(c, &view, pct, &action_ctx, cx);
                            match &order {
                                Some(order) if group_total > 1 => self.orderable_account(row, &c.id, &view.title, at, order, cx),
                                _ => row,
                            }
                        }).collect::<Vec<_>>();

                        let header = usage_group_header(icon, usage_group_label(group_key), group_free, group_total,
                            order.as_ref().filter(|order| order.pinned > 0).map(|order| {
                                let provider = order.provider;
                                super::order::auto_button(provider).disabled(self.accounts.order_saving)
                                    .on_click(cx.listener(move |this, _, _, cx| this.save_account_order(provider, Vec::new(), cx)))
                                    .into_any_element()
                            }));
                        let orderable = order.is_some() && group_total > 1;
                        let rows = div().relative().flex().flex_col().when(!orderable, |el| el.gap(px(3.))).children(rows);
                        let rows = if orderable && !std::mem::replace(&mut pointed, true) { popup::anchor(rows, crate::tour::anchors::ACCOUNT_ORDER) } else { rows };
                        group_elements.push(div().flex().flex_col().gap(px(3.)).child(header).child(rows).into_any_element());
                    }

                    footer_summary = Some(usage_footer_summary(total_free, total_count));

                    div().flex().flex_col().gap(px(8.))
                        .when_some(self.accounts.order_error.clone().filter(|(server, _)| *server == self.open_api.is_some().then(|| self.open_server())),
                            |el, (_, error)| el.child(note(error, theme::warning())))
                        .when(proxy, |el| el.child(note(tr("usage_card_proxy_hint"), theme::faint())))
                        .when_some(self.session_engine().and_then(|e| e.cliproxy_error.as_ref()), |el, error|
                            el.child(note(tr("create_proxy_error").replace("{reason}", error), theme::warning())))
                        .when(engine_session && self.accounts.session_engines.loading, |el| el.child(note(tr("loading"), theme::muted())))
                        .when_some(self.accounts.session_engines.value.as_ref().and_then(|e| e.as_ref().err()).filter(|_| engine_session), |el, error|
                            el.child(note(tr("create_proxy_error").replace("{reason}", error), theme::warning())))
                        .when(movable, |el| el.child(note(tr(if action_ctx.transfer.is_some() { "session_transfer_accounts_hint" }
                            else if !idle { "usage_card_move_busy" } else if proxy { "usage_card_proxy_move_hint" } else { "usage_card_move_hint" }), theme::faint())))
                        .children(group_elements)
                        .into_any_element()
                }
            }
            (Some(Err(error)), _) => note(tr("accounts_failed").replace("{reason}", error), theme::warning()),
            _ => popup::skeleton("usage-card-loading", 1).into_any_element(),
        };

        let header = div().flex().flex_col().gap(px(2.))
            .when(filter_bar.is_some(), |el| el.border_b_1().border_color(theme::border()).mb(px(4.)))
            .child(popup::title(tr(if proxy { "usage_card_proxy_title" } else { "usage_card_title" }), None))
            .children(filter_bar);

        // Com um filtro de agente escolhido, só as contas dele.
        let opencode = session.filter(|_| self.accounts.card_filter.is_none()).and_then(|s| opencode_usage_row(s, now())).map(|row| div().pb(px(8.)).flex().flex_col().gap(px(3.))
            .child(usage_group_header("opencode", side::agent_label("opencode"), 0, 0, None)).child(usage_account_row_view(&row, fill, stacked)));

        let show_footer = self.open_api.is_none() || footer_summary.is_some();
        div().p(px(popup::INSET)).rounded_md().bg(theme::popup_content_fill()).flex().flex_col().gap(px(4.))
            .child(header)
            .child(div().id("usage-card-scroll").max_h((window.viewport_size().height - px(200.)).max(px(140.))).overflow_y_scroll().children(opencode).child(body))
            // Rodapé: atalho para a tela de contas (apenas no servidor ativo) e resumo de contas com folga.
            .when(show_footer, |el| el.child(div().px(px(4.)).pt(px(6.)).mt(px(2.)).border_t_1().border_color(theme::border())
                .flex().items_center().justify_between().gap(px(8.))
                .when(self.open_api.is_none(), |f| f.child(Button::new("usage-card-accounts").ghost().small()
                    .icon(chrome::small_icon(IconName::Settings, 13., theme::muted()))
                    .label(tr("usage_card_manage"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_popups();
                        this.open_settings(super::settings::Page::Accounts, window, cx);
                    }))))
                .when(self.open_api.is_some(), |f| f.child(div()))
                .when_some(footer_summary, |f, summary| f.child(div().px(px(4.)).text_size(px(11.)).text_color(theme::faint()).child(summary)))))
            .into_any_element()
    }
}

fn build_usage_row_view(c: &Credential, icon_provider: &str, in_use: bool, max_pct: Option<f64>, quota: QuotaView, current_ts: f64) -> UsageRowView {
    let login = c.login.as_ref().filter(|l| l.logged_in == Some(true));
    let email = login.and_then(|l| l.email.as_deref()).filter(|e| !e.is_empty()).map(str::to_owned);
    let title = c.alias.clone().filter(|a| !a.is_empty()).or_else(|| email.clone()).unwrap_or_else(|| c.name.clone());
    // O servidor manda o plano cru ("max", "pro").
    let plan = login.and_then(|l| l.plan.as_deref()).and_then(|p| {
        let mut chars = p.chars();
        chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
    });
    let quota_view = match quota {
        QuotaView::Bars { bars, stale, cause } => UsageQuotaView::Bars {
            bars: bars.iter().take(2).map(|bar| usage_bar_view(bar, current_ts)).collect(),
            stale,
            cause,
        },
        QuotaView::Note(text) => UsageQuotaView::Note(text),
        QuotaView::Nothing => UsageQuotaView::Nothing,
    };
    UsageRowView {
        id: c.id.clone(),
        provider: if icon_provider.is_empty() { c.kind.clone() } else { icon_provider.to_owned() },
        email: email.filter(|e| *e != title),
        title,
        plan,
        in_use,
        exhausted: !in_use && max_pct.is_some_and(|p| p >= 99.),
        position: None,
        quota: quota_view,
    }
}

fn card_window_label(label: &str) -> String {
    match label { "5h" => tr("usage_card_session"), "30d" => tr("usage_card_month"), other => window_label(other) }
}

fn usage_bar_view(bar: &Bar, current_ts: f64) -> UsageBarView {
    UsageBarView { label: card_window_label(&bar.label), pct: bar.pct, short_reset: short_reset_text(bar, current_ts), tooltip: full_reset_tooltip(bar) }
}

/// A linha da sessão OpenCode: a cota é da sessão, não de uma conta da lista. `None` quando ela não informa nenhuma.
fn opencode_usage_row(session: &SessionInfo, current_ts: f64) -> Option<UsageRowView> {
    let windows = &session.usage_windows;
    if windows.is_empty() { return None; }
    // Fora do Go só existe o limite do mês. Sem modelo (sessão no padrão do OpenCode), o mês sozinho não diz de quem é.
    let title = match session.model.as_deref() {
        Some(m) if m.starts_with("opencode-go/") => "OpenCode Go",
        _ if windows.iter().any(|w| w.label != "30d") => "OpenCode Go",
        Some(_) => "OpenCode Console",
        None => "OpenCode",
    };
    let bars = windows.iter().map(|w| usage_bar_view(&Bar { label: w.label.clone(), reset: reset_text(w.reset_ts, current_ts),
        reset_days: reset_days_text(w.reset_ts, current_ts), pct: w.pct, reset_at: w.reset_ts, per_model: false }, current_ts)).collect();
    Some(UsageRowView { id: "opencode".into(), provider: "opencode".into(), title: title.into(),
        email: None, plan: None, in_use: true, exhausted: false, position: None, quota: UsageQuotaView::Bars { bars, stale: None, cause: None } })
}

pub(crate) fn usage_footer_summary(free: usize, total: usize) -> String {
    tr("usage_card_footer_summary").replace("{free}", &free.to_string()).replace("{total}", &total.to_string())
}

/// Pílula de filtro por harness no cabeçalho do cartão de contas.
pub(crate) fn usage_filter_chip(provider: Option<&str>, label: String, count: usize, active: bool) -> Div {
    let icon = provider.and_then(|name| chrome::provider_logo(name, 12.5, theme::provider(name).0));
    div().px(px(9.)).py(px(3.)).rounded_full().border_1()
        .border_color(if active { theme::accent() } else { theme::border() })
        .bg(if active { theme::accent_dim() } else { transparent_black() })
        .text_color(if active { theme::accent_text() } else { theme::muted() })
        .text_size(px(11.5)).font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .flex().items_center().gap(px(5.))
        .children(icon)
        .child(label)
        .child(div().text_size(px(10.5)).opacity(0.78).child(count.to_string()))
}

/// Cabeçalho de seção de um harness: ícone da marca + nome em caixa alta e quantas contas ainda têm folga (`total` 0: não há contas a contar).
pub(crate) fn usage_group_header(provider: &str, label: String, free: usize, total: usize, action: Option<AnyElement>) -> Div {
    let icon = chrome::provider_logo(provider, 13., theme::provider(provider).0);
    let availability = tr("usage_card_group_available")
        .replace("{free}", &free.to_string())
        .replace("{total}", &total.to_string());
    div().px(px(6.)).pt(px(3.)).pb(px(1.)).flex().items_center().justify_between().gap(px(8.))
        .child(div().flex().items_center().gap(px(6.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::muted())
            .children(icon)
            .child(label.to_uppercase()))
        .child(div().flex().items_center().gap(px(8.)).children(action)
            .when(total > 0, |el| el.child(div().text_size(px(11.)).text_color(theme::faint()).child(availability))))
}

fn pill_badge(label: String, bg: Hsla, fg: Hsla, bold: bool) -> Div {
    div().flex_shrink_0().px(px(6.)).py(px(1.)).rounded_full().bg(bg).text_color(fg)
        .text_size(px(10.)).font_weight(if bold { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .child(label)
}

/// Uma linha do cartão de contas: selo do harness, identificação em duas linhas (evitando cortar email) e barras compactas.
/// Em janelas estreitas (`stacked`), empilha as barras abaixo da identificação para manter nome e email visíveis.
pub(crate) fn usage_account_row_view(row: &UsageRowView, fill: f32, stacked: bool) -> Div {
    let has_alias = row.email.is_some();
    let (plan_bg, plan_fg) = theme::pill("");
    let (in_use_bg, in_use_fg) = theme::pill("working");
    let (exhausted_bg, exhausted_fg) = theme::pill("dead");

    let status_badge = || {
        if row.in_use {
            Some(pill_badge(tr("usage_card_in_use"), in_use_bg, in_use_fg, true))
        } else if row.exhausted {
            Some(pill_badge(tr("usage_card_exhausted"), exhausted_bg, exhausted_fg, true))
        } else {
            None
        }
    };

    let inline_stale = match &row.quota {
        UsageQuotaView::Bars { stale: Some(text), .. } if !has_alias => Some(text.clone()),
        _ => None,
    };

    let title_line = div().flex().items_center().gap(px(6.)).min_w_0()
        .child(div().truncate().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(row.title.clone()))
        .when(has_alias, |el| el.children(status_badge()));

    let has_meta = row.email.is_some() || row.plan.is_some() || (!has_alias && (row.in_use || row.exhausted)) || inline_stale.is_some();
    let meta_line = has_meta.then(|| div().flex().items_center().gap(px(6.)).min_w_0()
        .when_some(row.email.clone(), |el, email| el.child(div().min_w_0().truncate().text_size(px(11.)).text_color(theme::faint()).child(email)))
        .when_some(row.plan.clone(), |el, plan| el.child(pill_badge(plan, plan_bg, plan_fg, false)))
        .when(!has_alias, |el| el.children(status_badge()))
        .when_some(inline_stale.clone(), |el, stale| el.child(div().min_w_0().truncate().text_size(px(11.)).text_color(theme::faint()).child(stale))));

    let meters = match &row.quota {
        UsageQuotaView::Bars { bars, stale, cause } => {
            let extra_stale = stale.as_ref().filter(|_| inline_stale.is_none()).cloned();
            div().flex().flex_col().gap(px(5.)).when(stale.is_some(), |el| el.opacity(0.68))
                .children(bars.iter().enumerate().map(|(ix, bar)| usage_meter(&row.id, ix, bar, fill)))
                .children(extra_stale.map(|text| div().truncate().text_size(px(10.5)).text_color(theme::faint()).child(text)))
                .children(cause.clone().map(|text| div().text_size(px(10.5)).text_color(theme::warning()).whitespace_normal().child(text)))
        }
        UsageQuotaView::Note(text) => div().text_size(px(11.5)).text_color(theme::muted()).whitespace_normal().child(text.clone()),
        UsageQuotaView::Nothing => div(),
    };

    let identity = div().flex().items_center().gap(px(10.)).min_w_0()
        .when(!stacked, |el| el.flex_1())
        .child(div().relative().flex_shrink_0().child(chrome::provider_glyph(&row.provider, 26.))
            .children(row.position.map(|position| div().absolute().right(px(-5.)).bottom(px(-5.)).min_w(px(15.)).h(px(15.)).px(px(4.))
                .rounded_full().bg(theme::accent()).text_color(theme::on_accent()).text_size(px(10.)).line_height(px(15.))
                .font_weight(FontWeight::BOLD).flex().justify_center().child(position.to_string()))))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(title_line)
            .children(meta_line));

    let base = div().w_full().px(px(9.)).py(px(7.)).rounded(px(9.)).border_1()
        .border_color(if row.in_use { theme::accent().alpha(0.36) } else { transparent_black() })
        .when(row.in_use, |el| el.bg(theme::accent_dim()))
        .when(row.exhausted, |el| el.opacity(0.62));

    if stacked {
        base.flex().flex_col().gap(px(6.))
            .child(identity)
            .when(!matches!(row.quota, UsageQuotaView::Nothing), |el| el.child(div().w_full().child(meters)))
    } else {
        base.flex().items_center().gap(px(10.))
            .child(identity)
            .child(div().w(px(222.)).flex_shrink_0().child(meters))
    }
}

/// Reset compacto para caber na mesma linha da barra (`↺ 13m`, `↺ 22h`, `↺ 3d`, ou `—`).
fn short_reset_text(bar: &Bar, current_ts: f64) -> String {
    if let Some(at) = bar.reset_at.filter(|at| at.is_finite() && *at > current_ts) {
        let left = at - current_ts;
        if left >= 86_400. {
            return format!("↺ {}d", (left / 86_400.).floor() as u64);
        }
        let minutes = (left / 60.).floor() as u64;
        return if minutes >= 60 {
            format!("↺ {}h", minutes / 60)
        } else {
            format!("↺ {minutes}m")
        };
    }
    "—".to_owned()
}

fn full_reset_tooltip(bar: &Bar) -> String {
    if bar.reset.is_empty() {
        return String::new();
    }
    let label = card_window_label(&bar.label);
    if bar.label == "7d" && !bar.reset_days.is_empty() && bar.reset_days != "—" {
        format!("{label} · ↺ {} · {}", bar.reset, bar.reset_days)
    } else {
        format!("{label} · ↺ {}", bar.reset)
    }
}

/// Uma janela numa única linha: rótulo, barra, % e reset curto; o reset completo aparece no tooltip ao passar o mouse.
fn usage_meter(row_id: &str, ix: usize, bar: &UsageBarView, fill: f32) -> AnyElement {
    let tip = bar.tooltip.clone();
    div().id(SharedString::from(format!("usage-meter-{row_id}-{ix}")))
        .flex().items_center().gap(px(6.)).text_size(px(11.5))
        .child(div().w(px(46.)).flex_shrink_0().truncate().text_size(px(11.)).text_color(theme::muted()).child(bar.label.clone()))
        .child(div().flex_1().h(px(5.)).rounded_full().bg(theme::border_strong()).overflow_hidden()
            .when(bar.pct > 0., |track| track.child(
                div().h_full().rounded_full().bg(level(bar.pct)).w(relative((bar.pct.clamp(0., 100.) / 100.) as f32 * fill))
            )))
        .child(div().w(px(33.)).flex_shrink_0().flex().justify_end().font_weight(FontWeight::SEMIBOLD)
            .text_color(if bar.pct > 80. { level(bar.pct) } else { theme::muted() })
            .child(format!("{}%", bar.pct.round())))
        .child(div().w(px(52.)).flex_shrink_0().flex().justify_end().truncate().text_size(px(10.5)).text_color(theme::faint())
            .child(bar.short_reset.clone()))
        .when(!tip.is_empty(), |el| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::super::{Credential, QuotaView};

    #[test]
    fn the_compact_label_never_covers_the_ends_of_the_ruler() {
        assert_eq!(super::ruler_labels(51.7), (0.517, true, true));
        assert_eq!(super::ruler_labels(93.5), (0.8, true, false));
        assert_eq!(super::ruler_labels(5.), (0.2, false, true));
    }
    use crate::api::dto::SessionInfo;
    use serde_json::json;

    #[test]
    fn claude_proxy_usage_resolves_only_the_pinned_codex_credential() {
        let list: Vec<Credential> = serde_json::from_value(json!([
            {"id":"claude:/storage", "tipo":"claude", "nome":"Storage", "ativa":true},
            {"id":"codex:/first", "tipo":"codex", "nome":"First", "ativa":true},
            {"id":"codex:/second", "tipo":"codex", "nome":"Second", "ativa":false}
        ])).unwrap();
        let mut session = SessionInfo { provider:"claude".into(), engine:Some("proxy".into()),
            engine_account:Some("second".into()), conta:Some("codex:/second".into()), ..Default::default() };
        assert_eq!(super::account_in_use(&list, Some(&session)).unwrap().id, "codex:/second");
        session.conta = Some("codex:/missing".into());
        assert!(super::account_in_use(&list, Some(&session)).is_none());
        session.conta = Some("claude:/storage".into());
        assert!(super::account_in_use(&list, Some(&session)).is_none());
        session.conta = None;
        assert!(super::account_in_use(&list, Some(&session)).is_none());
        session.engine_account = None;
        session.conta = Some("claude:/storage".into());
        assert!(super::account_in_use(&list, Some(&session)).is_none());
        session.conta = None;
        session.engine = None;
        assert_eq!(super::account_in_use(&list, Some(&session)).unwrap().id, "claude:/storage");
    }

    #[test]
    fn agy_sessions_see_only_the_quota_group_of_their_model() {
        let bar = |label: &str, pct: f64, per_model: bool| super::super::Bar { label: label.into(), reset: String::new(), reset_days: String::new(),
            pct, reset_at: None, per_model };
        let bars = || vec![bar("7d", 3., false), bar("5h", 4., false), bar("Claude/GPT 7d", 50., true), bar("Claude/GPT 5h", 60., true)];
        let gemini = super::agy_group(bars(), Some("gemini-4-neon-high"));
        assert_eq!(super::fullest(&gemini, None).map(|b| (b.label.as_str(), b.pct)), Some(("5h", 4.)));
        let claude = super::agy_group(bars(), Some("claude-opus-5-5"));
        assert_eq!(super::fullest(&claude, None).map(|b| (b.label.as_str(), b.pct)), Some(("5h", 60.)));
    }

    #[test]
    fn groups_by_harness_with_active_group_and_active_account_first() {
        let list: Vec<Credential> = serde_json::from_value(json!([
            {"id":"claude:/a", "tipo":"claude", "nome":"A"},
            {"id":"codex:/x", "tipo":"codex", "nome":"X"},
            {"id":"codex:/y", "tipo":"codex", "nome":"Y"},
            {"id":"antigravity:/g", "tipo":"antigravity", "nome":"G"}
        ])).unwrap();
        let refs: Vec<&Credential> = list.iter().collect();
        let grouped = super::group_credentials(refs, Some("codex:/y"), false);
        let summary: Vec<(&str, Vec<&str>)> = grouped.iter()
            .map(|(k, v)| (*k, v.iter().map(|c| c.id.as_str()).collect()))
            .collect();
        assert_eq!(summary, vec![
            ("codex", vec!["codex:/y", "codex:/x"]),
            ("claude", vec!["claude:/a"]),
            ("antigravity", vec!["antigravity:/g"]),
        ]);
    }

    #[test]
    fn proxy_mode_groups_codex_and_cliproxy_under_chatgpt() {
        let list: Vec<Credential> = serde_json::from_value(json!([
            {"id":"claude:/a", "tipo":"claude", "nome":"A"},
            {"id":"codex:/x", "tipo":"codex", "nome":"X"},
            {"id":"cliproxy:z", "tipo":"cliproxy", "nome":"Z"}
        ])).unwrap();
        let refs: Vec<&Credential> = list.iter().collect();
        let grouped = super::group_credentials(refs, Some("cliproxy:z"), true);
        let summary: Vec<(&str, Vec<&str>)> = grouped.iter()
            .map(|(k, v)| (*k, v.iter().map(|c| c.id.as_str()).collect()))
            .collect();
        assert_eq!(summary, vec![
            ("chatgpt", vec!["cliproxy:z", "codex:/x"]),
            ("claude", vec!["claude:/a"]),
        ]);
    }

    #[test]
    fn short_reset_formats_minutes_hours_days_and_empty() {
        let now = 1_700_000_000.;
        let bar = |reset_at: Option<f64>, reset: &str| super::super::Bar {
            label: "5h".into(), reset: reset.into(), reset_days: String::new(),
            pct: 50., reset_at, per_model: false,
        };
        assert_eq!(super::short_reset_text(&bar(Some(now + 13. * 60.), "13m"), now), "↺ 13m");
        assert_eq!(super::short_reset_text(&bar(Some(now + 22. * 3600. + 13. * 60.), "22h13"), now), "↺ 22h");
        assert_eq!(super::short_reset_text(&bar(Some(now + 3. * 86_400. + 1200.), "dom 20/12 4h"), now), "↺ 3d");
        assert_eq!(super::short_reset_text(&bar(None, ""), now), "—");
    }

    #[test]
    fn general_quota_ignores_per_model_windows() {
        let now = 1_700_000_000.;
        let cred: Credential = serde_json::from_value(json!({
            "id": "antigravity:default",
            "tipo": "antigravity",
            "nome": "Google",
            "cota": {
                "estado": "lida",
                "janelas": [
                    {"rotulo": "5h", "pct": 4.0, "reset_ts": now + 3600.0, "por_modelo": false},
                    {"rotulo": "7d", "pct": 12.0, "reset_ts": now + 86400.0, "por_modelo": false},
                    {"rotulo": "Claude/GPT 5h", "pct": 100.0, "reset_ts": now + 3600.0, "por_modelo": true}
                ]
            }
        })).unwrap();
        let pct = super::general_quota_max_pct(super::effective_quota(&cred, false));
        assert_eq!(pct, Some(12.0));
        assert!(super::account_available(&cred, super::effective_quota(&cred, false), pct));
    }

    #[test]
    fn account_availability_excludes_exhausted_disconnected_expired_and_missing_cli() {
        let connected: Credential = serde_json::from_value(json!({
            "id":"claude:/ok", "tipo":"claude", "nome":"Ok", "login":{"loggedIn":true},
            "cota":{"estado":"lida", "janelas":[]}
        })).unwrap();
        let disconnected: Credential = serde_json::from_value(json!({
            "id":"codex:/off", "tipo":"codex", "nome":"Off", "login":{"loggedIn":false}
        })).unwrap();
        let missing_cli: Credential = serde_json::from_value(json!({
            "id":"codex:/nocli", "tipo":"codex", "nome":"NoCLI", "login":{"estado":"indisponivel", "motivo":"cli-ausente"}
        })).unwrap();
        let expired: Credential = serde_json::from_value(json!({
            "id":"claude:/exp", "tipo":"claude", "nome":"Exp", "login":{"loggedIn":true},
            "cota":{"estado":"expirada", "janelas":[]}
        })).unwrap();
        let no_cred: Credential = serde_json::from_value(json!({
            "id":"claude:/nocred", "tipo":"claude", "nome":"NoCred",
            "cota":{"estado":"sem_credencial", "janelas":[]}
        })).unwrap();
        assert!(super::account_available(&connected, super::effective_quota(&connected, false), Some(80.)));
        assert!(!super::account_available(&connected, super::effective_quota(&connected, false), Some(99.)));
        assert!(!super::account_available(&disconnected, None, Some(10.)));
        assert!(!super::account_available(&missing_cli, None, None));
        assert!(!super::account_available(&expired, super::effective_quota(&expired, false), None));
        assert!(!super::account_available(&no_cred, super::effective_quota(&no_cred, false), None));
    }

    #[test]
    fn empty_email_falls_back_to_credential_name() {
        let cred: Credential = serde_json::from_value(json!({
            "id": "cliproxy:work",
            "tipo": "cliproxy",
            "nome": "ChatGPT Work",
            "login": {"loggedIn": true, "email": ""}
        })).unwrap();
        let view = super::build_usage_row_view(&cred, "codex", false, None, QuotaView::Nothing, 1_700_000_000.);
        assert_eq!(view.title, "ChatGPT Work");
        assert_eq!(view.email, None);
    }

    #[test]
    fn opencode_row_names_the_plan_and_keeps_every_window() {
        let window = |label: &str, pct: f64| hangar_api::session::UsageWindow { label: label.into(), pct, reset_ts: None };
        let row = |model: Option<&str>, windows: Vec<hangar_api::session::UsageWindow>| super::opencode_usage_row(
            &SessionInfo { provider: "opencode".into(), model: model.map(str::to_owned), usage_windows: windows, ..Default::default() }, 1_700_000_000.);
        let pcts = |view: &super::UsageRowView| match &view.quota {
            super::UsageQuotaView::Bars { bars, .. } => bars.iter().map(|b| b.pct).collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        let go = row(None, vec![window("5h", 42.), window("7d", 18.), window("30d", 86.)]).unwrap();
        assert_eq!((go.title.as_str(), pcts(&go)), ("OpenCode Go", vec![42., 18., 86.]));
        assert_eq!(row(Some("opencode-go/qwen"), vec![window("30d", 86.)]).unwrap().title, "OpenCode Go", "as curtas já viraram");
        assert_eq!(row(None, vec![window("30d", 86.)]).unwrap().title, "OpenCode", "sem modelo, o mês sozinho não diz de quem é");
        let limit = row(Some("opencode/astra"), vec![window("30d", 75.)]).unwrap();
        assert_eq!((limit.title.as_str(), pcts(&limit)), ("OpenCode Console", vec![75.]));
        assert!(row(Some("venice/x"), vec![]).is_none(), "sem cota informada o cartão não muda");
    }
}

/// No `agy` a cota é por grupo de modelos: o do Gemini nas janelas gerais e o "Claude/GPT" nas por modelo. A sessão
/// vê só o grupo do modelo dela, com o rótulo de sempre ("5h", "7d").
fn agy_group(bars: Vec<Bar>, model: Option<&str>) -> Vec<Bar> {
    let third = model.is_some_and(|m| m.contains("claude") || m.contains("gpt"));
    bars.into_iter().filter(|b| b.per_model == third).map(|mut b| {
        if let Some((_, window)) = b.label.rsplit_once(' ') { b.label = window.to_owned(); }
        b.per_model = false;
        b
    }).collect()
}

/// A janela mais cheia; janela de um modelo só conta quando é o modelo da sessão, e no empate vence a que renova antes.
fn fullest<'a>(bars: &'a [Bar], model: Option<&str>) -> Option<&'a Bar> {
    bars.iter()
        .filter(|b| !(b.per_model && model.is_some_and(|m| !m.contains(&b.label.to_lowercase()))))
        .fold(None, |best: Option<&Bar>, b| match best {
            None => Some(b),
            Some(best) if b.pct > best.pct => Some(b),
            Some(best) if b.pct == best.pct && b.reset_at.is_some_and(|at| best.reset_at.is_none_or(|was| at < was)) => Some(b),
            best => best,
        })
}
