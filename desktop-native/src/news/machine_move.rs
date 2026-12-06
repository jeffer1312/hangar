//! `continuar-em-outra-maquina`: o menu da sessão abre a janela das máquinas; a escolhida mostra o que vai junto e o que
//! some com a pasta; "Continuar lá" leva a sessão, a linha mostra a ida e ela reaparece sob a outra máquina.
//!
//! A janela repete o desenho de `app/machine_move/dialog.rs` com as mesmas chaves de texto: as peças de lá são privadas do
//! módulo da tela.

use std::time::Instant;
use gpui_kit::{component::{ActiveTheme, Disableable, Sizable, StyledExt, button::{Button, ButtonVariants}}, prelude::FluentBuilder, *};
use crate::{app::{self, chrome, RowSub}, i18n::{tr, tr_shared}, theme};

const CYCLE: f32 = 9.;
/// O item "Continuar em outra máquina…" acende no menu.
const PICK: f32 = 0.7;
/// A janela abre, com as máquinas ainda sendo conferidas.
const DIALOG: f32 = 1.3;
/// As prévias chegam: a primeira máquina livre fica marcada e o "O que vai junto" aparece.
const READY: f32 = 2.0;
/// "Continuar lá" apertado.
const PRESS: f32 = 4.6;
/// A janela fecha e a linha passa pelas fases da ida.
const WAITING: f32 = 5.2;
const SENDING: f32 = 6.0;
const OPENING: f32 = 6.8;
/// A sessão aparece sob a outra máquina.
const MOVED: f32 = 7.6;
/// Altura do quadro com a janela aberta: o cartão não pula entre os passos.
const STAGE_HEIGHT: f32 = 384.;
const BRANCH: &str = "fix/login";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step { Menu { picked: bool }, Dialog { ready: bool, pressing: bool }, Phase(&'static str), Moved }

fn step(t: f32) -> Step {
    match t {
        t if t >= MOVED => Step::Moved,
        t if t >= OPENING => Step::Phase("opening"),
        t if t >= SENDING => Step::Phase("sent"),
        t if t >= WAITING => Step::Phase("waiting_idle"),
        t if t >= DIALOG => Step::Dialog { ready: t >= READY, pressing: t >= PRESS },
        t => Step::Menu { picked: t >= PICK },
    }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    [PICK, DIALOG, READY, PRESS, WAITING, SENDING, OPENING, MOVED, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// A fase na linha, com o texto que a lista mostra (`machine_move_line` + a fase).
fn phase_text(phase: &str, machine: &str) -> String {
    let phase = match phase {
        "sent" => tr("machine_move_phase_sent_size").replace("{size}", &format!("1{}8 MB", tr("decimal"))),
        "waiting_idle" => tr_shared("machine_move_phase_waiting", &[]),
        other => tr_shared(&format!("machine_move_phase_{other}"), &[]),
    };
    tr_shared("machine_move_line", &[("machine", machine), ("phase", &phase)])
}

/// A linha como a barra a desenha: marca do agente, nome e a segunda linha.
fn row(id: &str, name: String, working: bool, sub: Option<(String, Hsla)>) -> Stateful<Div> {
    let avatar = chrome::session_avatar(&chrome::AvatarLook::new("claude", None, if working { "working" } else { "idle" }, false), 28., None);
    app::session_row_frame(SharedString::from(format!("news-machine-move-row-{id}")), false)
        .child(avatar)
        .child(app::session_row_text().child(app::session_row_name(name))
            .when_some(sub, |el, (text, color)| el.child(app::session_row_sub(text, RowSub::Working, color, false))))
}

/// O menu da linha com o visual do `menu_style`; o item novo acende quando escolhido.
fn menu(name: String, picked: bool, cx: &App) -> Div {
    let items = [tr("sidebar_rename"), tr("sidebar_hide"), tr_shared("machine_move_menu", &[])];
    let last = items.len() - 1;
    let items = items.into_iter().enumerate().map(|(i, label)| {
        div().flex().items_center().h(app::menu_item_height()).text_color(cx.theme().foreground).refine_style(&app::menu_item_look())
            .when(picked && i == last, |el| el.bg(cx.theme().tokens.accent).text_color(cx.theme().accent_foreground))
            .child(div().truncate().child(label))
    });
    div().refine_style(&app::menu_surface_look())
        .child(div().flex().flex_col().refine_style(&app::menu_list_look()).child(app::menu_label(name)).children(items))
}

/// Uma máquina da janela: bolinha, nome e o estado cinza à direita; a marcada ganha a borda de destaque.
fn machine(i: usize, name: String, color: Hsla, status: String, usable: bool, on: bool) -> Stateful<Div> {
    div().id(SharedString::from(format!("news-machine-move-machine-{i}"))).flex().items_center().gap(px(10.)).px(px(12.)).py(px(7.))
        .rounded(px(8.)).border_1().bg(theme::inset())
        .border_color(if on { theme::accent() } else { transparent_black() })
        .when(on, |el| el.bg(theme::accent().opacity(0.10)))
        .when(!usable, |el| el.opacity(0.45))
        .child(div().flex_shrink_0().size(px(9.)).rounded_full().bg(color))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(div().flex_shrink_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::muted()).child(status))
}

/// A janela "Continuar em outra máquina" na amostra: o destino, a outra que clonaria e a que está fora do ar.
fn dialog(width: f32, there: &str, ready: bool, pressing: bool) -> Div {
    let checking = tr_shared("machine_move_status_checking", &[]);
    let sessions = |n: usize| tr_shared("machine_move_status_sessions", &[("n", &n.to_string())]);
    let (first, second) = if ready {
        (format!("{} · {}", tr_shared("machine_move_status_has_repo", &[]), sessions(3)), format!("{} · {}", tr_shared("machine_move_status_clone", &[]), sessions(1)))
    } else { (checking.clone(), checking) };
    let title = |key: &str| div().font_weight(FontWeight::SEMIBOLD).child(tr_shared(key, &[]));
    let muted = |text: String| div().text_color(theme::muted()).whitespace_normal().child(text);
    let files = tr("machine_move_files").replace("{changed}", "5").replace("{staged}", "2").replace("{untracked}", "2")
        .replace("{size}", &format!("1{}8 MB", tr("decimal")));
    let lines = div().flex().flex_col().gap(px(3.))
        .child(div().flex().flex_wrap().items_center().gap(px(4.)).text_color(theme::muted())
            .child(div().font_family(theme::MONO).child(BRANCH))
            .child(format!("· {}", tr("machine_move_local_commits").replace("{n}", "3"))))
        .child(muted(files))
        .child(muted(tr("machine_move_conv_native")))
        .child(div().text_color(theme::danger()).whitespace_normal().child(tr_shared("machine_move_deleted", &[("files", ".env, dados-locais.sqlite")])));
    let foot = div().pt(px(6.)).flex().items_center().justify_end().gap(px(10.))
        .child(Button::new("news-machine-move-cancel").outline().small().label(tr("cancel")).tab_stop(false))
        .child(Button::new("news-machine-move-go").primary().small().label(if pressing { tr("machine_move_starting") } else { tr_shared("machine_move_go", &[]) })
            .loading(pressing).disabled(!ready).tab_stop(false));
    let card = div().w(px(width)).p(px(16.)).flex().flex_col().gap(px(7.)).text_size(px(13.))
        .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(15.)).child(tr_shared("machine_move_title", &[])))
        .child(title("machine_move_machines"))
        .child(machine(0, there.to_owned(), theme::server_color("news-notebook"), first, ready, ready))
        .child(machine(1, tr_shared("news_tags_sample_machine", &[]), theme::server_color("news-vps"), second, ready, false))
        .child(machine(2, tr_shared("news_connect_sample_machine", &[]), theme::faint(), tr_shared("machine_move_status_offline", &[]), false, false))
        .when(ready, |el| el.child(div().pt(px(4.)).child(title("machine_move_goes"))).child(lines))
        .child(foot);
    div().child(chrome::popover(card.into_any_element(), false))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: a janela com a prévia, que diz o que vai junto e o que some.
    let step = if cx.reduce_motion() { Step::Dialog { ready: true, pressing: false } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        self::step(t)
    };
    let compact = width < px(400.);
    let pad = if compact { 6. } else { 14. };
    let list_width = (f32::from(width) - 2. * pad).min(300.);
    let (here, there) = (tr("news_placement_free"), tr_shared("news_rows_sample_machine", &[]));
    let moving = tr_shared("news_rename_sample_name", &[]);
    let task = tr_shared("news_codex_agent_task", &[]);
    let moved = step == Step::Moved;
    let moving_sub = match step {
        Step::Phase(phase) => (phase_text(phase, &there), theme::accent_text()),
        _ => (task.clone(), theme::muted()),
    };
    let mut list = div().w(px(list_width)).flex().flex_col().gap(px(2.))
        .child(app::group_header_look(div(), here.clone(), true, Some(if moved { 1 } else { 2 }), 0));
    if !moved { list = list.child(row("moving", moving.clone(), true, Some(moving_sub))); }
    list = list.child(row("here", tr_shared("news_tags_sample_session_other", &[]), false, None))
        .child(app::group_header_look(div(), there.clone(), true, Some(if moved { 2 } else { 1 }), 0));
    if moved { list = list.child(row("moved", moving.clone(), true, Some((task, theme::muted())))); }
    list = list.child(row("there", tr_shared("news_tags_sample_session", &[]), false, None));
    let overlay = match step {
        Step::Menu { picked } => Some(div().absolute().top(px(46.)).left(px(if compact { 18. } else { pad + 120. }))
            .w(px(if compact { list_width - 24. } else { 240. })).child(menu(moving, picked, cx))),
        Step::Dialog { ready, pressing } => Some(div().absolute().top_0().left_0().size_full().flex().items_center().justify_center()
            .bg(theme::background().alpha(0.45)).child(dialog((f32::from(width) - 16.).min(440.), &there, ready, pressing))),
        _ => None,
    };
    div().id("news-machine-move").relative().w(width).h(px(STAGE_HEIGHT)).p(px(pad)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(list)
        .children(overlay)
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn script_goes_from_the_menu_through_the_window_and_the_phases_to_the_other_machine() {
        assert_eq!(step(0.2), Step::Menu { picked: false });
        assert_eq!(step(1.0), Step::Menu { picked: true });
        assert_eq!(step(1.5), Step::Dialog { ready: false, pressing: false });
        assert_eq!(step(3.0), Step::Dialog { ready: true, pressing: false });
        assert_eq!(step(4.8), Step::Dialog { ready: true, pressing: true });
        assert_eq!(step(5.5), Step::Phase("waiting_idle"));
        assert_eq!(step(6.2), Step::Phase("sent"));
        assert_eq!(step(7.0), Step::Phase("opening"));
        assert_eq!(step(8.0), Step::Moved);
    }

    #[test]
    fn row_phase_reads_like_the_list() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(phase_text("sent", "notebook"), "⇢ notebook · enviando 1,8 MB");
        assert_eq!(phase_text("waiting_idle", "notebook"), "⇢ notebook · esperando o turno terminar");
        assert_eq!(phase_text("opening", "notebook"), "⇢ notebook · abrindo lá");
    }

    #[test]
    fn the_news_name_opens_this_animation() {
        assert!(super::super::animation("continuar-em-outra-maquina").is_some(), "o `animacao:` da novidade não acha a animação");
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.5));
        assert!(close(until_next_step(5.3), 0.7));
        assert!(close(until_next_step(8.0), 1.0));
    }
}
