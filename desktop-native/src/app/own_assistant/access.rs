//! A chave que a página do assistente próprio usa nas rotas do Hangar: emitida pela máquina quando a pessoa liga, guardada à
//! parte do resto da configuração e entregue só à origem ligada. Sai daqui e da máquina quando o site muda, o assistente é
//! desligado ou a pessoa a tira.
use super::*;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Access {
    /// A máquina que a emitiu, como o app a guarda (`servers::norm`).
    pub(super) server: String,
    /// O nome dela, para quando sair do app.
    #[serde(default)]
    pub(super) label: String,
    pub(super) device_id: String,
    /// Onde a página alcança essa máquina.
    pub(super) url: String,
    pub(super) token: String,
    /// A única origem que a recebe.
    pub(super) origin: String,
}

/// Chave que já saiu daqui e a máquina ainda não confirmou que tirou.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) struct Ending { server: String, #[serde(default)] label: String, device_id: String }

/// A retirada de uma chave na máquina dela.
pub(super) enum Taking {
    /// Em voo. `again`: pediram de novo no meio, e a falha vale outra tentativa.
    Sent { again: bool },
    /// `refused`: a máquina só a aceita de quem tem a senha dela.
    Failed { refused: bool },
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Keys { access: Option<Access>, ending: Vec<Ending> }

impl Keys {
    fn end(&mut self, old: Access) {
        let old = Ending { server: old.server, label: old.label, device_id: old.device_id };
        if !self.ending.contains(&old) { self.ending.push(old); }
    }

    pub(super) fn replace(&mut self, next: Access) {
        if let Some(old) = self.access.take() { self.end(old); }
        // A máquina troca a chave na mesma entrada: tirar a anterior levaria a nova junto.
        self.ending.retain(|old| (&old.server, &old.device_id) != (&next.server, &next.device_id));
        self.access = Some(next);
    }

    fn take_away(&mut self) -> bool {
        let old = self.access.take();
        let had = old.is_some();
        if let Some(old) = old { self.end(old); }
        had
    }

    fn grant(&self, origin: &str) -> Option<(&str, &str)> {
        self.access.as_ref().filter(|key| key.origin == origin).map(|key| (key.url.as_str(), key.token.as_str()))
    }

    /// A primeira chave que a máquina não tirou, e se ela recusou. A que está em voo ainda pode sair sem aviso.
    fn stuck(&self, taking: &HashMap<Ending, Taking>) -> Option<(&Ending, bool)> {
        self.ending.iter().find_map(|old| match taking.get(old) {
            Some(Taking::Sent { .. }) => None,
            Some(Taking::Failed { refused }) => Some((old, *refused)),
            None => Some((old, false)),
        })
    }

    /// A chave ainda vale para o assistente configurado.
    fn fits(&self, config: &Config) -> bool {
        self.access.as_ref().is_none_or(|key| config.on && config.site().is_some_and(|site| site.origin == key.origin))
    }
}

impl Hangar {
    pub(super) fn load_own_keys(&mut self) {
        match file("assistant-access.json").map(|path| appearance::read_json::<Keys>(&path)) {
            Some(Ok(Some(keys))) => self.own_assistant.keys = keys,
            Some(Err(error)) => crate::log_line(&format!("assistant: keys: {error}")),
            _ => {}
        }
    }

    /// Só o dono do computador lê o arquivo (`save_json`), como o das conexões.
    pub(super) fn save_own_keys(&mut self, cx: &mut Context<Self>) {
        static WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
        self.own_assistant.key_saves += 1;
        let (keys, generation) = (self.own_assistant.keys.clone(), self.own_assistant.key_saves);
        let write = async move {
            tokio::task::spawn_blocking(move || appearance::save_json(file("assistant-access.json"), generation, &WRITTEN, &keys)).await
                .map_err(|error| Failure::local(error.to_string()))?.map_err(|error| Failure::local(error.to_string()))
        };
        run_no_window(&self.runtime, write, cx, move |this: &mut Self, result, cx| {
            if this.own_assistant.key_saves != generation { return; }
            if std::mem::replace(&mut this.own_assistant.keys_unsaved, result.is_err()) != result.is_err() { cx.notify(); }
            if let Err(error) = result { crate::log_line(&format!("assistant: keys not saved: {}", error.detail)); }
        });
    }

    /// Responde à página que pediu a chave.
    pub(super) fn give_own_access(&self, page: &Entity<Page>, cx: &mut Context<Self>) {
        let page = page.read(cx);
        let grant = self.own_assistant.keys.grant(page.origin());
        // O caminho até a máquina muda com a rede: vale o que responde agora; sem ele, o do aceite.
        let now = self.own_assistant.keys.access.as_ref().and_then(|key| self.machine_api(&key.server)?.owner_url());
        page.give_access(grant.map(|(url, token)| (now.as_deref().unwrap_or(url), token)));
    }

    /// A chave mudou: as páginas abertas que a pediram ficam sabendo.
    pub(super) fn own_access_changed(&self, cx: &mut Context<Self>) {
        for (page, _) in self.own_assistant.tab.iter().chain(&self.own_assistant.strip_page) {
            if page.read(cx).asked_access() { self.give_own_access(page, cx); }
        }
    }

    /// Site trocado ou assistente desligado: a chave não vale mais.
    pub(super) fn check_own_access(&mut self, cx: &mut Context<Self>) {
        if !self.own_assistant.keys.fits(&self.own_assistant.config) { self.take_own_access(cx); }
    }

    fn take_own_access(&mut self, cx: &mut Context<Self>) {
        if !self.own_assistant.keys.take_away() { return; }
        self.save_own_keys(cx);
        self.own_access_changed(cx);
        self.end_own_keys(None, cx);
        cx.notify();
    }

    /// Tira na máquina as chaves que já saíram daqui. A que não respondeu fica anotada até a lista dela voltar.
    pub(super) fn end_own_keys(&mut self, server: Option<&str>, cx: &mut Context<Self>) {
        for old in self.own_assistant.keys.ending.clone() {
            if server.is_some_and(|server| server != old.server) { continue; }
            if let Some(Taking::Sent { again }) = self.own_assistant.keys_taking.get_mut(&old) { *again = true; } else { self.end_own_key(old, cx); }
        }
    }

    fn end_own_key(&mut self, old: Ending, cx: &mut Context<Self>) {
        let Some(api) = self.machine_api(&old.server) else { return };
        let id = old.device_id.clone();
        self.own_assistant.keys_taking.insert(old.clone(), Taking::Sent { again: false });
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::DELETE, &["connect", "devices", &id], None, 20).await }, cx, move |this: &mut Self, result, cx| {
            let again = matches!(this.own_assistant.keys_taking.remove(&old), Some(Taking::Sent { again: true }));
            if let Err(error) = result && error.code.as_deref() != Some("connect_device_unknown") {
                crate::log_line(&format!("assistant: old key still valid: status {:?}, code {:?}", error.status, error.code));
                // Saiu da lista no meio: a máquina reusou a entrada para a chave nova, e tirá-la de novo levaria a nova.
                if !this.own_assistant.keys.ending.contains(&old) { return; }
                let refused = error.code.as_deref() == Some("connect_device_not_yours");
                this.own_assistant.keys_taking.insert(old.clone(), Taking::Failed { refused });
                if again { this.end_own_key(old, cx); }
                return;
            }
            this.own_assistant.keys.ending.retain(|ending| *ending != old);
            this.save_own_keys(cx);
        });
    }

    /// Em Configurações: de que máquina é a chave e o botão que a tira.
    pub(super) fn render_own_key(&self, cx: &mut Context<Self>) -> Option<Div> {
        let key = self.own_assistant.keys.access.as_ref()?;
        // Fora do app, `vault_machine_label` diria o nome da máquina ativa.
        let machine = if self.server_entry(&key.server).is_none() && !key.label.is_empty() { key.label.clone() } else { self.vault_machine_label(&key.server, cx) };
        let note = |text: String, color: Hsla| div().text_size(px(12.)).text_color(color).whitespace_normal().child(text);
        Some(div().w_full().max_w(px(560.)).flex().items_center().gap(px(16.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr("own_assistant_key")))
                .child(note(tr("own_assistant_key_sub").replace("{machine}", &machine), theme::faint()))
                .when(self.own_assistant.keys_unsaved, |el| el.child(note(tr("own_assistant_key_unsaved"), theme::warning_text()))))
            .child(press("own-assistant-key-remove", Look::Plain).child(tr("own_assistant_key_remove"))
                .on_click(cx.listener(|this, _, _, cx| this.take_own_access(cx)))))
    }

    /// A máquina que ainda não confirmou a retirada: até lá a chave antiga vale nela.
    pub(super) fn render_own_ending(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.own_assistant.keys_unsaved && self.own_assistant.keys.access.is_none() {
            return Some(warned(tr("own_assistant_key_stays"), tr("retry"), cx.listener(|this, _, _, cx| this.save_own_keys(cx))));
        }
        let (old, refused) = self.own_assistant.keys.stuck(&self.own_assistant.keys_taking)?;
        if self.server_entry(&old.server).is_none() {
            let (gone, machine) = (old.clone(), if old.label.is_empty() { &old.server } else { &old.label });
            return Some(warned(tr("own_assistant_key_orphan").replace("{machine}", machine), tr("close"), cx.listener(move |this, _, _, cx| {
                this.own_assistant.keys.ending.retain(|ending| *ending != gone);
                this.save_own_keys(cx);
                cx.notify();
            })));
        }
        let text = tr(if refused { "own_assistant_key_refused" } else { "own_assistant_key_ending" }).replace("{machine}", &self.vault_machine_label(&old.server, cx));
        Some(warned(text, tr("retry"), cx.listener(|this, _, _, cx| this.end_own_keys(None, cx))))
    }
}

fn warned(text: String, action: String, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    div().flex().flex_col().items_start().gap(px(8.))
        .child(div().w_full().child(crate::app::settings::settings_alert_banner(theme::Alert::Warning, text)))
        .child(press("own-assistant-key-warned", Look::Plain).child(action).on_click(on_click))
}

#[cfg(test)]
mod tests {
    use super::{Access, Config, HashMap, Keys, Taking};

    fn key(server: &str, id: &str, origin: &str) -> Access {
        Access { server: server.into(), label: "Casa".into(), device_id: id.into(), url: format!("{server}/"), token: format!("chave-{id}"), origin: origin.into() }
    }

    const PAGE: &str = "https://assistant.test";

    #[test]
    fn only_the_connected_origin_gets_the_key() {
        let mut keys = Keys::default();
        assert_eq!(keys.grant(PAGE), None);
        keys.replace(key("http://casa", "a", PAGE));
        assert_eq!(keys.grant(PAGE), Some(("http://casa/", "chave-a")));
        for other in ["https://assistant.test:8443", "http://assistant.test", "https://x.assistant.test", ""] { assert_eq!(keys.grant(other), None, "{other}"); }
    }

    #[test]
    fn a_key_left_behind_is_taken_from_its_machine_and_the_new_one_never_is() {
        let mut keys = Keys::default();
        keys.replace(key("http://casa", "a", PAGE));
        keys.replace(key("http://casa", "a", PAGE));
        assert!(keys.ending.is_empty(), "a mesma entrada, com a chave trocada");
        keys.replace(key("http://vps", "b", PAGE));
        assert!(keys.take_away() && !keys.take_away());
        let left: Vec<_> = keys.ending.iter().map(|old| (old.server.as_str(), old.device_id.as_str())).collect();
        assert_eq!(left, [("http://casa", "a"), ("http://vps", "b")]);
        keys.replace(key("http://casa", "a", PAGE));
        assert_eq!(keys.ending.len(), 1, "ligado de novo na mesma entrada, ela não sai mais");
    }

    #[test]
    fn only_a_key_the_machine_did_not_take_is_warned_about() {
        let mut keys = Keys::default();
        for (server, id) in [("http://casa", "a"), ("http://vps", "b")] {
            keys.replace(key(server, id, PAGE));
            keys.take_away();
        }
        let (casa, vps) = (keys.ending[0].clone(), keys.ending[1].clone());
        let mut taking = HashMap::new();
        assert!(keys.stuck(&taking) == Some((&casa, false)), "sem conexão com a máquina, ninguém pediu ainda");
        taking.insert(casa.clone(), Taking::Sent { again: true });
        taking.insert(vps.clone(), Taking::Sent { again: false });
        assert!(keys.stuck(&taking).is_none(), "em voo");
        taking.insert(vps.clone(), Taking::Failed { refused: true });
        assert!(keys.stuck(&taking) == Some((&vps, true)));
        taking.insert(casa.clone(), Taking::Failed { refused: false });
        assert!(keys.stuck(&taking) == Some((&casa, false)), "a recusa de uma máquina não vale para a outra");
    }

    #[test]
    fn the_key_leaves_with_the_address_or_the_switch() {
        let mut keys = Keys::default();
        let config = |on, url: &str| Config { on, url: url.into(), ..Default::default() };
        assert!(keys.fits(&config(false, "")), "sem chave, nada a tirar");
        keys.replace(key("http://casa", "a", PAGE));
        assert!(keys.fits(&config(true, "https://assistant.test/desk")));
        for (on, url) in [(false, "https://assistant.test"), (true, "https://outro.test"), (true, "")] { assert!(!keys.fits(&config(on, url)), "{on} {url}"); }
    }
}
