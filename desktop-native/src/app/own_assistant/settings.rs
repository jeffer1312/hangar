//! Configurações › Assistente: a escolha entre o Assistente do Hangar e o próprio, e os campos do próprio.
use super::*;
use crate::app::settings::{settings_alert_banner, page_kit::{card, seg, seg_option, toggle}};
use crate::app::vault::Entry;
use gpui_kit::component::menu::PopupMenuItem;

/// A gravação espera a pessoa parar de digitar.
const TYPING_PAUSE: Duration = Duration::from_millis(700);
const ICON_SWAP: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="8" width="14" height="11" rx="3"/><path d="M12 8V4M9 13h.01M15 13h.01M2 13v2M22 13v2"/></svg>"#;

#[derive(Default)]
pub(in crate::app) struct Form {
    fields: Option<Fields>,
    save: Option<Task<()>>,
    /// As senhas do cofre; `None` até chegarem.
    entries: Option<Result<Vec<Entry>, String>>,
    reading: bool,
    pub(super) work: super::work_folder::WorkFolder,
}

struct Fields { name: Entity<InputState>, url: Entity<InputState>, strip: Entity<InputState>, _events: Vec<Subscription> }

/// O que dizer de um endereço digitado: inválido, ou aberto sem microfone (a página só o pede em `https` ou nesta máquina).
#[derive(Debug, PartialEq)]
pub(super) enum Address { Empty, Good, NoMicrophone, Bad }

pub(super) fn address(text: &str) -> Address {
    if text.trim().is_empty() { return Address::Empty; }
    let Some(site) = AssistantSite::new(text, false, false) else { return Address::Bad };
    let Ok(url) = url::Url::parse(&site.url) else { return Address::Bad };
    let local = crate::api::is_loopback(&url) || url.host_str().is_some_and(|name| name.ends_with(".localhost"));
    if url.scheme() == "https" || local { Address::Good } else { Address::NoMicrophone }
}

/// O que a escolha pede ao Assistente do Hangar.
#[derive(Debug, PartialEq)]
enum Handover { Off, On, Nothing }

/// `asked`: a pessoa acabou de marcar que os dois ficam ligados; sem isso, desligado noutro aparelho ele fica desligado.
/// `hangar_on`: ele está ligado em alguma máquina.
fn handover(config: &Config, asked: bool, hangar_on: bool) -> Handover {
    match (config.on, config.together) {
        (true, true) if !hangar_on && (asked || config.resume) => Handover::On,
        (true, false) if hangar_on && config.active() => Handover::Off,
        (false, _) if config.resume => Handover::On,
        _ => Handover::Nothing,
    }
}

/// Uma das duas opções de quem é o assistente, sem o clique; a novidade desenha as mesmas.
pub(crate) fn mode_option(own: bool, pressed: bool, window: &mut Window, cx: &App) -> gpui_kit::base::Button {
    let (id, key) = if own { ("own-assistant-on", "own_assistant_mode_own") } else { ("own-assistant-off", "own_assistant_mode_hangar") };
    seg_option(SharedString::from(id), tr(key), pressed, false, window, cx)
}

impl Hangar {
    fn own_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.own_assistant.form.fields.is_some() { return; }
        let config = &self.own_assistant.config;
        let mut events = Vec::new();
        let [name, url, strip] = [(&config.name, tr("own_assistant_name_hint")), (&config.url, "https://".to_owned()), (&config.strip_url, "https://".to_owned())].map(|(value, hint)| {
            let value = value.clone();
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(value));
            events.push(cx.subscribe_in(&input, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.own_assistant.form.save = Some(cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(TYPING_PAUSE).await;
                        let _ = this.update_in(cx, |this, window, cx| this.commit_own_fields(window, cx));
                    }));
                    cx.notify();
                }
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_own_fields(window, cx),
                _ => {}
            }));
            input
        });
        self.own_assistant.form.fields = Some(Fields { name, url, strip, _events: events });
    }

    fn commit_own_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.own_assistant.form.save = None;
        let Some(fields) = &self.own_assistant.form.fields else { return };
        let read = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let next = Config { name: read(&fields.name), url: read(&fields.url), strip_url: read(&fields.strip), ..self.own_assistant.config.clone() };
        self.set_own_config(next, window, cx);
    }

    /// Os campos nascem de novo com o que está gravado.
    pub(super) fn forget_own_fields(&mut self) { (self.own_assistant.form.fields, self.own_assistant.form.save) = (None, None); }

    pub(super) fn set_own_config(&mut self, next: Config, window: &mut Window, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.own_assistant.config, next);
        let now = &self.own_assistant.config;
        if before == *now {
            // Escolher de novo o do Hangar repete o religar que falhou.
            if !now.on && now.resume { self.hand_over(window, cx); }
            return;
        }
        let (was, active, chosen, renamed) = (before.active(), now.active(), before.on != now.on, before.name != now.name);
        let together = before.together != now.together;
        let moved = before.url != now.url;
        // Página de outro endereço, ou modo desligado: as abertas saem, e com elas o microfone.
        if !active || moved || before.strip_url != now.strip_url || before.login != now.login {
            self.drop_strip(window, cx);
            self.own_assistant_leave(cx);
            (self.own_assistant.tab, self.own_assistant.strip_page) = (None, None);
        }
        if moved {
            if let Some(old) = self.own_assistant.icon.take() { cx.drop_image(old, None); }
            self.own_assistant.icon_png.clear();
            self.own_assistant.icon_read = true;
            store_icon(&self.runtime, None);
        }
        self.check_own_access(cx);
        if chosen || together || active != was { self.hand_over(window, cx); }
        if renamed { self.rename_own_work(cx); } else if chosen { self.sync_own_work(cx); }
        self.save_own_assistant();
        self.own_assistant_changed(window, cx);
        cx.notify();
    }

    /// Deixa o Assistente do Hangar de acordo com a escolha: desliga o que o próprio substitui e religa o que ele tinha
    /// desligado. Com outra troca em voo, espera por ela: o pedido feito no meio se perderia.
    fn hand_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Também espera a resposta das máquinas: antes dela não se sabe em qual o do Hangar está ligado.
        let config = &self.own_assistant.config;
        // Com os dois juntos, espera também a dona: logo depois de um desligar, a resposta dela ainda é a de antes.
        let asking = config.on && (config.together || self.assistant_owner_api().is_none()) && !self.assistant.pending.is_empty();
        self.own_assistant.handover = (asking || self.assistant_switching()).then(|| cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let _ = this.update_in(cx, |this, window, cx| this.hand_over(window, cx));
        }));
        if self.own_assistant.handover.is_some() { return; }
        match handover(&self.own_assistant.config, self.own_assistant.asked, self.assistant_owner_api().is_some()) {
            Handover::Off => {
                self.own_assistant.config.resume = true;
                self.save_own_assistant();
                self.set_assistant_everywhere(false, window, cx, |this, result, _, cx| this.own_switch_done(result, cx));
            }
            Handover::On => self.set_assistant_everywhere(true, window, cx, |this, result, _, cx| {
                if result.is_ok() { (this.own_assistant.config.resume, this.own_assistant.asked) = (false, false); this.save_own_assistant(); }
                this.own_switch_done(result, cx);
            }),
            Handover::Nothing => {
                self.own_assistant.asked = false;
                // Já ligado junto: a lembrança de religar não serve mais, e o ligaria depois de um desligar noutro aparelho.
                let config = &mut self.own_assistant.config;
                if config.on && config.together && std::mem::take(&mut config.resume) { self.save_own_assistant(); }
            }
        }
    }

    /// A pessoa mexeu no interruptor do Assistente do Hangar: vale o que ela pôs, o religar pendente não o desfaz, e
    /// desligado ele não atende mais junto com o próprio.
    pub(in crate::app) fn own_resume_settled(&mut self, hangar_on: bool) {
        self.own_assistant.asked = false;
        let config = &mut self.own_assistant.config;
        let mut changed = std::mem::take(&mut config.resume);
        if !hangar_on { changed |= std::mem::take(&mut config.together); }
        if changed { self.save_own_assistant(); }
    }

    fn own_switch_done(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.assistant_switch_failed(result.err());
        cx.notify();
    }

    fn load_own_entries(&mut self, cx: &mut Context<Self>) {
        if cfg!(target_os = "macos") || self.own_assistant.form.reading || self.own_assistant.form.entries.is_some() { return; }
        let Some(api) = self.api.clone() else { return };
        self.own_assistant.form.reading = true;
        run_no_window(&self.runtime, async move { api.server_read(&["vault", "entries"], &[], 45).await }, cx, |this: &mut Self, result, _| {
            this.own_assistant.form.reading = false;
            this.own_assistant.form.entries = Some(result.map_err(|error| error.detail)
                .and_then(|value| serde_json::from_value(value).map_err(|_| tr("invalid_response"))));
        });
    }

    /// A página de configuração abriu: o cofre pode ter mudado ou sido destrancado desde a última vez.
    pub(in crate::app) fn own_options_opened(&mut self) {
        self.own_assistant.form.entries = None;
        self.forget_own_work();
    }

    /// A página carregou sem ficar pronta: com uma senha do cofre escolhida, o login entra sozinho. A máquina que só aponta
    /// para o cofre de outra pede a senha à dona dele.
    pub(super) fn own_sign_in(&mut self, page: &Entity<Page>, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        let _ = (page, cx);
        #[cfg(not(target_os = "macos"))]
        {
            let (Some((id, _)), Some(api)) = (self.own_assistant.config.login.clone(), self.api.clone()) else { return };
            if !page.read(cx).wants_login() { return; }
            let page = page.downgrade();
            let local = api.clone();
            let read = async move { Ok::<_, Failure>(futures::join!(local.server_read(&["vault", "status"], &[], 45), local.server_read(&["vault", "entries"], &[], 45))) };
            run_no_window(&self.runtime, read, cx, move |this: &mut Self, both, cx| {
                let Ok((Ok(status), Ok(entries))) = both else { return crate::log_line("assistant: vault did not answer the sign-in") };
                let (Ok(status), Ok(entries)) = (serde_json::from_value::<crate::app::vault::Status>(status), serde_json::from_value::<Vec<Entry>>(entries)) else {
                    return crate::log_line("assistant: vault answer not understood");
                };
                let Some(keeper) = this.vault_keeper(&api, &status) else { return crate::log_line("assistant: vault owner not connected") };
                let user = entries.into_iter().find(|e| e.id == id).and_then(|e| e.username).unwrap_or_default();
                run_no_window(&this.runtime, async move { keeper.server_read(&["vault", "entries", &id, "password"], &[], 45).await }, cx, move |_: &mut Self, result, cx| {
                    let Some(password) = result.ok().and_then(|v| v["password"].as_str().map(str::to_owned)) else {
                        return crate::log_line("assistant: vault refused the sign-in password");
                    };
                    let _ = page.update(cx, |page, cx| page.sign_in(&user, &password, cx));
                });
            });
        }
    }

    /// O próprio no lugar do Assistente do Hangar, que fica desligado.
    pub(in crate::app) fn own_assistant_alone(&self) -> bool { self.own_assistant.config.on && !self.own_assistant.config.together }

    /// O cartão do topo da página: quem atende e, no próprio, os campos dele.
    pub(in crate::app) fn render_own_assistant_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let on = self.own_assistant.config.on;
        let choice = seg([false, true].into_iter().map(|value| {
            mode_option(value, on == value, window, cx).on_click(cx.listener(move |this, _, window, cx| {
                let next = Config { on: value, ..this.own_assistant.config.clone() };
                this.set_own_config(next, window, cx);
            })).into_any_element()
        }).collect());
        let body = if on { self.render_own_fields(window, cx) }
            else { div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("own_assistant_mode_hangar_sub")) };
        let body = body.children(self.render_own_ending(cx).map(|ending| div().pt(px(18.)).child(ending)));
        let choice = popup::anchor(choice, crate::tour::anchors::OWN_ASSISTANT);
        card(ICON_SWAP, tr("own_assistant_title"), Some(tr("own_assistant_sub")), Some(choice.into_any_element()), body)
    }

    fn render_own_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.own_fields(window, cx);
        self.load_own_entries(cx);
        self.load_own_work(cx);
        let (folder, folder_hint) = self.render_own_work(cx);
        let Some(fields) = &self.own_assistant.form.fields else { return div() };
        let note = |text: String, color: Hsla| div().text_size(px(12.)).text_color(color).whitespace_normal().child(text);
        let hint = |state: Address, help: &str| match state {
            Address::Bad => note(tr("own_assistant_bad_address"), theme::danger_text()),
            Address::NoMicrophone => note(tr("own_assistant_no_microphone"), theme::warning_text()),
            Address::Empty | Address::Good => note(tr(help), theme::faint()),
        };
        let field = |label: String, control: AnyElement, below: Div| div().w_full().max_w(px(560.)).flex().flex_col().gap(px(6.))
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(label)).child(control).child(below);
        let (url, strip) = (address(&fields.url.read(cx).value()), address(&fields.strip.read(cx).value()));
        let active = self.own_assistant.config.active();
        let input = |state: &Entity<InputState>, label: &str| Input::new(state).aria_label(tr(label)).into_any_element();
        let mut body = div().flex().flex_col().gap(px(18.))
            .child(field(tr("own_assistant_name"), input(&fields.name, "own_assistant_name"), note(tr("own_assistant_name_sub"), theme::faint())))
            .child(field(tr("own_assistant_folder"), folder, folder_hint))
            .child(field(tr("own_assistant_url"), input(&fields.url, "own_assistant_url"), hint(url, "own_assistant_url_sub")))
            .child(field(tr("own_assistant_strip"), input(&fields.strip, "own_assistant_strip"), hint(strip, "own_assistant_strip_sub")));
        if !cfg!(target_os = "macos") { body = body.child(field(tr("own_assistant_login"), self.own_login_picker(cx), note(tr("own_assistant_login_sub"), theme::faint()))); }
        body = body.children(self.render_own_key(cx));
        let together = self.own_assistant.config.together;
        let weak = cx.entity().downgrade();
        let switch = toggle("own-assistant-together".into(), together, self.assistant_switching(), tr("own_assistant_together"), window, cx, move |next, window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.own_assistant.asked = next;
                let next = Config { together: next, ..this.own_assistant.config.clone() };
                this.set_own_config(next, window, cx);
            });
        });
        body = body.child(div().w_full().max_w(px(560.)).flex().items_center().gap(px(16.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr("own_assistant_together")))
                .child(note(tr("own_assistant_together_sub"), theme::faint())))
            .child(switch));
        // Só depois de a troca assentar: durante ela a resposta das máquinas ainda é a de antes.
        // O do Hangar ficou ligado em alguma máquina: os dois não atendem juntos.
        let settling = self.own_assistant.handover.is_some() || self.assistant_switching() || !self.assistant.pending.is_empty();
        let both = !settling && handover(&self.own_assistant.config, false, self.assistant_owner_api().is_some()) == Handover::Off;
        body.children(both.then(|| div().flex().flex_col().items_start().gap(px(8.))
                .child(div().w_full().child(settings_alert_banner(theme::Alert::Warning, tr("own_assistant_both"))))
                .child(press("own-assistant-pause", Look::Plain).child(tr("own_assistant_pause"))
                    .on_click(cx.listener(|this, _, window, cx| this.hand_over(window, cx))))))
            .child(div().flex().items_center().gap(px(10.))
                .child(press("own-assistant-open", Look::Primary).disabled(!active).when(!active, |el| el.opacity(0.5)).child(tr("own_assistant_open"))
                    .on_click(cx.listener(|this, _, window, cx| { this.commit_own_fields(window, cx); this.open_own_assistant(window, cx); })))
                .child(div().flex_1().min_w_0().child(note(tr("own_assistant_shortcut").replace("{link}", TALK_LINK), theme::faint()))))
    }

    fn own_login_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.own_assistant.config.login.clone();
        let failed = matches!(self.own_assistant.form.entries, Some(Err(_)));
        let entries = self.own_assistant.form.entries.as_ref().and_then(|e| e.as_ref().ok()).cloned().unwrap_or_default();
        let label = chosen.as_ref().map_or_else(|| tr("own_assistant_login_none"), |(_, name)| name.clone());
        let weak = cx.entity().downgrade();
        let pick = move |login: Option<(String, String)>| {
            let weak = weak.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| { let _ = weak.update(cx, |this, cx| {
                let next = Config { login: login.clone(), ..this.own_assistant.config.clone() };
                this.set_own_config(next, window, cx);
            }); }
        };
        div().flex().items_center().gap(px(10.)).child(Button::new("own-assistant-login").outline().small().accessibility_label(tr("own_assistant_login"))
            .child(div().flex().items_center().gap(px(6.)).child(div().max_w(px(320.)).truncate().child(label)).child(chrome::small_icon(IconName::ChevronDown, 13., theme::muted())))
            .dropdown_menu(move |menu, _, _| {
                let menu = menu.item(PopupMenuItem::new(tr("own_assistant_login_none")).checked(chosen.is_none()).on_click(pick(None)));
                entries.iter().fold(menu, |menu, entry| menu.item(PopupMenuItem::new(entry.name.clone())
                    .checked(chosen.as_ref().is_some_and(|(id, _)| *id == entry.id)).on_click(pick(Some((entry.id.clone(), entry.name.clone()))))))
            }))
            .when(failed, |el| el.child(div().text_size(px(12.)).text_color(theme::danger_text()).child(tr("own_assistant_login_unread"))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Address, Config, Handover, address, handover};

    #[test]
    fn the_own_assistant_replaces_the_hangar_one_unless_both_stay_on() {
        let config = |on, together, resume| Config { on, together, resume, url: "https://assistant.test".into(), ..Default::default() };
        assert_eq!(handover(&config(true, false, false), false, true), Handover::Off);
        assert_eq!(handover(&config(true, false, true), false, false), Handover::Nothing, "já desligado");
        assert_eq!(handover(&config(true, true, false), true, true), Handover::Nothing, "os dois ligados");
        assert_eq!(handover(&config(true, true, false), true, false), Handover::On, "marcar liga o que estava desligado");
        assert_eq!(handover(&config(true, true, true), false, false), Handover::On, "volta o que o próprio tinha desligado");
        assert_eq!(handover(&config(true, true, false), false, false), Handover::Nothing, "desligado noutro aparelho");
        assert_eq!(handover(&config(false, false, true), false, false), Handover::On);
        assert_eq!(handover(&config(false, false, false), false, false), Handover::Nothing);
    }

    #[test]
    fn the_address_says_when_the_microphone_will_not_open() {
        assert_eq!(address("  "), Address::Empty);
        for good in ["https://assistant.test/desk", "http://localhost:3000", "http://127.0.0.1:3000", "http://[::1]:3000"] { assert_eq!(address(good), Address::Good, "{good}"); }
        for plain in ["http://assistant.test", "http://192.168.0.10:3000"] { assert_eq!(address(plain), Address::NoMicrophone, "{plain}"); }
        for bad in ["assistant", "ftp://assistant.test", "https://"] { assert_eq!(address(bad), Address::Bad, "{bad}"); }
    }
}
