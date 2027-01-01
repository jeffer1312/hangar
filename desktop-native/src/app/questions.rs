use super::*;
use gpui_kit::base::{MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, SelectionFormat, markdown_ast};
use gpui_kit::component::input::AnyInputState;
use crate::appearance::SideTab;
use super::sidebar::Target;

/// Pedaço de um texto de pergunta ou opção: texto comum ou cor detectada (`#RRGGBB`, `#RRGGBBAA` ou `rgb(r, g, b)`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ColorSpan<'a> {
    Text(&'a str),
    Swatch { raw: &'a str, rgba: u32 },
}

fn is_word_char(c: char) -> bool { c.is_ascii_alphanumeric() || c == '_' }

/// Tenta ler `#RRGGBB` ou `#RRGGBBAA` a partir de `s` (começando em `#`), rejeitando códigos curtos como `#123`.
fn parse_hex_at(s: &str) -> Option<(&str, u32)> {
    let rest = s.strip_prefix('#')?;
    let hex_len = rest.bytes().take_while(|b| b.is_ascii_hexdigit()).count();
    if hex_len != 6 && hex_len != 8 { return None; }
    let end = 1 + hex_len;
    if s[end..].chars().next().is_some_and(is_word_char) { return None; }
    let digits = &rest[..hex_len];
    let val = u32::from_str_radix(digits, 16).ok()?;
    let rgba = if hex_len == 6 { (val << 8) | 0xff } else { val };
    Some((&s[..end], rgba))
}

/// Tenta ler `rgb(r, g, b)` (0..=255) a partir de `s`, case-insensitive.
fn parse_rgb_at(s: &str) -> Option<(&str, u32)> {
    let prefix = s.get(..4)?;
    if !prefix.eq_ignore_ascii_case("rgb(") { return None; }
    let close = s[4..].find(')')?;
    let end = 4 + close + 1;
    let inner = &s[4..4 + close];
    let mut parts = inner.split(',');
    let r: u8 = parts.next()?.trim().parse().ok()?;
    let g: u8 = parts.next()?.trim().parse().ok()?;
    let b: u8 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() { return None; }
    let rgba = (u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | 0xff;
    Some((&s[..end], rgba))
}

/// Divide `text` em trechos comuns e amostras de cor inline (`#RRGGBB`, `#RRGGBBAA` ou `rgb(r, g, b)`).
pub(crate) fn parse_color_spans(text: &str) -> Vec<ColorSpan<'_>> {
    let mut spans = Vec::new();
    let mut plain_start = 0usize;
    let mut i = 0usize;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let url_len = crate::http_links::url_len(&text[i..]);
        if url_len > 0 { i += url_len; continue; }
        let prev_ok = i == 0 || !text[..i].chars().next_back().is_some_and(is_word_char);
        let matched = if prev_ok && bytes[i] == b'#' {
            parse_hex_at(&text[i..])
        } else if prev_ok && matches!(bytes[i], b'r' | b'R') {
            parse_rgb_at(&text[i..])
        } else {
            None
        };
        if let Some((raw, rgba)) = matched {
            if i > plain_start {
                spans.push(ColorSpan::Text(&text[plain_start..i]));
            }
            spans.push(ColorSpan::Swatch { raw, rgba });
            i += raw.len();
            plain_start = i;
        } else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    if plain_start < text.len() {
        spans.push(ColorSpan::Text(&text[plain_start..]));
    }
    spans
}

fn swatch_seed(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

pub(crate) fn linked_text(text: &str, scope: &str) -> AnyElement {
    if !text.contains("://") { return text.to_owned().into_any_element(); }
    let html = crate::http_links::text_html(text);
    if !html.contains("<a href=") { return text.to_owned().into_any_element(); }
    text_view(text, scope, html).into_any_element()
}

// Nos cartões, mesmo o texto sem link precisa receber o foco da cópia.
pub(super) fn question_text(text: &str, scope: &str) -> TextView {
    let html = if text.contains("://") {
        crate::http_links::text_html(text)
    } else {
        text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    };
    text_view(text, scope, html)
}

fn text_view(text: &str, scope: &str, html: String) -> TextView {
    let id = SharedString::from(format!("ask-text-{scope}-{:x}", swatch_seed(text)));
    TextView::html(id, keep_whitespace(&html))
        .selection_format(SelectionFormat::Plain).selectable(true).scrollable(false).on_link_click(open_web_link)
}

// O kit lê `<pre>` como bloco de código, que perde os links: a quebra vira `<br>` e o espaço que o HTML juntaria, a
// entidade, que o minificador do kit não junta e a cópia devolve como espaço comum.
fn keep_whitespace(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let (mut in_tag, mut line_start, mut after_space) = (false, true, false);
    for ch in html.chars() {
        if in_tag {
            in_tag = ch != '>';
            out.push(ch);
            continue;
        }
        match ch {
            '<' => { in_tag = true; out.push(ch); }
            '\n' => { out.push_str("<br>"); (line_start, after_space) = (true, false); continue; }
            '\t' => { out.push_str("&#9;"); (line_start, after_space) = (false, true); continue; }
            ' ' if line_start || after_space => { out.push_str("&#32;"); (line_start, after_space) = (false, true); continue; }
            _ => out.push(ch),
        }
        (line_start, after_space) = (false, ch == ' ');
    }
    out
}

// Uma única seleção atravessa as amostras e copia o código original de cada cor.
struct Swatch;

impl MarkdownPlugin for Swatch {
    fn name(&self) -> &str { "ask-swatch" }

    fn parse(&self, node: &markdown_ast::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let markdown_ast::Node::InlineCode(code) = node else { return None; };
        let (raw, color) = parse_hex_at(&code.value).or_else(|| parse_rgb_at(&code.value))?;
        Some(MarkdownNode::new(self.name(), color).text(raw.to_owned()))
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        let tip = node.as_text().to_owned();
        div().id(("ask-swatch", node.source_range().map_or(0, |range| range.start)))
            .size(px(13.)).mx(px(2.)).rounded(px(3.5))
            .bg(gpui_kit::rgba(*node.data::<u32>().expect("cor da amostra")))
            .border_1().border_color(theme::input_border()).role(Role::Image).aria_label(tip.clone())
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
    }
}

pub(crate) fn color_text(text: &str, scope: &str) -> AnyElement {
    let spans = parse_color_spans(text);
    if theme::before_themes() || !spans.iter().any(|s| matches!(s, ColorSpan::Swatch { .. })) {
        return question_text(text, scope).into_any_element();
    }
    let mut source = String::new();
    for span in spans {
        match span {
            ColorSpan::Text(chunk) => source.push_str(&crate::http_links::text_markdown(chunk)),
            ColorSpan::Swatch { raw, .. } => {
                source.push('`');
                source.push_str(raw);
                source.push('`');
            }
        }
    }
    TextView::markdown(SharedString::from(format!("ask-colors-{scope}-{:x}", swatch_seed(text))), source)
        .markdown_extensions(MarkdownExtensions::default().plugin(Swatch)).on_link_click(open_web_link)
        .selection_format(SelectionFormat::Plain).selectable(true).scrollable(false).into_any_element()
}

#[derive(Clone, Copy)]
struct Press {
    origin: Point<Pixels>,
    start: Instant,
    dragged: bool,
}

// A seleção redesenha a linha entre pressionar e soltar. O estado acompanha o controle.
#[derive(Clone)]
pub(super) struct OptionPress(Entity<std::cell::Cell<Option<Press>>>);

impl OptionPress {
    pub(super) fn new(key: &str, window: &mut Window, cx: &mut App) -> Self {
        Self(window.use_keyed_state(SharedString::from(format!("ask-press-{key}")), cx, |_, _| std::cell::Cell::new(None)))
    }

    pub(super) fn track<E: InteractiveElement + ParentElement>(&self, control: E) -> E {
        let (down, movement, outside) = (self.clone(), self.clone(), self.clone());
        control.on_mouse_down(MouseButton::Left, move |event, _, cx| {
            down.0.read(cx).set(Some(Press { origin: event.position, start: cx.background_executor().now(), dragged: false }));
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| outside.0.read(cx).set(None))
        // O ponteiro pode sair da linha e voltar ao ponto de partida.
        .child(canvas(|_, _, _| (), move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture || event.pressed_button != Some(MouseButton::Left) { return; }
                let state = movement.0.read(cx);
                if let Some(mut press) = state.get()
                    && !press.dragged && (event.position - press.origin).magnitude() > 3. {
                    press.dragged = true;
                    state.set(Some(press));
                }
            });
        }).absolute().size(px(0.)))
    }

    pub(super) fn guard<T>(self, pick: impl Fn(&T, &mut Window, &mut App)) -> impl Fn(&T, &mut Window, &mut App) {
        move |value, window, cx| {
            if self.accepts(window, cx) { pick(value, window, cx); }
        }
    }

    fn accepts(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(press) = self.0.read(cx).take() else { return true; };
        if window.last_input_was_keyboard() { return true; }
        let held = cx.background_executor().now().saturating_duration_since(press.start);
        !press.dragged && held < Duration::from_millis(500)
            && (window.mouse_position() - press.origin).magnitude() <= 3.
            && !gpui_kit::base::TextSelection::has_selection(window, cx)
    }
}

pub(super) fn menu_option(id: SharedString, label: String, busy: bool) -> gpui_kit::base::Button {
    // O botão estilizado do kit impede a seleção já no pressionar.
    gpui_kit::base::Button::new(id).w_full().disabled(busy).accessibility_label(label.clone())
        .min_h(rems(2.)).px_3().py_1().rounded_md().border_1().border_color(theme::border())
        .bg(theme::raised()).text_sm().text_color(theme::text())
        .when(!busy, |el| el.cursor_pointer().hover(|style| style.bg(theme::hover())))
        .when(busy, |el| el.opacity(0.5))
        .focus_visible(|style| style.border_color(theme::accent_focus()))
        .child(question_text(&label, "menu-option"))
}

pub(super) fn new_input(secret: bool, window: &mut Window, cx: &mut App) -> AnyInputState {
    if secret {
        cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("ask_placeholder"))).into()
    } else {
        cx.new(|cx| TextareaState::new(window, cx).rows(4).placeholder(tr("ask_placeholder"))).into()
    }
}

pub(super) fn field(input: &AnyInputState, busy: bool) -> AnyElement {
    let field = match input {
        AnyInputState::Input(input) => Input::new(input).small().aria_label(tr("ask_placeholder")).disabled(busy).into_any_element(),
        AnyInputState::Textarea(input) => Textarea::new(input).small().h(rems(6.5)).text_size(rems(0.8125))
            .aria_label(tr("ask_placeholder")).disabled(busy).into_any_element(),
        _ => unreachable!("a resposta é um campo simples ou multilinha"),
    };
    div().id("ask-answer").debug_selector(|| "ask-answer".into()).flex_shrink_0().child(field).into_any_element()
}

/// Onde mora o estado do formulário desenhado. A sessão aberta usa `Hangar::ask_form`; o membro do grupo, o dele em
/// `Hangar::member_asks`, pela chave `servidor::nome`.
#[derive(Clone, PartialEq)]
pub(super) enum FormRef { Selected, Member(String) }

/// Para onde vai a resposta. A sessão aberta segue por `act`, que confere o pedido visto no clique; o membro vai direto
/// ao servidor dele com o `interaction_id` publicado na linha no desenho.
#[derive(Clone, PartialEq)]
pub(super) enum AnswerTarget { Selected, Member { server: String, name: String, interaction_id: String } }

/// A pergunta de outro membro do grupo na aba. `seen` é a identidade da pergunta: trocou, o item recomeça do zero.
#[derive(Default)]
pub(super) struct MemberAsk {
    seen: String,
    pub(super) form: AskForm,
    pub(super) options_scroll: (String, ScrollHandle),
    context: Option<Entity<TextViewState>>,
    // O contexto já foi pedido; sem conexão com a máquina do membro, fica para o próximo desenho.
    context_asked: bool,
    pub(super) sending: bool,
    // Envio aceito: o item fica parado enquanto a lista não diz que a pergunta acabou, até `SENT_HOLD`.
    sent_at: Option<Instant>,
    error: Option<String>,
}

impl MemberAsk {
    pub(super) fn busy(&self) -> bool { self.sending || self.sent() }

    fn sent(&self) -> bool { self.sent_at.is_some_and(|at| at.elapsed() < SENT_HOLD) }
}

/// Envio aceito e a linha ainda pedindo resposta com o mesmo ID depois disso: o servidor não a deu por respondida, e
/// o item volta a aceitar resposta.
const SENT_HOLD: Duration = Duration::from_secs(8);

/// Cauda lida para o contexto; sem fala do agente nela (muitas ferramentas antes da pergunta), uma maior.
const CONTEXT_TAIL: usize = 20;
const CONTEXT_TAIL_WIDE: usize = 80;
const CONTEXT_RETRY: Duration = Duration::from_secs(10);

thread_local! {
    // Formulário vazio para item de membro que já saiu: digital vazia, nenhuma escolha casa com ele.
    static NO_FORM: &'static AskForm = Box::leak(Box::default());
}

/// Até onde vai o texto do agente mostrado antes da pergunta de um membro.
const CONTEXT_CHARS: usize = 700;

/// A última fala do agente na cauda da conversa, pelo fim: é ali que ele explica o que pergunta.
fn member_context(events: &[ChatEvent]) -> Option<String> {
    // Só o texto colado à chamada pendente: ferramenta ou resposta no meio é de outro passo, como no servidor.
    let text = events.iter().rev().skip_while(|e| e.kind == "tool_use")
        .take_while(|e| !matches!(e.kind.as_str(), "user_msg" | "tool_use" | "tool_result"))
        .find(|e| e.kind == "assistant_msg")?.text.as_deref()?.trim();
    if text.is_empty() { return None; }
    let chars = text.chars().count();
    if chars <= CONTEXT_CHARS { return Some(text.to_owned()); }
    let cut = text.char_indices().nth(chars - CONTEXT_CHARS).map_or(0, |(at, _)| at);
    let tail = &text[cut..];
    // Começa numa linha inteira quando a cauda tem quebra: markdown cortado no meio da linha sai torto.
    let tail = tail.find('\n').map(|nl| &tail[nl + 1..]).filter(|rest| !rest.trim().is_empty()).unwrap_or(tail);
    Some(format!("…\n\n{tail}"))
}

fn context_block(view: Entity<TextViewState>) -> Div {
    div().rounded_md().bg(theme::raised()).px_3().py_2().text_sm().child(TextView::new(&view).selectable(true).scrollable(false).on_link_click(open_web_link))
}

/// As opções do menu do terminal que dá para responder fora da conversa: de escolha única, com o pedido identificado.
pub(super) fn menu_answers(session: &SessionInfo) -> Vec<String> {
    // Sessão só de leitura (par de fora): o servidor recusa a resposta.
    if session.read_only() || session.interaction_id.is_none() || session.question.is_none() || list_form(session).is_some() { return Vec::new(); }
    // Menu de várias marcas pede marcar e confirmar no terminal.
    session.options.clone().filter(|options| !options.iter().any(|option| interaction::checkbox(option).is_some())).unwrap_or_default()
}

fn waiting(session: &SessionInfo) -> bool { session.state == "awaiting_input" || session.pending_questions > 0 }

/// O formulário sem a moldura: o cartão de cima e o painel o emolduram cada um do seu jeito.
pub(crate) struct AskParts { pub progress: String, pub tabs: Option<AnyElement>, pub body: AnyElement, pub footer: AnyElement }

/// Pergunta levada ao painel; ao terminar, o painel e a aba voltam como estavam.
pub(super) struct Dock { pub(super) fingerprint: String, auto_opened: bool, prev_tab: Option<SideTab>, prev_subagent: Option<u64>, prev_menu: bool }

/// A pergunta vai ao painel quando está aberta em cima, a conversa foi rolada para longe do fim, a pessoa não a
/// trouxe de volta e o painel cabe na janela.
pub(super) fn dock_wanted(minimized: bool, declined: bool, detached: bool, fits: bool) -> bool {
    !minimized && !declined && detached && fits
}

fn title(progress: String) -> Div {
    if theme::before_themes() {
        return div().flex().items_center().gap_2().px_3().py_2()
            .child(div().flex_1().min_w_0().flex().flex_wrap().items_center().gap_2()
                .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(tr("ask_title")))
                .child(div().text_xs().text_color(theme::muted()).child(progress)));
    }
    div().flex().items_center().gap_2().px_3().py_2().bg(theme::ask_card_header_bg())
        .child(div().w(px(8.)).h(px(8.)).rounded_full().bg(theme::ask_highlight()).flex_shrink_0())
        .child(div().flex_1().min_w_0().flex().flex_wrap().items_center().gap_2()
            .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::ask_highlight_text())
                .child(tr("ask_title")))
            .child(div().text_xs().text_color(theme::muted()).child(progress)))
}

/// Moldura comum: cabeçalho, abas e ações ficam parados e só o corpo encolhe e rola.
fn frame(id: &'static str, header: Div, (tabs, body, footer): (Option<AnyElement>, AnyElement, AnyElement), scroll: &ScrollHandle, max_height: f32) -> Stateful<Div> {
    // Antes dos temas: moldura simples, sem a faixa de cima e com a divisória neutra.
    let before = theme::before_themes();
    div().id(id).debug_selector(move || id.into()).max_h(px(max_height)).min_h_0().rounded(px(12.)).border_1()
        .map(|el| if before { el.border_color(theme::ask_highlight().opacity(0.55)).bg(theme::boxed()) }
            else { el.overflow_hidden().border_color(theme::ask_card_border()).bg(theme::ask_card_bg()) })
        .shadow(theme::card_shadow()).flex().flex_col().text_sm()
        .when(!before, |el| el.child(div().h(px(3.)).w_full().flex_shrink_0().bg(theme::ask_highlight())))
        .child(header.flex_shrink_0())
        .map(|el| {
            let divider = if before { theme::border() } else { theme::ask_highlight().opacity(0.28) };
            let body = div().relative().flex_shrink_1().min_h_0().flex().flex_col().border_t_1().border_color(divider)
                .child(div().id("ask-body-scroll").flex_shrink_1().min_h_0().overflow_y_scroll().track_scroll(scroll).p_3().pr_6().child(body))
                .child(div().absolute().inset_0().child(Scrollbar::vertical(scroll).mode(ScrollbarMode::Always)));
            el.when_some(tabs, |el, tabs| el.child(div().flex_shrink_0().px_3().child(tabs)))
                .child(body)
                .child(div().flex_shrink_0().border_t_1().border_color(theme::border()).px_3().py_2().child(footer))
        })
}

/// O cartão cabe em `max_height`: cabeçalho, abas e ações ficam parados e só o corpo encolhe e rola.
#[allow(clippy::too_many_arguments)]
pub(super) fn card(
    progress: String,
    tabs: Option<AnyElement>,
    body: AnyElement,
    footer: AnyElement,
    scroll: &ScrollHandle,
    max_height: f32,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    card_with_toggle(AskParts { progress, tabs, body, footer }, scroll, max_height, card_toggle().on_click(on_toggle))
}

/// A pergunta minimizada, no lugar do cartão acima do compositor, sem o clique: o material da pílula "Ir para o fim",
/// com a borda na cor das perguntas e a etapa em que a pessoa parou.
pub(crate) fn reopen_pill(tab: usize, total: usize, cx: &App) -> Button {
    let label = tr_shared("ask_pilula_pergunta", &[]);
    let label = if total > 1 { format!("{label} {}/{total}", tab.min(total - 1) + 1) } else { label };
    floating_pill("ask-pill", theme::ask_highlight(), cx).debug_selector(|| "ask-pill".into()).pl(px(9.))
        .icon(Icon::new(IconName::CircleQuestionMark).size(px(14.)).text_color(theme::ask_highlight())).label(label)
}

/// O Minimizar do cabeçalho do cartão, sem o clique.
pub(crate) fn card_toggle() -> Button {
    Button::new("ask-minimize").debug_selector(|| "ask-minimize".into()).small().ghost().icon(IconName::Minus).label(tr("ask_minimize"))
}

/// O cartão com o botão do cabeçalho já montado: a conversa põe o clique, a miniatura das novidades o deixa sem foco.
pub(crate) fn card_with_toggle(parts: AskParts, scroll: &ScrollHandle, max_height: f32, toggle: Button) -> AnyElement {
    let header = title(parts.progress).child(toggle);
    frame("ask-card", header, (parts.tabs, parts.body, parts.footer), scroll, max_height).into_any_element()
}

/// A mesma pergunta no painel da direita, sem minimizar: lá ela não disputa espaço com a conversa.
pub(crate) fn panel(parts: AskParts, scroll: &ScrollHandle, max_height: f32) -> Stateful<Div> {
    frame("ask-panel", title(parts.progress), (parts.tabs, parts.body, parts.footer), scroll, max_height)
}

/// Chegada ao painel: desliza da esquerda, aparece e a borda pulsa uma vez.
pub(crate) fn arrive(form: AnyElement, fingerprint: &str, reduce_motion: bool) -> AnyElement {
    let el = div().relative().flex().flex_col().min_h_0().child(form);
    if reduce_motion { return el.into_any_element(); }
    el.with_animation(SharedString::from(format!("ask-dock-in-{fingerprint}")), Animation::new(DOCK_ARRIVAL), |el, t| {
        let enter = motion::ease_out((t * 4.).min(1.));
        el.opacity(enter).left(px(-24. * (1. - enter)))
            .child(div().absolute().inset_0().rounded(px(12.)).border_2()
                .border_color(theme::ask_highlight().opacity((t * std::f32::consts::PI).sin())))
    }).into_any_element()
}

/// O aviso de uma linha no lugar da pergunta encaixada, sem o clique: a conversa o põe; a miniatura das novidades, não.
pub(crate) fn docked_back_button() -> Button {
    Button::new("question-docked-back").small().ghost().icon(IconName::PanelRight).label(tr("question_docked_back"))
}

const DOCK_ARRIVAL: Duration = Duration::from_millis(1200);
/// Cabeçalho, rodapé e margens do painel: o resto da altura é da pergunta.
const SIDE_CHROME: f32 = 120.;

impl Hangar {
    // O item do membro existe enquanto ele é desenhado (`render_member_question` o cria antes do formulário), e os cliques
    // vêm do quadro que o desenhou.
    pub(super) fn form(&self, form: &FormRef) -> &AskForm {
        match form { FormRef::Selected => &self.ask_form, FormRef::Member(key) => match self.member_asks.get(key) {
            Some(item) => &item.form,
            None => NO_FORM.with(|form| *form),
        } }
    }

    pub(super) fn form_mut(&mut self, form: &FormRef) -> &mut AskForm {
        match form { FormRef::Selected => &mut self.ask_form, FormRef::Member(key) => &mut self.member_asks.entry(key.clone()).or_default().form }
    }

    pub(super) fn member_ask(&self, form: &FormRef) -> Option<&MemberAsk> {
        match form { FormRef::Selected => None, FormRef::Member(key) => self.member_asks.get(key) }
    }

    /// O formulário na moldura do painel, com a altura da coluna inteira.
    pub(super) fn ask_form_view(&mut self, ask: &Ask, form: FormRef, target: AnswerTarget, max_height: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match &form {
            FormRef::Selected => self.sync_ask_form(window, cx),
            FormRef::Member(key) => self.sync_member_form(key, ask, window, cx),
        }
        // Com a coluna inteira, a lista só rola por dentro quando nem ela cabe.
        let options_max = (max_height - 300.).max(64.);
        let parts = self.ask_parts(ask, &form, &target, options_max, window, cx);
        let scroll = self.form(&form).body_scroll.clone();
        panel(parts, &scroll, max_height).into_any_element()
    }

    /// O que a aba Perguntas conta.
    pub(super) fn question_tab_count(&self) -> usize { usize::from(self.docked_ask().is_some()) + self.waiting_members().len() }

    /// Os outros membros do grupo da conversa aberta esperando resposta, quem perguntou há mais tempo primeiro.
    fn waiting_members(&self) -> Vec<(Target, &SessionInfo)> {
        let Some((current, members, _)) = self.open_group() else { return Vec::new() };
        let mut members: Vec<_> = members.into_iter().filter(|(target, session)| *target != current && waiting(session)).collect();
        members.sort_by(|a, b| a.1.last_activity.unwrap_or(f64::INFINITY).total_cmp(&b.1.last_activity.unwrap_or(f64::INFINITY)));
        members
    }

    fn docked_ask(&self) -> Option<&Ask> {
        let dock = self.question_dock.get(&self.selected_key()?)?;
        self.chat.ask.as_ref().filter(|ask| ask.fingerprint == dock.fingerprint)
    }

    /// A pergunta da sessão aberta está à vista no painel: o espaço de cima do compositor fica só com o aviso.
    pub(super) fn question_docked(&self, window: &Window) -> bool {
        self.docked_ask().is_some() && self.side_width(window).is_some() && !self.side_menu_shown() && !self.subagent_tab_open()
            && self.side_tab() == SideTab::Questions
    }

    pub(super) fn render_side_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let column = f32::from(window.viewport_size().height) - SIDE_CHROME;
        let docked = self.docked_ask().cloned();
        let form = docked.as_ref().map(|ask| {
            let form = self.ask_form_view(ask, FormRef::Selected, AnswerTarget::Selected, column, window, cx);
            arrive(form, &ask.fingerprint, cx.reduce_motion())
        });
        let members: Vec<(Target, SessionInfo)> = self.waiting_members().into_iter().map(|(t, s)| (t, s.clone())).collect();
        // O item com envio em voo fica: recriado ao voltar, aceitaria outro envio e levaria o desfecho do primeiro.
        self.member_asks.retain(|key, item| item.busy() || members.iter().any(|(t, _)| t.id() == *key));
        if members.is_empty() { return div().flex_1().min_h_0().flex().flex_col().gap_3().p_3().children(form).into_any_element(); }
        // Ao lado das perguntas do grupo, a desta sessão também leva nome e contexto, para se ler igual às outras.
        let own = form.zip(docked).map(|(form, ask)| {
            let name = self.open_group().map(|(current, _, _)| current.name).unwrap_or_default();
            let context = self.own_context(cx).map(context_block);
            div().flex_shrink_0().flex().flex_col().gap_2()
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                .children(context).child(form)
        });
        let items: Vec<AnyElement> = members.iter().map(|(target, session)| self.render_member_question(target, session, column, window, cx)).collect();
        // Com membros a coluna rola inteira; cada item fica na altura dele, sem encolher por cima do seguinte.
        div().id("side-questions-scroll").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap_3().p_3()
            .children(own).children(items).into_any_element()
    }

    /// Um membro esperando: quem é, o que o agente disse antes e, quando dá, a resposta ali mesmo.
    fn render_member_question(&mut self, target: &Target, session: &SessionInfo, column: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let key = target.id();
        let ask = list_form(session);
        let interaction = ask.as_ref().and_then(|ask| ask.payload.interaction_id.clone()).or_else(|| session.interaction_id.clone());
        let seen = interaction.clone().unwrap_or_else(|| json!([session.state, session.question, session.options, session.pending_questions]).to_string());
        if self.member_asks.get(&key).is_none_or(|item| item.seen != seen) {
            self.member_asks.insert(key.clone(), MemberAsk { seen: seen.clone(), ..Default::default() });
        }
        if !self.member_asks[&key].context_asked { self.load_member_context(&key, &seen, target, cx); }
        let machine = (target.server != self.open_server()).then(|| self.machine_label(&target.server, cx));
        let open = target.clone();
        let header = div().flex().items_center().gap_2()
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(target.name.clone()))
            .children(machine.map(|label| div().flex_shrink_0().text_xs().text_color(theme::faint()).child(label)))
            .child(Button::new("member-question-open").small().ghost().label(tr_shared("linked_children_open", &[]))
                .on_click(cx.listener(move |this, _, window, cx| this.open_target(&open, window, cx))));
        let item = &self.member_asks[&key];
        let context = item.context.clone().map(context_block);
        let (busy, sending, sent, error) = (item.busy(), item.sending, item.sent(), item.error.clone());
        // Menu de várias marcas (checkbox) pede marcar e confirmar no terminal: fica para a conversa.
        let menu = session.question.clone().zip(session.options.clone().filter(|o| !o.is_empty()))
            .filter(|(_, options)| !options.iter().any(|o| interaction::checkbox(o).is_some()));
        // Sessão só de leitura (par de fora): o servidor recusa a resposta, que fica para a conversa.
        let answer = match (ask, interaction.filter(|_| !session.read_only()), menu) {
            (Some(ask), Some(id), _) => {
                let target = AnswerTarget::Member { server: target.server.clone(), name: target.name.clone(), interaction_id: id };
                Some(self.ask_form_view(&ask, FormRef::Member(key.clone()), target, column, window, cx))
            }
            (None, Some(id), Some((question, options))) => Some(div().flex().flex_col().gap_2()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(question_text(&question, "member-question")))
                .children(options.iter().enumerate().map(|(i, option)| {
                    let (key, server, name, id) = (key.clone(), target.server.clone(), target.name.clone(), id.clone());
                    let press = OptionPress::new(&format!("member-{key}-{i}"), window, cx);
                    let button = menu_option(SharedString::from(format!("member-question-option-{i}")), format!("{}. {option}", i + 1), busy);
                    press.track(button).on_click(press.guard(cx.listener(move |this, _, _, cx| {
                        // `/select` conta as opções a partir de 1, como o menu do terminal.
                        let body = json!({"option": i + 1, "interaction_id": id});
                        this.send_member(&key, &server, &name, "select", body, Action::Select(i + 1).seconds(), cx);
                    })))
                }))
                .into_any_element()),
            _ => None,
        };
        let has_answer = answer.is_some();
        let status = if let Some(error) = error { Some((error, theme::danger())) }
            else if sending { Some((tr("sending"), theme::muted())) }
            else if sent { Some((tr(if session.ask_form.is_some() { "ask_sent" } else { "option_sent" }), theme::muted())) }
            else if !has_answer { Some((tr("questions_member_reply_there"), theme::muted())) }
            else { None };
        div().id(SharedString::from(format!("member-question-{key}"))).flex_shrink_0().flex().flex_col().gap_2().pt_3().border_t_1().border_color(theme::border())
            .child(header).children(context).children(answer)
            .children(status.map(|(text, color)| div().text_xs().text_color(color).child(text)))
            .into_any_element()
    }

    /// O texto que esta sessão escreveu antes da própria pergunta, refeito quando esse texto muda: outra sessão com a
    /// mesma pergunta, ou o histórico chegando depois dela, não reaproveita o de antes.
    fn own_context(&mut self, cx: &mut Context<Self>) -> Option<Entity<TextViewState>> {
        let text = member_context(&self.chat.events)?;
        if self.own_question_context.as_ref().is_none_or(|(seen, _)| *seen != text) {
            let view = cx.new(|cx| TextViewState::markdown(&safe_markdown(&text), cx));
            self.own_question_context = Some((text, view));
        }
        self.own_question_context.as_ref().map(|(_, view)| view.clone())
    }

    /// Campos de texto do formulário de um membro, refeitos quando a pergunta dele muda; sem rascunho nem ditado.
    fn sync_member_form(&mut self, key: &str, ask: &Ask, window: &mut Window, cx: &mut Context<Self>) {
        if self.member_asks.get(key).is_some_and(|item| item.form.fingerprint == ask.fingerprint) { return; }
        let mut form = AskForm { fingerprint: ask.fingerprint.clone(), ..Default::default() };
        for (index, item) in ask.payload.questions.iter().enumerate() {
            form.picks.push(Pick::Empty);
            form.typing.push(item.options.is_empty());
            let input = new_input(item.is_secret, window, cx);
            let (key, fp) = (key.to_owned(), form.fingerprint.clone());
            let changed = match &input {
                AnyInputState::Input(input) => cx.subscribe(input, move |this, _, event: &InputEvent, cx| this.edit_member_input(&key, &fp, index, event, cx)),
                AnyInputState::Textarea(input) => cx.subscribe(input, move |this, _, event: &InputEvent, cx| this.edit_member_input(&key, &fp, index, event, cx)),
                _ => unreachable!("a resposta é um campo simples ou multilinha"),
            };
            form._changes.push(changed);
            form.inputs.push(input);
        }
        self.member_asks.entry(key.to_owned()).or_default().form = form;
    }

    fn edit_member_input(&mut self, key: &str, fingerprint: &str, index: usize, event: &InputEvent, cx: &mut Context<Self>) {
        let Some(item) = self.member_asks.get_mut(key).filter(|item| item.form.fingerprint == fingerprint) else { return };
        if matches!(event, InputEvent::Change) && let Some(typing) = item.form.typing.get_mut(index) { *typing = true; }
        cx.notify();
    }

    /// O contexto da pergunta: a cauda da conversa do membro, lida uma vez por pergunta. Falha fica sem contexto, com o
    /// pedido registrado no diário pela própria conexão.
    fn load_member_context(&mut self, key: &str, seen: &str, target: &Target, cx: &mut Context<Self>) {
        let Some(api) = self.machine_api(&target.server) else { return };
        if let Some(item) = self.member_asks.get_mut(key) { item.context_asked = true; }
        let (key, seen, name) = (key.to_owned(), seen.to_owned(), target.name.clone());
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move {
            let mut text = Ok(None);
            for limit in [CONTEXT_TAIL, CONTEXT_TAIL_WIDE] {
                let Ok(history) = api.history(&name, limit, None).await else { text = Err(()); break };
                let events = history.events.unwrap_or_default();
                let found = member_context(&events);
                // Cauda menor que o pedido já é a conversa inteira: a janela maior não traria nada novo.
                let enough = found.is_some() || events.len() < limit;
                text = Ok(found);
                if enough { break; }
            }
            let _ = done.send(text);
        });
        cx.spawn(async move |this, cx| {
            let Ok(text) = result.await else { return };
            if text.is_err() { cx.background_executor().timer(CONTEXT_RETRY).await; }
            let _ = this.update(cx, |this, cx| {
                let Some(item) = this.member_asks.get_mut(&key).filter(|item| item.seen == seen) else { return };
                match text {
                    Ok(Some(text)) => item.context = Some(cx.new(|cx| TextViewState::markdown(&safe_markdown(&text), cx))),
                    Ok(None) => return,
                    // Leitura que falhou não vira "sem contexto": depois de `CONTEXT_RETRY`, o próximo desenho pede de novo.
                    Err(()) => item.context_asked = false,
                }
                cx.notify();
            });
        }).detach();
    }

    /// Envia a resposta do formulário de um membro com o `interaction_id` publicado na linha no desenho.
    pub(super) fn answer_member(&mut self, form: &FormRef, ask: &Ask, target: &AnswerTarget, cx: &mut Context<Self>) {
        let (FormRef::Member(key), AnswerTarget::Member { server, name, interaction_id }) = (form, target) else { return };
        if self.member_asks.get(key).is_none_or(|item| item.form.fingerprint != ask.fingerprint) { return; }
        let Some(mut body) = interaction::answer_body(ask, &self.ask_picks(form, cx)) else { return };
        body["interaction_id"] = json!(interaction_id);
        self.send_member(key, server, name, "answer", body, Action::Answer.seconds(), cx);
    }

    /// O andamento da resposta dada a uma sessão fora da conversa dela, se é falha, e se ela ainda segura os botões.
    pub(super) fn member_status(&self, key: &str) -> (Option<(String, bool)>, bool) {
        let Some(item) = self.member_asks.get(key) else { return (None, false) };
        let status = if let Some(error) = &item.error { Some((error.clone(), true)) }
            else if item.sending { Some((tr("sending"), false)) }
            else if item.sent() { Some((tr("option_sent"), false)) }
            else { None };
        (status, item.busy())
    }

    /// Responde o menu do terminal de uma sessão que não está aberta. `index` conta a partir de 0.
    pub(super) fn answer_session_menu(&mut self, target: &Target, session: &SessionInfo, index: usize, cx: &mut Context<Self>) {
        let (key, Some(id)) = (target.id(), session.interaction_id.clone()) else { return };
        if self.member_asks.get(&key).is_none_or(|item| item.seen != id) {
            self.member_asks.insert(key.clone(), MemberAsk { seen: id.clone(), ..Default::default() });
        }
        // `/select` conta as opções a partir de 1, como o menu do terminal.
        let body = json!({"option": index + 1, "interaction_id": id});
        self.send_member(&key, &target.server, &target.name, "select", body, Action::Select(index + 1).seconds(), cx);
    }

    /// Um envio por vez por item; a recusa fica no item, e o sucesso o segura até a lista dizer que a pergunta acabou.
    #[allow(clippy::too_many_arguments)]
    fn send_member(&mut self, key: &str, server: &str, name: &str, path: &'static str, body: Value, seconds: u64, cx: &mut Context<Self>) {
        let api = self.machine_api(server);
        let Some(item) = self.member_asks.get_mut(key).filter(|item| !item.busy()) else { return };
        let Some(api) = api else {
            item.error = Some(tr("network_error"));
            cx.notify();
            return;
        };
        (item.sending, item.error) = (true, None);
        let (key, seen, name) = (key.to_owned(), item.seen.clone(), name.to_owned());
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move {
            let _ = done.send(api.request(&name, reqwest::Method::POST, &[path], None, Some(body), seconds).await);
        });
        cx.spawn(async move |this, cx| {
            let result = result.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let accepted = this.update(cx, |this, cx| {
                let Some(item) = this.member_asks.get_mut(&key).filter(|item| item.seen == seen) else { return false };
                item.sending = false;
                let accepted = result.is_ok();
                match result {
                    Ok(_) => item.sent_at = Some(Instant::now()),
                    Err(error) => item.error = Some(Self::failure(&error)),
                }
                cx.notify();
                accepted
            }).unwrap_or(false);
            if !accepted { return; }
            // Sem evento da lista a tela não redesenha sozinha ao fim da espera.
            cx.background_executor().timer(SENT_HOLD).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }).detach();
        cx.notify();
    }

    /// O aviso de uma linha no lugar da pergunta encaixada; o clique a traz de volta e desce ao fim.
    pub(super) fn render_question_docked(&self, cx: &mut Context<Self>) -> AnyElement {
        in_column(div().py_1().child(docked_back_button().debug_selector(|| "question-docked-back".into())
            .on_click(cx.listener(|this, _, _, cx| this.question_dock_back(cx))))).into_any_element()
    }

    /// Avaliado no desenho da conversa: roda, touchpad, barra, teclado e a pergunta que chega com a conversa já rolada
    /// passam todos por aqui.
    pub(super) fn sync_question_dock(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return };
        let detached = self.follow_detached();
        if !detached { self.question_dock_declined.remove(&key); }
        let answerable = self.selected.as_ref().is_some_and(|s| s.readable() && !s.read_only());
        let Some(ask) = self.chat.ask.as_ref().filter(|_| answerable) else {
            // Respondida de fora com a sessão fora da tela: o encaixe velho sai sem mexer no painel, para a próxima
            // pergunta não herdar o painel e a aba de antes dele. Só com a conversa carregada e ao vivo: logo depois da
            // troca de sessão a pergunta ainda não chegou.
            if self.history_installed && self.chat_online { self.question_dock.remove(&key); }
            return;
        };
        // Encaixe velho (a pergunta trocou com a sessão fora da tela): a nova herda o painel e a aba de antes dele.
        let stale = match self.question_dock.get(&key) {
            Some(dock) if dock.fingerprint == ask.fingerprint => return,
            other => other.map(|dock| (dock.auto_opened, dock.prev_tab, dock.prev_subagent, dock.prev_menu)),
        };
        let minimized = self.ask_form.fingerprint == ask.fingerprint && self.ask_form.minimized;
        let declined = self.question_dock_declined.get(&key) == Some(&ask.fingerprint);
        let fits = self.side.fitted(f32::from(window.viewport_size().width), theme::is_floating(), self.nav_width(), false).is_some();
        if !dock_wanted(minimized, declined, detached, fits) { return; }
        let Some(side_key) = self.side_key() else { return };
        let (auto_opened, prev_tab, prev_subagent, prev_menu) = stale.unwrap_or((!self.side.open, self.side.tabs.get(&side_key).copied(),
            self.subagent_tab_shown(), self.side_menu_shown()));
        self.question_dock.insert(key, Dock { fingerprint: ask.fingerprint.clone(), auto_opened, prev_tab, prev_subagent, prev_menu });
        if !self.side.open { self.toggle_side(cx); }
        self.show_side_tab_here(side_key, SideTab::Questions, cx);
        self.redraw_question_areas(cx);
    }

    /// Desfaz o encaixe de `key`: a aba de antes volta se a pessoa não escolheu outra, e o painel que o encaixe abriu
    /// fecha, só com a sessão à vista (o painel é um só para todas).
    pub(super) fn undock_question(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let Some(dock) = self.question_dock.remove(key) else { return };
        let side_key = format!("{}::{}", super::servers::norm(&key.server), key.name);
        // A pessoa escolheu outra aba durante o encaixe: o painel fica aberto nela.
        let on_questions = self.side.tabs.get(&side_key) == Some(&SideTab::Questions);
        // Subagente ou menu aberto por cima durante o encaixe também é escolha da pessoa: nada volta nem fecha.
        let shown = on_questions && self.selected_key().as_ref() == Some(key) && !self.subagent_tab_open() && !self.side_menu_shown();
        if on_questions {
            match dock.prev_tab {
                Some(tab) => { self.side.tabs.insert(side_key, tab); }
                None => { self.side.tabs.remove(&side_key); }
            }
        }
        // A aba de subagente ou o menu que estavam por cima voltam, se Perguntas ainda está à vista.
        if shown {
            match dock.prev_subagent {
                Some(id) => self.reopen_subagent_tab(id, cx),
                None => self.side.menu = dock.prev_menu,
            }
        }
        if dock.auto_opened && shown && self.side.open { self.toggle_side(cx); }
        self.sync_activity(cx);
        self.redraw_question_areas(cx);
    }

    /// A pergunta da sessão aberta sumiu numa atualização dela: o encaixe acaba. Trocada por outra (perguntas em
    /// sequência, reconexão), o encaixe fica e a nova herda o painel e a aba de antes em `sync_question_dock`.
    pub(super) fn question_changed(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return };
        if self.chat.ask.is_none() { self.undock_question(&key, cx); }
        // A pergunta nova pode chegar com a conversa já rolada: o desenho dela decide o encaixe.
        self.redraw(super::panes::Area::Conversation, cx);
    }

    /// "Voltar aqui": a pergunta volta para cima e a conversa para o fim; só encaixa de novo depois de a conversa
    /// passar pelo fim.
    fn question_dock_back(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return };
        let Some(fingerprint) = self.question_dock.get(&key).map(|dock| dock.fingerprint.clone()) else { return };
        self.undock_question(&key, cx);
        self.question_dock_declined.insert(key, fingerprint);
        self.follow_engage(cx);
    }

    /// Sessões que saíram de uma lista boa da máquina `server` levam o encaixe e a recusa delas. A aberta fica, como em
    /// `forget_closed`: trocando de conta ela some da lista e volta.
    pub(super) fn forget_closed_questions(&mut self, server: &str, gone: &[String]) {
        if gone.is_empty() { return; }
        let open = self.selected.as_ref().filter(|_| self.open_server() == server).map(|s| s.name.clone());
        let keep = |key: &SessionKey| super::servers::norm(&key.server) != server || open.as_ref() == Some(&key.name) || !gone.contains(&key.name);
        self.question_dock.retain(|key, _| keep(key));
        self.question_dock_declined.retain(|key, _| keep(key));
    }

    fn redraw_question_areas(&self, cx: &mut Context<Self>) {
        self.redraw(super::panes::Area::Side, cx);
        self.redraw(super::panes::Area::Bottom, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{card, field, member_context, new_input, reopen_pill, CONTEXT_CHARS};
    use crate::api::dto::{ChatEvent, SessionInfo};
    use serde_json::json;

    #[test]
    fn only_an_identified_single_choice_menu_is_answered_outside_the_conversation() {
        let session = |extra: serde_json::Value| -> SessionInfo {
            let mut body = json!({"name": "portal-web", "state": "awaiting_input", "question": "Posso apagar?", "options": ["Pode apagar", "Deixa"], "interaction_id": "q1"});
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value(body).unwrap()
        };
        assert_eq!(super::menu_answers(&session(json!({}))), ["Pode apagar", "Deixa"]);
        for (why, extra) in [("sem id do pedido", json!({"interaction_id": null})), ("várias marcas", json!({"options": ["[ ] Site", "[x] Loja"]})), ("par de fora", json!({"guest_kind": "pair"})),
            ("formulário", json!({"ask_form": {"interaction_id": "f1", "questions": [{"header": "H", "question": "Qual?", "multiSelect": false, "options": [{"label": "A"}]}]}}))] {
            assert!(super::menu_answers(&session(extra)).is_empty(), "{why}");
        }
    }

    #[test]
    fn member_context_takes_the_last_agent_text_and_keeps_its_end() {
        let say = |kind: &str, text: &str| ChatEvent { kind: kind.into(), text: Some(text.into()), ..Default::default() };
        let short = [say("assistant_msg", "antes"), say("assistant_msg", "Qual caminho?"), say("tool_use", "")];
        assert_eq!(member_context(&short).as_deref(), Some("Qual caminho?"));
        assert_eq!(member_context(&[say("user_msg", "oi")]), None);
        let stale = [say("assistant_msg", "explicação antiga"), say("tool_use", ""), say("tool_result", "ok"), say("tool_use", "")];
        assert_eq!(member_context(&stale), None, "texto de antes de outra ferramenta não é contexto");
        let long = format!("{}\nlinha inteira final", "x".repeat(CONTEXT_CHARS));
        let shown = member_context(&[say("assistant_msg", &long)]).unwrap();
        assert_eq!(shown, "…\n\nlinha inteira final", "começa na linha inteira depois do corte");
    }
    use gpui::{Context, Entity, IntoElement, Modifiers, Render, ScrollHandle, TestAppContext, VisualTestContext, Window, div, point, px, size, prelude::*};
    use gpui_kit::component::input::{AnyInputState, Textarea, TextareaState};

    #[test]
    fn question_html_keeps_line_breaks_indent_and_links_without_pre() {
        let html = super::keep_whitespace("1.  um\n  dois\t<a href=\"http://x.test/a b\">x</a>");
        assert_eq!(html, "1. &#32;um<br>&#32;&#32;dois&#9;<a href=\"http://x.test/a b\">x</a>");
    }

    struct QuestionSurface {
        minimized: bool,
        input: Entity<TextareaState>,
        scroll: ScrollHandle,
        long_question: bool,
        // A área do app que recebe o cartão: altura máxima e rolagem própria, como `plugin-interaction-space`.
        space: Option<f32>,
        // O teto que o app dá ao cartão; maior que a área quando ela encolheu por falta de espaço.
        card_max: Option<f32>,
    }

    impl Render for QuestionSurface {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let max = self.space.unwrap_or(f32::from(window.viewport_size().height));
            // Como na conversa: minimizada, a pergunta é a pílula; o clique nela traz o cartão de volta.
            if self.minimized {
                return div().id("space").child(reopen_pill(0, 2, cx).on_click(cx.listener(|this, _, _, cx| { this.minimized = false; cx.notify(); })));
            }
            let card = card("1 de 2 respondidas".into(),
                Some(div().debug_selector(|| "question-tabs".into()).child("Item 1  Item 2").into_any_element()),
                div().debug_selector(|| "question-body".into())
                    .when(self.long_question, |el| el.child(div().h(px(1500.)).child("Pergunta longa")))
                    .child(Textarea::new(&self.input)).into_any_element(),
                div().debug_selector(|| "question-footer".into()).child("Enviar").into_any_element(),
                &self.scroll, self.card_max.unwrap_or(max),
                cx.listener(|this, _, _, cx| { this.minimized = true; cx.notify(); }));
            div().id("space").debug_selector(|| "space".into()).w_full().flex().flex_col().max_h(px(max)).overflow_y_scroll()
                .child(crate::app::in_column_with(card, true))
        }
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| { let _ = window.draw(cx); });
    }

    #[gpui::test]
    fn http_links_still_open_on_the_first_click_after_selecting_text(cx: &mut TestAppContext) {
        const URL: &str = "http://127.0.0.1:8765/guia?item=2#menu";
        struct Menu;
        impl Render for Menu {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().w(px(600.)).child(gpui_kit::base::TextSelectionLayer)
                    .child(div().debug_selector(|| "menu-text".into())
                        .child(super::linked_text(&format!("Texto para copiar {URL}"), "menu")))
            }
        }
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Menu);
        draw(cx);
        let bounds = cx.debug_bounds("menu-text").unwrap();
        let at = |x| point(bounds.left() + px(x), bounds.center().y);
        cx.simulate_mouse_down(at(2.), gpui::MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(at(80.), gpui::MouseButton::Left, Modifiers::default());
        draw(cx);
        cx.simulate_mouse_up(at(80.), gpui::MouseButton::Left, Modifiers::default());
        draw(cx);
        assert!(cx.update(|window, cx| gpui_kit::base::TextSelection::has_selection(window, cx)));
        assert!(cx.opened_url().is_none());
        // Os dois eventos podem chegar no mesmo quadro, antes de a seleção sumir da tela.
        cx.update(|window, cx| {
            let position = at(175.);
            let modifiers = Modifiers::default();
            let button = gpui::MouseButton::Left;
            window.dispatch_event(gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position, modifiers, button, click_count: 1, first_mouse: false,
            }), cx);
            window.dispatch_event(gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                position, modifiers, button, click_count: 1,
            }), cx);
        });
        assert_eq!(cx.opened_url().as_deref(), Some(URL));
    }

    #[gpui::test]
    fn http_links_in_options_open_without_picking(cx: &mut TestAppContext) {
        const URL: &str = "http://127.0.0.1:8765/a_(b)?x=1&y=2#abcdef";
        struct Choice(bool);
        impl Render for Choice {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                gpui_kit::component::radio::Radio::new("choice").checked(self.0)
                    .child(div().debug_selector(|| "target".into())
                        .child(super::color_text(&format!("[Ver guia]({URL}) com a cor #3478E6."), "option")))
                    .child(div().debug_selector(|| "action".into()).child("Selecionar"))
                    .on_click(cx.listener(|this, _, _, _| this.0 = true))
            }
        }
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|_, _| Choice(false));
        cx.simulate_resize(size(px(640.), px(300.)));
        draw(cx);
        let target = cx.debug_bounds("target").unwrap();
        cx.simulate_click(point(target.left() + px(22.), target.center().y), Modifiers::default());
        assert_eq!(cx.opened_url().as_deref(), Some(URL));
        assert!(!view.read_with(cx, |choice, _| choice.0));
        let action = cx.debug_bounds("action").unwrap();
        cx.simulate_click(action.center(), Modifiers::default());
        assert!(view.read_with(cx, |choice, _| choice.0));
    }

    struct SelectionSurface { selected: bool }

    impl Render for SelectionSurface {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let press = super::OptionPress::new("test", window, cx);
            let menu = super::OptionPress::new("test-menu", window, cx);
            let option = crate::api::dto::AskOption {
                label: "Texto selecionável da opção".into(), description: "Descrição para copiar".into(), preview: None,
            };
            div().p_4().w(gpui::px(600.)).child(gpui_kit::base::TextSelectionLayer)
                .child(div().debug_selector(|| "copy-question".into()).child(super::color_text("Enunciado para copiar", "copy-question")))
                .child(div().debug_selector(|| "copy-option".into()).child(crate::app::ask_option(
                    press.track(gpui_kit::component::radio::Radio::new("copy-radio").checked(self.selected))
                        .on_click(press.guard(cx.listener(|this, _, _, cx| { this.selected = true; cx.notify(); }))),
                    &option, self.selected, false)))
                .child(div().w(px(240.)).debug_selector(|| "copy-menu".into()).child(
                    menu.track(super::menu_option("menu".into(), "Texto da opção de envio direto".into(), false))
                        .on_click(menu.guard(cx.listener(|this, _, _, cx| { this.selected = true; cx.notify(); })))))
        }
    }

    #[gpui::test]
    fn question_and_option_text_can_be_copied_without_picking(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|_, _| SelectionSurface { selected: false });
        draw(cx);
        for selector in ["copy-question", "copy-option", "copy-menu"] {
            let bounds = cx.debug_bounds(selector).unwrap();
            let start = if selector == "copy-menu" { bounds.center() } else { point(bounds.left() + px(38.), bounds.top() + px(12.)) };
            let end = point(start.x + px(90.), start.y);
            cx.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_move(end, gpui::MouseButton::Left, Modifiers::default());
            draw(cx);
            cx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::default());
            draw(cx);
            assert!(!view.read_with(cx, |view, _| view.selected), "copiar não marca a opção");
            let selected = cx.update(|window, cx| gpui_kit::base::TextSelection::selected_text(window, cx));
            assert!(!selected.is_empty(), "o arrasto seleciona o texto de {selector}");
            cx.update(|window, cx| gpui_kit::base::TextSelection::clear_for_window(window.window_handle().window_id(), cx));
        }
        let bounds = cx.debug_bounds("copy-option").unwrap();
        let label = point(bounds.left() + px(40.), bounds.top() + px(12.));
        cx.simulate_mouse_down(label, gpui::MouseButton::Left, Modifiers::default());
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.simulate_mouse_up(label, gpui::MouseButton::Left, Modifiers::default());
        assert!(!view.read_with(cx, |view, _| view.selected), "manter pressionado não responde");
        cx.simulate_mouse_down(label, gpui::MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(point(bounds.left(), bounds.bottom() + px(20.)), gpui::MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(label, gpui::MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(label, gpui::MouseButton::Left, Modifiers::default());
        assert!(!view.read_with(cx, |view, _| view.selected), "voltar ao início do arrasto não responde");
        cx.simulate_click(label, Modifiers::default());
        draw(cx);
        assert!(view.read_with(cx, |view, _| view.selected), "o clique curto continua respondendo");
    }

    #[gpui::test]
    fn minimizing_questions_preserves_the_draft_and_reopens_the_form(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.retain_a11y_tree(true);
            QuestionSurface { minimized: false, scroll: ScrollHandle::new(), long_question: false, space: None, card_max: None,
                input: cx.new(|cx| TextareaState::new(window, cx).default_value("Primeira linha\nSegunda linha")) }
        });
        cx.simulate_resize(size(px(680.), px(800.)));
        draw(cx);
        assert!(cx.debug_bounds("question-body").is_some());
        let minimize = cx.debug_bounds("ask-minimize");
        assert!(minimize.is_some(), "a pergunta precisa oferecer o botão Minimizar");
        cx.simulate_click(minimize.unwrap().center(), Modifiers::default());
        draw(cx);
        assert!(cx.debug_bounds("question-body").is_none());
        assert!(cx.debug_bounds("question-footer").is_none());
        let reopen = cx.debug_bounds("ask-pill").expect("a pílula precisa permitir reabrir");
        assert!(reopen.size.height <= px(40.), "a pergunta minimizada ocupa uma linha");
        cx.simulate_click(reopen.center(), Modifiers::default());
        draw(cx);
        assert!(cx.debug_bounds("question-body").is_some());
        assert!(cx.debug_bounds("question-footer").is_some());
        let snapshot = cx.update(|window, cx| { let _ = window.draw(cx); window.a11y_snapshot(None).unwrap() });
        assert!(snapshot.contains("Primeira linha") && snapshot.contains("Segunda linha"), "o rascunho reaparece inteiro: {snapshot}");
        assert!(!view.read_with(cx, |view, _| view.minimized));
    }

    #[gpui::test]
    fn long_question_scrolls_without_pushing_actions_out_of_a_short_window(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| QuestionSurface {
            minimized: false, scroll: ScrollHandle::new(), long_question: true, space: None, card_max: None,
            input: cx.new(|cx| TextareaState::new(window, cx)),
        });
        cx.simulate_resize(size(px(680.), px(480.)));
        draw(cx);
        let footer = cx.debug_bounds("question-footer").expect("as ações continuam visíveis");
        let body = cx.debug_bounds("question-body").unwrap();
        assert!(footer.bottom() < px(480.), "as ações precisam caber na janela: {footer:?}");
        assert!(body.size.height > px(1500.), "a pergunta não deve ser truncada");
        let position = point(body.left() + px(20.), body.top() + px(20.));
        cx.simulate_event(gpui::ScrollEvent { position, delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-1500.))),
            modifiers: Modifiers::default(), touch_phase: gpui::TouchPhase::Moved, ..Default::default() });
        draw(cx);
        assert!(view.read_with(cx, |view, _| view.scroll.offset().y) < px(0.), "o corpo comprido precisa rolar");
        assert_eq!(cx.debug_bounds("question-footer").unwrap(), footer, "rolar a pergunta não desloca as ações");
    }

    #[gpui::test]
    fn card_fits_the_question_space_and_keeps_header_and_tabs_while_scrolling(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| QuestionSurface {
            minimized: false, scroll: ScrollHandle::new(), long_question: true, space: Some(360.), card_max: None,
            input: cx.new(|cx| TextareaState::new(window, cx)),
        });
        cx.simulate_resize(size(px(680.), px(900.)));
        draw(cx);
        let space = cx.debug_bounds("space").unwrap();
        let card = cx.debug_bounds("ask-card").unwrap();
        assert!(card.size.height <= px(360.), "o cartão cabe na área: {card:?}");
        let (header, tabs, footer) = (cx.debug_bounds("ask-minimize").unwrap(), cx.debug_bounds("question-tabs").unwrap(),
            cx.debug_bounds("question-footer").unwrap());
        assert!(header.top() >= space.top() && footer.bottom() <= space.bottom(), "cabeçalho e ações dentro da área");
        let body = cx.debug_bounds("question-body").unwrap();
        cx.simulate_event(gpui::ScrollEvent { position: point(body.left() + px(20.), footer.top() - px(20.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-1500.))), modifiers: Modifiers::default(), touch_phase: gpui::TouchPhase::Moved, ..Default::default() });
        draw(cx);
        assert!(view.read_with(cx, |view, _| view.scroll.offset().y) < px(0.), "o corpo comprido precisa rolar");
        assert_eq!(cx.debug_bounds("ask-minimize").unwrap(), header, "rolar não esconde o cabeçalho");
        assert_eq!(cx.debug_bounds("question-tabs").unwrap(), tabs, "rolar não esconde as abas");
        assert_eq!(cx.debug_bounds("question-footer").unwrap(), footer, "rolar não desloca as ações");
    }

    #[gpui::test]
    fn card_shrinks_with_the_space_and_keeps_its_actions_in_view(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| QuestionSurface {
            minimized: false, scroll: ScrollHandle::new(), long_question: true, space: Some(200.), card_max: Some(360.),
            input: cx.new(|cx| TextareaState::new(window, cx)),
        });
        cx.simulate_resize(size(px(680.), px(900.)));
        draw(cx);
        let space = cx.debug_bounds("space").unwrap();
        let card = cx.debug_bounds("ask-card").unwrap();
        let (header, footer) = (cx.debug_bounds("ask-minimize").unwrap(), cx.debug_bounds("question-footer").unwrap());
        assert!(card.bottom() <= space.bottom(), "o cartão encolhe com a área, sem ser cortado: {card:?} {space:?}");
        assert!(header.top() >= space.top() && footer.bottom() <= space.bottom(), "cabeçalho e ações à vista");
    }

    /// A conversa com o espaço de cima do compositor e, ao lado, o painel: a pergunta vai a um ou ao outro conforme a
    /// decisão do encaixe com a largura real que o painel teria.
    struct DockSurface { scroll: ScrollHandle, side: crate::app::side::Side }

    const NAV: f32 = 240.;

    impl Render for DockSurface {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let width = self.side.fitted(f32::from(window.viewport_size().width), false, NAV, false);
            let docked = super::dock_wanted(false, false, true, width.is_some());
            let parts = || super::AskParts {
                progress: "0 de 1 respondidas".into(),
                tabs: None,
                body: div().flex().flex_col().children((0..3).map(|i| div().debug_selector(move || format!("ask-0-{i}")).h(px(48.)).child(format!("Opção {i}"))))
                    .into_any_element(),
                footer: div().debug_selector(|| "question-footer".into()).child("Enviar").into_any_element(),
            };
            let top = (!docked).then(|| { let p = parts(); card(p.progress, p.tabs, p.body, p.footer, &self.scroll, 360., |_, _, _| {}) });
            let height = f32::from(window.viewport_size().height);
            let panel = width.filter(|_| docked).map(|width| div().debug_selector(|| "side-panel".into()).w(px(width)).h_full().p_3()
                .child(super::panel(parts(), &self.scroll, height - super::SIDE_CHROME)));
            div().size_full().flex()
                .child(div().w(px(NAV)))
                .child(div().flex_1().flex().flex_col().justify_end()
                    .child(div().debug_selector(|| "top-space".into()).flex().flex_col().children(top)))
                .children(panel)
        }
    }

    #[gpui::test]
    fn docked_question_leaves_the_top_space_and_shows_every_option_in_the_panel(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| DockSurface { scroll: ScrollHandle::new(), side: Default::default() });
        cx.simulate_resize(size(px(1600.), px(900.)));
        draw(cx);
        assert!(cx.debug_bounds("ask-card").is_none(), "encaixada, a pergunta sai de cima do compositor");
        let panel = cx.debug_bounds("side-panel").expect("o painel cabe na janela larga");
        let form = cx.debug_bounds("ask-panel").expect("o formulário está no painel");
        assert!(form.left() >= panel.left() && form.bottom() <= panel.bottom(), "o formulário fica dentro do painel: {form:?} {panel:?}");
        for id in ["ask-0-0", "ask-0-1", "ask-0-2"] {
            let option = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} desenhada"));
            assert!(option.top() >= form.top() && option.bottom() <= form.bottom(), "{id} à vista no painel: {option:?}");
        }
        assert!(cx.debug_bounds("question-footer").is_some_and(|footer| footer.bottom() <= form.bottom()), "as ações ficam à vista");
    }

    #[gpui::test]
    fn question_stays_above_the_composer_when_the_panel_does_not_fit(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| DockSurface { scroll: ScrollHandle::new(), side: Default::default() });
        cx.simulate_resize(size(px(800.), px(900.)));
        draw(cx);
        assert!(cx.debug_bounds("ask-panel").is_none(), "sem espaço para o painel a pergunta não sai de cima");
        let space = cx.debug_bounds("top-space").unwrap();
        let card = cx.debug_bounds("ask-card").expect("o cartão segue em cima do compositor");
        assert!(card.top() >= space.top() && card.bottom() <= space.bottom());
    }

    struct FieldSurface(AnyInputState);

    impl Render for FieldSurface {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(500.)).child(field(&self.0, false))
        }
    }

    #[gpui::test]
    fn written_answer_has_room_for_multiple_lines_and_keeps_line_breaks(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| FieldSurface(new_input(false, window, cx)));
        draw(cx);
        let bounds = cx.debug_bounds("ask-answer").unwrap();
        assert!(bounds.size.height >= px(96.), "o campo precisa mostrar várias linhas: {bounds:?}");
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.simulate_input("Primeira linha");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("Segunda linha");
        draw(cx);
        assert_eq!(view.read_with(cx, |view, cx| view.0.value(cx)), "Primeira linha\nSegunda linha");
    }

    #[gpui::test]
    fn secret_answer_is_masked_and_keeps_the_value_for_sending(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.retain_a11y_tree(true);
            FieldSurface(new_input(true, window, cx))
        });
        draw(cx);
        let bounds = cx.debug_bounds("ask-answer").unwrap();
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.simulate_input("resposta-sigilosa-sintética");
        draw(cx);
        let snapshot = cx.update(|window, cx| { let _ = window.draw(cx); window.a11y_snapshot(None).unwrap() });
        assert!(!snapshot.contains("resposta-sigilosa-sintética"));
        assert_eq!(view.read_with(cx, |view, cx| view.0.value(cx)), "resposta-sigilosa-sintética");
    }

    #[test]
    fn parse_color_spans_detects_hex_and_rgb_and_ignores_issue_numbers() {
        use super::{ColorSpan::*, parse_color_spans};
        assert_eq!(
            parse_color_spans("colados no #000000/#060608, mais claro (#eef1f6)"),
            vec![
                Text("colados no "),
                Swatch { raw: "#000000", rgba: 0x0000_00ff },
                Text("/"),
                Swatch { raw: "#060608", rgba: 0x0606_08ff },
                Text(", mais claro ("),
                Swatch { raw: "#eef1f6", rgba: 0xeef1_f6ff },
                Text(")"),
            ]
        );
        assert_eq!(
            parse_color_spans("alfa #7cc6e626 e rgb(10, 20, 30)"),
            vec![
                Text("alfa "),
                Swatch { raw: "#7cc6e626", rgba: 0x7cc6_e626 },
                Text(" e "),
                Swatch { raw: "rgb(10, 20, 30)", rgba: 0x0a14_1eff },
            ]
        );
        // Números de PR/issue, hex com tamanho inválido, colado a palavra ou rgb fora de 0..=255 ficam como texto.
        for plain in [
            "Corrige PR #123 e #1234",
            "Hex quebrado #12345 ou #1234567 ou #123456789",
            "Colado foo#aabbcc ou #aabbcczz",
            "RGB inválido rgb(256, 0, 0) ou rgb(1, 2)",
        ] {
            assert_eq!(parse_color_spans(plain), vec![Text(plain)], "{plain}");
        }
    }

    struct PillSurface { opened: usize }

    impl Render for PillSurface {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(reopen_pill(1, 2, cx).on_click(cx.listener(|this, _, _, cx| { this.opened += 1; cx.notify(); })))
        }
    }

    #[gpui::test]
    fn the_minimized_question_pill_shows_where_it_stopped_and_reopens(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, _| { window.retain_a11y_tree(true); PillSurface { opened: 0 } });
        draw(cx);
        let pill = cx.debug_bounds("ask-pill").expect("a pílula precisa aparecer");
        assert!(pill.size.height <= px(32.), "a pílula ocupa uma linha, como o Ir para o fim");
        let snapshot = cx.update(|window, cx| { let _ = window.draw(cx); window.a11y_snapshot(None).unwrap() });
        assert!(snapshot.contains(&crate::i18n::tr_shared("ask_pilula_pergunta", &[])) && snapshot.contains("2/2"), "rótulo e etapa: {snapshot}");
        cx.simulate_click(pill.center(), Modifiers::default());
        draw(cx);
        assert_eq!(view.read_with(cx, |view, _| view.opened), 1);
    }

}
