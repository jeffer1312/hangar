//! O aviso único da coleta anônima ligada por padrão: o que vai, o que nunca vai e o caminho para desligar.
use super::*;
use gpui_kit::component::dialog::Dialog;

/// Ao clicar: `true` = "Desligar nas Configurações". Os dois botões marcam o aviso como visto e fecham o cartão.
pub(in crate::app) type Answer = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// `machines` só com mais de uma máquina no cartão.
pub(in crate::app) fn dialog(dialog: Dialog, machines: Option<String>, answer: Answer) -> Dialog {
    let item = |icon: IconName, key: &str, never: bool| div().flex().items_start().gap(px(10.))
        .child(Icon::new(icon).size(px(16.)).flex_shrink_0().mt(px(1.)).text_color(if never { theme::muted() } else { theme::accent() }))
        .child(div().flex_1().min_w_0().whitespace_normal().child(tr_shared(key, &[])));
    let list = |title: &str, items: Vec<Div>| div().flex().flex_col().gap(px(7.))
        .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(tr_shared(title, &[])))
        .children(items);
    let button = |id: &'static str, settings: bool| {
        let answer = answer.clone();
        Button::new(id).debug_selector(move || id.into()).label(tr_shared(if settings { "telemetry_notice_settings" } else { "telemetry_notice_ok" }, &[]))
            .on_click(move |_, window, cx| { window.close_dialog(cx); answer(settings, window, cx); })
    };
    let body = div().px(px(26.)).pt(px(22.)).pb(px(24.)).flex().flex_col().gap(px(14.)).text_size(px(13.5)).text_color(theme::text())
        .child(div().flex().flex_col().gap(px(6.)).text_center()
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(tr_shared("telemetry_notice_title", &[])))
            .child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr_shared("telemetry_notice_subtitle", &[]))))
        .child(list("telemetry_notice_sends", vec![
            item(IconName::ChartBar, "telemetry_notice_sends_features", false),
            item(IconName::TriangleAlert, "telemetry_notice_sends_failures", false),
            item(IconName::Monitor, "telemetry_notice_sends_machine", false),
            item(IconName::SlidersHorizontal, "telemetry_notice_sends_settings", false),
        ]))
        .child(list("telemetry_notice_never", vec![
            item(IconName::Ban, "telemetry_notice_never_content", true),
            item(IconName::Lock, "telemetry_notice_never_identity", true),
        ]))
        .when_some(machines, |el, machines| el.child(div().debug_selector(|| "telemetry-notice-machines".into())
            .text_size(px(12.)).text_color(theme::muted()).whitespace_normal()
            .child(tr_shared("telemetry_notice_machines", &[("machines", &machines)]))))
        .child(div().mt(px(8.)).flex().flex_wrap().justify_center().gap(px(10.))
            .child(button("telemetry-notice-ok", false))
            .child(button("telemetry-notice-settings", true).primary()));
    popup::dialog(dialog).w(px(460.)).p_0().close_button(false).child(hero()).child(body)
}

/// A faixa do topo: uma linha de configurações em miniatura, com a marca e o interruptor ligado.
fn hero() -> Div {
    // Grafite do ladrilho do ícone, igual nos dois temas: é a marca, não uma superfície do tema.
    let graphite = linear_gradient(160., linear_color_stop(rgb(0x5b6266), 0.), linear_color_stop(rgb(0x141617), 1.));
    let bar = |width: f32| div().h(px(6.)).w(relative(width)).rounded(px(3.)).bg(gpui_kit::white().opacity(0.16));
    let line = |end: AnyElement| div().flex().items_center().justify_between().gap(px(10.)).child(bar(0.55)).child(end);
    let switch = div().w(px(26.)).h(px(14.)).rounded(px(7.)).bg(theme::accent()).flex().items_center().justify_end().px(px(2.))
        .child(div().size(px(10.)).rounded_full().bg(theme::on_accent_or_white()));
    div().h(px(150.)).rounded_t(px(16.)).bg(graphite).flex().items_center().justify_center()
        .child(div().w(px(230.)).p(px(12.)).rounded(px(12.)).bg(gpui_kit::black().opacity(0.55)).flex().flex_col().gap(px(8.))
            .child(div().flex().items_center().gap(px(10.))
                .child(img(crate::HANGAR_ICON).size(px(44.)).flex_shrink_0())
                .child(div().flex_1().flex().flex_col().gap(px(6.)).child(bar(0.8)).child(bar(0.55))))
            .child(line(switch.into_any_element()))
            .child(line(Icon::new(IconName::Lock).size(px(12.)).text_color(gpui_kit::white().opacity(0.5)).into_any_element())))
}

/// `HANGAR_NATIVE_PREVIEW=telemetry-notice` (build de debug): o cartão com duas máquinas de amostra; os botões só fecham.
#[cfg(debug_assertions)]
pub(in crate::app) fn open_preview(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |d, _, _| dialog(d, Some("casa, notebook".into()), Rc::new(|_, _, _| {})));
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use std::cell::RefCell;
    use ::gpui::{Modifiers, TestAppContext, VisualTestContext, size};

    struct Host;
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div().size_full() }
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| { let _ = window.draw(cx); });
    }

    fn open(cx: &mut VisualTestContext, machines: Option<&str>, answers: &Rc<RefCell<Vec<bool>>>) {
        let (machines, record) = (machines.map(str::to_owned), answers.clone());
        cx.update(|window, cx| window.open_dialog(cx, move |d, _, _| {
            let record = record.clone();
            dialog(d, machines.clone(), Rc::new(move |settings, _, _| record.borrow_mut().push(settings)))
        }));
        draw(cx);
        draw(cx);
    }

    #[::gpui::test]
    fn both_buttons_answer_and_close_and_only_settings_asks_for_the_settings(cx: &mut TestAppContext) {
        cx.update(|cx| { gpui_kit::init(cx); cx.set_reduce_motion(true); });
        let (_, cx) = cx.add_window_view(|window, cx| { let view = cx.new(|_| Host); gpui_kit::component::Root::new(view, window, cx) });
        cx.simulate_resize(size(px(900.), px(900.)));
        let answers = Rc::new(RefCell::new(Vec::new()));

        open(cx, None, &answers);
        assert!(cx.debug_bounds("telemetry-notice-machines").is_none(), "uma máquina só: sem a linha das máquinas");
        let ok = cx.debug_bounds("telemetry-notice-ok").expect("o cartão abre com Entendi");
        cx.simulate_click(ok.center(), Modifiers::default());
        draw(cx);
        assert_eq!(*answers.borrow(), [false]);
        assert!(cx.debug_bounds("telemetry-notice-ok").is_none(), "Entendi fecha o cartão");

        open(cx, Some("casa, notebook"), &answers);
        assert!(cx.debug_bounds("telemetry-notice-machines").is_some(), "várias máquinas: o cartão diz quais");
        let settings = cx.debug_bounds("telemetry-notice-settings").expect("o cartão abre com Desligar nas Configurações");
        cx.simulate_click(settings.center(), Modifiers::default());
        draw(cx);
        assert_eq!(*answers.borrow(), [false, true]);
        assert!(cx.debug_bounds("telemetry-notice-settings").is_none());
    }
}
