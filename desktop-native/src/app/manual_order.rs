//! Ordem das sessões escolhida à mão (Alt+↑/↓): uma lista só para a barra lateral e as abas, guardada neste computador.
use super::*;
use super::grouping::ListRow;
use super::sidebar::{SidebarLists, Target, sections};

fn order_path() -> Option<PathBuf> { Some(crate::appearance::dir()?.join("session-order.json")) }

static ORDER_WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

pub(super) fn load() -> Vec<Target> { crate::appearance::load_json(order_path()) }

/// A posição de cada sessão na ordem; repetida no arquivo vale a primeira.
pub(super) fn ranks(order: &[Target]) -> HashMap<Target, usize> {
    let mut out = HashMap::new();
    for (at, target) in order.iter().enumerate() { out.entry(target.clone()).or_insert(at); }
    out
}

/// A ordem que começa com a da tela (`shown`), quando a pessoa passa para a manual; as guardadas que não estão à vista
/// (máquina desligada) ficam no fim.
pub(super) fn seeded(order: &[Target], shown: &[Target]) -> Vec<Target> {
    let mut out: Vec<Target> = Vec::new();
    for target in shown.iter().chain(order) { if !out.contains(target) { out.push(target.clone()); } }
    out
}

/// A ordem depois de trocar o bloco de `selected` pelo vizinho (`step` -1 ou 1) na seção dele. `sections` são as seções
/// da vista, cada uma com os blocos na ordem da tela; grupo é um bloco só. As sessões da seção trocam de lugar só entre
/// as posições que já ocupavam: as de outras seções e máquinas não se mexem. `None` na ponta ou fora das seções.
pub(super) fn moved(order: &[Target], sections: &[Vec<Vec<Target>>], selected: &Target, step: isize) -> Option<Vec<Target>> {
    let (section, at) = sections.iter().enumerate()
        .find_map(|(i, blocks)| blocks.iter().position(|b| b.contains(selected)).map(|at| (i, at)))?;
    let to = at.checked_add_signed(step).filter(|to| *to < sections[section].len())?;
    let mut blocks = sections[section].clone();
    blocks.swap(at, to);
    // Sessão nova ainda fora da ordem entra no fim, onde a tela já a mostra.
    let mut full = seeded(&[], order);
    for target in sections.iter().flatten().flatten() { if !full.contains(target) { full.push(target.clone()); } }
    let placed: Vec<Target> = blocks.into_iter().flatten().collect();
    let mut slots: Vec<usize> = placed.iter().filter_map(|t| full.iter().position(|f| f == t)).collect();
    slots.sort_unstable();
    for (slot, target) in slots.into_iter().zip(placed) { full[slot] = target; }
    Some(full)
}

impl Hangar {
    /// A posição de cada sessão com a ordem manual ligada; `None` na automática.
    pub(super) fn order_ranks(&self) -> Option<HashMap<Target, usize>> {
        appearance::get().manual_order.then(|| ranks(&self.sidebar.order))
    }

    /// As posições das sessões de uma máquina, pelo nome, para a lista dela.
    pub(super) fn machine_ranks(&self, key: &str) -> Option<HashMap<String, usize>> {
        appearance::get().manual_order.then(|| {
            let mut out = HashMap::new();
            for (at, t) in self.sidebar.order.iter().enumerate().filter(|(_, t)| t.server == key) { out.entry(t.name.clone()).or_insert(at); }
            out
        })
    }

    /// As seções da vista atual com os blocos na ordem da tela: as abas são uma seção só; na barra, cada seção dela.
    fn order_sections(&self, cx: &App) -> Vec<Vec<Vec<Target>>> {
        if appearance::get().navigation.tabs() {
            return vec![self.tab_groups().iter().map(|g| g.members.clone()).collect()];
        }
        let SidebarLists { machines, .. } = self.sidebar_lists(cx);
        let parts = sections(&machines, Self::by_machine(), self.multi_server());
        let clustered = super::grouping::cluster(&parts.iter().map(|p| p.rows.clone()).collect::<Vec<_>>(), &self.identities());
        clustered.iter().map(|rows| {
            let mut blocks: Vec<Vec<Target>> = Vec::new();
            for row in rows {
                match row {
                    ListRow::Header { .. } => blocks.push(Vec::new()),
                    ListRow::Session { row, block: Some(_) } => if let Some(b) = blocks.last_mut() { b.push(Target::new(row.server, &row.session.name)) },
                    ListRow::Session { row, block: None } => blocks.push(vec![Target::new(row.server, &row.session.name)]),
                    ListRow::External { .. } => {}
                }
            }
            blocks
        }).collect()
    }

    /// Todas as sessões da barra na ordem automática, sem filtro nem chip.
    fn auto_targets(&self) -> Vec<Target> {
        let active = self.active_key();
        let keys: Vec<String> = if self.multi_server() {
            self.servers.iter().filter(|s| servers::has_section(s)).map(|s| servers::norm(&s.address)).collect()
        } else { vec![active.clone()] };
        let mut out = Vec::new();
        for key in keys {
            let sessions = if key == active { &self.sessions[..] } else { match self.remote.get(&key) { Some(list) => &list.sessions[..], None => continue } };
            let l = super::sidebar::layout(sessions, "", Self::by_project(), &self.sidebar.hidden_on(&key), None);
            out.extend(l.waiting.iter().chain(l.groups.iter().flat_map(|g| g.sessions.iter())).map(|s| Target::new(&key, &s.name)));
        }
        out
    }

    /// Liga ou desliga a ordem manual; ligando, ela parte da ordem que está na tela.
    pub(super) fn set_manual_order(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == appearance::get().manual_order { return; }
        if on {
            // Com filtro ou chip, a tela mostra só parte: a ordem parte da lista inteira, senão as escondidas iriam para o fim.
            let filtering = !appearance::get().navigation.tabs()
                && (!self.sidebar.filter.read(cx).value().trim().is_empty() || self.sidebar.chip.is_some());
            let shown: Vec<Target> = if filtering { self.auto_targets() }
                else { self.order_sections(cx).into_iter().flatten().flatten().collect() };
            let order = seeded(&self.sidebar.order, &shown);
            self.save_order(order);
        }
        self.apply_appearance(appearance::Appearance { manual_order: on, ..appearance::get() }, true, cx);
    }

    /// Alt+↑ (`-1`) ou Alt+↓ (`1`): a sessão aberta troca de lugar com a vizinha; nas abas, com a da esquerda ou da direita.
    pub(super) fn move_session(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_keys_blocked(window, cx) { return; }
        let Some(selected) = self.selected_target() else { return };
        let was_manual = appearance::get().manual_order;
        self.set_manual_order(true, cx);
        let Some(order) = moved(&self.sidebar.order, &self.order_sections(cx), &selected, step) else {
            // Nada andou: a lista volta à ordem automática em vez de mudar de jeito sem motivo.
            if !was_manual { self.set_manual_order(false, cx); }
            return;
        };
        self.save_order(order);
        self.notify_areas(panes::AreaSet::NAV, cx);
        if appearance::get().navigation.tabs() { self.scroll_target_tab(&selected); return; }
        // A linha só muda de lugar no próximo desenho da lista: aí ela é levada à vista.
        cx.on_next_frame(window, move |this, _, _| {
            let Some(focus) = this.row_focus(&selected).cloned() else { return };
            for fit in [false, true] {
                let at = this.sidebar.list_keys(fit).borrow().iter().position(|e| e.focus.as_ref() == Some(&focus));
                if let Some(at) = at { this.sidebar.list_state(fit).scroll_to_reveal_item(at); }
            }
        });
    }

    /// A sessão renomeada mantém o lugar.
    pub(super) fn order_renamed(&mut self, old: &Target, new: &Target) {
        if old == new || !self.sidebar.order.contains(old) { return; }
        // Uma entrada antiga com o nome novo (sessão já fechada) sai, senão a renomeada herdaria o lugar dela.
        let order = self.sidebar.order.iter().filter(|t| *t != new).map(|t| if t == old { new.clone() } else { t.clone() }).collect();
        self.save_order(order);
    }

    fn save_order(&mut self, order: Vec<Target>) {
        self.sidebar.order = order;
        self.sidebar.order_gen += 1;
        self.persist(order_path(), self.sidebar.order_gen, &ORDER_WRITTEN, self.sidebar.order.clone(), "sidebar_order_not_saved");
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, moved, seeded};

    fn t(name: &str) -> Target { Target::new("h", name) }
    fn solo(names: &[&str]) -> Vec<Vec<Target>> { names.iter().map(|n| vec![t(n)]).collect() }

    #[test]
    fn the_session_swaps_with_its_neighbour_and_stops_at_the_ends() {
        let order = [t("a"), t("b"), t("c")];
        let list = [solo(&["a", "b", "c"])];
        assert_eq!(moved(&order, &list, &t("b"), 1), Some(vec![t("a"), t("c"), t("b")]));
        assert_eq!(moved(&order, &list, &t("b"), -1), Some(vec![t("b"), t("a"), t("c")]));
        assert_eq!(moved(&order, &list, &t("a"), -1), None, "a primeira não sobe");
        assert_eq!(moved(&order, &list, &t("c"), 1), None, "a última não desce");
        assert_eq!(moved(&order, &list, &t("x"), 1), None, "fora da vista não mexe");
    }

    #[test]
    fn a_group_moves_as_one_block() {
        let order = [t("a"), t("g1"), t("g2"), t("c")];
        let list = [vec![vec![t("a")], vec![t("g1"), t("g2")], vec![t("c")]]];
        assert_eq!(moved(&order, &list, &t("c"), -1), Some(vec![t("a"), t("c"), t("g1"), t("g2")]));
        assert_eq!(moved(&order, &list, &t("g2"), -1), Some(vec![t("g1"), t("g2"), t("a"), t("c")]), "qualquer membro leva o grupo");
    }

    #[test]
    fn other_sections_keep_their_places() {
        let x = |n: &str| Target::new("x", n);
        let order = [x("1"), t("a"), x("2"), t("b")];
        let list = [vec![vec![x("1")], vec![x("2")]], solo(&["a", "b"])];
        assert_eq!(moved(&order, &list, &t("a"), 1), Some(vec![x("1"), t("b"), x("2"), t("a")]));
    }

    #[test]
    fn a_session_missing_from_the_order_joins_at_the_end() {
        assert_eq!(moved(&[t("a")], &[solo(&["a", "new"])], &t("new"), -1), Some(vec![t("new"), t("a")]));
        assert_eq!(seeded(&[t("off"), t("a")], &[t("b"), t("a")]), vec![t("b"), t("a"), t("off")], "a da tela primeiro, a guardada fora dela no fim");
    }
}
