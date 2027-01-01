//! A aparência do Assistente (`hangar-assistant-look`): as rotas `/api/assistant/look*`, já conferidas como do dono por
//! `http::route`, e o observador da pasta, que leva o `look_rev` à lista sem passar pelo banco.
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hangar_assistant::Error;
use hangar_assistant_look::{CHARACTER_MEDIA, ImageName, LookError, LookStore, MAX_IMAGE_BYTES, Patch, ready_character};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{Notify, watch};

use super::http::{body, failure};
use crate::routes::AppState;

/// O editor pode gravar em mais de um passo: espera o arquivo assentar antes de ler.
const SETTLE: Duration = Duration::from_millis(100);
/// Sem observador, ou depois de uma leitura com falha, a pasta é relida neste ritmo, que ainda troca a tela do outro aparelho na hora.
const UNWATCHED: Duration = Duration::from_secs(2);

/// O `LookStore::stamp` a cada mudança na pasta; `None` até a primeira leitura. A tarefa vive enquanto ele viver.
pub(crate) struct Feed {
    revs: watch::Receiver<Option<String>>,
    _follow: crate::AbortOnDrop,
}

impl Feed {
    pub(crate) fn start(hangar_dir: &Path) -> Self {
        let (changes, revs) = watch::channel(None);
        Self { revs, _follow: crate::AbortOnDrop(tokio::spawn(follow(LookStore::new(hangar_dir), changes))) }
    }

    pub(crate) fn revs(&self) -> watch::Receiver<Option<String>> {
        self.revs.clone()
    }
}

/// `rest`: o caminho depois de `/api/assistant/look`.
pub(super) async fn handle(st: &Arc<AppState>, rest: &str, req: Request) -> Response {
    route(LookStore::new(&st.hangar_dir), rest, req).await.unwrap_or_else(|error| failure(&error))
}

async fn route(store: LookStore, rest: &str, req: Request) -> Result<Response, Error> {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    let value = match (method.as_str(), parts.as_slice()) {
        ("GET", []) => json!(run(store, LookStore::view).await?),
        ("PATCH", []) => {
            let patch: Patch = body(req).await?;
            json!(run(store, move |store| store.patch(patch, None)).await?)
        }
        ("POST", ["undo"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Undo {
                id: String,
            }
            let Undo { id } = body(req).await?;
            json!(run(store, move |store| store.undo(&id)).await?)
        }
        ("POST", ["restore"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Restore {
                rev: String,
            }
            let Restore { rev } = body(req).await?;
            json!(run(store, move |store| store.use_last_good(&rev)).await?)
        }
        ("GET", ["personality"]) => json!(run(store, LookStore::personality).await?),
        ("PUT", ["personality"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Save {
                rev: String,
                text: String,
            }
            let Save { rev, text } = body(req).await?;
            json!(run(store, move |store| store.save_personality(&text, &rev)).await?)
        }
        ("POST", ["images"]) => {
            let bytes = image_body(req).await?;
            json!({"file": run(store, move |store| store.add_image(bytes)).await?})
        }
        ("DELETE", ["images", name]) => {
            let name = image_name(name)?;
            json!(run(store, move |store| store.delete_image(&name)).await?)
        }
        ("GET" | "HEAD", ["images", name]) => {
            let name = image_name(name)?;
            let (file, path) = run(store, move |store| store.image(&name)).await?;
            return Ok(crate::workspace_routes::serve_open_file(tokio::fs::File::from_std(file), &path, &headers, false, None).await);
        }
        ("GET" | "HEAD", ["characters", id]) => {
            let bytes = ready_character(id).ok_or_else(|| Error::new(404, "look_character_missing", "Este personagem não tem desenho no servidor."))?;
            return Ok(drawing(&headers, bytes));
        }
        _ => return Err(Error::new(404, "not_found", "rota do Assistente desconhecida")),
    };
    Ok(hangar_core::http::json_response(StatusCode::OK, value))
}

async fn run<T: Send + 'static>(
    store: LookStore,
    work: impl FnOnce(&LookStore) -> Result<T, LookError> + Send + 'static,
) -> Result<T, Error> {
    super::blocking(move || work(&store).map_err(refusal)).await
}

fn refusal(error: LookError) -> Error {
    let (status, code) = match &error {
        LookError::Invalid(_) => (409, "look_invalid"),
        LookError::Changed => (409, "look_changed"),
        LookError::UndoMissing => (404, "look_undo_missing"),
        LookError::ImageMissing => (404, "look_image_missing"),
        LookError::ImageUnsupported => (415, "look_image_unsupported"),
        LookError::ImageTooLarge => (413, "look_image_too_large"),
        LookError::ImageDimensions => (413, "look_image_dimensions"),
        LookError::PersonalityTooLong => (400, "look_personality_too_long"),
        LookError::Io(cause) => {
            tracing::warn!(code = "look_storage_failed", error = %cause, "a pasta da aparência do Assistente não pôde ser lida ou gravada");
            (503, "look_unavailable")
        }
    };
    Error::new(status, code, error.to_string())
}

async fn image_body(req: Request) -> Result<Vec<u8>, Error> {
    if crate::http_body_limit::precheck_with_limit(req.headers(), MAX_IMAGE_BYTES).is_some() {
        crate::routes::drain(req.into_body());
        return Err(refusal(LookError::ImageTooLarge));
    }
    match axum::body::to_bytes(req.into_body(), MAX_IMAGE_BYTES).await {
        Ok(bytes) => Ok(bytes.into()),
        Err(error) if crate::http_body_limit::is_limit(&error) => Err(refusal(LookError::ImageTooLarge)),
        Err(_) => Err(Error::invalid("a imagem não chegou inteira")),
    }
}

fn image_name(raw: &str) -> Result<ImageName, Error> {
    percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .ok()
        .and_then(|name| ImageName::parse(&name))
        .ok_or_else(|| Error::new(400, "look_image_name", "Nome de imagem inválido."))
}

fn drawing(headers: &HeaderMap, bytes: &'static [u8]) -> Response {
    let etag = format!("\"{}\"", hangar_core::ids::sha256_hex(bytes));
    let mut response = if headers.get(header::IF_NONE_MATCH).is_some_and(|seen| seen == etag.as_str()) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        ([(header::CONTENT_TYPE, CHARACTER_MEDIA)], Body::from(bytes)).into_response()
    };
    let out = response.headers_mut();
    if let Ok(etag) = HeaderValue::from_str(&etag) {
        out.insert(header::ETAG, etag);
    }
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    out.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}

/// O observador é refeito a cada volta e armado antes da leitura: a pasta apagada leva o dela junto, e a mudança no meio
/// da troca entra na leitura.
async fn follow(store: LookStore, revs: watch::Sender<Option<String>>) {
    let wake = Arc::new(Notify::new());
    loop {
        let (at, waker) = (store.clone(), wake.clone());
        // O observador vive até a volta seguinte; `None` também quando a leitura falhou, que nenhum evento repetiria.
        let watcher = match tokio::task::spawn_blocking(move || (arm(&at, waker), at.stamp())).await {
            Ok((watcher, stamp)) => {
                let watcher = watcher.inspect_err(|error| warn("look_watch_failed", error)).ok();
                match stamp {
                    Ok(stamp) => {
                        revs.send_replace(Some(stamp));
                        watcher
                    }
                    Err(error) => {
                        warn("look_read_failed", &error);
                        None
                    }
                }
            }
            Err(error) => {
                warn("look_read_failed", &error);
                None
            }
        };
        if watcher.is_some() {
            wake.notified().await;
            tokio::time::sleep(SETTLE).await;
        } else {
            tokio::time::sleep(UNWATCHED).await;
        }
    }
}

/// As pastas, e não os arquivos: o editor que grava por troca deixa outro arquivo no lugar.
fn arm(store: &LookStore, wake: Arc<Notify>) -> notify::Result<RecommendedWatcher> {
    let (folders, known) = (store.watched_folders()?, store.clone());
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        // O notify assina abrir e fechar, e a leitura grava a cópia e a trava na mesma pasta: sem o filtro ela se acordaria sem fim.
        let wakes = event.map_or(true, |event| {
            !event.kind.is_access() && (event.need_rescan() || event.paths.iter().any(|path| known.affects_stamp(path)))
        });
        if wakes {
            wake.notify_one();
        }
    })?;
    for folder in &folders {
        watcher.watch(folder, RecursiveMode::NonRecursive)?;
    }
    Ok(watcher)
}

fn warn(code: &'static str, error: &(dyn std::error::Error + 'static)) {
    if crate::warn_limit::allow(None, code) {
        tracing::warn!(code, error, "a aparência do Assistente não pôde ser seguida; vale a última lida");
    }
}
