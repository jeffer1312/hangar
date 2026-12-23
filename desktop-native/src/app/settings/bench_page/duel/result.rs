//! Depois do último voto: a contagem ainda sem nomes, o Revelar e, só então, quem fez cada página e quem a pessoa preferiu.
use super::*;
use super::super::agents::harness_label;
use super::vote::failed_notice;

const THUMB: f32 = 236.;

/// Por que uma página não saiu, em palavras; motivo que este app não conhece sai como veio.
const REASONS: [(&str, &str); 9] = [
    ("page_missing", "bench_duel_reason_missing"),
    ("page_not_file", "bench_duel_reason_not_file"),
    ("page_too_large", "bench_duel_reason_too_large"),
    ("page_not_html", "bench_duel_reason_not_html"),
    ("session_not_closed", "bench_duel_reason_not_closed"),
    ("account_limit", "bench_duel_reason_limit"),
    ("agent_error", "bench_duel_reason_agent"),
    ("setup_error", "bench_duel_reason_setup"),
    ("invalid", "bench_duel_reason_invalid"),
];

fn reason(code: &str) -> String {
    match REASONS.iter().find(|(known, _)| *known == code) {
        Some((_, key)) => tr(key),
        None if code.trim().is_empty() => tr("bench_duel_reason_invalid"),
        None => code.to_owned(),
    }
}

/// Os agentes do resultado com o nome curto da Bancada. Antes de revelar não há nome nenhum, nem que o servidor o mande.
fn names(duel: &Duel) -> Agents {
    if duel.stage != Stage::Revealed { return Agents::default(); }
    let competitors = duel.results.iter().map(|result| {
        let agent = &result.competitor;
        Competitor { id: agent.id.clone(), name: agent.name.clone(), harness: agent.harness.clone(), effort: agent.effort.clone(), ..Default::default() }
    }).collect();
    Agents::of(&RunSummary { competitors, ..Default::default() }, None)
}

fn played(result: &DuelResult) -> bool { result.wins + result.ties + result.losses > 0 }

/// "A, B e C".
fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => fill("bench_cases_and", &[("a", &rest.join(", ")), ("b", last)]),
    }
}

/// Quem a pessoa preferiu, ou o empate no alto. Quem não entrou em duelo nenhum não fica na frente de ninguém.
fn headline(results: &[DuelResult], agents: &Agents, asks: usize) -> String {
    let voted: Vec<&DuelResult> = results.iter().filter(|result| played(result)).collect();
    let Some(best) = voted.iter().map(|result| result.position).min() else { return tr("bench_duel_undecided") };
    let top: Vec<String> = voted.iter().filter(|result| result.position == best).map(|result| agents.name(&result.competitor.id)).collect();
    if let [winner] = top.as_slice() { return fill(if asks == 1 { "bench_duel_won_one" } else { "bench_duel_won_many" }, &[("name", winner)]); }
    if top.len() < results.len() { return fill("bench_duel_top_tied", &[("names", &joined(&top))]); }
    tr(if top.len() == SIDES { "bench_duel_all_tied_four" } else { "bench_duel_all_tied" })
}

/// "1 vitória, 1 empate, 1 derrota": só o que houve.
fn tally(result: &DuelResult) -> String {
    if !played(result) { return tr("bench_duel_no_vote"); }
    [
        (result.wins, "bench_duel_win_one", "bench_duel_win_many"),
        (result.ties, "bench_duel_tie_one", "bench_duel_tie_many"),
        (result.losses, "bench_duel_loss_one", "bench_duel_loss_many"),
    ].into_iter().filter(|(n, ..)| *n > 0).map(|(n, one, many)| counted(n as usize, one, many)).collect::<Vec<_>>().join(", ")
}

/// O gasto do agente em todas as páginas; com parte sem preço, o que se sabe é um mínimo.
fn spent(result: &DuelResult) -> String {
    match result.usd {
        Some(cost) if result.usd_partial => fill("bench_cost_at_least", &[("valor", &usd(cost))]),
        Some(cost) => usd(cost),
        None => "—".to_owned(),
    }
}

impl Hangar {
    /// Todos os votos dados e nenhum nome ainda.
    pub(super) fn render_duel_counted(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(duel) = self.settings_ui.bench.duel.shown().cloned() else { return div().into_any_element() };
        let pages: Vec<String> = duel.asks.iter().find(|ask| !ask.pages.is_empty()).map(|ask| ask.pages.clone()).unwrap_or_default();
        let thumbs: Vec<Div> = pages.iter().zip(["A", "B", "C", "D"]).map(|(page, letter)| self.duel_thumb(Some(page), letter.to_owned(), 220., cx)).collect();
        let ui = &self.settings_ui.bench.duel;
        let busy = ui.action.loading;
        let error = ui.action_error();
        let voted = duel.last_vote().is_some();
        let (title, sub) = if voted { ("bench_duel_votes_in", "bench_duel_votes_in_sub") } else { ("bench_duel_nothing", "bench_duel_no_matches") };
        div().flex().flex_col().items_center().px(px(16.)).pt(px(52.)).pb(px(60.))
            .child(div().text_size(px(26.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).text_center().whitespace_normal().child(tr(title)))
            .child(div().mt(px(6.)).text_size(px(13.)).text_color(theme::muted()).text_center().whitespace_normal().child(tr(sub)))
            .children(failed_notice(&duel).map(|text| div().mt(px(6.)).text_size(px(13.)).text_color(theme::warning_text()).text_center().whitespace_normal().child(text)))
            .child(div().my(px(26.)).flex().flex_wrap().justify_center().gap(px(12.)).children(thumbs))
            .children(error.map(|error| div().mb(px(16.)).child(settings_alert_banner(theme::Alert::Danger, error))))
            .child(choice_button("bench-duel-reveal", true, busy).child(tr("bench_duel_reveal"))
                .on_click(cx.listener(|this, _, _, cx| this.change_duel(reqwest::Method::POST, vec!["reveal".into()], None, cx))))
            .when(voted, |el| el.child(div().mt(px(16.)).text_size(px(13.)).child(quiet_link("bench-duel-review", tr("bench_duel_review_last"), busy)
                .on_click(cx.listener(|this, _, _, cx| this.undo_duel_vote(cx))))))
            .into_any_element()
    }

    /// Quem fez cada página, na ordem do gosto da pessoa.
    pub(super) fn render_duel_result(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(duel) = self.settings_ui.bench.duel.shown().cloned() else { return div().into_any_element() };
        let agents = names(&duel);
        let rows: Vec<Div> = duel.results.iter().enumerate().map(|(ix, result)| {
            let key = SharedString::from(format!("bench-duel-row-{}-{}-{}", duel.run_id, duel.revision, result.competitor.id));
            let t = motion::enter(key, motion::PAGE_REVEAL.after(90 * ix as u64), window, cx);
            motion::rise_in(self.duel_row(&duel, result, &agents, cx), t)
        }).collect();
        let ui = &self.settings_ui.bench.duel;
        let busy = ui.action.loading;
        let error = ui.action_error();
        let revision = duel.revision;
        let again = (!duel.matches.is_empty()).then(|| Button::new("bench-duel-again").outline().label(tr("bench_duel_vote_again")).disabled(busy)
            .on_click(cx.listener(move |this, _, _, cx| this.change_duel(reqwest::Method::POST, vec!["restart".into()], Some(json!({"revision": revision})), cx))));
        div().flex().flex_col()
            .child(div().text_size(px(21.)).font_weight(FontWeight::BOLD).text_color(theme::text()).whitespace_normal().child(headline(&duel.results, &agents, duel.asks.len())))
            .when(duel.asks.len() == 1, |el| el.child(div().mt(px(4.)).max_w(px(640.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr("bench_duel_sample"))))
            .child(div().mt(px(22.)).mb(px(30.)).flex().flex_col().gap(px(12.)).children(rows))
            .children(error.map(|error| div().mb(px(16.)).child(settings_alert_banner(theme::Alert::Danger, error))))
            .child(div().flex().flex_wrap().items_center().gap(px(10.))
                .child(Button::new("bench-duel-see-ranking").primary().label(tr("bench_duel_see_ranking"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings_ui.bench.show_ranking();
                        // O duelo revelado sai da lista do que espera a pessoa.
                        this.load_bench_overview(cx);
                        cx.notify();
                    })))
                .children(again))
            .into_any_element()
    }

    fn duel_row(&mut self, duel: &Duel, result: &DuelResult, agents: &Agents, cx: &mut Context<Self>) -> Div {
        let name = agents.name(&result.competitor.id);
        let voted = played(result);
        let first = voted && result.position == 1;
        let thumb = self.duel_thumb(result.thumb.as_deref(), name.clone(), THUMB, cx);
        let dots = [(result.wins, theme::success()), (result.ties, theme::warning()), (result.losses, theme::faint().opacity(0.5))].into_iter()
            .flat_map(|(n, color)| (0..n).map(move |_| div().w(px(22.)).h(px(7.)).rounded(px(4.)).bg(color)));
        let missing = result.failed.iter().map(|page| {
            let title = ask_title(&page.ask, duel.ask(&page.ask).map_or("", |ask| ask.title.as_str()));
            let why = reason(&page.reason);
            div().text_size(px(12.5)).text_color(theme::warning_text()).whitespace_normal().child(if title.is_empty() { why } else { format!("{title}: {why}") })
        });
        let number = |label: &str, value: String| div().flex().justify_end().gap(px(4.)).child(tr(label)).child(div().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(value));
        div().flex().flex_wrap().items_center().gap_x(px(20.)).gap_y(px(12.)).px(px(18.)).py(px(14.)).rounded(px(14.)).border_1()
            .border_color(if first { theme::accent().opacity(0.5) } else { theme::settings_card_border() })
            .bg(theme::settings_card())
            .when(first, |el| el.bg(theme::accent().opacity(0.08)))
            .child(div().w(px(44.)).flex_shrink_0().text_center().text_size(px(30.)).font_weight(FontWeight::BOLD)
                .text_color(if first { theme::accent_text() } else { theme::faint() }).child(if voted { result.position.to_string() } else { "—".to_owned() }))
            .child(thumb)
            .child(div().flex_1().min_w(px(220.)).flex().flex_col().gap(px(10.))
                .child(div().flex().items_center().gap(px(10.)).child(chrome::provider_glyph(&result.competitor.harness, 30.))
                    .child(div().flex_1().min_w_0().flex().flex_col()
                        .child(div().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(name))
                        .child(div().truncate().text_size(px(12.5)).text_color(theme::faint()).child(harness_label(&result.competitor.harness).to_owned()))))
                .child(div().flex().flex_wrap().items_center().gap(px(5.)).children(dots)
                    .child(div().when(voted, |el| el.ml(px(6.))).text_size(px(13.)).text_color(theme::muted()).child(tally(result))))
                .children(missing))
            .child(div().ml_auto().flex_shrink_0().flex().flex_col().gap(px(4.)).text_size(px(13.)).text_color(theme::muted())
                .child(number("bench_duel_time", result.agent_s.map_or_else(|| "—".to_owned(), elapsed)))
                .child(number("bench_duel_cost", spent(result))))
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{headline, names, reason, spent, tally};
    use crate::api::bench_duel::{Duel, DuelAgent, DuelResult, Stage};

    fn result(name: &str, position: u32, [wins, ties, losses]: [u32; 3]) -> DuelResult {
        DuelResult { competitor: DuelAgent { id: name.to_lowercase(), name: name.into(), harness: "claude".into(), ..Default::default() }, position, wins, ties, losses, ..Default::default() }
    }

    fn said(results: Vec<DuelResult>, asks: usize) -> String {
        crate::i18n::english_in_this_thread(false);
        let duel = Duel { stage: Stage::Revealed, results, ..Default::default() };
        headline(&duel.results, &names(&duel), asks)
    }

    #[test]
    fn the_headline_names_who_was_preferred_or_the_tie() {
        assert_eq!(said(vec![result("Um", 1, [3, 0, 0]), result("Dois", 2, [0, 0, 3])], 1), "Você preferiu a página do Um.");
        assert_eq!(said(vec![result("Um", 1, [3, 0, 0]), result("Dois", 2, [0, 0, 3])], 2), "Você preferiu as páginas do Um.");
        assert_eq!(said(vec![result("Um", 1, [2, 0, 1]), result("Dois", 1, [2, 0, 1]), result("Tres", 1, [2, 0, 1]), result("Quatro", 4, [0, 0, 3])], 1), "Empate em primeiro: Um, Dois e Tres.");
        assert_eq!(said(["Um", "Dois", "Tres", "Quatro"].map(|name| result(name, 1, [0, 3, 0])).to_vec(), 1), "Deu empate entre os quatro.");
    }

    /// Quem não entregou página não duelou: não vence nem empata com quem foi votado.
    #[test]
    fn an_agent_outside_the_vote_never_leads() {
        assert_eq!(said(vec![result("Fora", 1, [0; 3]), result("Um", 1, [1, 0, 0]), result("Dois", 2, [0, 0, 1])], 1), "Você preferiu a página do Um.");
        assert_eq!(said(vec![result("Fora", 1, [0; 3]), result("Outro", 1, [0; 3])], 1), "Não houve duelo entre os agentes, então ninguém ficou na frente.");
    }

    #[test]
    fn the_tally_lists_only_what_happened_with_the_right_plural() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(tally(&result("Um", 1, [1, 1, 1])), "1 vitória, 1 empate, 1 derrota");
        assert_eq!(tally(&result("Um", 1, [2, 0, 4])), "2 vitórias, 4 derrotas");
        assert_eq!(tally(&result("Um", 1, [0; 3])), "não entrou em nenhum duelo");
    }

    /// Mesmo que uma resposta trouxesse os agentes antes da hora, a tela não teria nome para mostrar.
    #[test]
    fn no_name_comes_out_before_the_reveal() {
        for stage in [Stage::Voting, Stage::Counted] {
            let duel = Duel { stage, results: vec![result("Um", 1, [3, 0, 0])], ..Default::default() };
            assert!(names(&duel).0.is_empty(), "{stage:?}");
        }
        assert_eq!(names(&Duel { stage: Stage::Revealed, results: vec![result("Um", 1, [3, 0, 0])], ..Default::default() }).name("um"), "Um");
    }

    #[test]
    fn unknown_reasons_and_prices_are_shown_not_hidden() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(reason("page_missing"), "não entregou a página");
        assert_eq!(reason("algo_novo"), "algo_novo");
        assert_eq!(spent(&DuelResult::default()), "—");
        let partial = DuelResult { usd: Some(2.), usd_partial: true, ..Default::default() };
        assert_eq!(spent(&partial), crate::i18n::tr("bench_cost_at_least").replace("{valor}", &super::usd(2.)));
    }
}
