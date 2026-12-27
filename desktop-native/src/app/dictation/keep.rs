//! A fala no disco deste computador enquanto a pessoa fala. O arquivo só sai com a mensagem entregue ou com a pessoa apagando:
//! o app que fecha antes disso o acha na abertura seguinte.
use super::wav;
use crate::delivery::SessionKey;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs::File, io::{Seek, SeekFrom, Write}, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}, mpsc::{Receiver, RecvTimeoutError, Sender, channel}}, time::Duration};

/// O que o app fechado no meio da fala perde, no máximo.
const FLUSH: Duration = Duration::from_millis(500);
const LOCK: &str = "lock";

/// De quem é a fala. O áudio cru fica ao lado, no arquivo de mesmo nome.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Record {
    pub(super) server: String,
    pub(super) name: String,
    pub(super) jsonl: String,
    pub(super) life: Option<String>,
    /// O resultado que já entrou no campo: reabrindo, o texto volta com o áudio.
    pub(super) text: Option<Value>,
    /// A transcrição não achou fala: não vai sozinho na mensagem.
    pub(super) silent: bool,
}

impl Record {
    pub(super) fn at(key: &SessionKey, life: Option<String>) -> Self {
        Self { server: key.server.clone(), name: key.name.clone(), jsonl: key.jsonl.clone(), life, ..Self::default() }
    }
    pub(super) fn key(&self) -> SessionKey { SessionKey { server: self.server.clone(), name: self.name.clone(), jsonl: self.jsonl.clone() } }
}

enum Op {
    Start { stem: Arc<Path>, record: Record, pcm: Arc<Mutex<Vec<u8>>>, failed: Arc<AtomicBool> },
    Finish(Arc<Path>),
    Save(Arc<Path>, Record),
    Delete(Arc<Path>),
    Adopt(Keep, Sender<std::io::Result<Adopted>>),
}

/// As falas trazidas e se ainda há outro app aberto.
type Adopted = (Vec<Found>, bool);

/// Uma fala guardada. Soltar não apaga: só `delete`.
#[derive(Clone)]
pub(super) struct Kept { stem: Arc<Path>, record: Arc<Mutex<Record>>, failed: Arc<AtomicBool>, ops: Sender<Op> }

impl Kept {
    pub(super) fn finish(&self) { let _ = self.ops.send(Op::Finish(self.stem.clone())); }
    pub(super) fn delete(&self) { let _ = self.ops.send(Op::Delete(self.stem.clone())); }
    /// O disco recusou alguma parte: a fala inteira está só na memória.
    pub(super) fn failed(&self) -> bool { self.failed.load(Ordering::Relaxed) }
    pub(super) fn record(&self) -> Record { self.record.lock().unwrap().clone() }
    pub(super) fn set(&self, change: impl FnOnce(&mut Record)) {
        let mut record = self.record.lock().unwrap();
        change(&mut record);
        let _ = self.ops.send(Op::Save(self.stem.clone(), record.clone()));
    }
}

/// Fala de uma execução anterior do app, já como WAV.
pub(super) struct Found { pub(super) kept: Kept, pub(super) audio: Vec<u8> }

/// A pasta das falas desta execução. Uma linha só mexe no disco, na ordem dos pedidos: apagar nunca perde para gravar.
#[derive(Clone)]
pub(super) struct Keep { base: PathBuf, own: PathBuf, ops: Sender<Op> }

impl Keep {
    pub(super) fn open(base: PathBuf) -> (Self, std::thread::JoinHandle<()>) {
        let own = base.join(stem());
        let (ops, queue) = channel();
        let worker = std::thread::spawn({ let (base, own) = (base.clone(), own.clone()); move || work(&base, &own, &queue) });
        (Self { base, own, ops }, worker)
    }

    pub(super) fn start(&self, record: Record, pcm: Arc<Mutex<Vec<u8>>>) -> Kept {
        let kept = self.kept(self.own.join(stem()), record.clone());
        let _ = self.ops.send(Op::Start { stem: kept.stem.clone(), record, pcm, failed: kept.failed.clone() });
        kept
    }

    fn kept(&self, stem: PathBuf, record: Record) -> Kept {
        Kept { stem: stem.into(), record: Arc::new(Mutex::new(record)), failed: Default::default(), ops: self.ops.clone() }
    }

    /// Bloqueante. Traz para cá as falas dos apps que já fecharam. `true`: ainda há um aberto (o que se atualiza convive um
    /// instante com o novo), e vale perguntar de novo. Vai pela fila para a pasta daqui já estar travada.
    pub(super) fn adopt(&self) -> std::io::Result<Adopted> {
        let (reply, answer) = channel();
        let _ = self.ops.send(Op::Adopt(self.clone(), reply));
        answer.recv().map_err(std::io::Error::other)?
    }

    fn collect(&self) -> std::io::Result<Adopted> {
        let _gate = gate(&self.base)?;
        let (mut found, mut open) = (Vec::new(), false);
        for dir in std::fs::read_dir(&self.base)?.flatten().map(|entry| entry.path()).filter(|dir| dir.is_dir() && *dir != self.own) {
            // Uma pasta com defeito não segura as falas das outras.
            match self.empty(&dir, &mut found) {
                Ok(busy) => open |= busy,
                Err(error) => crate::log_line(&format!("ditado: fala guardada não pôde ser lida: {error}")),
            }
        }
        found.sort_by(|a, b| a.kept.stem.file_name().cmp(&b.kept.stem.file_name()));
        Ok((found, open))
    }

    /// `true`: o app dono dela ainda está aberto, e nada foi mexido.
    fn empty(&self, dir: &Path, found: &mut Vec<Found>) -> std::io::Result<bool> {
        let lock = private(&dir.join(LOCK), false)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(true),
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
        let mut failed = None;
        for old in std::fs::read_dir(dir)?.flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|ext| ext == "pcm")) {
            match self.take(&old) { Ok(speech) => found.extend(speech), Err(error) => failed = Some(error) }
        }
        drop(lock);
        match failed { Some(error) => Err(error), None => std::fs::remove_dir_all(dir).map(|()| false) }
    }

    /// Só zeros ou nada: não há fala a guardar.
    fn take(&self, old: &Path) -> std::io::Result<Option<Found>> {
        let mut pcm = std::fs::read(old)?;
        pcm.truncate(pcm.len() & !1);
        if pcm.iter().all(|byte| *byte == 0) { return Ok(None); }
        // Registro ilegível: a fala volta mesmo assim, na conversa nova.
        let record: Record = std::fs::read(old.with_extension("json")).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        let stem = self.own.join(old.file_stem().unwrap_or_default());
        save(&stem, &record)?;
        std::fs::rename(old, stem.with_extension("pcm"))?;
        Ok(Some(Found { kept: self.kept(stem, record), audio: wav(&pcm) }))
    }
}

/// Começa pela hora: a ordem dos nomes é a das falas.
fn stem() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |at| at.as_millis());
    format!("{at:015}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Criar a pasta e travá-la são dois passos: sem isto outro app a acharia solta no meio deles.
fn gate(base: &Path) -> std::io::Result<File> {
    let gate = private(&base.join(LOCK), false)?;
    gate.lock()?;
    Ok(gate)
}

fn claim(base: &Path, own: &Path) -> std::io::Result<File> {
    std::fs::create_dir_all(base)?;
    let _gate = gate(base)?;
    std::fs::create_dir_all(own)?;
    let lock = private(&own.join(LOCK), false)?;
    lock.lock()?;
    Ok(lock)
}

/// Só do usuário: é a voz dele.
fn private(path: &Path, empty: bool) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(empty);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
    options.open(path)
}

fn save(stem: &Path, record: &Record) -> std::io::Result<()> {
    let tmp = stem.with_extension("tmp");
    private(&tmp, true)?.write_all(&serde_json::to_vec(record).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, stem.with_extension("json"))
}

/// A gravação em curso e quanto dela já está no disco.
struct Live { stem: Arc<Path>, pcm: Arc<Mutex<Vec<u8>>>, failed: Arc<AtomicBool>, file: Option<File>, written: usize }

impl Live {
    fn flush(&mut self) {
        let fresh = { let pcm = self.pcm.lock().unwrap(); pcm[self.written..].to_vec() };
        if fresh.is_empty() { return; }
        match self.write(&fresh) {
            Ok(()) => self.written += fresh.len(),
            // Tenta de novo na próxima volta, do mesmo ponto: o espaço pode aparecer.
            Err(error) => fail(&self.failed, &error),
        }
    }

    fn write(&mut self, fresh: &[u8]) -> std::io::Result<()> {
        if self.file.is_none() { self.file = Some(private(&self.stem.with_extension("pcm"), true)?); }
        let Some(file) = &mut self.file else { return Ok(()) };
        file.seek(SeekFrom::Start(self.written as u64))?;
        file.write_all(fresh)
    }
}

fn fail(failed: &AtomicBool, error: &std::io::Error) {
    if !failed.swap(true, Ordering::Relaxed) { crate::log_line(&format!("ditado: a fala não foi gravada em disco: {error}")); }
}

fn work(base: &Path, own: &Path, queue: &Receiver<Op>) {
    // A trava dura a vida desta linha. Sem a pasta, cada gravação diz a própria falha.
    let _claimed = claim(base, own).inspect_err(|error| crate::log_line(&format!("ditado: sem pasta para guardar a fala: {error}")));
    let mut live: Option<Live> = None;
    loop {
        let op = if live.is_some() {
            match queue.recv_timeout(FLUSH) { Ok(op) => Some(op), Err(RecvTimeoutError::Timeout) => None, Err(RecvTimeoutError::Disconnected) => break }
        } else { match queue.recv() { Ok(op) => Some(op), Err(_) => break } };
        match op {
            Some(Op::Start { stem, record, pcm, failed }) => {
                if let Some(mut before) = live.take() { before.flush(); }
                if let Err(error) = save(&stem, &record) { fail(&failed, &error); }
                live = Some(Live { stem, pcm, failed, file: None, written: 0 });
            }
            Some(Op::Finish(stem)) => if let Some(mut done) = live.take_if(|live| live.stem == stem) {
                done.flush();
                if let Some(Err(error)) = done.file.as_ref().map(File::sync_data) { fail(&done.failed, &error); }
            },
            Some(Op::Save(stem, record)) => if let Err(error) = save(&stem, &record) {
                crate::log_line(&format!("ditado: o registro da fala não foi gravado: {error}"));
            },
            Some(Op::Delete(stem)) => {
                drop(live.take_if(|live| live.stem == stem));
                for ext in ["pcm", "json"] {
                    if let Err(error) = std::fs::remove_file(stem.with_extension(ext)) && error.kind() != std::io::ErrorKind::NotFound {
                        crate::log_line(&format!("ditado: a fala não foi apagada do disco: {error}"));
                    }
                }
            }
            Some(Op::Adopt(keep, reply)) => { let _ = reply.send(keep.collect()); }
            None => {}
        }
        if let Some(live) = &mut live { live.flush(); }
    }
    if let Some(mut live) = live { live.flush(); }
}

#[cfg(test)]
mod tests {
    use super::{Keep, Record};
    use crate::delivery::SessionKey;
    use std::sync::{Arc, Mutex};

    fn record(name: &str) -> Record {
        Record::at(&SessionKey { server: "http://m/".into(), name: name.into(), jsonl: "/a.jsonl".into() }, Some("k:1".into()))
    }

    /// O app fechado: a linha do disco acaba com o último dono do canal.
    fn quit(keep: Keep, worker: std::thread::JoinHandle<()>) { drop(keep); worker.join().unwrap(); }

    #[test]
    fn speech_of_an_app_that_closed_while_recording_comes_back() {
        let base = tempfile::tempdir().unwrap();
        let (keep, worker) = Keep::open(base.path().into());
        drop(keep.start(record("x"), Arc::new(Mutex::new(vec![1, 2, 3, 4, 5]))));
        quit(keep, worker);
        let (next, worker) = Keep::open(base.path().into());
        let (found, open) = next.adopt().unwrap();
        assert!(!open);
        assert_eq!(found.iter().map(|f| (f.kept.record(), f.audio[44..].to_vec())).collect::<Vec<_>>(), [(record("x"), vec![1, 2, 3, 4])]);
        // Achada e não resolvida: a abertura seguinte a acha de novo.
        drop(found);
        quit(next, worker);
        let (last, worker) = Keep::open(base.path().into());
        let found = last.adopt().unwrap().0;
        assert_eq!(found.len(), 1);
        found[0].kept.delete();
        drop(found);
        quit(last, worker);
        let (after, worker) = Keep::open(base.path().into());
        assert!(after.adopt().unwrap().0.is_empty(), "apagada não volta");
        quit(after, worker);
    }

    #[test]
    fn text_already_in_the_field_comes_back_with_its_audio() {
        let base = tempfile::tempdir().unwrap();
        let (keep, worker) = Keep::open(base.path().into());
        let kept = keep.start(record("x"), Arc::new(Mutex::new(vec![1, 2])));
        kept.finish();
        kept.set(|record| record.text = Some(serde_json::json!({"text": "oi"})));
        drop(kept);
        quit(keep, worker);
        let (next, worker) = Keep::open(base.path().into());
        let found = next.adopt().unwrap().0;
        assert_eq!(found[0].kept.record().text.unwrap()["text"], "oi");
        drop(found);
        quit(next, worker);
    }

    #[test]
    fn speech_of_an_app_still_open_stays_with_it_and_silence_is_not_kept() {
        let base = tempfile::tempdir().unwrap();
        let (old, old_worker) = Keep::open(base.path().into());
        drop(old.start(record("x"), Arc::new(Mutex::new(vec![7, 7]))));
        drop(old.start(record("mudo"), Arc::new(Mutex::new(vec![0; 8]))));
        assert!(old.adopt().unwrap().0.is_empty());
        let (new, new_worker) = Keep::open(base.path().into());
        let (found, open) = new.adopt().unwrap();
        assert!(found.is_empty() && open, "a do app aberto não muda de mão");
        quit(old, old_worker);
        let (found, open) = new.adopt().unwrap();
        assert_eq!((found.iter().map(|f| f.kept.record().name).collect::<Vec<_>>(), open), (vec!["x".to_owned()], false));
        drop(found);
        quit(new, new_worker);
    }

    #[test]
    fn disk_that_refuses_the_speech_says_so_and_leaves_the_memory_alone() {
        let base = tempfile::tempdir().unwrap();
        let blocked = base.path().join("arquivo");
        std::fs::write(&blocked, b"").unwrap();
        let (keep, worker) = Keep::open(blocked);
        let pcm = Arc::new(Mutex::new(vec![1, 2]));
        let kept = keep.start(record("x"), pcm.clone());
        let failed = kept.failed.clone();
        drop(kept);
        quit(keep, worker);
        assert!(failed.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(*pcm.lock().unwrap(), [1, 2]);
    }
}
