//! As apresentações guardadas ou respondidas (`GET /api/presentations`), que a peça "Para abrir" lista e abre.
use super::super::*;
use super::super::super::page_card::PageRef;
use super::super::super::page_fullscreen::{self, Host, Source};
use super::super::super::presentation::{Deck, Home};

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(super) struct Kept { pub id: String, pub title: String, #[serde(default)] pub session: String }

impl Hangar {
    pub(super) fn load_kept_presentations(&mut self, cx: &mut Context<Self>) {
        let (Some(owner), Some(api)) = (self.assistant.owner.clone(), self.assistant_api()) else { return };
        let seq = self.assistant.board.kept.start();
        run_no_window(&self.runtime, async move { api.server_read(&["presentations"], &[], TIMEOUT).await }, cx, move |this: &mut Self, result, _| {
            if this.assistant.owner.as_deref() != Some(owner.as_str()) { return; }
            let list = result.map_err(|error| Self::assistant_failure(&error)).and_then(|value| serde_json::from_value::<Vec<Kept>>(value).map_err(|error| {
                crate::log_line(&format!("assistant: kept presentations unreadable: {error}"));
                tr("invalid_response")
            }));
            if let Err(error) = this.assistant.board.kept.refresh(seq, list) { crate::log_line(&format!("assistant: kept presentations not refreshed: {error}")); }
        });
    }

    pub(super) fn open_kept_presentation(&mut self, kept: Kept, window: &mut Window, cx: &mut Context<Self>) {
        // Sem motor nesta máquina (macOS) não há o que desenhe a página guardada.
        if !self.pages.live() { return window.push_notification(Notification::warning(tr_shared("assistant_board_no_engine", &[])), cx); }
        let Some(api) = self.assistant_api() else { return };
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        self.pin_page_slot(cx);
        let host = Host { hangar: cx.entity().downgrade(), api, name: kept.session, runtime: self.runtime.clone(), window: window.window_handle() };
        // A chave e as cenas vêm com o documento, que a tela cheia busca.
        let deck = Deck { key: String::new(), scenes: 0, summary: None };
        let page = PageRef { id: kept.id, title: kept.title, height: None, heights: Default::default(), own_theme: false, url: None, presentation: Some(deck) };
        page_fullscreen::open(host, Source { page, html: None, live: true, start: None, plain: false, home: Home::Kept, reply_to: None }, window, cx);
    }
}
