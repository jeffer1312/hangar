//! `botoes-da-tela-grande`: os botões fixos no topo da tela grande do cartão; o da aba à vista fica destacado, e o
//! dos MRs abre a lista para escolher.

use std::time::Instant;
use gpui_kit::{component::StyledExt, *};
use serde_json::{Value, json};
use crate::{app, i18n::tr, plugin_ui::{self, TopItem, TopOpen}, theme};

const CYCLE: f32 = 8.;
/// Quando a aba MR abre, quando o menu dos MRs abre e quando a aba Jenkins abre, dentro do ciclo.
const STEPS: [f32; 3] = [2., 3.5, 6.];
/// Os painéis da miniatura, na ordem das abas, com a chave do nome de cada aba.
const PANES: [(&str, &str); 3] = [("news-pm", "news_top_tab_pm"), ("news-mr", "news_top_tab_mr"), ("news-jenkins", "news_top_tab_jenkins")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame { tab: usize, menu: bool }

fn frame(t: f32) -> Frame {
    match STEPS.iter().filter(|step| t >= **step).count() {
        0 => Frame { tab: 0, menu: false },
        1 => Frame { tab: 1, menu: false },
        2 => Frame { tab: 1, menu: true },
        _ => Frame { tab: 2, menu: false },
    }
}

fn until_next_step(t: f32) -> f32 { STEPS.iter().copied().chain([CYCLE]).find(|step| *step > t).unwrap_or(CYCLE) - t }

fn badge(text: &str, tone: &str, icon: &str) -> Value { json!({"text": tr(text), "tone": tone, "icon": icon}) }

/// O painel com o contrato no nó oculto, no mesmo formato que o mod manda.
fn pane(id: &str, top_action: Value) -> Value {
    let contract = json!({"blocks": [], "top_action": top_action});
    json!({"id": id, "tree": {"type": "Box", "children": [
        {"type": "Box", "props": {"key": format!("hangar:panel:v1:{contract}"), "display": "none"}},
    ]}})
}

fn panes() -> [Value; 3] {
    [
        pane(PANES[0].0, json!({"label": tr("news_top_help"), "url": "https://help.example.com/pm/41817"})),
        pane(PANES[1].0, json!({"label": tr("news_top_mrs"), "items": [
            {"label": "!412", "meta": tr("news_top_repo_web"), "meta_mono": true,
             "badge": badge("news_top_mr_approved", "success", "check"), "url": "https://git.example.com/mr/412"},
            {"label": "!88", "meta": tr("news_top_repo_server"), "meta_mono": true,
             "badge": badge("news_top_mr_review", "info", "spinner"), "url": "https://git.example.com/mr/88"},
            {"label": "!57", "meta": tr("news_top_repo_app"), "meta_mono": true,
             "badge": badge("news_top_mr_threads", "warning", "dot"), "url": "https://git.example.com/mr/57"},
        ]})),
        pane(PANES[2].0, json!({"label": tr("news_top_jenkins"), "url": "https://ci.example.com/job/41817"})),
    ]
}

/// O menu aberto, com o visual do `menu_style` e as mesmas linhas da tela grande.
fn menu(pane: &str, items: &[TopItem]) -> Div {
    div().w(px(300.)).refine_style(&app::menu_surface_look())
        .child(div().flex().flex_col().refine_style(&app::menu_list_look())
            .children(items.iter().enumerate().map(|(i, item)| div().flex().items_center().h(app::menu_item_height())
                .refine_style(&app::menu_item_look()).child(item.row(&format!("news-top-{pane}-{i}"))))))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com a aba MR à vista e o menu dela aberto, que mostra as duas coisas.
    let f = if cx.reduce_motion() { Frame { tab: 1, menu: true } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let panes = panes();
    let active = PANES[f.tab].0;
    // Miniatura só de leitura: as abas e os botões não levam clique.
    let tabs = PANES.iter().map(|(id, name)| plugin_ui::expanded_tab(id, tr(name), None, *id == active, cx).into_any_element()).collect::<Vec<_>>();
    let bar = plugin_ui::top_bar(&panes, active).into_iter().map(|button| {
        let open = match (&button.action.open, f.menu) { (TopOpen::Menu(items), true) => Some(menu(&button.pane, items)), _ => None };
        div().relative().child(button.face(cx))
            .children(open.map(|menu| div().absolute().top(px(36.)).right_0().child(menu)))
    }).collect::<Vec<_>>();
    let header = div().h(px(56.)).px_3().flex().items_center().gap_3().border_b_1().border_color(theme::border())
        .child(div().flex_1().min_w_0().flex().items_center().gap_1().children(tabs))
        .child(div().flex_shrink_0().flex().items_center().gap(px(6.)).children(bar));
    // Linhas apagadas no lugar da página: o que importa é o topo, que não rola com ela.
    let page = div().absolute().top(px(56.)).left_0().right_0().p_3().flex().flex_col().gap(px(10.))
        .children([0.62_f32, 0.9, 0.48].map(|share| div().h(px(9.)).w(relative(share)).rounded(px(4.)).bg(theme::border())));
    div().w(width).p(px(14.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06)).bg(theme::inset())
        // A página antes do cabeçalho: pintado depois, o menu aberto fica por cima dela, como o popup da tela.
        .child(div().relative().h(px(176.)).rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::surface())
            .child(page).child(header))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_tab_moves_to_mr_opens_the_menu_then_moves_to_jenkins() {
        assert_eq!([0., 1.9, 2., 3.4, 3.5, 5.9, 6., 7.9].map(frame), [
            Frame { tab: 0, menu: false }, Frame { tab: 0, menu: false }, Frame { tab: 1, menu: false }, Frame { tab: 1, menu: false },
            Frame { tab: 1, menu: true }, Frame { tab: 1, menu: true }, Frame { tab: 2, menu: false }, Frame { tab: 2, menu: false },
        ]);
        assert!((until_next_step(1.) - 1.).abs() < 1e-4);
        assert!((until_next_step(7.) - 1.).abs() < 1e-4, "depois do último passo, espera o ciclo recomeçar");
    }

    #[test]
    fn every_pane_gets_its_button_and_the_mrs_open_a_menu() {
        let panes = panes();
        let bar = plugin_ui::top_bar(&panes, PANES[1].0);
        assert_eq!(bar.len(), 3);
        assert!(matches!(&bar[1].action.open, TopOpen::Menu(items) if items.len() == 3));
        assert!(bar[1].active && !bar[0].active);
    }
}
