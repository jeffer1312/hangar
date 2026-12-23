//! A escolha às cegas: todas as respostas lado a lado, páginas e textos juntos, e um voto só. As páginas usam o painel
//! isolado da votação em duplas. Nada aqui liga a letra a um agente.
use super::*;
use super::super::pane::{Common, PAGE_HEIGHT, Pages, Pane, PaneSet, page_devices};

/// Altura da página no cartão; ampliada, a da votação em duplas.
const CARD_PAGE: f32 = 390.;

#[derive(Default)]
pub(super) struct PanesUi {
    set: Option<PaneSet>,
    phone: bool,
    /// A resposta ampliada, no lugar de todas.
    pub(super) solo: Option<String>,
    focus: Option<FocusHandle>,
}

impl PanesUi {
    pub(super) fn pane(&self, answer: &str) -> Option<&Entity<Pane>> { self.set.as_ref()?.pages.iter().find(|(id, _)| id == answer).map(|(_, pane)| pane) }

    pub(super) fn focus(&self) -> Option<&FocusHandle> { self.focus.as_ref() }
}

/// As páginas de um pedido, na ordem das letras: outro pedido ou outro sorteio pede painéis novos.
fn panes_key(request: &Request) -> String { std::iter::once(request.run_id.as_str()).chain(request.pages().map(|page| page.id.as_str())).collect::<Vec<_>>().join("/") }

/// Dá para gostar mais desta: pronta, com a página já na tela, e nenhuma escolha a caminho.
fn can_like(answer: &Answer, page_ready: bool, busy: bool) -> bool { !busy && answer.state == AnswerState::Done && (answer.kind != Some(AnswerKind::Page) || page_ready) }

/// O voto numa resposta.
pub(crate) fn like_button(letter: &'static str, locked: bool) -> Press {
    Press::new(SharedString::from(format!("bench-request-like-{letter}"))).disabled(locked).flex_1().h(px(42.)).rounded(px(11.)).flex().items_center().justify_center()
        .bg(theme::text()).border(px(2.)).border_color(transparent_black()).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::settings_card())
        .when(locked, |el| el.opacity(0.5))
        .when(!locked, |el| el.cursor_pointer().hover(|s| s.bg(theme::text().opacity(0.9))).active(|s| s.opacity(0.8)))
        .focus_visible(|s| s.border_color(theme::accent_focus())).child(fill("bench_request_like", &[("letter", letter)]))
}

impl Hangar {
    pub(in super::super) fn release_request_panes(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.settings_ui.bench.duel.request.panes;
        let Some(set) = ui.set.take() else { return };
        ui.solo = None;
        self.release_panes(set, cx);
    }

    /// Um painel para cada página do pedido; a escolha feita não os refaz.
    pub(super) fn ensure_request_panes(&mut self, request: &Request, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let key = panes_key(request);
        if self.settings_ui.bench.duel.request.panes.set.as_ref().is_some_and(|set| set.key == key) { return; }
        self.release_request_panes(cx);
        let pages: Vec<(String, String)> = request.answers.iter().enumerate().filter(|(_, answer)| answer.is_page())
            .map(|(ix, answer)| (answer.id.clone(), fill("bench_request_letter", &[("letter", letter(ix))]))).collect();
        if pages.is_empty() { return; }
        let ui = &mut self.settings_ui.bench.duel.request.panes;
        let back = ui.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        let common = Common { api, run: request.run_id.clone(), pages: Pages::default(), phone: ui.phone, height: CARD_PAGE, back };
        let set = self.open_panes(key, 0, pages, common, window, cx);
        self.settings_ui.bench.duel.request.panes.set = Some(set);
    }

    /// Amplia uma página no lugar de todas, ou volta a mostrá-las. As que saem param de mandar quadros.
    pub(super) fn enlarge_answer(&mut self, answer: Option<String>, cx: &mut Context<Self>) {
        let ui = &mut self.settings_ui.bench.duel.request.panes;
        ui.solo = answer;
        for (id, pane) in ui.set.iter().flat_map(|set| &set.pages) {
            let alone = ui.solo.as_ref() == Some(id);
            if ui.solo.is_some() && !alone { pane.read(cx).hide(); }
            pane.update(cx, |pane, cx| pane.set_height(if alone { PAGE_HEIGHT } else { CARD_PAGE }, cx));
        }
        cx.notify();
    }

    fn request_devices(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        page_devices(["bench-request-computer", "bench-request-phone"], self.settings_ui.bench.duel.request.panes.phone, |this, phone, cx| {
            let ui = &mut this.settings_ui.bench.duel.request.panes;
            ui.phone = phone;
            if let Some(set) = &ui.set { set.set_phone(phone, cx); }
        }, window, cx)
    }

    /// O corpo de uma resposta pronta: a página no painel dela ou o texto.
    pub(super) fn request_answer_body(&self, request: &Request, answer: &Answer) -> AnyElement {
        if answer.kind != Some(AnswerKind::Page) { return answer_text(request, answer).into_any_element(); }
        match self.settings_ui.bench.duel.request.panes.pane(&answer.id) {
            Some(pane) => pane.clone().into_any_element(),
            None => div().p(px(19.)).child(note(tr("loading"))).into_any_element(),
        }
    }

    fn pick_answer(&mut self, choice: PickChoice, answer: Option<String>, cx: &mut Context<Self>) {
        let mut body = json!({"choice": choice});
        if let Some(answer) = answer { body["answer"] = json!(answer); }
        self.change_request("pick", body, cx);
    }

    fn choosing_card(&self, request: &Request, ix: usize, waiting: bool, cx: &mut Context<Self>) -> AnyElement {
        let (answer, letter) = (&request.answers[ix], letter(ix));
        let ui = &self.settings_ui.bench.duel.request;
        let head = div().child(letter_tile(letter));
        if answer.state != AnswerState::Done { return answer_card(head).child(answer_missing(None)).into_any_element(); }
        let solo = ui.panes.solo.is_some();
        let id = answer.id.clone();
        let enlarge = (answer.kind == Some(AnswerKind::Page)).then(|| press(SharedString::from(format!("bench-request-enlarge-{letter}")), Look::Plain)
            // Fora da tela, uma página nunca terminaria de carregar.
            .disabled(waiting && !solo).when(waiting && !solo, |el| el.opacity(0.5))
            .accessibility_label(if solo { tr("bench_request_all") } else { fill("bench_request_enlarge", &[("letter", letter)]) })
            .child(tr(if solo { "bench_request_all" } else { "bench_duel_enlarge" }))
            .on_click(cx.listener(move |this, _, _, cx| this.enlarge_answer((!solo).then(|| id.clone()), cx))));
        let ready = ui.panes.pane(&answer.id).is_some_and(|pane| pane.read(cx).ready());
        let locked = !can_like(answer, ready, ui.ballot.action.loading);
        let id = answer.id.clone();
        let like = like_button(letter, locked)
            .on_click(cx.listener(move |this, _, _, cx| this.pick_answer(PickChoice::Answer, Some(id.clone()), cx)));
        answer_card(head.child(div().flex_1()).children(enlarge)).child(self.request_answer_body(request, answer)).child(answer_foot().child(like)).into_any_element()
    }

    pub(super) fn render_request_choosing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(request) = self.settings_ui.bench.duel.request.shown().cloned() else { return div().into_any_element() };
        self.ensure_request_panes(&request, window, cx);
        let ui = &self.settings_ui.bench.duel.request;
        let (busy, solo) = (ui.ballot.action.loading, ui.panes.solo.clone());
        let waiting = ui.panes.set.iter().flat_map(|set| &set.pages).any(|(_, pane)| pane.read(cx).loading());
        let pages = request.pages().next().is_some();
        let nothing = request.ready() == 0;
        let notices: Vec<Div> = [
            request.again.then(|| tr("bench_request_seen")),
            (pages && !self.pages.live()).then(|| tr("bench_duel_static")),
        ].into_iter().flatten().map(|text| settings_alert_banner(theme::Alert::Info, text)).collect();
        let cards: Vec<AnyElement> = (0..request.answers.len()).filter(|ix| solo.as_ref().is_none_or(|solo| *solo == request.answers[*ix].id))
            .map(|ix| self.choosing_card(&request, ix, waiting, cx)).collect();
        let quiet = |id: &'static str, key: &str, choice: PickChoice, cx: &mut Context<Self>| press(id, Look::Plain).disabled(busy).when(busy, |el| el.opacity(0.5)).child(tr(key))
            .on_click(cx.listener(move |this, _, _, cx| this.pick_answer(choice, None, cx)));
        let head = if nothing {
            div().mb(px(16.)).flex().flex_col().gap(px(12.)).child(settings_alert_banner(theme::Alert::Warning, tr("bench_request_nothing")))
                .child(div().flex().child(quiet("bench-request-see-why", "bench_request_see_why", PickChoice::None, cx)))
        } else {
            let devices = pages.then(|| self.request_devices(window, cx).into_any_element());
            request_head(tr("bench_request_which"), tr("bench_request_names_later"), devices.into_iter().collect())
        };
        let columns = if solo.is_some() { 1 } else { 2 };
        let root = div().id("bench-request-choose").flex().flex_col().role(Role::Group).aria_label(tr("bench_request_which"));
        let root = match self.settings_ui.bench.duel.request.panes.focus() { Some(focus) => root.track_focus(focus), None => root };
        root.child(prompt_bubble(&request)).child(head).children(self.request_error(cx))
            .when(!notices.is_empty(), |el| el.child(div().mb(px(14.)).flex().flex_col().gap(px(8.)).children(notices)))
            .child(answers_grid(columns, cards))
            .when(!nothing, |el| el.child(div().mt(px(20.)).flex().flex_wrap().justify_center().gap(px(10.))
                .when(request.contested(), |el| el.child(quiet("bench-request-tie", "bench_duel_tie", PickChoice::Tie, cx))).child(quiet("bench-request-none", "bench_request_none", PickChoice::None, cx))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{can_like, panes_key};
    use crate::api::bench_request::{Answer, AnswerKind, AnswerState, Pick, PickChoice, Request, RequestStage};

    fn answer(id: &str, state: AnswerState, kind: Option<AnswerKind>) -> Answer { Answer { id: id.into(), state, kind, ..Default::default() } }

    /// Página e texto no mesmo pedido: a página espera carregar, o texto não, e a que falhou nunca é escolhida.
    #[test]
    fn a_page_waits_to_load_and_a_text_does_not() {
        let (page, text) = (answer("p", AnswerState::Done, Some(AnswerKind::Page)), answer("t", AnswerState::Done, Some(AnswerKind::Text)));
        assert!(!can_like(&page, false, false) && can_like(&page, true, false));
        assert!(can_like(&text, false, false) && !can_like(&text, false, true));
        assert!(!can_like(&answer("f", AnswerState::Failed, None), true, false));
    }

    /// A escolha não recarrega as páginas; o sorteio novo, sim.
    #[test]
    fn the_pages_survive_the_pick_and_not_a_new_draw() {
        let mut request = Request { run_id: "r".into(), stage: RequestStage::Choosing, answers: vec![
            answer("p1", AnswerState::Done, Some(AnswerKind::Page)), answer("t", AnswerState::Done, Some(AnswerKind::Text)), answer("p2", AnswerState::Done, Some(AnswerKind::Page))], ..Default::default() };
        let before = panes_key(&request);
        (request.stage, request.pick) = (RequestStage::Revealed, Some(Pick { choice: PickChoice::Tie, answer: None }));
        assert_eq!(panes_key(&request), before);
        request.answers.reverse();
        assert_ne!(panes_key(&request), before);
    }
}
