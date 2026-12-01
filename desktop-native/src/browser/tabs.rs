//! Abas do navegador de uma sessão, sem GPUI: ids, teto e qual aba fica ativa, na mesma regra do Electron
//! (`shell/navegador.cjs` `proximaAtiva`, `shell/main.cjs` `trocarAba`/`fecharAba`).

pub type TabId = u32;
pub const MAX_TABS: usize = 8;

/// Teto atingido; devolve a aba que não entrou para quem pediu a fechar.
#[derive(Debug, PartialEq, Eq)]
pub struct Full<T>(pub T);

#[derive(Debug, PartialEq, Eq)]
pub struct Missing;

#[derive(Debug, PartialEq, Eq)]
pub struct Closed<T> { pub tab: T, pub next_active: Option<TabId> }

pub struct TabSet<T> {
    tabs: Vec<(TabId, T)>,
    next_id: TabId,
    active: Option<TabId>,
    previous: Option<TabId>,
}

impl<T> Default for TabSet<T> {
    fn default() -> Self { Self { tabs: Vec::new(), next_id: 1, active: None, previous: None } }
}

impl<T> TabSet<T> {
    /// A nova entra no fim e vira a ativa.
    pub fn open(&mut self, tab: T) -> Result<TabId, Full<T>> {
        if self.tabs.len() >= MAX_TABS { return Err(Full(tab)); }
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push((id, tab));
        self.activate(id);
        Ok(id)
    }

    pub fn switch(&mut self, id: TabId) -> Result<(), Missing> {
        if self.get(id).is_none() { return Err(Missing); }
        self.activate(id);
        Ok(())
    }

    fn activate(&mut self, id: TabId) {
        if self.active != Some(id) { self.previous = self.active; }
        self.active = Some(id);
    }

    /// Fechar a ativa volta para a que estava antes dela (como no Chrome); sem ela, a seguinte na lista, senão a primeira.
    pub fn close(&mut self, id: TabId) -> Result<Closed<T>, Missing> {
        let index = self.tabs.iter().position(|(i, _)| *i == id).ok_or(Missing)?;
        let (_, tab) = self.tabs.remove(index);
        if self.active == Some(id) {
            self.active = self.previous.filter(|p| self.get(*p).is_some())
                .or_else(|| self.tabs.get(index).or(self.tabs.first()).map(|(i, _)| *i));
            self.previous = None;
        }
        Ok(Closed { tab, next_active: self.active })
    }

    pub fn active(&self) -> Option<TabId> { self.active }

    pub fn get(&self, id: TabId) -> Option<&T> { self.tabs.iter().find(|(i, _)| *i == id).map(|(_, t)| t) }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut T> { self.tabs.iter_mut().find(|(i, _)| *i == id).map(|(_, t)| t) }

    /// Na ordem de criação.
    pub fn list(&self) -> impl Iterator<Item = (TabId, &T)> { self.tabs.iter().map(|(i, t)| (*i, t)) }
}

#[cfg(test)]
mod tests {
    use super::{Closed, Full, MAX_TABS, Missing, TabSet};

    fn opened(n: usize) -> TabSet<&'static str> {
        let mut set = TabSet::default();
        for _ in 0..n { set.open("aba").unwrap(); }
        set
    }

    #[test]
    fn ids_start_at_one_and_never_repeat() {
        let mut set = TabSet::default();
        assert_eq!([set.open("a"), set.open("b"), set.open("c")], [Ok(1), Ok(2), Ok(3)]);
        set.close(2).unwrap();
        assert_eq!(set.open("d"), Ok(4));
        assert_eq!(set.list().map(|(id, tab)| (id, *tab)).collect::<Vec<_>>(), [(1, "a"), (3, "c"), (4, "d")]);
        assert_eq!(set.get(4), Some(&"d"));
    }

    #[test]
    fn the_ninth_tab_is_refused() {
        let mut set = opened(MAX_TABS);
        assert_eq!(MAX_TABS, 8);
        assert_eq!(set.open("nona"), Err(Full("nona")));
        assert_eq!(set.list().count(), 8);
        assert_eq!(set.active(), Some(8));
    }

    #[test]
    fn a_new_tab_becomes_active() {
        let set = opened(3);
        assert_eq!(set.active(), Some(3));
    }

    #[test]
    fn closing_the_active_returns_to_the_one_active_before_it() {
        let mut set = opened(3);
        set.switch(1).unwrap();
        assert_eq!(set.active(), Some(1));
        assert_eq!(set.close(1).map(|c| c.next_active), Ok(Some(3)));
        assert_eq!(set.active(), Some(3));
    }

    #[test]
    fn a_closed_previous_falls_to_the_next_in_the_list() {
        let mut set = opened(3);
        set.switch(1).unwrap();
        set.close(3).unwrap();
        // A anterior de 1 era a 3, que fechou: a próxima depois da 1 é a 2.
        assert_eq!(set.close(1).map(|c| c.next_active), Ok(Some(2)));
        assert_eq!(set.active(), Some(2));
    }

    #[test]
    fn without_a_next_in_the_list_the_first_becomes_active() {
        let mut set = opened(3);
        set.close(2).unwrap();
        // Ativa 3, anterior 2 (fechada) e nada depois da 3 na lista.
        assert_eq!(set.close(3).map(|c| c.next_active), Ok(Some(1)));
    }

    #[test]
    fn closing_another_tab_keeps_the_active() {
        let mut set = opened(3);
        assert_eq!(set.close(1), Ok(Closed { tab: "aba", next_active: Some(3) }));
        assert_eq!(set.active(), Some(3));
    }

    #[test]
    fn closing_the_last_tab_leaves_none_active() {
        let mut set = opened(1);
        assert_eq!(set.close(1), Ok(Closed { tab: "aba", next_active: None }));
        assert_eq!(set.active(), None);
        assert_eq!(set.list().count(), 0);
    }

    #[test]
    fn an_unknown_id_is_an_error() {
        let mut set = opened(2);
        assert_eq!(set.switch(9), Err(Missing));
        assert_eq!(set.close(9), Err(Missing));
        assert_eq!(set.active(), Some(2));
    }
}
