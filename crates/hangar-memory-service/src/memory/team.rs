//! Decisões compartilhadas aparecem só na tela da equipe, fora da captura do agente.
mod exchange;
mod local;
pub mod transport;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

use axum::body::to_bytes;
use axum::extract::{Request as HttpRequest, State};
use axum::http::StatusCode;
use axum::response::Response as Reply;
use hangar_core::http::json_response;
use hangar_core::ids::random_hex;
use hangar_memory::{
    Error, project, settings,
    team::{self, Context, Draft, Request, Response, Role},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{MemoryState, Scope, replication};
use hangar_core::agent_headers;
pub use exchange::{guest_router, public_path};
pub(super) use local::valid_id;
use local::{Binding, Card, Local, Target};
use transport::Directory;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Status,
    Create {
        org: String,
        name: String,
    },
    Join {
        card: String,
    },
    Leave,
    Recover,
    Draft {
        draft: Option<Draft>,
    },
    Search {
        query: String,
        before: Option<u64>,
    },
    Grant {
        account: String,
        role: Option<Role>,
        membership_tag: String,
    },
    Preview {
        draft: Draft,
    },
    Publish {
        draft: Draft,
        token: String,
    },
    Withdraw {
        id: String,
        expected_revision: u64,
    },
}

type Tags = BTreeMap<String, String>;

// A leitura do Connect e a reconciliação local precisam obedecer à mesma ordem.
#[derive(Default)]
pub struct RegistryLocks(Mutex<BTreeMap<String, Weak<AsyncMutex<()>>>>);

impl RegistryLocks {
    async fn acquire(&self, project: &str) -> Result<OwnedMutexGuard<()>, Error> {
        let lock = {
            let mut active = self.0.lock().map_err(|_| Error::Unavailable)?;
            active.retain(|_, v| v.strong_count() > 0);
            let entry = active.entry(project.to_owned()).or_default();
            let lock = entry.upgrade().unwrap_or_default();
            *entry = Arc::downgrade(&lock);
            lock
        };
        Ok(lock.lock_owned().await)
    }
}

fn offline(st: &MemoryState, state: &Local) -> Result<Value, Error> {
    st.diag.report(
        "rust.memory_team_unavailable",
        "",
        "memory_team_unavailable",
        "consulta coletiva indisponível",
    );
    tracing::debug!("consulta coletiva indisponível");
    result(state, None, &Tags::new(), vec![], false)
}

fn tags(directory: &Directory, project: &str) -> Tags {
    directory
        .memberships
        .iter()
        .map(|(name, id)| {
            let code = hangar_core::ids::sha256_hex(format!("{project}/{name}/{id}").as_bytes());
            (name.clone(), code)
        })
        .collect()
}

fn result(
    state: &Local,
    registry: Option<Response>,
    members: &Tags,
    organizations: Vec<(String, String)>,
    online: bool,
) -> Result<Value, Error> {
    let binding = state.binding.as_ref().map(Binding::view).transpose()?;
    let organizations = organizations
        .into_iter()
        .map(|(slug, name)| json!({"slug":slug,"name":name}))
        .collect::<Vec<_>>();
    Ok(
        json!({"online":online,"binding":binding,"draft":state.draft,"registry":registry,
        "members":members.keys().collect::<Vec<_>>(),"membership_tags":members,"organizations":organizations}),
    )
}

fn slug(name: &str) -> bool {
    hangar_org::normalize_slug(name).is_ok_and(|v| v == name)
}

async fn check_target(st: &MemoryState, target: &Target) -> Result<(), Error> {
    match &target.session {
        Some(scope) => {
            if &super::scope(st, &scope.name).await? != scope {
                return Err(Error::ScopeChanged);
            }
        }
        None => {
            let current = settings::read(&st.hangar_dir)?;
            if !current.enabled || current.generation != target.generation {
                return Err(Error::ScopeChanged);
            }
        }
    }
    Ok(())
}

/// Caminho antigo, com sessão: `team` de `POST /api/memory`.
pub(super) async fn execute(st: &Arc<MemoryState>, scope: &Scope, raw: Value) -> Result<Value, Error> {
    run(st, &Target::session(scope), raw).await
}

async fn run(st: &Arc<MemoryState>, target: &Target, mut raw: Value) -> Result<Value, Error> {
    let selected = raw.as_object_mut().ok_or(Error::Invalid)?.remove("project");
    let command: Command = serde_json::from_value(raw).map_err(|_| Error::Invalid)?;
    let state = local::read(st, target).await?;
    let binding = state.binding.clone();
    if !matches!(
        command,
        Command::Status | Command::Create { .. } | Command::Join { .. }
    ) && selected.unwrap_or(Value::Null) != json!(binding.as_ref().map(|v| &v.card.project))
    {
        return Err(Error::ScopeChanged);
    }
    match command {
        Command::Create { org, name } => {
            if !slug(&org) || name.trim().is_empty() || name.len() > 120 {
                return Err(Error::Invalid);
            }
            return attach(st, target, state, org, Some(name), None).await;
        }
        Command::Join { card } => {
            let card = Card::decode(card.trim())?;
            return attach(st, target, state, card.org.clone(), None, Some(card)).await;
        }
        Command::Status if binding.is_none() => {
            let organizations = transport::orgs(st).await;
            local::ensure(st, target, &state).await?;
            return match organizations {
                Ok(list) => result(&state, None, &Tags::new(), list, true),
                Err(_) => offline(st, &state),
            };
        }
        Command::Recover => {
            let mut link = binding.ok_or(Error::UnknownProject)?;
            if !link.hosted {
                return Err(Error::UnknownProject);
            }
            let admission = st.team_locks.acquire(&link.card.project).await?;
            let directory = transport::directory(st, &link.card.org).await?;
            if directory.account != link.account || link.card.owner != directory.account {
                return Err(Error::UnknownProject);
            }
            let confirmed = link.clone();
            let live = directory.clone();
            local::locked(st, target, move |root, _| {
                let _admission = admission;
                if team::authorize(&confirmed.context(root, &live))? != Role::Admin {
                    return Err(Error::UnknownProject);
                }
                Ok(())
            })
            .await?;
            check_target(st, target).await?;
            let address = transport::open(st).await?;
            let admission = st.team_locks.acquire(&link.card.project).await?;
            let directory = transport::directory(st, &link.card.org).await?;
            if directory.account != link.account || address != directory.address {
                return Err(Error::ScopeChanged);
            }
            link.card.address = address;
            let members = tags(&directory, &link.card.project);
            let (saved, registry) = local::locked(st, target, move |root, current| {
                let _admission = admission;
                current.matches(&state)?;
                let response = team::execute(&link.context(root, &directory), Request::Status)?;
                if response.role != Role::Admin {
                    return Err(Error::UnknownProject);
                }
                current.binding = Some(link);
                current.preview = None;
                Ok((current.clone(), response))
            })
            .await?;
            return result(&saved, Some(registry), &members, vec![], true);
        }
        Command::Leave => {
            if !binding.as_ref().is_some_and(|item| !item.hosted) {
                return Err(Error::Invalid);
            }
            let state = local::update(st, target, state, |_, local| {
                local.binding = None;
                local.preview = None;
                local.draft = None;
                Ok(())
            })
            .await?;
            return result(&state, None, &Tags::new(), vec![], false);
        }
        Command::Draft { draft } => {
            if let Some(value) = &draft {
                local::check_draft(value)?;
            }
            let state = local::update(st, target, state, move |_, local| {
                local.draft = draft;
                local.preview = None;
                Ok(())
            })
            .await?;
            return result(&state, None, &Tags::new(), vec![], false);
        }
        _ => (),
    }
    let binding = binding.ok_or(Error::UnknownProject)?;
    let status = matches!(command, Command::Status);
    let mut preview = None;
    let mut published = None;
    let mut grant = None;
    let request = match command {
        Command::Status => Request::Status,
        Command::Search { query, before } => {
            team::validate_query(&query)?;
            Request::Search { query, before }
        }
        Command::Grant {
            account,
            role,
            membership_tag,
        } if binding.hosted => {
            grant = Some(membership_tag);
            Request::Grant { account, role }
        }
        Command::Preview { draft } => {
            let digest = team::preview_digest(&draft)?;
            preview = Some(draft);
            Request::Preview { digest }
        }
        Command::Publish { draft, token } => {
            state.verify_preview(&draft, &token)?;
            published = Some(draft.clone());
            Request::Publish { draft, token }
        }
        Command::Withdraw {
            id,
            expected_revision,
        } => Request::Withdraw {
            id,
            expected_revision,
        },
        _ => return Err(Error::Invalid),
    };
    let (mut registry, members) = match registry(st, target, &state, &binding, request, grant).await
    {
        Ok(value) => value,
        Err(Error::UnknownProject | Error::Unavailable | Error::Disabled | Error::NotFound)
            if status =>
        {
            local::ensure(st, target, &state).await?;
            return offline(st, &state);
        }
        Err(error) => return Err(error),
    };
    let state = if let Some(draft) = preview {
        let view = registry.preview.as_mut().ok_or(Error::Unavailable)?;
        let proof = local::Preview::new(&draft, &view.token)?;
        view.draft = Some(draft);
        local::update(st, target, state, move |_, local| {
            local.preview = Some(proof);
            Ok(())
        })
        .await?
    } else if let Some(draft) = published {
        local::update(st, target, state, move |_, local| {
            if local.draft.as_ref() == Some(&draft) {
                local.draft = None
            }
            Ok(())
        })
        .await?
    } else {
        local::ensure(st, target, &state).await?;
        state
    };
    result(&state, Some(registry), &members, vec![], true)
}

pub(super) const PATH: &str = "/api/memory/team";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerRequest {
    /// Id local do projeto; sem ele, só as visões de todos os projetos.
    project: Option<String>,
    command: Value,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Overview {
    Drafts,
    Published {
        #[serde(default)]
        query: String,
        /// Página seguinte de cada vínculo, pelo id local do projeto.
        #[serde(default)]
        before: BTreeMap<String, u64>,
    },
}

/// `POST /api/memory/team`: as decisões da equipe pela página do dono, por id de projeto e sem
/// sessão. Agente e aparelho que não é do dono ficam de fora, como no caminho com sessão.
pub(super) async fn route(State(st): State<Arc<MemoryState>>, req: HttpRequest) -> Reply {
    let (parts, body) = req.into_parts();
    if agent_headers::presented(&parts.headers) || !replication::owner_device(&st, &parts) {
        return super::denied();
    }
    let Ok(bytes) = to_bytes(body, 1024 * 1024).await else {
        return super::failure(Error::Invalid);
    };
    let Ok(input) = serde_json::from_slice::<OwnerRequest>(&bytes) else {
        return super::failure(Error::Invalid);
    };
    let outcome = match settings::read(&st.hangar_dir) {
        Ok(cfg) if cfg.enabled => match input.project {
            Some(id) => run(&st, &Target::project(id, cfg.generation), input.command).await,
            None => overview(&st, cfg.generation, input.command).await,
        },
        Ok(_) => Err(Error::Disabled),
        Err(error) => Err(error),
    };
    match outcome {
        Ok(data) => json_response(StatusCode::OK, data),
        Err(error) => super::failure(error),
    }
}

/// Os vínculos desta máquina numa leitura só: quantos projetos têm rascunho guardado e a empresa
/// e memória de cada vínculo, sem repetir. Arquivo ilegível fica de fora dos dois.
pub(super) fn saved_summary(root: &std::path::Path) -> Result<(usize, Vec<(String, String)>), Error> {
    let (saved, _) = local::saved(root)?;
    let drafts = saved.iter().filter(|(_, state)| state.draft.is_some()).count();
    let pairs: BTreeSet<_> = saved
        .into_iter()
        .filter_map(|(_, state)| state.binding)
        .map(|binding| (binding.card.org, binding.name))
        .collect();
    Ok((drafts, pairs.into_iter().collect()))
}

/// O nome de cada empresa pelo Connect, só quando há vínculo a nomear; sem o Connect, vazio.
async fn org_names(st: &MemoryState, needed: bool) -> BTreeMap<String, String> {
    if !needed {
        return BTreeMap::new();
    }
    transport::orgs(st).await.unwrap_or_default().into_iter().collect()
}

/// Os vínculos com o nome da empresa; sem o Connect, a empresa aparece pelo identificador.
pub(super) async fn bound_orgs(st: &MemoryState, bound: Vec<(String, String)>) -> Value {
    let names = org_names(st, !bound.is_empty()).await;
    let orgs = bound.into_iter().map(|(org, name)| {
        let org_name = names.get(&org).unwrap_or(&org).clone();
        json!({"org": org, "org_name": org_name, "name": name})
    });
    Value::Array(orgs.collect())
}

async fn overview(st: &Arc<MemoryState>, generation: u64, command: Value) -> Result<Value, Error> {
    let command = match command {
        Value::String(op) => json!({ "op": op }),
        other => other,
    };
    match serde_json::from_value(command).map_err(|_| Error::Invalid)? {
        Overview::Drafts => drafts(st, generation).await,
        Overview::Published { query, before } => published(st, generation, query, before).await,
    }
}

async fn drafts(st: &MemoryState, generation: u64) -> Result<Value, Error> {
    let dir = st.hangar_dir.clone();
    tokio::task::spawn_blocking(move || {
        settings::with_enabled(&dir, generation, |root| {
            let (saved, mut unreadable) = local::saved(root)?;
            let mut drafts = Vec::new();
            for (id, state) in saved {
                let Some(draft) = state.draft else { continue };
                let label = project::label(root, &id);
                // Origem ilegível não derruba a lista: o rascunho aparece sem ela, com o id à parte.
                let source = local::read_source(root, &id).unwrap_or_else(|_| {
                    tracing::warn!("origem ilegível no rascunho da equipe");
                    unreadable.push(id.clone());
                    None
                });
                drafts.push((
                    label.to_lowercase(),
                    json!({
                        "project": id,
                        "label": label,
                        "binding": state.binding.as_ref().map(Binding::view).transpose()?,
                        "draft": draft,
                        "source": source,
                    }),
                ));
            }
            drafts.sort_by(|a, b| a.0.cmp(&b.0));
            let drafts = drafts.into_iter().map(|(_, item)| item).collect::<Vec<_>>();
            Ok(json!({ "drafts": drafts, "unreadable": unreadable }))
        })
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

async fn published(
    st: &Arc<MemoryState>,
    generation: u64,
    query: String,
    before: BTreeMap<String, u64>,
) -> Result<Value, Error> {
    team::validate_query(&query)?;
    let dir = st.hangar_dir.clone();
    let bound = tokio::task::spawn_blocking(move || {
        settings::with_enabled(&dir, generation, |root| {
            let (saved, _) = local::saved(root)?;
            Ok(saved
                .into_iter()
                .filter_map(|(id, state)| Some((project::label(root, &id), id, state.binding?)))
                .collect::<Vec<_>>())
        })
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    // Sem o Connect, a empresa aparece pelo identificador.
    let names = org_names(st, !bound.is_empty()).await;
    let searches = bound.into_iter().map(|(label, id, binding)| {
        let command = json!({"op":"search","project":binding.card.project,"query":query,"before":before.get(&id)});
        let org_name = names
            .get(&binding.card.org)
            .unwrap_or(&binding.card.org)
            .clone();
        let target = Target::project(id.clone(), generation);
        async move {
            let mut item = json!({"project":id,"label":label,"org":binding.card.org,"org_name":org_name,"name":binding.name});
            // Um vínculo lento não segura a página além do que uma troca pode levar.
            match tokio::time::timeout(transport::DIRECTORY_WAIT + transport::LIFETIME, run(st, &target, command)).await {
                Ok(Ok(data)) if !data["registry"].is_null() => {
                    item["online"] = json!(true);
                    item["decisions"] = data["registry"]["decisions"].clone();
                    item["next_before"] = data["registry"]["next_before"].clone();
                }
                _ => {
                    item["online"] = json!(false);
                    item["decisions"] = json!([]);
                    item["next_before"] = Value::Null;
                }
            }
            item
        }
    });
    let items = futures_util::future::join_all(searches).await;
    Ok(json!({ "items": items }))
}

/// Falha de [share_draft]: a tela pergunta antes de substituir um rascunho que já existe.
pub(crate) enum ShareError {
    DraftExists,
    Memory(Error),
}

impl From<Error> for ShareError {
    fn from(error: Error) -> Self {
        Self::Memory(error)
    }
}

/// Prepara o rascunho da equipe do projeto a partir de uma nota, guardando o agente que a
/// escreveu; `None` (nota do dono, importada ou texto livre) fica como "você preparou".
/// O chamador confere o aparelho do dono e recusa agente.
pub(crate) async fn share_draft(
    st: &MemoryState,
    project: &str,
    draft: Draft,
    source: Option<&str>,
    replace: bool,
) -> Result<Value, ShareError> {
    local::check_draft(&draft)?;
    let cfg = settings::read(&st.hangar_dir)?;
    if !cfg.enabled {
        return Err(Error::Disabled.into());
    }
    let target = Target::project(project.to_owned(), cfg.generation);
    let saved = local::share(st, &target, draft, source.map(str::to_owned), replace)
        .await?
        .ok_or(ShareError::DraftExists)?;
    Ok(result(&saved, None, &Tags::new(), vec![], false)?)
}

async fn attach(
    st: &Arc<MemoryState>,
    target: &Target,
    state: Local,
    org: String,
    name: Option<String>,
    card: Option<Card>,
) -> Result<Value, Error> {
    if state.binding.is_some() {
        return Err(Error::Conflict);
    }
    let directory = transport::directory(st, &org).await?;
    if card.as_ref().is_some_and(|card| {
        !directory.members.contains(&card.owner) || card.owner == directory.account
    }) {
        return Err(Error::UnknownProject);
    }
    check_target(st, target).await?;
    let address = transport::open(st).await?;
    if address != directory.address || !transport::valid_address(&address, &directory.account) {
        return Err(Error::ScopeChanged);
    }
    // O supervisor pode ter esperado pela publicação enquanto a associação mudava.
    let refreshed = transport::directory(st, &org).await?;
    if refreshed.address != address
        || refreshed.account != directory.account
        || refreshed.memberships.get(&directory.account)
            != directory.memberships.get(&directory.account)
    {
        return Err(Error::ScopeChanged);
    }
    let directory = refreshed;
    let account = directory.account.clone();
    let (binding, registry, members) = if let Some(name) = name {
        let card = Card {
            org,
            project: random_hex(32),
            owner: account.clone(),
            address,
        };
        let binding = Binding {
            hosted: true,
            name,
            account,
            card,
        };
        let members = tags(&directory, &binding.card.project);
        let link = binding.clone();
        let checked = state.clone();
        let registry = local::locked(st, target, move |root, current| {
            current.matches(&checked)?;
            let result = team::create(&link.context(root, &directory), &link.name)?;
            current.binding = Some(link);
            current.preview = None;
            Ok(result)
        })
        .await?;
        (binding, registry, members)
    } else {
        let card = card.ok_or(Error::Invalid)?;
        let registry = remote(st, &directory, &card, Request::Status).await?;
        let binding = Binding {
            card,
            name: registry.name.clone(),
            hosted: false,
            account,
        };
        let copy = binding.clone();
        local::update(st, target, state.clone(), move |_, local| {
            local.binding = Some(copy);
            local.preview = None;
            Ok(())
        })
        .await?;
        (binding, registry, Tags::new())
    };
    let saved = local::read(st, target).await?;
    if saved.binding.as_ref() != Some(&binding) {
        return Err(Error::ScopeChanged);
    }
    result(&saved, Some(registry), &members, vec![], true)
}

async fn registry(
    st: &Arc<MemoryState>,
    target: &Target,
    state: &Local,
    link: &Binding,
    request: Request,
    grant: Option<String>,
) -> Result<(Response, Tags), Error> {
    let admission = if link.hosted {
        Some(st.team_locks.acquire(&link.card.project).await?)
    } else {
        None
    };
    let directory = transport::directory(st, &link.card.org).await?;
    if link.account != directory.account || !directory.members.contains(&link.card.owner) {
        return Err(Error::UnknownProject);
    }
    check_target(st, target).await?;
    if link.hosted {
        if directory.account != link.card.owner || directory.address != link.card.address {
            return Err(Error::UnknownProject);
        }
        let link = link.clone();
        let members = tags(&directory, &link.card.project);
        if let Request::Grant { account, .. } = &request
            && !members
                .get(account)
                .is_some_and(|tag| Some(tag) == grant.as_ref())
        {
            return Err(Error::Conflict);
        }
        let checked = state.clone();
        let response = local::locked(st, target, move |root, current| {
            let _admission = admission;
            current.matches(&checked)?;
            team::execute(&link.context(root, &directory), request)
        })
        .await?;
        return Ok((response, members));
    }
    local::ensure(st, target, state).await?;
    Ok((
        remote(st, &directory, &link.card, request).await?,
        Tags::new(),
    ))
}

async fn remote(
    st: &MemoryState,
    directory: &Directory,
    card: &Card,
    request: Request,
) -> Result<Response, Error> {
    let body = serde_json::to_value(request).map_err(|_| Error::Invalid)?;
    let response = transport::call(st, directory, &card.address, &card.project, body).await?;
    let registry: Response = serde_json::from_value(response).map_err(|_| Error::Unavailable)?;
    if registry.project != card.project
        || registry.org != card.org
        || registry.account != directory.account
        || registry.role == Role::Admin
    {
        return Err(Error::UnknownProject);
    }
    Ok(registry)
}

impl Binding {
    fn context<'a>(&'a self, root: &'a std::path::Path, directory: &'a Directory) -> Context<'a> {
        Context {
            root,
            project: &self.card.project,
            org: &self.card.org,
            account: &directory.account,
            members: &directory.members,
            memberships: &directory.memberships,
            local: true,
        }
    }
}

#[cfg(test)]
mod tests;
