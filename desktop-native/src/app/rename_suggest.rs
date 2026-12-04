//! Faixa "Renomear para X?" da sessão de nome genérico: o servidor gera o nome, a lista o traz, um clique renomeia.
use super::*;
use super::sidebar::Target;
use super::session_description::normalize;

/// A sessão numa vida dela: outra sessão aberta depois com o mesmo nome não herda o pedido nem a recusa.
pub(super) type Life = (Target, Option<String>);

#[derive(Default)]
pub(super) struct RenameSuggest {
    /// Quantos pedidos seus a conversa tinha no último pedido desta vida do app: a sugestão fica no servidor e volta pela
    /// linha da lista, e só a fraca é pedida de novo, quando chega pedido seu depois dela.
    asked: HashMap<Life, usize>,
    /// "Agora não" clicado: some na hora, antes de a lista refletir a recusa.
    pub(super) dismissed: HashSet<Life>,
    /// "Outra" esperando o servidor.
    pub(super) again: HashSet<Target>,
}

/// A descrição sugerida que o "Renomear" grava junto: só na sessão ainda sem descrição, e só com sugestão de verdade.
pub(super) fn description_to_apply(description: Option<&str>, suggestion: Option<&str>) -> Option<String> {
    if description.and_then(normalize).is_some() { return None; }
    suggestion.and_then(normalize)
}

/// Mesmo teto de nome do servidor (`session_open/resolve.rs`).
const NAME_MAX: usize = 64;

/// Nome que o Hangar inventou pela pasta: `<pasta>`, `<pasta>-N`, `sessao` ou `sessao-N`. Só filtra o pedido; quem decide é
/// o servidor, que responde 409 ao nome escolhido por alguém.
pub(super) fn looks_generic(name: &str, cwd: &str) -> bool {
    let folder = cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
    let base = Some(sanitize(folder)).filter(|b| !b.is_empty()).unwrap_or_else(|| "sessao".into());
    let fit = |base: &str, suffix: &str| format!("{}{suffix}", base[..base.len().min(NAME_MAX - suffix.len())].trim_end_matches('-'));
    let from = |base: &str| name == fit(base, "") || name.rsplit_once('-').is_some_and(|(_, n)|
        (1..8).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()) && name == fit(base, &format!("-{n}")));
    from(&base) || from("sessao")
}

/// `sanitize_session_name` do servidor.
/// shortcut: sem NFKD a letra acentuada some em vez de virar a base ("ação" → "ao"); pasta acentuada não ganha sugestão
/// até o app ter normalização Unicode.
fn sanitize(name: &str) -> String {
    let clean = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if name.chars().all(clean) && !name.starts_with('-') && !name.ends_with('-') { return name.to_owned(); }
    let ascii: String = name.chars().filter(char::is_ascii).collect();
    ascii.trim().chars().map(|c| if clean(c) { c } else { '-' }).collect::<String>().trim_matches('-').to_owned()
}

impl Hangar {
    pub(super) fn rename_life(&self, target: &Target) -> Life {
        // Só a conversa: o `lifecycle_id` chega depois do plugin e trocaria a chave no meio da vida.
        (target.clone(), self.target_session(target).and_then(|s| s.jsonl.clone()))
    }

    /// Pede a sugestão da aberta uma vez por sessão nesta vida do app, e a fraca de novo a cada pedido seu. 204 e falha
    /// ficam calados: ninguém pediu nada. Com o pedido de nome saindo, a descrição automática (`describe`) vai depois
    /// dele, na mesma tarefa; sem ele, `describe` volta para quem chamou mandar sozinho.
    pub(super) fn request_rename_suggestion(&mut self, describe: Option<(Api, String)>) -> Option<(Api, String)> {
        let Some(target) = self.selected_target() else { return describe };
        let Some(session) = self.target_session(&target) else { return describe };
        if session.read_only() || (session.rename_suggestion.is_some() && !session.rename_weak)
            || !looks_generic(&session.name, session.cwd.as_deref().unwrap_or_default()) { return describe; }
        let asked = self.chat.events.iter().filter(|event| event.kind == "user_msg" && !event.queued()).count();
        if asked == 0 { return describe; }
        let life = self.rename_life(&target);
        if life.1.is_none() { return describe; }
        if self.rename_suggest.asked.get(&life).is_some_and(|&last| !session.rename_weak || asked <= last) { return describe; }
        let Some(api) = self.machine_api(&target.server) else { return describe };
        self.rename_suggest.asked.insert(life, asked);
        self.runtime.spawn(async move {
            // O executor do ditado gera o nome; o prazo cobre a fila dele.
            let _ = api.server_send(reqwest::Method::POST, &["sessions", target.name.as_str(), "rename-suggestion"], None, 120).await;
            if let Some((api, name)) = describe { super::session_description::post_auto_description(&api, &name).await; }
        });
        None
    }

    /// Faixa da aberta, enquanto a linha traz a sugestão e ninguém disse "Agora não".
    pub(super) fn render_rename_suggestion(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let target = self.selected_target()?;
        if self.rename_suggest.dismissed.contains(&self.rename_life(&target)) { return None; }
        let session = self.target_session(&target)?;
        let suggestion = session.rename_suggestion.clone().filter(|s| *s != session.name && !session.read_only())?;
        let state = Strip { weak: session.rename_weak, renaming: self.is_renaming(&target), again: self.rename_suggest.again.contains(&target) };
        let description = description_to_apply(session.description.as_deref(), session.description_suggestion.as_deref());
        let (dismiss, again, apply) = (target.clone(), target.clone(), target.clone());
        let name = suggestion.clone();
        let accept = move |this: &mut Self, cx: &mut Context<Self>| {
            if this.is_renaming(&apply) { return; }
            this.keep_description_suggestion(&apply);
            this.rename_session_to(apply.clone(), name.clone(), cx);
        };
        // Conversa nova: o nome é um botão que abre o renomear com ele, para mudar antes de aceitar.
        if crate::appearance::conversation_beta() {
            let edit_name = suggestion.clone();
            return Some(beta_rename_strip(&suggestion, description.as_deref(), state,
                // Renomeando, o nome não abre outra edição: o segundo pedido sairia com o nome antigo.
                |button| button.on_click(cx.listener(move |this, _, window, cx| if !this.is_renaming(&target) {
                    this.start_session_rename_with(target.clone(), Some(edit_name.clone()), window, cx);
                })),
                |button| button.on_click(cx.listener(move |this, _, _, cx| this.another_rename_suggestion(again.clone(), cx))),
                |button| button.on_click(cx.listener(move |this, _, _, cx| this.dismiss_rename_suggestion(dismiss.clone(), cx))),
                |button| popup::anchor(div(), crate::tour::anchors::RENAME_APPLY)
                    .child(button.on_click(cx.listener(move |this, _, _, cx| accept(this, cx)))), cx)
                .into_any_element());
        }
        Some(rename_strip(&suggestion, description.as_deref(), state,
            |button| button.on_click(cx.listener(move |this, _, _, cx| this.dismiss_rename_suggestion(dismiss.clone(), cx))),
            |button| button.on_click(cx.listener(move |this, _, _, cx| this.another_rename_suggestion(again.clone(), cx))),
            // Só a faixa de verdade leva a âncora da dica; a miniatura das novidades não.
            |button| popup::anchor(div(), crate::tour::anchors::RENAME_APPLY)
                .child(button.on_click(cx.listener(move |this, _, _, cx| accept(this, cx)))))
            .into_any_element())
    }

    /// Guarda, pelo nome de antes, a descrição que entra quando o renomear der certo; sem ela, esquece a de outro clique.
    fn keep_description_suggestion(&mut self, target: &Target) {
        let text = self.target_session(target)
            .and_then(|s| description_to_apply(s.description.as_deref(), s.description_suggestion.as_deref()));
        match text {
            Some(text) => { self.session_description.after_rename.insert(target.clone(), text); }
            None => { self.session_description.after_rename.remove(target); }
        }
    }
}

/// O que a faixa mostra além do nome: o aviso de pouco contexto e quem está esperando o servidor.
#[derive(Clone, Copy, Default)]
pub(crate) struct Strip { pub weak: bool, pub renaming: bool, pub again: bool }

/// A faixa por dado simples: a aberta liga o clique nos botões (`dismiss`, `again` e `apply` recebem cada um), a
/// miniatura das novidades (`crate::news`) usa a mesma sem clique.
pub(crate) fn rename_strip<E: IntoElement>(suggestion: &str, description: Option<&str>, state: Strip, dismiss: impl FnOnce(Button) -> Button,
    again: impl FnOnce(Button) -> Button, apply: impl FnOnce(Button) -> E) -> Stateful<Div> {
    let title = tr_shared("rename_suggest_title", &[("name", suggestion)]);
    let busy = state.renaming || state.again;
    let actions = [
        again(Button::new("rename-suggest-again").small().ghost().label(tr_shared("rename_suggest_again", &[]))
            .loading(state.again).disabled(busy)).into_any_element(),
        dismiss(Button::new("rename-suggest-dismiss").small().ghost().label(tr_shared("rename_suggest_dismiss", &[])).disabled(busy)).into_any_element(),
        apply(Button::new("rename-suggest-apply").small().primary().label(tr_shared("rename_suggest_apply", &[]))
            .loading(state.renaming).disabled(busy)).into_any_element(),
    ];
    div().id("rename-suggest").py_2().flex().items_center().gap_2().border_t_1().border_color(theme::border())
        .role(Role::Group).aria_label(title.clone())
        .child(div().flex_1().min_w_0().flex().flex_col().child(div().text_sm().truncate().child(title))
            .when_some(description, |el, text| el.child(div().text_xs().text_color(theme::muted()).truncate()
                .child(format!("{} {text}", tr_shared("rename_suggest_description", &[])))))
            .when(state.weak, |el| el.child(div().text_xs().text_color(theme::muted()).truncate().child(tr_shared("rename_suggest_weak", &[])))))
        .children(actions)
}

/// A sugestão de nome da conversa nova: uma linha só, discreta como a faixa clássica, com o nome num botão que abre o
/// renomear (`edit`) para mudar antes de aceitar; "Outra" (`again`) pede outro nome na hora.
pub(crate) fn beta_rename_strip<E: IntoElement>(suggestion: &str, description: Option<&str>, state: Strip, edit: impl FnOnce(Button) -> Button,
    again: impl FnOnce(Button) -> Button, dismiss: impl FnOnce(Button) -> Button, apply: impl FnOnce(Button) -> E, cx: &App) -> Stateful<Div> {
    let title = tr_shared("rename_suggest_title", &[("name", suggestion)]);
    let busy = state.renaming || state.again;
    // Um botão do kit: entra no Tab e responde a Enter e Espaço como ao clique; o contorno pontilhado mora no filho.
    let name = edit(Button::new("rename-suggest-edit")
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
        .h_auto().p_0().min_w_0().flex_shrink(1.).rounded(px(5.)).disabled(busy)
        .tooltip(tr("beta_rename_click")).accessibility_label(format!("{}: {suggestion}", tr("beta_rename_edit")))
        .child(div().min_w_0().flex().items_center().gap(px(4.)).px(px(4.)).rounded(px(5.)).border_1().border_dashed()
            .border_color(theme::border_strong()).text_color(theme::text())
            // O nome encolhe e corta com reticências: inteiro, ele cobriria os botões em conversa estreita.
            .child(div().min_w_0().truncate().font_family(theme::MONO).text_size(px(12.5)).child(suggestion.to_string()))
            .child(chrome::small_icon(IconName::Pencil, 12., theme::faint()))));
    div().id("rename-suggest").py(px(6.)).flex().items_center().gap_2().border_t_1().border_color(theme::border())
        .role(Role::Group).aria_label(title)
        .child(div().flex_1().min_w_0().flex().items_center().gap(px(6.)).text_sm().text_color(theme::muted())
            .child(div().flex_none().child(tr("rename_beta_label")))
            .child(name)
            // A descrição sugerida, depois do nome; corta antes dele em conversa estreita.
            .when_some(description, |el, text| el.child(div().min_w_0().flex_shrink(2.).truncate().text_xs()
                .child(format!("{} {text}", tr_shared("rename_suggest_description", &[])))))
            .when(state.weak, |el| el.child(div().min_w_0().truncate().text_xs().text_color(theme::faint()).child(tr("rename_beta_weak")))))
        .child(again(Button::new("rename-suggest-again").small().ghost().label(tr_shared("rename_suggest_again", &[]))
            .loading(state.again).disabled(busy)))
        .child(dismiss(Button::new("rename-suggest-dismiss").small().ghost().label(tr_shared("rename_suggest_dismiss", &[])).disabled(busy)))
        .child(apply(Button::new("rename-suggest-apply").small().ghost().label(tr_shared("rename_suggest_apply", &[]))
            .loading(state.renaming).disabled(busy)))
}

#[cfg(test)]
mod tests {
    use super::{description_to_apply, looks_generic};
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn generic_names_are_the_ones_the_folder_gave() {
        let cwd = "/home/x/Projetos/hangar";
        assert!(looks_generic("hangar", cwd));
        assert!(looks_generic("hangar-2", cwd));
        assert!(looks_generic("sessao-3", cwd));
        assert!(looks_generic("sessao", "/"));
        assert!(!looks_generic("ABC-123-Coordenadora", cwd));
        assert!(!looks_generic("etiquetas-maquina-conta", cwd));
        assert!(!looks_generic("hangar-x", cwd));
    }

    #[test]
    fn the_suggested_description_goes_only_to_a_session_without_one() {
        assert_eq!(description_to_apply(None, Some(" Ajustar  o login ")), Some("Ajustar o login".into()));
        assert_eq!(description_to_apply(Some("  "), Some("Ajustar o login")), Some("Ajustar o login".into()), "em branco conta como sem");
        assert_eq!(description_to_apply(Some("Já tem"), Some("Ajustar o login")), None);
        assert_eq!(description_to_apply(None, Some("   ")), None);
        assert_eq!(description_to_apply(None, None), None);
    }
}
