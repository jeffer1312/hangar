// crates/hangar-server/src/search/watch.rs
//! Produtor do índice: 1ª passada depois da subida, depois uma passada a cada rajada de escrita em
//! `*.jsonl` das contas (observador de arquivos), relendo o catálogo a cada passada. Observador que
//! não sobe ou cai vai ao diário, e a busca volta a disparar passada quando o índice está velho.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use notify::event::ModifyKind;

use super::Index;

pub(super) enum Wake {
    /// Pasta nova, rename/remoção, fila de eventos estourada ou catálogo mudado: pede varredura completa.
    Changed,
    /// Escrita em arquivos `.jsonl` específicos: permite atualização incremental sem varrer tudo.
    Paths(Vec<PathBuf>),
    /// Uma passada que o produtor não fez terminou: refazer o observador se as contas mudaram.
    Rewatch,
    /// O banco corrompido foi descartado: refazer já, também durante a espera da 1ª passada.
    Rebuild,
    Failed(String),
    Stop,
}

/// Teto de caminhos distintos numa única rajada incremental antes de cair para varredura completa.
const MAX_INCREMENTAL_PATHS: usize = 256;

enum Pass {
    None,
    Full,
    Paths(Vec<PathBuf>),
}

pub(super) type Targets = Vec<(PathBuf, RecursiveMode)>;

/// O produtor ligado; soltá-lo para a thread e o observador.
pub struct Producer {
    tx: Sender<Wake>,
    thread: Option<std::thread::JoinHandle<()>>,
    index: Index,
    /// Desconecta quando a thread acaba, por qualquer saída.
    done: Receiver<()>,
}

/// O desligamento do servidor não espera mais que isto por um arquivo grande no meio da passada.
const STOP_WAIT: Duration = Duration::from_secs(2);

impl Drop for Producer {
    fn drop(&mut self) {
        let stopping = &self.index.inner.stopping;
        stopping.store(true, Ordering::Release);
        let _ = self.tx.send(Wake::Stop);
        // Thread que não acabou no prazo fica solta: a transação do arquivo dela não chega ao banco.
        if self.done.recv_timeout(STOP_WAIT) == Err(RecvTimeoutError::Timeout) {
            return;
        }
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
        stopping.store(false, Ordering::Release);
        self.index.clear_readers();
    }
}

pub(super) fn spawn(index: Index) -> Producer {
    let (tx, rx) = mpsc::channel();
    let (done_tx, done) = mpsc::channel::<()>();
    *index.inner.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(tx.clone());
    let events = tx.clone();
    let producer_index = index.clone();
    let thread = std::thread::Builder::new().name("busca-indice".into()).spawn(move || {
        let _done = done_tx;
        run(index, events, rx)
    }).expect("thread do índice da busca");
    Producer { tx, thread: Some(thread), index: producer_index, done }
}

/// Espera antes da tentativa `attempt` (0 = a 1ª nova) de abrir o banco: `base`, o dobro, o quádruplo
/// e depois dez vezes `base` (30 s, 1 min, 2 min, 5 min).
pub(super) fn reopen_wait(base: Duration, attempt: u32) -> Duration {
    if attempt < 3 { base * (1 << attempt) } else { base * 10 }
}

#[derive(PartialEq)]
enum Rest { Stop, Woken, Elapsed }

/// Espera `wait` ouvindo o canal. A reconstrução por corrupção sempre encerra a espera; `woken`: um
/// aviso de passada ou de escrita também (outra passada pode ter aberto o banco).
fn rest(rx: &Receiver<Wake>, wait: Duration, woken: bool) -> Rest {
    let deadline = Instant::now() + wait;
    while let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
        match rx.recv_timeout(left) {
            Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => return Rest::Stop,
            Ok(Wake::Rebuild) => return Rest::Woken,
            Ok(Wake::Rewatch | Wake::Changed | Wake::Paths(_)) if woken => return Rest::Woken,
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => break,
        }
    }
    Rest::Elapsed
}

/// Descarta os avisos já na fila; `false` = um deles pedia para parar.
fn drain(rx: &Receiver<Wake>) -> bool {
    loop {
        match rx.try_recv() {
            Ok(Wake::Stop) | Err(TryRecvError::Disconnected) => return false,
            Ok(_) => {}
            Err(TryRecvError::Empty) => return true,
        }
    }
}

/// Saída da thread, normal ou por pânico: sem produtor, a busca volta a disparar passada.
struct Alive(Index);

impl Drop for Alive {
    fn drop(&mut self) {
        let inner = &self.0.inner;
        inner.watch_ok.store(false, Ordering::Release);
        *inner.watched.lock().unwrap_or_else(PoisonError::into_inner) = None;
        *inner.wake.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if std::thread::panicking() {
            tracing::error!("produtor do índice da busca caiu");
            (inner.report)("busca.produtor_caiu", "a thread do índice parou com pânico".into());
        }
    }
}

/// Estado do observador, só da thread do produtor.
#[derive(Default)]
struct Watch {
    watcher: Option<RecommendedWatcher>,
    /// Pastas para as quais o estado atual foi montado; `None` = refazer na próxima chance.
    built_for: Option<Targets>,
    /// A queda já foi ao diário: só a mudança de estado é registrada.
    reported: bool,
}

fn run(index: Index, tx: Sender<Wake>, rx: Receiver<Wake>) {
    let _alive = Alive(index.clone());
    let mut attempt = 0;
    // Rajada de avisos com o banco fechado não vira laço: uma saída antecipada até a próxima espera inteira.
    let mut early = true;
    while let Err(e) = index.open_now() {
        // Sem índice a busca varre o disco a cada pedido: fica no diário exportável, não só no log.
        tracing::debug!(error = %e, attempt, "busca: índice ainda não abre");
        index.report_once("busca.indice_indisponivel", "", || e.to_string());
        if !drain(&rx) {
            return;
        }
        match rest(&rx, reopen_wait(index.inner.timing.reopen, attempt), early) {
            Rest::Stop => return,
            Rest::Woken => early = false,
            Rest::Elapsed => early = true,
        }
        attempt = attempt.saturating_add(1);
    }
    index.recovered("busca.indice_indisponivel", "");
    if rest(&rx, index.inner.timing.first_pass, false) == Rest::Stop {
        return;
    }
    let mut watch = Watch::default();
    let mut next_pass = Pass::Full;
    // Passada que falhou deixa arquivos fora do índice; a incremental seguinte não os veria.
    let mut owe_full = false;
    loop {
        // O observador nasce antes da passada: escrita feita durante ela não se perde.
        let before = watch.built_for.clone();
        rewatch(&index, &tx, &mut watch);
        // Catálogo mudou desde a última passada: só a completa tira a conta que saiu e lê a que entrou.
        if matches!(next_pass, Pass::Paths(_)) && (owe_full || (watch.built_for.is_some() && watch.built_for != before)) {
            next_pass = Pass::Full;
        }
        let result = match next_pass {
            Pass::None => None,
            Pass::Full => Some(index.update()),
            Pass::Paths(paths) => Some(index.update_paths(&paths)),
        };
        if let Some(result) = result {
            owe_full = result.is_err();
            if let Err(e) = result {
                tracing::warn!(error = %e, "passada do índice da busca falhou");
            }
            let used = watch.built_for.clone();
            rewatch(&index, &tx, &mut watch);
            // Conta que entrou no catálogo durante a passada: os arquivos dela ficaram fora, e o
            // observador novo só vê escrita futura.
            if watch.built_for.is_some() && watch.built_for != used {
                next_pass = Pass::Full;
                continue;
            }
        }
        next_pass = loop {
            match rx.recv() {
                Ok(Wake::Changed) => match settle(&index, &rx, &mut watch, None) {
                    Some(pass) => break pass,
                    None => return,
                },
                Ok(Wake::Paths(paths)) => match settle(&index, &rx, &mut watch, Some(paths)) {
                    Some(pass) => break pass,
                    None => return,
                },
                Ok(Wake::Rebuild) => break Pass::Full,
                Ok(Wake::Rewatch) => break Pass::None,
                Ok(Wake::Failed(detail)) => down(&index, &mut watch, detail),
                Ok(Wake::Stop) | Err(_) => return,
            }
        };
    }
}

/// Espera a calma depois do último evento; rajada sem fim passa mesmo assim depois de dez esperas.
/// `None` = pediram para parar. `initial = None` indica que já precisa de varredura completa.
fn settle(index: &Index, rx: &Receiver<Wake>, watch: &mut Watch, initial: Option<Vec<PathBuf>>) -> Option<Pass> {
    let debounce = index.inner.timing.debounce;
    let deadline = Instant::now() + debounce * 10;
    let mut full = initial.is_none();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(first) = initial {
        for p in first {
            if seen.insert(p.clone()) { paths.push(p); }
        }
        if paths.len() > MAX_INCREMENTAL_PATHS { full = true; }
    }
    loop {
        match rx.recv_timeout(debounce) {
            Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => return None,
            Ok(Wake::Failed(detail)) => down(index, watch, detail),
            Ok(wake) => {
                match wake {
                    Wake::Paths(more) if !full => {
                        for p in more {
                            if seen.insert(p.clone()) { paths.push(p); }
                        }
                        if paths.len() > MAX_INCREMENTAL_PATHS { full = true; }
                    }
                    Wake::Changed | Wake::Rebuild => full = true,
                    Wake::Paths(_) | Wake::Rewatch | Wake::Failed(_) | Wake::Stop => {}
                }
                if Instant::now() >= deadline {
                    return Some(if full { Pass::Full } else { Pass::Paths(paths) });
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                return Some(if full { Pass::Full } else { Pass::Paths(paths) });
            }
        }
    }
}

fn mark_down(index: &Index, watch: &mut Watch, detail: String, what: &'static str) {
    watch.watcher = None;
    watch.built_for = None;
    index.inner.watch_ok.store(false, Ordering::Release);
    *index.inner.watched.lock().unwrap_or_else(PoisonError::into_inner) = None;
    if !watch.reported {
        watch.reported = true;
        tracing::warn!(detail = %detail, "{what}");
        (index.inner.report)("busca.observador_falhou", detail);
    }
}

fn down(index: &Index, watch: &mut Watch, detail: String) {
    mark_down(index, watch, detail, "busca: observador de arquivos caiu");
}

/// `projects` de cada conta, recursivo; conta ainda sem `projects` vigia a própria pasta até ele nascer.
/// `None`: catálogo ilegível agora.
pub(super) fn targets(index: &Index) -> Option<Targets> {
    let mut out: Targets = Vec::new();
    for account in (index.inner.accounts)().ok()? {
        let target = if account.projects.is_dir() {
            (account.projects, RecursiveMode::Recursive)
        } else if account.dir.is_dir() {
            (account.dir, RecursiveMode::NonRecursive)
        } else {
            continue;
        };
        if !out.contains(&target) { out.push(target); }
    }
    // Raiz de agente ainda inexistente: vigia a pasta de cima até ela nascer, como `projects`.
    for root in index.agents().map(|agents| super::agents::roots(&agents.env)).unwrap_or_default() {
        let target = if root.is_dir() {
            (root, RecursiveMode::Recursive)
        } else if let Some(parent) = root.parent().filter(|p| p.is_dir()) {
            (parent.to_owned(), RecursiveMode::NonRecursive)
        } else {
            continue;
        };
        if !out.contains(&target) { out.push(target); }
    }
    // A fase da transferência libera o rollout para a busca; a pasta só existe depois da primeira troca.
    if let Some(transfers) = index.agents().map(|agents| agents.env.home.join(".hangar").join("conversation-transfers")).filter(|d| d.is_dir()) {
        let target = (transfers, RecursiveMode::NonRecursive);
        if !out.contains(&target) { out.push(target); }
    }
    Some(out)
}

/// Link em laço dentro da árvore: a pasta real já é vigiada. Outra subpasta sem vigia (permissão, falta de recurso)
/// é um buraco na cobertura e derruba o observador, para a busca voltar a disparar passada.
pub(super) fn is_link_loop(error: &notify::Error, roots: &Targets) -> bool {
    matches!(error.kind, notify::ErrorKind::Generic(_))
        && !error.paths.is_empty()
        && error.paths.iter().all(|path| roots.iter().all(|(root, _)| root != path))
}

/// O que um evento do observador pede ao produtor.
pub(super) fn wakes(event: &notify::Result<notify::Event>) -> Option<Wake> {
    let e = match event {
        Ok(e) => e,
        Err(e) => return Some(Wake::Failed(e.to_string())),
    };
    // Fila de eventos estourada: o que mudou se perdeu, só uma passada sabe.
    if e.need_rescan() {
        return Some(Wake::Changed);
    }
    // O notify assina abrir e fechar: a leitura do próprio índice acordaria sem fim.
    if e.kind.is_access() {
        return None;
    }
    // Pasta nova (de projeto): o arquivo criado logo dentro dela pode chegar antes do observador dela.
    let folder = matches!(e.kind, EventKind::Create(_)) && e.paths.iter().any(|p| p.is_dir());
    // `projects` ou índices auxiliares de agentes (Kimi/Antigravity) pedem varredura completa.
    let full_marker = e.paths.iter().any(|p| {
        p.file_name().is_some_and(|n| n == "projects" || n == "session_index.jsonl" || n == "history.jsonl")
    });
    // Registro de transferência mudou de fase: o rollout que esperava `complete` não é escrito de novo.
    let transfer = e.paths.iter().any(|p| p.parent().and_then(|d| d.file_name()).is_some_and(|n| n == "conversation-transfers"));
    if folder || full_marker || transfer {
        return Some(Wake::Changed);
    }
    let jsonl_paths: Vec<PathBuf> = e.paths.iter()
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl") && !p.is_dir())
        .cloned()
        .collect();
    if jsonl_paths.is_empty() {
        return None;
    }
    // Rename ou remoção de transcript cai em varredura completa para limpar entradas antigas com segurança.
    if matches!(e.kind, EventKind::Modify(ModifyKind::Name(_)) | EventKind::Remove(_)) {
        return Some(Wake::Changed);
    }
    Some(Wake::Paths(jsonl_paths))
}

fn rewatch(index: &Index, tx: &Sender<Wake>, watch: &mut Watch) {
    let Some(wanted) = targets(index) else { return };
    if watch.built_for.as_ref() == Some(&wanted) {
        return;
    }
    watch.watcher = None;
    let (events, roots) = (tx.clone(), wanted.clone());
    let records = index.agents().map(|agents| agents.records.clone());
    // O notify avisa a subpasta que falhou pelo callback e ainda assim devolve `Ok` no `watch`.
    let missed: Arc<Mutex<Option<String>>> = Arc::default();
    let first_missed = missed.clone();
    let built = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Err(error) = &event {
            if is_link_loop(error, &roots) { return; }
            first_missed.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(|| error.to_string());
        }
        if let Some(wake) = wakes(&event) {
            if let (Wake::Paths(paths), Some(records)) = (&wake, &records) { records.transcripts_changed(paths); }
            let _ = events.send(wake);
        }
    });
    let result = built.and_then(|mut w| {
        for (path, mode) in &wanted {
            w.watch(path, *mode)?;
        }
        if let Some(detail) = missed.lock().unwrap_or_else(PoisonError::into_inner).take() {
            return Err(notify::Error::generic(&detail));
        }
        Ok(w)
    });
    match result {
        Ok(w) => {
            // Sem pasta vigiada não há observador: a busca segue disparando passada.
            let up = !wanted.is_empty();
            watch.watcher = up.then_some(w);
            watch.built_for = Some(wanted.clone());
            *index.inner.watched.lock().unwrap_or_else(PoisonError::into_inner) = Some(wanted);
            index.inner.watch_ok.store(up, Ordering::Release);
            if up { watch.reported = false; }
        }
        Err(e) => mark_down(index, watch, e.to_string(), "busca: observador de arquivos não subiu"),
    }
}
