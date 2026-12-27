//! A etapa "Sua conta": o login dos assistentes escolhidos, logo depois da instalação, pelo mesmo painel de Contas.
use super::*;
use super::flow::{self, Screen, Status};
use super::super::accounts::{FirstLogin, signs_in_here};
use super::super::servers::norm;
use super::screens::{agent_name, callout, muted_line, pill_outline, pill_primary, provider_badge, step_row, step_text};
use super::wizard::SetupWizard;

/// Uma conta basta para seguir; sem assistente que entre pelo Hangar, não há o que esperar.
fn ready(states: &[FirstLogin]) -> bool {
    states.iter().any(|s| matches!(s, FirstLogin::Connected { .. })) || states.iter().all(|s| *s == FirstLogin::OwnProgram)
}

/// "pro" vira "Pro": o servidor manda o plano como a API do provedor escreve.
fn plan_name(plan: &str) -> String {
    let mut chars = plan.chars();
    chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}

fn about(id: &str) -> String {
    match id {
        "claude" => tr("setup_account_claude"),
        "codex" => tr("setup_account_codex"),
        "antigravity" => tr("setup_account_antigravity"),
        _ => tr("setup_account_own"),
    }
}

impl SetupWizard {
    /// O app está ligado ao servidor que esta instalação subiu: só nele o login vale para este computador.
    fn app_is_here(&self, cx: &App) -> bool {
        let Some(here) = self.local_server() else { return false };
        self.hangar.read_with(cx, |hangar, _| hangar.api.as_ref().is_some_and(|api| norm(&api.identity()) == here)).unwrap_or(false)
    }

    fn wants_agy(&self) -> bool { self.agents.contains(&"antigravity") }

    /// Relê a cada quadro: o login termina no `Hangar`, e é a etapa daqui que libera o Continuar.
    pub(super) fn sync_account(&mut self, cx: &mut Context<Self>) {
        let read = (self.finished && self.app_is_here(cx)).then(|| self.hangar.read_with(cx, |hangar, _| {
            (ready(&self.agents.iter().map(|id| hangar.first_login(id)).collect::<Vec<_>>()), hangar.first_login_unread(self.wants_agy()))
        }).ok()).flatten();
        let (signed, unread) = read.unwrap_or_default();
        self.account_ready = signed;
        if unread { self.want_account(cx); }
    }

    /// Na etapa, com o app ligado a este computador, pede as contas uma vez. Adiado: quem chama pode estar dentro do `Hangar`.
    pub(super) fn want_account(&mut self, cx: &mut Context<Self>) {
        if self.viewing != Screen::Account || !self.finished { return; }
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |w, cx| {
                let known = w.local_server().is_some();
                if w.local_api().is_err() { return; }
                if !known { cx.notify(); }
                if !w.app_is_here(cx) { return; }
                let agy = w.wants_agy();
                let _ = w.hangar.update(cx, |hangar, cx| hangar.first_login_load(false, agy, cx));
            });
        }).detach();
    }

    /// `first`: o primeiro que ainda não entrou leva o botão cheio; os outros, o de contorno.
    fn login_row(&self, id: &'static str, state: FirstLogin, first: bool, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let said = |icon: AnyElement, text: String, color: Hsla| div().flex_shrink_0().flex().items_center().gap(px(8.)).text_size(px(13.)).text_color(color)
            .child(icon).child(text).into_any_element();
        let spinner = |color: Hsla| chrome::Spinner::new(SharedString::from(format!("setup-account-spin-{id}")), IconName::LoaderCircle, px(16.), color).into_any_element();
        let mut error = None;
        let trailing = match state {
            FirstLogin::OwnProgram => None,
            FirstLogin::Reading => Some(spinner(theme::muted())),
            FirstLogin::Failed(why) => {
                error = Some(why);
                Some(pill_outline(SharedString::from(format!("setup-account-retry-{id}")), tr("retry"), cx).small().rounded(px(8.))
                    .on_click(cx.listener(move |w, _, _, cx| { let _ = w.hangar.update(cx, |hangar, cx| hangar.first_login_load(true, id == "antigravity", cx)); })).into_any_element())
            }
            FirstLogin::SignedOut => {
                let (key, label) = (SharedString::from(format!("setup-account-enter-{id}")), tr("setup_account_enter"));
                let named = format!("{label}: {}", agent_name(id));
                Some(if first { pill_primary(key, label, cx) } else { pill_outline(key, label, cx) }.rounded(px(8.)).disabled(busy).when(busy, |b| b.opacity(0.4))
                    .accessibility_label(named)
                    .on_click(cx.listener(move |w, _, window, cx| { let _ = w.hangar.update(cx, |hangar, cx| hangar.first_login_start(id, window, cx)); }))
                    .into_any_element())
            }
            FirstLogin::Waiting => Some(said(spinner(theme::muted()), tr("setup_account_waiting"), theme::muted())),
            FirstLogin::Connected { plan } => Some(said(chrome::small_icon(IconName::Check, 17., theme::success()).into_any_element(), match plan {
                Some(plan) => tr("setup_account_connected_plan").replace("{plano}", &plan_name(&plan)),
                None => tr("setup_account_connected"),
            }, theme::success_text())),
        };
        step_row(SharedString::from(format!("setup-account-{id}")), false).role(Role::ListItem)
            .child(provider_badge(id, 40., 20., 10.))
            .child(step_text(agent_name(id).into(), about(id)).children(error.map(|why| div().text_size(px(12.5)).text_color(theme::danger_text())
                .whitespace_normal().child(why))))
            .children(trailing)
    }

    /// Uma linha por assistente escolhido e, embaixo, o login que está aberto.
    pub(super) fn render_account(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let body = div().max_w(px(760.)).flex().flex_col().gap(px(14.));
        if flow::status(Screen::Account, &self.view()) == Status::Pending {
            return body.child(muted_line("setup-account-pending", false, tr("setup_account_pending")));
        }
        if let Some(Err(why)) = &self.connection {
            return body.child(callout("setup-account-unreachable", tr("setup_account_unreachable"), vec![why.clone()], Vec::new()));
        }
        if self.local_server().is_none() { return body.child(muted_line("setup-account-reading", true, tr("setup_connect_reading"))); }
        if !self.app_is_here(cx) {
            let here = pill_primary("setup-account-connect-here", tr("setup_entry_connect_here"), cx).small()
                .on_click(cx.listener(|w, _, window, cx| w.connect_here(window, cx))).into_any_element();
            return body.child(callout("setup-account-elsewhere", tr("setup_account_elsewhere"), vec![tr("setup_account_elsewhere_hint")], vec![here]));
        }
        let read = self.hangar.update(cx, |hangar, cx| {
            let states: Vec<(&'static str, FirstLogin)> = self.agents.iter().map(|&id| (id, hangar.first_login(id))).collect();
            (states, hangar.first_login_panel_of().is_some(), hangar.first_login_panel(window, cx))
        });
        let Ok((states, busy, panel)) = read else { return body };
        // Uma conta só não tem "as outras".
        let several = states.iter().filter(|(id, _)| signs_in_here(id)).count() > 1;
        let first = states.iter().find(|(_, state)| *state == FirstLogin::SignedOut).map(|(id, _)| *id)
            .filter(|_| !states.iter().any(|(_, state)| matches!(state, FirstLogin::Connected { .. })));
        let rows: Vec<Stateful<Div>> = states.into_iter().map(|(id, state)| self.login_row(id, state, first == Some(id), busy, cx)).collect();
        body.child(div().id("setup-accounts").role(Role::List).flex().flex_col().gap(px(10.)).children(rows))
            .children(panel)
            .when(several, |el| el.child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("setup_account_one_is_enough"))))
    }
}

#[cfg(test)]
mod tests {
    use super::{FirstLogin, plan_name, ready};

    #[test]
    fn one_account_is_enough_and_agents_that_sign_in_alone_do_not_hold() {
        let connected = FirstLogin::Connected { plan: None };
        assert!(ready(&[FirstLogin::SignedOut, connected]));
        assert!(!ready(&[FirstLogin::SignedOut, FirstLogin::OwnProgram]));
        assert!(!ready(&[FirstLogin::Reading]));
        assert!(ready(&[FirstLogin::OwnProgram, FirstLogin::OwnProgram]));
    }

    #[test]
    fn plan_starts_with_a_capital() {
        assert_eq!(plan_name("pro"), "Pro");
        assert_eq!(plan_name(""), "");
    }
}
