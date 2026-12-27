use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

/// O registro precisa sair antes de o systemd encerrar o processo.
const MARGIN: Duration = Duration::from_secs(10);
const SAMPLES: u8 = 10;
const SAMPLE_EVERY: Duration = Duration::from_millis(100);
/// Teto da coleta das pilhas: thread presa no disco só responde ao sinal quando a leitura volta.
const STACKS_DEADLINE: Duration = Duration::from_secs(2);
const STACK_WAIT: Duration = Duration::from_millis(500);
const DEPTH: usize = 48;
/// Quantos quadros vão ao registro (`frame_0` a `frame_7` de `events::CONTEXT`).
const FRAMES: [&str; 8] = ["frame_0", "frame_1", "frame_2", "frame_3", "frame_4", "frame_5", "frame_6", "frame_7"];

/// O último aviso que saiu.
pub struct Beat { started: Instant, last_ms: AtomicU64 }

impl Beat {
    fn new() -> Self { Self { started: Instant::now(), last_ms: AtomicU64::new(0) } }

    pub fn sent(&self) { self.last_ms.store(self.elapsed_ms(), Ordering::Release); }

    fn elapsed_ms(&self) -> u64 { u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX) }
}

/// Onde o servidor estava: a causa fechada e as threads do runtime, primeiro a que deu a causa.
struct Stall { cause: &'static str, threads: Vec<Activity> }

/// Vigia os avisos mandados a cada `every`; o prazo do systemd é o dobro. Termina quando o `Beat` é solto.
pub fn watch(every: Duration) -> Arc<Beat> {
    let limit = (every * 2).saturating_sub(MARGIN).max(every + every / 2);
    watch_with(limit, |silence, stall| {
        let frames = stall.threads.first().map(|thread| thread.frames.clone()).unwrap_or_default();
        let cause = stall.cause;
        // Numa thread própria: a parada pode ser a trava do log ou o disco do diário, e um não pode segurar o outro.
        let diary = std::thread::Builder::new().name("stall-diary".into()).spawn(move || {
            hangar_telemetry_marks::record_health_now("server_stalled", cause, hangar_usage_diary::Severity::Error,
                FRAMES.into_iter().zip(frames).collect());
        });
        if let Err(error) = diary {
            tracing::warn!(code = "server_stall_watch_failed", kind = ?error.kind(), "sem a thread que grava onde o servidor travou");
        }
        tracing::error!(code = "server_stalled", cause = stall.cause, silence_s = silence.as_secs(), threads = ?stall.threads.iter().take(3)
            .map(|thread| format!("running={} disk={} {}", thread.running, thread.disk, thread.frames.join(" "))).collect::<Vec<_>>(),
            "o aviso ao systemd parou de sair; endereços de onde o servidor está");
    })
}

fn watch_with(limit: Duration, record: impl Fn(Duration, Stall) + Send + 'static) -> Arc<Beat> {
    let beat = Arc::new(Beat::new());
    let watched = Arc::downgrade(&beat);
    let step = (limit / 10).min(Duration::from_secs(2));
    let spawned = std::thread::Builder::new().name("watchdog-stall".into()).spawn(move || {
        install_handler();
        let mut reported = None;
        loop {
            std::thread::sleep(step);
            let Some(beat) = watched.upgrade() else { return };
            let last = beat.last_ms.load(Ordering::Acquire);
            let silence = Duration::from_millis(beat.elapsed_ms().saturating_sub(last));
            // Uma vez por parada: o próximo registro espera um aviso novo sair.
            if silence < limit || reported == Some(last) { continue; }
            reported = Some(last);
            record(silence, capture());
        }
    });
    if let Err(error) = spawned {
        tracing::warn!(code = "server_stall_watch_failed", kind = ?error.kind(), "sem a thread que registra onde o servidor trava");
    }
    beat
}

#[derive(Default)]
struct Activity { tid: i32, running: u8, disk: u8, frames: Vec<String> }

impl Activity {
    fn busy(&self) -> u8 { self.running + self.disk }
}

fn capture() -> Stall {
    // Uma leitura por vez: a pilha volta por `STACK`, que é uma só.
    static READING: Mutex<()> = Mutex::new(());
    let _reading = READING.lock().unwrap_or_else(PoisonError::into_inner);
    let mut threads: Vec<Activity> = runtime_threads().into_iter().map(|tid| Activity { tid, ..Default::default() }).collect();
    for _ in 0..SAMPLES {
        for thread in &mut threads {
            match thread_state(thread.tid) {
                Some(b'R') => thread.running += 1,
                Some(b'D') => thread.disk += 1,
                _ => {}
            }
        }
        std::thread::sleep(SAMPLE_EVERY);
    }
    threads.sort_by_key(|thread| std::cmp::Reverse(thread.busy()));
    let cause = match threads.first() {
        Some(top) if top.busy() < SAMPLES / 2 => "all_waiting",
        Some(top) if top.disk > top.running => "thread_disk",
        Some(_) => "thread_running",
        None => "threads_unread",
    };
    let deadline = Instant::now() + STACKS_DEADLINE;
    for thread in &mut threads {
        if Instant::now() >= deadline { break; }
        let Some(frames) = stack_of(thread.tid) else { break };
        thread.frames = frames;
    }
    Stall { cause, threads: by_cause(cause, threads) }
}

/// Com todas esperando, a pilha mais funda é a que parou no meio de uma tarefa: a thread sem trabalho espera na
/// superfície. Fora disso a ordem fica: a mais ocupada que não respondeu sai sem pilha, nunca com a de outra.
fn by_cause(cause: &str, mut threads: Vec<Activity>) -> Vec<Activity> {
    if cause == "all_waiting" { threads.sort_by_key(|thread| std::cmp::Reverse(thread.frames.len())); }
    threads
}

/// As threads do Tokio e a principal; as de índice e de gravação têm nome próprio e não seguram o aviso. As de
/// `spawn_blocking` têm o mesmo nome das que atendem o runtime e entram também.
fn runtime_threads() -> Vec<i32> {
    let main = i32::try_from(std::process::id()).unwrap_or_default();
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else { return Vec::new() };
    tasks.flatten().filter_map(|task| task.file_name().to_str()?.parse().ok()).filter(|tid| {
        *tid == main || std::fs::read_to_string(format!("/proc/self/task/{tid}/comm")).is_ok_and(|name| name.starts_with("tokio-"))
    }).collect()
}

fn thread_state(tid: i32) -> Option<u8> {
    let stat = std::fs::read_to_string(format!("/proc/self/task/{tid}/stat")).ok()?;
    stat.rsplit_once(") ")?.1.bytes().next()
}

/// A thread que deve responder; negativa enquanto ela escreve.
static ASKED: AtomicI32 = AtomicI32::new(0);
static READ: AtomicUsize = AtomicUsize::new(0);
static STACK: [AtomicUsize; DEPTH] = [const { AtomicUsize::new(0) }; DEPTH];

/// Só o que é permitido dentro de um sinal: nada de alocar nem de travar.
extern "C" fn write_stack(_: libc::c_int) {
    // SAFETY: `errno` é da própria thread; `backtrace` escreve no máximo `DEPTH` posições e já foi carregado em `install_handler`.
    unsafe {
        let errno = *libc::__errno_location();
        let tid = libc::syscall(libc::SYS_gettid) as i32;
        if ASKED.compare_exchange(tid, -tid, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            let mut raw = [std::ptr::null_mut::<libc::c_void>(); DEPTH];
            let count = usize::try_from(libc::backtrace(raw.as_mut_ptr(), DEPTH as libc::c_int)).unwrap_or(0);
            for (slot, address) in STACK.iter().zip(&raw[..count]) { slot.store(*address as usize, Ordering::Relaxed); }
            READ.store(count, Ordering::Release);
        }
        *libc::__errno_location() = errno;
    }
}

/// `SIGURG` é ignorado por padrão: sem este tratador, o pedido não faz nada.
fn install_handler() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        // SAFETY: a primeira chamada de `backtrace` carrega a biblioteca que desfaz a pilha, fora do sinal.
        unsafe {
            let mut raw = [std::ptr::null_mut::<libc::c_void>(); 1];
            libc::backtrace(raw.as_mut_ptr(), 1);
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = write_stack as *const () as usize;
            // Na pilha da própria thread: a alternativa do Rust pode ser pequena para o `backtrace`.
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            if libc::sigaction(libc::SIGURG, &action, std::ptr::null_mut()) != 0 {
                tracing::warn!(code = "server_stall_watch_failed", kind = ?std::io::Error::last_os_error().kind(), "sem o sinal que lê onde o servidor trava");
            }
        }
    });
}

/// Os quadros do próprio binário, de cima para baixo; vazio se a thread não atendeu. `None` se ela congelou no meio da
/// escrita: a próxima pilha sairia misturada com a dela.
fn stack_of(tid: i32) -> Option<Vec<String>> {
    READ.store(0, Ordering::Release);
    ASKED.store(tid, Ordering::Release);
    // SAFETY: o sinal vai a uma thread deste processo; thread que já saiu só devolve erro.
    let sent = unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), tid, libc::SIGURG) } == 0;
    let deadline = Instant::now() + STACK_WAIT;
    let mut count = 0;
    while sent && count == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
        count = READ.load(Ordering::Acquire);
    }
    if count == 0 {
        return ASKED.compare_exchange(tid, 0, Ordering::AcqRel, Ordering::Acquire).is_ok().then(Vec::new);
    }
    let own = module_base(write_stack as *const () as usize)?;
    // No topo estão o tratador e a volta do sinal, que é da libc.
    Some(STACK[..count].iter().map(|slot| slot.load(Ordering::Relaxed)).map(|address| (address, module_base(address) == Some(own)))
        .skip_while(|(_, ours)| *ours).filter(|(_, ours)| *ours)
        .map(|(address, _)| format!("hangar-server+0x{:x}", address - own)).collect())
}

fn module_base(address: usize) -> Option<usize> {
    // SAFETY: `dladdr` só consulta a lista de módulos; o endereço não é lido.
    unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        (libc::dladdr(address as *const libc::c_void, &mut info) != 0).then_some(info.dli_fbase as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_blocked_runtime_is_recorded_from_outside() {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).build().unwrap();
        let (sender, stalls) = std::sync::mpsc::channel();
        let beat = watch_with(Duration::from_millis(50), move |silence, stall| { let _ = sender.send((silence, stall)); });
        let release = Arc::new(AtomicBool::new(false));
        let held = release.clone();
        let blocked = runtime.spawn(async move { while !held.load(Ordering::Acquire) { std::hint::spin_loop(); } });
        let (silence, stall) = stalls.recv_timeout(Duration::from_secs(60)).expect("a parada foi registrada com o runtime preso");
        release.store(true, Ordering::Release);
        runtime.block_on(blocked).unwrap();
        assert!(silence >= Duration::from_millis(50));
        assert_eq!(stall.cause, "thread_running");
        let causes = hangar_telemetry::events::HEALTH.iter().find(|health| health.code == "server_stalled").unwrap().causes;
        assert!(causes.contains(&stall.cause));
        let frames = &stall.threads.first().expect("a thread presa").frames;
        assert!(!frames.is_empty());
        for (key, frame) in FRAMES.into_iter().zip(frames) {
            let sent = hangar_telemetry::events::closed(hangar_telemetry::events::CONTEXT, key, frame).unwrap();
            assert!(sent.starts_with("hangar-server:"), "{frame} saiu {sent}");
        }
        drop(beat);
    }

    #[test]
    fn a_busy_thread_that_does_not_answer_is_not_replaced_by_an_idle_one() {
        let threads = || vec![
            Activity { tid: 1, disk: 10, ..Default::default() },
            Activity { tid: 2, frames: vec!["hangar-server+0x1".into()], ..Default::default() },
        ];
        assert_eq!(by_cause("thread_disk", threads())[0].tid, 1);
        assert_eq!(by_cause("all_waiting", threads())[0].tid, 2);
    }

    #[test]
    fn a_stall_is_recorded_once_until_a_new_beat() {
        let (sender, stalls) = std::sync::mpsc::channel();
        let beat = watch_with(Duration::from_millis(50), move |_, _| { let _ = sender.send(()); });
        stalls.recv_timeout(Duration::from_secs(60)).expect("primeira parada");
        beat.sent();
        stalls.recv_timeout(Duration::from_secs(60)).expect("parada depois de um aviso novo");
        // Solto o aviso, a thread termina e fecha o canal: nada ficou repetido no caminho.
        drop(beat);
        assert_eq!(stalls.recv_timeout(Duration::from_secs(60)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    }
}
