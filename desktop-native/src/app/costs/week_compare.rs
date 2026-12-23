//! "Esta semana ×": a conta no mesmo ponto da semana contra uma das quatro anteriores ou a média delas, em % do limite,
//! tokens novos ou dinheiro. Responde se o gasto mudou ou se foi o limite que rendeu menos.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Unit { #[default] Pct, Tokens, Money }

/// Uma semana até o mesmo ponto: a % (só com leitura guardada) e o uso somado entre as máquinas.
#[derive(Clone, Debug, Default)]
struct Point { pct: Option<f64>, fresh: f64, cost: f64, sessions: f64, subagents: f64, start: f64, end: f64, curve: Vec<(f64, f64)>,
    /// Quando houve cada reset dado e a % de antes dele; só a semana atual sabe.
    resets: Vec<(f64, f64)> }

impl Point {
    fn of(w: &Value, pct: Option<f64>, curve: Vec<(f64, f64)>) -> Self {
        let u = &w["uso"];
        let f = |k: &str| u[k].as_f64().unwrap_or(0.);
        Point { pct, fresh: f("input") + f("cache_write") + f("output"),
            cost: f("cost_input") + f("cost_output") + f("cost_cache_write") + f("cost_cache_read"),
            sessions: f("sessions"), subagents: f("subagents"),
            start: w["inicio_ts"].as_f64().unwrap_or(0.), end: w["ate_ts"].as_f64().unwrap_or(0.), curve, resets: Vec::new() }
    }
    fn value(&self, unit: Unit) -> Option<f64> {
        match unit { Unit::Pct => self.pct, Unit::Tokens => Some(self.fresh), Unit::Money => Some(self.cost) }
    }
    /// Quanto da % somada foi antes do último reset dado e quanto foi depois.
    fn around_reset(&self) -> Option<(f64, f64)> {
        let before: f64 = self.resets.iter().map(|r| r.1).sum();
        self.pct.filter(|_| !self.resets.is_empty()).map(|p| (before, p - before))
    }
    /// Tokens novos por 1% do limite: o quanto a cota rendeu.
    fn yield_per_pct(&self) -> Option<f64> { self.pct.filter(|p| *p >= 1.).map(|p| self.fresh / p) }
}

pub(super) fn curve(v: &Value) -> Vec<(f64, f64)> {
    v.as_array().into_iter().flatten().filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?))).collect()
}

fn weeks(a: &Value) -> Vec<Point> {
    a["comparar"]["semanas"].as_array().into_iter().flatten().map(|w| Point::of(w, w["pct"].as_f64(), curve(&w["history"]))).collect()
}

/// A soma da % de antes de cada reset dado até `ts`: com ela a % mede o mesmo trecho que o uso da semana.
pub(super) fn before_resets(a: &Value, ts: f64) -> f64 {
    curve(&a["resets"]).iter().filter(|r| r.0 <= ts).map(|r| r.1).sum()
}

fn current(a: &Value, now: f64) -> Point {
    let start = a["inicio_ts"].as_f64().unwrap_or(0.);
    let pct = a["pct"].as_f64().unwrap_or(0.);
    let read = a["lido_ts"].as_f64().filter(|t| *t > 0.).unwrap_or(now);
    let mut points: Vec<(f64, f64)> = curve(&a["history"]).into_iter().filter(|p| p.0 >= start && p.0 < read).collect();
    points.push((read, pct));
    for p in &mut points { p.1 += before_resets(a, p.0); }
    let mut out = Point::of(&json!({"uso": a["comparar"]["atual"], "inicio_ts": start, "ate_ts": now}), points.last().map(|p| p.1), points);
    out.end = now;
    out.resets = curve(&a["resets"]);
    out
}

/// A média das semanas que existem. Com alguma % lida, só das que têm leitura: tokens e % das mesmas semanas, senão o
/// rendimento por 1% dividiria o uso de quatro semanas pela % de uma.
fn average(list: &[Point]) -> Option<Point> {
    if list.len() < 2 { return None; }
    let known: Vec<&Point> = list.iter().filter(|p| p.pct.is_some()).collect();
    let base: Vec<&Point> = if known.is_empty() { list.iter().collect() } else { known };
    let n = base.len() as f64;
    let mean = |f: fn(&Point) -> f64| base.iter().map(|p| f(p)).sum::<f64>() / n;
    Some(Point { pct: base[0].pct.map(|_| mean(|p| p.pct.unwrap_or(0.))),
        fresh: mean(|p| p.fresh), cost: mean(|p| p.cost), sessions: mean(|p| p.sessions), subagents: mean(|p| p.subagents),
        start: list[0].start, end: list[0].end, curve: Vec::new(), resets: Vec::new() })
}

/// A % na reta entre as leituras vizinhas; antes da primeira, a partir do zero da renovação. Mesma regra do servidor
/// (`hangar_quota_history::pct_at`): lacuna de mais de 12 h ou leitura com mais de 2 h é "não se sabe".
fn pct_at(points: &[(f64, f64)], start: f64, ts: f64) -> Option<f64> {
    const GAP: f64 = 12. * 3600.;
    let Some(next) = points.iter().position(|p| p.0 >= ts) else { return points.last().filter(|p| ts - p.0 <= 2. * 3600.).map(|p| p.1) };
    let (t1, p1) = points[next];
    let (t0, p0) = if next == 0 { (start, 0.) } else { points[next - 1] };
    if t1 - t0 > GAP { return None; }
    Some(if t1 > t0 { p0 + (p1 - p0) * (ts - t0) / (t1 - t0) } else { p1 })
}

/// Queda até esta entre duas leituras é oscilação.
const RESET_DROP: f64 = 3.;

/// O relatório de custos agrupa os dias em UTC-3, em qualquer aparelho (`LOCAL_OFFSET_S` em `hangar-costs`).
const REPORT_OFFSET: f64 = -3. * 3600.;

/// Quantos pontos da cota foram em cada dia do relatório (`AAAA-MM-DD`); dia sem leitura perto de uma das pontas fica de
/// fora. Mesma conta de `weekDayPct` em `packages/core`.
pub(super) fn day_shares(a: &Value, now: f64) -> HashMap<String, f64> {
    const DAY: f64 = 86400.;
    /// Leitura mais velha que isto não vale pelo resto do dia.
    const STALE: f64 = 2. * 3600.;
    let Point { start, curve: mut points, .. } = current(a, now);
    points.insert(0, (start, 0.));
    let read = points[points.len() - 1].0;
    let (mut base, mut last) = (0., 0.);
    for p in &mut points {
        // Menos da metade é a cota zerada (reset dado); queda menor é o provedor corrigindo o número, sem gasto novo.
        if last - p.1 > RESET_DROP { base += if p.1 < last / 2. { last } else { last - p.1 }; }
        last = p.1;
        p.1 += base;
    }
    let mut out = HashMap::new();
    let mut from = start;
    while from < read {
        let day = ((from + REPORT_OFFSET) / DAY).floor();
        let midnight = (day + 1.) * DAY - REPORT_OFFSET;
        let to = midnight.min(read);
        if let (Some(a), Some(b)) = (pct_at(&points, start, from), pct_at(&points, start, to)) {
            if midnight.min(now) - to <= STALE {
                let key = chrono::DateTime::from_timestamp((day * DAY) as i64, 0).unwrap_or_default().format("%Y-%m-%d").to_string();
                out.insert(key, (b - a).max(0.));
            }
        }
        from = to;
    }
    out
}

/// A semana comparada dentro de uma frase: "na semana passada", "há 2 semanas".
fn pick_phrase(pick: usize, count: usize) -> String {
    match pick {
        0 => web("custos_semana_frase_passada"),
        n if n < count => web_with("custos_semana_frase_ha", &[("n", (n + 1).to_string())]),
        _ => web_with("custos_semana_frase_media", &[("n", count.to_string())]),
    }
}

fn pick_label(pick: usize, count: usize) -> String {
    match pick {
        0 => web("custos_semana_passada"),
        n if n < count => web_with("custos_semana_ha", &[("n", (n + 1).to_string())]),
        _ => web_with("custos_semana_media", &[("n", count.to_string())]),
    }
}

/// Variação relativa em "+5%", ou nada quando a base é zero.
fn change(now: f64, before: f64) -> Option<f64> { (before > 0.).then(|| (now - before) / before * 100.) }

fn signed(n: f64) -> String { format!("{}{}", if n >= 0.5 { "+" } else if n <= -0.5 { "-" } else { "" }, dec(n.abs(), 0)) }

impl Hangar {
    /// A conta comparada: a da renovação aberta, a escolhida no cartão ou a primeira que o servidor mandou com histórico.
    fn compared_account<'a>(&self, accounts: &'a [Value]) -> Option<&'a Value> {
        let renewal = self.costs.renewal.as_ref().map(|r| r.identity.as_str());
        let chosen = renewal.or(self.costs.wk_account.as_deref());
        chosen.and_then(|id| accounts.iter().find(|a| a["id"].as_str() == Some(id)))
            .or_else(|| accounts.iter().find(|a| a["comparar"].is_object()))
    }

    /// A variação de pontos da % para o menu lateral, contra a semana escolhida.
    pub(super) fn week_compare_hint(&self) -> Option<(String, Hsla)> {
        let value = self.costs.week.as_ref()?.as_ref().ok()?;
        let a = self.compared_account(value["contas"].as_array()?)?;
        let list = weeks(a);
        let other = list.get(self.costs.wk_pick).cloned().or_else(|| average(&list))?;
        let now = chrono::Utc::now().timestamp() as f64;
        let cur = current(a, now);
        let (delta, unit) = match (cur.pct, other.pct) {
            (Some(c), Some(o)) => (c - o, web("custos_semana_pts_curto")),
            _ => (change(cur.fresh, other.fresh)?, "%".to_owned()),
        };
        let color = if delta > 0.5 { theme::danger() } else if delta < -0.5 { theme::success() } else { theme::muted() };
        Some((format!("{}{}", signed(delta), if unit == "%" { unit } else { format!(" {unit}") }), color))
    }

    /// Quanto o gasto da conta mudou contra o mesmo ponto da semana passada, em %.
    pub(super) fn week_cost_change(&self, identity: &str) -> Option<f64> {
        let a = self.week_account(identity)?;
        change(current(a, chrono::Utc::now().timestamp() as f64).cost, weeks(a).first()?.cost)
    }

    pub(super) fn render_week_compare(&self, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let card = || titled(web("custos_semana_titulo"), None);
        let value = match &self.costs.week {
            None => return card().child(hint_text(web("custos_limite_carregando"))),
            Some(Err(error)) => return card().child(empty_state(error.clone())),
            Some(Ok(value)) => value,
        };
        if value.get("aquecendo") == Some(&Value::Bool(true)) { return card().child(hint_text(web("custos_limite_aquecendo"))); }
        let accounts = value["contas"].as_array().map(Vec::as_slice).unwrap_or_default();
        let Some(a) = self.compared_account(accounts) else { return card().child(empty_state(web("custos_limite_vazio"))) };
        let list = weeks(a);
        if list.is_empty() { return card().child(hint_text(web("custos_semana_sem_servidor"))); }
        let now = chrono::Utc::now().timestamp() as f64;
        let cur = current(a, now);
        let count = list.len();
        let pick = self.costs.wk_pick.min(if count >= 2 { count } else { count - 1 });
        let other = list.get(pick).cloned().or_else(|| average(&list)).unwrap_or_default();
        let label = pick_label(pick, count);
        // Sem a % guardada da semana comparada, a linha teria um lado só: abre em tokens, que toda semana tem.
        let unit = self.costs.wk_unit.unwrap_or(if other.pct.is_some() { Unit::Pct } else { Unit::Tokens });
        let reset = a["reset_ts"].as_f64().unwrap_or(cur.start + WEEK);

        let this = cx.entity().downgrade();
        let options: Vec<(usize, String, String)> = (0..count + usize::from(count >= 2)).map(|i| {
            let p = list.get(i).cloned().or_else(|| average(&list)).unwrap_or_default();
            let pct = p.pct.map_or_else(|| web("custos_semana_sem_pct"), |v| format!("{}%", dec(v, 0)));
            (i, pick_label(i, count), format!("{pct} · {} · {}", tok(p.fresh), money(p.cost, rate)))
        }).collect();
        let week_menu = Button::new("costs-wk-pick").custom(ButtonCustomVariant::new(cx).color(theme::accent().alpha(0.1)).foreground(theme::accent_text())
                .hover(theme::accent().alpha(0.18)).active(theme::accent().alpha(0.18))).small().h(px(28.)).px(px(8.)).rounded(px(8.))
            .child(div().flex().items_center().gap(px(4.)).text_size(px(15.)).text_color(theme::accent_text()).child(label.to_lowercase())
                .child(chrome::small_icon(IconName::ChevronDown, 14., theme::accent_text())))
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let mut menu = sidebar::menu_style(menu).min_w(px(380.));
                for (i, name, hint) in options.clone() {
                    let this = this.clone();
                    menu = menu.item(PopupMenuItem::element(move |_, _| div().w_full().flex().items_center().gap(px(16.))
                            .child(div().flex_1().whitespace_nowrap().child(name.clone()))
                            .child(div().flex_shrink_0().whitespace_nowrap().text_color(theme::muted()).child(hint.clone())))
                        .checked(i == pick)
                        .on_click(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            let _ = this.update(cx, |this, cx| { this.costs.wk_pick = i; this.costs.wk_hover = None; cx.notify(); });
                        }));
                }
                menu
            });
        let renewal_open = self.costs.period == Period::Renewal;
        let with_history: Vec<(String, String)> = accounts.iter().filter(|x| x["comparar"].is_object())
            .map(|x| (x["id"].as_str().unwrap_or_default().to_owned(), x["label"].as_str().unwrap_or_default().to_owned())).collect();
        let account_menu = (!renewal_open && with_history.len() > 1).then(|| {
            let this = cx.entity().downgrade();
            let on = a["id"].as_str().unwrap_or_default().to_owned();
            Button::new("costs-wk-account").ghost().small()
                .child(div().flex().items_center().gap(px(6.)).child(a["label"].as_str().unwrap_or_default().to_owned())
                    .child(chrome::small_icon(IconName::ChevronDown, 14., theme::muted())))
                .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                    let mut menu = sidebar::menu_style(menu).min_w(px(240.));
                    for (id, name) in with_history.clone() {
                        let this = this.clone();
                        let checked = id == on;
                        menu = menu.item(PopupMenuItem::new(name).checked(checked).on_click(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            let _ = this.update(cx, |this, cx| { this.costs.wk_account = Some(id.clone()); cx.notify(); });
                        }));
                    }
                    menu
                })
        });
        let symbol = currency_value(1., rate).0;
        let units = pills("costs-wk-unit", &[web("custos_semana_unid_pct"), web("ctx_tokens"), symbol.to_owned()],
            match unit { Unit::Pct => 0, Unit::Tokens => 1, Unit::Money => 2 }, 3, String::new(),
            |this: &mut Hangar, n, _: &mut Window, cx| { this.costs.wk_unit = Some([Unit::Pct, Unit::Tokens, Unit::Money][n]); this.costs.wk_hover = None; cx.notify(); }, cx);
        let elapsed = super::week::span(cur.end - cur.start);
        let sub = if pick < count {
            web_with("custos_semana_mesmo_ponto", &[("tempo", elapsed), ("esta", super::week::day_time(cur.start)),
                ("de", super::week::day_time(other.start)), ("ate", super::week::day_time(other.end))])
        } else { web_with("custos_semana_mesmo_ponto_media", &[("tempo", elapsed), ("n", count.to_string())]) };
        let head = div().flex().flex_wrap().items_start().justify_between().gap(px(12.))
            .child(div().flex_1().min_w(px(320.)).flex().flex_col().gap(px(4.))
                .child(div().flex().flex_wrap().items_center().gap(px(8.))
                    .child(panel_title(web("custos_semana_titulo")))
                    .child(week_menu).children(account_menu))
                .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(sub)))
            .child(units);

        let motion = self.costs_motion(cx);
        let key = format!("{}-{pick}-{}", a["id"].as_str().unwrap_or_default(), unit as u8);
        let chart = match unit {
            Unit::Pct => self.week_line(&cur, &other, &label, reset, motion, &key, cx),
            _ => week_bars(&cur, &list, pick, unit, rate, motion, &key),
        };
        let side = side_panel(&cur, &other, rate, motion);
        let body = div().flex().flex_wrap().gap(px(28.)).items_center()
            .child(div().flex_basis(px(0.)).flex_grow(1.7).min_w(px(420.)).child(chart))
            .child(side.flex_basis(px(0.)).flex_grow(1.).min_w(px(300.)));
        let mut out = panel().gap(px(16.)).child(head).child(body).child(verdict(&cur, &other, &label, &pick_phrase(pick, count)));
        let away = value["comparar_fora"].as_array().map(|l| l.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        if !away.is_empty() { out = out.child(hint_text(web_with("custos_semana_fora", &[("maquinas", away)]))); }
        out
    }

    /// A % ao longo da semana: a atual até agora e a comparada inteira, tracejada, com a leitura da hora sob o mouse.
    #[allow(clippy::too_many_arguments)]
    fn week_line(&self, cur: &Point, other: &Point, label: &str, reset: f64, motion: Option<u64>, key: &str, cx: &mut Context<Self>) -> Div {
        const H: f32 = 240.;
        let start = cur.start;
        let span = (reset - start).max(1.);
        let fx = move |ts: f64, from: f64| ((ts - from) / span).clamp(0., 1.);
        let x_now = fx(cur.end, start);
        let mine: Vec<(f64, f64)> = std::iter::once((0., 0.)).chain(cur.curve.iter().map(|(t, p)| (fx(*t, start), *p))).collect();
        let theirs: Vec<(f64, f64)> = if other.curve.is_empty() { Vec::new() }
            else { std::iter::once((0., 0.)).chain(other.curve.iter().map(|(t, p)| (fx(*t, other.start), *p))).collect() };
        let other_at = pct_at(&other.curve, other.start, other.end).or(other.pct);
        // Com reset dado a semana passa de 100%, e a escala sobe junto; a média não tem curva, só o ponto.
        let top = mine.iter().chain(&theirs).fold(other_at.unwrap_or(0.).max(100.), |top: f64, p| top.max(p.1));
        let bounds = self.costs.wk_chart.clone();
        let plot = move |t: f32| {
            let (mine, theirs, bounds) = (mine.clone(), theirs.clone(), bounds.clone());
            canvas(move |b, _, _| bounds.set(Some(b)), move |b, _, window, _| {
                let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                let at = |x: f64, p: f64| b.origin + point(px(x as f32 * w), px(h - (p.clamp(0., top) / top) as f32 * h));
                if theirs.len() > 1 {
                    let mut area = PathBuilder::fill();
                    area.move_to(at(0., 0.));
                    for (x, p) in &theirs { area.line_to(at(*x, *p)); }
                    area.line_to(at(theirs[theirs.len() - 1].0, 0.));
                    area.close();
                    if let Ok(path) = area.build() { window.paint_path(path, theme::muted().alpha(0.08)); }
                    let mut path = PathBuilder::stroke(px(1.5)).dash_array(&[px(4.), px(4.)]);
                    path.move_to(at(theirs[0].0, theirs[0].1));
                    for (x, p) in theirs.iter().skip(1) { path.line_to(at(*x, *p)); }
                    if let Ok(path) = path.build() { window.paint_path(path, theme::muted()); }
                }
                let reach = x_now * t as f64;
                let shown: Vec<(f64, f64)> = mine.iter().copied().filter(|p| p.0 <= reach + 1e-9).collect();
                if shown.len() > 1 {
                    let last = shown[shown.len() - 1];
                    let mut area = PathBuilder::fill();
                    area.move_to(at(0., 0.));
                    for (x, p) in &shown { area.line_to(at(*x, *p)); }
                    area.line_to(at(last.0, 0.));
                    area.close();
                    if let Ok(path) = area.build() { window.paint_path(path, theme::accent().alpha(0.14)); }
                    let mut line = PathBuilder::stroke(px(2.));
                    line.move_to(at(0., 0.));
                    for (x, p) in shown.iter().skip(1) { line.line_to(at(*x, *p)); }
                    if let Ok(path) = line.build() { window.paint_path(path, theme::accent()); }
                }
            }).size_full()
        };
        let plot = match motion {
            None => div().absolute().inset_0().child(plot(1.)).into_any_element(),
            Some(seq) => div().absolute().inset_0().with_animation(SharedString::from(format!("costs-wk-line-{key}-{seq}")),
                Animation::new(Duration::from_millis(700)).with_easing(crate::motion::ease_out), move |el, t| el.child(plot(t))).into_any_element(),
        };
        let y = |p: f64| H - (p.clamp(0., top) / top) as f32 * H;
        let dot = |x: f64, p: f64, color: Hsla, ink: Hsla, text: String, below: bool| div().absolute().left(relative(x as f32)).top(px(y(p) - 4.))
            .child(div().size(px(8.)).ml(px(-4.)).rounded_full().bg(color).border_1().border_color(theme::boxed()))
            .child(div().absolute().left(px(8.)).top(px(if below { 6. } else { -18. })).text_size(px(12.)).font_weight(FontWeight::MEDIUM)
                .text_color(ink).whitespace_nowrap().child(text));
        let cur_pct = cur.pct.unwrap_or(0.);
        // Perto do topo o rótulo cairia sobre o "agora": desce, se a outra semana deixar espaço.
        let cur_below = cur_pct < other_at.unwrap_or(0.) || (y(cur_pct) < 20. && other_at.is_none_or(|p| y(p) - y(cur_pct) > 18.));
        let wide = self.costs.wk_chart.get().map_or(700., |b| f32::from(b.size.width));
        let marks: Vec<f32> = cur.resets.iter().map(|r| fx(r.0, start) as f32).collect();
        // O rótulo do reset fica à esquerda da linha, longe do "agora"; no começo da semana só cabe à direita.
        const MARK: f32 = 120.;
        let mark = cur.resets.last().map(|r| {
            let x = fx(r.0, start) as f32;
            (x, x * wide < MARK, web_with("custos_reset_em", &[("quando", super::week::day_hour(r.0))]))
        });
        let gap = mark.as_ref().map_or(f32::MAX, |m| (x_now as f32 - m.0) * wide);
        let now_hidden = mark.as_ref().is_some_and(|m| m.1) && gap < MARK + 14.;
        let grid = [0., 25., 50., 75., 100.];
        let hover = self.costs.wk_hover.map(|hx| {
            let ts_mine = start + hx as f64 * span;
            let mine = (ts_mine <= cur.end).then(|| pct_at(&cur.curve, start, ts_mine)).flatten();
            let theirs = pct_at(&other.curve, other.start, other.start + hx as f64 * span);
            let text = [Some(super::week::day_time(ts_mine)),
                mine.map(|p| web_with("custos_semana_hover_esta", &[("pct", dec(p, 0))])),
                theirs.map(|p| format!("{label}: {}%", dec(p, 0)))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            div().absolute().top_0().bottom_0().left(relative(hx)).w(px(1.)).bg(theme::border_strong())
                .child(div().absolute().top(px(-2.)).map(|el| if hx < 0.6 { el.left(px(8.)) } else { el.right(px(8.)) })
                    .px(px(8.)).py(px(4.)).rounded(px(6.)).bg(theme::chrome()).border_1().border_color(theme::border())
                    .text_size(px(12.)).whitespace_nowrap().child(text))
        });
        let area = div().id("costs-wk-chart").relative().flex_1().h(px(H))
            .children(grid.iter().map(|p| div().absolute().left_0().right_0().top(px(y(*p))).h(px(1.)).bg(theme::border())))
            .children((0..7).map(|i| div().absolute().top_0().bottom_0().left(relative(i as f32 / 7.)).border_l_1().border_dashed().border_color(theme::border())))
            .child(div().absolute().top_0().bottom_0().left(relative(x_now as f32)).border_l_1().border_dashed().border_color(theme::border_strong()))
            .when(!now_hidden, |el| el.child(div().absolute().top(px(-18.)).left(relative(x_now as f32)).ml(px(if gap < 18. { 4. } else { -14. }))
                .text_size(px(11.)).text_color(theme::faint()).child(web("custos_semana_agora"))))
            .child(plot)
            .children(marks.into_iter().map(|x| div().absolute().top(px(-4.)).bottom_0().left(relative(x)).w(px(1.)).bg(theme::text().alpha(0.75))))
            .children(mark.map(|(x, right, text)| div().absolute().top(px(-20.)).map(|el| if right { el.left(relative(x)) } else { el.right(relative(1. - x)) })
                .flex().items_center().gap(px(4.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).whitespace_nowrap()
                .child(chrome::small_icon(IconName::RotateCcw, 12., theme::text())).child(text)))
            .children(other_at.map(|p| dot(x_now, p, theme::muted(), theme::muted(), format!("{}%", dec(p, 0)), p <= cur_pct)))
            .child(dot(x_now, cur_pct, theme::accent(), theme::text(), format!("{}%", dec(cur_pct, 0)), cur_below))
            .children(hover)
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let Some(b) = this.costs.wk_chart.get() else { return };
                let x = f32::from(e.position.x - b.origin.x) / f32::from(b.size.width).max(1.);
                let next = b.contains(&e.position).then(|| x.clamp(0., 1.));
                if next != this.costs.wk_hover { this.costs.wk_hover = next; cx.notify(); }
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| if !*over && this.costs.wk_hover.is_some() { this.costs.wk_hover = None; cx.notify(); }));
        let axis = div().relative().w(px(40.)).h(px(H)).flex_shrink_0()
            .children(grid.iter().map(|p| div().absolute().right(px(8.)).top(px(y(*p) - 7.)).text_size(px(10.5)).text_color(theme::faint()).child(format!("{}%", dec(*p, 0)))));
        let days = div().pl(px(40.)).flex().text_size(px(12.)).text_color(theme::faint())
            .children((0..7).map(|i| div().flex_1().min_w_0().flex().justify_center().child(super::week::weekday_short(start + i as f64 * 86400.))));
        let legend = div().flex().flex_wrap().items_center().gap(px(16.)).text_size(px(12.5)).text_color(theme::body_text())
            .child(div().flex().items_center().gap(px(6.)).child(div().w(px(16.)).h(px(2.)).bg(theme::accent())).child(web("custos_semana_esta")))
            .child(div().flex().items_center().gap(px(6.)).child(div().w(px(16.)).border_t_2().border_dashed().border_color(theme::muted())).child(label.to_lowercase()))
            .child(div().flex_1())
            .child(div().text_color(theme::muted()).child(web("custos_semana_passe_mouse")));
        let mut out = div().flex().flex_col().gap(px(8.)).pt(px(18.)).child(div().flex().child(axis).child(area)).child(days).child(legend);
        if other.pct.is_none() {
            out = out.child(note_box(web_with("custos_semana_sem_pct_nota", &[("quando", super::week::day_time(reset))]), theme::muted()));
        }
        out
    }
}

const WEEK: f64 = 7. * 86400.;

/// Tokens ou dinheiro: uma barra por semana no mesmo ponto, a comparada em destaque.
fn week_bars(cur: &Point, list: &[Point], pick: usize, unit: Unit, rate: Option<f64>, motion: Option<u64>, key: &str) -> Div {
    const H: f32 = 180.;
    let fmt = move |v: f64| if unit == Unit::Money { money(v, rate) } else { tok(v) };
    let mut bars: Vec<(String, f64, Hsla)> = list.iter().enumerate().rev().map(|(i, p)| {
        let color = if i == pick { theme::muted() } else { theme::border_strong() };
        (pick_label(i, list.len()), p.value(unit).unwrap_or(0.), color)
    }).collect();
    bars.push((web("custos_semana_esta"), cur.value(unit).unwrap_or(0.), theme::accent()));
    let top = bars.iter().map(|b| b.1).fold(0., f64::max).max(1e-9);
    let avg = average(list).and_then(|p| p.value(unit)).filter(|_| pick >= list.len());
    let draw = move |t: f32| {
        div().relative().h(px(H)).flex().items_end().gap(px(18.)).border_b_1().border_color(theme::border())
            .children(bars.iter().map(|(name, v, color)| div().flex_1().min_w_0().h_full().flex().flex_col().justify_end().items_center().gap(px(6.))
                .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child(fmt(*v)))
                .child(div().w_full().max_w(px(72.)).rounded_t(px(6.)).bg(*color).h(px(((v / top) as f32 * (H - 28.) * t).max(2.))))
                .child(div().absolute().bottom(px(-20.)).text_size(px(11.)).text_color(theme::faint()).whitespace_nowrap().child(name.clone()))))
            .children(avg.map(|a| div().absolute().left_0().right_0().bottom(px((a / top) as f32 * (H - 28.))).h(px(1.)).bg(theme::warning())))
    };
    let chart = match motion {
        None => div().child(draw(1.)).into_any_element(),
        Some(seq) => div().with_animation(SharedString::from(format!("costs-wk-bars-{key}-{seq}")),
            Animation::new(Duration::from_millis(600)).with_easing(crate::motion::ease_out), move |el, t| el.child(draw(t))).into_any_element(),
    };
    div().flex().flex_col().gap(px(28.)).pt(px(8.)).child(chart)
        .child(div().text_size(px(12.)).text_color(theme::faint()).child(web("custos_semana_barras_pe")))
}

/// As quatro medidas: em cada uma a barra desta semana, a da comparada e a variação num selo.
fn side_panel(cur: &Point, other: &Point, rate: Option<f64>, motion: Option<u64>) -> Div {
    // Até 6 de diferença é o vaivém normal de uma semana para outra: o selo fica neutro.
    let badge = |d: f64, text: String| {
        let (bg, ink) = if d > 6. { (theme::danger().alpha(0.1), theme::danger()) } else if d < -6. { (theme::success().alpha(0.1), theme::success()) }
            else { (track(), theme::body_text()) };
        div().flex_shrink_0().px(px(8.)).py(px(2.)).rounded_full().bg(bg).text_size(px(12.)).text_color(ink).child(text)
    };
    let pair = |id: &str, mine: f64, theirs: f64, a: String, b: String| {
        let top = mine.max(theirs).max(1e-9);
        let line = |bar: AnyElement, text: String, ink: Hsla| div().flex().items_center().gap(px(10.))
            .child(div().flex_1().min_w_0().child(bar))
            .child(div().w(px(72.)).flex_shrink_0().flex().justify_end().text_size(px(12.5)).text_color(ink).whitespace_nowrap().child(text));
        let grow = |key: &str, v: f64, now: bool| {
            let share = (v / top) as f32;
            week::animated(div().h(px(8.)).w_full(), format!("costs-wk-{id}-{key}"), motion, 700, move |t| {
                let bar = div().h_full().rounded_full().w(relative(share * t));
                if now { bar.bg(theme::accent()) } else { bar.bg(track()).when(share > 0., |el| el.border_1().border_color(theme::border_strong())) }
            })
        };
        div().flex().flex_col().gap(px(4.)).child(line(grow("now", mine, true), a, theme::text())).child(line(grow("then", theirs, false), b, theme::muted()))
    };
    let row = |name: Div, delta: Option<Div>, body: Div| div().flex().flex_col().gap(px(6.))
        .child(div().min_h(px(24.)).flex().items_center().justify_between().gap(px(8.)).text_size(px(13.)).text_color(theme::body_text()).child(name).children(delta))
        .child(body);
    let name = |key: &str| div().flex().items_center().gap(px(6.)).child(web(key));
    let split = cur.around_reset().map(|(before, after)| {
        let (before, after) = (format!("{}%", dec(before, 0)), format!("{}%", dec(after, 0)));
        let text = web_with("custos_reset_soma", &[("antes", before.clone()), ("depois", after.clone())]);
        let strong = HighlightStyle { color: Some(theme::text()), ..Default::default() };
        let first = text.find(&before).map(|at| at..at + before.len());
        let last = text.rfind(&after).map(|at| at..at + after.len()).filter(|r| first.as_ref().is_none_or(|f| f.end <= r.start));
        let marks: Vec<_> = first.into_iter().chain(last).map(|r| (r, strong)).collect();
        div().min_w_0().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(StyledText::new(text).with_highlights(marks))
    });
    let beside = |delta: Option<Div>| (split.is_some() || delta.is_some())
        .then(|| div().flex_1().min_w_0().flex().flex_wrap().items_center().justify_end().gap_x(px(8.)).gap_y(px(2.)).children(split).children(delta));
    let pct_row = match (cur.pct, other.pct) {
        (Some(c), Some(o)) => row(name("custos_semana_unid_pct"), beside(Some(badge(c - o, format!("{} {}", signed(c - o), web("custos_semana_pts"))))),
            pair("pct", c, o, format!("{}%", dec(c, 0)), format!("{}%", dec(o, 0)))),
        (Some(c), None) => row(name("custos_semana_unid_pct"), beside(None), pair("pct", c, 0., format!("{}%", dec(c, 0)), web("custos_semana_sem_pct"))),
        _ => row(name("custos_semana_unid_pct"), None, hint_text(web("custos_semana_sem_pct"))),
    };
    let moved = |a: f64, b: f64| change(a, b).map(|d| badge(d, format!("{}%", signed(d))));
    div().flex().flex_col().gap(px(16.)).child(pct_row)
        .child(row(name("custos_semana_tokens_novos").child(info("costs-wk-tokens-info", web("custos_semana_tokens_dica"))), moved(cur.fresh, other.fresh),
            pair("tokens", cur.fresh, other.fresh, tok(cur.fresh), tok(other.fresh))))
        .child(row(name("custos_semana_estimativa"), moved(cur.cost, other.cost), pair("cost", cur.cost, other.cost, money(cur.cost, rate), money(other.cost, rate))))
        .child(row(name("custos_semana_sessoes"), Some(badge(0., format!("{} · {}", signed(cur.sessions - other.sessions), signed(cur.subagents - other.subagents)))),
            div().flex().gap(px(16.)).text_size(px(13.))
                .child(format!("{} · {}", dec(cur.sessions, 0), dec(cur.subagents, 0)))
                .child(div().text_color(theme::muted()).child(format!("{} · {}", dec(other.sessions, 0), dec(other.subagents, 0))))))
}

/// Quanto cada 1% rendeu nas duas semanas e, em uma frase, se mudou o uso ou o limite.
fn verdict(cur: &Point, other: &Point, label: &str, phrase: &str) -> Div {
    let variacao = change(cur.fresh, other.fresh).map_or_else(|| "—".to_owned(), |t| format!("{}%", signed(t)));
    let (left, sentence, strong) = match (cur.yield_per_pct(), other.yield_per_pct()) {
        (Some(mine), Some(theirs)) => {
            let ratio = (mine / theirs - 1.) * 100.;
            let diff = web_with(if ratio < 0. { "custos_semana_rendeu_menos" } else { "custos_semana_rendeu_mais" }, &[("n", dec(ratio.abs(), 0))]);
            let left = div().flex().flex_col().flex_shrink_0()
                .child(div().text_size(px(12.)).text_color(theme::muted()).child(web("custos_semana_rendeu_titulo")))
                .child(div().flex().items_baseline().gap(px(6.)).py(px(2.)).child(div().text_size(px(24.)).line_height(px(34.)).child(tok(mine)))
                    .child(div().text_size(px(14.)).text_color(theme::muted()).child(web("ctx_tokens"))))
                .child(div().flex().gap(px(4.)).text_size(px(12.)).text_color(theme::muted()).child(format!("{}: {} ·", label.to_lowercase(), tok(theirs)))
                    .child(div().text_color(if ratio < -5. { theme::danger() } else if ratio > 5. { theme::success() } else { theme::muted() }).child(diff)));
            let key = if ratio < -10. { "custos_semana_veredito_menos" } else if ratio > 10. { "custos_semana_veredito_mais" } else { "custos_semana_veredito_igual" };
            let text = web_with(key, &[("rotulo", phrase.to_owned()), ("n", dec(ratio.abs(), 0)), ("variacao", variacao.clone())]);
            // A conclusão vem antes dos dois-pontos.
            let strong = text.find(':').map(|at| 0..at);
            (Some(left), text, strong)
        }
        _ => (None, web_with("custos_semana_veredito_sem_pct", &[("rotulo", phrase.to_owned()), ("variacao", variacao)]), None),
    };
    let bold = HighlightStyle { color: Some(theme::text()), font_weight: Some(FontWeight::MEDIUM), ..Default::default() };
    div().flex().flex_wrap().items_center().gap(px(28.)).px(px(18.)).py(px(16.)).rounded(px(8.)).bg(theme::accent().alpha(0.08))
        .border_1().border_color(theme::accent().alpha(0.2))
        .children(left)
        .child(div().flex_1().min_w(px(260.)).text_size(px(14.)).line_height(px(22.)).text_color(theme::body_text()).whitespace_normal()
            .child(StyledText::new(sentence).with_highlights(strong.map(|r| (r, bold)))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_yield_compares_tokens_per_percent_and_the_average_skips_weeks_without_pct() {
        let week = |pct: Option<f64>, fresh: f64| Point { pct, fresh, ..Default::default() };
        assert_eq!(week(Some(40.), 80.).yield_per_pct(), Some(2.));
        assert_eq!(week(Some(0.5), 80.).yield_per_pct(), None, "menos de 1% não diz quanto rende");
        let avg = average(&[week(Some(30.), 60.), week(None, 100.)]).unwrap();
        assert_eq!((avg.pct, avg.fresh), (Some(30.), 60.), "tokens e % das mesmas semanas");
        let blind = average(&[week(None, 60.), week(None, 100.)]).unwrap();
        assert_eq!((blind.pct, blind.fresh), (None, 80.));
        assert!(average(&[week(Some(30.), 60.)]).is_none(), "média de uma semana só é ela mesma");
    }

    #[test]
    fn the_pct_between_readings_starts_from_zero_at_renewal() {
        let points = [(100., 10.), (200., 30.)];
        assert_eq!(pct_at(&points, 0., 50.), Some(5.));
        assert_eq!(pct_at(&points, 0., 150.), Some(20.));
        assert_eq!(pct_at(&points, 0., 250.), Some(30.), "logo depois da última leitura vale ela");
        assert_eq!(pct_at(&points, 0., 200. + 3. * 3600.), None);
    }

    #[test]
    fn a_given_reset_adds_up_in_the_week_and_not_twice_in_the_day() {
        const H: f64 = 3600.;
        let a = json!({"inicio_ts": 3. * H, "lido_ts": 9. * H, "pct": 20., "history": [[4. * H, 60.], [6. * H, 99.], [7. * H, 0.]], "resets": [[7. * H, 99., 0.]]});
        let cur = current(&a, 9. * H);
        assert_eq!(cur.pct, Some(119.));
        assert_eq!(cur.around_reset(), Some((99., 20.)));
        assert_eq!(current(&json!({"inicio_ts": 0., "lido_ts": H, "pct": 20.}), H).around_reset(), None);
        assert_eq!(cur.curve, vec![(4. * H, 60.), (6. * H, 99.), (7. * H, 99.), (9. * H, 119.)]);
        assert_eq!(day_shares(&a, 9. * H)["1970-01-01"], 119.);
    }

    #[test]
    fn the_daily_share_splits_at_the_report_midnight_and_survives_a_given_reset() {
        // Dia e hora em UTC-3, o fuso em que o relatório separa os dias.
        let at = |day: u32, hour: u32| chrono::NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, 0, 0).unwrap().and_utc().timestamp() as f64 + 3. * 3600.;
        let shares_at = |now: f64, read: f64, pct: f64, history: Value| day_shares(&json!({"inicio_ts": at(20, 6), "lido_ts": read, "pct": pct, "history": history}), now);
        let shares = |read: f64, pct: f64, history: Value| shares_at(read, read, pct, history);
        let days = shares(at(22, 6), 58., json!([[at(20, 14), 20.], [at(21, 0), 30.], [at(21, 12), 40.], [at(22, 0), 50.]]));
        assert_eq!((days["2026-12-20"], days["2026-12-21"], days["2026-12-22"]), (30., 20., 8.));
        let reset = shares(at(21, 9), 5., json!([[at(20, 14), 60.], [at(21, 0), 90.], [at(21, 6), 100.], [at(21, 7), 0.]]));
        assert_eq!(reset["2026-12-21"], 15., "os 10 até travar mais os 5 de depois do reset");
        let off = shares(at(22, 6), 50., json!([[at(20, 14), 20.], [at(21, 0), 30.]]));
        assert_eq!(off.keys().collect::<Vec<_>>(), ["2026-12-20"], "máquina desligada: não se sabe quanto foi em cada dia");
        let fixed = shares(at(20, 18), 52., json!([[at(20, 10), 60.], [at(20, 14), 50.]]));
        assert_eq!(fixed["2026-12-20"], 62., "o provedor baixou o número sem zerar a cota: só os 2 de depois são gasto");
        let late = shares(at(20, 23), 30., json!([[at(20, 19), 12.]]));
        assert_eq!(late["2026-12-20"], 30., "na renovação a cota é zero, mesmo com a primeira leitura longe");
        let stale = shares_at(at(21, 20), at(21, 9), 40., json!([[at(20, 14), 20.], [at(21, 0), 30.]]));
        assert_eq!(stale.keys().collect::<Vec<_>>(), ["2026-12-20"], "leitura parada de manhã não fala pelo dia todo");
    }
}
