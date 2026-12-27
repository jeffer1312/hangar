//! O transcript do Claude que está fora da pasta do cwd: achado nas outras pastas de `projects`, com cache curto do
//! que não foi encontrado.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// O `.jsonl` do sid na pasta do cwd ou, se lá não existe, em outra pasta de `projects`: o `--resume`
/// aberto noutro cwd (pasta da sessão apagada) segue gravando no arquivo onde achou a conversa. Fora da
/// pasta do cwd, com o sid em mais de uma pasta, vale a cópia gravada por último (a outra parou de receber
/// a conversa); no empate, o caminho decide, para toda chamada escolher o mesmo arquivo.
pub fn transcript_in(base: &Path, cwd: &str, sid: &str) -> PathBuf {
    let expected = base.join(hangar_workspace::worktrees::sanitize_cwd(cwd)).join(format!("{sid}.jsonl"));
    if expected.exists() { return expected; }
    find(base, &format!("{sid}.jsonl")).ok().flatten().unwrap_or(expected)
}

/// Prazo curto de cache negativo para `find`: evita varrer todos os diretórios de
/// `~/.claude/projects/` em chamadas repetidas durante criação, pré-aquecimento ou abertura de
/// sessão cujo `.jsonl` ainda não nasceu. Trocas de conta invalidam explicitamente a chave.
const MOVED_MISS_TTL: Duration = Duration::from_secs(5);
const MOVED_MISS_CAP: usize = 512;

#[derive(Clone, Copy)]
struct MissedScan {
    at: Duration,
    base_mtime: Option<SystemTime>,
}

struct MovedMissCache {
    entries: Mutex<HashMap<(PathBuf, String), MissedScan>>,
    cap: usize,
}

impl MovedMissCache {
    fn new(cap: usize) -> Self {
        Self { entries: Mutex::new(HashMap::new()), cap }
    }

    fn invalidate(&self, base: &Path, file: &str) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(base.to_path_buf(), file.to_owned()));
    }

    fn get_or_scan(
        &self,
        base: &Path,
        file: &str,
        now: Duration,
        ttl: Duration,
        base_mtime: Option<SystemTime>,
        scan: impl FnOnce() -> std::io::Result<Option<PathBuf>>,
    ) -> std::io::Result<Option<PathBuf>> {
        let key = (base.to_path_buf(), file.to_owned());
        {
            let map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(miss) = map.get(&key)
                && now.saturating_sub(miss.at) < ttl
                && miss.base_mtime == base_mtime
            {
                return Ok(None);
            }
        }
        let result = scan();
        match &result {
            Ok(None) => {
                let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
                if map.len() >= self.cap && !map.contains_key(&key) {
                    map.retain(|_, v| now.saturating_sub(v.at) < ttl);
                    if map.len() >= self.cap
                        && let Some(oldest) = map.iter().min_by_key(|(_, v)| v.at).map(|(k, _)| k.clone())
                    {
                        map.remove(&oldest);
                    }
                }
                map.insert(key, MissedScan { at: now, base_mtime });
            }
            // Achou arquivo ou houve erro de varredura parcial: nunca guarda como miss negativo.
            Ok(Some(_)) | Err(_) => {
                self.entries.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
            }
        }
        result
    }
}

static MOVED_MISS_EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
static MOVED_MISS_CACHE: LazyLock<MovedMissCache> = LazyLock::new(|| MovedMissCache::new(MOVED_MISS_CAP));

/// O transcript `file` numa das pastas de `base`, com cache curto do que não foi achado.
pub fn find(base: &Path, file: &str) -> std::io::Result<Option<PathBuf>> {
    let base_mtime = std::fs::metadata(base).ok().and_then(|m| m.modified().ok());
    MOVED_MISS_CACHE.get_or_scan(base, file, MOVED_MISS_EPOCH.elapsed(), MOVED_MISS_TTL, base_mtime, || {
        scan(base, file)
    })
}

/// Esquece o "não achado" de `file` em `base`: o arquivo acabou de mudar de lugar.
pub fn forget_miss(base: &Path, file: &str) { MOVED_MISS_CACHE.invalidate(base, file); }

/// A varredura, sem o cache.
pub fn scan(base: &Path, file: &str) -> std::io::Result<Option<PathBuf>> {
    let mut newest = None;
    let mut incomplete = None;
    for entry in std::fs::read_dir(base)? {
        let candidate = (|| -> std::io::Result<_> {
            let path = entry?.path().join(file);
            let meta = path.metadata()?;
            if meta.is_file() { Ok(Some((meta.modified()?, path))) } else { Ok(None) }
        })();
        match candidate {
            Ok(found) => newest = newest.max(found),
            Err(error) if matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {},
            Err(error) => { incomplete.get_or_insert(error); },
        }
    }
    if let Some(error) = incomplete {
        if newest.is_none() { return Err(error); }
        if hangar_core::warn_limit::allow(None, "claude_projects_partial") {
            tracing::warn!(kind=?error.kind(), "a busca de histórico foi parcial; usando a cópia legível mais recente");
        }
    }
    Ok(newest.map(|(_, path)| path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_from_another_cwd_finds_the_conversation_in_its_original_folder() {
        let dir = tempfile::tempdir().unwrap();
        let sid = "ef455c07-c342-40ca-8308-76d368f0db04";
        let original = dir.path().join("-old-worktree").join(format!("{sid}.jsonl"));
        std::fs::create_dir_all(original.parent().unwrap()).unwrap();
        std::fs::write(&original, "").unwrap();
        assert_eq!(transcript_in(dir.path(), "/home/user", sid), original);
        let stale = dir.path().join("-older-worktree").join(format!("{sid}.jsonl"));
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::fs::write(&stale, "").unwrap();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_086_400);
        let day_ago = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        std::fs::File::options().write(true).open(&original).unwrap().set_modified(at).unwrap();
        std::fs::File::options().write(true).open(&stale).unwrap().set_modified(day_ago).unwrap();
        assert_eq!(transcript_in(dir.path(), "/home/user", sid), original, "a cópia parada perde para a gravada por último");
        let tied = dir.path().join("-p-worktree").join(format!("{sid}.jsonl"));
        std::fs::create_dir_all(tied.parent().unwrap()).unwrap();
        std::fs::write(&tied, "").unwrap();
        for path in [&original, &tied] { std::fs::File::options().write(true).open(path).unwrap().set_modified(at).unwrap(); }
        assert_eq!(transcript_in(dir.path(), "/home/user", sid), tied, "no empate o caminho decide");
        let fresh = "00000000-0000-0000-0000-000000000000";
        assert_eq!(transcript_in(dir.path(), "/home/user", fresh), dir.path().join("-home-user").join(format!("{fresh}.jsonl")));
    }

    #[test]
    fn moved_transcript_miss_cache_skips_repeated_scans_and_invalidates_on_change() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache = MovedMissCache::new(2);
        let base = Path::new("/tmp/fake-projects");
        let t0 = Duration::from_secs(100);
        let ttl = Duration::from_secs(15);
        let m1 = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(100));
        let m2 = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(200));
        let scans = AtomicUsize::new(0);

        // 1) Miss limpo fica em cache dentro do TTL com mesmo mtime da pasta base.
        assert_eq!(cache.get_or_scan(base, "a.jsonl", t0, ttl, m1, || { scans.fetch_add(1, Ordering::Relaxed); Ok(None) }).unwrap(), None);
        assert_eq!(cache.get_or_scan(base, "a.jsonl", t0 + Duration::from_secs(5), ttl, m1, || { scans.fetch_add(1, Ordering::Relaxed); Ok(None) }).unwrap(), None);
        assert_eq!(scans.load(Ordering::Relaxed), 1, "segundo miss dentro do TTL não varre o disco");

        // 2) Mudança de mtime em base (nova pasta de projeto criada) invalida o cache na hora.
        assert_eq!(cache.get_or_scan(base, "a.jsonl", t0 + Duration::from_secs(6), ttl, m2, || { scans.fetch_add(1, Ordering::Relaxed); Ok(None) }).unwrap(), None);
        assert_eq!(scans.load(Ordering::Relaxed), 2);

        // 3) Expiração do TTL força nova varredura.
        assert_eq!(cache.get_or_scan(base, "a.jsonl", t0 + Duration::from_secs(6) + ttl, ttl, m2, || { scans.fetch_add(1, Ordering::Relaxed); Ok(None) }).unwrap(), None);
        assert_eq!(scans.load(Ordering::Relaxed), 3);

        // 4) Invalidação explícita (ex.: após mover conversa entre contas) limpa o miss imediatamente.
        cache.invalidate(base, "a.jsonl");
        assert_eq!(cache.get_or_scan(base, "a.jsonl", t0 + Duration::from_secs(7) + ttl, ttl, m2, || { scans.fetch_add(1, Ordering::Relaxed); Ok(None) }).unwrap(), None);
        assert_eq!(scans.load(Ordering::Relaxed), 4);

        // 5) Erro de varredura parcial nunca entra como miss negativo.
        assert!(cache.get_or_scan(base, "err.jsonl", t0, ttl, m1, || {
            scans.fetch_add(1, Ordering::Relaxed);
            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "negado"))
        }).is_err());
        assert_eq!(cache.get_or_scan(base, "err.jsonl", t0 + Duration::from_secs(1), ttl, m1, || {
            scans.fetch_add(1, Ordering::Relaxed);
            Ok(Some(PathBuf::from("/tmp/fake-projects/p/err.jsonl")))
        }).unwrap(), Some(PathBuf::from("/tmp/fake-projects/p/err.jsonl")));
        assert_eq!(scans.load(Ordering::Relaxed), 6);
    }
}
