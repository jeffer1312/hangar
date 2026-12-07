//! `tarefas-de-todas-as-maquinas`: a lista junta as tarefas das máquinas ligadas, o filtro escolhe uma e a que não respondeu ganha aviso.

use std::{cell::Cell, time::{Duration, Instant}};
use gpui_kit::{assets::IconName, component::switch::Switch, prelude::FluentBuilder, *};
use crate::{app, i18n::tr_shared, theme};

const CYCLE: f32 = 7.5;
/// O filtro passa para uma máquina só.
const FILTER: f32 = 2.5;
/// Volta a todas, e a máquina fora do ar aparece no aviso.
const OFFLINE: f32 = 5.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Frame { All, OneMachine, Offline }

fn frame(t: f32) -> Frame {
    if t < FILTER { Frame::All } else if t < OFFLINE { Frame::OneMachine } else { Frame::Offline }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    [FILTER, OFFLINE, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

thread_local! {
    /// O redesenho já marcado: cada render só marca outro se o dele cair antes.
    static NEXT_REPAINT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Redesenha a janela no próximo degrau. Só é marcado enquanto a animação é desenhada: fechou o modal, para.
fn schedule_repaint(t: f32, window: &mut Window, cx: &mut App) {
    // Margem para o timer não acordar um pouco antes do degrau e desenhar o quadro velho.
    let at = Instant::now() + Duration::from_secs_f32(until_next_step(t)) + Duration::from_millis(5);
    if NEXT_REPAINT.get().is_some_and(|next| next > Instant::now() && next <= at) { return; }
    NEXT_REPAINT.set(Some(at));
    window.spawn(cx, async move |cx| {
        cx.background_executor().timer(at.saturating_duration_since(Instant::now())).await;
        let _ = cx.update(|window, _| window.refresh());
    }).detach();
}

/// Altura do quadro mais alto (aviso e duas tarefas): o cartão não pula entre os passos.
const STAGE_HEIGHT: f32 = 500.;

fn t(key: &str) -> String { tr_shared(key, &[]) }

/// Uma tarefa da lista como a tela a desenha: máquina em cima, texto da tarefa e o interruptor.
fn task(id: &str, machine: (IconName, Hsla, String), name: String, prompt: String, schedule: String, next: &str) -> Stateful<Div> {
    let (icon, color, machine) = machine;
    let zone = tr_shared("scheduled_timezone", &[("timezone", "America/Sao_Paulo")]);
    let next = tr_shared("scheduled_next", &[("time", next)]);
    app::scheduled_row_frame(SharedString::from(format!("news-machines-row-{id}")))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(8.))
            .child(app::scheduled_machine_label(format!("news-machines-label-{id}"), icon, color, machine, zone))
            .child(app::scheduled_row_text(name, prompt, schedule, next, t("scheduled_status_sent"), true)))
        .child(Switch::new(SharedString::from(format!("news-machines-enabled-{id}"))).checked(true).tab_stop(false))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com as tarefas das duas máquinas juntas.
    let f = if cx.reduce_motion() { Frame::All } else {
        let tick = started.elapsed().as_secs_f32() % CYCLE;
        schedule_repaint(tick, window, cx);
        frame(tick)
    };
    let home = (IconName::House, theme::success(), t("news_scheduled_machine_home"));
    let server = (IconName::Server, theme::accent(), t("news_scheduled_machine_server"));
    let filter_label = if f == Frame::OneMachine { server.2.clone() } else { t("scheduled_all_machines") };
    let filters = [t("scheduled_all"), t("scheduled_active"), t("scheduled_paused")];
    let daily = tr_shared("scheduled_schedule_weekly", &[("days", &t("scheduled_weekdays_only")), ("time", "09:00")]);
    let nightly = tr_shared("scheduled_schedule_weekly", &[("days", &t("scheduled_every_day")), ("time", "23:00")]);
    let toolbar = div().flex().flex_wrap().items_center().gap_2()
        .child(div().w(px(230.)).child(app::segments_preview("news-machines-filter", &filters, 0, cx)))
        .child(app::scheduled_machine_filter(filter_label).tab_stop(false));
    let offline = (f == Frame::Offline).then(|| app::settings_alert_banner(theme::Alert::Warning,
        tr_shared("scheduled_machine_offline", &[("machine", &t("news_scheduled_machine_laptop"))])));
    let list = div().flex().flex_col().rounded(px(8.)).border_1().border_color(theme::border()).overflow_hidden()
        .when(f != Frame::OneMachine, |el| el.child(task("home", home, t("scheduled_news_name"), t("scheduled_news_prompt"), daily, "07/12 09:00")))
        .child(task("server", server, t("news_scheduled_backup_name"), t("news_scheduled_backup_prompt"), nightly, "06/12 23:00"));
    div().id("news-scheduled-machines").relative().w(width).h(px(STAGE_HEIGHT)).p_4().rounded(px(9.)).border_1()
        .border_color(theme::border()).bg(theme::inset()).overflow_hidden().flex().flex_col().gap_3()
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(t("scheduled_title")))
        .child(toolbar)
        .children(offline)
        .child(list)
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
    fn script_filters_one_machine_then_shows_the_offline_one() {
        assert_eq!(frame(1.), Frame::All);
        assert_eq!(frame(3.), Frame::OneMachine);
        assert_eq!(frame(6.), Frame::Offline);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(1.), 1.5));
        assert!(close(until_next_step(3.), 2.));
        assert!(close(until_next_step(6.), 1.5));
    }
}
