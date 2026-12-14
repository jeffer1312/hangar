//! Sparkline vetorial nativo no GPUI (área suave + linha arredondada + ponto luminoso na última amostra).
use crate::theme;
use gpui_kit::*;

/// Desenha uma série numérica positiva como sparkline com preenchimento translúcido e destaque na ponta.
pub(crate) fn sparkline(values: Vec<f64>, color: Hsla, min_height: f32) -> AnyElement {
    div()
        .w_full()
        .flex_1()
        .min_h(px(min_height))
        .child(
            canvas(|_, _, _| (), move |bounds, (), window, _| {
                paint_sparkline(bounds, &values, color, window);
            })
            .size_full(),
        )
        .into_any_element()
}

fn paint_sparkline(bounds: Bounds<Pixels>, values: &[f64], color: Hsla, window: &mut Window) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w <= 4. || h <= 4. || values.is_empty() { return; }

    let x0 = f32::from(bounds.origin.x);
    let y0 = f32::from(bounds.origin.y);
    let pad_y = 4.;
    let usable_h = (h - pad_y * 2.).max(2.);
    let max_val = values.iter().copied().fold(0.0_f64, f64::max).max(1.0);

    let count = values.len();
    let step_x = if count > 1 { (w - 6.).max(0.) / (count - 1) as f32 } else { 0. };
    let pts: Vec<(f32, f32)> = values
        .iter()
        .enumerate()
        .map(|(idx, &v)| {
            let norm = (v.max(0.) / max_val) as f32;
            let x = x0 + 2. + idx as f32 * step_x;
            let y = y0 + pad_y + usable_h * (1. - norm);
            (x, y)
        })
        .collect();

    if pts.len() >= 2 {
        // Preenchimento translúcido sob a curva.
        let mut area = PathBuilder::fill();
        area.move_to(point(px(pts[0].0), px(y0 + h)));
        for &(x, y) in &pts {
            area.line_to(point(px(x), px(y)));
        }
        area.line_to(point(px(pts[pts.len() - 1].0), px(y0 + h)));
        area.close();
        if let Ok(path) = area.build() {
            window.paint_path(path, color.opacity(0.14));
        }

        // Linha principal da série.
        let options = StrokeOptions { line_width: 1.7, line_cap: LineCap::Round, ..Default::default() };
        let mut line = PathBuilder::stroke(px(1.7)).with_style(PathStyle::Stroke(options));
        line.move_to(point(px(pts[0].0), px(pts[0].1)));
        for &(x, y) in &pts[1..] {
            line.line_to(point(px(x), px(y)));
        }
        if let Ok(path) = line.build() {
            window.paint_path(path, color);
        }
    }

    // Ponto luminoso na ponta mais recente.
    if let Some(&(lx, ly)) = pts.last() {
        let halo = Bounds {
            origin: point(px(lx - 4.5), px(ly - 4.5)),
            size: size(px(9.), px(9.)),
        };
        window.paint_quad(fill(halo, color.opacity(0.32)).corner_radii(px(4.5)));
        let dot = Bounds {
            origin: point(px(lx - 2.6), px(ly - 2.6)),
            size: size(px(5.2), px(5.2)),
        };
        window.paint_quad(fill(dot, theme::text()).corner_radii(px(2.6)));
    }
}
