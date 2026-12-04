//! Transporte IPC local: Unix Domain Socket (`0600` + `SO_PEERCRED`) em Unix e Named Pipe com
//! DACL protegida restrita ao SID do usuário (Medium + High) no Windows.
use std::io;
use std::path::Path;

use tokio::io::{AsyncRead, AsyncWrite};

/// Stream bidirecional aceito pelo servidor IPC.
pub trait ChannelStream: AsyncRead + AsyncWrite + Unpin + Send + 'static {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send + 'static> ChannelStream for T {}

/// Endereço escutado pelo canal IPC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListenAddress {
    pub transport: String,
    pub address: String,
}

#[cfg(unix)]
pub(crate) struct Listener {
    inner: tokio::net::UnixListener,
    path: std::path::PathBuf,
    info: ListenAddress,
    /// Mantém a posse exclusiva (`flock`) do endpoint até após a remoção do socket em `Drop`.
    _lock_file: std::fs::File,
}

#[cfg(unix)]
impl Listener {
    pub(crate) fn bind(home: &Path) -> io::Result<Self> {
        Self::bind_unix(crate::discovery::unix_socket_path(home), true)
    }

    pub(crate) fn bind_at(path: std::path::PathBuf) -> io::Result<Self> {
        Self::bind_unix(path, false)
    }

    fn bind_unix(path: std::path::PathBuf, private_parent: bool) -> io::Result<Self> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};

        let address = path
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "caminho do socket Unix deve ser UTF-8 válido"))?
            .to_owned();
        if let Some(parent) = path.parent() {
            let existed = parent.exists();
            std::fs::create_dir_all(parent)?;
            // Só aplica `0700` no diretório privado padrão (`~/.hangar/run`) ou em pasta recém-criada.
            if private_parent || !existed {
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        let mut lock_os = path.as_os_str().to_os_string();
        lock_os.push(".lock");
        let lock_path = std::path::PathBuf::from(lock_os);
        let lock_file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(&lock_path)?;
        // SAFETY: `lock_file` é um descritor válido e `LOCK_EX | LOCK_NB` não bloqueia nem dereferencia ponteiros.
        let rc = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "outro listener IPC já está ativo neste endereço",
                ));
            }
            return Err(err);
        }
        // Só remove se for comprovadamente um socket (nunca apaga arquivo comum ou symlink).
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_socket() => std::fs::remove_file(&path)?,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "o caminho do socket já existe e não é um socket",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let inner = tokio::net::UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            inner,
            path,
            info: ListenAddress { transport: "unix".to_owned(), address },
            _lock_file: lock_file,
        })
    }

    pub(crate) fn address(&self) -> &ListenAddress {
        &self.info
    }

    pub(crate) async fn accept(&mut self) -> io::Result<tokio::net::UnixStream> {
        let (stream, _) = self.inner.accept().await?;
        let cred = stream.peer_cred()?;
        // SAFETY: `geteuid()` é sempre seguro e sem efeitos colaterais em sistemas POSIX.
        let my_uid = unsafe { libc::geteuid() };
        if cred.uid() != my_uid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "UID do cliente IPC diverge do usuário do servidor",
            ));
        }
        Ok(stream)
    }
}

#[cfg(unix)]
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
pub async fn connect_unix(path: &Path) -> io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(path).await
}

#[cfg(windows)]
pub(crate) struct Listener {
    address: String,
    sid: String,
    info: ListenAddress,
    next: Option<tokio::net::windows::named_pipe::NamedPipeServer>,
}

#[cfg(windows)]
impl Listener {
    pub(crate) fn bind(home: &Path) -> io::Result<Self> {
        let sid = current_user_sid()?;
        let hash = fnv1a_home(home);
        Self::bind_named(format!(r"\\.\pipe\hangar-ext-{sid}-{hash:016x}"), sid)
    }

    pub(crate) fn bind_named(address: String, sid: String) -> io::Result<Self> {
        let next = create_pipe_instance(&address, &sid, true)?;
        let info = ListenAddress { transport: "named_pipe".to_owned(), address: address.clone() };
        Ok(Self { address, sid, info, next: Some(next) })
    }

    pub(crate) fn address(&self) -> &ListenAddress {
        &self.info
    }

    pub(crate) async fn accept(&mut self) -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
        let server = match self.next.take() {
            Some(existing) => existing,
            None => create_pipe_instance(&self.address, &self.sid, false)?,
        };
        if let Err(error) = server.connect().await {
            // Cria uma instância nova antes de soltar a falha para não reutilizar handle corrompido nem abrir janela sem escuta.
            if let Ok(replacement) = create_pipe_instance(&self.address, &self.sid, false) {
                self.next = Some(replacement);
            }
            drop(server);
            return Err(error);
        }
        // Recria a próxima instância de escuta; falha transitória deixa `self.next = None` para tentar na volta seguinte.
        if let Ok(replacement) = create_pipe_instance(&self.address, &self.sid, false) {
            self.next = Some(replacement);
        }
        Ok(server)
    }
}

#[cfg(windows)]
fn fnv1a_home(home: &Path) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in home.to_string_lossy().as_bytes() {
        hash ^= u64::from(b.to_ascii_lowercase());
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(windows)]
fn create_pipe_instance(
    address: &str,
    sid: &str,
    first: bool,
) -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use std::ffi::c_void;
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;

    let mut opts = ServerOptions::new();
    opts.first_pipe_instance(first).reject_remote_clients(true);

    // DACL protegida restrita ao SID do usuário atual e rótulo Medium bloqueando leitura e escrita de Low Integrity.
    let sddl = format!("O:{sid}D:P(A;;GA;;;{sid})S:(ML;;NWNR;;;ME)\0");
    let wide: Vec<u16> = sddl.encode_utf16().collect();
    let mut sd: *mut c_void = std::ptr::null_mut();
    // SAFETY: `wide` é terminada em NUL e `sd` recebe o ponteiro alocado pelo Windows, liberado via `LocalFree`.
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    };
    if converted == 0 || sd.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mut attrs = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    // SAFETY: `attrs` permanece válido durante toda a chamada `create_with_security_attributes_raw`.
    let created = unsafe {
        opts.create_with_security_attributes_raw(address, (&mut attrs as *mut SECURITY_ATTRIBUTES).cast())
    };
    // SAFETY: `sd` foi alocado por `ConvertStringSecurityDescriptorToSecurityDescriptorW`.
    unsafe { LocalFree(sd) };
    created
}

#[cfg(windows)]
fn current_user_sid() -> io::Result<String> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: consulta somente-leitura do token do processo atual.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut needed = 0u32;
    // SAFETY: primeira chamada consulta o tamanho do buffer necessário.
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
    if (needed as usize) < std::mem::size_of::<TOKEN_USER>() {
        let err = io::Error::last_os_error();
        // SAFETY: fecha o handle aberto por `OpenProcessToken`.
        unsafe { CloseHandle(token) };
        return Err(err);
    }
    let words = (needed as usize).div_ceil(std::mem::size_of::<usize>());
    let mut buf = vec![0usize; words];
    let byte_len = (words * std::mem::size_of::<usize>()) as u32;
    // SAFETY: `buf` tem alinhamento de ponteiro (`usize`) e tamanho >= `needed` e >= `size_of::<TOKEN_USER>()`.
    let ok = unsafe {
        GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast::<c_void>(), byte_len, &mut needed)
    };
    let last_err = io::Error::last_os_error();
    // SAFETY: fecha o handle aberto por `OpenProcessToken`.
    unsafe { CloseHandle(token) };
    if ok == 0 || (needed as usize) < std::mem::size_of::<TOKEN_USER>() {
        return Err(last_err);
    }
    // SAFETY: `buf` é alinhado a `usize` (>= `align_of::<TOKEN_USER>()`) e contém `TOKEN_USER` preenchido pelo Windows.
    let user = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
    let mut raw_str: *mut u16 = std::ptr::null_mut();
    // SAFETY: `user.User.Sid` aponta para um SID válido dentro de `buf`.
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut raw_str) } == 0 || raw_str.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw_str` é string UTF-16 terminada em NUL alocada pelo Windows.
    let sid = unsafe {
        let mut len = 0usize;
        while *raw_str.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(raw_str, len))
    };
    // SAFETY: libera o ponteiro devolvido por `ConvertSidToStringSidW`.
    unsafe { LocalFree(raw_str.cast()) };
    if sid.is_empty() {
        return Err(io::Error::other("SID do usuário atual veio vazio"));
    }
    Ok(sid)
}

#[cfg(windows)]
pub fn connect_named_pipe(address: &str) -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(address)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn second_bind_does_not_unlink_active_listener_socket() {
        let dir = tempfile::tempdir().unwrap();
        let first = Listener::bind(dir.path()).unwrap();
        let sock = std::path::PathBuf::from(&first.address().address);
        let err = Listener::bind(dir.path()).err().expect("segundo bind deve falhar");
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
        assert!(sock.exists(), "socket do listener ativo não pode ser removido");
        let _cli = connect_unix(&sock).await.expect("primeiro listener continua acessível");
        drop(first);
        assert!(!sock.exists(), "drop do dono remove o socket");
    }

    #[test]
    fn bind_at_preserves_existing_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nao-eh-socket.txt");
        std::fs::write(&file, b"conteudo").unwrap();
        let err = Listener::bind_at(file.clone()).err().expect("não deve sobrescrever arquivo comum");
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
        assert_eq!(std::fs::read(&file).unwrap(), b"conteudo");
    }
}
