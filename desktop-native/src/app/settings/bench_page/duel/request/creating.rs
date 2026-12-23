//! O pedido enquanto as respostas nascem, e o que parou no meio. Aqui só há letras: quem trabalha em cada uma não aparece.
use super::*;

/// O estado de uma resposta que nasce, para o cabeçalho do cartão, e o que o corpo dele diz.
fn stage_texts(answer: &Answer) -> (&'static str, &'static str) {
    match (answer.state, answer.step) {
        (AnswerState::Done, _) => ("bench_request_ready", "bench_request_wait_ready"),
        (AnswerState::Failed, _) => ("bench_request_failed", ""),
        (AnswerState::Working, Some(Step::Page)) => ("bench_request_working", "bench_request_wait_page"),
        (AnswerState::Working, _) => ("bench_request_working", "bench_request_wait_answer"),
        (AnswerState::Queue | AnswerState::Unknown, _) => ("bench_request_queued", "bench_request_wait_queue"),
    }
}

/// O tempo no canto: o que levou ou, trabalhando, desde quando.
fn stage_time(answer: &Answer, now: f64) -> Option<String> {
    match answer.state {
        AnswerState::Working => answer.since_ts.map(|since| tr("bench_live_since").replace("{tempo}", &elapsed(now - since))),
        AnswerState::Done | AnswerState::Failed => answer.agent_s.map(elapsed),
        AnswerState::Queue | AnswerState::Unknown => None,
    }
}

pub(crate) fn waiting_card(ix: usize, answer: &Answer, now: f64) -> AnyElement {
    let (state, body) = stage_texts(answer);
    let head = div().child(letter_tile(letter(ix))).child(div().flex_1().text_size(px(13.)).text_color(theme::muted()).child(tr(state)))
        .children(stage_time(answer, now).map(|time| div().text_size(px(12.5)).text_color(theme::faint()).child(time)));
    let mark = match answer.state {
        AnswerState::Done => Some(chrome::small_icon(IconName::Check, 24., theme::success_text()).into_any_element()),
        AnswerState::Working => Some(chrome::Spinner::new(SharedString::from(format!("bench-request-working-{ix}")), IconName::LoaderCircle, px(20.), theme::accent()).into_any_element()),
        _ => None,
    };
    let body = if answer.state == AnswerState::Failed { answer_missing(None) } else {
        div().h(px(200.)).flex().flex_col().items_center().justify_center().gap(px(10.)).px(px(24.)).text_size(px(14.)).text_center().text_color(theme::muted())
            .children(mark).child(div().whitespace_normal().child(tr(body)))
    };
    answer_card(head).child(body).into_any_element()
}

impl Hangar {
    pub(super) fn render_request_creating(&mut self, server: &str, cx: &mut Context<Self>) -> AnyElement {
        let bench = &self.settings_ui.bench;
        let Some(request) = bench.duel.request.shown().cloned() else { return div().into_any_element() };
        let run = bench.live.get(server).filter(|run| run.run_id == request.run_id).cloned();
        let busy = bench.action.loading;
        let stopping = run.as_ref().is_some_and(|run| run.state == RunState::Stopping) || request.phase == RunState::Stopping;
        let id = request.run_id.clone();
        let stop = Button::new("bench-request-stop").danger().outline().icon(IconName::CircleStop).label(tr(if stopping { "bench_live_stopping_button" } else { "bench_stop" })).disabled(busy || stopping)
            .on_click(cx.listener(move |this, _, window, cx| this.ask_bench_stop(id.clone(), Kind::Request, window, cx)));
        // A pausa tem nome porque é a pessoa quem decide; a letra dela continua sem dono.
        let paused = run.as_ref().map(|run| self.bench_paused_alerts(run, &Agents::of(run, None), cx)).unwrap_or_default();
        let errors: Vec<String> = run.as_ref().and_then(|run| run.error.clone()).into_iter().chain(bench.action.failed()).collect();
        let now = chrono::Utc::now().timestamp() as f64;
        let cards = request.answers.iter().enumerate().map(|(ix, answer)| waiting_card(ix, answer, now)).collect();
        div().flex().flex_col().child(prompt_bubble(&request))
            .child(request_head(ready_count(request.ready(), request.answers.len()), tr("bench_request_leave"), vec![stop.into_any_element()]))
            .children(self.request_error(cx))
            .when(!errors.is_empty() || !paused.is_empty(), |el| el.child(div().mb(px(16.)).flex().flex_col().gap(px(10.))
                .children(errors.into_iter().map(|error| settings_alert_banner(theme::Alert::Danger, error))).children(paused)))
            .child(answers_grid(2, cards)).into_any_element()
    }

    /// O que parou antes de todas ficarem prontas: o motivo, quem não conseguiu iniciar e o Continuar, como no duelo.
    pub(super) fn render_request_halted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(request) = self.settings_ui.bench.duel.request.shown().cloned() else { return div().into_any_element() };
        let id = request.run_id.clone();
        self.ensure_bench_run(&id, cx);
        let top = div().flex().flex_col().gap(px(16.)).child(self.duel_back(cx)).child(prompt_bubble(&request).mb(px(0.))).children(self.request_error(cx));
        let Some(detail) = self.bench_detail_for(&id).cloned() else {
            return match self.settings_ui.bench.run.failed() {
                Some(error) => top.child(settings_alert_banner(theme::Alert::Danger, error)).child(div().flex().child(self.bench_retry("bench-retry-request-run", cx))),
                None => top.child(note(tr("loading"))),
            }.into_any_element();
        };
        let mut run = detail.summary;
        // A resposta de uma rodada pode vir sem o id no resumo; o Continuar precisa dele.
        run.run_id = id;
        run.kind = "request".into();
        let stuck = self.render_bench_interrupted(&run, &Agents::of(&run, None), window, cx);
        top.child(note(ready_count(request.ready(), request.answers.len()))).child(stuck).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{stage_texts, stage_time};
    use crate::api::bench_request::{Answer, AnswerState, Step};

    #[test]
    fn each_answer_says_what_it_is_doing() {
        let texts = |state, step| stage_texts(&Answer { state, step, ..Default::default() }).1;
        assert_eq!(texts(AnswerState::Working, None), "bench_request_wait_answer");
        assert_eq!(texts(AnswerState::Working, Some(Step::Answer)), "bench_request_wait_answer");
        assert_eq!(texts(AnswerState::Working, Some(Step::Page)), "bench_request_wait_page");
        // O último passo pode continuar no que já terminou: quem vale é o estado.
        assert_eq!(texts(AnswerState::Done, Some(Step::Page)), "bench_request_wait_ready");
        assert_eq!(texts(AnswerState::Queue, None), "bench_request_wait_queue");
    }

    #[test]
    fn the_time_runs_while_it_works_and_stops_when_it_ends() {
        crate::i18n::english_in_this_thread(false);
        let answer = |state, since_ts, agent_s| Answer { state, since_ts, agent_s, ..Default::default() };
        assert_eq!(stage_time(&answer(AnswerState::Working, Some(1000.), None), 1300.).as_deref(), Some("há 5 min"));
        assert_eq!(stage_time(&answer(AnswerState::Done, Some(1000.), Some(360.)), 9999.).as_deref(), Some("6 min"));
        assert_eq!(stage_time(&answer(AnswerState::Queue, None, None), 1300.), None);
        assert_eq!(stage_time(&answer(AnswerState::Working, None, None), 1300.), None, "sem o início, nenhum tempo inventado");
    }
}
