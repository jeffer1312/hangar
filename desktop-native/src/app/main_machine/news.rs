//! A miniatura da novidade `maquina-principal`: o palco da pergunta num roteiro curto, com máquinas de amostra. Nada aqui
//! fala com servidor.
use super::*;
use rules::{MachineProgress, StepState, Steps};

const CYCLE: f32 = 11.5;
/// A principal é escolhida, e um pouco depois as outras são ligadas a ela.
const PICK: f32 = 2.2;
const LINK: f32 = 3.2;
/// Daqui até o fim do ciclo o quadro fica parado.
const REST: f32 = 10.2;
const FRAME: f32 = 1. / 30.;
/// O nome e o ícone de cada uma; a primeira é a escolhida.
const MACHINES: [(&str, IconName); 3] =
    [("news_rows_sample_machine", IconName::Laptop), ("news_connect_sample_machine", IconName::Monitor), ("news_tags_sample_machine", IconName::Server)];
/// Abaixo desta largura (o cartão deitado do "Atualizar?") só cabe o título.
const COMPACT_BELOW: f32 = 240.;

struct Pose { machines: Vec<Machine>, progress: Progress, picked: Turn, linked: Turn, flow: Flow }

/// O palco no instante do relógio. O envio é refeito desde o começo com a regra da tela de verdade.
fn pose(clock: Clock) -> Pose {
    let machines: Vec<Machine> = MACHINES.into_iter()
        .map(|(key, icon)| Machine { server: key.into(), name: tr_shared(key, &[]), icon, on: true, apart: Turn::default() }).collect();
    let steps = Steps { settings: StepState::Done, keys: StepState::Done, rules: StepState::Done };
    let progress = Progress {
        choice: None, steps, finished: true,
        machines: machines.iter().enumerate().map(|(index, machine)| MachineProgress {
            server: machine.server.clone(), name: machine.name.clone(), role: if index == 0 { MachineRole::Main } else { MachineRole::Receives },
            state: MachineState::Done, steps, reason: String::new(), differences: 0, synced_at: None,
        }).collect(),
    };
    let (mut picked, mut linked, mut flow) = (Turn::default(), Turn::default(), Flow::default());
    if clock.now >= PICK { picked.set(true, PICK); }
    if clock.now >= LINK {
        linked.set(true, LINK);
        flow = Flow::starting(LINK);
        for frame in 0..=((clock.now - LINK) / FRAME) as usize { flow.feed(&progress, Clock { now: LINK + frame as f32 * FRAME, ..clock }); }
    }
    Pose { machines, progress, picked, linked, flow }
}

/// O título e a linha embaixo dele, com as frases da pergunta; durante o envio, a linha diz o que está indo.
fn texts(pose: &Pose) -> (&'static str, &'static str) {
    if pose.flow.end.is_some() { return ("main_machine_done_title", "main_machine_done_body"); }
    if pose.flow.go.is_none() { return ("main_machine_choose_title", "main_machine_choose_body"); }
    let sending = pose.flow.steps.iter().filter(|step| step.start.is_some()).count();
    ("main_machine_linking_title", ["main_machine_linking_body", "main_machine_step_settings", "main_machine_step_keys", "main_machine_step_rules"][sending])
}

fn until_next_step(t: f32) -> f32 { if t < REST { FRAME } else { CYCLE - t } }

pub(crate) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: tudo já ligado, sem viagem.
    let clock = if cx.reduce_motion() { Clock { now: REST, still: true } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        crate::news::repaint_in(until_next_step(t), window, cx);
        Clock { now: t.min(REST), still: false }
    };
    let pose = pose(clock);
    let (title, body) = texts(&pose);
    let compact = width < px(COMPACT_BELOW);
    let scene = Scene {
        width: f32::from(width) - 2., squeeze: (f32::from(width) / 460.).clamp(0.6, 1.), clock, ambient: clock.now, machines: &pose.machines,
        main: Some(MACHINES[0].0), picked: pose.picked, linked: pose.linked, flow: &pose.flow, progress: Some(&pose.progress),
    };
    div().id("news-main-machine").relative().w(width).pt(px(if compact { 8. } else { 14. })).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .overflow_hidden().text_color(theme::text()).bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(div().px(px(8.)).truncate().text_center().text_size(px(if compact { 11. } else { 17. })).font_weight(FontWeight::SEMIBOLD).child(tr_shared(title, &[])))
        .when(!compact, |el| el.child(div().px(px(14.)).mt(px(3.)).truncate().text_center().text_size(px(12.5)).text_color(theme::muted()).child(tr_shared(body, &[]))))
        .child(stage::stage(&scene))
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{CYCLE, Clock, LINK, PICK, REST, pose, texts, until_next_step};

    fn at(now: f32) -> Clock { Clock { now, still: false } }

    #[test]
    fn the_script_chooses_links_sends_one_thing_at_a_time_and_ends_before_the_rest() {
        assert!(!pose(at(PICK - 0.1)).picked.on && pose(at(PICK)).picked.on);
        assert_eq!(texts(&pose(at(LINK - 0.1))).0, "main_machine_choose_title");
        assert_eq!(texts(&pose(at(LINK))), ("main_machine_linking_title", "main_machine_linking_body"));
        let mut seen = Vec::new();
        for frame in 0..=((REST - LINK) * 10.) as usize {
            let now = texts(&pose(at(LINK + frame as f32 / 10.))).1;
            if seen.last() != Some(&now) { seen.push(now); }
        }
        assert_eq!(seen, ["main_machine_linking_body", "main_machine_step_settings", "main_machine_step_keys", "main_machine_step_rules", "main_machine_done_body"]);
        // O último ✓ entra pela mola antes de o quadro parar.
        assert!(pose(at(REST)).flow.end.is_some_and(|end| end + 0.8 <= REST));
    }

    #[test]
    fn without_motion_everything_is_already_linked() {
        let pose = pose(Clock { now: REST, still: true });
        assert!(pose.picked.on && pose.linked.on);
        assert_eq!(texts(&pose).0, "main_machine_done_title");
    }

    #[test]
    fn the_resting_frame_waits_for_the_next_turn() {
        assert!(until_next_step(1.) < 0.05);
        assert!((until_next_step(REST + 0.3) - (CYCLE - REST - 0.3)).abs() < 1e-3);
    }

    #[test]
    fn the_news_name_opens_this_animation() {
        assert!(crate::news::animation("maquina-principal").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
