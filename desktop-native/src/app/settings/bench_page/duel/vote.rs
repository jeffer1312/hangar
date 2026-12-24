//! A votação às cegas: duas páginas do mesmo pedido, o voto por botão ou pelas teclas A, B e E, e o próximo duelo. O voto
//! só conta quando o servidor confirma; a escolhida fica marcada um instante antes de a próxima dupla entrar.
use super::*;
use super::pane::{Changed, Pages, Pane, Source};

/// Quanto tempo o voto aceito fica à vista antes da próxima dupla.
const SHOWN_FOR: Duration = Duration::from_millis(420);

#[derive(Default)]
pub(super) struct VoteUi {
    /// Com ela à vista, duas vagas de página viva estão tomadas.
    pair: Option<Pair>,
    /// O pedido da vez e o HTML já lido das páginas dele.
    pages: (String, Pages),
    phone: bool,
    /// A página ampliada, no lugar das duas.
    solo: Option<Choice>,
    prompt_open: bool,
    /// O foco da votação: é nele que as teclas do voto valem.
    focus: Option<FocusHandle>,
    won: Option<Won>,
}

struct Pair { match_id: String, panes: [Entity<Pane>; 2], _changed: Vec<Subscription> }

/// O voto aceito, à vista, e a votação que veio com ele.
struct Won { seq: u64, choice: Choice, next: Duel }

impl VoteUi {
    /// Outro duelo na tela; os painéis do anterior saem no próximo desenho.
    pub(super) fn reset(&mut self) { (self.solo, self.prompt_open, self.won) = (None, false, None); }

    pub(super) fn holding(&self) -> bool { self.won.is_some() }
}

impl DuelUi {
    /// O voto aceito já foi visto: a votação que veio com ele entra. `seq` é o da espera; sem ele, entra já.
    pub(super) fn settle(&mut self, seq: Option<u64>) {
        if seq.is_some_and(|seq| self.vote.won.as_ref().is_none_or(|won| won.seq != seq)) { return; }
        let Some(won) = self.vote.won.take() else { return };
        self.adopt(won.next);
    }

    /// O servidor aceitou o voto. `true` quando ele fica à vista antes de avançar.
    fn voted(&mut self, seq: u64, choice: Choice, next: Duel, still: bool) -> bool {
        self.action.finish(seq, Ok(()));
        self.vote.won = Some(Won { seq, choice, next });
        if still { self.settle(Some(seq)); }
        !still
    }
}

/// O voto que a tecla dá. Com texto sendo escrito, ou com Ctrl, Alt ou Cmd, a tecla não é da votação.
fn vote_key(key: &str, modifiers: &Modifiers, typing: bool) -> Option<Choice> {
    if typing || modifiers.control || modifiers.alt || modifiers.platform { return None; }
    match key.to_lowercase().as_str() { "a" => Some(Choice::A), "b" => Some(Choice::B), "e" => Some(Choice::Tie), _ => None }
}

/// Dá para votar: as duas páginas na tela e nenhum voto a caminho.
fn can_vote(ready: [bool; 2], busy: bool) -> bool { ready == [true, true] && !busy }

/// O pedido em uma linha: o pronto pelo título, o escrito pela pessoa como dela.
fn ask_line(ask: &crate::api::bench_duel::DuelAsk) -> String {
    if ask.id == OWN_ASK { tr("bench_duel_own_label") } else { fill("bench_duel_ask_line", &[("title", &ask_title(&ask.id, &ask.title))]) }
}

/// Uma página que não ficou pronta, ou várias.
pub(super) fn failed_notice(duel: &Duel) -> Option<String> {
    let n = duel.failed() as usize;
    (n > 0).then(|| counted(n, "bench_duel_failed_one", "bench_duel_failed"))
}

/// Apaga o que está embaixo na direção do cartão. A página viva é uma textura, que não segue o `opacity` do elemento.
pub(crate) fn veil(amount: f32) -> Div { div().absolute().inset_0().bg(theme::settings_card().opacity(amount)) }

/// O cartão de um lado do duelo: a letra, a ação e a página. `mark`: escolhida (acesa) ou preterida (apagada); sem voto,
/// nenhuma das duas. `key` separa a transição de um duelo da do seguinte.
pub(crate) fn side_card(key: &str, letter: &'static str, mark: Option<bool>, action: Option<AnyElement>, page: impl IntoElement, window: &mut Window, cx: &App) -> Div {
    let mut level = |what: &str, on: bool| glide(SharedString::from(format!("bench-duel-{what}-{key}-{letter}")), if on { 1. } else { 0. }, motion::PAGE_TOGGLE, window, cx);
    let (lit, dim) = (level("win", mark == Some(true)), level("lose", mark == Some(false)));
    div().flex_1().min_w_0().flex().flex_col().overflow_hidden().rounded(px(16.)).border_1().bg(theme::settings_card())
        .border_color(if mark == Some(true) { theme::success() } else { theme::border_strong() })
        .when(lit > 0., |el| el.shadow(vec![BoxShadow { color: theme::success().opacity(lit), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(2. * lit), inset: false }]))
        // A página tem os cantos retos: a folga embaixo a deixa dentro da curva do cartão.
        .pb(px(10.))
        .child(div().opacity(1. - 0.62 * dim).flex().items_center().gap(px(10.)).px(px(12.)).py(px(9.)).border_b_1().border_color(theme::border())
            .child(div().size(px(30.)).flex_shrink_0().rounded(px(9.)).bg(theme::text()).flex().items_center().justify_center()
                .text_size(px(15.)).font_weight(FontWeight::BOLD).text_color(theme::settings_card()).child(letter))
            .child(div().flex_1())
            .children(action))
        .child(div().relative().child(page).when(dim > 0., |el| el.child(veil(0.62 * dim))))
}

impl Hangar {
    /// Os dois motores caem, e as vagas voltam para as páginas da conversa.
    pub(super) fn release_duel_panes(&mut self, cx: &mut Context<Self>) {
        #[cfg(not(target_os = "linux"))]
        let _ = cx;
        let vote = &mut self.settings_ui.bench.duel.vote;
        if vote.pair.is_none() { return; }
        #[cfg(target_os = "linux")]
        crate::browser::Engine::hold_pages_idle(cx);
        (vote.pair, vote.pages) = (None, Default::default());
        if self.pages.live() { for _ in 0..2 { self.pages.unpin(); } }
    }

    /// As duas páginas do duelo da vez, uma em cada painel.
    fn ensure_duel_panes(&mut self, duel: &Duel, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let pair = &duel.matches[ix];
        let shown = &self.settings_ui.bench.duel.vote.pair;
        if shown.as_ref().is_some_and(|shown| shown.match_id == pair.id) { return; }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let first = shown.is_none();
        let live = self.pages.live();
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if live && first { for _ in 0..2 { self.pin_page_slot(cx); } }
        let runtime = self.runtime.clone();
        let vote = &mut self.settings_ui.bench.duel.vote;
        // Ampliada, a outra não desenha e nunca ficaria pronta.
        vote.solo = None;
        if vote.pages.0 != pair.ask { vote.pages = (pair.ask.clone(), Pages::default()); }
        let pages = vote.pages.1.clone();
        let phone = vote.phone;
        let focus = vote.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        let panes = [(&pair.a, "bench_duel_page_a"), (&pair.b, "bench_duel_page_b")].map(|(page, label)| Pane::new(Source {
            api: api.clone(), runtime: runtime.clone(), window: window.window_handle(), run: duel.run_id.clone(), page: page.clone(), pages: pages.clone(), label: tr(label), live, phone, back: focus.clone(),
        }, window, cx));
        let changed = panes.iter().map(|pane| cx.subscribe(pane, |_, _, _: &Changed, cx| cx.notify())).collect();
        self.settings_ui.bench.duel.vote.pair = Some(Pair { match_id: pair.id.clone(), panes, _changed: changed });
        // As teclas valem assim que a dupla entra, menos com a pessoa escrevendo noutro lugar.
        if self.search_focused(window, cx) || window.has_active_dialog(cx) { return; }
        window.defer(cx, move |window, cx| window.focus(&focus, cx));
    }

    fn cast_duel_vote(&mut self, choice: Choice, cx: &mut Context<Self>) {
        let ui = &self.settings_ui.bench.duel;
        let (Some(duel), Some(pair)) = (ui.shown(), &ui.vote.pair) else { return };
        let ready = [0, 1].map(|side| pair.panes[side].read(cx).ready());
        let Some(id) = duel.next_match().map(|ix| duel.matches[ix].id.clone()) else { return };
        if !can_vote(ready, ui.action.loading || ui.vote.holding()) || pair.match_id != id { return; }
        self.send_duel(reqwest::Method::PUT, vec!["votes".into(), id], Some(json!({"choice": choice})), cx, move |this, seq, answer, cx| {
            let still = cx.reduce_motion();
            let ui = &mut this.settings_ui.bench.duel;
            match answer {
                Ok(next) => if ui.voted(seq, choice, next, still) {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(SHOWN_FOR).await;
                        let _ = this.update(cx, |this, cx| { this.settings_ui.bench.duel.settle(Some(seq)); cx.notify(); });
                    }).detach();
                },
                Err(refusal) => if let Some(text) = ui.refused(seq, *refusal) { this.settings_ui.bench.toast.show(text, cx); },
            }
            cx.notify();
        });
    }

    fn enlarge_duel_page(&mut self, side: Option<Choice>, cx: &mut Context<Self>) {
        let vote = &mut self.settings_ui.bench.duel.vote;
        vote.solo = side;
        if let (Some(side), Some(pair)) = (side, &vote.pair) { pair.panes[usize::from(side == Choice::A)].read(cx).hide(); }
        cx.notify();
    }

    fn duel_devices(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let phone = self.settings_ui.bench.duel.vote.phone;
        seg([(false, "bench-duel-computer", "bench_duel_computer"), (true, "bench-duel-phone", "bench_duel_phone")].into_iter().map(|(value, id, key)| {
            seg_option(SharedString::from(id), tr(key), phone == value, false, window, cx).on_click(cx.listener(move |this, _, _, cx| {
                let vote = &mut this.settings_ui.bench.duel.vote;
                vote.phone = value;
                if let Some(pair) = &vote.pair { for pane in pair.panes.clone() { pane.update(cx, |pane, cx| pane.set_phone(value, cx)); } }
                cx.notify();
            })).into_any_element()
        }).collect())
    }

    /// Um lado do duelo: a letra, o Ampliar e a página.
    fn duel_side(&self, side: Choice, id: &str, pane: Entity<Pane>, waiting: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let vote = &self.settings_ui.bench.duel.vote;
        let (won, solo) = (vote.won.as_ref().map(|won| won.choice), vote.solo.is_some());
        // No empate as duas ganham o contorno.
        let mark = won.map(|choice| choice == side || choice == Choice::Tie);
        let (letter, button) = if side == Choice::A { ("A", "bench-duel-enlarge-a") } else { ("B", "bench-duel-enlarge-b") };
        let enlarge = press(button, Look::Plain).disabled(waiting && !solo).when(waiting && !solo, |el| el.opacity(0.5))
            .accessibility_label(if solo { tr("bench_duel_both") } else { fill("bench_duel_enlarge_page", &[("page", letter)]) })
            .child(tr(if solo { "bench_duel_both" } else { "bench_duel_enlarge" }))
            .on_click(cx.listener(move |this, _, _, cx| this.enlarge_duel_page((!solo).then_some(side), cx)));
        side_card(id, letter, mark, Some(enlarge.into_any_element()), pane, window, cx)
    }

    pub(super) fn render_duel_voting(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some((duel, ix)) = self.settings_ui.bench.duel.shown().and_then(|duel| Some((duel.clone(), duel.next_match()?))) else { return div().into_any_element() };
        self.ensure_duel_panes(&duel, ix, window, cx);
        let ui = &self.settings_ui.bench.duel;
        let vote = &ui.vote;
        let (Some(pair), Some(focus)) = (&vote.pair, vote.focus.clone()) else { return note(tr("loading")).into_any_element() };
        let panes = pair.panes.clone();
        let (solo, open) = (vote.solo, vote.prompt_open);
        let busy = ui.action.loading || vote.holding();
        let ready = [0, 1].map(|side| panes[side].read(cx).ready());
        let waiting = panes.iter().any(|pane| pane.read(cx).loading());
        let locked = !can_vote(ready, busy);
        let live = self.pages.live();
        let seen = duel.again;
        let error = ui.action_error();
        let ask = duel.ask(&duel.matches[ix].ask).cloned().unwrap_or_default();
        let place = fill("bench_duel_place", &[("n", &(ix + 1).to_string()), ("total", &duel.matches.len().to_string())]);

        let prompt = Press::new("bench-duel-prompt").selected(open).flex().items_center().gap(px(5.)).text_size(px(13.)).text_color(theme::muted()).cursor_pointer()
            .hover(|s| s.text_color(theme::text())).focus_visible(|s| s.text_color(theme::accent_text()))
            .child(div().min_w_0().truncate().child(ask_line(&ask)))
            .child(chrome::small_icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }, 13., theme::muted()))
            .on_click(cx.listener(|this, _, _, cx| { let vote = &mut this.settings_ui.bench.duel.vote; vote.prompt_open = !vote.prompt_open; cx.notify(); }));
        let sides = solo.map(|shown| seg([(Choice::A, "bench-duel-solo-a", "bench_duel_page_a"), (Choice::B, "bench-duel-solo-b", "bench_duel_page_b")].into_iter().map(|(side, id, key)| {
            seg_option(SharedString::from(id), tr(key), shown == side, false, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.enlarge_duel_page(Some(side), cx))).into_any_element()
        }).collect()));
        let head = div().flex().flex_wrap().items_center().gap(px(16.)).mb(px(14.))
            .child(div().flex_1().min_w(px(260.)).flex().flex_col().items_start().gap(px(2.))
                .child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_duel_which"))).child(prompt))
            .child(div().flex().items_center().gap(px(10.)).children(sides).child(self.duel_devices(window, cx)));
        let notices: Vec<Div> = [
            error.map(|text| (theme::Alert::Danger, text)),
            failed_notice(&duel).map(|text| (theme::Alert::Warning, text)),
            seen.then(|| (theme::Alert::Info, tr("bench_duel_seen"))),
            (!live).then(|| (theme::Alert::Info, tr("bench_duel_static"))),
        ].into_iter().flatten().map(|(kind, text)| settings_alert_banner(kind, text)).collect();
        let steps = div().id("bench-duel-steps").role(Role::ProgressIndicator).aria_label(place.clone()).flex().gap(px(4.)).mb(px(18.)).children((0..duel.matches.len()).map(|at| {
            div().flex_1().h(px(4.)).rounded(px(2.)).bg(match at.cmp(&ix) {
                std::cmp::Ordering::Less => theme::accent(),
                std::cmp::Ordering::Equal => theme::accent().opacity(0.44),
                std::cmp::Ordering::Greater => theme::border(),
            })
        }));
        let id = duel.matches[ix].id.clone();
        let [a, b] = panes;
        let mut cards = Vec::new();
        if solo != Some(Choice::B) { cards.push(self.duel_side(Choice::A, &id, a, waiting, window, cx)); }
        if solo != Some(Choice::A) { cards.push(self.duel_side(Choice::B, &id, b, waiting, window, cx)); }
        let choice = |id: &'static str, key: &str, value: Choice, cx: &mut Context<Self>| choice_button(id, value != Choice::Tie, locked).child(tr(key))
            .on_click(cx.listener(move |this, _, _, cx| this.cast_duel_vote(value, cx)));
        let undo = duel.last_vote.is_some().then(|| quiet_link("bench-duel-undo", tr("bench_duel_undo"), busy).on_click(cx.listener(|this, _, _, cx| this.undo_duel_vote(cx))));
        div().id("bench-duel-vote").flex().flex_col().track_focus(&focus).role(Role::Group).aria_label(tr("bench_duel_which"))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                // Tecla segurada votaria também na dupla seguinte.
                if event.is_held { return; }
                let typing = this.settings_ui.bench.duel.vote.pair.as_ref().is_some_and(|pair| pair.panes.iter().any(|pane| pane.read(cx).dialog_open()));
                let Some(choice) = vote_key(&event.keystroke.key, &event.keystroke.modifiers, typing) else { return };
                cx.stop_propagation();
                this.cast_duel_vote(choice, cx);
            }))
            .child(head)
            .when(open, |el| el.child(div().max_w(px(900.)).mb(px(16.)).px(px(16.)).py(px(13.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::inset())
                .text_size(px(14.)).text_color(theme::body_text()).whitespace_normal().child(ask.prompt.clone())))
            .when(!notices.is_empty(), |el| el.child(div().flex().flex_col().gap(px(8.)).mb(px(14.)).children(notices)))
            .child(steps)
            .child(div().flex().items_start().gap(px(18.)).children(cards))
            .child(div().mt(px(18.)).flex().gap(px(12.))
                .child(choice("bench-duel-a", "bench_duel_a_wins", Choice::A, cx).flex_1())
                .child(choice("bench-duel-tie", "bench_duel_tie", Choice::Tie, cx))
                .child(choice("bench-duel-b", "bench_duel_b_wins", Choice::B, cx).flex_1()))
            .child(div().mt(px(12.)).flex().flex_wrap().justify_center().gap(px(4.)).text_size(px(12.)).text_color(theme::faint())
                .child(format!("{place} · {}", tr(if ready == [true, true] { "bench_duel_keys" } else { "bench_duel_wait_pages" })))
                .when_some(undo, |el, undo| el.child("·").child(undo)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{ask_line, can_vote, failed_notice, vote_key};
    use super::super::DuelUi;
    use crate::api::bench_duel::{Choice, Duel, DuelAsk, Match, Stage};
    use gpui_kit::Modifiers;

    #[test]
    fn the_keys_vote_only_outside_a_field() {
        let plain = Modifiers::default();
        assert_eq!(["a", "B", "e", "x"].map(|key| vote_key(key, &plain, false)), [Some(Choice::A), Some(Choice::B), Some(Choice::Tie), None]);
        assert_eq!(vote_key("a", &plain, true), None, "escrevendo num campo da página");
        assert_eq!(vote_key("a", &Modifiers { control: true, ..Default::default() }, false), None, "Ctrl+A é selecionar tudo");
    }

    #[test]
    fn a_page_that_did_not_load_blocks_the_vote() {
        assert!(can_vote([true, true], false));
        assert!(!can_vote([true, false], false) && !can_vote([false, true], false));
        assert!(!can_vote([true, true], true), "outro voto a caminho");
    }

    /// O voto aceito fica à vista e só então a próxima dupla entra; com movimento reduzido, entra na hora.
    #[test]
    fn the_next_pair_waits_for_the_accepted_vote_to_be_seen() {
        let duel = |revision, votes: [Option<Choice>; 2]| Duel { run_id: "r1".into(), stage: Stage::Voting, revision,
            matches: votes.into_iter().enumerate().map(|(ix, vote)| Match { id: format!("m{ix}"), vote, ..Default::default() }).collect(), ..Default::default() };
        let mut ui = DuelUi::default();
        ui.open(Some("r1".into()));
        ui.adopt(duel(1, [None, None]));
        let seq = ui.action.start();
        assert!(ui.voted(seq, Choice::A, duel(2, [Some(Choice::A), None]), false));
        assert_eq!((ui.vote.holding(), ui.shown().unwrap().next_match()), (true, Some(0)));
        ui.settle(Some(seq + 1));
        assert!(ui.vote.holding(), "a espera de outro voto não solta este");
        ui.settle(Some(seq));
        assert_eq!((ui.vote.holding(), ui.shown().unwrap().next_match()), (false, Some(1)));
        let seq = ui.action.start();
        assert!(!ui.voted(seq, Choice::Tie, duel(3, [Some(Choice::A), Some(Choice::Tie)]), true));
        assert_eq!(ui.shown().unwrap().next_match(), None);
    }

    #[test]
    fn the_ask_and_the_missing_pages_read_as_a_sentence() {
        crate::i18n::english_in_this_thread(false);
        let ask = |id: &str, title: &str| DuelAsk { id: id.into(), title: title.into(), ..Default::default() };
        assert_eq!(ask_line(&ask("duel-novo", "Mapa do tesouro")), "Pedido: Mapa do tesouro");
        assert_eq!(ask_line(&ask("duel-own", "Pedido escrito")), "Seu pedido");
        let duel = |failed| Duel { asks: vec![DuelAsk { failed, ..Default::default() }], ..Default::default() };
        assert_eq!(failed_notice(&duel(0)), None);
        assert_eq!(failed_notice(&duel(1)).unwrap(), "1 página não ficou pronta e saiu da votação.");
        assert_eq!(failed_notice(&duel(2)).unwrap(), "2 páginas não ficaram prontas e saíram da votação.");
    }
}
