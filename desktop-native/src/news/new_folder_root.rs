//! `nova-pasta-raiz`: o "+" das abas acrescenta uma pasta e a abre; "Nova pasta" cria a pasta do projeto e já a escolhe.

use std::time::Instant;
use gpui_kit::{base::Selectable, component::{Disableable, Sizable, button::{Button, ButtonVariants}}, prelude::FluentBuilder, *};
use crate::{app, i18n::tr, theme};

const CYCLE: f32 = 7.;
/// O "+" acende.
const PLUS: f32 = 1.;
/// A aba nova surge, já aberta.
const ROOT: f32 = 1.4;
/// "Nova pasta" acende.
const NEW: f32 = 2.6;
/// A linha do nome aparece.
const NAME: f32 = 3.;
/// Criar acende.
const CREATE: f32 = 4.4;
/// A pasta entra na lista, escolhida.
const MADE: f32 = 4.8;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { plus: bool, root: bool, new: bool, naming: bool, create: bool, made: bool }

fn frame(t: f32) -> Frame {
    Frame {
        plus: (PLUS..ROOT).contains(&t),
        root: t >= ROOT,
        new: (NEW..NAME).contains(&t),
        naming: (NAME..MADE).contains(&t),
        create: (CREATE..MADE).contains(&t),
        made: t >= MADE,
    }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    [PLUS, ROOT, NEW, NAME, CREATE, MADE, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

fn schedule_repaint(t: f32, window: &mut Window, cx: &mut App) { super::repaint_in(until_next_step(t), window, cx) }

fn folder(id: &'static str, name: String, on: bool, cx: &App) -> AnyElement {
    let line = app::FolderLine { path: name.clone(), name, git: false, claude_md: false, time: None };
    app::folder_button(id, on, true, cx).w_full().h_auto().px(px(10.)).tab_stop(false).selected(on)
        .child(app::folder_content(line, on, true)).into_any_element()
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com a aba nova aberta e o nome da pasta digitado.
    let f = if cx.reduce_motion() { frame(NAME) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        schedule_repaint(t, window, cx);
        frame(t)
    };
    let (first, added, name) = (tr("news_new_folder_first"), tr("news_new_folder_root"), tr("news_new_folder_name"));
    let tabs = app::roots_track(false)
        .child(app::root_tab("news-new-folder-first", first.clone(), !f.root, false, cx).tab_stop(false))
        .when(f.root, |el| el.child(app::root_tab("news-new-folder-added", added.clone(), true, false, cx).tab_stop(false)))
        .child(app::add_root_trigger("news-new-folder-plus").selected(f.plus).tab_stop(false));
    let list = div().flex().flex_col().gap(px(2.))
        .when(f.made, |el| el.child(folder("news-new-folder-made", name.clone(), true, cx)))
        .child(folder("news-new-folder-existing", tr("news_new_folder_existing"), false, cx));
    let field = div().h(px(24.)).px(px(8.)).flex().items_center().rounded(px(6.)).border_1().border_color(theme::control_border())
        .text_size(px(12.5)).child(name.clone()).into_any_element();
    let naming = f.naming.then(|| app::new_folder_row("news-new-folder-row", field,
        Button::new("news-new-folder-create").primary().small().label(tr("create_new_folder_create")).selected(f.create).tab_stop(false),
        app::line_button("news-new-folder-cancel", cx).small().label(tr("cancel")).tab_stop(false),
        if f.root { &added } else { &first }));
    let footer = div().pt(px(10.)).border_t_1().border_color(theme::border()).flex()
        .child(app::new_folder_button("news-new-folder", cx).selected(f.new).disabled(f.naming).tab_stop(false));
    div().id("news-new-folder-root").w(width).p(px(14.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().flex_col().gap(px(12.))
        .child(tabs).child(list).children(naming).child(footer).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_plus_opens_a_tab_and_new_folder_ends_chosen_in_the_list() {
        let none = Frame { plus: false, root: false, new: false, naming: false, create: false, made: false };
        assert_eq!(frame(0.5), none);
        assert_eq!(frame(1.2), Frame { plus: true, ..none });
        assert_eq!(frame(2.), Frame { root: true, ..none });
        assert_eq!(frame(2.8), Frame { root: true, new: true, ..none });
        assert_eq!(frame(3.5), Frame { root: true, naming: true, ..none });
        assert_eq!(frame(4.6), Frame { root: true, naming: true, create: true, ..none });
        assert_eq!(frame(6.), Frame { root: true, made: true, ..none });
    }
}
