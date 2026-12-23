//! A escolha de esconder as sessões filhas, a mesma em todas as máquinas e aparelhos do dono, guardada em
//! `~/.hangar/hide-children.json`. Vence a mudança mais recente. O campo `enabled` é contrato: o plugin pmedico o lê
//! daqui para dar nome à sessão coordenadora.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Carimbo da escolha que um aparelho já tinha antes de ela ser compartilhada: perde para qualquer uma feita depois.
const BASELINE: i64 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub enabled: bool,
    pub stamp: i64,
    /// A máquina que gravou a escolha: desempata duas do mesmo milissegundo.
    pub origin: String,
}

impl Choice {
    fn version(&self) -> (i64, &str) {
        (self.stamp, &self.origin)
    }
}

pub fn path(home: &Path) -> PathBuf {
    home.join(".hangar").join("hide-children.json")
}

/// `None` enquanto ninguém escolheu. Arquivo ilegível é erro: tratá-lo como ausente apagaria a escolha.
pub fn load(home: &Path) -> io::Result<Option<Choice>> {
    match hangar_core::fs::read_replaced(&path(home)) {
        Ok(raw) => serde_json::from_slice(&raw).map(Some).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// De onde vem a escolha gravada por `choose`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Feita agora. `known` é o maior carimbo que o aparelho já viu, talvez de uma máquina que ainda não chegou aqui.
    Made { known: i64 },
    /// A que o aparelho já tinha: só entra se não houver outra.
    Kept,
}

/// Escolha de um aparelho ligado a `machine`.
pub fn choose(home: &Path, machine: &str, enabled: bool, source: Source, now_ms: i64) -> io::Result<Choice> {
    update(home, |current| {
        let stamp = match (source, current) {
            (Source::Kept, Some(_)) => return None,
            (Source::Kept, None) => BASELINE,
            (Source::Made { known }, current) => {
                now_ms.max(known.max(current.map_or(0, |choice| choice.stamp)).saturating_add(1))
            }
        };
        Some(Choice { enabled, stamp, origin: machine.to_owned() })
    })
}

/// Escolha que veio de outra máquina; a que não é mais nova que a daqui fica de fora. Devolve a que vale.
pub fn receive(home: &Path, choice: Choice) -> io::Result<Choice> {
    update(home, |current| match current {
        Some(current) if choice.version() <= current.version() => None,
        _ => Some(choice),
    })
}

/// Lê, decide e grava sob a mesma trava; `None` em `next` deixa o arquivo como está.
fn update(home: &Path, next: impl FnOnce(Option<&Choice>) -> Option<Choice>) -> io::Result<Choice> {
    let file = path(home);
    std::fs::create_dir_all(file.parent().ok_or_else(|| io::Error::other("sem pasta"))?)?;
    let _lock = hangar_core::fs::lock_file(&file.with_extension("lock"))?;
    let current = load(home)?;
    let Some(choice) = next(current.as_ref()) else {
        return current.ok_or_else(|| io::Error::other("sem escolha gravada"));
    };
    hangar_core::fs::atomic_write(&file, &serde_json::to_vec(&choice)?)?;
    Ok(choice)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Source = Source::Made { known: 0 };

    fn from(origin: &str, enabled: bool, stamp: i64) -> Choice {
        Choice { enabled, stamp, origin: origin.into() }
    }

    #[test]
    fn the_newest_choice_wins_whatever_the_order_of_arrival() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(load(home.path()).unwrap(), None);
        assert_eq!(receive(home.path(), from("desktop", true, 200)).unwrap(), from("desktop", true, 200));
        assert_eq!(receive(home.path(), from("vps", false, 150)).unwrap(), from("desktop", true, 200), "a velha não volta");
        assert_eq!(receive(home.path(), from("vps", false, 300)).unwrap(), from("vps", false, 300));
        assert_eq!(load(home.path()).unwrap(), Some(from("vps", false, 300)));
    }

    #[test]
    fn a_choice_made_here_beats_every_one_seen_even_with_the_clock_behind() {
        let home = tempfile::tempdir().unwrap();
        receive(home.path(), from("desktop", true, 500)).unwrap();
        assert_eq!(choose(home.path(), "notebook", false, NOW, 100).unwrap(), from("notebook", false, 501));
        let ahead = Source::Made { known: 900 };
        assert_eq!(choose(home.path(), "notebook", true, ahead, 100).unwrap(), from("notebook", true, 901), "o aparelho viu a 900 noutra máquina");
    }

    #[test]
    fn what_a_device_already_had_only_fills_an_empty_place() {
        let home = tempfile::tempdir().unwrap();
        assert!(choose(home.path(), "notebook", true, Source::Kept, 900).unwrap().enabled);
        assert_eq!(receive(home.path(), from("desktop", false, 800)).unwrap(), from("desktop", false, 800), "a feita de propósito vence");
        assert_eq!(choose(home.path(), "notebook", true, Source::Kept, 900).unwrap(), from("desktop", false, 800));
    }

    #[test]
    fn an_unreadable_file_is_an_error_and_stays_as_it_was() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(path(home.path()).parent().unwrap()).unwrap();
        std::fs::write(path(home.path()), b"{\"enabled\":").unwrap();
        assert!(load(home.path()).is_err());
        assert!(choose(home.path(), "notebook", true, NOW, 1).is_err());
        assert_eq!(std::fs::read(path(home.path())).unwrap(), b"{\"enabled\":");
    }
}
