//! "Limite das contas": conta contra conta, cada uma na sua semana, da renovação até bater 100%. Responde se as contas
//! entregam o mesmo antes de travar, mesmo renovando em dias diferentes.
use super::*;

/// Abaixo desta diferença por 1%, as contas "renderam parecido".
const SIMILAR_PCT: f64 = 10.;

struct Row { id: String, name: String, reset: f64, start: f64, end: f64, hit: Option<f64>, pct: Option<f64>, value: f64, priced: bool }

impl Row {
    /// Em dinheiro, uso de modelo sem preço deixaria a conta parecer render menos: fica fora da conclusão.
    fn per_pct(&self) -> Option<f64> { self.pct.filter(|p| *p >= 1. && self.priced).map(|p| self.value / p) }
}

fn limit_count(accounts: &[Value]) -> usize { accounts.iter().map(|a| a["limite"].as_array().map_or(0, Vec::len)).max().unwrap_or(0) }

/// Cada conta na semana `week` dela (0 = a atual): tokens novos ou a estimativa em dinheiro até bater 100%.
fn rows(accounts: &[&Value], week: usize, money: bool) -> Vec<Row> {
    accounts.iter().filter_map(|a| {
        let l = a["limite"].get(week)?;
        let f = |k: &str| l["uso"][k].as_f64().unwrap_or(0.);
        let value = if money { f("cost_input") + f("cost_output") + f("cost_cache_write") + f("cost_cache_read") } else { f("input") + f("cache_write") + f("output") };
        Some(Row { id: a["id"].as_str()?.to_owned(), name: super::week::account_name(a), reset: a["reset_ts"].as_f64().unwrap_or(0.),
            start: l["inicio_ts"].as_f64()?, end: l["ate_ts"].as_f64()?, hit: l["bateu_ts"].as_f64(), pct: l["pct"].as_f64(), value,
            priced: !money || f("unpriced") <= 0. })
    }).collect()
}

/// A conta que menos rendeu por 1% contra a que mais rendeu: `(diferença em %, a pior)`; nada com menos de duas.
fn verdict(rows: &[Row]) -> Option<(f64, &Row)> {
    let mut known: Vec<(&Row, f64)> = rows.iter().filter_map(|r| r.per_pct().filter(|v| *v > 0.).map(|v| (r, v))).collect();
    if known.len() < 2 { return None; }
    known.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (worst, low) = known[known.len() - 1];
    Some(((1. - low / known[0].1) * 100., worst))
}

fn pill(text: String, color: Hsla) -> Div {
    div().flex_shrink_0().px(px(8.)).py(px(2.)).rounded_full().bg(color.alpha(0.14)).text_color(color).text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD).child(text)
}

/// A faixa da conclusão: renderam parecido ou quem rendeu menos por 1%; nada com menos de duas contas.
fn verdict_strip(list: &[Row], week: usize, mixed: bool) -> Option<Div> {
    let (diff, worst) = verdict(list)?;
    let (text, color) = if diff < SIMILAR_PCT { (web_with("custos_contas_parecido", &[("pct", format!("{}%", dec(diff, 0)))]), theme::success()) }
        else { (web_with(if week == 0 { "custos_contas_menos_agora" } else { "custos_contas_menos" }, &[("nome", worst.name.clone()), ("pct", format!("{}%", dec(diff, 0)))]), theme::danger()) };
    Some(div().flex().items_center().gap(px(12.)).px(px(16.)).py(px(12.)).rounded(px(12.)).bg(color.alpha(0.07)).border_1().border_color(color.alpha(0.3))
        .child(chrome::small_icon(IconName::Zap, 18., color))
        .child(div().flex().flex_col().gap(px(2.))
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(text))
            .child(div().text_size(px(12.)).text_color(theme::muted()).child(web(if mixed { "custos_contas_sub_misto" } else { "custos_contas_sub" })))))
}

/// O cartão de uma conta na semana `week`: janela, quanto usou até onde chegou e quanto rendeu cada 1%. `fill` é a barra,
/// de 0 a 1 do maior valor comparado.
fn account_card(r: &Row, color: Hsla, week: usize, fmt: impl Fn(f64) -> String, fill: f32) -> Div {
    let tag = match (r.hit, r.pct) {
        (Some(_), _) => Some(pill(web("custos_contas_bateu"), theme::danger())),
        (None, Some(p)) => Some(pill(format!("{}%", dec(p, 0)), if p >= 90. { theme::danger() } else { theme::warning() })),
        _ => None,
    };
    let reach = match (r.hit, r.pct) {
        (Some(_), Some(p)) if p > 100. => web_with("custos_contas_ate_100_soma", &[("pct", format!("{}%", dec(p, 0)))]),
        (Some(_), _) => web("custos_contas_ate_100"),
        (None, None) => web("custos_contas_sem_pct"),
        (None, Some(p)) if week == 0 => web_with("custos_contas_ate_agora", &[("pct", format!("{}%", dec(p, 0)))]),
        (None, Some(p)) => web_with("custos_contas_semana_inteira", &[("pct", format!("{}%", dec(p, 0)))]),
    };
    let until = if week == 0 && r.hit.is_none() { web("custos_contas_agora") } else { super::week::day_time(r.end) };
    div().flex_1().p(px(14.)).rounded(px(12.)).border_1().border_color(color.alpha(0.35)).bg(color.alpha(0.04))
        .flex().flex_col().gap(px(8.))
        .child(div().flex().items_center().gap(px(10.))
            .child(div().size(px(32.)).flex_shrink_0().rounded(px(9.)).bg(color.alpha(0.16)).flex().items_center().justify_center()
                .text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(color).child(layout::initials(&r.name)))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(r.name.clone()))
                .child(div().text_size(px(12.)).text_color(theme::muted()).child(web_with("custos_contas_renova", &[("dia", super::week::weekday_short(r.reset))]))))
            .children(tag))
        .child(div().flex().flex_wrap().items_center().gap(px(6.)).text_size(px(12.5)).text_color(theme::muted())
            .child(chrome::small_icon(IconName::CalendarClock, 14., color))
            .child(web_with("custos_contas_janela", &[("de", super::week::day_time(r.start)), ("ate", until)]))
            .child(pill(super::week::span(r.end - r.start), color)))
        .child(div().flex().items_end().justify_between().gap(px(12.))
            .child(div().flex().flex_col().child(div().text_size(px(12.)).text_color(theme::muted()).child(reach))
                .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(fmt(r.value))))
            .child(div().flex().flex_col().items_end().child(div().text_size(px(12.)).text_color(theme::muted()).child(web("custos_contas_rendeu")))
                .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(r.per_pct().map_or_else(|| "—".to_owned(), &fmt)))))
        .child(div().h(px(6.)).w_full().rounded_full().bg(theme::hover())
            .child(div().h_full().rounded_full().bg(color).w(relative(fill))))
}

/// A peça da novidade: a mesma faixa e os mesmos cartões da tela, na semana anterior e em tokens, com as barras em
/// `grow` (0 a 1) do tamanho final.
pub(crate) fn limit_news(accounts: &[Value], grow: f32, verdict_shown: bool) -> Div {
    let chosen: Vec<&Value> = accounts.iter().collect();
    let list = rows(&chosen, 1, false);
    let top = list.iter().map(|r| r.value).fold(1e-9, f64::max);
    div().flex().flex_col().gap(px(12.))
        .children(verdict_shown.then(|| verdict_strip(&list, 1, false)).flatten())
        .child(div().flex().gap(px(10.)).children(list.iter().enumerate().map(|(i, r)| {
            account_card(r, chart(i + 1), 1, tok, ((r.value / top) as f32).max(0.02) * grow).min_w_0()
        })))
}

impl Hangar {
    pub(super) fn render_limit_compare(&self, rate: Option<f64>, cx: &mut Context<Self>) -> Div {
        let value = match &self.costs.week {
            None => return hint_text(web("custos_limite_carregando")),
            Some(Err(error)) => return empty_state(error.clone()),
            Some(Ok(value)) => value,
        };
        if value.get("aquecendo") == Some(&Value::Bool(true)) { return hint_text(web("custos_limite_aquecendo")); }
        let accounts = value["contas"].as_array().map(Vec::as_slice).unwrap_or_default();
        let count = limit_count(accounts);
        if count == 0 { return hint_text(web("custos_contas_antigo")); }
        let ids: Vec<String> = self.costs.limit_ids.clone()
            .unwrap_or_else(|| accounts.iter().take(2).filter_map(|a| a["id"].as_str().map(str::to_owned)).collect());
        let chosen: Vec<&Value> = accounts.iter().filter(|a| a["id"].as_str().is_some_and(|id| ids.iter().any(|x| x == id))).collect();
        // Cada provedor conta tokens do seu jeito: entre provedores só o dinheiro compara.
        let mixed = chosen.iter().filter_map(|a| a["provedor"].as_str()).collect::<std::collections::HashSet<_>>().len() > 1;
        let money_unit = mixed || self.costs.limit_money;
        let week = self.costs.limit_pick.unwrap_or(1).min(count - 1);
        let list = rows(&chosen, week, money_unit);
        let fmt = |v: f64| if money_unit { money(v, rate) } else { tok(v) };

        let labels: Vec<String> = (0..count).map(|k| match k {
            0 => web("custos_contas_semana_atual"),
            1 => web("custos_contas_semana_anterior"),
            _ => web_with("custos_contas_semana_ha", &[("n", k.to_string())]),
        }).collect();
        let weeks = pills("costs-limit-week", &labels, week, count, String::new(),
            |this: &mut Hangar, n, _: &mut Window, cx| { this.costs.limit_pick = Some(n); cx.notify(); }, cx);
        let symbol = currency_value(1., rate).0.to_owned();
        let units = if mixed { pills("costs-limit-unit-mixed", &[symbol], 0, 1, String::new(), |_: &mut Hangar, _, _: &mut Window, _| {}, cx) }
            else { pills("costs-limit-unit", &[web("ctx_tokens"), symbol], money_unit as usize, 2, String::new(),
                |this: &mut Hangar, n, _: &mut Window, cx| { this.costs.limit_money = n == 1; cx.notify(); }, cx) };
        let full = ids.len() >= COMPARE_MAX;
        let chips = div().flex().flex_wrap().gap(px(6.)).children(accounts.iter().filter_map(|a| {
            let id = a["id"].as_str()?.to_owned();
            let on = ids.contains(&id);
            let pct = a["limite"][week]["pct"].as_f64().map(|p| format!(" · {}%", dec(p, 0))).unwrap_or_default();
            let current = ids.clone();
            Some(toggle_pill(SharedString::from(format!("costs-limit-{id}")), format!("{}{pct}", super::week::account_name(a)), on, on || !full, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut next = current.clone();
                    if let Some(at) = next.iter().position(|k| *k == id) { next.remove(at); } else if next.len() < COMPARE_MAX { next.push(id.clone()); }
                    this.costs.limit_ids = Some(next);
                    cx.notify();
                })))
        }));
        let mut out = div().flex().flex_col().gap(px(12.))
            .child(div().flex().flex_wrap().items_center().gap(px(10.)).child(weeks).child(units))
            .child(chips);
        if let Some(strip) = verdict_strip(&list, week, mixed) { out = out.child(strip); }
        // Máquina antiga não manda os trechos: o total dela fica de fora e a conclusão pode enganar.
        let away = value["comparar_fora"].as_array().map(|l| l.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        if !away.is_empty() { out = out.child(hint_text(web_with("custos_semana_fora", &[("maquinas", away)]))); }
        let (_, left) = super::week::machines(value);
        if !left.is_empty() { out = out.child(hint_text(web_with("custos_limite_fora", &[("maquinas", left.join(", "))]))); }
        out = out.children(super::week::unread_accounts(value).map(hint_text));
        if money_unit && chosen.iter().any(|a| a["limite"][week]["uso"]["unpriced"].as_f64().unwrap_or(0.) > 0.) {
            out = out.child(hint_text(web("custos_limite_sem_preco")));
        }
        if list.len() < 2 { return out.child(empty_state(web("custos_contas_marque"))); }
        let top = list.iter().map(|r| r.value).fold(1e-9, f64::max);
        out.child(div().flex().flex_wrap().gap(px(10.)).children(list.iter().map(|r| {
            let slot = accounts.iter().position(|a| a["id"].as_str() == Some(r.id.as_str())).unwrap_or(0);
            account_card(r, tint(slot % 5 + 1), week, fmt, ((r.value / top) as f32).max(0.02)).min_w(px(260.))
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn account(id: &str, provider: &str, weeks: Value) -> Value { json!({"id": id, "label": id, "provedor": provider, "reset_ts": 0., "limite": weeks}) }

    #[test]
    fn the_verdict_compares_each_account_per_percent_in_its_own_week() {
        let spent = |input: f64, cost: f64| json!({"input": input, "output": 0., "cache_write": 0., "cost_input": cost, "cost_output": 0., "cost_cache_write": 0., "cost_cache_read": 0.});
        let a = account("a", "claude", json!([{}, {"inicio_ts": 0., "ate_ts": 10., "bateu_ts": 10., "pct": 100., "uso": spent(600., 6.)}]));
        let b = account("b", "codex", json!([{}, {"inicio_ts": 5., "ate_ts": 20., "bateu_ts": null, "pct": 50., "uso": spent(200., 2.)}]));
        let list = rows(&[&a, &b], 1, true);
        assert_eq!(list.iter().map(|r| r.per_pct()).collect::<Vec<_>>(), vec![Some(0.06), Some(0.04)]);
        let (diff, worst) = verdict(&list).unwrap();
        assert_eq!((diff.round(), worst.id.as_str()), (33., "b"), "b rendeu um terço menos por 1%, mesmo sem bater 100%");
        assert!(verdict(&rows(&[&a], 1, true)).is_none(), "uma conta só não compara");
    }
}
