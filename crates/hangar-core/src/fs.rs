//! Escrita e leitura de arquivo que sobrevivem à troca concorrente, inclusive no Windows.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Recusa da própria fila: frase fixa, sem caminho nem texto da conversa, então pode ir ao log.
#[derive(Debug)]
pub struct QueueRefusal(pub &'static str);
impl std::fmt::Display for QueueRefusal { fn fmt(&self, f:&mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.0) } }
impl std::error::Error for QueueRefusal {}

/// `realpath` quando o arquivo existe; senão o próprio caminho.
pub fn real_text(path: &str) -> String {
    std::fs::canonicalize(path).map_or_else(|_| path.to_string(), |p| p.to_string_lossy().into_owned())
}

/// O arquivo de verdade atrás de uma cadeia de links: gravar nele deixa o link como link.
pub fn through_links(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => match std::fs::read_link(&current) {
                Ok(target) if target.is_absolute() => current = target,
                Ok(target) => current = current.parent().map_or(target.clone(), |dir| dir.join(&target)),
                Err(_) => break,
            },
            _ => break,
        }
    }
    current
}

/// Os dois caminhos levam ao mesmo arquivo existente (links e grafias resolvidos).
pub fn same_file(left: &Path, right: &Path) -> bool {
    matches!((left.canonicalize(), right.canonicalize()), (Ok(left), Ok(right)) if left == right)
}

/// Os dois arquivos têm o mesmo conteúdo, lido em pedaços até a primeira diferença.
pub fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    use io::Read;
    let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut x, mut y) = (Vec::with_capacity(1 << 16), Vec::with_capacity(1 << 16));
    loop {
        x.clear();
        y.clear();
        (&mut a).take(1 << 16).read_to_end(&mut x)?;
        (&mut b).take(1 << 16).read_to_end(&mut y)?;
        if x != y {
            return Ok(false);
        }
        if x.is_empty() {
            return Ok(true);
        }
    }
}

/// Disco e `/proc` sem prender a thread que atende o relógio e a rede, quando o runtime tem várias.
pub fn off_runtime<T>(work: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(work),
        _ => work(),
    }
}

pub fn invalid(message: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, QueueRefusal(message)) }

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Ponte de leitura de sidecar: o nome antigo só vale enquanto o novo não existir.
pub fn legacy_sidecar_path(new: PathBuf) -> PathBuf {
    if !matches!(new.try_exists(), Ok(false)) { return new; }
    let old = new.with_file_name(new.file_name().and_then(|name| name.to_str()).unwrap_or("")
        .replacen(".hangar-", ".claude-pocket-", 1));
    if matches!(old.try_exists(), Ok(false)) { new } else { old }
}

/// Lê um arquivo que outro escritor troca por `atomic_write`. No Windows quem abre no instante da
/// troca recebe NotFound ou acesso negado, inclusive na troca POSIX: ausente ou recusado de verdade é o
/// que continua assim depois da espera curta. As primeiras tentativas não dependem do relógio (a
/// thread preemptada perderia a espera inteira entre duas leituras) e só cedem a vez, porque o sono
/// de 1 ms dura um tique (~15 ms); depois dorme, para o arquivo ausente de verdade não girar a CPU. O prazo só vale
/// com o mínimo de sonos feito: ele pode vencer inteiro com a thread preemptada, sem uma segunda chance de leitura.
pub fn read_replaced(path: &Path) -> io::Result<Vec<u8>> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(50);
    let mut attempts = 0u32;
    loop {
        attempts += 1;
        match std::fs::read(path) {
            Err(error) if cfg!(windows) && matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied)
                && (attempts <= 104 || std::time::Instant::now() < deadline) => if attempts <= 100 {
                    std::thread::yield_now()
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(1))
                },
            outcome => return outcome,
        }
    }
}
pub fn read_replaced_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read_replaced(path)?).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// `rename` que sobrevive ao Windows: lá um leitor aberto sem FILE_SHARE_DELETE (o CLI lendo
/// o JSON) recusa a troca por um instante. No POSIX a troca nunca falha por leitor aberto.
pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    retry_while_held(|| std::fs::rename(from,to))
}

/// A política de espera do `replace` para qualquer troca de arquivo: no Windows, enquanto outro
/// processo segura o arquivo, tenta de novo por ~0,4 s e devolve o erro da última tentativa.
pub fn retry_while_held<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    #[cfg(windows)]
    for wait in [20,40,60,80,100,120] {
        match operation() {
            Err(error) if held(&error) => std::thread::sleep(std::time::Duration::from_millis(wait)),
            outcome => return outcome,
        }
    }
    operation()
}

/// Arquivo segurado por outro processo. O std só traduz ERROR_ACCESS_DENIED (5) para
/// `PermissionDenied`; violação de compartilhamento (32), de trava (33) e o "não deu para apagar o
/// substituído" do `ReplaceFileW` (1175, os dois arquivos ficam com o nome de antes) vêm crus.
#[cfg(windows)]
fn held(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied || matches!(error.raw_os_error(), Some(32 | 33 | 1175))
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic_write_inner(path,bytes, |_| Ok(()))
}
/// `atomic_write` que mantém o modo do arquivo de antes.
pub fn write_preserving(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mode = fs::metadata(path).ok().map(|m| m.permissions());
    atomic_write(path, bytes)?;
    if let Some(mode) = mode { fs::set_permissions(path, mode)?; }
    Ok(())
}
#[cfg(any(test, feature = "test-support"))]
pub fn atomic_write_inspected(path:&Path,bytes:&[u8],before:impl FnOnce(&File)->io::Result<()>)->io::Result<()> {atomic_write_inner(path,bytes,before)}
fn atomic_write_inner(path:&Path,bytes:&[u8],before:impl FnOnce(&File)->io::Result<()>)->io::Result<()> {
    let parent = path.parent().ok_or_else(||invalid("arquivo sem diretório"))?;
    let tick = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|_|invalid("relógio do arquivo temporário inválido"))?.as_nanos();
    let temp = parent.join(format!(".queue-{}-{tick}-{}.tmp",std::process::id(),TEMP_ID.fetch_add(1,Ordering::Relaxed)));
    let mut created = false;
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
        let mut file = options.open(&temp)?;
        created = true;
        before(&file)?;
        file.write_all(bytes)?; file.sync_all()?; drop(file);
        replace(&temp,path)?;
        #[cfg(unix)] { File::open(parent)?.sync_all()?; }
        Ok(())
    })();
    if created {
        match std::fs::remove_file(&temp) {
            Err(error) if error.kind() != io::ErrorKind::NotFound && result.is_ok() => return Err(error),
            _ => {}
        }
    }
    result
}

/// Trava exclusiva do arquivo (flock/LockFileEx), esperando quem a segura. Todo escritor da mesma
/// trava passa por aqui, para que os lados se excluam pelo mesmo mecanismo. Soltar é do chamador.
pub async fn lock_exclusive(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
    let file = options.open(path)?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
    }
}

/// O `canonicalize` do Windows devolve `\\?\C:\...`; o Python escreve `C:\...`, e a conta da sessão
/// (`claude:<pasta>`) precisa bater letra a letra com o id da credencial que ele monta. Mora no
/// crate do servidor parado, que o app nativo usa sem o core.
pub use hangar_local_server::link::without_verbatim;

/// Os bits de permissão (`& 0o777`). Fora do Unix não há modo: `Unsupported`, e quem chama decide o padrão.
pub fn file_mode(path: &Path) -> io::Result<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(path.metadata()?.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Fora do Unix não faz nada.
pub fn chmod(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

/// A mensagem do sistema sem o " (os error N)" do Rust, e o N: o `strerror` e o `errno` do Python.
pub fn os_error_parts(error: &io::Error) -> (String, Option<i32>) {
    let text = error.to_string();
    match error.raw_os_error() {
        Some(number) => (text.strip_suffix(&format!(" (os error {number})")).map_or_else(|| text.clone(), str::to_owned), Some(number)),
        None => (text, None),
    }
}

#[cfg(all(test, windows))]
mod replaced_read_tests {
    use super::*;
    #[test]
    fn a_file_being_replaced_never_reads_as_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.queue-state.json");
        atomic_write(&path, b"{}").unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let writer = { let (path, stop) = (path.clone(), stop.clone()); std::thread::spawn(move || {
            // A troca de produção sem o fsync do `atomic_write`: o que está à prova é o leitor, e mais trocas por segundo.
            let mut n = 0u64;
            while !stop.load(Ordering::Relaxed) {
                n += 1;
                let temp = path.with_extension(format!("{n}.tmp"));
                std::fs::write(&temp, format!("{{\"n\":{n}}}")).unwrap();
                replace(&temp, &path).unwrap();
            }
        }) };
        let (mut reads, mut missing) = (0u32, 0u32);
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(3) {
            match read_replaced(&path) {
                Ok(_) => reads += 1,
                Err(error) if error.kind() == io::ErrorKind::NotFound => missing += 1,
                Err(error) => panic!("leitura recusada: {error}"),
            }
        }
        stop.store(true, Ordering::Relaxed);
        writer.join().unwrap();
        assert!(reads > 100, "poucas leituras para provar algo: {reads}");
        assert_eq!(missing, 0, "o arquivo trocado sumiu em {missing} de {} leituras", reads + missing);
    }

    /// Leitor aberto que compartilha a exclusão (o `atomico.read` do Python, o `std::fs::read`) não faz a
    /// troca falhar: a outra metade da #145, agora que o Rust grava o sidecar do Claude.
    #[test]
    fn a_reader_that_shares_deletion_does_not_block_the_replace() {
        let dir = tempfile::tempdir().unwrap();
        let (path, temp) = (dir.path().join("cl.json"), dir.path().join("cl.tmp"));
        std::fs::write(&path, b"velho").unwrap();
        std::fs::write(&temp, b"novo").unwrap();
        let mut reader = std::fs::File::open(&path).unwrap();
        replace(&temp, &path).unwrap();
        let mut old = Vec::new();
        std::io::Read::read_to_end(&mut reader, &mut old).unwrap();
        assert_eq!(old, b"velho");
        assert_eq!(std::fs::read(&path).unwrap(), b"novo");
    }
}

/// Trava exclusiva de um arquivo de trava (criado privado), solta quando o `File` sai de escopo.
/// Serve de exclusão entre processos para quem lê, muda e regrava um JSON com `atomic_write`.
/// A espera pela trava ocupada não segura a thread do runtime.
pub fn lock_file(path: &Path) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).append(true).create(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
    let file = options.open(path)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => off_runtime(|| file.lock())?,
        Err(std::fs::TryLockError::Error(error)) => return Err(error),
    }
    Ok(file)
}

pub fn remove_tree(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTypeExt;
            if meta.file_type().is_symlink_dir() {
                return fs::remove_dir(path);
            }
        }
        return fs::remove_file(path);
    }
    if meta.is_dir() {
        // Por descritor: uma subpasta trocada por link no meio da remoção não leva o que fica fora.
        fs::remove_dir_all(path)
    } else {
        #[cfg(windows)]
        if meta.permissions().readonly() {
            let mut permissions = meta.permissions();
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions)?;
        }
        fs::remove_file(path)
    }
}

/// Trava bloqueante de arquivo, criando a pasta dela e preservando as permissões de criação do chamador.
pub fn lock_file_with_parent(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let file = std::fs::OpenOptions::new().read(true).append(true).create(true).open(path)?;
    file.lock()?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    #[test]
    fn long_work_leaves_the_runtime_answering() {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).build().unwrap();
        let (release, released) = std::sync::mpsc::channel();
        let answered = runtime.block_on(runtime.spawn(async move {
            // Na única thread do runtime, esta tarefa só roda se o trabalho demorado a soltar.
            tokio::spawn(async move { release.send(()).unwrap() });
            super::off_runtime(|| released.recv_timeout(std::time::Duration::from_secs(30)))
        }));
        assert_eq!(answered.unwrap(), Ok(()));
    }

    #[test]
    fn a_busy_lock_leaves_the_runtime_answering() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        let guard = super::lock_file(&path).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).build().unwrap();
        let (free, freed) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            let answered = freed.recv_timeout(std::time::Duration::from_secs(30)).is_ok();
            drop(guard);
            answered
        });
        runtime.block_on(runtime.spawn(async move {
            // Na única thread do runtime, esta tarefa só roda se a espera pela trava a soltar.
            tokio::spawn(async move { free.send(()).unwrap() });
            super::lock_file(&path).unwrap();
        })).unwrap();
        assert!(holder.join().unwrap());
    }
}
