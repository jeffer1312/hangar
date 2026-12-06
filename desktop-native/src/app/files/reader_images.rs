//! Imagens do documento resolvidas contra sua pasta, sem expor o token a terceiros.
use super::*;
use std::path::Path;

type LoadedImage = Arc<std::sync::Mutex<Option<Result<Arc<RenderImage>, gpui_kit::ImageCacheError>>>>;

/// Teto em bytes das imagens decodificadas de um documento aberto no leitor.
const BUDGET: usize = 32 * 1024 * 1024;
const ERROR_BYTES: usize = 1024;
/// O leitor pede cada imagem desenhada a cada desenho: a pedida há menos que isso está na tela e não sai, senão
/// o próximo desenho a buscaria de novo e expulsaria outra, sem fim.
const IN_USE: Duration = Duration::from_secs(2);

struct Entry {
    loaded: LoadedImage,
    bytes: usize,
    touched: u64,
    drawn: Instant,
}

#[derive(Default)]
struct State {
    entries: HashMap<String, Entry>,
    bytes: usize,
    tick: u64,
    evicted: Vec<Arc<RenderImage>>,
}

#[derive(Clone)]
pub(super) struct ReaderImages {
    cache: Arc<std::sync::Mutex<State>>,
    budget: usize,
    in_use: Duration,
    /// Uma poda agendada por documento: sem isso, cada imagem acima do teto abriria a sua cadeia de podas.
    trim_pending: Arc<std::sync::atomic::AtomicBool>,
    // O servidor tem 8 vagas de leitura e recusa o excedente na hora; a falha ficaria guardada no cache.
    fetches: Arc<tokio::sync::Semaphore>,
}

impl Default for ReaderImages {
    fn default() -> Self { Self::with_budget(BUDGET, IN_USE) }
}

impl ReaderImages {
    fn with_budget(budget: usize, in_use: Duration) -> Self {
        Self { cache: Arc::default(), budget, in_use, trim_pending: Arc::default(), fetches: Arc::new(tokio::sync::Semaphore::new(4)) }
    }

    /// Expulsa as menos recentes até caber no teto, poupando `keep` e as desenhadas há menos de `in_use`. Diz se ainda
    /// passou do teto (só por imagens na tela).
    fn evict(state: &mut State, budget: usize, in_use: Duration, keep: Option<&str>) -> bool {
        while state.bytes > budget {
            let Some(victim) = state.entries.iter()
                .filter(|(k, e)| Some(k.as_str()) != keep && e.bytes > 0 && e.drawn.elapsed() >= in_use)
                .min_by_key(|(_, e)| e.touched)
                .map(|(k, _)| k.clone()) else { return true };
            if let Some(old) = state.entries.remove(&victim) {
                state.bytes = state.bytes.saturating_sub(old.bytes);
                if let Ok(slot) = old.loaded.lock() && let Some(Ok(image)) = slot.as_ref() {
                    state.evicted.push(image.clone());
                }
            }
        }
        false
    }

    /// A poda de novo, depois que a proteção das imagens na tela venceu. Diz se ainda passou do teto: quem chama agenda
    /// outra para depois de `in_use`.
    pub fn trim(&self) -> bool {
        self.trim_pending.store(false, std::sync::atomic::Ordering::SeqCst);
        self.cache.lock().is_ok_and(|mut state| Self::evict(&mut state, self.budget, self.in_use, None))
    }

    /// Reserva a vez de agendar a poda; `false` quando já há uma agendada.
    pub fn claim_trim(&self) -> bool { !self.trim_pending.swap(true, std::sync::atomic::Ordering::SeqCst) }

    pub fn in_use(&self) -> Duration { self.in_use }

    /// Diz se o cache ficou acima do teto por imagens na tela: quem chama agenda um `trim` para depois de `in_use`.
    fn finish(state: &std::sync::Mutex<State>, budget: usize, in_use: Duration, key: &str, target: &LoadedImage,
        result: Result<Arc<RenderImage>, gpui_kit::ImageCacheError>) -> bool {
        let cost = match &result {
            Ok(image) => crate::media::image_bytes(image),
            Err(_) => ERROR_BYTES,
        };
        if let Ok(mut slot) = target.lock() { *slot = Some(result); }
        let Ok(mut guard) = state.lock() else { return false };
        let state = &mut *guard;
        let Some(entry) = state.entries.get_mut(key) else {
            // A entrada já saiu do cache (ex.: aba fechada ou evicted): devolve a imagem para o atlas soltar.
            if let Ok(mut slot) = target.lock() && let Some(Ok(image)) = slot.take() { state.evicted.push(image); }
            return false;
        };
        if !Arc::ptr_eq(&entry.loaded, target) { return false; }
        state.bytes = state.bytes.saturating_sub(entry.bytes).saturating_add(cost);
        entry.bytes = cost;
        state.tick += 1;
        entry.touched = state.tick;
        Self::evict(state, budget, in_use, Some(key))
    }

    fn read_local(root: &Path, path: &str) -> Result<Vec<u8>, String> {
        use std::io::Read;
        let opened = hangar_workspace::files::open_root_file(root, path).map_err(|error| error.detail.to_string())?;
        let mut bytes = Vec::new();
        opened.file.take(64 * 1024 * 1024 + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
        if bytes.len() > 64 * 1024 * 1024 { return Err(tr(UNREADABLE_PICTURE)); }
        Ok(bytes)
    }

    pub fn mapper(&self, document: String, external: bool, root: Option<PathBuf>, api: Option<Api>, name: String,
        runtime: Arc<Runtime>, tx: async_channel::Sender<Envelope>, connection: u64, id: u64)
        -> impl Fn(&gpui_kit::SharedUri) -> Option<ImageSource> + Send + Sync + 'static {
        let (cache, budget, in_use, fetches, pending) = (self.cache.clone(), self.budget, self.in_use, self.fetches.clone(), self.trim_pending.clone());
        move |uri| {
            let (path, source) = match url::Url::parse(uri).ok().filter(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some()) {
                Some(url) => (url.to_string(), Source::Remote(url.to_string())),
                None => {
                    let path = link_target(&document, uri)?;
                    (path.clone(), if external { Source::Cited(path) } else { Source::Workspace(path) })
                }
            };
            // A aba sobrevive à troca de conexão, e a raiz local pode mudar com ela.
            let key = match (&source, &root) {
                (Source::Remote(_), _) => path,
                (Source::Workspace(_), Some(root)) => format!("{connection}\0{}\0{path}", root.display()),
                _ => format!("{connection}\0{name}\0{path}"),
            };
            let mut state = cache.lock().ok()?;
            state.tick += 1;
            let tick = state.tick;
            let loaded = if let Some(entry) = state.entries.get_mut(&key) {
                entry.touched = tick;
                entry.drawn = Instant::now();
                entry.loaded.clone()
            } else {
                let loaded: LoadedImage = Arc::default();
                let (target, cache_ref, key_owned, tx, api, name, fetches, pending) =
                    (loaded.clone(), cache.clone(), key.clone(), tx.clone(), api.clone(), name.clone(), fetches.clone(), pending.clone());
                let local = root.clone().filter(|_| matches!(source, Source::Workspace(_)));
                runtime.spawn(async move {
                    let bytes = match (local, source) {
                        (Some(root), Source::Workspace(path)) => tokio::task::spawn_blocking(move || Self::read_local(&root, &path))
                            .await.unwrap_or_else(|_| Err(tr(UNREADABLE_PICTURE))),
                        (_, source) => match api {
                            Some(api) => {
                                let _slot = fetches.acquire_owned().await;
                                api.fetch(&name, &source).await.map_err(|error| file_failure(&error))
                            }
                            None => Err(tr(UNREADABLE_PICTURE)),
                        },
                    };
                    let result = match bytes {
                        Ok(bytes) => tokio::task::spawn_blocking(move || crate::media::decode(&bytes, PICTURE_SIDE, PICTURE_SIDE, None))
                            .await.ok().flatten().ok_or_else(|| tr(UNREADABLE_PICTURE)),
                        Err(error) => Err(error),
                    }.map_err(|error| gpui_kit::ImageCacheError::Io(Arc::new(std::io::Error::other(error))));
                    let over = Self::finish(&cache_ref, budget, in_use, &key_owned, &target, result);
                    let schedule_trim = over && !pending.swap(true, std::sync::atomic::Ordering::SeqCst);
                    let _ = tx.send(Envelope { connection, selection: None, payload: Payload::FileView(FileReply::ReaderImageReady(id)) }).await;
                    if schedule_trim {
                        tokio::time::sleep(in_use).await;
                        let _ = tx.send(Envelope { connection, selection: None, payload: Payload::FileView(FileReply::ReaderImagesTrim(id)) }).await;
                    }
                });
                state.entries.insert(key, Entry { loaded: loaded.clone(), bytes: 0, touched: tick, drawn: Instant::now() });
                loaded
            };
            Some(ImageSource::Custom(Arc::new(move |_, _| loaded.lock().ok().and_then(|loaded| loaded.clone()))))
        }
    }

    pub fn drop_evicted(&self, window: &mut Window, cx: &mut App) {
        let evicted = match self.cache.lock() {
            Ok(mut state) => std::mem::take(&mut state.evicted),
            Err(_) => return,
        };
        for image in evicted { cx.drop_image(image, Some(window)); }
    }

    pub fn release(&self, window: &mut Window, cx: &mut App) {
        let (entries, evicted) = match self.cache.lock() {
            Ok(mut state) => {
                state.bytes = 0;
                (state.entries.drain().map(|(_, e)| e.loaded).collect::<Vec<_>>(), std::mem::take(&mut state.evicted))
            }
            Err(_) => return,
        };
        for loaded in entries {
            if let Ok(loaded) = loaded.lock() && let Some(Ok(image)) = loaded.as_ref() {
                cx.drop_image(image.clone(), Some(window));
            }
        }
        for image in evicted { cx.drop_image(image, Some(window)); }
    }
}

#[cfg(test)]
mod tests {
    use super::ReaderImages;

    #[test]
    fn local_mapper_completes_the_custom_loader_and_notifies_success_and_failure() {
        use super::*;
        let root = std::env::temp_dir().join(format!("hangar-reader-loader-{}", std::process::id()));
        std::fs::create_dir_all(root.join("docs/assets")).unwrap();
        image::RgbaImage::new(2, 2).save(root.join("docs/assets/image.png")).unwrap();
        let images = ReaderImages::default();
        let runtime = Arc::new(Runtime::new().unwrap());
        let (tx, rx) = async_channel::unbounded();
        let mapper = images.mapper("docs/guide.md".into(), false, Some(root.clone()), None, "fixture".into(), runtime.clone(), tx, 3, 41);
        for (uri, path, succeeds) in [("assets/image.png", "docs/assets/image.png", true), ("assets/missing.png", "docs/assets/missing.png", false)] {
            assert!(matches!(mapper(&uri.into()), Some(ImageSource::Custom(_))));
            let envelope = runtime.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await.unwrap().unwrap() });
            assert_eq!(envelope.connection, 3);
            assert!(matches!(envelope.payload, Payload::FileView(FileReply::ReaderImageReady(41))));
            let cache = images.cache.lock().unwrap();
            let loaded = cache.entries.iter().find(|(key, _)| key.ends_with(path)).unwrap().1.loaded.lock().unwrap();
            assert_eq!(loaded.as_ref().unwrap().is_ok(), succeeds);
        }
        drop(mapper);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn same_relative_image_under_another_root_is_read_again() {
        use super::*;
        let base = std::env::temp_dir().join(format!("hangar-reader-roots-{}", std::process::id()));
        let (first, second) = (base.join("first"), base.join("second"));
        std::fs::create_dir_all(first.join("docs")).unwrap();
        std::fs::create_dir_all(second.join("docs")).unwrap();
        image::RgbaImage::new(2, 2).save(first.join("docs/image.png")).unwrap();
        let images = ReaderImages::default();
        let runtime = Arc::new(Runtime::new().unwrap());
        let (tx, rx) = async_channel::unbounded();
        let wait = || runtime.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await });
        let mapper = images.mapper("docs/guide.md".into(), false, Some(first), None, "fixture".into(), runtime.clone(), tx.clone(), 3, 41);
        assert!(mapper(&"image.png".into()).is_some());
        assert!(wait().is_ok());
        let mapper = images.mapper("docs/guide.md".into(), false, Some(second), None, "fixture".into(), runtime.clone(), tx, 3, 41);
        assert!(mapper(&"image.png".into()).is_some());
        assert!(wait().is_ok(), "a imagem da raiz anterior não pode ser reaproveitada");
        drop(mapper);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn remote_workspace_images_stay_below_the_server_read_slots() {
        use super::*;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let runtime = Arc::new(Runtime::new().unwrap());
        let (active, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let address = listener.local_addr().unwrap();
        let (server_active, server_peak) = (active.clone(), peak.clone());
        runtime.spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let (active, peak) = (server_active.clone(), server_peak.clone());
                tokio::spawn(async move {
                    let mut stream = BufReader::new(stream);
                    loop {
                        let mut line = String::new();
                        if stream.read_line(&mut line).await.unwrap_or(0) == 0 { return; }
                        if line == "\r\n" { break; }
                    }
                    peak.fetch_max(active.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    active.fetch_sub(1, Ordering::SeqCst);
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                });
            }
        });
        let api = crate::api::Api::new(&format!("http://{address}"), "fixture-only").unwrap();
        let images = ReaderImages::default();
        let (tx, rx) = async_channel::unbounded();
        let mapper = images.mapper("docs/guide.md".into(), false, None, Some(api), "fixture".into(), runtime.clone(), tx, 3, 41);
        for index in 0..10 { assert!(mapper(&format!("img-{index}.png").into()).is_some()); }
        runtime.block_on(async {
            for _ in 0..10 { tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap(); }
        });
        let peak = peak.load(Ordering::SeqCst);
        // O cliente HTTP às vezes repete uma requisição: a folga entre 4 e 8 absorve isso.
        assert!(peak < 8, "o servidor tem 8 vagas de leitura e recusa o excedente na hora; pico {peak}");
    }

    #[test]
    fn budget_evicts_oldest_reader_images_and_queues_atlas_drop() {
        use super::*;
        let root = std::env::temp_dir().join(format!("hangar-reader-budget-{}", std::process::id()));
        std::fs::create_dir_all(root.join("docs")).unwrap();
        for name in ["a.png", "b.png", "c.png"] {
            image::RgbaImage::new(16, 16).save(root.join("docs").join(name)).unwrap(); // 1024 B RGBA cada
        }
        let images = ReaderImages::with_budget(2048, Duration::ZERO); // cabem 2 de 16×16, nenhuma na tela
        let runtime = Arc::new(Runtime::new().unwrap());
        let (tx, rx) = async_channel::unbounded();
        let mapper = images.mapper("docs/guide.md".into(), false, Some(root.clone()), None, "fixture".into(), runtime.clone(), tx, 1, 7);
        let wait = || runtime.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await.unwrap().unwrap() });
        assert!(mapper(&"a.png".into()).is_some()); wait();
        assert!(mapper(&"b.png".into()).is_some()); wait();
        // Acessa `a.png` de novo para ela ficar mais recente que `b.png`.
        assert!(mapper(&"a.png".into()).is_some());
        assert!(mapper(&"c.png".into()).is_some()); wait();
        let state = images.cache.lock().unwrap();
        assert!(state.bytes <= 2048);
        assert_eq!(state.entries.len(), 2);
        assert!(state.entries.keys().any(|k| k.ends_with("docs/a.png")));
        assert!(state.entries.keys().any(|k| k.ends_with("docs/c.png")));
        assert!(!state.entries.keys().any(|k| k.ends_with("docs/b.png")));
        assert_eq!(state.evicted.len(), 1);
        drop(state);
        drop(mapper);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn images_on_screen_stay_even_over_the_budget() {
        use super::*;
        let root = std::env::temp_dir().join(format!("hangar-reader-in-use-{}", std::process::id()));
        std::fs::create_dir_all(root.join("docs")).unwrap();
        for name in ["a.png", "b.png", "c.png"] {
            image::RgbaImage::new(16, 16).save(root.join("docs").join(name)).unwrap(); // 1024 B RGBA cada
        }
        // Teto de 2 imagens, mas as três foram pedidas pelo desenho agora: nenhuma sai, senão o próximo desenho a relê.
        let images = ReaderImages::with_budget(2048, Duration::from_secs(3600));
        let runtime = Arc::new(Runtime::new().unwrap());
        let (tx, rx) = async_channel::unbounded();
        let mapper = images.mapper("docs/guide.md".into(), false, Some(root.clone()), None, "fixture".into(), runtime.clone(), tx, 1, 7);
        let wait = || runtime.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await.unwrap().unwrap() });
        for name in ["a.png", "b.png", "c.png"] { assert!(mapper(&name.into()).is_some()); wait(); }
        let state = images.cache.lock().unwrap();
        assert_eq!(state.entries.len(), 3);
        assert!(state.evicted.is_empty());
        drop(state);
        assert!(!images.claim_trim(), "a carga acima do teto já agendou a poda: não abre outra");
        // A proteção venceu (nenhuma desenhada de novo): a poda agendada volta ao teto.
        ReaderImages { in_use: Duration::ZERO, ..images.clone() }.trim();
        let state = images.cache.lock().unwrap();
        assert!(state.bytes <= 2048);
        assert_eq!(state.entries.len(), 2);
        assert_eq!(state.evicted.len(), 1);
        drop(state);
        drop(mapper);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn relative_image_uses_document_directory_and_cannot_escape_root() {
        let root = std::env::temp_dir().join(format!("hangar-reader-images-{}", std::process::id()));
        std::fs::create_dir_all(root.join("docs/assets")).unwrap();
        std::fs::write(root.join("docs/assets/example image.png"), b"fixture").unwrap();
        let path = super::link_target("docs/guide.md", "assets/example%20image.png").unwrap();
        assert_eq!(ReaderImages::read_local(&root, &path).unwrap(), b"fixture");
        assert!(ReaderImages::read_local(&root, "../outside.png").is_err());
        assert!(super::link_target("docs/guide.md", "file:///etc/passwd").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
