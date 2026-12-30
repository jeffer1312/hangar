//! Contenção por comando; nenhuma posse volta enquanto houver auxiliar escritor.
use std::{io,time::Duration};
use tokio::process::{Child,Command};

/// Autoridade do servidor que nenhum programa auxiliar (CLI de conta, ffmpeg) deve herdar.
pub const PRIVATE_ENV_KEYS: [&str; 6] = ["HANGAR_INTERNAL_SECRET", "CP_AUTH_TOKEN", "HANGAR_RUNTIME_INSTANCE", "HANGAR_AUTH_CONTEXT", "HANGAR_PLUGIN_TOKEN",
    "HANGAR_SERVER_LISTEN"];

/// Do servidor: nunca para o pane, nem para o cliente que pode subir o servidor tmux.
pub const SERVER_SECRETS: [&str; 4] = ["CP_AUTH_TOKEN", "HANGAR_INTERNAL_SECRET", "HANGAR_RUNTIME_INSTANCE", "HANGAR_AUTH_CONTEXT"];

pub fn child_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    // O multiplexador e o clipboard não recebem a autoridade privada do servidor.
    for name in SERVER_SECRETS { command.env_remove(name); }
    #[cfg(unix)]
    if let Some(home) = home_cwd() { command.current_dir(home).env("PWD", home); }
    command
}
/// O servidor tmux herda a pasta de quem o sobe e nunca sai dela: pasta de worktree apagada faz
/// todo pane novo nascer nela, ignorando o `-c`. No psmux o pane herda essa pasta, então fica.
#[cfg(unix)]
fn home_cwd() -> Option<&'static std::path::Path> {
    static HOME: std::sync::LazyLock<Option<std::path::PathBuf>> =
        std::sync::LazyLock::new(|| std::env::home_dir().filter(|home| home.is_dir()));
    HOME.as_deref()
}

/// Linux: o filho recebe SIGKILL quando o servidor morre, mesmo sem limpeza. Vale só para o filho
/// direto; a árvore inteira sai pelo `finish`. No Windows quem leva o filho junto é o Job do `CommandTree`.
pub fn die_with_parent(command: &mut Command) { die_with_parent_std(command.as_std_mut()) }

/// O mesmo `die_with_parent`, para quem abre o filho pelo `std::process::Command`. O sinal segue a thread que
/// abriu o filho: aberto numa thread que termina antes (`spawn_blocking`), ele morre junto.
#[cfg(target_os = "linux")]
pub fn die_with_parent_std(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: entre o fork e o exec só há chamadas que o fork permite.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) != 0 {
                return Err(io::Error::last_os_error());
            }
            // Pai morto antes do `prctl`: o sinal nunca viria.
            if libc::getppid() != parent { return Err(io::Error::from_raw_os_error(libc::ESRCH)); }
            Ok(())
        });
    }
}
#[cfg(not(target_os = "linux"))]
pub fn die_with_parent_std(_command: &mut std::process::Command) {}

/// Permissão de execução para o usuário do processo, como `os.access(path, os.X_OK)`.
#[cfg(unix)]
pub fn can_execute(path: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| {
        // SAFETY: a CString mantém o caminho terminado em NUL vivo durante a chamada.
        (unsafe { libc::access(path.as_ptr(), libc::X_OK) }) == 0
    })
}

/// Código de saída como o `returncode` do Python: morto por sinal é o número do sinal, negativo.
pub fn exit_code(status: std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.code().or_else(|| status.signal().map(|signal| -signal))
    }
    #[cfg(not(unix))]
    {
        status.code()
    }
}

pub trait OwnedTree: Send {
    fn terminate(&mut self)->io::Result<()>;
    fn active(&mut self)->io::Result<bool>;
}

pub async fn finish(tree:&mut impl OwnedTree) {finish_after(tree,Duration::from_secs(5)).await}
// Sinal aceito sem a árvore acabar (estado D) não libera a posse; só passa a ficar visível.
async fn finish_after(tree:&mut impl OwnedTree,stuck_after:Duration) {
    let started=tokio::time::Instant::now();let mut warned=false;
    // No Linux a conferência varre o /proc inteiro: o worker passa as outras tarefas adiante antes.
    let multi=tokio::runtime::Handle::current().runtime_flavor()==tokio::runtime::RuntimeFlavor::MultiThread;
    loop {
        let active=if multi {tokio::task::block_in_place(||tree.active())} else {tree.active()};
        match active {
            Ok(false)=>return,
            Ok(true)=>if let Err(error)=tree.terminate(){report(&error);},
            Err(error)=>report(&error),
        }
        if !warned && started.elapsed()>=stuck_after {
            warned=true;
            if crate::warn_limit::allow(None,"command_tree_stuck") {
                tracing::warn!(code="command_tree_stuck",waited_ms=stuck_after.as_millis() as u64,reason="auxiliares não terminaram após o sinal; posse conservada");
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Espera o líder sair sem recolhê-lo: o zumbi segura o número do grupo até o `finish`.
#[cfg(any(target_os="linux",target_os="macos"))]
pub async fn leader_exited(child:&mut Child)->io::Result<()> {
    unsafe extern "C" {fn waitid(idtype:i32,id:u32,info:*mut u64,options:i32)->i32;}
    const P_PID:i32=1;const WEXITED:i32=4;
    #[cfg(target_os="linux")] const WNOWAIT:i32=0x0100_0000;
    #[cfg(target_os="macos")] const WNOWAIT:i32=0x20;
    let pid=child.id().ok_or_else(||io::Error::other("auxiliar sem identidade"))?;
    tokio::task::spawn_blocking(move || {
        let mut info=[0u64;32];
        loop {
            if unsafe {waitid(P_PID,pid,info.as_mut_ptr(),WEXITED|WNOWAIT)}==0 {return Ok(());}
            let error=io::Error::last_os_error();
            if error.kind()!=io::ErrorKind::Interrupted {return Err(error);}
        }
    }).await.map_err(io::Error::other)?
}
// Windows: o Job não depende do número do processo; demais Unix ficam com a espera comum.
#[cfg(not(any(target_os="linux",target_os="macos")))]
pub async fn leader_exited(child:&mut Child)->io::Result<()> {child.wait().await.map(|_|())}
fn report(error:&io::Error) {
    if crate::warn_limit::allow(None,"command_tree_cleanup") {
        tracing::warn!(code="command_tree_cleanup",io_kind=?error.kind(),os_error=?error.raw_os_error(),reason="fim dos auxiliares ainda sem prova; posse conservada");
    }
}

#[cfg(unix)]
pub struct CommandTree {group:i32}
#[cfg(unix)]
impl CommandTree {
    pub fn configure(command:&mut Command)->io::Result<Self> {command.process_group(0);Ok(Self {group:0})}
    pub fn configure_detached(command:&mut Command)->io::Result<Self> {Self::configure(command)}
    /// Como `configure`, e sem terminal: nem o programa nem o que ele abrir pergunta algo em `/dev/tty`.
    pub fn configure_without_terminal(command:&mut Command)->io::Result<Self> {
        // SAFETY: `setsid` é async-signal-safe e não aloca.
        unsafe {command.pre_exec(||if libc::setsid()<0 {Err(io::Error::last_os_error())} else {Ok(())});}
        Ok(Self {group:0})
    }
    pub fn attach(&mut self,child:&Child)->io::Result<()> {
        self.group=child.id().ok_or_else(||io::Error::other("auxiliar sem identidade"))? as i32;Ok(())
    }
}
#[cfg(unix)]
impl OwnedTree for CommandTree {
    fn terminate(&mut self)->io::Result<()> {
        unsafe extern "C" {fn kill(pid:i32,signal:i32)->i32;}
        if self.group<=0 {return Err(io::Error::other("grupo auxiliar inválido"));}
        if unsafe {kill(-self.group,9)}==0 {return Ok(());}
        let error=io::Error::last_os_error();if error.raw_os_error()==Some(3){Ok(())}else{Err(error)}
    }
    fn active(&mut self)->io::Result<bool> {group_active(self.group)}
}
#[cfg(target_os="linux")]
fn group_active(group:i32)->io::Result<bool> {
    for entry in std::fs::read_dir("/proc")? {
        let entry=entry?;if entry.file_name().to_string_lossy().parse::<u32>().is_err(){continue;}
        let value=match std::fs::read(entry.path().join("stat")) {
            Ok(value)=>value,Err(error) if crate::process::vanished(&error)=>continue,Err(error)=>return Err(error),
        };
        let end=value.iter().rposition(|byte|*byte==b')').ok_or_else(||io::Error::other("identidade do auxiliar ilegível"))?;
        let tail=std::str::from_utf8(&value[end+1..]).map_err(|_|io::Error::other("grupo auxiliar ilegível"))?;
        let fields:Vec<_>=tail.split_whitespace().collect();
        let pgid=fields.get(2).and_then(|value|value.parse::<i32>().ok()).ok_or_else(||io::Error::other("grupo auxiliar ilegível"))?;
        if pgid==group && !matches!(fields.first().copied(),Some("Z"|"X"|"x")){return Ok(true);}
    }
    Ok(false)
}
#[cfg(all(unix,not(target_os="linux")))]
fn group_active(group:i32)->io::Result<bool> {
    let output=std::process::Command::new("/bin/ps").args(["-axo","pid=,pgid=,stat="]).output()?;
    if !output.status.success(){return Err(io::Error::other("lista de auxiliares indisponível"));}
    let text=std::str::from_utf8(&output.stdout).map_err(|_|io::Error::other("lista de auxiliares ilegível"))?;
    for line in text.lines() {
        let fields:Vec<_>=line.split_whitespace().collect();
        let pgid=fields.get(1).and_then(|value|value.parse::<i32>().ok()).ok_or_else(||io::Error::other("grupo auxiliar ilegível"))?;
        if pgid==group && !fields.get(2).is_some_and(|status|status.starts_with('Z')) {return Ok(true);}
    }
    Ok(false)
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::c_void;
    type Handle=*mut c_void;
    #[repr(C)]#[derive(Default)]struct Basic {user:i64,kernel:i64,flags:u32,min_ws:usize,max_ws:usize,limit:u32,affinity:usize,priority:u32,scheduling:u32}
    #[repr(C)]#[derive(Default)]struct Extended {basic:Basic,io:[u64;6],process_memory:usize,job_memory:usize,peak_process:usize,peak_job:usize}
    #[repr(C)]#[derive(Default)]struct Accounting {times:[i64;4],faults:u32,total:u32,active:u32,terminated:u32}
    #[repr(C)]#[derive(Default)]struct ThreadEntry {size:u32,usage:u32,id:u32,owner:u32,base:i32,delta:i32,flags:u32}
    #[link(name="kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes:*mut c_void,name:*const u16)->Handle;
        fn SetInformationJobObject(job:Handle,class:i32,data:*const c_void,size:u32)->i32;
        fn AssignProcessToJobObject(job:Handle,process:Handle)->i32;
        fn TerminateJobObject(job:Handle,code:u32)->i32;
        fn QueryInformationJobObject(job:Handle,class:i32,data:*mut c_void,size:u32,length:*mut u32)->i32;
        fn TerminateProcess(process:Handle,code:u32)->i32;
        fn WaitForSingleObject(handle:Handle,millis:u32)->u32;
        fn CreateToolhelp32Snapshot(flags:u32,pid:u32)->Handle;
        fn Thread32First(snapshot:Handle,entry:*mut ThreadEntry)->i32;
        fn Thread32Next(snapshot:Handle,entry:*mut ThreadEntry)->i32;
        fn OpenThread(access:u32,inherit:i32,id:u32)->Handle;
        fn ResumeThread(thread:Handle)->u32;
        fn CloseHandle(handle:Handle)->i32;
    }
    fn check(value:i32)->io::Result<()> {if value==0{Err(io::Error::last_os_error())}else{Ok(())}}
    struct Resource(Handle);
    impl Drop for Resource {fn drop(&mut self){if let Err(error)=check(unsafe {CloseHandle(self.0)}){report(&error);}}}
    pub struct CommandTree {job:Resource,process:Handle,assigned:bool}
    unsafe impl Send for CommandTree {}
    impl CommandTree {
        pub fn configure(command:&mut Command)->io::Result<Self> {
            command.creation_flags(0x00000004 | 0x08000000);
            Self::create(true)
        }
        /// A conclusão normal conserva auxiliares; prazo e cancelamento terminam o Job explicitamente.
        pub fn configure_detached(command: &mut Command) -> io::Result<Self> {
            command.creation_flags(0x00000004 | 0x08000000);
            Self::create(false)
        }
        /// O `CREATE_NO_WINDOW` do `configure` já deixa o programa sem console da pessoa.
        pub fn configure_without_terminal(command:&mut Command)->io::Result<Self> {Self::configure(command)}
        pub fn configure_std(command: &mut std::process::Command) -> io::Result<Self> {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x00000004 | 0x08000000);
            Self::create(false)
        }
        fn create(kill_on_close: bool) -> io::Result<Self> {
            let handle=unsafe {CreateJobObjectW(std::ptr::null_mut(),std::ptr::null())};
            if handle.is_null(){return Err(io::Error::last_os_error());}
            let job=Resource(handle);let mut limits=Extended::default();limits.basic.flags=if kill_on_close {0x2000} else {0};
            check(unsafe {SetInformationJobObject(handle,9,&limits as *const _ as _,std::mem::size_of::<Extended>() as u32)})?;
            Ok(Self {job,process:std::ptr::null_mut(),assigned:false})
        }
        pub fn attach(&mut self,child:&Child)->io::Result<()> {
            self.attach_handle(child.raw_handle().ok_or_else(||io::Error::other("auxiliar sem handle"))? as Handle, child.id())
        }
        pub fn attach_std(&mut self, child: &std::process::Child) -> io::Result<()> {
            use std::os::windows::io::AsRawHandle;
            self.attach_handle(child.as_raw_handle(), Some(child.id()))
        }
        fn attach_handle(&mut self, handle: Handle, pid: Option<u32>) -> io::Result<()> {
            self.process=handle;
            check(unsafe {AssignProcessToJobObject(self.job.0,self.process)})?;self.assigned=true;
            let snapshot=unsafe {CreateToolhelp32Snapshot(0x4,0)};
            if snapshot as usize==usize::MAX {return Err(io::Error::last_os_error());}
            let snapshot=Resource(snapshot);let mut entry=ThreadEntry {size:std::mem::size_of::<ThreadEntry>() as u32,..ThreadEntry::default()};
            check(unsafe {Thread32First(snapshot.0,&mut entry)})?;let mut resumed=false;
            loop {
                if Some(entry.owner)==pid {
                    let thread=unsafe {OpenThread(0x2,0,entry.id)};
                    if thread.is_null(){return Err(io::Error::last_os_error());}
                    let thread=Resource(thread);
                    if unsafe {ResumeThread(thread.0)}==u32::MAX {return Err(io::Error::last_os_error());}
                    resumed=true;
                }
                if unsafe {Thread32Next(snapshot.0,&mut entry)}==0 {
                    let error=io::Error::last_os_error();if error.raw_os_error()!=Some(18){return Err(error);}break;
                }
            }
            if resumed {Ok(())}else{Err(io::Error::other("thread inicial do auxiliar ausente"))}
        }
    }
    impl OwnedTree for CommandTree {
        fn terminate(&mut self)->io::Result<()> {
            check(unsafe {if self.assigned {TerminateJobObject(self.job.0,1)}else{TerminateProcess(self.process,1)}})
        }
        fn active(&mut self)->io::Result<bool> {
            if !self.assigned {
                return match unsafe {WaitForSingleObject(self.process,0)} {0=>Ok(false),258=>Ok(true),_=>Err(io::Error::last_os_error())};
            }
            let mut accounting=Accounting::default();
            check(unsafe {QueryInformationJobObject(self.job.0,1,&mut accounting as *mut _ as _,std::mem::size_of::<Accounting>() as u32,std::ptr::null_mut())})?;
            Ok(accounting.active!=0)
        }
    }
}
#[cfg(windows)]pub use windows::CommandTree;

/// Grava um executável de teste sem abrir o arquivo para escrita neste processo: quem grava é um
/// `install` à parte. Gravado aqui, um filho de outro teste nascido nesse instante herdaria o descritor
/// de escrita, e rodar o arquivo daria "Text file busy" (ETXTBSY).
#[cfg(all(unix, any(test, feature = "test-support")))]
pub fn write_test_executable(path: &std::path::Path, content: impl AsRef<[u8]>) {
    let source = path.with_extension("conteudo");
    std::fs::write(&source, content).unwrap();
    let status = std::process::Command::new("install").arg("-m").arg("755").arg(&source).arg(path).status().unwrap();
    assert!(status.success(), "install não gravou {}", path.display());
    std::fs::remove_file(&source).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc,atomic::{AtomicBool,AtomicUsize,Ordering}};
    struct DelayedTree {active:Arc<AtomicBool>,attempts:Arc<AtomicUsize>}
    impl OwnedTree for DelayedTree {
        fn active(&mut self)->io::Result<bool>{Ok(self.active.load(Ordering::Acquire))}
        fn terminate(&mut self)->io::Result<()> {
            self.attempts.fetch_add(1,Ordering::Release);Err(io::Error::new(io::ErrorKind::PermissionDenied,"termination failed"))
        }
    }
    #[tokio::test(start_paused = true)]
    async fn termination_failure_and_delayed_job_end_keep_cleanup_pending() {
        let active=Arc::new(AtomicBool::new(true));let attempts=Arc::new(AtomicUsize::new(0));
        let mut tree=DelayedTree {active:active.clone(),attempts:attempts.clone()};
        let task=tokio::spawn(async move {finish(&mut tree).await});
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(!task.is_finished());assert!(attempts.load(Ordering::Acquire)>0);
        active.store(false,Ordering::Release);tokio::time::timeout(Duration::from_secs(1),task).await.unwrap().unwrap();
    }
    #[derive(Clone)]struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self,data:&[u8])->io::Result<usize>{self.0.lock().unwrap().extend_from_slice(data);Ok(data.len())}
        fn flush(&mut self)->io::Result<()>{Ok(())}
    }
    struct UnkillableTree {active:Arc<AtomicBool>}
    impl OwnedTree for UnkillableTree {
        fn active(&mut self)->io::Result<bool>{Ok(self.active.load(Ordering::Acquire))}
        fn terminate(&mut self)->io::Result<()>{Ok(())}
    }
    #[tokio::test(start_paused = true)]
    async fn killed_tree_that_never_ends_warns_and_keeps_ownership() {
        let output=Arc::new(std::sync::Mutex::new(Vec::new()));let capture=Capture(output.clone());
        let subscriber=tracing_subscriber::fmt().without_time().with_ansi(false).with_writer(move||capture.clone()).finish();
        let _guard=tracing::subscriber::set_default(subscriber);
        let active=Arc::new(AtomicBool::new(true));let mut tree=UnkillableTree {active:active.clone()};
        let task=tokio::spawn(async move {finish_after(&mut tree,Duration::from_millis(40)).await});
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!task.is_finished());
        let text=String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert_eq!(text.matches("command_tree_stuck").count(),1,"{text}");
        active.store(false,Ordering::Release);tokio::time::timeout(Duration::from_secs(1),task).await.unwrap().unwrap();
    }
}

pub fn pid_alive(pid:u32)->io::Result<bool>{
    pid_alive_with(i64::from(pid),||{
        #[cfg(unix)] {
            let pid=i32::try_from(pid).map_err(|_|io::Error::new(io::ErrorKind::InvalidInput,"PID fora da faixa do sistema"))?;
            if unsafe{libc::kill(pid,0)}==0{return Ok(());}
            let error=io::Error::last_os_error();
            return match error.raw_os_error(){Some(libc::ESRCH)=>Err(io::ErrorKind::NotFound.into()),Some(libc::EPERM)=>Err(io::ErrorKind::PermissionDenied.into()),_=>Err(error)};
        }
        #[cfg(windows)] unsafe {
            use windows_sys::Win32::{Foundation::{CloseHandle,GetLastError,ERROR_ACCESS_DENIED,ERROR_INVALID_PARAMETER},System::Threading::{OpenProcess,GetExitCodeProcess,PROCESS_QUERY_LIMITED_INFORMATION}};
            let handle=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);
            if handle.is_null(){return match GetLastError(){ERROR_ACCESS_DENIED=>Err(io::ErrorKind::PermissionDenied.into()),ERROR_INVALID_PARAMETER=>Err(io::ErrorKind::NotFound.into()),error=>Err(io::Error::from_raw_os_error(error as i32))};}
            let mut code=0;let result=GetExitCodeProcess(handle,&mut code);let error=if result==0{Some(io::Error::last_os_error())}else{None};CloseHandle(handle);
            if let Some(error)=error{return Err(error);}
            if code==259{Ok(())}else{Err(io::ErrorKind::NotFound.into())}
        }
    })
}
fn pid_alive_with(pid:i64,probe:impl FnOnce()->io::Result<()>)->io::Result<bool>{
    if pid<=0{return Ok(false);}
    match probe(){Ok(())=>Ok(true),Err(error) if error.kind()==io::ErrorKind::NotFound=>Ok(false),Err(error) if error.kind()==io::ErrorKind::PermissionDenied=>Ok(true),Err(error)=>Err(error)}
}

/// Recusa que quer dizer "não há sessão", não "não sei" (`tmux.py:_run`, `absent`). Fica de fora o
/// `invalid option: @cp_hidden`: é o formato recusado, e a lista seria desconhecida.
pub fn mux_absence(stderr: &str) -> bool {
    // O psmux põe o próprio nome na frente da mensagem.
    let stderr = stderr.strip_prefix("psmux: ").unwrap_or(stderr);
    ["no server", "no sessions", "can't find session", "no such session"]
        .iter().any(|p| stderr.starts_with(p))
        || (stderr.starts_with("error connecting to ") && stderr.trim_end().ends_with("(No such file or directory)"))
}
