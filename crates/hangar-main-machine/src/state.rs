use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::journal::Failed;

/// `item/chave`; só `item` fala do item inteiro.
pub type Entry = String;
/// Os hashes daqui e da principal; `None` é o lado que não tem a entrada.
pub type Pair = (Option<String>, Option<String>);

/// Quantos lotes desfeitos a principal ainda anuncia a quem estava desligado.
const UNDONE: usize = 50;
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
    /// A confirmação de que ela saiu: desfazer o lote a tira.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
    /// Ao apagar por um lote, as versões que a pessoa viu: a máquina que tem outra fica com a dela.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub seen: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub at: i64,
    pub backup: String,
    #[serde(default)]
    pub reason: Reason,
    /// Com `Delete`: voltou depois de apagado, e saiu de novo. À parte de `reason`, que uma versão anterior não saberia ler.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub returned: bool,
    /// O script ou a pasta que o traz de volta, quando deu para saber.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// O que saiu mesmo desta máquina porque a pessoa mandou apagar: se voltar igual, sai de novo sem pergunta.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Erased {
    pub hash: String,
    pub backup: String,
    /// Quando a pessoa foi avisada de que voltou.
    pub told: i64,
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

/// O que o estado guardava de uma entrada antes de um lote mexer nela.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settlement {
    /// A principal com que era o acerto; com outra, ele não volta.
    store: String,
    base: Option<Agreed>,
    held: bool,
    first: bool,
    rewound: bool,
    ignored: Option<Pair>,
    conflict: Option<Conflict>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub main: String,
    pub main_store: String,
    /// A última marca da trilha da principal que esta máquina viu.
    pub main_mark: String,
    /// O mesmo que `main_mark`, da trilha do que só a principal manda.
    pub led_mark: String,
    /// Só mudam com a escolha da pessoa, até ficarem iguais: a principal voltou no tempo (backup antigo), um lote foi desfeito, já
    /// faltavam aqui na primeira vez ou a troca sozinha falhou.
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
    /// Liberações de lote que já existiam no primeiro contato com esta principal: só levam o que falta aqui.
    pub offered: BTreeMap<Entry, u64>,
    /// Lotes sendo desfeitos nesta máquina: um reinício no meio continua.
    pub undoing: BTreeSet<String>,
    /// Lotes já desfeitos, do mais velho ao mais novo. Na principal, são os que ela anuncia.
    pub undone: Vec<String>,
    /// Quantas vezes a pessoa pediu de novo um lote já desfeito. Fora da principal, até que pedido esta máquina atendeu.
    pub asked: BTreeMap<String, u64>,
    /// Liberações recusadas por um script diferente, com o hash que a entrada tinha aqui: voltam a valer quando um script chega.
    pub blocked: BTreeMap<Entry, Option<String>>,
    pub conflicts: BTreeMap<Entry, Conflict>,
    pub erased: BTreeMap<Entry, Erased>,
    /// Por que a versão da principal não entrou aqui, até entrar: um reinício não apaga o motivo.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub failed: BTreeMap<Entry, Failed>,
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
    /// Uma marca por mudança em skill, hook, plugin e o resto de `FROM_MAIN`. À parte: um log dentro da pasta de uma skill
    /// não pode gastar os passos dos ajustes.
    pub led_trail: Vec<String>,
    pub led_counted: String,
    pub released: BTreeMap<Entry, Release>,
    /// O que só uma máquina deve aplicar, por máquina. À parte: não pode tomar o lugar da liberação que outra, desligada, ainda espera.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sent: BTreeMap<String, BTreeMap<Entry, Release>>,
}

impl State {
    pub fn agree(&mut self, entry: &str, here: String, main: String) {
        self.forget(entry);
        // Quis de novo: o apagado de antes não manda mais.
        self.erased.remove(entry);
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
        self.failed.remove(entry);
    }

    pub fn settlement(&self, entry: &str) -> Settlement {
        Settlement {
            store: self.main_store.clone(),
            base: self.base.get(entry).cloned(),
            held: self.held.contains(entry),
            first: self.first.contains(entry),
            rewound: self.rewound.contains(entry),
            ignored: self.ignored.get(entry).cloned(),
            conflict: self.conflicts.get(entry).cloned(),
        }
    }

    /// A entrada voltou a ser o que era antes do lote: o acerto dela também.
    pub fn restore(&mut self, entry: &str, before: &Settlement) {
        self.blocked.remove(entry);
        self.erased.remove(entry);
        // O aviso é do que o lote trocou; o que a pessoa já dispensou não volta.
        match &before.conflict {
            None => drop(self.conflicts.remove(entry)),
            Some(old) => {
                if let Some(shown) = self.conflicts.get_mut(entry) {
                    *shown = old.clone();
                }
            }
        }
        if self.main_store != before.store {
            return;
        }
        self.forget(entry);
        let name = || entry.to_owned();
        self.base.extend(before.base.clone().map(|agreed| (name(), agreed)));
        self.ignored.extend(before.ignored.clone().map(|pair| (name(), pair)));
        // Sem isto, o que a principal tem e o lote trouxe viria sozinho de novo.
        if !crate::plan::is_automatic(entry) {
            self.rewound.insert(name());
        }
        for (was, marks) in [(before.held, &mut self.held), (before.first, &mut self.first), (before.rewound, &mut self.rewound)] {
            if was {
                marks.insert(name());
            }
        }
    }

    /// A entrada não pôde voltar: passa a esperar a pessoa, para a principal não trocar o que ficou aqui.
    pub fn doubt(&mut self, entry: &str) {
        self.blocked.remove(entry);
        self.rewound.insert(entry.to_owned());
        if crate::plan::is_automatic(entry) && !self.base.contains_key(entry) {
            self.held.insert(entry.to_owned());
        }
    }

    /// O lote está sendo desfeito ou já foi: nada dele se aplica mais.
    pub fn closed(&self, batch: &str) -> bool {
        self.undoing.contains(batch) || self.undone.iter().any(|undone| undone == batch)
    }

    /// Na mesma gravação: as liberações do lote saem e ele passa a constar como desfeito.
    pub fn finish_undo(&mut self, batch: &str) {
        for releases in self.sent.values_mut().chain([&mut self.released]) {
            releases.retain(|_, release| release.batch.as_deref() != Some(batch));
        }
        self.sent.retain(|_, releases| !releases.is_empty());
        self.undoing.remove(batch);
        if !self.undone.iter().any(|undone| undone == batch) {
            self.undone.push(batch.to_owned());
        }
        let old = self.undone.len().saturating_sub(UNDONE);
        self.undone.drain(..old);
        self.asked.retain(|batch, _| self.undone.contains(batch) || self.undoing.contains(batch));
        self.step();
    }

    /// O lote volta a ser desfeito, para tentar de novo o que não voltou.
    pub fn reopen(&mut self, batch: &str) {
        self.undone.retain(|undone| undone != batch);
        self.undoing.insert(batch.to_owned());
    }

    /// Na principal: a pessoa pediu de novo, e as outras máquinas também tentam o que não voltou nelas.
    pub fn ask_again(&mut self, batch: &str) {
        *self.asked.entry(batch.to_owned()).or_default() += 1;
        self.step();
    }

    /// Os lotes são de uma principal: com outra, nenhum continua.
    pub fn end_batches(&mut self) {
        self.offered.clear();
        self.undoing.clear();
        self.undone.clear();
        self.asked.clear();
    }

    /// Esquece o acerto com a principal: se um dia voltar a segui-la, é uma primeira vez.
    pub fn leave_main(&mut self) {
        self.main.clear();
        self.main_store.clear();
        self.main_mark.clear();
        self.led_mark.clear();
        self.first_done.clear();
        self.base.clear();
        self.held.clear();
        self.rewound.clear();
        self.applied.clear();
        self.first.clear();
        self.blocked.clear();
        self.erased.clear();
        self.failed.clear();
        self.end_batches();
        self.synced_at = 0;
    }

    pub(crate) fn step(&mut self) {
        self.counter += 1;
        mark(&mut self.trail);
    }

    /// Esta máquina virou a principal. `fresh_id` só entra se ela nunca foi.
    pub fn become_main(&mut self, fresh_id: impl FnOnce() -> String) {
        if self.store_id.is_empty() {
            self.store_id = fresh_id();
        }
        // O acerto de quando ela seguia é velho: se voltar a seguir, compara como da primeira vez.
        self.main_store.clear();
        self.main_mark.clear();
        self.led_mark.clear();
        self.first_done.clear();
        self.end_batches();
        self.withdraw();
        self.step();
    }

    /// Nada do que ela liberou vale mais.
    pub fn withdraw(&mut self) {
        self.released.clear();
        self.sent.clear();
    }

    /// `view` resume o que esta máquina oferece agora: o `counter` só anda quando ele muda, também depois de reiniciar.
    pub fn count(&mut self, view: &str) {
        if self.counted != view {
            self.counted = view.to_owned();
            self.step();
        }
    }

    /// Como `count`, para o que só a principal manda.
    pub fn count_led(&mut self, view: &str) {
        if self.led_counted != view {
            self.led_counted = view.to_owned();
            mark(&mut self.led_trail);
        }
    }

    pub fn release(&mut self, entry: &str, hash: Option<String>, missing: bool) -> u64 {
        self.step();
        self.released.insert(entry.to_owned(), Release { hash, number: self.counter, missing, from: None, batch: None, seen: BTreeSet::new() });
        self.sent.retain(|_, releases| {
            releases.remove(entry);
            !releases.is_empty()
        });
        self.counter
    }

    /// Como `release`, só para `machine`: não é um passo da trilha, que as outras também leem.
    pub fn send(&mut self, machine: &str, entry: &str, hash: String, missing: bool, batch: Option<String>) -> u64 {
        self.counter += 1;
        let from = missing.then(|| hash.clone());
        let release = Release { hash: Some(hash), number: self.counter, missing, from, batch, seen: BTreeSet::new() };
        self.sent.entry(machine.to_owned()).or_default().insert(entry.to_owned(), release);
        self.counter
    }
}

fn mark(trail: &mut Vec<String>) {
    trail.push(hangar_core::ids::random_hex(4));
    let old = trail.len().saturating_sub(TRAIL);
    trail.drain(..old);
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
    fn what_goes_to_one_machine_does_not_take_the_place_of_what_all_wait_for() {
        const SKILL: &str = "claude_skills/skills/x";
        let mut state = State::default();
        let all = state.release(SKILL, None, false);
        let one = state.send("b", SKILL, "1".into(), true, Some("l1".into()));
        assert_eq!((state.released[SKILL].number, state.sent["b"][SKILL].number), (all, one));
        assert_eq!(state.sent["b"][SKILL].from.as_deref(), Some("1"));
        assert_eq!((one > all, state.trail.len()), (true, 1), "quem não recebe nada não vê passo novo");
        state.finish_undo("l1");
        assert!(state.sent.is_empty() && state.released.contains_key(SKILL));
        state.send("b", SKILL, "1".into(), false, None);
        state.release(SKILL, Some("2".into()), false);
        assert!(state.sent.is_empty(), "a decisão por todas vale mais que a de antes para uma");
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
    fn a_batch_gives_back_the_agreement_it_found() {
        const RULE: &str = "claude_instructions/AGENTS.md";
        let mut state = State { main_store: "a".into(), ..State::default() };
        state.held.insert(RULE.into());
        state.ignored.insert(RULE.into(), (Some("1".into()), None));
        let before = state.settlement(RULE);
        let start = state.clone();
        state.agree(RULE, "2".into(), "2".into());
        state.conflicts.insert(RULE.into(), Conflict { at: 1, reason: Reason::Release, ..Conflict::default() });
        state.restore(RULE, &before);
        assert_eq!(state, start);
        state.agree(RULE, "2".into(), "2".into());
        state.main_store = "b".into();
        state.restore(RULE, &before);
        assert!(state.base.contains_key(RULE), "o acerto com outra principal não é o de antes do lote");
    }

    #[test]
    fn an_undone_batch_loses_its_releases_and_moves_the_counter_in_one_step() {
        let mut state = State::default();
        for (entry, batch) in [("engines/x", Some("lote")), ("engines/y", Some("outro")), ("engines/z", None)] {
            state.release(entry, None, false);
            state.released.get_mut(entry).unwrap().batch = batch.map(str::to_owned);
        }
        state.undoing.insert("lote".into());
        assert!(state.closed("lote") && !state.closed("outro"));
        let counter = state.counter;
        state.finish_undo("lote");
        assert_eq!(state.released.keys().collect::<Vec<_>>(), ["engines/y", "engines/z"]);
        assert!(state.closed("lote") && state.undoing.is_empty() && state.counter == counter + 1);
        state.ask_again("lote");
        state.reopen("lote");
        assert!(state.closed("lote") && state.undone.is_empty(), "sendo desfeito de novo");
        state.finish_undo("outro");
        state.finish_undo("lote");
        assert_eq!((state.asked["lote"], state.undone.clone()), (1, vec!["outro".to_owned(), "lote".to_owned()]));
        for n in 0..UNDONE {
            state.finish_undo(&format!("l{n}"));
        }
        assert_eq!((state.undone.len(), state.closed("lote")), (UNDONE, false), "a lista não cresce para sempre");
        assert!(state.asked.is_empty());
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
