//! A conversa de quem fez uma resposta, ao lado do pedido: só leitura, e já terminada, por isso lida uma vez só.
use super::*;
use super::done::{answer_name, names};
use super::super::super::chat::{ASIDE_WIDTH, Piece, pieces, tools_line};

/// Trechos desenhados de início: a conversa se lê do começo, e o resto entra a pedido.
const SHOWN: usize = 60;

#[derive(Default)]
pub(super) struct AnswerChat {
    /// A resposta cuja conversa está aberta.
    open: Option<String>,
    read: Remote<Vec<ChatEvent>>,
    pieces: Vec<Piece>,
    prompt_open: bool,
    all: bool,
    scroll: ScrollHandle,
}

impl AnswerChat {
    /// Fecha e descarta a leitura em voo; falso sem nenhuma aberta.
    pub(super) fn close(&mut self) -> bool {
        self.read.reset();
        self.pieces.clear();
        (self.prompt_open, self.all) = (false, false);
        self.open.take().is_some()
    }

    fn show(&mut self, answer: String) -> u64 {
        self.close();
        self.open = Some(answer);
        self.scroll = ScrollHandle::default();
        self.read.start()
    }

    fn receive(&mut self, seq: u64, result: Result<Vec<ChatEvent>, String>) {
        if self.read.finish(seq, result) { self.pieces = self.read.ok().map(|events| pieces(events)).unwrap_or_default(); }
    }
}

impl Hangar {
    pub(super) fn open_answer_chat(&mut self, answer: String, cx: &mut Context<Self>) {
        let ui = &mut self.settings_ui.bench.duel.request;
        let (Some(api), Some(run)) = (self.api.clone(), ui.open.clone()) else { return };
        let seq = ui.chat.show(answer.clone());
        run_no_window(&self.runtime, async move { api.request_chat(&run, &answer, TIMEOUT).await }, cx, move |this: &mut Self, result: Result<Vec<ChatEvent>, Failure>, cx| {
            this.settings_ui.bench.duel.request.chat.receive(seq, result.map_err(|error| request_failure(&error)));
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn render_answer_chat(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ui = &self.settings_ui.bench.duel.request;
        let (chat, request) = (&ui.chat, ui.shown()?);
        let open = chat.open.clone()?;
        let ix = request.answers.iter().position(|answer| answer.id == open)?;
        let answer = &request.answers[ix];
        let glyph = answer.competitor.as_ref().map(|agent| chrome::provider_glyph(&agent.harness, 30.));
        let head = div().flex().items_center().gap(px(10.)).px(px(20.)).pt(px(18.)).pb(px(14.)).border_b_1().border_color(theme::border()).children(glyph)
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(answer_name(&names(request), answer, ix)))
                .child(div().text_size(px(12.)).text_color(theme::faint()).child(tr("bench_request_chat"))))
            .child(Button::new("bench-answer-chat-close").ghost().size(px(26.)).icon(chrome::small_icon(IconName::X, 15., theme::muted())).accessibility_label(tr("close"))
                .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.duel.request.chat.close(); cx.notify(); })));
        let mut body = div().flex().flex_col().gap(px(14.)).px(px(20.)).py(px(16.));
        let events = chat.read.ok().map(Vec::as_slice).unwrap_or_default();
        if let Some(error) = chat.read.failed() {
            body = body.child(settings_alert_banner(theme::Alert::Danger, error)).child(div().flex().child(press("bench-answer-chat-retry", Look::Plain).child(tr("retry"))
                .on_click(cx.listener(move |this, _, _, cx| this.open_answer_chat(open.clone(), cx)))));
        } else if chat.read.loading {
            body = body.child(note(tr("loading")));
        } else if events.is_empty() {
            body = body.child(note(tr("bench_request_chat_empty")));
        } else {
            if let Some(prompt) = events.iter().find(|event| event.kind == "user_msg").and_then(|event| event.text.clone()) {
                let open = chat.prompt_open;
                body = body.child(div().flex().flex_col()
                    .child(fold_row("bench-answer-chat-prompt", tr("bench_chat_prompt"), None, open).on_click(cx.listener(|this, _, _, cx| {
                        let chat = &mut this.settings_ui.bench.duel.request.chat;
                        chat.prompt_open = !chat.prompt_open;
                        cx.notify();
                    })))
                    .when(open, |el| el.child(div().px(px(12.)).py(px(10.)).rounded(px(10.)).bg(theme::inset()).text_size(px(13.)).child(markdown_block("bench-answer-chat-prompt-text".into(), prompt)))));
            }
            let shown = if chat.all { chat.pieces.len() } else { chat.pieces.len().min(SHOWN) };
            for piece in &chat.pieces[..shown] {
                body = body.child(match piece {
                    Piece::Said(at) => div().text_size(px(13.5)).child(markdown_block(format!("bench-answer-chat-{}-{at}", answer.id), events[*at].text.clone().unwrap_or_default())),
                    Piece::Tools(tools) => tools_line(events, tools),
                });
            }
            if shown < chat.pieces.len() {
                body = body.child(div().flex().child(press("bench-answer-chat-more", Look::Plain).child(tr("show_more"))
                    .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.duel.request.chat.all = true; cx.notify(); }))));
            }
        }
        let panel = div().relative().occlude().w(px(ASIDE_WIDTH)).max_w_full().flex_shrink_0().h_full().flex().flex_col().border_l_1().border_color(theme::border()).bg(theme::settings_panel())
            .child(head)
            .child(div().id("bench-answer-chat").flex_1().min_h_0().overflow_y_scroll().track_scroll(&chat.scroll).child(body))
            .child(div().px(px(20.)).py(px(12.)).border_t_1().border_color(theme::border()).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(tr("bench_request_chat_note")));
        let dim = div().id("bench-answer-chat-dim").absolute().top_0().left_0().size_full().occlude().bg(gpui::black().opacity(0.45))
            .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.duel.request.chat.close(); cx.notify(); }));
        Some(div().absolute().top_0().left_0().size_full().flex().justify_end().child(dim).child(panel).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{AnswerChat, Piece};
    use crate::api::dto::ChatEvent;

    fn said(text: &str) -> ChatEvent { ChatEvent { kind: "assistant_msg".into(), text: Some(text.into()), ..Default::default() } }

    /// Fechada ou trocada no meio da leitura, a resposta que chega depois não abre a conversa errada.
    #[test]
    fn a_late_conversation_does_not_replace_the_open_one() {
        let mut chat = AnswerChat::default();
        let first = chat.show("a".into());
        let second = chat.show("b".into());
        chat.receive(first, Ok(vec![said("de A")]));
        assert!(chat.read.loading && chat.pieces.is_empty());
        chat.receive(second, Ok(vec![said("de B")]));
        assert_eq!(chat.pieces, [Piece::Said(0)]);
        assert!(chat.close() && !chat.close(), "o segundo Esc já não é dela");
    }

    #[test]
    fn a_failed_read_stays_open_with_its_error() {
        let mut chat = AnswerChat::default();
        let seq = chat.show("a".into());
        chat.receive(seq, Err("sem rede".into()));
        assert_eq!((chat.open.as_deref(), chat.read.failed().as_deref()), (Some("a"), Some("sem rede")));
    }
}
