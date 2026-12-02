//! Memória do `--list` das máquinas do `peers.json` que não responderam: quem caiu fica de fora
//! das próximas varreduras por uma espera crescente, para uma máquina desligada não segurar todo
//! `--list` no prazo de conexão. Só o `--list` lê e grava; recado, `--new` e `--close` tentam sempre.
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{Datelike, TimeZone, Timelike};
use serde_json::{Map, Value, json};

use crate::http::{Failure, Fetched};

/// Espera depois da n-ésima falha seguida, em segundos; o último degrau se repete. É a mesma
/// escada dos apps para servidor fora do ar.
const LADDER: [u64; 9] = [2, 5, 30, 60, 120, 240, 300, 600, 1800];

/// Queda com menos de um dia não espera mais que 30 s, como nos apps: a máquina estava de pé há
/// pouco, e a falha pode ser o aparelho suspenso ou a rede daqui.
const RECENT: u64 = 24 * 3600;
const RECENT_CEILING: u64 = 30;

/// Uma máquina que não respondeu: a base em que caiu, quantas vezes seguidas, desde quando e
/// quando volta a ser tentada (segundos da época Unix).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Down {
    pub base: String,
    pub failures: u32,
    pub since: u64,
    pub retry_at: u64,
}

/// As máquinas lembradas, pelo id do `peers.json`.
pub(crate) type Memory = BTreeMap<String, Down>;

/// O que esta varredura mudou: `Some` grava a queda, `None` esquece a máquina.
pub(crate) type Changes = BTreeMap<String, Option<Down>>;

/// O desfecho de um pedido, para a memória.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// A conexão nem abriu: a máquina está fora. Resposta lenta ou cortada não conta: a máquina
    /// pode estar de pé e só carregada.
    Down,
    /// Respondeu, com qualquer status: a máquina está de pé.
    Up,
    /// O pedido nem saiu: não diz nada da máquina.
    Other,
}

pub(crate) fn path(home: &Path) -> PathBuf {
    home.join(".hangar").join("peer-reach.json")
}

pub(crate) fn delay(failures: u32) -> u64 {
    let step = usize::try_from(failures.max(1) - 1).unwrap_or(usize::MAX).min(LADDER.len() - 1);
    LADDER[step]
}

pub(crate) fn outcome(fetched: &Fetched) -> Outcome {
    match fetched {
        Err(Failure::NoAnswer) => Outcome::Down,
        Ok(_) | Err(Failure::TooLarge(_)) => Outcome::Up,
        Err(Failure::Cut | Failure::Invalid(_)) => Outcome::Other,
    }
}

/// A memória do disco; ausente ou ilegível é memória vazia, e entrada torta fica de fora.
pub(crate) fn load(path: &Path) -> Memory {
    // Leitura simples: no Windows o `read_replaced` espera pelo arquivo ausente, que é o caso comum, e perder a memória no instante de uma troca só faz tentar a máquina.
    let Ok(bytes) = std::fs::read(path) else { return Memory::new() };
    let Ok(Value::Object(entries)) = serde_json::from_slice::<Value>(&bytes) else { return Memory::new() };
    entries.iter().filter_map(|(id, entry)| Some((id.clone(), decode(entry)?))).collect()
}

fn decode(entry: &Value) -> Option<Down> {
    Some(Down {
        base: entry.get("base")?.as_str()?.to_owned(),
        failures: u32::try_from(entry.get("failures")?.as_u64()?).ok().filter(|failures| *failures > 0)?,
        since: entry.get("since")?.as_u64()?,
        retry_at: entry.get("retry_at")?.as_u64()?,
    })
}

/// A queda que faz pular a máquina agora. Endereço novo no `peers.json` tenta já; espera maior
/// que o teto da escada (relógio que voltou) também, para não esconder a máquina por horas.
pub(crate) fn waiting<'m>(memory: &'m Memory, id: &str, base: &str, now: u64) -> Option<&'m Down> {
    let ceiling = LADDER[LADDER.len() - 1];
    memory.get(id).filter(|down| down.base == base && now < down.retry_at && down.retry_at <= now.saturating_add(ceiling))
}

/// A queda depois de mais uma falha: na mesma base sobe um degrau e mantém o início da queda.
pub(crate) fn fail(previous: Option<&Down>, base: &str, now: u64) -> Down {
    let (failures, since) = match previous.filter(|down| down.base == base) {
        Some(down) => (down.failures.saturating_add(1), down.since),
        None => (1, now),
    };
    let mut wait = delay(failures);
    if now.saturating_sub(since) < RECENT {
        wait = wait.min(RECENT_CEILING);
    }
    Down { base: base.to_owned(), failures, since, retry_at: now.saturating_add(wait) }
}

/// Anota o desfecho de um pedido feito nesta varredura.
pub(crate) fn observe(memory: &Memory, changes: &mut Changes, id: &str, base: &str, outcome: Outcome, now: u64) {
    match outcome {
        Outcome::Down => {
            changes.insert(id.to_owned(), Some(fail(memory.get(id), base, now)));
        }
        Outcome::Up => {
            changes.insert(id.to_owned(), None);
        }
        Outcome::Other => {}
    }
}

pub(crate) fn apply(memory: &mut Memory, changes: &Changes) {
    for (id, change) in changes {
        match change {
            Some(down) => memory.insert(id.clone(), down.clone()),
            None => memory.remove(id),
        };
    }
}

/// Grava só as máquinas desta varredura sobre o que está no disco agora: outro `hangar-send` pode
/// ter gravado as dele no meio. Nada mudou, nada é escrito.
pub(crate) fn save(path: &Path, changes: &Changes) -> io::Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let fresh = load(path);
    let mut merged = fresh.clone();
    apply(&mut merged, changes);
    if merged == fresh {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let entries: Map<String, Value> = merged.iter().map(|(id, down)| {
        (id.clone(), json!({"base": down.base, "failures": down.failures, "since": down.since, "retry_at": down.retry_at}))
    }).collect();
    let bytes = serde_json::to_vec_pretty(&Value::Object(entries)).map_err(io::Error::other)?;
    hangar_core::fs::atomic_write(path, &bytes)
}

/// O aviso da máquina pulada, no lugar do "fora do ar" de quem foi tentado.
pub(crate) fn notice<Tz: TimeZone>(id: &str, down: &Down, now: u64, zone: &Tz) -> String {
    format!(
        "⚠ servidor '{id}' fora do ar desde {} (próxima tentativa às {}; --list-all tenta agora)",
        moment(down.since, now, zone),
        moment(down.retry_at, now, zone)
    )
}

/// Hora local, com o dia na frente quando não é hoje.
fn moment<Tz: TimeZone>(epoch: u64, now: u64, zone: &Tz) -> String {
    let local = |epoch: u64| zone.timestamp_opt(i64::try_from(epoch).unwrap_or(i64::MAX), 0).single();
    match (local(epoch), local(now)) {
        (Some(at), Some(today)) if at.date_naive() == today.date_naive() => format!("{:02}:{:02}", at.hour(), at.minute()),
        (Some(at), _) => format!("{:02}/{:02} {:02}:{:02}", at.day(), at.month(), at.hour(), at.minute()),
        (None, _) => "??:??".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "http://10.0.0.2:8765";

    fn down(failures: u32, since: u64, retry_at: u64) -> Down {
        Down { base: BASE.to_owned(), failures, since, retry_at }
    }

    #[test]
    fn the_first_failure_waits_two_seconds() {
        assert_eq!(fail(None, BASE, 1_000), down(1, 1_000, 1_002));
    }

    #[test]
    fn a_fall_younger_than_a_day_waits_at_most_thirty_seconds() {
        let mut previous: Option<Down> = None;
        let mut waits = Vec::new();
        for now in 1_000..1_006 {
            let next = fail(previous.as_ref(), BASE, now);
            waits.push(next.retry_at - now);
            assert_eq!(next.since, 1_000, "o início da queda não anda");
            previous = Some(next);
        }
        assert_eq!(waits, [2, 5, 30, 30, 30, 30]);
        assert_eq!(previous.map(|down| down.failures), Some(6));
    }

    #[test]
    fn a_fall_older_than_a_day_climbs_one_step_up_to_thirty_minutes() {
        let day_later = 1_000 + 86_400;
        let waits: Vec<u64> = (1..=11).map(|failures| {
            let previous = down(failures - 1, 1_000, 0);
            let next = fail((failures > 1).then_some(&previous), BASE, day_later);
            next.retry_at - day_later
        }).collect();
        assert_eq!(waits[1..], [5, 30, 60, 120, 240, 300, 600, 1800, 1800, 1800]);
        let one_second_short = fail(Some(&down(8, 1_000, 0)), BASE, day_later - 1);
        assert_eq!(one_second_short.retry_at - (day_later - 1), 30, "ainda dentro do dia");
    }

    #[test]
    fn a_failure_on_a_new_address_starts_over() {
        let old = Down { base: "http://10.0.0.9:8765".to_owned(), ..down(4, 500, 900) };
        assert_eq!(fail(Some(&old), BASE, 1_000), down(1, 1_000, 1_002));
    }

    #[test]
    fn the_peer_is_skipped_only_inside_its_wait_and_on_the_same_address() {
        let memory = Memory::from([("a".to_owned(), down(2, 1_000, 1_005))]);
        assert!(waiting(&memory, "a", BASE, 1_004).is_some());
        assert!(waiting(&memory, "a", BASE, 1_005).is_none(), "a espera acabou");
        assert!(waiting(&memory, "a", "http://10.0.0.9:8765", 1_004).is_none(), "endereço novo tenta já");
        assert!(waiting(&memory, "b", BASE, 1_004).is_none());
    }

    #[test]
    fn a_wait_beyond_the_ceiling_does_not_hide_the_peer() {
        let memory = Memory::from([("a".to_owned(), down(9, 1_000, 1_000 + 1_801))]);
        assert!(waiting(&memory, "a", BASE, 1_000).is_none());
    }

    #[test]
    fn only_a_missing_answer_counts_as_down() {
        assert_eq!(outcome(&Err(Failure::NoAnswer)), Outcome::Down);
        assert_eq!(outcome(&Err(Failure::Cut)), Outcome::Other);
        assert_eq!(outcome(&Err(Failure::Invalid("x".into()))), Outcome::Other);
        assert_eq!(outcome(&Err(Failure::TooLarge("x".into()))), Outcome::Up);
        assert_eq!(outcome(&Ok((500, Vec::new()))), Outcome::Up);
        assert_eq!(outcome(&Ok((401, Vec::new()))), Outcome::Up);
        assert_eq!(outcome(&Ok((204, Vec::new()))), Outcome::Up);
    }

    #[test]
    fn an_answer_forgets_and_another_reply_keeps() {
        let memory = Memory::from([("a".to_owned(), down(2, 1_000, 1_005))]);
        let mut changes = Changes::new();
        observe(&memory, &mut changes, "a", BASE, Outcome::Other, 1_010);
        assert!(changes.is_empty());
        observe(&memory, &mut changes, "a", BASE, Outcome::Up, 1_010);
        assert_eq!(changes, Changes::from([("a".to_owned(), None)]));
        observe(&memory, &mut changes, "a", BASE, Outcome::Down, 1_010);
        assert_eq!(changes, Changes::from([("a".to_owned(), Some(down(3, 1_000, 1_040)))]));
    }

    #[test]
    fn an_unreadable_file_is_no_memory() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("peer-reach.json");
        assert!(load(&file).is_empty(), "ausente");
        std::fs::write(&file, "{ isto não é json").unwrap();
        assert!(load(&file).is_empty(), "ilegível");
        std::fs::write(&file, r#"{"a": {"base": "x", "failures": "um"}, "b": {"base": "http://10.0.0.2:8765", "failures": 2, "since": 1000, "retry_at": 1005}}"#).unwrap();
        assert_eq!(load(&file), Memory::from([("b".to_owned(), down(2, 1_000, 1_005))]), "entrada torta fica de fora");
    }

    #[test]
    fn saving_keeps_the_peers_another_scan_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".hangar").join("peer-reach.json");
        save(&file, &Changes::from([("b".to_owned(), Some(down(1, 900, 902)))])).unwrap();
        save(&file, &Changes::from([("a".to_owned(), Some(down(1, 1_000, 1_002)))])).unwrap();
        assert_eq!(load(&file), Memory::from([
            ("a".to_owned(), down(1, 1_000, 1_002)),
            ("b".to_owned(), down(1, 900, 902)),
        ]));
        save(&file, &Changes::from([("b".to_owned(), None)])).unwrap();
        assert_eq!(load(&file), Memory::from([("a".to_owned(), down(1, 1_000, 1_002))]));
    }

    #[test]
    fn nothing_to_change_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("peer-reach.json");
        save(&file, &Changes::from([("a".to_owned(), None)])).unwrap();
        assert!(!file.exists());
        std::fs::write(&file, "ilegível").unwrap();
        save(&file, &Changes::from([("a".to_owned(), None)])).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "ilegível", "o ilegível só sai numa gravação de verdade");
    }

    #[test]
    fn the_notice_says_since_when_and_the_next_try_in_local_time() {
        let zone = chrono::FixedOffset::west_opt(3 * 3600).unwrap();
        let line = notice("morta", &down(3, 1_700_000_000, 1_700_000_600), 1_700_000_300, &zone);
        assert_eq!(line, "⚠ servidor 'morta' fora do ar desde 19:13 (próxima tentativa às 19:23; --list-all tenta agora)");
    }

    #[test]
    fn a_moment_on_another_day_carries_the_date() {
        let zone = chrono::FixedOffset::west_opt(3 * 3600).unwrap();
        let line = notice("morta", &down(9, 1_700_000_000 - 2 * 86_400, 1_700_001_800), 1_700_000_300, &zone);
        assert_eq!(line, "⚠ servidor 'morta' fora do ar desde 12/11 19:13 (próxima tentativa às 19:43; --list-all tenta agora)");
    }
}
