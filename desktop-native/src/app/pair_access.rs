//! Nível de acesso do par de fora depois do aceite. O dono troca no selo do cabeçalho da conversa e responde ao pedido
//! de acesso completo; o colega vê o nível que tem, pede mais e é avisado de cada troca.
use std::collections::{HashMap, HashSet};

use super::*;
use crate::api::PairLevel;

#[derive(Default)]
pub(in crate::app) struct PairAccess {
    /// O par (alias) com a escolha de nível aberta no cabeçalho.
    open: Option<String>,
    /// Pedidos em aberto já avisados (máquina, sessão, alias); `None` antes da primeira lista, que não avisa.
    /// Por máquina já lida: (sessão, alias) com pedido em aberto. Máquina que chega pela primeira vez não avisa.
    requests_seen: HashMap<String, HashSet<(String, String)>>,
    /// Nível e pedido de cada sessão de outra pessoa (máquina, sessão) na última volta, para avisar a troca.
    guest_seen: Option<HashMap<(String, String), (String, Option<String>)>>,
    /// Chegou lista nova desde a última comparação.
    pub(super) dirty: bool,
    /// Conexão cuja lista própria (a da máquina ativa) já chegou: antes dela, a lista vazia não vale de referência.
    pub(super) active_read: Option<u64>,
    /// Foco das duas opções da escolha (ver, completo): Enter e Espaço escolhem pelo teclado.
    focus: Option<[FocusHandle; 2]>,
}

pub(super) fn level_text(full: bool) -> String { tr_shared(if full { "pair_level_full" } else { "pair_level_view" }, &[]) }

// Partes sem ação do selo, da escolha de nível e da faixa do pedido: a tela e a animação da novidade desenham as mesmas.

/// O selo do par no cabeçalho: o nome do colega, o nível que ele tem e a seta da escolha.
pub(crate) fn level_chip(alias: &str, owner: &str, full: bool, open: bool) -> Button {
    Button::new(SharedString::from(format!("pair-access-{alias}"))).ghost().xsmall().selected(open)
        .h(px(24.)).px(px(8.)).rounded_full().border_1().border_color(theme::accent())
        .child(div().flex().items_center().gap(px(5.)).text_xs().text_color(theme::accent_text())
            .child(chrome::small_icon(IconName::Link, 12., theme::accent()))
            .child(format!("{owner} · {}", level_text(full)))
            .child(chrome::small_icon(IconName::ChevronDown, 11., theme::accent())))
        .accessibility_label(tr_shared("pair_access_title", &[("dono", owner)]))
}

fn level_option(level: PairLevel, on: bool, title: &str, hint: &str) -> Stateful<Div> {
    div().id(SharedString::from(format!("pair-access-opt-{}", level.wire()))).flex().gap(px(10.)).px(px(10.)).py(px(8.)).rounded(px(8.))
        .cursor_pointer().hover(|el| el.bg(theme::hover())).when(on, |el| el.bg(theme::accent_dim()))
        .role(Role::MenuItemRadio).aria_label(tr_shared(title, &[]))
        .child(div().mt(px(2.)).size(px(14.)).flex_shrink_0().rounded_full().border_2()
            .border_color(if on { theme::accent() } else { theme::border_strong() }).when(on, |el| el.bg(theme::accent())))
        .child(div().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr_shared(title, &[])))
            .child(div().text_xs().text_color(theme::muted()).child(tr_shared(hint, &[]))))
}

/// O conteúdo da escolha de nível; `option` e `undo` recebem as peças prontas para pôr a ação.
pub(crate) fn level_popover(owner: &str, session: &str, full: bool, mut option: impl FnMut(PairLevel, bool, Stateful<Div>) -> Stateful<Div>,
    undo: impl FnOnce(Button) -> Button) -> Stateful<Div> {
    div().id("pair-access-popover").w(px(340.)).p(px(6.)).flex().flex_col().gap(px(2.))
        .child(div().px(px(8.)).py(px(4.)).text_xs().text_color(theme::muted())
            .child(format!("{} ({session})", tr_shared("pair_access_title", &[("dono", owner)]))))
        .child(option(PairLevel::View, !full, level_option(PairLevel::View, !full, "pair_level_view", "pair_level_view_hint")))
        .child(option(PairLevel::Full, full, level_option(PairLevel::Full, full, "pair_level_full", "pair_level_full_hint")))
        .child(div().mx(px(8.)).my(px(6.)).h(px(1.)).bg(theme::border()))
        .child(div().px(px(8.)).text_xs().text_color(theme::muted()).child(tr_shared("pair_access_applies_now", &[("dono", owner)])))
        .child(div().px(px(8.)).pt(px(6.)).child(undo(Button::new("pair-access-undo").danger().xsmall()
            .label(tr_shared("pair_undo_own", &[("dono", owner)])))))
}

fn band(border: Hsla) -> Div {
    div().mx(px(16.)).mb(px(8.)).px(px(12.)).py(px(10.)).rounded(px(10.)).border_1().border_color(border)
        .bg(border.alpha(0.08)).flex().items_center().gap(px(10.))
}

fn band_text(title: String, body: String) -> Div {
    div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_xs().text_color(theme::muted()).child(body))
}

/// A faixa do pedido de acesso completo que o dono recebe, com Recusar e Permitir.
pub(crate) fn request_band(owner: &str, session: &str, decline: impl FnOnce(Button) -> Button, allow: impl FnOnce(Button) -> Button) -> Div {
    band(theme::warning())
        .child(chrome::small_icon(IconName::KeyRound, 16., theme::warning()))
        .child(band_text(tr_shared("pair_access_request_title", &[("dono", owner)]), tr_shared("pair_access_request_body", &[("sessao", session)])))
        .child(decline(Button::new("pair-access-decline").xsmall().outline().label(tr_shared("pair_access_decline", &[]))))
        .child(allow(Button::new("pair-access-allow").xsmall().primary().label(tr_shared("pair_access_allow", &[]))))
}

/// O que mudou para o colega entre duas voltas: (chave da mensagem, chave do corpo).
fn guest_change(before: &(String, Option<String>), now: &(String, Option<String>)) -> Option<(&'static str, &'static str)> {
    match (before.0.as_str(), now.0.as_str()) {
        ("pair", "share") => Some(("pair_access_granted", "pair_access_granted_body")),
        ("share", "pair") => Some(("pair_access_lowered", "pair_access_lowered_body")),
        _ if before.1.as_deref() == Some("pending") && now.1.as_deref() == Some("declined") => Some(("pair_access_declined", "pair_access_declined_body")),
        _ => None,
    }
}

impl PairAccess {
    /// Fecha a escolha de nível; diz se estava aberta (o Esc que a fecha não vai adiante).
    pub(super) fn close(&mut self) -> bool { self.open.take().is_some() }
}

impl Hangar {
    /// Quem deu a sessão de fora `name` da máquina `key`.
    pub(super) fn outside_owner(&self, key: &str, name: &str) -> Option<String> {
        self.outside_of(&super::sidebar::Target::new(key, name)).map(|m| m.owner)
    }

    /// Avisa pedido novo (dono) e troca de nível ou recusa (colega). A primeira volta só guarda o que viu.
    pub(in crate::app) fn announce_pair_access(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Só depois de uma lista nova: o desenho não refaz a comparação.
        if !std::mem::take(&mut self.pair_access.dirty) { return }
        // máquina → (sessão, alias) → quem pediu; só as máquinas com lista lida.
        let mut requests: HashMap<String, HashMap<(String, String), String>> = HashMap::new();
        let own: Vec<String> = self.servers.iter().filter(|s| super::external::is_own(s)).map(|s| servers::norm(&s.address))
            .filter(|key| if self.is_active_key(key) { self.pair_access.active_read == Some(self.connection) } else { self.remote.get(key).is_some_and(|l| l.loaded) })
            .collect();
        for key in own {
            let found = requests.entry(key.clone()).or_default();
            for s in self.sessions_of(&key) {
                for p in s.outside_pairs().iter().filter(|p| p.requested) {
                    found.insert((s.name.clone(), p.alias.clone()), p.owner.clone());
                }
            }
        }
        // A máquina de outra pessoa pode ser a ativa (entrada de convite escolhida): a lista dela entra com a mesma chave.
        let active = (self.active_key(), self.sessions.as_slice());
        let mut guests = HashMap::new();
        for (key, sessions) in self.remote.iter().map(|(k, l)| (k.clone(), l.sessions.as_slice())).chain(std::iter::once(active)) {
            for s in sessions.iter().filter(|s| s.guest_kind.is_some()) {
                guests.insert((key.clone(), s.name.clone()), (s.guest_kind.clone().unwrap_or_default(), s.access_request.clone()));
            }
        }
        let mut fresh = Vec::new();
        for (key, found) in &requests {
            let Some(seen) = self.pair_access.requests_seen.get(key) else { continue };
            fresh.extend(found.iter().filter(|(id, _)| !seen.contains(*id)).map(|((session, _), owner)| ((key.clone(), session.clone()), owner.clone())));
        }
        let mut changes = Vec::new();
        if let Some(seen) = &self.pair_access.guest_seen {
            for (id, now) in &guests {
                if let Some(change) = seen.get(id).and_then(|before| guest_change(before, now)) { changes.push((id.clone(), change)); }
            }
        }
        self.pair_access.requests_seen = requests.into_iter().map(|(key, found)| (key, found.into_keys().collect())).collect();
        self.pair_access.guest_seen = Some(guests);
        if fresh.is_empty() && changes.is_empty() { return }
        let mut notices = Vec::new();
        for (id, owner) in &fresh {
            let target = super::sidebar::Target::new(&id.0, &id.1);
            let this = cx.entity().downgrade();
            let body = format!("{} · {}", tr_shared("pair_access_request_title", &[("dono", &owner)]), id.1);
            notices.push(Notification::new().message(body).title(tr_shared("pair_access_request_toast", &[])).icon(IconName::KeyRound)
                .on_click(move |_, window, cx| { let _ = this.update(cx, |this, cx| this.open_target(&target, window, cx)); }));
        }
        for ((key, name), (title, body)) in &changes {
            let owner = self.outside_owner(key, name).unwrap_or_default();
            notices.push(Notification::info(tr_shared(body, &[("sessao", name)])).title(tr_shared(title, &[("dono", &owner)])));
        }
        super::chime::alert(notices, window, cx);
    }

    /// Selos do cabeçalho: com quem a conversa aberta está pareada e o nível que cada lado tem.
    pub(in crate::app) fn render_pair_access_chips(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (Some(session), Some(target)) = (self.selected.clone(), self.selected_target()) else { return Vec::new() };
        if let Some(kind) = session.guest_kind.as_deref() {
            let full = kind == "share";
            let owner = self.outside_owner(&target.server, &session.name);
            return owner.map(|owner| tr_shared("pair_from_owner", &[("dono", &owner)])).into_iter()
                .map(|text| badge(text, theme::accent()).into_any_element())
                .chain(std::iter::once(div().flex_shrink_0().flex().items_center().gap(px(4.)).px(px(8.)).h(px(22.)).rounded_full()
                    .border_1().border_color(theme::border_strong()).text_xs().text_color(theme::muted())
                    .child(chrome::small_icon(if full { IconName::Pencil } else { IconName::Eye }, 12., theme::muted()))
                    .child(level_text(full)).into_any_element()))
                .collect();
        }
        let focus = self.pair_access.focus.get_or_insert_with(|| [cx.focus_handle().tab_stop(true), cx.focus_handle().tab_stop(true)]).clone();
        let pairs = session.outside_pairs().into_owned();
        pairs.into_iter().enumerate().map(|(i, p)| {
            let start = focus[usize::from(p.level == "full")].clone();
            let full = p.level == "full";
            let open = self.pair_access.open.as_deref() == Some(p.alias.as_str());
            let alias = p.alias.clone();
            let chip = level_chip(&p.alias, &p.owner, full, open)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pair_access.open = (this.pair_access.open.as_deref() != Some(alias.as_str())).then(|| alias.clone());
                    // Aberta pelo teclado ou pelo mouse, a escolha começa no nível atual.
                    if this.pair_access.open.is_some() { window.focus(&start, cx); }
                    cx.notify();
                }));
            let popover = open.then(|| self.render_pair_access_popover(&target, &p, &focus, cx));
            let el = div().relative().flex_shrink_0().child(chip).children(popover);
            if i == 0 { popup::anchor(el, crate::tour::anchors::PAIR_ACCESS).into_any_element() } else { el.into_any_element() }
        }).collect()
    }

    fn render_pair_access_popover(&self, target: &super::sidebar::Target, p: &api::dto::PairExternalEntry, focus: &[FocusHandle; 2],
        cx: &mut Context<Self>) -> AnyElement {
        let full = p.level == "full";
        let mark = api::dto::OutsideMark { own: target.server.clone(), alias: p.alias.clone(), owner: p.owner.clone() };
        let peer = p.session.clone();
        let body = level_popover(&p.owner, &p.session, full,
            |level, on, el| {
                let (target, alias) = (target.clone(), p.alias.clone());
                let (key_target, key_alias) = (target.clone(), alias.clone());
                let handle = focus[usize::from(level == PairLevel::Full)].clone();
                let key_focus = handle.clone();
                el.track_focus(&handle)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pair_access.open = None;
                        if !on { this.set_pair_level(target.clone(), alias.clone(), level, window, cx); }
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if !matches!(event.keystroke.key.as_str(), "enter" | "space") || !key_focus.is_focused(window) { return }
                        this.pair_access.open = None;
                        if !on { this.set_pair_level(key_target.clone(), key_alias.clone(), level, window, cx); }
                        cx.stop_propagation();
                        cx.notify();
                    }))
            },
            |undo| undo.on_click(cx.listener(move |this, _, window, cx| {
                this.pair_access.open = None;
                this.confirm_leave_pair(mark.clone(), peer.clone(), false, window, cx);
            })))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| { this.pair_access.open = None; cx.notify(); }));
        div().absolute().top_0().right_0().child(deferred(anchored().anchor(gpui_kit::Anchor::TopRight).snap_to_window_with_margin(px(8.))
            .child(div().pt(px(30.)).child(chrome::popover(body.into_any_element(), false))))).into_any_element()
    }

    /// Chama a máquina `server` e avisa a falha; o resultado chega pela lista.
    fn pair_call<F>(&mut self, server: &str, call: impl FnOnce(Api) -> F + Send + 'static, window: &mut Window, cx: &mut Context<Self>)
    where F: std::future::Future<Output = Result<(), Failure>> + Send + 'static {
        let Some(api) = self.machine_api(server) else {
            window.push_notification(Notification::error(self.machine_error(server)), cx);
            return;
        };
        let task = self.runtime.spawn(call(api));
        cx.spawn_in(window, async move |_, cx| {
            if let Err(error) = task.await.unwrap_or_else(|_| Err(Failure::local("network_error"))) {
                let text = tr_shared("pair_access_failed", &[("erro", &Self::fetch_failure(&error))]);
                let _ = cx.update(|window, cx| window.push_notification(Notification::error(text), cx));
            }
        }).detach();
    }

    fn set_pair_level(&mut self, target: super::sidebar::Target, alias: String, level: PairLevel, window: &mut Window, cx: &mut Context<Self>) {
        let server = target.server.clone();
        self.pair_call(&server, move |api| async move { api.pair_access(&target.name, &alias, level).await }, window, cx);
    }

    fn decline_pair_access(&mut self, target: super::sidebar::Target, alias: String, window: &mut Window, cx: &mut Context<Self>) {
        let server = target.server.clone();
        self.pair_call(&server, move |api| async move { api.pair_access_decline(&target.name, &alias).await }, window, cx);
    }

    /// Colega: pede acesso completo à sessão aberta (`ask`) ou desiste do pedido.
    fn request_pair_access(&mut self, ask: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.selected_target() else { return };
        self.pair_call(&target.server.clone(), move |api| async move { api.pair_access_request(&target.name, ask).await }, window, cx);
    }

    /// Faixa acima do campo de mensagem: o pedido em aberto (dono) ou o pedido de acesso completo (colega).
    pub(in crate::app) fn render_pair_access_band(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (session, target) = (self.selected.clone()?, self.selected_target()?);
        if session.guest_kind.as_deref() == Some("pair") {
            let owner = self.outside_owner(&target.server, &session.name).unwrap_or_default();
            let pending = session.access_request.as_deref() == Some("pending");
            // Recusado há pouco: o servidor segura um pedido novo por alguns minutos, então a faixa não oferece o botão.
            if session.access_request.as_deref() == Some("declined") {
                return Some(band(theme::border_strong()).child(chrome::small_icon(IconName::CircleX, 16., theme::muted()))
                    .child(band_text(tr_shared("pair_access_declined", &[("dono", &owner)]), tr_shared("pair_access_declined_body", &[])))
                    .into_any_element());
            }
            let (icon, title, body, label, ask) = if pending {
                (IconName::Clock, tr_shared("pair_access_waiting_title", &[("dono", &owner)]), tr_shared("pair_access_waiting_body", &[("dono", &owner)]),
                    tr_shared("pair_access_cancel", &[]), false)
            } else {
                (IconName::Eye, tr_shared("pair_access_guest_title", &[]), tr_shared("pair_access_guest_body", &[("dono", &owner)]),
                    tr_shared("pair_access_ask", &[]), true)
            };
            let button = Button::new("pair-access-ask").xsmall().label(label).when(ask, |b| b.primary()).when(!ask, |b| b.outline())
                .on_click(cx.listener(move |this, _, window, cx| this.request_pair_access(ask, window, cx)));
            return Some(band(if pending { theme::accent() } else { theme::border_strong() })
                .child(chrome::small_icon(icon, 16., if pending { theme::accent() } else { theme::muted() }))
                .child(band_text(title, body)).child(button).into_any_element());
        }
        let p = session.outside_pairs().iter().find(|p| p.requested).cloned()?;
        let (allow, decline) = ((target.clone(), p.alias.clone()), (target, p.alias.clone()));
        Some(request_band(&p.owner, &session.name,
            |b| b.on_click(cx.listener(move |this, _, window, cx| this.decline_pair_access(decline.0.clone(), decline.1.clone(), window, cx))),
            |b| b.on_click(cx.listener(move |this, _, window, cx| this.set_pair_level(allow.0.clone(), allow.1.clone(), PairLevel::Full, window, cx))))
            .into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::guest_change;

    fn s(kind: &str, request: Option<&str>) -> (String, Option<String>) { (kind.into(), request.map(Into::into)) }

    #[test]
    fn the_colleague_is_told_when_the_owner_grants_lowers_or_declines() {
        assert_eq!(guest_change(&s("pair", Some("pending")), &s("share", None)).map(|c| c.0), Some("pair_access_granted"));
        assert_eq!(guest_change(&s("share", None), &s("pair", None)).map(|c| c.0), Some("pair_access_lowered"));
        assert_eq!(guest_change(&s("pair", Some("pending")), &s("pair", Some("declined"))).map(|c| c.0), Some("pair_access_declined"));
        assert_eq!(guest_change(&s("pair", None), &s("pair", Some("pending"))), None, "o próprio pedido não avisa");
        assert_eq!(guest_change(&s("pair", Some("pending")), &s("pair", None)), None, "desistir não avisa");
    }
}
