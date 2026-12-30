//! Descrição da sessão: a linha sob o nome no cabeçalho da conversa. O texto mora no servidor (`PUT …/description`) e
//! chega pela linha da lista; sem ele, a linha mostra a tarefa do grupo.
use super::*;
use super::sidebar::{Target, Write};

/// Altura da linha, com ou sem o campo: o nome não sobe nem desce ao editar.
pub(crate) const LINE_HEIGHT: f32 = 18.;
/// Quanto o texto recém-gravado vence a lista sem ela o trazer. Passado isso a lista volta a mandar: um agente ou o `ppc`
/// pode ter trocado a descrição logo depois.
const SAVED_HOLD: Duration = Duration::from_secs(10);

/// Limite de pedidos seus que disparam tentativa de descrição automática numa mesma vida da sessão.
const AUTO_MAX_ATTEMPTS: usize = 3;

pub(super) struct DescriptionEdit { target: Target, input: Entity<InputState>, saving: bool, _events: Subscription }

#[derive(Default)]
pub(super) struct SessionDescription {
    editing: Option<DescriptionEdit>,
    /// O que o servidor respondeu ao gravar, até a lista trazer o mesmo: sem isto o texto antigo voltaria por um instante.
    saved: HashMap<Target, (Option<String>, Instant)>,
    /// Descrição sugerida que entra quando o "Renomear" da faixa de sugestão der certo, pelo nome de antes.
    pub(super) after_rename: HashMap<Target, String>,
    /// `(último total de pedidos, tentativas feitas)` desta vida do app para o preenchimento automático.
    auto_asked: HashMap<super::rename_suggest::Life, (usize, usize)>,
}

/// Decide se vale disparar `POST /sessions/{name}/description` agora: só sessão editável sem descrição, uma vez por
/// abertura e de novo com pedido novo, até o limite de tentativas. Sem pedido na página carregada também tenta: o
/// servidor lê a conversa inteira e responde 204 sem chamar o modelo quando não há pedido.
fn should_request_auto(editable: bool, read_only: bool, has_description: bool, asked: usize, previous: Option<(usize, usize)>) -> bool {
    editable
        && !read_only
        && !has_description
        && previous.is_none_or(|(last_asked, attempts)| attempts < AUTO_MAX_ATTEMPTS && asked > last_asked)
}

/// O pedido de preenchimento automático, depois do de nome quando os dois saem juntos.
pub(super) async fn post_auto_description(api: &Api, name: &str) {
    let _ = api.server_send(reqwest::Method::POST, &["sessions", name, "description"], None, 120).await;
}

/// O que o servidor grava: sem espaço nas pontas e cada trecho de espaços (quebra de linha também) virando um só; vazio
/// apaga.
pub(super) fn normalize(text: &str) -> Option<String> {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!joined.is_empty()).then_some(joined)
}

/// O texto da linha: a descrição, senão a tarefa do grupo.
pub(super) fn line_text(description: Option<&str>, pair_task: Option<&str>) -> Option<String> {
    description.and_then(normalize).or_else(|| pair_task.and_then(normalize))
}

/// A gravação recém-feita ainda vence a lista: dentro do prazo e com a lista sem o mesmo texto.
fn saved_wins(saved: Option<&str>, age: Duration, row: Option<&str>) -> bool {
    age < SAVED_HOLD && saved != row
}

/// O botão da linha parada: a descrição, ou o "Adicionar descrição" apagado quando não há. Sem clique: quem o põe na
/// tela liga o seu; a miniatura da novidade o usa assim.
pub(crate) fn description_button(text: Option<&str>, cx: &App) -> Button {
    description_control(text, false, cx)
}

fn description_label(text: String, wrap: bool) -> Div {
    div().min_w_0().when(theme::classic(), |el| el.text_size(px(13.)))
        .map(|el| if wrap { el.whitespace_normal().line_height(px(LINE_HEIGHT)).line_clamp(2).text_ellipsis() }
        else { el.truncate() }).child(text)
}

fn description_control(text: Option<&str>, wrap: bool, cx: &App) -> Button {
    let aria = tr_shared("session_description_aria", &[]);
    let label = text.map(str::to_owned).unwrap_or_else(|| tr_shared("session_description_add", &[]));
    Button::new("session-description")
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted()).hover(theme::hover()).active(theme::hover()))
        .map(|el| if wrap { el.h_auto().min_h(px(LINE_HEIGHT)).max_w_full() } else { el.h(px(LINE_HEIGHT)) })
        .p_0().min_w_0().flex_shrink(1.).rounded(px(4.))
        .accessibility_label(match text { Some(text) => format!("{aria}: {text}"), None => label.clone() })
        .when_some(text.map(str::to_owned), |button, text| button.tooltip(text))
        .child(div().min_w_0().px(px(2.)).flex().items_center().gap(px(4.)).text_xs()
            .text_color(if text.is_none() { theme::faint() } else { theme::muted() })
            .when(text.is_none(), |el| el.child(chrome::small_icon(IconName::Pencil, 12., theme::faint())))
            .child(description_label(label, wrap)))
}

/// A linha em volta do botão; vazia também fica à vista, senão ninguém descobre que dá para escrever ali.
pub(crate) fn description_line(button: impl IntoElement) -> Div {
    div().h(px(LINE_HEIGHT)).min_w_0().flex().items_center().child(button)
}

/// A linha em edição: o campo e, ao lado, a dica do Enter.
pub(crate) fn description_edit_line(field: impl IntoElement) -> Stateful<Div> {
    div().id("session-description-edit").h(px(LINE_HEIGHT)).min_w_0().flex().items_center().gap(px(8.))
        .child(div().flex_1().min_w(px(120.)).max_w(px(480.)).child(field))
        .child(div().min_w_0().flex_shrink(1.).truncate().text_xs().text_color(theme::faint())
            .child(tr_shared("session_description_hint", &[])))
}

/// Só o dono escreve, e só na sessão dele: par de fora, convidado e o orquestrador não têm descrição editável.
pub(super) fn editable(session: &SessionInfo) -> bool {
    session.guest_kind.is_none() && session.outside.is_none() && !session.orq()
}

impl Hangar {
    /// A descrição de agora: a recém-gravada enquanto a lista não a traz, senão a da lista.
    fn current_description(&mut self, target: &Target, row: Option<&str>) -> Option<String> {
        if let Some((text, at)) = self.session_description.saved.get(target) {
            if saved_wins(text.as_deref(), at.elapsed(), row) { return text.clone(); }
            self.session_description.saved.remove(target);
        }
        row.map(str::to_owned)
    }

    /// A linha sob o nome. `None` sem sessão ou sem nada a mostrar para quem não pode escrever; quem pode ganha o espaço
    /// reservado, para o cabeçalho não mudar ao passar o ponteiro.
    pub(super) fn render_header_description(&mut self, wrap: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let target = self.selected_target()?;
        let session = self.target_session(&target)?;
        let can_edit = editable(session);
        let (row, pair_task) = (session.description.clone(), session.pair_task.clone());
        let description = self.current_description(&target, row.as_deref());
        let aria = tr_shared("session_description_aria", &[]);
        if let Some(edit) = self.session_description.editing.as_ref().filter(|e| e.target == target && can_edit) {
            let line = description_edit_line(Input::new(&edit.input).xsmall().h(px(LINE_HEIGHT)).disabled(edit.saving).aria_label(aria))
                .on_action(cx.listener(|this, _: &Escape, window, cx| this.cancel_description_edit(window, cx)));
            return Some(popup::anchor(div().relative().min_w_0(), crate::tour::anchors::SESSION_DESCRIPTION).child(line).into_any_element());
        }
        let text = line_text(description.as_deref(), pair_task.as_deref());
        if !can_edit {
            let text = text?;
            let full = text.clone();
            return Some(div().id("session-description").min_h(px(LINE_HEIGHT)).min_w_0().flex().items_center().text_xs()
                .text_color(theme::muted()).aria_label(format!("{aria}: {text}"))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx))
                .child(description_label(text, wrap)).into_any_element());
        }
        let open = target.clone();
        // Um botão do kit: entra no Tab e responde a Enter e Espaço como ao clique.
        let button = description_control(text.as_deref(), wrap, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.start_description_edit(open.clone(), window, cx)));
        let line = description_line(button).when(wrap, |el| el.h_auto().min_h(px(LINE_HEIGHT)));
        Some(popup::anchor(div().relative().min_w_0(), crate::tour::anchors::SESSION_DESCRIPTION).child(line).into_any_element())
    }

    fn start_description_edit(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.target_session(&target).filter(|s| editable(s)).map(|s| s.description.clone()) else { return };
        // O campo começa com a descrição dela; a tarefa do grupo mostrada no lugar não é dela.
        let value = self.current_description(&target, row.as_deref()).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("session_description_add", &[])).default_value(value));
        let own = target.clone();
        let events = cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.commit_description(window, cx),
            // Sair do campo desiste, como o Esc; gravando, quem fecha é a resposta.
            InputEvent::Blur if this.session_description.editing.as_ref().is_some_and(|e| e.target == own && !e.saving) =>
                this.cancel_description_edit(window, cx),
            _ => {}
        });
        // Foco e seleção no quadro seguinte: o campo ainda não está na tela.
        let field = input.clone();
        cx.defer_in(window, move |_, window, cx| field.update(cx, |state, cx| { state.focus(window, cx); state.select_all(window, cx); }));
        self.session_description.editing = Some(DescriptionEdit { target, input, saving: false, _events: events });
        cx.notify();
    }

    fn cancel_description_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_description.editing.take().is_some() { self.root_focus.focus(window, cx); cx.notify(); }
    }

    fn commit_description(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.session_description.editing.as_ref() else { return };
        if edit.saving { return; }
        let (target, typed) = (edit.target.clone(), normalize(&edit.input.read(cx).value()));
        let row = self.target_session(&target).and_then(|s| s.description.clone());
        let current = self.current_description(&target, row.as_deref());
        if typed == current.as_deref().and_then(normalize) { self.cancel_description_edit(window, cx); return; }
        if let Some(edit) = self.session_description.editing.as_mut() { edit.saving = true; }
        self.write(target, Write::Description(typed.unwrap_or_default()), cx);
        cx.notify();
    }

    /// Gravou: o texto que o servidor guardou vale já, e o campo desta sessão fecha.
    pub(super) fn description_saved(&mut self, target: &Target, value: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let text = value.get("description").and_then(Value::as_str).map(str::to_owned);
        self.session_description.saved.insert(target.clone(), (text, Instant::now()));
        if self.session_description.editing.as_ref().is_some_and(|e| e.target == *target && e.saving) {
            self.cancel_description_edit(window, cx);
        }
    }

    /// Não gravou: o campo fica com o texto digitado, para tentar de novo ou desistir; a notificação diz o motivo.
    pub(super) fn description_failed(&mut self, target: &Target, error: &Failure) -> String {
        if let Some(edit) = self.session_description.editing.as_mut().filter(|e| e.target == *target) { edit.saving = false; }
        let why = match error.code.as_deref().or(Some(error.detail.as_str())) {
            Some("description_too_long") => crate::i18n::tr_web("description_too_long", &HashMap::new()),
            // 404 sem código é o servidor antigo, que não tem a rota; a sessão sumida vem com código.
            _ if error.status == Some(404) && error.code.is_none() => crate::i18n::tr_web("session_description_unsupported", &HashMap::new()),
            _ => None,
        }.unwrap_or_else(|| Self::fetch_failure(error));
        tr_shared("session_description_save_failed", &[("error", &why)])
    }

    /// O nome sugerido pegou: a descrição sugerida entra junto, só na sessão ainda sem descrição.
    pub(super) fn describe_after_rename(&mut self, old: &Target, new: &Target, cx: &mut Context<Self>) {
        let Some(text) = self.session_description.after_rename.remove(old) else { return };
        self.write(new.clone(), Write::Description(text), cx);
    }

    /// Marca a tentativa e devolve o pedido de preenchimento automático da descrição quando a sessão ainda não tem uma
    /// (inclusive já nomeadas e em qualquer harness).
    pub(super) fn auto_description_due(&mut self) -> Option<(Api, String)> {
        let target = self.selected_target()?;
        let (can_edit, read_only, row_desc) = self.target_session(&target).map(|s| (
            editable(s), s.read_only(), s.description.clone(),
        ))?;
        let life = self.rename_life(&target);
        life.1.as_ref()?;
        let asked = self.chat.events.iter().filter(|event| event.reached_agent()).count();
        let has_description = self.current_description(&target, row_desc.as_deref()).and_then(|d| normalize(&d)).is_some();
        let previous = self.session_description.auto_asked.get(&life).copied();
        if !should_request_auto(can_edit, read_only, has_description, asked, previous) { return None; }
        let api = self.machine_api(&target.server)?;
        let attempts = previous.map_or(0, |(_, count)| count) + 1;
        self.session_description.auto_asked.insert(life, (asked, attempts));
        Some((api, target.name))
    }

    /// Pede o nome (quando é a vez dele) e a descrição automática; os dois juntos saem em sequência, o nome primeiro,
    /// e a descrição só roda se o nome não a tiver gravado (o servidor confere). 204 e falha ficam calados.
    pub(super) fn request_name_and_description(&mut self, ask_name: bool) {
        let describe = self.auto_description_due();
        let describe = if ask_name { self.request_rename_suggestion(describe) } else { describe };
        if let Some((api, name)) = describe {
            self.runtime.spawn(async move { post_auto_description(&api, &name).await });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AUTO_MAX_ATTEMPTS, SAVED_HOLD, editable, line_text, normalize, saved_wins, should_request_auto};
    use crate::api::dto::SessionInfo;
    use std::time::Duration;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn normalize_trims_joins_spaces_and_empties_clear() {
        assert_eq!(normalize("  tela de\n\n  login\t nova "), Some("tela de login nova".into()));
        assert_eq!(normalize(" \n\t "), None);
        assert_eq!(normalize(""), None);
    }

    #[test]
    fn the_line_falls_back_to_the_group_task() {
        assert_eq!(line_text(Some("Ajustar o login"), Some("ABC-1 tela")), Some("Ajustar o login".into()));
        assert_eq!(line_text(None, Some(" ABC-1  tela ")), Some("ABC-1 tela".into()));
        assert_eq!(line_text(Some("   "), Some("ABC-1")), Some("ABC-1".into()), "descrição em branco não esconde a tarefa");
        assert_eq!(line_text(None, Some("")), None);
    }

    #[test]
    fn a_fresh_save_wins_only_until_the_list_brings_it_or_the_hold_ends() {
        let now = Duration::from_millis(200);
        assert!(saved_wins(Some("nova"), now, Some("velha")), "a lista ainda traz a antiga");
        assert!(saved_wins(None, now, Some("velha")), "apagada vale antes de a lista confirmar");
        assert!(!saved_wins(Some("nova"), now, Some("nova")), "a lista confirmou");
        assert!(!saved_wins(Some("nova"), SAVED_HOLD, Some("outra")), "passou o prazo: a lista manda");
    }

    #[test]
    fn only_the_owner_edits() {
        let own = SessionInfo { name: "x".into(), ..Default::default() };
        assert!(editable(&own));
        assert!(!editable(&SessionInfo { guest_kind: Some("pair".into()), ..own.clone() }), "par de fora: só leitura");
        assert!(!editable(&SessionInfo { guest_kind: Some("share".into()), ..own.clone() }), "convidado");
        assert!(!editable(&SessionInfo { provider: "orq".into(), ..own }), "orquestrador");
    }

    #[test]
    fn auto_description_triggers_once_per_new_request_up_to_the_cap() {
        assert!(should_request_auto(true, false, false, 1, None));
        assert!(should_request_auto(true, false, false, 12, None), "sessão já em andamento com muitos pedidos ainda tenta");
        assert!(should_request_auto(true, false, false, 0, None), "pedido fora da página carregada: o servidor lê a conversa");
        assert!(!should_request_auto(true, false, true, 1, None), "já tem descrição");
        assert!(!should_request_auto(false, false, false, 1, None), "não editável");
        assert!(!should_request_auto(true, true, false, 1, None), "somente leitura");
        assert!(!should_request_auto(true, false, false, 12, Some((12, 1))), "mesma quantidade de pedidos");
        assert!(should_request_auto(true, false, false, 13, Some((12, 1))), "novo pedido tenta de novo se a anterior foi fraca");
        assert!(!should_request_auto(true, false, false, 14, Some((13, AUTO_MAX_ATTEMPTS))), "passou do teto de tentativas");
    }
}
