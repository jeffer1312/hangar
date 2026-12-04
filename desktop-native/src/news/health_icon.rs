//! `saude-do-hangar`: a marca do Hangar com os dois anéis enche, a memória do PC sobe até o aviso e o problema sério acende
//! o número; ao lado, o topo da tela Status com o aviso e o bloco "O Hangar em si".

use std::time::Instant;
use chrono::{Duration as Span, Utc};
use gpui_kit::*;
use hangar_api::status::StatusSnapshot;
use serde_json::{Value, json};
use crate::{app::{chrome, status_parts as parts}, theme};

const CYCLE: f32 = 7.;
/// Memória usada do PC em cada degrau: tudo certo, subindo, o aviso amarelo (85 %) e o problema sério (93 %).
const STEPS: [(f32, f64); 4] = [(0., 58.), (2., 76.), (3., 89.), (4., 95.)];
const ICON: f32 = 64.;
/// Altura do quadro com o aviso: o cartão não pula entre os degraus.
const STAGE_HEIGHT: f32 = 560.;
const GIB: f64 = (1u64 << 30) as f64;
const MIB: f64 = (1u64 << 20) as f64;
const TOTAL: f64 = 32. * GIB;
const HANGAR: f64 = 1.4 * GIB;
const AGENTS: f64 = 6.2 * GIB;

/// A memória usada (%) no instante `t` do ciclo.
fn frame(t: f32) -> f64 { STEPS.iter().rev().find(|(at, _)| t >= *at).map_or(STEPS[0].1, |(_, pct)| *pct) }

fn until_next_step(t: f32) -> f32 {
    STEPS.iter().map(|(at, _)| *at).chain([CYCLE]).filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// Vinte pontos de CPU (% de um núcleo) com uma onda leve: a curva parece de processo de verdade.
fn wave(base: f64, swing: f64, phase: f64) -> Vec<f64> {
    (0..20).map(|i| (base + swing * ((i as f64 + phase) / 2.6).sin()).max(0.)).collect()
}

fn part(key: &str, count: u32, rss: f64, cpu: f64, phase: f64) -> Value {
    json!({ "key": key, "count": count, "rss_bytes": rss as u64, "cpu_pct": cpu, "cpu_series": wave(cpu, cpu * 0.4, phase) })
}

/// O retrato de amostra com a memória do PC em `pct`, lido pelo mesmo modelo do ícone e da página. O aviso segue os limiares
/// do servidor (`host_memory_full`): aviso a partir de 85 %, sério a partir de 93 %.
fn snapshot(pct: f64) -> Option<StatusSnapshot> {
    let now = Utc::now();
    let used = TOTAL * pct / 100.;
    let rest = used - HANGAR - AGENTS;
    let top = rest * 0.6;
    let attention = match pct {
        p if p >= 93. => json!([{ "severity": "bad", "code": "host_memory_full", "target": "host", "args": [format!("{pct:.0}"), "chrome", (top as u64).to_string()] }]),
        p if p >= 85. => json!([{ "severity": "warn", "code": "host_memory_full", "target": "host", "args": [format!("{pct:.0}"), "chrome", (top as u64).to_string()] }]),
        _ => json!([]),
    };
    serde_json::from_value(json!({
        "generated_at": now.to_rfc3339(),
        "server": { "version": "0.1.0.9400", "pid": 4242, "started_at": (now - Span::days(3) - Span::hours(4)).to_rfc3339(),
            "rss_bytes": (182. * MIB) as u64, "cpu_pct": 2.1 },
        "host": { "mem_total": TOTAL as u64, "mem_available": (TOTAL - used) as u64, "swap_total": 0, "swap_used": 0, "cpus": 16,
            "cpu_pct": 18. + (pct - 58.) * 0.3, "disk_home": { "used": 300u64 << 30, "total": 1000u64 << 30 }, "dir_hangar": {}, "dir_build_cache": {} },
        "pc": {
            "hangar": { "rss_bytes": HANGAR as u64, "cpu_pct": 1.6 },
            "agents": { "rss_bytes": AGENTS as u64, "cpu_pct": 7.4 },
            "rest": { "rss_bytes": rest as u64, "cpu_pct": 9. + (pct - 58.) * 0.3 },
            "hangar_parts": [part("server", 1, 182. * MIB, 2.1, 0.), part("app", 1, 410. * MIB, 6.5, 3.), part("cano", 4, 96. * MIB, 0.8, 6.),
                part("tmux", 1, 24. * MIB, 0.3, 9.), part("helpers", 6, 720. * MIB, 9.2, 12.)],
            "rest_top": [{ "name": "chrome", "rss_bytes": top as u64 }],
        },
        "attention": attention,
    })).ok()
}

/// Os arcos das três faixas, um depois do outro a partir do topo, nas cores do ícone.
fn arcs(bands: &[f32; 3]) -> Vec<(f32, f32, Hsla)> {
    let mut start = 0.;
    bands.iter().zip(parts::band_colors()).map(|(&share, color)| { let arc = (start, share, color); start += share; arc }).collect()
}

/// O ícone da barra no tamanho da animação: os mesmos anéis, brilho, marca e selo do `render_health_icon`, sem o clique.
fn health_icon(snapshot: Option<&StatusSnapshot>) -> Div {
    let icon = parts::icon(snapshot, false);
    let glow = match icon.glow { parts::Glow::Ok => theme::success(), parts::Glow::Warn => theme::warning(), parts::Glow::Bad => theme::danger() };
    let badge = match icon.badge { parts::Badge::Count(n) => Some(n.to_string()), parts::Badge::Down => Some("!".to_owned()), parts::Badge::None => None };
    let (memory, cpu) = (arcs(&icon.memory), arcs(&icon.cpu));
    let (stroke, outer, inner, inset) = (ICON * 0.074, ICON * 0.968, ICON * 0.726, ICON * 0.1);
    div().relative().size(px(ICON)).flex_shrink_0().flex().items_center().justify_center()
        .child(div().absolute().left(px(inset)).top(px(inset)).size(px(ICON - 2. * inset)).rounded_full().bg(glow.opacity(0.1))
            .shadow(vec![BoxShadow { color: glow.opacity(0.45), offset: point(px(0.), px(0.)), blur_radius: px(ICON * 0.27),
                spread_radius: px(0.), inset: false }]))
        .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
            chrome::paint_ring(bounds, outer, stroke, &memory, window);
            chrome::paint_ring(bounds, inner, stroke, &cpu, window);
        }).absolute().inset_0())
        .child(chrome::hangar_mark(ICON * 0.47, theme::text()))
        .children(badge.map(|text| div().absolute().top(px(-4.)).right(px(-6.)).min_w(px(20.)).h(px(20.)).px(px(5.)).rounded(px(10.))
            .bg(theme::danger()).border_2().border_color(theme::background()).flex().items_center().justify_center()
            .text_size(px(11.)).font_weight(FontWeight::BOLD).text_color(hsla(0., 0., 1., 1.)).child(text)))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com o problema sério aceso.
    let pct = if cx.reduce_motion() { STEPS[3].1 } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let snapshot = snapshot(pct);
    let blocks = snapshot.as_ref().map(parts::view_model).unwrap_or_default();
    let health = blocks.iter().find_map(|b| match b { parts::Block::Health(h) => Some(parts::health_card(h, cx, |button, _| button.tab_stop(false))), _ => None });
    let hangar = blocks.iter().find_map(|b| match b { parts::Block::HangarParts(p) => Some(parts::status_hangar_parts(p, false)), _ => None });
    // O alto da barra lateral em miniatura: o ícone no lugar da marca, como no app.
    let rail = div().flex().justify_center().py(px(12.)).rounded(px(12.))
        .bg(theme::chrome()).border_1().border_color(theme::border().alpha(0.08)).child(health_icon(snapshot.as_ref()));
    div().id("news-health-icon").relative().w(width).p(px(14.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .min_h(px(STAGE_HEIGHT)).flex().flex_col().gap(px(12.))
        .child(rail).children(health).children(hangar)
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_memory_climbs_to_the_serious_problem_and_starts_over() {
        assert_eq!(frame(0.5), 58.);
        assert_eq!(frame(2.5), 76.);
        assert_eq!(frame(3.5), 89.);
        assert_eq!(frame(6.9), 95.);
        assert!((until_next_step(4.5) - 2.5).abs() < 1e-4);
    }

    #[test]
    fn only_the_serious_step_lights_the_number() {
        let icon = |pct| parts::icon(snapshot(pct).as_ref(), false);
        assert_eq!((icon(58.).glow, icon(58.).badge), (parts::Glow::Ok, parts::Badge::None));
        assert_eq!((icon(89.).glow, icon(89.).badge), (parts::Glow::Warn, parts::Badge::None), "aviso leve não acende o número");
        assert_eq!((icon(95.).glow, icon(95.).badge), (parts::Glow::Bad, parts::Badge::Count(1)));
    }

    #[test]
    fn the_three_bands_fill_the_used_memory() {
        let sample = snapshot(95.).expect("amostra");
        let icon = parts::icon(Some(&sample), false);
        assert!((icon.memory.iter().sum::<f32>() - 0.95).abs() < 0.01, "{:?}", icon.memory);
        assert_eq!(sample.pc.map(|pc| pc.hangar_parts.len()), Some(5));
    }
}
