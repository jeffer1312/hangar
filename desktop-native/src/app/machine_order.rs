//! Ordem das máquinas escolhida pela pessoa (menu do cabeçalho e arrasto), guardada neste computador. Só muda a ordem em
//! que os blocos aparecem: a lista de conexões, a ativa e o resto ficam como estão.
use super::*;
use gpui_kit::component::menu::PopupMenu;

fn order_path() -> Option<PathBuf> { Some(crate::appearance::dir()?.join("machine-order.json")) }

static ORDER_WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

pub(super) fn load() -> Vec<String> { crate::appearance::load_json(order_path()) }

/// `items` na ordem guardada; quem não está nela vem depois, na ordem em que já vinha.
pub(super) fn ordered<T>(mut items: Vec<T>, key: impl Fn(&T) -> String, order: &[String]) -> Vec<T> {
    items.sort_by_cached_key(|item| { let k = key(item); order.iter().position(|o| *o == k).unwrap_or(usize::MAX) });
    items
}

/// As máquinas das abas: a ativa primeiro enquanto a pessoa não escolheu uma ordem (`chosen`); com ela, a ordem escolhida,
/// e a ativa ainda fora da lista gravada entra na frente.
pub(super) fn tab_machine_keys(active: &str, ordered: Vec<String>, chosen: bool) -> Vec<String> {
    if chosen && ordered.iter().any(|k| k == active) { return ordered; }
    std::iter::once(active.to_owned()).chain(ordered.into_iter().filter(|k| k != active)).collect()
}

/// A ordem guardada com as máquinas à vista (`shown`, na ordem da tela) trocadas por `next` nos lugares que já ocupavam:
/// a guardada que não está à vista (desligada) não sai do lugar, e a que ainda não tinha lugar entra no fim.
fn placed(order: &[String], shown: &[String], next: Vec<String>) -> Vec<String> {
    let mut full: Vec<String> = Vec::new();
    for key in order.iter().chain(shown) { if !full.contains(key) { full.push(key.clone()); } }
    let mut slots: Vec<usize> = next.iter().filter_map(|key| full.iter().position(|f| f == key)).collect();
    slots.sort_unstable();
    for (slot, key) in slots.into_iter().zip(next) { full[slot] = key; }
    full
}

/// A ordem depois de `key` trocar de lugar com a vizinha (`step` -1 ou 1) entre as `shown`; `None` na ponta ou fora delas.
pub(super) fn moved(order: &[String], shown: &[String], key: &str, step: isize) -> Option<Vec<String>> {
    let at = shown.iter().position(|k| k == key)?;
    let to = at.checked_add_signed(step).filter(|to| *to < shown.len())?;
    let mut next = shown.to_vec();
    next.swap(at, to);
    Some(placed(order, shown, next))
}

/// A ordem depois de soltar `key` sobre `onto`: ela fica no lugar de `onto`, que anda um passo para o lado de onde ela veio.
pub(super) fn dropped(order: &[String], shown: &[String], key: &str, onto: &str) -> Option<Vec<String>> {
    let from = shown.iter().position(|k| k == key)?;
    let to = shown.iter().position(|k| k == onto).filter(|to| *to != from)?;
    let mut next = shown.to_vec();
    let moving = next.remove(from);
    next.insert(to, moving);
    Some(placed(order, shown, next))
}

/// O cabeçalho de máquina que está sendo arrastado: a chave e o nome que segue o ponteiro.
#[derive(Clone)]
pub(super) struct MachineDrag { key: String, label: String }

impl Render for MachineDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_chip(self.label.clone())
    }
}

/// O nome que segue o ponteiro enquanto se arrasta.
pub(super) fn drag_chip(label: String) -> Div {
    div().px_3().py(px(6.)).rounded(px(8.)).border_1().border_color(theme::border_strong()).bg(theme::raised())
        .shadow(theme::popover_shadow()).text_sm().child(label)
}

/// "Mover para cima" e "Mover para baixo" no clique direito do cabeçalho da máquina; o da ponta fica desligado. `shown`
/// são as máquinas da lista onde o cabeçalho está, na ordem da tela.
pub(super) fn machine_menu(hangar: WeakEntity<Hangar>, key: String, shown: Vec<String>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |menu, _, _| {
        let at = shown.iter().position(|k| *k == key);
        let item = |label: String, icon: IconName, step: isize| {
            let (hangar, key, shown) = (hangar.clone(), key.clone(), shown.clone());
            let end = at.and_then(|at| at.checked_add_signed(step)).is_none_or(|to| to >= shown.len());
            PopupMenuItem::new(label).icon(icon).disabled(end).on_click(move |_, _, cx| {
                let _ = hangar.update(cx, |this, cx| this.shift_machine_order(&key, &shown, step, cx));
            })
        };
        super::sidebar::menu_style(menu).item(item(tr("machine_order_up"), IconName::ArrowUp, -1)).item(item(tr("machine_order_down"), IconName::ArrowDown, 1))
    }
}

impl Hangar {
    /// As conexões na ordem escolhida para a lista.
    pub(super) fn ordered_servers(&self) -> Vec<&servers::ServerEntry> {
        ordered(self.servers.iter().collect(), |s| servers::norm(&s.address), &self.sidebar.machine_order)
    }

    /// As máquinas com bloco na barra (as de `machine_lists`), na ordem da tela.
    pub(super) fn sidebar_machine_keys(&self) -> Vec<String> {
        let active = self.active_key();
        if !self.multi_server() { return vec![active]; }
        self.ordered_servers().into_iter().filter(|s| servers::has_section(s)).map(|s| servers::norm(&s.address))
            .filter(|key| *key == active || self.remote.contains_key(key)).collect()
    }

    /// Cabeçalho de máquina arrastável e alvo de outro cabeçalho; a linha de sessão só aceita sessão, então soltar nela
    /// não faz nada.
    pub(super) fn machine_header_drag(&self, el: Stateful<Div>, key: &str, label: &str, shown: Vec<String>, cx: &mut Context<Self>) -> Stateful<Div> {
        let onto = key.to_owned();
        el.on_drag(MachineDrag { key: key.to_owned(), label: label.to_owned() }, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .drag_over::<MachineDrag>(|style, _, _, _| style.bg(theme::accent_dim()))
            .on_drop(cx.listener(move |this, drag: &MachineDrag, _, cx| this.drop_machine(&drag.key, &onto, &shown, cx)))
    }

    pub(super) fn shift_machine_order(&mut self, key: &str, shown: &[String], step: isize, cx: &mut Context<Self>) {
        if let Some(order) = moved(&self.sidebar.machine_order, shown, key, step) { self.save_machine_order(order, cx); }
    }

    fn drop_machine(&mut self, key: &str, onto: &str, shown: &[String], cx: &mut Context<Self>) {
        if let Some(order) = dropped(&self.sidebar.machine_order, shown, key, onto) { self.save_machine_order(order, cx); }
    }

    fn save_machine_order(&mut self, order: Vec<String>, cx: &mut Context<Self>) {
        self.sidebar.machine_order = order;
        self.sidebar.machine_order_gen += 1;
        self.persist(order_path(), self.sidebar.machine_order_gen, &ORDER_WRITTEN, self.sidebar.machine_order.clone(), "machine_order_not_saved");
        // As abas moram em cima ou embaixo, fora da barra: todas as áreas redesenham (a lista delas se refaz pela nova ordem).
        self.notify_areas(panes::AreaSet::ALL, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{dropped, moved, ordered, tab_machine_keys};

    fn keys(list: &[&str]) -> Vec<String> { list.iter().map(|k| (*k).to_owned()).collect() }

    #[test]
    fn the_saved_order_comes_first_and_unknown_machines_keep_their_order_at_the_end() {
        let servers = keys(&["a", "b", "c", "d"]);
        assert_eq!(ordered(servers.clone(), String::clone, &keys(&["c", "a"])), keys(&["c", "a", "b", "d"]));
        assert_eq!(ordered(servers.clone(), String::clone, &[]), servers, "sem ordem guardada, a das conexões");
        assert_eq!(ordered(servers, String::clone, &keys(&["off", "d"])), keys(&["d", "a", "b", "c"]), "a guardada que não existe não atrapalha");
    }

    #[test]
    fn a_machine_swaps_with_its_neighbour_and_stops_at_the_ends() {
        let shown = keys(&["a", "b", "c"]);
        assert_eq!(moved(&[], &shown, "b", -1), Some(keys(&["b", "a", "c"])));
        assert_eq!(moved(&[], &shown, "b", 1), Some(keys(&["a", "c", "b"])));
        assert_eq!(moved(&[], &shown, "a", -1), None, "a primeira não sobe");
        assert_eq!(moved(&[], &shown, "c", 1), None, "a última não desce");
        assert_eq!(moved(&[], &shown, "x", 1), None, "fora da lista não mexe");
    }

    #[test]
    fn a_machine_out_of_view_keeps_its_place_in_the_saved_order() {
        // "off" está desligada: some da tela, mas volta no mesmo lugar.
        let order = keys(&["b", "off", "a"]);
        assert_eq!(moved(&order, &keys(&["b", "a", "new"]), "a", -1), Some(keys(&["a", "off", "b", "new"])));
        assert_eq!(moved(&order, &keys(&["b", "a", "new"]), "new", -1), Some(keys(&["b", "off", "new", "a"])), "a sem lugar entra no fim");
    }

    #[test]
    fn tabs_keep_the_active_machine_first_until_an_order_is_chosen() {
        let ordered = keys(&["dp", "nb", "vm"]);
        assert_eq!(tab_machine_keys("nb", ordered.clone(), false), keys(&["nb", "dp", "vm"]), "sem ordem escolhida, a ativa na frente");
        assert_eq!(tab_machine_keys("nb", ordered.clone(), true), keys(&["dp", "nb", "vm"]), "com ordem escolhida, ela vale também para a ativa");
        assert_eq!(tab_machine_keys("new", ordered, true), keys(&["new", "dp", "nb", "vm"]), "a ativa fora da lista gravada entra na frente");
    }

    #[test]
    fn dropping_a_machine_on_another_takes_its_place() {
        let shown = keys(&["a", "b", "c", "d"]);
        assert_eq!(dropped(&[], &shown, "a", "c"), Some(keys(&["b", "c", "a", "d"])), "descendo, fica depois do alvo");
        assert_eq!(dropped(&[], &shown, "d", "b"), Some(keys(&["a", "d", "b", "c"])), "subindo, fica antes do alvo");
        assert_eq!(dropped(&[], &shown, "b", "b"), None, "sobre si mesma não muda nada");
        assert_eq!(dropped(&[], &shown, "b", "x"), None);
    }
}
