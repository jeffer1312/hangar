//! Ordem das contas de um agente escolhida pelo dono, no cartão de contas: arrastar a linha, o menu dela e "Automático".
//! Quem abre a sessão por ela é o servidor; daqui só sai a lista nova.
use super::*;
use std::rc::Rc;
use gpui_kit::component::menu::PopupMenu;

/// As contas com lugar depois de `key` ir para a posição `to` de `shown` (a lista da tela, com as `pinned` primeiras já
/// posicionadas): ela e as que ficam acima ganham lugar, e nenhuma das outras perde o seu.
fn placed(shown: &[String], pinned: usize, key: &str, to: usize) -> Option<Vec<String>> {
    let from = shown.iter().position(|k| k == key)?;
    if to >= shown.len() || (from == to && from < pinned) { return None; }
    let mut next = shown.to_vec();
    let moving = next.remove(from);
    next.insert(to, moving);
    next.truncate(if from < pinned { pinned } else { pinned + 1 }.max(to + 1));
    Some(next)
}

/// As contas de um agente como estão na tela: as `pinned` primeiras são as posicionadas.
pub(super) struct AccountOrder { pub provider: &'static str, pub shown: Vec<String>, pub pinned: usize }

#[derive(Clone)]
struct AccountDrag { provider: &'static str, id: String, label: String, from: usize }

impl Render for AccountDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        super::super::machine_order::drag_chip(self.label.clone())
    }
}

fn order_menu(hangar: WeakEntity<Hangar>, id: String, at: usize, order: Rc<AccountOrder>, saving: bool) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |menu, _, _| {
        let item = |label: &str, icon: IconName, next: Option<Vec<String>>| {
            let (hangar, provider) = (hangar.clone(), order.provider);
            PopupMenuItem::new(tr(label)).icon(icon).disabled(saving || next.is_none()).on_click(move |_, _, cx| {
                let Some(next) = next.clone() else { return };
                let _ = hangar.update(cx, |this, cx| this.save_account_order(provider, next, cx));
            })
        };
        let to = |to: Option<usize>| placed(&order.shown, order.pinned, &id, to?);
        let without = (at < order.pinned).then(|| order.shown[..order.pinned].iter().filter(|k| **k != id).cloned().collect());
        super::super::sidebar::menu_style(menu)
            .item(item("usage_card_order_first", IconName::Flag, to(Some(0))))
            .item(item("machine_order_up", IconName::ArrowUp, to(at.checked_sub(1))))
            .item(item("machine_order_down", IconName::ArrowDown, to(Some(at + 1))))
            .separator()
            .item(item("usage_card_order_remove", IconName::X, without))
    }
}

/// A posição de cada conta de `provider` depois de gravada a `order`.
pub(super) fn apply(accounts: &mut [Credential], provider: &str, order: &[String]) {
    for account in accounts.iter_mut().filter(|c| c.kind == provider) {
        account.pin = order.iter().position(|id| *id == account.id).and_then(|at| u32::try_from(at + 1).ok());
    }
}

/// As contas com lugar, em ordem.
pub(super) fn pins(accounts: &[Credential]) -> Vec<(u32, String)> {
    let mut pins: Vec<_> = accounts.iter().filter_map(|c| Some((c.pin?, c.id.clone()))).collect();
    pins.sort();
    pins
}

/// Os agentes cuja ordem difere entre as duas leituras.
pub(super) fn moved(before: &[(u32, String)], after: &[(u32, String)]) -> Vec<&'static str> {
    let of = |pins: &[(u32, String)], kind: &str| pins.iter().filter(|(_, id)| id.split(':').next() == Some(kind)).cloned().collect::<Vec<_>>();
    ["claude", "codex", "antigravity"].into_iter().filter(|kind| of(before, kind) != of(after, kind)).collect()
}

/// O botão do cabeçalho do agente que volta à escolha automática.
pub(crate) fn auto_button(provider: &str) -> Button {
    Button::new(SharedString::from(format!("usage-order-auto-{provider}"))).outline().xsmall()
        .icon(IconName::RotateCcw).label(tr("usage_card_order_auto"))
}

impl Hangar {
    /// Algum agente tem mais de uma conta na lista da sessão aberta.
    pub(in crate::app) fn can_order_accounts(&self) -> bool {
        self.session_accounts().ok().is_some_and(|list| ["claude", "codex", "antigravity"].iter()
            .any(|kind| list.iter().filter(|c| c.kind == *kind).count() > 1))
    }

    /// Linha que se arrasta sobre outra do mesmo agente, com o menu da ordem no clique direito.
    pub(super) fn orderable_account(&self, row: AnyElement, id: &str, label: &str, at: usize, order: &Rc<AccountOrder>, cx: &mut Context<Self>) -> AnyElement {
        let group = SharedString::from(format!("usage-order-{id}"));
        let drag = AccountDrag { provider: order.provider, id: id.to_owned(), label: label.to_owned(), from: at };
        let (provider, target) = (order.provider, order.clone());
        let saving = self.accounts.order_saving;
        // Botão desligado engole o clique da linha: as bolinhas ficam por cima dele e arrastam sempre.
        let grip = div().id(SharedString::from(format!("usage-grip-{id}"))).absolute().left_0().top_0().bottom_0().w(px(11.))
            .flex().items_center().justify_center().cursor_grab().opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))
            .child(chrome::small_icon(IconName::GripVertical, 11., theme::faint()))
            .when(!saving, |el| el.on_drag(drag.clone(), |drag, _, _, cx| cx.new(|_| drag.clone())));
        // A borda guarda o vão entre as linhas; no arrasto, a do lado em que a conta vai cair vira a marca.
        div().id(group.clone()).group(group).relative().w_full().border_t(px(1.5)).border_b(px(1.5)).border_color(transparent_black())
            .child(row).child(grip)
            .when(!saving, |el| el.on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                .can_drop(move |value, _, _| value.downcast_ref::<AccountDrag>().is_some_and(|d| d.provider == provider && d.from != at))
                .drag_over::<AccountDrag>(move |style, drag, _, _| {
                    let style = style.border_color(theme::accent());
                    if drag.from > at { style.border_b(px(0.)).pb(px(1.5)) } else { style.border_t(px(0.)).pt(px(1.5)) }
                })
                .on_drop(cx.listener(move |this, drag: &AccountDrag, _, cx| {
                    if let Some(next) = placed(&target.shown, target.pinned, &drag.id, at) { this.save_account_order(provider, next, cx); }
                })))
            .context_menu(order_menu(cx.entity().downgrade(), id.to_owned(), at, order.clone(), saving))
            .into_any_element()
    }

    /// Grava a ordem na máquina das contas à mostra; lista vazia volta à escolha automática.
    pub(super) fn save_account_order(&mut self, provider: &'static str, order: Vec<String>, cx: &mut Context<Self>) {
        if self.accounts.order_saving { return; }
        let Some(api) = self.open_api.clone().or_else(|| self.api.clone()) else { return };
        let server = self.open_api.is_some().then(|| self.open_server());
        (self.accounts.order_saving, self.accounts.order_error) = (true, None);
        let done = self.accounts_send_later();
        let body = json!({"provider": provider, "accounts": order});
        self.runtime.spawn(async move {
            done(AccountsReply::Order(provider, server, api.server_send(reqwest::Method::PUT, &["accounts", "order"], Some(body), 15).await)).await
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{moved, placed};

    #[test]
    fn only_the_agent_whose_order_changed_is_reported() {
        let pins = |ids: &[&str]| ids.iter().zip(1..).map(|(id, at)| (at, id.to_string())).collect::<Vec<_>>();
        let before = pins(&["claude:/a", "claude:/b"]);
        assert!(moved(&before, &before).is_empty());
        assert_eq!(moved(&before, &pins(&["claude:/b", "claude:/a"])), ["claude"]);
        assert_eq!(moved(&before, &[]), ["claude"]);
        assert_eq!(moved(&[], &pins(&["codex:/a"])), ["codex"]);
    }

    #[test]
    fn a_placed_account_pins_itself_and_the_ones_above_it() {
        let shown: Vec<String> = ["a", "b", "c", "d"].map(String::from).into();
        let place = |pinned, key, to| placed(&shown, pinned, key, to).map(|ids| ids.concat());
        assert_eq!(place(0, "c", 0).as_deref(), Some("c"), "só a posta em primeiro ganha lugar");
        assert_eq!(place(0, "a", 0).as_deref(), Some("a"), "a que já aparecia no topo passa a ter lugar");
        assert_eq!(place(0, "d", 2).as_deref(), Some("abd"));
        assert_eq!(place(1, "c", 0).as_deref(), Some("ca"), "a que já tinha lugar continua com ele");
        assert_eq!(place(2, "a", 1).as_deref(), Some("ba"));
        assert_eq!(place(1, "a", 3).as_deref(), Some("bcda"));
        assert_eq!(place(1, "a", 0), None, "no mesmo lugar nada muda");
        assert_eq!((place(0, "d", 4), place(0, "x", 0)), (None, None));
    }
}
