//! `google-um-clique`: o cartão do Gmail de um clique no catálogo das Integrações; o ponteiro aperta Conectar, o login
//! segue no navegador e o cartão passa a "Adicionada". O roteiro é o do Slack (`slack_app.rs`).

use std::time::Instant;
use gpui_kit::*;
use crate::{app, i18n::tr_shared};

/// Mais alto que o do Slack: o aviso do Google no cartão ocupa mais linhas.
const STAGE_HEIGHT: f32 = 390.;

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let gmail = app::CatalogPreset::one_click_demo(
        app::GMAIL_APP_PRESET,
        "Gmail",
        tr_shared("news_google_app_description", &[]),
        app::Brand { icon: "gmail".into(), color: "#EA4335".into() },
    );
    super::slack_app::render_card(started, width, "news-google-app", STAGE_HEIGHT, false, &gmail, window, cx)
}
