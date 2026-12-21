//! Rotas HTTP `/api/ardia` e `/api/ardia/install` (só do dono).
use std::{
    net::SocketAddr,
    sync::{Arc, LazyLock},
};

use axum::{
    body::to_bytes,
    extract::{ConnectInfo, Request, State},
    http::{Method, StatusCode},
    response::Response,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    detect,
    install::{Busy, Installer},
    update,
};
use crate::{routes::AppState, session_write::json_response};

fn error_response(status: StatusCode, code: &str, msg: &str) -> Response {
    hangar_core::http::detail(status, code, msg, json!({}))
}

/// Uma máquina, uma instalação do Ardia por vez: o estado sobrevive a sair e voltar da página Beta.
static INSTALLER: LazyLock<Installer> = LazyLock::new(Installer::default);

/// Tarefa de fundo que mantém o Ardia atualizado, na mesma vez das instalações desta página.
pub async fn keep_updated(home: std::path::PathBuf, hangar_dir: std::path::PathBuf) {
    update::run(&INSTALLER, home, hangar_dir).await;
}

pub fn matches(method: &Method, path: &str) -> bool {
    (matches!(*method, Method::GET | Method::PUT) && path == "/api/ardia")
        || (*method == Method::POST && path == "/api/ardia/install")
}

async fn status_payload(st: &AppState) -> Result<Value, Response> {
    let home = st.accounts.env.home.clone();
    let hangar_dir = st.hangar_dir.clone();
    let detected = tokio::task::spawn_blocking(move || {
        let config = super::read_config(&hangar_dir);
        let det = detect::detect(&home, &hangar_dir);
        (config, det)
    })
    .await;
    let (config, det) = match detected {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(%error, "ardia: leitura da instalação caiu");
            return Err(error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "ardia_detect_failed",
                "falha interna ao verificar a instalação do Ardia",
            ));
        }
    };
    // Sem `update` a tela não mostra a opção: instalação que o Hangar não sabe atualizar.
    let update = match update::source(&det.state).await {
        Ok(source) => source.map(|_| update::status()),
        Err(failure) => {
            tracing::warn!(code = failure.code, detail = %failure.detail, "ardia: não consegui ver como o Ardia foi instalado");
            Some(update::status())
        }
    };
    Ok(json!({
        "enabled": config.enabled,
        "auto_update": config.auto_update,
        "update": update,
        "state": det.state.kind(),
        "version": det.state.version(),
        "browser_path": det.state.path().map(|p| p.display().to_string()),
        "cli_installed": det.cli_path.is_some(),
        "cli_path": det.cli_path.map(|p| p.display().to_string()),
        "skill_installed": det.skill_installed,
        "platform_supported": det.platform_supported,
        "job": INSTALLER.job(),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateBody {
    enabled: Option<bool>,
    auto_update: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallBody {
    #[serde(default = "default_enable")]
    enable: bool,
}

impl Default for InstallBody {
    fn default() -> Self {
        Self { enable: default_enable() }
    }
}

fn default_enable() -> bool {
    true
}

/// `GET` e `PUT /api/ardia`: consulta e altera o interruptor do Ardia (Beta).
pub async fn handle(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let owner = st.edge().owner_only(peer, &request, ("ardia_owner_only", "Só o dono pode configurar o Ardia."));
    if let Err(response) = owner.await {
        return response;
    }
    if *request.method() == Method::GET {
        return match status_payload(&st).await {
            Ok(payload) => json_response(StatusCode::OK, payload),
            Err(response) => response,
        };
    }
    let body = match to_bytes(request.into_body(), 8 * 1024).await {
        Ok(bytes) => bytes,
        Err(_) => return error_response(StatusCode::BAD_REQUEST, "ardia_invalid_body", "corpo inválido"),
    };
    let parsed = match serde_json::from_slice::<UpdateBody>(&body) {
        Ok(value) if value.enabled.is_some() || value.auto_update.is_some() => value,
        _ => return error_response(StatusCode::BAD_REQUEST, "ardia_invalid_body", "informe {\"enabled\": true|false} ou {\"auto_update\": true|false}"),
    };
    let hangar_dir = st.hangar_dir.clone();
    let home = st.accounts.env.home.clone();
    let enabled = parsed.enabled == Some(true);
    let saved = tokio::task::spawn_blocking(move || -> std::io::Result<(detect::Detection, Option<bool>)> {
        let mut choice = None;
        if let Some(on) = parsed.enabled {
            choice = INSTALLER.save_enabled_explicit(&hangar_dir, on)?.then_some(true);
        }
        if let Some(on) = parsed.auto_update {
            INSTALLER.save_auto_update(&hangar_dir, on)?;
            choice = Some(on);
        }
        if enabled {
            detect::sync_agent_skills(&home);
        }
        Ok((detect::detect(&home, &hangar_dir), choice))
    })
    .await;
    match saved {
        Ok(Ok((det, choice))) => {
            // Se o navegador já está instalado mas falta a CLI ou a skill (ou a última tentativa parou nelas), dispara a instalação complementar em background.
            if enabled && det.state.installed() && (det.cli_path.is_none() || !det.skill_installed || INSTALLER.skills_failed()) && !INSTALLER.busy() {
                let _ = INSTALLER.start_cli_only(st.accounts.env.home.clone(), st.hangar_dir.clone());
            }
            // Depois da instalação da CLI: as duas usam a mesma vez, e a atualização sabe esperar.
            if let Some(on) = choice {
                update::choice_changed(on);
            }
            match status_payload(&st).await {
                Ok(payload) => json_response(StatusCode::OK, payload),
                Err(response) => response,
            }
        }
        Ok(Err(error)) => {
            tracing::warn!(%error, "ardia: não consegui gravar preferência");
            error_response(StatusCode::SERVICE_UNAVAILABLE, "ardia_save_failed", "não foi possível salvar a preferência do Ardia")
        }
        Err(error) => {
            tracing::error!(%error, "ardia: gravação da preferência caiu");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "ardia_save_failed", "falha interna ao salvar a preferência")
        }
    }
}

/// `POST /api/ardia/install`: inicia a instalação automática do Ardia + CLI + skill em segundo plano.
pub async fn handle_install(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let owner = st.edge().owner_only(peer, &request, ("ardia_owner_only", "Só o dono pode instalar o Ardia."));
    if let Err(response) = owner.await {
        return response;
    }
    let body = match to_bytes(request.into_body(), 8 * 1024).await {
        Ok(bytes) => bytes,
        Err(_) => return error_response(StatusCode::BAD_REQUEST, "ardia_invalid_body", "corpo inválido"),
    };
    let parsed: InstallBody = if body.is_empty() {
        InstallBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(value) => value,
            Err(_) => return error_response(StatusCode::BAD_REQUEST, "ardia_invalid_body", "corpo inválido"),
        }
    };
    match INSTALLER.start_install(st.accounts.env.home.clone(), st.hangar_dir.clone(), parsed.enable) {
        Ok(()) => match status_payload(&st).await {
            Ok(payload) => json_response(StatusCode::ACCEPTED, payload),
            Err(response) => response,
        },
        Err(Busy) => error_response(StatusCode::CONFLICT, "ardia_install_busy", "já existe uma instalação do Ardia em andamento"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_body_empty_and_empty_object_default_to_enable_true() {
        assert!(InstallBody::default().enable);
        assert!(serde_json::from_str::<InstallBody>("{}").unwrap().enable);
        assert!(!serde_json::from_str::<InstallBody>(r#"{"enable":false}"#).unwrap().enable);
    }
}
