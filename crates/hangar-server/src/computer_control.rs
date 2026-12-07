//! Rotas do Computer Use (`crates/hangar-computer-control-setup`): só o dono, conferido aqui; o
//! convidado recebe 403. `/install` só recusa (a instalação é sozinha).
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::Request,
    http::{Method, StatusCode},
    response::Response,
};
use hangar_computer_control_setup as setup;
use hangar_core::http::uvicorn_path;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::config_sync::runtime::RuntimeConfig;
use crate::routes::AppState;

const BODY_LIMIT: usize = 64 * 1024;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TestHostBody {
    host: String,
    #[serde(default)]
    proxy_command: String,
}

pub(crate) fn matches(method: &Method, path: &str) -> bool {
    matches!(
        // Variação de escrita do caminho não pode levar ao Python, que não confere o dono.
        (method.as_str(), uvicorn_path(path).as_str()),
        ("GET", "/api/computer-control" | "/api/computer-control/windows-setup")
            | ("PUT", "/api/computer-control")
            | ("POST", "/api/computer-control/targets" | "/api/computer-control/test-host" | "/api/computer-control/install")
    )
}

pub(crate) async fn route(st: Arc<AppState>, peer: SocketAddr, req: Request) -> Response {
    let headers = req.headers().clone();
    let mut response = reply(st, peer, req).await;
    crate::routes::cors(&headers, response.headers_mut());
    response
}

async fn reply(st: Arc<AppState>, peer: SocketAddr, req: Request) -> Response {
    match crate::routes::who(&st, peer, &req).await {
        Err(e) => return crate::auth::unavailable(e),
        Ok((_, Some(crate::share::caller::Caller::Guest(_)))) => {
            return hangar_core::http::detail(StatusCode::FORBIDDEN, "erro_fora_do_convite", "fora da sessão compartilhada", json!({}));
        }
        _ => {}
    }
    if let Err(response) = crate::routes::owner_gate(&st, peer, &req).await {
        return response;
    }
    let headers = req.headers().clone();
    let env = st.accounts.env.clone();
    let path = uvicorn_path(req.uri().path());
    let result = match path.as_str() {
        "/api/computer-control" if *req.method() == Method::PUT => {
            let Some(body) = body::<setup::SaveRequest>(req).await else {
                return crate::session_write::invalid_body(&headers);
            };
            let state = st.clone();
            blocking(&st, move |paths, facts, config| {
                // O env do Jev relido sob a trava: o que a página Jev gravou no meio não volta atrás.
                let jev = || -> Result<_, setup::Error> { Ok(RuntimeConfig::from_state(&state).map_err(setup::Error::io)?.jev_env()) };
                setup::save(paths, facts, &config.jev_aux(), &body, jev)
            })
            .await
        }
        // App antigo ainda tem o botão Instalar: o hcu agora chega sozinho, nada é feito aqui.
        "/api/computer-control/install" => {
            return hangar_core::http::detail(StatusCode::GONE, "erro_computer_control_update_app",
                "Atualize o app: o Computer Use agora é instalado sozinho", json!({}));
        }
        "/api/computer-control" => blocking(&st, |_, _, _| Ok(())).await,
        "/api/computer-control/targets" => {
            let Some(body) = body::<setup::TargetRequest>(req).await.filter(setup::TargetRequest::valid) else {
                return crate::session_write::invalid_body(&headers);
            };
            let state = st.clone();
            blocking(&st, move |paths, _, _| {
                setup::create_target(paths, &body)?;
                // Alvo novo liga o MCP sozinho; falha do registro vai ao diário, não à resposta.
                crate::computer_control_install::register_in(&state, paths);
                Ok(())
            })
            .await
        }
        "/api/computer-control/test-host" => {
            let Some(body) = body::<TestHostBody>(req).await else {
                return crate::session_write::invalid_body(&headers);
            };
            match ssh_program(&env).await {
                Ok(ssh) => setup::test_host(&body.host, &body.proxy_command, ssh.as_deref(), &env.base).await,
                Err(e) => Err(e),
            }
        }
        _ => {
            // Vários `host`: vale o último, como no FastAPI.
            let host = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
                .filter(|(k, _)| k == "host").last().map(|(_, v)| v.into_owned()).unwrap_or_default();
            let paths = setup::Paths::new(env.home.clone(), Vec::new());
            match ssh_program(&env).await {
                Ok(ssh) => setup::windows_setup(&paths, &host, ssh.as_deref(), &env.base).await,
                Err(e) => Err(e),
            }
        }
    };
    match result {
        Ok(value) => hangar_core::http::json_response(StatusCode::OK, value),
        Err(e) => hangar_core::http::detail(
            StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), e.code, &e.msg, e.params),
    }
}

/// A escrita (se houver) e o estado inteiro, fora do executor: tudo é disco e uma sonda de 0,5 s. Os
/// fatos e a configuração são lidos uma vez por pedido e servem à escrita e ao estado; só o Jev é relido
/// depois da escrita.
async fn blocking(
    st: &Arc<AppState>,
    write: impl FnOnce(&setup::Paths, &setup::Facts, &RuntimeConfig) -> Result<(), setup::Error> + Send + 'static,
) -> Result<Value, setup::Error> {
    let st = st.clone();
    tokio::task::spawn_blocking(move || {
        let paths = paths(&st)?;
        let config = RuntimeConfig::from_state(&st).map_err(setup::Error::io)?;
        let mut facts = facts(&st, &config);
        write(&paths, &facts, &config)?;
        // Outro pedido pode ter trocado o Jev antes da trava da escrita: a resposta leva o gravado.
        // A escrita já está no disco: releitura que falha não a torna erro, a resposta fica com o Jev lido antes.
        match RuntimeConfig::from_state(&st) {
            Ok(config) => facts.jev = config.jev_shown(),
            Err(error) => tracing::warn!(code = "computer_control_jev_reread_failed", %error, "Computer Use: Jev não relido após a escrita"),
        }
        setup::state(&paths, &facts)
    })
    .await
    .map_err(setup::Error::io)?
}

/// O `ssh` pelo PATH do servidor, como o `shutil.which`; a busca olha disco, então fora do executor.
async fn ssh_program(env: &crate::accounts::environment::AccountEnvironment) -> Result<Option<std::path::PathBuf>, setup::Error> {
    let env = env.clone();
    tokio::task::spawn_blocking(move || crate::cli_probe::resolve_program("ssh", &env)).await.map_err(setup::Error::io)
}

pub(crate) fn paths(st: &AppState) -> Result<setup::Paths, setup::Error> {
    account_paths(&st.accounts)
        .map_err(|e| setup::Error::io_caused(hangar_core::warn_cause::WarnCause::new("accounts_unavailable"), e))
}

/// `~/.claude.json` e o de cada conta do catálogo, menos a pasta padrão: a lista das rotas, do registro
/// e do `sync_jev`. A pasta cujo `.claude.json` a conta padrão lê (`CLAUDE_CONFIG_DIR` no servidor) entra
/// sempre, esteja ou não no catálogo.
pub(crate) fn account_paths(accounts: &crate::accounts::AccountService) -> Result<setup::Paths, String> {
    use crate::accounts::catalog::resolved;
    let home = &accounts.env.home;
    let default = resolved(&home.join(".claude"));
    let mut homes: Vec<std::path::PathBuf> = accounts.claude_accounts().map_err(|e| e.message)?
        .into_iter()
        .map(|(_, account)| account.home)
        .filter(|account| resolved(account) != default)
        .collect();
    let read_by_default = accounts.env.default_claude_json();
    let mut default_account = None;
    if let Some(dir) = read_by_default.parent().filter(|_| read_by_default != home.join(".claude.json")) {
        let dir_real = resolved(dir);
        match homes.iter().find(|account| resolved(account) == dir_real) {
            Some(account) => default_account = Some(account.clone()),
            None => { homes.push(dir.to_owned()); default_account = Some(dir.to_owned()); }
        }
    }
    let mut paths = setup::Paths::new(home.clone(), homes);
    paths.default_account = default_account;
    Ok(paths)
}

fn facts(st: &AppState, config: &RuntimeConfig) -> setup::Facts {
    let env = &st.accounts.env;
    setup::Facts {
        jev: config.jev_shown(),
        cliproxy_keys: crate::jev_aux::cliproxy_keys(&env.home),
        // A instalação do próprio Hangar fica fora do PATH: conta também a que o assistente instalou ou adotou.
        cliproxy_installed: crate::cli_probe::resolve_program("cli-proxy-api", env).is_some()
            || !matches!(
                hangar_cliproxy_setup::detect::state(
                    &hangar_cliproxy_setup::detect::Paths::new(&env.home),
                    env.base.get("PATH").map(std::ffi::OsStr::new),
                    &(st.cliproxy_units)(&env.home),
                ),
                hangar_cliproxy_setup::detect::Install::Absent
            ),
        hyprland: setup::hyprland_found(),
    }
}

async fn body<T: DeserializeOwned>(req: Request) -> Option<T> {
    let bytes = axum::body::to_bytes(req.into_body(), BODY_LIMIT).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}
