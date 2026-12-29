// crates/hangar-runtime/src/tail.rs
//! Leitura do transcript para o chat ao vivo: um observador por pasta, um leitor por jsonl e o
//! mesmo quadro SSE já serializado para todos os aparelhos daquele chat.
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use bytes::Bytes;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::{Notify, broadcast};

use crate::side::Out;
use crate::speech::history::transfer_history::LiveContext;
use crate::transcript::{LineParser, Provider, SKIPPED_LINES};

/// Linhas da cauda de quem conecta sem posição.
pub const BACKFILL_LINES: usize = 200;
const TAIL_WINDOW: u64 = 256 * 1024;
/// Releitura sem aviso do sistema de arquivos: cobre aviso perdido e a fresta entre ler e armar
/// o observador, como o relógio do awatch no Python.
const HEARTBEAT: Duration = Duration::from_secs(5);
/// Pasta que ainda não existe (sessão nascendo): nova tentativa a cada segundo, aviso uma vez.
const DIR_RETRY: Duration = Duration::from_secs(1);
const DIR_WARN_AFTER: u32 = 30;
const HOOK_GRACE: Duration = Duration::from_millis(200);

/// Quadro no formato do sse_starlette: id, event, data, linha em branco, tudo com `\r\n`.
pub fn sse_frame(event: &str, data: &str, id: Option<&str>) -> Bytes {
    let mut s = String::with_capacity(data.len() + event.len() + 48);
    if let Some(id) = id {
        s.push_str("id: ");
        s.push_str(id);
        s.push_str("\r\n");
    }
    s.push_str("event: ");
    s.push_str(event);
    s.push_str("\r\n");
    // Quebra de linha no dado vira várias linhas `data:`, como no sse_starlette.
    for line in data.replace("\r\n", "\n").split(['\r', '\n']) {
        s.push_str("data: ");
        s.push_str(line);
        s.push_str("\r\n");
    }
    s.push_str("\r\n");
    Bytes::from(s)
}

pub fn ping_frame() -> Bytes {
    sse_frame("ping", "{}", None)
}

pub fn reset_frame() -> Bytes {
    sse_frame("reset", "{}", None)
}

/// Marca o fim do lote inicial (backfill + estado + fila + mods) para clientes que anunciam `settled=1`.
pub fn caught_up_frame() -> Bytes {
    sse_frame("caught_up", "{}", None)
}

/// Keep-alive em comentário, que o EventSource ignora.
pub fn comment_frame() -> Bytes {
    Bytes::from(format!(": ping - {}\r\n\r\n", chrono::Utc::now().format("%Y-%m-%d %H:%M:%S%.6f+00:00")))
}

fn event_frames(events: Vec<hangar_api::chat::ChatEvent>, key: &str, fallback: u64) -> std::io::Result<Vec<Bytes>> {
    events.into_iter().map(|event| {
        let id = format!("{key}:{}", event.offset.unwrap_or(fallback));
        let data = serde_json::to_string(&crate::transcript::wire::clip_for_wire(event, Some(key))).map_err(std::io::Error::other)?;
        Ok(sse_frame("message", &data, Some(&id)))
    }).collect()
}

/// Linhas completas de `from` até `to` (ou o fim) em quadros `message` com `id: <key>:<início da
/// linha>`. Linha sem `\n` fica para a próxima leitura; arquivo ausente não é erro.
pub fn read_frames(
    path: &Path,
    from: u64,
    to: Option<u64>,
    parser: &mut LineParser,
    key: &str,
) -> std::io::Result<(Vec<Bytes>, u64)> {
    read_frames_before(path, from, to, parser, key, None, None)
}

fn read_frames_before(
    path: &Path,
    from: u64,
    to: Option<u64>,
    parser: &mut LineParser,
    key: &str,
    emit_before: Option<u64>,
    transfer: Option<&LiveContext>,
) -> std::io::Result<(Vec<Bytes>, u64)> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), from)),
        Err(e) => return Err(e),
    };
    let filter=transfer.map(|context|context.filter(path)).transpose()?.flatten();
    let mut reader = BufReader::new(file);
    reader.seek(SeekFrom::Start(from))?;
    let mut frames = Vec::new();
    let mut at = from;
    let mut line = Vec::new();
    let skipped_before = SKIPPED_LINES.load(Ordering::Relaxed);
    while to.is_none_or(|t| at < t) {
        line.clear();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 || line.last() != Some(&b'\n') {
            break;
        }
        // O prefixo importado já foi conferido no filtro; linha nova ilegível segue para o parser, que a pula.
        if let Some(filter)=&filter {
            match filter.includes(&line,at) {
                Ok(false)=>{at+=n as u64;continue;},
                Ok(true)=>{},
                Err(_)=>tracing::warn!(key,offset=at,code="transfer_active_line_invalid","linha do rollout transferido ilegível; fica com o parser"),
            }
        }
        // Pânico numa linha só pula a linha: sem isto o leitor compartilhado morria e os
        // aparelhos seguiam recebendo ping sem nenhuma mensagem nova.
        let evs = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parser.feed(&line, at))) {
            Ok(evs) => evs,
            Err(_) => {
                tracing::error!(key, offset = at, "linha do transcript derrubou o parser; pulada");
                SKIPPED_LINES.fetch_add(1, Ordering::Relaxed);
                Vec::new()
            }
        };
        let evs = evs.into_iter().filter(|event| emit_before.is_none_or(|cut| event.offset.unwrap_or(at) < cut)).map(|mut event| {
            if let Some(filter)=&filter {filter.decorate(&mut event);}event
        }).collect();
        frames.extend(event_frames(evs, key, at)?);
        at += n as u64;
    }
    log_skipped(key, skipped_before);
    Ok((frames, at))
}

/// Registra as linhas que o parser pulou desde `before`: só a conta e a chave, nunca o texto.
// ponytail: o contador é global; leitura simultânea de outra sessão pode entrar na conta. Um
// contador por leitura, se o log precisar apontar o arquivo exato.
pub fn log_skipped(key: &str, before: u64) {
    let skipped = SKIPPED_LINES.load(Ordering::Relaxed).saturating_sub(before);
    if skipped > 0 {
        tracing::warn!(key, skipped, "linhas ilegíveis do transcript puladas");
    }
}

fn read_window(f: &mut File, size: u64, window: u64) -> std::io::Result<(u64, Vec<u8>)> {
    let start = size.saturating_sub(window);
    let mut buf = Vec::new();
    f.seek(SeekFrom::Start(start))?;
    f.take(size - start).read_to_end(&mut buf)?;
    Ok((start, buf))
}

/// Arquivo ausente vale 0; outro erro sobe, para quem chama não recomeçar do início por um erro
/// passageiro (o leitor compartilhado reenviaria a conversa inteira a todos).
fn open_sized(path: &Path) -> std::io::Result<Option<(File, u64)>> {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let size = f.seek(SeekFrom::End(0))?;
    Ok(Some((f, size)))
}

/// Fim da última linha completa: onde o leitor compartilhado começa.
fn complete_end(path: &Path) -> std::io::Result<u64> {
    let Some((mut f, size)) = open_sized(path)? else { return Ok(0) };
    let mut window = TAIL_WINDOW;
    loop {
        let (start, buf) = read_window(&mut f, size, window)?;
        if let Some(i) = buf.iter().rposition(|&b| b == b'\n') {
            return Ok(start + i as u64 + 1);
        }
        if start == 0 {
            return Ok(0);
        }
        window *= 4;
    }
}

/// Início da `max_lines`-ésima linha contada do fim; poucas linhas, arquivo vazio ou ausente → 0.
/// Só conta `\n`: cauda sem `\n` (gravação em curso) não entra.
pub fn tail_offset(path: &Path, max_lines: usize) -> std::io::Result<u64> { tail_offset_before(path, max_lines, u64::MAX) }

/// `tail_offset` contando a partir de `end`, e não do fim do arquivo.
fn tail_offset_before(path: &Path, max_lines: usize, end: u64) -> std::io::Result<u64> {
    let Some((mut f, size)) = open_sized(path)? else { return Ok(0) };
    let size = size.min(end);
    let mut window = TAIL_WINDOW;
    loop {
        let (start, buf) = read_window(&mut f, size, window)?;
        if buf.iter().filter(|&&b| b == b'\n').count() > max_lines {
            let mut idx = buf.len();
            for _ in 0..=max_lines {
                idx = buf[..idx].iter().rposition(|&b| b == b'\n').expect("contado acima");
            }
            return Ok(start + idx as u64 + 1);
        }
        if start == 0 {
            return Ok(0);
        }
        // Janela curta, ou uma linha gigante (imagem em base64): cresce.
        window *= 4;
    }
}

/// Passa as linhas de `[from, to)` pelo parser sem gerar evento: relógio da reescrita e começo do turno das notas.
fn seed_parser(path: &Path, parser: &mut LineParser, from: u64, to: u64, key: &str) {
    let Ok(file) = File::open(path) else { return };
    let mut reader = BufReader::new(file);
    if from >= to || reader.seek(SeekFrom::Start(from)).is_err() {
        return;
    }
    let mut at = from;
    let mut line = Vec::new();
    while at < to {
        line.clear();
        let n = match reader.read_until(b'\n', &mut line) {
            Ok(n) if n > 0 && line.last() == Some(&b'\n') => n as u64,
            _ => break,
        };
        // Como no `feed`: pânico aqui derrubaria o leitor compartilhado.
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parser.seed(&line, at))).is_err() {
            tracing::error!(key, offset = at, "linha do transcript derrubou o parser na semeadura; pulada");
        }
        at += n;
    }
}

/// A posição de retomada que vale: só com o stem desta sessão e dentro do arquivo.
fn resume_offset(raw: &str, key: &str, size: u64) -> Option<u64> {
    let (stem, off) = raw.rsplit_once(':')?;
    if stem.is_empty() || stem != key {
        return None;
    }
    off.trim().parse::<u64>().ok().filter(|o| *o <= size)
}

/// Cauda de UM aparelho, de onde ele pediu até `cut`, com parser próprio (cada leitor tem o seu).
/// `resume` só vale com o stem desta sessão e dentro do arquivo; senão, as últimas `backfill_lines` linhas.
/// Devolve também a posição do cursor que valeu (`None` = cauda).
fn read_backfill(
    path: &Path,
    key: &str,
    provider: Provider,
    resume: Option<&str>,
    cut: u64,
    backfill_lines: usize,
    transfer: Option<&LiveContext>,
) -> std::io::Result<(Vec<Bytes>, LineParser, u64, Option<u64>)> {
    let measured = std::fs::metadata(path).map(|m| m.len()).ok();
    let size = measured.unwrap_or(0);
    let resumed = resume.and_then(|raw| resume_offset(raw, key, size));
    // Cursor desta conversa além do fim: o arquivo encolheu, e o que o aparelho mostra não vale mais.
    let shrunk = measured.is_some() && resumed.is_none() && resume.and_then(|raw| raw.rsplit_once(':'))
        .is_some_and(|(stem, off)| stem == key && off.trim().parse::<u64>().is_ok_and(|off| off > size));
    let restart = || if shrunk { vec![reset_frame()] } else { Vec::new() };
    let start = match resumed {
        Some(off) => off,
        None if backfill_lines == 0 => cut,
        None => tail_offset(path, backfill_lines)?,
    };
    let mut parser = LineParser::new(provider).with_path(path).with_notices();
    if start >= cut {
        return Ok((restart(), parser, cut, resumed));
    }
    // O aparelho que volta no meio do turno precisa do começo dele, como o leitor compartilhado.
    if matches!(provider, Provider::Claude | Provider::ClaudeHeadless) {
        // As linhas recentes trazem o relógio da reescrita: a cópia do `--resume` pode ser de um turno anterior ao cursor.
        let recent = if resumed.is_some() { tail_offset_before(path, BACKFILL_LINES, start)? } else { start };
        seed_parser(path, &mut parser, crate::transcript::turn_seed_start(path, start).min(recent), start, key);
    } else if provider == Provider::Antigravity && start > 0 {
        seed_parser(path, &mut parser, crate::transcript::agy_seed_start(path, start), start, key);
    }
    let (frames, end) = read_frames_before(path, start, Some(cut), &mut parser, key, None, transfer)?;
    let mut out = restart();
    out.extend(frames);
    Ok((out, parser, end, resumed))
}

pub fn backfill(path: &Path, key: &str, provider: Provider, resume: Option<&str>, cut: u64) -> Vec<Bytes> {
    let read = read_backfill(path, key, provider, resume, cut, BACKFILL_LINES, None).and_then(|(mut frames, mut parser, end, _)| {
        frames.extend(event_frames(parser.flush(), key, end)?);
        Ok(frames)
    });
    match read {
        Ok(frames) => frames,
        Err(e) => {
            tracing::warn!(key, "cauda do transcript falhou: {e}");
            Vec::new()
        }
    }
}

pub async fn backfill_guarded<F: std::future::Future<Output = ()>>(
    path: PathBuf, key: String, provider: Provider, resume: Option<String>, cut: u64,
    wait: impl FnOnce(Duration) -> F,
) -> Vec<Bytes> {
    backfill_guarded_with_transfer(path, key, provider, resume, cut, BACKFILL_LINES, wait, None).await.frames
}

pub(crate) async fn backfill_guarded_with_transfer<F: std::future::Future<Output = ()>>(
    path: PathBuf, key: String, provider: Provider, resume: Option<String>, cut: u64,
    backfill_lines: usize,
    wait: impl FnOnce(Duration) -> F, transfer: Option<LiveContext>,
) -> Backfill {
    let (read_path, read_key, read_transfer) = (path.clone(), key.clone(), transfer.clone());
    let read = tokio::task::spawn_blocking(move || {
        read_backfill(&read_path, &read_key, provider, resume.as_deref(), cut, backfill_lines, read_transfer.as_ref())
    }).await;
    let (mut frames, mut parser, end, resumed) = match read {
        Ok(Ok(batch)) => batch,
        Ok(Err(error)) => {
            tracing::warn!(key, kind = ?error.kind(), "cauda do transcript falhou");
            return Backfill { frames: Vec::new(), resumed_at: None, failed: true };
        }
        Err(error) => {
            tracing::error!(key, panic = error.is_panic(), "leitura da cauda não concluiu");
            return Backfill { frames: Vec::new(), resumed_at: None, failed: true };
        }
    };
    if !parser.has_pending() { return Backfill { frames, resumed_at: resumed, failed: false }; }
    wait(HOOK_GRACE).await;
    let read_key = key.clone();
    let reread = tokio::task::spawn_blocking(move || {
        // A irmã pode chegar depois do corte. Só a mensagem anterior ao corte pertence à cauda;
        // as mensagens novas já estão no canal ao vivo que o aparelho assinou.
        let (mut held, end) = read_frames_before(&path, end, None, &mut parser, &read_key, Some(cut),transfer.as_ref())?;
        let pending = parser.flush().into_iter().filter(|event| event.offset.unwrap_or(end) < cut).collect();
        held.extend(event_frames(pending, &read_key, end)?);
        Ok::<_, std::io::Error>(held)
    }).await;
    let failed = match reread {
        Ok(Ok(held)) => { frames.extend(held); false }
        Ok(Err(error)) => { tracing::warn!(key, kind = ?error.kind(), "releitura da mensagem retida falhou"); true }
        Err(error) => { tracing::error!(key, panic = error.is_panic(), "releitura da mensagem retida não concluiu"); true }
    };
    Backfill { frames, resumed_at: resumed, failed }
}

/// A cauda de um aparelho: os quadros, a posição do cursor que valeu (`None` = cauda) e se a leitura falhou.
pub(crate) struct Backfill { pub frames: Vec<Bytes>, pub resumed_at: Option<u64>, pub failed: bool }

/// Última resposta gravada na cauda que o `backfill` leria, direto dos eventos: montar e reler os
/// quadros SSE só para achá-la dobrava o trabalho de cada hub que nasce.
pub fn last_committed(path: &Path, provider: Provider) -> std::io::Result<Option<String>> {
    let start = tail_offset(path, BACKFILL_LINES)?;
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut reader = BufReader::new(file);
    reader.seek(SeekFrom::Start(start))?;
    let mut parser = LineParser::new(provider).with_path(path);
    let (mut at, mut last, mut line) = (start, None, Vec::new());
    loop {
        line.clear();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 || line.last() != Some(&b'\n') {
            return Ok(last);
        }
        if let Ok(evs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parser.feed(&line, at))) {
            if let Some(text) = evs.into_iter().filter_map(crate::state::preview::committed_from_event).last() {
                last = Some(text);
            }
        }
        at += n as u64;
    }
}

/// Um único observador `notify` compartilhado por todos os leitores do servidor, com contagem de
/// assinantes por pasta: evita uma thread inotify por diretório vigiado e solta o observador quando
/// a última inscrição sai.
#[derive(Clone, Default)]
pub struct Watchers(Arc<WatchersInner>);

#[derive(Default)]
struct WatchersInner {
    /// Trava externa: serializa `watch`/`unwatch`, criação e queda do observador.
    /// O callback do `notify` nunca pega esta trava, apenas `subs`, evitando ABBA deadlock.
    watcher: Mutex<Option<RecommendedWatcher>>,
    subs: Arc<Mutex<SubsState>>,
}

#[derive(Default)]
struct SubsState {
    /// Indexado pelo caminho canonicalizado da pasta física: garante um único `watch`/`unwatch`
    /// por inode mesmo quando contas ligadas por symlink assinam a mesma pasta.
    dirs: HashMap<PathBuf, DirWatch>,
    /// Caminho original (possivelmente symlink) → chave canônica em `dirs`, para `unsubscribe`
    /// encontrar a entrada mesmo se o diretório/symlink já tiver sido removido do disco.
    aliases: HashMap<PathBuf, PathBuf>,
}

struct DirWatch {
    subs: Vec<(OsString, Weak<Notify>)>,
}

impl SubsState {
    fn notify_all(&self) {
        for d in self.dirs.values() {
            for (_, w) in &d.subs {
                if let Some(w) = w.upgrade() {
                    w.notify_one();
                }
            }
        }
    }

    fn notify_path(&self, path: &Path) {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return };
        if let Some(d) = self.dirs.get(parent) {
            notify_matching(d, name);
            return;
        }
        if let Some(canon) = self.aliases.get(parent)
            && let Some(d) = self.dirs.get(canon)
        {
            notify_matching(d, name);
            return;
        }
        if let Ok(canon) = std::fs::canonicalize(parent)
            && let Some(d) = self.dirs.get(&canon)
        {
            notify_matching(d, name);
        }
    }

    fn remove_dir(&mut self, canon: &Path) {
        self.dirs.remove(canon);
        self.aliases.retain(|_, target| target != canon);
    }

    /// Remove assinantes cujos `Weak<Notify>` já caíram e devolve as pastas que ficaram vazias.
    fn prune_dead(&mut self) -> Vec<PathBuf> {
        let mut empty = Vec::new();
        for (dir, entry) in &mut self.dirs {
            entry.subs.retain(|(_, w)| w.strong_count() > 0);
            if entry.subs.is_empty() {
                empty.push(dir.clone());
            }
        }
        for dir in &empty {
            self.remove_dir(dir);
        }
        empty
    }
}

fn canonical_dir(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
}

fn notify_matching(d: &DirWatch, name: &std::ffi::OsStr) {
    // Escrita de arquivo irmão (subagente) não acorda este leitor.
    for (sub, w) in &d.subs {
        if sub == name
            && let Some(w) = w.upgrade()
        {
            w.notify_one();
        }
    }
}

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Watchers {
    /// Inscreve o arquivo no observador compartilhado. false = pasta inexistente ou observador
    /// que não armou; quem chama relê no relógio e tenta de novo.
    pub fn subscribe(&self, file: &Path, wake: &Arc<Notify>) -> bool {
        let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else { return false };
        let canon = canonical_dir(dir);
        let mut watcher_guard = lock_unpoison(&self.0.watcher);
        let dead_dirs = lock_unpoison(&self.0.subs).prune_dead();
        if let Some(w) = watcher_guard.as_mut() {
            for dead in dead_dirs {
                let _ = w.unwatch(&dead);
            }
        }
        let already_watched = lock_unpoison(&self.0.subs).dirs.contains_key(&canon);
        if !already_watched {
            if watcher_guard.is_none() {
                let shared = Arc::downgrade(&self.0.subs);
                let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                    let Some(shared) = shared.upgrade() else { return };
                    match res {
                        Ok(ev) if ev.need_rescan() => {
                            if crate::warn_limit::allow(None, "tail_watch_overflow") {
                                tracing::warn!(code = "tail_watch_overflow", "fila do observador de transcripts transbordou; acordando leitores");
                            }
                            lock_unpoison(&shared).notify_all();
                        }
                        // O notify assina abrir/fechar: a leitura do próprio leitor o acordaria sem fim.
                        Ok(ev) if ev.kind.is_access() => {}
                        Ok(ev) => {
                            let state = lock_unpoison(&shared);
                            for p in &ev.paths {
                                state.notify_path(p);
                            }
                        }
                        Err(e) => {
                            if crate::warn_limit::allow(None, "tail_watch_error") {
                                tracing::warn!(code = "tail_watch_error", error = %e, "observador de transcripts relatou erro; acordando leitores");
                            }
                            lock_unpoison(&shared).notify_all();
                        }
                    }
                });
                match watcher {
                    Ok(w) => *watcher_guard = Some(w),
                    Err(_) => return false,
                }
            }
            let Some(w) = watcher_guard.as_mut() else { return false };
            if w.watch(&canon, RecursiveMode::NonRecursive).is_err() {
                let empty = lock_unpoison(&self.0.subs).dirs.is_empty();
                let dropped = empty.then(|| watcher_guard.take()).flatten();
                drop(watcher_guard);
                drop(dropped);
                return false;
            }
        }
        let mut state = lock_unpoison(&self.0.subs);
        if dir != canon {
            state.aliases.insert(dir.to_path_buf(), canon.clone());
        }
        let entry = state.dirs.entry(canon).or_insert_with(|| DirWatch { subs: Vec::new() });
        entry.subs.retain(|(_, w)| w.strong_count() > 0);
        entry.subs.push((name.to_os_string(), Arc::downgrade(wake)));
        true
    }

    pub fn unsubscribe(&self, file: &Path, wake: &Arc<Notify>) {
        let Some(dir) = file.parent() else { return };
        let mut watcher_guard = lock_unpoison(&self.0.watcher);
        let (unwatch_dirs, all_empty) = {
            let mut state = lock_unpoison(&self.0.subs);
            let key = state.aliases.get(dir).cloned().unwrap_or_else(|| canonical_dir(dir));
            let mut to_unwatch = Vec::new();
            if let Some(d) = state.dirs.get_mut(&key) {
                d.subs.retain(|(_, w)| w.strong_count() > 0 && !std::ptr::eq(w.as_ptr(), Arc::as_ptr(wake)));
                if d.subs.is_empty() {
                    state.remove_dir(&key);
                    to_unwatch.push(key);
                }
            }
            to_unwatch.extend(state.prune_dead());
            (to_unwatch, state.dirs.is_empty())
        };
        if let Some(w) = watcher_guard.as_mut() {
            for d in unwatch_dirs {
                let _ = w.unwatch(&d);
            }
        }
        // Solta o observador quando não resta nenhuma pasta vigiada, fora das travas.
        let dropped = all_empty.then(|| watcher_guard.take()).flatten();
        drop(watcher_guard);
        drop(dropped);
    }

    #[cfg(test)]
    fn watched_dir_count(&self) -> usize {
        lock_unpoison(&self.0.subs).dirs.len()
    }

    #[cfg(test)]
    fn has_watcher(&self) -> bool {
        lock_unpoison(&self.0.watcher).is_some()
    }
}

pub struct TailState {
    path: PathBuf,
    key: String,
    provider: Provider,
    generation: u64,
    pos: Option<u64>,
    parser: LineParser,
    pending: Option<(u64, tokio::time::Instant)>,
    transfer:Option<LiveContext>,
}

impl TailState {
    /// Ponto até onde o leitor compartilhado já leu; na primeira consulta, o fim das linhas
    /// completas (a cauda de cada aparelho cobre o que vem antes).
    /// Erro (fora arquivo ausente) deixa `pos` vazio: a próxima consulta tenta de novo.
    pub fn cut(&mut self) -> std::io::Result<u64> {
        if let Some(p) = self.pos {
            // A linha retida ainda será publicada no canal que o aparelho acabou de assinar.
            return Ok(self.parser.pending_offset().map_or(p, |pending| pending.min(p)));
        }
        #[cfg(test)]
        if self.key == PANIC_KEY {
            panic!("corte de teste");
        }
        let end = complete_end(&self.path).inspect_err(|e| {
            tracing::warn!(key = %self.key, path = %self.path.display(), "fim do transcript ilegível; tenta de novo: {e}");
        })?;
        self.seed_rewrite(end);
        self.pos = Some(end);
        Ok(end)
    }

    /// Sem o relógio das linhas da cauda, a regravação do `claude --resume` sairia ao vivo; o
    /// leitor do Python começa 200 linhas antes e não a mostra. No Antigravity, semeia as chamadas
    /// pendentes do último `PLANNER_RESPONSE` para evitar `Resultado sem chamada` nos `GENERIC`.
    fn seed_rewrite(&mut self, end: u64) {
        if self.provider == Provider::Antigravity {
            if end > 0 {
                let from = crate::transcript::agy_seed_start(&self.path, end);
                seed_parser(&self.path, &mut self.parser, from, end, &self.key);
            }
            return;
        }
        if !matches!(self.provider, Provider::Claude | Provider::ClaudeHeadless) {
            return;
        }
        let Ok(start) = tail_offset(&self.path, BACKFILL_LINES) else { return };
        // Último fim de turno já dentro das 200 linhas: elas bastam.
        let from = crate::transcript::turn_seed_start(&self.path, end).min(start);
        seed_parser(&self.path, &mut self.parser, from, end, &self.key);
    }

    /// Lê o que chegou e manda a todos, sob a trava. Arquivo menor que a posição = truncado:
    /// `reset` e releitura do início com parser novo.
    fn poll(&mut self, tx: &broadcast::Sender<Out>) -> bool {
        let Some(pos) = self.pos else {
            let _ = self.cut();
            return false;
        };
        let Ok(meta) = std::fs::metadata(&self.path) else { return false };
        if meta.len() < pos {
            tracing::info!(key = %self.key, "transcript encolheu; recomeça do início");
            self.parser = LineParser::new(self.provider).with_path(&self.path).with_notices();
            self.pos = Some(0);
            self.pending = None;
            let _ = tx.send(Out::Tail(self.generation, reset_frame()));
        }
        let from = self.pos.unwrap_or(0);
        // Sem bytes novos não há o que ler: nem abrir o arquivo nem conferir a transferência.
        if meta.len() > from {
            match read_frames_before(&self.path, from, None, &mut self.parser, &self.key, None,self.transfer.as_ref()) {
                Ok((frames, end)) => {
                    self.pos = Some(end);
                    for f in frames {
                        let _ = tx.send(Out::Tail(self.generation, f));
                    }
                }
                Err(e) => {
                    tracing::warn!(key = %self.key, "leitura do transcript falhou: {e}");
                    return false;
                }
            }
        }
        let now = tokio::time::Instant::now();
        match self.parser.pending_offset() {
            Some(offset) => {
                if self.pending.is_none_or(|(previous, _)| previous != offset) {
                    self.pending = Some((offset, now + HOOK_GRACE));
                }
                if self.pending.is_some_and(|(_, deadline)| now >= deadline) {
                    match event_frames(self.parser.flush(), &self.key, from) {
                        Ok(frames) => for frame in frames { let _ = tx.send(Out::Tail(self.generation, frame)); },
                        Err(error) => tracing::warn!(key = %self.key, kind = ?error.kind(), "mensagem retida sem serialização"),
                    }
                    self.pending = None;
                }
            }
            None => self.pending = None,
        }
        true
    }
}

/// Chave que faz o `cut` entrar em pânico nos testes.
#[cfg(test)]
pub const PANIC_KEY: &str = "panic-cut";

/// Chamado uma vez quando o leitor morre de pânico; o dono do canal avisa os aparelhos.
pub type OnDead = Box<dyn FnOnce() + Send + 'static>;

/// Leitor compartilhado de um jsonl. Some ao ser solto (troca de transcript ou último aparelho).
pub struct FileTail {
    pub state: Arc<tokio::sync::Mutex<TailState>>,
    task: tokio::task::AbortHandle,
}

impl Drop for FileTail {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FileTail {
    pub fn spawn(
        path: PathBuf,
        key: String,
        provider: Provider,
        generation: u64,
        tx: broadcast::Sender<Out>,
        watchers: Watchers,
        on_dead: OnDead,
    ) -> Arc<FileTail> {
        Self::spawn_with_transfer(path,key,provider,generation,tx,watchers,on_dead,None)
    }

    pub(crate) fn spawn_with_transfer(path:PathBuf,key:String,provider:Provider,generation:u64,tx:broadcast::Sender<Out>,watchers:Watchers,on_dead:OnDead,transfer:Option<LiveContext>)->Arc<FileTail> {
        let state = Arc::new(tokio::sync::Mutex::new(TailState {
            path: path.clone(),
            key,
            provider,
            generation,
            pos: None,
            parser: LineParser::new(provider).with_path(&path).with_notices(),
            pending: None,
            transfer,
        }));
        let task = tokio::spawn(run(path, state.clone(), tx, watchers, on_dead)).abort_handle();
        Arc::new(FileTail { state, task })
    }
}

/// Inscrição de um arquivo no observador da pasta, que sai junto com quem a guarda: no leitor, o abort
/// derruba o future e roda o Drop.
pub(crate) struct Subscription {
    watchers: Watchers,
    pub(crate) path: PathBuf,
    pub(crate) wake: Arc<Notify>,
    armed: bool,
}

impl Subscription {
    pub(crate) fn new(watchers: Watchers, path: PathBuf, wake: Arc<Notify>) -> Self {
        Subscription { watchers, path, wake, armed: false }
    }

    /// Pasta que ainda não existe não arma; cada volta tenta de novo. Diz se está armada.
    pub(crate) fn arm(&mut self) -> bool {
        if !self.armed {
            self.armed = self.watchers.subscribe(&self.path, &self.wake);
        }
        self.armed
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if self.armed {
            self.watchers.unsubscribe(&self.path, &self.wake);
        }
    }
}

async fn run(
    path: PathBuf,
    state: Arc<tokio::sync::Mutex<TailState>>,
    tx: broadcast::Sender<Out>,
    watchers: Watchers,
    on_dead: OnDead,
) {
    if path.as_os_str().is_empty() { return; }
    let mut sub = Subscription::new(watchers, path, Arc::new(Notify::new()));
    let mut misses = 0u32;
    loop {
        let watching = sub.arm();
        if !watching {
            misses += 1;
            if misses == DIR_WARN_AFTER {
                tracing::warn!(path = %sub.path.display(), "pasta do transcript ausente ou sem observador; segue relendo a cada segundo");
            }
        }
        let st = state.clone();
        let tx2 = tx.clone();
        let done = tokio::task::spawn_blocking(move || {
            let mut state = st.blocking_lock();
            if state.poll(&tx2) {
                state.pending.map(|(_, deadline)| deadline.saturating_duration_since(tokio::time::Instant::now()))
            } else {
                None
            }
        }).await;
        let pending_in = match done {
            Ok(pending_in) => pending_in,
            Err(e) => {
                // Sem o aviso, os aparelhos ficariam só com ping, sem mensagem nova.
                if e.is_panic() {
                    tracing::error!(path = %sub.path.display(), "leitor do transcript caiu; aparelhos reconectam");
                    on_dead();
                }
                return;
            }
        };
        let wait = if watching { HEARTBEAT } else { DIR_RETRY };
        let wait = pending_in.map_or(wait, |pending| pending.min(wait));
        tokio::select! {
            _ = sub.wake.notified() => {}
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[tokio::test]
    async fn transferred_tail_filters_imported_rows_and_keeps_composed_ids_in_backfill_and_live() {
        use serde_json::{Value,json};
        let dir=tempfile::tempdir().unwrap();let home=dir.path();let owner=home.join("account");
        std::fs::create_dir_all(&owner).unwrap();
        let path=owner.join("thread.jsonl");let id="51234567-89ab-4cde-8fab-0123456789ab";
        let imported=json!({"type":"response_item","payload":{"id":"imported","type":"message","role":"user","content":[{"type":"input_text","text":"origem"}]}});
        let prefix=format!("{}\n{imported}\n",json!({"type":"session_meta","payload":{"id":"thread"}}));
        std::fs::write(&path,&prefix).unwrap();
        let source=home.join("source.jsonl");std::fs::write(&source,b"{}\n").unwrap();
        let record=json!({"id":id,"name":"session","phase":"complete","source":{"provider":"claude","path":source},
            "destination_meta":{"codex_home":owner},"boundary":{"thread_id":"thread","rollout_path":path,"min_offset":prefix.len(),
            "prefix_digest":hangar_conversation_transfer::digest(prefix.as_bytes()),"imported_item_ids":["imported"]}});
        let base=home.join(".hangar/conversation-transfers");std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join(format!("{id}.json")),record.to_string()).unwrap();
        let sidecars=crate::runtime::codex_sidecar::dir(home);
        crate::runtime::codex_sidecar::put(&sidecars,"session",json!({"name":"session","codex_home":owner,"thread_id":"thread","transfer_id":id}).as_object().unwrap()).unwrap();
        let context=LiveContext::new(home.into(),"session".into());
        let first=json!({"type":"response_item","payload":{"id":"new","type":"function_call","name":"exec","call_id":"call-new","arguments":"{}"}});
        let mut file=std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file,"{imported}\n{first}").unwrap();
        let cut=complete_end(&path).unwrap();
        let frames = backfill_guarded_with_transfer(path.clone(), "thread".into(), Provider::Codex, None, cut, BACKFILL_LINES, tokio::time::sleep, Some(context.clone())).await.frames;
        let decode=|frames:Vec<Bytes>|frames.into_iter().map(|frame| {
            let text=std::str::from_utf8(&frame).unwrap();let data=text.lines().find_map(|line|line.strip_prefix("data: ")).unwrap();serde_json::from_str::<Value>(data).unwrap()
        }).collect::<Vec<_>>();
        let events=decode(frames);assert_eq!(events.len(),1);
        assert!(events[0]["id"].as_str().unwrap().starts_with(&format!("transfer:{id}:codex:")));
        assert_eq!(events[0]["tool_use_id"],format!("transfer:{id}:codex:call-new"));
        let mut state=TailState{path:path.clone(),key:"thread".into(),provider:Provider::Codex,generation:1,pos:Some(cut),parser:LineParser::new(Provider::Codex),pending:None,transfer:Some(context)};
        let (tx,mut rx)=broadcast::channel(8);
        let output=json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"call-new","output":"feito"}});
        writeln!(file,"{imported}\n{output}").unwrap();
        assert!(state.poll(&tx));
        let mut live=Vec::new();while let Ok(Out::Tail(_,frame))=rx.try_recv(){live.push(frame);}
        let events=decode(live);assert_eq!(events.len(),1);assert_eq!(events[0]["tool_use_id"],format!("transfer:{id}:codex:call-new"));
        writeln!(file,"não é json").unwrap();
        assert!(state.poll(&tx),"linha nova ilegível não prende a cauda");
        assert_eq!(state.pos,Some(complete_end(&path).unwrap()));
        while rx.try_recv().is_ok() {}
        // A fronteira é conferida antes de publicar qualquer evento do lote, também após substituição.
        let raw=std::fs::read(&path).unwrap();let mut changed=raw.clone();changed[0]=b' ';changed.extend_from_slice(format!("{output}\n").as_bytes());
        let replaced=owner.join("thread.jsonl.new");std::fs::write(&replaced,changed).unwrap();std::fs::rename(&replaced,&path).unwrap();
        assert!(!state.poll(&tx));assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn backfill_limit_caps_fresh_connect_and_zero_skips_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.jsonl");
        let lines: String = (0..30).map(|i| {
            format!(r#"{{"type":"user","uuid":"u{i}","timestamp":"2026-12-09T10:00:{i:02}Z","message":{{"role":"user","content":"msg {i}"}}}}"#).to_owned() + "\n"
        }).collect();
        std::fs::write(&path, lines).unwrap();
        let cut = complete_end(&path).unwrap();
        let capped = backfill_guarded_with_transfer(path.clone(), "chat".into(), Provider::Claude, None, cut, 5, tokio::time::sleep, None).await.frames;
        assert_eq!(capped.len(), 5, "backfill limitado devolve apenas a cauda pedida");
        let zero = backfill_guarded_with_transfer(path, "chat".into(), Provider::Claude, None, cut, 0, tokio::time::sleep, None).await.frames;
        assert!(zero.is_empty(), "backfill=0 pula a releitura do arquivo");
        assert_eq!(caught_up_frame(), Bytes::from_static(b"event: caught_up\r\ndata: {}\r\n\r\n"));
    }

    #[test]
    fn pi_cut_keeps_the_pending_user_in_the_live_channel_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let user = serde_json::json!({"type":"message","id":"user-1","message":{
            "role":"user","content":[{"type":"text","text":"Mensagem"}]}});
        std::fs::write(&path, format!("{user}\n")).unwrap();
        let mut parser = LineParser::new(Provider::Pi);
        let (frames, end) = read_frames(&path, 0, None, &mut parser, "k").unwrap();
        assert!(frames.is_empty());
        let mut state = TailState { path, key: "k".into(), provider: Provider::Pi, generation: 1,
            pos: Some(end), parser, pending: None, transfer:None };
        assert_eq!(state.cut().unwrap(), 0, "a cauda não repete a mensagem que o produtor ainda publicará");
        assert_eq!(state.pos, Some(end), "o cursor de leitura não volta");
        assert_eq!(state.parser.flush().len(), 1, "o produtor conserva sua mensagem");
    }

    fn write(path: &Path, lines: std::ops::Range<usize>, tail: &str) -> Vec<u64> {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        let mut at = f.metadata().unwrap().len();
        let mut offs = Vec::new();
        for i in lines {
            let l = format!(
                "{{\"type\":\"user\",\"uuid\":\"u{i}\",\"timestamp\":\"2026-10-02T10:{m:02}:{s:02}.000Z\",\"message\":{{\"role\":\"user\",\"content\":\"linha {i}\"}}}}\n",
                m = i / 60 % 60,
                s = i % 60
            );
            f.write_all(l.as_bytes()).unwrap();
            offs.push(at);
            at += l.len() as u64;
        }
        f.write_all(tail.as_bytes()).unwrap();
        offs
    }

    fn first_line(f: &Bytes) -> String {
        String::from_utf8_lossy(f).split("\r\n").next().unwrap().to_owned()
    }

    #[test]
    fn last_committed_matches_the_last_assistant_frame_of_the_backfill() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        let reply = |i: usize| format!("{{\"type\":\"assistant\",\"uuid\":\"a{i}\",\"timestamp\":\"2026-10-02T11:00:{i:02}.000Z\",\"message\":{{\"id\":\"m{i}\",\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"resposta {i}\"}}]}}}}\n");
        write(&p, 0..10, &reply(1));
        write(&p, 10..20, &(reply(2) + "{\"parcial\":"));
        let cut = complete_end(&p).unwrap();
        let frames = backfill(&p, "k", Provider::Claude, None, cut);
        let old = frames.iter().rev().find_map(|f| crate::state::preview::committed_from_frame(f));
        assert!(old.as_deref().is_some_and(|t| t.contains("resposta 2")));
        assert_eq!(last_committed(&p, Provider::Claude).unwrap(), old);
        assert_eq!(last_committed(&dir.path().join("nada.jsonl"), Provider::Claude).ok().flatten(), None);
    }

    #[test]
    fn frame_matches_sse_starlette() {
        assert_eq!(
            &sse_frame("message", "{\"a\":1}", Some("k:5"))[..],
            b"id: k:5\r\nevent: message\r\ndata: {\"a\":1}\r\n\r\n"
        );
        assert_eq!(&sse_frame("x", "a\r\nb\nc", None)[..], b"event: x\r\ndata: a\r\ndata: b\r\ndata: c\r\n\r\n");
        let c = comment_frame();
        assert!(c.starts_with(b": ping - ") && c.ends_with(b"+00:00\r\n\r\n"));
    }

    #[test]
    fn tail_offset_counts_complete_lines_from_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        let offs = write(&p, 0..5, "{\"parcial\":");
        assert_eq!(tail_offset(&p, 2).unwrap(), offs[3]);
        assert_eq!(tail_offset(&p, 5).unwrap(), 0);
        assert_eq!(tail_offset(&dir.path().join("nao-existe.jsonl"), 2).unwrap(), 0);
    }

    #[test]
    fn read_frames_stops_before_partial_line_and_ids_line_start() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        let offs = write(&p, 0..3, "{\"parcial\":");
        let mut parser = LineParser::new(Provider::Claude);
        let (frames, end) = read_frames(&p, 0, None, &mut parser, "k").unwrap();
        assert_eq!(frames.len(), 3);
        assert_eq!(first_line(&frames[1]), format!("id: k:{}", offs[1]));
        assert_eq!(end, complete_end(&p).unwrap());
        assert!(end < std::fs::metadata(&p).unwrap().len());
    }

    fn frame_ids(frames: &[Bytes]) -> Vec<String> {
        frames.iter().map(|frame| {
            let data = std::str::from_utf8(frame).unwrap().lines().find_map(|line| line.strip_prefix("data: ")).unwrap();
            serde_json::from_str::<serde_json::Value>(data).unwrap()["id"].as_str().unwrap().to_owned()
        }).collect()
    }

    fn history_tail(path: &Path, provider: Provider) -> (Vec<String>, String) {
        let req = crate::transcript::HistoryRequest { provider, jsonl: path.to_owned(), queue: None, limit: Some(400), tail_window: TAIL_WINDOW };
        let (events, at) = crate::transcript::merged_history_resumable(&req).unwrap();
        (events.into_iter().map(|event| event.id).collect(), format!("k:{}", at.expect("histórico com evento do transcript")))
    }

    #[test]
    fn resuming_from_the_history_loses_nothing_and_repeats_only_the_last_line() {
        use serde_json::{Value, json};
        let role = |i: usize| if i % 2 == 0 { "user" } else { "assistant" };
        let claude = |i: usize| json!({"type": role(i), "uuid": format!("c{i}"), "timestamp": format!("2026-10-02T10:00:{i:02}.000Z"),
            "message": {"id": format!("m{i}"), "role": role(i), "content": [{"type": "text", "text": format!("linha {i}")}]}});
        let codex = |i: usize| json!({"type": "response_item", "timestamp": format!("2026-10-02T10:00:{i:02}.000Z"), "payload": {"type": "message",
            "role": role(i), "content": [{"type": if i % 2 == 0 { "input_text" } else { "output_text" }, "text": format!("linha {i}")}]}});
        let pi = |i: usize| json!({"type": "message", "id": format!("p{i}"), "message": {"role": role(i), "content": [{"type": "text", "text": format!("linha {i}")}]}});
        let kimi = |i: usize| if i % 2 == 0 {
            json!({"type": "context.append_message", "time": 1_796_205_700_000_u64 + i as u64, "message": {"id": format!("k{i}"), "role": "user",
                "origin": {"kind": "user"}, "content": [{"type": "text", "text": format!("linha {i}")}]}})
        } else {
            json!({"type": "context.append_loop_event", "time": 1_796_205_700_000_u64 + i as u64,
                "event": {"uuid": format!("k{i}"), "type": "content.part", "part": {"type": "text", "text": format!("linha {i}")}}})
        };
        let readers: [(Provider, &dyn Fn(usize) -> Value); 6] = [(Provider::Claude, &claude), (Provider::ClaudeHeadless, &claude),
            (Provider::OpenCode, &claude), (Provider::Codex, &codex), (Provider::Pi, &pi), (Provider::Kimi, &kimi)];
        for (provider, line) in readers {
            let dir = tempfile::tempdir().unwrap();
            let p = dir.path().join("k.jsonl");
            let text = |range: std::ops::Range<usize>| range.map(|i| format!("{}\n", line(i))).collect::<String>();
            std::fs::write(&p, text(0..6)).unwrap();
            let (shown, cursor) = history_tail(&p, provider);
            assert_eq!(shown.len(), 6, "{provider:?}");

            // Gravadas entre a leitura do histórico e a conexão.
            std::fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(text(6..9).as_bytes()).unwrap();
            let cut = complete_end(&p).unwrap();
            let sent = frame_ids(&backfill(&p, "k", provider, Some(&cursor), cut));
            let whole = frame_ids(&backfill(&p, "k", provider, Some("k:0"), cut));
            assert_eq!(whole.len(), 9, "{provider:?}");
            assert_eq!(sent, whole[5..], "{provider:?}");
            assert_eq!(shown, whole[..6], "{provider:?}");
        }
    }

    #[test]
    fn resuming_from_the_history_sends_the_held_pi_message_again_once_its_sibling_arrives() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k.jsonl");
        let said = |id: &str, role: &str, text: &str| serde_json::json!({"type": "message", "id": id, "message": {
            "role": role, "content": [{"type": "text", "text": text}]}});
        std::fs::write(&p, format!("{}\n{}\n", said("a0", "assistant", "pronto"), said("u1", "user", "ctx\npedido"))).unwrap();
        let (shown, cursor) = history_tail(&p, Provider::Pi);
        assert_eq!(shown, ["a0", "u1"]);

        let sibling = serde_json::json!({"type": "custom_message", "id": "h1", "parentId": "u1", "customType": "claude-hook-context", "content": "ctx"});
        std::fs::OpenOptions::new().append(true).open(&p).unwrap()
            .write_all(format!("{sibling}\n{}\n", said("a2", "assistant", "feito")).as_bytes()).unwrap();
        let frames = backfill(&p, "k", Provider::Pi, Some(&cursor), complete_end(&p).unwrap());
        assert_eq!(frame_ids(&frames), ["u1", "a2"]);
        let held = String::from_utf8(frames[0].to_vec()).unwrap();
        assert!(held.contains("\"text\":\"pedido\""), "volta sem o contexto do hook: {held}");
    }

    #[test]
    fn resuming_from_the_history_drops_the_copy_of_a_message_from_an_earlier_turn() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k.jsonl");
        let said = |id: &str, second: usize, text: &str| serde_json::json!({"type": "user", "uuid": id, "timestamp": format!("2026-10-02T10:00:{second:02}.000Z"),
            "message": {"role": "user", "content": [{"type": "text", "text": text}]}});
        let ended = serde_json::json!({"type": "system", "subtype": "turn_duration", "uuid": "end", "timestamp": "2026-10-02T10:00:05.000Z", "durationMs": 1000});
        for silent in [0, BACKFILL_LINES + 1] {
            std::fs::write(&p, format!("{}\n{ended}\n{}\n", said("u0", 0, "antes"), said("u1", 10, "depois"))).unwrap();
            let (_, cursor) = history_tail(&p, Provider::Claude);
            let added = "{\"type\":\"progress\"}\n".repeat(silent) + &format!("{}\n", said("copy", 0, "antes"));
            std::fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(added.as_bytes()).unwrap();
            assert_eq!(frame_ids(&backfill(&p, "k", Provider::Claude, Some(&cursor), complete_end(&p).unwrap())), ["u1"], "{silent} linhas depois do cursor");
        }
    }

    #[test]
    fn the_history_that_ends_in_a_pi_hook_context_resumes_at_its_message() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k.jsonl");
        let message = serde_json::json!({"type": "message", "id": "u1", "message": {"role": "user", "content": [{"type": "text", "text": "ctx\npedido"}]}});
        let context = serde_json::json!({"type": "custom_message", "id": "h1", "parentId": "u1", "customType": "claude-hook-context", "content": "ctx"});
        std::fs::write(&p, format!("{message}\n{context}\n")).unwrap();
        let (shown, cursor) = history_tail(&p, Provider::Pi);
        assert_eq!((shown, cursor.as_str()), (vec!["u1".to_owned()], "k:0"));
        assert_eq!(frame_ids(&backfill(&p, "k", Provider::Pi, Some(&cursor), complete_end(&p).unwrap())), ["u1"]);
    }

    #[test]
    fn backfill_honours_only_own_stem_inside_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        let offs = write(&p, 0..250, "");
        let cut = complete_end(&p).unwrap();
        let own = backfill(&p, "k", Provider::Claude, Some(&format!("k:{}", offs[245])), cut);
        assert_eq!(own.len(), 5);
        assert_eq!(first_line(&own[0]), format!("id: k:{}", offs[245]));
        let foreign = backfill(&p, "k", Provider::Claude, Some(&format!("outro:{}", offs[245])), cut);
        assert_eq!(foreign.len(), 200);
        assert_eq!(first_line(&foreign[0]), format!("id: k:{}", offs[50]));
        // Cursor além do arquivo = transcript encolheu: o aparelho recomeça (`reset`) antes da cauda.
        let shrunk = backfill(&p, "k", Provider::Claude, Some("k:999999999"), cut);
        assert_eq!((shrunk.len(), first_line(&shrunk[0])), (201, "event: reset".to_owned()));
        assert_eq!(backfill(&p, "k", Provider::Claude, None, offs[10]).len(), 0, "cauda começa depois do corte");
    }

    fn live_messages(provider: Provider) -> usize {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        write(&p, 0..10, "");
        let mut st = TailState {
            path: p.clone(),
            key: "k".into(),
            provider,
            generation: 1,
            pos: None,
            parser: LineParser::new(provider),
            pending: None,
            transfer:None,
        };
        st.cut().unwrap();
        // A regravação do `--resume`: as mesmas linhas com uuid novo e o relógio original.
        let original = std::fs::read_to_string(&p).unwrap();
        let rewritten = original.replace("\"uuid\":\"u", "\"uuid\":\"r");
        std::fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(rewritten.as_bytes()).unwrap();
        let (tx, mut rx) = broadcast::channel(64);
        st.poll(&tx);
        let mut n = 0;
        while let Ok(Out::Tail(..)) = rx.try_recv() {
            n += 1;
        }
        n
    }

    #[test]
    fn panicking_line_is_skipped_and_reading_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        write(&p, 0..1, "");
        let peer = "{\"type\":\"user\",\"uuid\":\"p\",\"message\":{\"role\":\"user\",\"content\":\"x\"},\"origin\":{\"kind\":\"peer\",\"verifiedPeerPid\":1,\"body\":\"oi\"}}\n";
        std::fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(peer.as_bytes()).unwrap();
        write(&p, 1..2, "");
        let mut parser = LineParser::new(Provider::Claude).with_peer_resolver(|_| panic!("resolvedor quebrado"));
        let (frames, end) = read_frames(&p, 0, None, &mut parser, "k").unwrap();
        assert_eq!(frames.len(), 2, "as linhas em volta da que caiu saem");
        assert_eq!(end, std::fs::metadata(&p).unwrap().len());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_transcript_never_restarts_the_shared_reader_from_zero() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        write(&p, 0..10, "");
        let end = std::fs::metadata(&p).unwrap().len();
        let mode = |m: u32| std::fs::set_permissions(&p, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o000);
        if File::open(&p).is_ok() {
            return; // root lê mesmo sem permissão
        }
        assert!(complete_end(&p).is_err());
        assert!(tail_offset(&p, 2).is_err());
        assert!(backfill(&p, "k", Provider::Claude, None, end).is_empty());
        let mut st = TailState {
            path: p.clone(),
            key: "k".into(),
            provider: Provider::Claude,
            generation: 1,
            pos: None,
            parser: LineParser::new(Provider::Claude),
            pending: None,
            transfer:None,
        };
        let (tx, mut rx) = broadcast::channel(64);
        st.poll(&tx);
        assert!(st.cut().is_err());
        assert_eq!(st.pos, None, "erro passageiro não vira posição 0");
        mode(0o644);
        st.poll(&tx);
        assert_eq!(st.pos, Some(end));
        st.poll(&tx);
        assert!(rx.try_recv().is_err(), "nada da conversa é reenviado ao vivo");
    }

    /// O FSEvents (macOS) entrega com atraso as escritas anteriores à assinatura; sem o dreno, elas
    /// passariam pela escrita que o teste espera.
    async fn drain(wake: &Notify) {
        while tokio::time::timeout(Duration::from_secs(1), wake.notified()).await.is_ok() {}
    }

    #[tokio::test]
    async fn reading_the_transcript_does_not_wake_its_reader() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        write(&p, 0..3, "");
        let watchers = Watchers::default();
        let wake = Arc::new(Notify::new());
        assert!(watchers.subscribe(&p, &wake));
        drain(&wake).await;
        std::fs::read(&p).unwrap();
        let quiet = tokio::time::timeout(Duration::from_millis(300), wake.notified()).await;
        assert!(quiet.is_err(), "abrir e ler o arquivo acordou o leitor");
        write(&p, 3..4, "");
        tokio::time::timeout(Duration::from_secs(2), wake.notified()).await.expect("escrita acorda o leitor");
    }

    #[tokio::test]
    async fn shared_watcher_routes_by_dir_and_drops_when_last_subscriber_leaves() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let file_a = dir_a.path().join("a.jsonl");
        let sibling_a = dir_a.path().join("sibling.jsonl");
        let file_b = dir_b.path().join("b.jsonl");
        write(&file_a, 0..1, "");
        write(&sibling_a, 0..1, "");
        write(&file_b, 0..1, "");

        let watchers = Watchers::default();
        assert!(!watchers.has_watcher());
        let wake_a = Arc::new(Notify::new());
        let wake_b = Arc::new(Notify::new());
        assert!(watchers.subscribe(&file_a, &wake_a));
        assert!(watchers.subscribe(&file_b, &wake_b));
        assert!(watchers.has_watcher());
        assert_eq!(watchers.watched_dir_count(), 2);

        // Escrita em arquivo irmão não acorda `a`, escrita em `b` só acorda `b`.
        drain(&wake_a).await;
        drain(&wake_b).await;
        write(&sibling_a, 1..2, "");
        assert!(tokio::time::timeout(Duration::from_millis(200), wake_a.notified()).await.is_err());

        write(&file_b, 1..2, "");
        tokio::time::timeout(Duration::from_secs(2), wake_b.notified()).await.expect("escrita em b acorda b");
        assert!(tokio::time::timeout(Duration::from_millis(200), wake_a.notified()).await.is_err());

        watchers.unsubscribe(&file_a, &wake_a);
        assert_eq!(watchers.watched_dir_count(), 1);
        assert!(watchers.has_watcher());

        watchers.unsubscribe(&file_b, &wake_b);
        assert_eq!(watchers.watched_dir_count(), 0);
        assert!(!watchers.has_watcher(), "último assinante solta o watcher compartilhado");

        // Re-subscrição após queda total recria o watcher e volta a entregar eventos.
        assert!(watchers.subscribe(&file_a, &wake_a));
        assert!(watchers.has_watcher());
        write(&file_a, 1..2, "");
        tokio::time::timeout(Duration::from_secs(2), wake_a.notified()).await.expect("watcher recriado entrega escrita");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shared_watcher_deduplicates_canonical_and_symlink_dir_and_keeps_survivor_alive() {
        let dir = tempfile::tempdir().unwrap();
        let real_dir = dir.path().join("real");
        let link_dir = dir.path().join("link");
        std::fs::create_dir_all(&real_dir).unwrap();
        std::os::unix::fs::symlink(&real_dir, &link_dir).unwrap();
        let file_a = real_dir.join("a.jsonl");
        let file_b_via_link = link_dir.join("b.jsonl");
        let file_b_real = real_dir.join("b.jsonl");
        write(&file_a, 0..1, "");
        write(&file_b_real, 0..1, "");

        let watchers = Watchers::default();
        let wake_a = Arc::new(Notify::new());
        let wake_b = Arc::new(Notify::new());
        assert!(watchers.subscribe(&file_a, &wake_a));
        assert!(watchers.subscribe(&file_b_via_link, &wake_b));
        assert_eq!(watchers.watched_dir_count(), 1, "mesma pasta física via caminho real e symlink usa um único watch");

        drain(&wake_a).await;
        drain(&wake_b).await;

        // Escrita via caminho real acorda quem assinou pelo symlink.
        write(&file_b_real, 1..2, "");
        tokio::time::timeout(Duration::from_secs(2), wake_b.notified()).await.expect("assinante via symlink acorda");

        // Sair o assinante do caminho real NÃO dá unwatch na pasta física enquanto o do symlink vive.
        watchers.unsubscribe(&file_a, &wake_a);
        assert_eq!(watchers.watched_dir_count(), 1);
        write(&file_b_real, 2..3, "");
        tokio::time::timeout(Duration::from_secs(2), wake_b.notified()).await.expect("assinante via symlink continua vivo após saída do outro");

        // Mesmo se o symlink for removido antes do unsubscribe, a limpeza acha a entrada e solta o watcher.
        std::fs::remove_file(&link_dir).unwrap();
        watchers.unsubscribe(&file_b_via_link, &wake_b);
        assert_eq!(watchers.watched_dir_count(), 0);
        assert!(!watchers.has_watcher());
    }

    #[test]
    fn shared_tail_drops_resume_rewrite_of_lines_before_the_cut() {
        assert_eq!(live_messages(Provider::Claude), 0);
        assert_eq!(live_messages(Provider::ClaudeHeadless), 0);
    }

    #[test]
    fn antigravity_tail_seeds_pending_calls_across_cut_and_backfill() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("transcript_full.jsonl");
        let planner = serde_json::json!({
            "step_index": 40,
            "type": "PLANNER_RESPONSE",
            "status": "DONE",
            "tool_calls": [
                {"name": "run_command", "args": {"CommandLine": "echo 1"}},
                {"name": "run_command", "args": {"CommandLine": "echo 2"}},
                {"name": "run_command", "args": {"CommandLine": "echo 3"}}
            ]
        });
        let g1 = serde_json::json!({"step_index": 41, "type": "GENERIC", "status": "DONE", "content": "um"});
        let g2 = serde_json::json!({"step_index": 42, "type": "GENERIC", "status": "DONE", "content": "dois"});
        let g3 = serde_json::json!({"step_index": 43, "type": "GENERIC", "status": "DONE", "content": "tres"});

        let first_two = format!("{planner}\n{g1}\n");
        std::fs::write(&p, &first_two).unwrap();
        let resume_at = first_two.len() as u64;

        let mut st = TailState {
            path: p.clone(),
            key: "k".into(),
            provider: Provider::Antigravity,
            generation: 1,
            pos: None,
            parser: LineParser::new(Provider::Antigravity).with_path(&p),
            pending: None,
            transfer: None,
        };
        let cut = st.cut().unwrap();
        assert_eq!(cut, resume_at);

        // Chegam g2 e g3 depois do corte: o parser semeado pareia ambos sem "Resultado sem chamada".
        std::fs::OpenOptions::new().append(true).open(&p).unwrap()
            .write_all(format!("{g2}\n{g3}\n").as_bytes()).unwrap();
        let (tx, mut rx) = broadcast::channel(16);
        assert!(st.poll(&tx));
        let mut live = Vec::new();
        while let Ok(Out::Tail(_, bytes)) = rx.try_recv() {
            live.push(String::from_utf8(bytes.to_vec()).unwrap());
        }
        assert_eq!(live.len(), 2);
        assert!(live[0].contains("\"tool_use_id\":\"agy:40:1\""), "{}", live[0]);
        assert!(live[1].contains("\"tool_use_id\":\"agy:40:2\""), "{}", live[1]);

        // Backfill retomando exatamente em `resume_at` também semeia o PLANNER_RESPONSE anterior.
        let end = std::fs::metadata(&p).unwrap().len();
        let frames = backfill(&p, "k", Provider::Antigravity, Some(&format!("k:{resume_at}")), end);
        assert_eq!(frames.len(), 2);
        let f0 = String::from_utf8(frames[0].to_vec()).unwrap();
        let f1 = String::from_utf8(frames[1].to_vec()).unwrap();
        assert!(f0.contains("\"tool_use_id\":\"agy:40:1\""), "{f0}");
        assert!(f1.contains("\"tool_use_id\":\"agy:40:2\""), "{f1}");
    }

    #[test]
    fn committed_frames_skip_user_messages_and_cli_notes() {
        let frame = tail_frame("assistant_msg", "**Pronto**, terminei.");
        assert_eq!(crate::state::preview::committed_from_frame(&frame).as_deref(), Some("Pronto, terminei."));
        assert_eq!(crate::state::preview::committed_from_frame(&tail_frame("user_msg", "oi")), None);
        assert_eq!(crate::state::preview::committed_from_frame(&tail_frame("thinking", "raciocínio")), None);
        let update = sse_frame("message", &serde_json::json!({"kind": "thinking", "id": "u", "text": "Publicado.",
            "progress_update": true}).to_string(), Some("k:3"));
        assert_eq!(crate::state::preview::committed_from_frame(&update).as_deref(), Some("Publicado."));
        // O aviso da CLI sai depois da resposta, no mesmo formato: não pode tomar o lugar dela.
        let note = sse_frame("message", &serde_json::json!({"kind": "assistant_msg", "id": "retry-ok:u1",
            "text": "⚙️ A API voltou na 3ª tentativa"}).to_string(), Some("k:2"));
        assert_eq!(crate::state::preview::committed_from_frame(&note), None);
    }

    fn tail_frame(kind: &str, text: &str) -> bytes::Bytes {
        let data = serde_json::json!({"kind": kind, "id": "x", "text": text}).to_string();
        sse_frame("message", &data, Some("k:1"))
    }
}
