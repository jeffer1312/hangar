//! O personagem no meio do quadro: a orbe do Hangar na cor da pessoa ou um desenho. Balança e respira numa view própria, pintada
//! pela raiz no lugar que o quadro deixa (`character_slot`), e na troca o de antes some enquanto o novo cresce com mola.
use super::super::super::chrome::{keyed_view, motion_allowed, pulse, pulse_phase};
use super::super::super::voice_ui::paint_rest_orb;
use super::super::*;
use std::cell::Cell;

/// Quanto o desenho sobe e desce, e quanto a orbe cresce e a luz em volta dela se abre.
const BOB: f32 = 4.;
const BREATHE: f32 = 0.018;
const HALO: (f32, f32) = (14., 5.);
const ORB_RADIUS: f32 = 125.;
/// O tamanho de onde o novo personagem cresce.
const SMALL: f32 = 0.82;

#[derive(Clone)]
enum Drawing { Orb { accent: u32, dark: bool }, Picture(Arc<RenderImage>) }

impl Drawing {
    /// Outro personagem; a cor nova da orbe não é troca.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Orb { .. }, Self::Orb { .. }) => true,
            (Self::Picture(a), Self::Picture(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// `grow`: o tamanho na troca. Parado (movimento reduzido), a onda fica no meio.
    fn paint(&self, area: Bounds<Pixels>, grow: f32, moving: bool, window: &mut Window) {
        let wave = |period: Duration| if moving { (pulse_phase(period) * std::f32::consts::TAU).sin() } else { 0. };
        match self {
            Self::Orb { accent, dark } => {
                let breath = wave(motion::CHARACTER_BREATHE);
                let room = f32::from(area.size.width.min(area.size.height)) / 2. - HALO.0 - HALO.1;
                let radius = room.min(ORB_RADIUS) * grow * (1. + BREATHE * breath);
                let halo = radius + HALO.0 + HALO.1 * breath;
                // Uma luz que some antes da borda, e não um disco com contorno.
                let core = halo * 0.5;
                let light = BoxShadow { color: Hsla::from(rgb(*accent)).opacity(0.2), offset: Point::default(), blur_radius: px(core), spread_radius: px(0.), inset: false };
                window.paint_drop_shadows(Bounds::centered_at(area.center(), size(px(core * 2.), px(core * 2.))), Corners::all(px(core)), &[light]);
                paint_rest_orb(area.center(), radius, *accent, *dark, window);
            }
            Self::Picture(image) => {
                let side = image.size(0);
                let bounds = stand(area, (side.width.0 as f32, side.height.0 as f32), grow, BOB * wave(motion::CHARACTER_BOB));
                if let Err(error) = window.paint_image(bounds, bounds, Corners::default(), image.clone(), 0, false) { eprintln!("[assistente] personagem: {error}"); }
            }
        }
    }
}

/// O desenho inteiro dentro da área, de pé na borda de baixo; `rise` o levanta.
fn stand(area: Bounds<Pixels>, (w, h): (f32, f32), grow: f32, rise: f32) -> Bounds<Pixels> {
    let (width, height) = (f32::from(area.size.width), f32::from(area.size.height) - 2. * BOB);
    let scale = (width / w.max(1.)).min(height / h.max(1.)).max(0.) * grow;
    let (w, h) = (w * scale, h * scale);
    Bounds::new(point(area.center().x - px(w / 2.), area.bottom() - px(BOB + h + rise)), size(px(w), px(h)))
}

struct CharacterView { now: Drawing, before: Option<Drawing>, changed: Instant, visible: Rc<Cell<bool>> }

impl Render for CharacterView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let moving = motion_allowed(cx);
        let swapping = moving && self.before.is_some();
        if !swapping || motion::CHARACTER_GROW.raw(self.changed) >= 1. { self.before = None; }
        // O balanço cabe na batida comum; a troca, com mola, pede todo quadro enquanto dura.
        if self.before.is_some() { motion::request_frame(window, cx); }
        let layer = |drawing: Drawing, alpha: f32, grow: f32, visible: Option<Rc<Cell<bool>>>| div().absolute().inset_0().opacity(alpha)
            .child(canvas(move |bounds, window, _| if let Some(visible) = visible { visible.set(window.content_mask().bounds.intersects(&bounds)) },
                move |bounds, _, window, _| drawing.paint(bounds, grow, moving, window)).size_full());
        let old = self.before.clone().map(|old| (old, 1. - motion::CHARACTER_OUT.ease(motion::CHARACTER_OUT.raw(self.changed)))).filter(|(_, alpha)| *alpha > 0.);
        let (alpha, grow) = if self.before.is_none() { (1., 1.) } else {
            (motion::CHARACTER_IN.ease(motion::CHARACTER_IN.raw(self.changed)), SMALL + (1. - SMALL) * motion::spring(motion::CHARACTER_GROW.raw(self.changed)))
        };
        div().relative().size_full().children(old.map(|(old, alpha)| layer(old, alpha, 1., None)))
            .child(layer(self.now.clone(), alpha, grow, Some(self.visible.clone())))
    }
}

/// Ocupa o espaço que recebe. `picture` nenhum é a orbe.
#[derive(IntoElement)]
pub(crate) struct CharacterFace { key: ElementId, drawing: Drawing }

impl CharacterFace {
    pub(crate) fn new(key: impl Into<ElementId>, picture: Option<Arc<RenderImage>>, accent: u32, dark: bool) -> Self {
        Self { key: key.into(), drawing: picture.map_or(Drawing::Orb { accent, dark }, Drawing::Picture) }
    }
}

impl RenderOnce for CharacterFace {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let drawing = self.drawing;
        let view = keyed_view(self.key, window, cx, |cx| {
            pulse(Duration::ZERO, |view: &CharacterView| view.visible.get(), cx);
            CharacterView { now: drawing.clone(), before: None, changed: Instant::now(), visible: Rc::new(Cell::new(true)) }
        });
        view.update(cx, |view, cx| {
            if view.now.same(&drawing) {
                let recolored = matches!((&view.now, &drawing), (Drawing::Orb { accent: a, dark: b }, Drawing::Orb { accent, dark }) if (a, b) != (accent, dark));
                if recolored { view.now = drawing; cx.notify(); }
                return;
            }
            (view.before, view.changed) = (Some(std::mem::replace(&mut view.now, drawing)), Instant::now());
            cx.notify();
        });
        view.cached(StyleRefinement::default().size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::{BOB, stand};
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn the_drawing_stands_whole_on_the_bottom_of_its_room() {
        let area = Bounds::new(point(px(470.), px(212.)), size(px(340.), px(430.)));
        for picture in [(860., 860.), (400., 900.), (1200., 300.)] {
            for rise in [-BOB, 0., BOB] {
                let at = stand(area, picture, 1., rise);
                assert!(at.left() >= area.left() - px(0.01) && at.right() <= area.right() + px(0.01), "{picture:?}");
                assert!(at.top() >= area.top() - px(0.01) && at.bottom() <= area.bottom() + px(0.01), "{picture:?} com {rise}");
                assert!((f32::from(at.size.width) / f32::from(at.size.height) - picture.0 / picture.1).abs() < 0.01, "sem esticar");
            }
        }
    }
}
