//! A ajuda abre no navegador do sistema, inclusive antes da primeira conexão.
use super::*;

pub(super) fn url(fragment: &str) -> String {
    let lang = if crate::i18n::english() { "en/" } else { "" };
    format!("https://hangar.dev.br/{lang}#{fragment}")
}

fn button(fragment: &'static str, label: String) -> Button {
    Button::new(fragment).ghost().small().icon(IconName::Play).label(label)
        .on_click(move |_, _, cx| cx.open_url(&url(fragment)))
}

pub(super) fn install() -> Button {
    button("tutorial-install", tr_shared("tutorials_install", &[]))
}

pub(super) fn connect() -> Button {
    button("tutorial-connect", tr_shared("tutorials_connect", &[]))
}

impl Hangar {
    pub(super) fn first_chat_tutorial(&self) -> Option<Div> {
        (self.session_count() == 0).then(|| {
            let link = button("tutorial-first-chat", tr_shared("tutorials_first_chat", &[]));
            div().flex().justify_center().child(popup::anchor(
                div().relative().child(link), crate::tour::anchors::TUTORIAL_FIRST_CHAT,
            ))
        })
    }
}
