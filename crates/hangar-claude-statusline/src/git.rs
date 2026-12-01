//! A branch do diretório e o `*` de sujo, sem processo no render. A branch sai de `.git` →
//! `gitdir:`/`commondir` → `HEAD`. O sujo vem de um cache em `$TMPDIR` por gitdir, válido por 5 s:
//! editar arquivo não muda `index` nem `HEAD`, então não há marca de disco que diga quando reler.
//! Vencido, o render mostra o último valor e dispara `git status` numa cópia destacada; só ela grava.
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;

use crate::context::Context;
use crate::files;

const DIRTY_TTL_MS: i64 = 5_000;
const STATUS_TIMEOUT: Duration = Duration::from_secs(10);

struct Repo {
    git_dir: PathBuf,
    common: PathBuf,
}

/// ` [branch]` verde, ` [branch*]` amarelo, ou vazio fora de repositório.
pub(crate) fn segment(ctx: &Context, dir: &Path) -> String {
    let Some(repo) = Repo::open(dir) else { return String::new() };
    let Some(branch) = repo.branch() else { return String::new() };
    if dirty(ctx, &repo, dir) {
        format!(" \x1b[33m[{branch}*]\x1b[0m")
    } else {
        format!(" \x1b[32m[{branch}]\x1b[0m")
    }
}

/// A cópia destacada: roda o `git status` e grava o resultado. Falha deixa o cache como está.
pub(crate) fn refresh(ctx: &Context, dir: &Path) {
    let Some(repo) = Repo::open(dir) else { return };
    let mut command = std::process::Command::new("git");
    command.arg("-C").arg(dir).args(["--no-optional-locks", "status", "--porcelain"]);
    let Some(porcelain) = crate::spawn::output(command, STATUS_TIMEOUT) else { return };
    let _ = store(&cache_path(ctx, &repo.git_dir), ctx.current_ms(), !porcelain.trim().is_empty());
}

impl Repo {
    /// Só o `.git` do próprio diretório, como o script antigo; arquivo `.git` é worktree.
    fn open(dir: &Path) -> Option<Self> {
        let dot = dir.join(".git");
        let git_dir = if std::fs::metadata(&dot).ok()?.is_file() {
            let text = std::fs::read_to_string(&dot).ok()?;
            dir.join(text.lines().next()?.strip_prefix("gitdir:")?.trim())
        } else {
            dot
        };
        let common = match std::fs::read_to_string(git_dir.join("commondir")) {
            Ok(text) => git_dir.join(text.trim()),
            Err(_) => git_dir.clone(),
        };
        Some(Self { git_dir, common })
    }

    /// O `rev-parse --abbrev-ref HEAD`: HEAD solto é `HEAD`; branch sem commit não tem nome.
    fn branch(&self) -> Option<String> {
        let head = std::fs::read_to_string(self.git_dir.join("HEAD")).ok()?;
        let head = head.trim();
        match head.strip_prefix("ref:") {
            Some(target) => {
                let target = target.trim();
                self.has_ref(target).then(|| target.strip_prefix("refs/heads/").unwrap_or(target).to_owned())
            }
            None if head.len() >= 40 && head.bytes().all(|b| b.is_ascii_hexdigit()) => Some("HEAD".to_owned()),
            None => None,
        }
    }

    fn has_ref(&self, name: &str) -> bool {
        if self.common.join(name).is_file() || self.git_dir.join(name).is_file() {
            return true;
        }
        std::fs::read_to_string(self.common.join("packed-refs"))
            .is_ok_and(|packed| packed.lines().any(|line| line.split_once(' ').is_some_and(|(_, reference)| reference == name)))
    }
}

fn dirty(ctx: &Context, repo: &Repo, dir: &Path) -> bool {
    let path = cache_path(ctx, &repo.git_dir);
    let cached = files::read_json(&path);
    let last = cached.as_ref().and_then(|cache| cache.get("dirty")?.as_bool());
    let stamp = cached.as_ref().and_then(|cache| cache.get("ts_ms")?.as_i64());
    let fresh = stamp.is_some_and(|stamp| (ctx.now_ms - stamp).abs() <= DIRTY_TTL_MS);
    if !fresh
        && ctx.var("CP_STATUSLINE_NO_REFRESH").is_none()
        && files::recent_pending(&path, ctx.now_ms, DIRTY_TTL_MS).is_none()
    {
        // Marca antes de disparar: os renders seguintes dentro do prazo não sobem outra cópia.
        files::mark_pending(&path, ctx.now_ms, None);
        let dir = dir.to_string_lossy();
        let _ = (ctx.spawn)(&["--refresh-git", dir.as_ref()]);
    }
    last.unwrap_or(false)
}

fn store(path: &Path, now_ms: i64, dirty: bool) -> std::io::Result<()> {
    files::write_atomic(path, json!({"ts_ms": now_ms, "dirty": dirty}).to_string().as_bytes())
}

pub(crate) fn cache_path(ctx: &Context, git_dir: &Path) -> PathBuf {
    ctx.tmp.join(format!("hangar-git-dirty-{:016x}.json", fnv1a(git_dir.as_os_str().as_encoded_bytes())))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}
