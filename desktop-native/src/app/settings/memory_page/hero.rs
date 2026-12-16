//! O topo da página: a marca viva da memória, o estado numa linha, a frase de propósito e as três ações.
use super::*;
use super::super::page_kit::{Look, head_mark, head_meta, live_status, page_head, press, toggle};
use chrono::{DateTime, Local, Timelike};
use gpui_kit::component::shimmer::ShimmerText;
use std::cell::Cell;

impl Hangar {
    pub(super) fn render_memory_hero(&mut self, panel: Option<&Entity<Panel>>, dream: Option<&Entity<DreamPage>>, on: Option<bool>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let failed = panel.is_none_or(|p| p.read(cx).failure().is_some());
        let (dreaming, schedule, can_dream, organizing) = dream.map(|d| {
            let d = d.read(cx);
            (d.dreaming(), d.schedule(), d.ready() && d.has_projects(), d.organizing())
        }).unwrap_or((false, None, false, None));
        let lit = on == Some(true);
        let mark = head_mark("memory-page-ring", lit, MemoryMark { on: lit, running: lit && dreaming }, cx);
        let state = match on {
            Some(true) => tr_shared("memory_beta_on", &[]),
            Some(false) => tr_shared("memory_beta_off", &[]),
            None if failed => tr("memory_page_unknown"),
            None => tr("loading"),
        };
        let mut parts = vec![live_status(lit, state).into_any_element()];
        match on {
            Some(true) => {
                let machines = self.memory_machine_count();
                parts.push(div().child(if machines == 1 { tr("memory_page_machines_one") } else { tr("memory_page_machines").replace("{n}", &machines.to_string()) }).into_any_element());
                let next = if dreaming {
                    let text = match organizing {
                        Some((project, Some(n))) => tr("memory_page_dreaming_sessions").replace("{projeto}", &project).replace("{n}", &n.to_string()),
                        Some((project, None)) => tr("memory_page_dreaming_project").replace("{projeto}", &project),
                        None => tr("memory_page_dreaming"),
                    };
                    Some(ShimmerText::new(text).id("memory-page-dreaming").duration(Duration::from_millis(1400)).highlight_color(theme::text()).into_any_element())
                } else {
                    match schedule {
                        Some((true, hour)) => next_dream(&hour, Local::now()).map(|text| div().child(text).into_any_element()),
                        Some((false, _)) => Some(div().child(tr("memory_page_no_auto_dream")).into_any_element()),
                        None => None,
                    }
                };
                parts.extend(next);
            }
            Some(false) => {
                let total = self.settings_ui.memory_page.stats.ok().map(|s| s.notes.total);
                parts.push(div().child(match total {
                    Some(n) => tr("memory_page_kept").replace("{n}", &n.to_string()),
                    None => tr("memory_page_kept_unknown"),
                }).into_any_element());
                parts.push(div().child(tr("memory_page_off_agents")).into_any_element());
            }
            None => {}
        }
        let tagline = div().mt(px(6.)).text_size(px(13.)).text_color(theme::body_text()).whitespace_normal().child(tr("memory_page_tagline"));
        let how = press("memory-page-how-open", Look::Ghost).child(tr("memory_page_how"))
            .on_click(cx.listener(|this, _, _, cx| this.show_memory_how(cx)));
        let blocked = !lit || !can_dream;
        let dream_entity = dream.cloned();
        let run = press("memory-page-dream", Look::Ghost).disabled(dreaming || blocked)
            .when(blocked && !dreaming, |el| el.opacity(0.45))
            .when(dreaming, |el| el.text_color(theme::body_text())
                .child(chrome::Spinner::new("memory-page-dream-spin", IconName::LoaderCircle, px(12.), theme::text())))
            .child(tr(if dreaming { "memory_page_dreaming_button" } else { "memory_page_dream_now" }))
            .on_click(cx.listener(move |_, _, window, cx| if let Some(dream) = &dream_entity {
                dream.update(cx, |dream, cx| dream.run_all(window, cx));
            }));
        let busy = panel.is_none_or(|p| p.read(cx).busy()) || on.is_none() || self.settings_ui.memory_page.switching.is_some();
        let weak = cx.entity().downgrade();
        let panel = panel.cloned();
        let master = toggle("memory-page-master".into(), lit, busy, tr("memory_page_master"), window, cx, move |next, window, cx| {
            let Some(panel) = panel.clone() else { return };
            let _ = weak.update(cx, |this, cx| this.switch_memory(next, &panel, window, cx));
        });
        let master = popup::anchor(div().child(master), crate::tour::anchors::PRIVATE_MEMORY);
        page_head(mark, tr_shared("dream_title", &[]), vec![head_meta(parts).into_any_element(), tagline.into_any_element()],
            vec![how.into_any_element(), run.into_any_element(), master.into_any_element()])
    }
}

/// "próximo sonho hoje às 03:00" ou, passado o horário, "amanhã"; "à 01:00", no singular, para uma hora. Hora inválida:
/// nada.
fn next_dream(hour: &str, now: DateTime<Local>) -> Option<String> {
    let (h, m) = hour.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    if h > 23 || m > 59 || hour.len() != 5 { return None; }
    let today = h * 60 + m > now.hour() * 60 + now.minute();
    let key = match (today, h == 1) {
        (true, true) => "memory_page_next_dream_today_one",
        (true, false) => "memory_page_next_dream_today",
        (false, true) => "memory_page_next_dream_tomorrow_one",
        (false, false) => "memory_page_next_dream_tomorrow",
    };
    Some(tr_shared(key, &[("time", hour)]))
}

/// A marca da memória: os pontos ligados por traços, no desenho de 24 px. Os pontos respiram um depois do outro e os
/// traços correm; sonhando, os dois andam mais rápido; desligada, tudo para e apaga.
#[derive(IntoElement)]
struct MemoryMark { on: bool, running: bool }

/// O contorno e as diagonais, em coordenadas do desenho de 24.
const RIM: [(f32, f32); 6] = [(6., 8.), (12., 5.), (18., 9.), (16., 17.), (8., 18.), (6., 8.)];
const SPOKES: [[(f32, f32); 3]; 2] = [[(12., 5.), (11., 12.), (16., 17.)], [(6., 8.), (11., 12.), (8., 18.)]];
/// Os pontos que respiram, na ordem do atraso: centro, raio e se vão no destaque.
const NODES: [((f32, f32), f32, bool); 4] = [((12., 5.), 2., true), ((18., 9.), 1.8, false), ((16., 17.), 1.8, true), ((6., 8.), 1.8, false)];
/// Os parados: centro, raio, destaque e opacidade.
const STILL: [((f32, f32), f32, bool, f32); 2] = [((11., 12.), 2.2, true, 1.), ((8., 18.), 1.5, false, 0.7)];
/// O tracejado dos traços: 3 de traço, 3 de vão.
const DASH: f32 = 3.;

struct MarkView { look: (bool, bool), visible: Rc<Cell<bool>> }

impl Render for MarkView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (on, running) = self.look;
        let moving = on && !cx.reduce_motion();
        let (breathe, flow) = if running { (motion::MEMORY_NODE_BREATHE_RUNNING, motion::MEMORY_LINK_FLOW_RUNNING) }
            else { (motion::MEMORY_NODE_BREATHE, motion::MEMORY_LINK_FLOW) };
        let lag = motion::MEMORY_NODE_LAG.as_secs_f32() / breathe.as_secs_f32();
        let phases = moving.then(|| (chrome::pulse_phase(breathe), chrome::pulse_phase(flow)));
        let visible = self.visible.clone();
        div().relative().size(px(34.)).flex_shrink_0()
            .child(canvas(move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)),
                move |bounds, _, window, _| paint_mark(bounds, on, phases, lag, window)).absolute().inset_0())
    }
}

impl RenderOnce for MemoryMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = (self.on, self.running);
        let view = chrome::keyed_view("memory-page-mark".into(), window, cx, |cx| {
            chrome::pulse(Duration::ZERO, |v: &MarkView| v.look.0 && v.visible.get(), cx);
            MarkView { look, visible: Rc::new(Cell::new(true)) }
        });
        view.update(cx, |view, cx| if view.look != look { view.look = look; cx.notify(); });
        view.cached(StyleRefinement::default().size(px(34.)))
    }
}

/// Os trechos de traço de uma linha quebrada com o tracejado deslocado `shift` (em unidades do desenho).
fn dashes(points: &[(f32, f32)], shift: f32) -> Vec<Vec<(f32, f32)>> {
    let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut walked = 0.;
    let mut open = false;
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        let length = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
        let at = |s: f32| (x0 + (x1 - x0) * s / length, y0 + (y1 - y0) * s / length);
        let mut s = 0.;
        // Com piso no passo: o resto em ponto flutuante perto do fim do vão daria passo zero e o laço não sairia.
        while length - s > 1e-4 {
            let phase = (walked + s - shift).rem_euclid(2. * DASH);
            let on = phase < DASH;
            let step = (if on { DASH - phase } else { 2. * DASH - phase }).max(1e-3).min(length - s);
            if on {
                if !open { out.push(vec![at(s)]); open = true; }
                if let Some(dash) = out.last_mut() { dash.push(at(s + step)); }
            } else { open = false; }
            s += step;
        }
        walked += length;
    }
    out
}

fn paint_mark(bounds: Bounds<Pixels>, on: bool, phases: Option<(f32, f32)>, lag: f32, window: &mut Window) {
    let unit = f32::from(bounds.size.width) / 24.;
    let at = |(x, y): (f32, f32)| point(bounds.origin.x + px(x * unit), bounds.origin.y + px(y * unit));
    let (accent, bright, ink) = (theme::accent(), theme::accent_text(), theme::text());
    // Desligada, os pontos e os traços param e apagam por cima do esmaecido da marca inteira.
    let fade = if on { 1. } else { 0.35 };
    let shift = phases.map_or(0., |(_, flow)| 12. * flow);
    for (lines, width, alpha) in [(vec![RIM.to_vec()], 1.3, 1.), (SPOKES.iter().map(|s| s.to_vec()).collect::<Vec<_>>(), 1.1, 0.6)] {
        let options = StrokeOptions { line_width: width * unit, line_cap: LineCap::Round, ..Default::default() };
        let mut path = PathBuilder::stroke(px(width * unit)).with_style(PathStyle::Stroke(options));
        for line in &lines {
            for dash in dashes(line, shift) {
                for (n, p) in dash.into_iter().enumerate() { if n == 0 { path.move_to(at(p)) } else { path.line_to(at(p)) } }
            }
        }
        if let Ok(path) = path.build() { window.paint_path(path, accent.opacity(alpha * fade)); }
    }
    let dot = |window: &mut Window, center: (f32, f32), radius: f32, color: Hsla| {
        let d = 2. * radius * unit;
        window.paint_quad(fill(Bounds::centered_at(at(center), size(px(d), px(d))), color).corner_radii(px(d / 2.)));
    };
    for (n, (center, radius, lit)) in NODES.into_iter().enumerate() {
        let (scale, alpha) = match phases {
            Some((breathe, _)) => {
                let wave = motion::pulse_wave((breathe - n as f32 * lag).rem_euclid(1.));
                (0.85 + 0.25 * wave, 0.55 + 0.45 * wave)
            }
            None => (1., fade),
        };
        dot(window, center, radius * scale, (if lit { bright } else { ink }).opacity(alpha));
    }
    for (center, radius, lit, alpha) in STILL {
        dot(window, center, radius, (if lit { bright } else { ink }).opacity(alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::{DASH, RIM, dashes, next_dream};
    use chrono::{Local, TimeZone};

    #[test]
    fn the_next_dream_says_today_or_tomorrow_and_the_singular_hour() {
        crate::i18n::english_in_this_thread(false);
        let now = Local.with_ymd_and_hms(2026, 12, 16, 0, 30, 0).unwrap();
        assert_eq!(next_dream("01:00", now).as_deref(), Some("próximo sonho hoje à 01:00"));
        assert_eq!(next_dream("00:10", now).as_deref(), Some("próximo sonho amanhã às 00:10"));
        assert_eq!(next_dream("03:00", now).as_deref(), Some("próximo sonho hoje às 03:00"));
        assert_eq!(next_dream("3:00", now), None);
        assert_eq!(next_dream("25:00", now), None);
    }

    #[test]
    fn dashes_alternate_and_move_with_the_shift() {
        let line = [(0., 0.), (12., 0.)];
        let spans = |shift: f32| dashes(&line, shift).iter().map(|d| (d[0].0, d.last().unwrap().0)).collect::<Vec<(f32, f32)>>();
        assert_eq!(spans(0.), vec![(0., DASH), (6., 9.)]);
        // O tracejado anda para a frente na linha.
        assert_eq!(spans(1.5), vec![(1.5, 4.5), (7.5, 10.5)]);
        // Cortado nas pontas, o traço sai pela metade.
        assert_eq!(spans(4.5), vec![(0., 1.5), (4.5, 7.5), (10.5, 12.)]);
    }

    #[test]
    fn the_still_mark_ends_on_sides_of_irrational_length() {
        // Parada (desligada ou sem movimento) o deslocamento é 0: o resto de ponto flutuante no fim do lado não pode
        // prender o desenho.
        assert!(!dashes(&RIM, 0.).is_empty());
    }
}
