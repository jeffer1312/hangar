//! O cartão "Criar PM no Help": a PM que o Assistente montou e espera o dono. Projeto, tipo e responsável em cima; o
//! título e a descrição embaixo, com Editar (a descrição vira campo), Dispensar e Criar PM. Enviado, ele sai da vista: o
//! registro "PM criada" com o "Abrir no Help" fica no lugar.
use super::*;

/// O `tool` do cartão do Hangar que cria PM pelo `ppc help-pm` do servidor.
const HELP_CREATE: &str = "help_create";

/// O cartão é a PM proposta para o Help.
pub(super) fn is_help_create(card: &Card) -> bool {
    matches!(&card.body, CardBody::Action { integration, tool, .. } if integration == HANGAR_INTEGRATION && tool == HELP_CREATE)
}

/// O responsável como a pessoa lê: "eu" é ela, sem nenhum (ou "triagem") a PM cai na Triagem.
fn assignee(value: Option<&str>) -> String {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) if v.eq_ignore_ascii_case("eu") => tr_shared("assistant_help_me", &[]),
        Some(v) if v.eq_ignore_ascii_case("triagem") => tr_shared("assistant_help_triage", &[]),
        Some(v) => v.to_owned(),
        None => tr_shared("assistant_help_triage", &[]),
    }
}

/// A versão afetada pedida, ou "Sem versão" quando o dono disse que não tem; `None` quando não vai nada.
fn version(versions: Option<String>, without: bool) -> Option<String> {
    versions.or_else(|| without.then(|| tr_shared("assistant_help_no_version", &[])))
}

impl Hangar {
    pub(super) fn render_help_card(&self, card: &Card, cx: &mut Context<Self>) -> AnyElement {
        let CardBody::Action { arguments, .. } = &card.body else { return div().into_any_element() };
        if card.state == CardState::Sent { return div().into_any_element(); }
        let text = |key: &str| arguments.get(key).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
        let busy = self.assistant.busy.contains(&card.id);
        let editing = self.assistant.reply_edit.as_ref().filter(|(id, _)| *id == card.id).map(|(_, input)| input.clone());
        let title_field = editing.as_ref().and(self.assistant.reply_title.clone());
        let id = |what: &str| SharedString::from(format!("assistant-help-{what}-{}", card.id));
        let field = |label: String, value: String| div().flex_1().min_w(px(110.)).px(px(9.)).py(px(6.)).rounded(px(8.)).border_1().border_color(theme::border())
            .child(div().text_size(px(11.)).text_color(theme::faint()).child(label))
            .child(div().text_size(px(13.)).text_color(theme::text()).truncate().child(value));
        let header = div().flex().items_center().gap(px(10.)).px(px(14.)).pt(px(12.)).pb(px(8.))
            .child(div().flex_none().size(px(30.)).rounded(px(8.)).border_1().border_color(theme::border_strong()).bg(theme::raised())
                .flex().items_center().justify_center().child(chrome::small_icon(IconName::Ticket, 16., theme::accent_text())))
            .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr_shared("assistant_help_title", &[])));
        let fields = div().flex().flex_wrap().gap(px(8.)).px(px(14.)).pb(px(10.))
            .child(field(tr_shared("assistant_help_project", &[]), "PM".to_owned()))
            .child(field(tr_shared("assistant_help_kind", &[]), text("tipo").unwrap_or_default()))
            .child(field(tr_shared("assistant_help_assignee", &[]), assignee(text("responsavel").as_deref())))
            // Versão e equipe só quando vão no pedido: o cartão mostra tudo o que sai para o Help.
            .children(version(text("versoes"), arguments.get("sem_versao").and_then(Value::as_bool) == Some(true))
                .map(|value| field(tr_shared("assistant_help_version", &[]), value)))
            .children(text("equipe").map(|value| field(tr_shared("assistant_help_team", &[]), value)));
        let description = match editing {
            Some(input) => div().mt(px(4.)).p(px(8.)).rounded(px(8.)).bg(theme::elevated()).border_1().border_color(theme::border_strong()).text_size(px(13.))
                .child(Textarea::new(&input).appearance(false).aria_label(tr_shared("assistant_help_body", &[]))).into_any_element(),
            None => div().text_size(px(12.5)).line_height(px(19.)).text_color(theme::body_text()).whitespace_normal()
                .child(text("body").unwrap_or_default()).into_any_element(),
        };
        let body = div().mx(px(14.)).mb(px(12.)).px(px(11.)).py(px(9.)).rounded(px(8.)).border_1().border_color(theme::border()).flex().flex_col().gap(px(3.))
            .child(div().text_size(px(11.)).text_color(theme::faint()).child(tr_shared("assistant_help_body", &[])))
            .child(match title_field {
                // A mesma moldura do campo da descrição logo abaixo.
                Some(field) => div().mb(px(4.)).p(px(8.)).rounded(px(8.)).bg(theme::elevated()).border_1().border_color(theme::border_strong()).text_size(px(13.))
                    .child(gpui_kit::component::input::Input::new(&field).appearance(false).aria_label(tr_shared("assistant_help_title_field", &[])))
                    .into_any_element(),
                None => div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal()
                    .child(text("titulo").unwrap_or_default()).into_any_element(),
            })
            .child(description);
        let state = state_text(card).map(|line| div().text_xs().whitespace_normal().text_color(match card.state {
            CardState::Failed => theme::danger_text(), CardState::Uncertain => theme::warning(), _ => theme::muted() }).child(line));
        let error = self.assistant.card_errors.get(&card.id).cloned()
            .map(|e| div().id(id("error")).role(Role::Alert).text_xs().text_color(theme::danger_text()).whitespace_normal().child(e));
        let buttons = card_open(card).then(|| {
            let (edit, hide, go) = (card.id.clone(), card.id.clone(), card.id.clone());
            let editing = self.assistant.reply_edit.as_ref().is_some_and(|(id, _)| *id == card.id);
            let first = if editing {
                Button::new(id("save")).small().outline().label(tr_shared("assistant_help_save", &[])).loading(busy).disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.save_reply_edit(edit.clone(), cx)))
            } else {
                Button::new(id("edit")).small().outline().label(tr_shared("assistant_help_edit", &[])).disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.start_reply_edit(edit.clone(), window, cx)))
            };
            div().flex().items_center().gap(px(8.))
                .child(first)
                .child(Button::new(id("hide")).small().outline().label(tr_shared("assistant_help_dismiss", &[])).disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.assistant_card_action(hide.clone(), "hide", cx))))
                .child(div().w(px(1.)).h(px(18.)).bg(theme::border_strong()))
                .child(Button::new(id("go")).small().primary().icon(IconName::Check).label(tr_shared("assistant_help_create", &[])).loading(busy).disabled(busy || editing)
                    .on_click(cx.listener(move |this, _, _, cx| this.assistant_card_action(go.clone(), "approve", cx))))
        });
        let footer = div().flex().flex_wrap().items_center().gap(px(8.)).px(px(12.)).py(px(9.)).border_t_1().border_color(theme::border())
            .child(div().flex_1().min_w(px(120.)).flex().flex_col().gap_1().children(state).children(error))
            .children(buttons);
        // Na coluna da conversa, como os outros cartões de pedido.
        in_column(div().id(id("card")).w_full().rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::ask_card_bg())
            .shadow(theme::card_shadow()).overflow_hidden()
            .child(header).child(fields).child(body).child(footer)).py_2()
            .into_any_element()
    }
}
