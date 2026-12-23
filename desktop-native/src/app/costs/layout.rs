//! A página em grade: menu lateral fixo fora da rolagem, barra de controles no topo e os cartões em duas colunas, que
//! viram uma só em janela estreita.
use super::*;
use std::cell::Cell;
use std::rc::Rc;

/// As seções do menu lateral, na ordem da página.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section { Summary, Week, Daily, Where, Who, Limit, Compare, Method }

impl Section {
    const ALL: [Section; 8] = [Section::Summary, Section::Week, Section::Daily, Section::Where, Section::Who, Section::Limit, Section::Compare,
        Section::Method];
    fn label(self) -> String {
        web(match self { Section::Summary => "custos_menu_resumo", Section::Week => "custos_menu_semana", Section::Daily => "custos_menu_dia",
            Section::Where => "custos_menu_onde", Section::Who => "custos_menu_quem", Section::Limit => "custos_menu_limite",
            Section::Compare => "custos_menu_comparar", Section::Method => "custos_menu_metodo" })
    }
    fn icon(self) -> IconName {
        match self { Section::Summary => IconName::Wallet, Section::Week => IconName::TrendingUp, Section::Daily => IconName::ChartColumn,
            Section::Where => IconName::Coins, Section::Who => IconName::Users, Section::Limit => IconName::Gauge,
            Section::Compare => IconName::ArrowLeftRight, Section::Method => IconName::Info }
    }
}

/// Onde cada seção ficou no desenho anterior, em coordenadas da janela.
pub(super) type Marks = Rc<[Cell<Option<Bounds<Pixels>>>; 8]>;

/// A partir desta largura de janela, duas colunas; abaixo dela os cartões empilham.
pub(super) const TWO_COLUMNS: f32 = 1280.;
/// Abaixo desta largura o menu lateral sai: a grade precisa do espaço.
pub(super) const WITH_RAIL: f32 = 1000.;
const RAIL: f32 = 264.;
/// Largura máxima da página: em tela muito larga ela centraliza em vez de esticar as linhas.
pub(super) const PAGE: f32 = 1760.;
/// Passo entre os itens do menu e a altura de cada um.
const ITEM: f32 = 42.;
const ITEM_FILL: f32 = 39.;

/// As abas de "Quem gastou".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Who { #[default] Projects, Sessions, Models, Machines, Provider, Source }

impl Who {
    fn shown(multi: bool) -> Vec<Who> {
        [Who::Projects, Who::Sessions, Who::Models, Who::Machines, Who::Provider, Who::Source].into_iter().filter(|w| multi || *w != Who::Machines).collect()
    }
    fn label(self) -> String {
        web(match self { Who::Projects => "custos_quem_projetos", Who::Sessions => "custos_quem_sessoes", Who::Models => "custos_quem_modelos",
            Who::Machines => "custos_quem_maquinas", Who::Provider => "custos_quem_provedor", Who::Source => "custos_quem_cli" })
    }
}

/// O que cada item do menu mostra à direita.
pub(super) enum Hint { None, Text(String, Hsla), Bar(f32) }

/// Marca onde a seção ficou, para o menu saber qual está à vista e rolar até ela.
pub(super) fn mark(el: Div, marks: &Marks, s: Section) -> Div {
    let marks = marks.clone();
    el.relative().child(canvas(move |b, _, _| marks[s as usize].set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
}

/// Uma linha da grade: principal com dois terços e a lateral com um; em janela estreita, uma embaixo da outra.
pub(super) fn grid_row(wide: bool, main: Div, side: Div) -> Div {
    if wide {
        div().flex().gap(px(16.)).child(main.flex_basis(px(0.)).flex_grow(2.).min_w_0()).child(side.flex_basis(px(0.)).flex_grow(1.).min_w_0())
    } else { div().flex().flex_col().gap(px(16.)).child(main).child(side) }
}

/// Quanto cabe dentro de um cartão da coluna larga de `grid_row`, numa janela desta largura.
pub(super) fn main_card_width(window: f32) -> f32 {
    let page = window.min(PAGE) - 40. - if window >= WITH_RAIL { RAIL } else { 0. };
    (if window >= TWO_COLUMNS { (page - 16.) * 2. / 3. } else { page }) - 40.
}

/// Coluna de cartões; o último estica até a altura da vizinha.
pub(super) fn column(cards: Vec<Div>) -> Div {
    let last = cards.len().saturating_sub(1);
    div().flex().flex_col().gap(px(16.)).children(cards.into_iter().enumerate().map(|(i, c)| if i == last { c.flex_grow(1.) } else { c }))
}

/// Entrada dos cartões em cascata, uma vez por leitura do relatório.
pub(super) fn enter(el: Div, seq: u64, i: usize, animate: bool) -> AnyElement {
    if !animate { return el.into_any_element(); }
    let lag = (i as f32 * 0.06).min(0.4);
    el.with_animation(SharedString::from(format!("costs-card-in-{seq}-{i}")),
        Animation::new(Duration::from_millis(420)).with_easing(move |x| crate::motion::ease_out(((x - lag) / (1. - lag)).clamp(0., 1.))),
        |el, t| el.opacity(t)).into_any_element()
}

/// As iniciais da conta no selo do resumo: "Felizardo 2" vira "F2".
pub(super) fn initials(label: &str) -> String {
    label.split(|c: char| c.is_whitespace() || c == '@' || c == '.').filter(|w| !w.is_empty()).take(2)
        .filter_map(|w| w.chars().next()).flat_map(char::to_uppercase).collect()
}

impl Hangar {
    /// A seção à vista: a última cujo topo já passou da faixa de cima da rolagem; no fim da página, a última que aparece.
    pub(super) fn costs_section_active(&self) -> usize {
        let view = self.costs.scroll.bounds();
        let line = view.origin.y + view.size.height * 0.35;
        let at_end = self.costs.scroll.max_offset().y > px(0.) && -self.costs.scroll.offset().y >= self.costs.scroll.max_offset().y - px(4.);
        let mut best: Option<(usize, Pixels)> = None;
        for (i, m) in self.costs.marks.iter().enumerate() {
            let Some(b) = m.get() else { continue };
            let seen = if at_end { b.origin.y < view.origin.y + view.size.height } else { b.origin.y <= line };
            // Coluna lateral no mesmo alto da principal fica com a principal.
            if seen && best.is_none_or(|(_, y)| b.origin.y > y + px(8.) || (at_end && b.origin.y >= y)) { best = Some((i, b.origin.y)); }
        }
        best.map_or(0, |b| b.0)
    }

    fn scroll_to_section(&mut self, s: Section, cx: &mut Context<Self>) {
        let Some(b) = self.costs.marks[s as usize].get() else { return };
        let (view, offset) = (self.costs.scroll.bounds(), self.costs.scroll.offset());
        let y = (b.origin.y - view.origin.y - offset.y - px(16.)).max(px(0.)).min(self.costs.scroll.max_offset().y);
        self.costs.scroll.set_offset(point(offset.x, -y));
        cx.notify();
    }

    pub(super) fn render_costs_rail(&self, active: usize, hints: Vec<Hint>, foot: [String; 3], cx: &mut Context<Self>) -> Div {
        let (from, to) = self.costs.rail.get();
        if to != active { self.costs.rail.set((to, active)); }
        let (from, to) = if to != active { (to, active) } else { (from, to) };
        // O fundo do item e a barrinha ao lado dele descem juntos.
        let mark = |i: f32| div().absolute().left_0().right_0().top(px(8. + i * ITEM)).h(px(ITEM_FILL)).flex().items_center().gap(px(4.))
            .child(div().ml(px(1.)).w(px(3.)).h(px(18.)).flex_shrink_0().rounded_full().bg(theme::accent()))
            .child(div().flex_1().h_full().mr(px(8.)).rounded(px(8.)).bg(track()));
        let mark = if cx.reduce_motion() || from == to { mark(to as f32).into_any_element() } else {
            div().absolute().inset_0().with_animation(SharedString::from(format!("costs-rail-{from}-{to}")),
                Animation::new(Duration::from_millis(260)).with_easing(crate::motion::ease_out),
                move |el, t| el.child(mark(from as f32 + (to as f32 - from as f32) * t))).into_any_element()
        };
        let items = Section::ALL.iter().zip(hints).enumerate().map(|(i, (s, hint))| {
            let on = i == to;
            let s = *s;
            let right = match hint {
                Hint::None => None,
                Hint::Text(text, color) => Some(div().text_size(px(12.)).text_color(if on && color == theme::muted() { theme::text() } else { color })
                    .whitespace_nowrap().child(text).into_any_element()),
                Hint::Bar(fill) => Some(div().w(px(36.)).h(px(5.)).rounded_full().bg(track())
                    .child(div().h_full().rounded_full().bg(theme::accent()).w(relative(fill.clamp(0.02, 1.)))).into_any_element()),
            };
            Button::new(SharedString::from(format!("costs-rail-{i}")))
                .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text())
                    .hover(if on { transparent_black() } else { theme::hover() }).active(if on { transparent_black() } else { theme::hover() }))
                .w_full().h(px(ITEM_FILL)).mb(px(ITEM - ITEM_FILL)).px(px(10.)).rounded(px(8.)).accessibility_label(s.label())
                .child(div().w_full().flex().items_center().gap(px(12.))
                    .child(chrome::small_icon(s.icon(), 16., if on { theme::accent() } else { theme::muted() }))
                    .child(div().flex_1().min_w_0().truncate().text_left().text_size(px(13.5)).text_color(if on { theme::text() } else { theme::body_text() })
                        .child(s.label()))
                    .children(right))
                .on_click(cx.listener(move |this, _, _, cx| this.scroll_to_section(s, cx)))
        });
        let [label, who, detail] = foot;
        div().w(px(RAIL)).flex_shrink_0().pl(px(24.)).pt(px(20.)).child(
            div().flex().flex_col().rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::boxed())
                .child(div().relative().p(px(8.)).flex().flex_col().child(mark).children(items))
                .child(div().mx(px(8.)).px(px(10.)).py(px(14.)).border_t_1().border_color(theme::border()).flex().flex_col().gap(px(2.))
                    .text_size(px(12.5)).text_color(theme::muted())
                    .child(label).child(div().text_size(px(13.)).text_color(theme::text()).truncate().child(who))
                    .when(!detail.is_empty(), |el| el.child(div().whitespace_normal().child(detail)))))
    }

    /// Período, moeda, CLI e o botão dos filtros; com recorte ligado, a linha dele logo abaixo.
    pub(super) fn render_controls(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let report = self.costs.report.ok().cloned();
        let rate = report.as_ref().and_then(|r| r.usd_brl);
        let mut labels = Period::labels();
        if self.costs.renewal.is_some() { labels.push(Period::Renewal.label()); }
        let count = labels.len();
        let period = pills("costs-period", &labels, self.costs.period.index(), count, String::new(),
            |this: &mut Hangar, n, _: &mut Window, cx| match Period::ALL.get(n) {
                Some(p) => this.set_period(*p, cx),
                None => if let Some(r) = this.costs.renewal.clone() { this.show_renewal(r, cx) },
            }, cx);
        let brl = appearance::get().currency == Currency::Brl && rate.is_some();
        let currency = pills("costs-currency", &["US$".into(), "R$".into()], brl as usize, if rate.is_some() { 2 } else { 1 },
            web("custos_cotacao_indisponivel"),
            |this: &mut Hangar, n, _: &mut Window, cx| {
                let mut next = appearance::get();
                next.currency = if n == 1 { Currency::Brl } else { Currency::Usd };
                this.apply_appearance(next, true, cx);
            }, cx);
        let active = Dim::ALL.iter().filter(|d| !self.costs.filter.get(**d).is_empty()).count() + usize::from(self.costs.filter.sub.is_some());
        let toggle = outline_pill("costs-filters-toggle", Some(IconName::SlidersHorizontal), web("custos_filtrar"), cx).aria_selected(self.costs.filters_open)
            .child(div().px(px(6.)).rounded_full().bg(theme::accent()).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::on_accent())
                .child(active.to_string()))
            .on_click(cx.listener(|this, _, _, cx| { this.costs.filters_open = !this.costs.filters_open; cx.notify(); }));
        let panel = report.as_ref().filter(|_| self.costs.filters_open).map(|r| self.filters_panel(r, window, cx));
        let sources = report.as_ref().filter(|r| !r.by_source.is_empty()).map(|r| self.render_source_tabs(r, cx));
        let cut = report.as_ref().filter(|_| self.costs.filter.active()).map(|r| self.render_cut_line(r, cx));
        div().flex_shrink_0().border_b_1().border_color(theme::border()).flex().justify_center()
            .child(div().w_full().max_w(px(PAGE)).px(px(24.)).py(px(10.)).flex().flex_col().gap(px(8.))
                .child(div().flex().flex_wrap().items_center().gap(px(10.)).child(period).child(currency).children(sources).child(div().flex_1())
                    .child(div().relative().child(toggle).children(panel)))
                .children(cut))
    }

    /// O painel dos filtros, preso ao botão; clicar fora dele fecha.
    fn filters_panel(&self, report: &Report, window: &Window, cx: &mut Context<Self>) -> Div {
        let multi = self.report_machines().len() > 1;
        let view = window.viewport_size();
        let shade = deferred(anchored().position_mode(AnchoredPositionMode::Window).position(point(px(0.), px(0.)))
            .child(div().w(view.width).h(view.height).occlude()
                .on_any_mouse_down(cx.listener(|this, _, _, cx| { this.costs.filters_open = false; cx.stop_propagation(); cx.notify(); }))))
            .with_priority(1);
        let list = div().id("costs-filters-scroll").max_h((view.height - px(140.)).max(px(220.))).overflow_y_scroll().child(self.render_filters(report, multi, cx));
        let body = div().occlude().child(chrome::popover(list.into_any_element(), false));
        let body = if cx.reduce_motion() { body.into_any_element() } else {
            body.with_animation("costs-filters-in", Animation::new(Duration::from_millis(180)).with_easing(crate::motion::ease_out),
                |el, t| el.opacity(t).mt(px(-4. * (1. - t)))).into_any_element()
        };
        div().absolute().right_0().top(relative(1.)).size_0().child(shade)
            .child(deferred(anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(px(8.)).child(div().pt(px(8.)).child(body))).with_priority(2))
    }

    /// "Quem gastou": um cartão com uma aba por recorte.
    pub(super) fn render_who(&mut self, report: &Report, d: &Derived, rate: Option<f64>, multi: bool, cx: &mut Context<Self>) -> Div {
        let shown = Who::shown(multi);
        let who = if shown.contains(&self.costs.who) { self.costs.who } else { Who::Projects };
        let labels: Vec<String> = shown.iter().map(|t| t.label()).collect();
        let picker = tabs("costs-who", &labels, shown.iter().position(|t| *t == who).unwrap_or(0),
            move |this: &mut Hangar, n, _: &mut Window, cx| { this.costs.who = shown[n]; cx.notify(); }, cx);
        let list = match who {
            Who::Projects => self.render_projects(report, rate, cx),
            Who::Sessions => self.render_sessions(report, rate, cx),
            Who::Models => self.render_models(report, d, rate, cx),
            Who::Machines => self.render_rank(report, Dim::Machine, rate, cx),
            Who::Provider => self.render_rank(report, Dim::Provider, rate, cx),
            Who::Source => self.render_rank(report, Dim::Source, rate, cx),
        };
        let list = if cx.reduce_motion() { list.into_any_element() } else {
            list.with_animation(SharedString::from(format!("costs-who-{who:?}")), Animation::new(Duration::from_millis(180))
                .with_easing(crate::motion::ease_out), |el, t| el.opacity(t)).into_any_element()
        };
        panel().child(panel_head(web("custos_quem_titulo"), Some(web("custos_quem_dica"))).flex_none())
            .child(div().mx(px(-20.)).mt(px(8.)).px(px(20.)).flex().border_b_1().border_color(theme::border()).child(picker))
            .child(div().pt(px(6.)).child(list))
    }

    /// A conta da semana pelo id, como o servidor mandou.
    pub(super) fn week_account(&self, identity: &str) -> Option<&Value> {
        let value = self.costs.week.as_ref()?.as_ref().ok()?;
        value["contas"].as_array()?.iter().find(|a| a["id"].as_str() == Some(identity))
    }

    /// O extrato do período: de quem e desde quando, o total contando até o valor, o ritmo, a variação e, na
    /// renovação, quanto do limite foi; à direita os fatos que explicam o número.
    pub(super) fn render_summary(&self, report: &Report, d: &Derived, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let f = &d.focus;
        let dash = d.unknown || d.empty_cut;
        let m2 = |v: f64| if dash { "—".to_owned() } else { money2(v, rate) };
        let renewal = self.costs.renewal.as_ref();
        let account = renewal.and_then(|r| self.week_account(&r.identity));
        let now = chrono::Utc::now().timestamp() as f64;
        let motion = self.costs_motion(cx);
        let head = match &renewal {
            Some(r) => div().flex().items_start().gap(px(12.))
                .child(div().size(px(36.)).flex_shrink_0().rounded_full().flex().items_center().justify_center().bg(track())
                    .border_1().border_color(theme::border_strong()).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent())
                    .child(initials(&r.label)))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().text_size(px(16.)).line_height(px(22.)).truncate().child(r.label.clone()))
                    .child(div().text_size(px(12.5)).text_color(theme::muted()).child(web_with("custos_resumo_desde", &[("quando", week::day_time(r.start))]))))
                .child(Button::new("costs-renewal-close").ghost().small().rounded(px(16.)).icon(IconName::Close).label(web("custos_renovacao_voltar"))
                    .on_click(cx.listener(|this, _, _, cx| this.set_period(Period::Week, cx)))),
            None => panel_title(format!("{} · {}", web("custos_custo_periodo"), self.costs.period.label())),
        };
        let value = || div().flex().items_baseline().gap(px(8.)).text_size(px(56.)).line_height(px(60.));
        let amount = move |v: f64| {
            let (symbol, v) = currency_value(v, rate);
            [div().text_size(px(28.)).text_color(theme::muted()).child(symbol), div().whitespace_nowrap().child(dec(v, 2))]
        };
        let value = if dash { value().text_color(theme::muted()).child("—").into_any_element() }
            else if cx.reduce_motion() { value().children(amount(f.cost)).into_any_element() }
            else {
                let cost = f.cost;
                value().with_animation(SharedString::from(format!("costs-hero-{}", self.costs.shown)),
                    Animation::new(Duration::from_millis(900)).with_easing(crate::motion::ease_out),
                    move |el, t| el.children(amount(cost * t as f64))).into_any_element()
            };
        let days = if self.costs.period.days() > 0. { self.costs.period.days() } else { report.by_day.len().max(1) as f64 };
        let mut facts_line = Vec::new();
        if renewal.is_some() { facts_line.push(web("custos_resumo_estimativa")); }
        facts_line.push(web_with("custos_resumo_por_dia", &[("valor", m2(f.cost / days))]));
        facts_line.extend(self.sessions_text(d.has_combos, f).split(" · ").map(str::to_owned));
        // Na renovação o servidor não manda o período anterior: a variação sai da mesma conta no mesmo ponto da semana passada.
        let delta = match &renewal {
            _ if d.filtering => None,
            // O limite semanal soma todas as máquinas: sem alguma delas, a variação seria de outro total.
            Some(_) if !self.costs.whole => None,
            Some(r) => self.week_cost_change(&r.identity).map(|n| (n, web_with("custos_delta_semana", &[("n", dec(n.abs(), 0))]))),
            None => report.anterior.as_ref().filter(|p| p.cost > 0.).map(|prev| (report.totals.cost - prev.cost) / prev.cost * 100.)
                .map(|n| (n, web_with("custos_delta_vs", &[("n", dec(n.abs(), 0)), ("rot", self.costs.period.label())]))),
        };
        let badge = delta.map(|(delta, text)| {
            let (mark, color, text) = if delta.abs() < 1. { ("", theme::muted(), web("custos_delta_igual")) }
                else if delta > 0. { ("▲ ", theme::danger(), text) } else { ("▼ ", theme::success(), text) };
            div().px(px(8.)).py(px(2.)).rounded_full().bg(color.alpha(0.12)).text_size(px(12.)).text_color(color).whitespace_nowrap().child(format!("{mark}{text}"))
        });
        let meta = div().flex().flex_wrap().items_center().gap_x(px(16.)).gap_y(px(6.)).text_size(px(13.5)).text_color(theme::body_text())
            .children(facts_line.into_iter().enumerate().map(|(i, text)| div().flex().items_center().gap(px(16.))
                .when(i > 0, |el| el.child(div().w(px(1.)).h(px(12.)).bg(theme::border_strong()))).child(text)))
            .children(badge);
        let mut notes = Vec::new();
        if d.unknown { notes.push(web("custos_sem_tarifa_volume")); }
        else if d.free_only { notes.push(web("custos_modelo_gratis_nada")); }
        else if d.empty_cut { notes.push(web("custos_recorte_vazio")); }
        let partial = (!self.costs.partial.is_empty()).then(|| div().pt(px(18.))
            .child(partial_bar("costs-partial-retry", &self.costs.partial, cx.listener(|this, _, _, cx| this.load_costs(true, cx)), cx)));
        let left = div().flex_basis(px(0.)).flex_grow(2.).min_w(px(360.)).px(px(24.)).py(px(22.)).flex().flex_col()
            .child(head).child(div().pt(px(18.)).pb(px(6.)).child(value)).child(meta)
            .children(notes.into_iter().map(|n| hint_text(n).pt(px(8.))))
            .children(account.map(|a| div().pt(px(22.)).child(week::meter(a, now, motion))))
            .children(partial);

        let fact = |label: String, value: String, foot: Option<String>| div().flex().flex_col()
            .child(div().text_size(px(12.)).text_color(theme::muted()).child(label))
            .child(div().text_size(px(20.)).line_height(px(28.)).child(value))
            .children(foot.map(|t| div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(t)));
        let mut facts = Vec::new();
        if d.sub_cost > 0. && f.cost > 0. {
            facts.push(fact(web("custos_resumo_subagente"), pct(d.sub_cost, f.cost),
                Some(web_with("custos_resumo_subagente_pe", &[("sub", money2(d.sub_cost, rate)), ("conversa", money2(f.cost - d.sub_cost, rate))]))));
        }
        if let Some((one, rest)) = account.and_then(|a| week::worth_of(a, now)) {
            facts.push(fact(format!("{} ≈", web("custos_resumo_cota_sobra")), money(rest, rate),
                Some(web_with("custos_resumo_cota_1", &[("valor", money2(one, rate))]))));
        } else if let Some(fc) = (!d.unknown).then(|| self.forecast(report, d)).flatten() {
            let mut foot = web_with("custos_ate_hoje", &[("valor", money2(fc.mtd, rate))]);
            if let Some(last) = fc.last_month { foot = format!("{foot} · {}", web_with("custos_mes_passado_valor", &[("valor", money(last, rate))])); }
            facts.push(fact(web("custos_previsao_mes"), money(fc.projected, rate), Some(foot)).child(self.forecast_chart(&fc, cx)));
        }
        let (chosen, all) = (self.chosen_machines().len(), self.report_machines().len());
        if all > 1 {
            facts.push(fact(web("custos_resumo_maquinas"), web_with("uso_n_de_m", &[("n", chosen.to_string()), ("m", all.to_string())]),
                (!self.costs.partial.is_empty()).then(|| self.costs.partial.text())));
        }
        let right = (!facts.is_empty()).then(|| div().flex_basis(px(0.)).flex_grow(1.).min_w(px(220.)).px(px(24.)).py(px(22.)).flex().flex_col().gap(px(16.))
            // O recorte do cartão é reto: sem o raio aqui, o fundo passaria do canto arredondado.
            .bg(theme::raised().alpha(0.48)).rounded_r(px(11.)).border_l_1().border_color(theme::border()).children(facts));
        panel().p(px(0.)).overflow_hidden().child(div().flex_1().flex().flex_wrap().child(left).children(right))
    }

    /// Os números de tokens e cache em duas colunas coladas às bordas do cartão, cada um com o detalhe no "i".
    pub(super) fn render_tokens(&self, report: &Report, d: &Derived, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let mut rows: Vec<Vec<AnyElement>> = Vec::new();
        for (i, tile) in self.kpi_tiles(report, d, rate).into_iter().enumerate() {
            let cell = div().flex_1().min_w_0().px(px(20.)).py(px(14.)).flex().flex_col().justify_center().border_t_1().border_color(theme::border())
                .when(i % 2 == 1, |el| el.border_l_1())
                .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).text_color(theme::muted())
                    .child(div().min_w_0().truncate().child(tile.label))
                    .when(!tile.tip.is_empty(), |el| el.child(info(SharedString::from(format!("costs-kpi-{i}")), tile.tip))))
                .child(div().pt(px(4.)).pb(px(2.)).text_size(px(20.)).line_height(px(28.)).whitespace_nowrap()
                    .when_some(tile.color, |el, c| el.text_color(c)).child(tile.value))
                .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(tile.foot));
            let cell = enter(div().flex_1().min_w_0().flex().child(cell), self.costs.shown, i, !cx.reduce_motion());
            if i % 2 == 0 { rows.push(vec![cell]); } else if let Some(row) = rows.last_mut() { row.push(cell); }
        }
        panel().p(px(0.)).overflow_hidden()
            .child(div().px(px(20.)).py(px(18.)).child(panel_title(web("custos_tokens_titulo"))))
            .children(rows.into_iter().map(|cells| div().flex_1().flex().children(cells)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn initials_take_the_first_letter_of_two_words() {
        assert_eq!(initials("Felizardo 2"), "F2");
        assert_eq!(initials("trabalho@exemplo"), "TE");
        assert_eq!(initials(""), "");
    }
}
