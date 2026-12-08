//! Atalhos da linha de perfis da Central: os fixos de cada perfil, gravados no servidor, e os recentes, tirados das sessões
//! que o app já recebe. O clique aplica a combinação na nova conversa da Central (`NewSession::apply_shortcut`).
use super::*;
use crate::app::create::provider_name;
use crate::app::create::recents::{is_home_dir, same_path};
use crate::app::servers::norm;

use hangar_api::central::MAX_SHORTCUTS;
const RECENT_LIMIT: usize = 3;

fn account_key(s: &CentralShortcut) -> Option<&str> {
    s.account.as_deref().map(|a| a.strip_prefix("claude:").unwrap_or(a))
}

/// Mesma máquina, pasta, agente e conta: o que separa um recente de outro e de um fixo.
fn same_place(a: &CentralShortcut, b: &CentralShortcut) -> bool {
    a.machine.as_deref().map(norm) == b.machine.as_deref().map(norm)
        && same_path(&a.cwd, &b.cwd)
        && a.provider == b.provider
        // Recente sem conta (Codex, Antigravity) vale para qualquer conta do mesmo agente.
        && account_key(a).zip(account_key(b)).is_none_or(|(x, y)| x == y)
}

/// A escolha inteira, a mesma conta do servidor para não duplicar um fixo.
fn same_choice(a: &CentralShortcut, b: &CentralShortcut) -> bool {
    same_place(a, b) && a.model == b.model && a.effort == b.effort && a.surface == b.surface
}

/// As sessões das máquinas, da mais recente, uma por máquina, pasta, agente e conta, sem as que já são fixas. O modelo não
/// entra: o da sessão é o id resolvido pelo servidor, que nem sempre é uma linha do catálogo da tela de criar.
fn recent_shortcuts<'a>(
    sessions: impl IntoIterator<Item = (&'a str, &'a SessionInfo)>,
    pinned: &[CentralShortcut],
    limit: usize,
) -> Vec<CentralShortcut> {
    let mut ordered: Vec<(&str, &SessionInfo)> = sessions.into_iter().collect();
    ordered.sort_by(|a, b| b.1.last_activity.unwrap_or(0.).total_cmp(&a.1.last_activity.unwrap_or(0.)));
    let mut out: Vec<CentralShortcut> = Vec::new();
    for (machine, session) in ordered {
        if out.len() >= limit {
            break;
        }
        let Some(cwd) = session.cwd.as_deref().map(str::trim).filter(|c| !c.is_empty() && !is_home_dir(c)) else { continue };
        // Sessão de motor usa a conta do motor, que o atalho não guarda.
        if session.provider.is_empty() || session.engine.as_deref().is_some_and(|e| !e.is_empty()) {
            continue;
        }
        let provider = session.provider.as_str();
        // Só agentes que o compositor abre: uma execução de orquestração (`orq`) não vira atalho.
        if !crate::app::create::PROVIDERS.contains(&provider) {
            continue;
        }
        // Só a conta do Claude tem a mesma forma na sessão e na tela de criar; nas outras o recente usa a conta padrão.
        let account = (provider == "claude").then(|| session.conta.as_deref().map(str::trim).filter(|c| !c.is_empty())
            .map(|c| c.strip_prefix("claude:").unwrap_or(c).to_owned())).flatten();
        let candidate = CentralShortcut {
            id: String::new(),
            name: crate::composer::basename(cwd).to_owned(),
            cwd: cwd.to_owned(),
            machine: Some(machine.to_owned()),
            provider: provider.to_owned(),
            account,
            model: None,
            effort: None,
            surface: crate::app::create::has_surfaces(provider)
                .then(|| if session.headless { "headless" } else { "terminal" }.to_owned()),
        };
        if out.iter().chain(pinned).any(|o| same_place(o, &candidate)) {
            continue;
        }
        out.push(candidate);
    }
    out
}

/// O agente da pílula: o modelo quando o atalho tem um, senão o nome do agente.
fn agent_label(s: &CentralShortcut) -> String {
    match s.model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
        Some(model) => crate::status::model_label(model),
        None => provider_name(&s.provider).to_owned(),
    }
}

/// O botão pequeno do canto da pílula (fixar ou tirar), que aparece ao passar o mouse.
fn corner_action(id: String, icon: IconName, tip: String) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .role(Role::Button)
        .aria_label(tip.clone())
        .size(px(16.))
        .rounded(px(3.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
        .child(chrome::small_icon(icon, 10., theme::muted()))
}


fn section_label(text: String) -> Div {
    div().font_family(theme::MONO).text_size(px(10.)).text_color(theme::faint()).child(text.to_uppercase())
}

fn divider() -> Div {
    div().w(px(1.)).h(px(14.)).mx(px(2.)).bg(theme::border())
}

impl Hangar {
    fn central_shortcuts_supported(&self, cx: &App) -> bool {
        cx.try_global::<crate::update::Handle>()
            .and_then(|h| h.0.read(cx).active_api())
            .is_some_and(|api| api >= CENTRAL_SHORTCUTS_MIN_API)
    }

    /// Os fixos do perfil ativo, com a edição otimista enquanto o servidor não confirma.
    pub(super) fn current_shortcuts(&self) -> Vec<CentralShortcut> {
        if let Some(local) = &self.central.local_shortcuts {
            return local.clone();
        }
        let active = self.current_active_profile_id();
        self.current_profiles().into_iter().find(|p| p.id == active).map(|p| p.shortcuts).unwrap_or_default()
    }

    /// As máquinas da lista, as mesmas do resumo da frota; convidado não vê as pastas de quem o convidou.
    fn central_recent_shortcuts(&self, pinned: &[CentralShortcut]) -> Vec<CentralShortcut> {
        let keys: Vec<String> = if self.servers.is_empty() {
            vec![self.active_key()]
        } else {
            self.servers.iter().filter(|s| !s.disabled && !s.invite).map(|s| norm(&s.address)).collect()
        };
        let sessions = keys.iter().flat_map(|key| self.sessions_of(key).iter().map(move |s| (key.as_str(), s)));
        recent_shortcuts(sessions, pinned, RECENT_LIMIT)
    }

    fn apply_central_shortcut(&mut self, shortcut: CentralShortcut, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.new_chat.clone() else { return };
        view.update(cx, |view, cx| view.apply_shortcut(&shortcut, window, cx));
    }

    fn pin_central_shortcut(&mut self, shortcut: CentralShortcut, cx: &mut Context<Self>) {
        if !self.central_shortcuts_supported(cx) {
            return;
        }
        let pinned = self.current_shortcuts();
        // Fixar compara a conta exata: o recente sem conta casa com qualquer uma só para se esconder.
        let refusal = if pinned.iter().any(|s| same_choice(s, &shortcut) && account_key(s) == account_key(&shortcut)) {
            Some("central_shortcut_exists")
        } else if pinned.len() >= MAX_SHORTCUTS {
            Some("central_shortcut_limit")
        } else {
            None
        };
        if let Some(key) = refusal {
            self.central.profile_action_error = Some(tr(key));
            cx.notify();
            return;
        }
        let shortcut_profile = Some(self.current_active_profile_id());
        self.update_central_config(CentralConfigPatch { add_shortcut: Some(shortcut), shortcut_profile, ..Default::default() }, None, cx);
    }

    fn pin_current_shortcut(&mut self, cx: &mut Context<Self>) {
        if self.new_chat.as_ref().is_some_and(|view| view.read(cx).engine_active()) {
            self.central.profile_action_error = Some(tr("central_shortcut_engine"));
            cx.notify();
            return;
        }
        if self.new_chat.as_ref().is_some_and(|view| view.read(cx).choices_settling()) {
            self.central.profile_action_error = Some(tr("central_shortcut_wait"));
            cx.notify();
            return;
        }
        let current = self.new_chat.as_ref().and_then(|view| view.read(cx).current_shortcut());
        match current {
            Some(shortcut) => self.pin_central_shortcut(shortcut, cx),
            None => {
                self.central.profile_action_error = Some(tr("central_shortcut_pick_folder"));
                cx.notify();
            }
        }
    }

    fn remove_central_shortcut(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.central_shortcuts_supported(cx) || id.is_empty() {
            return;
        }
        let shortcut_profile = Some(self.current_active_profile_id());
        self.update_central_config(CentralConfigPatch { remove_shortcut: Some(id), shortcut_profile, ..Default::default() }, None, cx);
    }

    /// A pílula de um atalho: pasta, nome e agente; a ação do canto (tirar ou fixar) aparece sob o ponteiro.
    fn central_shortcut_pill(
        &self,
        key: String,
        shortcut: CentralShortcut,
        fixed: bool,
        current: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = SharedString::from(format!("central-shortcut-{key}"));
        let machine = shortcut.machine.as_deref().map(norm).unwrap_or_else(|| self.active_key());
        let machine_name = self.machine_tag_of(&machine).name;
        let agent = agent_label(&shortcut);
        let tip = format!("{}\n{machine_name} · {agent}", shortcut.cwd);
        let aria = tr("central_shortcut_apply").replace("{name}", &shortcut.name);
        let fg = if current { theme::text() } else { theme::muted() };
        let (bg, border) = if current {
            (theme::accent().opacity(0.18), theme::accent().opacity(0.50))
        } else {
            (if fixed { theme::inset() } else { transparent_black() }, theme::border_strong())
        };
        let action = if fixed {
            let id = shortcut.id.clone();
            // Antes de o servidor confirmar o atalho não tem id: ainda não dá para tirar.
            (!id.is_empty()).then(|| corner_action(format!("central-shortcut-remove-{key}"), IconName::Close, tr("central_shortcut_remove"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.remove_central_shortcut(id.clone(), cx);
                })))
        } else if self.central_shortcuts_supported(cx) {
            let pin = shortcut.clone();
            Some(corner_action(format!("central-shortcut-pin-{key}"), IconName::Pin, tr("central_shortcut_pin"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.pin_central_shortcut(pin.clone(), cx);
                })))
        } else {
            // Servidor sem atalhos gravados: o recente aparece, mas não dá para fixar.
            None
        };
        let apply = shortcut.clone();
        div()
            .id(SharedString::from(format!("central-shortcut-{key}")))
            .group(group.clone())
            .role(Role::Button)
            .aria_label(aria)
            .h(px(24.))
            .pl(px(8.))
            .pr(px(4.))
            .flex_shrink_0()
            .rounded(px(5.))
            .bg(bg)
            .border_1()
            .border_color(border)
            .when(!fixed, |el| el.border_dashed())
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
            .flex()
            .items_center()
            .gap(px(5.))
            .font_family(theme::MONO)
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.apply_central_shortcut(apply.clone(), window, cx)))
            .child(chrome::small_icon(IconName::Folder, 12., fg))
            .child(div().max_w(px(140.)).truncate().child(shortcut.name.clone()))
            .child(div().text_size(px(9.5)).text_color(theme::faint()).whitespace_nowrap().child(agent))
            .child(
                div()
                    .size(px(16.))
                    .flex_shrink_0()
                    .opacity(0.)
                    .group_hover(group, |s| s.opacity(1.))
                    .children(action),
            )
            .into_any_element()
    }

    /// "FIXOS" e "RECENTES" depois dos perfis, na mesma linha que quebra; `None` com servidor sem atalhos.
    pub(super) fn render_central_shortcuts(&self, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        // Os fixos ficam no servidor; os recentes saem das sessões que o app já tem e aparecem com qualquer servidor.
        let supported = self.central_shortcuts_supported(cx);
        let pinned = if supported { self.current_shortcuts() } else { Vec::new() };
        let recent = self.central_recent_shortcuts(&pinned);
        let current = self.new_chat.as_ref().and_then(|view| view.read(cx).current_shortcut());
        let mut out: Vec<AnyElement> = Vec::new();
        if supported {
            let add_tip = tr("central_shortcut_add");
            out.push(divider().into_any_element());
            out.push(section_label(tr("central_shortcuts_fixed")).into_any_element());
            let pinned_count = pinned.len();
            for (ix, shortcut) in pinned.into_iter().enumerate() {
                let on = current.as_ref().is_some_and(|c| same_choice(c, &shortcut));
                let key = if shortcut.id.is_empty() { format!("new-{ix}") } else { shortcut.id.clone() };
                out.push(self.central_shortcut_pill(key, shortcut, true, on, cx));
            }
            if pinned_count < MAX_SHORTCUTS {
                out.push(
                    hud_button("central-shortcut-add", Some(IconName::Plus), None, false, true)
                        .aria_label(add_tip.clone())
                        .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(add_tip.clone()).build(w, cx))
                        .on_click(cx.listener(|this, _, _, cx| this.pin_current_shortcut(cx)))
                        .into_any_element(),
                );
            }
        }
        if !recent.is_empty() {
            out.push(divider().into_any_element());
            out.push(section_label(tr("central_shortcuts_recent")).into_any_element());
            for (ix, shortcut) in recent.into_iter().enumerate() {
                let on = current.as_ref().is_some_and(|c| same_place(c, &shortcut));
                out.push(self.central_shortcut_pill(format!("recent-{ix}"), shortcut, false, on, cx));
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{agent_label, recent_shortcuts, same_choice};
    use crate::api::dto::SessionInfo;
    use hangar_api::central::CentralShortcut;

    fn session(cwd: &str, provider: &str, conta: &str, at: f64, headless: bool) -> SessionInfo {
        SessionInfo {
            cwd: Some(cwd.to_owned()),
            provider: provider.to_owned(),
            conta: Some(conta.to_owned()),
            last_activity: Some(at),
            headless,
            ..Default::default()
        }
    }

    #[test]
    fn recents_are_newest_first_distinct_and_skip_pinned_home_and_engine() {
        let a = "http://a:8765";
        let b = "http://b:8765";
        let mut engine = session("/p/motor", "claude", "claude:/h/.claude", 9., true);
        engine.engine = Some("proxy".into());
        let list = [
            (a, session("/p/hangar", "claude", "claude:/h/.claude", 5., true)),
            (a, session("/p/hangar/", "claude", "claude:/h/.claude", 4., false)),
            (b, session("/p/hangar", "claude", "claude:/h/.claude", 3., true)),
            (a, session("/home/ana", "codex", "codex:/h/.codex", 8., false)),
            (a, engine),
            (a, session("/p/web", "codex", "codex:/h/.codex", 7., false)),
            (a, session("/p/api", "pi", "", 2., false)),
            (a, session("/p/orq", "orq", "", 10., false)),
        ];
        let pinned = [CentralShortcut {
            cwd: "/p/web".into(),
            provider: "codex".into(),
            machine: Some("HTTP://A:8765/".into()),
            account: Some("codex:/h/.codex".into()),
            model: Some("gpt".into()),
            ..Default::default()
        }];
        let recent = recent_shortcuts(list.iter().map(|(m, s)| (*m, s)), &pinned, 3);
        let seen: Vec<(&str, &str, Option<&str>)> =
            recent.iter().map(|s| (s.machine.as_deref().unwrap(), s.cwd.as_str(), s.account.as_deref())).collect();
        assert_eq!(seen, [(a, "/p/hangar", Some("/h/.claude")), (b, "/p/hangar", Some("/h/.claude")), (a, "/p/api", None)]);
        assert_eq!(recent[0].surface.as_deref(), Some("headless"));
        assert_eq!(recent[2].surface, None);
        assert_eq!(recent[0].name, "hangar");
    }

    #[test]
    fn same_choice_and_label_follow_the_saved_fields() {
        let base = CentralShortcut { cwd: "/p/app".into(), provider: "claude".into(), model: Some("opus".into()), ..Default::default() };
        assert_eq!(agent_label(&base), "Opus");
        assert_eq!(agent_label(&CentralShortcut { model: Some("gpt-5.5".into()), ..base.clone() }), "gpt-5.5");
        assert_eq!(agent_label(&CentralShortcut { model: None, provider: "codex".into(), ..base.clone() }), "Codex");
        assert!(same_choice(&base, &CentralShortcut { cwd: "/p/app/".into(), name: "outro".into(), ..base.clone() }));
        assert!(!same_choice(&base, &CentralShortcut { effort: Some("high".into()), ..base.clone() }));
    }
}
