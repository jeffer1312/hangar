//! Login Claude perto de vencer numa máquina: uma linha por conta e o botão que leva à página de Contas dela.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Expiring {
    label: String,
    expires_at: f64,
}

/// Evento `login_expiring` da lista: as contas que vencem em até 12 h ou já venceram; `None` corpo que não se lê.
pub(super) fn parse(data: &serde_json::Value) -> Option<Vec<Expiring>> {
    Some(data.get("accounts")?.as_array()?.iter().filter_map(|account| Some(Expiring {
        label: account.get("label")?.as_str()?.to_owned(),
        expires_at: account.get("expires_at")?.as_f64()?,
    })).collect())
}

/// A frase de uma conta, pelo tempo que falta em `now` (segundos Unix).
fn line(account: &Expiring, now: f64) -> String {
    login_expiring_line(&account.label, account.expires_at - now)
}

/// A frase de uma conta pelos segundos que faltam (`left`); a novidade usa a mesma.
pub(crate) fn login_expiring_line(label: &str, left: f64) -> String {
    if left <= 0. { return tr_shared("login_expiring_past", &[("label", label)]); }
    if left < 3600. { return tr_shared("login_expiring_soon", &[("label", label)]); }
    let hours = (left / 3600.).ceil().to_string();
    tr_shared("login_expiring_hours", &[("label", label), ("hours", &hours)])
}

/// De quanto em quanto tempo a lista se redesenha enquanto há aviso: o "vence em N h" é calculado no desenho.
const REDRAW_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

impl Hangar {
    /// Contas de uma máquina (evento `login_expiring`; lista vazia também na queda do stream). Devolve se mudou.
    pub(super) fn set_login_expiring(&mut self, key: &str, accounts: Vec<Expiring>, cx: &mut Context<Self>) -> bool {
        let changed = if accounts.is_empty() { self.login_expiring.remove(key).is_some() }
            else if self.login_expiring.get(key) == Some(&accounts) { false }
            else { self.login_expiring.insert(key.to_owned(), accounts); true };
        self.sync_login_expiring_redraw(cx);
        changed
    }

    /// O servidor só reenvia o aviso quando a lista muda: sem este relógio, o "vence em N h" ficaria parado.
    /// Liga com o primeiro aviso de qualquer máquina e desliga quando todas ficam sem.
    pub(super) fn sync_login_expiring_redraw(&mut self, cx: &mut Context<Self>) {
        if self.login_expiring.is_empty() { self.login_expiring_redraw = None; return; }
        if self.login_expiring_redraw.is_some() { return; }
        self.login_expiring_redraw = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(REDRAW_EVERY).await;
            // A raiz também: a bandeja das máquinas é desenhada nela, fora da área da lista.
            if this.update(cx, |this, cx| this.notify_areas(panes::AreaSet::NAV, cx)).is_err() { break; }
        }));
    }

    /// Máquinas com login vencendo: a ativa primeiro, depois as outras em ordem estável.
    pub(super) fn login_expiring_keys(&self) -> Vec<String> {
        let active = self.active_key();
        let mut keys: Vec<String> = self.login_expiring.keys().cloned().collect();
        keys.sort_by_key(|key| (*key != active, key.clone()));
        keys
    }

    /// As frases do aviso de uma máquina, na hora do desenho: o servidor só reenvia quando a lista muda.
    pub(super) fn login_expiring_lines(&self, key: &str) -> Vec<String> {
        let now = super::accounts::now();
        self.login_expiring.get(key).map(|accounts| accounts.iter().map(|account| line(account, now)).collect()).unwrap_or_default()
    }

    /// A página de Contas mostra a máquina ativa: o aviso de outra a torna ativa antes.
    pub(super) fn open_login_accounts(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active_key(key) && let Some(entry) = self.server_entry(key).cloned() { self.activate_server(entry, window, cx); }
        self.open_settings(settings::Page::Accounts, window, cx);
    }

    /// Alça de foco do botão do aviso na lista virtualizada: a mesma no `splice_focusable` e no botão, para o Tab passar por ele.
    pub(super) fn login_expiring_focus(key: &str, window: &mut Window, cx: &mut App) -> FocusHandle {
        window.use_keyed_state(SharedString::from(format!("login-expiring-{key}-focus")), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone()
    }

    /// Aviso de uma máquina, se alguma conta dela estiver com o login vencendo. `compact`: uma linha só, para a barra das abas.
    /// `named`: sem cabeçalho de máquina por perto, o aviso diz de qual máquina é. `focus`: a alça da lista virtualizada.
    pub(super) fn render_login_expiring_notice(&self, key: &str, compact: bool, named: bool, focus: Option<FocusHandle>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lines = self.login_expiring_lines(key);
        if lines.is_empty() { return None; }
        let machine = named.then(|| self.keyring_label(key, cx));
        let server = key.to_owned();
        let button = login_expiring_button(SharedString::from(format!("login-expiring-open-{key}")))
            .when_some(focus, |button, focus| button.track_focus(&focus))
            .on_click(cx.listener(move |this, _, window, cx| this.open_login_accounts(&server, window, cx)));
        let id = SharedString::from(format!("login-expiring-{key}"));
        Some(if compact {
            let text = machine.into_iter().chain([lines.join(" · ")]).collect::<Vec<_>>().join(" · ");
            // Encolhe com a janela: a frase corta (inteira na dica) e o botão fica sempre à vista.
            let tip = text.clone();
            div().id(id).flex_shrink(1.).flex().items_center().gap_1().max_w(px(420.))
                .role(Role::Group).aria_label(text.clone())
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .child(div().min_w_0().truncate().text_xs().text_color(theme::warning()).child(text))
                .child(button)
                .into_any_element()
        } else {
            login_expiring_banner(id, machine, lines, button.w_full()).into_any_element()
        })
    }

    /// No trilho os avisos não cabem: um botão por máquina, com as frases na dica, que leva às Contas dela.
    pub(super) fn render_login_expiring_rail(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.login_expiring_keys().into_iter().filter_map(|key| {
            let lines = self.login_expiring_lines(&key);
            if lines.is_empty() { return None; }
            let text = format!("{} · {}", self.keyring_label(&key, cx), lines.join(" · "));
            let server = key.clone();
            Some(Button::new(SharedString::from(format!("login-expiring-rail-{key}"))).xsmall().outline().flex_shrink_0()
                .icon(IconName::TriangleAlert).label(lines.len().to_string())
                .tooltip(text.clone()).accessibility_label(text)
                .on_click(cx.listener(move |this, _, window, cx| this.open_login_accounts(&server, window, cx)))
                .into_any_element())
        }).collect()
    }
}

/// O botão do aviso, sem o clique: quem o usa liga a ação (a novidade não liga nenhuma).
pub(crate) fn login_expiring_button(id: SharedString) -> Button {
    Button::new(id).xsmall().flex_shrink_0().primary().label(tr_shared("login_expiring_action", &[]))
}

/// O aviso largo da lista de sessões: a máquina, quando não há cabeçalho dela por perto, uma frase por conta e o botão embaixo.
pub(crate) fn login_expiring_banner(id: SharedString, machine: Option<String>, lines: Vec<String>, button: impl IntoElement) -> Stateful<Div> {
    let text = machine.iter().cloned().chain([lines.join(" · ")]).collect::<Vec<_>>().join(" · ");
    div().id(id).flex_shrink_0().mx(px(8.)).my(px(4.)).p_2().rounded(px(8.)).bg(theme::inset()).flex().flex_col().gap_1()
        .role(Role::Group).aria_label(text)
        .children(machine.map(|machine| div().text_xs().text_color(theme::muted()).truncate().child(machine)))
        .children(lines.into_iter().map(|line| div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::warning()).whitespace_normal().child(line)))
        .child(button)
}

#[cfg(test)]
mod tests {
    use super::{Expiring, line, parse};
    use serde_json::json;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn login_expiring_event_reads_the_accounts_or_nothing() {
        let accounts = parse(&json!({"accounts": [{"label": "Felizardo 2", "expires_at": 1765800000.0}, {"label": "B", "expires_at": 7}]})).unwrap();
        assert_eq!(accounts, vec![
            Expiring { label: "Felizardo 2".into(), expires_at: 1765800000.0 },
            Expiring { label: "B".into(), expires_at: 7. },
        ]);
        assert_eq!(parse(&json!({"accounts": []})), Some(Vec::new()));
        assert_eq!(parse(&json!({"accounts": [{"label": "A"}, {"label": "B", "expires_at": 1.0}]})), Some(vec![Expiring { label: "B".into(), expires_at: 1.0 }]));
        assert_eq!(parse(&json!({"accounts": [{"label": 3, "expires_at": 1.0}]})), Some(Vec::new()));
        assert_eq!(parse(&json!({})), None);
        assert_eq!(parse(&json!([])), None);
    }

    #[test]
    fn login_expiring_line_follows_the_time_left() {
        crate::i18n::english_in_this_thread(false);
        let account = Expiring { label: "Felizardo 2".into(), expires_at: 100_000. };
        let at = |now: f64| line(&account, now);
        let shared = crate::i18n::tr_shared;
        assert_eq!(at(100_000.), shared("login_expiring_past", &[("label", "Felizardo 2")]));
        assert_eq!(at(200_000.), shared("login_expiring_past", &[("label", "Felizardo 2")]));
        assert_eq!(at(100_000. - 1.), shared("login_expiring_soon", &[("label", "Felizardo 2")]));
        assert_eq!(at(100_000. - 3599.), shared("login_expiring_soon", &[("label", "Felizardo 2")]));
        assert_eq!(at(100_000. - 3600.), shared("login_expiring_hours", &[("label", "Felizardo 2"), ("hours", "1")]));
        // Arredonda para cima: 2 h e 1 s faltando ainda dizem 3 h.
        assert_eq!(at(100_000. - 7201.), shared("login_expiring_hours", &[("label", "Felizardo 2"), ("hours", "3")]));
        assert_eq!(at(100_000. - 86_400.), shared("login_expiring_hours", &[("label", "Felizardo 2"), ("hours", "24")]));
        assert!(at(100_000. - 7201.).contains("Felizardo 2") && at(100_000. - 7201.).contains("3 h"), "a frase traz a conta e as horas");
        for now in [0., 100_000. - 1., 100_000. - 7201.] { assert!(!at(now).contains("login_expiring"), "as chaves existem no dicionário"); }
    }
}
