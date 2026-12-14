//! A página Status mantém a máquina escolhida ao trocar de aba. Em janelas estreitas, a grade vira uma coluna.
use std::time::Instant;

use gpui_kit::component::{Icon, chart::AreaChart, progress::Progress, tooltip::Tooltip};

use hangar_api::status::ExitKind;

use super::*;
use super::model::{
    AttentionItem, BANDS, Band, Block, CpuLive, Chip, ChipIcon, Days, HangarParts, Health, Host, Machines, Memory, Outside, PcNow, Seg,
    SessionRow, SessionTable, SessionsKind, Slow, StateLook, TileIcon, Tone, band_name, fill, pct_text,
};
use super::super::chrome::Skeleton;
use super::super::settings::{PageHeader, SettingsPage};
use crate::i18n::tr_shared;

/// O losango da atualização, desenhado por SVG: `div` não gira. Só a forma importa, a cor vem do `text_color`.
const DIAMOND: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 1 23 12 12 23 1 12Z" fill="black"/></svg>"#;

/// Coluna mais estreita que isto empilha os blocos.
const NARROW: f32 = 768.;
const RING_SIDE: f32 = 104.;
const RING_STROKE: f32 = 8.;
const DONUT: f32 = 65.;
const DONUT_STROKE: f32 = 9.;
const CPU_HEIGHT: f32 = 150.;
const TREEMAP_HEIGHT: f32 = 180.;
const COL_STATE: f32 = 130.;
const COL_CPU: f32 = 150.;
const COL_MEM: f32 = 84.;
const COL_AGE: f32 = 84.;
/// Abaixo disto a tabela rola de lado: as colunas fixas, os vãos, a margem da linha e um nome legível.
const TABLE_MIN: f32 = COL_STATE + COL_CPU + COL_MEM + COL_AGE + 4. * 8. + 2. * 8. + 140.;
/// O menor pedaço da rosca, em fração de volta: com a ponta redonda, um ponto visível.
const DONUT_MIN_ARC: f32 = 0.004;
/// Batida do pulso: o bastante para o anel crescer liso sem redesenhar a cada quadro.
const PULSE_BEAT: Duration = Duration::from_millis(66);

fn shared(key: &str) -> String { tr_shared(key, &[]) }

fn tone(t: Tone) -> Hsla {
    match t { Tone::Ok => theme::success(), Tone::Warn => theme::warning(), Tone::Bad => theme::danger(), Tone::Faint => theme::faint(), Tone::Accent => theme::accent() }
}

/// Cor de série: as quatro do gráfico do app, a quinta neutra, e `0` o espaço livre.
fn series(slot: usize) -> Hsla {
    match slot { 0 => theme::border_strong(), 1..=4 => super::super::costs::chart(slot), _ => theme::muted() }
}

/// Dado que só aparece no tooltip: o mesmo texto é o nome acessível, e o elemento entra no Tab, com o contorno do foco.
fn tip(el: Stateful<Div>, text: String) -> Stateful<Div> {
    el.aria_label(text.clone()).focusable().tab_stop(true).focus_visible(|el| el.border_1().border_color(theme::accent_focus()))
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
}

fn card(flash: bool) -> Div {
    settings_box().px(px(16.)).py(px(14.)).when(flash, |el| el.border_color(theme::accent()))
}

/// Cabeçalho quieto do mock: o nome à esquerda e a nota à direita, os dois apagados; o número do bloco é quem chama o olho.
fn card_head(title: String, hint: Option<String>) -> Div {
    div().flex().items_center().gap(px(8.)).mb(px(10.)).min_w_0().text_size(px(12.)).text_color(theme::muted())
        .child(div().flex_shrink_0().child(title))
        .children(hint.map(|hint| div().flex_1().min_w_0().truncate().text_right().child(hint)))
}

fn swatch(color: Hsla, round: bool) -> Div { div().size(px(9.)).flex_shrink_0().rounded(px(if round { 5. } else { 3. })).bg(color) }

fn diamond(size: f32, color: Hsla) -> Icon { Icon::default().data(DIAMOND).size(px(size)).text_color(color) }

fn legend() -> Div { div().flex().flex_wrap().items_center().gap_x(px(14.)).gap_y(px(4.)).text_size(px(11.5)).text_color(theme::muted()) }

fn legend_item(color: Hsla, round: bool, label: String, extra: Option<String>) -> Div {
    div().flex().items_center().gap(px(6.)).child(swatch(color, round)).child(label)
        .children(extra.map(|extra| div().text_color(theme::faint()).child(extra)))
}

/// Barra dividida: alta com o valor dentro do pedaço largo, ou fina.
fn seg_bar(id: &str, segs: &[Seg], tall: bool) -> Div {
    let total: f32 = segs.iter().map(|s| s.weight).sum();
    div().flex().gap(px(2.)).h(px(if tall { 28. } else { 8. })).rounded(px(if tall { 6. } else { 4. })).overflow_hidden()
        .when(total <= 0., |el| el.bg(theme::border()))
        .children(segs.iter().enumerate().filter(|(_, s)| s.weight > 0. && total > 0.).map(|(i, s)| {
            let piece = div().id(SharedString::from(format!("{id}-{i}"))).h_full().min_w(px(3.)).flex_basis(px(0.)).flex_grow(s.weight / total)
                .bg(series(s.slot)).flex().items_center().overflow_hidden()
                .when(tall, |el| el.pl(px(7.)).children(s.inside.clone().map(|text| div().whitespace_nowrap().text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD).text_color(theme::on_press()).child(text))));
            tip(piece, s.tip.clone())
        }))
}

fn chip_row(chips: &[Chip]) -> Div {
    div().flex().flex_wrap().gap(px(8.)).mt(px(12.)).children(chips.iter().enumerate().map(|(i, chip)| {
        let el = div().id(SharedString::from(format!("status-chip-{i}-{}", chip.text))).h(px(24.)).px(px(9.)).rounded(px(12.)).bg(theme::inset())
            .flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme::muted())
            .children(match chip.icon {
                ChipIcon::Clean => Some(chrome::small_icon(IconName::Trash, 13., theme::muted())),
                ChipIcon::Check => Some(chrome::small_icon(IconName::Check, 13., theme::success())),
                ChipIcon::None => None,
            })
            .children(chip.bold.clone().map(|bold| div().font_weight(FontWeight::SEMIBOLD)
                .text_color(if chip.tone == Tone::Bad { theme::danger() } else { theme::text() }).child(bold)))
            .child(chip.text.clone());
        match chip.tip.clone() { Some(text) => tip(el, text), None => el }
    }))
}


/// Cor de cada faixa, a mesma do ícone e do mock.
fn band_color(band: Band) -> Hsla { super::pulse_view::band_colors()[band as usize] }

/// Números com dígitos da mesma largura: o valor que muda não empurra o vizinho.
fn tabular() -> FontFeatures { FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])) }

fn pill(text: String) -> Div {
    div().flex_shrink_0().px(px(7.)).py(px(2.)).rounded_full().bg(theme::text().opacity(0.07)).text_size(px(10.5)).text_color(theme::muted())
        .whitespace_nowrap().child(text)
}

fn slice(values: &[f32], range: std::ops::Range<usize>) -> &[f32] { values.get(range).unwrap_or(&[]) }

/// Memória por fora e CPU por dentro, no mesmo canvas; `values` são os de `model::ring_values`.
fn pc_rings(values: &[f32]) -> Div {
    let (memory, cpu) = (super::pulse_view::arcs(slice(values, 0..3)), super::pulse_view::arcs(slice(values, 3..6)));
    div().size(px(RING_SIDE)).flex_shrink_0().child(canvas(|_, _, _| (), move |bounds, _, window, _| {
        let outer = RING_SIDE - 4.;
        let track = super::pulse_view::band_track();
        chrome::paint_ring_on(bounds, outer, RING_STROKE, track, &memory, window);
        chrome::paint_ring_on(bounds, outer - 2. * (RING_STROKE + 4.), RING_STROKE, track, &cpu, window);
    }).size_full())
}

// O cinza opaco do resto: `muted` é translúcido e somaria nos pontos do arco.
fn kind_colors() -> [Hsla; 3] { [series(1), series(3), super::pulse_view::rest_gray()] }

/// A rosca dos tipos de sessão, com um vão entre os pedaços que desconta a ponta redonda dos arcos.
fn donut(shares: &[f32]) -> Div {
    let gap = (DONUT_STROKE + 4.) / (std::f32::consts::TAU * (DONUT - 2. - DONUT_STROKE) / 2.);
    let arcs = donut_arcs(shares, gap).into_iter().zip(kind_colors()).map(|((start, extent), color)| (start, extent, color));
    chrome::ring_canvas(DONUT, DONUT - 2., DONUT_STROKE, arcs)
}

/// (início, extensão) de cada pedaço. Tipo com sessão nunca some: abaixo do vão, o pedaço vira um ponto.
fn donut_arcs(shares: &[f32], gap: f32) -> Vec<(f32, f32)> {
    let mut start = 0.;
    let mut arcs = Vec::with_capacity(shares.len());
    for &share in shares {
        let extent = if share > 0. { (share - gap).max(DONUT_MIN_ARC.min(share)) } else { 0. };
        arcs.push((start + gap / 2., extent));
        start += share;
    }
    arcs
}

/// Os anéis indo do valor anterior ao novo (`RING_FILL`), uma vez a cada troca; com movimento reduzido, direto no novo.
fn tweened(id: String, from: &[f32], to: &[f32], still: bool, draw: impl Fn(&[f32]) -> Div + 'static) -> AnyElement {
    if still || from.len() != to.len() { return draw(to).into_any_element(); }
    let (from, to) = (from.to_vec(), to.to_vec());
    div().with_animation(SharedString::from(id), Animation::new(crate::motion::RING_FILL.duration()), move |el, t| {
        let t = crate::motion::RING_FILL.ease(t);
        let now: Vec<f32> = from.iter().zip(&to).map(|(a, b)| a + (b - a) * t).collect();
        el.child(draw(&now))
    }).into_any_element()
}

/// Curva pequena sem eixo: partes do Hangar e linhas da tabela. Menos de dois pontos (retrato leve) não desenha.
fn mini_spark(id: String, values: &[f64], color: Hsla, width: Option<f32>, height: f32) -> Option<Div> {
    if values.len() < 2 { return None; }
    #[derive(Clone)]
    struct Row { key: SharedString, v: f64 }
    let rows: Vec<Row> = values.iter().enumerate().map(|(i, v)| Row { key: i.to_string().into(), v: *v }).collect();
    let peak = values.iter().copied().fold(0., f64::max);
    let chart = AreaChart::new(rows).id(SharedString::from(id)).x(|r: &Row| r.key.clone()).x_axis(false).grid(false)
        .y(|r: &Row| r.v).stroke(color).fill(color.opacity(0.22)).linear().y_domain(0., peak.max(3.) * 1.15).y_padding(0., 0.);
    Some(div().h(px(height)).map(|el| match width { Some(w) => el.w(px(w)).flex_shrink_0(), None => el.flex_1().min_w_0() }).child(chart))
}

/// Duas peças lado a lado na proporção dada; na coluna estreita, uma embaixo da outra. Faltando uma, a outra ocupa a linha.
fn pair(narrow: bool, a: Option<Div>, wa: f32, b: Option<Div>, wb: f32) -> Option<Div> {
    match (a, b) {
        (Some(a), Some(b)) if narrow => Some(div().flex().flex_col().gap(px(12.)).child(a).child(b)),
        (Some(a), Some(b)) => Some(div().flex().gap(px(12.))
            .child(a.flex_basis(px(0.)).flex_grow(wa).min_w_0()).child(b.flex_basis(px(0.)).flex_grow(wb).min_w_0())),
        (a, b) => a.or(b),
    }
}

/// O pulso do mock (ao vivo, sessão trabalhando, máquina de pé): o ponto e um anel que cresce e some. Numa view própria,
/// redesenhada em batidas, para a página não redesenhar a cada quadro; parado com movimento reduzido ou janela sem foco.
#[derive(IntoElement)]
struct PulseDot { key: ElementId, size: f32, color: Hsla }

impl PulseDot {
    fn new(key: impl Into<ElementId>, size: f32, color: Hsla) -> Self { Self { key: key.into(), size, color } }
}

struct PulseView { size: f32, color: Hsla, born: Instant }

impl Render for PulseView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let moving = !cx.reduce_motion() && chrome::window_active();
        let t = (self.born.elapsed().as_secs_f32() / crate::motion::PULSE.as_secs_f32()).fract();
        let ring = self.size * (1. + 1.6 * t);
        div().relative().size(px(self.size)).flex_shrink_0()
            .when(moving, |el| el.child(div().absolute().left(px((self.size - ring) / 2.)).top(px((self.size - ring) / 2.)).size(px(ring))
                .rounded_full().bg(self.color.opacity(0.7 * (1. - t)))))
            .child(div().absolute().top_0().left_0().size(px(self.size)).rounded_full().bg(self.color))
    }
}

impl RenderOnce for PulseDot {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, color) = (self.size, self.color);
        // A view fica guardada pela chave enquanto o ponto for desenhado; quando ele some, a batida para sozinha.
        let view = window.with_global_id(self.key, |id, window| window.with_element_state(id, |previous: Option<Entity<PulseView>>, _| {
            let view = previous.unwrap_or_else(|| cx.new(|cx| {
                cx.spawn(async move |view, cx| loop {
                    cx.background_executor().timer(PULSE_BEAT).await;
                    let Ok(moving) = view.update(cx, |_, cx| {
                        let moving = !cx.reduce_motion() && chrome::window_active();
                        if moving { cx.notify(); }
                        moving
                    }) else { break };
                    if !moving { cx.background_executor().timer(Duration::from_secs(1)).await; }
                }).detach();
                PulseView { size, color, born: Instant::now() }
            }));
            (view.clone(), view)
        }));
        view.update(cx, |view, cx| if view.size != size || view.color != color { (view.size, view.color) = (size, color); cx.notify(); });
        view.cached(StyleRefinement::default().size(px(size)).flex_shrink_0())
    }
}

impl Hangar {
    pub(in crate::app) fn render_status(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        self.status_ensure();
        let peer = self.status_page_peer();
        let owner = self.api.is_some() && !self.active_invite();
        let down = if owner && peer.is_none() { self.status_down_body(cx) } else { None };
        let agent = if owner && peer.is_none() { self.render_agent(cx) } else { None };
        let normal = owner && down.is_none() && agent.is_none();
        let width = super::super::settings::wide_column_width(f32::from(window.viewport_size().width));
        let aside = if normal { self.status_machine_rail(width, cx) } else { None };
        let narrow = width - aside.as_ref().map_or(0., |(w, _)| *w) < NARROW;
        if normal && self.device.status.tab == StatusTab::Sessions && self.device.status.search.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(shared("status_session_search")));
            let changed = cx.subscribe(&input, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify() });
            self.device.status.search = Some((input, changed));
        }
        let page = &self.device.status;
        let note = |text: String| settings_box().px_4().py(px(18.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(text);
        let retry = peer.as_deref().is_none_or(|id| self.status_peer_up(id));
        let top = PageHeader::new(tr("status_title")).when(normal, |top| {
            let count = self.status_reading(peer.as_deref(), true).and_then(|s| s.sessions.as_ref()).map(|s| s.open);
            let sessions = tr("status_sessions_title");
            let labels = [shared("status_tab_overview"), count.map_or(sessions.clone(), |n| format!("{sessions}  {n}")), shared("status_tab_diagnostics")];
            let tabs = div().id("status-tabs-scroll").role(Role::TabList).aria_label(tr("status_title")).overflow_x_scroll().min_w_0()
                .flex().items_center().gap(px(4.)).children([StatusTab::Overview, StatusTab::Sessions, StatusTab::Diagnostics].into_iter().zip(labels).map(|(tab, label)| {
                    let on = tab == page.tab;
                    Button::new(SharedString::from(format!("status-tab-{tab:?}"))).small().flex_shrink_0()
                        .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
                            .foreground(if on { theme::accent_text() } else { theme::muted() }).hover(theme::hover()).active(theme::hover()))
                        .role(Role::Tab).aria_selected(on).label(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.status_select(tab, None, cx)))
                }));
            let tabs = popup::anchor(tabs, crate::tour::anchors::STATUS_TABS);
            let top = if width < 670. { top.toolbar(tabs) } else { top.badge(tabs) };
            top.when(retry && matches!(page.view.value, Some(Ok(_))), |top| top.action(self.status_refresh_button(peer.as_deref(), true, cx)))
        });
        let body: Vec<AnyElement> = match (&self.api, &page.view.value) {
            (None, _) => vec![note(tr("settings_offline")).into_any_element()],
            _ if self.active_invite() => vec![note(tr("status_owner_only")).into_any_element()],
            _ if agent.is_some() => agent.unwrap_or_default(),
            _ if down.is_some() => down.unwrap_or_default(),
            (_, Some(Ok(blocks))) => self.status_grid(blocks, narrow, cx),
            (_, Some(Err(text))) => vec![self.status_error(text.clone(), page.detail.clone(), retry, peer.is_some(), cx)],
            (_, None) => status_loading(narrow),
        };
        SettingsPage::new(top, div().flex().flex_col().gap(px(12.)).font_features(tabular()).children(body))
            .when_some(aside, |page, (_, rail)| page.sidebar(rail))
    }

    fn status_grid(&self, blocks: &[Block], narrow: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let page = &self.device.status;
        let mut out = Vec::new();
        let still = cx.reduce_motion();
        let peer = self.status_feed.peers.page.as_deref();
        let Some(snapshot) = self.status_reading(peer, true) else { return status_loading(narrow) };
        let mut pc = None;
        let mut cpu = None;
        let mut kind = None;
        let mut sessions = None;
        let mut parts = None;
        let mut machines = None;
        let mut memory = None;
        let mut slow = None;
        let mut host = None;
        let mut outside = None;
        let mut alerts = None;
        for block in blocks {
            match block {
                Block::Health(h) => {
                    out.push(self.status_heading(h, snapshot, peer, cx).into_any_element());
                    alerts = Some(h);
                }
                Block::Pc(p) => pc = Some(p),
                Block::CpuLive(c) => cpu = Some(c),
                Block::SessionsKind(k) => kind = Some(k),
                Block::SessionTable(t) => sessions = Some(t),
                Block::HangarParts(p) => parts = Some(p),
                Block::Machines(m) => machines = Some(m),
                Block::Memory(m) => memory = Some(m),
                Block::Slow(s) => slow = Some(s),
                Block::Host(h) => host = Some(h),
                Block::Outside(o) => outside = Some(o),
            }
        }
        if page.detail_page.is_some() {
            let back = Button::new("status-back").ghost().small().icon(IconName::ArrowLeft).label(tr("settings_back"))
                .on_click(cx.listener(|this, _, _, cx| this.status_select(this.device.status.tab, None, cx)));
            out.push(div().flex().child(back).into_any_element());
        }
        let mark = |el: Div, target| self.mark(el, target_key(target));
        let flash = |target| page.flash == Some(target);
        let components = || parts.map(|p| self.mark(status_hangar_parts(p, flash(AttentionTarget::Server)), "status_cpu"));
        let now = pc.and_then(|p| p.now.as_ref());
        let mut cards = Vec::new();
        match page.detail_page {
            Some(StatusDetail::Alerts) => cards.extend(alerts.map(|h| self.status_health(h, cx))),
            Some(StatusDetail::Machines) => {
                let machines = machines.map(|m| self.status_machines(m, flash(AttentionTarget::Machines), cx));
                cards.extend(machines.map(|m| mark(m, AttentionTarget::Machines)));
            }
            Some(StatusDetail::Memory) => {
                cards.extend(memory.map(|m| mark(status_memory(m).when_some(now, |el, now| el.child(pc_table(now).mt(px(10.)))), AttentionTarget::Server)));
                cards.extend(components().map(|el| el.when(memory.is_none(), |el| mark(el, AttentionTarget::Server))));
                if sessions.is_some() {
                    cards.push(div().flex().child(Button::new("status-memory-sessions").small().outline().label(shared("status_open_sessions"))
                        .on_click(cx.listener(|this, _, _, cx| this.status_all_sessions(cx)))));
                }
            }
            Some(StatusDetail::Components) => cards.extend(components()),
            None => match page.tab {
                StatusTab::Overview => {
                    let hero = now.map(|now| self.status_pc(now, still, memory.is_some(), cx));
                    let chart = cpu.map(|c| self.status_cpu_live(c, now, cx));
                    cards.extend(pair(narrow, hero, 1., chart, 1.));
                    let top = snapshot.sessions.as_ref().map(|s| {
                        let top = pulse::top_sessions(snapshot);
                        let clicks = top.iter().map(|item| peer.is_none().then(|| {
                            let name = item.name.clone();
                            Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| this.status_table_open(name.clone(), window, cx))) as pulse_view::HealthClick
                        })).collect();
                        let all = Box::new(cx.listener(|this, _: &ClickEvent, _, cx| this.status_all_sessions(cx)));
                        card(false).child(pulse_view::top_block(&top, clicks, Some(all), s.open == 0))
                            .children(kind.map(|k| self.status_kind_summary(k).border_t_1().border_color(theme::border()).mt(px(8.)).pt(px(10.))))
                            .child(div().mt(px(6.)).text_size(px(11.5)).text_color(theme::muted()).child(shared("status_one_core_hint")))
                    });
                    cards.extend(pair(narrow, components(), 1., top, 1.));
                }
                StatusTab::Sessions => {
                    cards.extend(kind.map(|k| card(false).child(self.status_kind(k, still))));
                    cards.extend(sessions.map(|t| mark(self.status_table(t, flash(AttentionTarget::Sessions), cx), AttentionTarget::Sessions)));
                }
                StatusTab::Diagnostics => {
                    let days = pc.and_then(|p| p.days.as_ref().map(|d| {
                        let picker = d.timeline.as_ref().map(|timeline| self.status_day_selection(timeline, cx));
                        let card = card(flash(AttentionTarget::Exits)).child(card_head(tr("status_days_title"), d.hint.clone())).child(days_body(d, picker));
                        mark(card.when(!p.chips.is_empty(), |el| el.child(div().mt(px(10.)).flex().flex_wrap().gap(px(6.)).children(p.chips.iter().cloned().map(pill)))),
                            AttentionTarget::Exits)
                    }));
                    let slow = slow.map(|s| mark(status_slow(s, flash(AttentionTarget::Slow), page.hour, cx), AttentionTarget::Slow));
                    cards.extend(pair(narrow, days, 1., slow, 1.));
                    let host = host.map(|h| mark(status_host(h, flash(AttentionTarget::Host)), AttentionTarget::Host));
                    let outside = outside.map(|o| mark(status_outside(o, flash(AttentionTarget::Outside)), AttentionTarget::Outside));
                    let outside_visible = outside.is_some();
                    let links = div().flex().flex_col().gap(px(8.)).children(outside)
                        .when(machines.is_some(), |el| el.child(self.status_detail_button(StatusDetail::Machines, "status_machines_versions", cx)))
                        .when(parts.is_some(), |el| el.child(self.status_detail_button(StatusDetail::Components, "status_parts_title", cx)));
                    cards.extend(pair(narrow, host, 1., (outside_visible || machines.is_some() || parts.is_some()).then_some(links), 1.));
                }
            }
        }
        if cards.is_empty() {
            cards.push(card(false).text_size(px(13.)).text_color(theme::muted()).child(shared("status_no_reading")));
        }
        out.extend(cards.into_iter().map(IntoElement::into_any_element));
        out
    }

    fn status_heading(&self, h: &Health, snapshot: &StatusSnapshot, peer: Option<&str>, cx: &mut Context<Self>) -> Div {
        let machine = peer.map(|id| self.status_peer_label(id))
            .or_else(|| pulse::listed(snapshot).find(|m| m.this_machine).map(|m| m.label.clone())).unwrap_or_else(|| self.server_label(cx));
        let count = snapshot.sessions.as_ref().map(|s| pulse_view::session_count(s.open));
        let version = h.version.as_ref().map(|v| fill(tr("status_version"), &[("version", v)]));
        let sub = h.uptime.iter().cloned().chain(version).chain(count).collect::<Vec<_>>().join(" · ");
        let health = pulse::health(snapshot);
        let mut head = div().flex().flex_wrap().items_center().justify_between().gap(px(8.))
            .child(pulse_view::machine_heading(machine, health, sub, false));
        if h.items.is_empty() {
            head = head.child(div().text_size(px(12.)).text_color(theme::muted()).child(shared("status_no_warnings")));
        } else if self.device.status.detail_page != Some(StatusDetail::Alerts) {
            let title = if health.bad == 0 {
                if health.warn == 1 { tr("status_pulse_soft_one") } else { fill(tr("status_pulse_soft_many"), &[("n", &health.warn.to_string())]) }
            } else { h.title.clone() };
            head = head.child(Button::new("status-alerts").small().outline().icon(IconName::TriangleAlert).label(title)
                .on_click(cx.listener(|this, _, _, cx| this.status_select(this.device.status.tab, Some(StatusDetail::Alerts), cx))));
        }
        head
    }

    fn status_detail_button(&self, detail: StatusDetail, key: &'static str, cx: &mut Context<Self>) -> Button {
        let label = shared(key);
        Button::new(SharedString::from(format!("status-detail-{detail:?}"))).small().ghost().h_auto().min_h(px(26.))
            .accessibility_label(label.clone()).child(div().text_size(px(12.)).text_color(theme::accent_text()).whitespace_normal().child(label))
            .on_click(cx.listener(move |this, _, _, cx| this.status_select(this.device.status.tab, Some(detail), cx)))
    }

    fn status_health(&self, h: &Health, cx: &mut Context<Self>) -> Div {
        // O Connect de outra máquina se vê no Status dela: a página do Connect daqui é a deste servidor.
        let here = self.status_feed.peers.page.is_none();
        card(false).child(card_head(h.title.clone(), None)).children(h.items.iter().enumerate().map(|(i, item)| {
            let (target, connect) = (item.target, item.connect && here);
            Button::new(SharedString::from(format!("status-attention-{i}"))).ghost().h_auto().min_h(px(42.)).w_full()
                .accessibility_label(item.text.clone())
                .child(div().w_full().min_w_0().py(px(8.)).flex().items_center().gap(px(8.)).text_size(px(13.))
                    .child(chrome::small_icon(IconName::TriangleAlert, 15., tone(item.tone)))
                    .child(div().flex_1().min_w_0().whitespace_normal().child(item.text.clone()))
                    .child(chrome::small_icon(IconName::ChevronRight, 14., theme::muted())))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if connect { this.health_open_connect(window, cx); } else { this.status_jump(target, cx); }
                }))
        }))
    }

    fn status_pc(&self, now: &PcNow, still: bool, memory: bool, cx: &mut Context<Self>) -> Div {
        let rings = &self.device.status.rings;
        let label = now.rows.iter().map(|r| format!("{} {} · {}", r.name, r.memory, r.cpu)).collect::<Vec<_>>().join("; ");
        let rings = div().id("status-pc-rings").role(Role::Image).aria_label(format!("{} · {label}", shared("status_pc_rings")))
            .relative().size(px(RING_SIDE)).flex_shrink_0()
            .child(tweened(format!("status-pc-rings-{}", rings.epoch), &rings.from, &rings.to, still, pc_rings))
            .child(div().absolute().inset_0().flex().items_center().justify_center()
                .child(chrome::small_icon(IconName::Activity, 26., theme::text())));
        let metric = |title: String, value: String, note: String| div().flex().flex_col().min_w_0()
            .child(div().flex().items_center().justify_between().flex_wrap().gap(px(4.)).text_size(px(12.)).child(title)
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(21.)).child(value)))
            .child(div().text_size(px(11.5)).text_color(theme::muted()).child(note));
        card(false)
            .child(div().flex().flex_wrap().items_center().justify_between().mb(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
                .child(shared("status_host_resources"))
                .when(memory, |el| el.child(self.status_detail_button(StatusDetail::Memory, "status_open_memory", cx))))
            .child(div().flex().items_center().gap(px(14.)).mb(px(8.)).child(rings)
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.))
                    .child(metric(shared("status_server_memory"), now.used.clone(), now.memory_total.clone()))
                    .child(metric(shared("status_cpu_now"), now.cpu_value.clone(), now.cores.clone()))))
            .child(pc_table(now))
    }

    fn status_kind_summary(&self, k: &SessionsKind) -> Div {
        let kinds = [("status_kind_terminal", k.terminal), ("status_kind_headless", k.headless), ("status_kind_asleep", k.asleep)];
        let strip = div().flex().w_full().h(px(7.)).rounded_full().overflow_hidden().bg(theme::border())
            .children(k.shares().into_iter().zip(kind_colors()).filter(|(share, _)| *share > 0.)
                .map(|(share, color)| div().h_full().min_w(px(3.)).flex_basis(px(0.)).flex_grow(share).bg(color)));
        div().child(strip).child(legend().mt(px(7.)).children(kinds.into_iter().zip(kind_colors()).map(|((name, n), color)|
            legend_item(color, true, format!("{n} {}", shared(name)), None))))
    }

    fn status_kind(&self, k: &SessionsKind, still: bool) -> Div {
        let rings = &self.device.status.rings;
        let items = [(shared("status_kind_terminal"), k.terminal), (shared("status_kind_headless"), k.headless), (shared("status_kind_asleep"), k.asleep)];
        let label = format!("{} · {}", k.total, items.iter().map(|(name, n)| format!("{name} {n}")).collect::<Vec<_>>().join(", "));
        let ring = div().id("status-kind-donut").role(Role::Image).aria_label(label).flex_shrink_0()
            .child(tweened(format!("status-kind-{}", rings.epoch), slice(&rings.from, 6..9), slice(&rings.to, 6..9), still, donut));
        div().child(card_head(shared("status_kind_title"), Some(shared("status_kind_hint"))))
            .child(div().flex().items_center().gap(px(16.)).child(ring)
                .child(div().flex().flex_col()
                    .child(div().text_size(px(30.)).font_weight(FontWeight::BOLD).child(k.total.to_string()))
                    .child(div().mt(px(2.)).flex().flex_col().gap(px(5.)).children(items.into_iter().zip(kind_colors()).map(|((name, n), color)|
                        div().flex().items_center().gap(px(8.)).text_size(px(12.5)).child(swatch(color, false)).child(name)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(n.to_string())))))))
    }

    fn status_cpu_live(&self, c: &CpuLive, now: Option<&PcNow>, cx: &mut Context<Self>) -> Div {
        let hour = self.device.status.cpu_hour;
        let tabs = super::super::settings::segments("status-cpu-range", &[shared("status_cpu_5min"), shared("status_cpu_1h")], usize::from(hour), 2, false,
            String::new(), |this, n, _, cx| { this.device.status.cpu_hour = n == 1; cx.notify(); }, cx);
        let points = c.window(hour);
        // O retrato leve vem sem histórico; o completo, nas primeiras rodadas, com um ponto só.
        let body = if points.len() < 2 {
            div().h(px(CPU_HEIGHT)).flex().items_center().justify_center().text_size(px(12.)).text_color(theme::faint())
                .child(shared("status_cpu_collecting")).into_any_element()
        } else { stacked_chart(points, c.label.clone().unwrap_or_default()).into_any_element() };
        card(false).child(card_head(shared("status_cpu_groups"), None)
            .when(self.status_page_live(), |el| el.child(PulseDot::new("status-pc-live", 7., theme::success())))
            .child(div().ml_auto().flex_shrink_0().child(tabs)))
            .child(body)
            .when(points.len() > 1, |el| el.child(div().flex().justify_between().text_size(px(11.)).text_color(theme::muted())
                .child(points[0].ago.clone()).child(points[points.len() - 1].ago.clone())))
            .child(legend().mt(px(8.)).children(BANDS.iter().map(|b| legend_item(band_color(*b), false, band_name(*b),
                now.and_then(|n| n.rows.iter().find(|r| r.band == *b)).map(|r| r.cpu.clone())))))
            .child(div().mt(px(8.)).whitespace_normal().text_size(px(11.5)).text_color(theme::muted()).child(shared("status_usage_hint")))
    }

    fn status_table(&self, t: &SessionTable, flash: bool, cx: &mut Context<Self>) -> Div {
        use super::model::{Column, Filter};
        let chips = (!t.chips.is_empty()).then(|| div().px(px(8.)).child(chip_row(&t.chips)));
        // Servidor sem as linhas: título e sinais, para os avisos de sessão terem onde parar.
        let Some(all) = t.rows.as_deref() else {
            return card(flash).px(px(8.)).py(px(10.)).child(div().px(px(8.)).child(card_head(tr("status_sessions_title"), Some(t.hint.clone()))))
                .children(chips);
        };
        let page = &self.device.status;
        let (sort, filter) = (&page.sort, page.filter);
        const FILTERS: [Filter; 3] = [Filter::All, Filter::Terminal, Filter::Headless];
        let filters = super::super::settings::segments("status-table-filter",
            &[shared("status_table_all"), shared("status_table_with_terminal"), shared("status_table_without_terminal")],
            FILTERS.iter().position(|f| *f == filter).unwrap_or(0), 3, false, String::new(),
            |this, n, _, cx| { this.device.status.filter = FILTERS[n.min(2)]; cx.notify(); }, cx);
        let header = |column: Column, label: String, width: Option<f32>, cx: &mut Context<Self>| {
            let on = sort.column == column;
            let direction = if sort.ascending { "↑" } else { "↓" };
            let button = Button::new(SharedString::from(format!("status-sort-{column:?}")))
                .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(if on { theme::text() } else { theme::muted() })
                    .hover(theme::hover()).active(theme::hover()))
                .h(px(26.)).px(px(6.)).rounded(px(6.)).accessibility_label(fill(tr("status_sort_by"), &[("column", &label)]))
                .child(div().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).child(if on { format!("{label} {direction}") } else { label }))
                .on_click(cx.listener(move |this, _, _, cx| { this.device.status.sort.choose(column); cx.notify(); }));
            // `flex`: o botão fica do tamanho do rótulo, alinhado à esquerda da coluna como no mock.
            div().flex().map(|el| match width { Some(w) => el.w(px(w)).flex_shrink_0(), None => el.flex_1().min_w_0() }).ml(px(-6.)).child(button)
        };
        let head_row = div().flex().items_center().gap(px(8.)).px(px(8.)).pb(px(4.)).border_b_1().border_color(theme::border())
            .child(header(Column::Name, tr("status_col_session"), None, cx))
            .child(header(Column::State, tr("status_col_state"), Some(COL_STATE), cx))
            .child(header(Column::Cpu, tr("status_col_cpu"), Some(COL_CPU), cx))
            .child(header(Column::Memory, tr("status_col_memory"), Some(COL_MEM), cx))
            .child(header(Column::Age, shared("status_table_sort_age"), Some(COL_AGE), cx));
        let input = page.search.as_ref().map(|(input, _)| input);
        let query = input.map(|input| input.read(cx).value().to_string()).unwrap_or_default();
        let rows = sort.rows(all, filter, &query);
        let count = tr_shared("status_count_of", &[("shown", &rows.len().to_string()), ("total", &all.len().to_string())]);
        let body: Vec<AnyElement> = if rows.is_empty() {
            vec![div().px(px(8.)).py(px(14.)).text_size(px(12.)).text_color(theme::faint()).child(shared("status_table_empty")).into_any_element()]
        } else { rows.into_iter().map(|row| self.status_table_row(row, cx).into_any_element()).collect() };
        card(flash).px(px(8.)).py(px(10.))
            .child(div().px(px(8.)).child(card_head(tr("status_table_title"), Some(format!("{} · {count}", t.hint)))))
            .child(div().flex().flex_wrap().items_center().gap(px(10.)).px(px(8.)).pb(px(12.)).child(filters)
                .child(div().text_size(px(11.5)).text_color(theme::muted()).child(shared("status_one_core_hint")))
                .children(input.map(|input| div().ml_auto().w(px(220.)).max_w_full().child(Input::new(input).h(px(30.))
                    .aria_label(shared("status_session_search")).prefix(chrome::small_icon(IconName::Search, 14., theme::muted()))))))
            // Estreita, a tabela rola de lado em vez de esmagar o nome e vazar as colunas fixas do cartão.
            .child(div().id("status-table-scroll").w_full().overflow_x_scroll()
                .child(div().min_w(px(TABLE_MIN)).flex().flex_col().child(head_row).child(div().flex().flex_col().children(body))))
            .children(chips)
    }

    fn status_table_row(&self, r: &SessionRow, cx: &mut Context<Self>) -> Button {
        let color = match r.look { StateLook::Working => series(2), StateLook::Idle => theme::muted(), StateLook::Waiting => theme::warning(),
            StateLook::Asleep => theme::border_strong() };
        let dot = if r.look == StateLook::Working {
            PulseDot::new(SharedString::from(format!("status-row-dot-{}", r.name)), 7., color).into_any_element()
        } else { div().size(px(7.)).flex_shrink_0().rounded_full().bg(color).into_any_element() };
        let spark = if r.cpu.is_some_and(|c| c > 50.) { theme::warning() } else { series(2) };
        let label = tr_shared("status_table_row", &[("name", &r.name), ("kind", &r.kind), ("state", &r.state), ("cpu", &r.cpu_text),
            ("memory", &r.memory_text), ("age", &r.age_text)]);
        let name = r.name.clone();
        Button::new(SharedString::from(format!("status-row-{}", r.name)))
            .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
            .w_full().h_auto().px(px(8.)).rounded(px(8.)).accessibility_label(label)
            .child(div().relative().w_full().min_w_0().min_h(px(50.)).py(px(6.)).flex().items_center().gap(px(8.)).text_size(px(12.5))
                // Sessão que gasta muito: a faixa amarela na borda, como o mock.
                .when(r.hot, |el| el.child(div().absolute().left(px(-8.)).top(px(6.)).bottom(px(6.)).w(px(3.)).rounded(px(2.)).bg(theme::warning())))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().min_w_0().whitespace_normal().font_weight(FontWeight::SEMIBOLD).child(r.name.clone()))
                    .child(div().text_size(px(11.5)).text_color(theme::muted()).child(r.kind.clone())))
                .child(div().w(px(COL_STATE)).flex_shrink_0().flex().items_center().gap(px(6.)).text_size(px(12.)).child(dot)
                    .child(div().min_w_0().truncate().child(r.state.clone())))
                .child(div().w(px(COL_CPU)).flex_shrink_0().flex().items_center().gap(px(8.))
                    .child(mini_spark(format!("status-row-spark-{}", r.name), &r.series, spark, Some(90.), 32.)
                        .unwrap_or_else(|| div().w(px(90.)).flex_shrink_0()))
                    .child(div().whitespace_nowrap().child(r.cpu_text.clone())))
                .child(div().w(px(COL_MEM)).flex_shrink_0().whitespace_nowrap().font_family(theme::MONO).text_size(px(12.)).child(r.memory_text.clone()))
                .child(div().w(px(COL_AGE)).flex_shrink_0().whitespace_nowrap().text_color(theme::muted()).child(r.age_text.clone())))
            // A sessão de outra máquina não abre: este app pode não ter o servidor dela.
            .map(|button| if self.status_feed.peers.page.is_none() {
                button.on_click(cx.listener(move |this, _, window, cx| this.status_table_open(name.clone(), window, cx)))
            } else { button.role(Role::Row).tab_stop(false) })
    }

    /// O "ao vivo": desta máquina, a conexão aberta; de outra, o retrato dela ainda novo.
    fn status_page_live(&self) -> bool {
        match self.status_feed.peers.page.as_deref() {
            None => self.status_live(),
            Some(id) => self.status_peer_reading(id, true).1.is_some(),
        }
    }

    /// Clique na linha: a página fecha e a conversa abre, na máquina deste Status.
    fn status_table_open(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let target = super::super::sidebar::Target::new(&self.active_key(), &name);
        self.close_settings(window, cx);
        self.open_target(&target, window, cx);
    }
    /// `quiet`: a leitura de outra máquina, que falha sozinha; aparece neutra, sem o amarelo do aviso.
    fn status_error(&self, text: String, detail: Option<String>, retry: bool, quiet: bool, cx: &mut Context<Self>) -> AnyElement {
        let (color, icon) = if quiet { (theme::muted(), IconName::Clock) } else { (theme::warning(), IconName::TriangleAlert) };
        settings_box().flex_row().items_start().gap(px(16.)).p(px(16.))
            .child(div().size(px(52.)).flex_shrink_0().rounded_full().bg(color.opacity(0.18)).flex().items_center().justify_center()
                .child(chrome::small_icon(icon, 24., color)))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(tr("status_error_title")))
                .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(text))
                .child(div().mt(px(9.)).flex().gap(px(8.))
                    .when(retry, |el| el.child(Button::new("status-retry").outline().small().icon(IconName::RotateCw).label(tr("status_retry"))
                        .on_click(cx.listener(|this, _, _, cx| this.status_retry(cx)))))
                    .children(detail.map(|detail| Button::new("status-copy-detail").outline().small().icon(IconName::Copy).label(tr("status_copy_detail"))
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(detail.clone())))))))
            .into_any_element()
    }
}


fn status_loading(narrow: bool) -> Vec<AnyElement> {
    let block = |key: &'static str, height: f32| card(false)
        .child(Skeleton::new(SharedString::from(format!("{key}-title"))).w(px(120.)).h(px(12.)).rounded(px(6.)))
        .child(Skeleton::new(SharedString::from(format!("{key}-body"))).row(1).mt(px(12.)).h(px(height)).rounded(px(6.)));
    let side = div().flex().flex_col().gap(px(12.)).child(block("status-sk-kind", 86.)).child(block("status-sk-parts", 110.).flex_1());
    let health = settings_box().flex_row().items_center().gap(px(16.)).p(px(16.))
        .child(Skeleton::new("status-sk-icon").size(px(52.)).flex_shrink_0().rounded_full())
        .child(div().flex_1().flex().flex_col().gap(px(8.))
            .child(Skeleton::new("status-sk-title").w(px(160.)).h(px(16.)).rounded(px(6.)))
            .child(Skeleton::new("status-sk-sub").row(1).w(px(200.)).h(px(11.)).rounded(px(6.))));
    [Some(health), pair(narrow, Some(block("status-sk-pc", RING_SIDE + 60.)), 3., Some(side), 3.),
        pair(narrow, Some(block("status-sk-cpu", CPU_HEIGHT)), 4., Some(block("status-sk-machines", CPU_HEIGHT)), 2.),
        Some(block("status-sk-memory", TREEMAP_HEIGHT))]
        .into_iter().flatten().map(IntoElement::into_any_element).collect()
}

/// A mesma tabela no resumo, no cartão do PC e no detalhe de memória.
pub(super) fn band_table(rows: impl IntoIterator<Item = (Band, String, String)>, free_memory: String, free_cpu: String) -> Div {
    let line = |color: Option<Hsla>, name: String, memory: String, cpu: String| div().flex().items_center().gap(px(6.)).h(px(22.)).text_size(px(12.5))
        .child(div().w(px(10.)).flex_shrink_0().children(color.map(|c| swatch(c, false))))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(div().w(px(76.)).flex_shrink_0().text_right().whitespace_nowrap().child(memory))
        .child(div().w(px(58.)).flex_shrink_0().text_right().whitespace_nowrap().child(cpu));
    div().w_full().flex().flex_col().font_features(tabular())
        .child(line(None, shared("status_group_label"), shared("status_server_memory"), shared("status_server_cpu"))
            .text_size(px(11.5)).text_color(theme::muted()))
        .children(rows.into_iter().map(|(band, memory, cpu)| line(Some(band_color(band)), band_name(band), memory, cpu)))
        .child(line(None, shared("status_usage_free_now"), free_memory, free_cpu)
            .border_t_1().border_color(theme::border()).text_color(theme::muted()))
}

fn pc_table(now: &PcNow) -> Div {
    band_table(now.rows.iter().map(|r| (r.band, r.memory.clone(), r.cpu.clone())), now.free_memory.clone(), now.free_cpu.clone())
}

fn part_icon(key: &str) -> IconName {
    match key { "server" => IconName::Server, "app" => IconName::Monitor, "cano" => IconName::Workflow, "tmux" => IconName::SquareTerminal, _ => IconName::Puzzle }
}

/// "O Hangar em si": servidor, app, canos, tmux e auxiliares, cada um com a curva da CPU.
pub(crate) fn status_hangar_parts(h: &HangarParts, flash: bool) -> Div {
    card(flash).child(card_head(shared("status_parts_title"), h.hint.clone()))
        .child(div().flex().flex_col().gap(px(8.)).children(h.parts.iter().map(|p| {
            let color = series(p.slot);
            div().flex().items_center().gap(px(12.)).min_w_0()
                .child(div().size(px(30.)).flex_shrink_0().rounded(px(9.)).bg(color.opacity(0.25)).flex().items_center().justify_center()
                    .child(chrome::small_icon(part_icon(&p.key), 15., color)))
                .child(div().w(px(130.)).flex_shrink_0().min_w_0().flex().flex_col()
                    .child(div().truncate().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(p.name.clone()))
                    .child(div().truncate().text_size(px(11.)).text_color(theme::muted()).child(p.sub.clone())))
                .child(mini_spark(format!("status-part-{}", p.key), &p.series, color, None, 34.).unwrap_or_else(|| div().flex_1()))
                .child(div().flex_shrink_0().flex().flex_col().items_end().whitespace_nowrap()
                    .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(p.memory.clone()))
                    .child(div().text_size(px(11.)).text_color(theme::muted()).child(p.cpu.clone())))
        })))
}

/// As três faixas empilhadas: cada série é a soma dela com as de baixo; a maior pinta primeiro e as de baixo por cima.
fn stacked_chart(points: &[super::model::BandSample], label: String) -> Stateful<Div> {
    #[derive(Clone)]
    struct Row { key: SharedString, hangar: f64, agents: f64, all: f64, tip: SharedString, ago: SharedString }
    let rows: Vec<Row> = points.iter().enumerate().map(|(i, p)| Row {
        key: i.to_string().into(), hangar: p.hangar, agents: p.hangar + p.agents, all: p.hangar + p.agents + p.rest,
        tip: BANDS.iter().zip([p.hangar, p.agents, p.rest]).map(|(b, v)| format!("{} {}", band_name(*b), pct_text(v))).collect::<Vec<_>>().join(" · ").into(),
        ago: p.ago.clone().into(),
    }).collect();
    let peak = rows.iter().map(|r| r.all).fold(0., f64::max);
    let high = (peak * 1.15).clamp(25., 100.);
    let (hangar, agents, rest) = (band_color(Band::Hangar), band_color(Band::Agents), band_color(Band::Rest));
    let chart = AreaChart::new(rows).id("status-cpu-chart").x(|r: &Row| r.key.clone()).x_axis(false).grid(false)
        .y(|r: &Row| r.all).stroke(rest).fill(rest.opacity(0.6)).linear()
        .y(|r: &Row| r.agents).stroke(agents).fill(agents.opacity(0.55)).linear()
        .y(|r: &Row| r.hangar).stroke(hangar).fill(hangar.opacity(0.6)).linear()
        .y_domain(0., high).y_padding(0., 0.)
        .tooltip_content(|r: &Row, _, _| div().flex().flex_col().gap(px(2.))
            .child(div().text_size(px(12.5)).child(r.tip.clone()))
            .child(div().text_size(px(12.)).text_color(theme::muted()).child(r.ago.clone())));
    div().id("status-cpu-live").role(Role::Image).aria_label(label).focusable().tab_stop(true)
        .focus_visible(|el| el.border_1().border_color(theme::accent_focus())).relative().w_full().h(px(CPU_HEIGHT))
        .children([0.25, 0.5, 0.75].map(|f| div().absolute().left_0().right_0().top(px(CPU_HEIGHT * f)).h(px(1.)).bg(theme::border().opacity(0.6))))
        .child(chart)
}

/// A cor misturada com preto (`color-mix(… k, #000)` do mock): no HSL, baixar só a luz de um violeta claro dá um azul berrante.
fn shade(color: Hsla, k: f32) -> Hsla {
    let c = color.to_rgb();
    let k = k.clamp(0., 1.);
    Rgba { r: c.r * k, g: c.g * k, b: c.b * k, a: c.a }.into()
}

/// Onde está a memória do PC: uma coluna por faixa, larga pelo tamanho dela, e blocos que pesam pela memória.
fn status_memory(m: &Memory) -> Div {
    let groups = m.groups.iter().map(|g| {
        let color = band_color(g.band);
        let total: f32 = g.cells.iter().map(|c| c.weight).sum::<f32>().max(1.);
        let rest = g.band == Band::Rest;
        div().flex_basis(px(0.)).flex_grow(g.weight).min_w_0().flex().flex_col().gap(px(4.))
            .child(div().flex().items_center().gap(px(5.)).min_w_0().text_size(px(11.)).text_color(theme::muted())
                .child(swatch(color, false)).child(div().min_w_0().truncate().child(g.title.clone())))
            .child(div().h(px(TREEMAP_HEIGHT)).flex().flex_col().gap(px(4.)).children(g.cells.iter().enumerate().map(|(i, c)| {
                // O resto do PC é neutro; as faixas do Hangar e dos agentes escurecem 14 % a cada bloco, como no mock.
                let bg: Hsla = if rest { theme::text().opacity((0.22 - 0.04 * i as f32).max(0.06)) } else { shade(color, 1. - 0.14 * i as f32) };
                let cell = div().id(SharedString::from(format!("status-mem-{:?}-{i}", g.band))).flex_basis(px(0.)).flex_grow(c.weight / total)
                    .min_h(px(32.)).rounded(px(8.)).px(px(8.)).py(px(6.)).overflow_hidden().bg(bg)
                    .text_color(if rest { theme::text() } else { theme::on_press() })
                    .child(div().truncate().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).child(c.label.clone()))
                    .child(div().truncate().text_size(px(10.)).opacity(0.85).child(c.size.clone()));
                tip(cell, format!("{} · {}", c.label, c.size))
            })))
    });
    card(false).child(card_head(shared("status_memory_title"), Some(m.hint.clone()))).child(div().flex().gap(px(6.)).children(groups))
}

/// O cartão do topo; `wire` liga cada ponto de atenção ao salto até o bloco dele.
pub(crate) fn health_card(h: &Health, cx: &App, wire: impl Fn(Button, &AttentionItem) -> Button) -> Div {
    let ok = h.items.is_empty();
    let color = if ok { theme::success() } else { theme::warning() };
    // A versão em fonte mono no meio da frase: o texto em volta dela sai da própria chave.
    let version = h.version.clone().map(|v| {
        let text = tr("status_version");
        let (before, after) = text.split_once("{version}").map_or((text.clone(), String::new()), |(b, a)| (b.trim_end().to_owned(), a.trim_start().to_owned()));
        div().flex().items_baseline().gap(px(4.)).when(!before.is_empty(), |el| el.child(before))
            .child(div().font_family(theme::MONO).child(v)).when(!after.is_empty(), |el| el.child(after))
    });
    let sub = (h.uptime.is_some() || version.is_some()).then(|| div().flex().items_baseline().gap(px(4.)).text_size(px(12.5)).text_color(theme::muted())
        .children(h.uptime.clone())
        .when(h.uptime.is_some() && version.is_some(), |el| el.child("·"))
        .children(version));
    let attention = (!ok).then(|| div().ml_auto().min_w_0().max_w(relative(0.56)).flex().flex_col().gap(px(6.))
        .children(h.items.iter().enumerate().map(|(i, item)| {
            let button = Button::new(SharedString::from(format!("status-attention-{i}")))
                .custom(ButtonCustomVariant::new(cx).color(theme::inset()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
                .w_full().h(px(28.)).px(px(9.)).rounded(px(8.)).accessibility_label(item.text.clone())
                .child(div().w_full().min_w_0().flex().items_center().gap(px(8.)).text_size(px(12.5))
                    .child(chrome::small_icon(IconName::TriangleAlert, 13., tone(item.tone)))
                    .child(div().flex_1().min_w_0().truncate().child(item.text.clone())));
            wire(button, item)
        })));
    settings_box().flex_row().items_center().gap(px(16.)).p(px(16.))
        .child(div().size(px(52.)).flex_shrink_0().rounded_full().bg(color.opacity(0.18)).flex().items_center().justify_center()
            .child(chrome::small_icon(if ok { IconName::Check } else { IconName::TriangleAlert }, if ok { 26. } else { 24. }, color)))
        .child(div().min_w_0().flex().flex_col().gap(px(3.))
            .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(h.title.clone()))
            .children(sub))
        .children(attention)
}

fn event_mark(kind: ExitKind) -> Div {
    match kind {
        ExitKind::Crash => div().size(px(18.)).ml(px(-9.)).top(px(14.)).rounded_full().border_2().border_color(theme::settings_card_ring()).bg(theme::danger()),
        // O anel na cor do cartão é um losango maior por baixo, como a borda dos círculos.
        ExitKind::Update => div().size(px(20.)).ml(px(-10.)).top(px(13.))
            .child(div().absolute().top(px(0.)).left(px(0.)).child(diamond(20., theme::settings_card_ring())))
            .child(div().absolute().top(px(3.)).left(px(3.)).child(diamond(14., theme::accent()))),
        ExitKind::Requested => div().size(px(14.)).ml(px(-7.)).top(px(16.)).rounded_full().border_2().border_color(theme::settings_card_ring()).bg(theme::muted()),
    }
}

/// A linha dos 7 dias e a da atualização, sem cartão: no bloco do PC e na animação da novidade.
fn days_body(d: &Days, picker: Option<Div>) -> Div {
    let timeline = d.timeline.as_ref().map(|t| {
        let line = div().relative().w_full().h(px(if picker.is_some() { 34. } else { 58. })).mt(px(4.))
            .child(div().absolute().left(px(0.)).right(px(0.)).top(px(22.)).h(px(2.)).rounded(px(1.)).bg(theme::border()))
            .children((0..7).map(|i| div().absolute().top(px(18.)).left(relative(i as f32 / 7.)).w(px(1.)).h(px(10.)).bg(theme::border())))
            .children(t.days.iter().enumerate().filter(|_| picker.is_none()).map(|(i, day)| div().absolute().top(px(30.)).left(relative(i as f32 / 7.)).w(relative(1. / 7.))
                .text_center().whitespace_nowrap().text_size(px(10.5)).text_color(theme::faint()).child(day.clone())))
            .children(t.events.iter().enumerate().map(|(i, e)| {
                let text = match &e.detail { Some(detail) => format!("{} · {detail}", e.title), None => e.title.clone() };
                tip(event_mark(e.kind).absolute().left(relative(e.pos)).id(SharedString::from(format!("status-event-{i}"))), text)
            }));
        let marks = legend()
            .child(legend_item(theme::danger(), true, tr("status_legend_crash"), None))
            .child(div().flex().items_center().gap(px(6.)).child(diamond(10., theme::accent())).child(tr("status_legend_update")))
            .when(t.has_restart, |el| el.child(legend_item(theme::muted(), true, tr("status_legend_restart"), None)));
        div().child(line).children(picker).child(marks)
    });
    let has_timeline = timeline.is_some();
    let update = d.update.as_ref().map(|u| div().flex().items_center().gap(px(10.)).text_size(px(12.5))
        .when(has_timeline, |el| el.mt(px(12.)).pt(px(12.)).border_t_1().border_color(theme::border()))
        .child(div().size(px(28.)).flex_shrink_0().rounded(px(8.)).bg(theme::accent_dim()).flex().items_center().justify_center()
            .child(chrome::small_icon(IconName::ArrowUp, 15., theme::accent_text())))
        .child(div().min_w_0().flex().flex_col()
            .child(u.title.clone())
            .child(div().text_size(px(11.5)).text_color(theme::faint()).whitespace_normal().child(u.meta.clone()))));
    div().children(timeline).children(update)
}

pub(crate) fn status_days(d: &Days, flash: bool) -> Div {
    card(flash).child(card_head(tr("status_days_title"), d.hint.clone())).child(days_body(d, None))
}

fn signal(bars: u8) -> Div {
    div().flex().items_end().gap(px(2.)).h(px(11.)).ml(px(6.))
        .children([5., 8., 11.].into_iter().enumerate().map(|(i, h)| div().w(px(3.)).h(px(h)).rounded(px(1.))
            .bg(if (i as u8) < bars { theme::success() } else { theme::border_strong() })))
}

fn machine_row(c: &super::model::MachineCard) -> Stateful<Div> {
    let color = tone(c.tone);
    let dot = if c.tone == Tone::Ok {
        PulseDot::new(SharedString::from(format!("status-machine-dot-{}", c.id)), 7., color).into_any_element()
    } else { div().size(px(7.)).flex_shrink_0().rounded_full().bg(color).into_any_element() };
    let right = match (&c.latency, &c.state) {
        (Some((ms, bars)), _) => div().ml_auto().flex_shrink_0().flex().items_center().text_size(px(11.)).text_color(theme::muted())
            .child(ms.clone()).child(signal(*bars)),
        (None, Some((text, t))) => div().ml_auto().flex_shrink_0().text_size(px(11.)).text_color(if *t == Tone::Bad { theme::danger() } else { theme::muted() })
            .child(text.clone()),
        (None, None) => div(),
    };
    let detail = div().pl(px(15.)).flex().items_center().gap(px(5.)).min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(11.))
        .text_color(theme::faint())
        .child(div().font_family(theme::MONO).child(c.server.clone()))
        .when(c.outdated, |el| el.child(div().px(px(5.)).rounded(px(4.)).bg(theme::warning().opacity(0.16)).text_size(px(10.5))
            .text_color(theme::warning_text()).child(tr("status_machine_old"))))
        .children(c.app.clone().map(|app| div().min_w_0().truncate().child(format!("· {}", fill(tr("status_machine_app_short"), &[("value", &app)])))));
    div().id(SharedString::from(format!("status-machine-{}", c.id))).flex().flex_col().gap(px(2.)).min_w_0()
        .child(div().flex().items_center().gap(px(8.)).min_w_0().text_size(px(12.))
            .child(dot)
            .child(div().min_w_0().truncate().child(c.name.clone()))
            .children(c.tag.clone().map(|tag| div().flex_shrink_0().text_size(px(10.5)).text_color(theme::faint()).child(tag)))
            .child(right))
        .child(detail)
}

impl Hangar {
    fn status_day_selection(&self, line: &model::Timeline, cx: &mut Context<Self>) -> Div {
        let selected = self.device.status.day.unwrap_or_else(|| line.days.len().saturating_sub(1));
        let days = div().id("status-day-list").flex().overflow_x_scroll().gap(px(2.))
            .children(line.days.iter().enumerate().map(|(i, day)| {
                Button::new(SharedString::from(format!("status-day-{i}"))).ghost().xsmall().flex_1().min_w(px(44.)).px(px(2.))
                    .selected(i == selected).toggled(i == selected).label(day.clone())
                    .on_click(cx.listener(move |this, _, _, cx| { this.device.status.day = Some(i); cx.notify(); }))
            }));
        let mut events = line.events.iter().filter(|event| ((event.pos * 7.) as usize).min(6) == selected).peekable();
        let empty = events.peek().is_none();
        div().mb(px(10.)).flex().flex_col().gap(px(6.)).child(days).text_size(px(12.)).text_color(theme::muted())
            .when(empty, |el| el.child(shared("status_day_empty")))
            .children(events.map(|event| div().whitespace_normal().child(match &event.detail {
                Some(detail) => format!("{} · {detail}", event.title), None => event.title.clone(),
            })))
    }

    fn status_machines(&self, m: &Machines, flash: bool, cx: &mut Context<Self>) -> Div {
        card(flash).child(card_head(shared("status_machines_versions"), Some(m.summary.clone())))
            .child(div().flex().flex_col().gap(px(8.)).children(m.cards.iter().map(|card| {
                let row = machine_row(card);
                // Uma máquina conhecida só pelo servidor remoto não oferece rota daqui.
                let Some(item) = self.health_rail().iter().find(|item| item.id == card.id) else { return row };
                let id = (!item.this).then(|| item.id.clone());
                row.role(Role::Button).aria_label(card.name.clone()).focusable().tab_stop(true).cursor_pointer()
                    .rounded(px(8.)).p(px(8.)).hover(|el| el.bg(theme::hover())).focus_visible(|el| el.bg(theme::accent_dim()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.status_page_pick(id.clone(), false, cx);
                        this.status_select(StatusTab::Overview, None, cx);
                    }))
            })))
            .when(m.alone, |el| el.child(div().mt(px(8.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(tr("status_machines_alone"))))
    }
}

fn status_slow(s: &Slow, flash: bool, hour: Option<usize>, cx: &mut Context<Hangar>) -> Div {
    let last = s.hours.len().saturating_sub(1);
    let selected = hour.unwrap_or(last).min(last);
    const H: f32 = 70.;
    let bar = |count: u32, color: Hsla| div().w(relative(0.6)).max_w(px(14.)).h(px(count as f32 / s.max as f32 * H)).rounded(px(3.)).bg(color);
    let columns = div().relative().w_full().h(px(H + 14.))
        .child(div().absolute().left(px(0.)).right(px(0.)).top(px(0.)).h(px(1.)).bg(theme::border()))
        .child(div().absolute().left(px(0.)).right(px(0.)).top(px(H / 2.)).h(px(1.)).bg(theme::border()))
        .child(div().absolute().left(px(0.)).right(px(0.)).top(px(H)).h(px(1.)).bg(theme::border_strong()))
        .child(div().absolute().left(px(0.)).right(px(0.)).top(px(0.)).h(px(H)).flex()
            .children(s.hours.iter().enumerate().map(|(i, hour)| tip(div().id(SharedString::from(format!("status-hour-{i}"))).flex_1().h_full()
                .flex().flex_col().justify_end().items_center().gap(px(2.)).cursor_pointer().role(Role::Button)
                .when(i == selected, |el| el.bg(theme::accent_dim()))
                .on_click(cx.listener(move |this, _, _, cx| { this.device.status.hour = Some(i); cx.notify(); }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    let next = match event.keystroke.key.as_str() {
                        "left" => selected.saturating_sub(1),
                        "right" => (selected + 1).min(last),
                        _ => return,
                    };
                    this.device.status.hour = Some(next);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .when(hour.errors > 0, |el| el.child(bar(hour.errors, theme::danger())))
                .when(hour.slow > 0, |el| el.child(bar(hour.slow, theme::warning()))),
                if hour.when.is_empty() { hour.tip.clone() } else { format!("{} · {}", hour.tip, hour.when) }))))
        .child(div().absolute().left(px(0.)).right(px(0.)).top(px(H + 2.)).flex()
            .children(s.hours.iter().map(|hour| div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_center().text_size(px(10.))
                .text_color(theme::faint()).children(hour.label.clone()))));
    let marks = legend().mt(px(6.))
        .child(legend_item(theme::warning(), false, tr("status_slow_legend"), None))
        .child(legend_item(theme::danger(), false, tr("status_errors_legend"), None))
        .children(s.watchdog.clone().map(|text| div().ml_auto().flex().items_center().gap(px(6.))
            .child(chrome::small_icon(IconName::TriangleAlert, 12., theme::warning())).child(text)));
    let routes = (!s.routes.is_empty()).then(|| div().mt(px(10.)).flex().flex_col().gap(px(5.)).children(s.routes.iter().enumerate().map(|(i, r)| {
        let row = div().id(SharedString::from(format!("status-route-{i}"))).flex().items_center().gap(px(8.)).text_size(px(11.5))
            .child(div().flex_1().min_w_0().truncate().font_family(theme::MONO).text_color(theme::muted()).child(r.route.clone()))
            .child(div().flex_shrink_0().w(px(72. * r.share)).h(px(6.)).rounded(px(3.)).bg(if r.bad { theme::danger() } else { theme::warning() }))
            .child(div().flex_shrink_0().w(px(44.)).text_right().child(r.value.clone()));
        // A linha corta o caminho: o tooltip o leva inteiro, senão duas rotas de mesmo começo ficam iguais.
        tip(row, format!("{} · {}", r.route, r.tip))
    })));
    card(flash).child(card_head(tr("status_slow_title"), Some(s.hint.clone()))).child(columns)
        .when_some(s.hours.get(selected), |el, hour| el.child(div().mt(px(8.)).text_size(px(12.)).child(tr_shared("status_slow_hour",
            &[("hour", &hour.when), ("slow", &hour.slow.to_string()), ("errors", &hour.errors.to_string())]))))
        .child(marks).children(routes)
}

fn status_host(h: &Host, flash: bool) -> Div {
    let meters = h.meters.iter().enumerate().map(|(i, m)| tip(div().id(SharedString::from(format!("status-meter-{i}"))).h(px(30.)).flex().items_center()
        .gap(px(10.)).text_size(px(12.5))
        .child(div().w(px(96.)).flex_shrink_0().truncate().text_color(theme::muted()).child(m.name.clone()))
        .child(div().flex_1().min_w_0().child(Progress::new(SharedString::from(format!("status-meter-bar-{i}"))).value(m.pct).color(tone(m.tone))
            .accessibility_label(format!("{}: {}", m.name, m.tip))))
        .child(div().w(px(104.)).flex_shrink_0().text_right().whitespace_nowrap().child(m.figure.clone())), m.tip.clone()));
    card(flash).child(card_head(tr("status_host_title"), Some(h.hint.clone()))).children(meters)
        .child(div().mt(px(10.)).text_size(px(12.)).text_color(theme::muted()).child(tr("status_disk_usage")))
        .child(div().mt(px(6.)).child(seg_bar("status-disk", &h.disk, false)))
        .child(legend().mt(px(8.)).children(h.disk.iter().map(|seg| legend_item(series(seg.slot), false, seg.label.clone(), seg.count.clone()))))
}

fn status_outside(o: &Outside, flash: bool) -> Div {
    let tiles = (!o.tiles.is_empty()).then(|| div().flex().flex_col().gap(px(8.)).children(o.tiles.iter().map(|t| {
        let color = tone(t.tone);
        let icon = match t.icon { TileIcon::Globe => IconName::Globe, TileIcon::Tunnel => IconName::Link, TileIcon::Key => IconName::KeyRound };
        div().min_w_0().flex().items_center().gap(px(10.)).px(px(10.)).py(px(6.)).rounded(px(8.)).border_1().border_color(theme::border())
            .bg(theme::inset().opacity(0.45))
            .child(div().size(px(30.)).flex_shrink_0().rounded(px(9.)).bg(color.opacity(0.16)).flex().items_center().justify_center()
                .child(chrome::small_icon(icon, 16., color)))
            .child(div().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(12.)).text_color(theme::muted()).child(t.title.clone()))
                .child(div().whitespace_normal().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(t.value.clone())))
    })));
    let has_tiles = tiles.is_some();
    card(flash).child(card_head(tr("status_outside_title"), None)).children(tiles)
        .when(!o.chips.is_empty(), |el| el.child(if has_tiles { chip_row(&o.chips) } else { chip_row(&o.chips).mt(px(0.)) }))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::donut_arcs;

    #[test]
    fn status_donut_keeps_a_kind_with_few_sessions_visible() {
        let gap = 0.071;
        let arcs = donut_arcs(&[0.95, 0.05, 0.], gap);
        assert!(arcs[1].1 > 0., "5 % das sessões ainda tem pedaço: {arcs:?}");
        assert_eq!(arcs[2].1, 0., "tipo sem sessão fica sem pedaço");
        assert!((arcs[0].1 - (0.95 - gap)).abs() < 1e-6, "o pedaço grande segue com o vão");
        assert!(arcs.iter().map(|a| a.1).sum::<f32>() <= 1., "não passa da volta");
        let even = donut_arcs(&[0.5, 0.5, 0.], gap);
        assert!((even[1].0 - (0.5 + gap / 2.)).abs() < 1e-6 && (even[1].1 - (0.5 - gap)).abs() < 1e-6);
    }
}
