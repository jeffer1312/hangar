//! Leitura direta dos servidores do psmux: o mesmo pedido que o `tmux.exe list-panes -a` faz, sem
//! abrir um processo por consulta. O formato da conversa não é API pública do psmux: só a partir da
//! versão mínima, e quem chama confere a resposta contra o CLI antes de confiar nela.
use std::hash::{Hash, Hasher};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{process_birth, process_tree, scan_orphans, stop_processes};

/// Versão do psmux desde a qual `list-panes -a` e a autenticação foram lidos no código. Mais nova também
/// é tentada: a lista só usa o caminho direto depois de a resposta bater com a do CLI, e falha volta ao CLI.
/// É a versão do programa chamado; a dos servidores vivos não é verificada aqui.
pub const MIN_VERSION: (u32, u32, u32) = (3, 3, 8);

/// O `-V` do psmux sai em duas linhas (`tmux X` e `psmux X (commit data)`); vale o número depois de `psmux`.
pub fn known_version(output: &str) -> bool {
    version(output).is_some_and(|number| number >= MIN_VERSION)
}

/// O número depois de `psmux` no `-V`; `None` quando a saída não traz um `X.Y.Z` ali.
pub fn version(output: &str) -> Option<(u32, u32, u32)> {
    let number = output.split_whitespace().skip_while(|w| *w != "psmux").nth(1)?;
    let mut parts = number.split('.').map(|n| n.parse::<u32>().ok());
    let mut part = || parts.next().flatten();
    Some((part()?, part()?, part()?))
}

/// Resposta de um servidor de sessão; acima disso não é `list-panes`.
const MAX_REPLY: usize = 1 << 20;

/// Teto de conexões simultâneas na listagem direta, para evitar explosão de threads com muitas sessões.
const MAX_PARALLEL_LIST: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure { pub code: &'static str }

fn fail(code: &'static str) -> Failure { Failure { code } }

/// Um servidor lido: nome no registro, porta e um resumo da chave (a chave em si não sai daqui).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server { pub base: String, pub port: u16, key: u64 }

/// O texto que o CLI imprimiria e os servidores que o produziram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing { pub text: String, pub servers: Vec<Server> }

/// Pasta de dados que o CLI usaria com este ambiente: `PSMUX_DATA_DIR`, senão `USERPROFILE\.psmux`.
pub fn data_dir(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    if let Some(raw) = var("PSMUX_DATA_DIR") {
        let text = raw.to_string_lossy();
        let path = PathBuf::from(text.trim_end_matches(['/', '\\']));
        return path.is_absolute().then_some(path);
    }
    var("USERPROFILE").filter(|home| !home.is_empty()).map(|home| PathBuf::from(home).join(".psmux"))
}

/// O `quote_arg` do psmux: o servidor relê o argumento entre aspas.
fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r"))
}

fn io_code(error: &std::io::Error) -> &'static str {
    match error.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => "psmux_direct_timeout",
        ErrorKind::ConnectionReset => "psmux_direct_reset",
        ErrorKind::ConnectionAborted => "psmux_direct_aborted",
        _ => "psmux_direct_io",
    }
}

/// O macOS recusa o `setsockopt` com as duas pontas fechadas; aí a leitura só devolve o que já chegou e não bloqueia.
fn set_read_timeout(stream: &TcpStream, wait: Duration) -> std::io::Result<()> {
    match stream.set_read_timeout(Some(wait)) {
        Err(e) if cfg!(target_vendor = "apple") && e.kind() == ErrorKind::InvalidInput => Ok(()),
        other => other,
    }
}

fn left(deadline: Instant) -> Result<Duration, Failure> {
    let wait = deadline.saturating_duration_since(Instant::now());
    if wait.is_zero() { Err(fail("psmux_direct_timeout")) } else { Ok(wait) }
}

fn session(dir: &Path, base: &str, query: &str, deadline: Instant) -> Result<(String, Server), Failure> {
    let port = std::fs::read_to_string(dir.join(format!("{base}.port"))).map_err(|_| fail("psmux_direct_registry"))?;
    let port: u16 = port.trim().parse().map_err(|_| fail("psmux_direct_registry"))?;
    let key = std::fs::read_to_string(dir.join(format!("{base}.key"))).map_err(|_| fail("psmux_direct_registry"))?;
    let key = key.trim();
    let mut digest = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut digest);
    let server = Server { base: base.to_owned(), port, key: digest.finish() };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, left(deadline)?).map_err(|e| match io_code(&e) {
        "psmux_direct_timeout" => fail("psmux_direct_timeout"),
        _ => fail("psmux_direct_connect"),
    })?;
    let _ = stream.set_nodelay(true);
    stream.set_write_timeout(Some(left(deadline)?)).map_err(|e| fail(io_code(&e)))?;
    stream.write_all(format!("AUTH {key}\n{query}").as_bytes()).map_err(|e| fail(io_code(&e)))?;
    // Fecha o envio para o servidor do psmux responder e fechar sem aguardar outra linha.
    let _ = stream.shutdown(std::net::Shutdown::Write);
    // Cada leitura espera só o que falta do prazo: resposta que chega aos poucos não o estica.
    let mut reply = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        set_read_timeout(&stream, left(deadline)?).map_err(|e| fail(io_code(&e)))?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => reply.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(fail(io_code(&e))),
        }
        if reply.len() > MAX_REPLY { return Err(fail("psmux_direct_oversized")); }
        left(deadline)?;
    }
    let reply = String::from_utf8(reply).map_err(|_| fail("psmux_direct_encoding"))?;
    let mut lines = reply.split_inclusive('\n');
    if lines.next().map(str::trim) != Some("OK") { return Err(fail("psmux_direct_auth")); }
    // Como o CLI: as linhas saem como vieram, menos as em branco.
    let text: String = lines.filter(|line| !line.trim().is_empty()).collect();
    // Sessão viva tem ao menos um pane: nada depois do OK é resposta cortada.
    if text.is_empty() { return Err(fail("psmux_direct_empty")); }
    Ok((text, server))
}

fn session_with_retry(dir: &Path, base: &str, query: &str, deadline: Instant) -> Result<(String, Server), Failure> {
    // O servidor que abre um processo enquanto aceita a conexão deixa uma cópia dela no filho, e
    // o fechamento chega como reset: uma segunda tentativa, no mesmo prazo, encontra a conexão limpa.
    match session(dir, base, query, deadline) {
        Err(Failure { code: "psmux_direct_reset" | "psmux_direct_aborted" }) => session(dir, base, query, deadline),
        other => other,
    }
}

/// `list-panes -a -F <format>` no espaço padrão (sem `-L`), ordenado pelo nome no registro. Um
/// servidor que falha derruba a lista inteira: o CLI o pularia calado. Tudo termina até `deadline`.
pub fn list_panes(dir: &Path, format: &str, deadline: Instant) -> Result<Listing, Failure> {
    let query = format!("list-panes -s -F {}\n", quote(format));
    let entries = std::fs::read_dir(dir).map_err(|_| fail("psmux_direct_registry"))?;
    let mut bases = Vec::new();
    for entry in entries {
        let name = entry.map_err(|_| fail("psmux_direct_registry"))?.file_name();
        let Some(base) = name.to_str().and_then(|n| n.strip_suffix(".port")) else { continue };
        // A sessão pré-aberta e as de outro `-L` levam `__` no nome.
        if base.contains("__") { continue; }
        bases.push(base.to_owned());
    }
    if bases.is_empty() {
        return Ok(Listing { text: String::new(), servers: Vec::new() });
    }
    bases.sort();
    left(deadline)?;
    if bases.len() == 1 {
        let (text, server) = session_with_retry(dir, &bases[0], &query, deadline)?;
        return Ok(Listing { text, servers: vec![server] });
    }
    list_panes_parallel(dir, &bases, &query, deadline)
}

fn list_panes_parallel(dir: &Path, bases: &[String], query: &str, deadline: Instant) -> Result<Listing, Failure> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let count = bases.len();
    let workers = count.min(MAX_PARALLEL_LIST);
    let next = AtomicUsize::new(0);
    let aborted = AtomicBool::new(false);
    let slots: Vec<std::sync::Mutex<Option<Result<(String, Server), Failure>>>> =
        (0..count).map(|_| std::sync::Mutex::new(None)).collect();

    let run = || {
        loop {
            if aborted.load(Ordering::Acquire) { break; }
            let index = next.fetch_add(1, Ordering::AcqRel);
            if index >= count { break; }
            let result = session_with_retry(dir, &bases[index], query, deadline);
            if result.is_err() {
                aborted.store(true, Ordering::Release);
            }
            *slots[index].lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
        }
    };

    std::thread::scope(|scope| {
        for _ in 1..workers {
            scope.spawn(run);
        }
        run();
    });

    let mut listing = Listing { text: String::new(), servers: Vec::with_capacity(count) };
    for slot in slots {
        match slot.into_inner().unwrap_or_else(|e| e.into_inner()) {
            Some(Ok((text, server))) => {
                listing.text.push_str(&text);
                listing.servers.push(server);
            }
            Some(Err(failure)) => return Err(failure),
            None => {}
        }
    }
    if listing.servers.len() != count {
        return Err(fail("psmux_direct_io"));
    }
    Ok(listing)
}

/// Falha de um comando direto. `written`: o pedido pode ter chegado ao servidor, e repetir pelo CLI
/// poderia digitar duas vezes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandFailure { pub code: &'static str, pub written: bool }

/// Um comando do CLI (`send-keys`, `capture-pane`, `display-message`) direto no servidor da sessão
/// `base`; devolve o que o CLI imprimiria. O `OK` só aceita a chave: o comando roda depois que o envio
/// fecha, e a conexão largada antes do fim pode perdê-lo. O servidor não recusa alvo nem tecla
/// desconhecidos, então quem chama confere a sessão.
pub fn command(dir: &Path, base: &str, args: &[String], deadline: Instant) -> Result<Vec<u8>, CommandFailure> {
    let before = |code| CommandFailure { code, written: false };
    let after = |code| CommandFailure { code, written: true };
    if base.is_empty() || base.contains("__") || base.contains(['/', '\\', '.']) { return Err(before("psmux_direct_registry")); }
    let read = |name: String| std::fs::read_to_string(dir.join(name)).map_err(|_| before("psmux_direct_registry"));
    let port: u16 = read(format!("{base}.port"))?.trim().parse().map_err(|_| before("psmux_direct_registry"))?;
    let key = read(format!("{base}.key"))?;
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, left(deadline).map_err(|f| before(f.code))?).map_err(|e| before(match io_code(&e) {
        "psmux_direct_timeout" => "psmux_direct_timeout",
        _ => "psmux_direct_connect",
    }))?;
    let line = args.iter().map(|arg| quote(arg)).collect::<Vec<_>>().join(" ");
    stream.set_write_timeout(Some(left(deadline).map_err(|f| before(f.code))?)).map_err(|e| before(io_code(&e)))?;
    stream.write_all(format!("AUTH {}\n{line}\n", key.trim()).as_bytes()).map_err(|e| after(io_code(&e)))?;
    stream.shutdown(std::net::Shutdown::Write).map_err(|e| after(io_code(&e)))?;
    let mut reply = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        set_read_timeout(&stream, left(deadline).map_err(|f| after(f.code))?).map_err(|e| after(io_code(&e)))?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => reply.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(after(io_code(&e))),
        }
        if reply.len() > MAX_REPLY { return Err(after("psmux_direct_oversized")); }
    }
    match reply.strip_prefix(b"OK\n") {
        Some(body) => Ok(body.to_vec()),
        // Chave recusada: o comando não rodou.
        None if reply.starts_with(b"ERROR") => Err(before("psmux_direct_auth")),
        None => Err(after("psmux_direct_reply")),
    }
}

/// Servidor de sessão vivo cuja ficha (`<nome>.port`) sumiu da pasta de dados: o `ls` não o vê, e ele segura o nome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Orphan { pub name: String, pub pid: u32 }

/// O nome do servidor de sessão pela linha de comando (`tmux.exe server -s <nome> …`). O de reserva
/// (`__warm__`) e o de outro socket (`-L`, os testes) não são sessões da pasta de dados padrão.
fn session_server(args: &[String]) -> Option<&str> {
    if !server_program(args.first()?) || args.get(1)? != "server" { return None; }
    let mut name = None;
    let mut rest = args[2..].iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "-s" => name = Some(rest.next()?.as_str()),
            "-L" => return None,
            _ => {}
        }
    }
    name.filter(|n| !n.is_empty() && *n != "__warm__" && !n.contains(['/', '\\', ':']))
}

fn server_program(arg: &str) -> bool {
    let program = arg.rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
    matches!(program.strip_suffix(".exe").unwrap_or(&program), "tmux" | "psmux" | "pmux")
}

pub fn pane_server_pid(tmux: &str) -> Option<u32> {
    let socket = tmux.split(',').next()?;
    let (_, tail) = socket.rsplit_once("psmux-")?;
    tail.split(['/', '\\']).next()?.parse().ok()
}

#[cfg(any(windows, test))]
fn orphans(dir: &Path, processes: impl IntoIterator<Item = (u32, Vec<String>)>) -> std::io::Result<Vec<Orphan>> {
    let mut found = Vec::new();
    for (pid, args) in processes {
        if let Some(name) = session_server(&args) && !dir.join(format!("{name}.port")).try_exists()? {
            found.push(Orphan { name: name.to_owned(), pid });
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod orphan_tests;
