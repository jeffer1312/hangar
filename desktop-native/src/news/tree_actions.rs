//! `acoes-arvore-arquivos`: nova busca compacta, filtro de ignorados pelo Git e atalhos para VS Code, Zed e gerenciador de arquivos.

use std::time::Instant;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use crate::{
    app::{
        chrome,
        tree::{editors::{EditorKind, editor_icon}, tree_action_menu_row, tree_search_mode_chip, tree_search_shell},
    },
    fileicons,
    i18n::{tr, tr_shared},
    theme,
};

const CYCLE: f32 = 6.4;
const OPEN_MENU: f32 = 1.4;
const HIDE_IGNORED: f32 = 2.6;
const HIGHLIGHT_EDITOR: f32 = 4.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    menu_open: bool,
    hide_ignored: bool,
    highlight_vscode: bool,
}

fn frame(t: f32) -> Frame {
    Frame {
        menu_open: t >= OPEN_MENU,
        hide_ignored: t >= HIDE_IGNORED,
        highlight_vscode: t >= HIGHLIGHT_EDITOR,
    }
}

fn until_next_step(t: f32) -> f32 {
    [OPEN_MENU, HIDE_IGNORED, HIGHLIGHT_EDITOR, CYCLE]
        .into_iter()
        .find(|mark| *mark > t)
        .unwrap_or(CYCLE)
        - t
}

const COMPACT_BELOW: f32 = 260.;

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let f = if cx.reduce_motion() {
        Frame { menu_open: true, hide_ignored: true, highlight_vscode: false }
    } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let compact = width < px(COMPACT_BELOW);

    let search = tree_search_shell(false)
        .child(chrome::small_icon(IconName::Search, 12., theme::faint()))
        .child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(theme::faint()).child(tr_shared("arq_buscar", &[])))
        .when(!compact, |el| el.child(div().flex().items_center().gap(px(2.))
            .child(tree_search_mode_chip("news-tree-name", tr("tree_search_mode_name"), tr_shared("arq_modo_nomes", &[]), true))
            .child(tree_search_mode_chip("news-tree-text", tr("tree_search_mode_text"), tr_shared("arq_modo_conteudo", &[]), false))));

    let header = div().flex().items_center().gap(px(4.)).h(px(26.)).px(px(6.))
        .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child("HANGAR"))
        .child(div().font_family(theme::MONO).text_size(px(10.5)).text_color(theme::faint()).child("main"))
        .child(div().flex_1())
        .child(div().size(px(22.)).rounded(px(5.)).flex().items_center().justify_center()
            .when(f.menu_open, |el| el.bg(theme::accent_dim()))
            .child(chrome::small_icon(IconName::Ellipsis, 13., if f.menu_open { theme::accent() } else { theme::muted() })));

    let entries: &[(&str, bool, bool)] = &[
        ("src", true, false),
        ("target", true, true),
        ("node_modules", true, true),
        ("README.md", false, false),
    ];
    let list = div().flex().flex_col().gap(px(1.)).px(px(2.)).children(
        entries.iter().filter(|(_, _, ignored)| !(f.hide_ignored && *ignored)).map(|(name, dir, ignored)| {
            let icon = fileicons::tree_icon(name, *dir, false);
            div().h(px(22.)).px(px(6.)).rounded(px(5.)).flex().items_center().gap(px(5.))
                .child(if *ignored { icon.opacity(0.55) } else { icon })
                .child(div().truncate().text_size(px(12.)).text_color(if *ignored { theme::faint() } else { theme::text() }).child(*name))
        })
    );

    let menu_card = f.menu_open.then(|| {
        let menu_row = |icon: Option<AnyElement>, label: String, active: bool| {
            div().px(px(8.)).py(px(5.)).rounded(px(6.)).text_size(px(11.5)).text_color(theme::text())
                .when(active, |el| el.bg(theme::hover()))
                .child(tree_action_menu_row(icon, label))
        };
        div().absolute().top(px(if compact { 58. } else { 64. })).right(px(10.)).w(px(if compact { 188. } else { 228. }))
            .p(px(4.)).rounded(px(9.)).border_1().border_color(theme::border()).bg(theme::raised()).shadow_md()
            .flex().flex_col().gap(px(1.))
            .child(menu_row(
                f.hide_ignored.then(|| chrome::small_icon(IconName::Check, 13., theme::accent()).into_any_element()),
                tr("tree_hide_ignored"),
                !f.highlight_vscode,
            ))
            .child(div().h(px(1.)).my(px(2.)).mx(px(4.)).bg(theme::border()))
            .child(menu_row(Some(editor_icon(EditorKind::VsCode).into_any_element()), tr("tree_open_vscode"), f.highlight_vscode))
            .child(menu_row(Some(editor_icon(EditorKind::Zed).into_any_element()), tr("tree_open_zed"), false))
            .when(!compact, |el| el.child(menu_row(
                Some(chrome::small_icon(IconName::Folder, 13., theme::muted()).into_any_element()),
                tr("tree_open_file_manager"),
                false,
            )))
    });

    let panel = div().relative().w_full().min_h(px(if compact { 166. } else { 214. })).p(px(8.))
        .rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::background())
        .flex().flex_col().gap(px(4.))
        .child(search)
        .child(header)
        .child(list)
        .children(menu_card);

    div().id("news-tree-actions").w(width).max_w_full().p(px(if compact { 6. } else { 12. })).rounded(px(9.))
        .border_1().border_color(theme::border().alpha(0.08))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(panel)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn script_opens_menu_hides_ignored_and_highlights_editor() {
        assert_eq!(frame(0.5), Frame { menu_open: false, hide_ignored: false, highlight_vscode: false });
        assert_eq!(frame(2.0), Frame { menu_open: true, hide_ignored: false, highlight_vscode: false });
        assert_eq!(frame(3.0), Frame { menu_open: true, hide_ignored: true, highlight_vscode: false });
        assert_eq!(frame(5.0), Frame { menu_open: true, hide_ignored: true, highlight_vscode: true });
    }
}
