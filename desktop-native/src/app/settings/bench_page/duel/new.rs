//! Novo duelo: os quatro agentes, os pedidos (prontos ou um escrito na hora) e quantas páginas e votos isso dá. As
//! escolhas moram no mesmo rascunho do servidor da Nova comparação, cada tela com as suas.
use super::*;
use super::super::agents::AgentsFor;
use super::super::new_run::ASIDE_WIDTH;
use serde_json::Value;

/// Título e resumo de cada pedido pronto no idioma da tela.
const ASK_TEXTS: [(&str, &str, &str); 6] = [
    ("duel-pricing", "bench_duel_ask_pricing", "bench_duel_ask_pricing_brief"),
    ("duel-sales", "bench_duel_ask_sales", "bench_duel_ask_sales_brief"),
    ("duel-signup", "bench_duel_ask_signup", "bench_duel_ask_signup_brief"),
    ("duel-festival", "bench_duel_ask_festival", "bench_duel_ask_festival_brief"),
    ("duel-booking", "bench_duel_ask_booking", "bench_duel_ask_booking_brief"),
    ("duel-delivery", "bench_duel_ask_delivery", "bench_duel_ask_delivery_brief"),
];

/// O título do pedido; um que este app não conhece fica com o texto do servidor.
pub(in crate::app::settings::bench_page) fn ask_title(id: &str, server: &str) -> String {
    ASK_TEXTS.iter().find(|(known, ..)| *known == id).map_or_else(|| server.to_owned(), |(_, title, _)| tr(title))
}

fn ask_brief(ask: &Ask) -> String {
    ASK_TEXTS.iter().find(|(known, ..)| *known == ask.id).map_or_else(|| ask.brief.clone(), |(.., brief)| tr(brief))
}

/// Os pedidos que entram no duelo, os prontos na ordem do servidor. O próprio só conta depois de escrito.
fn chosen_asks(choice: &DuelChoice, asks: &[Ask]) -> Vec<String> {
    let own = choice.asks.iter().any(|id| id == OWN_ASK) && !choice.own.trim().is_empty();
    asks.iter().filter(|ask| choice.asks.contains(&ask.id)).map(|ask| ask.id.clone()).chain(own.then(|| OWN_ASK.to_owned())).collect()
}

/// O que falta para o duelo começar, em palavras.
fn missing(choice: &DuelChoice, asks: &Asks) -> Option<String> {
    let chosen = chosen_asks(choice, &asks.asks);
    if choice.competitors.iter().collect::<HashSet<_>>().len() != SIDES || choice.competitors.len() != SIDES { return Some(tr("bench_duel_pick_agents")); }
    if chosen.is_empty() { return Some(tr("bench_duel_pick_ask")); }
    let long = chosen.iter().any(|id| id == OWN_ASK) && choice.own.trim().chars().count() > asks.own_max_chars as usize;
    long.then(|| fill("bench_duel_own_long", &[("max", &asks.own_max_chars.to_string())]))
}

/// O corpo do `POST duels`. O `request_id` é o do rascunho, o mesmo a cada clique até o duelo começar.
fn start_body(request_id: Option<&str>, choice: &DuelChoice, asks: &Asks) -> Option<Value> {
    if missing(choice, asks).is_some() { return None; }
    let chosen = chosen_asks(choice, &asks.asks);
    let own = chosen.iter().any(|id| id == OWN_ASK);
    let mut body = json!({"request_id": request_id?, "competitors": choice.competitors, "asks": chosen});
    if own { body["own"] = json!(choice.own.trim()); }
    Some(body)
}

/// O que o cartão ao lado diz: as páginas, quantos pedidos cada agente faz e os duelos que a pessoa vai votar.
fn sizes(n: usize) -> [String; 3] {
    [
        counted(n * SIDES, "bench_duel_pages_one", "bench_duel_pages_many"),
        counted(n, "bench_duel_each_one", "bench_duel_each_many").replace("{agents}", &SIDES.to_string()),
        counted(n * MATCHES_PER_ASK, "bench_duel_votes_ahead_one", "bench_duel_votes_ahead_many"),
    ]
}

impl Hangar {
    fn load_duel_asks(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let ui = &mut self.settings_ui.bench.duel;
        ui.asks_for = Some(self.connection);
        let seq = ui.asks.start();
        self.server_get(vec!["bench".into(), "duels".into(), "asks".into()], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| duel_failure(&e)).and_then(|v| serde_json::from_value::<Asks>(v).map_err(|_| tr("invalid_response")));
            this.settings_ui.bench.duel.asks.finish(seq, result);
            cx.notify();
        });
    }

    fn edit_duel(&mut self, change: impl FnOnce(&mut DuelChoice), cx: &mut Context<Self>) {
        let bench = &mut self.settings_ui.bench;
        let seq = bench.new_run.edit_duel(bench.overview.ok(), bench.duel.ready_asks(), change);
        self.save_bench_choice_later(seq, cx);
    }

    /// O campo do pedido escrito, com o texto do rascunho.
    fn ensure_own_ask(&mut self, own: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        let input = match &self.settings_ui.bench.duel.own {
            Some((input, _)) => input.clone(),
            None => {
                let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 12).placeholder(tr("bench_duel_own_placeholder")));
                let changed = cx.subscribe_in(&input, window, |this: &mut Self, input, event: &InputEvent, _, cx| if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    // O texto posto pela tela também avisa: só o digitado muda a escolha.
                    if this.settings_ui.bench.duel_choice().own != text { this.edit_duel(move |choice| choice.own = text, cx); }
                });
                self.settings_ui.bench.duel.own = Some((input.clone(), changed));
                input
            }
        };
        if input.read(cx).value().to_string() != own { input.update(cx, |input, cx| input.set_value(own.to_owned(), window, cx)); }
        input
    }

    /// Começar: já havendo rodada (aqui ou noutro aparelho), a tela vai para ela.
    fn start_bench_duel(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let bench = &mut self.settings_ui.bench;
        if bench.duel.start.loading || bench.new_run.agents.busy() { return; }
        let choice = bench.duel_choice();
        let Some(body) = bench.duel.asks.ok().and_then(|asks| start_body(bench.new_run.duel_request(), &choice, asks)) else { return };
        let seq = bench.duel.start.start();
        self.bench_send(reqwest::Method::POST, &["bench", "duels"], Some(body), cx, move |this: &mut Self, result, cx| {
            let bench = &mut this.settings_ui.bench;
            let running = result.as_ref().err().is_some_and(|error| error.code.as_deref() == Some("bench_run_active"));
            let started = result.as_ref().ok().map(|run| run["run_id"].as_str().map(str::to_owned));
            let result = if running { Ok(()) } else { result.map(|_| ()).map_err(|e| duel_failure(&e)) };
            if !bench.duel.start.finish(seq, result) { return; }
            let text = match started {
                Some(Some(id)) => { bench.open_duel(Some(id)); "bench_duel_started" }
                Some(None) => { bench.show_live(None); "bench_duel_started" }
                None if running => { bench.show_live(None); "bench_new_already_running" }
                None => { cx.notify(); return; }
            };
            bench.toast.show(tr(text), cx);
            // O rascunho girou o `request_id` para o próximo duelo.
            this.load_bench_draft(cx);
            this.load_bench_overview(cx);
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn render_duel_new(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let connection = self.connection;
        self.ensure_bench_draft(cx);
        if self.settings_ui.bench.duel.asks_for != Some(connection) { self.load_duel_asks(cx); }
        let bench = &self.settings_ui.bench;
        if bench.new_run.competitors_for.as_ref().is_none_or(|(at, _)| *at != connection) {
            let suite = bench.new_run.current(bench.overview.ok()).map(|choice| choice.suite).unwrap_or_default();
            self.load_bench_competitors(suite, cx);
        }
        let top = div().flex().flex_col().child(self.duel_views(window, cx)).children(self.duels_waiting(server, cx));
        let draft = &self.settings_ui.bench.new_run.draft;
        if draft.ok().is_none() {
            return match draft.failed() {
                Some(error) => top.child(settings_alert_banner(theme::Alert::Danger, error)).child(div().mt(px(16.)).flex().child(self.bench_retry("bench-retry-duel-draft", cx))),
                None => top.child(note(tr("loading"))),
            }.into_any_element();
        }
        // A escolha padrão sai das duas listas: mexer nela antes de chegarem gravaria menos agentes ou nenhum pedido.
        let bench = &self.settings_ui.bench;
        if bench.duel.asks.ok().is_none() || bench.new_run.competitors.ok().is_none() {
            return match bench.duel.asks.failed().or_else(|| bench.new_run.competitors.failed()) {
                Some(error) => top.child(settings_alert_banner(theme::Alert::Danger, error)).child(div().mt(px(16.)).flex().child(self.bench_retry("bench-retry-duel-lists", cx))),
                None => top.child(note(tr("loading"))),
            }.into_any_element();
        }
        let choice = self.settings_ui.bench.duel_choice();
        self.ensure_bench_agents(&choice.competitors, window, cx);
        let own = self.ensure_own_ask(&choice.own, window, cx);
        let left = self.duel_choices(&choice, own, cx);
        let right = self.duel_summary(server, &choice, cx);
        top.child(div().flex().flex_wrap().items_start().gap(px(32.))
            .child(left.flex_1().min_w(px(420.))).child(right.w(px(ASIDE_WIDTH)).flex_shrink_0())).into_any_element()
    }

    /// Os duelos que esperam a pessoa, no alto da tela: votar no resto ou retomar o que parou.
    fn duels_waiting(&self, server: &str, cx: &mut Context<Self>) -> Option<Div> {
        let bench = &self.settings_ui.bench;
        let asks = bench.duel.ready_asks();
        let cards: Vec<Div> = bench.waiting_duels(server).into_iter().map(|duel| {
            let titles = duel.asks.iter().map(|title| asks.iter().find(|ask| &ask.title == title).map_or_else(|| title.clone(), |ask| ask_title(&ask.id, &ask.title))).collect::<Vec<_>>().join(", ");
            let (title, text, button) = match duel.stage {
                Stage::Voting => ("bench_duel_votes_left", Some("bench_duel_names_later"), if duel.voted == 0 { "bench_duel_vote_now" } else { "bench_duel_vote_more" }),
                Stage::Counted => ("bench_duel_votes_in", Some("bench_duel_votes_in_sub"), "bench_duel_see"),
                _ => ("bench_duel_halted", None, "bench_duel_open"),
            };
            let progress = (duel.stage == Stage::Voting && duel.voted > 0).then(|| fill("bench_duel_votes_done", &[("n", &duel.voted.to_string()), ("total", &duel.total.to_string())]));
            let line = [Some(titles).filter(|t| !t.is_empty()), progress].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let id = duel.run_id.clone();
            bench_card().flex_row().flex_wrap().items_center().gap(px(16.)).px(px(18.)).py(px(14.))
                .child(div().flex_1().min_w(px(260.)).flex().flex_col().gap(px(3.))
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr(title)))
                    .children(text.map(|text| note(tr(text))))
                    .when(!line.is_empty(), |el| el.child(div().text_size(px(12.5)).text_color(theme::faint()).whitespace_normal().child(line))))
                .child(Button::new(SharedString::from(format!("bench-duel-open-{id}"))).primary().label(tr(button))
                    .on_click(cx.listener(move |this, _, _, cx| { this.settings_ui.bench.open_duel(Some(id.clone())); cx.notify(); })))
        }).collect();
        (!cards.is_empty()).then(|| div().mb(px(24.)).flex().flex_col().gap(px(10.)).children(cards))
    }

    fn duel_choices(&self, choice: &DuelChoice, own: Entity<TextareaState>, cx: &mut Context<Self>) -> Div {
        let bench = &self.settings_ui.bench;
        // Uma releitura que falhou não tira a lista da tela, mas aparece.
        let stale = bench.new_run.competitors.failed().or_else(|| bench.duel.asks.failed());
        let retry = stale.is_some().then(|| div().flex().child(self.bench_retry("bench-retry-duel-lists", cx)));
        let own_on = choice.asks.iter().any(|id| id == OWN_ASK);
        let ready = bench.duel.ready_asks().iter().map(|ask| (ask.id.clone(), ask_title(&ask.id, &ask.title), ask_brief(ask)));
        let cards: Vec<Press> = ready.chain([(OWN_ASK.to_owned(), tr("bench_duel_own"), tr("bench_duel_own_brief"))]).map(|(id, title, brief)| {
            let on = choice.asks.contains(&id);
            let field = own.clone();
            ask_card(&id, on, title, brief).on_click(cx.listener(move |this, _, window, cx| {
                let id = id.clone();
                let writing = !on && id == OWN_ASK;
                this.edit_duel(move |choice| if on { choice.asks.retain(|known| *known != id) } else { choice.asks.push(id) }, cx);
                if writing { field.update(cx, |field, cx| field.focus(window, cx)); }
            }))
        }).collect();
        // A última linha da grade não estica os cartões que sobram.
        let fillers = (0..2).map(|_| div().flex_1().min_w(px(250.)).h(px(0.)));
        div().flex().flex_col().gap(px(30.))
            .children(bench.new_run.save_failure().map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .children(stale.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .children(retry)
            .child(div().flex().flex_col().gap(px(12.))
                .child(section(tr("bench_new_who"), Some(tr("bench_duel_who_sub"))))
                .child(self.bench_agent_cards(AgentsFor::Duel, &choice.competitors, None, cx)))
            .child(div().flex().flex_col().gap(px(12.))
                .child(section(tr("bench_duel_asks"), Some(tr("bench_duel_asks_sub"))))
                .child(div().flex().flex_wrap().gap_x(px(12.)).gap_y(px(12.)).children(cards).children(fillers))
                .when(own_on, |el| el.child(Textarea::new(&own).aria_label(tr("bench_duel_own_label")))))
    }

    /// O cartão ao lado: quantas páginas, quantos votos e o Começar.
    fn duel_summary(&self, server: &str, choice: &DuelChoice, cx: &mut Context<Self>) -> Div {
        let bench = &self.settings_ui.bench;
        let now = chrono::Utc::now().timestamp() as f64;
        let asks = bench.duel.asks.ok();
        let [pages, each, votes] = sizes(chosen_asks(choice, bench.duel.ready_asks()).len());
        let active = bench.pill(server);
        let no_balance = bench.new_run.no_balance(&choice.competitors, now);
        let body = asks.and_then(|asks| start_body(bench.new_run.duel_request(), choice, asks));
        let sending = bench.duel.start.loading;
        let button = if active.is_some() {
            Button::new("bench-duel-go-live").primary().icon(IconName::Play).label(tr("bench_new_see_live"))
                .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.show_live(None); cx.notify(); }))
        } else {
            Button::new("bench-duel-start").primary().icon(IconName::Play).label(tr("bench_new_start")).disabled(body.is_none() || no_balance || sending || bench.new_run.agents.busy())
                .on_click(cx.listener(|this, _, _, cx| this.start_bench_duel(cx)))
        };
        let (hint, warn) = match active {
            Some(run) => (tr(if run.is_duel() { "bench_duel_one_at_a_time" } else { "bench_new_one_at_a_time" }), false),
            None if no_balance => (tr("bench_new_no_balance"), true),
            None => (asks.and_then(|asks| missing(choice, asks)).unwrap_or_else(|| tr("bench_duel_uses_balance")), false),
        };
        bench_card().px(px(18.)).py(px(18.)).gap(px(14.))
            .child(div().flex().flex_col().gap(px(2.)).child(note(tr("bench_duel_will_create")))
                .child(div().text_size(px(28.)).font_weight(FontWeight::BOLD).text_color(theme::text()).child(pages)).child(note(each)))
            .child(div().h(px(1.)).w_full().bg(theme::border()))
            .child(div().flex().flex_col().gap(px(3.))
                .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_duel_then_vote"))).child(note(votes)))
            .children(bench.duel.start.failed().map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .child(div().flex().flex_col().gap(px(8.)).child(button.w_full().h(px(42.)))
                .child(div().w_full().text_size(px(12.)).text_center().whitespace_normal().text_color(if warn { theme::danger_text() } else { theme::faint() }).child(hint)))
    }
}

/// Um pedido de marcar: a caixa, o título e o resumo.
fn ask_card(id: &str, on: bool, title: String, brief: String) -> Press {
    let accent = theme::accent();
    let (line, hover) = if on { (accent, accent) } else { (theme::border_strong(), theme::faint()) };
    Press::new(SharedString::from(format!("bench-ask-{id}"))).role(Role::CheckBox).aria_toggled(if on { gpui_kit::Toggled::True } else { gpui_kit::Toggled::False }).accessibility_label(title.clone())
        .flex_1().min_w(px(250.)).flex().items_start().gap(px(12.)).px(px(14.)).py(px(13.)).rounded(px(12.)).border_1().border_color(line)
        .bg(if on { accent.opacity(0.08) } else { theme::settings_card() }).cursor_pointer()
        .hover(move |s| s.border_color(hover)).focus_visible(|s| s.border_color(theme::accent_focus()))
        .child(div().mt(px(1.)).size(px(19.)).flex_shrink_0().rounded(px(6.)).border(px(1.5)).border_color(if on { accent } else { theme::border_strong() })
            .when(on, |el| el.bg(accent)).flex().items_center().justify_center()
            .when(on, |el| el.child(svg_icon(ICON_CHECK, 13., theme::on_accent()))))
        .child(div().flex_1().min_w_0().flex().flex_col().items_start().gap(px(1.))
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(title))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(brief)))
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{ASK_TEXTS, ask_title, chosen_asks, missing, sizes, start_body};
    use super::super::super::PageUi;
    use super::super::super::agents::AgentsFor;
    use crate::api::bench::{CompetitorEntry, CompetitorList, NewRunChoice};
    use crate::api::bench_duel::{Ask, Asks, DuelChoice};
    use serde_json::json;

    fn asks() -> Asks {
        Asks { asks: ASK_TEXTS.iter().map(|(id, ..)| Ask { id: (*id).into(), title: (*id).into(), ..Default::default() }).collect(), own_max_chars: 10 }
    }

    fn choice(asks: &[&str], own: &str) -> DuelChoice {
        DuelChoice { competitors: ["a", "b", "c", "d"].map(String::from).to_vec(), asks: asks.iter().map(|id| (*id).to_owned()).collect(), own: own.into() }
    }

    #[test]
    fn four_pages_and_six_votes_per_ask() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(sizes(5), ["20 páginas", "4 agentes, 5 pedidos cada um", "30 duelos de duas páginas. Pode parar e continuar depois."]);
        assert_eq!(sizes(1)[1], "4 agentes, 1 pedido cada um");
    }

    #[test]
    fn the_start_sends_the_asks_in_order_and_the_written_one_only_when_checked() {
        let body = start_body(Some("r"), &choice(&["duel-own", "duel-sales", "duel-pricing", "sumiu"], " agenda "), &asks()).unwrap();
        assert_eq!(body, json!({"request_id": "r", "competitors": ["a", "b", "c", "d"], "asks": ["duel-pricing", "duel-sales", "duel-own"], "own": "agenda"}));
        let body = start_body(Some("r"), &choice(&["duel-sales"], "agenda"), &asks()).unwrap();
        assert!(body.get("own").is_none(), "desmarcado, o texto fica no rascunho e não vai");
        assert_eq!(chosen_asks(&choice(&["duel-own", "duel-sales"], "  "), &asks().asks), ["duel-sales"], "em branco não conta");
        assert_eq!(start_body(None, &choice(&["duel-sales"], ""), &asks()), None, "sem o rascunho lido não há como começar");
    }

    #[test]
    fn what_is_missing_is_said_before_starting() {
        let text = |key: &str| Some(crate::i18n::tr(key));
        assert_eq!(missing(&choice(&[], ""), &asks()), text("bench_duel_pick_ask"));
        assert!(missing(&choice(&["duel-own"], "onze letras"), &asks()).unwrap().contains("10"));
        let mut three = choice(&["duel-sales"], "");
        three.competitors[3] = "a".into();
        assert_eq!(missing(&three, &asks()), text("bench_duel_pick_agents"), "o mesmo agente duas vezes são três");
        assert_eq!(missing(&choice(&["duel-sales"], ""), &asks()), None);
    }

    /// Trocar um agente no duelo não mexe nos da Nova comparação, e a escolha padrão completa os quatro com a lista.
    #[test]
    fn the_agents_of_the_duel_are_not_the_ones_of_the_comparison() {
        let mut page = PageUi::default();
        let entry = |id: &str| CompetitorEntry { id: id.into(), ..Default::default() };
        page.new_run.competitors.set(Ok(CompetitorList { competitors: ["a", "b", "c", "d", "e"].map(entry).to_vec(), ..Default::default() }));
        page.new_run.edit(None, |choice| *choice = NewRunChoice { suite: "s".into(), competitors: vec!["e".into(), "a".into()], ..Default::default() });
        page.duel.asks.set(Ok(asks()));
        assert_eq!(page.duel_choice().competitors, ["e", "a", "b", "c"]);
        assert_eq!(page.duel_choice().asks.len(), 5);
        page.new_run.edit_agents(AgentsFor::Duel, None, &asks().asks, |shown| shown[0] = "d".into());
        assert_eq!(page.duel_choice().competitors, ["d", "a", "b", "c"]);
        assert_eq!(page.new_run.current(None).unwrap().competitors, ["e", "a"]);
    }

    #[test]
    fn an_ask_this_app_does_not_know_keeps_the_text_of_the_server() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(ask_title("duel-pricing", "x"), "Página de preços");
        assert_eq!(ask_title("duel-novo", "Mapa do tesouro"), "Mapa do tesouro");
    }
}
