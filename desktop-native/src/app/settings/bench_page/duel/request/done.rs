//! Depois da escolha: quem fez cada resposta, quanto levou, a conversa dele e a resposta para guardar.
use super::*;
use super::super::super::agents::harness_label;
use super::result::reason;

/// Os agentes do pedido com o nome curto da Bancada. Antes da escolha não há nome nenhum, nem que o servidor o mande.
pub(super) fn names(request: &Request) -> Agents {
    if request.stage != RequestStage::Revealed { return Agents::default(); }
    let competitors = request.answers.iter().filter_map(|answer| answer.competitor.as_ref())
        .map(|agent| Competitor { id: agent.id.clone(), name: agent.name.clone(), harness: agent.harness.clone(), effort: agent.effort.clone(), ..Default::default() }).collect();
    Agents::of(&RunSummary { competitors, ..Default::default() }, None)
}

/// O nome de quem fez a resposta; sem ele, a letra.
pub(super) fn answer_name(agents: &Agents, answer: &Answer, ix: usize) -> String {
    answer.competitor.as_ref().map_or_else(|| fill("bench_request_letter", &[("letter", letter(ix))]), |agent| agents.name(&agent.id))
}

/// A preferida, quando houve uma.
fn winner(request: &Request) -> Option<usize> {
    let pick = request.pick.as_ref().filter(|pick| pick.choice == PickChoice::Answer)?;
    request.answers.iter().position(|answer| Some(&answer.id) == pick.answer.as_ref())
}

/// O que a pessoa escolheu, em palavras, e se conta no ranking.
fn verdict(request: &Request, agents: &Agents) -> (String, String) {
    let title = match (winner(request), request.pick.as_ref().map(|pick| pick.choice)) {
        (Some(ix), _) => fill("bench_request_won", &[("name", &answer_name(agents, &request.answers[ix], ix))]),
        (None, Some(PickChoice::Tie)) => tr("bench_request_tie"),
        _ => tr("bench_request_none"),
    };
    let counts = request.contested() && request.pick.as_ref().is_some_and(|pick| pick.choice != PickChoice::None);
    (title, tr(if counts { "bench_request_counts" } else { "bench_request_not_counts" }))
}

/// O cabeçalho de uma resposta revelada: quem fez, a letra que ela tinha e quanto levou.
pub(crate) fn made_head(harness: &str, name: String, letter: &str, time: Option<f64>) -> Div {
    div().child(chrome::provider_glyph(harness, 30.))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(name))
            .child(div().truncate().text_size(px(12.)).text_color(theme::faint()).child(fill("bench_request_made_by", &[("agent", harness_label(harness)), ("letter", letter)]))))
        .children(time.map(|time| div().flex_shrink_0().text_size(px(12.5)).text_color(theme::faint()).child(elapsed(time))))
}

/// A preferida acesa e a preterida apagada; sem escolha de uma, nenhuma das duas.
pub(crate) fn marked(card: Div, won: Option<bool>) -> Div {
    card.when(won == Some(true), |el| el.border_color(theme::success())
        .shadow(vec![BoxShadow { color: theme::success(), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false }]))
        .when(won == Some(false), |el| el.opacity(0.62))
}

impl Hangar {
    /// Baixar pergunta o destino, na pasta de downloads, e grava a página como o agente a escreveu.
    fn save_answer_page(&mut self, answer: String, letter: &str, cx: &mut Context<Self>) {
        let (Some(api), Some(run)) = (self.api.clone(), self.settings_ui.bench.duel.request.ballot.open.clone()) else { return };
        let runtime = self.runtime.clone();
        let name = tr("bench_request_download_name").replace("{letter}", &letter.to_lowercase());
        let prompt = cx.prompt_for_new_path(&crate::app::downloads_folder(), Some(&name));
        cx.spawn(async move |this, cx| {
            let text = match prompt.await {
                Ok(Ok(Some(path))) => {
                    let read = runtime.spawn(async move { api.request_page_raw(&run, &answer, TIMEOUT).await }).await;
                    match read.unwrap_or_else(|_| Err(Failure::local("network_error"))) {
                        Ok(bytes) => match cx.background_executor().spawn(async move { std::fs::write(&path, bytes).map(|()| path) }).await {
                            Ok(path) => tr("saved").replace("{path}", &path.display().to_string()),
                            Err(_) => tr("save_failed"),
                        },
                        Err(error) => request_failure(&error),
                    }
                }
                Ok(Ok(None)) => return,
                // O diálogo do sistema falhou: dizer, não parecer que Baixar não fez nada.
                _ => tr("save_failed"),
            };
            let _ = this.update(cx, |this, cx| { this.settings_ui.bench.toast.show(text, cx); cx.notify(); });
        }).detach();
    }

    fn done_card(&self, request: &Request, ix: usize, agents: &Agents, cx: &mut Context<Self>) -> AnyElement {
        let (answer, letter) = (&request.answers[ix], letter(ix));
        let harness = answer.competitor.as_ref().map(|agent| agent.harness.as_str()).unwrap_or_default();
        let head = made_head(harness, answer_name(agents, answer, ix), letter, answer.agent_s);
        let id = answer.id.clone();
        let chat = Button::new(SharedString::from(format!("bench-request-chat-{letter}"))).outline().icon(IconName::MessageCircle).label(tr("bench_request_open_chat"))
            .on_click(cx.listener(move |this, _, _, cx| this.open_answer_chat(id.clone(), cx)));
        let done = answer.state == AnswerState::Done;
        let keep = done.then(|| if answer.kind == Some(AnswerKind::Page) {
            let id = answer.id.clone();
            Button::new(SharedString::from(format!("bench-request-save-{letter}"))).outline().label(tr("bench_request_download"))
                .on_click(cx.listener(move |this, _, _, cx| this.save_answer_page(id.clone(), letter, cx)))
        } else {
            let id = answer.id.clone();
            Button::new(SharedString::from(format!("bench-request-copy-{letter}"))).outline().label(tr("copy")).on_click(cx.listener(move |this, _, _, cx| {
                // Lido no clique: copiar a resposta inteira a cada desenho seria caro.
                let shown = this.settings_ui.bench.duel.request.shown();
                let text = shown.and_then(|request| request.answers.iter().find(|answer| answer.id == id)?.text.clone()).unwrap_or_default();
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                this.settings_ui.bench.toast.show(tr("bench_request_copied"), cx);
                cx.notify();
            }))
        });
        let won = winner(request).map(|first| first == ix);
        // O resto do cartão apaga com o `opacity`, que o véu também recebe; a imagem parada já o segue sozinha.
        let covered = won == Some(false) && answer.kind == Some(AnswerKind::Page) && self.pages.live();
        let body = if done { div().relative().when(answer.kind != Some(AnswerKind::Page), |el| el.flex_1().flex().flex_col()).child(self.request_answer_body(request, answer))
            .when(covered, |el| el.child(veil(0.38 / 0.62))).into_any_element() } else { answer_missing(Some(crate::app::controls::capitalized(&reason(answer.reason.as_deref().unwrap_or_default())))).into_any_element() };
        marked(answer_card(head).child(body).child(answer_foot().child(chat).children(keep)), won).into_any_element()
    }

    pub(super) fn render_request_done(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(request) = self.settings_ui.bench.duel.request.shown().cloned() else { return div().into_any_element() };
        // A escolha feita com uma página ampliada volta a mostrar todas.
        if self.settings_ui.bench.duel.request.panes.solo.is_some() { self.enlarge_answer(None, cx); }
        self.ensure_request_panes(&request, window, cx);
        let agents = names(&request);
        let (title, sub) = verdict(&request, &agents);
        let (busy, revision) = (self.settings_ui.bench.duel.request.ballot.action.loading, request.revision);
        let again = Button::new("bench-request-again").outline().label(tr("bench_request_pick_again")).disabled(busy)
            .on_click(cx.listener(move |this, _, _, cx| this.change_request("restart", json!({"revision": revision}), cx)));
        let another = chrome::light_button("bench-request-another", true, cx).icon(IconName::Plus).label(tr("bench_request_another"))
            .on_click(cx.listener(|this, _, _, cx| this.leave_bench_duel(cx)));
        let cards = (0..request.answers.len()).map(|ix| self.done_card(&request, ix, &agents, cx)).collect();
        let root = div().id("bench-request-done").flex().flex_col();
        let root = match self.settings_ui.bench.duel.request.panes.focus() { Some(focus) => root.track_focus(focus), None => root };
        root.child(prompt_bubble(&request)).child(request_head(title, sub, vec![again.into_any_element(), another.into_any_element()]).mb(px(18.)))
            .children(self.request_error(cx)).child(answers_grid(2, cards)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{answer_name, names, verdict, winner};
    use crate::api::bench_duel::DuelAgent;
    use crate::api::bench_request::{Answer, AnswerState, Pick, PickChoice, Request, RequestStage};

    fn request(stage: RequestStage, pick: Option<Pick>) -> Request {
        let answer = |id: &str, name: &str| Answer { id: id.into(), state: AnswerState::Done, competitor: Some(DuelAgent { id: format!("c-{id}"), name: name.into(), harness: "claude".into(), ..Default::default() }), ..Default::default() };
        Request { stage, pick, answers: vec![answer("x", "Opus 5.6"), answer("y", "Gemini Neon")], ..Default::default() }
    }

    #[test]
    fn names_only_exist_after_the_pick() {
        let blind = request(RequestStage::Choosing, None);
        assert!(names(&blind).0.is_empty(), "nem que o servidor mande quem fez");
        let shown = request(RequestStage::Revealed, Some(Pick { choice: PickChoice::Tie, answer: None }));
        assert_eq!(answer_name(&names(&shown), &shown.answers[1], 1), "Gemini Neon");
    }

    #[test]
    fn the_verdict_follows_the_pick() {
        crate::i18n::english_in_this_thread(false);
        let told = |choice, answer: Option<&str>| {
            let request = request(RequestStage::Revealed, Some(Pick { choice, answer: answer.map(str::to_owned) }));
            (winner(&request), verdict(&request, &names(&request)))
        };
        let (won, (title, counts)) = told(PickChoice::Answer, Some("y"));
        assert_eq!((won, title.as_str()), (Some(1), "Você preferiu o Gemini Neon"));
        let (tie, (_, tie_counts)) = told(PickChoice::Tie, None);
        let (none, (_, none_counts)) = told(PickChoice::None, None);
        assert_eq!((tie, none), (None, None), "sem preferida, nenhum cartão ganha destaque");
        assert!(tie_counts == counts && none_counts != counts, "só \"nenhuma serviu\" fica fora do ranking");
        let mut alone = request(RequestStage::Revealed, Some(Pick { choice: PickChoice::Answer, answer: Some("y".into()) }));
        alone.answers[0].state = AnswerState::Failed;
        assert_eq!(verdict(&alone, &names(&alone)).1, none_counts, "a única entregue não venceu ninguém");
    }
}
