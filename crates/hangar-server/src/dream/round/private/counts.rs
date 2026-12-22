//! Quantas notas cada projeto tem a rever, para a tela do Sonho. Contar lê todas as notas: o número
//! fica guardado, e a conta roda fora da trava da memória, numa tarefa só para todos os pedidos.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hangar_dream::state::State;
use hangar_memory::store::{Stamp, Store};

/// Quanto a tela espera pelo que ainda não foi contado; o resto chega na leitura seguinte.
pub(in crate::dream) const STATUS_WAIT: Duration = Duration::from_secs(2);

pub(in crate::dream) static COUNTS: LazyLock<Arc<Counts>> = LazyLock::new(Default::default);

/// Do que a contagem depende: o acervo e até onde o Sonho já leu nele.
#[derive(Clone, PartialEq)]
struct Basis {
    stamp: Stamp,
    cursors: BTreeMap<String, usize>,
}

pub(super) struct Job {
    store: Store,
    pid: String,
    basis: Basis,
}

impl Job {
    pub(super) fn new(store: Store, pid: &str, state: &State) -> Self {
        let prefix = super::cursor(pid, "");
        let cursors = state
            .cursors
            .range(prefix.clone()..)
            .take_while(|(key, _)| key.starts_with(&prefix))
            .map(|(key, revision)| (key.clone(), *revision))
            .collect();
        let stamp = store.notes_stamp();
        Self { store, pid: pid.to_owned(), basis: Basis { stamp, cursors } }
    }

    /// Abrir o índice o regrava quando uma nota mudou ou foi consertada à mão: só depois disso o
    /// carimbo vale para a contagem. A falha aqui se repete, com o motivo, em [Self::count].
    fn stamp(&mut self) {
        if self.store.path().is_dir() {
            let _ = self.store.unreadable_notes();
        }
        self.basis.stamp = self.store.notes_stamp();
    }

    fn count(&self) -> Result<usize, String> {
        // Ler a pasta de um projeto que sumiu a criaria de novo.
        if !self.store.path().is_dir() {
            return Ok(0);
        }
        let state = State { cursors: self.basis.cursors.clone(), ..State::default() };
        super::inputs(&self.store, &state, &self.pid)
            .map(|inputs| inputs.pending.len())
            .map_err(super::failure)
    }
}

struct Counted {
    basis: Basis,
    pending: Result<usize, String>,
}

#[derive(Default)]
struct Board {
    done: HashMap<PathBuf, Counted>,
    waiting: BTreeMap<PathBuf, Job>,
    counting: Option<(PathBuf, Basis)>,
    running: bool,
}

impl Board {
    fn busy(&self, path: &Path) -> bool {
        self.waiting.contains_key(path) || self.counting.as_ref().is_some_and(|(at, _)| at == path)
    }
}

/// A contagem de cada projeto. `None` = ainda contando; o erro é só do projeto dele.
pub(super) type Found = HashMap<String, Option<Result<usize, String>>>;

#[derive(Default)]
pub(in crate::dream) struct Counts {
    board: Mutex<Board>,
    ready: Condvar,
}

impl Counts {
    fn board(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// As notas a rever por projeto, esperando até `until` pelas que faltam.
    pub(super) fn of(self: &Arc<Self>, jobs: Vec<Job>, until: Instant) -> Found {
        let asked = self.ask(jobs);
        self.start();
        let mut board = self.board();
        while asked.iter().any(|(_, path)| board.busy(path)) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            board = self.ready.wait_timeout(board, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        asked
            .into_iter()
            .map(|(pid, path)| {
                // Com a nova tentativa ainda na fila, a tela segue mostrando por que a última falhou.
                let last = board.done.get(&path).filter(|c| c.pending.is_err() || !board.busy(&path));
                (pid, last.map(|counted| counted.pending.clone()))
            })
            .collect()
    }

    /// Põe na fila só o que mudou desde a última contagem. A que falhou entra sempre: o erro guardado
    /// serve à tela, nunca para deixar de tentar.
    fn ask(&self, jobs: Vec<Job>) -> Vec<(String, PathBuf)> {
        let mut board = self.board();
        let mut asked = Vec::new();
        for job in jobs {
            let path = job.store.path().to_path_buf();
            asked.push((job.pid.clone(), path.clone()));
            let fresh = board.done.get(&path).is_some_and(|c| c.pending.is_ok() && c.basis == job.basis);
            let counting = board.counting.as_ref().is_some_and(|(at, basis)| *at == path && *basis == job.basis);
            if !fresh && !counting {
                board.waiting.insert(path, job);
            }
        }
        asked
    }

    fn start(self: &Arc<Self>) {
        let mut board = self.board();
        if board.running || board.waiting.is_empty() {
            return;
        }
        let counts = self.clone();
        match std::thread::Builder::new().name("sonho-contagem".into()).spawn(move || counts.work()) {
            Ok(_) => board.running = true,
            Err(error) => tracing::warn!(code = "dream_count_not_started", %error, "a contagem das notas do Sonho não começou"),
        }
    }

    /// Conta a fila até o fim. Uma por vez: vários acervos lidos juntos travariam o disco.
    fn work(&self) {
        loop {
            let mut job = {
                let mut board = self.board();
                let Some((path, job)) = board.waiting.pop_first() else {
                    board.running = false;
                    return;
                };
                board.counting = Some((path, job.basis.clone()));
                job
            };
            // Uma nota que derrube a leitura não para a conta dos outros projetos.
            let pending = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // O carimbo vem antes da leitura: uma gravação no meio deixa o guardado velho, nunca adiantado.
                job.stamp();
                job.count()
            }))
            .unwrap_or_else(|_| Err("dream_io".into()));
            let path = job.store.path().to_path_buf();
            let mut board = self.board();
            if let Err(code) = &pending
                && board.done.get(&path).is_none_or(|last| last.pending != pending)
            {
                tracing::warn!(code = "dream_count_failed", project = %job.pid, reason = %code, "as notas a rever de um projeto não foram contadas");
            }
            board.counting = None;
            board.done.insert(path, Counted { basis: job.basis, pending });
            drop(board);
            self.ready.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PREFIX, status};
    use super::*;
    use hangar_dream::config::Config;
    use hangar_memory::settings;
    use hangar_memory::store::Draft;

    fn save(store: &Store, id: &str) {
        store
            .save(Draft { id: Some(id.into()), title: "Nota".into(), body: "Corpo.".into(), ..Draft::default() })
            .unwrap();
    }

    /// Quantos projetos o pedido pôs na fila; a fila é contada em seguida.
    fn counted_by(counts: &Counts, job: Job) -> (usize, Result<usize, String>) {
        let asked = counts.ask(vec![job]);
        let queued = counts.board().waiting.len();
        counts.work();
        let pending = counts.board().done[&asked[0].1].pending.clone();
        (queued, pending)
    }

    #[test]
    fn a_count_is_kept_until_the_notes_or_what_was_read_change() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path());
        save(&store, "notes/a");
        let job = |state: &State| Job::new(Store::new(temp.path()), "memory:p", state);
        let counts = Counts::default();
        let fresh = State::default();
        assert_eq!(counted_by(&counts, job(&fresh)), (1, Ok(1)));
        assert_eq!(counted_by(&counts, job(&fresh)), (0, Ok(1)));
        // Marca de outro projeto não conta; a deste, sim.
        let other = State { cursors: [("memory:q/notes/a".to_owned(), 1)].into(), ..State::default() };
        assert_eq!(counted_by(&counts, job(&other)), (0, Ok(1)));
        let read = State { cursors: [("memory:p/notes/a".to_owned(), 1)].into(), ..State::default() };
        assert_eq!(counted_by(&counts, job(&read)), (1, Ok(0)));
        save(&store, "notes/b");
        assert_eq!(counted_by(&counts, job(&read)), (1, Ok(1)));
    }

    #[test]
    fn a_note_repaired_by_hand_is_counted_again() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path());
        save(&store, "notes/b");
        // Grande e ainda fora do índice: ao entrar, muda o tamanho dele, e não só a hora.
        let body = "palavra ".repeat(4_000);
        store
            .save(Draft { id: Some("notes/a".into()), title: "Longa".into(), body, ..Draft::default() })
            .unwrap();
        let path = temp.path().join("notes/a.md");
        let original = std::fs::read(&path).unwrap();
        std::fs::write(&path, "Sem cabeçalho.").unwrap();
        let job = || Job::new(Store::new(temp.path()), "memory:p", &State::default());
        let counts = Counts::default();
        assert_eq!(counted_by(&counts, job()), (1, Ok(1)));
        // A que segue ilegível não faz contar de novo.
        assert_eq!(counted_by(&counts, job()), (0, Ok(1)));
        std::fs::write(&path, original).unwrap();
        assert!(store.unreadable_notes().unwrap().is_empty());
        assert_eq!(counted_by(&counts, job()), (1, Ok(2)));
    }

    #[test]
    fn the_status_never_waits_for_the_count_and_one_broken_project_fails_alone() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let generation = settings::set(dir, true).unwrap().generation;
        let project = |key: char| (format!("{PREFIX}{}", key.to_string().repeat(64)), dir.join("memory/private").join(key.to_string().repeat(64)));
        let ((good, good_dir), (bad, bad_dir)) = (project('a'), project('b'));
        save(&Store::new(&good_dir), "notes/a");
        std::fs::create_dir_all(&bad_dir).unwrap();
        std::fs::write(bad_dir.join(".hangar"), "no lugar da pasta").unwrap();
        let mut state = State::default();
        for id in [&good, &bad] {
            state.projects.insert(id.clone(), Default::default());
        }
        let counts = Arc::new(Counts::default());
        let read = || {
            // Marcada como ocupada, a leitura não abre a tarefa: quem conta é o teste, pelo `work`.
            counts.board().running = true;
            let rows = status(&counts, Duration::ZERO, dir, generation, &state, &Config::default(), "vps").unwrap();
            let row = |id: &str| rows.iter().find(|row| row["id"] == id).cloned().unwrap();
            (row(&good), row(&bad))
        };

        // Ainda contando: os dois aparecem, sem número e sem erro.
        let (first, broken) = read();
        assert!(first["enabled"] == true && first["new_sessions"].is_null() && first["count_error"].is_null());
        assert!(broken["new_sessions"].is_null() && broken["count_error"].is_null());
        counts.work();

        // A falha é só do projeto dela, e a mesma leitura já a põe de volta na fila.
        let (first, broken) = read();
        assert_eq!(first["new_sessions"], 1);
        assert!(broken["new_sessions"].is_null());
        assert_eq!(broken["count_error"], "dream_io");
        std::fs::remove_file(bad_dir.join(".hangar")).unwrap();
        counts.work();
        let (_, healed) = read();
        assert_eq!(healed["new_sessions"], 0);
        assert!(healed["count_error"].is_null());
    }
}
