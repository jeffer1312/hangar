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
const ITEM: f32 = 38.;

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
pub(super) enum Hint { None, Text(String, Hsla), Bar(f32, Hsla) }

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

/// Coluna de cartões; um cartão só estica até a altura da vizinha.
pub(super) fn column(cards: Vec<Div>) -> Div {
    let single = cards.len() == 1;
    div().flex().flex_col().gap(px(16.)).children(cards.into_iter().map(|c| if single { c.flex_1() } else { c }))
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

    pub(super) fn render_costs_rail(&self, active: usize, hints: Vec<Hint>, foot: Option<String>, cx: &mut Context<Self>) -> Div {
        let (from, to) = self.costs.rail.get();
        if to != active { self.costs.rail.set((to, active)); }
        let (from, to) = if to != active { (to, active) } else { (from, to) };
        let bar = div().absolute().left(px(4.)).w(px(3.)).h(px(18.)).rounded_full().bg(theme::accent());
        let top = |i: f32| px(6. + i * ITEM + (ITEM - 18.) / 2.);
        let bar = if cx.reduce_motion() || from == to { bar.top(top(to as f32)).into_any_element() } else {
            bar.with_animation(SharedString::from(format!("costs-rail-{from}-{to}")),
                Animation::new(Duration::from_millis(220)).with_easing(crate::motion::ease_out),
                move |el, t| el.top(top(from as f32 + (to as f32 - from as f32) * t))).into_any_element()
        };
        let items = Section::ALL.iter().zip(hints).enumerate().map(|(i, (s, hint))| {
            let on = i == to;
            let s = *s;
            let right = match hint {
                Hint::None => None,
                Hint::Text(text, color) => Some(div().text_size(px(11.5)).text_color(color).whitespace_nowrap().child(text).into_any_element()),
                Hint::Bar(fill, color) => Some(div().w(px(30.)).h(px(4.)).rounded_full().bg(theme::inset())
                    .child(div().h_full().rounded_full().bg(color).w(relative(fill.clamp(0.02, 1.)))).into_any_element()),
            };
            Button::new(SharedString::from(format!("costs-rail-{i}")))
                .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
                    .foreground(if on { theme::text() } else { theme::muted() }).hover(theme::hover()).active(theme::hover()))
                .when(on, |el| el.bg(theme::accent_dim()))
                .w_full().h(px(ITEM)).px(px(12.)).rounded(px(8.))
                .child(div().w_full().flex().items_center().gap(px(10.))
                    .child(chrome::small_icon(s.icon(), 15., if on { theme::accent() } else { theme::muted() }))
                    .child(div().flex_1().min_w_0().truncate().text_left().text_size(px(13.)).child(s.label()))
                    .children(right))
                .on_click(cx.listener(move |this, _, _, cx| this.scroll_to_section(s, cx)))
        });
        div().w(px(236.)).flex_shrink_0().pl(px(16.)).pt(px(20.)).child(
            div().flex().flex_col().rounded(px(14.)).border_1().border_color(theme::border()).bg(theme::boxed())
                .child(div().relative().p(px(6.)).flex().flex_col().child(bar).children(items))
                .children(foot.map(|f| div().mx(px(12.)).py(px(12.)).border_t_1().border_color(theme::border())
                    .text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(f))))
    }

    /// Período, moeda, CLI e o botão que abre os filtros finos logo abaixo.
    pub(super) fn render_controls(&self, cx: &mut Context<Self>) -> Div {
        let report = self.costs.report.ok().cloned();
        let rate = report.as_ref().and_then(|r| r.usd_brl);
        let mut labels = Period::labels();
        if self.costs.renewal.is_some() { labels.push(Period::Renewal.label()); }
        let count = labels.len();
        let period = segments("costs-period", &labels, self.costs.period.index(), count, false, String::new(),
            |this: &mut Hangar, n, _: &mut Window, cx| match Period::ALL.get(n) {
                Some(p) => this.set_period(*p, cx),
                None => if let Some(r) = this.costs.renewal.clone() { this.show_renewal(r, cx) },
            }, cx);
        let brl = appearance::get().currency == Currency::Brl && rate.is_some();
        let currency = segments("costs-currency", &["US$".into(), "R$".into()], brl as usize, if rate.is_some() { 2 } else { 1 }, false,
            web("custos_cotacao_indisponivel"),
            |this: &mut Hangar, n, _: &mut Window, cx| {
                let mut next = appearance::get();
                next.currency = if n == 1 { Currency::Brl } else { Currency::Usd };
                this.apply_appearance(next, true, cx);
            }, cx);
        let open = self.costs.filters_open;
        let active = Dim::ALL.iter().filter(|d| !self.costs.filter.get(**d).is_empty()).count() + usize::from(self.costs.filter.sub.is_some());
        let toggle = Button::new("costs-filters-toggle").outline().small().selected(open)
            .child(div().flex().items_center().gap(px(6.))
                .child(chrome::small_icon(IconName::SlidersHorizontal, 14., theme::muted())).child(web("custos_filtrar"))
                .when(active > 0, |el| el.child(div().px(px(6.)).rounded_full().bg(theme::accent()).text_size(px(11.)).text_color(theme::boxed())
                    .child(active.to_string()))))
            .on_click(cx.listener(|this, _, _, cx| { this.costs.filters_open = !this.costs.filters_open; cx.notify(); }));
        let sources = report.as_ref().filter(|r| !r.by_source.is_empty()).map(|r| { let d = self.derive(r); self.render_source_tabs(r, &d, cx) });
        let bar = div().flex().flex_wrap().items_center().gap(px(8.)).px(px(20.)).py(px(10.)).border_b_1().border_color(theme::border())
            .child(period).child(currency).children(sources).child(div().flex_1()).child(toggle);
        let panel = report.filter(|_| open).map(|r| {
            let multi = self.report_machines().len() > 1;
            let body = div().px(px(20.)).py(px(12.)).border_b_1().border_color(theme::border()).flex().flex_col().gap(px(10.))
                .child(self.render_filters(&r, multi, cx)).children(self.machine_chips(cx));
            if cx.reduce_motion() { body.into_any_element() } else {
                body.with_animation("costs-filters-in", Animation::new(Duration::from_millis(180)).with_easing(crate::motion::ease_out),
                    |el, t| el.opacity(t)).into_any_element()
            }
        });
        div().flex_shrink_0().flex().flex_col().child(bar).children(panel)
    }

    /// "Quem gastou": uma aba por recorte, cada uma com o painel que já existia.
    pub(super) fn render_who(&mut self, report: &Report, d: &Derived, rate: Option<f64>, multi: bool, cx: &mut Context<Self>) -> Div {
        let tabs = Who::shown(multi);
        let who = if tabs.contains(&self.costs.who) { self.costs.who } else { Who::Projects };
        let labels: Vec<String> = tabs.iter().map(|t| t.label()).collect();
        let picker = segments("costs-who", &labels, tabs.iter().position(|t| *t == who).unwrap_or(0), tabs.len(), false, String::new(),
            move |this: &mut Hangar, n, _: &mut Window, cx| { this.costs.who = tabs[n]; cx.notify(); }, cx);
        let panel = match who {
            Who::Projects => self.render_projects(report, d, rate, cx),
            Who::Sessions => self.render_sessions(report, d, rate, cx),
            Who::Models => self.render_models(report, d, rate, cx),
            Who::Machines => self.render_costs_by_machine(report, rate, cx),
            Who::Provider => self.render_rank(report, d, Dim::Provider, rate, cx),
            Who::Source => self.render_rank(report, d, Dim::Source, rate, cx),
        };
        let panel = if cx.reduce_motion() { panel.flex_1().into_any_element() } else {
            panel.flex_1().with_animation(SharedString::from(format!("costs-who-{who:?}")), Animation::new(Duration::from_millis(180))
                .with_easing(crate::motion::ease_out), |el, t| el.opacity(t)).into_any_element()
        };
        div().flex().flex_col().gap(px(10.))
            .child(div().flex().flex_wrap().items_center().justify_between().gap(px(10.))
                .child(div().flex().items_center().gap(px(8.)).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD)
                    .child(chrome::small_icon(IconName::Users, 16., theme::accent())).child(web("custos_quem_titulo")))
                .child(picker))
            .child(panel)
    }

    /// A conta da semana pelo id, como o servidor mandou.
    pub(super) fn week_account(&self, identity: &str) -> Option<Value> {
        let value = self.costs.week.as_ref()?.as_ref().ok()?;
        value["contas"].as_array()?.iter().find(|a| a["id"].as_str() == Some(identity)).cloned()
    }

    /// O extrato do período: de quem e desde quando, o total contando até o valor, o ritmo, a variação e, na
    /// renovação, quanto do limite foi; à direita os fatos que explicam o número.
    pub(super) fn render_summary(&self, report: &Report, d: &Derived, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let f = &d.focus;
        let dash = d.unknown || d.empty_cut;
        let m2 = |v: f64| if dash { "—".to_owned() } else { money2(v, rate) };
        let renewal = self.costs.renewal.clone().filter(|_| self.costs.period == Period::Renewal);
        let account = renewal.as_ref().and_then(|r| self.week_account(&r.identity));
        let now = chrono::Utc::now().timestamp() as f64;
        let motion = (!cx.reduce_motion()).then_some(self.costs.shown);
        let head = match &renewal {
            Some(r) => div().flex().items_center().gap(px(12.))
                .child(div().size(px(38.)).flex_shrink_0().rounded_full().flex().items_center().justify_center().bg(theme::accent_dim())
                    .border_1().border_color(theme::accent().alpha(0.4)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent())
                    .child(initials(&r.label)))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).truncate().child(r.label.clone()))
                    .child(div().text_size(px(12.5)).text_color(theme::muted()).child(web_with("custos_resumo_desde", &[("quando", week::day_time(r.start))]))))
                .child(Button::new("costs-renewal-close").ghost().small().icon(IconName::Close).label(web("custos_renovacao_voltar"))
                    .on_click(cx.listener(|this, _, _, cx| this.set_period(Period::Week, cx)))),
            None => section_label(IconName::Wallet, format!("{} · {}", web("custos_custo_periodo"), self.costs.period.label())),
        };
        let value = div().text_size(px(40.)).font_weight(FontWeight::BOLD).line_height(px(48.));
        let value = if dash { value.text_color(theme::muted()).child("—").into_any_element() }
            else if cx.reduce_motion() { value.child(money2(f.cost, rate)).into_any_element() }
            else {
                let cost = f.cost;
                value.with_animation(SharedString::from(format!("costs-hero-{}", self.costs.shown)),
                    Animation::new(Duration::from_millis(900)).with_easing(crate::motion::ease_out),
                    move |el, t| el.child(money2(cost * t as f64, rate))).into_any_element()
            };
        let days = if self.costs.period.days() > 0. { self.costs.period.days() } else { report.by_day.len().max(1) as f64 };
        let sep = || div().w(px(1.)).h(px(12.)).bg(theme::border_strong());
        let meta = div().flex().flex_wrap().items_center().gap(px(10.)).text_size(px(12.5)).text_color(theme::muted())
            .when(renewal.is_some(), |el| el.child(web("custos_resumo_estimativa")).child(sep()))
            .child(format!("{}{}", m2(f.cost / days), web("custos_por_dia")))
            .child(sep()).child(self.sessions_text(d.has_combos, f));
        let delta = report.anterior.as_ref().filter(|p| !d.filtering && p.cost > 0.).map(|prev| (report.totals.cost - prev.cost) / prev.cost * 100.);
        let badge = delta.map(|delta| {
            let (icon, color, text) = if delta.abs() < 1. { (None, theme::muted(), web("custos_delta_igual")) } else {
                (Some(if delta > 0. { IconName::TrendingUp } else { IconName::TrendingDown }), if delta > 0. { theme::danger() } else { theme::success() },
                    web_with("custos_delta_vs", &[("n", dec(delta.abs(), 0)), ("rot", self.costs.period.label())]))
            };
            div().flex().items_center().gap(px(5.)).px(px(8.)).py(px(2.)).rounded_full().bg(color.alpha(0.14)).text_size(px(12.5)).text_color(color)
                .children(icon.map(|i| chrome::small_icon(i, 13., color))).child(text)
        });
        let mut notes = Vec::new();
        if d.unknown { notes.push(web("custos_sem_tarifa_volume")); }
        else if d.free_only { notes.push(web("custos_modelo_gratis_nada")); }
        else if d.empty_cut { notes.push(web("custos_recorte_vazio")); }
        let left = div().flex_1().min_w(px(360.)).p(px(20.)).flex().flex_col().gap(px(10.))
            .child(head).child(div().pt(px(6.)).child(value)).child(meta)
            .children(badge.map(|b| div().flex().child(b)))
            .children(notes.into_iter().map(hint_text))
            .child(div().flex_1())
            .children(account.as_ref().map(|a| div().pt(px(6.)).child(week::meter(a, now, motion))))
            .when(!self.costs.partial.is_empty(), |el| el.child(partial_note("costs-partial-retry", &self.costs.partial,
                cx.listener(|this, _, _, cx| this.load_costs(true, cx)))));

        let fact = |label: String, value: String, color: Option<Hsla>, foot: Option<String>| div().flex().flex_col().gap(px(2.))
            .child(div().text_size(px(12.)).text_color(theme::muted()).child(label))
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(color.unwrap_or_else(theme::text)).child(value))
            .children(foot.map(|t| div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(t)));
        let mut facts = Vec::new();
        if d.sub_cost > 0. && f.cost > 0. {
            facts.push(fact(web("custos_resumo_subagente"), pct(d.sub_cost, f.cost), None,
                Some(web_with("custos_resumo_subagente_pe", &[("sub", money2(d.sub_cost, rate)), ("conversa", money2(f.cost - d.sub_cost, rate))]))));
        }
        if let Some((one, rest)) = account.as_ref().and_then(|a| week::worth_of(a, now)) {
            facts.push(fact(web("custos_resumo_cota_sobra"), format!("≈ {}", money(rest, rate)), None,
                Some(web_with("custos_resumo_cota_1", &[("valor", money2(one, rate))]))));
        } else if let Some(fc) = (!d.unknown).then(|| self.forecast(report, d)).flatten() {
            let mut foot = web_with("custos_ate_hoje", &[("valor", money2(fc.mtd, rate))]);
            if let Some(last) = fc.last_month { foot = format!("{foot} · {}", web_with("custos_mes_passado_valor", &[("valor", money(last, rate))])); }
            facts.push(fact(web("custos_previsao_mes"), money(fc.projected, rate), None, Some(foot)).child(self.forecast_chart(&fc, cx)));
        }
        let (chosen, all) = (self.chosen_machines().len(), self.report_machines().len());
        if all > 1 {
            facts.push(fact(web("custos_resumo_maquinas"), web_with("uso_n_de_m", &[("n", chosen.to_string()), ("m", all.to_string())]),
                None, (!self.costs.partial.is_empty()).then(|| self.costs.partial.text())));
        }
        let right = (!facts.is_empty()).then(|| div().w(px(280.)).flex_shrink_0().p(px(20.)).flex().flex_col().gap(px(18.))
            .border_l_1().border_color(theme::border()).children(facts));
        card_plain().p(px(0.)).gap(px(0.)).child(div().flex_1().flex().flex_wrap().child(left).children(right))
    }

    /// Os números de tokens e cache em duas colunas, cada um com o detalhe no balão.
    pub(super) fn render_tokens(&self, report: &Report, d: &Derived, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let (mut grid, mut row) = (div().flex().flex_col(), Vec::new());
        let line = |cells: Vec<AnyElement>| div().flex().border_t_1().border_color(theme::border()).children(cells);
        for (i, (body, tip)) in self.kpi_tiles(report, d, rate).into_iter().enumerate() {
            let cell = body.id(SharedString::from(format!("costs-kpi-{i}"))).when(i % 2 == 1, |el| el.border_l_1().border_color(theme::border()))
                .when(!tip.is_empty(), |el| el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)));
            row.push(enter(div().flex_1().min_w_0().flex().child(cell.flex_1()), self.costs.shown, i, !cx.reduce_motion()));
            if row.len() == 2 { grid = grid.child(line(std::mem::take(&mut row))); }
        }
        if !row.is_empty() { grid = grid.child(line(row)); }
        icon_card(IconName::Zap, web("custos_tokens_titulo"), None).child(grid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_take_the_first_letter_of_two_words() {
        assert_eq!(initials("Felizardo 2"), "F2");
        assert_eq!(initials("trabalho@exemplo"), "TE");
        assert_eq!(initials(""), "");
    }
}
