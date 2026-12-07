//! `saude-outras-maquinas`: o popover de saúde com o trilho das máquinas à esquerda; o ponteiro escolhe a outra máquina, que
//! tem o número vermelho, o corpo inteiro passa a ser o dela (memória a 94 % e o problema sério) e depois volta a esta.

use std::time::Instant;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use hangar_api::status::StatusSnapshot;
use serde_json::json;
use crate::{app::{chrome, status_parts as parts}, theme};

const CYCLE: f32 = 6.;
/// O ponteiro chega à outra máquina, o clique troca o corpo, o ponteiro sai; depois volta à primeira e clica.
const POINT: f32 = 1.2;
const PICK: f32 = 2.;
const LEAVE: f32 = 2.8;
const BACK_POINT: f32 = 4.6;
const BACK: f32 = 5.4;
/// A memória usada desta máquina, da outra (o problema sério, acima de 93 %) e da terceira.
const MEMORY: [f64; 3] = [58., 94., 71.];
/// Largura do popover com o trilho, como no app.
const POPOVER: f32 = 380. + 64.;
/// Altura fixa: o cartão não pula quando o corpo troca de máquina.
const STAGE_HEIGHT: f32 = 520.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame { pick: usize, pointer: Option<usize> }

fn frame(t: f32) -> Frame {
    let pick = usize::from((PICK..BACK).contains(&t));
    let pointer = if (POINT..LEAVE).contains(&t) { Some(1) } else if (BACK_POINT..CYCLE).contains(&t) { Some(0) } else { None };
    Frame { pick, pointer }
}

fn until_next_step(t: f32) -> f32 {
    [POINT, PICK, LEAVE, BACK_POINT, BACK, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// O retrato de amostra de uma máquina, com as sessões que mais gastam; a primeira leva a lista das máquinas.
fn snapshot(n: usize) -> Option<StatusSnapshot> {
    let mut value = serde_json::to_value(super::health_icon::snapshot(MEMORY[n])?).ok()?;
    let series = |base: f64| (0..20).map(|i| base + 4. * (i as f64 / 2.6).sin()).collect::<Vec<_>>();
    let item = |name: &str, provider: &str, cpu: f64| json!({ "name": name, "provider": provider, "headless": false, "asleep": false,
        "state": "working", "cpu_pct": cpu, "cpu_series": series(cpu) });
    value["sessions"] = match n {
        1 => json!({ "open": 6, "items": [item("api-pagamentos", "codex", 62.), item("landing-page", "claude", 18.)] }),
        _ => json!({ "open": 3, "items": [item("hangar", "claude", 12.), item("docs-site", "claude", 4.)] }),
    };
    if n == 0 {
        let machine = |id: &str, this: bool, state: &str| json!({ "id": id, "label": id, "this_machine": this, "state": state });
        value["machines"] = json!([machine("este-pc", true, "ok"), machine("notebook", false, "ok"), machine("vm-delphi", false, "ok"),
            machine("servidor-testes", false, "down")]);
    }
    serde_json::from_value(value).ok()
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let still = cx.reduce_motion();
    // Movimento reduzido: quadro parado já na outra máquina, com o número vermelho dela no trilho.
    let f = if still { Frame { pick: 1, pointer: None } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let machines: Vec<Option<StatusSnapshot>> = (0..3).map(snapshot).collect();
    let Some(local) = machines[0].as_ref() else { return div().into_any_element() };
    // O mesmo trilho do app, com os retratos de amostra no lugar dos pedidos às outras máquinas.
    let items = parts::rail(local, |id| match id {
        "notebook" => (parts::Reach::Ready, machines[1].as_ref()),
        _ => (parts::Reach::Ready, machines[2].as_ref()),
    });
    let rail = parts::rail_column(items.iter().enumerate().map(|(i, item)| {
        parts::rail_item(i, item, i == f.pick).tab_stop(false)
            .when(f.pointer == Some(i) && i != f.pick, |el| el.bg(theme::hover()))
            .when(f.pointer == Some(i), |el| el.child(chrome::small_icon(IconName::MousePointerClick, 16., theme::text())
                .absolute().left(px(30.)).top(px(24.))))
    }));
    let shown = machines[f.pick].as_ref().unwrap_or(local);
    let remote = (f.pick != 0).then(|| items[f.pick].label.clone());
    let (alerts, uptime) = parts::serious(shown);
    let body = parts::health_body(parts::panel(shown), alerts, uptime, remote, still, ["news-health-tile-memory", "news-health-tile-cpu"], |_| None);
    let popover = div().w(px(POPOVER)).max_w_full().child(chrome::popover(div().flex().child(rail)
        .child(div().flex_1().min_w_0().p(px(16.)).flex().flex_col().gap(px(12.)).children(body)).into_any_element(), false));
    div().id("news-health-machines").relative().w(width).p(px(14.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .min_h(px(STAGE_HEIGHT)).flex().justify_center().items_start()
        .child(popover)
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_pointer_picks_the_other_machine_and_comes_back() {
        assert_eq!(frame(0.5), Frame { pick: 0, pointer: None });
        assert_eq!(frame(1.5), Frame { pick: 0, pointer: Some(1) });
        assert_eq!(frame(2.4), Frame { pick: 1, pointer: Some(1) });
        assert_eq!(frame(4.), Frame { pick: 1, pointer: None });
        assert_eq!(frame(5.), Frame { pick: 1, pointer: Some(0) });
        assert_eq!(frame(5.7), Frame { pick: 0, pointer: Some(0) });
        assert!((until_next_step(3.) - 1.6).abs() < 1e-4);
    }

    #[test]
    fn only_the_other_machine_has_the_red_number() {
        let machines: Vec<_> = (0..3).map(snapshot).collect();
        let local = machines[0].as_ref().expect("amostra");
        let items = parts::rail(local, |id| (parts::Reach::Ready, machines[if id == "notebook" { 1 } else { 2 }].as_ref()));
        let badges: Vec<_> = items.iter().map(|item| (item.label.as_str(), item.icon.badge)).collect();
        assert_eq!(badges, [("este-pc", parts::Badge::None), ("notebook", parts::Badge::Count(1)), ("vm-delphi", parts::Badge::None),
            ("servidor-testes", parts::Badge::None)]);
        assert_eq!(items[3].reach, parts::Reach::Unreachable, "a máquina fora do ar fica apagada");
    }
}
