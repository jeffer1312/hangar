//! O pedido da sessão ao dono (`notify_owner`), dentro da moldura do compositor: a resposta sugerida, o Enviar e o X que o
//! dispensa. Vem pela linha da lista e sai dela quando o dono responde, dispensa ou a sessão o fecha.
use super::*;
use super::sidebar::{Target, Write};
use crate::api::dto::OwnerAsk;

impl Hangar {
    pub(super) fn owner_ask_here(&self) -> Option<&OwnerAsk> {
        self.selected.as_ref().filter(|session| !session.read_only())?.owner_ask.as_ref()
    }

    /// A resposta sugerida, pronta para enviar. A pergunta já está na conversa: sem sugestão, o pedido fica só na marca da lista.
    pub(super) fn render_owner_ask(&self, readable: bool, blocked: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Na prévia da aba o clique agiria na conversa principal.
        if !readable || self.in_tab_preview { return None; }
        let ask = self.owner_ask_here()?;
        let (reply, at) = (ask.replies.last()?.clone(), ask.at);
        let blocked = blocked || self.selected_key().is_some_and(|key| self.delivery.pending(&key) || self.owner_ask_answered(&key, at));
        let text = reply.clone();
        let dismiss = chrome::icon_button("owner-ask-dismiss", IconName::Close, tr_shared("owner_ask_dismiss", &[]), cx).h(px(30.)).flex_shrink_0()
            .on_click(cx.listener(move |this, _, _, cx| if let Some(key) = this.selected_key() {
                this.owner_ask_armed = None;
                this.write(Target::new(&key.server, &key.name), Write::DismissAsk(at), cx);
            }));
        let send = Button::new("owner-ask-send").primary().icon(IconName::ArrowUp).label(tr("send"))
            .h(px(30.)).px(px(11.)).rounded(px(9.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).flex_shrink_0().disabled(blocked)
            .accessibility_label(format!("{}: {reply}", tr("send")))
            .on_click(cx.listener(move |this, _, window, cx| this.answer_owner_ask(text.clone(), at, window, cx)));
        // Os recuos levam a linha para perto da borda do cartão, que tem folga para o campo.
        Some(div().mt(px(-5.)).ml(px(-9.)).mr(px(-5.)).pl(px(16.)).pr(px(7.)).py(px(7.)).rounded(px(11.)).bg(theme::hover())
            .flex().items_start().gap(px(4.))
            // Sem corte: a pessoa não envia texto que não leu.
            .child(div().flex_1().min_w_0().py(px(4.5)).whitespace_normal().text_size(px(15.)).line_height(px(21.)).text_color(theme::text()).child(reply))
            .child(dismiss).child(send).into_any_element())
    }

    /// A resposta que não saiu libera o Enviar.
    fn owner_ask_answered(&self, key: &SessionKey, at: f64) -> bool {
        self.owner_ask_answered.get(key) == Some(&at) && !matches!(self.delivery.outcome(key), Some(SendOutcome::Rejected(_) | SendOutcome::Uncertain))
    }

    /// O pedido que o Enter responde agora, com a recomendada: só com envio possível, a caixa vazia e nada em curso nela.
    fn ask_for_enter(&self, cx: &App) -> Option<(SessionKey, f64, String)> {
        let key = self.selected_key().filter(|_| !self.in_tab_preview && self.can_send())?;
        let ask = self.owner_ask_here()?;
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
