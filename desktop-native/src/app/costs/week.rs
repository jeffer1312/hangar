//! O limite semanal da página Custos, por conta: quanto da cota foi, quando acaba no ritmo atual, para onde foi o uso
//! (os quatro tipos de token em preço de API) e quanto vale cada 1% dela. A miniatura da novidade desenha as mesmas peças.
use super::*;
use super::settings::Disclosure;
use std::rc::Rc;

/// Abre e fecha um detalhe recolhível de uma conta: recebe a chave do detalhe e o estado pedido.
pub(crate) type WeekToggle = Rc<dyn Fn(String, bool, &mut App)>;

impl Hangar {
    pub(super) fn render_week(&self, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let state = |content: Div| popup::anchor(icon_card(IconName::Gauge, web("custos_limite_titulo"), None), crate::tour::anchors::COSTS_WEEK)
            .child(content);
        let value = match &self.costs.week {
            None => return state(hint_text(web("custos_limite_carregando"))),
            Some(Err(error)) => return state(error_state(error.clone(), cx.listener(|this, _, _, cx| this.load_week(cx)))),
            Some(Ok(value)) => value,
        };
        if value.get("aquecendo") == Some(&Value::Bool(true)) {
            return state(div().flex().flex_col().items_start().gap(px(10.)).child(hint_text(web("custos_limite_aquecendo")))
                .child(Button::new("costs-week-retry").outline().small().label(web("config_server_tentar_de_novo"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_week(cx)))));
        }
        let accounts = value["contas"].as_array().map(Vec::as_slice).unwrap_or_default();
        if accounts.is_empty() { return state(empty_state(web("custos_limite_vazio"))); }
        let (mut summed, mut left) = (0, Vec::new());
        for m in value["maquinas"].as_array().into_iter().flatten() {
            let name = if m["local"].as_bool() == Some(true) { web("custos_limite_esta") } else { m["id"].as_str().unwrap_or_default().to_owned() };
            match m["estado"].as_str().unwrap_or_default() {
                "ok" => summed += 1,
                state => left.push(format!("{name} ({})", web(&format!("custos_limite_estado_{state}")))),
            }
        }
        let this = cx.entity().downgrade();
        let toggle: WeekToggle = Rc::new(move |key, open, cx| { let _ = this.update(cx, |this, cx| {
            if open { this.costs.week_open.insert(key); } else { this.costs.week_open.remove(&key); }
            cx.notify();
        }); });
        let motion = (!cx.reduce_motion()).then_some(self.costs.shown);
        let now = chrono::Utc::now().timestamp() as f64;
        let list = div().flex().flex_col().gap(px(16.))
            .children(accounts.iter().enumerate().map(|(i, a)| {
                let renewal = renewal_of(a, now);
                let since = renewal_button(i).on_click(cx.listener(move |this, _, _, cx| this.show_renewal(renewal.clone(), cx)));
                let since = if i == 0 { popup::anchor(div().child(since), crate::tour::anchors::COSTS_WEEK_RENEWAL).into_any_element() }
                    else { since.into_any_element() };
                week_account(a, now, rate, summed, &self.costs.week_open, toggle.clone(), motion, since)
            }))
            .when(!left.is_empty(), |el| el.child(hint_text(web_with("custos_limite_fora", &[("maquinas", left.join(", "))]))));
        popup::anchor(list, crate::tour::anchors::COSTS_WEEK)
    }
}

/// A % por dia desde a renovação e o que ela prevê.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pace {
    per_day: f64,
    /// Quando chega a 100%, se for antes de renovar.
    full: Option<f64>,
    /// A % prevista na renovação, quando não acaba antes.
    at_reset: f64,
}

/// Sem ritmo com a % zerada ou com menos de 1 h de semana: a divisão daria qualquer coisa. A previsão parte da leitura,
/// não de agora: a % é a daquele instante, e uma leitura velha deslocaria a data.
fn pace(pct: f64, start: f64, read: f64, now: f64, reset: f64) -> Option<Pace> {
    if pct <= 0. || read - start < 3600. { return None; }
    let per_day = pct / ((read - start) / 86400.);
    // Leitura velha com ritmo alto daria uma data já passada: o mais cedo é agora.
    let full = (read + (100. - pct).max(0.) / per_day * 86400.).max(now);
    Some(Pace { per_day, full: (full < reset).then_some(full), at_reset: (pct + per_day * (reset - read).max(0.) / 86400.).round() })
}

pub(crate) fn renewal_button(i: usize) -> Button {
    Button::new(SharedString::from(format!("costs-week-renewal-{i}"))).outline().small().icon(IconName::Search).label(web("custos_limite_ver_desde"))
}

pub(super) fn renewal_of(a: &Value, now: f64) -> Renewal {
    Renewal { identity: a["id"].as_str().unwrap_or_default().to_owned(), label: account_name(a), start: Week::of(a, now).start }
}

/// Uma conta já lida do JSON.
struct Week {
    key: String,
    pct: f64,
    start: f64,
    reset: f64,
    read: f64,
    now: f64,
    history: Vec<(f64, f64)>,
    pace: Option<Pace>,
    color: Hsla,
}

impl Week {
    fn of(a: &Value, now: f64) -> Self {
        let f = |v: &Value| v.as_f64().unwrap_or(0.);
        let (pct, start, reset) = (f(&a["pct"]), f(&a["inicio_ts"]), f(&a["reset_ts"]));
        let read = Some(f(&a["lido_ts"])).filter(|t| *t > 0.).unwrap_or(now);
        let key = a["id"].as_str().unwrap_or_default().to_owned();
        let history = a["history"].as_array().into_iter().flatten()
            .filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?))).collect();
        let color = if pct >= 80. { theme::danger() } else if pct >= 50. { theme::warning() } else { theme::success() };
        Week { key, pct, start, reset, read, now, history, pace: pace(pct, start, read, now, reset), color }
    }
}

// ── Números e datas ─────────────────────────────────────────────────────────

/// "430", "30 mil", "1,8 milhão", "123,7 milhões", "3,1 bilhões"; `true` quando é milhão ou bilhão (pede "de tokens").
fn count(n: f64) -> (String, bool) {
    let one = |v: f64| {
        let text = dec(v, 1);
        text.strip_suffix(if tr("decimal") == "," { ",0" } else { ".0" }).map(str::to_owned).unwrap_or(text)
    };
    // Os cortes olham o valor já arredondado, como o `tok`: 999.960 é "1 milhão", não "1.000 mil".
    let big = |v: f64, one_key: &str, many_key: &str| (web_with(if (v * 10.).round() < 20. { one_key } else { many_key }, &[("n", one(v))]), true);
    if n >= 999.95e6 { big(n / 1e9, "custos_limite_num_bilhao", "custos_limite_num_bilhoes") }
    else if n >= 999.5e3 { big(n / 1e6, "custos_limite_num_milhao", "custos_limite_num_milhoes") }
    else if n >= 999.5 { (web_with("custos_limite_num_mil", &[("n", dec(n / 1e3, 0))]), false) }
    else { (dec(n, 0), false) }
}

fn tokens(n: f64) -> String {
    let (text, big) = count(n);
    web_with(if big { "custos_limite_tokens_de" } else { "custos_limite_tokens" }, &[("n", text)])
}

/// Sem centavos a partir de 100: o valor grande é para dar a ordem de grandeza, não a conta exata.
fn cash(usd: f64, rate: Option<f64>) -> String {
    let (symbol, value) = currency_value(usd, rate);
    if value.abs() >= 100. { format!("{symbol} {}", dec(value, 0)) } else { money2(usd, rate) }
}

fn percent(n: f64) -> String { format!("{}%", dec(n, 0)) }

/// "3 d e 21 h", "5 h": o que falta, sem minutos.
fn span(secs: f64) -> String {
    let hours = (secs.max(0.) / 3600.).round() as i64;
    if hours >= 24 { web_with("custos_limite_dias_horas", &[("d", (hours / 24).to_string()), ("h", (hours % 24).to_string())]) }
    else { web_with("custos_limite_horas", &[("h", hours.max(1).to_string())]) }
}

/// Quanto dura 1% da cota: minutos abaixo de 1 h.
fn duration(hours: f64) -> String {
    if hours < 1. { web_with("custos_limite_minutos", &[("m", ((hours * 60.).round() as i64).max(1).to_string())]) } else { span(hours * 3600.) }
}

fn local(ts: f64) -> chrono::DateTime<chrono::Local> {
    chrono::DateTime::from_timestamp(ts as i64, 0).unwrap_or_default().with_timezone(&chrono::Local)
}

fn weekday(at: &chrono::DateTime<chrono::Local>) -> String {
    use chrono::Datelike;
    tr("status_weekdays").split(',').nth(at.weekday().num_days_from_sunday() as usize).unwrap_or_default().trim().to_owned()
}

/// Dia da semana curto e dd/mm.
fn day(ts: f64) -> String { let at = local(ts); format!("{} {}", weekday(&at), at.format("%d/%m")) }

/// Dia da semana, dd/mm e hora.
pub(super) fn day_time(ts: f64) -> String { web_with("custos_limite_dia_hora", &[("dia", day(ts)), ("hora", local(ts).format("%H:%M").to_string())]) }

/// Hoje e amanhã pelo nome. A hora já vem decidida por quem chama: cheia sai sem minutos, fora dela com os minutos.
fn when(ts: f64, now: f64) -> String {
    let (at, today) = (local(ts), local(now).date_naive());
    let day_label = match (at.date_naive() - today).num_days() { 0 => web("custos_limite_hoje"), 1 => web("custos_limite_amanha"), _ => day(ts) };
    let whole = ts % 3600. == 0.;
    let hour = match (crate::i18n::english(), whole) {
        (true, true) => at.format("%-I %p"),
        (true, false) => at.format("%-I:%M %p"),
        (false, true) => at.format("%-Hh"),
        (false, false) => at.format("%H:%M"),
    }.to_string();
    web_with("custos_limite_quando", &[("dia", day_label), ("hora", hour)])
}

// ── Peças ───────────────────────────────────────────────────────────────────

/// O que anima uma vez por leitura (`Some` com a marca dela) ou fica parado (movimento reduzido, miniatura parada).
fn animated(base: Div, id: String, motion: Option<u64>, ms: u64, draw: impl Fn(f32) -> Div + 'static) -> AnyElement {
    match motion {
        None => base.child(draw(1.)).into_any_element(),
        Some(seq) => base.with_animation(SharedString::from(format!("{id}-{seq}")),
            Animation::new(Duration::from_millis(ms)).with_easing(crate::motion::ease_out), move |el, t| el.child(draw(t))).into_any_element(),
    }
}

fn tile() -> Div { div().flex_1().min_w(px(210.)).p(px(14.)).rounded(px(12.)).bg(theme::inset()).flex().items_center().gap(px(14.)) }

fn tile_text(label: String, big: String, foot: Option<String>, big_color: Option<Hsla>) -> Div {
    div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
        .child(div().text_size(px(12.5)).text_color(theme::muted()).child(label))
        .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).when_some(big_color, |el, c| el.text_color(c)).child(big))
        .children(foot.map(|f| div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(f)))
}

fn icon_box(icon: IconName, color: Hsla) -> Div {
    div().size(px(38.)).flex_shrink_0().rounded(px(11.)).flex().items_center().justify_center().bg(color.alpha(0.16))
        .child(chrome::small_icon(icon, 18., color))
}

/// Uma conta: o resumo da semana, para onde foi o uso e quanto vale a cota.
#[allow(clippy::too_many_arguments)]
fn week_account(a: &Value, now: f64, rate: Option<f64>, machines: usize, open: &HashSet<String>, toggle: WeekToggle,
    motion: Option<u64>, since: AnyElement) -> Div {
    let w = Week::of(a, now);
    div().flex().flex_col().gap(px(16.))
        .child(overview(&w, a, machines, motion).child(div().flex().child(since)))
        .child(breakdown(&w, &a["uso"], rate))
        .children(worth(&w, &a["uso"], rate, Some((open, toggle))))
}

/// A miniatura da novidade do gasto desde a renovação: só o resumo da conta.
pub(crate) fn week_overview(a: &Value, now: f64, motion: Option<u64>) -> Div { overview(&Week::of(a, now), a, 2, motion) }

/// A miniatura da novidade: o resumo e quanto vale a cota.
pub(crate) fn week_news(a: &Value, now: f64, rate: Option<f64>, motion: Option<u64>) -> Div {
    let w = Week::of(a, now);
    div().flex().flex_col().gap(px(12.)).child(overview(&w, a, 2, motion)).children(worth(&w, &a["uso"], rate, None))
}

/// O nome da conta no cartão; sem rótulo, o do provedor.
fn account_name(a: &Value) -> String {
    let label = a["label"].as_str().unwrap_or_default();
    if label.is_empty() { source_name(a["provedor"].as_str().unwrap_or_default()) } else { label.to_owned() }
}

fn overview(w: &Week, a: &Value, machines: usize, motion: Option<u64>) -> Div {
    let source = source_name(a["provedor"].as_str().unwrap_or_default());
    let name = account_name(a);
    let summed = if machines <= 1 { web("custos_limite_maquina_uma") } else { web_with("custos_limite_maquinas", &[("n", machines.to_string())]) };
    let head = div().flex().flex_wrap().items_center().justify_between().gap(px(10.))
        .child(div().flex().items_center().gap(px(8.)).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD)
            .child(chrome::small_icon(IconName::Gauge, 16., theme::accent())).child(web_with("custos_limite_conta", &[("conta", name)])))
        .child(div().px(px(9.)).py(px(3.)).rounded_full().bg(theme::inset()).text_size(px(12.)).text_color(theme::muted())
            .child(format!("{source} · {summed}")));

    let (pct, color, key) = (w.pct, w.color, w.key.clone());
    let ring = animated(div(), format!("week-ring-{key}"), motion, 1100, move |t| div().relative().size(px(88.)).flex_shrink_0()
        .child(ProgressCircle::new(SharedString::from(format!("week-ring-{key}"))).color(color).value(pct.min(100.) as f32 * t).size(px(88.)))
        .child(div().absolute().inset_0().flex().flex_col().items_center().justify_center()
            .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).child(percent(pct * t as f64)))
            .child(div().text_size(px(11.)).text_color(theme::muted()).child(web("custos_limite_usado")))));
    let free = tile().min_w(px(250.)).child(ring)
        .child(tile_text(web("custos_limite_livre"), percent((100. - pct).max(0.)), Some(web("custos_limite_livre_pe")), None));
    let ahead = match w.pace {
        _ if w.pct >= 100. => tile().bg(theme::danger().alpha(0.10)).border_1().border_color(theme::danger().alpha(0.35))
            .child(icon_box(IconName::Hourglass, theme::danger()))
            .child(tile_text(web("custos_limite_acabou_titulo"), web("custos_limite_acabou"), Some(web("custos_limite_acabou_pe")), Some(theme::danger()))),
        None => tile().child(icon_box(IconName::Hourglass, theme::muted()))
            .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(web("custos_limite_ritmo_cedo"))),
        Some(Pace { per_day, full: Some(full), .. }) => {
            // Dia e hora saem do mesmo instante; o arredondamento à hora cheia nunca passa da renovação.
            let rounded = (full / 3600.).round() * 3600.;
            let full = if rounded >= w.reset { full } else { rounded };
            tile().bg(theme::danger().alpha(0.10)).border_1().border_color(theme::danger().alpha(0.35))
            .child(icon_box(IconName::Hourglass, theme::danger()))
            .child(tile_text(web("custos_limite_acaba"), when(full, w.now),
                Some(web_with("custos_limite_acaba_pe", &[("dia", day(full)), ("pct", dec(per_day, 0))])), Some(theme::danger())))
        }
        Some(Pace { per_day, at_reset, .. }) => tile().child(icon_box(IconName::Hourglass, theme::accent()))
            .child(tile_text(web("custos_limite_chega"), percent(at_reset),
                Some(web_with("custos_limite_chega_pe", &[("pct", dec(per_day, 0))])), None)),
    };
    let renew = tile().child(icon_box(IconName::RefreshCw, theme::success()))
        .child(tile_text(web("custos_limite_renova"), web_with("custos_limite_em", &[("tempo", span(w.reset - w.now))]), Some(day_time(w.reset)), None));
    card_plain().gap(px(14.)).child(head)
        .child(div().flex().flex_wrap().gap(px(12.)).child(free).child(ahead).child(renew))
        .child(chart(w, motion))
}

/// A semana em linha: o uso lido até agora, a projeção no ritmo atual e, se acabar antes, o trecho sem cota.
fn chart(w: &Week, motion: Option<u64>) -> Div {
    const H: f32 = 120.;
    const TOP: f32 = 10.;
    let (start, reset, read, pct, color) = (w.start, w.reset.max(w.start + 1.), w.read, w.pct, w.color);
    let fx = move |ts: f64| ((ts - start) / (reset - start)).clamp(0., 1.) as f32;
    let fy = move |p: f64, h: f32| h - (p.clamp(0., 100.) / 100.) as f32 * (h - TOP);
    // O servidor manda o histórico em ordem.
    let mut series: Vec<(f64, f64)> = w.history.iter().copied().filter(|p| p.0 >= start && p.0 < read).collect();
    // Sem leituras ao longo da semana, a reta da renovação até agora: a curva real chega com o histórico.
    let few = w.history.len() < 2;
    if few { series.clear(); }
    // Na renovação a cota está zerada: a curva sempre parte do 0.
    if series.first().is_none_or(|p| p.0 > start) { series.insert(0, (start, 0.)); }
    series.push((read, pct));
    let band = w.pace.and_then(|p| p.full);
    let end = w.pace.map(|p| p.full.map_or((reset, p.at_reset), |t| (t, 100.)));
    let plot = move |t: f32| {
        let series = series.clone();
        canvas(|_, _, _| {}, move |bounds, _, window, _| {
            let (width, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let at = |ts: f64, p: f64| bounds.origin + point(px(fx(ts) * width), px(fy(p, h)));
            if let Some(full) = band {
                let x = fx(full) * width;
                window.paint_quad(fill(Bounds::new(bounds.origin + point(px(x), px(0.)), size(px(width - x), px(h))), theme::danger().alpha(0.08)));
            }
            let mut top = PathBuilder::stroke(px(1.)).dash_array(&[px(4.), px(5.)]);
            top.move_to(at(start, 100.));
            top.line_to(at(reset, 100.));
            if let Ok(path) = top.build() { window.paint_path(path, theme::border_strong()); }
            let shown: Vec<(f64, f64)> = series.iter().map(|(ts, p)| (*ts, p * t as f64)).collect();
            let (first, last) = (shown[0], shown[shown.len() - 1]);
            let mut area = PathBuilder::fill();
            area.move_to(at(first.0, 0.));
            for (ts, p) in &shown { area.line_to(at(*ts, *p)); }
            area.line_to(at(last.0, 0.));
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(path, linear_gradient(180., linear_color_stop(color.alpha(0.32), 0.), linear_color_stop(color.alpha(0.), 1.)));
            }
            let mut line = PathBuilder::stroke(px(2.5));
            line.move_to(at(first.0, first.1));
            for (ts, p) in shown.iter().skip(1) { line.line_to(at(*ts, *p)); }
            if let Ok(path) = line.build() { window.paint_path(path, color); }
            if t >= 1. {
                if let Some((ts, p)) = end {
                    let mut dashed = PathBuilder::stroke(px(2.5)).dash_array(&[px(6.), px(5.)]);
                    dashed.move_to(at(read, pct));
                    dashed.line_to(at(ts, p));
                    if let Ok(path) = dashed.build() { window.paint_path(path, color.alpha(0.8)); }
                }
                if let Some(full) = band { window.paint_quad(fill(Bounds::centered_at(at(full, 100.), size(px(10.), px(10.))), theme::danger()).corner_radii(px(5.))); }
            }
            window.paint_quad(fill(Bounds::centered_at(at(last.0, last.1), size(px(16.), px(16.))), theme::boxed()).corner_radii(px(8.)));
            window.paint_quad(fill(Bounds::centered_at(at(last.0, last.1), size(px(11.), px(11.))), color).corner_radii(px(5.5)));
        }).size_full()
    };
    let (x_now, y_now) = (fx(read), fy(pct, H));
    // Embaixo à direita do ponto fica livre: a curva vem de baixo pela esquerda e a projeção sobe à direita.
    let today = div().absolute().left(relative(x_now)).map(|el| if x_now < 0.85 { el.ml(px(10.)) } else { el.ml(px(-80.)) })
        .top(px(if pct >= 20. { y_now + 4. } else { y_now - 24. })).text_size(px(12.)).font_weight(FontWeight::BOLD).whitespace_nowrap()
        .child(web_with("custos_limite_grafico_hoje", &[("pct", dec(pct, 0))]));
    // Faixa estreita (acaba perto da renovação): o texto não cabe; o ponto e a faixa bastam.
    let no_quota = band.filter(|full| fx(*full) <= 0.8).map(|full| div().absolute().left(relative(fx(full))).right_0().top(px(H * 0.4)).flex().justify_center()
        .text_size(px(12.)).text_color(theme::danger()).whitespace_normal().text_center()
        .child(web_with("custos_limite_grafico_sem_cota", &[("tempo", span(reset - full))])));
    let canvas_box = div().relative().h(px(H)).w_full()
        .child(animated(div().absolute().inset_0(), format!("week-chart-{}", w.key), motion, 1100, move |t| div().size_full().child(plot(t))))
        .child(div().absolute().left(px(4.)).top(px(TOP + 3.)).text_size(px(11.)).text_color(theme::faint()).child("100%"))
        .children(no_quota).child(today);
    let days = div().flex().text_size(px(11.5)).text_color(theme::faint()).children((0..7).map(|i| {
        let at = local(start + i as f64 * 86400.);
        let mut text = format!("{} {}", weekday(&at), at.format("%d"));
        if i == 6 { text = format!("{text} → {} {}", web("custos_limite_grafico_renova"), local(reset).format("%d")); }
        div().flex_1().min_w_0().whitespace_normal().child(text)
    }));
    div().flex().flex_col().gap(px(4.)).child(canvas_box).child(days)
        .when(few, |el| el.child(div().text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(web("custos_limite_grafico_poucos"))))
}

/// Um tipo de token com o que custou; tipo sem token não aparece (o Codex não grava cache).
struct Part { kind: Kind, name: &'static str, foot: &'static str, icon: IconName, tokens: f64, cost: f64 }

fn parts(u: &Value) -> Vec<Part> {
    let f = |k: &str| u[k].as_f64().unwrap_or(0.);
    [(Kind::CacheWrite, "cache_write", "custos_limite_tipo_cache_escrito", "custos_limite_tipo_cache_escrito_pe", IconName::Database),
        (Kind::CacheRead, "cache_read", "custos_limite_tipo_cache_lido", "custos_limite_tipo_cache_lido_pe", IconName::Recycle),
        (Kind::Input, "input", "custos_limite_tipo_novo", "custos_limite_tipo_novo_pe", IconName::Pencil),
        (Kind::Output, "output", "custos_limite_tipo_saida", "custos_limite_tipo_saida_pe", IconName::MessageSquare)]
        .into_iter().map(|(kind, id, name, foot, icon)| Part { kind, name, foot, icon, tokens: f(id), cost: f(&format!("cost_{id}")) })
        .filter(|p| p.tokens > 0.).collect()
}

fn share_text(cost: f64, total: f64) -> String {
    let p = if total > 0. { cost / total * 100. } else { 0. };
    if p < 1. { web("custos_limite_menos_1") } else { percent(p) }
}

fn breakdown(w: &Week, u: &Value, rate: Option<f64>) -> Div {
    let list = parts(u);
    let title = card_head(IconName::Layers, web("custos_limite_onde_titulo"), Some(web_with("custos_limite_onde_pe", &[("inicio", day_time(w.start))])));
    if list.is_empty() { return card_plain().child(title).child(hint_text(web("custos_limite_sem_uso"))); }
    let total: f64 = list.iter().map(|p| p.cost).sum();
    let share = |cost: f64| if total > 0. { (cost / total) as f32 } else { 0. };
    let head = div().flex().flex_wrap().items_start().justify_between().gap(px(12.)).child(title)
        .child(div().flex().flex_col().items_end().gap(px(2.))
            .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).child(cash(total, rate)))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).child(web("custos_limite_onde_total_pe"))));
    let mut ranked: Vec<&Part> = list.iter().collect();
    ranked.sort_by(|a, b| b.cost.total_cmp(&a.cost));
    let bar = div().h(px(14.)).w_full().flex().rounded_full().overflow_hidden().bg(theme::inset())
        .children(ranked.iter().filter(|p| p.cost > 0.).map(|p| div().h_full().bg(p.kind.color()).flex_basis(px(0.)).flex_grow(share(p.cost))));
    let legend = div().flex().flex_wrap().gap_x(px(16.)).gap_y(px(4.)).text_size(px(12.5)).text_color(theme::muted())
        .children(ranked.iter().map(|p| div().flex().items_center().gap(px(6.)).child(swatch(p.kind.color())).child(web(p.name))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(share_text(p.cost, total)))));
    let row = |p: &Part, first: bool| div().flex().items_center().gap(px(12.)).py(px(10.))
        .when(!first, |el| el.border_t_1().border_color(theme::border()))
        .child(icon_box(p.icon, p.kind.color()))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(web(p.name)))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(web(p.foot)))
            .child(div().mt(px(4.)).h(px(6.)).rounded(px(4.)).bg(theme::border())
                .child(div().h_full().rounded(px(4.)).bg(p.kind.color()).w(relative(share(p.cost).clamp(0.005, 1.))))))
        .child(div().flex_shrink_0().flex().flex_col().items_end().gap(px(2.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::BOLD).child(cash(p.cost, rate)))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).child(tokens(p.tokens))));
    let group = |title: &str, sub: &str, members: &[&Part]| {
        let sum: f64 = members.iter().map(|p| p.cost).sum();
        div().flex_1().min_w(px(280.)).px(px(16.)).py(px(12.)).rounded(px(12.)).bg(theme::inset()).flex().flex_col()
            .child(div().flex().items_center().justify_between().gap(px(8.)).pb(px(2.))
                .child(div().flex().items_center().gap(px(6.)).child(div().font_weight(FontWeight::BOLD).child(web(title)))
                    .child(div().text_size(px(12.5)).text_color(theme::muted()).child(format!("· {}", web(sub)))))
                .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(cash(sum, rate))))
            .children(members.iter().enumerate().map(|(i, p)| row(p, i == 0)))
    };
    let (input, output): (Vec<&Part>, Vec<&Part>) = list.iter().partition(|p| p.kind != Kind::Output);
    let groups = div().flex().flex_wrap().gap(px(12.))
        .when(!input.is_empty(), |el| el.child(group("custos_limite_grupo_entrada", "custos_limite_grupo_entrada_pe", &input).flex_grow(1.6)))
        .when(!output.is_empty(), |el| el.child(group("custos_limite_grupo_saida", "custos_limite_grupo_saida_pe", &output)
            .child(div().mt(px(6.)).flex().items_start().gap(px(8.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal()
                .child(chrome::small_icon(IconName::Lightbulb, 14., theme::warning())).child(div().flex_1().min_w_0().child(web("custos_limite_saida_dica"))))));
    let unpriced = (u["unpriced"].as_f64().unwrap_or(0.) > 0.).then(|| hint_text(web("custos_limite_sem_preco")));
    card_plain().child(head).child(bar).child(legend).child(groups).children(unpriced)
}

/// Quanto vale 1%, o que sobra e a semana inteira, pelo uso já feito; sem uso registrado não há o que dividir. Sem
/// `details` (a miniatura), ficam fora os detalhes recolhíveis.
fn worth(w: &Week, u: &Value, rate: Option<f64>, details: Option<(&HashSet<String>, WeekToggle)>) -> Option<Div> {
    let list = parts(u);
    if list.is_empty() { return None; }
    let card = icon_card(IconName::Coins, web("custos_limite_vale_titulo"), Some(web("custos_limite_vale_pe")));
    let disclosure = |what: &str, label: String| details.as_ref().map(|(open, toggle)| {
        let key = format!("{}-{what}", w.key);
        let is_open = open.contains(&key);
        let d = Disclosure::new(SharedString::from(format!("week-{key}")), is_open, label, false);
        let toggle = toggle.clone();
        (is_open, d.on_change(move |o, cx| toggle(key.clone(), o, cx)))
    });
    let how = disclosure("how", web("custos_limite_como_titulo")).map(|(open, toggle)| div().flex().flex_col().items_start().gap(px(6.)).child(toggle)
        .when(open, |el| el.child(hint_text(web_with("custos_limite_como", &[("pct", dec(w.pct, 0))])))));
    if w.pct < 5. { return Some(card.child(hint_text(web("custos_limite_pouco"))).children(how)); }
    let (pct, free) = (w.pct, (100. - w.pct).max(0.));
    let total = list.iter().map(|p| p.cost).sum::<f64>();
    // Tudo de modelo sem preço: "≈ R$ 0" por 1% seria falso.
    if total <= 0. { return Some(card.child(hint_text(web("custos_limite_sem_preco"))).children(how)); }
    let one = total / pct;
    let value = |label: &str, money: f64, foot: Option<String>| div().flex_1().min_w(px(180.)).p(px(14.)).rounded(px(12.)).bg(theme::inset())
        .child(tile_text(web(label), format!("≈ {}", cash(money, rate)), foot, None));
    let tiles = div().flex().flex_wrap().gap(px(12.))
        .child(value("custos_limite_vale_1", one, w.pace.map(|p| web_with("custos_limite_vale_1_pe", &[("tempo", duration(24. / p.per_day))]))))
        .child(value("custos_limite_vale_resta", one * free, Some(web_with("custos_limite_vale_resta_pe", &[("pct", dec(free, 0)), ("dia", day(w.reset))]))))
        .child(value("custos_limite_vale_100", one * 100., Some(web("custos_limite_vale_100_pe"))));
    const COL: f32 = 130.;
    let table = |open: bool| open.then(|| div().w_full().flex().flex_col()
        .child(table_row(vec![(String::new(), None), (web("custos_limite_col_usado"), Some(COL)), (web("custos_limite_col_cada_1"), Some(COL)),
            (web("custos_limite_col_semana"), Some(COL))], true))
        .children(list.iter().map(|p| table_row(vec![(web(p.name), None), (count(p.tokens).0, Some(COL)), (count(p.tokens / pct).0, Some(COL)),
            (count(p.tokens * 100. / pct).0, Some(COL))], false))));
    let tokens = disclosure("tokens", web("custos_limite_detalhe_tokens"))
        .map(|(open, toggle)| div().w_full().flex().flex_col().items_start().gap(px(6.)).child(toggle).children(table(open)));
    Some(card.child(tiles).children(tokens).children(how))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn friendly_counts_follow_the_mock() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(count(430.).0, "430");
        assert_eq!(count(30_000.).0, "30 mil");
        assert_eq!(count(1.8e6).0, "1,8 milhão");
        assert_eq!(count(44e6).0, "44 milhões");
        assert_eq!(count(123.7e6), ("123,7 milhões".to_owned(), true));
        assert_eq!(count(3.1e9).0, "3,1 bilhões");
        assert_eq!(count(999_960.).0, "1 milhão");
        assert_eq!(count(999_600.).0, "1 milhão");
        assert_eq!(tokens(30_000.), "30 mil tokens");
        assert_eq!(tokens(123.7e6), "123,7 milhões de tokens");
    }

    #[test]
    fn the_pace_says_when_it_runs_out_or_where_it_ends() {
        let day = 86400.;
        // Ritmo alto: acaba antes da renovação.
        let p = pace(70., 0., 2.6 * day, 2.6 * day, 7. * day).unwrap();
        assert!((p.per_day - 26.9).abs() < 0.1);
        assert!(p.full.is_some_and(|t| (t / day - 3.71).abs() < 0.01));
        // Ritmo baixo: não acaba, termina abaixo de 100%.
        let p = pace(20., 0., 3. * day, 3. * day, 7. * day).unwrap();
        assert_eq!((p.full, p.at_reset), (None, 47.));
        assert_eq!(pace(0., 0., 3. * day, 3. * day, 7. * day), None);
        assert_eq!(pace(10., 0., 1800., 1800., 7. * day), None);
        // Leitura velha com a previsão já vencida: nunca antes de agora.
        assert_eq!(pace(90., 0., 3. * day, 5. * day, 7. * day).and_then(|p| p.full), Some(5. * day));
    }
}
