//! O limite semanal da página Custos, por conta: quanto da cota foi, quando acaba no ritmo atual e quanto vale cada 1%
//! dela. A miniatura da novidade desenha as mesmas peças.
use super::*;

impl Hangar {
    /// O limite de cada conta numa linha: quanto foi, quando acaba e o atalho para ver o gasto desde a renovação dela.
    pub(super) fn render_week(&self, cx: &mut Context<Self>) -> Div {
        let state = |content: Div| popup::anchor(titled(web("custos_menu_limite"), Some(web("custos_limite_dica"))),
            crate::tour::anchors::COSTS_WEEK).child(content);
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
        let unread = unread_accounts(value).map(hint_text);
        if accounts.is_empty() { return state(div().flex().flex_col().child(empty_state(web("custos_limite_vazio"))).children(unread)); }
        let (summed, left) = machines(value);
        let viewing = self.costs.renewal.as_ref().map(|r| r.identity.clone());
        let motion = self.costs_motion(cx);
        let now = chrono::Utc::now().timestamp() as f64;
        let list = div().flex().flex_col()
            .children(accounts.iter().enumerate().map(|(i, a)| {
                let renewal = renewal_of(a);
                let action = if viewing.as_deref() == Some(renewal.identity.as_str()) {
                    div().h(px(32.)).px(px(12.)).flex().items_center().flex_shrink_0().rounded_full().border_1().border_color(theme::accent())
                        .text_size(px(12.5)).text_color(theme::accent_text()).child(web("custos_limite_vendo")).into_any_element()
                } else {
                    let since = outline_pill(SharedString::from(format!("costs-week-renewal-{i}")), None, web("custos_limite_ver_curto"), cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.show_renewal(renewal.clone(), cx)));
                    if i == 0 { popup::anchor(div().child(since), crate::tour::anchors::COSTS_WEEK_RENEWAL).into_any_element() } else { since.into_any_element() }
                };
                account_row(a, now, summed, motion, action, i == 0)
            }))
            .when(!left.is_empty(), |el| el.child(hint_text(web_with("custos_limite_fora", &[("maquinas", left.join(", "))]))))
            .children(unread);
        state(list)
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
/// `base` é a % que já havia em `start`.
fn pace(pct: f64, (start, base): (f64, f64), read: f64, now: f64, reset: f64) -> Option<Pace> {
    if pct <= base || read - start < 3600. { return None; }
    let per_day = (pct - base) / ((read - start) / 86400.);
    // Leitura velha com ritmo alto daria uma data já passada: o mais cedo é agora.
    let full = (read + (100. - pct).max(0.) / per_day * 86400.).max(now);
    Some(Pace { per_day, full: (full < reset).then_some(full), at_reset: (pct + per_day * (reset - read).max(0.) / 86400.).round() })
}

pub(crate) fn renewal_button(i: usize) -> Button {
    Button::new(SharedString::from(format!("costs-week-renewal-{i}"))).outline().small().icon(IconName::Search).label(web("custos_limite_ver_desde"))
}

pub(super) fn renewal_of(a: &Value) -> Renewal {
    Renewal { identity: a["id"].as_str().unwrap_or_default().to_owned(), label: account_name(a), start: a["inicio_ts"].as_f64().unwrap_or(0.) }
}

/// Uma conta já lida do JSON.
struct Week {
    key: String,
    pct: f64,
    /// A % somada com a de antes de cada reset dado: a do mesmo trecho que o uso.
    spent: f64,
    /// O último reset dado no meio da semana.
    given: Option<f64>,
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
        let history = week_compare::curve(&a["history"]);
        let color = if pct >= 80. { theme::danger() } else if pct >= 50. { theme::warning() } else { theme::success() };
        let spent = pct + week_compare::before_resets(a, f64::INFINITY);
        // Com reset dado, o ritmo conta da primeira leitura depois dele, que pode já trazer uso.
        let last = a["resets"].as_array().and_then(|l| l.last());
        let since = last.map_or((start, 0.), |r| (f(&r[0]), f(&r[2])));
        Week { key, pct, spent, given: last.map(|r| f(&r[0])), start, reset, read, now, history, pace: pace(pct, since, read, now, reset), color }
    }
}

// ── Números e datas ─────────────────────────────────────────────────────────

/// Sem centavos a partir de 100: o valor grande é para dar a ordem de grandeza, não a conta exata.
pub(super) fn cash(usd: f64, rate: Option<f64>) -> String {
    let (symbol, value) = currency_value(usd, rate);
    if value.abs() >= 100. { format!("{symbol} {}", dec(value, 0)) } else { money2(usd, rate) }
}

fn percent(n: f64) -> String { format!("{}%", dec(n, 0)) }

/// "3 d e 21 h", "5 h": o que falta, sem minutos.
pub(super) fn span(secs: f64) -> String {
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

/// O dia da semana por extenso.
pub(super) fn weekday_long(ts: f64) -> String {
    use chrono::Datelike;
    tr("guide_weekdays").split(',').nth(local(ts).weekday().num_days_from_sunday() as usize).unwrap_or_default().trim().to_owned()
}

pub(super) fn local_date(ts: f64) -> chrono::NaiveDate { local(ts).date_naive() }

/// "dom 20" a partir do dia do relatório, em `AAAA-MM-DD`.
pub(super) fn day_tick(key: &str) -> String {
    named_day(key, "status_weekdays", " ")
}

/// "domingo, 20" a partir do dia do relatório.
pub(super) fn day_long(key: &str) -> String { named_day(key, "guide_weekdays", ", ") }

fn named_day(key: &str, names: &'static str, separator: &str) -> String {
    use chrono::Datelike;
    let Ok(date) = chrono::NaiveDate::parse_from_str(key, "%Y-%m-%d") else { return key.to_owned() };
    let name = tr(names).split(',').nth(date.weekday().num_days_from_sunday() as usize).unwrap_or_default().trim().to_owned();
    format!("{name}{separator}{}", date.format("%d"))
}

/// Só o dia da semana, o rótulo do eixo.
pub(super) fn weekday_short(ts: f64) -> String { weekday(&local(ts)) }

/// Dia da semana, dd/mm e hora.
pub(super) fn day_time(ts: f64) -> String { web_with("custos_limite_dia_hora", &[("dia", day(ts)), ("hora", local(ts).format("%H:%M").to_string())]) }

fn whole_hour(at: &chrono::DateTime<chrono::Local>) -> String { at.format(if crate::i18n::english() { "%-I %p" } else { "%-Hh" }).to_string() }

/// "ter 18h": o rótulo curto de um instante no gráfico, com a hora sem os minutos.
pub(super) fn day_hour(ts: f64) -> String { let at = local(ts); format!("{} {}", weekday(&at), whole_hour(&at)) }

/// Hoje e amanhã pelo nome. A hora já vem decidida por quem chama: cheia sai sem minutos, fora dela com os minutos.
fn when(ts: f64, now: f64) -> String {
    let (at, today) = (local(ts), local(now).date_naive());
    let day_label = match (at.date_naive() - today).num_days() { 0 => web("custos_limite_hoje"), 1 => web("custos_limite_amanha"), _ => day(ts) };
    let whole = ts % 3600. == 0.;
    let hour = if whole { whole_hour(&at) } else { at.format(if crate::i18n::english() { "%-I:%M %p" } else { "%H:%M" }).to_string() };
    web_with("custos_limite_quando", &[("dia", day_label), ("hora", hour)])
}

// ── Peças ───────────────────────────────────────────────────────────────────

/// O que anima uma vez por leitura (`Some` com a marca dela) ou fica parado (movimento reduzido, miniatura parada).
pub(super) fn animated(base: Div, id: String, motion: Option<u64>, ms: u64, draw: impl Fn(f32) -> Div + 'static) -> AnyElement {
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

/// Uma conta no cartão do limite: nome, a barra da %, o que ela prevê e quando renova.
fn account_row(a: &Value, now: f64, machines: usize, motion: Option<u64>, action: AnyElement, first: bool) -> Div {
    let w = Week::of(a, now);
    let source = source_name(a["provedor"].as_str().unwrap_or_default());
    let summed = if machines <= 1 { web("custos_limite_maquina_uma") } else { web_with("custos_limite_maquinas", &[("n", machines.to_string())]) };
    let pct = percent(w.pct);
    let ahead = match w.pace {
        _ if w.pct >= 100. => web_with("custos_limite_linha_acabou", &[("pct", pct)]),
        None => web_with("custos_limite_linha_cedo", &[("pct", pct)]),
        Some(Pace { full: Some(full), .. }) => web_with("custos_limite_linha_acaba", &[("pct", pct), ("quando", day(full))]),
        Some(Pace { at_reset, .. }) => web_with("custos_limite_linha_chega", &[("pct", pct), ("fim", percent(at_reset))]),
    };
    let bar = fill_bar(format!("week-bar-{}", w.key), 8., w.pct as f32 / 100., theme::accent(), motion);
    div().flex().flex_col().gap(px(8.)).py(px(12.)).when(first, |el| el.pt(px(0.))).when(!first, |el| el.border_t_1().border_color(theme::border()))
        .child(div().flex().items_center().justify_between().gap(px(12.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(14.)).truncate().child(account_name(a)))
                .child(div().text_size(px(12.5)).text_color(theme::muted()).truncate().child(format!("{source} · {summed}"))))
            .child(action))
        .child(bar)
        .child(div().flex().flex_wrap().justify_between().gap_x(px(16.)).text_size(px(12.5)).text_color(theme::muted())
            .child(ahead).child(web_with("custos_limite_renova_em", &[("quando", day_time(w.reset))])))
}

/// O texto com o primeiro `first` e o último `last` depois dele em destaque.
pub(super) fn emphasized(text: String, first: &str, last: Option<&str>, style: HighlightStyle) -> StyledText {
    let first = text.find(first).map(|at| at..at + first.len());
    let until = first.as_ref().map_or(0, |r| r.end);
    let last = last.and_then(|e| text[until..].rfind(e).map(|at| until + at..until + at + e.len()));
    let marks: Vec<_> = first.into_iter().chain(last).map(|r| (r, style)).collect();
    StyledText::new(text).with_highlights(marks)
}

/// O medidor do resumo no período da renovação: a % usada, o trecho listrado que o ritmo atual ainda vai gastar e o fim previsto.
pub(super) fn meter(a: &Value, now: f64, motion: Option<u64>) -> Div {
    let w = Week::of(a, now);
    let end = w.pace.map_or(w.pct, |p| if p.full.is_some() { 100. } else { p.at_reset }).clamp(w.pct.min(100.), 100.);
    let (used, reach) = (w.pct.min(100.) as f32 / 100., end as f32 / 100.);
    let bar = animated(div().relative().h(px(12.)).w_full().rounded_full().bg(track()).overflow_hidden(), format!("meter-{}", w.key), motion, 900, move |t| {
        let stripes = canvas(|_, _, _| {}, move |b, _, window, _| {
            // Para antes da ponta: o trilho corta reto e a última listra passaria da curva dele.
            let (from, to) = (b.size.width * used * t, (b.size.width * reach * t).min(b.size.width - px(5.)));
            // Só depois do trecho usado: por baixo da ponta redonda dele as listras apareceriam.
            let mut x = from + px(4.);
            while x < to {
                window.paint_quad(fill(Bounds::new(b.origin + point(x, px(0.)), size(px(6.).min(to - x), b.size.height)), theme::accent().alpha(0.3)));
                x += px(10.);
            }
        }).absolute().inset_0();
        div().absolute().inset_0().child(stripes).child(div().h_full().rounded_full().bg(theme::accent()).w(relative(used * t)))
    });
    let pct = percent(w.pct);
    let (text, ends) = match w.pace {
        Some(Pace { full: Some(full), .. }) => (web_with("custos_resumo_medidor_acaba", &[("pct", pct.clone()), ("quando", when(full, w.now))]), Some("100%".to_owned())),
        Some(Pace { at_reset, .. }) => (web_with("custos_resumo_medidor_chega", &[("pct", pct.clone()), ("fim", percent(at_reset))]), Some(percent(at_reset))),
        None => (web_with("custos_resumo_medidor", &[("pct", pct.clone())]), None),
    };
    let strong = HighlightStyle { color: Some(theme::text()), font_weight: Some(FontWeight::MEDIUM), ..Default::default() };
    div().flex().flex_col().gap(px(8.)).child(bar)
        .child(div().flex().flex_wrap().justify_between().gap_x(px(16.)).gap_y(px(2.)).text_size(px(12.5)).text_color(theme::muted())
            .child(div().max_w_full().whitespace_normal().child(emphasized(text, &pct, ends.as_deref(), strong)))
            .child(web_with("custos_limite_renova_em", &[("quando", day_time(w.reset))])))
        .children(w.given.map(|at| div().flex().flex_wrap().items_center().gap_x(px(6.)).text_size(px(12.5)).text_color(theme::muted())
            .child(chrome::small_icon(IconName::RotateCcw, 13., theme::text()))
            .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(web_with("custos_reset_em", &[("quando", day_time(at))])))
            .child(format!("· {}", web_with("custos_reset_antes", &[("pct", percent(w.spent - w.pct))])))))
}

/// Quanto vale 1% da cota e o que sobra dela, pelo uso já feito; abaixo de 5% a divisão ainda não diz nada.
pub(super) fn worth_of(a: &Value, now: f64) -> Option<(f64, f64)> {
    let w = Week::of(a, now);
    let total: f64 = parts(&a["uso"]).iter().sum();
    (w.spent >= 5. && total > 0.).then(|| (total / w.spent, total / w.spent * (100. - w.pct).max(0.)))
}

/// A miniatura da novidade do gasto desde a renovação: só o resumo da conta.
pub(crate) fn week_overview(a: &Value, now: f64, motion: Option<u64>) -> Div { overview(&Week::of(a, now), a, 2, motion) }

/// A miniatura da novidade: o resumo e quanto vale a cota.
pub(crate) fn week_news(a: &Value, now: f64, rate: Option<f64>, motion: Option<u64>) -> Div {
    let w = Week::of(a, now);
    div().flex().flex_col().gap(px(12.)).child(overview(&w, a, 2, motion)).children(worth(&w, &a["uso"], rate))
}

/// Quantas máquinas entraram na soma e as que ficaram de fora, com o motivo.
pub(super) fn machines(value: &Value) -> (usize, Vec<String>) {
    let (mut summed, mut left) = (0, Vec::new());
    for m in value["maquinas"].as_array().into_iter().flatten() {
        let name = if m["local"].as_bool() == Some(true) { web("custos_limite_esta") } else { m["id"].as_str().unwrap_or_default().to_owned() };
        let accounts: Vec<&str> = m["contas_fora"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        match m["estado"].as_str().unwrap_or_default() {
            "ok" => summed += 1,
            _ if !accounts.is_empty() => left.push(format!("{name} ({})", web_with("custos_limite_estado_contas", &[("contas", accounts.join(", "))]))),
            state => left.push(format!("{name} ({})", web(&format!("custos_limite_estado_{state}")))),
        }
    }
    (summed, left)
}

/// As contas do servidor com login ilegível, que ficaram fora da soma.
pub(super) fn unread_accounts(value: &Value) -> Option<String> {
    let labels: Vec<&str> = value["contas_fora"].as_array().into_iter().flatten().filter_map(|a| a["label"].as_str()).collect();
    (!labels.is_empty()).then(|| web_with("custos_limite_contas_fora", &[("contas", labels.join(", "))]))
}

/// O nome da conta no cartão; sem rótulo, o do provedor.
pub(super) fn account_name(a: &Value) -> String {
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

/// O custo de cada tipo de token usado; tipo sem token não entra (o Codex não grava cache).
fn parts(u: &Value) -> Vec<f64> {
    let f = |k: &str| u[k].as_f64().unwrap_or(0.);
    ["cache_write", "cache_read", "input", "output"].into_iter().filter(|id| f(id) > 0.).map(|id| f(&format!("cost_{id}"))).collect()
}

/// Quanto vale 1%, o que sobra e a semana inteira, pelo uso já feito; sem uso registrado não há o que dividir.
fn worth(w: &Week, u: &Value, rate: Option<f64>) -> Option<Div> {
    let list = parts(u);
    if list.is_empty() { return None; }
    let card = icon_card(IconName::Coins, web("custos_limite_vale_titulo"), Some(web("custos_limite_vale_pe")));
    if w.spent < 5. { return Some(card.child(hint_text(web("custos_limite_pouco")))); }
    let free = (100. - w.pct).max(0.);
    let total = list.iter().sum::<f64>();
    // Tudo de modelo sem preço: "≈ R$ 0" por 1% seria falso.
    if total <= 0. { return Some(card.child(hint_text(web("custos_limite_sem_preco")))); }
    let one = total / w.spent;
    let value = |label: &str, money: f64, foot: Option<String>| div().flex_1().min_w(px(180.)).p(px(14.)).rounded(px(12.)).bg(theme::inset())
        .child(tile_text(web(label), format!("≈ {}", cash(money, rate)), foot, None));
    let tiles = div().flex().flex_wrap().gap(px(12.))
        .child(value("custos_limite_vale_1", one, w.pace.map(|p| web_with("custos_limite_vale_1_pe", &[("tempo", duration(24. / p.per_day))]))))
        .child(value("custos_limite_vale_resta", one * free, Some(web_with("custos_limite_vale_resta_pe", &[("pct", dec(free, 0)), ("dia", day(w.reset))]))))
        .child(value("custos_limite_vale_100", one * 100., Some(web("custos_limite_vale_100_pe"))));
    let unpriced = u["unpriced"].as_f64().unwrap_or(0.) > 0.;
    Some(card.child(tiles).when(unpriced, |c| c.child(hint_text(web("custos_limite_sem_preco")))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_pace_says_when_it_runs_out_or_where_it_ends() {
        let day = 86400.;
        // Ritmo alto: acaba antes da renovação.
        let p = pace(70., (0., 0.), 2.6 * day, 2.6 * day, 7. * day).unwrap();
        assert!((p.per_day - 26.9).abs() < 0.1);
        assert!(p.full.is_some_and(|t| (t / day - 3.71).abs() < 0.01));
        // Ritmo baixo: não acaba, termina abaixo de 100%.
        let p = pace(20., (0., 0.), 3. * day, 3. * day, 7. * day).unwrap();
        assert_eq!((p.full, p.at_reset), (None, 47.));
        assert_eq!(pace(0., (0., 0.), 3. * day, 3. * day, 7. * day), None);
        assert_eq!(pace(10., (0., 0.), 1800., 1800., 7. * day), None);
        // Leitura velha com a previsão já vencida: nunca antes de agora.
        assert_eq!(pace(90., (0., 0.), 3. * day, 5. * day, 7. * day).and_then(|p| p.full), Some(5. * day));
    }

    #[test]
    fn after_a_given_reset_the_pace_starts_over_and_one_percent_counts_the_whole_week() {
        let day = 86400.;
        let a = json!({"id": "a", "pct": 20., "inicio_ts": 0., "reset_ts": 7. * day, "lido_ts": 4. * day, "resets": [[3. * day, 99., 0.]],
            "uso": {"output": 10., "cost_output": 238.}});
        assert_eq!(pace(20., (3. * day, 15.), 4. * day, 4. * day, 7. * day).map(|p| p.per_day), Some(5.), "o uso que a primeira leitura já trazia não entra no ritmo");
        let w = Week::of(&a, 4. * day);
        assert_eq!((w.pct, w.spent, w.given), (20., 119., Some(3. * day)));
        assert_eq!(w.pace, Some(Pace { per_day: 20., full: None, at_reset: 80. }));
        assert_eq!(worth_of(&a, 4. * day), Some((2., 160.)), "o gasto da semana sobre 119%, e o que sobra sobre a % de agora");
    }

    #[test]
    fn unread_accounts_are_named_and_the_rest_still_adds_up() {
        let value = json!({
            "maquinas": [{"id": "a", "estado": "ok", "local": true}, {"id": "b", "estado": "falhou", "contas_fora": ["Pessoal", "Trabalho"]}, {"id": "c", "estado": "falhou"}],
            "contas_fora": [{"id": "codex:/x", "label": "Codex X", "provedor": "codex", "motivo": "login_ilegivel"}],
        });
        let (summed, left) = machines(&value);
        assert_eq!((summed, left.len()), (1, 2));
        assert!(left[0].starts_with("b (") && left[0].contains("Pessoal, Trabalho"), "{left:?}");
        assert!(left[1].starts_with("c (") && !left[1].contains("Pessoal"), "{left:?}");
        assert!(unread_accounts(&value).is_some_and(|text| text.contains("Codex X")));
        // Servidor anterior não manda os campos.
        assert_eq!(unread_accounts(&json!({"maquinas": []})), None);
    }
}
