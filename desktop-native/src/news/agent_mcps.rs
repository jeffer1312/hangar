//! `mcps-dos-agentes`: a lista "Encontradas nos seus agentes" com os MCPs que cada agente já usa; o ponteiro toca o
//! Adicionar do `rea` e o formulário abre preenchido, com a chave escrita no agente pedida de novo.

use std::time::Instant;
use gpui_kit::{assets::IconName, base::Selectable, component::{StyledExt, button::*}, prelude::FluentBuilder, *};
use crate::{app::{self, chrome, FoundServer, FoundSource, FoundTransport, FoundValue}, i18n::tr_shared, theme};

const CYCLE: f32 = 6.;
/// O ponteiro chega ao Adicionar em `POINTER_STEPS` degraus de `POINTER_STEP`.
const POINTER: f32 = 0.8;
const POINTER_STEP: f32 = 0.15;
const POINTER_STEPS: u8 = 3;
/// O Adicionar fica apertado até o formulário abrir.
const PRESS: f32 = 1.8;
/// O formulário sobe em `SLIDE_STEPS` degraus de `SLIDE_STEP` e fica até o ciclo recomeçar.
const FORM: f32 = 2.2;
const SLIDE_STEP: f32 = 0.05;
const SLIDE_STEPS: u8 = 3;
/// Movimento reduzido: o formulário aberto sobre a lista, que é o que a novidade promete.
const STILL: f32 = 4.;
/// Onde o ponteiro fica em cada degrau, a partir do canto do Adicionar.
const POINTER_AT: [(f32, f32); POINTER_STEPS as usize] = [(-70., 30.), (-30., 20.), (34., 9.)];

/// Abaixo desta largura (o cartão deitado do "Atualizar?") ficam só a linha do `rea` e o campo da chave.
const COMPACT_BELOW: f32 = 240.;
/// Alturas fixas do palco: nada pula quando o formulário abre.
const STAGE_HEIGHT: f32 = 330.;
const COMPACT_HEIGHT: f32 = 74.;
/// Colunas da tabela no palco: o servidor e a ação fixos, o "De" com a maior parte do que sobra.
const SERVER_WIDTH: f32 = 96.;
const ACTION_WIDTH: f32 = 108.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame { pointer: Option<u8>, pressed: bool, form: Option<u8> }

/// O quadro no instante `t` do ciclo: o degrau do ponteiro, o Adicionar apertado e o degrau do formulário.
fn frame(t: f32) -> Frame {
    let pointer = (t >= POINTER && t < FORM).then(|| (((t - POINTER) / POINTER_STEP).floor() as u8).min(POINTER_STEPS - 1));
    let form = (t >= FORM).then(|| (((t - FORM) / SLIDE_STEP).floor() as u8).min(SLIDE_STEPS));
    Frame { pointer, pressed: t >= PRESS && t < FORM, form }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    let pointer = (0..POINTER_STEPS).map(|k| POINTER + k as f32 * POINTER_STEP);
    let slide = (1..=SLIDE_STEPS).map(|k| FORM + k as f32 * SLIDE_STEP);
    pointer.chain(slide).chain([PRESS, FORM, CYCLE]).filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

fn source(agent: &str, file: &str) -> FoundSource {
    FoundSource { agent: agent.into(), account: "default".into(), file: file.into(), project: None, disabled: false }
}

fn value(name: &str, value: &str, to_enter: bool) -> FoundValue {
    FoundValue { name: name.into(), value: value.into(), to_enter }
}

fn stdio(command: &[&str], env: Vec<FoundValue>) -> Option<FoundTransport> {
    Some(FoundTransport::LocalStdio { command: command.iter().map(|part| (*part).to_owned()).collect(), cwd: None, env })
}

fn remote(url: &str, bearer: Option<FoundValue>) -> Option<FoundTransport> {
    Some(FoundTransport::RemoteHttp { url: url.into(), headers: Vec::new(), bearer, oauth_client_id: None, oauth: false })
}

fn server(name: &str, transport: Option<FoundTransport>, sources: Vec<FoundSource>, added_as: Option<&str>) -> FoundServer {
    FoundServer { name: name.into(), suggested_id: name.into(), transport, unsupported: None, dropped: Vec::new(), sources,
        added_as: added_as.map(str::to_owned) }
}

/// Os achados do exemplo, na ordem da tela: os que dá para adicionar primeiro. O `rea` é o que se adiciona.
fn sample() -> [FoundServer; 4] {
    [
        server("rea", stdio(&["node", "~/rea/dist/server.js"], vec![value("REA_TOKEN", "", true), value("REA_HOME", "${REA_HOME}", false)]),
            vec![source("claude", "~/.claude.json"), source("codex", "~/.codex/config.toml")], None),
        server("context7", stdio(&["npx", "-y", "@upstash/context7-mcp"], Vec::new()), vec![source("pi", "~/.pi/agent/mcp.json")], None),
        server("github", remote("https://api.githubcopilot.com/mcp/", Some(value("Authorization", "${GITHUB_TOKEN}", false))),
            vec![source("kimi", "~/.kimi/config.toml")], None),
        server("cloudflare", remote("https://docs.mcp.cloudflare.com/mcp", None),
            vec![source("antigravity", "~/.gemini/antigravity/mcp_config.json")], Some("cloudflare")),
    ]
}

/// O Adicionar da miniatura: sem clique nem Tab, apertado no degrau certo e com o ponteiro preso ao canto dele.
fn add_button(button: Button, f: Frame) -> AnyElement {
    let pointer = f.pointer.map(|step| {
        let (left, top) = POINTER_AT[step as usize];
        chrome::small_icon(IconName::MousePointerClick, 16., theme::text()).absolute().left(px(left)).top(px(top))
    });
    div().relative().child(button.tab_stop(false).selected(f.pressed)).children(pointer).into_any_element()
}

/// O campo pequeno do formulário como o `Input` o desenha sem foco; a chave que o agente não entrega fica com a borda de aviso.
fn input(text: String, warn: bool, cx: &App) -> Div {
    super::connect_sign_in::field_box(text, String::new(), false, cx).h(px(28.)).text_size(px(13.))
        .when(warn, |el| el.border_color(theme::warning()))
}

/// O "Adicionar customizada" já preenchido com o `rea`, numa `div` com a superfície do diálogo.
fn form(rea: &FoundServer, cx: &App) -> Div {
    let (command, env) = match &rea.transport {
        Some(FoundTransport::LocalStdio { command, env, .. }) => (app::format_command_for_input(command), env.as_slice()),
        _ => (String::new(), &[][..]),
    };
    let values = env.iter().map(|found| app::found_value_row(found.name.clone(), input(found.value.clone(), found.to_enter, cx).flex_1(), found.to_enter));
    div().flex().flex_col().gap(px(10.)).border_1().refine_style(&app::popup::dialog_surface_look()).p(px(14.))
        .shadow(theme::popover_shadow()).text_size(px(13.)).text_color(theme::text())
        .child(div().flex().items_center().justify_between()
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr_shared("integrations_add_custom", &[])))
            .child(chrome::small_icon(IconName::Close, 14., theme::muted())))
        .child(app::found_note_view(&app::found_agents(&rea.sources), &app::found_summary(&rea.sources), &rea.dropped))
        .child(app::form_field(tr_shared("integrations_field_command", &[]), None, input(command, false, cx).into_any_element()))
        .child(app::form_field(tr_shared("integrations_found_env_heading", &[]), None,
            div().flex().flex_col().gap(px(6.)).children(values).into_any_element()))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let f = if cx.reduce_motion() { frame(STILL) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let servers = sample();
    let [rea, ..] = &servers;
    let compact = width < px(COMPACT_BELOW);
    // Miniatura só leitura: nada responde ao mouse, nem a dica da coluna "De".
    let shield = div().absolute().top_0().left_0().size_full().block_mouse_except_scroll();
    let stage = div().id("news-agent-mcps").relative().w(width).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.08))
        .overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)));

    if compact {
        let content = if f.form.is_some() {
            let key = rea.transport.as_ref().and_then(|transport| match transport {
                FoundTransport::LocalStdio { env, .. } => env.iter().find(|found| found.to_enter),
                FoundTransport::RemoteHttp { .. } => None,
            });
            div().flex().flex_col().gap(px(4.)).children(key.map(|key| {
                div().font_family(theme::MONO).text_size(px(10.5)).text_color(theme::muted()).child(key.name.clone())
            })).child(input(String::new(), true, cx).h(px(24.)))
        } else {
            div().flex().items_center().justify_between().gap(px(6.)).child(app::found_name_cell(rea))
                .child(add_button(app::found_add_button(rea), f))
        };
        return stage.h(px(COMPACT_HEIGHT)).p(px(8.)).child(content).child(shield).into_any_element();
    }

    let pad = 10.;
    // O "De" fica com a maior parte do que sobra depois do recuo, dos vãos e das colunas fixas; o endereço, com o resto.
    let rest = (f32::from(width) - 2. * pad - 68. - SERVER_WIDTH - ACTION_WIDTH).max(0.);
    let widths = [SERVER_WIDTH, (rest * 0.6).clamp(120., 220.), ACTION_WIDTH];
    let rows = servers.iter().enumerate().map(|(ix, found)| {
        app::found_row_view(ix, found, widths, |button| if ix == 0 { add_button(button, f) } else { button.tab_stop(false).into_any_element() })
            .into_any_element()
    });
    let picker = app::found_filter_face(None).tab_stop(false).into_any_element();
    let section = div().flex().flex_col().gap_2().child(app::found_head(Some(picker))).child(app::found_table_view(widths, rows));
    let overlay = f.form.map(|step| {
        let lift = f32::from(SLIDE_STEPS - step) * 6.;
        div().absolute().top_0().left_0().size_full().bg(black().alpha(0.35))
            .child(div().absolute().left(px(pad)).right(px(pad)).top(px(pad + lift)).opacity(0.4 + 0.2 * f32::from(step))
                // O vidro do diálogo deixa a lista vazar por baixo na miniatura, sem o desfoque da janela real.
                .rounded(px(theme::panel_radius())).bg(Hsla { a: 1., ..theme::background() }).child(form(rea, cx)))
    });
    stage.h(px(STAGE_HEIGHT)).p(px(pad)).child(section).children(overlay).child(shield).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn pointer_reaches_add_then_the_form_opens() {
        assert_eq!(frame(0.5), Frame { pointer: None, pressed: false, form: None });
        assert_eq!(frame(0.9).pointer, Some(0));
        assert_eq!(frame(1.5), Frame { pointer: Some(2), pressed: false, form: None });
        assert_eq!(frame(2.0), Frame { pointer: Some(2), pressed: true, form: None });
        assert_eq!(frame(2.21), Frame { pointer: None, pressed: false, form: Some(0) });
        assert_eq!(frame(STILL), Frame { pointer: None, pressed: false, form: Some(SLIDE_STEPS) });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.6));
        assert!(close(until_next_step(1.5), 0.3));
        assert!(close(until_next_step(3.), 3.));
    }

    #[test]
    fn the_sample_puts_the_key_to_enter_on_the_first_server() {
        let [rea, ..] = sample();
        assert!(rea.added_as.is_none());
        assert!(matches!(rea.transport, Some(FoundTransport::LocalStdio { ref env, .. }) if env.iter().any(|v| v.to_enter && v.value.is_empty())));
    }
}
