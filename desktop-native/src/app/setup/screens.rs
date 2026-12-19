//! As telas do assistente (mock `2026-12-18-instalador-amigavel/mock.html`): lateral com as cinco etapas, conteúdo rolável e
//! rodapé com o progresso, Voltar e a ação principal. Cores de `theme`, medidas pelos helpers rem do GPUI.
use super::*;
use super::codes::{self, Fix};
use super::failure::{self, AgentPanel, AgentPhase, Failure, OnFailureAction, PanelView, SendState};
use super::report;
use super::flow::{self, ConnectView, PasswordMode, PasswordProblem, Phase, PhoneOutcome, Place, Primary, Question, Screen, Status};
use super::marks::{End, ItemRow, State, Step};
use super::phone::{self, Qr};
use super::precheck::{self, Check, CheckRow};
use super::run::Access;
use super::system::AGENTS;
use super::wizard::{AfterStop, AppCopy, SetupWizard, Skip, STALL_AFTER};
use crate::motion;
use gpui_kit::component::{progress::Progress as Bar, stepper::{Stepper, StepperItem}};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Itens do Windows que o script não liga sozinho quando a regra está travada: o botão abre a página onde a pessoa liga
/// (Windows 11: "Para desenvolvedores" tem o Modo Desenvolvedor e a permissão de scripts do PowerShell).
const WINDOWS_SETTINGS_ITEMS: [&str; 2] = ["politica-scripts", "modo-desenvolvedor"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowMark { Ok, Doing, Queued, Warn, Failed }

impl From<State> for RowMark {
    fn from(state: State) -> Self {
        match state { State::Ok => Self::Ok, State::Doing => Self::Doing, State::Queued => Self::Queued, State::Pending => Self::Warn, State::Failed => Self::Failed }
    }
}

fn row_mark(id: &str, mark: RowMark) -> AnyElement {
    let slot = div().size_5().flex_shrink_0().rounded_full().flex().items_center().justify_center();
    match mark {
        RowMark::Ok => slot.bg(theme::success().opacity(0.12)).child(chrome::small_icon(IconName::Check, 12., theme::success())).into_any_element(),
        RowMark::Doing => slot.child(chrome::Spinner::new(SharedString::from(format!("setup-spin-{id}")), IconName::LoaderCircle, px(14.), theme::accent())).into_any_element(),
        RowMark::Queued => slot.border_1().border_color(theme::border()).into_any_element(),
        RowMark::Warn => slot.bg(theme::warning().opacity(0.12)).child(chrome::small_icon(IconName::CircleAlert, 12., theme::warning())).into_any_element(),
        RowMark::Failed => slot.bg(theme::danger().opacity(0.12)).child(chrome::small_icon(IconName::CircleAlert, 12., theme::danger())).into_any_element(),
    }
}

/// Uma linha das listas (mock `.row`): estado, nome com descrição e o rótulo ou botão à direita.
pub(crate) fn row(id: &str, mark: RowMark, name: String, detail: Option<String>, trailing: Option<AnyElement>) -> Stateful<Div> {
    div().id(SharedString::from(format!("setup-row-{id}"))).flex().items_center().gap_3().px_4().py_2p5()
        .child(row_mark(id, mark))
        .child(div().flex_1().min_w_0().flex().flex_col().gap_0p5()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).whitespace_normal().child(name))
            .when_some(detail, |el, detail| el.child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(detail))))
        .children(trailing)
}

/// O cartão das listas: um fio entre as linhas, nunca dois.
pub(crate) fn card(rows: Vec<Stateful<Div>>) -> Div {
    div().flex().flex_col().rounded_lg().border_1().border_color(theme::border()).bg(theme::boxed())
        .children(rows.into_iter().enumerate().map(|(ix, row)| row.when(ix > 0, |row| row.border_t_1().border_color(theme::border()))))
}

fn trailing_text(text: String) -> AnyElement {
    div().flex_shrink_0().text_xs().font_family(theme::MONO).text_color(theme::faint()).child(text).into_any_element()
}

fn state_label(state: State) -> String {
    match state {
        State::Queued => tr("setup_item_queued"), State::Doing => tr("setup_item_doing"), State::Ok => tr("setup_item_ok"),
        State::Pending => tr("setup_item_pending"), State::Failed => tr("setup_item_failed"),
    }
}

fn item_row(item: &ItemRow) -> Stateful<Div> {
    let name = if item.text.is_empty() { item.id.clone() } else { item.text.clone() };
    let needs_settings = cfg!(windows) && WINDOWS_SETTINGS_ITEMS.contains(&item.id.as_str()) && matches!(item.state, State::Failed | State::Pending);
    let trailing = if needs_settings {
        Button::new(SharedString::from(format!("setup-item-open-{}", item.id))).outline().small().icon(IconName::ExternalLink)
            .label(tr("setup_item_open_settings")).on_click(|_, _, cx| cx.open_url("ms-settings:developers")).into_any_element()
    } else { trailing_text(state_label(item.state)) };
    row(&item.id, item.state.into(), name, None, Some(trailing))
}

fn check_id(check: Check) -> &'static str {
    match check { Check::Git => "git", Check::Curl => "curl", Check::Internet => "internet", Check::Space => "space",
        Check::Winget => "winget", Check::Pkg => "pkg", Check::Sudo => "sudo", Check::Internal => "internal" }
}

fn check_row(check: &CheckRow) -> Stateful<Div> {
    let name = match check.check {
        Check::Git => tr("setup_check_git"), Check::Curl => tr("setup_check_curl"), Check::Internet => tr("setup_check_internet"),
        Check::Space => tr("setup_check_space").replace("{gb}", &(precheck::MIN_FREE / precheck::GB).to_string()),
        Check::Winget => tr("setup_check_winget"), Check::Pkg => tr("setup_check_pkg"), Check::Sudo => tr("setup_check_sudo"),
        Check::Internal => tr("setup_check_internal"),
    };
    let mark = if check.ok { RowMark::Ok } else if check.blocking { RowMark::Failed } else { RowMark::Warn };
    let label = if check.ok { tr("setup_check_found") }
        else if check.check == Check::Internal { tr("setup_check_failed") } else { tr("setup_check_missing") };
    // Bloqueio com código leva o passo a passo e o botão da tabela (spec: "bloqueio vira item com a frase e a saída").
    let failed = check.code.filter(|_| !check.ok);
    let detail = [(!check.detail.is_empty()).then(|| check.detail.clone()), failed.and_then(codes::help)].into_iter().flatten()
        .collect::<Vec<_>>().join("\n");
    let trailing = match failed {
        Some("sem-winget") => Button::new("setup-check-store").outline().small().icon(IconName::ExternalLink).label(Fix::OpenStore.label())
            .on_click(|_, _, cx| cx.open_url(codes::STORE_URL)).into_any_element(),
        _ => trailing_text(label),
    };
    row(check_id(check.check), mark, name, (!detail.is_empty()).then_some(detail), Some(trailing))
}

fn status_icon(status: Status) -> Option<IconName> {
    match status { Status::Done => Some(IconName::Check), Status::Doing => Some(IconName::LoaderCircle), Status::NeedsYou => Some(IconName::CircleAlert), Status::Pending => None }
}

/// O nome e a linha de baixo de cada etapa da lateral.
fn step_names(step: Screen, access: Access) -> (String, String) {
    match step {
        Screen::Choices(_) => (tr("setup_step_choices"), tr("setup_step_choices_sub")),
        Screen::Install => (tr("setup_step_install"), tr("setup_step_install_sub")),
        Screen::Outside if access == Access::Tailscale => (tr("setup_step_outside"), tr("setup_step_outside_tailscale")),
        Screen::Outside => (tr("setup_step_outside"), tr("setup_step_outside_connect")),
        Screen::Phone if access == Access::Connect => (tr("setup_step_phone"), tr("setup_step_phone_account")),
        Screen::Phone => (tr("setup_step_phone"), tr("setup_step_phone_sub")),
        Screen::Done => (tr("setup_step_done"), tr("setup_step_done_sub")),
    }
}

fn screen_copy(screen: Screen, access: Access) -> (String, String) {
    match screen {
        Screen::Choices(Question::Agents) => (tr("setup_agents_title"), tr("setup_agents_lead")),
        Screen::Choices(Question::Access) => (tr("setup_access_title"), tr("setup_access_lead")),
        Screen::Choices(Question::Summary) => (tr("setup_summary_title"), tr("setup_summary_lead")),
        Screen::Install => (tr("setup_install_title"), String::new()),
        Screen::Outside if access == Access::Tailscale => (tr("setup_tailscale_title"), tr("setup_tailscale_lead")),
        Screen::Outside => (tr("setup_connect_title"), tr("setup_connect_lead")),
        Screen::Phone => (tr("setup_phone_title"), tr("setup_phone_lead")),
        Screen::Done => (tr("setup_done_title"), tr("setup_done_lead")),
    }
}

fn header(eyebrow: String, title: String, lead: String) -> Div {
    div().flex().flex_col().gap_2()
        .child(div().text_xs().font_family(theme::MONO).text_color(theme::accent_text()).child(eyebrow))
        .child(div().text_3xl().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_base().text_color(theme::muted()).max_w(rems(36.)).whitespace_normal().child(lead))
}

/// O topo das perguntas (mock `qhead`): três tracinhos, "Pergunta n de 3", título e a explicação.
fn question_header(question: Question, title: String, lead: String) -> Div {
    let n = match question { Question::Agents => 1, Question::Access => 2, Question::Summary => 3 };
    div().flex().flex_col().gap_2()
        .child(div().flex().gap_1().pb_2().children((1..=3).map(|i| div().h_1().w_8().rounded_full()
            .bg(if i <= n { theme::accent() } else { theme::border() }))))
        .child(div().text_xs().font_family(theme::MONO).text_color(theme::accent_text()).child(tr("setup_question_eyebrow").replace("{n}", &n.to_string())))
        .child(div().text_3xl().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_base().text_color(theme::muted()).max_w(rems(36.)).whitespace_normal().child(lead))
}

/// Uma linha do resumo das escolhas (mock `.sum .li`): ícone, título, o que foi escolhido e o "Mudar".
fn summary_row(id: &'static str, icon: IconName, title: String, body: AnyElement, action: Option<AnyElement>) -> Stateful<Div> {
    div().id(id).flex().items_start().gap_3().px_4().py_3()
        .child(div().size_8().flex_shrink_0().rounded_lg().bg(theme::inset()).flex().items_center().justify_center()
            .child(chrome::small_icon(icon, 15., theme::muted())))
        .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(body))
        .children(action)
}

fn muted_text(text: String) -> AnyElement { div().text_xs().text_color(theme::muted()).whitespace_normal().child(text).into_any_element() }

/// Um dos três próximos passos de "Tudo pronto".
fn next_card(id: &'static str, icon: IconName, title: String, body: String) -> Stateful<Div> {
    div().id(id).w_full().h_full().flex().flex_col().gap_2().p_4().rounded_lg().border_1().border_color(theme::border()).bg(theme::boxed())
        .child(div().size_8().rounded_lg().bg(theme::inset()).flex().items_center().justify_center()
            .child(chrome::small_icon(icon, 15., theme::accent_text())))
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(body))
}

/// O que cada fase da instalação diz: ícone, nome, a linha enquanto anda e a de quando acaba.
fn phase_copy(phase: Phase) -> (IconName, String, String, String) {
    match phase {
        Phase::Prepare => (IconName::Wrench, tr("setup_phase_prepare"), tr("setup_phase_prepare_doing"), tr("setup_phase_prepare_done")),
        Phase::Hangar => (IconName::Download, tr("setup_phase_hangar"), tr("setup_phase_hangar_doing"), tr("setup_phase_hangar_done")),
        Phase::Agents => (IconName::Sparkles, tr("setup_phase_agents"), tr("setup_phase_agents_doing"), tr("setup_phase_agents_done")),
        Phase::Ready => (IconName::RotateCcw, tr("setup_phase_ready"), tr("setup_phase_ready_doing"), tr("setup_phase_ready_done")),
    }
}

fn agent_name(id: &'static str) -> &'static str { AGENTS.iter().find(|(a, _)| *a == id).map_or(id, |(_, name)| *name) }

fn section_head(title: String, hint: String) -> Div {
    div().flex().items_center().justify_between().gap_4()
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_xs().text_color(theme::faint()).child(hint))
}

fn muted_line(id: &'static str, spinner: bool, text: String) -> Stateful<Div> {
    div().id(id).role(Role::Status).flex().items_center().gap_2().text_sm().text_color(theme::muted())
        .when(spinner, |el| el.child(chrome::Spinner::new(SharedString::from(format!("{id}-spin")), IconName::LoaderCircle, px(14.), theme::muted())))
        .child(text)
}

pub(super) const TAILSCALE_DNS: &str = "https://login.tailscale.com/admin/dns";

/// Aviso que pede a pessoa (mock `.callout`): ícone, título, linhas e as ações.
fn callout(id: &'static str, title: String, lines: Vec<String>, actions: Vec<AnyElement>) -> Stateful<Div> {
    div().id(id).role(Role::Alert).flex().gap_3().p_4().rounded_lg().border_1().border_color(theme::warning().opacity(0.3)).bg(theme::warning().opacity(0.06))
        .child(chrome::small_icon(IconName::CircleAlert, 16., theme::warning()))
        .child(div().flex_1().min_w_0().flex().flex_col().gap_2()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
            .children(lines.into_iter().map(|line| div().text_sm().text_color(theme::muted()).whitespace_normal().child(line)))
            .child(div().flex().flex_wrap().gap_2().pt_1().children(actions)))
}

fn tips(tailscale: bool) -> Div {
    let first = if tailscale { tr("setup_phone_tip_tailscale") } else { tr("setup_phone_tip_lan") };
    div().flex().flex_col().gap_2().children([first, tr("setup_phone_tip_scan"), tr("setup_phone_tip_done")].into_iter().enumerate()
        .map(|(n, text)| div().flex().items_start().gap_2()
            .child(div().size_5().flex_shrink_0().rounded_md().bg(theme::inset()).flex().items_center().justify_center()
                .text_xs().font_family(theme::MONO).text_color(theme::muted()).child((n + 1).to_string()))
            .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(text))))
}

/// Uma dica da coluna do lado (mock `tip`).
fn side_tip(id: &'static str, icon: IconName, text: String) -> Stateful<Div> {
    div().id(id).flex().items_start().gap_2().p_3().rounded_lg().border_1().border_color(theme::border()).bg(theme::boxed())
        .child(div().pt(px(2.)).child(chrome::small_icon(icon, 14., theme::muted())))
        .child(div().flex_1().min_w_0().text_xs().text_color(theme::muted()).whitespace_normal().child(text))
}

/// Um dos três passos da ligação do Connect (mock `.ph`): feito, agora ou esperando.
fn connect_phase_row(n: usize, at: usize, icon: IconName, title: String, window: &mut Window, cx: &App) -> Stateful<Div> {
    let (status, sub) = match n.cmp(&at) {
        std::cmp::Ordering::Less => (Status::Done, tr("setup_connect_phase_done")),
        std::cmp::Ordering::Equal => (Status::Doing, tr("setup_connect_phase_now")),
        std::cmp::Ordering::Greater => (Status::Pending, String::new()),
    };
    let mark = phase_mark(&format!("setup-connect-phase-mark-{n}"), SharedString::from(format!("setup-connect-phase-spin-{n}")), status, icon, window, cx);
    div().id(SharedString::from(format!("setup-connect-phase-{n}"))).flex().items_start().gap_3().py_2()
        .child(mark)
        .child(div().flex_1().min_w_0().flex().flex_col().gap_1().pt_1()
            .child(div().text_sm().font_weight(if n == at { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(if n > at { theme::muted() } else { theme::text() }).child(title))
            .when(!sub.is_empty(), |el| el.child(div().text_xs().text_color(theme::muted()).child(sub))))
}

/// Um passo do celular pela conta (mock `cel`); `current` é o que espera a pessoa.
fn phone_step(n: usize, icon: IconName, title: String, hint: String, current: bool) -> Stateful<Div> {
    let slot = div().size_9().flex_shrink_0().rounded_full().flex().items_center().justify_center()
        .bg(if current { theme::accent().opacity(0.14) } else { theme::inset() });
    div().id(SharedString::from(format!("setup-phone-step-{n}"))).flex().items_start().gap_3()
        .child(slot.child(chrome::small_icon(icon, 16., if current { theme::accent() } else { theme::muted() })))
        .child(div().flex_1().min_w_0().flex().flex_col().gap_1().pt_1()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title))
            .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(hint)))
}

fn connect_offer() -> Div {
    div().flex().flex_col().gap_1()
        .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("setup_phone_connect")))
        .child(tutorials::connect().self_start())
}

fn recheck_button(id: &'static str, cx: &mut Context<SetupWizard>) -> AnyElement {
    Button::new(id).outline().small().label(tr("setup_recheck")).on_click(cx.listener(|w, _, window, cx| w.retry(window, cx))).into_any_element()
}

/// O pulinho do mock (`pop`): o que chega cresce de 40% ao tamanho inteiro.
fn pop_scale(t: f32) -> f32 { 0.4 + 0.6 * t }

/// A entrada do mock (`.in`): sobe 8 px com fade pela curva do `PAGE_REVEAL`, o `n`-ésimo `TOOL_STAGGER` depois do anterior.
/// Bloco, não flex: quem embrulha cartão lado a lado põe o `flex` na chamada.
fn stagger_in(key: impl Into<ElementId>, n: usize, el: impl IntoElement, window: &mut Window, cx: &App) -> Div {
    let delay = n as u64 * motion::TOOL_STAGGER.as_millis() as u64;
    let t = motion::enter(key, motion::PAGE_REVEAL.after(delay), window, cx);
    div().relative().opacity(t).top(px(8. * (1. - t))).child(el)
}

/// Cartão que sobe 2 px sob o ponteiro (mock `.bo:hover`, `.nx:hover`); flex para o cartão de dentro esticar como antes.
fn lift(el: impl IntoElement, on: bool, cx: &App) -> Div {
    div().relative().flex().flex_1().when(on && !cx.reduce_motion(), |el| el.hover(|style| style.top(px(-2.)))).child(el)
}

/// O toque afunda 1 px (o `scale` do mock, que a GPUI não tem); com movimento reduzido, nada.
fn press(cx: &App) -> impl Fn(StyleRefinement) -> StyleRefinement + Copy + 'static {
    let reduce = cx.reduce_motion();
    move |style| if reduce { style } else { style.top(px(1.)) }
}

/// O halo da fase de agora (mock `nowGlow`): respira no tempo do `PULSE`, só com a janela em foco.
fn glow(slot: Div, key: SharedString, cx: &App) -> AnyElement {
    if cx.reduce_motion() || !chrome::window_active() { return slot.into_any_element(); }
    slot.with_animation(key, Animation::new(motion::PULSE).repeat(), |el, t| {
        let wave = motion::pulse_wave(t);
        el.shadow(vec![BoxShadow { color: theme::accent().opacity(0.18 - 0.1 * wave), offset: point(px(0.), px(0.)), blur_radius: px(0.),
            spread_radius: px(5. + 4. * wave), inset: false }])
    }).into_any_element()
}

/// O check que chega com pulinho num `slot` já pintado; `key` só desenhado enquanto feito, então pula a cada vez que fica feito.
fn popped_check(slot: Div, key: SharedString, icon: f32, color: Hsla, window: &mut Window, cx: &App) -> Div {
    slot.child(chrome::small_icon(IconName::Check, icon * popped(key, window, cx), color))
}

/// A escala do pulinho de quem acabou de ser desenhado: `key` só desenhado enquanto ligado, então pula a cada vez que liga.
fn popped(key: SharedString, window: &mut Window, cx: &App) -> f32 { pop_scale(motion::enter(key, motion::PAGE_TOGGLE, window, cx)) }

/// A marca redonda de uma fase (instalação e Connect): check com pulinho ao terminar e halo na de agora.
fn phase_mark(key: &str, spin: SharedString, status: Status, icon: IconName, window: &mut Window, cx: &App) -> AnyElement {
    let slot = div().size_9().flex_shrink_0().rounded_full().flex().items_center().justify_center();
    match status {
        Status::Done => popped_check(slot.bg(theme::success().opacity(0.14)), SharedString::from(format!("{key}-done")), 16., theme::success(), window, cx)
            .into_any_element(),
        Status::Doing => glow(slot.bg(theme::accent().opacity(0.14)).child(chrome::Spinner::new(spin, IconName::LoaderCircle, px(16.), theme::accent())),
            SharedString::from(format!("{key}-glow")), cx),
        Status::NeedsYou => slot.bg(theme::warning().opacity(0.14)).child(chrome::small_icon(IconName::CircleAlert, 16., theme::warning())).into_any_element(),
        Status::Pending => slot.border_1().border_color(theme::border()).child(chrome::small_icon(icon, 16., theme::faint())).into_any_element(),
    }
}

/// Quanto cada vídeo do carrossel fica na tela antes de trocar sozinho (o tempo do mock): é leitura, não curva de movimento.
pub(super) const SLIDE_EVERY: Duration = Duration::from_millis(4400);

/// O relógio das animações do assistente: tempo desde a primeira leitura. As contas recebem esse tempo, e os testes o dão.
pub(super) fn clock() -> Duration {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed()
}

/// Troca na batida só se o vídeo de agora já ficou meia volta: o escolhido à mão não some logo em seguida.
pub(super) fn slide_due(shown_at: Duration, now: Duration) -> bool { now.saturating_sub(shown_at) >= SLIDE_EVERY / 2 }

/// O anel da instalação indo do valor desenhado ao novo (`RING_FILL`), em vez de saltar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Tween { from: f32, to: f32, since: Option<Duration> }

impl Tween {
    pub(super) fn at(&self, now: Duration) -> f32 {
        let spec = motion::RING_FILL;
        self.since.map_or(self.to, |since| self.from + (self.to - self.from) * spec.ease(spec.raw_after(now.saturating_sub(since))))
    }

    pub(super) fn moving(&self, now: Duration) -> bool { self.since.is_some_and(|since| now.saturating_sub(since) < motion::RING_FILL.total()) }

    /// Alvo novo: anda de onde está desenhado agora; `still` (movimento reduzido) vai direto.
    pub(super) fn aim(&mut self, to: f32, now: Duration, still: bool) {
        if still { *self = Self { from: to, to, since: None }; return; }
        if (to - self.to).abs() < f32::EPSILON { return; }
        *self = Self { from: self.at(now), to, since: Some(now) };
    }
}

/// A festa do "Tudo pronto" toca uma vez só: na primeira vez que a tela aparece pronta, e nunca recomeça.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Celebration { since: Option<Duration> }

impl Celebration {
    pub(super) fn start(&mut self, ready: bool, now: Duration) -> Option<Duration> {
        if ready && self.since.is_none() { self.since = Some(now); }
        self.since
    }

    pub(super) fn since(&self) -> Option<Duration> { self.since }
}

/// O lado do desenho da festa; o ícone parado ocupa a mesma caixa, para a festa não empurrar o título ao começar.
const PARTY_SIDE: f32 = 72.;

/// As faíscas do mock `fim`: para onde cada uma voa, no desenho de 72 px.
const SPARKS: [(f32, f32); 7] = [(-46., -38.), (48., -30.), (-30., 44.), (40., 40.), (0., -56.), (-58., 6.), (58., 4.)];

/// Um quadro da festa: quanto do círculo e do check está desenhado, o voo de cada faísca no ar e o anel que sai.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Party { circle: f32, check: f32, sparks: [Option<f32>; 7], ping: Option<f32> }

impl Party {
    /// O desenho parado no fim: o que o movimento reduzido vê.
    pub(super) const STILL: Self = Self { circle: 1., check: 1., sparks: [None; 7], ping: None };

    /// As faíscas saem quando o círculo fecha; o anel, quando o check termina, e passa duas vezes.
    fn ping_after() -> Duration { motion::ONBOARDING_CHECK.total() }

    pub(super) fn over(elapsed: Duration) -> bool { elapsed >= Self::ping_after() + motion::PAGE_RING_PING * 2 }

    /// O quadro `elapsed` depois do começo da festa.
    pub(super) fn at(elapsed: Duration) -> Self {
        let eased = |spec: motion::Spec| spec.ease(spec.raw_after(elapsed));
        let base = motion::ONBOARDING_CIRCLE.duration().as_millis() as u64;
        let sparks = std::array::from_fn(|n| {
            let spec = motion::ASSISTANT_PING.after(base + n as u64 * motion::ASSISTANT_STEP_STAGGER);
            let raw = spec.raw_after(elapsed);
            (raw > 0. && raw < 1.).then(|| spec.ease(raw))
        });
        let ping = elapsed.checked_sub(Self::ping_after()).filter(|t| *t < motion::PAGE_RING_PING * 2).map(|t| {
            let phase = (t.as_secs_f32() / motion::PAGE_RING_PING.as_secs_f32()).fract();
            // O anel cresce e some nos primeiros 70% de cada passada, como o `ping` do mock.
            motion::ease_out((phase / 0.7).min(1.))
        });
        Self { circle: eased(motion::ONBOARDING_CIRCLE), check: eased(motion::ONBOARDING_CHECK), sparks, ping }
    }
}

/// O círculo e o check desenhados, as faíscas e o anel (mock `.cel-wrap`), num quadro já calculado.
fn party_mark(party: Party) -> Div {
    const SIDE: f32 = PARTY_SIDE;
    let colors = [theme::accent(), theme::success(), theme::warning(), theme::danger(), theme::text(), theme::success(), theme::accent()];
    div().relative().size(px(SIDE)).flex_shrink_0().child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let (center, unit, ok) = (bounds.center(), f32::from(bounds.size.width) / SIDE, theme::success());
        if let Some(t) = party.ping {
            let d = 60. * unit * (1. + 0.7 * t);
            window.paint_quad(outline(Bounds::centered_at(center, size(px(d), px(d))), ok.opacity(0.5 * (1. - t)), BorderStyle::Solid)
                .border_widths(px(2.)).corner_radii(px(d / 2.)));
        }
        for (&(x, y), (t, color)) in SPARKS.iter().zip(party.sparks.into_iter().zip(colors)) {
            let Some(t) = t else { continue };
            let at = point(center.x + px(x * unit * t), center.y + px(y * unit * t));
            window.paint_quad(fill(Bounds::centered_at(at, size(px(6. * unit), px(6. * unit))), color.opacity(1. - t)).corner_radii(px(2.)));
        }
        let r = 30. * unit;
        window.paint_quad(fill(Bounds::centered_at(center, size(px(2. * r), px(2. * r))), ok.opacity(0.12 * party.circle)).corner_radii(px(r)));
        chrome::paint_ring_on(bounds, 2. * r + 3.5 * unit, 3.5 * unit, transparent_black(), &[(0., party.circle, ok)], window);
        // O check do mock (24,37) → (32,45) → (48,28), traçado até `check`.
        chrome::paint_drawn_check(bounds.origin, unit, [(24., 37.), (32., 45.), (48., 28.)], 3.5 * unit, party.check, ok, window);
    }).absolute().inset_0())
}

impl SetupWizard {
    /// O aviso de login da Tailscale: o script pede o login ainda na preparação, então ele aparece em qualquer tela
    /// enquanto o link espera e a conta não conectou.
    fn login_notice(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let latest = self.runs.latest()?;
        let account_marked = self.runs.items(Step::Tailscale).iter().any(|i| i.id == "tailscale-conta" && i.state == State::Ok);
        if self.tailscale_running || account_marked { return None; }
        let url = latest.link("tailscale-login")?.to_owned();
        let mut actions = vec![Button::new("setup-tailscale-login-open").primary().small().icon(IconName::ExternalLink).label(tr("setup_tailscale_login"))
            .on_click(move |_, _, cx| cx.open_url(&url)).into_any_element()];
        // Passou o teto do script sem login: "Conferir de novo" roda o script de novo, só depois do FIM (a pendência não o para),
        // e seguir pelo Connect, sem a Tailscale, também está à mão.
        if self.runs.end().is_some() && latest.flags("tailscale-login") {
            actions.push(recheck_button("setup-tailscale-login-recheck", cx));
            actions.push(self.use_connect_button("setup-tailscale-login-connect", cx));
        }
        Some(callout("setup-tailscale-login", tr("setup_tailscale_login"), vec![tr("setup_tailscale_login_hint"), tr("setup_tailscale_any_account")], actions))
    }

    /// O HTTPS da conta desligado: o link que a Tailscale imprimiu (sem ele, a página de DNS da conta), com Abrir, Copiar e
    /// "Já fiz". Aparece em qualquer tela enquanto o script espera; no Windows o `tailscale serve` roda na instalação.
    fn https_notice(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let latest = self.runs.latest()?;
        let link = latest.link("tailscale-https").map(str::to_owned);
        let flagged = latest.flags("tailscale-https");
        let served = [Step::Install, Step::Tailscale].into_iter()
            .any(|step| self.runs.items(step).iter().any(|i| i.id == "tailscale-https" && i.state == State::Ok));
        if served || (link.is_none() && !flagged) { return None; }
        let ended = self.runs.end().is_some();
        let mut lines = match &link {
            Some(url) => vec![tr("setup_tailscale_https_link_lead"), url.clone()],
            None => vec![tr("setup_tailscale_https_lead"), tr("setup_tailscale_https_1"), tr("setup_tailscale_https_2")],
        };
        if self.https_ack && !ended { lines.push(tr("setup_tailscale_https_waiting")); }
        let open = link.clone().unwrap_or_else(|| TAILSCALE_DNS.to_owned());
        let mut actions = vec![Button::new("setup-tailscale-https-open").primary().small().icon(IconName::ExternalLink)
            .label(if link.is_some() { tr("setup_tailscale_https_open") } else { tr("setup_tailscale_open_settings") })
            .on_click(move |_, _, cx| cx.open_url(&open)).into_any_element()];
        if let Some(url) = link {
            actions.push(Button::new("setup-tailscale-https-copy").ghost().small().icon(IconName::Copy).label(tr("setup_phone_copy"))
                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))).into_any_element());
        }
        actions.push(Button::new("setup-tailscale-https-done").outline().small().label(tr("setup_tailscale_https_done"))
            .on_click(cx.listener(|w, _, window, cx| w.https_done(window, cx))).into_any_element());
        // Depois do fim, seguir sem a Tailscale também está à mão.
        if ended { actions.push(self.use_connect_button("setup-tailscale-https-connect", cx)); }
        Some(callout("setup-tailscale-https", tr("setup_tailscale_https_title"), lines, actions))
    }

    /// "Usar o Connect" dos avisos da Tailscale: o mesmo botão da frase da falha.
    fn use_connect_button(&self, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let handler = self.failure_handler(cx);
        Button::new(id).outline().small().label(Fix::UseConnect.label())
            .on_click(move |_, window, cx| handler(failure::FailureAction::Fix(Fix::UseConnect), window, cx)).into_any_element()
    }

    /// Nada novo há `STALL_AFTER`: o item parado, Esperar mais, Parar e, quando o script sabe seguir sem ele, Pular por agora.
    fn stall_notice(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.stall_shown || !self.is_running() || self.stopping.is_some() { return None; }
        let item = self.stalled_item().map(|i| if i.text.is_empty() { i.id.clone() } else { i.text.clone() })
            .unwrap_or_else(|| tr("setup_slow_item_generic"));
        let mut lines = vec![tr("setup_slow_lead").replace("{min}", &(STALL_AFTER.as_secs() / 60).to_string()).replace("{item}", &item)];
        let mut actions = vec![
            Button::new("setup-slow-wait").outline().small().label(tr("setup_slow_wait"))
                .on_click(cx.listener(|w, _, _, cx| w.wait_more(cx))).into_any_element(),
            Button::new("setup-slow-stop").outline().small().label(tr("setup_stop"))
                .on_click(cx.listener(|w, _, window, cx| w.stop_run(AfterStop::Fail { stalled: true }, window, cx))).into_any_element(),
        ];
        if let Some(skip) = self.skip_offer() {
            lines.push(match skip {
                Skip::Outside => tr("setup_slow_skip_outside"),
                Skip::Agent(id) => tr("setup_slow_skip_agent").replace("{agente}", agent_name(id)),
            });
            actions.push(Button::new("setup-slow-skip").outline().small().label(tr("setup_slow_skip"))
                .on_click(cx.listener(|w, _, window, cx| w.skip_stalled(window, cx))).into_any_element());
        }
        Some(callout("setup-slow", tr("setup_slow_title"), lines, actions))
    }

    /// Reaberto com o script ainda rodando: acompanhar daqui ou parar e voltar à tela 1 com as escolhas livres.
    fn resume_notice(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.resume_choice || !self.is_running() || self.stopping.is_some() { return None; }
        Some(callout("setup-resume", tr("setup_resume_title"), vec![tr("setup_resume_lead")], vec![
            Button::new("setup-resume-follow").primary().small().label(tr("setup_resume_follow"))
                .on_click(cx.listener(|w, _, _, cx| { w.resume_choice = false; cx.notify(); })).into_any_element(),
            Button::new("setup-resume-restart").outline().small().label(tr("setup_resume_restart"))
                .on_click(cx.listener(|w, _, window, cx| w.stop_run(AfterStop::Restart, window, cx))).into_any_element(),
        ]))
    }

    fn failure_handler(&self, cx: &mut Context<Self>) -> OnFailureAction {
        let this = cx.entity().downgrade();
        Rc::new(move |action, window, cx| { let _ = this.update(cx, |w, cx| w.failure_action(action, window, cx)); })
    }

    fn panel_view(&self) -> PanelView<'_> {
        let agent = self.agent.as_ref().map(|run| AgentPanel { agent: run.agent, phase: &run.phase,
            explanation: run.transcript.explanation.as_deref(), activity: &run.transcript.lines,
            notes: run.restored.as_ref().map(|r| report::restore_notes(r.head_moved.as_ref(), &r.errors, run.timed_out)).unwrap_or_default(),
            not_stopped: run.not_stopped });
        // O aviso da correção só aparece depois que o envio dela saiu de verdade.
        let fix_sent = self.fix_sent.is_some_and(|id| self.outbox.items.iter().any(|(n, state, _)| *n == id && *state == SendState::Sent));
        // Sem internet o agente também não roda: a oferta só daria um erro de API. Com o elevado do Windows vivo, a
        // reconferência dele não teria como rodar.
        let offline = self.failure.as_ref().is_some_and(|f| f.code.as_deref() == Some("sem-internet"));
        PanelView { report: self.report.as_deref(), send: self.send, report_open: self.report_open, locked: self.report_about.is_none(), refreshing: self.refreshing,
            agents: if offline || self.elevated.is_some() { &[] } else { &self.agents_ready }, agent, fix_sent }
    }

    /// A abertura desfez um conserto que o app interrompeu ao cair: diz quais arquivos voltaram, nunca calado.
    fn recovered_notice(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let recovery = self.recovered.as_ref()?;
        let restored = &recovery.restored;
        let failed = !restored.errors.is_empty();
        let mut lines: Vec<String> = Vec::new();
        match &recovery.offer {
            Some(Ok(files)) => lines.push(tr("setup_agent_recover_offer").replace("{arquivos}", &files.join(", "))),
            Some(Err(why)) => lines.push(tr("setup_agent_recover_offer_unknown").replace("{erro}", why)),
            None if recovery.skipped => lines.push(tr("setup_agent_recover_skipped")),
            None => {}
        }
        if !restored.changed.is_empty() { lines.push(tr("setup_agent_recovered").replace("{arquivos}", &restored.changed.join(", "))); }
        // O que não voltou fica listado (`restore_notes`), e fechar o aviso pára as tentativas sozinhas.
        if failed { lines.push(tr("setup_agent_recover_failed")); }
        lines.extend(report::restore_notes(restored.head_moved.as_ref(), &restored.errors, false));
        if recovery.not_stopped { lines.push(tr("setup_agent_not_stopped")); }
        let title = if failed { tr("setup_agent_recover_failed_title") }
            else if recovery.skipped { tr("setup_agent_recover_skipped_title") } else { tr("setup_agent_recovered_title") };
        let close = Button::new("setup-agent-recovered-close").ghost().small().label(tr("close"))
            .on_click(cx.listener(|w, _, _, cx| w.dismiss_recovered(cx)));
        // Com um agente novo chamado, a anotação já é a dele: o botão sumiria com o conserto errado.
        let undo = (recovery.offer.is_some() && self.agent.is_none()).then(|| Button::new("setup-agent-undo-anyway").outline().small()
            .label(tr("setup_agent_recover_undo")).on_click(cx.listener(|w, _, _, cx| w.undo_anyway(cx))).into_any_element());
        Some(callout("setup-agent-recovered", title, lines, undo.into_iter().chain([close.into_any_element()]).collect()))
    }

    fn render_details(&self, id: &'static str, show: String, cx: &mut Context<Self>) -> Div {
        // Com a falha na tela, "Ver detalhes" mora no painel dela.
        if self.failure.as_ref().is_some_and(|f| f.screen == self.viewing) { return div(); }
        let lines: Vec<String> = self.runs.latest().map(|p| p.lines().cloned().collect()).unwrap_or_default();
        failure::details(id, self.details_open, &lines, show, cx.listener(|w, _, _, cx| { w.details_open = !w.details_open; cx.notify(); }))
    }

    /// A etapa à vista na lateral e quantas são: o "n de total" do topo e do rodapé.
    fn step_position(&self) -> (usize, usize) {
        let steps = flow::steps(self.access);
        (steps.iter().position(|s| *s == self.viewing.step()).unwrap_or(0), steps.len())
    }

    fn render_side(&self, cx: &mut Context<Self>) -> Div {
        let view = self.view();
        let list = flow::steps(self.access);
        let (viewing, _) = self.step_position();
        let items: Vec<StepperItem> = list.iter().map(|step| {
            let status = flow::status(*step, &view);
            let (label, sub) = step_names(*step, self.access);
            // O estado vai em palavra além do ícone: cor nunca sozinha.
            let sub = match status {
                Status::NeedsYou => tr("setup_state_needs_you"),
                Status::Doing if *step != self.viewing.step() => tr("setup_state_doing"),
                _ => sub,
            };
            StepperItem::new().disabled(!flow::reachable(list, *step, &view))
                .when_some(status_icon(status), |item, icon| item.icon(icon))
                .child(div().flex().flex_col().gap_0p5()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
                    .child(div().text_xs().text_color(if status == Status::NeedsYou { theme::warning_text() } else { theme::muted() }).child(sub)))
        }).collect();
        let this = cx.entity().downgrade();
        div().w_64().flex_shrink_0().h_full().flex().flex_col().gap_6().px_4().py_6().border_r_1().border_color(theme::border())
            .child(div().flex().items_center().gap_3().px_2()
                .child(svg().path(crate::HANGAR_MARK).size_8().text_color(theme::text()))
                .child(div().flex().flex_col()
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Hangar"))
                    .child(div().text_xs().text_color(theme::faint()).child(tr("setup_brand")))))
            .child(Stepper::new("setup-steps").vertical().selected_index(viewing).items(items).on_click(move |ix, _, cx| {
                let Some(step) = list.get(*ix).copied() else { return };
                let _ = this.update(cx, |w, cx| if flow::reachable(list, step, &w.view()) { w.go_step(step, cx) });
            }))
            .child(div().mt_auto().flex().flex_col().gap_3()
                // Fechar no meio não perde nada: reabrir o app retoma pelo `state.json`.
                .child(div().id("setup-close-note").flex().flex_col().gap_1().p_3().rounded_lg().border_1().border_color(theme::border()).bg(theme::boxed())
                    .child(div().flex().items_center().gap_2().text_xs().font_weight(FontWeight::SEMIBOLD)
                        .child(chrome::small_icon(IconName::ShieldCheck, 13., theme::text())).child(tr("setup_close_any_time")))
                    .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("setup_close_any_time_hint"))))
                // Versão numa linha própria: na mesma linha do "Fechar" ela não encolhe e encosta no botão.
                .child(div().pt_3().border_t_1().border_color(theme::border()).flex().flex_col().items_start().gap_2()
                    .child(div().text_xs().font_family(theme::MONO).text_color(theme::faint())
                        .child(format!("v{} · {}-{}", crate::update::CURRENT, std::env::consts::OS, std::env::consts::ARCH)))
                    .child(Button::new("setup-close").ghost().xsmall().label(tr("setup_close")).on_click(cx.listener(|w, _, window, cx| w.close(window, cx))))))
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> Div {
        let view = self.view();
        let (ix, total) = self.step_position();
        let mut meta = if flow::status(Screen::Done, &view) == Status::Done { tr("setup_footer_finished") }
            else { tr("setup_footer_meta").replace("{n}", &(ix + 1).to_string()).replace("{total}", &total.to_string()) };
        if matches!(self.viewing, Screen::Choices(_)) { meta = format!("{meta} · {}", tr("setup_step_choices")); }
        let pct = (ix + 1) as f32 * 100. / total as f32;
        // Depois de uma falha ou de parar, o resumo roda de novo: basta um agente e nada segurando a trava.
        let again = self.viewing == Screen::Choices(Question::Summary) && self.failure.is_some();
        let enabled = if again { !self.agents.is_empty() && !self.retry_blocked() } else { flow::primary_enabled(self.viewing, &view, self.can_start(cx)) };
        let stoppable = self.is_running() && self.active_run().is_some();
        let stopping = self.stopping.is_some();
        let label = match flow::primary(self.viewing, self.started && self.failure.is_none()) {
            Primary::Start => tr("setup_install_now"), Primary::Continue => tr("setup_continue"),
            Primary::PhoneConnected => tr("setup_phone_done"), Primary::OpenHangar => tr("setup_open_hangar"),
        };
        let first = flow::screens(self.access).first() == Some(&self.viewing);
        let press = press(cx);
        div().flex().items_center().gap_4().px_6().py_3().border_t_1().border_color(theme::border())
            .child(div().flex_1().min_w_0().flex().items_center().gap_3()
                .child(div().w_32().child(Bar::new("setup-progress").value(pct).accessibility_label(meta.clone())))
                .child(div().text_xs().text_color(theme::faint()).child(meta)))
            .when(!first, |el| el.child(Button::new("setup-back").ghost().label(tr("setup_back")).active(press).on_click(cx.listener(|w, _, _, cx| w.back(cx)))))
            .when(stoppable, |el| el.child(Button::new("setup-stop").outline().label(if stopping { tr("setup_stopping") } else { tr("setup_stop") })
                .disabled(stopping).on_click(cx.listener(|w, _, window, cx| { let stalled = w.stall_shown; w.stop_run(AfterStop::Fail { stalled }, window, cx) }))))
            .when(self.viewing == Screen::Phone, |el| el.child(Button::new("setup-phone-skip").outline().label(tr("setup_phone_skip")).disabled(!enabled)
                .on_click(cx.listener(|w, _, _, cx| w.finish_phone(PhoneOutcome::Skipped, cx)))))
            .child(Button::new("setup-primary").primary().label(label).disabled(!enabled).active(press).on_click(cx.listener(|w, _, window, cx| w.press_primary(window, cx))))
    }

    /// O título e a explicação da tela; os do Connect e do celular pela conta mudam conforme ele anda.
    fn copy_now(&self) -> (String, String) {
        match self.viewing {
            Screen::Outside if self.access == Access::Connect => match self.connect_view() {
                ConnectView::Linking(_) => (tr("setup_connect_title_linking"), tr("setup_connect_lead_linking")),
                ConnectView::Ready => (tr("setup_connect_title_ready"), tr("setup_connect_lead_ready")),
                _ => screen_copy(self.viewing, self.access),
            },
            Screen::Phone if phone::by_account(self.access, self.link.ready()) => (tr("setup_phone_account_title"), tr("setup_phone_account_lead")),
            screen => screen_copy(screen, self.access),
        }
    }

    fn render_screen(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (ix, total) = self.step_position();
        let eyebrow = tr("setup_footer_meta").replace("{n}", &(ix + 1).to_string()).replace("{total}", &total.to_string());
        let failed_here = self.failure.as_ref().filter(|f| f.screen == self.viewing);
        let head = match self.viewing {
            // Com a falha na tela, o topo diz que dá para resolver; o que travou vem na caixa logo abaixo.
            _ if failed_here.is_some() => header(eyebrow, tr("setup_failure_heading"), tr("setup_failure_lead")),
            Screen::Choices(question) => { let (title, lead) = screen_copy(self.viewing, self.access); question_header(question, title, lead) }
            Screen::Install => self.install_header(eyebrow),
            Screen::Done => self.done_header(window, cx),
            _ => { let (title, lead) = self.copy_now(); header(eyebrow, title, lead) }
        };
        let busy = self.agent.as_ref().is_some_and(|run| run.busy());
        let failure = failed_here.map(|f| {
            let mut lines: Vec<String> = self.runs.latest().map(|p| p.lines().cloned().collect()).unwrap_or_default();
            // Cada comando do agente aparece em "Ver detalhes" (spec), depois da saída do script.
            if let Some(run) = &self.agent {
                lines.push(format!("— {} —", run.agent.name()));
                lines.extend(run.transcript.lines.iter().cloned());
            }
            // Agente trabalhando: os botões da frase somem, nada sobe na pasta que ele edita.
            let shown = if busy { Failure { fixes: Vec::new(), ..f.clone() } } else { f.clone() };
            failure::failure_panel(&shown, self.details_open, &lines, &self.panel_view(), self.failure_handler(cx))
        });
        // Na instalação a falha toma o lugar das fases (mock); nas outras etapas o corpo fica, para trocar a escolha ali.
        let body = match self.viewing {
            Screen::Install if failure.is_some() => div(),
            Screen::Choices(Question::Agents) => self.render_agents(window, cx),
            Screen::Choices(Question::Access) => self.render_access(window, cx),
            Screen::Choices(Question::Summary) => self.render_summary(cx),
            Screen::Install => self.render_install(window, cx),
            Screen::Outside if self.access == Access::Tailscale => self.render_tailscale(cx),
            Screen::Outside => self.render_connect(window, cx),
            Screen::Phone => self.render_phone(cx),
            Screen::Done => self.render_done(window, cx),
        };
        // Na etapa da Tailscale os avisos já vêm no corpo; nas outras eles sobem enquanto o script espera o login ou o HTTPS.
        let waiting_here = !(self.viewing == Screen::Outside && self.access == Access::Tailscale) && self.runs.end().is_none();
        let login = waiting_here.then(|| self.login_notice(cx)).flatten();
        let https = waiting_here.then(|| self.https_notice(cx)).flatten();
        let stall = self.stall_notice(cx);
        let resume = self.resume_notice(cx);
        // A reconferência roda nas telas do script, sem o painel da falha: o andamento do agente sobe junto.
        let rechecking = (failure.is_none() && self.agent.as_ref().is_some_and(|run| run.phase == AgentPhase::Rechecking))
            .then(|| failure::agent_block(&self.panel_view(), self.failure_handler(cx))).flatten();
        // O envio continua visível depois de sair da falha, até sair ou a pessoa fechar o aviso.
        let outbox = failure::outbox_lines(&self.outbox, self.failure_handler(cx));
        let recovered = self.recovered_notice(cx);
        // O envio fica no alto: depois de "Tentar de novo" a falha nova pode ser idêntica, e a linha é o sinal de que algo saiu.
        div().flex().flex_col().gap_6().child(head).children(outbox).children(recovered).children(resume).children(stall).children(failure)
            .children(rechecking).children(login).children(https).child(body)
    }

    /// O anel com a porcentagem ao lado do título e do tempo que falta (mock `.hero`).
    fn install_header(&self, eyebrow: String) -> Div {
        let view = self.view();
        // O anel e o número andam juntos até a porcentagem nova (`step_motion` acerta o alvo).
        let shown = self.ring.at(clock());
        div().flex().items_center().gap_5()
            .child(div().id("setup-ring").relative().size(px(76.)).flex_shrink_0()
                .child(chrome::progress_ring("setup-ring-arc", Some(shown), 76., 6., true))
                .child(div().absolute().inset_0().flex().items_center().justify_center().text_base().font_weight(FontWeight::SEMIBOLD)
                    .font_family(theme::MONO).child(format!("{}%", (shown * 100.).round() as u32))))
            .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                .child(div().text_xs().font_family(theme::MONO).text_color(theme::accent_text()).child(eyebrow))
                .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(tr("setup_install_title")))
                .child(div().id("setup-eta").role(Role::Status).text_sm().text_color(theme::muted()).whitespace_normal().child(self.eta_text(&view))))
    }

    /// Pela média das fases que já terminaram; antes da primeira, a estimativa da lateral.
    fn eta_text(&self, view: &flow::View) -> String {
        if matches!(self.runs.end(), Some(End::Ok | End::Pending)) { return tr("setup_install_eta_done"); }
        if !self.started { return tr("setup_install_waiting"); }
        let left = self.install_since.and_then(|since| std::time::SystemTime::now().duration_since(since).ok())
            .and_then(|elapsed| flow::remaining(elapsed, flow::phases_over(view), flow::PHASES.len()));
        match left {
            None => tr("setup_install_eta_starting"),
            Some(left) if left.as_secs() <= 60 => tr("setup_install_eta_last"),
            Some(left) => tr("setup_install_eta_minutes").replace("{min}", &left.as_secs().div_ceil(60).to_string()),
        }
    }

    fn agent_tile(&self, id: &'static str, name: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Button {
        let on = self.agents.contains(&id);
        let (state, color) = if self.installed.contains(&id) { (tr("setup_agent_installed"), theme::success_text()) }
            else { (tr("setup_agent_will_install"), theme::faint()) };
        self.choice_tile(SharedString::from(format!("setup-agent-{id}")), on, format!("{name}: {state}"), cx).w_full().p_4()
            .child(div().w_full().flex().flex_col().items_start().gap_3()
                .child(div().w_full().flex().items_center().justify_between()
                    .child(chrome::provider_glyph(id, 32.))
                    // A caixinha marcada chega com pulinho (mock `.bo.on .ck2`), cada vez que a escolha liga.
                    .child(if on {
                        let pop = popped(SharedString::from(format!("setup-agent-check-{id}")), window, cx);
                        div().size_5().flex().items_center().justify_center()
                            .child(div().size(px(20. * pop)).rounded_md().bg(theme::accent()).flex().items_center().justify_center()
                                .child(chrome::small_icon(IconName::Check, 12. * pop, theme::background()))).into_any_element()
                    } else { div().size_5().rounded_md().border_1().border_color(theme::border()).into_any_element() }))
                .child(div().flex().items_center().gap_2().text_base().font_weight(FontWeight::SEMIBOLD).child(name)
                    .when(id == "claude", |el| el.child(div().px_1p5().rounded_md().bg(theme::accent().opacity(0.14)).text_xs()
                        .font_weight(FontWeight::MEDIUM).text_color(theme::accent_text()).child(tr("setup_agents_default")))))
                .child(div().text_xs().text_color(color).child(state)))
            .on_click(cx.listener(move |w, _, _, cx| w.toggle_agent(id, cx)))
    }

    /// O cartão de uma escolha (mock `.bo`): fundo de destaque quando marcado, travado quando as escolhas já não mudam.
    fn choice_tile(&self, id: impl Into<ElementId>, on: bool, label: String, cx: &mut Context<Self>) -> Button {
        Button::new(id)
            .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { theme::boxed() }).foreground(theme::text())
                .hover(theme::hover()).active(theme::hover()))
            .h_auto().rounded_lg().toggled(on).disabled(!self.choices_editable()).active(press(cx)).accessibility_label(label)
    }

    fn access_tile(&self, id: &'static str, access: Access, icon: IconName, title: String, desc: String, window: &mut Window,
        cx: &mut Context<Self>) -> Button {
        // "Em casa e fora de casa" vale para o Connect e para a Tailscale: tocar nele de novo não troca a forma escolhida.
        let on = (self.access == Access::Home) == (access == Access::Home);
        let pop = if on { popped(SharedString::from(format!("{id}-pop")), window, cx) } else { 1. };
        self.choice_tile(id, on, format!("{title}. {desc}"), cx).flex_1().p_5()
            .child(div().w_full().flex().flex_col().items_start().gap_2()
                .child(div().size_10().rounded_lg().bg(theme::inset()).flex().items_center().justify_center()
                    .child(chrome::small_icon(icon, 20. * pop, if on { theme::accent_text() } else { theme::muted() })))
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(desc)))
            .on_click(cx.listener(move |w, _, _, cx| {
                let keep = access != Access::Home && w.access != Access::Home;
                w.set_access(if keep { w.access } else { access }, cx);
            }))
    }

    /// Fora de casa: por onde (o Connect, padrão, ou a Tailscale) e o atalho para trocar.
    fn access_way(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let tailscale = self.access == Access::Tailscale;
        let mark = if tailscale { chrome::small_icon(IconName::ShieldCheck, 18., theme::accent_text()).into_any_element() }
            else { connect::connect_mark("setup-access-connect", 22., false, true) };
        let (title, desc) = if tailscale { (tr("setup_access_by_tailscale"), tr("setup_access_by_tailscale_desc")) }
            else { (tr("setup_access_by_connect"), tr("setup_access_by_connect_desc")) };
        let other = if tailscale { Access::Connect } else { Access::Tailscale };
        div().id("setup-access-way").flex().items_center().gap_3().p_4().rounded_lg().border_1().border_color(theme::border()).bg(theme::boxed())
            .child(div().size_9().flex_shrink_0().rounded_lg().bg(theme::inset()).flex().items_center().justify_center().child(mark))
            .child(div().flex_1().min_w_0().flex().flex_col().gap_0p5()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(desc)))
            .child(Button::new("setup-access-switch").ghost().small().disabled(!self.choices_editable())
                .label(if tailscale { tr("setup_fix_use_connect") } else { tr("setup_access_use_tailscale") })
                .on_click(cx.listener(move |w, _, _, cx| w.set_access(other, cx))))
    }

    fn render_password(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let title = tr("setup_password_title");
        let (body, action) = match self.password_mode {
            PasswordMode::Keep => (muted_text(tr("setup_password_kept_hint")), None),
            PasswordMode::Generate => (muted_text(tr("setup_password_generated_hint")),
                Some(Button::new("setup-password-choose").ghost().small().label(tr("setup_password_choose")).disabled(self.started)
                    .on_click(cx.listener(|w, _, _, cx| w.set_password_mode(PasswordMode::Choose, cx))).into_any_element())),
            PasswordMode::Choose => {
                // O aviso só aparece depois de começar a digitar: campo vazio não é erro ainda.
                let typed = !self.password.read(cx).value().is_empty();
                let problem = self.password_problem(cx).filter(|_| typed);
                // Depois de começar a senha já foi ao script: editar aqui mostraria uma senha que não é a instalada.
                let started = self.started;
                let field = |label: String, input: &Entity<InputState>| div().flex_1().flex().flex_col().gap_1()
                    .child(div().text_xs().text_color(theme::muted()).child(label.clone())).child(Input::new(input).disabled(started).aria_label(label));
                let body = div().flex().flex_col().gap_2()
                    .child(div().flex().gap_3().child(field(tr("setup_password_field"), &self.password)).child(field(tr("setup_password_confirm"), &self.confirm)))
                    .when_some(problem, |el, problem| el.child(div().id("setup-password-problem").role(Role::Alert).text_sm().text_color(theme::warning_text())
                        .child(match problem {
                            PasswordProblem::Short => tr("setup_password_short"),
                            PasswordProblem::Forbidden => tr("setup_password_forbidden"),
                            PasswordProblem::Mismatch => tr("setup_password_mismatch"),
                        })));
                (body.into_any_element(), Some(Button::new("setup-password-generate").ghost().small().label(tr("setup_password_generate"))
                    .disabled(self.started).on_click(cx.listener(|w, _, _, cx| w.set_password_mode(PasswordMode::Generate, cx))).into_any_element()))
            }
        };
        summary_row("setup-summary-password", IconName::KeyRound, title, body, action)
    }

    fn render_precheck_summary(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        match &self.precheck {
            None => Some(muted_line("setup-checking", true, tr("setup_check_running")).into_any_element()),
            Some(rows) if precheck::blocked(rows) => Some(div().id("setup-blocked").role(Role::Alert).flex().flex_col().gap_2()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::warning_text()).child(tr("setup_check_blocked")))
                .child(card(rows.iter().filter(|r| r.blocking).map(check_row).collect()))
                .child(div().child(Button::new("setup-recheck").outline().small().label(tr("setup_check_again"))
                    .on_click(cx.listener(|w, _, window, cx| w.recheck(window, cx)))))
                .into_any_element()),
            Some(rows) if precheck::needs_git(rows) => Some(muted_line("setup-git-note", false, tr("setup_check_git_missing")).into_any_element()),
            Some(_) => None,
        }
    }

    fn render_agents(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let editable = self.choices_editable();
        let tiles: Vec<Div> = AGENTS.iter().enumerate().map(|(n, &(id, name))| {
            let tile = self.agent_tile(id, name, window, cx);
            stagger_in(SharedString::from(format!("setup-in-agent-{id}")), n, lift(tile, editable, cx), window, cx).flex()
        }).collect();
        div().flex().flex_col().gap_4()
            .child(div().grid().grid_cols(3).gap_3().children(tiles))
            .when(self.agents.is_empty(), |el| el.child(div().id("setup-agents-need").role(Role::Alert).text_sm().text_color(theme::warning_text())
                .child(tr("setup_agents_need"))))
            .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("setup_agents_account")))
    }

    fn render_access(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let editable = self.choices_editable();
        let home = self.access_tile("setup-access-home", Access::Home, IconName::Wifi, tr("setup_access_home"), tr("setup_access_home_desc"), window, cx);
        let away = self.access_tile("setup-access-outside", Access::Connect, IconName::Globe, tr("setup_access_outside"), tr("setup_access_outside_desc"),
            window, cx);
        let home = stagger_in("setup-in-access-home", 0, lift(home, editable, cx), window, cx).flex().flex_1();
        let away = stagger_in("setup-in-access-outside", 1, lift(away, editable, cx), window, cx).flex().flex_1();
        let way = (self.access != Access::Home).then(|| stagger_in("setup-in-access-way", 2, self.access_way(cx), window, cx));
        div().flex().flex_col().gap_4()
            .child(div().flex().gap_3().child(home).child(away))
            .children(way)
    }

    fn change_button(&self, id: &'static str, question: Question, cx: &mut Context<Self>) -> AnyElement {
        Button::new(id).ghost().small().label(tr("setup_summary_change")).disabled(!self.choices_editable())
            .on_click(cx.listener(move |w, _, _, cx| w.go(Screen::Choices(question), cx))).into_any_element()
    }

    /// O resumo antes de "Instalar agora": as escolhas com "Mudar", a senha, o que vai acontecer e a conferência prévia.
    fn render_summary(&self, cx: &mut Context<Self>) -> Div {
        let chips = div().flex().flex_wrap().gap_1p5().children(self.agents.iter().map(|&id| div().flex().items_center().gap_1p5().px_2().py_0p5()
            .rounded_md().bg(theme::inset()).text_xs().child(chrome::provider_glyph(id, 14.)).child(agent_name(id))));
        let (access_title, access_way) = match self.access {
            Access::Home => (tr("setup_access_home"), tr("setup_access_home_desc")),
            Access::Connect => (tr("setup_access_outside"), tr("setup_access_by_connect")),
            Access::Tailscale => (tr("setup_access_outside"), tr("setup_access_by_tailscale")),
        };
        let to_install: Vec<&str> = self.agents.iter().filter(|a| !self.installed.contains(a)).map(|&a| agent_name(a)).collect();
        let what = if to_install.is_empty() { tr("setup_summary_what") } else { tr("setup_summary_what_agents").replace("{agentes}", &to_install.join(", ")) };
        let what = div().flex().flex_col().gap_1().child(muted_text(what))
            .when(cfg!(windows), |el| el.child(muted_text(tr("setup_prepare_uac"))));
        let rows = vec![
            summary_row("setup-summary-agents", IconName::Sparkles, tr("setup_summary_agents"), chips.into_any_element(),
                Some(self.change_button("setup-summary-agents-change", Question::Agents, cx))),
            summary_row("setup-summary-access", if self.access == Access::Home { IconName::Wifi } else { IconName::Globe }, access_title,
                muted_text(access_way), Some(self.change_button("setup-summary-access-change", Question::Access, cx))),
            self.render_password(cx),
            summary_row("setup-summary-what", IconName::Download, tr("setup_summary_what_title"), what.into_any_element(), None),
        ];
        div().flex().flex_col().gap_4().child(card(rows)).children(self.render_precheck_summary(cx))
    }

    /// Só o que ainda anda ou deu errado depois do script: o que passou não aparece.
    fn app_rows(&self, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let mut rows = Vec::new();
        match &self.app_copy {
            Some(AppCopy::Done) => {}
            Some(AppCopy::Skipped) => rows.push(row("app-copy", RowMark::Warn, tr("setup_app_copy"), Some(tr("setup_app_copy_skipped")), None)),
            Some(AppCopy::Failed(why)) => rows.push(row("app-copy", RowMark::Failed, tr("setup_app_copy"), Some(tr("setup_app_copy_failed").replace("{erro}", why)),
                Some(Button::new("setup-app-copy-retry").outline().small().label(tr("setup_retry"))
                    .on_click(cx.listener(|w, _, _, cx| w.copy_app(cx))).into_any_element()))),
            None if self.finished => rows.push(row("app-copy", RowMark::Doing, tr("setup_app_copy"), None, None)),
            None => {}
        }
        if let Some(Err(why)) = &self.connection { rows.push(row("connection", RowMark::Warn, tr("setup_connection"), Some(why.clone()), None)); }
        rows
    }

    /// Uma fase da instalação (mock `.ph`): a marca do estado, o nome, a linha do que anda e o que pede a pessoa.
    fn phase_row(&self, phase: Phase, view: &flow::View, window: &mut Window, cx: &App) -> Stateful<Div> {
        let status = flow::phase_status(phase, view);
        let (icon, title, doing, done) = phase_copy(phase);
        let items = self.runs.placed(Place::Phase(phase));
        let agents = if phase == Phase::Agents { flow::agent_states(view) } else { Vec::new() };
        let sub = match status {
            Status::Done => done,
            Status::NeedsYou => tr("setup_state_needs_you"),
            Status::Doing if phase == Phase::Prepare && self.preparing.is_some() => self.preparing.clone().unwrap_or(doing),
            Status::Doing if phase == Phase::Agents => {
                let ready = agents.iter().filter(|(_, state)| *state == State::Ok).count();
                tr("setup_phase_agents_count").replace("{n}", &ready.to_string()).replace("{total}", &agents.len().to_string())
            }
            Status::Doing => items.iter().rev().find(|i| i.state == State::Doing).map(|i| if i.text.is_empty() { i.id.clone() } else { i.text.clone() })
                .unwrap_or(doing),
            Status::Pending => doing,
        };
        let mark = phase_mark(&format!("setup-phase-mark-{phase:?}"), SharedString::from(format!("setup-phase-spin-{phase:?}")), status, icon, window, cx);
        // A fase de agora leva o brilho do título que roda (`TOOL_SHIMMER`); parado, o título comum.
        let title: AnyElement = if status == Status::Doing && !cx.reduce_motion() {
            div().h(px(20.)).child(chrome::Shimmer::new(SharedString::from(format!("setup-phase-shimmer-{phase:?}")), SharedString::from(title))
                .with_style(chrome::ShimmerStyle { accent: false, size: 14., weight: FontWeight::SEMIBOLD })).into_any_element()
        } else {
            div().text_sm().font_weight(if status == Status::Doing { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(if status == Status::Pending { theme::muted() } else { theme::text() }).child(title).into_any_element()
        };
        // Item que pede a pessoa fica à vista na fase: o botão das Configurações do Windows mora nele.
        let asks: Vec<Stateful<Div>> = items.iter().filter(|i| phase != Phase::Agents && matches!(i.state, State::Pending | State::Failed))
            .map(item_row).collect();
        div().id(SharedString::from(format!("setup-phase-{phase:?}"))).flex().items_start().gap_3().py_2()
            .child(mark)
            .child(div().flex_1().min_w_0().flex().flex_col().gap_1().pt_1()
                .child(title)
                .child(div().text_xs().text_color(if status == Status::NeedsYou { theme::warning_text() } else { theme::muted() }).whitespace_normal().child(sub))
                .when(phase == Phase::Agents, |el| el.child(self.agent_cards(&agents, window, cx)))
                .when(!asks.is_empty(), |el| el.child(card(asks))))
    }

    /// Os cartões da fase dos assistentes, um por agente, com o ícone e o estado em palavra. Trocando de estado, a palavra
    /// nova entra com fade, o pronto chega com pulinho e o que instala ganha a borda mais forte (mock `.agc.now`).
    fn agent_cards(&self, agents: &[(&'static str, State)], window: &mut Window, cx: &App) -> Div {
        div().flex().flex_wrap().gap_2().pt_1().children(agents.iter().map(|&(id, state)| {
            let warn = matches!(state, State::Pending | State::Failed);
            let shown = motion::enter(SharedString::from(format!("setup-agent-card-state-{id}-{state:?}")), motion::WORKING, window, cx);
            let mark = match state {
                State::Ok => {
                    let slot = div().size_5().flex_shrink_0().rounded_full().flex().items_center().justify_center().bg(theme::success().opacity(0.12));
                    popped_check(slot, SharedString::from(format!("setup-agent-card-ok-{id}")), 12., theme::success(), window, cx).into_any_element()
                }
                _ => row_mark(&format!("agent-{id}"), state.into()),
            };
            div().id(SharedString::from(format!("setup-agent-card-{id}"))).flex().items_center().gap_2().px_3().py_2().rounded_lg().border_1()
                .border_color(if state == State::Doing { theme::border_strong() } else { theme::border() }).bg(theme::boxed())
                .child(chrome::provider_glyph(id, 20.))
                .child(div().flex().flex_col()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(agent_name(id)))
                    .child(div().text_xs().opacity(shown).text_color(if warn { theme::warning_text() } else { theme::muted() }).child(state_label(state))))
                .child(mark)
        }).collect::<Vec<_>>())
    }

    /// Os três vídeos, um por vez, com as bolinhas que trocam; o vídeo e a legenda novos entram com fade, e a troca sozinha é
    /// do `auto_slide` do assistente.
    fn carousel(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let slide = self.slide % 3;
        let captions = [tr("setup_video_chat"), tr("setup_video_connect"), tr("setup_video_install")];
        let tile = tutorials::setup_video(slide);
        let shown = motion::enter(SharedString::from(format!("setup-slide-in-{slide}")), motion::PAGE_REVEAL, window, cx);
        div().w(rems(19.)).flex_shrink_0().flex().flex_col().gap_2()
            .child(div().text_xs().font_family(theme::MONO).text_color(theme::faint()).child(tr("setup_videos_title")))
            .child(div().opacity(shown).flex().flex_col().gap_2().child(tile)
                .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(captions[slide].clone())))
            .child(div().flex().items_center().gap_1().children((0..3).map(|ix| Button::new(SharedString::from(format!("setup-slide-{ix}"))).ghost().xsmall()
                .toggled(ix == slide).accessibility_label(tr("setup_videos_slide").replace("{n}", &(ix + 1).to_string()))
                .child(div().size_2().rounded_full().bg(if ix == slide { theme::accent() } else { theme::border() }))
                .on_click(cx.listener(move |w, _, _, cx| w.set_slide(ix, cx))))))
    }

    /// A instalação em quatro fases (mock `instLive`); a lista de itens e a saída crua ficam em "Ver o que está rodando".
    fn render_install(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let view = self.view();
        let phases: Vec<Stateful<Div>> = flow::PHASES.iter().map(|phase| self.phase_row(*phase, &view, window, cx)).collect();
        // A lista só existe com "Ver o que está rodando" aberto: fechado, nada dela é montado a cada quadro.
        let rows: Vec<Stateful<Div>> = if self.details_open {
            let checks = self.precheck.iter().flatten().map(check_row);
            checks.chain(flow::PHASES.iter().flat_map(|phase| self.runs.placed(Place::Phase(*phase))).map(|item| item_row(&item))).collect()
        } else { Vec::new() };
        div().flex().items_start().gap_8()
            .child(div().flex_1().min_w_0().flex().flex_col().gap_4()
                .child(div().flex().flex_col().children(phases))
                .child(self.render_details("setup-details-install", tr("setup_details_running"), cx))
                .when(!rows.is_empty(), |el| el.child(card(rows))))
            .child(self.carousel(window, cx))
    }

    pub(super) fn render_tailscale(&self, cx: &mut Context<Self>) -> Div {
        let items = self.runs.placed(Place::Outside);
        let account_marked = items.iter().any(|i| i.id == "tailscale-conta" && i.state == State::Ok);
        let mut rows: Vec<Stateful<Div>> = items.iter().map(item_row).collect();
        if self.tailscale_running && !account_marked { rows.push(row("tailscale-running", RowMark::Ok, tr("setup_tailscale_connected"), None, None)); }
        let login_callout = self.login_notice(cx);
        let https_callout = self.https_notice(cx);
        div().flex().flex_col().gap_4()
            .when(!rows.is_empty(), |el| el.child(card(rows)))
            .children(login_callout)
            .children(https_callout)
            .child(self.render_details("setup-details-tailscale", tr("setup_details_show"), cx))
    }

    /// A etapa do Connect pela conta (mock `cn`): a abertura com o formulário, a ligação em três passos ou "ligado"; ao lado, o
    /// vídeo, a dica do e-mail e o "Fazer depois".
    fn render_connect(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let view = self.connect_view();
        let saving = self.link.saving;
        // A abertura e o formulário entram um depois do outro (mock `.chero.in`, `.card.in`).
        let hero = |this: &Self, window: &mut Window, cx: &mut Context<Self>| {
            let hero = this.connect_hero(cx);
            stagger_in("setup-in-connect-hero", 0, hero, window, cx)
        };
        let form = |this: &Self, relink: bool, waiting: bool, window: &mut Window, cx: &mut Context<Self>| {
            this.connect_form(relink, waiting, cx).map(|form| stagger_in("setup-in-connect-form", 1, form, window, cx))
        };
        let main = match &view {
            ConnectView::Waiting => div().flex().flex_col().gap_4().child(hero(self, window, cx)).children(form(self, false, true, window, cx))
                .child(muted_line("setup-connect-waiting", true, tr("setup_connect_waiting"))),
            ConnectView::Reading => div().child(muted_line("setup-connect-reading", true, tr("setup_connect_reading"))),
            ConnectView::ReadFailed(why) => div().flex().flex_col().gap_2()
                .child(div().id("setup-connect-read-error").role(Role::Alert).text_sm().text_color(theme::danger_text()).whitespace_normal().child(why.clone()))
                .child(div().child(Button::new("setup-connect-read-retry").outline().small().label(tr("setup_phone_retry"))
                    .on_click(cx.listener(|w, _, _, cx| w.read_connect(cx))))),
            ConnectView::Form { relink } => div().flex().flex_col().gap_4().when(!relink, |el| el.child(hero(self, window, cx)))
                .children(form(self, *relink, false, window, cx)),
            ConnectView::Linking(at) => self.connect_progress(Some(*at), window, cx),
            ConnectView::Failed(text) => div().flex().flex_col().gap_3()
                .child(div().id("setup-connect-failed").role(Role::Alert).p_4().rounded_lg().border_1().border_color(theme::danger().opacity(0.3))
                    .bg(theme::danger().opacity(0.06)).text_sm().text_color(theme::danger_text()).whitespace_normal().child(text.clone()))
                .child(div().child(Button::new("setup-connect-retry").primary().small().label(crate::i18n::tr_shared("connect_retry", &[]))
                    .loading(saving).disabled(saving).on_click(cx.listener(|w, _, window, cx| w.retry_link(window, cx))))),
            ConnectView::Ready => self.connect_progress(None, window, cx),
        };
        let error = self.link.error.clone().map(|error| div().id("setup-connect-error").role(Role::Alert).text_sm().text_color(theme::danger_text())
            .whitespace_normal().child(error));
        // A conta nova chega na etapa do código ainda ligando: ela segue aberta em qualquer estado.
        let email = self.link.email_step.as_ref().map(|step| connect::email_step_view(step, false,
            connect::EmailActions { send: Self::email_send, confirm: Self::email_confirm, close: Self::close_email }, cx));
        let video = tutorials::setup_video(1);
        let ready = view == ConnectView::Ready;
        div().flex().items_start().gap_8()
            .child(div().flex_1().min_w_0().flex().flex_col().gap_4().children(error).child(main).children(email))
            .child(div().w(rems(19.)).flex_shrink_0().flex().flex_col().gap_3()
                .child(video)
                .child(side_tip("setup-connect-any-email", IconName::Mail, tr("setup_connect_any_email")))
                .when(!ready, |el| el.child(div().flex().flex_col().items_start().gap_1()
                    .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("setup_connect_later")))
                    .child(Button::new("setup-connect-later").ghost().small().label(tr("setup_connect_do_later"))
                        .on_click(cx.listener(|w, _, _, cx| w.defer_connect(cx)))))))
    }

    /// A abertura do Connect (mock `.chero`): a marca, "Grátis", o que ele faz e os três benefícios.
    fn connect_hero(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div().id("setup-connect-hero").flex().items_start().gap_4().p_5().rounded_xl().border_1().border_color(theme::border()).bg(theme::boxed())
            .child(connect::connect_mark("setup-connect-mark", 64., false, cx.reduce_motion()))
            .child(div().flex_1().min_w_0().flex().flex_col().gap_2()
                .child(div().flex().items_center().gap_2()
                    .child(div().text_xl().font_weight(FontWeight::BOLD).child(crate::i18n::tr_shared("connect_title", &[])))
                    .child(server_config::chip(crate::i18n::tr_shared("connect_free", &[]), theme::accent_text(), theme::accent_dim())))
                .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(crate::i18n::tr_shared("connect_hero_subtitle", &[])))
                .child(connect::connect_perks().pt_1()))
    }

    /// O formulário real da conta: Criar conta ou Já tenho conta, os campos da página do Connect e o botão de ligar.
    /// `relink`: a ligação gravada parou e volta pelo entrar; `waiting`: o servidor ainda não está de pé para receber.
    fn connect_form(&self, relink: bool, waiting: bool, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let form = self.link.form.as_ref()?;
        let saving = self.link.saving;
        let create = self.creating_account();
        let label = connect::link_button_label(saving, relink, create);
        let ready = connect::link_form_ready(form, create, cx);
        let tabs = div().flex().gap_1().p_1().rounded_lg().bg(theme::inset())
            .child(Button::new("setup-connect-create").ghost().small().toggled(create).disabled(saving)
                .label(crate::i18n::tr_shared("connect_sign_up", &[])).on_click(cx.listener(|w, _, _, cx| w.set_login(false, cx))))
            .child(Button::new("setup-connect-login").ghost().small().toggled(!create).disabled(saving)
                .label(crate::i18n::tr_shared("connect_have_account", &[])).on_click(cx.listener(|w, _, _, cx| w.set_login(true, cx))));
        Some(div().id("setup-connect-form").flex().flex_col().gap_4().p_5().rounded_xl().border_1().border_color(theme::border()).bg(theme::boxed())
            .when(!relink, |el| el.child(div().flex().child(tabs)))
            .when(relink, |el| el.child(div().flex().flex_col().gap_1()
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr("connect_stopped")))
                .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("connect_stopped_help")))))
            .child(connect::link_form_fields(form, create, saving, cx))
            .child(div().child(Button::new("setup-connect-submit").primary().label(label).loading(saving).disabled(saving || waiting || !ready)
                .on_click(cx.listener(|w, _, window, cx| w.submit_link(window, cx))))))
    }

    /// A ligação em três passos (mock `prog`); `None` é ligada, com os três feitos.
    fn connect_progress(&self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ready = at.is_none();
        let at = at.unwrap_or(3);
        let phases = [(IconName::User, tr("setup_connect_phase_account")), (IconName::Lock, tr("setup_connect_phase_address")),
            (IconName::Globe, tr("setup_connect_phase_outside"))];
        // Os arcos entram e, enquanto liga, pulsam (`connect_mark`); o cartão e cada passo entram um depois do outro (mock `.ph.in`).
        let card = div().id("setup-connect-progress").role(Role::Status).flex().flex_col().items_center().gap_2().p_6().rounded_xl().border_1()
            .border_color(theme::border()).bg(theme::boxed())
            .child(connect::connect_mark("setup-connect-progress-mark", 72., !ready, cx.reduce_motion()))
            .child(div().text_lg().font_weight(FontWeight::BOLD).child(if ready { tr("setup_connect_ready") } else { tr("setup_connect_linking") }))
            .child(div().text_sm().text_color(theme::muted()).text_center().whitespace_normal()
                .child(if ready { tr("setup_connect_ready_hint") } else { tr("setup_connect_linking_hint") }));
        let rows: Vec<Div> = phases.into_iter().enumerate().map(|(n, (icon, title))| {
            let row = connect_phase_row(n, at, icon, title, window, cx);
            stagger_in(SharedString::from(format!("setup-in-connect-phase-{n}")), n + 1, row, window, cx)
        }).collect();
        div().flex().flex_col().gap_4()
            .child(stagger_in("setup-in-connect-progress", 0, card, window, cx))
            .child(div().flex().flex_col().children(rows))
    }

    pub(super) fn render_phone(&self, cx: &mut Context<Self>) -> Div {
        if flow::status(Screen::Phone, &self.view()) == Status::Pending {
            return div().child(muted_line("setup-phone-waiting", false, tr("setup_phone_waiting")));
        }
        if self.access == Access::Connect && self.link.status.is_none() {
            return div().child(muted_line("setup-phone-reading", true, tr("setup_connect_reading")));
        }
        if phone::by_account(self.access, self.link.ready()) { return self.render_phone_account(cx); }
        self.render_qr(cx)
    }

    /// O celular pela conta (mock `cel`): três passos e o pedido de acesso com o código, Liberar e "Não sou eu"; ao lado, o
    /// vídeo e o QR como opção do mesmo Wi-Fi.
    fn render_phone_account(&self, cx: &mut Context<Self>) -> Div {
        let now = super::super::side::now_seconds();
        let busy = self.link.answering.is_some();
        let requests: Vec<&connect::Device> = match &self.link.requests { Some(Ok(list)) => connect::account_requests(list), _ => Vec::new() };
        let cards: Vec<AnyElement> = requests.into_iter().map(|device| {
            let id = device.id().to_owned();
            let error = self.link.device_error.as_ref().filter(|(at, _)| *at == id).map(|(_, error)| error.clone());
            let (deny, release, release_name) = (id.clone(), id.clone(), device.name().to_owned());
            let actions = div().flex().items_center().gap_2()
                .child(Button::new(SharedString::from(format!("setup-request-deny-{id}"))).outline().small().flex_shrink_0().disabled(busy)
                    .label(tr("setup_phone_not_me")).on_click(cx.listener(move |w, _, _, cx| w.answer_request(deny.clone(), false, cx))))
                .child(Button::new(SharedString::from(format!("setup-request-release-{id}"))).primary().small().flex_shrink_0().disabled(busy)
                    .loading(self.link.answering.as_deref() == Some(id.as_str())).label(crate::i18n::tr_shared("connect_account_device_release", &[]))
                    .on_click(cx.listener(move |w, _, window, cx| w.confirm_release(release.clone(), release_name.clone(), window, cx))));
            connect::account_request_strip(device, now, error, actions)
        }).collect();
        let waiting = match &self.link.requests {
            Some(Err(why)) => Some(div().id("setup-phone-requests-error").role(Role::Alert).text_sm().text_color(theme::warning_text()).whitespace_normal()
                .child(why.clone()).into_any_element()),
            _ if cards.is_empty() => Some(muted_line("setup-phone-requests-waiting", true, tr("setup_phone_account_waiting")).into_any_element()),
            _ => None,
        };
        let video = tutorials::setup_video(1);
        let qr_open = self.link.qr_open;
        div().flex().items_start().gap_8()
            .child(div().flex_1().min_w_0().flex().flex_col().gap_3()
                .child(phone_step(1, IconName::Smartphone, tr("setup_phone_account_install"), tr("setup_phone_account_install_hint"), false))
                .child(phone_step(2, IconName::User, tr("setup_phone_account_sign_in"), tr("setup_phone_account_sign_in_hint"), false))
                .child(phone_step(3, IconName::ShieldCheck, tr("setup_phone_account_release"), tr("setup_phone_account_release_hint"), true))
                .child(div().pl(px(48.)).flex().flex_col().gap_2().children(cards).children(waiting))
                .when(qr_open, |el| el.child(self.render_qr(cx))))
            .child(div().w(rems(19.)).flex_shrink_0().flex().flex_col().gap_3()
                .child(video)
                .child(div().id("setup-phone-same-wifi").flex().flex_col().items_start().gap_2().p_3().rounded_lg().border_1()
                    .border_color(theme::border()).bg(theme::boxed())
                    .child(div().flex().items_start().gap_2()
                        .child(div().pt(px(2.)).child(chrome::small_icon(IconName::QrCode, 14., theme::muted())))
                        .child(div().flex_1().min_w_0().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("setup_phone_same_wifi"))))
                    .child(Button::new("setup-phone-show-qr").ghost().small().label(if qr_open { tr("setup_phone_hide_qr") } else { tr("setup_phone_show_qr") })
                        .on_click(cx.listener(|w, _, _, cx| w.toggle_phone_qr(cx))))))
    }

    /// O QR do pareamento (Wi-Fi de casa, Tailscale, Connect adiado, ou a opção do mesmo Wi-Fi).
    fn render_qr(&self, cx: &mut Context<Self>) -> Div {
        let retry = || Button::new("setup-phone-retry").outline().small().label(tr("setup_phone_retry"))
            .on_click(cx.listener(|w, _, _, cx| { w.qr = Qr::Idle; w.load_qr(cx); }));
        match &self.qr {
            Qr::Shown { url, tailscale, image, connect } => {
                let copy = url.clone();
                div().flex().items_center().gap_8()
                    // Fundo branco é o do QR, não decoração: câmera nenhuma lê o código sobre o tema escuro.
                    .child(div().id("setup-qr").role(Role::Image).aria_label(tr("setup_phone_qr_label")).size_48().flex_shrink_0().p_3()
                        .rounded_xl().bg(gpui_kit::white()).child(img(image.clone()).size_full()))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap_3()
                        .child(div().text_xs().text_color(theme::muted()).child(tr("setup_phone_type")))
                        .child(div().flex().items_center().gap_2().px_3().py_2().rounded_lg().bg(theme::inset()).border_1().border_color(theme::border())
                            .child(div().flex_1().min_w_0().font_family(theme::MONO).text_sm().text_color(theme::accent_text()).whitespace_normal().child(url.clone()))
                            .child(Button::new("setup-phone-copy").ghost().small().icon(IconName::Copy).label(tr("setup_phone_copy"))
                                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())))))
                        .child(tips(*tailscale))
                        .when(*connect, |el| el.child(connect_offer())))
            }
            Qr::Loading => div().child(muted_line("setup-phone-loading", true, tr("setup_phone_loading"))),
            // Idle na tela do celular é o código que ninguém pediu (retomada): sempre há como pedir.
            Qr::Idle => div().child(retry()),
            Qr::NoAddress { connect } => div().flex().flex_col().gap_2()
                .child(div().id("setup-phone-none").role(Role::Alert).text_sm().text_color(theme::warning_text()).whitespace_normal().child(tr("setup_phone_none")))
                .when(*connect, |el| el.child(connect_offer()))
                .child(div().child(retry())),
            Qr::Failed(why) => div().flex().flex_col().gap_2()
                .child(div().id("setup-phone-error").role(Role::Alert).text_sm().text_color(theme::danger()).whitespace_normal().child(why.clone()))
                .child(div().child(retry())),
        }
    }

    /// Ficou algo para depois: "Tudo pronto" sem festa, com o aviso no lugar do check.
    fn done_pending(&self) -> bool { matches!(self.runs.end(), Some(End::Pending)) || flow::connect_pending(&self.view()) }

    /// O relógio das animações que dependem do estado: o anel anda até a porcentagem nova e a festa do "Tudo pronto" marca a
    /// primeira vez que a tela aparece pronta. Pede quadro só enquanto algo anda.
    fn step_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (now, reduce) = (clock(), cx.reduce_motion());
        if self.viewing == Screen::Install {
            let pct = flow::install_percent(&self.view()) as f32 / 100.;
            self.ring.aim(pct, now, reduce);
            if self.ring.moving(now) { motion::request_frame(window, cx); }
        }
        let ready = self.viewing == Screen::Done && !self.done_pending() && matches!(self.runs.end(), Some(End::Ok));
        if let Some(since) = self.celebration.start(ready, now) && self.viewing == Screen::Done && !reduce && !Party::over(now.saturating_sub(since)) {
            motion::request_frame(window, cx);
        }
    }

    fn done_header(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let pending = self.done_pending();
        let (icon, color) = if pending { (IconName::CircleAlert, theme::warning()) } else { (IconName::CircleCheck, theme::success()) };
        let mark = match self.celebration.since().filter(|_| !pending) {
            Some(since) => party_mark(if cx.reduce_motion() { Party::STILL } else { Party::at(clock().saturating_sub(since)) }),
            None => div().size(px(PARTY_SIDE)).flex_shrink_0().flex().items_center().justify_center()
                .child(div().size_16().rounded_full().flex().items_center().justify_center().bg(color.opacity(0.12)).border_1()
                    .border_color(color.opacity(0.35)).child(chrome::small_icon(icon, 30., color))),
        };
        let title = div().text_3xl().font_weight(FontWeight::SEMIBOLD).child(if pending { tr("setup_done_title_pending") } else { tr("setup_done_title") });
        let lead = div().text_base().text_color(theme::muted()).max_w(rems(36.)).whitespace_normal().child(tr("setup_done_lead"));
        div().flex().flex_col().items_start().gap_3()
            .child(mark)
            .child(stagger_in("setup-in-done-title", 2, title, window, cx))
            .child(stagger_in("setup-in-done-lead", 3, lead, window, cx))
    }

    /// "Tudo pronto": três próximos passos e, numa linha cada, o que ficou para depois. A conferência final (8/8) não
    /// aparece quando passa.
    fn render_done(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let on_action = self.failure_handler(cx);
        let mut rows: Vec<Stateful<Div>> = self.runs.latest().iter().flat_map(|p| p.pendings.iter())
            .map(|(code, text)| failure::pending_row(code, text, on_action.clone())).collect();
        if flow::connect_pending(&self.view()) { rows.push(failure::pending_row("connect", "", on_action.clone())); }
        rows.extend(self.app_rows(cx));
        // Reconferência passou com o agente chamado: o que ele disse e o relatório que saiu ficam em "Tudo pronto" — também
        // quando ele terminou com erro e o relatório foi como "aberto".
        let fixed = self.agent.as_ref().is_some_and(|run| matches!(run.phase, AgentPhase::Done { .. }))
            .then(|| failure::after_panel(&self.panel_view(), on_action.clone()));
        // Os próximos passos e o que ficou para depois entram depois do título (mock `.nx.in`, `.pend.in`) e sobem sob o ponteiro.
        let next: [AnyElement; 3] = [
            next_card("setup-next-chat", IconName::Sparkles, tr("setup_next_chat"), tr("setup_next_chat_desc")).into_any_element(),
            next_card("setup-next-phone", IconName::Smartphone, tr("setup_next_phone"), tr("setup_next_phone_desc")).into_any_element(),
            Button::new("setup-next-video").ghost().w_full().h_auto().p_0().accessibility_label(tr("setup_next_video"))
                .child(next_card("setup-next-video-card", IconName::Play, tr("setup_next_video"), tr("setup_next_video_desc")))
                .on_click(|_, window, cx| tutorials::play_first_chat(window, cx)).into_any_element(),
        ];
        let next: Vec<Div> = next.into_iter().enumerate()
            .map(|(n, el)| stagger_in(SharedString::from(format!("setup-in-done-next-{n}")), 4 + n, lift(el, true, cx), window, cx).flex()).collect();
        let later = (!rows.is_empty()).then(|| stagger_in("setup-in-done-later", 7, div().flex().flex_col().gap_3()
            .child(section_head(tr("setup_done_later"), tr("setup_done_later_hint")))
            .child(card(rows)), window, cx));
        div().flex().flex_col().gap_6()
            .when(self.runs.end().is_none(), |el| el.child(muted_line("setup-done-waiting", true, tr("setup_done_waiting"))))
            .child(div().grid().grid_cols(3).gap_3().children(next))
            .children(later)
            .children(fixed)
    }
}

impl Render for SetupWizard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.step_motion(window, cx);
        div().id("setup").track_focus(&self.focus).size_full().flex().items_stretch()
            .child(self.render_side(cx))
            .child(div().flex_1().min_w_0().h_full().flex().flex_col()
                .child(div().id("setup-content").flex_1().min_h_0().overflow_y_scroll()
                    .child(div().px_10().pt_8().pb_6().max_w(rems(64.)).child(self.render_screen(window, cx))))
                .child(self.render_footer(cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob da gpui_kit (via `use super::*`) traz um `test` que colide com o atributo padrão.
    use core::prelude::v1::test;

    #[test]
    fn row_marks_follow_the_item_state() {
        assert_eq!(RowMark::from(State::Pending), RowMark::Warn);
        assert_eq!(RowMark::from(State::Failed), RowMark::Failed);
        assert_eq!(RowMark::from(State::Queued), RowMark::Queued);
    }

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn ring_moves_from_the_drawn_value_and_lands_on_the_target() {
        let (mut ring, t0) = (Tween::default(), MS(1_000));
        ring.aim(0.4, t0, false);
        assert_eq!(ring.at(t0), 0.);
        assert!(ring.moving(t0));
        let end = t0 + motion::RING_FILL.total();
        assert_eq!(ring.at(end), 0.4);
        assert!(!ring.moving(end));
        // Alvo novo no meio do caminho: parte de onde o anel está desenhado, não do alvo antigo nem do zero.
        let mid = t0 + motion::RING_FILL.total() / 4;
        let drawn = ring.at(mid);
        assert!(drawn > 0. && drawn < 0.4);
        ring.aim(0.8, mid, false);
        assert!((ring.at(mid) - drawn).abs() < 1e-6);
        // O mesmo alvo não recomeça a corrida.
        let before = ring;
        ring.aim(0.8, end, false);
        assert_eq!(ring, before);
    }

    #[test]
    fn reduced_motion_puts_the_ring_on_the_target_at_once() {
        let mut ring = Tween::default();
        ring.aim(0.6, MS(10), true);
        assert_eq!(ring.at(MS(10)), 0.6);
        assert!(!ring.moving(MS(10)));
    }

    #[test]
    fn celebration_plays_only_the_first_time_the_screen_is_ready() {
        let mut party = Celebration::default();
        assert_eq!(party.start(false, MS(0)), None, "tela com pendência ou ainda esperando: nada toca");
        assert_eq!(party.start(true, MS(1_000)), Some(MS(1_000)));
        // Sair e voltar, ou a tela deixar de estar pronta e voltar: o começo é sempre o primeiro.
        assert_eq!(party.start(false, MS(6_000)), Some(MS(1_000)));
        assert_eq!(party.start(true, MS(60_000)), Some(MS(1_000)));
    }

    #[test]
    fn party_draws_from_nothing_and_ends_still() {
        let first = Party::at(Duration::ZERO);
        assert_eq!((first.circle, first.check, first.sparks, first.ping), (0., 0., [None; 7], None));
        assert!(!Party::over(Duration::ZERO));
        // O anel sai depois do check e passa duas vezes.
        let ringing = motion::ONBOARDING_CHECK.total() + motion::PAGE_RING_PING / 4;
        assert!(Party::at(ringing).ping.is_some_and(|t| t > 0. && t < 1.));
        assert!(Party::at(ringing + motion::PAGE_RING_PING).ping.is_some());
        let end = motion::ONBOARDING_CHECK.total() + motion::PAGE_RING_PING * 2;
        assert!(Party::over(end));
        assert_eq!(Party::at(end), Party::STILL);
    }

    #[test]
    fn sparks_fly_one_after_another_once_the_circle_closes() {
        let closed = motion::ONBOARDING_CIRCLE.duration();
        assert!(Party::at(closed - MS(10)).sparks.iter().all(Option::is_none), "nenhuma antes do círculo fechar");
        // Todas no ar: a última sai seis intervalos depois da primeira.
        let flying = Party::at(closed + MS(300)).sparks;
        assert!(flying.iter().all(Option::is_some));
        assert!(flying.windows(2).all(|pair| pair[0] >= pair[1]), "cada uma sai um pouco depois da anterior");
    }

    #[test]
    fn carousel_waits_for_a_slide_picked_by_hand() {
        assert!(slide_due(MS(0), SLIDE_EVERY));
        assert!(!slide_due(MS(0), SLIDE_EVERY / 4), "escolhido há pouco: fica mais uma volta");
    }
}
