//! O caminho de um pedido: o app, o Hangar e a sessão que ele abriu. O pacote só viaja com a sessão trabalhando, e volta uma
//! vez quando a resposta chega ao app.
use super::*;
use stage::{Badge, Clock, Curve, Dress, Spot, Stroke, TILE};

const HEIGHT: f32 = 150.;
/// Uma ida do app à sessão, com o respiro antes da próxima.
const LAP: f32 = 3.2;
/// Quando o pacote sai de cada ponta.
const HOPS: [f32; 2] = [0.1, 1.];

/// Onde ficam o app, o Hangar e a sessão, e os dois arcos entre eles.
fn places(width: f32) -> ([Spot; 3], [Curve; 2]) {
    let spots = [0.15, 0.5, 0.85].map(|at| (at * width, 84.));
    let reach = TILE / 2. + 3.;
    let arc = |from: Spot, to: Spot| {
        let bend = ((to.0 - from.0) / 2. - reach).clamp(4., 20.);
        [(from.0 + reach, from.1), (from.0 + reach + bend, from.1 - 34.), (to.0 - reach - bend, to.1 - 34.), (to.0 - reach, to.1)]
    };
    let curves = [arc(spots[0], spots[1]), arc(spots[1], spots[2])];
    (spots, curves)
}

/// Onde o pacote está `since` segundos depois de sair: o arco, e quanto dele. `back`: da sessão para o app.
fn parcel_at(since: f32, back: bool, curves: &[Curve; 2]) -> Option<(Spot, f32, f32)> {
    let clock = Clock { now: since, still: false };
    HOPS.into_iter().enumerate().find_map(|(hop, at)| {
        let mut curve = curves[if back { 1 - hop } else { hop }];
        if back { curve.reverse(); }
        stage::flight(clock, at, false, &curve)
    })
}

#[derive(IntoElement)]
pub(super) struct Route { pub kind: Kind, pub name: String, pub session: Option<OpenedSession>, pub width: f32 }

struct RouteView { kind: Kind, name: String, session: Option<OpenedSession>, width: f32, started: Instant, answered: Option<Instant> }

impl RouteView {
    fn is(&self, state: SessionState) -> bool { self.session.as_ref().is_some_and(|session| session.state == state) }
    fn delivered(&self) -> bool { self.is(SessionState::Done) && self.session.as_ref().is_some_and(|session| session.delivered) }
    fn answering(&self) -> bool { self.answered.is_some_and(|at| at.elapsed().as_secs_f32() < LAP) }
}

impl RenderOnce for Route {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { kind, name, session, width } = self;
        let first = session.clone();
        let key = ElementId::from(SharedString::from(format!("outside-apps-route-{}", kind.key())));
        let view = chrome::keyed_view(key, window, cx, |cx| {
            // Um quadro a mais depois da volta: é ele que põe o selo.
            chrome::pulse(Duration::ZERO, |view: &RouteView| view.is(SessionState::Working) || view.answered.is_some(), cx);
            RouteView { kind, name: name.clone(), session: first, width, started: Instant::now(), answered: None }
        });
        view.update(cx, |view, cx| {
            if view.name == name && view.session == session && view.width == width { return; }
            // Só a resposta que chegou com a tela aberta viaja, e da mesma sessão.
            let same = view.session.as_ref().zip(session.as_ref()).is_some_and(|(before, now)| before.session == now.session);
            let before = view.delivered();
            (view.name, view.session, view.width) = (name, session, width);
            if same && !before && view.delivered() { view.answered = Some(Instant::now()); }
            cx.notify();
        });
        view.cached(StyleRefinement::default().w(px(width)).h(px(HEIGHT)))
    }
}

impl Render for RouteView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let moving = chrome::motion_allowed(cx);
        if !moving || !self.answering() { self.answered = None; }
        let back = self.answered.is_some();
        let (spots, curves) = places(self.width);
        let strokes = curves.iter().map(|curve| if self.session.is_some() { Stroke { parts: stage::solid(curve, 1.), width: 2.6, color: theme::accent() } }
            else { Stroke { parts: stage::dotted(curve, 0.), width: 1.8, color: theme::accent_text().opacity(0.5) } }).collect();
        let parcel = if back { self.answered.and_then(|at| parcel_at(at.elapsed().as_secs_f32(), true, &curves)) }
            else if moving && self.is(SessionState::Working) { parcel_at(self.started.elapsed().as_secs_f32() % LAP, false, &curves) } else { None };
        let node = |index: usize, lit: f32, mark: AnyElement, label: String, badge: Option<Badge>| stage::dress(stage::plate(spots[index], TILE, 1., lit, 0., mark), TILE,
            Dress { label: Some((label, (self.width * 0.35 - 12.).min(150.), 1.)), side: None, badge: badge.map(|badge| (badge, 1.)) });
        let session = match self.session.as_ref().map(|session| session.state) {
            Some(SessionState::Done) => Some(Badge::Done),
            Some(SessionState::Asking) => Some(Badge::Trouble),
            _ => None,
        };
        // O desenho repete a frase da sessão, que a pessoa já ouve no cartão.
        div().relative().w(px(self.width)).h(px(HEIGHT)).child(stage::drawing(Vec::new(), strokes))
            .child(node(0, 0., logo(self.kind, TILE - 2., 15., theme::body_text()), self.name.clone(), (self.delivered() && !back).then_some(Badge::Done)))
            .child(node(1, 1., chrome::hangar_mark(27., theme::on_accent()).into_any_element(), tr("brand"), None))
            .child(node(2, 0., chrome::small_icon(IconName::Terminal, 24., theme::body_text()).into_any_element(), tr_shared("outside_apps_session", &[]), session))
            .children(parcel.map(|(at, shown, scale)| stage::parcel(at, scale, shown, if back { IconName::Check } else { IconName::MessageCircle })))
    }
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{HOPS, LAP, parcel_at, places};

    #[test]
    fn the_three_fit_and_the_arcs_never_cross_over() {
        for width in [320., 506., 900.] {
            let (spots, curves) = places(width);
            assert!(spots[0].0 > 27. && spots[2].0 < width - 27.);
            for curve in curves { assert!(curve.windows(2).all(|pair| pair[0].0 <= pair[1].0), "{curve:?}"); }
        }
    }

    #[test]
    fn the_parcel_passes_by_the_hangar_and_rests_before_the_next_one() {
        let (spots, curves) = places(506.);
        let at = |since: f32, back: bool| parcel_at(since, back, &curves).map(|(spot, ..)| spot.0);
        assert!(at(HOPS[0] + 0.4, false).is_some_and(|x| x < spots[1].0) && at(HOPS[1] + 0.4, false).is_some_and(|x| x > spots[1].0));
        assert!(at(HOPS[0] + 0.4, true).is_some_and(|x| x > spots[1].0) && at(HOPS[1] + 0.4, true).is_some_and(|x| x < spots[1].0));
        assert!(at(2.2, false).is_none() && at(LAP - 0.1, false).is_none());
    }
}
