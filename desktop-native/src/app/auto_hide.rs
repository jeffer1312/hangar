//! Página "Sessões": a ocultação automática é uma configuração só, gravada em todas as máquinas da pessoa.
use super::*;
use super::settings::{Page, PageHeader, SettingsPage, settings_alert_banner, settings_box, settings_footer};
use gpui_kit::component::switch::Switch;

/// Prazo pela tela, em horas inteiras: de 1 h a 7 dias (a rota aceita minutos para a verificação manual).
const MAX_HOURS: u32 = 168;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
struct Sleep { enabled: bool, after_minutes: u32 }

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
struct AutoHide {
    enabled: bool,
    after_minutes: u32,
    /// Servidor antigo não manda `sleep` e recusa o campo (422): só vai na gravação a quem o trouxe na leitura.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sleep: Option<Sleep>,
}

fn hours(minutes: u32) -> u32 { ((minutes + 30) / 60).clamp(1, MAX_HOURS) }

fn parse_hours(text: &str) -> Option<u32> { text.trim().parse::<u32>().ok().filter(|h| (1..=MAX_HOURS).contains(h)) }

/// O valor mais comum; no empate, o primeiro da lista.
fn most_common<T: Copy + PartialEq>(values: &[T]) -> Option<T> {
    let mut best: Option<(T, usize)> = None;
    for v in values {
        let n = values.iter().filter(|o| *o == v).count();
        if best.is_none_or(|(_, top)| n > top) { best = Some((*v, n)); }
    }
    best.map(|(v, _)| v)
}

/// Uma máquina da pessoa: a leitura (`None` esperando), o resultado da última gravação e o pedido de onde veio a leitura.
#[derive(Clone)]
struct Machine { key: String, label: String, read: Option<Result<AutoHide, String>>, wrote: Option<Result<(), String>>, shown: u64 }

#[derive(Default)]
pub(super) struct AutoHidePage {
    generation: u64,
    connection: u64,
    /// Ordem dos pedidos: cada abertura relê, e a resposta de um pedido mais antigo que a mostrada não volta a valer.
    requests: u64,
    machines: Vec<Machine>,
    /// O que a tela mostra; segue a referência até a pessoa mexer.
    draft: Option<AutoHide>,
    edited: bool,
    hours_text: String,
    sleep_hours_text: String,
    /// Máquinas com a gravação ainda sem resposta.
    saving: usize,
    hours: Option<(Entity<InputState>, Subscription)>,
    sleep_hours: Option<(Entity<InputState>, Subscription)>,
}

pub(super) struct AutoHideReply { generation: u64, seq: u64, key: String, write: bool, result: Result<Value, Failure> }

impl AutoHidePage {
    fn reads(&self) -> impl Iterator<Item = AutoHide> + '_ { self.machines.iter().filter_map(|m| m.read.as_ref()?.as_ref().ok().copied()) }

    /// A configuração mais comum entre as leituras boas; no empate, a da primeira máquina da lista (a ativa vem antes).
    /// Mesma regra do `autoHideDiverges` do core. O adormecer conta só entre as máquinas que o têm.
    fn reference(&self) -> Option<AutoHide> {
        let hide: Vec<(bool, u32)> = self.reads().map(|v| (v.enabled, v.after_minutes)).collect();
        let sleep: Vec<Sleep> = self.reads().filter_map(|v| v.sleep).collect();
        most_common(&hide).map(|(enabled, after_minutes)| AutoHide { enabled, after_minutes, sleep: most_common(&sleep) })
    }

    /// Máquinas lidas com configuração diferente da referência; leitura que falhou aparece como erro, não aqui.
    /// A máquina sem adormecer não difere por isso: ela não tem o que acertar.
    fn differs(&self) -> Vec<&str> {
        let Some(r) = self.reference() else { return Vec::new() };
        let same = |v: &AutoHide| v.enabled == r.enabled && v.after_minutes == r.after_minutes && (v.sleep.is_none() || v.sleep == r.sleep);
        self.machines.iter().filter(|m| matches!(&m.read, Some(Ok(v)) if !same(v))).map(|m| m.label.as_str()).collect()
    }

    /// O que gravar; `None` com as horas digitadas fora do limite.
    fn value(&self) -> Option<AutoHide> {
        let mut value = self.draft?;
        if value.enabled { value.after_minutes = parse_hours(&self.hours_text)? * 60; }
        if let Some(sleep) = value.sleep.as_mut().filter(|s| s.enabled) { sleep.after_minutes = parse_hours(&self.sleep_hours_text)? * 60; }
        Some(value)
    }

    /// O valor que vai para uma máquina: o adormecer só para quem o trouxe na leitura; leitura sem resposta ou que falhou
    /// pode ser de servidor antigo, e sem o campo o servidor novo mantém o que tem gravado.
    fn payload(&self, key: &str, value: AutoHide) -> AutoHide {
        let supports = self.machines.iter().any(|m| m.key == key && matches!(&m.read, Some(Ok(v)) if v.sleep.is_some()));
        AutoHide { sleep: value.sleep.filter(|_| supports), ..value }
    }

    fn dirty(&self) -> bool { self.value().is_some_and(|v| Some(v) != self.reference()) }

    /// Resposta de uma máquina; `false` quando ela já saiu da lista. A gravação dela conta mesmo assim, senão a página
    /// fica ocupada para sempre.
    fn record(&mut self, key: &str, write: bool, seq: u64, parsed: Result<AutoHide, String>) -> bool {
        if write { self.saving = self.saving.saturating_sub(1); }
        let Some(machine) = self.machines.iter_mut().find(|m| m.key == key) else { return false };
        // Resposta de pedido mais antigo que a mostrada (leitura de outra abertura, ou que saiu antes da gravação aceita)
        // não desfaz o que a mais nova trouxe.
        let newer = seq > machine.shown;
        match (write, parsed) {
            (true, Ok(value)) => {
                machine.wrote = Some(Ok(()));
                if newer { (machine.read, machine.shown) = (Some(Ok(value)), seq); }
            }
            (true, Err(error)) => machine.wrote = Some(Err(error)),
            (false, parsed) => if newer { (machine.read, machine.shown) = (Some(parsed), seq); },
        }
        true
    }

    fn next_request(&mut self) -> u64 {
        self.requests += 1;
        self.requests
    }

    /// A página abriu: na mesma conexão ficam o que foi digitado e o resultado de "Salvar em todas", e a gravação em voo
    /// ainda acha a máquina; outra conexão começa do zero. As máquinas seguem a lista de agora.
    fn reopen(&mut self, connection: u64, machines: impl IntoIterator<Item = (String, String)>) {
        if self.connection != connection || self.machines.is_empty() {
            *self = AutoHidePage { generation: self.generation + 1, connection, ..Default::default() };
        }
        let old = std::mem::take(&mut self.machines);
        self.machines = machines.into_iter().map(|(key, label)| match old.iter().position(|m| m.key == key) {
            Some(at) => Machine { label, ..old[at].clone() },
            None => Machine { key, label, read: None, wrote: None, shown: 0 },
        }).collect();
    }
}

impl Hangar {
    /// As máquinas da pessoa (sem convite, desligada nem par externo), a da tela primeiro; num servidor só sem lista, a ativa.
    pub(super) fn auto_hide_machines(&self, cx: &App) -> Vec<(String, String, Result<Api, Failure>)> {
        let mut own: Vec<&servers::ServerEntry> = self.servers.iter().filter(|s| !s.invite && !s.disabled && !s.ephemeral).collect();
        if own.is_empty() {
            return self.api.clone().filter(|_| !self.active_invite()).map(|api| vec![(self.active_key(), self.server_label(cx), Ok(api))]).unwrap_or_default();
        }
        own.sort_by_key(|s| !self.is_active_key(&servers::norm(&s.address)));
        own.into_iter().map(|s| {
            let key = servers::norm(&s.address);
            let api = self.machine_api(&key).map(Ok).unwrap_or_else(|| Api::new(&s.address, &s.token));
            (key, s.label.clone(), api)
        }).collect()
    }

    /// Página aberta: relê todas as máquinas, para o aviso de diferença valer o que está gravado agora.
    pub(super) fn auto_hide_opened(&mut self, cx: &mut Context<Self>) {
        let machines = self.auto_hide_machines(cx);
        self.auto_hide.reopen(self.connection, machines.iter().map(|(key, label, _)| (key.clone(), label.clone())));
        for (key, _, api) in machines { self.request_auto_hide(key, api, None); }
        cx.notify();
    }

    fn request_auto_hide(&mut self, key: String, api: Result<Api, Failure>, value: Option<AutoHide>) {
        let (tell, generation, seq) = (self.sidebar_tell(), self.auto_hide.generation, self.auto_hide.next_request());
        self.runtime.spawn(async move {
            let result = match (api, value) {
                (Err(error), _) => Err(error),
                (Ok(api), None) => api.server_read(&["session-auto-hide"], &[], 15).await,
                (Ok(api), Some(value)) => api.server_send(reqwest::Method::PUT, &["session-auto-hide"], Some(json!(value)), 15).await,
            };
            tell.send(sidebar::SidebarReply::AutoHide(AutoHideReply { generation, seq, key, write: value.is_some(), result })).await;
        });
    }

    /// Salvar e "Aplicar em todas": o mesmo valor em todas as máquinas, cada uma com o próprio resultado.
    fn save_auto_hide(&mut self, cx: &mut Context<Self>) {
        let Some(value) = self.auto_hide.value().filter(|_| self.auto_hide.saving == 0) else { return };
        let machines = self.auto_hide_machines(cx);
        let page = &mut self.auto_hide;
        for m in &mut page.machines { m.wrote = None; }
        page.saving = machines.iter().filter(|(key, ..)| page.machines.iter().any(|m| &m.key == key)).count();
        for (key, _, api) in machines {
            if self.auto_hide.machines.iter().any(|m| m.key == key) {
                let value = self.auto_hide.payload(&key, value);
                self.request_auto_hide(key, api, Some(value));
            }
        }
        cx.notify();
    }

    pub(super) fn receive_auto_hide(&mut self, reply: AutoHideReply, window: &mut Window, cx: &mut Context<Self>) {
        let AutoHideReply { generation, seq, key, write, result } = reply;
        if generation != self.auto_hide.generation { return; }
        let parsed = result.map_err(|error| Self::visibility_failure(&error))
            .and_then(|value| serde_json::from_value::<AutoHide>(value).map_err(|_| tr("invalid_response")));
        let page = &mut self.auto_hide;
        if !page.record(&key, write, seq, parsed) { cx.notify(); return; }
        if !page.edited && let Some(reference) = page.reference() {
            page.draft = Some(reference);
            page.hours_text = hours(reference.after_minutes).to_string();
            page.sleep_hours_text = reference.sleep.map(|s| hours(s.after_minutes).to_string()).unwrap_or_default();
            // O texto guardado antes do `set_value` faz o aviso de mudança do campo não contar como edição.
            for (input, text) in [(&page.hours, &page.hours_text), (&page.sleep_hours, &page.sleep_hours_text)] {
                let Some((input, _)) = input else { continue };
                let text = text.clone();
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        } else if let Some(sleep) = page.reference().and_then(|r| r.sleep)
            && let Some(draft) = page.draft.as_mut().filter(|d| d.sleep.is_none()) {
            // Já editado quando chegou a primeira máquina com adormecer: a linha aparece sem desfazer a edição.
            draft.sleep = Some(sleep);
            page.sleep_hours_text = hours(sleep.after_minutes).to_string();
        }
        cx.notify();
    }

    fn edit_auto_hide(&mut self, cx: &mut Context<Self>) {
        let page = &mut self.auto_hide;
        page.edited = true;
        for m in &mut page.machines { m.wrote = None; }
        cx.notify();
    }

    pub(super) fn render_sessions_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        // Reconectou com a página aberta: as respostas da conexão anterior não chegam mais.
        if self.auto_hide.connection != self.connection { self.auto_hide_opened(cx); }
        let mut page = div().flex().flex_col().gap_4();
        let hidden = self.hidden_count(cx);
        // Atalho para as ocultas: vale em todo estado da página, até sem servidor.
        let see_hidden = (hidden > 0).then(|| Button::new("auto-hide-see-hidden").outline().small()
            .label(tr("sidebar_see_hidden").replace("{n}", &hidden.to_string()))
            .on_click(cx.listener(|this, _, window, cx| this.show_hidden_group(window, cx))));
        let header = PageHeader::new(Page::Sessions.title()).when_some(see_hidden, |header, button| header.action(button));
        let s = &self.auto_hide;
        if s.machines.is_empty() {
            return SettingsPage::new(header, page.child(div().text_sm().text_color(theme::muted()).child(tr("settings_offline"))));
        }
        let line = |id: String, text: String, color: Hsla| div().id(SharedString::from(id)).text_sm().text_color(color).whitespace_normal().child(text);
        let alert = |id: String, text: String| settings_alert_banner(theme::Alert::Danger, text).id(SharedString::from(id)).role(Role::Alert);
        let read_errors: Vec<_> = s.machines.iter().filter_map(|m| match &m.read {
            Some(Err(error)) => Some(alert(format!("auto-hide-read-{}", m.key), format!("{}: {error}", m.label))),
            _ => None,
        }).collect();
        if s.draft.is_none() {
            if s.machines.iter().any(|m| m.read.is_none()) {
                return SettingsPage::new(header, page.child(div().id("auto-hide-loading").role(Role::Status).aria_label(tr("loading"))
                    .text_sm().text_color(theme::muted()).child(tr("loading"))));
            }
            return SettingsPage::new(header, page.children(read_errors).child(div().flex().child(Button::new("auto-hide-retry").outline().small().label(tr("server_retry"))
                .on_click(cx.listener(|this, _, _, cx| this.auto_hide_opened(cx))))));
        }
        if s.hours.is_none() {
            self.auto_hide.hours = Some(hours_input(self.auto_hide.hours_text.clone(), |p| &mut p.hours_text, window, cx));
        }
        if self.auto_hide.draft.is_some_and(|d| d.sleep.is_some()) && self.auto_hide.sleep_hours.is_none() {
            self.auto_hide.sleep_hours = Some(hours_input(self.auto_hide.sleep_hours_text.clone(), |p| &mut p.sleep_hours_text, window, cx));
        }
        let s = &self.auto_hide;
        let (Some(draft), Some((input, _))) = (s.draft, &s.hours) else { return SettingsPage::new(header, page) };
        let busy = s.saving > 0;
        let value = s.value();
        let description = value.filter(|v| v.enabled).map(|v| tr("settings_auto_hide_hours").replace("{n}", &(v.after_minutes / 60).to_string()));
        let control = div().flex().items_center().gap_3()
            .when(draft.enabled, |el| el.child(div().w(px(72.)).child(Input::new(input).id("auto-hide-hours").small().disabled(busy)
                .accessibility_id("auto-hide-hours").aria_label(tr("settings_auto_hide_label")))))
            .child(Switch::new("auto-hide-enabled").checked(draft.enabled).disabled(busy).accessibility_label(tr("settings_auto_hide_label"))
                .on_click(cx.listener(|this, on: &bool, _, cx| {
                    if this.auto_hide.saving > 0 { return; }
                    if let Some(draft) = &mut this.auto_hide.draft { draft.enabled = *on; }
                    this.edit_auto_hide(cx);
                })));
        // Servidor sem adormecer não traz `sleep`: sem nenhuma máquina com ele, a linha não aparece.
        let sleep_row = match (draft.sleep, &s.sleep_hours) {
            (Some(sleep), Some((sleep_input, _))) => {
                let hint = tr("settings_sleep_hint");
                let description = match value.and_then(|v| v.sleep).filter(|v| v.enabled) {
                    Some(v) => format!("{} · {hint}", tr("settings_sleep_hours").replace("{n}", &(v.after_minutes / 60).to_string())),
                    None => hint,
                };
                let control = div().flex().items_center().gap_3()
                    .when(sleep.enabled, |el| el.child(div().w(px(72.)).child(Input::new(sleep_input).id("auto-hide-sleep-hours").small().disabled(busy)
                        .accessibility_id("auto-hide-sleep-hours").aria_label(tr("settings_sleep_title")))))
                    .child(Switch::new("auto-hide-sleep-enabled").checked(sleep.enabled).disabled(busy).accessibility_label(tr("settings_sleep_title"))
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            if this.auto_hide.saving > 0 { return; }
                            if let Some(sleep) = this.auto_hide.draft.as_mut().and_then(|d| d.sleep.as_mut()) { sleep.enabled = *on; }
                            this.edit_auto_hide(cx);
                        })));
                Some(self.row(IconName::Moon, "settings_sleep_title", Some(description), true, control.into_any_element()))
            }
            _ => None,
        };
        page = page.child(settings_box().child(self.row(IconName::EyeOff, "settings_auto_hide_label", description, true, control.into_any_element()))
            .children(sleep_row));
        let s = &self.auto_hide;
        if value.is_none() {
            page = page.child(alert("auto-hide-invalid".into(), tr_shared("session_auto_hide_invalid", &[])));
        }
        let differs = s.differs();
        if !differs.is_empty() {
            // O "Aplicar em todas" mora no próprio aviso: é a saída dele.
            let text = div().flex().flex_wrap().items_center().gap_3()
                .child(div().flex_1().min_w(px(200.)).child(tr("settings_auto_hide_differs").replace("{servers}", &differs.join(", "))))
                .child(Button::new("auto-hide-apply-all").outline().small().label(tr("settings_auto_hide_apply_all")).loading(busy)
                    .disabled(busy || value.is_none()).on_click(cx.listener(|this, _, _, cx| this.save_auto_hide(cx))));
            page = page.child(settings_alert_banner(theme::Alert::Warning, text).id("auto-hide-differs"));
        }
        let results: Vec<_> = s.machines.iter().filter_map(|m| match &m.wrote {
            Some(Ok(())) => Some(line(format!("auto-hide-saved-{}", m.key), tr("settings_auto_hide_saved_on").replace("{server}", &m.label), theme::success_text())
                .role(Role::Status).into_any_element()),
            _ => None,
        }).collect();
        // A máquina que não gravou fica junto do botão: a lista do corpo pode estar fora da vista.
        let failed: Vec<_> = s.machines.iter().filter_map(|m| match &m.wrote {
            Some(Err(error)) => Some(alert(format!("auto-hide-failed-{}", m.key),
                tr("settings_auto_hide_not_saved_on").replace("{server}", &m.label).replace("{error}", error))),
            _ => None,
        }).collect();
        // Salvar aparece com mudança, gravação no ar ou falha a mostrar, no rodapé fixo, fora da rolagem.
        let footer = (busy || s.dirty() || !failed.is_empty()).then(|| settings_footer()
            .when(!failed.is_empty(), |el| el.child(div().flex_1().min_w_0().flex().flex_col().gap_1().children(failed)))
            .child(Button::new("auto-hide-save").primary().small().label(tr(if busy { "server_saving" } else { "server_save" })).loading(busy)
                .disabled(busy || !s.dirty()).on_click(cx.listener(|this, _, _, cx| this.save_auto_hide(cx)))));
        SettingsPage::new(header, page.children(read_errors).children(results)).when_some(footer, |view, footer| view.footer(footer))
    }
}

/// Campo de horas: `text` é o guardado em `field`, que segue o que a pessoa digita.
fn hours_input(text: String, field: fn(&mut AutoHidePage) -> &mut String, window: &mut Window, cx: &mut Context<Hangar>)
    -> (Entity<InputState>, Subscription) {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
    let sub = cx.subscribe_in(&input, window, move |this: &mut Hangar, input, event: &InputEvent, _, cx| {
        if !matches!(event, InputEvent::Change) { return; }
        let text = input.read(cx).value().to_string();
        let kept = field(&mut this.auto_hide);
        if text == *kept { return; }
        *kept = text;
        this.edit_auto_hide(cx);
    });
    (input, sub)
}

#[cfg(test)]
mod tests {
    use super::{AutoHide, AutoHidePage, Machine, Sleep};

    fn machine(label: &str, read: Option<Result<AutoHide, String>>) -> Machine {
        Machine { key: label.into(), label: label.into(), read, wrote: None, shown: 0 }
    }

    #[test]
    fn auto_hide_differs_names_machines_unlike_the_majority() {
        let (off, on) = (AutoHide { enabled: false, after_minutes: 180, sleep: None }, AutoHide { enabled: true, after_minutes: 180, sleep: None });
        let mut page = AutoHidePage { machines: vec![machine("nb", None), machine("vps", Some(Ok(off))), machine("dp", Some(Ok(on))),
            machine("win", Some(Err("x".into())))], ..Default::default() };
        assert_eq!(page.reference(), Some(off), "empate: a primeira que respondeu");
        assert_eq!(page.differs(), ["dp"], "a que falhou não entra");
        page.machines.push(machine("lin", Some(Ok(on))));
        assert_eq!(page.reference(), Some(on), "a mais comum vence a primeira");
        assert_eq!(page.differs(), ["vps"]);
    }

    #[test]
    fn auto_hide_coming_back_keeps_the_typed_hours_and_each_machine_result() {
        let on = AutoHide { enabled: true, after_minutes: 180, sleep: None };
        let failed = Machine { wrote: Some(Err("vps fora".into())), ..machine("vps", Some(Ok(on))) };
        let mut page = AutoHidePage { generation: 3, connection: 7, machines: vec![failed, machine("nb", Some(Ok(on)))], draft: Some(on),
            edited: true, hours_text: "12".into(), saving: 1, ..Default::default() };
        page.reopen(7, [("nb".to_owned(), "nb".to_owned()), ("vps".to_owned(), "vps".to_owned())]);
        assert_eq!(page.generation, 3, "a gravação em voo ainda acha a página");
        assert_eq!((page.edited, page.hours_text.as_str(), page.saving), (true, "12", 1));
        assert_eq!(page.machines.iter().find(|m| m.key == "vps").and_then(|m| m.wrote.clone()), Some(Err("vps fora".into())));
        page.reopen(8, [("nb".to_owned(), "nb".to_owned())]);
        assert_ne!(page.generation, 3, "outra conexão descarta as respostas da anterior");
        assert!(!page.edited && page.hours_text.is_empty() && page.machines.iter().all(|m| m.wrote.is_none()));
    }

    #[test]
    fn auto_hide_write_reply_of_a_machine_gone_from_the_list_still_frees_the_page() {
        let on = AutoHide { enabled: true, after_minutes: 180, sleep: None };
        let mut page = AutoHidePage { generation: 3, connection: 7, machines: vec![machine("nb", Some(Ok(on))), machine("vps", Some(Ok(on)))],
            saving: 2, ..Default::default() };
        page.reopen(7, [("nb".to_owned(), "nb".to_owned())]);
        assert!(!page.record("vps", true, 1, Ok(on)), "a máquina desligada não volta para a lista");
        assert_eq!(page.saving, 1, "a resposta dela ainda conta");
        assert!(page.record("nb", true, 2, Err("nb fora".into())));
        assert_eq!((page.saving, page.machines[0].wrote.clone()), (0, Some(Err("nb fora".into()))));
    }

    #[test]
    fn auto_hide_an_older_reply_does_not_undo_a_newer_one() {
        let (three, twelve) = (AutoHide { enabled: true, after_minutes: 180, sleep: None }, AutoHide { enabled: true, after_minutes: 720, sleep: None });
        let mut page = AutoHidePage { machines: vec![machine("nb", None)], ..Default::default() };
        let (first, second) = (page.next_request(), page.next_request());
        assert!(page.record("nb", false, second, Ok(twelve)));
        page.record("nb", false, first, Ok(three));
        assert_eq!(page.reference(), Some(twelve), "a leitura da abertura anterior chegou depois da releitura");
        let (read, write) = (page.next_request(), page.next_request());
        page.record("nb", true, write, Ok(three));
        page.record("nb", false, read, Ok(twelve));
        assert_eq!(page.reference(), Some(three), "a leitura que saiu antes da gravação aceita");
    }

    #[test]
    fn auto_hide_hours_outside_the_screen_limits_cannot_be_saved() {
        let mut page = AutoHidePage { draft: Some(AutoHide { enabled: true, after_minutes: 180, sleep: None }), ..Default::default() };
        for typed in ["", "0", "169", "três"] {
            page.hours_text = typed.into();
            assert!(page.value().is_none(), "{typed}");
        }
        page.hours_text = "168".into();
        assert_eq!(page.value().map(|v| v.after_minutes), Some(10080));
    }

    #[test]
    fn sleep_goes_only_to_machines_that_reported_it_and_old_ones_do_not_differ() {
        let sleep = Sleep { enabled: true, after_minutes: 1440 };
        let (old, new) = (AutoHide { enabled: true, after_minutes: 180, sleep: None }, AutoHide { enabled: true, after_minutes: 180, sleep: Some(sleep) });
        let mut page = AutoHidePage { machines: vec![machine("old", Some(Ok(old))), machine("new", Some(Ok(new))), machine("off", Some(Err("x".into())))],
            ..Default::default() };
        assert_eq!(page.reference(), Some(new), "o adormecer vem de quem o tem");
        assert!(page.differs().is_empty(), "servidor antigo não difere só por não ter o adormecer");
        assert_eq!(page.payload("new", new).sleep, Some(sleep));
        assert_eq!(page.payload("old", new).sleep, None);
        assert_eq!(page.payload("off", new).sleep, None, "leitura que falhou pode ser de servidor antigo");
        assert!(!serde_json::to_string(&page.payload("old", new)).unwrap().contains("sleep"), "o 422 do servidor antigo");
        page.draft = Some(new);
        page.hours_text = "3".into();
        page.sleep_hours_text = "0".into();
        assert!(page.value().is_none(), "prazo do adormecer fora do limite");
        page.sleep_hours_text = "2".into();
        assert_eq!(page.value().and_then(|v| v.sleep).map(|s| s.after_minutes), Some(120));
    }
}
