//! Apresentação que o agente publica: na conversa é um cartão com o botão que a abre em tela cheia. O que a pessoa faz nela
//! (escolher, comentar, guardar, enviar) chega pela ponte da página e vira pedido ao servidor ou mensagem à sessão.
use super::*;
use super::page_card::PageRef;
use reqwest::Method;
use serde::Deserialize;

/// `key`: só a moldura e este app a conhecem; um iframe de terceiro numa cena também alcança a ponte.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Deck { pub key: String, #[serde(default)] pub scenes: usize, #[serde(default)] pub summary: Option<String> }

/// Pedido da página (`ui/presentation`).
#[derive(Clone, Debug, PartialEq)]
pub struct Ask { pub id: u64, pub key: String, pub op: Op }

#[derive(Clone, Debug, PartialEq)]
pub enum Op { State(Value), Keep(Value), Kept, Open(String), Forget(String), Message(String) }

pub fn parse_ask(params: &Value) -> Option<Ask> {
    let text = |name: &str| params[name].as_str().filter(|s| !s.trim().is_empty()).map(str::to_owned);
    let op = match params["op"].as_str()? {
        "state" => Op::State(params["state"].clone()),
        "keep" => Op::Keep(params["state"].clone()),
        "kept" => Op::Kept,
        "kept_open" => Op::Open(text("page")?),
        "kept_delete" => Op::Forget(text("page")?),
        "message" => Op::Message(text("text")?),
        _ => return None,
    };
    Some(Ask { id: params["id"].as_u64()?, key: text("key")?, op })
}

/// Onde a apresentação aberta mora: na sessão que a publicou ou entre as guardadas.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Home { Session, Kept }

/// O pedido ao servidor de cada gravação; `None` para o que não é gravação.
pub(super) fn saving<'a>(op: &'a Op, home: &Home, session: &'a str, page: &'a str) -> Option<(Method, Vec<&'a str>, Value)> {
    let (state, keep) = match op { Op::State(state) => (state, false), Op::Keep(state) => (state, true), _ => return None };
    let body = json!({"state": state});
    Some(match (home, keep) {
        // A guardada já está guardada: salvar é gravar as escolhas nela.
        (Home::Kept, _) => (Method::PUT, vec!["presentations", page, "state"], body),
        (Home::Session, false) => (Method::PUT, vec!["sessions", session, "pages", page, "state"], body),
        (Home::Session, true) => (Method::POST, vec!["sessions", session, "pages", page, "keep"], body),
    })
}

/// Script da resposta. `ok` nulo diz à página que o pedido chegou e ainda anda.
pub(super) fn reply_script(id: u64, ok: Option<bool>, data: &Value) -> String {
    format!("window.__hangarReply?.({id},{},{data})", ok.map_or("null".into(), |ok| ok.to_string()))
}

/// O cartão, também na miniatura da novidade.
pub(crate) fn card(id: impl Into<ElementId>, title: impl Into<SharedString>, detail: String, button: Option<AnyElement>) -> Stateful<Div> {
    h_flex().id(id).w_full().my(px(8.)).gap_3().px(px(16.)).py(px(14.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::boxed())
        .child(v_flex().flex_1().min_w_0().gap(px(2.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(title.into()))
            .when(!detail.is_empty(), |el| el.child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(detail))))
        .children(button)
}

pub(crate) fn open_button(id: impl Into<ElementId>) -> Button {
    Button::new(id).primary().icon(IconName::Maximize).label(tr_shared("page_presentation_open", &[]))
}

impl Hangar {
    /// O cartão da conversa. Aqui a página não carrega: o motor só nasce quando a pessoa abre.
    pub(super) fn render_presentation(&mut self, page: PageRef, deck: &Deck, cx: &mut Context<Self>) -> AnyElement {
        let scenes = match deck.scenes {
            0 => None,
            1 => Some(tr_shared("page_presentation_scene", &[])),
            n => Some(tr_shared("page_presentation_scenes", &[("n", &n.to_string())])),
        };
        let detail = [deck.summary.clone().filter(|s| !s.trim().is_empty()), scenes].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let (id, title) = (page.id.clone(), page.title.clone());
        let button = open_button(SharedString::from(format!("presentation-open-{id}")))
            .on_click(cx.listener(move |this, _, window, cx| this.open_presentation(page.clone(), window, cx)));
        let button = popup::anchor(div().flex_shrink_0().child(button), crate::tour::anchors::PRESENTATION_OPEN).into_any_element();
        card(SharedString::from(format!("presentation-{id}")), title, detail, Some(button)).into_any_element()
    }

    fn open_presentation(&mut self, page: PageRef, window: &mut Window, cx: &mut Context<Self>) {
        // Sem motor nesta máquina (macOS), o navegador do sistema mostra a mesma página.
        if !self.pages.live() { return self.open_page_in_browser(page.id, cx); }
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return };
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        self.pin_page_slot(cx);
        let host = page_fullscreen::Host { hangar: cx.entity().downgrade(), api, name: key.name.clone(), runtime: self.runtime.clone(),
            window: window.window_handle() };
        let source = page_fullscreen::Source { page, html: None, live: true, start: None, plain: false, home: Home::Session, reply_to: Some(key) };
        page_fullscreen::open(host, source, window, cx);
    }

    /// A resposta da pessoa, como mensagem dela na sessão que publicou. `false`: a conversa não recebe agora.
    pub(super) fn send_presentation_reply(&mut self, key: &SessionKey, text: String, cx: &mut Context<Self>) -> bool {
        if self.selected_key().as_ref() != Some(key) || !self.can_send() || self.delivery.pending(key) { return false; }
        self.action_feedback.remove(key);
        let timing = self.queue_timing(self.queue_sends_direct(), true, &text);
        let known = self.known_event_ids();
        let sent = self.deliver(key.clone(), text.clone(), String::new(), timing, known, None, cx);
        // A tela já fechou quando a falha chega: o texto volta ao campo da conversa.
        if sent { self.delivery.mark_typed(key, text); }
        sent
    }
}

#[cfg(test)]
mod tests {
    // Sem `super::*`: o glob da gpui_kit traz um `test` próprio que sombreia o `#[test]` da std.
    use super::{Ask, Home, Op, parse_ask, reply_script, saving};
    use reqwest::Method;
    use serde_json::json;

    #[test]
    fn page_requests_are_read_and_the_unknown_ones_dropped() {
        let ask = parse_ask(&json!({"id": 3, "key": "k", "op": "message", "text": "oi"}));
        assert_eq!(ask, Some(Ask { id: 3, key: "k".into(), op: Op::Message("oi".into()) }));
        for bad in [json!({"id": 1, "key": "k", "op": "message", "text": " "}), json!({"id": 1, "op": "kept"}), json!({"key": "k", "op": "kept"}),
            json!({"id": 1, "key": "k", "op": "shell"})] {
            assert_eq!(parse_ask(&bad), None, "{bad}");
        }
    }

    #[test]
    fn choices_are_saved_where_the_presentation_lives() {
        let (state, keep) = (Op::State(json!({"scene": 1})), Op::Keep(json!({"scene": 1})));
        let path = |op: &Op, home: Home| saving(op, &home, "s", "p").map(|(method, path, _)| (method, path.join("/")));
        assert_eq!(path(&state, Home::Session), Some((Method::PUT, "sessions/s/pages/p/state".into())));
        assert_eq!(path(&keep, Home::Session), Some((Method::POST, "sessions/s/pages/p/keep".into())));
        assert_eq!(path(&keep, Home::Kept), Some((Method::PUT, "presentations/p/state".into())));
        assert_eq!(path(&Op::Kept, Home::Session), None);
    }

    #[test]
    fn reply_carries_json_to_the_page() {
        assert_eq!(reply_script(2, None, &json!(null)), "window.__hangarReply?.(2,null,null)");
        assert_eq!(reply_script(2, Some(true), &json!([{"id": "a"}])), "window.__hangarReply?.(2,true,[{\"id\":\"a\"}])");
    }
}
