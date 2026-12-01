//! `navegador-downloads`: a página baixa um arquivo, a linha abaixo da barra mostra o andamento e vira "concluído"
//! com Abrir e Mostrar na pasta; o botão de downloads da barra acompanha com o anel e o ponto verde.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::{Sizable, button::{Button, ButtonVariants}}, prelude::FluentBuilder, *};
use super::browser_tabs::{page, sample_tab, tab, tab_strip, toolbar};
use crate::{app::chrome, i18n::tr, theme};

const CYCLE: f32 = 7.5;
/// O botão da página é clicado e fica aceso este tanto antes de o download começar.
const CLICK: f32 = 0.8;
const START: f32 = 1.05;
/// O andamento sobe um degrau a cada `STEP`, nestes valores.
const STEP: f32 = 0.5;
const PROGRESS: [u8; 6] = [8, 23, 41, 58, 76, 92];
const DONE: f32 = 4.1;
const SIZE: &str = "312 KB";
const HEIGHT: f32 = 230.;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só a linha do download.
const COMPACT_BELOW: f32 = 240.;
const COMPACT_HEIGHT: f32 = 84.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Download { Idle, Running(u8), Done }

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { clicked: bool, download: Download }

fn frame(t: f32) -> Frame {
    let download = if t >= DONE { Download::Done } else if t >= START {
        Download::Running(PROGRESS[(((t - START) / STEP) as usize).min(PROGRESS.len() - 1)])
    } else { Download::Idle };
    Frame { clicked: (CLICK..START).contains(&t), download }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    let steps = (1..PROGRESS.len()).map(|k| START + k as f32 * STEP);
    steps.chain([CLICK, START, DONE, CYCLE]).filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// O botão de downloads da barra: anel com o andamento enquanto baixa, ponto verde quando termina.
fn downloads_button(download: Download, cx: &App) -> AnyElement {
    div().relative().flex_shrink_0().size(px(28.)).flex().items_center().justify_center()
        .child(chrome::icon_button("news-browser-downloads", IconName::Download, tr("news_browser_downloads"), cx).tab_stop(false))
        .when_some(match download { Download::Running(pct) => Some(pct), _ => None }, |el, pct| el.child(div().absolute().top(px(3.)).left(px(3.))
            .child(chrome::progress_ring("news-browser-downloads-ring", Some(pct as f32 / 100.), 22., 2., true))))
        .when(download == Download::Done, |el| el.child(div().absolute().top(px(5.)).right(px(5.)).size(px(6.)).rounded_full().bg(theme::success())))
        .into_any_element()
}

/// A linha abaixo da barra: andamento com Cancelar, ou concluído com Abrir, Mostrar na pasta e ×.
fn download_line(download: Download, compact: bool, cx: &App) -> Option<Div> {
    let file = tr("news_browser_download_file");
    let line = div().flex_shrink_0().flex().gap(px(if compact { 6. } else { 10. })).px(px(12.)).py(px(6.)).text_size(px(12.))
        .border_b_1().border_color(theme::border());
    let name = |done: bool| div().flex().items_center().gap(px(8.)).flex_1().min_w_0()
        .child(chrome::small_icon(IconName::Download, 14., if done { theme::success() } else { theme::muted() }))
        .child(div().min_w_0().truncate().child(file.clone()))
        .when(done && !compact, |el| el.child(div().flex_shrink_0().text_color(theme::muted())
            .child(format!("· {}", tr("news_browser_download_saved").replace("{size}", SIZE)))));
    let line = match download {
        Download::Idle => return None,
        Download::Running(pct) => {
            let bar = div().h(px(4.)).rounded(px(2.)).bg(theme::text().alpha(0.12)).overflow_hidden()
                .child(div().h_full().w(relative(pct as f32 / 100.)).bg(theme::accent()));
            let bar = if compact { bar.flex_1() } else { bar.w(px(120.)).flex_shrink_0() };
            let amount = div().flex_shrink_0().text_color(theme::muted())
                .child(tr("news_browser_download_progress").replace("{pct}", &pct.to_string()).replace("{size}", SIZE));
            let cancel = Button::new("news-browser-download-cancel").outline().xsmall().icon(IconName::Close).label(tr("cancel")).tab_stop(false);
            if compact {
                line.flex_col().child(name(false)).child(div().flex().items_center().gap(px(8.)).child(bar).child(amount))
            } else {
                line.items_center().child(name(false)).child(bar).child(amount).child(cancel)
            }
        }
        Download::Done => {
            let open = Button::new("news-browser-download-open").primary().xsmall().icon(IconName::FileText).label(tr("open")).tab_stop(false);
            let folder = Button::new("news-browser-download-folder").outline().xsmall().icon(IconName::FolderOpen).label(tr("file_card_show_in_folder")).tab_stop(false);
            if compact {
                line.flex_col().child(name(true)).child(div().flex().items_center().gap(px(6.)).child(open).child(folder))
            } else {
                line.items_center().child(name(true)).child(open).child(folder)
                    .child(chrome::icon_button("news-browser-download-close", IconName::Close, tr("close"), cx).tab_stop(false))
            }
        }
    };
    Some(line)
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado no download concluído, com os botões à vista.
    let f = if cx.reduce_motion() { Frame { clicked: false, download: Download::Done } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let compact = width < px(COMPACT_BELOW);
    let stage = div().id("news-browser-downloads").relative().w(width).h(px(if compact { COMPACT_HEIGHT } else { HEIGHT }))
        .rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(theme::chrome()).flex().flex_col();
    let stage = if compact {
        // Antes de começar, a linha já aparece no primeiro degrau: o cartão estreito só tem ela.
        let download = if f.download == Download::Idle { Download::Running(PROGRESS[0]) } else { f.download };
        stage.justify_center().children(download_line(download, true, cx))
    } else {
        let tabs = (0..3).map(|i| tab(sample_tab(i).0, i == 0, false, false)).collect();
        stage.child(tab_strip(tabs, false, false))
            .child(toolbar(sample_tab(0).1, Some(downloads_button(f.download, cx)), cx))
            .children(download_line(f.download, false, cx))
            .child(page(theme::accent().alpha(0.8), Some((tr("news_browser_download_button"), f.clicked)), false))
    };
    // Miniatura só leitura: nada aqui dentro recebe o mouse.
    stage.child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll()).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn script_clicks_downloads_in_steps_and_finishes() {
        assert_eq!(frame(0.3), Frame { clicked: false, download: Download::Idle });
        assert_eq!(frame(0.9), Frame { clicked: true, download: Download::Idle });
        assert_eq!(frame(1.2), Frame { clicked: false, download: Download::Running(8) });
        assert_eq!(frame(2.1), Frame { clicked: false, download: Download::Running(41) });
        assert_eq!(frame(4.), Frame { clicked: false, download: Download::Running(92) });
        assert_eq!(frame(5.), Frame { clicked: false, download: Download::Done });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.6));
        assert!(close(until_next_step(1.2), 0.35));
        assert!(close(until_next_step(3.9), 0.2));
        assert!(close(until_next_step(5.), 2.5));
    }
}
