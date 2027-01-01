//! Lista de worktrees e a situação de cada uma, no formato do `worktrees.py`.
//!
//! Configuração e referências são compartilhadas por repositório; o reflog recupera a base das
//! branches criadas fora do app. `rev-list --left-right` dá ahead, behind e a ancestralidade de
//! uma vez. As worktrees rodam em paralelo.
use crate::{Result, error, git, real, worktree_residual};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const PARALLEL: usize = 8;
const DIRTY_LIST: usize = 50;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Session {
    pub name: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub git_cwd: Option<String>,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub jsonl: Option<String>,
}

/// Lexical, como o `os.path.normpath`: `..` sobe sem seguir link.
pub fn normpath(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Caminhos iguais: no Windows sem distinguir maiúsculas, como o `normcase` do Python.
pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// A pasta ausente ainda pode ter ancestrais com nome curto ou caixa diferente no Windows.
pub(crate) fn registration_path(path: &Path) -> PathBuf {
    let path = real(path);
    for ancestor in path.ancestors() {
        if let Ok(resolved) = std::fs::canonicalize(ancestor) {
            let suffix = path.strip_prefix(ancestor).unwrap();
            let resolved = crate::simplify(resolved);
            return if suffix.as_os_str().is_empty() { resolved } else { resolved.join(suffix) };
        }
    }
    path
}

/// `target` dentro de `root`, os dois pelo mesmo `real`: a caixa que o macOS devolve no
/// `canonicalize` pode não ser a do texto das raízes que o Python manda.
fn within(target: &Path, root: &str) -> bool {
    target.starts_with(real(Path::new(root)))
}

/// Teto de `git` simultâneos da lista, somando todos os pedidos: dois aparelhos abrindo a tela
/// juntos não dobram os processos.
struct Gate {
    used: Mutex<usize>,
    freed: std::sync::Condvar,
}

impl Gate {
    fn run<T>(&self, f: impl FnOnce() -> T) -> T {
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        while *used >= PARALLEL {
            used = self.freed.wait(used).unwrap_or_else(|e| e.into_inner());
        }
        *used += 1;
        drop(used);
        struct Release<'a>(&'a Gate);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                *self.0.used.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
                self.0.freed.notify_one();
            }
        }
        let _release = Release(self);
        f()
    }
}

static GATE: Gate = Gate {
    used: Mutex::new(0),
    freed: std::sync::Condvar::new(),
};

fn is_dir(path: &str) -> bool {
    !path.is_empty() && Path::new(path).is_dir()
}

pub fn repo_root_of(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    Path::new(path)
        .ancestors()
        .find(|d| d.join(".git").exists())
        .map(text)
}

/// A pasta `.git` comum da worktree `root`; `None` fora de worktree.
fn common_git_dir(root: &str) -> Option<PathBuf> {
    let dot = Path::new(root).join(".git");
    if !dot.is_file() {
        return None;
    }
    let raw = std::fs::read(&dot).ok()?;
    let pointer = String::from_utf8_lossy(&raw);
    // normpath: com `worktree.useRelativePaths` o ponteiro vem com `..`.
    let gitdir = normpath(&Path::new(root).join(pointer.trim().strip_prefix("gitdir: ")?));
    let worktrees = gitdir.parent().filter(|dir| dir.file_name().is_some_and(|n| n == "worktrees"))?;
    worktrees.parent().map(Path::to_path_buf)
}

pub fn main_repo_of(root: &str) -> String {
    common_git_dir(root).as_deref().and_then(Path::parent).map_or_else(|| root.to_owned(), text)
}

/// O nome do repositório de `root`: a pasta do checkout principal, ou a do próprio repositório quando ele é bare.
pub fn repo_name_of(root: &str) -> Option<String> {
    let common = common_git_dir(root);
    let bare = common.as_deref().filter(|dir| !dir.file_name().is_some_and(|n| n == ".git" || n == ".bare"));
    let name = match bare {
        Some(dir) => dir.file_name(),
        None => common.as_deref().and_then(Path::parent).unwrap_or(Path::new(root)).file_name(),
    }?;
    let name = name.to_string_lossy();
    Some(name.strip_suffix(".git").filter(|short| bare.is_some() && !short.is_empty()).unwrap_or(&name).to_owned())
}

/// O repositório principal de `tree`, só quando `tree` é a raiz de uma worktree e ele a lista: o ponteiro `.git`
/// da pasta, sozinho, pode ter sido escrito por qualquer um. Submódulo e repositório bare ficam sem resposta. Erro é
/// leitura que falhou sem ser por ausência: não diz se a pasta é ou não uma worktree.
pub fn linked_main(tree: &str) -> std::io::Result<Option<String>> {
    fn present<T>(read: std::io::Result<T>) -> std::io::Result<Option<T>> {
        match read {
            Ok(found) => Ok(Some(found)),
            Err(error) if matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => Ok(None),
            Err(error) => Err(error),
        }
    }
    let dot = Path::new(tree).join(".git");
    if !present(std::fs::metadata(&dot))?.is_some_and(|found| found.is_file()) { return Ok(None); }
    std::fs::read(&dot)?;
    let main = main_repo_of(tree);
    if main == tree { return Ok(None); }
    // O ponteiro é de worktree, mas o repositório não está lá (disco desmontado): não dá para desmentir nada.
    std::fs::metadata(Path::new(&main).join(".git"))?;
    let real = std::fs::canonicalize(tree).ok();
    let listed = worktree_paths(&main).iter().any(|path| {
        let path = Path::new(path);
        same_path(path, &normpath(Path::new(tree))) || (real.is_some() && std::fs::canonicalize(path).ok() == real)
    });
    if listed { return Ok(Some(main)); }
    // Fora da lista só vale como resposta se a lista inteira pôde ser lida.
    if let Some(entries) = present(std::fs::read_dir(Path::new(&main).join(".git/worktrees")))? {
        for entry in entries { present(std::fs::read(entry?.path().join("gitdir")))?; }
    }
    Ok(None)
}

/// `(pasta de administração, worktree)` de `.git/worktrees/*`, na ordem do nome.
fn admin_entries(main: &str) -> Vec<(PathBuf, String)> {
    let Ok(dir) = std::fs::read_dir(Path::new(main).join(".git").join("worktrees")) else {
        return Vec::new();
    };
    let mut entries = dir.flatten().map(|e| e.path()).collect::<Vec<_>>();
    entries.sort();
    entries
        .into_iter()
        .filter_map(|e| {
            let raw = std::fs::read(e.join("gitdir")).ok()?;
            let g = String::from_utf8_lossy(&raw).trim().to_owned();
            if g.is_empty() {
                return None;
            }
            let target = normpath(&e.join(g));
            let path = text(target.parent().unwrap_or(Path::new("")));
            Some((e, path))
        })
        .collect()
}

pub fn worktree_paths(main: &str) -> Vec<String> {
    admin_entries(main).into_iter().map(|(_, p)| p).collect()
}

fn removed_file() -> Option<PathBuf> {
    crate::home().map(|h| h.join(".hangar").join("worktrees-removidas.json"))
}

pub fn removed() -> HashMap<String, String> {
    removed_file().map(|f| removed_at(&f)).unwrap_or_default()
}

/// O mapa de remoções de um arquivo dado; ilegível ou torto vale vazio.
pub fn removed_at(file: &Path) -> HashMap<String, String> {
    try_removed_at(file).unwrap_or_default()
}

/// O mapa de remoções, com a falha à vista: ausente é vazio, ilegível ou torto é `Err` (a lista
/// recebe a pasta de casa por parâmetro e avisa, senão a worktree apagada vira pasta comum calada).
pub fn try_removed_at(file: &Path) -> std::io::Result<HashMap<String, String>> {
    let raw = match std::fs::read(file) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(e) => return Err(e),
    };
    let map: HashMap<String, Value> = serde_json::from_slice(&raw)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok(map
        .into_iter()
        .filter_map(|(k, v)| v.as_str().map(|v| (k, v.to_owned())))
        .collect())
}

/// O repositório principal de uma pasta de trabalho, que pode já não existir, com o mapa de remoções já lido e sem varrer
/// as vizinhas como `main_of_missing`. A worktree removida vale pelo mapa mesmo que a pasta dela tenha ficado; fora de
/// repositório, a própria pasta.
pub fn main_of(path: &str, removed: &HashMap<String, String>) -> String {
    Path::new(path).ancestors()
        .find_map(|dir| removed.get(dir.to_str()?).filter(|_| !dir.join(".git").exists())).cloned()
        .or_else(|| repo_root_of(path).map(|root| main_repo_of(&root)))
        .unwrap_or_else(|| path.to_owned())
}

/// Pasta sumida: o repo que ainda a lista, pelo mapa de remoções, pela irmã ou subindo.
pub fn main_of_missing(path: &str) -> String {
    if let Some(mapped) = removed().get(path).filter(|m| !m.is_empty()) {
        return mapped.clone();
    }
    let p = Path::new(path);
    let mut cands = p
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>())
        .unwrap_or_default();
    cands.sort();
    cands.extend(p.ancestors().skip(1).map(Path::to_path_buf));
    cands
        .into_iter()
        .find(|c| c.join(".git").is_dir()
            && worktree_paths(&text(c)).iter().any(|w| same_path(&normpath(Path::new(w)), &normpath(p))))
        .map(|c| text(&c))
        .unwrap_or_else(|| path.to_owned())
}

/// O que é do repositório e serve a todas as worktrees dele: lido uma vez.
pub struct Repo {
    main: String,
    main_branch: Option<String>,
    admins: Vec<(PathBuf, String)>,
    /// `None` quando a leitura falhou; metadados ausentes nunca tornam a exclusão segura.
    config: Option<HashMap<String, String>>,
    references: Option<HashMap<String, String>>,
    remotes: Option<Vec<String>>,
    /// Branch principal do remoto (`origin/HEAD`, ou a do único remoto que a publica), sem
    /// `refs/remotes/`: base de quem não tem branch.
    remote_head: Option<String>,
}

/// A branch principal do remoto ("origin/main"), pelas referências (nome, alvo) e os remotos. Com `origin`, só a HEAD dele vale;
/// outro remoto só entra quando não há `origin`.
pub(crate) fn main_head<'a>(refs: impl Iterator<Item = (&'a str, &'a str)>, remotes: &[String]) -> Option<String> {
    let heads = refs
        .filter_map(|(name, symref)| {
            let remote = name.strip_prefix("refs/remotes/")?.strip_suffix("/HEAD")?;
            Some((remote, symref.strip_prefix("refs/remotes/")?))
        })
        .collect::<Vec<_>>();
    let (_, target) = if remotes.iter().any(|remote| remote == "origin") {
        heads.iter().find(|(remote, _)| *remote == "origin")?
    } else {
        (heads.len() == 1).then(|| &heads[0])?
    };
    Some((*target).to_owned())
}

impl Repo {
    pub fn read(main: &str) -> Repo {
        let config = git::command(
            Path::new(main),
            &["config", "-z", "--get-regexp", r"^branch\..*\.hangar-base$"],
        )
        .ok()
        // Código 1 é ausência de chave; outros erros não podem tornar a exclusão segura.
        .filter(|out| out.code == 0 || out.code == 1)
        .map(|out| {
            let mut map = HashMap::new();
            let found = if out.code == 0 {
                out.stdout.as_str()
            } else {
                ""
            };
            for entry in found.split('\0') {
                let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
                let Some(name) = key
                    .strip_prefix("branch.")
                    .and_then(|s| s.strip_suffix(".hangar-base"))
                else {
                    continue;
                };
                if !value.trim().is_empty() {
                    map.insert(name.to_owned(), value.trim().to_owned());
                }
            }
            map
        });
        let listed = git::command(
            Path::new(main),
            &[
                "for-each-ref",
                "--format=%(refname)%00%(upstream)%00%(symref)",
                "refs/heads/",
                "refs/remotes/",
                "refs/tags/",
            ],
        )
        .ok()
        .filter(|out| out.code == 0)
        .map(|out| {
            out.stdout
                .lines()
                .filter_map(|line| {
                    let (name, rest) = line.split_once('\0')?;
                    let (upstream, symref) = rest.split_once('\0').unwrap_or((rest, ""));
                    Some((name.to_owned(), upstream.to_owned(), symref.to_owned()))
                })
                .collect::<Vec<_>>()
        });
        let remotes = git::command(Path::new(main), &["remote"])
            .ok()
            .filter(|out| out.code == 0)
            .map(|out| out.stdout.lines().map(str::to_owned).collect::<Vec<_>>());
        let remote_head = listed.as_ref().zip(remotes.as_ref())
            .and_then(|(refs, remotes)| main_head(refs.iter().map(|(name, _, symref)| (name.as_str(), symref.as_str())), remotes));
        let references = listed.map(|refs| {
            refs.into_iter()
                .map(|(name, upstream, _)| (name, upstream))
                .collect()
        });
        Repo {
            main: main.to_owned(),
            main_branch: git::head_info(Some(main)).0,
            admins: admin_entries(main),
            config,
            references,
            remotes,
            remote_head,
        }
    }

    fn published_base(&self, cwd: &str, base: &str, probe: &mut Probe) -> String {
        let Some(refs) = self.references.as_ref() else {
            return base.to_owned();
        };
        let remotes = self.remotes.as_deref().unwrap_or_default();
        let matches = [format!("refs/heads/{base}"), format!("refs/remotes/{base}")]
            .into_iter()
            .filter(|r| refs.contains_key(r))
            .collect::<Vec<_>>();
        if matches.len() > 1 {
            probe.failed = true;
            return base.to_owned();
        }
        let mut reference = matches.first().cloned().unwrap_or_else(|| base.to_owned());
        if matches.is_empty() && remotes.iter().any(|r| base.starts_with(&format!("{r}/"))) {
            reference = format!("refs/remotes/{base}");
        }
        if let Some(name) = reference.strip_prefix("refs/heads/")
            && let Some(upstream) = refs.get(&reference)
        {
            if upstream.starts_with("refs/remotes/") {
                reference = upstream.clone();
            } else {
                let candidates = remotes
                    .iter()
                    .map(|r| format!("refs/remotes/{r}/{name}"))
                    .filter(|r| refs.contains_key(r))
                    .collect::<Vec<_>>();
                if candidates.len() == 1 {
                    reference = candidates[0].clone();
                } else if candidates.len() > 1 {
                    probe.failed = true;
                }
            }
        }
        if !refs.contains_key(&reference)
            && probe
                .ok(
                    cwd,
                    &[
                        "rev-parse",
                        "--verify",
                        "--end-of-options",
                        &format!("{reference}^{{commit}}"),
                    ],
                )
                .is_none()
        {
            probe.failed = true;
        }
        let short = reference
            .strip_prefix("refs/heads/")
            .or_else(|| reference.strip_prefix("refs/remotes/"))
            .unwrap_or(&reference);
        // Tags têm precedência sobre branches; abreviar não pode trocar a referência escolhida.
        if refs.contains_key(&format!("refs/tags/{short}"))
            || (reference.starts_with("refs/remotes/")
                && refs.contains_key(&format!("refs/heads/{short}")))
        {
            reference
        } else {
            short.to_owned()
        }
    }

    fn base_of(&self, cwd: &str, branch: &str, probe: &mut Probe) -> Option<String> {
        let configured = self.config.as_ref().and_then(|c| c.get(branch)).cloned();
        let base = configured.or_else(|| {
            let log = probe.ok(
                cwd,
                &[
                    "reflog",
                    "show",
                    "--format=%gs",
                    &format!("refs/heads/{branch}"),
                ],
            );
            if log.is_none() {
                probe.failed = true;
            }
            let log = log.unwrap_or_default();
            let source = log
                .lines()
                .rev()
                .find_map(|l| l.strip_prefix("branch: Created from "));
            let refs = self.references.as_ref();
            let remotes = self.remotes.as_deref().unwrap_or_default();
            let source = source.filter(|s| {
                let named = s.starts_with("refs/heads/")
                    || s.starts_with("refs/remotes/")
                    || refs.is_some_and(|r| r.contains_key(&format!("refs/heads/{s}")))
                    || remotes.iter().any(|r| s.starts_with(&format!("{r}/")));
                let own = *s == branch
                    || *s == format!("refs/heads/{branch}")
                    || remotes.iter().any(|r| {
                        *s == format!("{r}/{branch}") || *s == format!("refs/remotes/{r}/{branch}")
                    });
                // HEAD e hashes não registram o destino; o remoto homônimo é a própria branch
                // publicada. O upstream não entra: `worktree add -b x ../w origin/release` rastreia a base.
                named && !own
            });
            source
                .map(str::to_owned)
                .or_else(|| self.main_branch.clone())
        });
        base.map(|b| self.published_base(cwd, &b, probe))
    }

    /// Base de quem não tem branch; sem HEAD de remoto, ou com dúvida entre remotos, não há base
    /// nem prova de merge.
    fn default_base(&self, cwd: &str, probe: &mut Probe) -> Option<String> {
        let target = self.remote_head.as_deref()?;
        Some(self.published_base(cwd, target, probe))
    }

    fn admin_of(&self, path: &str) -> Option<&PathBuf> {
        let wanted = real(Path::new(path));
        self.admins
            .iter()
            .find(|(_, p)| same_path(&real(Path::new(p)), &wanted))
            .map(|(e, _)| e)
    }

    /// Branch de uma worktree cuja pasta sumiu, pelo HEAD guardado na administração dela.
    fn gone_branch(&self, path: &str) -> Option<String> {
        let wanted = normpath(Path::new(path));
        let (admin, _) = self.admins.iter().find(|(_, p)| same_path(&normpath(Path::new(p)), &wanted))?;
        let head = std::fs::read_to_string(admin.join("HEAD")).ok()?;
        head.trim()
            .strip_prefix("ref: refs/heads/")
            .filter(|b| !b.is_empty())
            .map(str::to_owned)
    }

    fn created_at(&self, path: &str) -> Option<i64> {
        // `commondir` é escrito só no `worktree add`; `gitdir` e `HEAD` mudam depois.
        let at = std::fs::metadata(self.admin_of(path)?.join("commondir"))
            .ok()?
            .modified()
            .ok()?;
        Some(match at.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        })
    }
}

/// Uma leitura da situação: falha de `git` (prazo, não iniciou) marca `degraded`.
struct Probe {
    failed: bool,
}

impl Probe {
    fn git(&mut self, cwd: &str, args: &[&str]) -> Option<crate::process::Output> {
        match GATE.run(|| git::command(Path::new(cwd), args)) {
            Ok(out) => Some(out),
            Err(e) => {
                // Sem o detalhe: o stderr do git pode citar caminhos do usuário.
                tracing::warn!(
                    command = args[0],
                    status = e.status,
                    "worktrees: git falhou"
                );
                self.failed = true;
                None
            }
        }
    }

    fn ok(&mut self, cwd: &str, args: &[&str]) -> Option<String> {
        self.git(cwd, args)
            .filter(|o| o.code == 0)
            .map(|o| o.stdout)
    }

    fn log(&mut self, cwd: &str, rev: &str, n: usize) -> Vec<Value> {
        let count = format!("-{n}");
        let out = self
            .ok(cwd, &["log", &count, "--format=%h%x00%s%x00%ct", rev, "--"])
            .unwrap_or_default();
        out.split('\n')
            .filter_map(|line| {
                let (sha, rest) = line.split_once('\0')?;
                let (subject, at) = rest.rsplit_once('\0')?;
                let at = (!at.is_empty() && at.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| at.parse::<i64>().ok())
                    .flatten()?;
                (!sha.is_empty()).then(|| json!({"sha":sha,"subject":subject,"at":at}))
            })
            .collect()
    }
}

/// O que o `--force` apaga sem estar no status: ignorados (diretórios inteiros e arquivos sem
/// cópia idêntica na principal) e submódulos inicializados, cujo conteúdo o Git não remove sem força.
fn ignored_lost(probe: &mut Probe, path: &str, main: &str) -> Vec<String> {
    let submodules = probe
        .ok(path, &["ls-files", "--stage", "-z"])
        .unwrap_or_default()
        .split('\0')
        .filter_map(|entry| entry.strip_prefix("160000 ")?.split_once('\t').map(|(_, rel)| rel.to_owned()))
        .filter(|rel| Path::new(path).join(rel).join(".git").exists())
        .map(|rel| format!("{rel}/"))
        .collect::<Vec<_>>();
    let out = probe
        .ok(
            path,
            &[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
                "-z",
            ],
        )
        .unwrap_or_default();
    let mut lost = out
        .split('\0')
        .filter(|rel| !rel.is_empty())
        .filter(|rel| !same_file(&Path::new(path).join(rel), &Path::new(main).join(rel)))
        .map(str::to_owned)
        .chain(submodules)
        .collect::<Vec<_>>();
    lost.sort();
    lost
}

/// Em blocos, como o `filecmp`: um dump grande ignorado não vai inteiro para a memória.
fn same_file(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    if !mb.is_file() || ma.len() != mb.len() {
        return false;
    }
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let (mut ba, mut bb) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let (Ok(n), Ok(m)) = (fa.read(&mut ba), fb.read(&mut bb)) else {
            return false;
        };
        // `read` pode devolver menos que o pedido; só segue em passo igual, senão relê inteiro.
        if n != m {
            return matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y);
        }
        if n == 0 {
            return true;
        }
        if ba[..n] != bb[..n] {
            return false;
        }
    }
}

fn session_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return crate::simplify(canonical);
    }
    let path = real(path);
    // A cauda pode ter sumido; o ancestral existente ainda resolve aliases 8.3 e junctions.
    for ancestor in path.ancestors().skip(1) {
        if let Ok(canonical) = std::fs::canonicalize(ancestor) {
            return crate::simplify(canonical).join(path.strip_prefix(ancestor).unwrap());
        }
    }
    path
}

/// A lista e a exclusão usam a mesma identidade física, inclusive com uma cauda inexistente.
pub(crate) fn session_inside(s: &Session, real_path: &Path) -> bool {
    let root = session_path(real_path);
    if let Some(wt) = s.worktree_path.as_deref().filter(|w| !w.is_empty())
        && same_path(&session_path(Path::new(wt)), &root)
    {
        return true;
    }
    [s.cwd.as_deref(), s.git_cwd.as_deref()]
        .into_iter()
        .flatten()
        .filter(|c| !c.is_empty())
        .any(|c| {
            session_path(Path::new(c))
                .ancestors()
                .any(|p| same_path(p, &root))
        })
}

/// Como o `sanitize_cwd` do registry: o Claude indexa a pasta assim.
pub fn sanitize_cwd(cwd: &str) -> String {
    let trimmed = cwd.trim_end_matches(['/', '\\']);
    let clean = if trimmed.is_empty() || trimmed.ends_with(':') {
        cwd
    } else {
        trimmed
    };
    clean
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// `<uuid>.jsonl` é conversa do Claude. A cópia `<uuid>.from-<conta>.jsonl` que a exclusão de uma
/// conta deixa não é: retomá-la é recusado e adotá-la pelo mtime troca o transcript de uma sessão.
pub fn is_conversation_file(name: &str) -> bool {
    name.strip_suffix(".jsonl").is_some_and(|stem| {
        stem.len() == 36
            && stem.char_indices().all(|(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    c == '-'
                } else {
                    c.is_ascii_hexdigit()
                }
            })
    })
}

/// Conversas guardadas na pasta, menos as das sessões vivas dentro dela.
fn closed_count(path: &str, live: &HashSet<PathBuf>, bases: &[String]) -> usize {
    let project = sanitize_cwd(path);
    bases
        .iter()
        .filter_map(|b| std::fs::read_dir(Path::new(b).join(&project)).ok())
        .flat_map(|d| d.flatten())
        .filter(|e| is_conversation_file(&e.file_name().to_string_lossy()))
        .filter(|e| !live.contains(&real(&e.path())))
        .count()
}

pub fn status(
    path: &str,
    sessions: &[Session],
    repo: &Repo,
    measure: bool,
    bases: &[String],
) -> Value {
    let main = repo.main.as_str();
    let exists = is_dir(path);
    if exists && worktree_residual::missing_git(Path::new(path)) {
        let registration = worktree_residual::registration(main, path).ok();
        let inventory = worktree_residual::summary(Path::new(path)).ok();
        let names = sessions.iter().filter(|s| session_inside(s, Path::new(path)))
            .map(|s| s.name.clone()).collect::<Vec<_>>();
        let live = sessions.iter().filter(|s| session_inside(s, Path::new(path)))
            .filter_map(|s| s.jsonl.as_deref()).map(|p| real(Path::new(p))).collect();
        let created_at = repo.created_at(path);
        let size = disk_usage(path, created_at, measure);
        return json!({
            "path":path,"repo":main,"exists":true,"residual":registration.is_some(),
            "branch":registration.as_ref().and_then(|r| r.branch.as_deref()),
            "head":registration.as_ref().and_then(|r| r.head(main)),"main_branch":repo.main_branch,
            "base":null,"merged":false,"degraded":true,"ahead":0,"behind":0,
            "dirty":0,"dirty_files":[],"ignored":[],"commits":[],"last_commit":null,
            "residual_files":inventory.as_ref().map_or(&[][..], |i| i.files.as_slice()),
            "residual_entries":inventory.as_ref().map(|i| i.entries),
            "created_at":created_at,"sessions":names,"closed":closed_count(path,&live,bases),
            "size":size.as_ref().and_then(|s| s.bytes),"size_biggest":size.as_ref().and_then(|s| s.biggest.clone()),
            "size_pending":size.is_none(),"size_error":size.as_ref().is_some_and(|s| s.error),
            "size_partial":size.as_ref().is_some_and(|s| s.partial),
        });
    }
    let branch = if exists {
        git::head_info(Some(path)).0
    } else {
        repo.gone_branch(path)
    };
    let mut probe = Probe {
        failed: branch.is_some()
            && (repo.config.is_none() || repo.references.is_none() || repo.remotes.is_none()),
    };
    let cwd = if exists { path } else { main };
    let base = match branch.as_deref() {
        Some(b) => repo.base_of(cwd, b, &mut probe),
        None if exists => repo.default_base(cwd, &mut probe),
        None => None,
    };
    let head_ref = branch
        .as_deref()
        .map_or("HEAD".into(), |b| format!("refs/heads/{b}"));
    let head = probe
        .ok(
            cwd,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{head_ref}^{{commit}}"),
            ],
        )
        .map(|head| head.trim().to_owned());
    probe.failed |= head.is_none();
    let (mut ahead, mut behind, mut ancestor) = (0u64, 0u64, false);
    let mut commits = Vec::new();
    let mut last = Vec::new();
    if let (Some(base), Some(head)) = (&base, &head)
        && branch.as_ref() != Some(base)
    {
        // Nome curto perde para uma tag homônima, e o commit dela pareceria já mesclado.
        let range = format!("{base}...{head}");
        if let Some(out) = probe.ok(cwd, &["rev-list", "--left-right", "--count", &range]) {
            let mut n = out
                .split_whitespace()
                .map(|s| s.parse::<u64>().unwrap_or(0));
            behind = n.next().unwrap_or(0);
            ahead = n.next().unwrap_or(0);
            // Recém-criada aponta pro mesmo commit da base: ancestral trivial, não mesclada.
            ancestor = ahead == 0 && behind > 0;
        }
        commits = probe.log(cwd, &format!("{base}..{head}"), 3);
        if ahead > 0 && !commits.is_empty() {
            // O primeiro do `base..branch` é a ponta da branch.
            last = vec![commits[0].clone()];
        }
    }
    if last.is_empty() && (exists || branch.is_some()) {
        let reference = branch
            .as_deref()
            .map_or("HEAD".into(), |b| format!("refs/heads/{b}"));
        last = probe.log(cwd, &reference, 1);
    }
    let mut dirty_files = Vec::new();
    if exists && let Some(out) = probe.ok(path, &["status", "--porcelain"]) {
        dirty_files = out
            .split('\n')
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let code = l.get(..2).unwrap_or(l).trim();
                json!({"code": if code.is_empty() {"?"} else {code}, "path": l.get(3..).unwrap_or("")})
            })
            .collect();
    }
    // O provedor só complementa a prova local; sua indisponibilidade não desfaz a ancestralidade.
    let equivalence = if !probe.failed && !ancestor && ahead > 0 {
        base.as_deref().zip(head.as_deref()).map(|(base,head)|crate::worktree_merge::equivalent(Path::new(cwd),base,head)).unwrap_or_default()
    } else {crate::worktree_merge::Equivalence::default()};
    let external = if !probe.failed && !ancestor && !equivalence.merged && ahead > 0 {
        match (branch.as_deref(), base.as_deref()) {
            (Some(branch), Some(base)) => {
                crate::worktree_merge::probe(Path::new(cwd), branch, base)
            }
            _ => crate::worktree_merge::Proof::default(),
        }
    } else {
        crate::worktree_merge::Proof::default()
    };
    let merged = ancestor || equivalence.merged || external.merged;
    let ignored = if exists {
        ignored_lost(&mut probe, path, main)
    } else {
        Vec::new()
    };
    let real_path = real(Path::new(path));
    let inside = sessions
        .iter()
        .filter(|s| session_inside(s, &real_path))
        .collect::<Vec<_>>();
    let mut names = inside.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
    names.sort();
    let live = inside
        .iter()
        .filter_map(|s| s.jsonl.as_deref())
        .map(|j| real(Path::new(j)))
        .collect::<HashSet<_>>();
    let created_at = repo.created_at(path);
    let size = exists
        .then(|| disk_usage(path, created_at, measure))
        .flatten();
    if merged && exists {
        let current = probe
            .ok(cwd, &["rev-parse", "--verify", "HEAD^{commit}"])
            .map(|head| head.trim().to_owned());
        let current_branch = git::head_info(Some(path)).0;
        probe.failed |= current != head || current_branch != branch;
    }
    let failed = probe.failed;
    json!({
        "path": path, "repo": main, "exists": exists, "branch": branch, "base": base,
        "main_branch": repo.main_branch, "head": head,
        "equivalent_commits":equivalence.commits,
        "merge_problem": external.problem,
        // Leitura que falhou deixa dirty/ignored zerados: a situação nunca pode parecer segura.
        "merged": merged && !failed, "degraded": failed,
        "ahead": ahead, "behind": behind, "dirty": dirty_files.len(),
        "dirty_files": &dirty_files[..dirty_files.len().min(DIRTY_LIST)], "ignored": ignored,
        "last_commit": last.first(), "commits": commits,
        "created_at": created_at,
        "size": size.as_ref().map(|s| s.bytes), "size_biggest": size.as_ref().map(|s| s.biggest.clone()),
        "size_pending": exists && size.is_none(),
        "size_error": size.as_ref().is_some_and(|s| s.error),
        "size_partial": size.as_ref().is_some_and(|s| s.partial),
        "sessions": names,
        "closed": closed_count(path, &live, bases),
    })
}

/// Situação de uma pasta sem saber o repositório: o mesmo `status()` sem `main` do Python.
pub fn status_of(path: &str, sessions: &[Session], measure: bool, bases: &[String]) -> Value {
    let root = if is_dir(path) && !worktree_residual::missing_git(Path::new(path)) {
        repo_root_of(path)
    } else {
        None
    };
    let main = match root {
        Some(root) => main_repo_of(&root),
        None => main_of_missing(path),
    };
    status(path, sessions, &Repo::read(&main), measure, bases)
}

#[derive(Clone, Default)]
pub struct Discovery {
    pub repos: Vec<String>,
    pub partial: bool,
    /// Pastas percorridas.
    inspected: usize,
}

struct Cached {
    at: Instant,
    /// Fim da busca: quem esperou por ela aproveita o resultado.
    done: Instant,
    generation: u64,
    scan: Discovery,
    /// O mais longe que uma busca desta lista já foi, em pastas.
    reach: usize,
    /// Incompleta (prazo, teto ou pasta ilegível) e ainda avançando sobre a anterior: repetir logo vale a pena.
    unfinished: bool,
}

type DiscoveryCache = HashMap<Vec<String>, Cached>;
static DISCOVERY: LazyLock<Mutex<DiscoveryCache>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static SCANNING: LazyLock<Mutex<HashMap<Vec<String>, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static REFRESHING: LazyLock<(Mutex<HashSet<Vec<String>>>, std::sync::Condvar)> =
    LazyLock::new(|| (Mutex::new(HashSet::new()), std::sync::Condvar::new()));
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// A busca percorre a pasta pessoal inteira (centenas de milhares de pastas): com todos os núcleos,
/// cada pedido que a refazia travava a máquina por segundos.
static SCAN_POOL: LazyLock<std::result::Result<rayon::ThreadPool, rayon::ThreadPoolBuildError>> = LazyLock::new(|| {
    rayon::ThreadPoolBuilder::new()
        .num_threads(DISCOVERY_THREADS)
        .thread_name(|i| format!("busca-repos-{i}"))
        .build()
        .inspect_err(|error| {
            tracing::warn!(code = "worktree_discovery_pool_failed", %error, "busca de repositórios no pool de todos os núcleos");
        })
});
const DISCOVERY_THREADS: usize = 2;
/// Repositório novo fora do Hangar é raro; a lista velha responde e a busca refaz por trás.
const DISCOVERY_FRESH: Duration = Duration::from_secs(30 * 60);
/// A tela de worktrees pede a lista de novo a cada abertura e no Atualizar.
pub const DISCOVERY_SCREEN_FRESH: Duration = Duration::from_secs(30);
const DISCOVERY_UNFINISHED_FRESH: Duration = Duration::from_secs(5 * 60);
const DISCOVERY_LIMIT: usize = 1_000_000;
const DISCOVERY_BUDGET: Duration = Duration::from_secs(5);

/// Varredura em paralelo: cada pasta é lida uma vez só, e o `.git` aparece na própria listagem.
struct Walk<'a> {
    roots: &'a [String],
    /// Toda raiz parte já no começo; quem a alcança por dentro de outra não a lê de novo.
    starts: HashSet<PathBuf>,
    start: Instant,
    budget: Duration,
    stop: AtomicBool,
    partial: AtomicBool,
    inspected: AtomicUsize,
    found: Mutex<HashSet<String>>,
}

impl Walk<'_> {
    fn halt(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.partial.store(true, Ordering::Relaxed);
    }

    fn halted(&self) -> bool {
        if self.stop.load(Ordering::Relaxed) {
            return true;
        }
        let over = self.start.elapsed() > self.budget;
        if over {
            self.halt();
        }
        over
    }
}

fn scan_repositories(locations: &[String], roots: &[String], budget: Duration) -> Discovery {
    // O prazo começa quando a busca ganha vaga no pool, não na fila.
    match &*SCAN_POOL {
        Ok(pool) => pool.install(|| walk_repositories(locations, roots, budget)),
        Err(_) => walk_repositories(locations, roots, budget),
    }
}

fn walk_repositories(locations: &[String], roots: &[String], budget: Duration) -> Discovery {
    let walk = Walk {
        roots,
        starts: locations.iter().map(|p| real(Path::new(p))).collect(),
        start: Instant::now(),
        budget,
        stop: AtomicBool::new(false),
        partial: AtomicBool::new(false),
        inspected: AtomicUsize::new(0),
        found: Mutex::default(),
    };
    rayon::scope(|scope| {
        for path in &walk.starts {
            let walk = &walk;
            scope.spawn(move |scope| visit(scope, path.clone(), walk));
        }
    });
    let mut repos = walk
        .found
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .collect::<Vec<_>>();
    repos.sort();
    Discovery { repos, partial: walk.partial.into_inner(), inspected: walk.inspected.into_inner() }
}

fn skipped_artifact(name: &str) -> bool {
    matches!(name, "node_modules" | "target" | ".venv" | "venv" | "__pycache__" | ".cache")
}

/// Lê uma pasta, anota o repositório dela e manda percorrer as subpastas.
fn visit<'s>(scope: &rayon::Scope<'s>, path: PathBuf, walk: &'s Walk<'s>) {
    if walk.halted() {
        return;
    }
    if walk.inspected.fetch_add(1, Ordering::Relaxed) >= DISCOVERY_LIMIT {
        walk.halt();
        return;
    }
    let incomplete = || walk.partial.store(true, Ordering::Relaxed);
    let Ok(entries) = std::fs::read_dir(&path) else {
        return incomplete();
    };
    let mut repository = false;
    for entry in entries {
        // Uma pasta com centenas de milhares de entradas não segura a busca além do prazo.
        if walk.halted() {
            break;
        }
        let Ok(entry) = entry else {
            incomplete();
            continue;
        };
        let name = entry.file_name();
        if name == ".git" {
            repository = true;
            continue;
        }
        // O tipo vem da listagem e não segue links; no Windows o `is_symlink` cobre a junction.
        let Ok(kind) = entry.file_type() else {
            incomplete();
            continue;
        };
        if !kind.is_dir() || kind.is_symlink() {
            continue;
        }
        // Pasta que ainda está só na nuvem (OneDrive) busca o conteúdo pela rede ao ser listada e
        // não guarda repositório utilizável; a já baixada é percorrida.
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const RECALL_ON_OPEN: u32 = 0x40000;
            const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
            match entry.metadata() {
                Ok(meta) if meta.file_attributes() & (RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0 => continue,
                Ok(_) => {}
                Err(_) => {
                    incomplete();
                    continue;
                }
            }
        }
        let child = entry.path();
        if walk.starts.contains(&child) {
            continue;
        }
        // Um repositório com nome de artefato continua sendo um repositório.
        if skipped_artifact(&name.to_string_lossy()) && !child.join(".git").exists() {
            continue;
        }
        scope.spawn(move |scope| visit(scope, child, walk));
    }
    if repository {
        let main = text(&real(Path::new(&main_repo_of(&text(&path)))));
        if walk.roots.iter().any(|root| within(Path::new(&main), root)) {
            walk.found.lock().unwrap_or_else(|e| e.into_inner()).insert(main);
        }
    }
}

/// A pasta principal de cada pasta de trabalho, pelo caminho real e sem repetir: o mesmo repo por um symlink
/// apareceria duas vezes.
pub fn main_repos<'a>(dirs: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut mains = dirs.into_iter().filter_map(repo_root_of)
        .map(|root| text(&real(Path::new(&main_repo_of(&root))))).collect::<Vec<_>>();
    mains.sort();
    mains.dedup();
    mains
}

/// URL do `origin` de uma raiz. Só sob pedido (balanceamento): a lista de worktrees não paga o `git`.
pub fn origin_url(root: &str) -> Option<String> {
    let out = git::command(Path::new(root), &["config", "--get", "remote.origin.url"]).ok()?;
    let url = out.stdout.trim();
    (out.code == 0 && !url.is_empty()).then(|| url.to_owned())
}

/// Repositórios autorizados, inclusive quando já não há conversa recente deles.
pub fn discover_repositories(roots: &[String]) -> Discovery {
    discover_within(roots, DISCOVERY_FRESH)
}

/// Só a primeira busca de uma lista de raízes é esperada; depois quem pede recebe a guardada.
fn discover_within(roots: &[String], fresh: Duration) -> Discovery {
    let (key, locations) = discovery_key(roots);
    match cached(&key, fresh) {
        Some((scan, true)) => scan,
        Some((scan, false)) => {
            refresh_behind(key, locations, roots.to_vec());
            scan
        }
        None => rescan(&key, &locations, roots, Instant::now()),
    }
}

/// O Hangar criou um repositório (clone): a próxima leitura de cada lista busca de novo por trás.
pub fn discovery_changed() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Busca de novo por trás quando a lista guardada passou de `older_than`, sem esperar.
pub fn refresh_discovery(roots: &[String], older_than: Duration) {
    let (key, locations) = discovery_key(roots);
    if let Some((_, false)) = cached(&key, older_than) {
        refresh_behind(key, locations, roots.to_vec());
    }
}

fn discovery_key(roots: &[String]) -> (Vec<String>, Vec<String>) {
    let mut locations = roots.to_vec();
    if let Some(home) = crate::home()
        && let Ok(settings) = crate::worktree_settings::load_default()
        && let Ok(location) = settings.location_path(&home)
        && location.is_dir()
        && roots.iter().any(|root| within(&location, root))
    {
        locations.push(text(&location));
    }
    locations.sort();
    locations.dedup();
    let mut key = roots.to_vec();
    key.sort();
    key.push(String::new());
    key.extend(locations.iter().cloned());
    (key, locations)
}

/// Numa pasta pessoal grande toda busca para no prazo: a que não avançou sobre a anterior vale como a
/// completa, senão a varredura se repetiria para sempre.
fn fresh_for(cached: &Cached, fresh: Duration) -> Duration {
    if cached.unfinished { fresh.min(DISCOVERY_UNFINISHED_FRESH) } else { fresh }
}

/// A lista guardada e se ela ainda vale.
fn cached(key: &[String], fresh: Duration) -> Option<(Discovery, bool)> {
    let generation = GENERATION.load(Ordering::Relaxed);
    DISCOVERY
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(key)
        .map(|c| (c.scan.clone(), c.generation == generation && c.at.elapsed() < fresh_for(c, fresh)))
}

/// Uma varredura por lista de raízes: quem chega durante ela espera e lê o resultado, e outra
/// lista de raízes não espera esta.
fn rescan(key: &[String], locations: &[String], roots: &[String], asked: Instant) -> Discovery {
    let turn = {
        let mut scanning = SCANNING.lock().unwrap_or_else(|error| error.into_inner());
        if scanning.len() >= 16 {
            scanning.retain(|_, turn| Arc::strong_count(turn) > 1);
        }
        scanning.entry(key.to_vec()).or_default().clone()
    };
    let _turn = turn.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(c) = DISCOVERY.lock().unwrap_or_else(|error| error.into_inner()).get(key)
        && c.done >= asked
        && c.generation == GENERATION.load(Ordering::Relaxed)
    {
        return c.scan.clone();
    }
    // Mudança durante a busca deixa o resultado já velho.
    let generation = GENERATION.load(Ordering::Relaxed);
    let at = Instant::now();
    let mut scan = scan_repositories(locations, roots, DISCOVERY_BUDGET);
    let mut cache = DISCOVERY.lock().unwrap_or_else(|error| error.into_inner());
    // Busca que não chegou ao fim não tira da lista o que a anterior achou.
    let (mut unfinished, mut reach) = (scan.partial, scan.inspected);
    if scan.partial && let Some(old) = cache.get(key) {
        scan.repos.extend(old.scan.repos.iter().cloned());
        scan.repos.sort();
        scan.repos.dedup();
        // A folga cobre a oscilação de quanto cabe no prazo; depois de um clone, a busca precisa chegar até ele.
        unfinished = scan.repos.len() > old.scan.repos.len()
            || scan.inspected > old.reach + old.reach / 10
            || old.generation != generation;
        reach = reach.max(old.reach);
    }
    if cache.len() >= 16 {
        cache.clear();
    }
    cache.insert(key.to_vec(), Cached { at, done: Instant::now(), generation, scan: scan.clone(), reach, unfinished });
    scan
}

/// Uma busca por trás por lista de raízes; pedido que chega com ela andando não abre outra.
fn refresh_behind(key: Vec<String>, locations: Vec<String>, roots: Vec<String>) {
    struct Done(Vec<String>);
    impl Drop for Done {
        fn drop(&mut self) {
            let (running, finished) = &*REFRESHING;
            running.lock().unwrap_or_else(|error| error.into_inner()).remove(&self.0);
            finished.notify_all();
        }
    }
    if !REFRESHING.0.lock().unwrap_or_else(|error| error.into_inner()).insert(key.clone()) {
        return;
    }
    let done = Done(key.clone());
    let asked = Instant::now();
    // Sem thread a lista velha continua valendo e o próximo pedido tenta de novo.
    if let Err(error) = std::thread::Builder::new().name("busca-repos".into()).spawn(move || {
        let _done = done;
        rescan(&key, &locations, &roots, asked);
    }) {
        tracing::warn!(code = "worktree_discovery_thread_failed", error = %error.kind(), "busca de repositórios por trás não começou");
    }
}

#[cfg(test)]
fn wait_for_refresh(roots: &[String]) {
    let (key, _) = discovery_key(roots);
    let (running, finished) = &*REFRESHING;
    let guard = running.lock().unwrap_or_else(|error| error.into_inner());
    let (guard, timeout) = finished
        .wait_timeout_while(guard, Duration::from_secs(30), |running| running.contains(&key))
        .unwrap_or_else(|error| error.into_inner());
    drop(guard);
    assert!(!timeout.timed_out(), "a busca por trás não terminou");
}

/// Ausência de repositórios não esconde uma varredura que ficou incompleta.
pub fn discovery_problem(roots: &[String]) -> Option<&'static str> {
    discover_repositories(roots)
        .partial
        .then_some("worktree_discovery_incomplete")
}

/// `roots`: só repos dentro delas. `repo`: só o desse repositório, mesmo sem sessão aberta.
pub fn list_all(
    cwds: &[String],
    sessions: &[Session],
    roots: Option<&[String]>,
    repo: Option<&str>,
    measure: bool,
    bases: &[String],
) -> Value {
    let mut wanted: Vec<&str> = match repo {
        Some(r) => vec![r],
        None => cwds.iter().map(String::as_str).collect(),
    };
    wanted.sort_unstable();
    wanted.dedup();
    let discovery = if repo.is_none() {
        roots.map(discover_repositories).unwrap_or_default()
    } else {
        Discovery::default()
    };
    let mut mains = main_repos(wanted);
    mains.extend(discovery.repos);
    mains.sort();
    mains.dedup();
    let repos = mains
        .into_iter()
        .filter(|m| {
            roots.is_none_or(|roots| {
                let m = real(Path::new(m));
                roots.iter().any(|r| within(&m, r))
            })
        })
        // Sem worktree o repo sai da lista: não paga o `git config` do Repo::read.
        .filter(|m| !admin_entries(m).is_empty())
        .map(|m| Repo::read(&m))
        .filter(|r| !r.admins.is_empty())
        .collect::<Vec<_>>();
    let jobs = repos
        .iter()
        .enumerate()
        .flat_map(|(i, r)| r.admins.iter().map(move |(_, p)| (i, p.as_str())))
        .collect::<Vec<_>>();
    let results = Mutex::new(vec![Value::Null; jobs.len()]);
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..PARALLEL.min(jobs.len()) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((r, path)) = jobs.get(i) else { break };
                    let value = status(path, sessions, &repos[*r], measure, bases);
                    results.lock().unwrap_or_else(|e| e.into_inner())[i] = value;
                }
            });
        }
    });
    let mut results = results
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter();
    Value::Array(
        repos
            .iter()
            .map(|r| {
                let worktrees = results.by_ref().take(r.admins.len()).collect::<Vec<_>>();
                json!({"repo": r.main, "worktrees": worktrees, "discovery_partial": discovery.partial})
            })
            .collect(),
    )
}

/// Pasta dentro de uma raiz liberada: a fronteira do `_allowed_scan_root` do `api.py`.
fn allowed_scan_root(path: &str, roots: &[String]) -> Result<()> {
    let target = real(Path::new(path));
    if !roots.iter().any(|r| within(&target, r)) {
        return Err(error(403, "root not allowed"));
    }
    if !target.exists() {
        return Err(error(404, "path not found"));
    }
    if !target.is_dir() {
        return Err(error(400, "not a directory"));
    }
    Ok(())
}

/// Worktree fora das raízes (o Codex cria em `~/.codex/worktrees`) vale pelo repo principal
/// que a registra, se ele estiver numa raiz.
fn registered_in_allowed_repo(path: &str, roots: &[String]) -> bool {
    if worktree_residual::missing_git(Path::new(path)) {
        return residual_main(path, roots).is_some();
    }
    let main = if is_dir(path) {
        let Some(root) = repo_root_of(path) else {
            return false;
        };
        if real(Path::new(&root)) != real(Path::new(path)) {
            return false;
        }
        main_repo_of(&root)
    } else {
        main_of_missing(path)
    };
    let real_path = real(Path::new(path));
    real(Path::new(&main)) != real_path
        && allowed_scan_root(&main, roots).is_ok()
        && worktree_paths(&main)
            .iter()
            .any(|p| p == path || real(Path::new(p)) == real_path)
}

/// Repo/worktree dentro de uma raiz autorizada; pasta sumida valida pela pasta-mãe.
pub fn allowed_repo(path: &str, roots: &[String]) -> Result<String> {
    let dir = is_dir(path);
    let probe = if dir {
        path.to_owned()
    } else {
        text(Path::new(path).parent().unwrap_or(Path::new("")))
    };
    if let Err(e) = allowed_scan_root(&probe, roots)
        && !registered_in_allowed_repo(path, roots)
    {
        return Err(e);
    }
    Ok(if dir {
        text(&real(Path::new(path)))
    } else {
        path.to_owned()
    })
}

/// O convidado alcança só o que fica, pelo caminho real, dentro da pasta dele: a worktree de fora
/// registrada num repositório da pasta, que `allowed_repo` aceita, é exceção só do dono.
pub fn guest_inside(path: &str, root: &str) -> Result<()> {
    if within(&real(Path::new(path)), root) { Ok(()) } else { Err(error(403, "root not allowed")) }
}

/// `guest_inside` do repositório, do principal dele e dos diretórios onde o git grava: o `.git` em
/// arquivo pode apontar para qualquer lugar, e o git de uma worktree também grava no principal.
pub fn guest_inside_repo(path: &str, root: &str) -> Result<()> {
    guest_inside(path, root)?;
    let top = repo_root_of(path).ok_or_else(|| error(404, "repositório não encontrado"))?;
    guest_inside(&main_repo_of(&top), root)?;
    let (git_dir, common) = git_dirs(&top).ok_or_else(|| error(403, "root not allowed"))?;
    if within(&git_dir, root) && within(&common, root) { Ok(()) } else { Err(error(403, "root not allowed")) }
}

/// `guest_inside_repo` de uma worktree do detalhe; a residual (sem `.git`) vale pelo principal registrado,
/// que `status_allowed` só acha dentro das raízes que recebe.
pub fn guest_inside_worktree(path: &str, root: &str) -> Result<()> {
    if worktree_residual::missing_git(Path::new(path)) {
        guest_inside(path, root)?;
        let main = residual_main(path, &[root.to_owned()]).ok_or_else(|| error(403, "root not allowed"))?;
        return guest_inside_repo(&main, root);
    }
    guest_inside_repo(path, root)
}

/// O diretório git efetivo de `top` e o comum dele, pelo caminho real; `.git` ilegível é `None`.
fn git_dirs(top: &str) -> Option<(PathBuf, PathBuf)> {
    let dot = Path::new(top).join(".git");
    let git_dir = if dot.is_file() {
        let raw = std::fs::read_to_string(&dot).ok()?;
        normpath(&Path::new(top).join(raw.trim().strip_prefix("gitdir: ")?))
    } else { dot };
    let common = match std::fs::read_to_string(git_dir.join("commondir")) {
        Ok(rel) => normpath(&git_dir.join(rel.trim())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => git_dir.clone(),
        Err(_) => return None,
    };
    Some((real(&git_dir), real(&common)))
}

pub fn allowed_fetch_repo(path: &str, roots: &[String]) -> Result<String> {
    if worktree_residual::missing_git(Path::new(path))
        && let Err(error) = allowed_scan_root(path, roots)
    {
        return Err(error);
    }
    allowed_repo(path, roots)
}

pub fn allowed_worktree(path: &str, roots: &[String]) -> Result<String> {
    let path = allowed_repo(path, roots)?;
    // Pasta que existe mas não é raiz de repo/worktree daria uma situação inventada.
    if is_dir(&path) && !Path::new(&path).join(".git").exists()
        && residual_main(&path, roots).is_none() {
        return Err(error(404, "não é um repositório git"));
    }
    Ok(path)
}

fn residual_main(path: &str, roots: &[String]) -> Option<String> {
    let candidate = main_of_missing(path);
    let valid = |main: &str| allowed_scan_root(main, roots).is_ok()
        && worktree_residual::registration(main, path).is_ok();
    if valid(&candidate) { return Some(candidate); }
    discover_repositories(roots).repos.into_iter().find(|main| valid(main))
}

pub fn status_allowed(path: &str, roots: &[String], sessions: &[Session], measure: bool, bases: &[String]) -> Result<Value> {
    let path = allowed_worktree(path, roots)?;
    if worktree_residual::missing_git(Path::new(&path))
        && let Some(main) = residual_main(&path, roots) {
        return Ok(status(&path, sessions, &Repo::read(&main), measure, bases));
    }
    Ok(status_of(&path, sessions, measure, bases))
}

// --- Espaço em disco: medido por trás, uma pasta por vez, com cache ---

const SIZE_TTL: Duration = Duration::from_secs(15 * 60);
/// Medição que falhou volta a ser tentada depois disso, não a cada leitura.
const SIZE_RETRY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
pub struct Size {
    pub bytes: Option<u64>,
    pub biggest: Option<Value>,
    pub error: bool,
    pub partial: bool,
}

/// Chave com a data de criação: worktree recriada no mesmo caminho não herda o tamanho velho.
type SizeKey = (String, Option<i64>);

#[derive(Default)]
struct Sizes {
    done: HashMap<SizeKey, (Instant, Size)>,
    running: HashSet<SizeKey>,
    queue: Option<mpsc::Sender<SizeKey>>,
}

static SIZES: LazyLock<Mutex<Sizes>> = LazyLock::new(Mutex::default);

/// Do cache; vencido ou ausente agenda a medição e devolve o que houver. A lista nunca espera.
pub fn disk_usage(path: &str, created_at: Option<i64>, schedule: bool) -> Option<Size> {
    let key = (path.to_owned(), created_at);
    let mut sizes = SIZES.lock().unwrap_or_else(|e| e.into_inner());
    let hit = sizes.done.get(&key).cloned();
    let stale = hit.as_ref().is_none_or(|(due, _)| Instant::now() >= *due);
    if schedule && stale && !sizes.running.contains(&key) {
        if sizes.queue.is_none() {
            let (tx, rx) = mpsc::channel::<SizeKey>();
            // ponytail: uma medição por vez para não disputar disco com o resto da máquina.
            let spawned = std::thread::Builder::new()
                .name("wt-size".into())
                .spawn(move || {
                    for key in rx {
                        measure(key);
                    }
                });
            match spawned {
                Ok(_) => sizes.queue = Some(tx),
                // Sem thread a medição fica pendente e a próxima leitura tenta de novo.
                Err(_) => tracing::error!("worktrees: não abri a thread de medição"),
            }
        }
        if let Some(queue) = &sizes.queue
            && queue.send(key.clone()).is_ok()
        {
            sizes.running.insert(key);
        } else {
            // A fila morreu: sem isto, toda worktree ficaria "medindo" para sempre, calada.
            tracing::error!("worktrees: fila de medição parou; recriando");
            sizes.queue = None;
        }
    }
    hit.map(|(_, size)| size)
}

fn measure(key: SizeKey) {
    let path = Path::new(&key.0);
    let (due, size) = match std::panic::catch_unwind(|| tree_size(path)) {
        Ok(Ok(size)) => (Instant::now() + SIZE_TTL, size),
        failed => {
            if !matches!(failed, Ok(Err(_))) {
                tracing::error!("worktrees: pânico ao medir o espaço");
            } else {
                tracing::warn!("worktrees: não medi o espaço de uma worktree");
            }
            let size = Size {
                bytes: None,
                biggest: None,
                error: true,
                partial: false,
            };
            (Instant::now() + SIZE_RETRY, size)
        }
    };
    let mut sizes = SIZES.lock().unwrap_or_else(|e| e.into_inner());
    sizes.running.remove(&key);
    // Chave de worktree apagada ou recriada nunca mais é lida: sai quando venceu há tempo.
    let now = Instant::now();
    sizes.done.retain(|_, (due, _)| now < *due + SIZE_TTL);
    // Apagada durante a medição: não volta para o cache.
    if path.is_dir() {
        sizes.done.insert(key, (due, size));
    } else {
        sizes.done.remove(&key);
    }
}

fn entry_bytes(meta: &std::fs::Metadata) -> u64 {
    // Blocos ocupados, como o `du`; o Windows não os informa.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.blocks() * 512
    }
    #[cfg(not(unix))]
    {
        meta.len()
    }
}

/// Link e junction não contam: o `is_symlink` do Windows cobre os dois.
fn tree_size(path: &Path) -> std::io::Result<Size> {
    let mut skipped = 0usize;
    let mut biggest: Option<(String, u64)> = None;
    let mut total = 0u64;
    for entry in std::fs::read_dir(path)? {
        let Ok(entry) = entry else {
            skipped += 1;
            continue;
        };
        let bytes = entry_tree(&entry, &mut skipped);
        total += bytes;
        if biggest.as_ref().is_none_or(|(_, b)| bytes > *b) {
            biggest = Some((entry.file_name().to_string_lossy().into_owned(), bytes));
        }
    }
    if skipped > 0 {
        tracing::warn!(
            skipped,
            "worktrees: pastas ilegíveis ao medir; o total é parcial"
        );
    }
    Ok(Size {
        bytes: Some(total),
        biggest: biggest.map(|(name, bytes)| json!({"name": name, "bytes": bytes})),
        error: false,
        partial: skipped > 0,
    })
}

fn entry_tree(entry: &std::fs::DirEntry, skipped: &mut usize) -> u64 {
    let Ok(kind) = entry.file_type() else {
        *skipped += 1;
        return 0;
    };
    if kind.is_symlink() {
        return 0;
    }
    if !kind.is_dir() {
        return entry
            .metadata()
            .map(|m| entry_bytes(&m))
            .unwrap_or_else(|_| {
                *skipped += 1;
                0
            });
    }
    let mut total = 0;
    let mut stack = vec![entry.path()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            *skipped += 1;
            continue;
        };
        for e in read {
            let Ok(e) = e else {
                *skipped += 1;
                continue;
            };
            match e.file_type() {
                Ok(k) if k.is_symlink() => {}
                Ok(k) if k.is_dir() => stack.push(e.path()),
                Ok(_) => match e.metadata() {
                    Ok(m) => total += entry_bytes(&m),
                    Err(_) => *skipped += 1,
                },
                Err(_) => *skipped += 1,
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    /// Um `.git` em arquivo que aponta para fora da pasta do convidado leva o git para fora: recusado,
    /// mesmo com o `gitdir` fora de `worktrees/<id>`; o repositório comum dentro dela passa.
    #[test]
    fn guest_repo_with_a_git_file_pointing_outside_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let base = super::real(dir.path());
        let (ana, owner) = (base.join("ana"), base.join("dono/proj/.git"));
        std::fs::create_dir_all(&owner).unwrap();
        std::fs::create_dir_all(ana.join("proj")).unwrap();
        std::fs::write(ana.join("proj/.git"), format!("gitdir: {}\n", owner.display())).unwrap();
        std::fs::create_dir_all(ana.join("mine/.git")).unwrap();
        let root = ana.to_string_lossy().into_owned();
        assert_eq!(super::guest_inside_repo(&ana.join("proj").to_string_lossy(), &root).unwrap_err().status, 403);
        super::guest_inside_repo(&ana.join("mine").to_string_lossy(), &root).unwrap();
    }

    use super::*;

    #[test]
    fn discovery_finds_repositories_without_recent_conversations() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        let main = root.join("group/repository");
        let linked = dir.path().join("old-worktree");
        std::fs::create_dir_all(&main).unwrap();
        fixture_git(&main, &["init", "-b", "main"]);
        fixture_git(&main, &["commit", "--allow-empty", "-m", "Base"]);
        fixture_git(&main, &["worktree", "add", "-b", "old-feature", linked.to_str().unwrap(), "main"]);
        let rows = list_all(&[], &[], Some(&[text(&root)]), None, false, &[]);
        let repos = rows.as_array().unwrap();
        assert_eq!(
            repos.len(),
            1,
            "Repositório antigo deve aparecer sem conversa recente"
        );
        assert_eq!(repos[0]["repo"], text(&real(&main)));
        let worktrees = repos[0]["worktrees"].as_array().unwrap();
        assert_eq!(
            worktrees.len(),
            1,
            "Checkout principal deve ficar fora das worktrees"
        );
        assert_eq!(
            std::fs::canonicalize(worktrees[0]["path"].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(&linked).unwrap()
        );
        let head = worktrees[0]["head"]
            .as_str()
            .expect("SHA completo para revalidar a exclusão");
        assert_eq!(
            head.len(),
            40,
            "Identidade do commit não pode levar quebra de linha"
        );
    }

    #[test]
    fn discovery_large_asset_directory_keeps_nested_repositories_and_artifact_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        let parent = root.join("project");
        let assets = parent.join("apps/web/dist/assets");
        let nested = parent.join("tools/target");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::create_dir_all(&nested).unwrap();
        for repo in [&parent, &nested] {
            fixture_git(repo, &["init", "-b", "main"]);
        }
        for i in 0..20_001 {
            std::fs::write(assets.join(format!("asset-{i}.js")), "").unwrap();
        }
        let scan = discover_repositories(&[text(&root), text(&parent)]);
        assert!(!scan.partial, "arquivos comuns não podem esgotar a descoberta de pastas");
        let mut expected = vec![text(&real(&parent)), text(&real(&nested))];
        expected.sort();
        assert_eq!(scan.repos, expected);
    }

    #[test]
    fn discovery_preserves_real_repositories_named_like_build_artifacts_and_reports_incomplete_reads()
     {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        let repo = root.join("target");
        std::fs::create_dir_all(&repo).unwrap();
        let config = dir.path().join("gitconfig");
        std::fs::write(&config, "").unwrap();
        let out = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .arg(&repo)
            .env("GIT_CONFIG_GLOBAL", &config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", dir.path())
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(
            discover_repositories(&[text(&root)]).repos,
            vec![text(&real(&repo))]
        );
        let invalid_root = dir.path().join("not-a-directory");
        std::fs::write(&invalid_root, "file").unwrap();
        assert_eq!(
            discovery_problem(&[text(&invalid_root)]),
            Some("worktree_discovery_incomplete")
        );
    }

    #[test]
    fn missing_root_inside_another_still_marks_the_discovery_incomplete() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        std::fs::create_dir(&root).unwrap();
        let scan = discover_repositories(&[text(&root), text(&root.join("ausente"))]);
        assert!(scan.partial, "raiz configurada que não existe deixa a busca incompleta");
    }

    #[test]
    fn discovery_finishes_a_tree_with_thirty_thousand_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        for i in 0..30_000 {
            std::fs::create_dir_all(root.join("dados").join((i % 100).to_string()).join(i.to_string())).unwrap();
        }
        let repo = root.join("dados/7/repositorio");
        std::fs::create_dir_all(&repo).unwrap();
        fixture_git(&repo, &["init", "-b", "main"]);
        let roots = [text(&root)];
        let scan = scan_repositories(&roots, &roots, Duration::from_secs(600));
        assert!(!scan.partial, "a busca tem de chegar ao fim numa árvore com 30 mil pastas");
        assert_eq!(scan.repos, vec![text(&real(&repo))]);
    }

    #[cfg(unix)]
    #[test]
    fn discovery_does_not_follow_a_link_outside_the_authorized_roots() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        let external = dir.path().join("outside");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir_all(external.join(".git")).unwrap();
        std::os::unix::fs::symlink(&external, root.join("linked")).unwrap();
        let discovery = discover_repositories(&[text(&root)]);
        assert!(discovery.repos.is_empty());
        assert!(!discovery.partial);
    }

    fn new_repo(path: &Path) -> String {
        std::fs::create_dir_all(path).unwrap();
        fixture_git(path, &["init", "-b", "main"]);
        text(&real(path))
    }

    #[test]
    fn an_old_discovery_answers_with_what_it_had_and_searches_again_behind() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        let a = new_repo(&root.join("a"));
        let roots = [text(&root)];
        let fresh = Duration::from_secs(600);
        assert_eq!(discover_within(&roots, fresh).repos, vec![a.clone()]);
        let b = new_repo(&root.join("b"));
        assert_eq!(discover_within(&roots, fresh).repos, vec![a.clone()], "lista nova não busca de novo");
        assert_eq!(discover_within(&roots, Duration::ZERO).repos, vec![a.clone()], "lista velha responde na hora");
        wait_for_refresh(&roots);
        assert_eq!(discover_within(&roots, fresh).repos, vec![a, b], "a busca por trás acha o repositório novo");
    }

    #[test]
    fn a_change_or_the_worktrees_screen_searches_again_behind() {
        // `discovery_changed` envelhece as listas de todos os testes do processo.
        if t4_isolated("a_change_or_the_worktrees_screen_searches_again_behind") { return; }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        let a = new_repo(&root.join("a"));
        let roots = [text(&root)];
        let fresh = Duration::from_secs(600);
        assert_eq!(discover_within(&roots, fresh).repos, vec![a.clone()]);
        let b = new_repo(&root.join("b"));
        discovery_changed();
        assert_eq!(discover_within(&roots, fresh).repos, vec![a.clone()]);
        wait_for_refresh(&roots);
        assert_eq!(discover_within(&roots, fresh).repos, vec![a.clone(), b.clone()], "clone feito pelo Hangar entra na lista");
        let c = new_repo(&root.join("c"));
        refresh_discovery(&roots, Duration::ZERO);
        wait_for_refresh(&roots);
        assert_eq!(discover_within(&roots, fresh).repos, vec![a, b, c], "a tela de worktrees renova a lista");
    }

    #[test]
    fn an_incomplete_search_behind_keeps_the_repositories_it_did_not_reach() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        let a = new_repo(&root.join("a"));
        // Raiz que não existe deixa toda busca desta lista incompleta.
        let roots = [text(&root), text(&root.join("ausente"))];
        assert_eq!(discover_within(&roots, Duration::from_secs(600)).repos, vec![a.clone()]);
        std::fs::remove_dir_all(root.join("a")).unwrap();
        let b = new_repo(&root.join("b"));
        refresh_discovery(&roots, Duration::ZERO);
        wait_for_refresh(&roots);
        let scan = discover_within(&roots, Duration::from_secs(600));
        assert!(scan.partial);
        assert_eq!(scan.repos, vec![a, b], "lista incompleta não apaga o que a anterior tinha");
    }

    #[test]
    fn an_incomplete_search_is_repeated_soon_only_while_it_advances() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("projects");
        new_repo(&root.join("a"));
        // Raiz que não existe deixa toda busca desta lista incompleta.
        let roots = [text(&root), text(&root.join("ausente"))];
        let (key, _) = discovery_key(&roots);
        let valid = || fresh_for(&DISCOVERY.lock().unwrap()[&key], DISCOVERY_FRESH);
        let again = || {
            refresh_discovery(&roots, Duration::ZERO);
            wait_for_refresh(&roots);
        };
        assert!(discover_repositories(&roots).partial);
        assert_eq!(valid(), DISCOVERY_UNFINISHED_FRESH, "a primeira pode ter parado no meio");
        again();
        assert_eq!(valid(), DISCOVERY_FRESH, "não achou nada novo");
        new_repo(&root.join("b"));
        again();
        assert_eq!(valid(), DISCOVERY_UNFINISHED_FRESH, "achou mais um");
        again();
        assert_eq!(valid(), DISCOVERY_FRESH);
        for folder in 0..20 {
            std::fs::create_dir(root.join(format!("dados-{folder}"))).unwrap();
        }
        again();
        assert_eq!(valid(), DISCOVERY_UNFINISHED_FRESH, "foi mais longe, mesmo sem repositório novo");
    }

    fn t4_isolated(name: &str) -> bool {
        if std::env::var("HANGAR_T4_ISOLATED").as_deref() == Ok(name) { return false; }
        let home = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("worktrees::tests::{name}")])
            .env("HANGAR_T4_ISOLATED", name).env("HOME", home.path()).env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", home.path().join("config")).env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" }).env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE").output().unwrap();
        assert!(output.status.success(), "{name}: {}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        true
    }

    fn fixture_git(cwd: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git").arg("-C").arg(cwd)
            .args(["-c", "core.hooksPath=", "-c", "commit.gpgSign=false", "-c", "user.name=Teste", "-c", "user.email=teste@example.invalid"])
            .args(args).env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_TERMINAL_PROMPT", "0").output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn origin_url_reads_only_origin() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        fixture_git(&repo, &["init", "-b", "main"]);
        assert_eq!(origin_url(&text(&repo)), None, "sem origin");
        fixture_git(&repo, &["remote", "add", "team", "git@github.com:outro/repo.git"]);
        assert_eq!(origin_url(&text(&repo)), None, "outro remote não é o origin");
        fixture_git(&repo, &["remote", "add", "origin", "git@github.com:jeffer1312/hangar.git"]);
        assert_eq!(origin_url(&text(&repo)).as_deref(), Some("git@github.com:jeffer1312/hangar.git"));
        assert_eq!(origin_url(&text(&dir.path().join("sumiu"))), None, "pasta que não existe");
    }

    fn published_fixture(root: &Path, source: &str, remote: &str) -> (PathBuf, PathBuf) {
        let repo = root.join("repo");
        let feature = root.join("feature");
        std::fs::create_dir(&repo).unwrap();
        fixture_git(&repo, &["init", "-b", "main"]);
        fixture_git(&repo, &["commit", "--allow-empty", "-m", "Inicial"]);
        let origin = root.join("origin.git");
        fixture_git(root, &["init", "--bare", "-b", "main", origin.to_str().unwrap()]);
        fixture_git(&repo, &["remote", "add", remote, origin.to_str().unwrap()]);
        fixture_git(&repo, &["push", "-u", remote, "main"]);
        fixture_git(&repo, &["branch", "server"]);
        fixture_git(&repo, &["push", remote, "server"]);
        let base = if source == "remote-main" { "main" } else { "server" };
        let start = if source == "local-server" { "server".to_owned() } else { format!("{remote}/{base}") };
        fixture_git(&repo, &["worktree", "add", "--no-track", "-b", "feature", feature.to_str().unwrap(), &start]);
        std::fs::write(feature.join("feature.txt"), "Implementação\n").unwrap();
        fixture_git(&feature, &["add", "feature.txt"]);
        fixture_git(&feature, &["commit", "-m", "Implementação"]);
        let integration = root.join("integration");
        fixture_git(&repo, &["worktree", "add", "--detach", integration.to_str().unwrap(), &format!("{remote}/{base}")]);
        fixture_git(&integration, &["merge", "--no-ff", "-m", "Integração", "feature"]);
        fixture_git(&integration, &["push", remote, &format!("HEAD:{base}")]);
        (repo, feature)
    }

    /// Checkout principal numa branch de trabalho e uma worktree sem branch cujo commit já está na
    /// develop do remoto, seguido por outro: devolve o repositório e essa worktree.
    fn detached_fixture(root: &Path) -> (PathBuf, PathBuf) {
        let repo = root.join("repo");
        std::fs::create_dir(&repo).unwrap();
        fixture_git(&repo, &["init", "-b", "main"]);
        fixture_git(&repo, &["commit", "--allow-empty", "-m", "Inicial"]);
        let origin = root.join("origin.git");
        fixture_git(root, &["init", "--bare", "-b", "develop", origin.to_str().unwrap()]);
        fixture_git(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        fixture_git(&repo, &["push", "origin", "main:develop"]);
        fixture_git(&repo, &["fetch", "origin"]);
        fixture_git(&repo, &["remote", "set-head", "origin", "develop"]);
        fixture_git(&repo, &["checkout", "-b", "trabalho"]);
        let merged = root.join("mesclada");
        detached_commit(&repo, &merged, "mesclada.txt", true);
        detached_commit(&repo, &root.join("depois"), "depois.txt", true);
        (repo, merged)
    }

    fn detached_commit(repo: &Path, path: &Path, file: &str, push: bool) {
        fixture_git(repo, &["worktree", "add", "--detach", path.to_str().unwrap(), "origin/develop"]);
        std::fs::write(path.join(file), "conteúdo\n").unwrap();
        fixture_git(path, &["add", file]);
        fixture_git(path, &["commit", "-m", file]);
        if push { fixture_git(path, &["push", "origin", "HEAD:develop"]); }
    }

    #[test]
    fn detached_worktree_compares_against_the_remote_default_branch() {
        let dir = tempfile::tempdir().unwrap();
        let root = real(dir.path());
        let (repo, merged) = detached_fixture(&root);
        let pending = root.join("pendente");
        detached_commit(&repo, &pending, "pendente.txt", false);
        let done = status_of(merged.to_str().unwrap(), &[], false, &[]);
        assert_eq!(done["branch"], Value::Null);
        assert_eq!(done["base"], "origin/develop");
        assert_eq!(done["degraded"], false);
        assert_eq!(done["merged"], true, "o commit sem branch já está na develop do remoto");
        let open = status_of(pending.to_str().unwrap(), &[], false, &[]);
        assert_eq!(open["base"], "origin/develop");
        assert_eq!(open["ahead"], 1);
        assert_eq!(open["merged"], false, "commit sem branch fora da develop não está mesclado");
    }

    #[test]
    fn detached_worktree_without_remote_default_branch_has_no_base() {
        let dir = tempfile::tempdir().unwrap();
        let root = real(dir.path());
        let (repo, merged) = detached_fixture(&root);
        fixture_git(&repo, &["remote", "set-head", "origin", "--delete"]);
        let st = status_of(merged.to_str().unwrap(), &[], false, &[]);
        assert_eq!(st["base"], Value::Null);
        assert_eq!(st["merged"], false);
        let origin = root.join("origin.git");
        fixture_git(&repo, &["remote", "add", "upstream", origin.to_str().unwrap()]);
        fixture_git(&repo, &["fetch", "upstream"]);
        fixture_git(&repo, &["remote", "set-head", "upstream", "develop"]);
        let st = status_of(merged.to_str().unwrap(), &[], false, &[]);
        assert_eq!(st["base"], Value::Null, "com origin sem HEAD, a HEAD de outro remoto não vira base");
    }

    fn creation_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = real(dir.path());
        let repo = root.join("repo");
        std::fs::create_dir(&repo).unwrap();
        fixture_git(&repo, &["init", "-b", "main"]);
        fixture_git(&repo, &["config", "core.hooksPath", ""]);
        std::fs::write(repo.join("tracked.txt"), "linha original\n").unwrap();
        fixture_git(&repo, &["add", "tracked.txt"]);
        fixture_git(&repo, &["commit", "-m", "Inicial"]);
        fixture_git(&repo, &["branch", "feature"]);
        let location = root.join("configured");
        (dir, repo, location)
    }

    #[test]
    fn t4_core_creation_preserves_dirty_source_and_rejects_occupied_invalid_and_foreign_targets() {
        if t4_isolated("t4_core_creation_preserves_dirty_source_and_rejects_occupied_invalid_and_foreign_targets") { return; }
        let (dir, repo, location) = creation_fixture();
        let root = real(dir.path());
        std::fs::write(repo.join("untracked.txt"), "keep").unwrap();
        let same = git::create_worktree_at(&repo, "main", "same", &root, false, None, &location).unwrap();
        assert_eq!(same, json!([repo, false]));
        let made = git::create_worktree_at(&repo, "feature", "chat", &root, false, None, &location).unwrap();
        let path = location.join("repo").join("chat");
        assert_eq!(made, json!([path, true]));
        assert_eq!(fixture_git(&path, &["branch", "--show-current"]), "feature");
        assert_eq!(std::fs::read_to_string(repo.join("untracked.txt")).unwrap(), "keep");
        git::remove_worktree(&repo, path.to_str().unwrap(), false).unwrap();
        assert!(!path.exists());
        std::fs::create_dir(&path).unwrap();
        let occupied = git::create_worktree_at(&repo, "feature", "chat", &root, false, None, &location).unwrap_err();
        assert_eq!((occupied.status, occupied.detail), (409, json!("destino da worktree já existe")));
        let foreign = root.join("not-authorized");
        std::fs::create_dir(&foreign).unwrap();
        assert_eq!(git::create_worktree_at(&repo, "feature", "other", &foreign, false, None, &location).unwrap_err().status, 400);
        for branch in ["nao-existe", "--detach"] {
            assert_eq!(git::create_worktree_at(&repo, branch, "x", &root, false, None, &location).unwrap_err().status, 400);
            assert!(!location.join("repo/x").exists());
        }
        for branch in ["-x", "com espaco", "a..b", "", "nova "] {
            assert_eq!(git::create_worktree_at(&repo, branch, "invalid", &root, true, None, &location).unwrap_err().status, 400);
            assert!(!location.join("repo/invalid").exists());
        }
        assert_eq!(git::create_worktree_at(&repo, "feature", "existing", &root, true, None, &location).unwrap_err().status, 409);
        assert_eq!(git::create_worktree_at(&repo, "nova", "missing-base", &root, true, Some("ausente"), &location).unwrap_err().status, 400);
        assert_eq!(fixture_git(&repo, &["branch", "--show-current"]), "main");
    }

    #[test]
    fn t4_core_creation_serializes_same_branch_without_duplicate_registration() {
        if t4_isolated("t4_core_creation_serializes_same_branch_without_duplicate_registration") { return; }
        let (dir, repo, location) = creation_fixture();
        let root = real(dir.path());
        let barrier = std::sync::Barrier::new(2);
        let results = std::thread::scope(|scope| {
            let attempts = ["a", "b"].map(|name| {
                let (repo, root, location, barrier) = (&repo, &root, &location, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    git::create_worktree_at(repo, "feature", name, root, false, None, location)
                })
            });
            attempts.map(|thread| thread.join().unwrap())
        });
        assert_eq!(results.iter().filter(|result| result.as_ref().is_ok_and(|value| value[1] == true)).count(), 1);
        assert_eq!(results.iter().filter(|result| result.as_ref().is_err_and(|error| error.status == 409)).count(), 1);
        assert_eq!(fixture_git(&repo, &["worktree", "list", "--porcelain"]).matches("branch refs/heads/feature").count(), 1);
    }

    #[test]
    fn t4_core_creation_records_base_copies_only_small_ignored_files_and_preserves_versioned_content() {
        if t4_isolated("t4_core_creation_records_base_copies_only_small_ignored_files_and_preserves_versioned_content") { return; }
        let (dir, repo, location) = creation_fixture();
        let root = real(dir.path());
        std::fs::write(repo.join(".gitignore"), ".env\nlocal.ini\nbig.bin\ncache/\n").unwrap();
        std::fs::write(repo.join("local.ini"), "versioned").unwrap();
        fixture_git(&repo, &["add", ".gitignore"]);
        fixture_git(&repo, &["add", "-f", "local.ini"]);
        fixture_git(&repo, &["commit", "-m", "ignore"]);
        fixture_git(&repo, &["branch", "-f", "feature"]);
        fixture_git(&repo, &["rm", "--cached", "local.ini"]);
        fixture_git(&repo, &["commit", "-m", "untrack"]);
        std::fs::write(repo.join("local.ini"), "main-local").unwrap();
        std::fs::write(repo.join(".env"), "SECRET=1").unwrap();
        std::fs::write(repo.join("big.bin"), vec![b'x';1024 * 1024 + 1]).unwrap();
        std::fs::create_dir(repo.join("cache")).unwrap();
        std::fs::write(repo.join("cache/a"), "a").unwrap();
        let first = git::create_worktree_at(&repo, "feature", "a", &root, false, None, &location).unwrap();
        let first = Path::new(first[0].as_str().unwrap());
        std::fs::write(first.join(".env"), "FROM-WORKTREE").unwrap();
        let next = git::create_worktree_at(first, "nova", "b", &root, true, Some("feature"), &location).unwrap();
        let next = Path::new(next[0].as_str().unwrap());
        assert_eq!(next, location.join("repo/b"));
        assert_eq!(fixture_git(next, &["branch", "--show-current"]), "nova");
        assert_eq!(fixture_git(next, &["config", "--get", "branch.nova.hangar-base"]), "feature");
        assert_eq!(std::fs::read_to_string(next.join(".env")).unwrap(), "SECRET=1");
        assert_eq!(std::fs::read_to_string(next.join("local.ini")).unwrap(), "versioned");
        assert!(!next.join("big.bin").exists());
        assert!(!next.join("cache").exists());
        let default = git::create_worktree_at(&repo, "default-base", "default", &root, true, None, &location).unwrap();
        assert_eq!(fixture_git(Path::new(default[0].as_str().unwrap()), &["config", "--get", "branch.default-base.hangar-base"]), "main");
    }

    #[test]
    fn t4_core_creation_from_remote_base_does_not_track_it() {
        if t4_isolated("t4_core_creation_from_remote_base_does_not_track_it") { return; }
        let (dir, repo, location) = creation_fixture();
        let root = real(dir.path());
        let remote = root.join("upstream.git");
        fixture_git(&root, &["clone", "--bare", repo.to_str().unwrap(), remote.to_str().unwrap()]);
        fixture_git(&remote, &["branch", "only-remote", "main"]);
        fixture_git(&repo, &["remote", "add", "origin", remote.to_str().unwrap()]);
        fixture_git(&repo, &["fetch", "origin"]);
        let made = git::create_worktree_at(&repo, "nova", "new", &root, true, Some("only-remote"), &location).unwrap();
        let path = Path::new(made[0].as_str().unwrap());
        assert_eq!(fixture_git(path, &["config", "--get", "branch.nova.hangar-base"]), "only-remote");
        assert_eq!(git::command(path, &["config", "--get", "branch.nova.remote"]).unwrap().code, 1);
        let tracked = git::create_worktree_at(&repo, "only-remote", "remote", &root, false, None, &location).unwrap();
        assert_eq!(fixture_git(Path::new(tracked[0].as_str().unwrap()), &["branch", "--show-current"]), "only-remote");
    }

    #[test]
    fn t4_core_low_level_remove_preserves_its_contract() {
        if t4_isolated("t4_core_low_level_remove_preserves_its_contract") { return; }
        for force in [false, true] {
            let (dir, repo, location) = creation_fixture();
            let root = real(dir.path());
            let made = git::create_worktree_at(&repo, "feature", "dirty", &root, false, None, &location).unwrap();
            let path = Path::new(made[0].as_str().unwrap());
            std::fs::write(path.join("sujo.txt"), "não versionado\n").unwrap();
            let result = git::remove_worktree(&repo, path.to_str().unwrap(), force);
            assert_eq!(result.is_ok(), force);
            if let Err(error) = result { assert_eq!(error.status, 500); }
            assert_eq!(path.exists(), !force);
        }
    }

    #[cfg(unix)]
    #[test]
    fn t4_core_reflog_read_failure_cannot_prove_merge() {
        if std::env::var_os("HANGAR_T4_REFLOG_FAILURE").is_none() {
            let dir = tempfile::tempdir().unwrap();
            let bin = dir.path().join("bin");
            let home = dir.path().join("home");
            std::fs::create_dir(&bin).unwrap();
            std::fs::create_dir(&home).unwrap();
            let git = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|path| path.join("git"))
                .find(|path| path.is_file()).unwrap().canonicalize().unwrap();
            let wrapper = bin.join("git");
            crate::write_test_executable(&wrapper, format!("#!/bin/sh\nfor arg do\n  if [ \"$arg\" = reflog ]; then printf '%s\\n' 'Falha ao ler o reflog' >&2; exit 128; fi\ndone\nexec '{}' \"$@\"\n", git.to_string_lossy().replace('\'', "'\\''")));
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "worktrees::tests::t4_core_reflog_read_failure_cannot_prove_merge"])
                .env("HANGAR_T4_REFLOG_FAILURE", "1")
                .env("PATH", std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap())
                .env("HOME", &home).env("USERPROFILE", &home)
                .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(child.status.success(), "{}{}", String::from_utf8_lossy(&child.stdout), String::from_utf8_lossy(&child.stderr));
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let (_repo, feature) = published_fixture(dir.path(), "remote-main", "origin");
        assert_eq!(git::command(&feature, &["reflog", "show", "--format=%gs", "refs/heads/feature"]).unwrap().code, 128);
        let status = status_of(feature.to_str().unwrap(), &[], false, &[]);
        assert_eq!(status["base"], "origin/main");
        assert_eq!(status["merged"], false);
        assert_eq!(status["degraded"], true);
    }

    #[cfg(unix)]
    fn t4_timeout_process(name: &str, command: &str) -> bool {
        if std::env::var("HANGAR_T4_TIMEOUT_TEST").as_deref() == Ok(name) { return false; }
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let home = dir.path().join("home");
        std::fs::create_dir(&bin).unwrap();
        std::fs::create_dir(&home).unwrap();
        let marker = dir.path().join("armed");
        let fifo = dir.path().join("command-fifo");
        let path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let git = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|path| path.join("git"))
            .find(|path| path.is_file()).unwrap().canonicalize().unwrap();
        let wrapper = bin.join("git");
        crate::write_test_executable(&wrapper, format!("#!/bin/sh\nif [ -e '{}' ]; then\n  for arg do\n    if [ \"$arg\" = '{command}' ]; then IFS= read -r line < '{}'; exit 0; fi\n  done\nfi\nexec '{}' \"$@\"\n", marker.display(), fifo.display(), git.to_string_lossy().replace('\'', "'\\''")));
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("worktrees::tests::{name}")])
            .env("HANGAR_T4_TIMEOUT_TEST", name).env("HANGAR_T4_TIMEOUT_MARKER", marker)
            .env("PATH", std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap())
            .env("HOME", &home).env("USERPROFILE", &home).env("XDG_CONFIG_HOME", home.join("config"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE").output().unwrap();
        assert!(output.status.success(), "{name}: {}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        true
    }

    #[cfg(unix)]
    #[test]
    fn t4_remaining_status_timeout_504_degrades_list_without_hiding_local_work() {
        if t4_timeout_process("t4_remaining_status_timeout_504_degrades_list_without_hiding_local_work", "status") { return; }
        let (dir, repo, location) = creation_fixture();
        let root = real(dir.path());
        let made = git::create_worktree_at(&repo, "feature", "status-timeout", &root, false, None, &location).unwrap();
        let path = Path::new(made[0].as_str().unwrap());
        std::fs::write(path.join("solto.txt"), "?").unwrap();
        // Setup de git acima usa o prazo normal de 20 s; o bloqueio sintético no FIFO estoura em 500 ms.
        assert_eq!(git::TIMEOUT, std::time::Duration::from_secs(20));
        git::set_command_timeout(std::time::Duration::from_millis(500));
        std::fs::write(std::env::var_os("HANGAR_T4_TIMEOUT_MARKER").unwrap(), "armed").unwrap();
        let failure = git::command(path, &["status", "--porcelain"]).err().expect("o comando bloqueado deveria vencer o prazo");
        assert_eq!(failure.status, 504);
        assert_eq!(failure.detail, "git timeout");
        let rows = list_all(&[text(&repo)], &[], Some(&[text(&root)]), None, false, &[]);
        let status = &rows[0]["worktrees"][0];
        assert_eq!(status["dirty"], 0);
        assert_eq!(status["degraded"], true);
        assert_eq!(status["merged"], false);
        assert_eq!(std::fs::read_to_string(path.join("solto.txt")).unwrap(), "?");
    }

    #[cfg(unix)]
    #[test]
    fn t4_remaining_ancestry_timeout_504_revokes_merge_and_prevents_removal() {
        if t4_timeout_process("t4_remaining_ancestry_timeout_504_revokes_merge_and_prevents_removal", "rev-list") { return; }
        let dir = tempfile::tempdir().unwrap();
        let (repo, feature) = published_fixture(dir.path(), "remote-main", "origin");
        let path = feature.to_str().unwrap();
        let healthy = status_of(path, &[], false, &[]);
        assert_eq!(healthy["merged"], true);
        assert_eq!(healthy["degraded"], false);
        assert_eq!(git::TIMEOUT, std::time::Duration::from_secs(20));
        git::set_command_timeout(std::time::Duration::from_millis(500));
        std::fs::write(std::env::var_os("HANGAR_T4_TIMEOUT_MARKER").unwrap(), "armed").unwrap();
        let failure = git::command(&feature, &["rev-list", "--left-right", "--count", "origin/main...refs/heads/feature"]).err().expect("a prova bloqueada deveria vencer o prazo");
        assert_eq!(failure.status, 504);
        assert_eq!(failure.detail, "git timeout");
        let status = status_of(path, &[], false, &[]);
        assert_eq!(status["merged"], false);
        assert_eq!(status["degraded"], true);
        let removed = crate::worktree_cleanup::remove(repo.to_str().unwrap(), path, &[], &[], dir.path(),
            crate::worktree_cleanup::RemoveOptions { merged_only:true, ..Default::default() });
        assert_eq!(removed.unwrap_err().status, 409);
        assert!(feature.join("feature.txt").exists());
    }

    #[test]
    fn t4_remaining_deleted_work_branch_upstream_cannot_prove_merge() {
        if t4_isolated("t4_remaining_deleted_work_branch_upstream_cannot_prove_merge") { return; }
        let dir = tempfile::tempdir().unwrap();
        let root = real(dir.path());
        let remote = root.join("remote");
        std::fs::create_dir(&remote).unwrap();
        fixture_git(&remote, &["init", "-b", "main"]);
        fixture_git(&remote, &["commit", "--allow-empty", "-m", "Inicial"]);
        fixture_git(&remote, &["branch", "x"]);
        let repo = root.join("clone");
        fixture_git(&root, &["clone", remote.to_str().unwrap(), repo.to_str().unwrap()]);
        fixture_git(&repo, &["switch", "x"]);
        std::fs::write(repo.join("a.txt"), "Não integrada\n").unwrap();
        fixture_git(&repo, &["add", "a.txt"]);
        fixture_git(&repo, &["commit", "-m", "Não integrada"]);
        fixture_git(&repo, &["switch", "main"]);
        let x = root.join("repo-x");
        fixture_git(&repo, &["worktree", "add", x.to_str().unwrap(), "x"]);
        assert_eq!(status_of(x.to_str().unwrap(), &[], false, &[])["merged"], false);
        fixture_git(&remote, &["branch", "-D", "x"]);
        fixture_git(&repo, &["fetch", "--prune"]);
        assert_ne!(git::command(&repo, &["show-ref", "--verify", "refs/remotes/origin/x"]).unwrap().code, 0);
        assert_eq!(fixture_git(&repo, &["for-each-ref", "--format=%(upstream)", "refs/heads/x"]), "refs/remotes/origin/x");
        let status = status_of(x.to_str().unwrap(), &[], false, &[]);
        assert_eq!(status["merged"], false);
        assert_eq!(status["ahead"], 1);
        assert_eq!(std::fs::read_to_string(x.join("a.txt")).unwrap(), "Não integrada\n");
    }

    #[test]
    fn t4_status_list_detail_sessions_and_closed_conversations_share_identity() {
        if t4_isolated("t4_status_list_detail_sessions_and_closed_conversations_share_identity") { return; }
        let (dir, repo, location) = creation_fixture();
        let root = real(dir.path());
        std::fs::write(repo.join(".gitignore"), ".env\nnotas.txt\nnode_modules/\n").unwrap();
        fixture_git(&repo, &["add", ".gitignore"]);
        fixture_git(&repo, &["commit", "-m", "ignore"]);
        fixture_git(&repo, &["branch", "-f", "feature"]);
        std::fs::write(repo.join(".env"), "S=1").unwrap();
        let made = git::create_worktree_at(&repo, "feature", "status", &root, false, None, &location).unwrap();
        let path = made[0].as_str().unwrap();
        fixture_git(Path::new(path), &["config", "branch.feature.hangar-base", "main"]);
        assert_eq!(status_of(path, &[], false, &[])["merged"], false);
        std::fs::write(Path::new(path).join("a.txt"), "a").unwrap();
        fixture_git(Path::new(path), &["add", "a.txt"]);
        fixture_git(Path::new(path), &["commit", "-m", "a.txt"]);
        std::fs::write(Path::new(path).join("solto.txt"), "?").unwrap();
        std::fs::write(Path::new(path).join("notas.txt"), "minha").unwrap();
        let projects = root.join("projects");
        let project = projects.join(sanitize_cwd(path));
        std::fs::create_dir_all(&project).unwrap();
        let closed = project.join("d0000001-0000-4000-8000-000000000000.jsonl");
        let live = project.join("d0000003-0000-4000-8000-000000000000.jsonl");
        std::fs::write(&closed, "{}\n").unwrap();
        std::fs::write(&live, "{}\n").unwrap();
        std::fs::write(project.join("d0000003-0000-4000-8000-000000000000.from-account.jsonl"), "{}\n").unwrap();
        let sessions = [Session { name:"s1".into(), cwd:Some(text(&repo)), worktree_path:Some(path.into()), jsonl:Some(text(&live)), ..Default::default() }];
        let bases = [text(&projects)];
        let status = status_of(path, &sessions, false, &bases);
        for (key, expected) in [("branch",json!("feature")),("base",json!("main")),("ahead",json!(1)),
            ("merged",json!(false)),("dirty",json!(1)),("ignored",json!(["notas.txt"])),
            ("sessions",json!(["s1"])),("closed",json!(1)),("exists",json!(true)),("repo",json!(repo))] {
            assert_eq!(status[key], expected, "{key}: {status}");
        }
        fixture_git(&repo, &["switch", "-c", "dev"]);
        let status = status_of(path, &sessions, false, &bases);
        assert_eq!(status["base"], "main");
        assert_eq!(status["main_branch"], "dev");
        let roots = [text(&root)];
        let rows = list_all(&[text(&repo),path.into()], &sessions, Some(&roots), None, false, &bases);
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["worktrees"].as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["worktrees"][0]["closed"], 1);
        assert_eq!(list_all(&[], &sessions, Some(&roots), Some(path), false, &bases)[0]["repo"], json!(repo));
        let foreign = root.join("other-root");
        std::fs::create_dir(&foreign).unwrap();
        assert_eq!(list_all(&[path.into()], &[], Some(&[text(&foreign)]), None, false, &[]), json!([]));
        assert_eq!(status_allowed(path, &[text(&foreign)], &[], false, &[]).unwrap_err().status, 403);
        assert_eq!(status_allowed(foreign.to_str().unwrap(), &roots, &[], false, &[]).unwrap_err().status, 404);
    }

    #[test]
    fn t4_status_relative_pointers_keep_main_and_registration_identity() {
        if t4_isolated("t4_status_relative_pointers_keep_main_and_registration_identity") { return; }
        let (dir, repo, _location) = creation_fixture();
        let wt = real(dir.path()).join("repo-x");
        fixture_git(&repo, &["worktree", "add", wt.to_str().unwrap(), "feature"]);
        std::fs::create_dir(wt.join("sub")).unwrap();
        assert_eq!(repo_root_of(wt.join("sub").to_str().unwrap()).as_deref(), wt.to_str());
        std::fs::write(wt.join(".git"), "gitdir: ../repo/.git/worktrees/repo-x\n").unwrap();
        std::fs::write(repo.join(".git/worktrees/repo-x/gitdir"), "../../../../repo-x/.git\n").unwrap();
        assert_eq!(main_repo_of(wt.to_str().unwrap()), text(&repo));
        assert_eq!(main_repo_of(repo.to_str().unwrap()), text(&repo));
        assert_eq!(worktree_paths(repo.to_str().unwrap()), [text(&wt)]);
    }

    #[test]
    fn repo_name_is_the_main_checkout_or_the_bare_repository() {
        let dir = tempfile::tempdir().unwrap();
        for (common, name) in [("hangar/.git", "hangar"), ("projetos/hangar.git", "hangar"), ("hangar/.bare", "hangar"), ("projetos/espelho", "espelho")] {
            let wt = dir.path().join("wt");
            std::fs::create_dir_all(&wt).unwrap();
            let pointer = dir.path().join(common).join("worktrees/wt");
            std::fs::write(wt.join(".git"), format!("gitdir: {}\n", pointer.display())).unwrap();
            assert_eq!(repo_name_of(wt.to_str().unwrap()).as_deref(), Some(name), "{common}");
        }
        assert_eq!(repo_name_of(dir.path().join("solto").to_str().unwrap()).as_deref(), Some("solto"));
    }

    #[test]
    fn t4_status_missing_nested_registration_and_equal_tips_are_protected() {
        if t4_isolated("t4_status_missing_nested_registration_and_equal_tips_are_protected") { return; }
        let (dir, repo, _location) = creation_fixture();
        let wt = repo.join(".claude").join("worktrees").join("nested");
        fixture_git(&repo, &["worktree", "add", wt.to_str().unwrap(), "feature"]);
        let path = wt.to_str().unwrap();
        let fresh = status_of(path, &[], false, &[]);
        assert_eq!(fresh["merged"], false);
        assert_eq!((fresh["ahead"].as_u64(), fresh["behind"].as_u64()), (Some(0), Some(0)));
        fixture_git(&wt, &["commit", "--allow-empty", "-m", "feature"]);
        assert_eq!(status_of(path, &[], false, &[])["merged"], false);
        fixture_git(&repo, &["merge", "--no-ff", "-m", "Integração", "feature"]);
        assert_eq!(status_of(path, &[], false, &[])["merged"], true);
        std::fs::remove_dir_all(&wt).unwrap();
        let missing = status_of(path, &[], false, &[]);
        assert_eq!(missing["exists"], false);
        assert_eq!(missing["repo"], json!(repo));
        assert_eq!(missing["branch"], "feature");
        let roots = [text(&real(dir.path()))];
        let listed = list_all(&[text(&repo)], &[], Some(&roots), None, false, &[]);
        assert_eq!(listed[0]["worktrees"][0]["repo"], json!(repo));
        assert_eq!(listed[0]["worktrees"][0]["branch"], "feature");
    }

    #[cfg(unix)]
    #[test]
    fn t4_status_aliases_deduplicate_repositories_and_match_live_sessions() {
        if t4_isolated("t4_status_aliases_deduplicate_repositories_and_match_live_sessions") { return; }
        let (dir, repo, location) = creation_fixture();
        let root = real(dir.path());
        let made = git::create_worktree_at(&repo, "feature", "alias", &root, false, None, &location).unwrap();
        let path = made[0].as_str().unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        let alias = link.join(Path::new(path).strip_prefix(&root).unwrap());
        let session = Session { name:"s1".into(), cwd:Some(text(&alias)), ..Default::default() };
        assert_eq!(status_of(path, &[session], false, &[])["sessions"], json!(["s1"]));
        let rows = list_all(&[text(&repo),text(&link.join("repo")),path.into()], &[], Some(&[text(&root)]), None, false, &[]);
        assert_eq!(rows.as_array().unwrap().len(), 1);
    }

    #[test]
    fn t4_seventeen_creation_bases_use_published_history() {
        if t4_isolated("t4_seventeen_creation_bases_use_published_history") { return; }
        // Esperados literais de test_worktree_merge_base.py, sem eleger a base pelo candidato.
        let cases = [
            ("remote-main", None, "", "origin", "origin/main", true, false),
            ("remote-server", None, "", "origin", "origin/server", true, false),
            ("local-server", None, "", "origin", "origin/server", true, false),
            ("remote-server", Some("server"), "", "origin", "origin/server", true, false),
            ("remote-server", Some("origin/server"), "", "origin", "origin/server", true, false),
            ("remote-server", Some("main"), "", "origin", "origin/main", false, false),
            ("remote-server", None, "expire", "origin", "origin/main", false, false),
            ("remote-server", None, "switch", "origin", "origin/server", true, false),
            ("remote-server", None, "new-commit", "origin", "origin/server", false, false),
            ("remote-server", None, "missing", "origin", "origin/server", false, true),
            ("remote-server", Some("origin/missing"), "", "origin", "origin/missing", false, true),
            ("local-server", Some("server"), "", "team", "team/server", true, false),
            ("remote-server", None, "tag", "origin", "refs/remotes/origin/server", true, false),
            ("remote-server", Some("main"), "tag-main", "origin", "refs/remotes/origin/main", false, false),
            ("local-server", None, "ambiguous", "origin", "server", false, true),
            ("local-server", None, "upstream", "origin", "origin/server", true, false),
            ("remote-server", None, "track", "origin", "origin/server", true, false),
        ];
        assert_eq!(cases.len(), 17);
        for (index, (source, configured, action, remote, base, merged, degraded)) in cases.into_iter().enumerate() {
            let dir = tempfile::tempdir().unwrap();
            let (repo, feature) = published_fixture(dir.path(), source, remote);
            if let Some(base) = configured { fixture_git(&repo, &["config", "branch.feature.hangar-base", base]); }
            match action {
                "expire" => { fixture_git(&repo, &["reflog", "expire", "--expire=all", "refs/heads/feature"]); }
                "switch" => { fixture_git(&repo, &["switch", "-c", "unrelated", &format!("{remote}/server")]); }
                "new-commit" => {
                    std::fs::write(feature.join("pending.txt"), "Não integrada\n").unwrap();
                    fixture_git(&feature, &["add", "pending.txt"]);
                    fixture_git(&feature, &["commit", "-m", "Ainda em andamento"]);
                }
                "track" => { fixture_git(&repo, &["branch", "--set-upstream-to=origin/server", "feature"]); }
                "missing" => { fixture_git(&repo, &["update-ref", "-d", &format!("refs/remotes/{remote}/server")]); }
                "tag" => { fixture_git(&repo, &["tag", "origin/server", "main"]); }
                "tag-main" => { fixture_git(&repo, &["tag", "origin/main", "refs/remotes/origin/server"]); }
                "ambiguous" | "upstream" => {
                    fixture_git(&repo, &["remote", "add", "team", dir.path().join("origin.git").to_str().unwrap()]);
                    fixture_git(&repo, &["fetch", "team"]);
                    if action == "upstream" { fixture_git(&repo, &["branch", "--set-upstream-to=origin/server", "server"]); }
                }
                _ => {}
            }
            let status = status_of(feature.to_str().unwrap(), &[], false, &[]);
            assert_eq!(status["base"], base, "case {}: {status}", index + 1);
            assert_eq!(status["merged"], merged, "case {}: {status}", index + 1);
            assert_eq!(status["degraded"], degraded, "case {}: {status}", index + 1);
            if merged { assert_eq!((status["ahead"].as_u64(), status["behind"].as_u64()), (Some(0), Some(1))); }
            if action == "new-commit" { assert_eq!(status["ahead"], 1); }
        }
    }

    #[test]
    fn t4_tag_named_like_branch_does_not_hide_pending_commits() {
        if t4_isolated("t4_tag_named_like_branch_does_not_hide_pending_commits") { return; }
        let dir = tempfile::tempdir().unwrap();
        let (repo, feature) = published_fixture(dir.path(), "remote-server", "origin");
        fixture_git(&repo, &["tag", "feature", "feature"]);
        std::fs::write(feature.join("pending.txt"), "Não integrada\n").unwrap();
        fixture_git(&feature, &["add", "pending.txt"]);
        fixture_git(&feature, &["commit", "-m", "Ainda em andamento"]);
        let status = status_of(feature.to_str().unwrap(), &[], false, &[]);
        assert_eq!(status["merged"], false);
        assert_eq!(status["ahead"], 1);
        assert_eq!(status["last_commit"]["subject"], "Ainda em andamento");
    }

    #[test]
    fn sanitize_matches_the_registry() {
        assert_eq!(sanitize_cwd("/home/x/ação/"), "-home-x-a--o");
        assert_eq!(sanitize_cwd("/"), "-");
        assert_eq!(sanitize_cwd("C:\\x\\"), "C--x");
    }

    #[test]
    fn registration_path_is_stable_after_the_folder_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("worktree");
        std::fs::create_dir(&path).unwrap();
        let before = super::registration_path(&path);
        std::fs::remove_dir(&path).unwrap();
        let after = super::registration_path(&path);
        assert_eq!(before.as_os_str(), after.as_os_str());
    }

    #[test]
    fn normpath_is_lexical() {
        assert_eq!(
            normpath(Path::new("/a/b/../c/./d")),
            PathBuf::from("/a/c/d")
        );
        assert_eq!(normpath(Path::new("../../x")), PathBuf::from("../../x"));
        assert_eq!(normpath(Path::new("/../x")), PathBuf::from("/x"));
    }

    #[test]
    fn size_waits_for_the_background_and_recreation_misses_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wt");
        std::fs::create_dir_all(path.join("big")).unwrap();
        std::fs::write(path.join("big/a"), vec![1u8; 64 * 1024]).unwrap();
        std::fs::write(path.join("b"), b"x").unwrap();
        let p = text(&path);
        assert!(disk_usage(&p, Some(1), true).is_none());
        // Espera a medição em segundo plano pela condição: medida pronta no cache.
        let size = loop {
            if let Some(size) = disk_usage(&p, Some(1), false) { break size; }
            std::thread::yield_now();
        };
        assert!(!size.error && !size.partial);
        assert!(size.bytes.unwrap() >= 64 * 1024);
        assert_eq!(size.biggest.unwrap()["name"], "big");
        assert!(disk_usage(&p, Some(2), false).is_none());
    }
}
