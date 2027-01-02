//! Quem pode rodar agora na executora: cada comando reserva a memória que já o viram usar, e os grandes ainda precisam da
//! vez única de compilar da máquina. A decisão é uma por vez, e a reserva dura enquanto o supervisor viver.
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use hangar_core::file_locks::held;
use serde::{Deserialize, Serialize};

use crate::protocol::{Slot, valid_id};

const GIB: u64 = 1024 * 1024 * 1024;
/// Fica livre para o resto da máquina.
const SPARE: u64 = 2 * GIB;
/// O que conta quem nunca foi medido e o build daqui que está na vez.
const UNMEASURED: u64 = 12 * GIB;
/// Depois disto ninguém passa na frente de quem espera.
const PATIENCE_SECS: f64 = 60.0;
/// Quanto uma medida vale: o mesmo que dura uma cópia parada.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// O teto de um comando nunca fica abaixo disto: apertado demais, ele quase para.
const LEAST_CEILING: u64 = 4 * GIB;

/// O lugar de um comando na fila, no disco.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Ticket {
    /// A chegada, em segundos desde o boot.
    since: f64,
    /// `None`: nunca medido.
    need: Option<u64>,
    running: bool,
    /// O supervisor segura a vez da máquina por ele.
    turn: bool,
    /// O script da cópia pega a vez sozinho: segurá-la aqui o faria esperar por nós.
    by_script: bool,
    /// Onde ler o que o comando usa agora.
    cgroup: Option<String>,
    /// Quando passou, em segundos desde o boot.
    #[serde(default)]
    began: Option<f64>,
    /// Quanto o mesmo comando levou da última vez. `None`: não se sabe.
    #[serde(default)]
    takes: Option<f64>,
}

impl Ticket {
    fn as_running(&self) -> Running {
        Running { need: self.need, used: self.cgroup.as_deref().and_then(used_in).unwrap_or(0), turn: self.turn || self.by_script }
    }
}

/// `turn`: a trava da máquina é dele, ou pode ser.
struct Running { need: Option<u64>, used: u64, turn: bool }
struct Waiting { need: Option<u64>, waited: f64 }

fn cost(need: Option<u64>) -> u64 { need.unwrap_or(UNMEASURED) }

/// Sem medida, ou acima de um terço da memória: dois destes juntos não cabem.
fn large(need: Option<u64>, total: u64) -> bool { need.is_none_or(|need| need > total / 3) }

/// Um build daqui, fora desta fila, está na vez.
fn local_build(turn_free: bool, running: &[Running]) -> bool { !turn_free && !running.iter().any(|other| other.turn) }

/// O que os outros ainda podem pedir.
fn claimed(local: bool, running: &[Running]) -> u64 {
    running.iter().map(|other| cost(other.need).saturating_sub(other.used)).fold(if local { UNMEASURED } else { 0 }, u64::saturating_add)
}

/// `ahead`: quem chegou antes e ainda espera. Sem mais ninguém o comando passa sem conta, como antes de haver reserva:
/// uma máquina pequena nunca teria os 12 GB para medi-lo.
fn passes(total: u64, free: u64, turn_free: bool, running: &[Running], ahead: &[Waiting], need: Option<u64>) -> bool {
    let local = local_build(turn_free, running);
    let claimed = claimed(local, running);
    let alone = running.is_empty() && !local;
    let fits = |need| (turn_free || !large(need, total)) && (alone || cost(need).saturating_add(SPARE).saturating_add(claimed) <= free);
    fits(need) && !ahead.iter().any(|other| other.waited > PATIENCE_SECS || fits(other.need))
}

/// Quanto falta para todos os de agora acabarem. `None`: de um deles não se sabe, ou ele já passou do previsto.
fn time_left(running: &[Ticket], waiting: &[Ticket], now: f64) -> Option<f64> {
    let running = running.iter().map(|ticket| Some(ticket.takes? - (now - ticket.began?)).filter(|left| *left > 0.0));
    let last = running.collect::<Option<Vec<_>>>()?.into_iter().fold(0.0, f64::max);
    Some(last + waiting.iter().map(|ticket| ticket.takes).sum::<Option<f64>>()?)
}

/// Se um comando passaria agora, e quanto falta se não. Só olha: não entra na fila.
pub fn vacancy(home: &Path, machine: &Path, need: Option<u64>, now: f64) -> io::Result<Slot> { vacancy_with(home, machine, need, now, memory_now) }

fn vacancy_with(home: &Path, machine: &Path, need: Option<u64>, now: f64, memory: impl FnOnce() -> (u64, u64)) -> io::Result<Slot> {
    let _deciding = deciding(home)?;
    let (running, waiting): (Vec<_>, Vec<_>) = others(home, "")?.into_iter().map(|(_, ticket)| ticket).partition(|ticket| ticket.running);
    let using: Vec<_> = running.iter().map(Ticket::as_running).collect();
    let ahead: Vec<_> = waiting.iter().map(|ticket| Waiting { need: ticket.need, waited: now - ticket.since }).collect();
    let turn_free = !held(machine)?;
    let (total, free) = memory();
    Ok(Slot {
        now: passes(total, free, turn_free, &using, &ahead, need),
        left_secs: if local_build(turn_free, &using) { None } else { time_left(&running, &waiting, now) },
    })
}

/// A vez para o `cargo-pinned` da própria máquina, que só espera a trava: memória e fila das outras não o seguram.
pub fn turn_at_home(home: &Path, machine: &Path, now: f64) -> io::Result<Slot> {
    if !held(machine)? { return Ok(Slot { now: true, left_secs: Some(0.0) }); }
    let _deciding = deciding(home)?;
    let holding: Vec<_> = others(home, "")?.into_iter().map(|(_, ticket)| ticket).filter(|ticket| ticket.running && (ticket.turn || ticket.by_script)).collect();
    // Ninguém da fila: é um build daqui, e não se sabe quando acaba.
    Ok(Slot { now: false, left_secs: if holding.is_empty() { None } else { time_left(&holding, &[], now) } })
}

/// A vez de compilar da máquina, a mesma trava do `cargo-pinned`.
pub fn machine_lock() -> PathBuf { std::env::var_os("HANGAR_BUILD_LOCK").map_or_else(|| PathBuf::from("/tmp/hangar-build.lock"), PathBuf::from) }

/// A memória total e a livre.
fn memory_now() -> (u64, u64) {
    let load = hangar_status::host::placement_load();
    (load.mem_total, load.mem_available)
}

fn folder(home: &Path) -> PathBuf { crate::base_dir(home).join("turn") }

/// Quem a tem lê ou muda a fila e as medidas; só se segura por instantes.
fn deciding(home: &Path) -> io::Result<File> { hangar_core::fs::lock_file_with_parent(&folder(home).join("decide.lock")) }

/// Os da fila, menos `id`. O supervisor que morreu não segura lugar; o bilhete que não se lê conta como um grande rodando.
fn others(home: &Path, id: &str) -> io::Result<Vec<(String, Ticket)>> {
    let unreadable = Ticket { since: 0.0, need: None, running: true, turn: false, by_script: false, cgroup: None, began: None, takes: None };
    let mut found = Vec::new();
    for entry in fs::read_dir(folder(home))? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(other) = name.to_str().and_then(|name| name.strip_suffix(".json")).filter(|other| valid_id(other) && *other != id) else { continue };
        if !crate::runs::alive(home, other) { let _ = fs::remove_file(entry.path()); continue; }
        let ticket = match fs::read(entry.path()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            raw => raw.ok().and_then(|raw| serde_json::from_slice(&raw).ok()),
        };
        found.push((other.to_owned(), ticket.unwrap_or_else(|| unreadable.clone())));
    }
    Ok(found)
}

/// O lugar deste comando; a reserva e a vez saem com ele.
pub struct Place {
    home: PathBuf,
    id: String,
    /// A trava da máquina para compilar.
    machine: PathBuf,
    state: Mutex<State>,
}

struct State { ticket: Ticket, large: bool, turn: Option<crate::Lock> }

impl Place {
    /// Entra na fila. `takes`: quanto ele costuma levar. `holds`: o supervisor segura a vez, e não o script. `now`: segundos
    /// desde o boot.
    pub fn new(home: &Path, id: &str, machine: PathBuf, need: Option<u64>, takes: Option<f64>, holds: bool, now: f64) -> io::Result<Self> {
        let ticket = Ticket { since: now, need, running: false, turn: false, by_script: !holds, cgroup: None, began: None, takes };
        let place = Self { home: home.to_owned(), id: id.to_owned(), machine, state: Mutex::new(State { ticket: ticket.clone(), large: true, turn: None }) };
        let _deciding = deciding(home)?;
        place.write(&ticket)?;
        Ok(place)
    }

    fn state(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(PoisonError::into_inner) }
    fn path(&self) -> PathBuf { folder(&self.home).join(format!("{}.json", self.id)) }
    fn write(&self, ticket: &Ticket) -> io::Result<()> { fs::write(self.path(), serde_json::to_vec(ticket).map_err(io::Error::other)?) }

    /// Passa, se for a vez dele.
    pub fn enter(&self, now: f64) -> io::Result<Option<()>> { self.enter_with(now, memory_now) }

    /// `memory`: a total e a livre.
    fn enter_with(&self, now: f64, memory: impl FnOnce() -> (u64, u64)) -> io::Result<Option<()>> {
        let mut state = self.state();
        let _deciding = deciding(&self.home)?;
        let (mut running, mut ahead) = (Vec::new(), Vec::new());
        for (id, other) in others(&self.home, &self.id)? {
            if other.running {
                running.push(other.as_running());
            } else if (other.since, id.as_str()) < (state.ticket.since, self.id.as_str()) {
                ahead.push(Waiting { need: other.need, waited: now - other.since });
            }
        }
        let turn = crate::try_lock(&self.machine)?;
        // Depois do uso dos outros: o que eles pedirem entre as duas leituras conta duas vezes, e não nenhuma.
        let (total, free) = memory();
        if !passes(total, free, turn.is_some(), &running, &ahead, state.ticket.need) { return Ok(None); }
        let large = large(state.ticket.need, total);
        let turn = turn.filter(|_| large && !state.ticket.by_script);
        let ticket = Ticket { running: true, turn: turn.is_some(), began: Some(now), ..state.ticket.clone() };
        self.write(&ticket)?;
        *state = State { ticket, large, turn };
        Ok(Some(()))
    }

    /// Até onde o comando pode crescer antes de o kernel recolher a memória dele, e não a das sessões.
    pub fn ceiling(&self) -> io::Result<u64> { self.ceiling_with(memory_now) }

    fn ceiling_with(&self, memory: impl FnOnce() -> (u64, u64)) -> io::Result<u64> {
        let state = self.state();
        let _deciding = deciding(&self.home)?;
        let running: Vec<_> = others(&self.home, &self.id)?.iter().filter(|(_, other)| other.running).map(|(_, other)| other.as_running()).collect();
        let local = local_build(state.turn.is_some() || crate::try_lock(&self.machine)?.is_some(), &running);
        let (_, free) = memory();
        Ok(free.saturating_sub(claimed(local, &running)).saturating_sub(SPARE).max(LEAST_CEILING))
    }

    /// Precisa da vez da máquina para compilar.
    pub fn large(&self) -> bool { self.state().large }
    pub fn holds_turn(&self) -> bool { self.state().turn.is_some() }

    /// Solta a vez da máquina; a reserva fica. Sem conseguir anotar, continua com ela: outro comando contaria errado.
    pub fn release_turn(&self) {
        let mut state = self.state();
        if state.turn.is_none() { return; }
        let ticket = Ticket { turn: false, ..state.ticket.clone() };
        match deciding(&self.home).and_then(|deciding| self.write(&ticket).map(|()| deciding)) {
            Ok(_deciding) => { state.ticket = ticket; state.turn = None; }
            Err(error) => eprintln!("a vez de compilar fica até o fim: {error}"),
        }
    }

    /// Pega a vez da máquina de volta, se estiver livre.
    pub fn take_turn(&self) -> io::Result<Option<()>> {
        let mut state = self.state();
        if state.turn.is_some() { return Ok(Some(())); }
        let _deciding = deciding(&self.home)?;
        let Some(turn) = crate::try_lock(&self.machine)? else { return Ok(None) };
        let ticket = Ticket { turn: true, ..state.ticket.clone() };
        self.write(&ticket)?;
        state.ticket = ticket;
        state.turn = Some(turn);
        Ok(Some(()))
    }

    /// Diz aos outros onde ler o uso de agora. Sem isso, a reserva inteira conta como ainda por pedir.
    pub fn runs_in(&self, cgroup: &str) {
        let mut state = self.state();
        state.ticket.cgroup = Some(cgroup.to_owned());
        if let Err(error) = deciding(&self.home).and_then(|_deciding| self.write(&state.ticket)) { eprintln!("o uso de memória não foi anunciado: {error}"); }
    }
}

impl Drop for Place {
    fn drop(&mut self) { let _ = fs::remove_file(self.path()); }
}

/// O que o comando deste cgroup usa agora, sem o cache de arquivos, que o kernel devolve. `None`: ele já acabou ou o
/// sistema não mede.
pub fn used_in(cgroup: &str) -> Option<u64> {
    let folder = Path::new("/sys/fs/cgroup").join(cgroup.trim_start_matches('/'));
    in_use(&fs::read_to_string(folder.join("memory.stat")).ok()?, &fs::read_to_string(folder.join("memory.swap.current")).ok()?)
}

fn in_use(stat: &str, swap: &str) -> Option<u64> {
    let field = |name: &str| stat.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.trim().parse::<u64>().ok());
    Some(field("anon")? + field("shmem")? + swap.trim().parse::<u64>().ok()?)
}

/// O maior uso de uma rodada, e quando: segundos desde 1970.
#[derive(Serialize, Deserialize)]
struct Peak {
    at: u64,
    bytes: u64,
    /// Quanto durou, até ali, a última rodada que acabou bem e sem filtro de teste.
    #[serde(default)]
    secs: Option<f64>,
}

type Peaks = BTreeMap<String, Vec<Peak>>;

fn seconds(now: SystemTime) -> u64 { now.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs() }

fn peaks_path(home: &Path) -> PathBuf { folder(home).join("memory.json") }

/// As medidas que ainda valem. Arquivo ilegível é só medida perdida: os comandos voltam a ser grandes.
fn peaks(home: &Path, now: u64) -> Peaks {
    let mut all: Peaks = fs::read(peaks_path(home)).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default();
    all.retain(|_, peaks| {
        peaks.retain(|peak| now.abs_diff(peak.at) <= KEEP.as_secs());
        !peaks.is_empty()
    });
    all
}

/// Quanto reservar: o maior uso da última semana e um quarto a mais. `None`: sem medida.
pub fn needed(home: &Path, key: &str, now: SystemTime) -> io::Result<Option<u64>> {
    let _deciding = deciding(home)?;
    Ok(peaks(home, seconds(now)).get(key).and_then(|peaks| peaks.iter().map(|peak| peak.bytes).max()).map(|most| most.saturating_add(most / 4)))
}

/// Quanto a última rodada inteira que acabou bem durou, em segundos.
pub fn usual_secs(home: &Path, key: &str, now: SystemTime) -> io::Result<Option<f64>> {
    let _deciding = deciding(home)?;
    Ok(peaks(home, seconds(now)).get(key).and_then(|peaks| peaks.iter().rev().find_map(|peak| peak.secs)))
}

/// Guarda o maior uso de uma rodada e, com `secs`, quanto ela durou. Vermelho só conta quando pediu mais que as outras: o que parou cedo faria o
/// comando parecer leve.
pub fn learn(home: &Path, key: &str, bytes: u64, secs: Option<f64>, green: bool, now: SystemTime) -> io::Result<()> {
    let _deciding = deciding(home)?;
    let at = seconds(now);
    let mut all = peaks(home, at);
    let known = all.entry(key.to_owned()).or_default();
    if bytes == 0 || (!green && known.iter().map(|peak| peak.bytes).max().is_none_or(|most| bytes <= most)) { return Ok(()); }
    let secs = secs.filter(|_| green).or_else(|| known.iter().rev().find_map(|peak| peak.secs));
    // As menores saem: mais velhas que esta, nunca mais seriam a maior.
    known.retain(|peak| peak.bytes > bytes);
    known.push(Peak { at, bytes, secs });
    let part = folder(home).join("memory.part");
    fs::write(&part, serde_json::to_vec(&all).map_err(io::Error::other)?)?;
    fs::rename(part, peaks_path(home))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::RunRequest;
    use crate::runs::{Order, Run};

    const TOTAL: u64 = 30 * GIB;

    fn running(need: u64, used: u64, turn: bool) -> Running { Running { need: Some(need * GIB), used: used * GIB, turn } }
    fn waiting(need: u64, waited: f64) -> Waiting { Waiting { need: Some(need * GIB), waited } }

    #[test]
    fn a_small_one_runs_beside_a_large_one_and_two_large_ones_do_not() {
        let large = [running(12, 9, true)];
        // Dos 12 reservados faltam 3: 3 + 4 + 2 de sobra.
        assert!(passes(TOTAL, 9 * GIB, false, &large, &[], Some(4 * GIB)));
        assert!(!passes(TOTAL, 9 * GIB - 1, false, &large, &[], Some(4 * GIB)));
        for need in [Some(11 * GIB), None] { assert!(!passes(TOTAL, TOTAL, false, &large, &[], need), "{need:?}"); }
        // Com a vez solta (os testes do primeiro já rodam), o segundo compila se couber.
        let testing = [running(12, 9, false)];
        assert!(passes(TOTAL, 16 * GIB, true, &testing, &[], Some(11 * GIB)));
        assert!(!passes(TOTAL, 15 * GIB, true, &testing, &[], Some(11 * GIB)));
    }

    #[test]
    fn small_ones_share_only_what_is_left_after_what_the_others_may_still_ask() {
        let just_started = [running(8, 0, false)];
        assert!(passes(TOTAL, 18 * GIB, true, &just_started, &[], Some(8 * GIB)));
        assert!(!passes(TOTAL, 17 * GIB, true, &just_started, &[], Some(8 * GIB)));
        // Quem já usa mais do que reservou não devolve nada à conta.
        assert!(!passes(TOTAL, 9 * GIB, true, &[running(8, 20, false)], &[], Some(8 * GIB)));
        let unknown = [Running { need: None, used: 0, turn: false }];
        assert!(!passes(TOTAL, 15 * GIB, true, &unknown, &[], Some(2 * GIB)));
        assert!(passes(TOTAL, 16 * GIB, true, &unknown, &[], Some(2 * GIB)));
    }

    #[test]
    fn a_local_build_counts_and_an_empty_machine_takes_anyone() {
        assert!(passes(TOTAL, 16 * GIB, false, &[], &[], Some(2 * GIB)));
        assert!(!passes(TOTAL, 15 * GIB, false, &[], &[], Some(2 * GIB)));
        // O grande que já soltou a vez não esconde o build daqui que a pegou.
        assert!(!passes(TOTAL, 16 * GIB, false, &[running(3, 0, false)], &[], Some(2 * GIB)));
        for need in [None, Some(20 * GIB), Some(GIB)] {
            assert!(passes(8 * GIB, GIB, true, &[], &[], need), "{need:?}");
            assert!(!passes(8 * GIB, GIB, false, &[], &[], need), "{need:?}");
        }
    }

    #[test]
    fn whoever_came_first_goes_first_and_is_overtaken_only_for_a_minute() {
        let busy = [running(9, 9, true)];
        let go = |ahead: &[Waiting]| passes(TOTAL, 9 * GIB, false, &busy, ahead, Some(3 * GIB));
        assert!(go(&[]));
        assert!(!go(&[waiting(3, 1.0)]), "o primeiro cabe");
        assert!(go(&[waiting(20, 60.0)]), "o primeiro não cabe");
        assert!(!go(&[waiting(20, 60.1)]));
    }

    /// Um trabalho com o supervisor vivo enquanto o arquivo existir.
    fn supervised(home: &Path, id: char) -> crate::Lock {
        let request = RunRequest {
            id: id.to_string().repeat(32), from: "nb".into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(),
            argv: vec!["cargo".into(), "test".into()], cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), max_wait_secs: None, channel: None, project: None,
        };
        let run = Run::create(home, &Order { request, source: Some("/h/b".into()) }).unwrap().unwrap();
        run.supervise().unwrap().unwrap()
    }

    #[test]
    fn a_reservation_lasts_while_its_supervisor_lives_and_the_turn_is_single() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let machine = home.join("machine.lock");
        let place = |id: char, need: Option<u64>, since: f64| Place::new(home, &id.to_string().repeat(32), machine.clone(), need, None, true, since).unwrap();
        let enter = |place: &Place, free: u64| place.enter_with(10.0, || (TOTAL, free * GIB)).unwrap().is_some();
        let first_alive = supervised(home, 'a');
        let _others = ['b', 'c'].map(|id| supervised(home, id));

        let first = place('a', None, 1.0);
        assert!(enter(&first, 8) && first.large() && first.holds_turn());
        let second = place('b', None, 2.0);
        assert!(!enter(&second, 30));
        let small = place('c', Some(2 * GIB), 3.0);
        assert!(!enter(&small, 15));
        assert!(enter(&small, 16) && !small.large() && !small.holds_turn());

        first.release_turn();
        assert!(!first.holds_turn() && enter(&second, 28) && second.holds_turn());
        assert!(first.take_turn().unwrap().is_none());
        drop(second);
        assert!(first.take_turn().unwrap().is_some() && first.holds_turn());

        // Caiu sem tirar o lugar da fila: a vez e a reserva vão com o processo.
        first.state().turn = None;
        drop(first_alive);
        let last = place('b', Some(20 * GIB), 4.0);
        assert!(!enter(&last, 23));
        assert!(enter(&last, 24) && !first.path().exists());
    }

    #[test]
    fn an_old_script_takes_the_turn_by_itself_and_an_unreadable_ticket_counts_as_large() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let machine = home.join("machine.lock");
        let _alive = ['a', 'b'].map(|id| supervised(home, id));
        let old = Place::new(home, &"a".repeat(32), machine.clone(), None, None, false, 1.0).unwrap();
        assert!(old.enter_with(1.0, || (TOTAL, GIB)).unwrap().is_some() && old.large() && !old.holds_turn());
        let other = Place::new(home, &"b".repeat(32), machine.clone(), Some(GIB), None, true, 2.0).unwrap();
        // Na mão do script, a vez não é um build daqui: os 12 dele já estão reservados.
        let by_script = crate::try_lock(&machine).unwrap().expect("ficou livre para o script");
        assert!(other.enter_with(2.0, || (TOTAL, 15 * GIB - 1)).unwrap().is_none());
        assert!(other.enter_with(2.0, || (TOTAL, 15 * GIB)).unwrap().is_some());
        drop((by_script, other));
        fs::write(old.path(), "").unwrap();
        let other = Place::new(home, &"b".repeat(32), machine, Some(GIB), None, true, 3.0).unwrap();
        assert!(other.enter_with(3.0, || (TOTAL, 15 * GIB - 1)).unwrap().is_none());
        assert!(other.enter_with(3.0, || (TOTAL, 15 * GIB)).unwrap().is_some());
    }

    #[test]
    fn the_ceiling_leaves_room_for_the_machine_and_for_what_the_others_may_still_ask() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let machine = home.join("machine.lock");
        let _alive = ['a', 'b'].map(|id| supervised(home, id));
        let place = |id: char, need: Option<u64>| Place::new(home, &id.to_string().repeat(32), machine.clone(), need, None, true, 1.0).unwrap();
        let enter = |place: &Place| place.enter_with(1.0, || (TOTAL, TOTAL)).unwrap().is_some();
        let ceiling = |place: &Place, free: u64| place.ceiling_with(|| (TOTAL, free * GIB)).unwrap() / GIB;
        let first = place('a', None);
        assert!(enter(&first) && first.holds_turn());
        assert_eq!((ceiling(&first, 14), ceiling(&first, 5), ceiling(&first, 1)), (12, 4, 4));
        let small = place('b', Some(3 * GIB));
        assert_eq!(ceiling(&first, 14), 12, "quem espera não pede nada");
        assert!(enter(&small));
        assert_eq!((ceiling(&first, 14), ceiling(&small, 20)), (9, 6));
        drop(first);
        let _local = crate::try_lock(&machine).unwrap().unwrap();
        assert_eq!(ceiling(&small, 20), 6, "o build daqui também conta");
    }

    #[test]
    fn a_look_says_if_there_is_room_and_how_long_until_there_is() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let machine = home.join("machine.lock");
        let _alive = ['a', 'b', 'c'].map(|id| supervised(home, id));
        let place = |id: char, takes: Option<f64>| Place::new(home, &id.to_string().repeat(32), machine.clone(), None, takes, true, 1.0).unwrap();
        let look = |now: f64| vacancy_with(home, &machine, None, now, || (TOTAL, TOTAL)).unwrap();
        let slot = |now: bool, left_secs: Option<f64>| Slot { now, left_secs };
        assert_eq!(look(5.0), slot(true, Some(0.0)));
        let first = place('a', Some(100.0));
        assert!(first.enter_with(10.0, || (TOTAL, TOTAL)).unwrap().is_some());
        assert_eq!(look(40.0), slot(false, Some(70.0)));
        assert_eq!(look(111.0), slot(false, None), "passou do previsto");
        let second = place('b', Some(30.0));
        assert_eq!(look(40.0), slot(false, Some(100.0)));
        let third = place('c', None);
        assert_eq!(look(40.0), slot(false, None), "de um deles não se sabe");
        drop((first, second, third));
        let _local = crate::try_lock(&machine).unwrap().unwrap();
        assert_eq!(look(40.0), slot(false, None), "o build daqui não diz quanto falta");
    }

    #[test]
    fn at_home_only_who_holds_the_turn_is_waited_for() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let machine = home.join("machine.lock");
        let _alive = ['a', 'b'].map(|id| supervised(home, id));
        let place = |id: char, need: Option<u64>, takes: f64| Place::new(home, &id.to_string().repeat(32), machine.clone(), need, Some(takes), true, 1.0).unwrap();
        let look = || turn_at_home(home, &machine, 40.0).unwrap();
        let large = place('a', None, 100.0);
        assert!(large.enter_with(10.0, || (TOTAL, TOTAL)).unwrap().is_some());
        let small = place('b', Some(GIB), 900.0);
        assert!(small.enter_with(10.0, || (TOTAL, TOTAL)).unwrap().is_some());
        assert_eq!(look(), Slot { now: false, left_secs: Some(70.0) }, "o pequeno não tem a vez");
        // Nos testes, os dois continuam na fila, e a memória que reservaram não segura o build daqui.
        large.release_turn();
        assert_eq!(look(), Slot { now: true, left_secs: Some(0.0) });
        let _local = crate::try_lock(&machine).unwrap().unwrap();
        assert_eq!(look(), Slot { now: false, left_secs: None });
    }

    #[test]
    fn the_reservation_is_the_largest_of_the_last_week_with_some_room() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let day = |day: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + day * 24 * 3600);
        let need = |on: u64| needed(home, "k", day(on)).unwrap();
        let after = |on: u64, peak: u64, green: bool| { learn(home, "k", peak, Some(peak as f64), green, day(on)).unwrap(); need(on) };
        assert_eq!(need(0), None);
        // Sem medida continua desconhecido, e o que falhou cedo não o faz leve.
        assert_eq!((after(0, 0, true), after(0, 100, false)), (None, None));
        assert_eq!((after(0, 400, true), after(0, 100, true), after(0, 200, false)), (Some(500), Some(500), Some(500)));
        assert_eq!(after(1, 800, false), Some(1000));
        // O vermelho que pediu mais não diz quanto o comando dura.
        assert_eq!(usual_secs(home, "k", day(1)).unwrap(), Some(100.0));
        // Muitas rodadas leves não escondem a pesada da mesma semana.
        for _ in 0..20 { assert_eq!(after(2, 40, true), Some(1000)); }
        assert_eq!((need(8), need(9), need(10)), (Some(1000), Some(50), None));
        assert_eq!(needed(home, "outro", day(2)).unwrap(), None);
        fs::write(peaks_path(home), "{").unwrap();
        assert_eq!(need(2), None);
    }

    #[test]
    fn memory_in_use_leaves_the_file_cache_out_and_a_missing_part_is_no_measure() {
        let stat = "anon 100\nfile 5000\nkernel 7\nshmem 20\nanon_thp 9\n";
        assert_eq!(in_use(stat, "3\n"), Some(123));
        assert_eq!((in_use("", "3\n"), in_use(stat, "")), (None, None));
        assert_eq!(used_in("/nao/existe.scope"), None);
    }
}
