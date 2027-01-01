//! O personagem que a IA desenha: as rotas `/api/assistant/look/drawing*`, já conferidas como do dono por `http::route`. Só a
//! tela pede: nem a rodada do Assistente nem terceiros chegam aqui.
mod desk;
mod run;

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use hangar_api::assistant::{DRAWING_DESCRIPTION_MAX, DrawingState};
use hangar_assistant::Error;
use hangar_assistant_look::{LookError, LookStore, clean_photo};
use serde::Deserialize;
use serde_json::{Value, json};

pub use desk::Desk;
use desk::{Ask, End};

use super::http::body;
use super::look::{image_body, refusal};
use crate::routes::AppState;

/// `rest`: o caminho depois de `/api/assistant/look/drawing`.
pub(super) async fn route(st: &Arc<AppState>, rest: &str, req: Request) -> Result<Response, Error> {
    let desk = &st.assistant_drawing;
    let method = req.method().clone();
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    let value = match (method.as_str(), parts.as_slice()) {
        ("GET", []) => seen(st).await?,
        ("POST", []) => start(st, req).await?,
        ("DELETE", []) => {
            match desk.stop() {
                // Espera o processo morrer e a foto sair do disco.
                Some(stop) => stop.closed().await,
                None => desk.clear(None),
            }
            seen(st).await?
        }
        ("GET", ["image"]) => {
            let id = crate::auth::query_param(req.uri().query(), "id").unwrap_or_default();
            let file = desk.ready(&id).ok_or_else(gone)?;
            let drawing = tokio::fs::read(file).await.map_err(unread)?;
            let headers = [(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "no-store"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")];
            return Ok((headers, drawing).into_response());
        }
        ("POST", ["use"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Use {
                id: String,
                rev: String,
            }
            let Use { id, rev } = body(req).await?;
            let file = desk.ready(&id).ok_or_else(gone)?;
            let st = st.clone();
            let view = super::blocking(move || {
                let view = LookStore::new(&st.hangar_dir).use_character(std::fs::read(file).map_err(unread)?, &rev).map_err(refusal)?;
                // Na mesma tarefa: com a tela desistindo do pedido no meio, o desenho já usado não volta como pronto.
                st.assistant_drawing.clear(Some(&id));
                Ok(view)
            });
            json!(view.await?)
        }
        _ => return Err(Error::new(404, "not_found", "rota do Assistente desconhecida")),
    };
    Ok(hangar_core::http::json_response(StatusCode::OK, value))
}

async fn seen(st: &Arc<AppState>) -> Result<Value, Error> {
    let drawing = st.assistant_drawing.view(true);
    // A tela relê o tempo todo enquanto desenha, e quem começou já tinha conta.
    if drawing.state == DrawingState::Drawing {
        return Ok(json!(drawing));
    }
    Ok(json!(st.assistant_drawing.view(run::find_accounts(st).await?.any())))
}

async fn start(st: &Arc<AppState>, req: Request) -> Result<Value, Error> {
    let sent = req.headers().get(header::CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).is_some_and(|kind| kind.starts_with("image/"));
    let (ask, photo) = if sent {
        let bytes = image_body(req).await?;
        (Ask::Photo, Some(super::blocking(move || clean_photo(&bytes).map_err(refusal)).await?))
    } else {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Describe {
            description: String,
        }
        let Describe { description } = body(req).await?;
        let description = description.trim().to_owned();
        if !(1..=DRAWING_DESCRIPTION_MAX).contains(&description.chars().count()) {
            return Err(Error::invalid(format!("descreva o personagem em até {DRAWING_DESCRIPTION_MAX} caracteres")));
        }
        (Ask::Description(description), None)
    };
    let accounts = run::find_accounts(st).await?;
    if !accounts.any() {
        return Err(Error::new(409, run::NO_CODEX, run::NO_CODEX_TEXT));
    }
    let order = run::Order { prompt: run::prompt(&ask), photo, accounts };
    let desk = &st.assistant_drawing;
    let stop = desk.begin(ask).ok_or_else(|| Error::new(409, "look_drawing_busy", "Já há um desenho em andamento nesta máquina."))?;
    let started = json!(desk.view(true));
    let drawing = tokio::spawn({
        let (st, stop) = (st.clone(), stop.clone());
        async move { run::draw(&st, order, stop).await }
    });
    let st = st.clone();
    tokio::spawn(async move {
        let end = drawing.await.unwrap_or_else(|_| End::failed("o desenho foi interrompido"));
        if let End::Failed(error) = &end {
            // O motivo fica só na tela: o `codex` pode repetir nele o que a pessoa escreveu.
            tracing::warn!(code = "look_drawing_failed", kind = %error.code, "o desenho do personagem não saiu");
        }
        st.assistant_drawing.finish(end);
        // Por último: quem cancela espera este sinal para ler o estado.
        drop(stop);
    });
    Ok(started)
}

fn gone() -> Error {
    Error::new(404, "look_drawing_gone", "Este desenho não existe mais.")
}

fn unread(error: io::Error) -> Error {
    if error.kind() == ErrorKind::NotFound { gone() } else { refusal(LookError::Io(error)) }
}

/// A foto e o desenho, fora dos anexos da conversa e da pasta da aparência.
fn folder(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("assistant").join("drawing")
}

/// Na subida: a foto e a imagem de quem o servidor anterior deixou no meio, e o desenho que ninguém usou.
pub(crate) fn sweep(hangar_dir: &Path) {
    let folder = folder(hangar_dir);
    for image in run::recorded(&folder) {
        remove(&image);
    }
    remove(&folder);
}

fn remove(folder: &Path) {
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            tracing::warn!(code = "look_drawing_left", kind = ?error.kind(), "a pasta de um desenho do personagem não pôde ser apagada");
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_previous_server_left_goes_away_at_startup() {
        let home = tempfile::tempdir().unwrap();
        sweep(home.path());
        let request = folder(home.path()).join("request-1");
        std::fs::create_dir_all(&request).unwrap();
        std::fs::write(request.join("photo.jpg"), "foto").unwrap();
        std::fs::write(folder(home.path()).join("ready-1.png"), "desenho").unwrap();
        let account = home.path().join(".codex");
        let images = account.join("generated_images");
        for thread in ["t-1", "t-2"] {
            std::fs::create_dir_all(images.join(thread)).unwrap();
            std::fs::write(images.join(thread).join("ig_1.png"), "imagem").unwrap();
        }
        for recorded in ["thread-t-1", "thread-.."] {
            std::fs::write(request.join(recorded), account.to_str().unwrap()).unwrap();
        }
        sweep(home.path());
        assert!(!folder(home.path()).exists() && home.path().join("assistant").exists());
        assert!(!images.join("t-1").exists(), "a imagem do pedido interrompido sai");
        assert!(images.join("t-2").exists(), "a de outra execução fica, e um nome que não é de pasta não apaga a conta");
    }
}
