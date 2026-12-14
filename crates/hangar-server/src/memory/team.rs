//! Decisões compartilhadas aparecem só na tela da equipe, fora da captura do agente.
mod exchange;
mod local;
pub(crate) mod transport;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

use hangar_core::ids::random_hex;
use hangar_memory::{
    Error,
    team::{self, Context, Draft, Request, Response, Role},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{AppState, Scope};
pub(crate) use exchange::{guest_router, public_path};
use local::{Binding, Card, Local};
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
pub(crate) struct RegistryLocks(Mutex<BTreeMap<String, Weak<AsyncMutex<()>>>>);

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

fn offline(st: &AppState, state: &Local) -> Result<Value, Error> {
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

async fn check_scope(st: &AppState, scope: &Scope) -> Result<(), Error> {
    if &super::scope(st, &scope.name).await? != scope {
        return Err(Error::ScopeChanged);
    }
    Ok(())
}

pub(super) async fn execute(
    st: &Arc<AppState>,
    scope: &Scope,
    mut raw: Value,
) -> Result<Value, Error> {
    let selected = raw.as_object_mut().ok_or(Error::Invalid)?.remove("project");
    let command: Command = serde_json::from_value(raw).map_err(|_| Error::Invalid)?;
    let state = local::read(st, scope).await?;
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
            return attach(st, scope, state, org, Some(name), None).await;
        }
        Command::Join { card } => {
            let card = Card::decode(card.trim())?;
            return attach(st, scope, state, card.org.clone(), None, Some(card)).await;
        }
        Command::Status if binding.is_none() => {
            let organizations = transport::orgs(st).await;
            local::ensure(st, scope, &state).await?;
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
            local::locked(st, scope, move |root, _| {
                let _admission = admission;
                if team::authorize(&confirmed.context(root, &live))? != Role::Admin {
                    return Err(Error::UnknownProject);
                }
                Ok(())
            })
            .await?;
            check_scope(st, scope).await?;
            let address = transport::open(st).await?;
            let admission = st.team_locks.acquire(&link.card.project).await?;
            let directory = transport::directory(st, &link.card.org).await?;
            if directory.account != link.account || address != directory.address {
                return Err(Error::ScopeChanged);
            }
            link.card.address = address;
            let members = tags(&directory, &link.card.project);
            let (saved, registry) = local::locked(st, scope, move |root, current| {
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
            let state = local::update(st, scope, state, |_, local| {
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
            let state = local::update(st, scope, state, move |_, local| {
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
    let (mut registry, members) = match registry(st, scope, &state, &binding, request, grant).await
    {
        Ok(value) => value,
        Err(Error::UnknownProject | Error::Unavailable | Error::Disabled | Error::NotFound)
            if status =>
        {
            local::ensure(st, scope, &state).await?;
            return offline(st, &state);
        }
        Err(error) => return Err(error),
    };
    let state = if let Some(draft) = preview {
        let view = registry.preview.as_mut().ok_or(Error::Unavailable)?;
        let proof = local::Preview::new(&draft, &view.token)?;
        view.draft = Some(draft);
        local::update(st, scope, state, move |_, local| {
            local.preview = Some(proof);
            Ok(())
        })
        .await?
    } else if let Some(draft) = published {
        local::update(st, scope, state, move |_, local| {
            if local.draft.as_ref() == Some(&draft) {
                local.draft = None
            }
            Ok(())
        })
        .await?
    } else {
        local::ensure(st, scope, &state).await?;
        state
    };
    result(&state, Some(registry), &members, vec![], true)
}

async fn attach(
    st: &Arc<AppState>,
    scope: &Scope,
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
    check_scope(st, scope).await?;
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
        let registry = local::locked(st, scope, move |root, current| {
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
        local::update(st, scope, state.clone(), move |_, local| {
            local.binding = Some(copy);
            local.preview = None;
            Ok(())
        })
        .await?;
        (binding, registry, Tags::new())
    };
    let saved = local::read(st, scope).await?;
    if saved.binding.as_ref() != Some(&binding) {
        return Err(Error::ScopeChanged);
    }
    result(&saved, Some(registry), &members, vec![], true)
}

async fn registry(
    st: &Arc<AppState>,
    scope: &Scope,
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
    check_scope(st, scope).await?;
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
        let response = local::locked(st, scope, move |root, current| {
            let _admission = admission;
            current.matches(&checked)?;
            team::execute(&link.context(root, &directory), request)
        })
        .await?;
        return Ok((response, members));
    }
    local::ensure(st, scope, state).await?;
    Ok((
        remote(st, &directory, &link.card, request).await?,
        Tags::new(),
    ))
}

async fn remote(
    st: &AppState,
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
