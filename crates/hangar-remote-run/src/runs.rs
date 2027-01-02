//! Um trabalho na executora: a pasta dele é a conversa entre o servidor, que atende as rotas, e o supervisor, que
//! roda o comando fora do servidor. Reiniciar o servidor não perde nada.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Serialize, de::DeserializeOwned};

use crate::manifest::Files;
use crate::protocol::{FailReason, Package, RunRequest, RunState, Sent, Status, valid_id};

/// Trabalho velho sai do disco depois disto.
const KEEP: Duration = Duration::from_secs(2 * 24 * 3600);

#[derive(Clone, Debug)]
pub struct Run { dir: PathBuf }

/// O que o supervisor recebe: o pedido e o repositório desta máquina de onde sai a cópia. Sem ele, o código vem por lista.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Order {
    pub request: RunRequest,
    pub source: Option<PathBuf>,
}

fn runs_dir(home: &Path) -> PathBuf { crate::base_dir(home).join("runs") }

impl Run {
    pub fn of(home: &Path, id: &str) -> Option<Self> {
        let dir = runs_dir(home).join(id);
        (valid_id(id) && dir.join("order.json").is_file()).then_some(Self { dir })
    }

    pub fn at(dir: PathBuf) -> Self { Self { dir } }

    /// `None`: o mesmo id já foi pedido, e vale o primeiro.
    pub fn create(home: &Path, order: &Order) -> io::Result<Option<Self>> {
        let base = runs_dir(home);
        crate::private_dir(&base)?;
        let run = Self { dir: base.join(&order.request.id) };
        match fs::create_dir(&run.dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(None),
            Err(error) => return Err(error),
        }
        run.touch()?;
        run.put("order.json", order)?;
        Ok(Some(run))
    }

    pub fn dir(&self) -> &Path { &self.dir }
    pub fn output(&self) -> PathBuf { self.dir.join("output") }
    pub fn bundle(&self) -> PathBuf { self.dir.join("package.bundle") }
    /// Os arquivos da lista: as partes do pacote e, depois, ele aberto.
    pub fn parts(&self) -> PathBuf { self.dir.join("files") }
    pub fn arrived(&self) -> PathBuf { self.dir.join("arrived") }
    pub fn order(&self) -> io::Result<Order> { self.get("order.json") }

    fn put(&self, name: &str, value: &impl Serialize) -> io::Result<()> {
        hangar_core::fs::atomic_write(&self.dir.join(name), &serde_json::to_vec(value).map_err(io::Error::other)?)
    }
    fn get<T: DeserializeOwned>(&self, name: &str) -> io::Result<T> {
        serde_json::from_slice(&fs::read(self.dir.join(name))?).map_err(io::Error::other)
    }
    /// O que ainda não chegou é `None`.
    fn arrival<T: DeserializeOwned>(&self, name: &str) -> io::Result<Option<T>> {
        match self.get(name) {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn set_status(&self, status: &Status) -> io::Result<()> { self.put("status.json", status) }

    /// Supervisor morto sem resultado é falha da máquina, nunca sucesso nem "ainda rodando".
    pub fn status(&self) -> io::Result<Status> {
        let current = self.saved_status()?;
        if current.state.finished() || !self.started() || self.supervised()? { return Ok(current); }
        // Ele pode ter terminado entre a leitura e a conferência da trava.
        let last = self.saved_status()?;
        if last.state.finished() { return Ok(last); }
        Ok(Status { state: RunState::Failed { reason: FailReason::LostContact, detail: "a execução caiu sem resultado".into() }, ..last })
    }

    fn saved_status(&self) -> io::Result<Status> {
        match self.get("status.json") {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Status { state: RunState::Preparing, copy: String::new(), installed: Vec::new(), measured: None, wrote: None }),
            read => read,
        }
    }

    /// O supervisor assumiu o trabalho.
    pub fn started(&self) -> bool { self.dir.join("status.json").exists() }

    /// A trava do supervisor: dura enquanto ele viver.
    pub fn supervise(&self) -> io::Result<Option<crate::Lock>> {
        crate::try_lock(&self.dir.join("alive.lock"))
    }
    fn supervised(&self) -> io::Result<bool> { Ok(self.supervise()?.is_none()) }

    /// A origem deu sinal de vida agora.
    pub fn touch(&self) -> io::Result<()> {
        // Sem fsync: o valor não vale depois de a máquina reiniciar, e o disco está ocupado compilando.
        let part = self.dir.join(format!("contact.{}", hangar_core::ids::random_hex(8)));
        fs::write(&part, crate::uptime().to_string())?;
        fs::rename(part, self.dir.join("contact"))
    }
    fn contact(&self) -> Option<f64> { fs::read_to_string(self.dir.join("contact")).ok()?.parse().ok() }

    pub fn cancel(&self) -> io::Result<()> { fs::write(self.dir.join("cancel"), "") }

    /// Por que o comando deve parar agora.
    pub fn stop_reason(&self, now: f64) -> Option<FailReason> {
        if self.dir.join("cancel").exists() { return Some(FailReason::Cancelled); }
        // Contato bem no futuro: a máquina reiniciou. Pouco no futuro é um gravado depois de `now` ser lido.
        self.contact().is_none_or(|last| last - now > 5.0 || now - last > crate::EXECUTOR_PATIENCE).then_some(FailReason::LostContact)
    }

    /// O pacote conferido, no lugar. Repetido, vale o primeiro.
    pub fn receive(&self, part: &Path, package: &Package) -> io::Result<()> {
        if self.dir.join("package.json").exists() { return fs::remove_file(part); }
        fs::rename(part, self.bundle())?;
        self.put("package.json", package)
    }
    pub fn package(&self) -> io::Result<Option<Package>> { self.arrival("package.json") }

    /// A lista da origem, já conferida contra o resumo dela. Repetida, vale a primeira.
    pub fn receive_list(&self, part: &Path) -> io::Result<()> {
        let list = self.dir.join("list.json");
        if list.exists() { fs::remove_file(part) } else { fs::rename(part, list) }
    }
    pub fn list(&self) -> io::Result<Option<Files>> { self.arrival("list.json") }

    /// Todas as partes dos arquivos chegaram. Repetido, vale o primeiro.
    pub fn receive_files(&self, sent: &Sent) -> io::Result<()> {
        if self.sent()?.is_some() { Ok(()) } else { self.put("files.json", sent) }
    }
    pub fn sent(&self) -> io::Result<Option<Sent>> { self.arrival("files.json") }
}

/// O que esta máquina está rodando para as outras e quando terminou o último, em segundos.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Activity {
    pub running: Vec<Running>,
    pub last_at: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Running {
    pub id: String,
    pub command: String,
    pub from: String,
    pub started_at: f64,
}

/// Pedido que ninguém assumiu neste tempo não está rodando: o supervisor não abriu.
const NOT_TAKEN: Duration = Duration::from_secs(60);

/// O trabalho que não se lê fica de fora: ele pode estar saindo do disco agora.
pub fn activity(home: &Path, now: SystemTime) -> io::Result<Activity> {
    let written = |run: &Run, name: &str| fs::metadata(run.dir.join(name)).and_then(|meta| meta.modified()).ok();
    let secs = |at: SystemTime| at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
    let (mut seen, mut last) = (Activity::default(), None);
    let entries = match fs::read_dir(runs_dir(home)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(seen),
        entries => entries?,
    };
    for entry in entries {
        let run = Run::at(entry?.path());
        let (Ok(order), Ok(status), Some(started)) = (run.order(), run.status(), written(&run, "order.json")) else { continue };
        if status.state.finished() {
            last = last.max(written(&run, "status.json"));
        } else if run.started() || now.duration_since(started).is_ok_and(|age| age < NOT_TAKEN) {
            let RunRequest { id, argv, from, .. } = order.request;
            seen.running.push(Running { id, command: crate::eligible::label(&argv), from, started_at: secs(started) });
        }
    }
    seen.running.sort_by(|a, b| a.started_at.total_cmp(&b.started_at));
    // Numa máquina parada ninguém limpa os trabalhos velhos.
    seen.last_at = last.filter(|at| now.duration_since(*at).is_ok_and(|age| age < KEEP)).map(secs);
    Ok(seen)
}

/// O supervisor do trabalho vive. Na dúvida, sim: a reserva dele continua contando.
#[cfg(target_os = "linux")]
pub(crate) fn alive(home: &Path, id: &str) -> bool {
    Run::at(runs_dir(home).join(id)).supervised().unwrap_or_else(|error| error.kind() != io::ErrorKind::NotFound)
}

/// Tira os trabalhos velhos que ninguém supervisiona.
pub fn sweep(home: &Path, now: SystemTime) {
    for entry in fs::read_dir(runs_dir(home)).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|meta| meta.modified()).is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > KEEP));
        if old && matches!(Run::at(entry.path()).supervise(), Ok(Some(_))) { let _ = hangar_core::fs::remove_tree(&entry.path()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order() -> Order {
        Order {
            request: RunRequest {
                id: "b".repeat(32), from: "nb".into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(),
                argv: vec!["cargo".into(), "test".into()], cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), max_wait_secs: None, channel: None, project: None,
            },
            source: Some("/h/b".into()),
        }
    }

    fn running() -> Status { Status { state: RunState::Running, copy: "/c".into(), installed: Vec::new(), measured: None, wrote: None } }

    #[test]
    fn a_dead_supervisor_is_a_failure_and_a_repeated_request_is_the_same_run() {
        let home = tempfile::tempdir().unwrap();
        let run = Run::create(home.path(), &order()).unwrap().unwrap();
        assert!(Run::create(home.path(), &order()).unwrap().is_none());
        assert_eq!(run.status().unwrap().state, RunState::Preparing);
        let alive = run.supervise().unwrap().unwrap();
        run.set_status(&running()).unwrap();
        assert_eq!(run.status().unwrap(), running());
        drop(alive);
        assert!(matches!(run.status().unwrap().state, RunState::Failed { reason: FailReason::LostContact, .. }));
        run.set_status(&Status { state: RunState::Exited { code: 0 }, ..running() }).unwrap();
        assert_eq!(run.status().unwrap().state, RunState::Exited { code: 0 });
    }

    #[test]
    fn the_screen_sees_what_runs_and_when_the_last_one_ended() {
        let home = tempfile::tempdir().unwrap();
        let asked = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        assert_eq!(activity(home.path(), asked).unwrap(), Activity::default());
        let run = Run::create(home.path(), &order()).unwrap().unwrap();
        let date = |name: &str, at| fs::File::options().write(true).open(run.dir().join(name)).unwrap().set_modified(at).unwrap();
        date("order.json", asked);
        let seen = activity(home.path(), asked).unwrap();
        assert_eq!((seen.running[0].command.as_str(), seen.running[0].from.as_str(), seen.running[0].started_at), ("cargo test", "nb", 1_700_000_000.0));
        // Ninguém assumiu: deixa de contar.
        assert!(activity(home.path(), asked + NOT_TAKEN).unwrap().running.is_empty());
        let _alive = run.supervise().unwrap().unwrap();
        run.set_status(&running()).unwrap();
        assert_eq!(activity(home.path(), asked + NOT_TAKEN).unwrap().running.len(), 1);
        run.set_status(&Status { state: RunState::Exited { code: 0 }, ..running() }).unwrap();
        date("status.json", asked + Duration::from_secs(90));
        let after = asked + Duration::from_secs(100);
        assert_eq!(activity(home.path(), after).unwrap(), Activity { running: Vec::new(), last_at: Some(1_700_000_090.0) });
        assert_eq!(activity(home.path(), after + KEEP).unwrap(), Activity::default());
    }

    #[test]
    fn it_stops_when_cancelled_when_the_origin_is_gone_and_after_a_reboot() {
        let home = tempfile::tempdir().unwrap();
        let run = Run::create(home.path(), &order()).unwrap().unwrap();
        fs::write(run.dir().join("contact"), "1000").unwrap();
        assert_eq!(run.stop_reason(1000.0 + crate::EXECUTOR_PATIENCE), None);
        assert_eq!(run.stop_reason(1001.0 + crate::EXECUTOR_PATIENCE), Some(FailReason::LostContact));
        assert_eq!(run.stop_reason(999.0), None);
        assert_eq!(run.stop_reason(5.0), Some(FailReason::LostContact));
        run.cancel().unwrap();
        assert_eq!(run.stop_reason(1000.0), Some(FailReason::Cancelled));
        assert!(crate::ORIGIN_PATIENCE > crate::EXECUTOR_PATIENCE);
    }
}
