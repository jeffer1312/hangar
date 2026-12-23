//! O pedido da sessão ao dono (`notify_owner`), dentro da moldura do compositor: a pergunta, as respostas prontas e o X que o
//! dispensa. Vem pela linha da lista e sai dela quando o dono responde, dispensa ou a sessão o fecha.
use super::*;
use super::sidebar::{Target, Write};
use crate::api::dto::OwnerAsk;

const TEXT_MAX_HEIGHT: f32 = 180.;

impl Hangar {
    pub(super) fn owner_ask_here(&self, readable: bool) -> Option<&OwnerAsk> {
        self.selected.as_ref().filter(|session| readable && !session.read_only())?.owner_ask.as_ref()
    }

    /// Na prévia da aba o clique agiria na conversa principal: lá aparece só o texto.
    pub(super) fn render_owner_ask(&self, readable: bool, blocked: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.owner_ask_here(readable)?;
        let (acts, at) = (!self.in_tab_preview, ask.at);
        let blocked = blocked || self.selected_key().is_some_and(|key| self.delivery.pending(&key) || self.owner_ask_answered(&key, at));
        let last = ask.replies.len().saturating_sub(1);
        let replies: Vec<_> = ask.replies.iter().filter(|_| acts).enumerate().map(|(i, reply)| {
            let text = reply.clone();
            Button::new(("owner-ask-reply", i)).map(|el| if i == last { el.primary() } else { el.outline() })
                .h(px(30.)).px(px(13.)).rounded(px(9.)).text_size(px(13.)).label(reply.clone()).disabled(blocked)
                .on_click(cx.listener(move |this, _, window, cx| this.answer_owner_ask(text.clone(), at, window, cx)))
        }).collect();
        let header = div().flex().items_center().gap(px(8.)).text_size(px(12.5)).text_color(theme::muted())
            .child(chrome::halo_dot(theme::accent()))
            .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::accent()).child(tr_shared("owner_ask_title", &[])))
            .child(side::ago(side::now_seconds() - ask.at))
            .child(div().flex_1())
            .when(acts, |el| el.child(chrome::icon_button("owner-ask-dismiss", IconName::Close, tr_shared("owner_ask_dismiss", &[]), cx)
                .on_click(cx.listener(move |this, _, _, cx| if let Some(key) = this.selected_key() {
                    this.owner_ask_armed = None;
                    this.write(Target::new(&key.server, &key.name), Write::DismissAsk(at), cx);
                }))));
        let body = div().flex().flex_wrap().items_center().gap(px(8.))
            .child(div().id("owner-ask-text").flex_1().min_w(px(240.)).max_h(px(TEXT_MAX_HEIGHT)).overflow_y_scroll()
                .text_size(px(16.)).text_color(theme::text()).child(questions::linked_text(&ask.reason, "owner-ask")))
            .children(replies);
        Some(div().flex().flex_col().gap(px(6.)).pb(px(10.)).border_b_1().border_color(theme::border()).child(header).child(body).into_any_element())
    }

    /// A resposta que não saiu libera os botões.
    fn owner_ask_answered(&self, key: &SessionKey, at: f64) -> bool {
        self.owner_ask_answered.get(key) == Some(&at) && !matches!(self.delivery.outcome(key), Some(SendOutcome::Rejected(_) | SendOutcome::Uncertain))
    }

    /// O pedido que o Enter responde agora, com a recomendada: só com envio possível, a caixa vazia e nada em curso nela.
    fn ask_for_enter(&self, cx: &App) -> Option<(SessionKey, f64, String)> {
        let key = self.selected_key().filter(|_| !self.in_tab_preview && self.can_send())?;
        let ask = self.owner_ask_here(true)?;
        let reply = ask.replies.last()?;
        let dictating = self.dictation.recording() || self.dictation.processing() || self.dictation.send_pending();
        let busy = dictating || self.confirm.is_some() || self.queue_edit_active() || self.uploading.contains_key(&key) || self.has_context_refs(&key)
            || self.attachments.get(&key).is_some_and(|list| !list.is_empty()) || self.delivery.pending(&key)
            || self.stopping.contains(&key) || self.send_over_field();
        let free = !busy && !self.owner_ask_answered(&key, ask.at) && self.owner_ask_typed.get(&key) != Some(&ask.at) && self.composer.read(cx).value().is_empty();
        free.then(|| (key, ask.at, reply.clone()))
    }

    /// O primeiro Enter mostra no campo a recomendada, e o segundo a envia. Direto, ele aprovaria um pedido que chegou no instante
    /// da tecla. `false` deixa o Enter seguir o caminho de sempre.
    pub(super) fn enter_on_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let armed = self.owner_ask_armed.take();
        let Some(next) = self.ask_for_enter(cx) else { return false };
        if self.enter_repeat { self.owner_ask_armed = armed; }
        else if armed.as_ref() == Some(&next) { self.answer_owner_ask(next.2, next.1, window, cx); }
        else { self.owner_ask_armed = Some(next); }
        self.redraw(panes::Area::Bottom, cx);
        true
    }

    /// Confere tudo de novo: entre os dois Enter o pedido pode mudar ou o envio deixar de ser possível.
    pub(super) fn owner_ask_armed_reply(&self, cx: &App) -> Option<String> {
        self.ask_for_enter(cx).filter(|next| self.owner_ask_armed.as_ref() == Some(next)).map(|(_, _, reply)| reply)
    }

    /// Só a resposta pronta sai: o rascunho e os anexos do campo ficam onde estão.
    fn answer_owner_ask(&mut self, text: String, at: f64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key().filter(|key| self.can_send() && !self.delivery.pending(key) && !self.owner_ask_answered(key, at)) else { return };
        self.action_feedback.remove(&key);
        let timing = self.queue_timing(self.queue_sends_direct(), true, &text);
        self.reveal_on_send(&key.server, &key.name, window, cx);
        let known = self.known_event_ids();
        if self.deliver(key.clone(), text, String::new(), timing, known, None, cx) { self.owner_ask_answered.insert(key, at); }
    }
}
