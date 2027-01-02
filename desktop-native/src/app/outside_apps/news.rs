//! A miniatura da novidade `apps-de-fora`: o palco de conectar num roteiro curto, com o Muse, e a sessão que ele abre. Nada
//! aqui fala com servidor.
use super::*;
use scene::{Flow, Scene};
use stage::Clock;

const CYCLE: f32 = 11.5;
const PICK: f32 = 1.9;
const START: f32 = 2.5;
const COPY: f32 = 3.4;
/// O app acha o Hangar e pede para entrar.
const ASK: f32 = 4.2;
const ALLOW: f32 = 6.9;
/// A sessão aberta por ele aparece no lugar da frase.
const SESSION: f32 = 9.7;
/// Daqui até o fim do ciclo o quadro fica parado.
const REST: f32 = 10.3;
const FRAME: f32 = 1. / 30.;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") só cabe o título.
const COMPACT_BELOW: f32 = 240.;
const CODE: &str = "4821";

/// O palco no instante do relógio, refeito desde o começo com a regra da tela de verdade.
fn pose(clock: Clock) -> Flow {
    let mut flow = Flow::new(rules::catalog().len());
    if clock.now >= PICK { flow.pick(0, PICK); }
    if clock.now < START { return flow; }
    flow.start(START);
    for frame in 0..=((clock.now - START) / FRAME) as usize {
        let now = START + frame as f32 * FRAME;
        if now >= COPY { flow.copied.get_or_insert(now); }
        let phase = if now >= ALLOW { Phase::Done } else if now >= ASK { Phase::Allow } else { Phase::Steps };
        flow.feed(phase, now >= ASK, Clock { now, ..clock });
    }
    flow
}

/// O título e a linha embaixo dele, com as frases da tela.
fn texts(flow: &Flow) -> (&'static str, &'static str) {
    match flow.step {
        scene::Step::Choose => ("outside_apps_intro_title", "outside_apps_intro_body"),
        scene::Step::Allow => ("outside_apps_allow_title", "outside_apps_allow_body"),
        scene::Step::Linking => ("outside_apps_linking_title", "outside_apps_linking_body"),
        scene::Step::Done => ("outside_apps_done_title", "outside_apps_done_body"),
        _ => ("outside_apps_steps_title", if flow.found.is_some() { "outside_apps_step_found" } else { "outside_apps_steps_body" }),
    }
}

/// Como o app está, ao lado dele.
fn status(flow: &Flow) -> &'static str {
    match flow.step {
        scene::Step::Allow => "outside_apps_state_asking",
        scene::Step::Linking => "outside_apps_linking_title",
        scene::Step::Done => "outside_apps_connected",
        _ if flow.found.is_some() => "outside_apps_step_found",
        _ if flow.copied.is_some() => "outside_apps_step_waiting",
        _ => "outside_apps_state_missing",
    }
}

fn until_next_step(t: f32) -> f32 { if t < REST { FRAME } else { CYCLE - t } }

/// A sessão que o app abriu, na linha de baixo.
fn session(app: &str, shown: f32) -> Div {
    let line = rules::session_line(app, Some(&OpenedSession { session: String::new(), state: SessionState::Working, delivered: false }));
    div().absolute().left(px(14.)).right(px(14.)).bottom(px(10. - 8. * (1. - shown))).opacity(shown).flex().justify_center()
        .child(div().min_w_0().px(px(11.)).py(px(7.)).rounded(px(10.)).border_1().border_color(theme::border()).bg(theme::raised()).shadow(theme::card_shadow()).flex().items_center().gap(px(9.))
            .child(chrome::small_icon(IconName::Terminal, 15., theme::accent_text()))
            .child(div().flex_shrink_0().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(tr_shared("outside_apps_news_sample_session", &[])))
            .child(div().min_w_0().truncate().text_size(px(12.)).text_color(theme::accent_text()).child(line)))
}

pub(crate) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: já conectado, sem viagem.
    let clock = if cx.reduce_motion() { Clock { now: REST, still: true } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        crate::news::repaint_in(until_next_step(t), window, cx);
        Clock { now: t.min(REST), still: false }
    };
    let flow = pose(clock);
    let name = rules::entry(Kind::Muse).name();
    let args: &[(&str, &str)] = &[("app", &name), ("code", CODE)];
    let (title, body) = texts(&flow);
    let compact = width < px(COMPACT_BELOW);
    let connected = vec![false; flow.picks.len()];
    let scene = Scene { width: f32::from(width) - 2., squeeze: (f32::from(width) / 460.).clamp(0.6, 1.), clock, ambient: clock.now, flow: &flow, connected: &connected,
        name: &name, status: &tr_shared(status(&flow), args) };
    let opened = clock.run(SESSION, SHOW);
    div().id("news-outside-apps").relative().w(width).pt(px(if compact { 8. } else { 14. })).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .overflow_hidden().text_color(theme::text()).bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(div().px(px(8.)).truncate().text_center().text_size(px(if compact { 11. } else { 17. })).font_weight(FontWeight::SEMIBOLD).child(tr_shared(title, args)))
        .when(!compact, |el| el.child(div().px(px(14.)).mt(px(3.)).truncate().text_center().text_size(px(12.5)).text_color(theme::muted()).child(tr_shared(body, args))))
        .child(scene::draw(&scene))
        // O lugar da sessão fica guardado desde o começo: a miniatura não muda de altura.
        .when(!compact, |el| el.pb(px(40.)))
        .when(opened > 0.01 && !compact, |el| el.child(session(&name, opened)))
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{ALLOW, CYCLE, Clock, PICK, REST, SESSION, START, pose, texts, until_next_step};

    fn at(now: f32) -> Clock { Clock { now, still: false } }

    #[test]
    fn the_script_picks_asks_allows_and_connects_before_the_session() {
        assert!(pose(at(PICK - 0.1)).picked().is_none() && pose(at(PICK)).picked() == Some(0));
        let mut seen = Vec::new();
        for frame in 0..=(REST * 10.) as usize {
            let now = texts(&pose(at(frame as f32 / 10.))).0;
            if seen.last() != Some(&now) { seen.push(now); }
        }
        assert_eq!(seen, ["outside_apps_intro_title", "outside_apps_steps_title", "outside_apps_allow_title", "outside_apps_linking_title", "outside_apps_done_title"]);
        assert!(pose(at(REST)).done.is_some_and(|done| done < SESSION));
        assert!(pose(at(ALLOW - 0.1)).granted.is_none() && START > PICK);
    }

    #[test]
    fn without_motion_it_is_already_connected() {
        let flow = pose(Clock { now: REST, still: true });
        assert_eq!(texts(&flow).0, "outside_apps_done_title");
    }

    #[test]
    fn the_resting_frame_waits_for_the_next_turn() {
        assert!(until_next_step(1.) < 0.05);
        assert!((until_next_step(REST + 0.3) - (CYCLE - REST - 0.3)).abs() < 1e-3);
    }

    #[test]
    fn the_news_name_opens_this_animation() {
        assert!(crate::news::animation("apps-de-fora").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
