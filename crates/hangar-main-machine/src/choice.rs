use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A mesma em todas as máquinas do dono; vence a mais recente.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub main: String,
    /// As que ficam separadas: não recebem nem mandam nada.
    #[serde(default)]
    pub apart: BTreeSet<String>,
    pub stamp: i64,
    /// A máquina que gravou a escolha: desempata duas do mesmo milissegundo.
    pub origin: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Main,
    Follower,
    Apart,
}

impl Choice {
    fn version(&self) -> (i64, &str) {
        (self.stamp, &self.origin)
    }

    pub fn role(&self, machine: &str) -> Role {
        if self.main == machine {
            Role::Main
        } else if self.apart.contains(machine) {
            Role::Apart
        } else {
            Role::Follower
        }
    }
}

pub fn choice_path(home: &Path) -> PathBuf {
    home.join(".hangar").join("main-machine").join("choice.json")
}

/// `None` enquanto ninguém escolheu. Arquivo ilegível é erro: tratá-lo como ausente faria perguntar de novo.
pub fn load_choice(home: &Path) -> io::Result<Option<Choice>> {
    match hangar_core::fs::read_replaced(&choice_path(home)) {
        Ok(raw) => serde_json::from_slice(&raw).map(Some).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Escolha feita agora num aparelho ligado a `machine`. `known` é o maior carimbo que ele já viu, talvez de uma
/// máquina cuja escolha ainda não chegou aqui.
pub fn choose(
    home: &Path,
    machine: &str,
    main: &str,
    mut apart: BTreeSet<String>,
    known: i64,
    now_ms: i64,
) -> io::Result<Choice> {
    apart.remove(main);
    update(home, |current| {
        let stamp = next_stamp(current, known, now_ms);
        Some(Choice { main: main.to_owned(), apart, stamp, origin: machine.to_owned() })
    })
    .and_then(|choice| choice.ok_or_else(|| io::Error::other("escolha não gravada")))
}

/// Escolha que veio de outra máquina; a que não é mais nova que a daqui fica de fora. Devolve a que vale.
pub fn receive_choice(home: &Path, choice: Choice) -> io::Result<Choice> {
    update(home, |current| match current {
        Some(current) if choice.version() <= current.version() => None,
        _ => Some(choice),
    })
    .and_then(|choice| choice.ok_or_else(|| io::Error::other("sem escolha gravada")))
}

/// O identificador desta máquina mudou de `old` para `new`. `None` sem escolha gravada.
pub fn rename(home: &Path, old: &str, new: &str, now_ms: i64) -> io::Result<Option<Choice>> {
    update(home, |current| {
        let mut choice = current?.clone();
        let was_apart = choice.apart.remove(old);
        if choice.main != old && !was_apart {
            return None;
        }
        if choice.main == old {
            choice.main = new.to_owned();
        }
        if was_apart {
            choice.apart.insert(new.to_owned());
        }
        choice.stamp = next_stamp(current, 0, now_ms);
        choice.origin = new.to_owned();
        Some(choice)
    })
}

/// Acima de todo carimbo já visto, para um relógio atrasado não perder a escolha recém-feita.
fn next_stamp(current: Option<&Choice>, known: i64, now_ms: i64) -> i64 {
    now_ms.max(known.max(current.map_or(0, |choice| choice.stamp)).saturating_add(1))
}

/// Lê, decide e grava sob a mesma trava; `None` em `next` deixa o arquivo como está.
fn update(home: &Path, next: impl FnOnce(Option<&Choice>) -> Option<Choice>) -> io::Result<Option<Choice>> {
    let file = choice_path(home);
    let _lock = hangar_core::fs::lock_file_with_parent(&file.with_extension("lock"))?;
    let current = load_choice(home)?;
    let Some(choice) = next(current.as_ref()) else {
        return Ok(current);
    };
    hangar_core::fs::atomic_write(&file, &serde_json::to_vec(&choice)?)?;
    Ok(Some(choice))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(origin: &str, main: &str, stamp: i64) -> Choice {
        Choice { main: main.into(), apart: BTreeSet::new(), stamp, origin: origin.into() }
    }

    fn apart(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_newest_choice_wins_whatever_the_order_of_arrival() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(load_choice(home.path()).unwrap(), None);
        receive_choice(home.path(), from("desktop", "desktop", 200)).unwrap();
        assert_eq!(receive_choice(home.path(), from("vps", "vps", 150)).unwrap(), from("desktop", "desktop", 200));
        assert_eq!(receive_choice(home.path(), from("vps", "vps", 200)).unwrap(), from("vps", "vps", 200), "empate pela origem");
        assert_eq!(load_choice(home.path()).unwrap(), Some(from("vps", "vps", 200)));
    }

    #[test]
    fn a_choice_made_here_beats_every_one_seen_even_with_the_clock_behind() {
        let home = tempfile::tempdir().unwrap();
        receive_choice(home.path(), from("desktop", "desktop", 500)).unwrap();
        let chosen = choose(home.path(), "notebook", "notebook", apart(&["vps", "notebook"]), 900, 100).unwrap();
        assert_eq!(chosen.stamp, 901);
        assert_eq!(chosen.role("notebook"), Role::Main, "a principal nunca fica separada");
        assert_eq!(chosen.role("vps"), Role::Apart);
        assert_eq!(chosen.role("desktop"), Role::Follower);
    }

    #[test]
    fn a_renamed_machine_keeps_its_role() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(rename(home.path(), "notebook", "novo", 1).unwrap(), None);
        choose(home.path(), "notebook", "notebook", apart(&["vps"]), 0, 100).unwrap();
        let main = rename(home.path(), "notebook", "novo", 50).unwrap().unwrap();
        assert_eq!((main.role("novo"), main.stamp), (Role::Main, 101));
        let separate = rename(home.path(), "vps", "servidor", 50).unwrap().unwrap();
        assert_eq!((separate.role("servidor"), separate.role("novo")), (Role::Apart, Role::Main));
        assert_eq!(rename(home.path(), "desktop", "outro", 999).unwrap(), Some(separate), "quem só segue não muda a escolha");
    }

    #[test]
    fn an_unreadable_file_is_an_error_and_stays_as_it_was() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(choice_path(home.path()).parent().unwrap()).unwrap();
        std::fs::write(choice_path(home.path()), b"{\"main\":").unwrap();
        assert!(load_choice(home.path()).is_err());
        assert!(choose(home.path(), "notebook", "notebook", BTreeSet::new(), 0, 1).is_err());
        assert_eq!(std::fs::read(choice_path(home.path())).unwrap(), b"{\"main\":");
    }
}
