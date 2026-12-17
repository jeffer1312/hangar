//! O que uma rodada sem novidade conferiu, na língua do dono: cada passo com o ícone do app, título e detalhe, a linha
//! do resultado e, recolhidas em "Detalhes técnicos", as chamadas cruas. Rodada antiga, sem passos, mostra só as chamadas.
use super::*;
use super::device::Remote;
use super::feed::logo_image;
use crate::i18n::tr_shared;
use hangar_api::assistant::{IntegrationLogo, Round, RoundCall, RoundStep, RoundStepApp};

/// O desenho à esquerda do passo.
#[derive(Debug, PartialEq)]
pub(super) enum StepMark { Logo(IntegrationLogo), Icon(IconName) }

/// Slack, Gmail e Agenda têm o logo colorido no app; o resto vai com um ícone do tema.
pub(super) fn step_mark(app: RoundStepApp) -> StepMark {
    match app {
        RoundStepApp::Slack => StepMark::Logo(IntegrationLogo::Slack),
        RoundStepApp::Gmail => StepMark::Logo(IntegrationLogo::Gmail),
        RoundStepApp::Calendar => StepMark::Logo(IntegrationLogo::GoogleCalendar),
        RoundStepApp::Whatsapp => StepMark::Icon(IconName::MessageCircle),
        RoundStepApp::Hangar => StepMark::Icon(IconName::SquareTerminal),
        RoundStepApp::Other => StepMark::Icon(IconName::Search),
    }
}

pub(super) fn call_text(call: &RoundCall) -> String {
    format!("{}({})", call.tool, serde_json::to_string(&call.arguments).unwrap_or_default())
}

/// As chamadas cruas da rodada, ou o aviso de que ela não chamou nada.
fn call_lines(round: &Round) -> Vec<String> {
    if round.calls.is_empty() { vec![tr("assistant_round_no_calls")] } else { round.calls.iter().map(call_text).collect() }
}

/// O que a faixa mostra de uma rodada: uma frase de estado ou as chamadas cruas (sem passos), ou os passos.
#[derive(Debug, PartialEq)]
pub(super) enum RoundBody<'a> { Lines(Vec<String>), Steps(&'a Round) }

pub(super) fn round_body<'a>(round: Option<&str>, remote: Option<&'a Remote<Option<Round>>>) -> RoundBody<'a> {
    RoundBody::Lines(match (round, remote) {
        (None, _) => Vec::new(),
        (Some(_), None) => vec![tr("loading")],
        (Some(_), Some(remote)) => match &remote.value {
            None => vec![tr("loading")],
            Some(Err(error)) => vec![error.clone()],
            Some(Ok(None)) => vec![tr("assistant_round_gone")],
            Some(Ok(Some(round))) if !round.steps.is_empty() => return RoundBody::Steps(round),
            Some(Ok(Some(round))) => call_lines(round),
        },
    })
}

/// A linha "Nada pedindo você" só quando nenhuma pendência ficou aberta: com elas, a faixa já diz quantas esperam.
pub(super) fn quiet_result_shown(open_pendings: Option<u32>) -> bool {
    open_pendings.unwrap_or(0) == 0
}

/// As chamadas cruas, no mono apagado de sempre.
pub(super) fn raw_lines(lines: Vec<String>) -> impl Iterator<Item = Div> {
    lines.into_iter().map(|line| div().pl(px(4.)).font_family(theme::MONO).text_size(px(11.5)).text_color(theme::faint()).whitespace_normal().child(line))
}

fn step_row(step: &RoundStep) -> Div {
    let tile = div().size(px(26.)).flex_shrink_0().rounded(px(7.)).flex().items_center().justify_center().bg(theme::raised())
        .border_1().border_color(theme::border_strong())
        .child(match step_mark(step.app) {
            StepMark::Logo(logo) => img(logo_image(logo)).size(px(15.)).object_fit(ObjectFit::Contain).into_any_element(),
            StepMark::Icon(icon) => chrome::small_icon(icon, 15., theme::muted()).into_any_element(),
        });
    let detail = step.detail.as_deref().filter(|d| !d.trim().is_empty())
        .map(|d| div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(d.to_owned()));
    div().flex().items_start().gap(px(10.)).py(px(4.))
        .child(tile)
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).pt(px(1.))
            .child(div().text_size(px(13.)).text_color(theme::text()).whitespace_normal().child(step.title.clone()))
            .children(detail))
}

impl Hangar {
    /// Os passos da rodada `round`, entrando um pouco depois do outro, a linha do resultado (com `result`) e os
    /// detalhes técnicos.
    pub(super) fn render_round_steps(&self, round: &Round, result: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = round.id.clone();
        let steps = round.steps.iter().enumerate().map(|(n, step)| {
            let spec = motion::ASSISTANT_STEP_IN.after(n as u64 * motion::ASSISTANT_STEP_STAGGER);
            let t = motion::enter(SharedString::from(format!("assistant-step-{id}-{n}")), spec, window, cx);
            motion::fade_in(step_row(step), t)
        }).collect::<Vec<_>>();
        let result = result.then(|| div().flex().items_center().gap(px(6.)).mt(px(4.)).px(px(8.)).py(px(6.)).rounded(px(8.))
            .bg(theme::success().opacity(0.08)).text_size(px(12.5)).text_color(theme::success_text())
            .child(chrome::small_icon(IconName::Check, 13., theme::success_text()))
            .child(div().min_w_0().whitespace_normal().child(tr_shared("assistant_round_quiet_result", &[]))));
        let open = self.assistant.round_tech_open.contains(&id);
        let focus = window.use_keyed_state(SharedString::from(format!("assistant-round-tech-focus-{id}")), cx, |_, cx| cx.focus_handle().tab_stop(true))
            .read(cx).clone();
        let weak = cx.entity().downgrade();
        let toggle_id = id.clone();
        let label = tr_shared("assistant_round_technical", &[]);
        let toggle = AccordionTrigger::new(SharedString::from(format!("assistant-round-tech-{id}"))).open(open).track_focus(&focus)
            .flex().items_center().gap(px(6.)).mt(px(2.)).px(px(4.)).py(px(4.)).rounded(px(6.)).cursor_pointer()
            .text_size(px(12.)).text_color(theme::faint()).hover(|el| el.text_color(theme::muted()))
            .when(focus.is_focused(window), |el| el.focus_ring_style(window, cx))
            .aria_label(label.clone())
            .on_change(move |open, _, _, cx| {
                let id = toggle_id.clone();
                let _ = weak.update(cx, |this, cx| {
                    if open { this.assistant.round_tech_open.insert(id); } else { this.assistant.round_tech_open.remove(&id); }
                    cx.notify();
                });
            })
            .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::faint()))
            .child(label);
        let calls = open.then(|| div().flex().flex_col().gap(px(2.)).p(px(8.)).rounded(px(8.)).bg(theme::inset()).children(raw_lines(call_lines(round))));
        div().flex().flex_col().pt(px(2.))
            .child(div().pl(px(4.)).pb(px(2.)).text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(theme::faint()).child(tr_shared("assistant_round_checked", &[])))
            .children(steps)
            .children(result)
            .child(toggle)
            .children(calls)
    }
}

#[cfg(test)]
mod tests {
    use super::{RoundBody, StepMark, call_text, quiet_result_shown, round_body, step_mark};
    use super::super::device::Remote;
    use crate::i18n::tr;
    use gpui_kit::assets::IconName;
    use hangar_api::assistant::{IntegrationLogo, Round, RoundStepApp};
    use serde_json::json;

    fn round(steps: serde_json::Value) -> Round {
        serde_json::from_value(json!({ "id": "r1", "trigger": "schedule", "started_at": "2026-12-15T14:00:00Z", "status": "done",
            "calls": [{ "tool": "sessions", "arguments": { "all_machines": true } }], "steps": steps })).unwrap()
    }

    fn loaded(round: Round) -> Remote<Option<Round>> { Remote { value: Some(Ok(Some(round))), loading: false, seq: 1 } }

    #[test]
    fn apps_with_a_logo_use_it_and_the_rest_a_theme_icon() {
        assert_eq!(step_mark(RoundStepApp::Slack), StepMark::Logo(IntegrationLogo::Slack));
        assert_eq!(step_mark(RoundStepApp::Gmail), StepMark::Logo(IntegrationLogo::Gmail));
        assert_eq!(step_mark(RoundStepApp::Calendar), StepMark::Logo(IntegrationLogo::GoogleCalendar));
        assert_eq!(step_mark(RoundStepApp::Whatsapp), StepMark::Icon(IconName::MessageCircle));
        assert_eq!(step_mark(RoundStepApp::Hangar), StepMark::Icon(IconName::SquareTerminal));
        assert_eq!(step_mark(RoundStepApp::Other), StepMark::Icon(IconName::Search));
    }

    #[test]
    fn round_with_steps_shows_them_and_old_round_shows_only_the_raw_calls() {
        let new = loaded(round(json!([{ "app": "slack", "title": "Mensagens no Slack para você", "detail": null }])));
        assert!(matches!(round_body(Some("r1"), Some(&new)), RoundBody::Steps(r) if r.steps.len() == 1));
        let old = loaded(round(json!([])));
        assert_eq!(round_body(Some("r1"), Some(&old)), RoundBody::Lines(vec![r#"sessions({"all_machines":true})"#.to_owned()]));
    }

    #[test]
    fn round_not_loaded_yet_or_gone_says_so() {
        assert_eq!(round_body(None, None), RoundBody::Lines(Vec::new()));
        assert_eq!(round_body(Some("r1"), None), RoundBody::Lines(vec![tr("loading")]));
        let gone = Remote { value: Some(Ok(None)), loading: false, seq: 1 };
        assert_eq!(round_body(Some("r1"), Some(&gone)), RoundBody::Lines(vec![tr("assistant_round_gone")]));
    }

    #[test]
    fn the_nothing_pending_line_only_shows_with_no_open_pendings() {
        assert!(quiet_result_shown(None));
        assert!(quiet_result_shown(Some(0)));
        assert!(!quiet_result_shown(Some(2)), "contradiria \"· 2 pendências abertas\"");
    }

    #[test]
    fn raw_call_keeps_tool_and_arguments() {
        let call = hangar_api::assistant::RoundCall { tool: "machines".into(), arguments: json!({}), failed: false, unread: false, file: None };
        assert_eq!(call_text(&call), "machines({})");
    }
}
