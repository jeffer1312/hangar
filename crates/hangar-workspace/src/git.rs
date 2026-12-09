//! Operações existentes de Git; caminhos e referências não se tornam opções do comando.
use crate::{
    Result, error,
    process::{Output, run},
    real,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
pub(crate) const TIMEOUT: Duration = Duration::from_secs(20);
#[cfg(test)]
static TEST_TIMEOUT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(test)]
pub(crate) fn set_command_timeout(timeout: Duration) {
    TEST_TIMEOUT_MS.store(timeout.as_millis() as u64, std::sync::atomic::Ordering::Relaxed);
}
fn command_timeout() -> Duration {
    #[cfg(test)]
    {
        let ms = TEST_TIMEOUT_MS.load(std::sync::atomic::Ordering::Relaxed);
        if ms > 0 {
            return Duration::from_millis(ms);
        }
    }
    TIMEOUT
}
const NETWORK: Duration = Duration::from_secs(120);
pub const DIFF_MAX: usize = 200_000;
pub(crate) const MAINLINES: &[&str] = &[
    "origin/HEAD",
    "origin/develop",
    "origin/main",
    "origin/master",
];

pub fn command(cwd: &Path, args: &[&str]) -> Result<Output> {
    run(cwd, args, command_timeout())
}
pub fn command_with_stdin(cwd: &Path, args: &[&str], stdin_bytes: &[u8]) -> Result<Output> {
    crate::process::run_with_stdin(cwd, args, stdin_bytes, command_timeout())
}
pub fn command_raw_with_stdin(cwd: &Path, args: &[&str], stdin_bytes: &[u8]) -> Result<(i32, Vec<u8>)> {
    crate::process::run_raw_with_stdin(cwd, args, stdin_bytes, command_timeout())
}
pub fn checked(cwd: &Path, args: &[&str], status: u16) -> Result<Output> {
    let out = command(cwd, args)?;
    if out.code != 0 {
        return Err(error(status, scrub(&out.reason("git falhou"))));
    }
    Ok(out)
}
pub fn network_checked(cwd: &Path, args: &[&str]) -> Result<Output> {
    let out = run(cwd, args, NETWORK)?;
    if out.code != 0 {
        return Err(error(409, scrub(&out.reason("git falhou"))));
    }
    Ok(out)
}
pub fn scrub(text: &str) -> String {
    static RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(://)[^/?#\s]*@").unwrap());
    let text = RE.replace_all(text, "${1}***@").into_owned();
    // Credencial malformada também pode conter barra; a mensagem nunca devolve o trecho inteiro.
    static BROKEN: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(://)([^?#\s]*:[^?#\s]*)@").unwrap());
    BROKEN
        .replace_all(&text, |c: &regex::Captures<'_>| {
            if c[2].starts_with("***@") {
                return c[0].to_owned();
            }
            let authority = c[2].split('/').next().unwrap_or("");
            let port = authority.rsplit(':').next().unwrap_or("");
            if !port.is_empty() && port.chars().all(|x| x.is_ascii_digit()) {
                c[0].to_owned()
            } else {
                format!("{}***@", &c[1])
            }
        })
        .into_owned()
}
pub fn cap(diff: &str) -> (String, bool) {
    (
        diff.chars().take(DIFF_MAX).collect(),
        diff.chars().count() > DIFF_MAX,
    )
}
fn sha(value: &str) -> Result<()> {
    if !(7..=40).contains(&value.len())
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Err(error(400, "sha inválido"))
    } else {
        Ok(())
    }
}
fn null_file() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

pub fn head_info(cwd: Option<&str>) -> (Option<String>, bool) {
    let Some(cwd) = cwd else { return (None, false) };
    let mut dot = PathBuf::from(cwd).join(".git");
    let worktree = dot.is_file();
    if worktree {
        let Ok(text) = std::fs::read_to_string(&dot) else {
            return (None, true);
        };
        let Some(target) = text.trim().strip_prefix("gitdir: ") else {
            return (None, true);
        };
        dot = Path::new(cwd).join(target);
    }
    let branch = std::fs::read_to_string(dot.join("HEAD"))
        .ok()
        .and_then(|s| {
            s.trim()
                .strip_prefix("ref: refs/heads/")
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        });
    (branch, worktree)
}
pub fn parse_summary(out: &str) -> Value {
    let mut lines = out.lines();
    let Some(header) = lines.next().filter(|s| s.starts_with("## ")) else {
        return Value::Null;
    };
    let count = |word: &str| -> Value {
        if !header.contains("...") || header.contains("[gone]") {
            Value::Null
        } else {
            json!(
                header
                    .split(word)
                    .nth(1)
                    .and_then(|s| s.trim_start().split(|c: char| !c.is_ascii_digit()).next())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
            )
        }
    };
    json!({"dirty":lines.count(),"ahead":count("ahead "),"behind":count("behind ")})
}
struct Cache {
    at: Instant,
    value: Value,
    ttl: Duration,
    fingerprint: Option<Vec<u128>>,
}
type CacheSlot = Arc<Mutex<Option<Cache>>>;
static CACHE: LazyLock<Mutex<HashMap<(PathBuf, bool), CacheSlot>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Geração monotônica incrementada em `invalidate()`: impede que uma leitura que estava em voo
/// grave resultado anterior depois de uma mutação/invalidação.
static CACHE_GEN: AtomicU64 = AtomicU64::new(0);

type BaseResult = (Option<String>, Option<&'static str>);
static BASE_CACHE: LazyLock<Mutex<HashMap<PathBuf, (Instant, Vec<u128>, u64, BaseResult)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static COMMIT_FILES_CACHE: LazyLock<Mutex<HashMap<(PathBuf, String), Value>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

const ANTI_RACY_MARGIN: Duration = Duration::from_secs(2);
const BASE_CACHE_TTL: Duration = Duration::from_secs(30);

fn has_git_discovery_env() -> bool {
    crate::repo_layout::DISCOVERY_VARS
        .iter()
        .any(|k| std::env::var_os(k).is_some())
}

fn fnv1a_bytes(bytes: &[u8]) -> u128 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    u128::from(hash)
}

fn resolve_gitdirs(cwd: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut dot = cwd.join(".git");
    if dot.is_file() {
        dot = cwd.join(
            std::fs::read_to_string(&dot)
                .ok()?
                .trim()
                .strip_prefix("gitdir: ")?,
        );
    }
    if !dot.is_dir() {
        return None;
    }
    let common = std::fs::read_to_string(dot.join("commondir"))
        .map(|s| dot.join(s.trim()))
        .unwrap_or_else(|_| dot.clone());
    Some((dot, common))
}

fn stamp_paths(paths: &[PathBuf], head_hash: u128, require_settled: bool) -> Option<Vec<u128>> {
    let now = require_settled.then(SystemTime::now);
    let mut out = Vec::with_capacity(paths.len() * 2 + 1);
    out.push(head_hash);
    for p in paths {
        match std::fs::metadata(p) {
            Ok(m) => {
                let modified = m.modified().ok()?;
                if let Some(now) = now {
                    // Margem anti-racy-git: arquivo tocado recentemente demais não entra em cache longo.
                    let age = now.duration_since(modified).ok()?;
                    if age < ANTI_RACY_MARGIN {
                        return None;
                    }
                }
                let nanos = modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
                out.push(nanos);
                out.push(u128::from(m.len()));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                out.push(0);
                out.push(0);
            }
            Err(_) => return None,
        }
    }
    Some(out)
}

/// Versão de HEAD, índice e refs da branch (local e remotas), por mtime e tamanho: muda com commit,
/// push, fetch e `git add`, não com edição de arquivo. `cwd` já resolvido (`real`).
pub fn fingerprint(cwd: &Path) -> Option<Vec<u128>> {
    let (dot, common) = resolve_gitdirs(cwd)?;
    let head = std::fs::read_to_string(dot.join("HEAD")).ok()?;
    let mut paths = vec![
        dot.join("index"),
        dot.join("HEAD"),
        dot.join("FETCH_HEAD"),
        common.join("packed-refs"),
        common.join("FETCH_HEAD"),
        common.join("reftable").join("tables.list"),
    ];
    if let Some(target) = head.trim().strip_prefix("ref: ") {
        paths.push(common.join(target));
        // O push só regrava a ref remota da branch: sem ela o "à frente" ficava velho até o prazo.
        if let Some(branch) = target.strip_prefix("refs/heads/")
            && let Ok(remotes) = std::fs::read_dir(common.join("refs").join("remotes"))
        {
            let mut found: Vec<PathBuf> = remotes.flatten().map(|r| r.path()).filter(|p| p.is_dir())
                .map(|p| p.join(branch)).collect();
            found.sort();
            paths.extend(found);
        }
    }
    stamp_paths(&paths, fnv1a_bytes(head.as_bytes()), false)
}

/// Carimbo das refs e da configuração de upstream (sem working tree nem índice), com margem anti-racy,
/// usado para cachear `base(cwd)`.
fn base_stamp(cwd: &Path) -> Option<Vec<u128>> {
    let (dot, common) = resolve_gitdirs(cwd)?;
    let head = std::fs::read_to_string(dot.join("HEAD")).ok()?;
    let mut paths = vec![
        dot.join("HEAD"),
        dot.join("FETCH_HEAD"),
        common.join("config"),
        common.join("packed-refs"),
        common.join("FETCH_HEAD"),
        common.join("reftable").join("tables.list"),
    ];
    let branch = head.trim().strip_prefix("ref: ").and_then(|target| {
        paths.push(common.join(target));
        target.strip_prefix("refs/heads/")
    });
    for mainline in MAINLINES {
        if let Some(rest) = mainline.strip_prefix("origin/") {
            let path = common.join("refs").join("remotes").join("origin").join(rest);
            if rest == "HEAD"
                && let Ok(sym) = std::fs::read_to_string(&path)
                && let Some(target) = sym.trim().strip_prefix("ref: ")
            {
                paths.push(common.join(target));
            }
            paths.push(path);
        }
    }
    if let Ok(remotes) = std::fs::read_dir(common.join("refs").join("remotes")) {
        let mut dirs: Vec<PathBuf> = remotes.flatten().map(|r| r.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        if let Some(branch) = branch {
            for dir in &dirs {
                paths.push(dir.join(branch));
            }
        }
        paths.extend(dirs);
    }
    stamp_paths(&paths, fnv1a_bytes(head.as_bytes()), true)
}
pub fn summary(cwd: Option<&str>, diff: bool) -> Value {
    let Some(cwd) = cwd.filter(|c| Path::new(c).join(".git").exists()) else {
        return Value::Null;
    };
    let cwd = real(Path::new(cwd));
    // O mesmo cwd não dispara duas capturas simultâneas, mesmo com vários aparelhos.
    let key = (cwd.clone(), diff);
    let slot = {
        let mut entries = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() > 1024 {
            entries.retain(|_, slot| {
                slot.try_lock().map_or(true, |c| {
                    c.as_ref()
                        .is_some_and(|c| c.at.elapsed() < Duration::from_secs(30))
                })
            });
        }
        entries
            .entry(key)
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone()
    };
    // O Git lento de uma pasta não segura a consulta das outras.
    let mut cache = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = cache.as_ref()
        && (c.at.elapsed() < c.ttl
            || (!c.value.is_null()
                && c.at.elapsed() < Duration::from_secs(10)
                && c.fingerprint.is_some()
                && c.fingerprint == fingerprint(&cwd)))
    {
        return c.value.clone();
    }
    let generation = CACHE_GEN.load(Ordering::Acquire);
    let result = run(
        &cwd,
        if diff {
            &["-c", "diff.autoRefreshIndex=false", "diff", "--numstat", "HEAD"]
        } else {
            &["status", "--porcelain=v1", "--branch"]
        },
        // Com a máquina ocupada um `git status` passa de 2 s sem nada errado.
        Duration::from_secs(8),
    );
    let mut ttl = Duration::from_secs(3);
    let value = match result {
        Ok(out) if out.code == 0 => {
            if diff {
                let nums = numstat(&out.stdout);
                json!({"added":nums.values().map(|v|v.0).sum::<u64>(),"removed":nums.values().map(|v|v.1).sum::<u64>()})
            } else {
                parse_summary(&out.stdout)
            }
        }
        // Repositório sem commit: `HEAD` não resolve e não há diferença a contar. Objeto vazio, não nulo:
        // nulo é falha da consulta e iria ao diário a cada rodada. O primeiro commit liga o número.
        Ok(out) if diff && (out.stderr.contains("ambiguous argument") || out.stderr.contains("unknown revision")) => json!({}),
        Ok(_) => Value::Null,
        Err(_) => {
            ttl = Duration::from_secs(10);
            tracing::warn!(code = "git_summary_failed", "consulta de Git sem resposta");
            // O painel fica com o último valor bom em vez de ficar vazio.
            cache.as_ref().map_or(Value::Null, |c| c.value.clone())
        }
    };
    if CACHE_GEN.load(Ordering::Acquire) == generation {
        *cache = Some(Cache {
            at: Instant::now(),
            value: value.clone(),
            ttl,
            fingerprint: fingerprint(&cwd),
        });
    }
    value
}
pub fn invalidate(cwd: &Path) {
    let resolved = real(cwd);
    CACHE_GEN.fetch_add(1, Ordering::AcqRel);
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(p, _), _| p != &resolved);
    BASE_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&resolved);
}

pub fn branches(cwd: &Path) -> Result<Value> {
    let local = checked(
        cwd,
        &[
            "branch",
            "--sort=-committerdate",
            "--format=%(refname:short)",
        ],
        409,
    )?
    .stdout
    .lines()
    .map(|s| s.trim().to_owned())
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>();
    let out = command(
        cwd,
        &[
            "branch",
            "-r",
            "--sort=-committerdate",
            "--format=%(refname:short)",
        ],
    )?;
    let mut seen = HashSet::new();
    let remote = out
        .stdout
        .lines()
        .filter_map(|s| s.trim().split_once('/').map(|(_, b)| b.to_owned()))
        .filter(|b| b != "HEAD" && !local.contains(b) && seen.insert(b.clone()))
        .collect::<Vec<_>>();
    let cur = command(cwd, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let st = command(cwd, &["status", "--porcelain"])?;
    Ok(
        json!({"current":if cur.code==0 {Some(cur.stdout.trim())} else {None},"branches":local,"remotes":remote,"dirty":st.code==0&&!st.stdout.trim().is_empty(),"elsewhere":elsewhere(cwd)?}),
    )
}
/// A lista da tela: contar atrás e à frente de cada branch pesa em repositório grande, e só a tela usa.
pub fn branches_with_upstreams(cwd: &Path) -> Result<Value> {
    let mut info = branches(cwd)?;
    info["upstreams"] = Value::Object(behind_upstreams(cwd)?);
    Ok(info)
}
/// Branches locais atrás da própria remota: a worktree nova pode partir da remota sem pull na pasta.
fn behind_upstreams(cwd: &Path) -> Result<serde_json::Map<String, Value>> {
    let out = checked(
        cwd,
        &["for-each-ref", "--format=%(refname:short)%00%(upstream)%00%(upstream:track,nobracket)", "refs/heads"],
        409,
    )?;
    let count = |track: &str, label: &str| {
        track.split(", ").find_map(|part| part.strip_prefix(label)?.parse::<u64>().ok()).unwrap_or(0)
    };
    Ok(out.stdout.lines().filter_map(|line| {
        let mut fields = line.split('\0');
        let (branch, upstream, track) = (fields.next()?, fields.next()?, fields.next()?);
        let upstream = upstream.strip_prefix("refs/remotes/")?;
        let behind = count(track, "behind ");
        (behind > 0).then(|| (branch.to_owned(), json!({"upstream":upstream,"ahead":count(track, "ahead "),"behind":behind})))
    }).collect())
}
/// Branches abertas em outra worktree do repositório (`main`: a pasta principal): o `switch` para elas é recusado pelo git.
fn elsewhere(cwd: &Path) -> Result<serde_json::Map<String, Value>> {
    let top = command(cwd, &["rev-parse", "--show-toplevel"])?;
    let here = real(Path::new(top.stdout.trim()));
    let out = command(cwd, &["worktree", "list", "--porcelain"])?;
    let mut found = serde_json::Map::new();
    for (n, block) in out.stdout.split("\n\n").enumerate() {
        let path = block.lines().find_map(|l| l.strip_prefix("worktree "));
        let branch = block.lines().find_map(|l| l.strip_prefix("branch refs/heads/"));
        if let (Some(path), Some(branch)) = (path, branch)
            && real(Path::new(path)) != here
        {
            found.insert(branch.to_owned(), json!({"path": path, "main": n == 0}));
        }
    }
    Ok(found)
}
/// `switch` não aceita `--` antes da branch, e um remoto pode anunciar `origin/--detach`.
fn option_like(branch: &str) -> Result<()> {
    if branch.starts_with('-') {
        return Err(error(400, "branch inexistente"));
    }
    Ok(())
}
pub fn switch(cwd: &Path, branch: &str) -> Result<Value> {
    option_like(branch)?;
    let info = branches(cwd)?;
    if !info["branches"]
        .as_array()
        .unwrap()
        .iter()
        .chain(info["remotes"].as_array().unwrap())
        .any(|b| b == branch)
    {
        return Err(error(400, "branch inexistente"));
    }
    let out = checked(cwd, &["switch", branch], 409)?;
    invalidate(cwd);
    Ok(json!({"current":branch,"output":out.both()}))
}
pub(crate) fn remote_ref(cwd: &Path, branch: &str) -> Result<String> {
    let out = checked(
        cwd,
        &["for-each-ref", "--format=%(refname:short)", "refs/remotes"],
        409,
    )?;
    let refs = out
        .stdout
        .lines()
        .filter(|s| s.split_once('/').is_some_and(|(_, b)| b == branch))
        .collect::<Vec<_>>();
    if refs.len() != 1 {
        return Err(error(409, "branch remota ambígua"));
    }
    Ok(refs[0].into())
}
/// A base escrita como `origin/main`, pelo nome completo: uma tag igual ou o sufixo de outra remota não a trocam.
fn tracking_ref(cwd: &Path, base: &str) -> Result<Option<String>> {
    let full = format!("refs/remotes/{base}");
    Ok((command(cwd, &["show-ref", "--verify", "--quiet", &full])?.code == 0).then_some(full))
}
fn branch_name_ok(cwd: &Path, name: &str) -> Result<bool> {
    // Nome começando com "-" viraria flag do `worktree add -b`.
    if name.is_empty() || name.starts_with('-') || name != name.trim() {
        return Ok(false);
    }
    Ok(command(cwd, &["check-ref-format", "--branch", name])?.code == 0)
}
pub fn create_worktree(
    cwd: &Path,
    branch: &str,
    name: &str,
    root: &Path,
    new_branch: bool,
    base: Option<&str>,
) -> Result<Value> {
    create_worktree_at(cwd, branch, name, root, new_branch, base, &default_location()?)
}

/// A pasta das worktrees novas, pela configuração do usuário deste processo.
fn default_location() -> Result<PathBuf> {
    let home = crate::home().ok_or_else(|| error(503, "pasta pessoal indisponível"))?;
    crate::worktree_settings::load_default()?.location_path(&home)
}

/// A localização é recebida pela API para manter o estado e os testes isolados por servidor.
pub fn create_worktree_at(
    cwd: &Path, branch: &str, name: &str, root: &Path,
    new_branch: bool, base: Option<&str>, location: &Path,
) -> Result<Value> {
    let made = create_worktree_in(cwd, branch, name, root, new_branch, base, location)?;
    Ok(json!([made.path, made.created]))
}
/// O que a criação fez: a pasta, se a worktree nasceu agora e se a branch local também (nova, ou
/// trazida do remoto com `--track -b`), para quem desfaz só apagar o que este pedido criou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: String,
    /// A branch em que a worktree abriu: a pedida, ou ela com o sufixo quando o nome já existia.
    pub branch: String,
    pub created: bool,
    pub branch_created: bool,
}
/// Texto que separa "pasta ocupada" das outras recusas 409 (o Python compara o mesmo).
pub const TARGET_TAKEN: &str = "destino da worktree já existe";
const BRANCH_TAKEN: &str = "já existe uma branch com esse nome";
fn create_worktree_in(
    cwd: &Path, branch: &str, name: &str, root: &Path,
    new_branch: bool, base: Option<&str>, location: &Path,
) -> Result<Worktree> {
    if !new_branch {
        option_like(branch)?;
    }
    static LOCK: Mutex<()> = Mutex::new(());
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let top = command(cwd, &["rev-parse", "--show-toplevel"])?;
    if top.code != 0 {
        return Err(error(409, "pasta sem repositório Git"));
    }
    let repo = real(Path::new(top.stdout.trim()));
    let root = real(root);
    if !repo.starts_with(&root) {
        return Err(error(400, "repositório fora da raiz autorizada"));
    }
    let (local, remotes, current) = refs(cwd)?;
    let known = |b: &str| local.iter().chain(&remotes).any(|x| x == b);
    let mut start = String::new();
    if new_branch {
        if !branch_name_ok(cwd, branch)? {
            return Err(error(400, "nome de branch inválido"));
        }
        if known(branch) {
            return Err(error(409, BRANCH_TAKEN));
        }
        start = base
            .filter(|b| !b.is_empty())
            .or(current.as_deref())
            .unwrap_or_default()
            .to_owned();
        if start.is_empty() || !(known(&start) || tracking_ref(cwd, &start)?.is_some()) {
            return Err(error(400, "branch base inexistente"));
        }
    } else {
        if !known(branch) {
            return Err(error(400, "branch inexistente"));
        }
        if current.as_deref() == Some(branch) {
            return Ok(Worktree { path: cwd.to_string_lossy().into_owned(), branch: branch.to_owned(), created: false, branch_created: false });
        }
    }
    if name.is_empty() || name.contains(['/', '\\', '\0']) || matches!(name, "." | "..") {
        return Err(error(400, "nome inválido"));
    }
    let main = main_root(cwd, &repo, &root);
    let parent = location.join(main.file_name().unwrap_or_default());
    std::fs::create_dir_all(&parent).map_err(|_| error(500, "não consegui criar a pasta de worktrees"))?;
    let target = parent.join(name);
    if target.symlink_metadata().is_ok() {
        return Err(error(409, TARGET_TAKEN));
    }
    let text = target.to_string_lossy();
    // A branch só remota vira local (`--track -b`); desfazer apaga as duas que nasceram aqui.
    let branch_created = new_branch || !local.iter().any(|b| b == branch);
    // O `local` não vê a branch que divide o nome com uma tag (sai `heads/x`): só a ref diz se ela já existia.
    let had_branch = local_branch(cwd, branch);
    let created = if new_branch {
        let from = if local.iter().any(|b| b == start.as_str()) {
            start.clone()
        } else if let Some(full) = tracking_ref(cwd, &start)? {
            full
        } else {
            remote_ref(cwd, &start)?
        };
        // Sem --no-track a branch nova herdaria o upstream da base: o pull puxaria a base.
        add_worktree(cwd, &["--no-track", "-b", branch, &text, &from])
    } else if local.iter().any(|b| b == branch) {
        add_worktree(cwd, &[&text, branch])
    } else {
        let remote = remote_ref(cwd, branch)?;
        add_worktree(cwd, &["--track", "-b", branch, &text, &remote])
    };
    let failed = match &created {
        Ok(out) => out.code != 0,
        Err(_) => true,
    };
    if failed {
        // O git desfaz a pasta da worktree que falhou, mas deixa a branch do `-b`: a nova
        // tentativa com o mesmo nome esbarraria em "já existe uma branch".
        if branch_created && !had_branch && local_branch(cwd, branch)
            && !command(cwd, &["branch", "-D", branch]).is_ok_and(|o| o.code == 0)
        {
            tracing::warn!(code = "worktree_branch_not_dropped", "branch da worktree que falhou não apagada");
        }
        return Err(match created {
            Ok(out) => error(409, scrub(&out.reason("não consegui criar a worktree"))),
            Err(e) => e,
        });
    }
    if new_branch {
        // A worktree já existe: falha em registrar a base só fica no log.
        let key = format!("branch.{branch}.hangar-base");
        if !command(&target, &["config", &key, &start]).is_ok_and(|o| o.code == 0) {
            tracing::warn!("hangar-base da branch nova não gravada");
        }
    }
    copy_ignored(&main, &target);
    Ok(Worktree { path: text.into_owned(), branch: branch.to_owned(), created: true, branch_created })
}
/// As branches que a criação confere, num `git` só: cada processo custa caro no Windows carregado,
/// e o `branches()` da tela ainda roda `status` e `worktree list`, que aqui não servem.
fn refs(cwd: &Path) -> Result<(Vec<String>, Vec<String>, Option<String>)> {
    let out = checked(
        cwd,
        &["for-each-ref", "--format=%(HEAD)%00%(refname)", "refs/heads", "refs/remotes"],
        409,
    )?;
    let (mut local, mut remote_refs, mut current) = (Vec::new(), Vec::new(), None);
    for line in out.stdout.lines() {
        let Some((head, name)) = line.split_once('\0') else { continue };
        if let Some(branch) = name.strip_prefix("refs/heads/") {
            if head == "*" {
                current = Some(branch.to_owned());
            }
            local.push(branch.to_owned());
        } else if let Some((_, branch)) = name.strip_prefix("refs/remotes/").and_then(|r| r.split_once('/')) {
            remote_refs.push(branch.to_owned());
        }
    }
    let mut seen = HashSet::new();
    let remotes = remote_refs
        .into_iter()
        .filter(|b| b != "HEAD" && !local.contains(b) && seen.insert(b.clone()))
        .collect();
    Ok((local, remotes, current))
}
/// `create_branch_worktree`: a pasta leva o nome da branch (`stem`, já saneado); ocupada, ganha
/// `-2`, `-3`… até `-99`. Branch nova com nome já usado ganha o mesmo sufixo: o nome não importa.
pub fn create_branch_worktree(
    cwd: &Path,
    branch: &str,
    stem: &str,
    root: &Path,
    new_branch: bool,
    base: Option<&str>,
    location: &Path,
) -> Result<Worktree> {
    let mut branch_taken = false;
    for n in 1..100 {
        let suffixed = |s: &str| if n == 1 { s.to_owned() } else { format!("{s}-{n}") };
        let wanted = if branch_taken { suffixed(branch) } else { branch.to_owned() };
        match create_worktree_in(cwd, &wanted, &suffixed(stem), root, new_branch, base, location) {
            Err(e) if e.detail == TARGET_TAKEN => continue,
            Err(e) if new_branch && e.detail == BRANCH_TAKEN => branch_taken = true,
            other => return other,
        }
    }
    Err(error(409, TARGET_TAKEN))
}
/// Desfaz a worktree que o pedido criou (forçado: os arquivos copiados podem não estar ignorados na
/// base) e a branch local que ele criou; a que já existia fica.
pub fn undo_worktree(source: &Path, made: &Worktree, branch: &str) -> Result<()> {
    if !made.created {
        return Ok(());
    }
    remove_worktree(source, &made.path, true)?;
    if made.branch_created {
        let out = command(source, &["branch", "-D", branch])?;
        if out.code != 0 {
            return Err(error(500, scrub(&out.reason("não consegui apagar a branch"))));
        }
    }
    Ok(())
}
/// A pasta onde `create_worktree_in` põe a worktree nova desta pasta: `<location>/<pasta principal>`.
pub fn worktree_parent(cwd: &Path, root: &Path, location: &Path) -> Option<String> {
    let top = command(cwd, &["rev-parse", "--show-toplevel"]).ok().filter(|o| o.code == 0)?;
    let main = main_root(cwd, &real(Path::new(top.stdout.trim())), &real(root));
    Some(location.join(main.file_name()?).to_string_lossy().into_owned())
}
/// O destino da worktree que o convidado cria, `<location>/<pasta principal>/<nome>`: nenhum trecho
/// existente de `location` em diante pode ser link simbólico, e o destino resolve dentro de `root`.
pub fn confined_target(cwd: &Path, root: &Path, location: &Path, name: &str) -> Result<()> {
    let parent = PathBuf::from(worktree_parent(cwd, root, location).ok_or_else(|| error(409, "pasta sem repositório Git"))?);
    let target = parent.join(name);
    let linked = [location, parent.as_path(), target.as_path()].into_iter()
        .any(|step| match std::fs::symlink_metadata(step) {
            Ok(meta) => meta.file_type().is_symlink(),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        });
    if linked || !real(&target).starts_with(real(root)) {
        return Err(error(403, "a pasta da worktree sai da pasta autorizada"));
    }
    Ok(())
}
/// A mesma pasta para mostrar na tela: lida da configuração de worktrees de `home` e abreviada com `~`, como a pessoa
/// a escreve nas configurações. Sem configuração legível, `None`: a tela só não mostra a pasta.
pub fn worktree_parent_shown(cwd: &Path, root: &Path, home: &Path) -> Option<String> {
    let location = crate::worktree_settings::WorktreeSettings::load_at(&home.join(".hangar/worktree-settings.json"))
        .and_then(|s| s.location_path(home)).ok()?;
    let parent = worktree_parent(cwd, root, &location)?;
    Some(match Path::new(&parent).strip_prefix(home) {
        Ok(rest) => Path::new("~").join(rest).to_string_lossy().into_owned(),
        Err(_) => parent,
    })
}
/// Raiz do repositório principal: com `cwd` numa worktree ligada, a config mora no principal.
fn main_root(cwd: &Path, repo: &Path, root: &Path) -> PathBuf {
    match command(
        cwd,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ) {
        Ok(out) if out.code == 0 => {
            let common = real(Path::new(out.stdout.trim()));
            match common.parent() {
                // Fora da raiz autorizada não é lido; fica a raiz de onde se partiu.
                Some(main) if main.starts_with(root) => main.to_path_buf(),
                _ => repo.to_path_buf(),
            }
        }
        _ => repo.to_path_buf(),
    }
}
const COPY_MAX: u64 = 1024 * 1024;
/// A worktree nasce sem os arquivos ignorados (`.env`, `pserver.ini`) e o projeto não sobe;
/// copia os da raiz. Falha aqui só registra: a worktree já existe e serve.
pub fn copy_ignored(repo: &Path, target: &Path) -> Vec<String> {
    let args = [
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "-z",
    ];
    let out = match command(repo, &args) {
        Ok(out) if out.code == 0 => out,
        _ => {
            tracing::warn!("copy_ignored: ls-files falhou");
            return Vec::new();
        }
    };
    let mut copied = Vec::new();
    // Pasta ignorada vem com "/" no fim; subpastas ficam de fora.
    for rel in out
        .stdout
        .split('\0')
        .filter(|r| !r.is_empty() && !r.contains('/'))
    {
        let (src, dst) = (repo.join(rel), target.join(rel));
        let Ok(meta) = src.symlink_metadata() else {
            continue;
        };
        if !meta.is_file() || meta.len() > COPY_MAX {
            continue;
        }
        // Nunca sobrescreve o que a branch versiona nem segue link para fora da worktree.
        if dst.symlink_metadata().is_ok() {
            continue;
        }
        match std::fs::copy(&src, &dst) {
            Ok(_) => copied.push(rel.to_owned()),
            Err(e) => tracing::warn!(error = %e.kind(), "copy_ignored: arquivo não copiado"),
        }
    }
    copied
}
/// `git worktree add` sem prazo, como o `remove_worktree`: matar o checkout no meio deixa a worktree pela
/// metade. O longpaths vale só aqui: a pasta da worktree soma ao caminho e passa dos 260 do Windows.
fn add_worktree(cwd: &Path, args: &[&str]) -> Result<Output> {
    crate::process::run_program_to_completion(
        crate::process::git_command(None).arg("-C").arg(cwd).args(["-c", "core.longpaths=true", "worktree", "add"]).args(args),
    )
}
fn local_branch(cwd: &Path, branch: &str) -> bool {
    command(cwd, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok_and(|o| o.code == 0)
}
pub fn remove_worktree(cwd: &Path, path: &str, force: bool) -> Result<Value> {
    // Sem longpaths o Git do Windows para no primeiro caminho >260 (node_modules), mas apaga o
    // registro mesmo assim: a pasta fica pela metade e some da lista.
    let mut args = vec!["-c", "core.longpaths=true", "worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(path);
    // Apagar depende do disco; matar por prazo de leitura deixa a pasta parcialmente removida.
    let out = crate::process::run_program_to_completion(
        crate::process::git_command(None).arg("-C").arg(cwd).args(&args),
    )?;
    if out.code != 0 {
        return Err(error(
            500,
            scrub(&out.reason("não consegui remover a worktree")),
        ));
    }
    Ok(Value::Null)
}
pub fn action(cwd: &Path, action: &str) -> Result<Value> {
    let args: &[&str] = match action {
        "status" => &["status", "--short", "--branch"],
        "pull" => &["pull", "--ff-only"],
        "fetch" => &["fetch", "--all", "--prune"],
        "stash" => &["stash", "push", "--include-untracked"],
        "stash-pop" => &["stash", "pop"],
        "log" => &["log", "-n", "30", "--pretty=format:%h  %s  (%an, %ar)"],
        "revert-abort" => &["revert", "--abort"],
        "cherry-pick-abort" => &["cherry-pick", "--abort"],
        _ => return Err(error(400, "ação inválida")),
    };
    let out = run(
        cwd,
        args,
        if ["pull", "fetch"].contains(&action) {
            NETWORK
        } else {
            TIMEOUT
        },
    )?;
    invalidate(cwd);
    Ok(json!({"ok":out.code==0,"output":scrub(&out.both())}))
}
pub fn log(cwd: &Path, n: usize, grep: Option<&str>) -> Result<Value> {
    let count = n.clamp(1, 2000).to_string();
    let format = "--pretty=format:%H%x1f%h%x1f%P%x1f%D%x1f%an%x1f%at%x1f%ar%x1f%s%x1f%b%x1e";
    let pattern = grep.map(|s| format!("--grep={s}"));
    let mut args = vec!["log", "--topo-order", "-n", &count, format];
    if let Some(p) = &pattern {
        args.extend([p, "-F", "-i"]);
    }
    let out = command(cwd, &args)?;
    if out.code != 0 {
        if out.stderr.contains("does not have any commits")
            || out.stderr.contains("bad default revision")
        {
            return Ok(json!([]));
        }
        return Err(error(409, out.reason("git log falhou")));
    }
    let local = command(cwd, &["rev-list", "@{upstream}..HEAD"])
        .ok()
        .filter(|o| o.code == 0)
        .map(|o| o.stdout.lines().map(str::to_owned).collect::<HashSet<_>>())
        .unwrap_or_default();
    Ok(json!(out.stdout.split('\x1e').filter_map(|r|{let f=r.trim_matches('\n').splitn(9,'\x1f').collect::<Vec<_>>();(f.len()==9).then(||json!({"hash":f[0],"short":f[1],"parents":f[2].split_whitespace().collect::<Vec<_>>(),"refs":f[3].trim(),"author":f[4],"ts":f[5].parse::<i64>().unwrap_or(0),"rel":f[6],"subject":f[7],"body":f[8].trim_matches('\n'),"local":local.contains(f[0])}))}).collect::<Vec<_>>()))
}
pub fn log_since(cwd: &Path, desde: f64, n: usize) -> Value {
    let out = command(
        cwd,
        &[
            "log",
            &format!("--since=@{}", desde as i64),
            "-n",
            &n.to_string(),
            "--reverse",
            "--pretty=format:%h\x1f%s",
        ],
    );
    json!(
        out.ok()
            .filter(|o| o.code == 0)
            .map(|o| o
                .stdout
                .lines()
                .filter_map(|s| s
                    .split_once('\x1f')
                    .map(|(short, subject)| json!({"short":short,"subject":subject.trim()})))
                .collect::<Vec<_>>())
            .unwrap_or_default()
    )
}
pub fn lanes(mut commits: Vec<Value>) -> Value {
    fn free(lanes: &mut Vec<Option<String>>) -> usize {
        if let Some(i) = lanes.iter().position(Option::is_none) {
            i
        } else {
            lanes.push(None);
            lanes.len() - 1
        }
    }
    let mut lanes = Vec::<Option<String>>::new();
    for c in &mut commits {
        let hash = c["hash"].as_str().unwrap_or("").to_owned();
        let waiting = lanes
            .iter()
            .enumerate()
            .filter_map(|(i, h)| (h.as_deref() == Some(&hash)).then_some(i))
            .collect::<Vec<_>>();
        let col = if let Some(i) = waiting.first() {
            for extra in &waiting[1..] {
                lanes[*extra] = None;
            }
            *i
        } else {
            free(&mut lanes)
        };
        let parents = c["parents"].as_array().cloned().unwrap_or_default();
        let mut edges = Vec::new();
        if parents.is_empty() {
            lanes[col] = None;
        } else {
            for (idx, p) in parents.iter().enumerate() {
                let parent = p.as_str().unwrap_or("").to_owned();
                if let Some(i) = lanes.iter().position(|x| x.as_deref() == Some(&parent)) {
                    edges.push(json!({"to_col":i,"curved":i!=col}));
                    if idx == 0 && i != col {
                        lanes[col] = None;
                    }
                } else if idx == 0 {
                    lanes[col] = Some(parent);
                    edges.push(json!({"to_col":col,"curved":false}));
                } else {
                    let i = free(&mut lanes);
                    lanes[i] = Some(parent);
                    edges.push(json!({"to_col":i,"curved":true}));
                }
            }
        }
        let touched = edges
            .iter()
            .filter_map(|e| e["to_col"].as_u64().map(|i| i as usize))
            .chain([col])
            .collect::<HashSet<_>>();
        c["col"] = json!(col);
        c["passthrough"] = json!(
            lanes
                .iter()
                .enumerate()
                .filter_map(|(i, h)| (h.is_some() && !touched.contains(&i)).then_some(i))
                .collect::<Vec<_>>()
        );
        c["edges"] = json!(edges);
    }
    json!(commits)
}
pub fn unquote(path: &str) -> String {
    if !path.starts_with('"') || !path.ends_with('"') || path.len() < 2 {
        return path.into();
    }
    let source = &path.as_bytes()[1..path.len() - 1];
    let mut bytes = Vec::new();
    let mut i = 0;
    while i < source.len() {
        if source[i] != b'\\' || i + 1 == source.len() {
            bytes.push(source[i]);
            i += 1;
            continue;
        }
        i += 1;
        if (b'0'..=b'7').contains(&source[i]) {
            let mut value = 0u16;
            let mut n = 0;
            while i < source.len() && n < 3 && (b'0'..=b'7').contains(&source[i]) {
                value = value * 8 + u16::from(source[i] - b'0');
                i += 1;
                n += 1;
            }
            bytes.push(value as u8);
        } else {
            bytes.push(match source[i] {
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                b'b' => 8,
                b'f' => 12,
                b'v' => 11,
                b'a' => 7,
                other => other,
            });
            i += 1;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn numstat(text: &str) -> HashMap<String, (u64, u64)> {
    text.lines()
        .filter_map(|s| {
            let mut p = s.splitn(3, '\t');
            Some((
                unquote(p.nth(2)?),
                (
                    s.split('\t').next()?.parse().ok()?,
                    s.split('\t').nth(1)?.parse().ok()?,
                ),
            ))
        })
        .collect()
}
fn status_porcelain(cwd: &Path) -> Result<Vec<(String, String, Option<String>)>> {
    let out = checked(
        cwd,
        &[
            "-c",
            "core.quotePath=false",
            "status",
            "--porcelain=v1",
            "-z",
        ],
        409,
    )?;
    let mut fields = out.stdout.split('\0');
    let mut entries = Vec::new();
    while let Some(field) = fields.next() {
        if field.len() < 4 {
            continue;
        }
        let code = &field[..2];
        let path = &field[3..];
        let old = if code.contains(['R', 'C']) {
            fields.next().map(str::to_owned)
        } else {
            None
        };
        entries.push((code.to_owned(), path.to_owned(), old));
    }
    Ok(entries)
}

pub fn changed(cwd: &Path) -> Result<Value> {
    changed_with(cwd, false)
}

/// Como `changed`, mas a falha do `diff --numstat` vira erro em vez de lista sem contagem; repositório
/// ainda sem commit não tem HEAD para comparar e segue sem contagem.
pub fn changed_strict(cwd: &Path) -> Result<Value> {
    changed_with(cwd, true)
}

fn changed_with(cwd: &Path, strict: bool) -> Result<Value> {
    let entries = status_porcelain(cwd)?;
    let has_tracked = entries.iter().any(|(code, _, _)| code != "??");
    let nums = if has_tracked {
        let out = command(
            cwd,
            &[
                "-c",
                "core.quotePath=false",
                "-c",
                "diff.autoRefreshIndex=false",
                "diff",
                "--numstat",
                "--no-renames",
                "HEAD",
            ],
        );
        match out {
            Ok(o) if o.code == 0 => numstat(&o.stdout),
            _ if !strict => HashMap::new(),
            Err(e) => return Err(e),
            Ok(o) => {
                let head = command(cwd, &["rev-parse", "--verify", "-q", "HEAD"])?;
                if head.code != 1 || !head.stderr.trim().is_empty() {
                    return Err(error(500, scrub(&o.reason("git diff falhou"))));
                }
                HashMap::new()
            }
        }
    } else {
        HashMap::new()
    };
    let mut list = Vec::with_capacity(entries.len());
    for (code, path, _) in entries {
        let n = nums.get(&path);
        let staged = !matches!(code.as_bytes()[0], b' ' | b'?');
        list.push(json!({"path":path,"code":code,"staged":staged,"added":n.map(|v|v.0),"removed":n.map(|v|v.1)}));
    }
    Ok(json!(list))
}

fn changed_item(cwd: &Path, path: &str) -> Result<Value> {
    let invalid_path = path.is_empty()
        || path.contains('\0')
        || path.ends_with('/')
        || Path::new(path).components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        });
    if invalid_path {
        return Err(error(400, "arquivo não está na lista de alterados"));
    }
    // `status` retorna caminhos relativos ao toplevel; consultar no toplevel evita varrer o repo
    // inteiro e garante casamento exato do pathspec mesmo quando `cwd` é subpasta.
    let status_root = if !has_git_discovery_env()
        && let crate::repo_layout::Layout::Repo { toplevel, .. } = crate::repo_layout::layout(cwd)
    {
        toplevel
    } else {
        cwd.to_path_buf()
    };
    let out = checked(
        &status_root,
        &[
            "-c",
            "core.quotePath=false",
            "--literal-pathspecs",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--",
            path,
        ],
        409,
    )?;
    let mut fields = out.stdout.split('\0');
    while let Some(field) = fields.next() {
        if field.len() < 4 {
            continue;
        }
        let code = &field[..2];
        let entry_path = &field[3..];
        if code.contains(['R', 'C']) {
            fields.next();
        }
        if entry_path == path {
            return Ok(json!({"path": path, "code": code}));
        }
    }
    Err(error(400, "arquivo não está na lista de alterados"))
}
pub fn file_diff(cwd: &Path, path: &str) -> Result<Value> {
    let item = changed_item(cwd, path)?;
    let out = if item["code"] == "??" {
        command(cwd, &["diff", "--no-index", "--", null_file(), path])?
    } else {
        command(cwd, &["--literal-pathspecs", "diff", "HEAD", "--", path])?
    };
    if out.code >= 128 {
        return Err(error(409, out.reason("git diff falhou")));
    }
    let (diff, truncated) = cap(&out.stdout);
    Ok(json!({"path":path,"diff":diff,"truncated":truncated}))
}
pub fn discard(cwd: &Path, path: &str) -> Result<Value> {
    let item = changed_item(cwd, path)?;
    if item["code"] == "??" {
        checked(
            cwd,
            &["--literal-pathspecs", "clean", "-f", "--", path],
            409,
        )?;
    } else {
        checked(
            cwd,
            &[
                "--literal-pathspecs",
                "restore",
                "--staged",
                "--worktree",
                "--source=HEAD",
                "--",
                path,
            ],
            409,
        )?;
    }
    invalidate(cwd);
    Ok(json!({"ok":true,"path":path}))
}
pub fn commit_files(cwd: &Path, revision: &str) -> Result<Value> {
    sha(revision)?;
    let cache_key = if revision.len() == 40
        && !has_git_discovery_env()
        && let crate::repo_layout::Layout::Repo { common, .. } = crate::repo_layout::layout(cwd)
        && !common.join("refs").join("replace").exists()
        && !common.join("shallow").exists()
    {
        Some((common, revision.to_ascii_lowercase()))
    } else {
        None
    };
    if let Some(key) = cache_key.as_ref()
        && let Some(hit) = COMMIT_FILES_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned()
    {
        return Ok(hit);
    }
    let out = checked(
        cwd,
        &[
            "show",
            "--name-status",
            "-z",
            "--format=",
            "-m",
            "--first-parent",
            revision,
        ],
        409,
    )?;
    let mut f = out.stdout.split('\0').filter(|s| !s.is_empty());
    let mut list = Vec::new();
    while let Some(code) = f.next() {
        let Some(mut path) = f.next() else { break };
        if code.starts_with(['R', 'C']) {
            path = f.next().unwrap_or(path);
        }
        list.push(json!({"path":path,"code":code.chars().next().map(|c|c.to_string()).unwrap_or_default()}));
    }
    let value = json!(list);
    if let Some(key) = cache_key {
        let mut cache = COMMIT_FILES_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= 128 {
            cache.clear();
        }
        cache.insert(key, value.clone());
    }
    Ok(value)
}
pub fn commit_file_diff(cwd: &Path, revision: &str, path: &str) -> Result<Value> {
    if !commit_files(cwd, revision)?
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["path"] == path)
    {
        return Err(error(400, "arquivo não está nesse commit"));
    }
    let out = command(
        cwd,
        &[
            "--literal-pathspecs",
            "show",
            "--format=",
            "-m",
            "--first-parent",
            revision,
            "--",
            path,
        ],
    )?;
    if out.code >= 128 {
        return Err(error(409, out.reason("git show falhou")));
    }
    Ok(json!({"path":path,"diff":out.stdout}))
}
pub fn commit_diff(cwd: &Path, revision: &str) -> Result<Value> {
    sha(revision)?;
    let out = command(
        cwd,
        &["show", "--format=", "-m", "--first-parent", revision],
    )?;
    if out.code >= 128 {
        return Err(error(409, out.reason("git show falhou")));
    }
    let (diff, truncated) = cap(&out.stdout);
    Ok(json!({"sha":revision,"diff":diff,"truncated":truncated}))
}
fn base(cwd: &Path) -> Result<(Option<String>, Option<&'static str>)> {
    let resolved = real(cwd);
    let generation = CACHE_GEN.load(Ordering::Acquire);
    let stamp = (!has_git_discovery_env())
        .then(|| base_stamp(&resolved))
        .flatten();
    if let Some(stamp) = stamp.as_ref()
        && let Some((at, cached_stamp, cached_gen, result)) =
            BASE_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&resolved).cloned()
        && at.elapsed() < BASE_CACHE_TTL
        && cached_gen == generation
        && cached_stamp == *stamp
    {
        return Ok(result);
    }
    let result = compute_base(cwd)?;
    if let Some(stamp) = stamp
        && CACHE_GEN.load(Ordering::Acquire) == generation
    {
        let mut cache = BASE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= 128 {
            cache.clear();
        }
        cache.insert(resolved, (Instant::now(), stamp, generation, result.clone()));
    }
    Ok(result)
}

fn compute_base(cwd: &Path) -> Result<(Option<String>, Option<&'static str>)> {
    let head = command(cwd, &["rev-parse", "--verify", "-q", "HEAD"])?;
    if head.code != 0 {
        return Ok((None, Some("arq_motivo_sem_commit")));
    }
    let current = head.stdout.trim();
    let up = command(
        cwd,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
    )?;
    let upstream = if up.code == 0 { up.stdout.trim() } else { "" };
    let name = command(cwd, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let mut best: Option<String> = None;
    let mut on_main = false;
    for r in std::iter::once(upstream)
        .filter(|s| !s.is_empty())
        .chain(MAINLINES.iter().copied())
    {
        let out = command(cwd, &["merge-base", "HEAD", r])?;
        let b = out.stdout.trim();
        if out.code != 0 || b.is_empty() {
            continue;
        }
        if b == current {
            if MAINLINES.contains(&r)
                || (r == upstream && !r.ends_with(&format!("/{}", name.stdout.trim())))
            {
                on_main = true;
            }
            continue;
        }
        if best.is_none()
            || command(
                cwd,
                &["merge-base", "--is-ancestor", best.as_ref().unwrap(), b],
            )?
            .code
                == 0
        {
            best = Some(b.into());
        }
    }
    if on_main {
        Ok((None, Some("arq_motivo_sem_commit_proprio")))
    } else if best.is_some() {
        Ok((best, None))
    } else {
        Ok((
            None,
            Some(if upstream.is_empty() {
                "arq_motivo_sem_base_conhecida"
            } else {
                "arq_motivo_sem_commit_proprio"
            }),
        ))
    }
}
pub fn path_diff(cwd: &Path, path: &str, scope: &str) -> Result<Value> {
    if !["branch", "nao_commitado"].contains(&scope) {
        return Err(error(400, "escopo inválido"));
    }
    if path.starts_with('-') || path.contains('\0') || Path::new(path).is_absolute() {
        return Err(error(400, "caminho inválido"));
    }
    let root = real(cwd);
    let target = real(&cwd.join(path));
    if !target.starts_with(&root) {
        return Err(error(400, "caminho fora do cwd da sessão"));
    }
    let top = real(Path::new(
        checked(cwd, &["rev-parse", "--show-toplevel"], 409)?
            .stdout
            .trim(),
    ));
    if !target.starts_with(&top) {
        return Err(error(400, "caminho fora do repositório"));
    }
    if !target.is_file() {
        return Err(error(404, "arquivo não encontrado"));
    }
    if target
        .strip_prefix(&top)
        .unwrap()
        .components()
        .any(|p| p.as_os_str() == ".git")
    {
        return Err(error(403, "área interna do git"));
    }
    let (base, reason) = if scope == "branch" {
        base(cwd)?
    } else {
        (None, None)
    };
    let used = if scope == "branch" && base.is_none() {
        "nao_commitado"
    } else {
        scope
    };
    let tracked = command(
        cwd,
        &[
            "--literal-pathspecs",
            "ls-files",
            "--error-unmatch",
            "--",
            path,
        ],
    )?
    .code
        == 0;
    let (mut original, args) = (
        Value::Null,
        vec!["-c", "core.quotePath=false", "--literal-pathspecs", "diff"],
    );
    let mut args = args;
    let out = if !tracked {
        original = json!("");
        command(
            cwd,
            &[
                "-c",
                "core.quotePath=false",
                "diff",
                "--no-index",
                "--",
                null_file(),
                path,
            ],
        )?
    } else {
        let rev = if used == "branch" {
            base.as_deref()
        } else {
            Some("HEAD")
        };
        if let Some(rev) = rev {
            if used == "branch" || command(cwd, &["rev-parse", "--verify", "-q", "HEAD"])?.code == 0
            {
                args.push(rev);
            }
            let content = command(cwd, &["show", &format!("{rev}:./{path}")])?;
            if content.code == 0 && content.stdout.chars().count() <= DIFF_MAX {
                original = json!(content.stdout);
            }
        }
        args.extend(["--", path]);
        command(cwd, &args)?
    };
    if out.code >= 128 || out.code != 0 && out.stdout.is_empty() {
        return Err(error(409, out.reason("git diff falhou")));
    }
    let (diff, truncated) = cap(&out.stdout);
    Ok(
        json!({"path":path,"diff":diff,"truncated":truncated,"original":original,"escopo_pedido":scope,"escopo_usado":used,"base":base,"motivo":reason}),
    )
}
pub fn revision_action(cwd: &Path, revision: &str, prefix: &[&str]) -> Result<Value> {
    sha(revision)?;
    let mut args = prefix.to_vec();
    args.push(revision);
    let out = command(cwd, &args)?;
    invalidate(cwd);
    if out.code != 0 {
        return Err(error(409, scrub(&out.both())));
    }
    Ok(json!({"ok":true,"output":scrub(&out.both())}))
}
pub fn validate_ref(cwd: &Path, kind: &str, name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 128
        || !name.as_bytes()[0].is_ascii_alphanumeric()
        || name.contains("..")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
    {
        return Err(error(
            400,
            format!(
                "nome de {} inválido",
                if kind == "heads" { "branch" } else { "tag" }
            ),
        ));
    }
    checked(
        cwd,
        &["check-ref-format", &format!("refs/{kind}/{name}")],
        400,
    )?;
    if command(
        cwd,
        &[
            if kind == "heads" { "branch" } else { "tag" },
            "--format=%(refname:short)",
        ],
    )?
    .stdout
    .lines()
    .any(|s| s.trim() == name)
    {
        return Err(error(
            400,
            format!(
                "{} já existe: {name}",
                if kind == "heads" { "branch" } else { "tag" }
            ),
        ));
    }
    Ok(())
}
pub fn create_ref(
    cwd: &Path,
    kind: &str,
    name: &str,
    revision: Option<&str>,
    message: Option<&str>,
    switch: bool,
) -> Result<Value> {
    validate_ref(cwd, kind, name)?;
    if let Some(s) = revision {
        sha(s)?;
    }
    let message = message.filter(|m| !m.trim().is_empty());
    let mut args = if kind == "tags" {
        if let Some(message) = message {
            vec!["tag", "-a", name, "-m", message]
        } else {
            vec!["tag", name]
        }
    } else if switch {
        vec!["switch", "-c", name]
    } else {
        vec!["branch", name]
    };
    if let Some(s) = revision {
        args.push(s);
    }
    let out = checked(cwd, &args, 409)?;
    invalidate(cwd);
    Ok(json!({"ok":true,"output":out.both()}))
}
pub fn diff_worktree(cwd: &Path, revision: &str) -> Result<Value> {
    sha(revision)?;
    let out = checked(cwd, &["diff", revision], 409)?;
    let (diff, truncated) = cap(&out.stdout);
    Ok(json!({"sha":revision,"diff":diff,"truncated":truncated}))
}
pub fn sequencer(cwd: &Path) -> Result<Value> {
    for (marker, label) in [
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ] {
        let out = command(cwd, &["rev-parse", "--git-path", marker])?;
        if out.code == 0 && cwd.join(out.stdout.trim()).exists() {
            return Ok(json!(label));
        }
    }
    Ok(Value::Null)
}
pub fn containing(cwd: &Path, revision: &str) -> Result<Value> {
    sha(revision)?;
    let out = checked(
        cwd,
        &[
            "branch",
            "-a",
            "--contains",
            revision,
            "--format=%(refname)",
        ],
        409,
    )?;
    let mut local = Vec::new();
    let mut remote = Vec::new();
    for r in out.stdout.lines() {
        if let Some(s) = r.strip_prefix("refs/heads/") {
            local.push(s);
        } else if let Some(s) = r
            .strip_prefix("refs/remotes/")
            .filter(|s| !s.ends_with("/HEAD"))
        {
            remote.push(s);
        }
    }
    Ok(json!({"local":local,"remote":remote}))
}
pub fn folder_status(cwd: &Path) -> Result<Value> {
    let out = command(cwd, &["status", "--porcelain=v2", "--branch"])?;
    if out.code != 0 {
        if out.stderr.contains("not a git repository") {
            return Ok(json!({"repo":false}));
        }
        return Err(error(409, scrub(&out.reason("git status falhou"))));
    }
    let mut current: Option<String> = None;
    let mut upstream_name: Option<String> = None;
    let mut ahead: Option<u64> = None;
    let mut behind: Option<u64> = None;
    let mut dirty: usize = 0;
    for line in out.stdout.lines() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            current = (head != "(detached)").then(|| head.to_owned());
        } else if let Some(up) = line.strip_prefix("# branch.upstream ") {
            if !up.is_empty() {
                upstream_name = Some(up.to_owned());
            }
        } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
            let mut parts = ab.split_whitespace();
            ahead = parts.next().and_then(|s| s.strip_prefix('+')).and_then(|s| s.parse().ok());
            behind = parts.next().and_then(|s| s.strip_prefix('-')).and_then(|s| s.parse().ok());
        } else if !line.starts_with('#') && !line.is_empty() {
            dirty += 1;
        }
    }
    // Só expõe `upstream` quando a ref remota existe de fato (`# branch.ab` presente),
    // igual ao `git rev-parse --abbrev-ref @{upstream}` anterior.
    let upstream = ahead.is_some().then_some(upstream_name).flatten();
    let (toplevel, fetch_path) = if !has_git_discovery_env()
        && let crate::repo_layout::Layout::Repo { toplevel, .. } = crate::repo_layout::layout(cwd)
    {
        let fetch = resolve_gitdirs(&toplevel).map(|(dot, _)| dot.join("FETCH_HEAD"));
        (Some(toplevel), fetch)
    } else {
        let top = command(cwd, &["rev-parse", "--show-toplevel"])?;
        let fetch = command(cwd, &["rev-parse", "--git-path", "FETCH_HEAD"])?;
        (
            (top.code == 0).then(|| real(Path::new(top.stdout.trim()))),
            (fetch.code == 0).then(|| cwd.join(fetch.stdout.trim())),
        )
    };
    let last = fetch_path
        .and_then(|p| p.metadata().ok())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|t| t.as_secs_f64());
    Ok(json!({
        "repo": true,
        "dirty": dirty,
        "ahead": ahead,
        "behind": behind,
        "current": current,
        "upstream": upstream,
        "toplevel": toplevel.map(|p| p.to_string_lossy().into_owned()),
        "last_fetch": last,
    }))
}
fn envelope(code: &str, msg: String, params: Value) -> crate::WorkspaceError {
    crate::WorkspaceError {
        status: 409,
        detail: json!({"code":code,"msg":msg,"params":params}),
        code: None,
    }
}
pub fn guard_folder(st: &Value, sessions: &[String], confirm: bool, check: bool) -> Result<()> {
    if st["repo"] != true {
        return Err(envelope(
            "erro_git_folder_not_repo",
            "a pasta não é um repositório Git".into(),
            json!({}),
        ));
    }
    let n = st["dirty"].as_u64().unwrap_or(0);
    if n > 0 {
        return Err(envelope(
            "erro_git_folder_dirty",
            format!(
                "{n} arquivo(s) com alteração não commitada: nada foi feito. Commite ou guarde essas alterações antes; o Hangar não descarta trabalho."
            ),
            json!({"n":n}),
        ));
    }
    if check && !sessions.is_empty() && !confirm {
        let s = sessions.join(", ");
        return Err(envelope(
            "erro_git_folder_sessions",
            format!(
                "sessões abertas nesta pasta: {s}. Os arquivos delas mudariam; confirme para trocar."
            ),
            json!({"sessoes":s}),
        ));
    }
    Ok(())
}
pub fn folder_pull(cwd: &Path) -> Result<Value> {
    guard_folder(&folder_status(cwd)?, &[], false, false)?;
    network_checked(cwd, &["fetch", "--prune"])?;
    let st = folder_status(cwd)?;
    if st["upstream"].is_null() {
        return Err(envelope(
            "erro_git_folder_no_upstream",
            "a branch atual não acompanha nenhuma branch remota".into(),
            json!({}),
        ));
    }
    let (a, b) = (
        st["ahead"].as_u64().unwrap_or(0),
        st["behind"].as_u64().unwrap_or(0),
    );
    if a > 0 && b > 0 {
        return Err(envelope(
            "erro_git_folder_diverged",
            format!(
                "a branch divergiu de {} ({a} à frente, {b} atrás): pull só avança, resolva no terminal.",
                st["upstream"].as_str().unwrap_or("")
            ),
            json!({"ahead":a,"behind":b,"upstream":st["upstream"]}),
        ));
    }
    if b > 0 {
        checked(cwd, &["merge", "--ff-only", "@{upstream}"], 409)?;
        invalidate(cwd);
    }
    folder_status(cwd)
}
pub fn folder_create(
    cwd: &Path,
    name: &str,
    base: Option<&str>,
    checkout: bool,
    sessions: &[String],
    confirm: bool,
) -> Result<Value> {
    let st = folder_status(cwd)?;
    if checkout || st["repo"] != true {
        guard_folder(&st, sessions, confirm, checkout)?;
    }
    let hash = if let Some(base) = base {
        let info = branches(cwd)?;
        let r = if info["branches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b == base)
        {
            format!("refs/heads/{base}")
        } else if info["remotes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b == base)
        {
            remote_ref(cwd, base)?
        } else {
            return Err(error(400, "branch inexistente"));
        };
        Some(
            checked(
                cwd,
                &["rev-parse", "--verify", "-q", &format!("{r}^{{commit}}")],
                409,
            )?
            .stdout
            .trim()
            .to_owned(),
        )
    } else {
        None
    };
    create_ref(cwd, "heads", name, hash.as_deref(), None, checkout)?;
    folder_status(cwd)
}
pub fn last_message(cwd: &Path) -> Result<Value> {
    let out = command(cwd, &["log", "-1", "--pretty=%B"])?;
    if out.code != 0 {
        return Err(error(409, "sem commits para amend"));
    }
    Ok(json!({"message":out.stdout.trim_end_matches('\n')}))
}
pub fn commit(
    cwd: &Path,
    message: &str,
    paths: &[String],
    amend: bool,
    new_branch: Option<&str>,
) -> Result<Value> {
    if message.trim().is_empty() {
        return Err(error(400, "mensagem vazia"));
    }
    if paths.is_empty() && !amend {
        return Err(error(400, "nenhum arquivo selecionado"));
    }
    let entries = status_porcelain(cwd)?;
    let valid = entries
        .iter()
        .map(|(_, p, _)| p.as_str())
        .collect::<HashSet<_>>();
    for path in paths {
        if !valid.contains(path.as_str()) {
            return Err(error(
                400,
                format!("arquivo não está na lista de alterados: {path}"),
            ));
        }
    }
    if amend {
        last_message(cwd)?;
    }
    if let Some(name) = new_branch {
        validate_ref(cwd, "heads", name)?;
        checked(cwd, &["switch", "-c", name], 409)?;
    }
    // Cópia e renomeação trazem a origem no campo seguinte; só a renomeação entra no commit.
    let mut extra = Vec::new();
    for (code, path, old) in &entries {
        if code.starts_with('R')
            && paths.iter().any(|p| p == path)
            && let Some(old) = old
        {
            extra.push(old.clone());
        }
    }
    let mut args = vec!["--literal-pathspecs", "commit"];
    if amend {
        args.push("--amend");
    }
    args.extend(["--only", "-m", message]);
    if !paths.is_empty() {
        let mut add = vec!["--literal-pathspecs", "add", "--"];
        add.extend(paths.iter().map(String::as_str));
        checked(cwd, &add, 409)?;
        args.push("--");
        args.extend(paths.iter().map(String::as_str));
        args.extend(extra.iter().map(String::as_str));
    }
    let out = command(cwd, &args)?;
    invalidate(cwd);
    if out.code != 0 {
        return Err(error(
            409,
            scrub(&if out.stderr.trim().is_empty() {
                out.both()
            } else {
                out.stderr.trim().into()
            }),
        ));
    }
    Ok(json!({"ok":true,"output":scrub(&out.both())}))
}
pub fn push(cwd: &Path) -> Result<Value> {
    let branch = command(cwd, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let name = branch.stdout.trim();
    if name.is_empty() || name == "HEAD" {
        return Err(error(409, "sem branch atual (detached HEAD)"));
    }
    let up = command(
        cwd,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
    )?;
    let out = if up.code == 0 && !up.stdout.trim().is_empty() {
        network_checked(cwd, &["push"])?
    } else {
        if !command(cwd, &["remote"])?
            .stdout
            .split_whitespace()
            .any(|r| r == "origin")
        {
            return Err(error(
                409,
                "branch sem upstream e sem remote 'origin' — configure um remote antes",
            ));
        }
        network_checked(cwd, &["push", "-u", "origin", name])?
    };
    invalidate(cwd);
    Ok(json!({"ok":true,"output":scrub(&out.both())}))
}

#[cfg(all(test,unix))]
mod task3_cache {
    use super::*;
    use std::{fs,os::unix::fs::PermissionsExt,process::Command};

    fn age(root:&Path,diff:bool,seconds:u64) {
        let slot=CACHE.lock().unwrap()[&(real(root),diff)].clone();
        slot.lock().unwrap().as_mut().unwrap().at=Instant::now()-Duration::from_secs(seconds);
    }
    fn call(root:&Path,diff:bool)->Value {
        crate::execute(if diff {crate::Operation::GitDiffstat {cwd:Some(root.to_string_lossy().into_owned())}}
            else {crate::Operation::GitSummary {cwd:Some(root.to_string_lossy().into_owned())}}).unwrap()
    }
    /// Regrava o Git falso dentro do filho: ele roda um teste só, ninguém cria processo enquanto o arquivo está aberto,
    /// e o PATH dele só tem `bin/` (sem o `install` do `write_test_executable`).
    fn shim(path:&Path) {
        fs::write(path,SHIM).unwrap();
        fs::set_permissions(path,fs::Permissions::from_mode(0o755)).unwrap();
    }
    const SHIM:&str="#!/bin/sh\nprintf 'call\\n' >> \"$HANGAR_TASK3_CACHE_ROOT/calls\"\nprintf index > \"$HANGAR_TASK3_CACHE_ROOT/.git/index\"\nmode=$(cat \"$HANGAR_TASK3_CACHE_ROOT/mode\")\n[ \"$mode\" != broken ] || exit 1\ncase \"$*\" in *--numstat*)\n[ \"$mode\" != unborn ] || { printf \"fatal: ambiguous argument 'HEAD': unknown revision\\n\" >&2; exit 128; }\nprintf '10\\t2\\ta.py\\n3\\t0\\tdir/b.py\\n-\\t-\\timg.png\\n';;\n*) printf '## main...origin/main [ahead 2, behind 1]\\n M a.py\\n';;\nesac\n";

    #[test]
    fn public_operations_preserve_native_cache_deadlines_fingerprints_and_last_good_result() {
        const TEST:&str="git::task3_cache::public_operations_preserve_native_cache_deadlines_fingerprints_and_last_good_result";
        if let Some(root)=std::env::var_os("HANGAR_TASK3_CACHE_ROOT") {
            let root=Path::new(&root); let git=root.join("bin/git");
            let status=json!({"dirty":1,"ahead":2,"behind":1});
            assert_eq!(call(root,false),status); assert_eq!(call(root,false),status);
            assert_eq!(fs::read_to_string(root.join("calls")).unwrap().lines().count(),1);
            age(root,false,4); assert_eq!(call(root,false),status);
            assert_eq!(fs::read_to_string(root.join("calls")).unwrap().lines().count(),1);
            fs::File::open(root.join(".git/index")).unwrap().set_modified(std::time::UNIX_EPOCH+Duration::from_secs(100)).unwrap();
            assert_eq!(call(root,false),status); assert_eq!(fs::read_to_string(root.join("calls")).unwrap().lines().count(),2);
            age(root,false,4); fs::write(root.join(".git/FETCH_HEAD"),"updated").unwrap();
            assert_eq!(call(root,false),status); assert_eq!(fs::read_to_string(root.join("calls")).unwrap().lines().count(),3);
            age(root,false,11); assert_eq!(call(root,false),status); assert_eq!(fs::read_to_string(root.join("calls")).unwrap().lines().count(),4);
            assert_eq!(call(root,true),json!({"added":13,"removed":2})); assert_eq!(fs::read_to_string(root.join("calls")).unwrap().lines().count(),5);
            age(root,false,11); fs::remove_file(&git).unwrap();
            assert_eq!(call(root,false),status,"falha conserva o último bom");
            assert_eq!(crate::execute(crate::Operation::GitLogSince {cwd:root.to_string_lossy().into_owned(),desde:0.,n:14}).unwrap(),json!([]));
            shim(&git);
            age(root,false,5); assert_eq!(call(root,false),status); assert_eq!(fs::read_to_string(root.join("calls")).unwrap().lines().count(),5);
            invalidate(root); fs::remove_file(&git).unwrap(); assert_eq!(call(root,false),Value::Null); shim(&git);
            age(root,false,5); assert_eq!(call(root,false),Value::Null,"erro de lançamento conserva prazo negativo");
            age(root,false,11); assert_eq!(call(root,false),status);
            invalidate(root); fs::write(root.join("mode"),"broken").unwrap(); assert_eq!(call(root,false),Value::Null);
            fs::write(root.join("mode"),"good").unwrap(); age(root,false,2); assert_eq!(call(root,false),Value::Null);
            age(root,false,4); assert_eq!(call(root,false),status,"rc diferente de zero usa prazo curto");
            invalidate(root); fs::write(root.join("mode"),"unborn").unwrap(); assert_eq!(call(root,true),json!({}));
            invalidate(root); fs::write(root.join("mode"),"good").unwrap(); fs::remove_file(&git).unwrap();
            assert_eq!(call(root,true),Value::Null); shim(&git);
            age(root,true,5); assert_eq!(call(root,true),Value::Null,"diffstat conserva o prazo negativo nativo");
            age(root,true,11); assert_eq!(call(root,true),json!({"added":13,"removed":2}));
            invalidate(root); fs::write(root.join("mode"),"broken").unwrap(); assert_eq!(call(root,true),Value::Null);
            fs::write(root.join("mode"),"good").unwrap(); age(root,true,2); assert_eq!(call(root,true),Value::Null);
            age(root,true,4); assert_eq!(call(root,true),json!({"added":13,"removed":2}),"erro de diffstat com rc usa prazo curto");
            return;
        }
        let dir=tempfile::tempdir().unwrap(); let root=dir.path();
        fs::create_dir_all(root.join(".git/refs/heads")).unwrap(); fs::create_dir(root.join("bin")).unwrap();
        fs::write(root.join(".git/HEAD"),"ref: refs/heads/main\n").unwrap(); fs::write(root.join(".git/refs/heads/main"),"0".repeat(40)).unwrap(); fs::write(root.join(".git/index"),"index").unwrap();
        fs::write(root.join("mode"),"good").unwrap(); crate::write_test_executable(&root.join("bin/git"),SHIM);
        // O programa auxiliar cat fica no PATH privado; o Git real continua inacessível nessa prova.
        std::os::unix::fs::symlink("/bin/cat",root.join("bin/cat")).unwrap();
        let child=Command::new(std::env::current_exe().unwrap()).args(["--exact",TEST,"--nocapture"])
            .env("PATH",root.join("bin")).env("HANGAR_TASK3_CACHE_ROOT",root).output().unwrap();
        assert!(child.status.success(),"{}\n{}",String::from_utf8_lossy(&child.stdout),String::from_utf8_lossy(&child.stderr));
    }
}
