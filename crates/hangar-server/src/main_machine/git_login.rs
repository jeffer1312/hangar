//! O login do Git vai da principal a uma máquina, e só quando a pessoa manda. O app diz qual site; a senha só anda na resposta de
//! uma máquina à outra.
use std::{collections::BTreeSet, io, path::Path, sync::Arc};

use axum::{extract::Request, http::{Method, StatusCode}, response::{IntoResponse, Response}};
use hangar_git_login::{Git, Login, Refused, site_of, valid_site};
use hangar_main_machine::Role;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    blocking, cycle,
    differences::Failure,
    routes::{body, commanding, failure, invalid, taking_part, unreadable},
};
use crate::{config_sync::{http::context, source::read_json}, routes::AppState, session_write::json_response};

pub(super) const PATH: &str = "/api/main-machine/git-login";
/// A entrega de uma máquina a outra: a única resposta que leva a senha.
pub(super) const DELIVER: &str = "/api/main-machine/git-login/deliver";
/// Cada site é um comando do Git.
const MAX_SITES: usize = 16;
const MAX_REPLY: usize = 16 * 1024;

#[derive(Deserialize)]
struct Wanted {
    site: String,
}

#[derive(Deserialize, Serialize)]
struct Order {
    machine: String,
    site: String,
}

/// Os sites de onde as lojas de plugins daqui são baixadas.
fn shops(claude: &Path) -> io::Result<BTreeSet<String>> {
    let read = |path: &Path| read_json(path).map_err(|error| io::Error::other(error.code));
    let known = read(&claude.join("plugins/known_marketplaces.json"))?;
    let settings = read(&claude.join("settings.json"))?;
    let shops = [&known, &settings["extraKnownMarketplaces"]].into_iter().filter_map(Value::as_object).flat_map(|shops| shops.values());
    let site = |shop: &Value| match shop["source"]["source"].as_str() {
        Some("github") => Some("github.com".to_owned()),
        Some("git" | "url") => site_of(shop["source"]["url"].as_str()?),
        _ => None,
    };
    Ok(shops.filter_map(site).collect())
}

/// Em quais sites o Git daqui tem login: nos perguntados ou, sem pergunta, nos das lojas daqui.
pub(super) async fn list(st: &Arc<AppState>, query: Option<&str>) -> Result<Response, Response> {
    let asked = crate::auth::query_param(query, "sites");
    let sites: BTreeSet<String> = match asked {
        Some(asked) => asked.split(',').filter(|site| !site.is_empty()).map(str::to_owned).collect(),
        None => blocking(st, |st| shops(Path::new(&context(st).roots.claude))).await.map_err(|error| unreadable(&error))?,
    };
    if !sites.iter().all(|site| valid_site(site)) {
        return Err(invalid());
    }
    let git = Git::new(&st.accounts.env.home);
    let rows = sites.iter().take(MAX_SITES).map(async |site| json!({"site": site, "ready": git.has(site).await}));
    let rows: Vec<Value> = futures_util::future::join_all(rows).await;
    Ok(json_response(StatusCode::OK, json!({"sites": rows})))
}

/// O app manda esta máquina buscar o login de um site na principal dela.
pub(super) async fn bring(st: &Arc<AppState>, request: Request) -> Result<Response, Response> {
    let Wanted { site } = body(request).await?;
    let standing = taking_part(st).await?;
    if standing.role == Role::Main || !valid_site(&site) {
        return Err(invalid());
    }
    let order = serde_json::to_vec(&Order { machine: standing.id, site: site.clone() }).map_err(|error| unreadable(&error.into()))?;
    let reply = st.peers.send_secret(true, &standing.choice.main, Method::POST, DELIVER, Some((order, "application/json")), MAX_REPLY).await;
    let stored = match reply {
        Ok((_, raw)) => match serde_json::from_slice::<Login>(&raw) {
            Ok(login) => Git::new(&st.accounts.env.home).store(&site, &login).await.map_err(|refused| refused.code().to_owned()),
            Err(_) => Err(Refused::Unavailable.code().to_owned()),
        },
        Err(error) => {
            cycle::heard(st, &error).await;
            Err(Failure::from(cycle::refused_with(&error)).code)
        }
    };
    match stored {
        Ok(()) => {
            tracing::info!(site, "máquina principal: login do Git guardado nesta máquina");
            Ok(json_response(StatusCode::OK, json!({"stored": true})))
        }
        Err(cause) => {
            tracing::warn!(code = "main_machine_git_login_failed", site, cause, "máquina principal: o login do Git não chegou a esta máquina");
            Err(failure(StatusCode::CONFLICT, &cause, "o login do Git não chegou a esta máquina", None))
        }
    }
}

/// Na principal: entrega o login a uma máquina que a segue.
pub(super) async fn deliver(st: &Arc<AppState>, request: Request) -> Result<Response, Response> {
    let Order { machine, site } = body(request).await?;
    commanding(st, &machine).await?;
    if machine.is_empty() || !valid_site(&site) {
        return Err(invalid());
    }
    let login = Git::new(&st.accounts.env.home).read(&site).await.map_err(|refused| failure(StatusCode::CONFLICT, refused.code(), "não há login do Git para entregar", None))?;
    tracing::info!(machine, site, "máquina principal: login do Git entregue");
    let raw = serde_json::to_vec(&login).map_err(|error| unreadable(&error.into()))?;
    Ok(([("content-type", "application/json"), ("cache-control", "no-store")], raw).into_response())
}
