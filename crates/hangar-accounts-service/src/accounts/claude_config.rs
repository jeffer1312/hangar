//! A conta Claude do Hangar (`~/.claude-<nome>`) alinhada ao `~/.claude`: atalho de cada arquivo
//! compartilhado, cópia espelhada do `settings.json`, espelho dos `mcpServers` do `.claude.json` que a
//! conta padrão lê (`principal`; sem ele, nada),
//! atalho da memória de cada projeto, conferência dos plugins e a gaveta `.drift` para o que diverge.
//! Relê o disco a cada chamada; as travas são por chamada. O comando `hangar-server conta` é a borda
//! que os wrappers de shell (`hangar-conta`, `claude-conta`) chamam.
use super::environment::AccountEnvironment;
use super::storage::{self, CLAUDE_MARKER, PENDING};
use super::{AccountKey, AccountLocks, AccountService, GuardMode, LockError, Provider};
use hangar_transcript::{py, pyjson};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Versões que a gaveta guarda por nome de origem; sem teto ela cresce para sempre.
const DRIFT_CAP: usize = 3;
/// Runtime e travas do CLI, por conta: ligado ao `~/.claude`, cada passada acharia deriva, e a trava da
/// renovação dividida deixa duas renovações do mesmo login correrem juntas.
const ACCOUNT_RUNTIME: [&str; 10] = ["sessions", "telemetry", "feedback", "image-cache", ".last-update-result.json", ".hangar-models.json",
    ".claude.json.lock", "mcp-needs-auth-cache.json", ".oauth_refresh.lock", ".oauth_refresh.lock.owner"];
/// Nunca viram atalho: nossos (`.drift`, marcador), da conta (login, `projects/` pelo custo por
/// pasta), cópia (`settings.json`, que o CLI regravava atravessando o link) e apelidos (cópia velha
/// subia por cima dos novos).
const NEVER_LINK: [&str; 7] = [CLAUDE_MARKER, ".drift", ".claude.json", ".credentials.json", "projects", "settings.json", ".hangar-apelidos.json"];
/// Quanto cada trava de configuração espera outro processo.
pub const LOCK_WAIT: Duration = Duration::from_secs(120);
const NAME_REFUSED: &str = "nome: use minúsculas, números, '-' ou '_' (até 32 caracteres)";
const SYMLINK_HINT: &str = "No Windows isso exige o Modo Desenvolvedor ligado (Configurações → Sistema → Para \
    desenvolvedores). Sem ele a conta ficaria com uma CÓPIA, que passa a divergir do original sem ninguém perceber.";

#[derive(Debug)]
pub enum ConfigError {
    /// Recusa com a frase que o comando imprime e a abertura repassa.
    Refused(String),
    /// Falha do sistema de arquivos fora dos casos tratados, com o caminho envolvido (`a -> b` quando são
    /// dois): o comando sai com 126.
    Io(io::Error, String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(detail) => f.write_str(detail),
            Self::Io(error, path) => write!(f, "{path}: {error}"),
        }
    }
}

impl ConfigError {
    /// A frase que o comando imprime depois de `hangar-conta: ` e que a abertura repassa.
    pub fn cause(&self) -> String {
        match self {
            Self::Refused(detail) => detail.clone(),
            Self::Io(..) => format!("falha ao executar: {self}"),
        }
    }
}

type Result<T> = std::result::Result<T, ConfigError>;

/// O caminho junto do erro do sistema, como a mensagem do Python trazia.
trait At<T> {
    fn at(self, path: &Path) -> Result<T>;
    fn between(self, from: &Path, to: &Path) -> Result<T>;
}

impl<T> At<T> for io::Result<T> {
    fn at(self, path: &Path) -> Result<T> { self.map_err(|e| ConfigError::Io(e, path.display().to_string())) }
    fn between(self, from: &Path, to: &Path) -> Result<T> {
        self.map_err(|e| ConfigError::Io(e, format!("{} -> {}", from.display(), to.display())))
    }
}

pub fn refused(detail: impl Into<String>) -> ConfigError { ConfigError::Refused(detail.into()) }

/// O resultado e os eventos `conta.reconciliar.*` do diário, que quem chama grava no arquivo dele.
pub struct Outcome {
    pub result: Result<Vec<String>>,
    pub diary: Vec<Value>,
}

impl Outcome {
    pub fn failed(error: ConfigError) -> Self { Self { result: Err(error), diary: Vec::new() } }
}

// ── o sistema de arquivos como o Python o vê ──────────────────────────────────────────────────

fn is_symlink(path: &Path) -> bool { fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) }
fn exists(path: &Path) -> bool { fs::metadata(path).is_ok() }
fn is_dir(path: &Path) -> bool { fs::metadata(path).is_ok_and(|m| m.is_dir()) }
fn is_file(path: &Path) -> bool { fs::metadata(path).is_ok_and(|m| m.is_file()) }

fn unlink(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink_dir()) { return fs::remove_dir(path); }
    }
    fs::remove_file(path)
}

/// `mkdir(exist_ok=True)` sem criar a pasta-mãe.
fn mkdir(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && is_dir(path) => Ok(()),
        other => other,
    }
}

fn name_of(path: &Path) -> String { path.file_name().unwrap_or_default().to_string_lossy().into_owned() }

/// Irmão com pid e aleatório no nome: nome fixo apagaria um arquivo legítimo do usuário.
fn sibling(path: &Path) -> PathBuf {
    let mut name: OsString = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".hangar-novo.{}.{}", std::process::id(), hangar_core::ids::random_hex(4)));
    path.with_file_name(name)
}

fn make_symlink(target: &Path, link: &Path) -> io::Result<()> {
    #[cfg(unix)]
    { std::os::unix::fs::symlink(target, link) }
    #[cfg(windows)]
    {
        if is_dir(target) { std::os::windows::fs::symlink_dir(target, link) } else { std::os::windows::fs::symlink_file(target, link) }
    }
}

/// De quem é o processo dono de um registro em `sessions`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Owner { Mine, Other, Gone, Unknown }

/// A conta do processo pelo `CLAUDE_CONFIG_DIR` dele, numa leitura dos processos só (`procs`). Processo de
/// outro dono (ambiente negado) não é o Claude desta conta; só a falha sem motivo conhecido fica em dúvida.
fn account_process(procs: &dyn hangar_session_base::list::procs::ProcessView, pid: i64, dir: &Path) -> Owner {
    let mine = super::catalog::resolved(dir);
    match procs.env_var(pid, "CLAUDE_CONFIG_DIR") {
        Ok(Some(config)) if super::catalog::resolved(Path::new(&config)) == mine => Owner::Mine,
        Ok(_) => Owner::Other,
        Err(error) if hangar_session_base::list::procs::vanished(&error) => Owner::Gone,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Owner::Other,
        Err(_) => Owner::Unknown,
    }
}

/// O pid de `<pid>.json` e `<pid>.<algo>.key`, os registros que o Claude grava em `sessions`.
fn record_pid(name: &str) -> Option<i64> {
    let (pid, rest) = name.split_once('.')?;
    (rest == "json" || rest.ends_with(".key")).then(|| pid.parse().ok()).flatten()
}

/// O que a troca do atalho `sessions` copiou e pulou (pid e motivo; o nome do `.key` deriva da senha do canal
/// do Claude e não vai ao diário).
#[derive(Default)]
struct Moved { copied: Vec<i64>, skipped: Vec<String> }

impl Moved {
    fn skip(&mut self, pid: i64, reason: &str) {
        let line = format!("{pid}: {reason}");
        if !self.skipped.contains(&line) { self.skipped.push(line); }
    }
    /// Copia para `into` os registros dos processos vivos desta conta. `strict` (antes da troca): processo em
    /// dúvida ou cópia que falha param tudo, sem nada perdido. Depois da troca, copia o que der e anota o resto.
    fn copy(&mut self, shared: &Path, into: &Path, owner: &dyn Fn(i64) -> Owner, strict: bool) -> std::result::Result<bool, ConfigError> {
        for entry in fs::read_dir(shared).at(shared)? {
            let entry = entry.at(shared)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(pid) = record_pid(&name) else { continue };
            match owner(pid) {
                Owner::Mine if fs::symlink_metadata(into.join(&name)).is_ok() => {}
                // `fs::copy` leva o modo da origem: o `.key` do canal fica 0600 como o Claude o gravou.
                Owner::Mine => match fs::copy(entry.path(), into.join(&name)) {
                    Ok(_) => if !self.copied.contains(&pid) { self.copied.push(pid) },
                    Err(error) if error.kind() == io::ErrorKind::NotFound => self.skip(pid, "encerrado durante a cópia"),
                    Err(error) if strict => return Err(error).between(&entry.path(), &into.join(&name)),
                    Err(error) => self.skip(pid, &format!("cópia falhou: {:?}", error.kind())),
                },
                Owner::Other => self.skip(pid, "outra conta"),
                Owner::Gone => self.skip(pid, "processo encerrado"),
                Owner::Unknown => { self.skip(pid, "conta do processo ilegível"); if strict { return Ok(false); } }
            }
        }
        Ok(true)
    }
}

/// Troca o atalho antigo `sessions` -> compartilhado por uma pasta da conta sem tirar o registro do Claude que
/// já roda nela: o Claude só atualiza o registro que existe e não o recria. A pasta nova nasce ao lado (com o
/// modo da compartilhada) e recebe os registros dos processos vivos desta conta; o atalho sai de lado e a pasta
/// entra no lugar, e só então o atalho é apagado. Processo vivo em dúvida adia. Nada do compartilhado é apagado,
/// e a cópia só sai depois de o caminho estar certo.
fn unlink_sessions(link: &Path, shared: &Path, owner: &dyn Fn(i64) -> Owner, event: &mut Value) -> Result<()> {
    let mut moved = Moved::default();
    let finish = |event: &mut Value, moved: &mut Moved, state: &str| {
        moved.skipped.sort();
        event["nivel"] = json!(match state { "swapped" => "ok", "no_link" => "erro", _ => "aviso" });
        event["state"] = json!(state);
        event["copied"] = json!(moved.copied);
        event["skipped"] = json!(moved.skipped);
        tracing::info!(link = %link.display(), state, copied = ?moved.copied, skipped = ?moved.skipped, "conta: atalho runtime 'sessions'");
    };
    let staging = sibling(link);
    fs::create_dir(&staging).at(&staging)?;
    if let Ok(meta) = fs::metadata(shared) { let _ = fs::set_permissions(&staging, meta.permissions()); }
    let ready = moved.copy(shared, &staging, owner, true);
    if !matches!(ready, Ok(true)) {
        let _ = fs::remove_dir_all(&staging);
        finish(event, &mut moved, "deferred");
        return ready.map(|_| ());
    }
    // O atalho sai de lado (o alvo dele fica intocado) e a pasta entra: dois renomes, sem cópia no meio.
    let parked = sibling(link);
    if let Err(error) = fs::rename(link, &parked) {
        let _ = fs::remove_dir_all(&staging);
        finish(event, &mut moved, "deferred");
        return Err(error).between(link, &parked);
    }
    if let Err(error) = fs::rename(&staging, link) {
        if fs::rename(&parked, link).is_ok() {
            // O atalho voltou; as cópias eram só cópias.
            let _ = fs::remove_dir_all(&staging);
            finish(event, &mut moved, "undone");
            return Err(error).between(&staging, link);
        }
        if !is_dir(link) || is_symlink(link) {
            // Nem pasta nem atalho no lugar: cópias e atalho ficam ao lado para conferir à mão.
            finish(event, &mut moved, "no_link");
            return Err(error).between(&staging, link);
        }
        // Um Claude que nasceu no intervalo criou a pasta: as cópias entram nela. Só saem depois disso.
        match moved.copy(&staging, link, &|_| Owner::Mine, false) {
            Ok(_) => { let _ = fs::remove_dir_all(&staging); }
            Err(error) => tracing::warn!(staging = %staging.display(), %error, "conta: cópias de 'sessions' ficaram ao lado"),
        }
    }
    if let Err(error) = unlink(&parked) {
        tracing::warn!(link = %parked.display(), kind = ?error.kind(), "conta: o atalho antigo 'sessions' ficou ao lado");
    }
    // Quem nasceu durante a cópia gravou pelo atalho: entra agora, sem desfazer a troca.
    if let Err(error) = moved.copy(shared, link, owner, false) {
        tracing::warn!(link = %link.display(), %error, "conta: registros novos não copiados depois da troca");
    }
    finish(event, &mut moved, "swapped");
    Ok(())
}

/// `shutil.copyfile`: os bytes, sem o modo de origem; destino que é link é seguido.
fn copy_file(from: &Path, to: &Path) -> Result<()> {
    let mut source = fs::File::open(from).at(from)?;
    let mut target = fs::OpenOptions::new().write(true).create(true).truncate(true).open(to).at(to)?;
    io::copy(&mut source, &mut target).map(drop).between(from, to)
}

fn same_bytes(a: &Path, b: &Path) -> Result<bool> {
    if fs::metadata(a).at(a)?.len() != fs::metadata(b).at(b)?.len() { return Ok(false); }
    Ok(fs::read(a).at(a)? == fs::read(b).at(b)?)
}

/// `os.path.realpath(strict=False)`: link morto resolve até onde dá e laço devolve o próprio caminho
/// (o `canonicalize` falharia nos dois).
#[cfg(unix)]
fn realpath(path: &Path) -> PathBuf {
    use std::collections::HashMap;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    enum Part { Name(Vec<u8>), Resolved(Vec<u8>) }
    let parts = |text: &[u8]| text.split(|b| *b == b'/').rev().map(|p| Part::Name(p.to_vec())).collect::<Vec<_>>();
    let text = path.as_os_str().as_bytes();
    let mut rest = parts(text);
    let mut count = rest.len();
    let mut current = if text.starts_with(b"/") {
        b"/".to_vec()
    } else {
        std::env::current_dir().map(|d| d.into_os_string().into_vec()).unwrap_or_else(|_| b"/".to_vec())
    };
    let mut seen: HashMap<Vec<u8>, Option<Vec<u8>>> = HashMap::new();
    while count > 0 {
        let Some(part) = rest.pop() else { break };
        let name = match part {
            Part::Resolved(link) => { seen.insert(link, Some(current.clone())); continue; }
            Part::Name(name) => name,
        };
        count -= 1;
        if name.is_empty() || name == b"." { continue; }
        if name == b".." {
            let cut = current.iter().rposition(|b| *b == b'/').unwrap_or(0);
            current.truncate(cut);
            if current.is_empty() { current = b"/".to_vec(); }
            continue;
        }
        let next = if current == b"/" { [&b"/"[..], &name].concat() } else { [&current[..], b"/", &name].concat() };
        let link = std::ffi::OsStr::from_bytes(&next);
        match fs::symlink_metadata(link) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if let Some(known) = seen.get(&next) {
                    current = known.clone().unwrap_or(next);
                    continue;
                }
                match fs::read_link(link) {
                    Ok(target) => {
                        let target = target.into_os_string().into_vec();
                        if target.starts_with(b"/") { current = b"/".to_vec(); }
                        seen.insert(next.clone(), None);
                        rest.push(Part::Resolved(next));
                        let more = parts(&target);
                        count += more.len();
                        rest.extend(more);
                    }
                    Err(_) => current = next,
                }
            }
            _ => current = next,
        }
    }
    PathBuf::from(OsString::from_vec(current))
}

/// No Windows: o que existe resolve pelo `canonicalize` (sem o prefixo `\\?\`), link morto segue o
/// texto dele, e o resto do caminho é anexado.
#[cfg(windows)]
fn realpath(path: &Path) -> PathBuf {
    let (mut current, mut tail, mut hops) = (path.to_owned(), Vec::new(), 0);
    loop {
        if let Ok(real) = fs::canonicalize(&current) {
            let mut real = super::catalog::resolved(&real);
            for name in tail.iter().rev() { real.push(name); }
            return real;
        }
        if hops < 40 && let Ok(target) = fs::read_link(&current) {
            hops += 1;
            current = if target.is_absolute() { target } else { current.parent().map_or(target.clone(), |p| p.join(&target)) };
            continue;
        }
        match (current.parent(), current.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_owned());
                current = parent.to_owned();
            }
            _ => return path.to_owned(),
        }
    }
}

/// `link` é atalho que já aponta para o alvo? O comum é o texto dele ser o alvo e resolver; senão, pelo
/// caminho resolvido dos dois.
fn points_to(link: &Path, target: &Path) -> bool {
    let Ok(text) = fs::read_link(link) else { return false };
    (plain(&text) == target && exists(link)) || realpath(link) == realpath(target)
}

/// O texto do link sem o prefixo `\\?\` que o Windows devolve.
fn plain(text: &Path) -> &Path {
    #[cfg(windows)]
    if let Some(rest) = text.to_str().and_then(|t| t.strip_prefix(r"\\?\")) { return Path::new(rest); }
    text
}

/// Ordem do `sorted(Path)`: ponto de código no POSIX, caminho em minúsculas no Windows.
fn sort_names(names: &mut [OsString]) {
    if cfg!(windows) { names.sort_by_cached_key(|n| n.to_string_lossy().to_lowercase()) } else { names.sort() }
}

/// Ordem de ponto de código do Python, com o surrogate solto no lugar dele.
fn py_order(a: &str, b: &str) -> std::cmp::Ordering { a.chars().map(py::py_code).cmp(b.chars().map(py::py_code)) }

// ── JSON como o Python lê, compara e grava ────────────────────────────────────────────────────

/// `json.loads(path.read_text("utf-8"))`: ausente é `None`; surrogate solto é aceito.
fn read_json(path: &Path) -> std::result::Result<Option<Value>, String> {
    // Leitura simples, como a do Python: a que atravessa a troca do Windows espera em todo arquivo
    // ausente, e a reconciliação lê vários que costumam faltar.
    parse_json(path, fs::read(path))
}

#[cfg(test)]
thread_local! {
    /// Os caminhos lidos por `read_claude_json`, para os testes conferirem quem passa por ela.
    static REPLACED_READS: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `read_json` de um `.claude.json`, que o CLI vivo regrava por tmp+rename: no Windows a leitura no meio
/// da troca o vê ausente por um instante, e a semeadura daria a conta nova por vazia. Ele quase sempre
/// existe, então a espera do ausente quase nunca acontece.
fn read_claude_json(path: &Path) -> std::result::Result<Option<Value>, String> {
    #[cfg(test)]
    REPLACED_READS.with(|reads| reads.borrow_mut().push(path.to_owned()));
    parse_json(path, hangar_core::fs::read_replaced(path))
}

fn parse_json(path: &Path, read: io::Result<Vec<u8>>) -> std::result::Result<Option<Value>, String> {
    let bytes = match read {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).or_else(|error| pyjson::loads_lossless(&text).ok_or(error)).map(Some).map_err(|e| e.to_string())
}

/// `==` do Python: `1 == 1.0 == True`, dict sem ordem. Troca só de tipo não é mudança.
fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(p, q)),
        (Value::Object(x), Value::Object(y)) => py_eq_map(x, y),
        _ => match ((py::int_of(a), py::number(a)), (py::int_of(b), py::number(b))) {
            ((Some(x), _), (Some(y), _)) => x == y,
            ((None, Some(x)), (None, Some(y))) => x == y,
            ((Some(i), _), (None, Some(f))) | ((None, Some(f)), (Some(i), _)) => f.fract() == 0.0 && f.abs() < 1e30 && f as i128 == i,
            _ => false,
        },
    }
}

fn py_eq_map(a: &Map<String, Value>, b: &Map<String, Value>) -> bool {
    a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| py_eq(v, w)))
}

/// Grava por temporário e troca: um CLI vivo lendo o arquivo no meio receberia JSON truncado. O temporário nasce só do
/// dono, porque o texto pode ter credencial, e sai com a permissão que o arquivo já tinha.
fn write_replacing(path: &Path, text: &str) -> Result<()> {
    let temp = sibling(path);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&temp).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        #[cfg(unix)]
        match fs::metadata(path) {
            Ok(before) => file.set_permissions(before.permissions())?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(())
    });
    let replaced = written.at(&temp).and_then(|()| hangar_core::fs::replace(&temp, path).between(&temp, path));
    if replaced.is_err() { let _ = fs::remove_file(&temp); }
    replaced
}

// ── travas ────────────────────────────────────────────────────────────────────────────────────

/// Trava de arquivo presa até o fim da chamada.
struct Held(fs::File);

impl Drop for Held {
    fn drop(&mut self) { let _ = self.0.unlock(); }
}

pub use super::wait::Wait;

/// A recusa no limite com o fim dela no diário: sem ele, a reconciliação que não terminou não deixava rastro.
pub fn late_outcome(limit: Duration) -> Outcome {
    let mut end = event("conta.reconciliar.fim", "erro", &hangar_core::ids::random_hex(8));
    end["codigo"] = json!("limite");
    end["ms"] = json!(limit.as_millis() as u64);
    let detail = format!("a reconciliação da conta passou do limite de {} s", limit.as_secs_f64());
    Outcome { result: Err(refused(detail)), diary: vec![end] }
}

/// Exclusiva, tentando até `deadline`; `None` = o prazo passou com ela presa por outro processo. Esperar
/// sem fim prenderia quem chama com a trava largada por um processo travado.
fn lock(path: &Path, create: bool, deadline: Instant) -> Result<Option<Held>> {
    let mut options = fs::OpenOptions::new();
    if create { options.read(true).append(true).create(true) } else { options.read(true).write(true) };
    let file = options.open(path).at(path)?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(Held(file))),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Err(fs::TryLockError::WouldBlock) => return Ok(None),
            Err(fs::TryLockError::Error(error)) => return Err(ConfigError::Io(error, path.display().to_string())),
        }
    }
}

// ── a reconciliação ───────────────────────────────────────────────────────────────────────────

/// `~/.claude-<nome>`, recusando o nome fora da regra (barra, `..` e quebra de linha incluídas).
pub fn account_dir(home: &Path, name: &str) -> Result<PathBuf> {
    if !super::catalog::valid_name(name) { return Err(refused(NAME_REFUSED)); }
    Ok(home.join(format!(".claude-{name}")))
}

/// Pasta de conta de verdade: diretório real com marcador real e sem pendência (nem link morto).
pub fn is_account(dir: &Path) -> bool {
    storage::real_dir(dir) && !storage::pending(dir) && storage::real_file(&dir.join(CLAUDE_MARKER))
}

/// `contas.reconciliar` sob a guarda que quem chama já segura: confere a conta e pega as travas.
/// `principal` é o `.claude.json` que a conta padrão lê (`AccountEnvironment::known_default_claude_json`):
/// a fonte dos `mcpServers` que o espelho leva às contas; `None` (quem chama não sabe qual é) não espelha.
pub fn reconcile_account(home: &Path, principal: Option<&Path>, name: &str, project: Option<&str>, wait: Wait) -> Outcome {
    match account_dir(home, name) {
        Ok(dir) => reconcile_dir(home, principal, &dir, project, wait),
        Err(error) => Outcome::failed(error),
    }
}

/// A conta na pasta dada, que pode estar fora do HOME (as do `CP_CLAUDE_CONFIG_DIRS`).
pub fn reconcile_dir(home: &Path, principal: Option<&Path>, dir: &Path, project: Option<&str>, wait: Wait) -> Outcome {
    if !is_account(dir) { return Outcome::failed(refused(format!("{} não é uma conta criada pelo hangar", dir.display()))); }
    reconcile_locked(home, principal, dir, project, CLAUDE_MARKER, wait)
}

/// Trava compartilhada (duas contas devolvendo o mesmo arquivo ao `~/.claude`) e depois a da conta
/// (no seed, a da pendência), sempre nessa ordem; soltas ao sair, também em erro.
pub fn reconcile_locked(home: &Path, principal: Option<&Path>, dir: &Path, project: Option<&str>, lock_name: &str, wait: Wait) -> Outcome {
    let take = |path: &Path, create: bool| -> std::result::Result<Held, Outcome> {
        match lock(path, create, wait.deadline()) {
            Ok(Some(held)) => Ok(held),
            Ok(None) => Err(match wait {
                Wait::Each(each) => Outcome::failed(refused(format!("a trava {} ficou presa por outro processo por mais de {} s",
                    path.display(), each.as_secs()))),
                Wait::Within { limit, .. } => late_outcome(limit),
            }),
            Err(error) => Err(Outcome::failed(error)),
        }
    };
    let _shared = match take(&home.join(".hangar-contas.lock"), true) { Ok(held) => held, Err(outcome) => return outcome };
    let _own = match take(&dir.join(lock_name), false) { Ok(held) => held, Err(outcome) => return outcome };
    if let Wait::Within { limit, deadline } = wait && Instant::now() >= deadline { return late_outcome(limit); }
    reconcile(home, principal, dir, project)
}

/// O corpo, sem travas: quem chama já as segura.
pub fn reconcile(home: &Path, principal: Option<&Path>, dir: &Path, project: Option<&str>) -> Outcome {
    let op = hangar_core::ids::random_hex(8);
    let started = Instant::now();
    let mut diary = vec![event("conta.reconciliar.inicio", "ok", &op)];
    let result = steps(home, principal, dir, project, &op, &mut diary);
    let mut end = event("conta.reconciliar.fim", if result.is_ok() { "ok" } else { "erro" }, &op);
    end["codigo"] = json!(if result.is_ok() { "retornou" } else { "excecao" });
    end["ms"] = json!(started.elapsed().as_millis() as u64);
    if let Err(error) = &result {
        end["erro_tipo"] = json!(match error { ConfigError::Refused(_) => "ContaError", ConfigError::Io(..) => "OSError" });
        if let ConfigError::Io(error, _) = error && let Some(code) = error.raw_os_error() { end["errno"] = json!(code); }
    }
    diary.push(end);
    Outcome { result, diary }
}

fn event(event_name: &str, level: &str, op: &str) -> Value {
    json!({"evento": event_name, "nivel": level, "provider": "claude", "operacao": op})
}

pub fn account_id(dir: &Path) -> String { sha256_hex(&dir.to_string_lossy(), 8) }

/// Os primeiros `bytes` bytes do SHA-256 de `text`, em hexadecimal.
fn sha256_hex(text: &str, bytes: usize) -> String {
    ring::digest::digest(&ring::digest::SHA256, text.as_bytes()).as_ref().iter().take(bytes).map(|b| format!("{b:02x}")).collect()
}

/// O nome da gaveta da memória do projeto: `memory-<projeto>`. O nome da pasta do projeto pode chegar
/// perto dos 255 bytes de um nome de arquivo, e o prefixo e o `.N` passariam do limite: aí fica o começo
/// do projeto e o hash dele, estável e um por projeto.
fn memory_drawer_name(project: &str) -> String {
    const MAX: usize = 200;
    let full = format!("memory-{project}");
    if full.len() <= MAX { return full; }
    let hash = sha256_hex(project, 6);
    let mut cut = MAX - "memory--".len() - hash.len();
    while !project.is_char_boundary(cut) { cut -= 1; }
    format!("memory-{}-{hash}", &project[..cut])
}

/// O que não sincronizou vira aviso e o resto segue: abrir a sessão importa mais. A conta em criação
/// (`strict`) ainda recusa na primeira falha, para não nascer pela metade.
struct Report { strict: bool, warnings: Vec<String> }

impl Report {
    fn fail(&mut self, error: ConfigError) -> Result<()> {
        if self.strict { return Err(error); }
        self.warnings.push(match error {
            ConfigError::Refused(detail) => detail,
            error => format!("não consegui sincronizar {error}"),
        });
        Ok(())
    }
    /// Guarda o aviso do passo; `false` = o passo falhou, e o que depende dele não roda.
    fn keep(&mut self, done: Result<Option<String>>) -> Result<bool> {
        match done {
            Ok(warning) => { self.warnings.extend(warning); Ok(true) }
            Err(error) => self.fail(error).map(|()| false),
        }
    }
    fn unlink_dead(&mut self, paths: Result<Vec<PathBuf>>) -> Result<()> {
        let paths = match paths { Ok(paths) => paths, Err(error) => return self.fail(error) };
        for path in paths.iter().filter(|p| is_symlink(p) && !exists(p)) {
            self.keep(unlink(path).at(path).map(|()| None))?;
        }
        Ok(())
    }
}

/// Os caminhos dentro de `dir`; a leitura que para no meio não conta como lista.
fn listed(dir: &Path) -> Result<Vec<PathBuf>> {
    fs::read_dir(dir).at(dir)?.map(|entry| entry.map(|e| e.path()).at(dir)).collect()
}

fn steps(home: &Path, principal: Option<&Path>, dir: &Path, project: Option<&str>, op: &str, diary: &mut Vec<Value>) -> Result<Vec<String>> {
    // O projeto entra em caminho: absoluto, `..` ou barra escapariam de `~/.claude/projects`.
    if let Some(project) = project
        && (project.is_empty() || !project.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')) {
        return Err(refused("projeto inválido"));
    }
    let log_stage = |diary: &mut Vec<Value>, stage: &str, id: bool| {
        let mut e = event("conta.reconciliar.etapa", "ok", op);
        e["etapa"] = json!(stage);
        if id { e["conta_id"] = json!(account_id(dir)); }
        diary.push(e);
    };
    let conclude = |diary: &mut Vec<Value>, warnings: Vec<String>| {
        let mut done = event("conta.reconciliar.concluiu", if warnings.is_empty() { "ok" } else { "aviso" }, op);
        done["quantidade"] = json!(warnings.len());
        done["codigo"] = json!(if warnings.is_empty() { "ok" } else { "com_avisos" });
        diary.push(done);
        warnings
    };
    let shared = home.join(".claude");
    let mut report = Report { strict: storage::pending(dir), warnings: Vec::new() };
    log_stage(diary, "ligar_arquivos", true);
    let mut names: Vec<OsString> = match listed(&shared) {
        Ok(paths) => paths.iter().filter_map(|p| p.file_name()).map(ToOwned::to_owned).collect(),
        Err(error) => {
            // Sem o `~/.claude` todo atalho parece morto: a conta fica como está.
            report.fail(error)?;
            return Ok(conclude(diary, report.warnings));
        }
    };
    sort_names(&mut names);
    for name in names {
        let (target, destination) = (shared.join(&name), dir.join(&name));
        let text = name.to_str().unwrap_or_default();
        if ACCOUNT_RUNTIME.contains(&text) {
            // Atalho de runtime de versão antiga: senão a conta segue gravando o runtime dela no compartilhado.
            if !points_to(&destination, &target) { continue; }
            if text == "sessions" {
                let mut event = event("conta.reconciliar.sessions_link", "ok", op);
                // Uma leitura dos processos para a troca inteira: no Windows cada leitura nova é uma captura.
                let procs = hangar_session_base::list::procs::SystemProcs::default();
                let swapped = unlink_sessions(&destination, &target, &|pid| account_process(&procs, pid, dir), &mut event);
                diary.push(event);
                report.keep(swapped.map(|()| None))?;
            } else {
                report.keep(unlink(&destination).at(&destination).map(|()| None))?;
            }
            continue;
        }
        if NEVER_LINK.contains(&text) { continue; }
        if points_to(&destination, &target) { continue; }
        // O que não saiu do lugar não é coberto pelo atalho.
        if (is_symlink(&destination) || exists(&destination)) && !report.keep(collide(dir, &destination, &target))? { continue; }
        report.keep(link(&destination, &target).map(|()| None))?;
    }
    log_stage(diary, "espelhar_settings", false);
    let mirrored = report.keep(seed_settings(home, dir))?;
    log_stage(diary, "conferir_plugins", false);
    let registry_warnings = share_plugin_registry(home);
    let checked = match check_plugins(home, dir) {
        Ok(checked) => checked,
        Err(error) => {
            // O `settings.json` que não espelhou já avisou por que não se lê.
            if mirrored { report.fail(error)?; }
            Vec::new()
        }
    };
    // O `check_plugins` já avisa quando não consegue ler o installed_plugins.json.
    let unread = format!("plugins: não consegui ler {}:", shared.join("plugins").join("installed_plugins.json").display());
    let reported = checked.iter().any(|c| c.starts_with(&unread));
    report.warnings.extend(registry_warnings.into_iter().filter(|w| !(reported && w.starts_with(&unread))));
    report.warnings.extend(checked);
    log_stage(diary, "espelhar_config", false);
    report.keep(mirror_claude_json(home, principal, dir))?;
    // Atalho para o que sumiu do compartilhado, e qualquer outro link morto no topo.
    report.unlink_dead(listed(dir))?;
    log_stage(diary, "ligar_memoria", false);
    link_memory(home, dir, project, &mut report)?;
    Ok(conclude(diary, report.warnings))
}

/// Troca atômica pelo atalho: `unlink` + `symlink` deixava um instante sem o caminho para o CLI vivo.
fn link(destination: &Path, target: &Path) -> Result<()> {
    let temp = sibling(destination);
    if is_symlink(&temp) || exists(&temp) {
        return Err(refused(format!("{} já existe — reconciliação anterior deixou lixo?", name_of(&temp))));
    }
    // Nunca cai para cópia: ela passaria a divergir do original calada.
    make_symlink(target, &temp).map_err(|e| refused(format!("não consegui criar o atalho {}: {} -> {}: {e}. {SYMLINK_HINT}",
        name_of(destination), target.display(), temp.display())))?;
    hangar_core::fs::replace(&temp, destination).between(&temp, destination)
}

/// O caminho existe e não é o atalho esperado. Tipo incompatível vai para a gaveta; arquivo contra
/// arquivo funde (a mudança sobe); link inesperado nunca é seguido (vazaria o alvo externo).
fn collide(dir: &Path, destination: &Path, target: &Path) -> Result<Option<String>> {
    if is_symlink(destination) || is_dir(destination) || !is_file(destination) || !is_file(target) {
        return drawer(dir, destination).map(Some);
    }
    if !same_bytes(destination, target)? {
        copy_file(destination, target)?;
        unlink(destination).at(destination)?;
        return Ok(Some(format!("'{}' foi alterado dentro desta conta; a mudança subiu pro ~/.claude", name_of(destination))));
    }
    unlink(destination).at(destination)?;
    Ok(None)
}

/// `str.isdigit` do Python 3.14 (Unicode 16): decimais e os dígitos sobrescritos, circulados etc.
pub fn py_isdigit(c: char) -> bool {
    const DIGITS: [(u32, u32); 90] = [(0x30, 0x39), (0xB2, 0xB3), (0xB9, 0xB9), (0x660, 0x669), (0x6F0, 0x6F9), (0x7C0, 0x7C9),
        (0x966, 0x96F), (0x9E6, 0x9EF), (0xA66, 0xA6F), (0xAE6, 0xAEF), (0xB66, 0xB6F), (0xBE6, 0xBEF), (0xC66, 0xC6F),
        (0xCE6, 0xCEF), (0xD66, 0xD6F), (0xDE6, 0xDEF), (0xE50, 0xE59), (0xED0, 0xED9), (0xF20, 0xF29), (0x1040, 0x1049),
        (0x1090, 0x1099), (0x1369, 0x1371), (0x17E0, 0x17E9), (0x1810, 0x1819), (0x1946, 0x194F), (0x19D0, 0x19DA),
        (0x1A80, 0x1A89), (0x1A90, 0x1A99), (0x1B50, 0x1B59), (0x1BB0, 0x1BB9), (0x1C40, 0x1C49), (0x1C50, 0x1C59),
        (0x2070, 0x2070), (0x2074, 0x2079), (0x2080, 0x2089), (0x2460, 0x2468), (0x2474, 0x247C), (0x2488, 0x2490),
        (0x24EA, 0x24EA), (0x24F5, 0x24FD), (0x24FF, 0x24FF), (0x2776, 0x277E), (0x2780, 0x2788), (0x278A, 0x2792),
        (0xA620, 0xA629), (0xA8D0, 0xA8D9), (0xA900, 0xA909), (0xA9D0, 0xA9D9), (0xA9F0, 0xA9F9), (0xAA50, 0xAA59),
        (0xABF0, 0xABF9), (0xFF10, 0xFF19), (0x104A0, 0x104A9), (0x10A40, 0x10A43), (0x10D30, 0x10D39), (0x10D40, 0x10D49),
        (0x10E60, 0x10E68), (0x11052, 0x1105A), (0x11066, 0x1106F), (0x110F0, 0x110F9), (0x11136, 0x1113F), (0x111D0, 0x111D9),
        (0x112F0, 0x112F9), (0x11450, 0x11459), (0x114D0, 0x114D9), (0x11650, 0x11659), (0x116C0, 0x116C9), (0x116D0, 0x116E3),
        (0x11730, 0x11739), (0x118E0, 0x118E9), (0x11950, 0x11959), (0x11BF0, 0x11BF9), (0x11C50, 0x11C59), (0x11D50, 0x11D59),
        (0x11DA0, 0x11DA9), (0x11F50, 0x11F59), (0x16130, 0x16139), (0x16A60, 0x16A69), (0x16AC0, 0x16AC9), (0x16B50, 0x16B59),
        (0x16D70, 0x16D79), (0x1CCF0, 0x1CCF9), (0x1D7CE, 0x1D7FF), (0x1E140, 0x1E149), (0x1E2F0, 0x1E2F9), (0x1E4F0, 0x1E4F9),
        (0x1E5F1, 0x1E5FA), (0x1E950, 0x1E959), (0x1F100, 0x1F10A), (0x1FBF0, 0x1FBF9)];
    let c = c as u32;
    DIGITS.binary_search_by(|&(lo, hi)| if hi < c { std::cmp::Ordering::Less } else if lo > c { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal }).is_ok()
}

/// O nome de origem de uma entrada da gaveta: sem o sufixo `.N` que a gaveta põe.
fn origin(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((base, last)) if !base.is_empty() && !last.is_empty() && last.chars().all(py_isdigit) => base,
        _ => name,
    }
}

fn mtime(meta: &fs::Metadata) -> f64 {
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs() as f64 + f64::from(d.subsec_nanos()) * 1e-9)
}

/// Move para `.drift/<nome>.N` (a menor vaga livre) e guarda só as `DRIFT_CAP` mais novas do mesmo nome.
fn drawer(dir: &Path, destination: &Path) -> Result<String> { drawer_as(dir, destination, &name_of(destination)) }

/// `drawer` com o nome de gaveta dado: a memória de cada projeto vai como `memory-<projeto>`, e o teto
/// conta por projeto (com um `memory` só, o quarto projeto levava a de outro).
fn drawer_as(dir: &Path, destination: &Path, name: &str) -> Result<String> {
    drawer_with(dir, destination, name, &|from, to| fs::rename(from, to))
}

/// O link com o mesmo texto, sem segui-lo (no Windows, link de arquivo, como o `os.symlink` do `shutil`).
fn relink(text: &Path, at: &Path) -> io::Result<()> {
    #[cfg(unix)]
    { std::os::unix::fs::symlink(text, at) }
    #[cfg(windows)]
    { std::os::windows::fs::symlink_file(text, at) }
}

/// Acesso e modificação de `meta` em `path`, e depois o modo (o `copystat`: o modo por último, para um
/// modo sem escrita não barrar as datas).
pub fn copy_stat(path: &Path, meta: &fs::Metadata) -> Result<()> {
    let times = fs::FileTimes::new().set_accessed(meta.accessed().at(path)?).set_modified(meta.modified().at(path)?);
    #[cfg(unix)]
    let file = fs::File::open(path).at(path)?;
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_WRITE_ATTRIBUTES e FILE_FLAG_BACKUP_SEMANTICS: abre pasta também.
        fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(path).at(path)?
    };
    file.set_times(times).at(path)?;
    drop(file);
    fs::set_permissions(path, meta.permissions()).at(path)
}

/// `copy2`: os bytes, depois datas e modo. Pasta ou arquivo especial (FIFO) não é copiado: abrir um FIFO
/// para leitura esperaria um escritor para sempre.
fn copy2(from: &Path, to: &Path, meta: &fs::Metadata) -> Result<()> {
    if !meta.is_file() { return Err(ConfigError::Io(io::Error::other("não é um arquivo comum"), from.display().to_string())); }
    copy_file(from, to)?;
    copy_stat(to, meta)
}

/// `copytree(symlinks=True)`: links ficam links, sem seguir; a pasta recebe datas e modo por último.
fn copy_tree(from: &Path, to: &Path) -> Result<()> { copy_tree_without(from, to, &[]) }

/// `skip`: nomes do primeiro nível que quem chama copia de outro jeito.
pub fn copy_tree_without(from: &Path, to: &Path, skip: &[&str]) -> Result<()> {
    fs::create_dir(to).at(to)?;
    for entry in fs::read_dir(from).at(from)? {
        let source = entry.at(from)?.path();
        let name = source.file_name().unwrap_or_default();
        if skip.iter().any(|skip| name == std::ffi::OsStr::new(skip)) { continue; }
        let target = to.join(name);
        let meta = fs::symlink_metadata(&source).at(&source)?;
        // ponytail: o link interno não guarda o próprio mtime (o `copystat` do Python guardava); a poda
        // só lê o das entradas do topo da gaveta.
        if meta.file_type().is_symlink() {
            relink(&fs::read_link(&source).at(&source)?, &target).between(&source, &target)?;
        } else if meta.is_dir() {
            copy_tree(&source, &target)?;
        } else {
            copy2(&source, &target, &meta)?;
        }
    }
    copy_stat(to, &fs::metadata(from).at(from)?)
}

/// `shutil.move` para uma vaga livre: `rename`; se ele falha (outro volume, link morto na vaga), copia
/// sem seguir link, com datas e modo, e só apaga a origem depois da cópia inteira. Cópia que falha
/// deixa a origem intacta (o destino pode ficar pela metade, como no Python).
fn move_entry(from: &Path, to: &Path, rename: &dyn Fn(&Path, &Path) -> io::Result<()>) -> Result<()> {
    if rename(from, to).is_ok() { return Ok(()); }
    let meta = fs::symlink_metadata(from).at(from)?;
    if meta.file_type().is_symlink() {
        relink(&fs::read_link(from).at(from)?, to).between(from, to)?;
        return unlink(from).at(from);
    }
    if meta.is_dir() {
        copy_tree(from, to)?;
        return fs::remove_dir_all(from).at(from);
    }
    copy2(from, to, &meta)?;
    unlink(from).at(from)
}

/// `drawer` com o `rename` dado: os testes simulam o outro volume (EXDEV).
fn drawer_with(dir: &Path, destination: &Path, name: &str, rename: &dyn Fn(&Path, &Path) -> io::Result<()>) -> Result<String> {
    let drift = dir.join(".drift");
    if is_symlink(&drift) || (exists(&drift) && !is_dir(&drift)) {
        // Gaveta apontando para fora levaria as entradas, e a poda, para o diretório externo.
        return Err(refused("a gaveta .drift desta conta é um symlink ou não é uma pasta"));
    }
    mkdir(&drift).at(&drift)?;
    let mut n = 1;
    // Link morto ocupa a vaga: dado como livre, a pasta não entrava nele e o arquivo o sobrescrevia.
    while fs::symlink_metadata(drift.join(format!("{name}.{n}"))).is_ok() { n += 1; }
    let slot = drift.join(format!("{name}.{n}"));
    move_entry(destination, &slot, rename)?;
    // Teto por nome de origem: pela gaveta inteira, três `skills` levavam o único `hooks.1`.
    // A recém-movida fica fora da poda: podada, o aviso "movido pra .drift/…" mentiria.
    let mut siblings = Vec::new();
    for entry in fs::read_dir(&drift).at(&drift)? {
        let path = entry.at(&drift)?.path();
        if path != slot && origin(&name_of(&path)) == name {
            // lstat: a entrada pode ser link, e o alvo quebrado não pode parar a poda.
            siblings.push((mtime(&fs::symlink_metadata(&path).at(&path)?), path));
        }
    }
    siblings.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (_, old) in siblings.into_iter().skip(DRIFT_CAP - 1) {
        if is_symlink(&old) || is_file(&old) { unlink(&old).at(&old)?; } else { let _ = fs::remove_dir_all(&old); }
    }
    Ok(format!("'{name}' era local nesta conta; movido pra .drift/{name}.{n}"))
}

/// `projects/` é real por conta (custo por pasta); só o `memory/` de cada projeto é atalho.
fn link_memory(home: &Path, dir: &Path, project: Option<&str>, report: &mut Report) -> Result<()> {
    let root = home.join(".claude").join("projects");
    // Entrada que não é pasta sai pelo `is_dir` do alvo, logo abaixo.
    let mut names: std::collections::BTreeSet<OsString> = match fs::create_dir_all(&root).at(&root).and_then(|()| listed(&root)) {
        Ok(paths) => paths.iter().filter_map(|p| p.file_name()).map(ToOwned::to_owned).collect(),
        Err(error) => { report.fail(error)?; Default::default() }
    };
    if let Some(project) = project {
        let memory = root.join(project).join("memory");
        if report.keep(fs::create_dir_all(&memory).at(&memory).map(|()| None))? { names.insert(project.into()); }
    }
    for name in names {
        let target = root.join(&name).join("memory");
        if !is_dir(&target) { continue; }
        let local = dir.join("projects").join(&name);
        let destination = local.join("memory");
        if points_to(&destination, &target) { continue; }
        if !report.keep(fs::create_dir_all(&local).at(&local).map(|()| None))? { continue; }
        // O alvo é pasta: o que estiver no lugar nunca funde, vai para a gaveta com o nome do projeto.
        if (is_symlink(&destination) || exists(&destination))
            && !report.keep(drawer_as(dir, &destination, &memory_drawer_name(&name.to_string_lossy())).map(Some))? { continue; }
        report.keep(link(&destination, &target).map(|()| None))?;
    }
    // A poda do topo não alcança `projects/`: sem esta passada o link morto ficava para sempre.
    let projects = dir.join("projects");
    if is_dir(&projects) {
        report.unlink_dead(listed(&projects).map(|found| found.iter().map(|p| p.join("memory")).collect()))?;
    }
    Ok(())
}

/// `settings.json` é cópia, não atalho (o CLI regravava o compartilhado pelo link). O link do layout
/// antigo vira cópia; link para outro lugar vai para a gaveta; cópia existente recebe o espelho.
fn seed_settings(home: &Path, dir: &Path) -> Result<Option<String>> {
    let target = home.join(".claude").join("settings.json");
    let destination = dir.join("settings.json");
    let mut warning = None;
    let old_link = is_symlink(&destination);
    if !old_link && exists(&destination) { return mirror_settings(&target, &destination); }
    let seed = is_file(&target);
    // Principal quebrado não vira a cópia da conta: ela seguiria ilegível depois de consertado o principal.
    if seed && !matches!(read_json(&target).map_err(|e| refused(format!("não consegui ler o settings.json principal: {e}")))?,
        None | Some(Value::Object(_))) {
        return Err(refused("o settings.json principal não é um objeto JSON — não dá pra copiar pra conta"));
    }
    if old_link {
        if points_to(&destination, &target) { unlink(&destination).at(&destination)?; } else { warning = Some(drawer(dir, &destination)?); }
    }
    if seed { copy_file(&target, &destination)?; }
    Ok(warning)
}

/// O principal manda em toda chave que tem; o que só a cópia tem fica, e ausência no principal não
/// apaga. `enabledPlugins` mescla por plugin (o `claude plugin install` da conta liga só na cópia).
/// Avisa quando desfaz algo que a cópia tinha com outro valor; nunca escreve no principal.
fn mirror_settings(target: &Path, destination: &Path) -> Result<Option<String>> {
    let failed = |e: String| refused(format!("não consegui espelhar o settings.json pra conta: {e}"));
    let Some(principal) = read_json(target).map_err(failed)? else { return Ok(None) };
    let Some(copy) = read_json(destination).map_err(failed)? else { return Ok(None) };
    let (Value::Object(principal), Value::Object(copy)) = (principal, copy) else {
        return Err(refused("settings.json não é um objeto JSON — não dá pra espelhar pra conta"));
    };
    // Plugin só acrescentado pelo principal não desfaz nada: o `enabledPlugins` conta como desfeito só
    // quando algum plugin mudou de valor.
    let mut theirs = principal;
    let mut plugins_undone = None;
    if let (Some(Value::Object(ours)), Some(Value::Object(plugins))) = (copy.get("enabledPlugins"), theirs.get("enabledPlugins")) {
        let (merged, undone) = overlay(ours, plugins);
        plugins_undone = Some(!undone.is_empty());
        theirs.insert("enabledPlugins".into(), Value::Object(merged));
    }
    let (merged, mut undone) = overlay(&copy, &theirs);
    if py_eq_map(&merged, &copy) { return Ok(None); }
    if plugins_undone == Some(false) { undone.retain(|k| k != "enabledPlugins"); }
    let text = pyjson::dumps_indent(&Value::Object(merged), 2, false) + "\n";
    if text.chars().any(py::is_marker) {
        return Err(refused("settings.json tem texto com surrogate solto, que não dá pra gravar em UTF-8 — não dá pra espelhar pra conta"));
    }
    write_replacing(destination, &text)?;
    Ok((!undone.is_empty()).then(|| format!("settings.json: o principal sobrescreveu {} na cópia desta conta", undone.join(", "))))
}

/// Leva o settings.json principal às contas da home sem esperar a próxima sessão de cada uma. Devolve as que ficaram sem
/// ele, com o motivo.
pub fn mirror_to_accounts(home: &Path, wait: Wait) -> Vec<String> {
    list(home).into_iter().filter_map(|name| {
        let mirror = || -> Result<Option<String>> {
            let dir = account_dir(home, &name)?;
            let Some(_held) = hold(home, &dir, wait)? else { return Ok(None) };
            seed_settings(home, &dir)
        };
        match mirror() {
            Ok(warning) => { if let Some(warning) = warning { tracing::info!(account = %name, "conta: {warning}"); } None }
            Err(error) => Some(format!("{name}: {}", error.cause())),
        }
    }).collect()
}

/// O que uma limpeza das contas fez, cada conta pelo nome.
#[derive(Debug, Default)]
pub struct Erased {
    /// O que saiu de cada uma, para `give_back_to_accounts`.
    pub taken: Vec<(String, Vec<(Vec<String>, Value)>)>,
    /// As que não se leem ou não se regravam: ficam como estão, com o motivo.
    pub unread: Vec<String>,
    /// As que têm o valor e estavam ocupadas ou recusaram a gravação, com o motivo.
    pub blocked: Vec<String>,
}

/// Por que uma conta ficou como estava.
enum Missed { Unread(String), Blocked(String) }

impl From<ConfigError> for Missed {
    fn from(error: ConfigError) -> Self { Missed::Blocked(error.cause()) }
}

/// Tira das contas da home o que está saindo do principal, só onde `leaves` deixa: o espelho nunca apaga. `principal` é o
/// arquivo de onde saiu, `file` o nome da cópia na pasta da conta, e cada item, o caminho dentro dela e o valor. As contas de
/// `spared` não são tocadas.
pub fn erase_from_accounts(home: &Path, principal: &Path, file: &str, gone: &[(Vec<String>, Value)], spared: &BTreeSet<String>, wait: Wait) -> Erased {
    let mut erased = Erased::default();
    for name in list(home).into_iter().filter(|name| !spared.contains(name)) {
        let erase = || -> std::result::Result<Vec<(Vec<String>, Value)>, Missed> {
            let dir = account_dir(home, &name)?;
            let copy = dir.join(file);
            // A conta que não tem o valor não precisa dar a vez, nem impede a remoção.
            if !holds(principal, &copy, gone).map_err(Missed::Unread)? { return Ok(Vec::new()); }
            if wait.left().is_zero() { return Err(Missed::Blocked("o prazo das contas acabou".to_owned())); }
            let Some(_held) = hold(home, &dir, wait)? else { return Ok(Vec::new()) };
            erase_values(&copy, gone, wait)
        };
        match erase() {
            Ok(values) if values.is_empty() => {}
            Ok(values) => erased.taken.push((name, values)),
            Err(Missed::Unread(error)) => erased.unread.push(format!("{name}: {error}")),
            Err(Missed::Blocked(error)) => erased.blocked.push(format!("{name}: {error}")),
        }
    }
    erased
}

/// O principal não mudou: devolve às contas o que `erase_from_accounts` tirou, só onde a chave continua ausente. Devolve as
/// que ficaram sem, com o motivo; o espelho as repõe na próxima sessão delas.
pub fn give_back_to_accounts(home: &Path, file: &str, taken: &[(String, Vec<(Vec<String>, Value)>)], wait: Wait) -> Vec<String> {
    taken.iter().filter_map(|(name, values)| {
        let give = || -> std::result::Result<(), Missed> {
            let dir = account_dir(home, name)?;
            let copy = dir.join(file);
            let Some(_held) = hold(home, &dir, wait)? else { return Ok(()) };
            let _lock = lock_copy(&copy, wait)?;
            let Some(mut found) = read_copy(&copy).map_err(Missed::Unread)? else { return Ok(()) };
            let mut changed = false;
            for (path, value) in values {
                let Some((key, parents)) = path.split_last() else { continue };
                let parent = parents.iter().try_fold(&mut found, |at, key| Some(at.as_object_mut()?.entry(key.clone()).or_insert_with(|| json!({}))));
                if let Some(parent) = parent.and_then(Value::as_object_mut) && !parent.contains_key(key) {
                    parent.insert(key.clone(), value.clone());
                    changed = true;
                }
            }
            if changed { save_copy(&copy, &found) } else { Ok(()) }
        };
        give().err().map(|(Missed::Unread(error) | Missed::Blocked(error))| format!("{name}: {error}"))
    }).collect()
}

/// As travas de quem mexe no arquivo de uma conta. A guarda vem antes, como na abertura; a exclusão da conta a pede
/// exclusiva. `None`: ela deixou de ser conta.
fn hold(home: &Path, dir: &Path, wait: Wait) -> Result<Option<(Held, Held, super::AccountGuard)>> {
    let held = |path: &Path, create: bool| lock(path, create, wait.deadline())?.ok_or_else(|| refused(format!("a trava {} está ocupada", path.display())));
    let guarded = guard(home, dir, wait);
    if !is_account(dir) { return Ok(None); }
    let guarded = guarded?;
    let shared = held(&home.join(".hangar-contas.lock"), true)?;
    let own = held(&dir.join(CLAUDE_MARKER), false)?;
    Ok(Some((own, shared, guarded)))
}

/// As contas da home cuja cópia de `file` já tem algo em `path`, com qualquer valor. A que não se lê conta como tendo.
pub fn accounts_with(home: &Path, principal: &Path, file: &str, path: &[String]) -> BTreeSet<String> {
    list(home).into_iter().filter(|name| {
        let Ok(dir) = account_dir(home, name) else { return true };
        let copy = dir.join(file);
        if is_principal(principal, &copy) { return false; }
        read_copy(&copy).map_or(true, |found| {
            found.is_some_and(|found| path.iter().try_fold(&found, |at, key| at.get(key)).is_some())
        })
    }).collect()
}

/// O atalho de versão antiga, ou a pasta desta conta como padrão: o arquivo é o próprio principal. O que não existe também não
/// guarda nada da conta.
fn is_principal(principal: &Path, copy: &Path) -> bool {
    is_symlink(copy) || !exists(copy) || hangar_core::fs::same_file(principal, copy)
}

fn read_copy(copy: &Path) -> std::result::Result<Option<Value>, String> {
    if copy.file_name().is_some_and(|name| name == ".claude.json") { read_claude_json(copy) } else { read_json(copy) }
}

/// A cópia da conta tem um dos valores, e não é o próprio principal.
fn holds(principal: &Path, copy: &Path, gone: &[(Vec<String>, Value)]) -> std::result::Result<bool, String> {
    if is_principal(principal, copy) { return Ok(false); }
    let found = read_copy(copy)?;
    Ok(found.is_some_and(|found| gone.iter().any(|(path, value)| path.iter().try_fold(&found, |at, key| at.get(key)).is_some_and(|now| leaves(path, now, value)))))
}

/// O valor da conta sai com o do principal. Plugin sai ligado ou desligado: o "ligado" que sobrasse numa conta faria o Claude
/// instalá-lo de novo na próxima sessão dela.
fn leaves(path: &[String], now: &Value, value: &Value) -> bool {
    path.first().is_some_and(|key| key == "enabledPlugins") || py_eq(now, value)
}

/// Uma sessão viva da conta grava o mesmo arquivo. A espera cabe no que resta do prazo.
fn lock_copy(copy: &Path, wait: Wait) -> Result<hangar_core::config_lock::ConfigLock> {
    let left = wait.left().min(hangar_core::config_lock::WAIT);
    hangar_core::config_lock::lock_config_within(copy, left).map_err(|error| refused(error.to_string()))
}

fn erase_values(copy: &Path, gone: &[(Vec<String>, Value)], wait: Wait) -> std::result::Result<Vec<(Vec<String>, Value)>, Missed> {
    let _lock = lock_copy(copy, wait)?;
    let Some(mut found) = read_copy(copy).map_err(Missed::Unread)? else { return Ok(Vec::new()) };
    let mut taken = Vec::new();
    for (path, value) in gone {
        let Some((key, parents)) = path.split_last() else { continue };
        let parent = parents.iter().try_fold(&mut found, |at, key| at.get_mut(key)).and_then(Value::as_object_mut);
        if let Some(parent) = parent && parent.get(key).is_some_and(|now| leaves(path, now, value)) {
            taken.extend(parent.shift_remove(key).map(|old| (path.clone(), old)));
        }
    }
    if !taken.is_empty() { save_copy(copy, &found)?; }
    Ok(taken)
}

fn save_copy(copy: &Path, found: &Value) -> std::result::Result<(), Missed> {
    let claude_json = copy.file_name().is_some_and(|name| name == ".claude.json");
    let text = pyjson::dumps_indent(found, 2, claude_json) + if claude_json { "" } else { "\n" };
    // Lida e com o valor: sem poder gravar, ela impede, como a ocupada.
    if text.chars().any(py::is_marker) { return Err(Missed::Blocked("o arquivo tem texto com surrogate solto".to_owned())); }
    Ok(write_replacing(copy, &text)?)
}

/// `ours` com as chaves de `theirs` por cima (a chave que já existia fica no lugar dela) e as que
/// `ours` tinha com outro valor, em ordem.
fn overlay(ours: &Map<String, Value>, theirs: &Map<String, Value>) -> (Map<String, Value>, Vec<String>) {
    let mut merged = ours.clone();
    let mut undone = Vec::new();
    for (key, value) in theirs {
        if ours.get(key).is_some_and(|was| !py_eq(was, value)) { undone.push(key.clone()); }
        merged.insert(key.clone(), value.clone());
    }
    undone.sort_by(|a, b| py_order(a, b));
    (merged, undone)
}

/// Os `mcpServers` da cópia com os do principal por cima, servidor a servidor, e os desfeitos; `None`
/// sem mudança.
fn mcp_plan(principal: &Map<String, Value>, copy: &Map<String, Value>) -> Option<(Map<String, Value>, Vec<String>)> {
    let Some(Value::Object(theirs)) = principal.get("mcpServers") else { return None };
    if theirs.is_empty() { return None; }
    let none = Map::new();
    let ours = match copy.get("mcpServers") { Some(Value::Object(m)) => m, _ => &none };
    let (merged, undone) = overlay(ours, theirs);
    (!py_eq_map(&merged, ours)).then_some((merged, undone))
}

/// Só os `mcpServers` do `.claude.json` da conta padrão (`principal`) chegam à conta: o resto do arquivo
/// (oauthAccount, projetos) é estado do CLI dela.
fn mirror_claude_json(home: &Path, principal: Option<&Path>, dir: &Path) -> Result<Option<String>> {
    let Some(principal) = principal else { return Ok(None) };
    let label = principal_label(home, principal);
    let failed = |e: String| refused(format!("não consegui espelhar o {label} pra conta: {e}"));
    let not_object = || refused(format!("{label} não é um objeto JSON — não dá pra espelhar pra conta"));
    let destination = dir.join(".claude.json");
    // A variável do servidor pode ser a pasta desta conta: o arquivo já é a fonte, e regravá-lo com uma
    // leitura velha desfaria o que o CLI gravou no meio.
    if hangar_core::fs::same_file(principal, &destination) { return Ok(None); }
    let Some(principal) = read_claude_json(principal).map_err(failed)? else { return Ok(None) };
    let Some(copy) = read_claude_json(&destination).map_err(failed)? else { return Ok(None) };
    let (Value::Object(principal), Value::Object(copy)) = (principal, copy) else { return Err(not_object()) };
    if mcp_plan(&principal, &copy).is_none() { return Ok(None); }
    // Regrava sob a trava do Claude Code, relendo dentro dela: uma sessão viva da conta grava o mesmo arquivo.
    // Sem a trava grava assim mesmo, como o Python e o próprio Claude Code.
    let _lock = hangar_core::config_lock::lock_config(&destination).inspect_err(|error| {
        tracing::warn!(code = "claude_mcp_mirror_lock_unavailable", file = %destination.display(), error = error as &dyn std::error::Error,
            "trava do .claude.json indisponível; o espelho dos MCP grava sem ela");
    }).ok();
    let mut copy = match read_claude_json(&destination).map_err(failed)? {
        None => return Ok(None),
        Some(Value::Object(copy)) => copy,
        Some(_) => return Err(not_object()),
    };
    let Some((servers, undone)) = mcp_plan(&principal, &copy) else { return Ok(None) };
    copy.insert("mcpServers".into(), Value::Object(servers));
    write_replacing(&destination, &pyjson::dumps_indent(&Value::Object(copy), 2, true))?;
    Ok((!undone.is_empty()).then(|| format!(".claude.json: o principal sobrescreveu os MCP {} na cópia desta conta", undone.join(", "))))
}

/// O que a conferência dos plugins ligados achou de errado no registro compartilhado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginFinding {
    Unreadable(String),
    NotRegistered(String),
    /// `user` diz se alguma das instalações sem pasta é de escopo de usuário.
    FolderGone { id: String, paths: Vec<String>, user: bool },
}

/// Plugin ligado no `settings.json` da conta sem instalação no compartilhado: avisa, nunca instala
/// (instalar escreveria no compartilhado a partir de uma conta). A pasta sumida o reparo de
/// `hangar_plugins::repair` reinstala pela pasta principal.
pub fn check_plugins(home: &Path, dir: &Path) -> Result<Vec<String>> {
    Ok(plugin_findings(home, dir)?.into_iter().map(|finding| match finding {
        PluginFinding::Unreadable(warning) => warning,
        PluginFinding::NotRegistered(name) => format!("plugin {name} está ligado no settings.json mas não consta em installed_plugins.json — \
            reinstalar: claude plugin install {name}"),
        PluginFinding::FolderGone { id, paths, .. } => {
            format!("plugin {id} consta instalado mas a pasta sumiu ({}) — reinstalar: claude plugin install {id}", paths.join(", "))
        }
    }).collect())
}

pub fn plugin_findings(home: &Path, dir: &Path) -> Result<Vec<PluginFinding>> {
    let Some(settings) = read_json(&dir.join("settings.json"))
        .map_err(|e| refused(format!("não consegui ler o settings.json da conta: {e}")))? else { return Ok(vec![]) };
    let Value::Object(settings) = settings else {
        return Err(refused("o settings.json da conta não é um objeto JSON — não dá pra conferir os plugins"));
    };
    let enabled = match settings.get("enabledPlugins").filter(|v| py::truthy(Some(v))) {
        None => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return Ok(vec![]),
    };
    let registry = home.join(".claude").join("plugins").join("installed_plugins.json");
    let malformed = || refused(format!("plugins: {} fora do formato esperado — não dá pra conferir os plugins", registry.display()));
    let installed = match read_json(&registry) {
        Err(e) => return Ok(vec![PluginFinding::Unreadable(format!("plugins: não consegui ler {}: {e}", registry.display()))]),
        Ok(None) => Value::Object(Map::new()),
        Ok(Some(Value::Object(data))) => data.get("plugins").filter(|v| py::truthy(Some(v))).cloned().unwrap_or_else(|| json!({})),
        Ok(Some(_)) => return Err(malformed()),
    };
    let mut names: Vec<(&String, &Value)> = enabled.iter().collect();
    names.sort_by(|a, b| py_order(a.0, b.0));
    let mut findings = Vec::new();
    for (name, on) in names {
        if !py::truthy(Some(on)) { continue; }
        let Value::Object(installed) = &installed else { return Err(malformed()) };
        let Some(entries) = installed.get(name).filter(|v| py::truthy(Some(v))) else {
            findings.push(PluginFinding::NotRegistered(name.clone()));
            continue;
        };
        let Value::Array(entries) = entries else { return Err(malformed()) };
        let (mut paths, mut user) = (Vec::new(), false);
        for entry in entries {
            let Value::Object(entry) = entry else { return Err(malformed()) };
            let gone = match entry.get("installPath") {
                Some(Value::String(path)) if !path.is_empty() => (!is_dir(Path::new(path))).then(|| path.clone()),
                path if !py::truthy(path) => Some(py::py_str(path.unwrap_or(&Value::Null))),
                // `Path(5)`: o Python levantava TypeError cru.
                _ => return Err(malformed()),
            };
            if let Some(path) = gone {
                user |= entry.get("scope").and_then(Value::as_str) == Some("user");
                paths.push(path);
            }
        }
        if !paths.is_empty() {
            findings.push(PluginFinding::FolderGone { id: name.clone(), paths, user });
        }
    }
    Ok(findings)
}

const PLUGIN_REGISTRY: [&str; 2] = ["installed_plugins.json", "known_marketplaces.json"];

/// O registro de plugins é um só para todas as contas, mas o CLI grava o caminho pela pasta da conta
/// que instalou: apagar a conta deixaria o plugin sem pasta em todas. O caminho passa ao destino real.
pub(crate) fn detach_plugin_paths(home: &Path, dir: &Path) -> Result<()> {
    let dirs = [dir.to_path_buf(), super::catalog::resolved(dir)];
    let plugins = home.join(".claude").join("plugins");
    for file in PLUGIN_REGISTRY {
        rewrite_registry(&plugins.join(file), &|path| outside(path, &dirs))?;
    }
    Ok(())
}

/// Conta apagada sem passar pelo `detach_plugin_paths` (a pasta removida à mão) não tem mais o link
/// para resolver: o caminho dela vai ao `~/.claude/plugins` quando o alvo existe lá.
pub(crate) fn share_plugin_registry(home: &Path) -> Vec<String> {
    let plugins = home.join(".claude").join("plugins");
    PLUGIN_REGISTRY.iter()
        .filter_map(|file| rewrite_registry(&plugins.join(file), &|path| shared_plugin_path(home, &plugins, path)).err())
        .map(|error| error.cause())
        .collect()
}

/// O CLI de outra conta grava o mesmo arquivo sem trava que o Hangar alcance: só grava se o arquivo
/// ainda é o que foi lido, e refaz a troca quando ele mudou no meio.
fn rewrite_registry(path: &Path, target: &dyn Fn(&Path) -> Option<PathBuf>) -> Result<()> {
    const ATTEMPTS: usize = 3;
    let unreadable = |e: String| refused(format!("plugins: não consegui ler {}: {e}", path.display()));
    let io_error = |e: io::Error| unreadable(e.to_string());
    for _ in 0..ATTEMPTS {
        let before = match fs::read(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            read => read.map_err(io_error)?,
        };
        let Some(mut data) = parse_json(path, Ok(before.clone())).map_err(unreadable)? else { return Ok(()) };
        if !repoint(&mut data, target) { return Ok(()); }
        let text = pyjson::dumps_indent(&data, 2, false);
        if text.chars().any(py::is_marker) {
            return Err(refused(format!("plugins: {} tem texto com surrogate solto, que não dá pra gravar em UTF-8", path.display())));
        }
        match fs::read(path) {
            Ok(now) if now == before => return write_replacing(path, &text),
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(io_error(error)),
            _ => {}
        }
    }
    Err(refused(format!("plugins: {} mudou {ATTEMPTS} vezes durante a troca; tente de novo", path.display())))
}

/// Todo texto que é caminho dentro da conta: o registro tem mais de um campo de caminho.
fn repoint(value: &mut Value, target: &dyn Fn(&Path) -> Option<PathBuf>) -> bool {
    match value {
        Value::Array(items) => items.iter_mut().fold(false, |changed, item| repoint(item, target) | changed),
        Value::Object(map) => map.values_mut().fold(false, |changed, item| repoint(item, target) | changed),
        Value::String(text) => match target(Path::new(text.as_str())) {
            Some(real) => { *text = real.to_string_lossy().into_owned(); true }
            None => false,
        },
        _ => false,
    }
}

/// Resolve só a primeira pasta abaixo da conta (o link `plugins`): a versão que o caminho cita pode já
/// não existir, e o caminho real ainda é o do compartilhado.
fn outside(path: &Path, dirs: &[PathBuf]) -> Option<PathBuf> {
    let rest = dirs.iter().find_map(|dir| path.strip_prefix(dir).ok().map(|rest| (dir, rest)));
    let (dir, rest) = rest?;
    let mut parts = rest.components();
    let first = dir.join(parts.next()?);
    let real = PathBuf::from(super::catalog::displayed(&fs::canonicalize(&first).ok()?));
    (!dirs.iter().any(|dir| real.starts_with(dir))).then(|| real.join(parts.as_path()))
}

/// Só conta cuja pasta sumiu: a viva tem o CLI regravando o caminho dela a cada atualização de plugin.
fn shared_plugin_path(home: &Path, plugins: &Path, path: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    for want in home.components() {
        let got = parts.next()?.as_os_str();
        // No Windows a letra do drive pode vir com outra caixa.
        let same = if cfg!(windows) { got.eq_ignore_ascii_case(want.as_os_str()) } else { got == want.as_os_str() };
        if !same { return None; }
    }
    let account = parts.next()?.as_os_str();
    if !account.to_str()?.starts_with(".claude-") || parts.next()?.as_os_str() != "plugins" { return None; }
    if fs::symlink_metadata(home.join(account)).is_ok() { return None; }
    let mut shared = plugins.to_path_buf();
    shared.extend(parts);
    Some(shared)
}

/// O preparo da pasta pendente da criação: `~/.claude` garantido, o `.claude.json` do principal sem o
/// `oauthAccount` (as permissões e os MCP ficam, o login não), `projects/` e a reconciliação sob a
/// trava da pendência, o único arquivo que existe antes da publicação.
pub fn seed(home: &Path, principal: Option<&Path>, dir: &Path) -> Outcome {
    // Sem saber a conta padrão, a semente é o `~/.claude.json`; o espelho do servidor corrige depois.
    let seed_from = principal.map_or_else(|| home.join(".claude.json"), Path::to_owned);
    match prepare_pending(home, &seed_from, dir) {
        Ok(()) => reconcile_locked(home, principal, dir, None, PENDING, Wait::Each(LOCK_WAIT)),
        Err(error) => Outcome::failed(error),
    }
}

/// Como o `.claude.json` da conta padrão aparece nas mensagens: `~/.claude.json` quando é ele.
fn principal_label(home: &Path, principal: &Path) -> String {
    if principal == home.join(".claude.json") { "~/.claude.json".into() } else { principal.display().to_string() }
}

fn prepare_pending(home: &Path, principal: &Path, dir: &Path) -> Result<()> {
    let label = principal_label(home, principal);
    let shared = home.join(".claude");
    fs::create_dir_all(&shared).at(&shared)?;
    let mut data = match read_claude_json(principal) {
        Ok(None) => Map::new(),
        Ok(Some(Value::Object(data))) => data,
        Ok(Some(_)) => return Err(refused(format!("o {label} não é um objeto JSON — não dá pra semear a conta"))),
        Err(e) => return Err(refused(format!("não consegui ler o {label} pra semear a conta: {e}"))),
    };
    data.shift_remove("oauthAccount");
    let copy = dir.join(".claude.json");
    fs::write(&copy, pyjson::dumps_indent(&Value::Object(data), 2, true)).at(&copy)?;
    let projects = dir.join("projects");
    mkdir(&projects).at(&projects)
}

// ── o comando `hangar-server conta` ───────────────────────────────────────────────────────────

const DOC: &str = "CLI de contas Claude, para o wrapper de shell chamar.

A regra mora num lugar SÓ, o hangar-server: o shell chega a ela pelo hangar-conta, que chama
este `hangar-server conta`, e a abertura de sessão roda a mesma reconciliação no próprio processo.

  hangar-conta --list                    -> um nome de conta por linha
  hangar-conta --prep <nome> [<projeto>] -> refaz os atalhos e imprime o caminho do config dir;
                                            com o projeto (a pasta já saneada), liga a memória dele
  hangar-conta --new <nome>              -> cria a conta e imprime o caminho
";

/// Os eventos de um comando no diário exportável, num arquivo só dos comandos (`diario/hangar-conta`):
/// no Windows dois processos anexando no mesmo arquivo se sobrescrevem, então quem grava segura uma
/// trava só do diário. A das contas não serve: presa, ela é justamente o motivo do evento de limite.
/// Falha não chega a quem chamou.
pub fn write_cli_diary(env: &AccountEnvironment, events: &[Value]) {
    if events.is_empty() { return; }
    let Some(dir) = hangar_core::paths::log_base_in(env).map(|base| base.join("diario").join("hangar-conta")) else { return };
    if fs::create_dir_all(&dir).is_err() { return; }
    let Ok(Some(_held)) = lock(&dir.with_extension("lock"), true, Instant::now() + Duration::from_secs(5)) else { return };
    let _ = hangar_core::diag::write_diary(&dir, events, chrono::Local::now());
}

/// `contas.listar`: os nomes das contas do Hangar, em ordem.
fn list(home: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(home) else { return vec![] };
    let mut names: Vec<String> = entries.flatten().filter_map(|entry| {
        let name = entry.file_name().to_str()?.strip_prefix(".claude-")?.to_owned();
        is_account(&entry.path()).then_some(name)
    }).collect();
    names.sort_by(|a, b| py_order(a, b));
    names
}

/// A guarda compartilhada de existência, como a do `ciclo_conta`: passado o prazo, "ocupada".
fn guard(home: &Path, dir: &Path, wait: Wait) -> Result<super::AccountGuard> {
    let locks = AccountLocks::new(home.join(".hangar").join("account-locks"));
    let key = AccountKey::new(Provider::Claude, dir).at(dir)?;
    let file = locks.path(&key).at(dir)?;
    let deadline = wait.deadline();
    loop {
        match locks.try_acquire(&key, GuardMode::Shared) {
            Ok(guard) => return Ok(guard),
            Err(LockError::Busy) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Err(LockError::Busy) => return Err(refused("a conta está ocupada por outra operação")),
            Err(LockError::Io(error)) => return Err(ConfigError::Io(error, file.display().to_string())),
        }
    }
}

fn refusal(err: &mut dyn Write, error: &ConfigError) -> u8 {
    let _ = writeln!(err, "hangar-conta: {}", error.cause());
    match error { ConfigError::Refused(_) => 1, ConfigError::Io(..) => 126 }
}

fn prep(env: &AccountEnvironment, name: &str, project: Option<&str>, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let dir = match account_dir(&env.home, name) {
        Ok(dir) => dir,
        Err(error) => return refusal(err, &error),
    };
    let outcome = match guard(&env.home, &dir, Wait::Each(Duration::from_secs(5))) {
        // Sem espelho: o ambiente do shell pode não ser o do servidor, e as duas fontes se alternariam nas contas.
        Ok(_guard) => reconcile_account(&env.home, None, name, project, Wait::Each(LOCK_WAIT)),
        Err(error) => return refusal(err, &error),
    };
    write_cli_diary(env, &outcome.diary);
    match outcome.result {
        Ok(warnings) => {
            for warning in warnings { let _ = writeln!(err, "hangar-conta: {warning}"); }
            let _ = writeln!(out, "{}", dir.display());
            0
        }
        Err(error) => refusal(err, &error),
    }
}

fn new(env: &AccountEnvironment, name: &str, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let mut seeded: Option<Outcome> = None;
    let created = AccountService::new(env.clone()).create(Provider::Claude, name, |path| {
        let outcome = seed(&env.home, env.known_default_claude_json().as_deref(), path);
        let failed = outcome.result.as_ref().err()
            .map(|e| super::catalog::AccountError::new(500, "account_prepare_failed", e.to_string(), json!({})));
        seeded = Some(outcome);
        failed.map_or(Ok(()), Err)
    });
    if let Some(outcome) = &seeded { write_cli_diary(env, &outcome.diary); }
    match (created, seeded.and_then(|o| o.result.err())) {
        // Os avisos da primeira reconciliação não saem: a conta acabou de nascer, como no `criar`.
        (Ok(_), _) => { let _ = writeln!(out, "{}", env.home.join(format!(".claude-{name}")).display()); 0 }
        (Err(_), Some(error)) => refusal(err, &error),
        (Err(error), None) => { let _ = writeln!(err, "hangar-conta: {}", error.message); 1 }
    }
}

/// O comando com o ambiente e as saídas dadas; devolve o código de saída.
pub fn run(args: &[String], env: &AccountEnvironment, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    match args {
        [flag] if flag == "--help" || flag == "-h" => { let _ = writeln!(out, "{DOC}"); 0 }
        [flag] if flag == "--list" => {
            for name in list(&env.home) { let _ = writeln!(out, "{name}"); }
            0
        }
        [flag, name] if flag == "--new" => new(env, name, out, err),
        [flag, name] if flag == "--prep" => prep(env, name, None, out, err),
        [flag, name, project] if flag == "--prep" => prep(env, name, Some(project), out, err),
        _ => { let _ = writeln!(err, "{DOC}"); 2 }
    }
}

/// `hangar-server conta …`: `args` sem o nome do subcomando.
pub fn cli(args: &[String]) -> std::process::ExitCode {
    // Os avisos internos (rollback que não concluiu, trava que não saiu) chegam ao stderr; sem eles, nada muda.
    let _ = tracing_subscriber::fmt().with_writer(io::stderr).with_max_level(tracing::Level::WARN)
        .without_time().with_target(false).with_ansi(false).try_init();
    // `vars()` derrubaria o comando com uma variável qualquer fora do UTF-8 no ambiente de quem chama.
    // As que viram caminho não passam pela conversão com perda: apontariam para outra pasta, calado.
    const PATH_VARS: [&str; 7] = ["HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "CP_CLAUDE_CONFIG_DIRS"];
    let mut vars = std::collections::BTreeMap::new();
    for (key, value) in std::env::vars_os() {
        let key = key.to_string_lossy().into_owned();
        let value = match value.into_string() {
            Ok(value) => value,
            Err(_) if PATH_VARS.contains(&key.as_str()) => {
                let _ = writeln!(io::stderr(), "hangar-conta: a variável {key} tem bytes fora do UTF-8; o caminho dela não pode ser usado");
                return std::process::ExitCode::from(126);
            }
            Err(value) => value.to_string_lossy().into_owned(),
        };
        vars.insert(key, value);
    }
    let env = AccountEnvironment::from_map(vars);
    std::process::ExitCode::from(run(args, &env, &mut io::stdout().lock(), &mut io::stderr().lock()))
}

#[cfg(test)]
mod sessions_link {
    use super::*;

    fn layout() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let shared = root.path().join(".claude/sessions");
        let account = root.path().join(".claude-conta");
        fs::create_dir_all(&shared).unwrap();
        fs::create_dir_all(&account).unwrap();
        for name in ["10.json", "10.abc.key", "20.json", "30.json", "notas.txt"] { fs::write(shared.join(name), name).unwrap(); }
        make_symlink(&shared, &account.join("sessions")).unwrap();
        (root, shared, account.join("sessions"))
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn the_live_claude_of_the_account_keeps_its_record_when_the_old_link_goes() {
        let (_root, shared, link) = layout();
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt;
          fs::set_permissions(&shared, fs::Permissions::from_mode(0o700)).unwrap();
          fs::set_permissions(shared.join("10.abc.key"), fs::Permissions::from_mode(0o600)).unwrap(); }
        let owner = |pid: i64| match pid { 10 => Owner::Mine, 20 => Owner::Other, _ => Owner::Gone };
        let mut event = json!({});
        unlink_sessions(&link, &shared, &owner, &mut event).unwrap();
        assert!(!is_symlink(&link) && is_dir(&link), "a conta tem pasta própria");
        assert_eq!(names(&link), ["10.abc.key", "10.json"], "só os registros do processo vivo desta conta");
        assert_eq!(fs::read_dir(&shared).unwrap().count(), 5, "nada do compartilhado sai");
        assert_eq!(names(link.parent().unwrap()), ["sessions"], "nem atalho antigo nem pasta provisória ficam ao lado");
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt;
          let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
          assert_eq!((mode(&link), mode(&link.join("10.abc.key"))), (0o700, 0o600), "a chave do canal não fica legível a outro usuário"); }
        // O Claude vivo atualiza o registro no mesmo caminho de sempre.
        fs::write(link.join("10.json"), "busy").unwrap();
        assert_eq!(fs::read_to_string(link.join("10.json")).unwrap(), "busy");
        assert_eq!((event["state"].clone(), event["nivel"].clone(), event["copied"].clone()), (json!("swapped"), json!("ok"), json!([10])));
        assert_eq!(event["skipped"], json!(["20: outra conta", "30: processo encerrado"]));
    }

    #[test]
    fn an_unreadable_live_process_keeps_the_link() {
        let (_root, shared, link) = layout();
        let owner = |pid: i64| match pid { 20 => Owner::Unknown, 10 => Owner::Mine, _ => Owner::Gone };
        let mut event = json!({});
        unlink_sessions(&link, &shared, &owner, &mut event).unwrap();
        assert!(points_to(&link, &shared), "sem saber de quem é o processo, o atalho fica");
        assert_eq!((event["state"].clone(), event["nivel"].clone()), (json!("deferred"), json!("aviso")));
        assert_eq!(names(link.parent().unwrap()), ["sessions"], "a pasta provisória sai");
    }

    #[test]
    fn a_record_gone_while_copying_is_skipped_and_the_swap_goes_on() {
        let (_root, shared, link) = layout();
        fs::remove_file(shared.join("10.abc.key")).unwrap();
        // O dono 10 é desta conta, mas o Claude dele fechou e apagou o registro entre a leitura e a cópia.
        let owner = |pid: i64| { if pid == 10 { let _ = fs::remove_file(shared.join("10.json")); } if pid == 10 { Owner::Mine } else { Owner::Gone } };
        let mut event = json!({});
        unlink_sessions(&link, &shared, &owner, &mut event).unwrap();
        assert_eq!(event["state"], json!("swapped"));
        assert!(event["skipped"].as_array().unwrap().contains(&json!("10: encerrado durante a cópia")), "{event}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// O `rename` entre volumes: a gaveta tem de copiar, como o `shutil.move`.
    fn cross_device(_: &Path, _: &Path) -> io::Result<()> { Err(io::ErrorKind::CrossesDevices.into()) }

    fn set_mtime(path: &Path, secs: u64) {
        let at = std::time::UNIX_EPOCH + Duration::from_secs(secs);
        let file = fs::File::open(path).unwrap();
        file.set_times(fs::FileTimes::new().set_accessed(at).set_modified(at)).unwrap();
    }
    fn mtime_secs(path: &Path) -> u64 {
        fs::symlink_metadata(path).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
    }
    fn mode(path: &Path) -> u32 { fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777 }

    #[test]
    fn a_folder_crossing_devices_is_copied_with_links_mode_and_mtime() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let skills = dir.join("skills");
        fs::create_dir_all(skills.join("a/b")).unwrap();
        fs::write(skills.join("a/b/fundo.md"), "fundo").unwrap();
        fs::write(skills.join("topo.sh"), "topo").unwrap();
        fs::set_permissions(skills.join("topo.sh"), fs::Permissions::from_mode(0o750)).unwrap();
        symlink("../fora", skills.join("a/link")).unwrap();
        set_mtime(&skills.join("topo.sh"), 1_600_000_000);
        set_mtime(&skills, 1_700_000_000);
        let warning = drawer_with(dir, &skills, "skills", &cross_device);
        assert_eq!(warning.ok(), Some("'skills' era local nesta conta; movido pra .drift/skills.1".to_owned()));
        let slot = dir.join(".drift/skills.1");
        assert!(fs::symlink_metadata(&skills).is_err(), "a origem sai depois da cópia inteira");
        assert_eq!(fs::read_to_string(slot.join("a/b/fundo.md")).unwrap(), "fundo");
        assert_eq!(fs::read_to_string(slot.join("topo.sh")).unwrap(), "topo");
        assert_eq!(fs::read_link(slot.join("a/link")).unwrap(), Path::new("../fora"), "link fica link, sem ser seguido");
        assert_eq!((mode(&slot.join("topo.sh")), mtime_secs(&slot.join("topo.sh"))), (0o750, 1_600_000_000));
        assert_eq!(mtime_secs(&slot), 1_700_000_000, "a pasta guarda o mtime: a poda da gaveta lê ele");
    }

    #[test]
    fn a_link_crossing_devices_moves_as_a_link() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        symlink(dir.join("segredo.txt"), dir.join("CLAUDE.md")).unwrap();
        assert!(drawer_with(dir, &dir.join("CLAUDE.md"), "CLAUDE.md", &cross_device).is_ok());
        assert_eq!(fs::read_link(dir.join(".drift/CLAUDE.md.1")).unwrap(), dir.join("segredo.txt"));
        assert!(fs::symlink_metadata(dir.join("CLAUDE.md")).is_err());
    }

    #[test]
    fn a_file_crossing_devices_keeps_bytes_mode_and_mtime() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let hooks = dir.join("hooks");
        fs::write(&hooks, "velho").unwrap();
        fs::set_permissions(&hooks, fs::Permissions::from_mode(0o640)).unwrap();
        set_mtime(&hooks, 1_000);
        assert!(drawer_with(dir, &hooks, "hooks", &cross_device).is_ok());
        let slot = dir.join(".drift/hooks.1");
        assert!(fs::symlink_metadata(&hooks).is_err());
        assert_eq!((fs::read_to_string(&slot).unwrap(), mode(&slot), mtime_secs(&slot)), ("velho".to_owned(), 0o640, 1_000));
    }

    /// Só as leituras dos `.claude.json` (o do HOME, na semeadura e no espelho, e o da conta) passam pela
    /// que atravessa a troca do Windows; `settings.json` e o registro de plugins ficam na simples.
    #[test]
    fn only_the_claude_json_reads_cross_the_replace_window() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for (path, text) in [(".claude/settings.json", r#"{"theme": "dark", "enabledPlugins": {"a@x": true}}"#),
            (".claude/plugins/installed_plugins.json", r#"{"plugins": {}}"#), (".claude.json", r#"{"mcpServers": {"novo": {}}}"#),
            (".claude-conta2/.hangar-conta", ""), (".claude-conta2/.claude.json", "{}"), (".claude-conta2/settings.json", r#"{"theme": "x"}"#)] {
            fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
            fs::write(home.join(path), text).unwrap();
        }
        let taken = || REPLACED_READS.with(|reads| std::mem::take(&mut *reads.borrow_mut()).into_iter().collect::<std::collections::BTreeSet<_>>());
        taken();
        assert!(reconcile(home, Some(home.join(".claude.json").as_path()), &home.join(".claude-conta2"), None).result.is_ok());
        assert_eq!(taken(), [home.join(".claude.json"), home.join(".claude-conta2/.claude.json")].into());
        let pending = home.join(".claude-nova");
        fs::create_dir(&pending).unwrap();
        prepare_pending(home, &home.join(".claude.json"), &pending).unwrap();
        assert_eq!(taken(), [home.join(".claude.json")].into(), "a semeadura lê o ~/.claude.json pela mesma");
    }

    /// O espelho leva às contas os MCP do `.claude.json` que a conta padrão lê: com `CLAUDE_CONFIG_DIR` no
    /// servidor é o de dentro da pasta, não o `~/.claude.json`.
    #[test]
    fn the_mirror_reads_the_file_the_default_account_reads() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for (path, text) in [(".claude.json", r#"{"mcpServers": {"velho": {"command": "v"}}}"#),
            (".claude/.claude.json", r#"{"mcpServers": {"atual": {"command": "a"}}}"#),
            (".claude-conta2/.hangar-conta", ""), (".claude-conta2/.claude.json", "{}")] {
            fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
            fs::write(home.join(path), text).unwrap();
        }
        let copy = || -> Value { serde_json::from_str(&fs::read_to_string(home.join(".claude-conta2/.claude.json")).unwrap()).unwrap() };
        assert!(reconcile(home, None, &home.join(".claude-conta2"), None).result.is_ok());
        assert_eq!(copy(), json!({}), "sem saber a conta padrão, nada é espelhado");
        assert!(reconcile(home, Some(home.join(".claude/.claude.json").as_path()), &home.join(".claude-conta2"), None).result.is_ok());
        assert_eq!(copy()["mcpServers"], json!({"atual": {"command": "a"}}));
    }

    #[test]
    fn saving_reaches_every_account_and_names_the_one_that_failed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for (path, text) in [(".claude/settings.json", r#"{"env": {"LIMITE": "600000"}}"#),
            (".claude-a/.hangar-conta", ""), (".claude-a/settings.json", r#"{"env": {"LIMITE": "400000"}, "so_da_conta": 1}"#),
            (".claude-b/.hangar-conta", ""), (".claude-b/settings.json", "quebrado")] {
            fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
            fs::write(home.join(path), text).unwrap();
        }
        let failed = mirror_to_accounts(home, Wait::Each(LOCK_WAIT));
        let copy: Value = serde_json::from_str(&fs::read_to_string(home.join(".claude-a/settings.json")).unwrap()).unwrap();
        assert_eq!(copy, json!({"env": {"LIMITE": "600000"}, "so_da_conta": 1}));
        assert_eq!(failed.len(), 1);
        assert!(failed[0].starts_with("b: "));
        assert_eq!(fs::read_to_string(home.join(".claude-b/settings.json")).unwrap(), "quebrado");
    }

    #[test]
    fn erasing_reaches_only_the_accounts_with_the_same_value_and_names_the_one_that_failed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for (path, text) in [(".claude/settings.json", r#"{"env": {"COR": "azul"}}"#),
            (".claude-a/.hangar-conta", ""), (".claude-a/settings.json", r#"{"env": {"COR": "azul", "B": "1"}, "so_da_conta": 1}"#),
            (".claude-b/.hangar-conta", ""), (".claude-b/settings.json", r#"{"env": {"COR": "verde"}}"#),
            (".claude-c/.hangar-conta", ""), (".claude-c/settings.json", "quebrado"),
            (".claude-alheia/settings.json", r#"{"env": {"COR": "azul"}}"#)] {
            fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
            fs::write(home.join(path), text).unwrap();
        }
        let gone = [(vec!["env".to_owned(), "COR".to_owned()], json!("azul"))];
        let principal = home.join(".claude/settings.json");
        let holders = accounts_with(home, &principal, "settings.json", &gone[0].0);
        assert_eq!(holders, BTreeSet::from(["a", "b", "c"].map(str::to_owned)), "a ilegível pode ter o valor");
        let erase = |spared: &BTreeSet<String>, wait: Wait| erase_from_accounts(home, &principal, "settings.json", &gone, spared, wait);
        let spared = erase(&holders, Wait::Each(LOCK_WAIT));
        assert!(spared.taken.is_empty() && spared.unread.is_empty() && spared.blocked.is_empty());
        assert_eq!(fs::read_to_string(home.join(".claude-a/settings.json")).unwrap(), r#"{"env": {"COR": "azul", "B": "1"}, "so_da_conta": 1}"#);
        let others = accounts_with(home, &principal, "settings.json", &["env".to_owned(), "OUTRA".to_owned()]);
        assert_eq!(others, BTreeSet::from(["c".to_owned()]));
        let text = |path: &str| fs::read_to_string(home.join(path)).unwrap();
        let read = |path: &str| -> Value { serde_json::from_str(&text(path)).unwrap() };
        // Com o prazo já no fim, nem a primeira conta com o valor é tocada; as outras não impedem.
        let late = erase(&BTreeSet::new(), Wait::within(Duration::ZERO));
        assert!(late.taken.is_empty() && late.blocked.len() == 1 && late.blocked[0].starts_with("a: "), "{late:?}");
        assert_eq!(read(".claude-a/settings.json")["env"], json!({"COR": "azul", "B": "1"}));
        for first in [true, false] {
            let Erased { taken, unread, blocked } = erase(&BTreeSet::new(), Wait::Each(LOCK_WAIT));
            assert_eq!(taken, if first { vec![("a".to_owned(), gone.to_vec())] } else { Vec::new() });
            assert!(blocked.is_empty(), "{blocked:?}");
            assert_eq!(read(".claude-a/settings.json"), json!({"env": {"B": "1"}, "so_da_conta": 1}));
            assert_eq!(read(".claude-b/settings.json"), json!({"env": {"COR": "verde"}}));
            assert_eq!(read(".claude-alheia/settings.json"), json!({"env": {"COR": "azul"}}), "a pasta que não é conta do Hangar fica como está");
            assert!(unread.len() == 1 && unread[0].starts_with("c: "), "{unread:?}");
            assert_eq!(text(".claude-c/settings.json"), "quebrado");
        }
    }

    #[test]
    fn an_erased_plugin_leaves_every_account_whatever_its_value() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for (path, text) in [(".claude/settings.json", r#"{"enabledPlugins": {"p@loja": false}}"#),
            (".claude-a/.hangar-conta", ""), (".claude-a/settings.json", r#"{"enabledPlugins": {"p@loja": true, "q@loja": true}}"#)] {
            fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
            fs::write(home.join(path), text).unwrap();
        }
        let path = vec!["enabledPlugins".to_owned(), "p@loja".to_owned()];
        let erased = erase_from_accounts(home, &home.join(".claude/settings.json"), "settings.json", &[(path.clone(), json!(false))], &BTreeSet::new(), Wait::Each(LOCK_WAIT));
        assert_eq!(erased.taken, [("a".to_owned(), vec![(path, json!(true))])], "volta com o valor que era dela");
        let copy: Value = serde_json::from_str(&fs::read_to_string(home.join(".claude-a/settings.json")).unwrap()).unwrap();
        assert_eq!(copy, json!({"enabledPlugins": {"q@loja": true}}));
    }

    #[test]
    fn an_account_that_has_the_value_and_cannot_be_rewritten_blocks() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, dir) = (tmp.path(), tmp.path().join(".claude-a"));
        let kept = r#"{"env": {"COR": "azul"}, "outro": "\ud800"}"#;
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".hangar-conta"), "").unwrap();
        fs::write(dir.join("settings.json"), kept).unwrap();
        let gone = [(vec!["env".to_owned(), "COR".to_owned()], json!("azul"))];
        let erased = erase_from_accounts(home, &home.join(".claude/settings.json"), "settings.json", &gone, &BTreeSet::new(), Wait::Each(LOCK_WAIT));
        assert!(erased.taken.is_empty() && erased.unread.is_empty() && erased.blocked.len() == 1, "{erased:?}");
        assert_eq!(fs::read_to_string(dir.join("settings.json")).unwrap(), kept);
    }

    #[test]
    fn what_was_taken_returns_only_where_the_account_still_lacks_it() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for (path, text) in [(".claude-a/.hangar-conta", ""), (".claude-a/settings.json", r#"{"model": "x"}"#),
            (".claude-b/.hangar-conta", ""), (".claude-b/settings.json", r#"{"env": {"COR": "verde"}}"#)] {
            fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
            fs::write(home.join(path), text).unwrap();
        }
        let values = vec![(vec!["env".to_owned(), "COR".to_owned()], json!("azul"))];
        let taken = ["a", "b"].map(|name| (name.to_owned(), values.clone()));
        assert!(give_back_to_accounts(home, "settings.json", &taken, Wait::Each(LOCK_WAIT)).is_empty());
        let read = |path: &str| -> Value { serde_json::from_str(&fs::read_to_string(home.join(path)).unwrap()).unwrap() };
        assert_eq!(read(".claude-a/settings.json"), json!({"model": "x", "env": {"COR": "azul"}}));
        assert_eq!(read(".claude-b/settings.json"), json!({"env": {"COR": "verde"}}), "a conta ganhou outro valor no meio");
    }

    #[cfg(unix)]
    #[test]
    fn rewriting_a_file_of_the_account_keeps_who_can_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        for before in [0o600, 0o640] {
            let path = tmp.path().join(format!("{before:o}.json"));
            fs::write(&path, "{}").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(before)).unwrap();
            write_replacing(&path, r#"{"a": 1}"#).unwrap();
            assert_eq!((fs::read_to_string(&path).unwrap().as_str(), mode(&path)), (r#"{"a": 1}"#, before));
        }
        let new = tmp.path().join("novo.json");
        write_replacing(&new, "{}").unwrap();
        assert_eq!(mode(&new), 0o600);
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 3, "nenhum temporário fica para trás");
    }

    /// O `--prep` de terminal não espelha: o ambiente do shell pode não ser o do servidor, e as duas
    /// fontes se alternariam nas contas.
    #[test]
    fn the_terminal_prep_does_not_mirror() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for (path, text) in [(".claude.json", r#"{"mcpServers": {"velho": {"command": "v"}}}"#),
            (".claude-conta2/.hangar-conta", ""), (".claude-conta2/.claude.json", "{}")] {
            fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
            fs::write(home.join(path), text).unwrap();
        }
        fs::create_dir_all(home.join(".claude")).unwrap();
        let env = AccountEnvironment::from_pairs([("HOME", home.to_string_lossy().into_owned())]);
        assert_eq!(prep(&env, "conta2", None, &mut Vec::new(), &mut Vec::new()), 0);
        let copy: Value = serde_json::from_str(&fs::read_to_string(home.join(".claude-conta2/.claude.json")).unwrap()).unwrap();
        assert_eq!(copy, json!({}));
    }

    /// A recém-movida fica mesmo mais velha que as irmãs; na entrada seguinte, a cópia com o mtime antigo
    /// preservado é a mais velha das irmãs e a poda a leva (nascida com o mtime de agora, levaria outra).
    #[test]
    fn the_pruning_reads_the_preserved_mtime_of_the_copy() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        fs::create_dir(dir.join(".drift")).unwrap();
        for n in 1..=3 {
            let sibling = dir.join(format!(".drift/hooks.{n}"));
            fs::write(&sibling, n.to_string()).unwrap();
            set_mtime(&sibling, 1_500_000_000 + n);
        }
        let hooks = dir.join("hooks");
        fs::write(&hooks, "velho").unwrap();
        set_mtime(&hooks, 1_000);
        assert!(drawer_with(dir, &hooks, "hooks", &cross_device).is_ok());
        assert_eq!(fs::read_to_string(dir.join(".drift/hooks.4")).ok().as_deref(), Some("velho"), "a recém-movida nunca é podada");
        fs::write(&hooks, "novo").unwrap();
        set_mtime(&hooks, 2_000_000_000);
        assert!(drawer(dir, &hooks).is_ok());
        let mut left: Vec<String> = fs::read_dir(dir.join(".drift")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["hooks.1", "hooks.2", "hooks.3"], "a cópia com o mtime antigo é a podada na entrada seguinte");
        assert_eq!(fs::read_to_string(dir.join(".drift/hooks.1")).unwrap(), "novo");
    }

    #[test]
    fn the_prep_points_the_plugin_registry_at_the_shared_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let h = home.display();
        fs::create_dir_all(home.join(".claude/plugins/cache/m/p/1")).unwrap();
        fs::create_dir_all(home.join(".claude/plugins/marketplaces/m")).unwrap();
        fs::create_dir_all(home.join(".claude-conta2")).unwrap();
        fs::write(home.join(".claude-conta2/.hangar-conta"), "").unwrap();
        let installed = home.join(".claude/plugins/installed_plugins.json");
        let known = home.join(".claude/plugins/known_marketplaces.json");
        fs::write(&installed, format!(r#"{{"version": 2, "plugins": {{"p@m": [
            {{"installPath": "{h}/.claude-apagada/plugins/cache/m/p/1"}},
            {{"installPath": "{h}/.claude-apagada/plugins/cache/m/p/2"}},
            {{"installPath": "{h}/.claude-conta2/plugins/cache/m/p/1"}},
            {{"installPath": "/outro/lugar/plugins/cache/m/p/1"}}]}}}}"#)).unwrap();
        fs::write(&known, format!(r#"{{"m": {{"installLocation": "{h}/.claude-apagada/plugins/marketplaces/m"}}}}"#)).unwrap();
        assert!(reconcile(home, Some(home.join(".claude.json").as_path()), &home.join(".claude-conta2"), None).result.is_ok());
        let read = |path: &Path| serde_json::from_str::<Value>(&fs::read_to_string(path).unwrap()).unwrap();
        let paths: Vec<_> = read(&installed)["plugins"]["p@m"].as_array().unwrap().iter().map(|e| e["installPath"].as_str().unwrap().to_owned()).collect();
        assert_eq!(paths, [format!("{h}/.claude/plugins/cache/m/p/1"), format!("{h}/.claude/plugins/cache/m/p/2"),
            format!("{h}/.claude-conta2/plugins/cache/m/p/1"), "/outro/lugar/plugins/cache/m/p/1".into()],
            "só troca caminho de conta cuja pasta sumiu, mesmo com a versão já fora do cache");
        assert_eq!(read(&known)["m"]["installLocation"], format!("{h}/.claude/plugins/marketplaces/m"));
        let untouched = r#"{"version":2,"plugins":{}}"#;
        fs::write(&installed, untouched).unwrap();
        assert!(reconcile(home, Some(home.join(".claude.json").as_path()), &home.join(".claude-conta2"), None).result.is_ok());
        assert_eq!(fs::read_to_string(&installed).unwrap(), untouched, "sem caminho de conta o arquivo não é regravado");
        fs::write(&known, "{").unwrap();
        let warnings = share_plugin_registry(home);
        assert!(warnings.len() == 1 && warnings[0].contains("known_marketplaces.json"), "registro ilegível avisa: {warnings:?}");
    }

    #[test]
    fn a_copy_failing_midway_keeps_the_source() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let skills = dir.join("skills");
        fs::create_dir(&skills).unwrap();
        fs::write(skills.join("a.md"), "a").unwrap();
        fs::write(skills.join("trancado.md"), "t").unwrap();
        fs::set_permissions(skills.join("trancado.md"), fs::Permissions::from_mode(0o000)).unwrap();
        let error = drawer_with(dir, &skills, "skills", &cross_device).unwrap_err().to_string();
        fs::set_permissions(skills.join("trancado.md"), fs::Permissions::from_mode(0o644)).unwrap();
        assert!(error.contains(&skills.join("trancado.md").display().to_string()), "{error}");
        assert_eq!(fs::read_to_string(skills.join("a.md")).unwrap(), "a", "a origem fica inteira");
        assert_eq!(fs::read_to_string(skills.join("trancado.md")).unwrap(), "t");
    }
}
