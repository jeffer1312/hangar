//! Temas do app nativo pelo servidor: o agente obtém o esquema, instala e pede ao app desta máquina que aplique (tool
//! `theme` do MCP). Formato, validação, pacote e pasta são do crate `hangar-themes`; o app relê a pasta e o pedido.
use axum::{body::to_bytes, extract::{ConnectInfo, Path, Request, State}, http::{Method, StatusCode}, response::Response};
use base64::Engine;
use hangar_core::http::{detail, json_response};
use hangar_themes::{Package, ThemeFile, builtin, package, store, validate};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{net::SocketAddr, path::{Path as FsPath, PathBuf}, sync::Arc, time::Duration};
use crate::routes::AppState;

/// Pacote com fontes cabe em 64 MB; em base64 no corpo, um terço a mais.
const BODY_LIMIT: usize = 96 * 1024 * 1024;
/// O app relê a pasta a cada 3 s: duas voltas e uma folga.
const APPLY_WAIT: Duration = Duration::from_secs(7);

type Failure = (StatusCode, &'static str, String);

fn fail(status: StatusCode, code: &'static str, message: impl Into<String>) -> Failure { (status, code, message.into()) }

fn respond(result: Result<Value, Failure>) -> Response {
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, code, message)) => detail(status, code, &message, json!({})),
    }
}

fn themes_root() -> Result<PathBuf, Failure> {
    store::themes_dir().ok_or_else(|| fail(StatusCode::SERVICE_UNAVAILABLE, "themes_no_dir", "sem pasta de configuração do app nativo"))
}

const REFUSED: (&str, &str) = ("themes_owner_only", "Só o dono mexe nos temas.");

fn modes(theme: &ThemeFile) -> Vec<&'static str> {
    [("dark", theme.dark.is_some()), ("light", theme.light.is_some())].into_iter().filter(|(_, on)| *on).map(|(m, _)| m).collect()
}

fn summary(theme: &ThemeFile, builtin: bool) -> Value {
    json!({"id": theme.id, "name": theme.name, "description": theme.description, "author": theme.author, "builtin": builtin,
        "modes": modes(theme), "accent_source": theme.accent_source})
}

/// Embutidos e do usuário; `active` é o que o `appearance.json` do app grava.
fn list(root: &FsPath, active: Option<String>) -> Value {
    let (user, problems) = store::list(root);
    let themes: Vec<Value> = builtin::all().iter().map(|t| summary(t, true)).chain(user.iter().map(|u| summary(&u.theme, false))).collect();
    json!({"themes": themes, "active": active, "problems": problems, "dir": root})
}

fn find(root: &FsPath, id: &str) -> Result<Package, Failure> {
    if let Some(theme) = builtin::get(id) { return Ok(Package { theme: theme.clone(), fonts: Vec::new() }); }
    store::package(root, id).map_err(|e| fail(StatusCode::NOT_FOUND, "theme_not_found", format!("tema {id} não está instalado: {e}")))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Install {
    #[serde(default)] theme: Option<Value>,
    /// `fonts/<arquivo>.ttf` → bytes em base64, para o tema que traz fonte própria.
    #[serde(default)] fonts: Option<Map<String, Value>>,
    /// Arquivo `.hangar-theme` ou `.json` desta máquina, no lugar de `theme`.
    #[serde(default)] path: Option<String>,
    #[serde(default)] apply: bool,
}

fn absolute(path: &str) -> Result<PathBuf, Failure> {
    let path = PathBuf::from(path);
    if path.is_absolute() { Ok(path) } else { Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "theme_path_relative", "use um caminho absoluto")) }
}

fn package_of(body: Install) -> Result<Package, Failure> {
    let invalid = |e: String| fail(StatusCode::UNPROCESSABLE_ENTITY, "theme_invalid", e);
    match (body.theme, body.path) {
        (Some(theme), None) => {
            let theme: ThemeFile = serde_json::from_value(theme).map_err(|e| invalid(format!("theme.json inválido: {e}")))?;
            let mut fonts = Vec::new();
            let mut total = 0u64;
            for (path, data) in body.fonts.unwrap_or_default() {
                if !validate::valid_font_path(&path) { return Err(invalid(format!("{path}: use fonts/<nome>.ttf ou .otf"))); }
                let bytes = data.as_str().and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
                    .ok_or_else(|| invalid(format!("{path}: fonte em base64 inválida")))?;
                if bytes.len() as u64 > package::MAX_FONT { return Err(invalid(format!("{path}: arquivo grande demais"))); }
                total = total.saturating_add(bytes.len() as u64);
                if total > package::MAX_PACKAGE { return Err(invalid("pacote maior que 64 MB".into())); }
                if !package::is_font(&bytes) { return Err(invalid(format!("{path}: não é uma fonte TrueType ou OpenType"))); }
                fonts.push((path, bytes));
            }
            fonts.retain(|(path, _)| theme.fonts.files.contains(path));
            if fonts.len() > validate::MAX_FONT_FILES {
                return Err(invalid(format!("fonts.files: no máximo {} arquivos", validate::MAX_FONT_FILES)));
            }
            Ok(Package { theme, fonts })
        }
        (None, Some(path)) => {
            let bytes = std::fs::read(absolute(&path)?).map_err(|e| fail(StatusCode::UNPROCESSABLE_ENTITY, "theme_path_unreadable", format!("{path}: {e}")))?;
            package::read(&bytes).map_err(invalid)
        }
        _ => Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido",
            "mande `theme` (o JSON do tema) ou `path` (arquivo .hangar-theme ou .json desta máquina), um dos dois")),
    }
}

/// Instala e devolve id e avisos; erro de validação vem com todas as linhas.
fn install(root: &FsPath, body: Install) -> Result<(String, Vec<String>), Failure> {
    let package = package_of(body)?;
    let id = package.theme.id.clone();
    let report = store::install(root, &package)
        .map_err(|report| fail(StatusCode::UNPROCESSABLE_ENTITY, "theme_invalid", report.errors.join("\n")))?;
    Ok((id, report.warnings))
}

/// Deixa o pedido para o app e espera ele consumir: `applied` diz se um app aberto nesta máquina pegou.
async fn request_apply(root: PathBuf, id: String) -> Result<Value, Failure> {
    let request = root.join("apply-request.json");
    let write = (root.clone(), id.clone());
    tokio::task::spawn_blocking(move || store::request_apply(&write.0, &write.1)).await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, "theme_apply_failed", e.to_string()))?
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, "theme_apply_failed", e.to_string()))?;
    let deadline = tokio::time::Instant::now() + APPLY_WAIT;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if !tokio::fs::try_exists(&request).await.unwrap_or(true) {
            return Ok(json!({"id": id, "applied": true}));
        }
    }
    Ok(json!({"id": id, "applied": false,
        "note": "o app nativo não pegou o pedido: não está aberto nesta máquina; o tema é aplicado quando ele abrir"}))
}

fn is_length_limit(err: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(err), |e| e.source())
        .any(|e| e.to_string().to_ascii_lowercase().contains("length limit"))
}

async fn body_of<T: serde::de::DeserializeOwned>(req: Request) -> Result<T, Failure> {
    let raw = to_bytes(req.into_body(), BODY_LIMIT).await.map_err(|e| {
        if is_length_limit(&e) {
            fail(StatusCode::PAYLOAD_TOO_LARGE, "theme_too_large", "corpo maior que 96 MB")
        } else {
            fail(StatusCode::BAD_REQUEST, "theme_body_unreadable", format!("não leu o corpo: {e}"))
        }
    })?;
    serde_json::from_slice(&raw).map_err(|e| fail(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", e.to_string()))
}

/// Rotas de temas atendidas só pelo Rust (usado por `owned_routes`).
pub(crate) fn owns_path(path: &str) -> bool { path == "/api/themes" || path.starts_with("/api/themes/") }

/// `GET /api/themes` (lista) e `POST /api/themes` (instala; `apply` aplica em seguida).
pub(crate) async fn collection(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if let Err(response) = st.edge().owner_only(peer, &req, REFUSED).await { return response; }
    respond(async {
        let root = themes_root()?;
        if req.method() == Method::GET {
            return tokio::task::spawn_blocking(move || list(&root, store::active_id())).await
                .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, "theme_failed", e.to_string()));
        }
        let body: Install = body_of(req).await?;
        let apply = body.apply;
        let writer = root.clone();
        let (id, warnings) = tokio::task::spawn_blocking(move || install(&writer, body)).await
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, "theme_install_failed", e.to_string()))??;
        let mut out = json!({"id": id, "installed": true, "warnings": warnings, "dir": root.join(&id)});
        if apply { out["apply"] = request_apply(root, id).await?; }
        Ok(out)
    }.await)
}

/// `GET /api/themes/schema`: esquema, exemplo e regras, para escrever um tema sem adivinhar.
pub(crate) async fn schema(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if let Err(response) = st.edge().owner_only(peer, &req, REFUSED).await { return response; }
    json_response(StatusCode::OK, hangar_themes::schema_doc())
}

/// `GET /api/themes/{id}` devolve o `theme.json`; `DELETE` exclui o tema do usuário.
pub(crate) async fn item(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    if let Err(response) = st.edge().owner_only(peer, &req, REFUSED).await { return response; }
    let delete = req.method() == Method::DELETE;
    respond(async move {
        let root = themes_root()?;
        tokio::task::spawn_blocking(move || if delete {
            store::remove(&root, &id).map(|()| json!({"id": id, "removed": true}))
                .map_err(|e| fail(StatusCode::NOT_FOUND, "theme_not_removable", e))
        } else {
            let package = find(&root, &id)?;
            Ok(json!({"theme": package.theme, "fonts": package.font_paths(), "builtin": builtin::get(&id).is_some()}))
        }).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, "theme_failed", e.to_string()))?
    }.await)
}

/// `POST /api/themes/{id}/apply`: pede ao app aberto nesta máquina que aplique.
pub(crate) async fn apply(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    if let Err(response) = st.edge().owner_only(peer, &req, REFUSED).await { return response; }
    respond(async move {
        let root = themes_root()?;
        let check = (root.clone(), id.clone());
        tokio::task::spawn_blocking(move || find(&check.0, &check.1)).await
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, "theme_failed", e.to_string()))??;
        request_apply(root, id).await
    }.await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export { path: String }

/// `POST /api/themes/{id}/export` `{path}`: grava o pacote `.hangar-theme` (tema e fontes). Pasta recebe `<id>.hangar-theme`.
pub(crate) async fn export(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    if let Err(response) = st.edge().owner_only(peer, &req, REFUSED).await { return response; }
    respond(async move {
        let root = themes_root()?;
        let Export { path } = body_of(req).await?;
        let mut target = absolute(&path)?;
        tokio::task::spawn_blocking(move || {
            if target.is_dir() { target = target.join(format!("{id}.{}", package::EXTENSION)); }
            let bytes = package::write(&find(&root, &id)?).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, "theme_export_failed", e))?;
            std::fs::write(&target, bytes).map_err(|e| fail(StatusCode::UNPROCESSABLE_ENTITY, "theme_export_failed", format!("{}: {e}", target.display())))?;
            Ok(json!({"id": id, "path": target}))
        }).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, "theme_failed", e.to_string()))?
    }.await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(value: Value) -> Install { serde_json::from_value(value).unwrap() }

    fn sample(id: &str) -> Value {
        let mut theme = serde_json::to_value(builtin::get("tokyo-night").unwrap()).unwrap();
        theme["id"] = json!(id);
        theme["name"] = json!("Tema do agente");
        theme
    }

    #[test]
    fn install_takes_the_json_with_base64_fonts_and_lists_it() {
        let root = tempfile::tempdir().unwrap();
        let font = [&[0u8, 1, 0, 0][..], &[3u8; 40][..]].concat();
        let mut theme = sample("agente");
        theme["fonts"] = json!({"ui": "Fonte Agente", "files": ["fonts/Agente.ttf"]});
        let fonts = json!({"fonts/Agente.ttf": base64::engine::general_purpose::STANDARD.encode(&font)});
        let (id, warnings) = install(root.path(), body(json!({"theme": theme, "fonts": fonts}))).unwrap();
        assert_eq!((id.as_str(), warnings.len()), ("agente", 0));
        assert_eq!(std::fs::read(root.path().join("agente/fonts/Agente.ttf")).unwrap(), font);
        let listed = list(root.path(), Some("agente".into()));
        let ids: Vec<&str> = listed["themes"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
        assert_eq!(ids.last(), Some(&"agente"));
        assert_eq!(listed["active"], "agente");
        assert!(listed["themes"][0]["builtin"].as_bool().unwrap());
    }

    #[test]
    fn invalid_themes_and_bodies_are_refused_with_the_reason() {
        let root = tempfile::tempdir().unwrap();
        let mut dim = sample("apagado");
        dim["dark"]["text"] = json!("#2a2c33");
        let (status, code, message) = install(root.path(), body(json!({"theme": dim}))).unwrap_err();
        assert_eq!((status, code), (StatusCode::UNPROCESSABLE_ENTITY, "theme_invalid"));
        assert!(message.contains("dark.text sobre background"), "{message}");
        assert_eq!(install(root.path(), body(json!({}))).unwrap_err().1, "erro_corpo_invalido");
        assert_eq!(install(root.path(), body(json!({"path": "relativo.json"}))).unwrap_err().1, "theme_path_relative");
        let bad_font = json!({"fonts/x.ttf": base64::engine::general_purpose::STANDARD.encode(b"texto")});
        assert!(install(root.path(), body(json!({"theme": sample("x1"), "fonts": bad_font}))).unwrap_err().2.contains("não é uma fonte"));
        assert!(serde_json::from_value::<Install>(json!({"tema": {}})).is_err(), "campo desconhecido");
    }

    #[test]
    fn install_reads_a_package_file_and_find_exports_builtin_and_user() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("pacote.hangar-theme");
        let theme: ThemeFile = serde_json::from_value(sample("do-arquivo")).unwrap();
        std::fs::write(&file, package::write(&Package { theme, fonts: Vec::new() }).unwrap()).unwrap();
        let themes = root.path().join("themes");
        install(&themes, body(json!({"path": file}))).unwrap();
        assert_eq!(find(&themes, "do-arquivo").unwrap().theme.name, "Tema do agente");
        assert_eq!(find(&themes, "claude").unwrap().theme.fonts.reading.as_deref(), Some("Source Serif 4"));
        assert_eq!(find(&themes, "nenhum").unwrap_err().1, "theme_not_found");
    }

    #[tokio::test(start_paused = true)]
    async fn apply_reports_whether_an_open_app_took_the_request() {
        let root = tempfile::tempdir().unwrap();
        let waiting = request_apply(root.path().to_path_buf(), "claude".into()).await.unwrap();
        assert_eq!(waiting["applied"], false, "sem app aberto o pedido fica");
        assert_eq!(store::take_apply_request(root.path()).as_deref(), Some("claude"));
        // Um "app" que consome o pedido na primeira volta.
        let app_root = root.path().to_path_buf();
        let app = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if store::take_apply_request(&app_root).is_some() { break; }
            }
        });
        let taken = request_apply(root.path().to_path_buf(), "fiorde".into()).await.unwrap();
        app.await.unwrap();
        assert_eq!(taken, json!({"id": "fiorde", "applied": true}));
    }
}
