//! A conversa de quem fez uma resposta, ao lado do pedido: só leitura, e já terminada, por isso lida uma vez só.
use super::*;
use super::done::{answer_name, names};
use super::super::super::chat::{Piece, chat_panel, piece_view, pieces, prompt_fold};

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
        let (Some(api), Some(run)) = (self.api.clone(), ui.ballot.open.clone()) else { return };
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
            let shown = if chat.all { chat.pieces.len() } else { chat.pieces.len().min(SHOWN) };
            let prefix = format!("bench-answer-chat-{}", answer.id);
            body = body.children(prompt_fold("bench-answer-chat-prompt", events, None, chat.prompt_open, |this| {
                let chat = &mut this.settings_ui.bench.duel.request.chat;
                chat.prompt_open = !chat.prompt_open;
            }, cx)).children(chat.pieces[..shown].iter().map(|piece| piece_view(&prefix, events, piece)));
            if shown < chat.pieces.len() {
                body = body.child(div().flex().child(press("bench-answer-chat-more", Look::Plain).child(tr("show_more"))
                    .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.duel.request.chat.all = true; cx.notify(); }))));
            }
        }
        Some(chat_panel("bench-answer-chat", head, body, tr("bench_request_chat_note"), &chat.scroll, |this| { this.settings_ui.bench.duel.request.chat.close(); }, cx))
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
