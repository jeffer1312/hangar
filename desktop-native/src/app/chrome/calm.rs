//! A marca do agente nas listas: só o logo, com um arco fino girando em volta de quem trabalha e um selo pequeno nos outros
//! estados. As medidas são as de uma marca de 20 px.
use super::*;

/// `back`: a cor da linha atrás dos selos. `check`: quanto do "certo" já se desenhou, de 0 a 1. `badge`: quem trabalha ganha
/// um ponto parado no canto em vez do arco girando.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Calm { back: Hsla, check: f32, badge: bool }

impl AvatarLook {
    pub fn calm(mut self, back: Hsla, check: f32, badge: bool) -> Self { self.calm = Some(Calm { back, check, badge }); self }

    pub fn is_calm(&self) -> bool { self.calm.is_some() }

    pub(super) fn spins(&self) -> bool { self.working() && !self.calm.is_some_and(|calm| calm.badge) }
}

pub(super) fn avatar(look: &AvatarLook, calm: Calm, side: f32, motion: Option<(f32, f32)>) -> Div {
    let glyph = look.glyph.as_ref();
    let logo = if side < 18. { side - 1. } else { side * 0.7 };
    let inner = agent_mark(glyph, logo);
    let (ready, waiting) = (look.state == AvatarState::Ready, look.state == AvatarState::Waiting);
    let (ring, spins, badge) = (look.ring, look.spins(), look.working() && calm.badge);
    let (limited, helped, orbit) = (look.limited && ready, look.helper.is_some(), look.orbits());
    let orbit_turn = motion.map_or(0., |_| pulse_phase(SUBAGENT_ORBIT));
    let corner = || div().absolute().right(px(-4.)).bottom(px(-3.)).size(px(11.));
    div().relative().size(px(side)).flex_shrink_0().flex().items_center().justify_center()
        .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
            let d = side + 4.;
            match (spins, motion, ring) {
                // Trabalhando com aviso (fila, falha), o arco gira por cima da cor do aviso.
                (true, Some((_, turn)), _) => paint_ring_on(bounds, d, 1.5, ring.unwrap_or(theme::text().opacity(0.08)), &[(turn / 360., 0.25, theme::accent())], window),
                (_, _, Some(color)) => paint_ring_on(bounds, d, 1.5, color, &[], window),
                // Movimento reduzido: o anel inteiro na cor do trabalho.
                (true, None, None) => paint_ring_on(bounds, d, 1.5, theme::accent(), &[], window),
                (false, _, None) => {}
            }
            if orbit { paint_ring_on(bounds, d, 1.5, transparent_black(), &orbit_dashes(orbit_turn), window); }
            // O selo de quem trabalha por ela toma o canto do ponto: o ponto vira o anel.
            if (waiting || badge) && helped && ring.is_none() { paint_ring_on(bounds, d, 1.5, if waiting { theme::waiting() } else { theme::accent() }, &[], window); }
            if limited || helped { return; }
            let disc = |center: Point<Pixels>, d: f32, color: Hsla, window: &mut Window|
                window.paint_quad(fill(Bounds::centered_at(center, size(px(d), px(d))), color).corner_radii(px(d / 2.)));
            let at = |dx: f32, dy: f32| point(bounds.origin.x + px(side + dx), bounds.origin.y + px(side + dy));
            if waiting || badge {
                disc(at(-1., -2.), 12., calm.back, window);
                disc(at(-1., -2.), 8., if waiting { theme::waiting() } else { theme::accent() }, window);
            } else if ready && ring.is_none() {
                disc(at(-1.5, -2.5), 11., calm.back, window);
                paint_drawn_check(at(-6., -7.), 9. / 24., [(4., 13.), (9., 18.), (20., 7.)], 1.4, calm.check, theme::success(), window);
            }
        }).absolute().inset_0())
        .child(inner)
        .when(limited, |el| el.child(corner().rounded_full().bg(theme::warning()).flex().items_center().justify_center().child(small_icon(IconName::Hourglass, 8., theme::surface()))))
        .children(look.helper.as_ref().filter(|_| !limited).map(|helper| helper_badge(corner(), helper, 11., calm.back,
            motion.map_or(0., |_| antenna_angle(pulse_phase(ANTENNA_SWING))))))
}
