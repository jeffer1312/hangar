//! O cartão de uma ação que o Assistente fez (ou tentou) direto, na conversa: `Message::done`.
use super::*;
use gpui_kit::base::Button as Press;
use hangar_api::assistant::{DoneAction, DoneKind};

/// Marca o lugar do alvo no título traduzido: o texto em volta vem da chave, o alvo vai em negrito.
const TARGET: &str = "\u{1}";

/// O ícone de cada ação; a integração com logo mostra o logo.
fn icon(kind: DoneKind) -> IconName {
    match kind {
        DoneKind::Send => IconName::MessageSquare,
        DoneKind::NewSession => IconName::SquareTerminal,
        DoneKind::CloseSession => IconName::SquareX,
        DoneKind::RenameSession | DoneKind::DescribeSession => IconName::Pencil,
        DoneKind::TaskCreate | DoneKind::TaskDelete | DoneKind::TaskChange | DoneKind::TaskRun | DoneKind::TaskEnable | DoneKind::TaskDisable => IconName::CalendarClock,
        DoneKind::Memory => IconName::BookMarked,
        DoneKind::HelpCreate | DoneKind::HelpComment => IconName::Ticket,
        DoneKind::Message => IconName::MessageSquare,
        DoneKind::Integration | DoneKind::Other => IconName::Plug,
    }
}

/// O título no idioma da tela e onde fica o alvo nele (para o negrito). Na integração, a chave muda com o que se sabe: sem
/// alvo não sobra dois-pontos; sem o nome do app, "numa integração"; sem resposta, "talvez".
pub(super) fn title(done: &DoneAction) -> (String, Option<std::ops::Range<usize>>) {
    let failed = done.failed.is_some();
    let key = match done.kind {
        DoneKind::Send => "assistant_done_send".to_owned(),
        DoneKind::NewSession => "assistant_done_new_session".to_owned(),
        DoneKind::CloseSession => "assistant_done_close_session".to_owned(),
        DoneKind::RenameSession => "assistant_done_rename".to_owned(),
        DoneKind::DescribeSession => "assistant_done_describe".to_owned(),
        DoneKind::TaskCreate => "assistant_done_task_create".to_owned(),
        DoneKind::TaskDelete => "assistant_done_task_delete".to_owned(),
        DoneKind::TaskChange => "assistant_done_task_change".to_owned(),
        DoneKind::TaskRun => "assistant_done_task_run".to_owned(),
        DoneKind::TaskEnable => "assistant_done_task_enable".to_owned(),
        DoneKind::TaskDisable => "assistant_done_task_disable".to_owned(),
        DoneKind::Memory => "assistant_done_memory".to_owned(),
        DoneKind::HelpCreate => "assistant_done_help_create".to_owned(),
        DoneKind::HelpComment => "assistant_done_help_comment".to_owned(),
        DoneKind::Message | DoneKind::Integration | DoneKind::Other => {
            let family = if done.kind == DoneKind::Message { "assistant_done_message" } else { "assistant_done_integration" };
            format!("{family}{}{}", if done.app.is_some() { "" } else { "_noapp" }, if done.target.is_some() { "" } else { "_plain" })
        }
    };
    let help = matches!(done.kind, DoneKind::HelpCreate | DoneKind::HelpComment);
    let unsure = done.uncertain.is_some() && (help || (done.app.is_some() && matches!(done.kind, DoneKind::Message | DoneKind::Integration | DoneKind::Other)));
    let key = if failed { format!("{key}_failed") } else if unsure { format!("{key}_uncertain") } else { key };
    let app = done.app.clone().unwrap_or_default();
    let text = tr_shared(&key, &[("target", TARGET), ("app", &app)]);
    let target = done.target.clone().unwrap_or_default();
    match text.find(TARGET) {
        Some(at) => (text.replacen(TARGET, &target, 1), Some(at..at + target.len())),
        None => (text, None),
    }
}

impl Hangar {
    /// O registro da ação: ícone (ou logo), ✓ e o título com o alvo em negrito, a hora, o detalhe, o texto que foi
    /// junto e o atalho. Falhou: borda e ícone laranja, com o motivo.
    pub(super) fn render_done_action(&self, m: &Message, done: &DoneAction, cx: &mut Context<Self>) -> AnyElement {
        let failed = done.failed.is_some();
        // Sem resposta do envio: aviso, não falha (o pedido pode ter saído).
        let unsure = !failed && done.uncertain.is_some();
        let warn = theme::warning_text();
        let alert = failed || unsure;
        let tile = div().flex_none().size(px(30.)).rounded(px(8.)).border_1().flex().items_center().justify_center()
            .border_color(if failed { theme::warning().opacity(0.45) } else if unsure { theme::warning().opacity(0.3) } else { theme::border() }).bg(theme::raised())
            .child(match done.logo.filter(|_| !alert) {
                Some(logo) => img(feed::logo_image(logo)).size(px(17.)).into_any_element(),
                None if failed => chrome::small_icon(IconName::TriangleAlert, 16., warn).into_any_element(),
                None if unsure => chrome::small_icon(IconName::CircleAlert, 16., warn).into_any_element(),
                None => chrome::small_icon(icon(done.kind), 16., theme::muted()).into_any_element(),
            });
        let (text, bold) = title(done);
        let title = StyledText::new(text).with_highlights(bold.map(|range| (range, HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })));
        let head = div().flex().items_start().gap(px(6.))
            .when(!alert, |el| el.child(div().flex_none().child(chrome::small_icon(IconName::Check, 16., theme::success_text()))))
            .child(div().flex_1().min_w_0().text_size(px(13.)).line_height(px(16.)).text_color(if failed { warn } else { theme::text() }).whitespace_normal().child(title))
            .child(div().flex_none().text_xs().text_color(theme::faint()).child(when(&m.at)));
        let detail = self.done_detail(done, cx).map(|line| div().text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(line));
        let reason = done.failed.clone().map(|why| div().text_size(px(12.)).text_color(warn).whitespace_normal().child(why));
        let unsure_line = done.uncertain.clone().filter(|_| unsure).map(|why| div().flex().flex_col()
            .child(div().text_size(px(12.)).text_color(warn).whitespace_normal().child(tr_shared(if matches!(done.kind, DoneKind::HelpCreate | DoneKind::HelpComment) { "assistant_done_help_uncertain_hint" } else { "assistant_done_uncertain_hint" }, &[])))
            .child(div().text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(why)));
        // Falhou: o que ia junto continua à vista, para saber o que não saiu.
        // Feita, a citação fica em duas linhas; falhou ou ficou sem resposta, inteira: é o que não saiu (ou talvez saiu).
        let quote = done.text.clone().map(|text| div().mt(px(2.)).pl(px(10.)).border_l_2().border_color(theme::border_strong())
            .text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().when(!alert, |el| el.line_clamp(2).text_ellipsis()).child(text));
        let open = done.session.clone().filter(|_| !failed && matches!(done.kind, DoneKind::Send | DoneKind::NewSession | DoneKind::RenameSession | DoneKind::DescribeSession));
        // O atalho contornado do mock: 28 px, ícone e texto.
        let link = |id: String, label: String| Press::new(SharedString::from(id)).mt(px(6.)).h(px(28.)).px(px(10.)).gap(px(6.)).rounded(px(7.)).cursor_pointer()
            .border_1().border_color(theme::border_strong()).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
            .hover(|s| s.bg(theme::hover())).focus_visible(|s| s.border_color(theme::accent()))
            .child(chrome::small_icon(IconName::ExternalLink, 13., theme::muted())).child(label);
        let action = match (open, done.kind) {
            (Some(session), _) => Some(link(format!("assistant-done-{}-open", m.id), tr("assistant_open_session"))
                .on_click(cx.listener(move |this, _, window, cx| this.open_suggestion_session(None, &session, window, cx))).into_any_element()),
            (None, DoneKind::Memory) if !failed => Some(link(format!("assistant-done-{}-memory", m.id), tr_shared("assistant_done_view_memory", &[]))
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(settings::Page::Memory, window, cx))).into_any_element()),
            // Só endereço https: a url vem do `ppc`, e o atalho não abre outro esquema.
            (None, DoneKind::HelpCreate | DoneKind::HelpComment) if !failed && done.url.as_deref().is_some_and(|url| url.starts_with("https://")) => {
                let url = done.url.clone().unwrap_or_default();
                Some(link(format!("assistant-done-{}-help", m.id), tr_shared("assistant_done_open_help", &[]))
                    .on_click(move |_, _, cx| cx.open_url(&url)).into_any_element())
            }
            _ => None,
        };
        div().id(SharedString::from(format!("assistant-done-{}", m.id))).w_full().flex().gap(px(12.)).p(px(12.)).rounded(px(12.)).border_1()
            .border_color(if failed { theme::warning().opacity(0.5) } else if unsure { theme::warning().opacity(0.35) } else { theme::border() }).bg(theme::ask_card_bg())
            .child(tile)
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                .child(head).children(detail).children(reason).children(unsure_line).children(quote)
                .children(action.map(|a| div().flex().child(a))))
            .into_any_element()
    }

    /// A linha cinza: onde a sessão abriu, quando a tarefa roda, em que camada a nota ficou, o nome de antes.
    fn done_detail(&self, done: &DoneAction, cx: &App) -> Option<String> {
        let parts: Vec<String> = match done.kind {
            DoneKind::NewSession => {
                let machine = self.suggestion_machine_text(&self.suggestion_machines(), done.machine.as_deref(), cx);
                [Some(machine).filter(|m| !m.is_empty()), done.cwd.as_deref().map(|cwd| match crate::app::search::home_short(cwd) { s if s == "~" => "~/".to_owned(), s => s }),
                    done.provider.as_deref().map(|p| create::provider_name(p).to_owned()), done.effort.as_deref().map(controls::effort_label)]
                    .into_iter().flatten().collect()
            }
            DoneKind::TaskCreate | DoneKind::TaskChange | DoneKind::TaskRun | DoneKind::TaskEnable => done.when.as_deref().map(when).filter(|at| !at.is_empty())
                .map(|at| tr_shared("assistant_done_next_run", &[("when", &at)])).into_iter().collect(),
            DoneKind::Memory => vec![tr_shared("assistant_done_memory_layer", &[])],
            DoneKind::RenameSession => done.from.as_deref().map(|from| tr_shared("assistant_done_renamed_from", &[("name", from)])).into_iter().collect(),
            _ => Vec::new(),
        };
        let parts: Vec<String> = parts.into_iter().chain(done.note.clone()).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    use super::{DoneAction, DoneKind, TARGET, title};

    #[test]
    fn the_title_bolds_exactly_the_target() {
        let done = DoneAction { kind: DoneKind::Send, target: Some("revisar-pr-1055".into()), ..DoneAction::default() };
        let (text, bold) = title(&done);
        assert!(!text.contains(TARGET));
        assert_eq!(&text[bold.expect("o alvo em negrito")], "revisar-pr-1055");
        let failed = DoneAction { failed: Some("caiu".into()), ..done };
        let (text, bold) = title(&failed);
        assert_ne!(text, title(&DoneAction { failed: None, ..failed.clone() }).0, "a falha tem outro título");
        assert_eq!(&text[bold.expect("o alvo em negrito")], "revisar-pr-1055");
        let plain = DoneAction { kind: DoneKind::Message, app: Some("Slack".into()), ..DoneAction::default() };
        let (text, bold) = title(&plain);
        assert!(text.contains("Slack") && bold.is_none(), "sem destinatário, sem negrito: {text}");
        let bare = DoneAction { kind: DoneKind::Integration, app: Some("Gmail".into()), ..DoneAction::default() };
        assert!(!title(&bare).0.trim_end().ends_with(':'), "sem alvo, sem dois-pontos solto");
        let unsure = DoneAction { uncertain: Some("sem resposta".into()), target: Some("Rafael".into()), ..plain.clone() };
        assert_ne!(title(&unsure).0, title(&DoneAction { uncertain: None, ..unsure.clone() }).0, "sem resposta tem título próprio");
    }
}
