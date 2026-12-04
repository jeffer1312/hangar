//! Worktrees e suas preferências, com fontes locais de sessões e conversas.
use crate::routes::AppState;
use axum::{
    extract::Request,
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use hangar_workspace::worktrees::{self, Session};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, sync::Arc, time::Duration};

const CONTEXT: &str = "worktrees_context";

#[derive(Deserialize, Clone)]
pub(crate) struct Context {
    pub roots: Vec<String>,
    pub cwds: Vec<String>,
    pub sessions: Vec<Session>,
    pub project_bases: Vec<String>,
    #[serde(default)]
    pub activities: Option<Vec<Activity>>,
}

#[derive(Clone, Deserialize)]
pub(crate) struct Activity {
    pub cwd: String,
    pub mtime: f64,
}

const ROUTES: &[(&str, &str)] = &[
    ("/api/worktrees", "GET"), ("/api/worktrees/detail", "GET"),
    ("/api/worktrees/settings", "GET"), ("/api/worktrees/settings", "PUT"),
    ("/api/worktrees/create", "POST"), ("/api/worktrees/delete", "POST"),
    ("/api/worktrees/delete-merged", "POST"), ("/api/worktrees/fetch", "POST"),
];

pub fn matches(_method: &Method, path: &str) -> bool {
    let path = crate::workspace_http::decoded(path);
    path == "/api/worktrees" || path.starts_with("/api/worktrees/")
}

pub async fn route(st: Arc<AppState>, peer: std::net::SocketAddr, req: Request) -> Response {
    let headers = req.headers().clone();
    let method = req.method().clone();
    let mut response = route_inner(st, peer, req).await;
    crate::routes::cors(&headers, response.headers_mut());
    crate::http_route_response::suppress_head(&method, &mut response);
    response
}

async fn route_inner(st: Arc<AppState>, peer: std::net::SocketAddr, req: Request) -> Response {
    let path = crate::workspace_http::decoded(req.uri().path());
    if path.trim_end_matches('/') == "/api/worktrees/fetch" { return crate::worktree_fetch::route(st, peer, req).await; }
    if let Some(response) = crate::http_cors::preflight(req.method(), req.headers()) { return response; }
    let decision = crate::http_contract::resolve(ROUTES, req.method().as_str(), &path);
    let forward = crate::routes::forward_for(&st, peer, &req);
    if let Some(response) = crate::http_route_response::response(&decision, req.method(), req.uri(), req.headers(), forward.https, "") {
        return response;
    }
    // O convidado com login trabalha nos repositórios da pasta dele; as preferências são do dono.
    let login = req.extensions().get::<crate::login_guests::gate::Login>().map(|login| login.guest.clone())
        .filter(|_| path != "/api/worktrees/settings");
    match crate::routes::who(&st, peer, &req).await {
        Err(error) => return crate::auth::unavailable(error),
        Ok((_, Some(crate::share::caller::Caller::Guest(_)))) if login.is_none() => return response(
            json!({"detail":if matches!(path.as_ref(), "/api/worktrees" | "/api/worktrees/detail") {
                "convidado não acessa worktrees"
            } else { "worktrees pertencem ao dono" }}), 403),
        _ => {}
    }
    if login.is_none() && let Err(response) = crate::routes::owner_gate(&st, peer, &req).await { return response; }
    public_as(st, req, login).await
}

/// A pasta do convidado com login, real: a única raiz dele.
fn guest_root(guest: &crate::login_guests::store::Guest) -> String {
    hangar_workspace::real(&guest.root).to_string_lossy().into_owned()
}

/// O contexto visto pelo convidado: a pasta dele como única raiz. `show`: a lista e o detalhe só
/// nomeiam sessões que ele vê; a remoção conserva todas, para não apagar a pasta de outra.
fn confine(st: &AppState, mut ctx: Context, guest: Option<&crate::login_guests::store::Guest>, show: bool) -> Context {
    let Some(guest) = guest else { return ctx };
    let root = guest_root(guest);
    ctx.cwds.retain(|cwd| hangar_workspace::real(Path::new(cwd)).starts_with(&root));
    if show { ctx.sessions.retain(|s| st.login_guests.store.visible(Some(guest), &s.name, None)); }
    ctx.roots = vec![root];
    ctx
}

type Guest = crate::login_guests::store::Guest;

/// O convidado só alcança repositório e worktree com caminho real dentro da pasta dele.
fn reach(guest: Option<&Guest>, path: &str) -> hangar_workspace::Result<()> {
    guest.map_or(Ok(()), |guest| worktrees::guest_inside(path, &guest_root(guest)))
}

/// `reach` de um repositório em que o git vai agir: o principal dele também precisa estar na pasta.
fn reach_repo(guest: Option<&Guest>, path: &str) -> hangar_workspace::Result<()> {
    guest.map_or(Ok(()), |guest| worktrees::guest_inside_repo(path, &guest_root(guest)))
}

/// A lista do convidado sem as worktrees de fora da pasta dele, nem o repositório que ficou sem nenhuma.
fn keep_inside(repos: &mut Value, guest: &Guest) {
    let root = guest_root(guest);
    let Some(list) = repos.as_array_mut() else { *repos = json!([]); return };
    for repo in list.iter_mut() {
        if let Some(found) = repo["worktrees"].as_array_mut() {
            found.retain(|w| w["path"].as_str().is_some_and(|p| worktrees::guest_inside(p, &root).is_ok()));
        }
    }
    list.retain(|repo| repo["worktrees"].as_array().is_some_and(|found| !found.is_empty()));
}

fn response(value: Value, status: u16) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        [(header::CONTENT_TYPE, "application/json")],
        value.to_string(),
    )
        .into_response()
}

/// Como o `bool` do FastAPI; valor fora disso fica com o 422 dele.
fn flag(value: Option<&String>) -> Option<bool> {
    match value.map(|s| s.to_lowercase()).as_deref() {
        None => Some(true),
        Some("1" | "true" | "on" | "yes" | "t" | "y") => Some(true),
        Some("0" | "false" | "off" | "no" | "f" | "n") => Some(false),
        _ => None,
    }
}

pub(crate) async fn context(st: &Arc<AppState>) -> Result<Context, &'static str> {
    crate::worktree_context::load(st.clone()).await
}

/// Não rodou: 503 com código e motivo, como as outras rotas do Rust; o Python nunca atende.
fn refuse(st: &AppState, route: &str, code: &'static str, motivo: &str) -> Response {
    let msg = if code == hangar_workspace::BUSY {
        "Git ocupado, tente em instantes.".to_owned()
    } else {
        format!("Lista de worktrees indisponível: {motivo}.")
    };
    if crate::warn_limit::allow(None, &format!("{code}:{motivo}")) {
        tracing::warn!(route = %route, code, motivo = %motivo, "worktrees recusado");
    }
    // O diário só leva frase fixa; o motivo separa as causas.
    let reason = match motivo {
        "configuracao" => "configuração das fontes de worktrees indisponível",
        "sessoes" => "descoberta local de sessões indisponível",
        "leitura" => "leitura das fontes de worktrees interrompida",
        "relogio" => "relógio indisponível para ler a atividade",
        "vagas cheias" => "vagas cheias",
        "pânico na leitura" => "pânico na leitura",
        _ => "lista de worktrees indisponível",
    };
    st.diag.report("rust.worktrees_failed", "", code, reason);
    let mut resp = response(
        json!({"ok":false,"error_code":code,"message":msg,
            "detail":{"code":code,"params":{"motivo":motivo},"msg":msg}}),
        503,
    );
    if code == hangar_workspace::BUSY {
        resp.headers_mut()
            .insert(header::RETRY_AFTER, header::HeaderValue::from_static("2"));
    }
    resp
}

pub async fn public(st: Arc<AppState>, req: Request) -> Response { public_as(st, req, None).await }

async fn public_as(st: Arc<AppState>, req: Request, guest: Option<crate::login_guests::store::Guest>) -> Response {
    let route = crate::workspace_http::decoded(req.uri().path()).into_owned();
    if req.method() == Method::POST && route == "/api/worktrees/fetch" {
        return crate::worktree_fetch::public_as(st, req, guest.as_ref().map(guest_root)).await;
    }
    if route == "/api/worktrees/settings" {
        return settings(st, req).await;
    }
    if req.method() == Method::POST {
        return mutation(st, req, route, guest).await;
    }
    let params = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
        .into_owned()
        .collect::<HashMap<String, String>>();
    let detail = route == "/api/worktrees/detail";
    let measure = flag(params.get("sizes"));
    let path = params.get("path").cloned();
    // Pedido malformado: o 422 do FastAPI, no formato que os clientes já leem.
    if (detail && path.is_none()) || (!detail && measure.is_none()) {
        return response(json!({"detail":"parâmetros de worktrees inválidos"}), 422);
    }
    let ctx = match context(&st).await {
        Ok(ctx) => ctx,
        Err(motivo) => return refuse(&st, &route, CONTEXT, motivo),
    };
    // Sem vaga de leitura: quem limita os `git` da lista é o teto global do núcleo, e pedido
    // que espera por ele não vira 503 de "ocupado" como no Python, que também esperava.
    let repo = params.get("repo").cloned();
    let home = st.origins_home.clone();
    let reader = st.clone();
    let done = tokio::task::spawn_blocking(move || -> hangar_workspace::Result<(Value, bool)> {
        let ctx = confine(&reader, ctx, guest.as_ref(), true);
        // Prazo ilegível só desliga o aviso de inatividade; a lista continua de pé.
        let inactive_days = hangar_workspace::worktree_settings::WorktreeSettings::load_at(
            &home.join(".hangar/worktree-settings.json"),
        )
        .map(|s| s.inactive_days);
        let value = if detail {
            let path = path.unwrap_or_default();
            if let Some(guest) = guest.as_ref() { worktrees::guest_inside_worktree(&path, &guest_root(guest))?; }
            worktrees::status_allowed(
                &path,
                &ctx.roots,
                &ctx.sessions,
                true,
                &ctx.project_bases,
            )
        } else {
            let repo = repo
                .map(|r| reach_repo(guest.as_ref(), &r).and_then(|()| worktrees::allowed_repo(&r, &ctx.roots)))
                .transpose()?;
            worktrees::refresh_discovery(&ctx.roots, worktrees::DISCOVERY_SCREEN_FRESH);
            let mut repos = worktrees::list_all(
                &ctx.cwds,
                &ctx.sessions,
                Some(&ctx.roots),
                repo.as_deref(),
                measure.unwrap_or(true),
                &ctx.project_bases,
            );
            if let Some(guest) = guest.as_ref() { keep_inside(&mut repos, guest); }
            let problem=worktrees::discovery_problem(&ctx.roots);
            Ok(json!({"repos": repos,"warning":problem.map(|_|"worktree_discovery_incomplete"),"discovery_partial":problem.is_some(),"discovery_problem":problem}))
        }?;
        let unreadable = inactive_days.is_err();
        Ok((with_inactive_days(value, inactive_days.unwrap_or(None), detail), unreadable))
    })
    .await;
    match done {
        Ok(Ok((value, unreadable))) => {
            if unreadable {
                if crate::warn_limit::allow(None, "worktree_settings_unreadable") {
                    tracing::warn!(route = %route, "worktrees: prazo de inatividade ilegível, aviso desligado");
                }
                st.diag.report(
                    "rust.worktrees_failed",
                    "",
                    hangar_workspace::UNAVAILABLE,
                    "configuração de worktrees ilegível",
                );
            }
            response(value, 200)
        }
        // Recusa de caminho: o mesmo `{"detail": ...}` do HTTPException do Python.
        Ok(Err(e)) => response(json!({"detail": e.detail}), e.status),
        Err(e) => {
            tracing::error!(panic = e.is_panic(), "worktrees: leitura não terminou");
            refuse(
                &st,
                &route,
                hangar_workspace::UNAVAILABLE,
                "pânico na leitura",
            )
        }
    }
}

fn with_inactive_days(mut value: Value, inactive_days: Option<u16>, detail: bool) -> Value {
    if detail {
        value["inactive_days"] = json!(inactive_days);
    } else if let Some(repos) = value["repos"].as_array_mut() {
        for repo in repos {
            if let Some(worktrees) = repo["worktrees"].as_array_mut() {
                for worktree in worktrees {
                    worktree["inactive_days"] = json!(inactive_days);
                }
            }
        }
    }
    value
}

async fn body<T: serde::de::DeserializeOwned>(req: Request) -> hangar_workspace::Result<T> {
    let bytes = tokio::time::timeout(
        Duration::from_secs(6),
        axum::body::to_bytes(req.into_body(), 64 * 1024),
    )
    .await
    .map_err(|_| hangar_workspace::error(422, "corpo de worktrees inválido"))?
    .map_err(|_| hangar_workspace::error(422, "corpo de worktrees inválido"))?;
    serde_json::from_slice(&bytes)
        .map_err(|_| hangar_workspace::error(422, "corpo de worktrees inválido"))
}
fn result(value: hangar_workspace::Result<Value>) -> Response {
    match value {
        Ok(v) => response(v, 200),
        Err(e) => response(json!({"detail":e.detail}), e.status),
    }
}
async fn settings(st: Arc<AppState>, req: Request) -> Response {
    use hangar_workspace::worktree_settings::WorktreeSettings;
    let file = st.origins_home.join(".hangar/worktree-settings.json");
    let home = st.origins_home.clone();
    let update = if req.method() == Method::PUT {
        match body::<WorktreeSettings>(req).await {
            Ok(v) => Some(v),
            Err(e) => return result(Err(e)),
        }
    } else {
        None
    };
    let done = tokio::task::spawn_blocking(move || {
        if let Some(settings) = update {
            settings.save_at(&file, &home)?;
            Ok(json!(settings))
        } else {
            let settings = WorktreeSettings::load_at(&file)?;
            settings.location_path(&home)?;
            Ok(json!(settings))
        }
    })
    .await;
    result(done.unwrap_or_else(|_| {
        Err(hangar_workspace::error(
            503,
            "configuração de worktrees indisponível",
        ))
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    repo: String,
    branch: String,
    name: String,
    #[serde(default)]
    new_branch: bool,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    fetch: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delete {
    repo: String,
    path: String,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    delete_branch: bool,
    #[serde(default)]
    keep_branch: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteMerged {
    repo: String,
    #[serde(default)]
    paths: Option<Vec<String>>,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    lossy: Option<Vec<String>>,
    #[serde(default)]
    ready_only: bool,
}

pub(crate) async fn fresh_context(st: &Arc<AppState>) -> hangar_workspace::Result<Context> {
    let mut ctx = context(st)
        .await
        .map_err(|reason| hangar_workspace::error(503, if reason == "sessoes" {
            "terminais de worktrees indisponíveis"
        } else { "fatos de worktrees indisponíveis" }))?;
    let (panes, problem) = st
        .list
        .env()
        .mux
        .list_panes_checked()
        .await
        .map_err(|_| hangar_workspace::error(503, "terminais de worktrees indisponíveis"))?;
    if problem.is_some() {
        return Err(hangar_workspace::error(
            503,
            "terminais de worktrees ilegíveis",
        ));
    }
    let panes = live_panes(&ctx.sessions, panes)?;
    ctx.sessions.extend(panes.into_iter().map(|p| Session {
        name: p.session,
        cwd: Some(p.cwd),
        ..Session::default()
    }));
    Ok(ctx)
}

/// Pasta desconhecida trava a remoção. Terminal morto não tem processo nem pasta e não prende nada,
/// nem a sessão que só tem terminais mortos.
fn live_panes(
    sessions: &[Session],
    panes: Vec<crate::list::mux::Pane>,
) -> hangar_workspace::Result<Vec<crate::list::mux::Pane>> {
    // Morto que ainda informa pasta continua protegendo essa pasta.
    let gone = |p: &crate::list::mux::Pane| p.dead && p.cwd.is_empty();
    let only_dead = |name: &str| {
        let mut own = panes.iter().filter(|p| p.session == name).peekable();
        own.peek().is_some() && own.all(gone)
    };
    if sessions.iter().any(|s| {
        !only_dead(&s.name)
            && [
                s.cwd.as_deref(),
                s.git_cwd.as_deref(),
                s.worktree_path.as_deref(),
            ]
            .into_iter()
            .flatten()
            .all(|p| p.is_empty())
    }) {
        return Err(hangar_workspace::error(
            503,
            "pasta de sessão desconhecida; remoção conservada",
        ));
    }
    let panes: Vec<_> = panes.into_iter().filter(|p| !gone(p)).collect();
    if panes.iter().any(|p| p.cwd.is_empty()) {
        return Err(hangar_workspace::error(
            503,
            "terminais de worktrees ilegíveis",
        ));
    }
    Ok(panes)
}

pub(crate) fn final_context(
    st: &Arc<AppState>,
    runtime: &tokio::runtime::Handle,
    path: &str,
) -> hangar_workspace::Result<Context> {
    final_context_as(st, runtime, path, None)
}

fn final_context_as(
    st: &Arc<AppState>,
    runtime: &tokio::runtime::Handle,
    path: &str,
    guest: Option<&crate::login_guests::store::Guest>,
) -> hangar_workspace::Result<Context> {
    let ctx = confine(st, runtime.block_on(fresh_context(st))?, guest, false);
    reach(guest, path)?;
    worktrees::allowed_worktree(path, &ctx.roots)?;
    if hangar_workspace::worktree_cleanup::in_use(path, &ctx.sessions) {
        return Err(hangar_workspace::error(
            409,
            "sessão ou terminal abriu dentro da worktree",
        ));
    }
    Ok(ctx)
}

async fn mutation(st: Arc<AppState>, req: Request, route: String, guest: Option<crate::login_guests::store::Guest>) -> Response {
    if route == "/api/worktrees/create" {
        let b = match body::<Create>(req).await {
            Ok(v) => v,
            Err(e) => return result(Err(e)),
        };
        let ctx = match context(&st).await {
            Ok(ctx) => confine(&st, ctx, guest.as_ref(), false),
            Err(_) => {
                return result(Err(hangar_workspace::error(
                    503,
                    "fatos de worktrees indisponíveis",
                )));
            }
        };
        // A pasta de worktrees do dono fica fora da do convidado, onde ele não abriria sessão.
        let guest_location = guest.as_ref().map(|g| Path::new(&guest_root(g)).join(".worktrees"));
        let done = tokio::task::spawn_blocking(move || {
            reach_repo(guest.as_ref(), &b.repo)?;
            let repo = worktrees::allowed_repo(&b.repo, &ctx.roots)?;
            let root = ctx
                .roots
                .iter()
                .filter(|r| Path::new(&repo).starts_with(hangar_workspace::real(Path::new(r))))
                .max_by_key(|r| r.len())
                .ok_or_else(|| hangar_workspace::error(403, "root not allowed"))?;
            let name = crate::list::discover_other::sanitize_session_name(&b.name);
            if b.repo.is_empty() || b.branch.is_empty() || name.is_empty() {
                return Err(hangar_workspace::error(400, "nome de pasta inválido"));
            }
            if b.fetch {
                hangar_workspace::git::network_checked(
                    Path::new(&repo),
                    &["fetch", "--all", "--prune"],
                )?;
            }
            let location = match guest_location {
                Some(location) => {
                    // ponytail: confere antes do `git worktree add`; troca por link no meio exige escrever na pasta
                    // dela durante a criação. Fechar de vez pede criar o caminho sem seguir links (openat/O_NOFOLLOW).
                    hangar_workspace::git::confined_target(Path::new(&repo), Path::new(root), &location, &name)?;
                    location
                }
                None => hangar_workspace::worktree_settings::WorktreeSettings::load_at(
                    &st.origins_home.join(".hangar/worktree-settings.json"),
                )?.location_path(&st.origins_home)?,
            };
            let created = hangar_workspace::git::create_worktree_at(
                Path::new(&repo),
                &b.branch,
                &name,
                Path::new(root),
                b.new_branch,
                b.base.as_deref(),
                &location,
            )?;
            if created[1] != true {
                return Err(hangar_workspace::error(
                    409,
                    "essa branch já é a da pasta principal",
                ));
            }
            st.list.invalidate();
            Ok(json!({"path":created[0]}))
        })
        .await;
        // Caiu no meio: pode já ter mexido no disco, então não é a recusa 503 de antes de agir.
        return result(done.unwrap_or_else(|_| {
            Err(hangar_workspace::error(
                500,
                "criação de worktree indisponível",
            ))
        }));
    }
    if route == "/api/worktrees/delete" {
        let b = match body::<Delete>(req).await {
            Ok(v) => v,
            Err(e) => return result(Err(e)),
        };
        let ctx = match fresh_context(&st).await {
            Ok(ctx) => confine(&st, ctx, guest.as_ref(), false),
            Err(e) => return result(Err(e)),
        };
        let runtime = tokio::runtime::Handle::current();
        let done = tokio::task::spawn_blocking(move || {
            reach_repo(guest.as_ref(), &b.repo)?;
            reach(guest.as_ref(), &b.path)?;
            let repo = worktrees::allowed_repo(&b.repo, &ctx.roots)?;
            let path = worktrees::allowed_repo(&b.path, &ctx.roots)?;
            let guard = |path: &str| final_context_as(&st, &runtime, path, guest.as_ref()).map(|_| ());
            let value = hangar_workspace::worktree_cleanup::remove_with_guard(
                &repo,
                &path,
                &ctx.sessions,
                &ctx.project_bases,
                &st.origins_home,
                hangar_workspace::worktree_cleanup::RemoveOptions {
                    confirm: b.confirm,
                    delete_branch: b.delete_branch,
                    keep_branch: b.keep_branch,
                    ..Default::default()
                },
                &guard,
            );
            st.list.invalidate();
            value
        })
        .await;
        return result(done.unwrap_or_else(|_| {
            Err(hangar_workspace::error(
                500,
                "remoção de worktree indisponível",
            ))
        }));
    }
    let b = match body::<DeleteMerged>(req).await {
        Ok(v) => v,
        Err(e) => return result(Err(e)),
    };
    if b.confirm && b.paths.is_none() {
        return result(Err(hangar_workspace::error(
            422,
            "confirmar exige a lista das worktrees mostradas",
        )));
    }
    let ctx = match fresh_context(&st).await {
        Ok(ctx) => confine(&st, ctx, guest.as_ref(), false),
        Err(e) => return result(Err(e)),
    };
    let roots = ctx.roots.clone();
    let repo = b.repo.clone();
    let scope = guest.clone();
    let (main,paths)=match tokio::task::spawn_blocking(move || -> hangar_workspace::Result<_> {
        reach_repo(scope.as_ref(), &repo)?;
        let repo=worktrees::allowed_repo(&repo,&roots)?;
        let root=worktrees::repo_root_of(&repo).unwrap_or_else(||repo.clone());
        let main=worktrees::main_repo_of(&root);
        let mut paths=worktrees::worktree_paths(&main);
        paths.retain(|path| reach(scope.as_ref(), path).is_ok());
        Ok((main,paths))
    }).await {
        Ok(Ok(value))=>value,
        Ok(Err(e))=>return result(Err(e)),
        Err(_)=>return result(Err(hangar_workspace::error(503,"repositório indisponível"))),
    };
    let mut removed = Vec::new();
    for path in paths {
        if b.paths.as_ref().is_some_and(|paths| {
            !paths.iter().any(|p| {
                hangar_workspace::real(Path::new(p)) == hangar_workspace::real(Path::new(&path))
            })
        }) {
            continue;
        }
        let ctx = match fresh_context(&st).await {
            Ok(ctx) => confine(&st, ctx, guest.as_ref(), false),
            Err(e) => return result(Err(e)),
        };
        let home = st.origins_home.clone();
        let guest = guest.clone();
        let path = path.clone();
        let repo = main.clone();
        let confirm = b.confirm
            && b.lossy.as_ref().is_some_and(|paths| {
                paths.iter().any(|p| {
                    hangar_workspace::real(Path::new(p)) == hangar_workspace::real(Path::new(&path))
                })
            });
        let runtime = tokio::runtime::Handle::current();
        let reader = st.clone();
        let done =
            tokio::task::spawn_blocking(move || -> hangar_workspace::Result<Option<String>> {
                let status = worktrees::status_of(&path, &ctx.sessions, false, &ctx.project_bases);
                if status["merged"] != true
                    || status["degraded"] != false
                    || (b.ready_only && status["dirty"].as_u64() != Some(0))
                    || hangar_workspace::worktree_cleanup::in_use(&path, &ctx.sessions)
                {
                    return Ok(None);
                }
                let loses = status["dirty"].as_u64().unwrap_or(1) > 0
                    || status["ignored"].as_array().is_none_or(|a| !a.is_empty());
                if loses && !confirm {
                    return Ok(None);
                }
                let guard = |path: &str| final_context_as(&reader, &runtime, path, guest.as_ref()).map(|_| ());
                hangar_workspace::worktree_cleanup::remove_with_guard(
                    &repo,
                    &path,
                    &ctx.sessions,
                    &ctx.project_bases,
                    &home,
                    hangar_workspace::worktree_cleanup::RemoveOptions {
                        confirm: loses,
                        merged_only: true,
                        require_clean: b.ready_only,
                        ..Default::default()
                    },
                    &guard,
                )?;
                Ok(Some(path))
            })
            .await;
        match done {
            Ok(Ok(Some(path))) => removed.push(path),
            Ok(Ok(None)) => {}
            Ok(Err(mut e)) => {
                if !removed.is_empty() {
                    e.detail = json!(format!(
                        "{} (já removidas: {})",
                        e.detail.as_str().unwrap_or("remoção falhou"),
                        removed.join(", ")
                    ));
                }
                st.list.invalidate();
                return result(Err(e));
            }
            Err(_) => {
                return result(Err(hangar_workspace::error(
                    500,
                    "remoção de worktree indisponível",
                )));
            }
        }
    }
    st.list.invalidate();
    response(json!({"removed":removed}), 200)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::mux::Pane;

    #[test]
    fn inactive_days_reach_every_list_row_and_the_detail() {
        let list = json!({"repos":[{"repo":"/r","worktrees":[{"path":"/r/a"},{"path":"/r/b"}]}]});
        for days in [Some(8), Some(30), None] {
            let result = with_inactive_days(list.clone(), days, false);
            for worktree in result["repos"][0]["worktrees"].as_array().unwrap() {
                assert_eq!(worktree["inactive_days"], json!(days));
            }
            let detail = with_inactive_days(json!({"path":"/r/a"}), days, true);
            assert_eq!(detail["inactive_days"], json!(days));
        }
    }

    fn pane(session: &str, cwd: &str, dead: bool) -> Pane {
        Pane { session: session.into(), cwd: cwd.into(), dead, ..Pane::default() }
    }

    fn session(name: &str, cwd: &str) -> Session {
        Session { name: name.into(), cwd: Some(cwd.into()), ..Session::default() }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn t4_remaining_cancelled_creation_finishes_and_invalidates_the_list() {
        use std::{io::{Read, Write}, os::{fd::AsRawFd, unix::fs::PermissionsExt}};
        use crate::{accounts::{AccountService, environment::AccountEnvironment}, config::Config,
            list::{bridge::{ListBridge, ListEnv, parse_dirs}, facts::FactsClient, mux::Mux}};
        if std::env::var_os("HANGAR_T4_CANCELLED_CREATION").is_none() {
            let home = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "worktree_routes::tests::t4_remaining_cancelled_creation_finishes_and_invalidates_the_list"])
                .env("HANGAR_T4_CANCELLED_CREATION", "1")
                .env("HOME", home.path()).env("USERPROFILE", home.path())
                .env("XDG_CONFIG_HOME", home.path().join("config"))
                .env("CLAUDE_CONFIG_DIR", home.path().join(".claude"))
                .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1")
                .env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE")
                .output().unwrap();
            assert!(output.status.success(), "{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = hangar_workspace::real(dir.path());
        let repo = root.join("repo");
        let home = root.join("home");
        std::fs::create_dir(&repo).unwrap();
        std::fs::create_dir(&home).unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git").arg("-C").arg(&repo)
                .args(["-c","user.name=Teste","-c","user.email=teste@example.invalid","-c","commit.gpgSign=false"])
                .args(args).env("GIT_CONFIG_GLOBAL","/dev/null").env("GIT_CONFIG_NOSYSTEM","1").output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        };
        git(&["init","-b","main"]);
        git(&["-c","core.hooksPath=","commit","--allow-empty","-m","Inicial"]);
        let ready = root.join("ready.fifo");
        let release = root.join("release.fifo");
        for path in [&ready, &release] {
            let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(path.as_ptr(),0o600) },0);
        }
        let hook = repo.join(".git/hooks/post-checkout");
        std::fs::write(&hook, format!("#!/bin/sh\nprintf ready > '{}'\nIFS= read -r resumed < '{}'\n", ready.display(), release.display())).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o700)).unwrap();
        git(&["config","core.hooksPath",repo.join(".git/hooks").to_str().unwrap()]);
        let mux = home.join("mux");
        std::fs::write(&mux,"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&mux,std::fs::Permissions::from_mode(0o700)).unwrap();
        let location = root.join("chosen");
        hangar_workspace::worktree_settings::WorktreeSettings { location:location.to_string_lossy().into_owned(), ..Default::default() }
            .save_at(&home.join(".hangar/worktree-settings.json"),&home).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        struct Release(std::fs::File);
        impl Drop for Release { fn drop(&mut self) { let _ = self.0.write_all(b"go\n"); } }
        let mut release = Release(std::fs::OpenOptions::new().read(true).write(true).open(&release).unwrap());
        let mut ready = std::fs::OpenOptions::new().read(true).write(true).open(&ready).unwrap();
        let (state, epoch) = runtime.block_on(async {
            let mut state = AppState::new(Config { listen:"127.0.0.1:0".parse().unwrap(),
                internal_secret:"t4-private".into(),auth_token:"t4-owner".into(),log_path:None,
                trusted:crate::auth::TrustedHosts::parse("127.0.0.1") });
            state.origins_home = home.clone();
            state.accounts = AccountService::new(AccountEnvironment::from_map([
                ("HOME".into(),home.to_string_lossy().into_owned()),("USERPROFILE".into(),home.to_string_lossy().into_owned()),
                ("CLAUDE_CONFIG_DIR".into(),home.join(".claude").to_string_lossy().into_owned()),("CP_SCAN_ROOTS".into(),root.to_string_lossy().into_owned()),
            ].into()));
            let mut env = ListEnv::from_env();
            env.dirs = parse_dirs(&json!({"home":home,"claude":home.join(".claude"),"codex_home":home.join(".codex"),
                "pi_sessions":home.join(".pi/agent/sessions"),"omp_config":home.join(".omp"),"omp_agent":home.join(".omp/agent"),"kimi_home":home.join(".kimi-code")}).to_string());
            env.mux = Mux::with_program(mux,Duration::from_secs(5));
            state.list = Arc::new(ListBridge::new(env,FactsClient::new()));
            let state = Arc::new(state);
            state.list.discover(None).await.unwrap();
            let request = Request::builder().method("POST").uri("/api/worktrees/create")
                .header("authorization","Bearer t4-owner").header("content-type","application/json")
                .body(axum::body::Body::from(json!({"repo":repo,"branch":"cancelled","name":"cancelled","new_branch":true,"base":"main"}).to_string())).unwrap();
            let call = tokio::spawn(route(state.clone(),"127.0.0.1:12345".parse().unwrap(),request));
            tokio::task::spawn_blocking(move || {
                let mut poll = libc::pollfd { fd:ready.as_raw_fd(),events:libc::POLLIN,revents:0 };
                assert_eq!(unsafe { libc::poll(&mut poll,1,10_000) },1,"o Git não chegou à barreira de criação");
                let mut bytes = [0;5];
                ready.read_exact(&mut bytes).unwrap();
                assert_eq!(&bytes,b"ready");
            }).await.unwrap();
            assert!(!call.is_finished());
            let epoch = state.list.test_epoch();
            call.abort();
            assert!(call.await.unwrap_err().is_cancelled());
            release.0.write_all(b"go\n").unwrap();
            (state,epoch)
        });
        // Encerrar o runtime espera o trabalho bloqueante sobrevivente ao cancelamento.
        drop(runtime);
        assert!(state.list.test_epoch() > epoch);
        let path = location.join("repo/cancelled");
        assert!(path.join(".git").is_file());
        assert_eq!(hangar_workspace::worktrees::worktree_paths(repo.to_str().unwrap()),[path.to_string_lossy().into_owned()]);
        git(&["show-ref","--verify","refs/heads/cancelled"]);
    }

    #[test]
    fn dead_terminals_do_not_block_removal() {
        let sessions = [session("viva", "/w"), session("morta", "")];
        let panes = vec![pane("viva", "/w", false), pane("morta", "", true), pane("atalho", "", true), pane("com-pasta", "/x", true)];
        let live = live_panes(&sessions, panes).unwrap();
        assert_eq!(live.iter().map(|p| p.session.as_str()).collect::<Vec<_>>(), ["viva", "com-pasta"]);
    }

    #[test]
    fn unknown_folder_still_blocks_removal() {
        let headless = [session("sem-terminal", "")];
        assert_eq!(live_panes(&headless, vec![]).unwrap_err().status, 503);
        let alive = [session("viva", "")];
        assert_eq!(live_panes(&alive, vec![pane("viva", "", false)]).unwrap_err().status, 503);
        assert_eq!(live_panes(&[], vec![pane("solto", "", false)]).unwrap_err().status, 503);
    }
}
