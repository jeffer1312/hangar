//! O cofre de anexos e as rotas dele; a sessão vem da descoberta da lista do próprio Rust.
use super::{
    media,
    store::{UploadStore, project_key},
};
use crate::routes::AppState;
use axum::{
    extract::Request,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

pub struct Facts {
    pub cwd: PathBuf,
    pub session: String,
    /// A pasta do nome da sessão, só no Antigravity: a conversa nova do `agy` sem terminal recebe o anexo antes de o
    /// `agy acp` devolver a conversa, e ele fica nessa pasta.
    pub fallback: Option<Fallback>,
    /// A pasta `brain` do `agy` e a conversa atual da sessão (só Antigravity), para a imagem colada nele.
    pub agy: Option<(PathBuf, String)>,
    pub root: PathBuf,
    pub retention: i64,
    pub media: String,
}

/// Até onde, antes ou depois do primeiro passo da conversa, o anexo da pasta do nome ainda é dela. Fora disso ele é de
/// outra vida com o mesmo nome (sessão fechada e recriada) e não aparece.
const FALLBACK_WINDOW_S: f64 = 600.0;

#[derive(Clone)]
pub struct Fallback {
    pub name: String,
    /// O primeiro passo da conversa atual (segundos Unix).
    pub started: f64,
}

impl Fallback {
    fn covers(&self, modified: Option<f64>) -> bool {
        modified.is_some_and(|at| (at - self.started).abs() <= FALLBACK_WINDOW_S)
    }
}

fn modified_s(meta: &std::fs::Metadata) -> Option<f64> {
    meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs_f64())
}

fn transcript_started_s(path: &std::path::Path) -> Option<f64> {
    use std::io::{BufRead, BufReader, Read};
    if let Ok(file) = std::fs::File::open(path) {
        let mut reader = BufReader::new(file.take(8 * 1024));
        let mut line = String::new();
        for _ in 0..8 {
            line.clear();
            let Ok(read) = reader.read_line(&mut line) else { break };
            if read == 0 { break; }
            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                if let Some(ts) = value["time"].as_f64().filter(|n| n.is_finite() && *n > 0.0) {
                    return Some(if ts > 1e11 { ts / 1000.0 } else { ts });
                }
                if let Some(ts) = value["timestamp"].as_f64().filter(|n| n.is_finite() && *n > 0.0) {
                    return Some(if ts > 1e11 { ts / 1000.0 } else { ts });
                }
            }
        }
    }
    let at = std::fs::metadata(path).ok()?.created().ok()?;
    at.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs_f64())
}

fn response(value: Value, status: u16) -> Response {
    crate::session_write::json_response(StatusCode::from_u16(status).unwrap(), value)
}
pub(crate) fn failure(status: u16, code: &'static str, message: &str) -> Response {
    crate::diag::coded(
        crate::session_write::detail(
            StatusCode::from_u16(status).unwrap(),
            code,
            message,
            json!({}),
        ),
        code,
    )
}
/// O teto que a borda aplicou ao pedido: o nome do arquivo não diz se quem envia é convidado ou o Assistente.
#[derive(Clone, Copy)]
pub(crate) struct AppliedCap(pub u64);

pub(crate) fn applied_cap(req: &Request) -> u64 {
    req.extensions().get::<AppliedCap>().map_or(super::store::MAX_UPLOAD_BYTES, |cap| cap.0)
}

pub(crate) fn too_large(cap: u64) -> Response {
    if cap > super::store::MAX_UPLOAD_BYTES {
        failure(413, "erro_video_grande", "vídeo maior que 4 GiB")
    } else {
        failure(413, "erro_arquivo_grande", "arquivo maior que 100 MiB")
    }
}
pub(crate) fn storage_error(error: std::io::Error, upload: bool) -> Response {
    match error.kind() {
        std::io::ErrorKind::FileTooLarge => too_large(super::store::MAX_UPLOAD_BYTES),
        std::io::ErrorKind::InvalidInput if upload => failure(
            400,
            "erro_arquivo_vazio",
            "arquivo vazio ou caminho inválido",
        ),
        std::io::ErrorKind::NotFound => {
            failure(404, "erro_upload_inexistente", "arquivo não encontrado")
        }
        std::io::ErrorKind::InvalidInput | std::io::ErrorKind::PermissionDenied => {
            failure(400, "erro_arquivo_caminho", "caminho inválido")
        }
        _ => failure(
            503,
            "upload_storage_unavailable",
            "não foi possível acessar o cofre de anexos",
        ),
    }
}

pub(crate) fn tail(path: &str) -> Option<(&str, &str)> {
    path.strip_prefix("/api/sessions/")?.split_once('/')
}
pub fn matches(method: &Method, path: &str) -> bool {
    let Some((_, tail)) = tail(path) else {
        return false;
    };
    (*method == Method::POST && tail == "upload")
        || (*method == Method::GET && tail == "upload-media")
        || (matches!(*method, Method::GET | Method::HEAD)
            && (tail == "uploads"
                || tail
                    .strip_prefix("uploads/")
                    .is_some_and(|v| !v.is_empty() && !v.contains('/'))))
}

/// `runtime_config.get("upload_retention_days")`: o `runtime-config.json` vence, depois
/// `CP_UPLOAD_RETENTION_DAYS`, depois 30 dias.
pub fn retention_days(runtime: &Value, env: Option<&str>) -> i64 {
    let from_file = match &runtime["upload_retention_days"] {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    from_file.or_else(|| env?.trim().parse().ok()).unwrap_or(30)
}

/// Arquivo ausente vale o ambiente e o padrão; ilegível ou torto é erro, nunca os 30 dias: com a
/// retenção errada a poda apagaria anexos que a pessoa mandou guardar.
pub fn retention_from(read: std::io::Result<Vec<u8>>, env: Option<&str>) -> Result<i64, &'static str> {
    let runtime = match read {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| "upload_retention_config_invalid")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(_) => return Err("upload_retention_config_unreadable"),
    };
    Ok(retention_days(&runtime, env))
}

/// Sem retenção legível, nada expira nem é podado; a causa vai ao diário.
pub(crate) async fn retention(st: &AppState) -> i64 {
    let path = st.accounts.env.claude_base.join("runtime-config.json");
    let env = std::env::var("CP_UPLOAD_RETENTION_DAYS").ok();
    retention_from(tokio::fs::read(&path).await, env.as_deref()).unwrap_or_else(|code| {
        st.diag.report("rust.uploads_failed", "", code, "a retenção de anexos não pôde ser lida; nada é podado");
        0
    })
}

/// Sessão, pasta e configuração do cofre, pela descoberta da lista; o envio confere antes a troca
/// de conversa e solta, como o `_transfer_check`.
pub(super) async fn facts(
    st: &AppState,
    name: &str,
    filename: &str,
    writing: bool,
) -> Result<Facts, Box<Response>> {
    if writing
        && let Some(runtime) = st.state.runtime.get()
        && runtime.ingress().enter(name, st.write_gate_wait).await.is_err()
    {
        return Err(Box::new(crate::diag::coded(
            crate::session_write::json_response(StatusCode::CONFLICT, crate::session_write::busy_body()),
            "session_transfer_busy",
        )));
    }
    let info = match tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, st.side.locate.info(name)).await {
        Ok(Ok(info)) => info,
        _ => return Err(Box::new(failure(503, "upload_facts_unavailable", "dados da sessão indisponíveis"))),
    };
    let Some(info) = info else {
        return Err(Box::new(failure(404, "erro_sessao_inexistente", "sessão não encontrada")));
    };
    let Some(cwd) = info.cwd.filter(|c| c.is_absolute()) else {
        return Err(Box::new(failure(if writing { 409 } else { 404 }, "erro_cwd_indisponivel", "cwd da sessão indisponível")));
    };
    // Sessão sem transcript ainda cai no nome: anexo mandado nela fica para trás num rename.
    let session = if info.session_key.is_empty() { name.to_owned() } else { info.session_key };
    let transcript = info.jsonl.as_deref();
    let agy_transcript = (info.provider == "antigravity").then_some(transcript).flatten();
    let started = agy_transcript
        .and_then(hangar_antigravity::paths::conversation_started)
        .or_else(|| {
            (info.provider == "kimi")
                .then_some(transcript)
                .flatten()
                .and_then(transcript_started_s)
        });
    let fallback = started
        .filter(|_| session != name)
        .map(|started| Fallback { name: name.to_owned(), started });
    Ok(Facts {
        cwd,
        fallback,
        agy: agy_transcript.and_then(hangar_antigravity::paths::place_of_transcript),
        session,
        root: st.hangar_dir.join("uploads"),
        retention: retention(st).await,
        media: mime_guess::from_path(filename).first_or_octet_stream().to_string(),
    })
}

pub async fn public(st: Arc<AppState>, req: Request) -> Response {
    let Some((name, tail)) = tail(req.uri().path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (name, tail) = (name.to_owned(), tail.to_owned());
    let Ok(name) = percent_encoding::percent_decode_str(&name).decode_utf8() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    handle(&st, &name, &tail, req).await
}

async fn handle(st: &Arc<AppState>, name: &str, tail: &str, req: Request) -> Response {
    let query: HashMap<String, String> =
        form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
            .into_owned()
            .collect();
    let writing = tail == "upload";
    let filename = if writing {
        upload_name(&req, &query)
    } else {
        let raw = tail.strip_prefix("uploads/").unwrap_or_default();
        match percent_encoding::percent_decode_str(raw).decode_utf8() {
            Ok(v) => v.into_owned(),
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        }
    };
    // Só pelo id: a sessão do nome na URL pode ter sido renomeada enquanto o vídeo era processado.
    if tail == "upload-media" {
        let id = query.get("id").map(String::as_str).unwrap_or_default();
        return match st.upload_media.wait(id, media::WAIT_CAP).await {
            media::Waited::Done(m) => response(json!({"status":"done","frames":m.frames,"transcript":m.transcript}), 200),
            media::Waited::Pending => response(json!({"status":"pending"}), 200),
            media::Waited::Unknown => failure(404, "upload_media_unknown", "nenhuma mídia em processamento com esse id"),
        };
    }
    let facts = match facts(st, name, &filename, writing).await {
        Ok(f) => f,
        Err(r) => return *r,
    };
    execute(st, tail, req, facts, &filename, query).await
}

/// A verificação de identidade do cofre faz várias chamadas de sistema por arquivo e espera o disco:
/// roda fora do worker async.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> std::io::Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(std::io::Error::other)?
}

/// O cofre e a chave do projeto da sessão.
pub(super) fn vault(st: &AppState, facts: &Facts) -> Result<(UploadStore, String), Response> {
    let project = project_key(&facts.cwd).map_err(|e| storage_error(e, false))?;
    let store = UploadStore::new(&facts.root).map_err(|e| storage_error(e, false))?;
    Ok((store.with_naming(st.upload_naming.clone()), project))
}

/// O nome do arquivo enviado: `X-Filename`, senão `?name=`.
pub(crate) fn upload_name(req: &Request, query: &HashMap<String, String>) -> String {
    req.headers()
        .get("x-filename")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .or_else(|| query.get("name").cloned())
        .unwrap_or_default()
}

/// O teto do corpo que a borda do dono aplica: vídeo anexado a uma sessão tem o dele, o resto o comum.
pub(crate) fn body_cap(req: &Request) -> usize {
    let upload = *req.method() == Method::POST && tail(req.uri().path()).is_some_and(|(_, tail)| tail == "upload");
    if !upload { return crate::http_body_limit::MAX_BYTES; }
    let query = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
    usize::try_from(super::store::max_bytes(&upload_name(req, &query))).unwrap_or(usize::MAX)
}

/// O corpo do pedido como o fluxo que o cofre grava, com o tamanho declarado.
pub(crate) fn upload_body(req: Request) -> (Option<u64>, impl futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send + Unpin) {
    let length = req
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok());
    let stream = req
        .into_body()
        .into_data_stream()
        // O teto do corpo da borda (`edge_rules`) é o do arquivo (`body_cap`): estourar é 413, não falha do disco.
        .map(|item| item.map_err(|error| if crate::http_body_limit::is_limit(&error) {
            std::io::ErrorKind::FileTooLarge.into()
        } else {
            std::io::Error::other(error)
        }));
    (length, stream)
}

/// Publica o anexo na pasta `folder` do projeto e poda o projeto; falha da poda não custa o anexo que acabou de entrar.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn publish<S>(st: &AppState, store: &UploadStore, project: &str, folder: &str, retention: i64, filename: &str,
    cap: u64, length: Option<u64>, stream: S) -> Result<PathBuf, Response>
where S: futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send + Unpin {
    let path = store.publish(project, folder, filename, length, stream).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::FileTooLarge => too_large(cap),
        _ => storage_error(e, true),
    })?;
    let (store, project, now) = (store.clone(), project.to_owned(), (st.upload_naming.now)());
    if blocking(move || store.prune(&project, retention, now)).await.is_err() {
        tracing::warn!(code = "upload_prune_failed", "poda de anexos falhou após o upload");
    }
    Ok(path)
}

/// Áudio já enviado, por nome solto ou caminho absoluto do mesmo projeto (só o dono).
pub(super) async fn resolve_audio(store: &UploadStore, project: &str, facts: &Facts, filename: &str, allow_absolute: bool) -> Result<PathBuf, Response> {
    let (store, project, session, fallback, filename) =
        (store.clone(), project.to_owned(), facts.session.clone(), facts.fallback.clone(), filename.to_owned());
    blocking(move || match store.resolve_audio(&project, &session, &filename, allow_absolute) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let Some(fallback) = fallback else { return Err(error) };
            let path = store.resolve_audio(&project, &fallback.name, &filename, allow_absolute)?;
            if fallback.covers(modified_s(&std::fs::metadata(&path)?)) { Ok(path) } else { Err(error) }
        }
        other => other,
    }).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => failure(403, "erro_arquivo_caminho_convidado", "convidado só transcreve áudio da pasta da sessão"),
        _ => storage_error(e, false),
    })
}

async fn execute(
    st: &Arc<AppState>,
    tail: &str,
    req: Request,
    facts: Facts,
    filename: &str,
    query: HashMap<String, String>,
) -> Response {
    let (store, project) = match vault(st, &facts) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let now = st.upload_naming.now.clone();
    if tail == "upload" {
        let audio_only = match boolean(query.get("audio_only")) {
            Ok(value) => value,
            Err(()) => return response(json!({"detail":"valor booleano inválido"}), 422),
        };
        let media_later = match query.get("media").map(String::as_str) {
            None => false,
            Some("later") => true,
            Some(_) => return response(json!({"detail":"valor de media inválido"}), 422),
        };
        let cap = applied_cap(&req);
        // Envio desse tamanho encheria o disco das sessões; a sobra é a mesma da compactação.
        let declared = req.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
        if declared.is_some_and(|size| size > super::store::MAX_UPLOAD_BYTES
            && hangar_terminal_launch::free_mib(&st.hangar_dir).is_some_and(|free| free < (size >> 20) + media::DISK_MARGIN_MIB)) {
            crate::routes::drain(req.into_body());
            return failure(507, "erro_disco_sem_espaco", "sem espaço em disco nesta máquina para receber o vídeo");
        }
        let (length, stream) = upload_body(req);
        let path = match publish(st, &store, &project, &facts.session, facts.retention, filename, cap, length, stream).await {
            Ok(path) => path,
            Err(r) => return r,
        };
        // O envio nativo do celular desiste antes de quadros e fala ficarem prontos.
        if media_later && !audio_only && media::is_video(&path) {
            let id = hangar_core::ids::random_hex(16);
            let work = {
                let (st, store, project, session, file) = (st.clone(), store.clone(), project.clone(), facts.session.clone(), path.clone());
                async move { media::process_then_compact(&st, &store, &project, &session, &file).await }
            };
            st.upload_media.start(id.clone(), work);
            return response(json!({"path":path,"frames":[],"transcript":"","media":"pending","media_id":id}), 200);
        }
        let media = if audio_only {
            media::Media::default()
        } else {
            media::process_then_compact(st, &store, &project, &facts.session, &path).await
        };
        return response(json!({"path":path,"frames":media.frames,"transcript":media.transcript}), 200);
    }
    if tail == "uploads" {
        let (session, fallback, retention, now) = (facts.session.clone(), facts.fallback.clone(), facts.retention, now());
        return match blocking(move || {
            let mut files = store.list(&project, &session, retention, now)?;
            if let Some(fallback) = fallback {
                for entry in store.list(&project, &fallback.name, retention, now)? {
                    if fallback.covers(Some(entry.mtime)) && !files.iter().any(|seen| seen.filename == entry.filename) {
                        files.push(entry);
                    }
                }
            }
            files.sort_by(|a, b| b.mtime.total_cmp(&a.mtime).then_with(|| a.filename.cmp(&b.filename)));
            Ok(files)
        }).await {
            Ok(files) => response(json!({"files":files}), 200),
            Err(e) => storage_error(e, false),
        };
    }
    let (session, fallback, agy, name) = (facts.session.clone(), facts.fallback.clone(), facts.agy.clone(), filename.to_owned());
    serve(req, &query, &facts.media, move || open_any(&store, &project, &session, fallback.as_ref(), agy.as_ref(), &name)).await
}

/// O `GET|HEAD` de um anexo do cofre (`?download=`, `?w=` miniatura): confere a consulta antes de `open` abrir o arquivo.
pub(crate) async fn serve(
    req: Request,
    query: &HashMap<String, String>,
    media: &str,
    open: impl FnOnce() -> std::io::Result<(PathBuf, std::fs::File)> + Send + 'static,
) -> Response {
    let download = match boolean(query.get("download")) {
        Ok(v) => v,
        Err(()) => return response(json!({"detail":"valor booleano inválido"}), 422),
    };
    let width = match crate::thumbnail::parse_width(query.get("w")) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let (path, file) = match blocking(open).await {
        Ok(v) => v,
        Err(e) => return storage_error(e, false),
    };
    let mut response = crate::thumbnail::serve(
        tokio::fs::File::from_std(file),
        &path,
        req.headers(),
        download,
        Some(media),
        width,
    )
    .await;
    if *req.method() == Method::HEAD {
        *response.body_mut() = axum::body::Body::empty();
    }
    response
}

/// O anexo pela pasta da sessão; no Antigravity também pela pasta do nome (dentro da janela da conversa) e pela imagem
/// colada no `agy` (só o nome que ele gera, só arquivo comum). O que não sai daí é "não existe" (404).
fn open_any(store: &UploadStore, project: &str, session: &str, fallback: Option<&Fallback>, agy: Option<&(PathBuf, String)>,
    filename: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    let missing = match store.open(project, session, filename) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => error,
        other => return other,
    };
    if let Some(fallback) = fallback {
        match store.open(project, &fallback.name, filename) {
            Ok((path, file)) if fallback.covers(modified_s(&file.metadata()?)) => return Ok((path, file)),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let Some(path) = agy.and_then(|(brain, current)| hangar_antigravity::paths::find_uploaded_media(brain, current, filename)) else {
        return Err(missing);
    };
    let file = open_no_follow(&path)?;
    Ok((path, file))
}

/// O último componente nunca segue atalho, e o tipo vem do descritor aberto, não de uma consulta anterior ao caminho.
fn open_no_follow(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return Err(std::io::ErrorKind::NotFound.into()),
        other => other?,
    };
    if !file.metadata()?.is_file() {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    Ok(file)
}

pub(super) fn boolean(value: Option<&String>) -> Result<bool, ()> {
    value
        .map_or(Some(false), |v| crate::query::fastapi_bool(v))
        .ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::header,
    };
    fn state() -> Arc<AppState> {
        Arc::new(AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "synthetic".into(),
            auth_token: "synthetic".into(),
            log_path: None,
            trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        }))
    }
    fn facts(root: &std::path::Path) -> Facts {
        Facts {
            cwd: root.into(),
            session: "durable".into(),
            fallback: None,
            agy: None,
            root: root.join("uploads"),
            retention: 0,
            media: "application/octet-stream".into(),
        }
    }
    /// Anexo mandado antes de a sessão ter transcript fica na pasta do nome; com a chave do transcript, a miniatura e
    /// a lista continuam achando o arquivo.
    #[tokio::test]
    async fn an_upload_sent_before_the_transcript_still_opens_after_the_session_gets_its_key() {
        let tmp = tempfile::tempdir().unwrap();
        let st = state();
        let mut before = facts(tmp.path());
        before.session = "hangar".into();
        let saved = execute(&st, "upload", Request::builder().body(Body::from("png-bytes")).unwrap(), before, "print.bin", Default::default()).await;
        let saved: Value = serde_json::from_slice(&to_bytes(saved.into_body(), 4096).await.unwrap()).unwrap();
        let filename = PathBuf::from(saved["path"].as_str().unwrap()).file_name().unwrap().to_str().unwrap().to_owned();
        let written = modified_s(&std::fs::metadata(saved["path"].as_str().unwrap()).unwrap()).unwrap();
        let after_from = |started: f64| {
            let mut info = facts(tmp.path());
            info.session = "766d6ca7-2496-4abf-9033-ed6799cc5f51".into();
            info.fallback = Some(Fallback { name: "hangar".into(), started });
            info
        };
        let after = || after_from(written + 2.0);
        let opened = execute(&st, &format!("uploads/{filename}"), Request::new(Body::empty()), after(), &filename, Default::default()).await;
        assert_eq!(opened.status(), StatusCode::OK);
        assert_eq!(to_bytes(opened.into_body(), 4096).await.unwrap(), &b"png-bytes"[..]);
        let list = execute(&st, "uploads", Request::new(Body::empty()), after(), "", Default::default()).await;
        let list: Value = serde_json::from_slice(&to_bytes(list.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(list["files"][0]["filename"], filename.as_str());
        let mut keyed = after();
        keyed.fallback = None;
        let missing = execute(&st, &format!("uploads/{filename}"), Request::new(Body::empty()), keyed, &filename, Default::default()).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND, "sem a pasta do nome o arquivo não existe para a chave");
        // Sessão fechada e recriada com o mesmo nome: a conversa nova começou um dia depois do anexo.
        let recreated = execute(&st, &format!("uploads/{filename}"), Request::new(Body::empty()), after_from(written + 86_400.0), &filename, Default::default()).await;
        assert_eq!(recreated.status(), StatusCode::NOT_FOUND, "anexo de outra vida com o mesmo nome não aparece");
        let list = execute(&st, "uploads", Request::new(Body::empty()), after_from(written + 86_400.0), "", Default::default()).await;
        let list: Value = serde_json::from_slice(&to_bytes(list.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(list["files"].as_array().map(Vec::len), Some(0));
    }

    /// Imagem colada no próprio `agy`: sai da pasta da conversa, só pelo nome que ele gera.
    #[tokio::test]
    async fn an_image_pasted_in_agy_opens_from_its_conversation_folder_only() {
        let tmp = tempfile::tempdir().unwrap();
        let st = state();
        let brain = tmp.path().join("brain");
        let current = "766d6ca7-2496-4abf-9033-ed6799cc5f51";
        let media = brain.join(current).join(".user_uploaded");
        std::fs::create_dir_all(&media).unwrap();
        std::fs::write(media.join("uploaded_media_0_1795949695146.jpg"), b"jpeg").unwrap();
        std::fs::write(brain.join(current).join("segredo.txt"), b"x").unwrap();
        std::fs::create_dir_all(media.join("uploaded_media_7_1.jpg")).unwrap();
        let earlier = brain.join("11111111-1111-1111-1111-111111111111/.user_uploaded");
        std::fs::create_dir_all(&earlier).unwrap();
        std::fs::write(earlier.join("uploaded_media_0_1700000000000.jpg"), b"antes").unwrap();
        let info = || {
            let mut info = facts(tmp.path());
            info.agy = Some((brain.clone(), current.to_owned()));
            info
        };
        let name = "uploaded_media_0_1795949695146.jpg";
        let opened = execute(&st, &format!("uploads/{name}"), Request::new(Body::empty()), info(), name, Default::default()).await;
        assert_eq!(opened.status(), StatusCode::OK);
        assert_eq!(to_bytes(opened.into_body(), 4096).await.unwrap(), &b"jpeg"[..]);
        let before_clear = "uploaded_media_0_1700000000000.jpg";
        let opened = execute(&st, &format!("uploads/{before_clear}"), Request::new(Body::empty()), info(), before_clear, Default::default()).await;
        assert_eq!(to_bytes(opened.into_body(), 4096).await.unwrap(), &b"antes"[..], "histórico de antes do /clear, mesma conta");
        for bad in ["../segredo.txt", "segredo.txt", "uploaded_media_9_1.jpg"] {
            let refused = execute(&st, &format!("uploads/{bad}"), Request::new(Body::empty()), info(), bad, Default::default()).await;
            assert_ne!(refused.status(), StatusCode::OK, "{bad}");
        }
        let folder = execute(&st, "uploads/uploaded_media_7_1.jpg", Request::new(Body::empty()), info(), "uploaded_media_7_1.jpg", Default::default()).await;
        assert_eq!(folder.status(), StatusCode::NOT_FOUND, "nome que existe mas não é arquivo comum é 404");
        let without = execute(&st, &format!("uploads/{name}"), Request::new(Body::empty()), facts(tmp.path()), name, Default::default()).await;
        assert_eq!(without.status(), StatusCode::NOT_FOUND, "fora do Antigravity a pasta do agy não entra");
    }

    #[tokio::test]
    async fn save_lists_same_bytes_and_rejects_empty_or_over_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let st = state();
        let req = Request::builder().body(Body::from("binary-data")).unwrap();
        let saved = execute(
            &st,
            "upload",
            req,
            facts(tmp.path()),
            "test.bin",
            Default::default(),
        )
        .await;
        assert_eq!(saved.status(), StatusCode::OK);
        let saved: Value =
            serde_json::from_slice(&to_bytes(saved.into_body(), 4096).await.unwrap()).unwrap();
        let path = PathBuf::from(saved["path"].as_str().unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"binary-data");
        let list = execute(
            &st,
            "uploads",
            Request::new(Body::empty()),
            facts(tmp.path()),
            "",
            Default::default(),
        )
        .await;
        let list: Value =
            serde_json::from_slice(&to_bytes(list.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(
            list["files"][0]["filename"],
            path.file_name().unwrap().to_string_lossy().as_ref()
        );
        assert_eq!(list["files"][0]["size"], 11);
        assert!(list["files"][0]["expires_in_days"].is_null());
        for (req, expected) in [
            (Request::new(Body::empty()), StatusCode::BAD_REQUEST),
            (
                Request::builder()
                    .header(
                        header::CONTENT_LENGTH,
                        super::super::store::MAX_UPLOAD_BYTES + 1,
                    )
                    .body(Body::from("x"))
                    .unwrap(),
                StatusCode::PAYLOAD_TOO_LARGE,
            ),
        ] {
            assert_eq!(
                execute(
                    &st,
                    "upload",
                    req,
                    facts(tmp.path()),
                    "file.bin",
                    Default::default()
                )
                .await
                .status(),
                expected
            );
        }
        let directory = path.parent().unwrap();
        assert!(std::fs::read_dir(directory).unwrap().all(|item| {
            !item
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".upload-")
        }));
    }
    /// Corpo em partes acima do teto, com o mesmo `Limited` que a borda (`routes::edge_rules`) põe em todo
    /// pedido: 413 `erro_arquivo_grande`, nunca o 503 de disco. O corpo é gerado aos poucos, sem alocar 101 MiB.
    #[tokio::test]
    async fn chunked_upload_over_the_edge_cap_is_413() {
        let tmp = tempfile::tempdir().unwrap();
        let st = state();
        let chunks = futures_util::stream::iter((0..101).map(|_| Ok::<_, std::io::Error>(bytes::Bytes::from(vec![0u8; 1 << 20]))));
        let body = Body::new(http_body_util::Limited::new(Body::from_stream(chunks), crate::http_body_limit::MAX_BYTES));
        let response = execute(&st, "upload", Request::new(body), facts(tmp.path()), "grande.bin", Default::default()).await;
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["detail"]["code"], "erro_arquivo_grande", "{body}");
    }
    #[tokio::test]
    async fn file_response_keeps_range_download_and_html_isolation() {
        let tmp = tempfile::tempdir().unwrap();
        let st = state();
        let info = facts(tmp.path());
        let project = project_key(&info.cwd).unwrap();
        let store = UploadStore::new(&info.root).unwrap();
        let content = b"0123456789";
        let path = store
            .publish(
                &project,
                "durable",
                "file.xml",
                None,
                futures_util::stream::iter([Ok(bytes::Bytes::from_static(content))]),
            )
            .await
            .unwrap();
        let filename = path.file_name().unwrap().to_str().unwrap();
        let req = Request::builder()
            .header(header::RANGE, "bytes=2-4")
            .body(Body::empty())
            .unwrap();
        let mut info = facts(tmp.path());
        info.media = "text/xml".into();
        let response = execute(
            &st,
            "uploads/file.xml",
            req,
            info,
            filename,
            Default::default(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 2-4/10");
        assert_eq!(
            response.headers()["content-security-policy"],
            "sandbox; script-src 'none'"
        );
        assert_eq!(
            to_bytes(response.into_body(), 4096).await.unwrap(),
            &content[2..5]
        );
        let download = execute(
            &st,
            "uploads/file.xml",
            Request::new(Body::empty()),
            facts(tmp.path()),
            filename,
            [("download".into(), "true".into())].into(),
        )
        .await;
        assert!(
            download.headers()[header::CONTENT_DISPOSITION]
                .to_str()
                .unwrap()
                .starts_with("attachment;")
        );
        let html = vec![b'a'; 50003];
        let path = store
            .publish(
                &project,
                "durable",
                "test.html",
                None,
                futures_util::stream::iter([Ok(bytes::Bytes::from(html.clone()))]),
            )
            .await
            .unwrap();
        let mut info = facts(tmp.path());
        info.media = "text/html".into();
        let response = execute(
            &st,
            "uploads/test.html",
            Request::new(Body::empty()),
            info,
            path.file_name().unwrap().to_str().unwrap(),
            Default::default(),
        )
        .await;
        let body = String::from_utf8(
            to_bytes(response.into_body(), 100000)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains("sandbox=\"allow-scripts allow-popups\""));
        let encoded = body
            .split("base64,")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        use base64::Engine;
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .unwrap(),
            html
        );
    }
    #[tokio::test]
    async fn audio_resolution_refuses_guest_absolute_path_and_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let st = state();
        let path = tmp
            .path()
            .join("uploads/outside.wav")
            .to_string_lossy()
            .into_owned();
        let facts = facts(tmp.path());
        let Ok((store, project)) = vault(&st, &facts) else { panic!("cofre de teste") };
        let status = |r: Result<PathBuf, Response>| r.unwrap_err().status();
        assert_eq!(status(resolve_audio(&store, &project, &facts, &path, false).await), StatusCode::FORBIDDEN);
        assert_eq!(status(resolve_audio(&store, &project, &facts, "../outside", false).await), StatusCode::BAD_REQUEST);
    }
}
