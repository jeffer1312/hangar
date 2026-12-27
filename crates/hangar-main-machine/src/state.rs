use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// `item/chave`; só `item` fala do item inteiro.
pub type Entry = String;
/// Os hashes daqui e da principal; `None` é o lado que não tem a entrada.
pub type Pair = (Option<String>, Option<String>);

/// Quantos passos da principal a trilha alcança. Quem ficou mais tempo que isso sem falar com ela confere as diferenças.
const TRAIL: usize = 1000;

/// Os dois lados quando ficaram acertados. São dois porque o destino pode gravar diferente do que recebeu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agreed {
    pub here: String,
    pub main: String,
}

/// Entrada que a pessoa mandou para todas; sem `hash`, mandou apagar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub hash: Option<String>,
    pub number: u64,
    /// Só para quem não tem a entrada: a máquina que tem outra versão fica com a dela.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
    /// Em `missing`, o hash de quem mandou: a principal pode gravar o mesmo conteúdo de outro jeito.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub at: i64,
    pub backup: String,
    #[serde(default)]
    pub reason: Reason,
}

/// Por que o valor daqui deu lugar a outro.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Mudou dos dois lados.
    #[default]
    Both,
    /// Já era diferente quando esta máquina passou a seguir a principal.
    First,
    /// A pessoa mandou de outra máquina.
    Release,
    /// A pessoa mandou apagar em todas.
    Delete,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub main: String,
    pub main_store: String,
    /// A última marca da trilha da principal que esta máquina viu.
    pub main_mark: String,
    /// A principal voltou no tempo (backup antigo) e estas ficaram diferentes: só mudam com a escolha da pessoa.
    pub rewound: BTreeSet<Entry>,
    /// Itens cuja primeira comparação com esta principal já terminou.
    pub first_done: BTreeSet<String>,
    pub base: BTreeMap<Entry, Agreed>,
    /// Só existiam aqui na primeira vez: esperam o toque.
    pub held: BTreeSet<Entry>,
    /// Diferiam na primeira vez e ainda não se acertaram: a troca pode ficar para outra rodada.
    pub first: BTreeSet<Entry>,
    pub ignored: BTreeMap<Entry, Pair>,
    pub applied: BTreeMap<Entry, u64>,
    /// Liberações recusadas por um script diferente, com o hash que a entrada tinha aqui: voltam a valer quando um script chega.
    pub blocked: BTreeMap<Entry, Option<String>>,
    pub conflicts: BTreeMap<Entry, Conflict>,
    /// A última vez, em milissegundos, em que tudo daqui estava acertado com a principal.
    pub synced_at: i64,
    /// Preferências que a pessoa devolveu ao padrão nesta máquina.
    pub resets: BTreeSet<Entry>,
    /// Daqui para baixo, só de quem é a principal.
    pub store_id: String,
    pub counter: u64,
    /// Uma marca aleatória por passo do `counter`. A volta de um backup repete os números, mas não as marcas.
    pub trail: Vec<String>,
    /// O resumo do que o `counter` de agora conta.
    pub counted: String,
    pub released: BTreeMap<Entry, Release>,
}

impl State {
    pub fn agree(&mut self, entry: &str, here: String, main: String) {
        self.forget(entry);
        self.base.insert(entry.to_owned(), Agreed { here, main });
    }

    /// Depois de gravar: sem a entrada num dos lados, não há acerto a guardar.
    pub fn settle(&mut self, entry: &str, hashes: Pair) {
        match hashes {
            (Some(here), Some(main)) => self.agree(entry, here, main),
            _ => self.forget(entry),
        }
    }

    pub fn forget(&mut self, entry: &str) {
        self.base.remove(entry);
        self.held.remove(entry);
        self.ignored.remove(entry);
        self.rewound.remove(entry);
        self.first.remove(entry);
    }

    /// Esquece o acerto com a principal: se um dia voltar a segui-la, é uma primeira vez.
    pub fn leave_main(&mut self) {
        self.main.clear();
        self.main_store.clear();
        self.main_mark.clear();
        self.first_done.clear();
        self.base.clear();
        self.held.clear();
        self.rewound.clear();
        self.applied.clear();
        self.first.clear();
        self.blocked.clear();
        self.synced_at = 0;
    }

    pub(crate) fn step(&mut self) {
        self.counter += 1;
        self.trail.push(hangar_core::ids::random_hex(4));
        let old = self.trail.len().saturating_sub(TRAIL);
        self.trail.drain(..old);
    }

    /// Esta máquina virou a principal. `fresh_id` só entra se ela nunca foi.
    pub fn become_main(&mut self, fresh_id: impl FnOnce() -> String) {
        if self.store_id.is_empty() {
            self.store_id = fresh_id();
        }
        self.released.clear();
        self.step();
    }

    /// `view` resume o que esta máquina oferece agora: o `counter` só anda quando ele muda, também depois de reiniciar.
    pub fn count(&mut self, view: &str) {
        if self.counted != view {
            self.counted = view.to_owned();
            self.step();
        }
    }

    pub fn release(&mut self, entry: &str, hash: Option<String>, missing: bool) -> u64 {
        self.step();
        self.released.insert(entry.to_owned(), Release { hash, number: self.counter, missing, from: None });
        self.counter
    }
}

pub fn state_path(home: &Path) -> PathBuf {
    home.join(".hangar").join("main-machine").join("state.json")
}

/// Ilegível é erro: um estado vazio no lugar dele faria tudo recomeçar como primeira vez.
pub fn load_state(home: &Path) -> io::Result<State> {
    match hangar_core::fs::read_replaced(&state_path(home)) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(State::default()),
        Err(error) => Err(error),
    }
}

/// Lê, muda e grava sob a mesma trava; sem mudança, o arquivo fica como está.
pub fn update_state<T>(home: &Path, change: impl FnOnce(&mut State) -> T) -> io::Result<T> {
    let file = state_path(home);
    let _lock = hangar_core::fs::lock_file_with_parent(&file.with_extension("lock"))?;
    let before = load_state(home)?;
    let mut state = before.clone();
    let result = change(&mut state);
    if state != before {
        hangar_core::fs::atomic_write(&file, &serde_json::to_vec(&state)?)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counter_moves_only_when_what_it_counts_changes() {
        let home = tempfile::tempdir().unwrap();
        let count = |view: &str| update_state(home.path(), |state| (state.count(view), state.counter).1).unwrap();
        assert_eq!(["um", "um", "dois", "dois", "um"].map(count), [1, 1, 2, 2, 3], "relido do disco a cada vez");
    }

    #[test]
    fn the_trail_keeps_only_the_last_steps_and_never_repeats_a_mark() {
        let mut state = State::default();
        for _ in 0..TRAIL + 5 {
            state.step();
        }
        let marks: BTreeSet<&String> = state.trail.iter().collect();
        assert_eq!((state.trail.len(), state.counter), (TRAIL, TRAIL as u64 + 5));
        // Quatro bytes por marca: uma repetição em mil é possível e inofensiva, muitas seriam uma fonte quebrada.
        assert!(marks.len() > TRAIL - 3);
        let last = state.trail.last().cloned();
        state.release("engines/x", None, false);
        assert_ne!(state.trail.last().cloned(), last, "a liberação também é um passo");
    }

    #[test]
    fn what_is_missing_on_one_side_is_forgotten_and_not_agreed() {
        let mut state = State::default();
        state.held.insert("engines/x".into());
        state.settle("engines/x", (Some("a".into()), Some("b".into())));
        assert_eq!(state.base["engines/x"], Agreed { here: "a".into(), main: "b".into() });
        assert!(state.held.is_empty());
        for hashes in [(None, Some("b".into())), (Some("a".into()), None), (None, None)] {
            state.agree("engines/x", "a".into(), "b".into());
            state.settle("engines/x", hashes);
            assert!(state.base.is_empty());
        }
    }

    #[test]
    fn an_unreadable_state_is_an_error_and_stays_as_it_was() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(load_state(home.path()).unwrap(), State::default());
        update_state(home.path(), |state| state.agree("engines/x", "a".into(), "a".into())).unwrap();
        assert!(load_state(home.path()).unwrap().base.contains_key("engines/x"));
        std::fs::write(state_path(home.path()), b"{").unwrap();
        assert!(update_state(home.path(), |state| state.counter = 1).is_err());
        assert_eq!(std::fs::read(state_path(home.path())).unwrap(), b"{");
    }
}
