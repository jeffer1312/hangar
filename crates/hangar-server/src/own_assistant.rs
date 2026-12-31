//! Pasta de trabalho do assistente próprio: o nome e a pasta que o app grava aqui, e a pasta de cada sessão que ele abre
//! (`assistant_folder` do `POST /api/sessions`). Mora no servidor porque o assistente abre sessões pela API, sem o app.
use axum::{body::to_bytes, extract::{ConnectInfo, Request, State}, http::{Method, StatusCode}, response::Response};
use hangar_workspace::project_folders;
use hangar_session_open_policy::sanitize_session_name;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{io, net::SocketAddr, path::{Path, PathBuf}, sync::Arc};
use crate::{routes::{AppState, gate}, session_defaults::store, session_open::OpenError,
    session_write::{detail_body, json_response}};

pub mod requests;

/// A pasta de quem ainda não deu nome ao assistente.
const UNNAMED: &str = "Assistente";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    name: String,
    /// Caminho real; vazio = dentro da pasta de projetos.
    folder: String,
}

/// Campo omitido fica como está: o app manda o nome sem saber da pasta.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save { #[serde(default)] name: Option<String>, #[serde(default)] folder: Option<String> }

fn file(home: &Path) -> PathBuf { home.join(".hangar").join("own-assistant.json") }

fn load(st: &AppState) -> io::Result<Settings> { Ok(store::read_json(&file(&st.accounts.env.home))?.unwrap_or_default()) }

fn unreadable(error: &io::Error) -> OpenError {
    tracing::warn!(code = "own_assistant_unavailable", %error, "configuração do assistente próprio ilegível ou não gravada");
    OpenError::new(503, "own_assistant_unavailable", "não foi possível ler ou guardar a pasta do assistente")
}

fn missing(folder: &str) -> OpenError {
    OpenError::new(400, "erro_cwd_inexistente", format!("a pasta {folder} não existe")).with_params(json!({"cwd": folder}))
}

/// O nome do assistente como nome de pasta em qualquer sistema.
fn folder_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '-' } else { c }).take(80).collect();
    let clean = clean.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if clean.is_empty() { UNNAMED.into() } else { clean.into() }
}

/// Onde nascem as pastas das sessões. Só a pasta escolhida ou a de projetos precisa existir: recriar a escolhida que sumiu
/// (disco desligado) guardaria o trabalho no lugar errado.
fn base(st: &AppState, settings: &Settings) -> Result<PathBuf, OpenError> {
    if !settings.folder.is_empty() {
        let folder = PathBuf::from(&settings.folder);
        return if folder.is_dir() { Ok(folder) } else { Err(missing(&settings.folder)) };
    }
    let roots = crate::worktree_context::roots(st)
        .map_err(|_| OpenError::new(503, "own_assistant_unavailable", "não foi possível ler as pastas de projetos"))?;
    let root = project_folders::main_root(&roots).ok_or_else(|| OpenError::new(409, "own_assistant_no_folder",
        "nenhuma pasta de projetos cadastrada; escolha a pasta de trabalho em Configurações › Assistente"))?;
    Ok(Path::new(root).join(folder_name(&settings.name)))
}

fn save(st: &AppState, save: Save) -> Result<Settings, OpenError> {
    let folder = match save.folder.as_deref().map(str::trim) {
        Some(typed) if !typed.is_empty() => {
            let real = hangar_workspace::real(&crate::worktree_context::expanded(typed, &st.accounts.env));
            if !real.is_absolute() || !real.is_dir() { return Err(missing(typed)); }
            Some(real.to_string_lossy().into_owned())
        }
        other => other.map(str::to_owned),
    };
    let path = file(&st.accounts.env.home);
    let write = || {
        let _lock = store::lock(&path)?;
        let before = load(st)?;
        let next = Settings { name: save.name.map_or_else(|| before.name.clone(), |name| name.trim().to_owned()), folder: folder.unwrap_or_else(|| before.folder.clone()) };
        if next != before { store::save(&path, &next)?; }
        Ok(next)
    };
    write().map_err(|error| unreadable(&error))
}

/// `base`: onde as pastas nascem, para ler; `null` quando não há onde.
fn body(st: &AppState, settings: &Settings) -> Value {
    let base = base(st, settings).ok().map(|path| project_folders::shown(&path, &hangar_workspace::real(&st.accounts.env.home)));
    json!({"name": settings.name, "folder": settings.folder, "base": base})
}

/// `GET`/`PUT /api/own-assistant`, só do dono.
pub async fn handle(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if !(match gate(&st, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) }).1 {
        return crate::session_write::not_owner(&st, peer, request).await;
    }
    let change = if request.method() == Method::PUT {
        match to_bytes(request.into_body(), 16 * 1024).await.ok().and_then(|raw| serde_json::from_slice::<Save>(&raw).ok()) {
            Some(change) => Some(change),
            None => return json_response(StatusCode::UNPROCESSABLE_ENTITY, detail_body("erro_corpo_invalido", "nome ou pasta do assistente inválidos", json!({}))),
        }
    } else { None };
    let done = tokio::task::spawn_blocking(move || {
        let settings = match change { Some(change) => save(&st, change)?, None => load(&st).map_err(|error| unreadable(&error))? };
        Ok::<_, OpenError>(body(&st, &settings))
    }).await.unwrap_or_else(|_| Err(OpenError::unfinished("a leitura da pasta do assistente não terminou")));
    match done { Ok(body) => json_response(StatusCode::OK, body), Err(error) => crate::session_open::server::reply(&error) }
}

/// A pasta da sessão `name`, criada se faltar. Quem recusa a abertura depois não a apaga: outra abertura do mesmo nome, ou a
/// que o tmux não confirmou, pode já estar rodando nela.
pub(crate) async fn session_folder(st: &Arc<AppState>, name: &str) -> Result<String, OpenError> {
    let (st, name) = (st.clone(), sanitize_session_name(name));
    if name.is_empty() { return Err(OpenError::invalid_body("name: a pasta do assistente leva o nome da sessão")); }
    tokio::task::spawn_blocking(move || {
        let path = base(&st, &load(&st).map_err(|error| unreadable(&error))?)?.join(name);
        std::fs::create_dir_all(&path).map_err(|error| OpenError::new(409, "own_assistant_folder_failed",
            format!("não foi possível criar a pasta {}: {error}", path.display())))?;
        Ok(path.to_string_lossy().into_owned())
    }).await.unwrap_or_else(|_| Err(OpenError::unfinished("a criação da pasta do assistente não terminou")))
}

#[cfg(test)]
mod tests {
    use super::folder_name;

    #[test]
    fn the_assistant_name_becomes_a_single_folder() {
        for (name, folder) in [("Jarvis", "Jarvis"), (" Zé da Silva ", "Zé da Silva"), ("", "Assistente"), ("..", "Assistente"), ("../a/b", "-a-b"), ("C:\\x", "C--x")] {
            assert_eq!(folder_name(name), folder, "{name:?}");
        }
    }
}
