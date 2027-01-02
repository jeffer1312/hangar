//! O palco da ligação: a marca em cima, os apps na fila, o escolhido no meio e o que ele passa a alcançar embaixo. As
//! alturas, os tempos e os traços são os do palco da máquina principal.
use super::*;
use stage::{Badge, Clock, Curve, Dress, Mood, Ring, Spot, Stroke, Turn, mix};

/// O que um app conectado alcança, na ordem em que as chaves partem: ícone, nome e o que faz.
pub(super) const CAPS: [(IconName, &str, &str); 4] = [
    (IconName::Terminal, "outside_apps_can_sessions", "outside_apps_can_sessions_hint"),
    (IconName::Bookmark, "outside_apps_can_memory", "outside_apps_can_memory_hint"),
    (IconName::Calendar, "outside_apps_can_agenda", "outside_apps_can_agenda_hint"),
    (IconName::Plug, "outside_apps_can_integrations", "outside_apps_can_integrations_hint"),
];
const CAP: f32 = 48.;
/// O escolhido espera mais abaixo e sobe quando o que ele alcança entra embaixo dele.
const WAIT_DROP: f32 = 34.;
/// Quanto a chave leva até pousar.
const LANDING: f32 = 0.72;
/// "Achou o seu Hangar" fica à vista antes de o pedido tomar a tela.
const FOUND_FOR: f32 = 1.2;
/// As quatro chaves pousam antes de a tela dizer que conectou.
const LINK_FOR: f32 = 2.3;

/// Quando a chave de cada permissão parte, e quando ela pousa.
fn leaves(granted: f32, index: usize) -> f32 { granted + 0.5 + 0.25 * index as f32 }
pub(super) fn lands(granted: f32, index: usize) -> f32 { leaves(granted, index) + LANDING }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step { Choose, Steps, Allow, Linking, Done, Declined, Expired }

/// O que a tela já mostrou da ligação. O servidor diz onde ela está; aqui só se escolhe quando mostrar, sempre depois.
#[derive(Clone, Debug)]
pub(super) struct Flow {
    pub step: Step,
    /// De onde a tela está saindo, e quando a troca começou.
    pub before: Option<Step>,
    pub step_at: f32,
    /// A escolha de cada app, na ordem do catálogo.
    pub picks: Vec<Turn>,
    /// O escolhido foi para o meio.
    pub joined: Turn,
    pub copied: Option<f32>,
    pub found: Option<f32>,
    pub asked: Turn,
    pub granted: Option<f32>,
    pub done: Option<f32>,
}

impl Flow {
    pub(super) fn new(count: usize) -> Self {
        Self { step: Step::Choose, before: None, step_at: 0.95, picks: vec![Turn::default(); count], joined: Turn::default(), copied: None, found: None,
            asked: Turn::default(), granted: None, done: None }
    }

    pub(super) fn picked(&self) -> Option<usize> { self.picks.iter().position(|pick| pick.on) }

    /// Tocar no escolhido solta a escolha.
    pub(super) fn pick(&mut self, index: usize, now: f32) {
        let on = !self.picks[index].on;
        for (at, pick) in self.picks.iter_mut().enumerate() { pick.set(on && at == index, now); }
    }

    fn go(&mut self, step: Step, now: f32) {
        if self.step != step { (self.before, self.step, self.step_at) = (Some(self.step), step, now); }
    }

    /// A ligação começa do zero, também na nova tentativa.
    pub(super) fn start(&mut self, now: f32) {
        self.joined.set(true, now);
        self.forget(now);
        self.go(Step::Steps, now + 0.1);
    }

    /// O servidor não abriu a espera: volta à escolha, com o app ainda marcado.
    pub(super) fn give_up(&mut self, now: f32) {
        self.joined.set(false, now);
        self.forget(now);
        self.go(Step::Choose, now);
    }

    fn forget(&mut self, now: f32) {
        self.asked.set(false, now);
        (self.copied, self.found, self.granted, self.done) = (None, None, None, None);
    }

    /// Leva a tela aonde o servidor diz que a ligação está. `true`: algo mudou de lugar.
    pub(super) fn feed(&mut self, phase: Phase, heard: bool, clock: Clock) -> bool {
        // Conectado, a tela fica: a espera do servidor já fechou e diria que o tempo acabou.
        if matches!(self.step, Step::Choose | Step::Done) { return false; }
        let (now, pace) = (clock.now, if clock.still { 0. } else { 1. });
        let before = (self.step, self.found.is_some());
        if heard || matches!(phase, Phase::Allow | Phase::Linking | Phase::Done) {
            self.copied.get_or_insert(now);
            self.found.get_or_insert(now);
        }
        match phase {
            Phase::Steps => {
                self.asked.set(false, now);
                self.granted = None;
                self.go(Step::Steps, now);
            }
            Phase::Allow => if self.found.is_some_and(|at| now >= at + FOUND_FOR * pace) {
                self.asked.set(true, now);
                self.granted = None;
                self.go(Step::Allow, now);
            },
            Phase::Linking | Phase::Done => {
                self.asked.set(true, now);
                let granted = *self.granted.get_or_insert(now);
                if phase == Phase::Done && now >= granted + LINK_FOR * pace {
                    self.done = Some(now);
                    self.go(Step::Done, now);
                } else { self.go(Step::Linking, now); }
            }
            Phase::Declined | Phase::Expired => {
                self.forget(now);
                self.go(if phase == Phase::Declined { Step::Declined } else { Step::Expired }, now);
            }
        }
        (self.step, self.found.is_some()) != before
    }

    /// Como o app está, ao lado dele no palco.
    pub(super) fn status(&self) -> &'static str {
        match self.step {
            Step::Allow => "outside_apps_state_asking",
            Step::Linking => "outside_apps_linking_title",
            Step::Done => "outside_apps_connected",
            Step::Steps if self.found.is_some() => "outside_apps_step_found",
            Step::Steps if self.copied.is_some() => "outside_apps_step_waiting",
            _ => "outside_apps_state_missing",
        }
    }

    fn mood(&self) -> Mood {
        match *self {
            Flow { done: Some(at), .. } => Mood::Lit(at),
            Flow { granted: Some(_), .. } => Mood::Busy,
            Flow { found: Some(at), .. } => Mood::Lit(at),
            Flow { copied: Some(_), .. } => Mood::Busy,
            _ => Mood::Calm,
        }
    }
}

pub(super) struct Scene<'a> {
    pub width: f32,
    /// As alturas encolhem juntas na janela baixa.
    pub squeeze: f32,
    pub clock: Clock,
    /// O tempo do que se mexe sozinho: para sem parar o resto.
    pub ambient: f32,
    pub flow: &'a Flow,
    /// Quais apps do catálogo já estão conectados.
    pub connected: &'a [bool],
    /// O nome do escolhido e como ele está, ao lado dele.
    pub name: &'a str,
    pub status: &'a str,
}

pub(super) fn draw(scene: &Scene) -> Div {
    let Scene { width, squeeze, clock, ambient, flow, connected, name, status } = *scene;
    let apps = rules::catalog();
    let picked = flow.picked();
    let (moved, risen) = (flow.joined.value(clock, 250, GLIDE), flow.asked.value(clock, 100, GLIDE.lasting(600)));
    let drift = ambient * 14.;
    let ink = theme::accent_text();
    let row = stage::spread(apps.len());
    let space = stage::room(width, apps.len());
    let tile = stage::TILE.min((space - 14.).max(22.)) * squeeze.max(0.85);
    let middle = (width / 2., mix(stage::MAIN_Y + WAIT_DROP, stage::MAIN_Y, risen) * squeeze);

    let flash = 1. + 0.09 * flow.done.map_or(0., |at| clock.bump(at, 0.6)) + 0.06 * flow.found.map_or(0., |at| clock.bump(at, 0.5));
    let mut strokes = stage::mark_strokes(width, squeeze, clock, ambient, flash, flow.mood());
    let linked = clock.since(flow.found, GLIDE.lasting(600));
    let spots: Vec<Spot> = row.iter().enumerate().map(|(i, at)| {
        let from = (at * width, stage::CHOOSE_Y * squeeze);
        if picked == Some(i) { (mix(from.0, middle.0, moved), mix(from.1, middle.1, moved)) } else { from }
    }).collect();
    // Os outros saem quando o escolhido vai para o meio.
    let gone = |i: usize| if picked == Some(i) { 0. } else { flow.joined.value(clock, 100, SHOW.lasting(300)) };
    for (i, spot) in spots.iter().enumerate() {
        let curve = stage::hang((width / 2., stage::MOUTH_Y * squeeze), (spot.0, spot.1 - tile / 2. - 3.));
        let drawn = if picked == Some(i) { linked } else { 0. };
        let faint = 0.5 * clock.run(1.4 + i as f32 * 0.08, SHOW.lasting(500)) * (1. - gone(i)) * (1. - drawn);
        if faint > 0.01 { strokes.push(Stroke { parts: stage::dotted(&curve, drift), width: 1.6, color: ink.opacity(faint) }); }
        if drawn > 0. { strokes.push(Stroke { parts: stage::solid(&curve, drawn), width: 2.4, color: theme::accent() }); }
    }

    let cap = CAP * squeeze.max(0.85);
    let below: Vec<Curve> = stage::spread(CAPS.len()).into_iter()
        .map(|at| stage::hang((middle.0, middle.1 + tile / 2. + 1.), (at * width, stage::OTHERS_Y * squeeze - cap / 2. - 1.))).collect();
    let wired = flow.asked.value(clock, 600, SHOW);
    for (i, curve) in below.iter().enumerate() {
        let drawn = clock.since(flow.granted.map(|at| leaves(at, i)), GLIDE.lasting(700));
        let faint = 0.5 * wired * (1. - drawn);
        if faint > 0.01 { strokes.push(Stroke { parts: stage::dotted(curve, drift), width: 1.8, color: ink.opacity(faint) }); }
        if drawn > 0. { strokes.push(Stroke { parts: stage::solid(curve, drawn), width: 2.6, color: theme::accent() }); }
    }

    let beats: Vec<f32> = flow.copied.iter().flat_map(|at| [at + 0.3, at + 1.3]).chain(flow.granted.map(|at| at + 0.3)).collect();
    let mut rings = Vec::new();
    for beat in beats.iter().filter(|_| !clock.still && picked.is_some()) {
        for wave in 0..3 {
            let u = (clock.now - beat - wave as f32 * 0.13) / 1.1;
            if (0. ..1.).contains(&u) {
                rings.push(Ring { center: middle, radius: 30. + motion::ease_out(u) * 120. * squeeze, color: theme::accent().opacity((1. - u) * 0.5), width: 1.4 });
            }
        }
    }

    let chosen = flow.picks.iter().map(|pick| pick.value(clock, 80, SHOW)).collect::<Vec<_>>();
    let nodes = apps.iter().enumerate().map(|(i, app)| {
        let (here, pick) = (picked == Some(i), flow.picks[i]);
        let shown = clock.run(0.95 + i as f32 * 0.08, RISE.lasting(500));
        let float = if clock.still { 0. } else { (ambient * 1.8 + i as f32 * 1.4).sin() * 2.2 * clock.run(1.5, SHOW) * if here { 1. - moved } else { 1. } };
        let dim = chosen.iter().enumerate().filter(|(at, _)| *at != i).map(|(_, value)| *value).fold(0., f32::max);
        let mut scale = mix(0.9, 1., shown) * (1. + 0.1 * pick.spring(clock, 0.08, 0.7));
        if here {
            scale *= 1. - 0.035 * beats.iter().map(|at| clock.bump(*at, 0.26)).fold(0., f32::max);
            if flow.asked.on { scale *= 1. + 0.08 * clock.bump(flow.asked.at, 0.4); }
        }
        let side = tile * scale;
        let at = (spots[i].0, spots[i].1 + (1. - shown) * 12. + gone(i) * 14. + float);
        let beside = if here { flow.joined.value(clock, 800, SHOW.lasting(300)) } else { 0. };
        let under = if here { 1. - flow.joined.value(clock, 0, SHOW.lasting(200)) } else { 1. };
        let badge = match flow.done.filter(|_| here) {
            Some(done) => Some((Badge::Done, clock.spring(done + 0.05, 0.45))),
            None if connected.get(i).copied().unwrap_or_default() => Some((Badge::Done, under)),
            None => None,
        };
        let face = logo(app.kind, side - 2., 15. * side / stage::TILE, if chosen[i] > 0.5 { theme::on_accent() } else { theme::body_text() });
        stage::dress(stage::plate(at, side, shown * mix(1., 0.6, dim * (1. - chosen[i])) * (1. - gone(i)), chosen[i], 0., face), side, Dress {
            label: Some((app.name(), space - 6., under)),
            side: here.then(|| (name.to_owned(), status.to_owned(), width / 2. - 58., beside)),
            badge,
        })
    }).collect::<Vec<_>>();
    let caps = CAPS.into_iter().enumerate().filter_map(|(i, (icon, title, _))| {
        let shown = flow.asked.value(clock, 350 + 70 * i as u64, RISE.lasting(500));
        if shown <= 0.01 { return None; }
        let landed = flow.granted.map(|at| lands(at, i));
        let bump = |secs: f32| landed.map_or(0., |at| clock.bump(at, secs));
        let side = cap * mix(0.9, 1., shown) * (1. + 0.1 * bump(0.34));
        let end = below[i][3];
        let at = (end.0, end.1 + 1. + cap / 2. + (1. - shown) * 12.);
        let mark = chrome::small_icon(icon, 22. * side / CAP, theme::body_text());
        Some(stage::dress(stage::plate(at, side, shown, 0.55 * bump(0.6), 0., mark), side, Dress {
            label: Some((tr_shared(title, &[]), stage::room(width, CAPS.len()) - 6., 1.)),
            side: None,
            badge: landed.map(|at| (Badge::Done, if clock.still || clock.now >= at { clock.spring(at, 0.45) } else { 0. })),
        }))
    }).collect::<Vec<_>>();
    let keys = below.iter().enumerate().filter_map(|(i, curve)| {
        let (at, shown, scale) = stage::flight(clock, leaves(flow.granted?, i), false, curve)?;
        Some(stage::parcel(at, scale, shown, IconName::Key))
    }).collect::<Vec<_>>();
    div().relative().flex_shrink_0().w(px(width)).h(px(stage::HEIGHT * squeeze)).child(stage::drawing(rings, strokes)).children(nodes).children(caps).children(keys)
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{Clock, FOUND_FOR, Flow, LINK_FOR, Phase, Step, lands};

    fn at(now: f32) -> Clock { Clock { now, still: false } }

    fn started() -> Flow {
        let mut flow = Flow::new(5);
        flow.pick(0, 1.);
        flow.start(2.);
        flow
    }

    #[test]
    fn touching_the_picked_app_lets_it_go_and_another_takes_its_place() {
        let mut flow = Flow::new(5);
        flow.pick(1, 1.);
        flow.pick(3, 2.);
        assert_eq!(flow.picked(), Some(3));
        flow.pick(3, 3.);
        assert_eq!(flow.picked(), None);
    }

    #[test]
    fn found_stays_on_the_screen_before_the_request_takes_it() {
        let mut flow = started();
        assert!(!flow.feed(Phase::Steps, false, at(3.)));
        flow.copied = Some(3.5);
        assert!(flow.feed(Phase::Steps, true, at(4.)), "o app achou o Hangar");
        flow.feed(Phase::Allow, true, at(4.1));
        assert_eq!(flow.step, Step::Steps);
        assert!(flow.feed(Phase::Allow, true, at(4. + FOUND_FOR)));
        assert_eq!((flow.step, flow.asked.on, flow.copied), (Step::Allow, true, Some(3.5)));
    }

    #[test]
    fn connected_waits_for_the_last_key_and_then_stays() {
        let mut flow = started();
        flow.feed(Phase::Allow, true, at(3.));
        flow.feed(Phase::Done, false, at(5.));
        assert_eq!(flow.step, Step::Linking, "o servidor já terminou, as chaves ainda não");
        assert!(lands(5., 3) < 5. + LINK_FOR);
        flow.feed(Phase::Done, false, at(5. + LINK_FOR));
        assert_eq!(flow.step, Step::Done);
        assert!(!flow.feed(Phase::Expired, false, at(900.)));
        assert_eq!(flow.step, Step::Done, "a espera que fecha depois não desfaz o conectado");
    }

    #[test]
    fn a_new_attempt_starts_clean() {
        let mut flow = started();
        flow.feed(Phase::Allow, true, at(3.));
        flow.feed(Phase::Allow, true, at(6.));
        flow.feed(Phase::Declined, false, at(7.));
        assert_eq!((flow.step, flow.asked.on, flow.found), (Step::Declined, false, None));
        flow.start(8.);
        assert_eq!((flow.step, flow.picked(), flow.copied), (Step::Steps, Some(0), None));
        flow.give_up(9.);
        assert_eq!((flow.step, flow.picked(), flow.joined.on), (Step::Choose, Some(0), false));
        assert!(!flow.feed(Phase::Expired, false, at(10.)), "na escolha, a leitura não mexe na tela");
    }

    #[test]
    fn a_request_that_expires_goes_back_to_the_steps() {
        let mut flow = started();
        flow.feed(Phase::Allow, true, at(3.));
        flow.feed(Phase::Allow, true, at(5.));
        assert!(flow.feed(Phase::Steps, false, at(6.)));
        assert_eq!((flow.step, flow.asked.on), (Step::Steps, false));
    }

    #[test]
    fn without_motion_nothing_waits() {
        let still = |now| Clock { now, still: true };
        let mut flow = started();
        flow.feed(Phase::Allow, false, still(3.));
        assert_eq!(flow.step, Step::Allow);
        flow.feed(Phase::Done, false, still(3.));
        assert_eq!(flow.step, Step::Done);
    }
}
