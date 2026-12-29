//! A pasta de trabalho do assistente próprio, guardada no servidor: é por lá que ele abre sessões, sem o app.
use super::*;
use super::super::folder_dialog::FolderAsk;

/// A resposta de `/api/own-assistant`. `base`: onde as pastas das sessões nascem, para ler; `None`, não há onde.
#[derive(Debug, PartialEq, Deserialize)]
struct Saved { folder: String, base: Option<String> }

#[derive(Debug, PartialEq)]
enum Trouble {
    /// Servidor de antes da rota.
    OldServer,
    Failed(String),
}

#[derive(Default)]
pub(super) struct WorkFolder {
    /// O servidor de quem é o resto; outro no lugar, tudo se lê de novo.
    server: Option<String>,
    saved: Option<Saved>,
    trouble: Option<Trouble>,
    /// Conta os pedidos: só a resposta do último vale.
    asked: u64,
}

/// A frase embaixo do campo, e se ela é um problema.
fn hint(saved: Option<&Saved>, trouble: Option<&Trouble>) -> (String, bool) {
    match (trouble, saved) {
        (Some(Trouble::OldServer), _) => (tr("own_assistant_folder_old_server"), false),
        (Some(Trouble::Failed(why)), _) => (why.clone(), true),
        (None, None) => (tr("loading"), false),
        (None, Some(Saved { folder, base: None })) if folder.is_empty() => (tr("own_assistant_folder_nowhere"), true),
        (None, Some(Saved { folder, base: None })) => (tr("own_assistant_folder_gone").replace("{pasta}", folder), true),
        (None, Some(Saved { folder, base: Some(base) })) => {
            (tr(if folder.is_empty() { "own_assistant_folder_default" } else { "own_assistant_folder_sub" }).replace("{pasta}", base), false)
        }
    }
}

impl Hangar {
    /// Manda o nome, que dá nome à pasta padrão, e traz a pasta gravada. Vale também na conexão: o assistente abre sessões sem
    /// ninguém passar por esta tela. Sem nome aqui, fica o que outro computador gravou.
    pub(in crate::app) fn sync_own_work(&mut self, cx: &mut Context<Self>) {
        let config = &self.own_assistant.config;
        if !config.on { return; }
        let change = if config.name.is_empty() { serde_json::json!({}) } else { serde_json::json!({ "name": config.name }) };
        self.save_own_work(change, cx);
    }

    /// A pessoa mudou o nome: vale também o que ela apagou.
    pub(super) fn rename_own_work(&mut self, cx: &mut Context<Self>) {
        if self.own_assistant.config.on { self.save_own_work(serde_json::json!({ "name": self.own_assistant.config.name }), cx); }
    }

    /// A tela aberta com outro servidor, ou depois de uma falha, pergunta de novo.
    pub(super) fn load_own_work(&mut self, cx: &mut Context<Self>) {
        let server = self.api.as_ref().map(Api::identity);
        if server.is_some() && self.own_assistant.form.work.server != server { self.sync_own_work(cx); }
    }

    pub(super) fn forget_own_work(&mut self) { self.own_assistant.form.work.server = None; }

    fn save_own_work(&mut self, change: Value, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { return };
        let work = &mut self.own_assistant.form.work;
        let server = Some(api.identity());
        if work.server != server { (work.server, work.saved, work.trouble) = (server, None, None); }
        work.asked += 1;
        let asked = work.asked;
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::PUT, &["own-assistant"], Some(change), 20).await }, cx, move |this: &mut Self, result, _| {
            let work = &mut this.own_assistant.form.work;
            if work.asked != asked { return; }
            match result.map(serde_json::from_value::<Saved>) {
                Ok(Ok(saved)) => (work.saved, work.trouble) = (Some(saved), None),
                Ok(Err(_)) => work.trouble = Some(Trouble::Failed(tr("invalid_response"))),
                Err(error) => {
                    crate::log_line(&format!("assistant: work folder not saved: {:?} {:?}", error.status, error.code));
                    work.trouble = Some(if matches!(error.status, Some(404 | 405)) { Trouble::OldServer } else { Trouble::Failed(Self::fetch_failure(&error)) });
                }
            }
        });
    }

    fn choose_own_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let opened = api.identity();
        let ask = FolderAsk { title: tr("own_assistant_folder_title"), hint: tr("own_assistant_folder_pick"), machine: self.server_label(cx) };
        self.open_folder_dialog(api, ask, window, cx, move |this, path, _, cx| {
            // O caminho é da máquina que abriu o seletor.
            if this.api.as_ref().is_some_and(|api| api.identity() == opened) { this.save_own_work(serde_json::json!({ "folder": path }), cx); }
        });
    }

    /// O botão com a pasta e, embaixo, onde as pastas das sessões nascem.
    pub(super) fn render_own_work(&self, cx: &mut Context<Self>) -> (AnyElement, Div) {
        let work = &self.own_assistant.form.work;
        let chosen = work.saved.as_ref().filter(|saved| !saved.folder.is_empty());
        let label = chosen.map_or_else(|| tr("own_assistant_folder_choose"), |saved| saved.base.clone().unwrap_or_else(|| saved.folder.clone()));
        let off = work.saved.is_none();
        let row = div().flex().items_center().gap(px(10.))
            .child(Button::new("own-assistant-folder").outline().small().disabled(off).accessibility_label(tr("own_assistant_folder"))
                .child(div().flex().items_center().gap(px(6.)).child(chrome::small_icon(IconName::Folder, 13., theme::muted()))
                    // O fim do caminho é o que diz qual pasta é: corta no começo.
                    .child(div().max_w(px(360.)).overflow_hidden().whitespace_nowrap().text_ellipsis_start().child(label)))
                .on_click(cx.listener(|this, _, window, cx| this.choose_own_work(window, cx))))
            .when(chosen.is_some(), |el| el.child(Button::new("own-assistant-folder-clear").ghost().small().label(tr("own_assistant_folder_clear"))
                .on_click(cx.listener(|this, _, _, cx| this.save_own_work(serde_json::json!({ "folder": "" }), cx)))));
        let (text, wrong) = hint(work.saved.as_ref(), work.trouble.as_ref());
        (row.into_any_element(), div().text_size(px(12.)).text_color(if wrong { theme::danger_text() } else { theme::faint() }).whitespace_normal().child(text))
    }
}

#[cfg(test)]
mod tests {
    use super::{Saved, Trouble, hint};

    #[test]
    fn the_hint_says_where_the_folders_are_born_or_what_is_wrong() {
        let saved = |folder: &str, base: Option<&str>| Saved { folder: folder.into(), base: base.map(Into::into) };
        let (text, wrong) = hint(Some(&saved("", Some("~/projetos/Jarvis"))), None);
        assert!(text.contains("~/projetos/Jarvis") && !wrong, "{text}");
        assert!(!hint(Some(&saved("/srv/x", Some("/srv/x"))), None).1);
        let (text, wrong) = hint(Some(&saved("/srv/sumiu", None)), None);
        assert!(text.contains("/srv/sumiu") && wrong, "{text}");
        assert!(hint(Some(&saved("", None)), None).1);
        assert!(!hint(None, Some(&Trouble::OldServer)).1);
        assert_eq!(hint(None, Some(&Trouble::Failed("caiu".into()))), ("caiu".to_owned(), true));
    }
}
