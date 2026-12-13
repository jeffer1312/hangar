//! A associação e o rascunho ficam fora do acervo replicado. A leitura nunca abre a base privada.
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use hangar_core::fs::{atomic_write, read_replaced};
use hangar_memory::{
    Error, privacy, project, settings,
    team::{self, Draft},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{AppState, Scope, slug, transport};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Card {
    pub(super) org: String,
    pub(super) project: String,
    pub(super) owner: String,
    pub(super) address: String,
}

impl Card {
    pub(super) fn decode(code: &str) -> Result<Self, Error> {
        if code.len() > 2048 {
            return Err(Error::Invalid);
        }
        let raw = BASE64.decode(code).map_err(|_| Error::Invalid)?;
        let card: Self = serde_json::from_slice(&raw).map_err(|_| Error::Invalid)?;
        if !slug(&card.org)
            || !valid_id(&card.project)
            || !transport::valid_address(&card.address, &card.owner)
        {
            return Err(Error::Invalid);
        }
        Ok(card)
    }
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    pub(super) name: String,
    pub(super) card: Card,
    pub(super) hosted: bool,
    pub(super) account: String,
}

impl Binding {
    pub(super) fn view(&self) -> Result<Value, Error> {
        let code = BASE64.encode(serde_json::to_vec(&self.card).map_err(|_| Error::Invalid)?);
        Ok(
            json!({"name":self.name,"org":self.card.org,"project":self.card.project,"hosted":self.hosted,"card":code}),
        )
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Preview {
    digest: String,
    token: String,
    expires: i64,
}

impl Preview {
    pub(super) fn new(draft: &Draft, token: &str) -> Result<Self, Error> {
        if token.is_empty() || token.len() > 256 {
            return Err(Error::Invalid);
        }
        Ok(Self {
            digest: team::preview_digest(draft)?,
            token: token.into(),
            expires: chrono::Utc::now().timestamp() + 600,
        })
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Local {
    pub(super) binding: Option<Binding>,
    pub(super) draft: Option<Draft>,
    pub(super) preview: Option<Preview>,
}

impl Local {
    pub(super) fn matches(&self, read: &Self) -> Result<(), Error> {
        if self != read {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub(super) fn verify_preview(&self, draft: &Draft, token: &str) -> Result<(), Error> {
        let proof = self.preview.as_ref().ok_or(Error::Conflict)?;
        if proof.expires <= chrono::Utc::now().timestamp()
            || proof.token != token
            || proof.digest != team::preview_digest(draft)?
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}

pub(super) fn check_draft(draft: &Draft) -> Result<(), Error> {
    if draft.id.is_some() || draft.expected_revision != 0 {
        return Err(Error::Invalid);
    }
    // Permite rascunho incompleto, sem aceitar referências restritas nem segredos.
    let mut checked = draft.clone();
    for field in [
        &mut checked.title,
        &mut checked.body,
        &mut checked.rationale,
    ] {
        if field.is_empty() {
            *field = "…".into()
        }
    }
    team::validate(&checked)
}

fn path(root: &Path, scope: &str) -> Result<PathBuf, Error> {
    if !valid_id(scope) {
        return Err(Error::UnknownProject);
    }
    let dir = root.join("team-local");
    let path = dir.join(format!("{scope}.json"));
    if dir.is_symlink() || path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

pub(super) async fn locked<T: Send + 'static>(
    st: &AppState,
    scope: &Scope,
    work: impl FnOnce(&Path, &mut Local) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let scope = scope.clone();
    let dir = st.hangar_dir.clone();
    let home = st.accounts.env.home.clone();
    tokio::task::spawn_blocking(move || {
        settings::with_enabled(&dir, scope.generation, |root| {
            if project::resolve(root, &scope.cwd)? != scope.project
                || privacy::excluded(&dir, scope.identity())
                || crate::machine_move::guard::blocks(&home, &scope.name)
            {
                return Err(Error::ScopeChanged);
            }
            let file = path(root, &scope.project)?;
            let mut local: Local = match read_replaced(&file) {
                Ok(raw) => serde_json::from_slice(&raw).map_err(|_| Error::Unavailable)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Local::default(),
                Err(e) => return Err(e.into()),
            };
            let old = local.clone();
            let value = work(root, &mut local)?;
            if old != local {
                persist(root, &file, &old, &local)?;
            }
            Ok(value)
        })
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

pub(super) async fn read(st: &AppState, scope: &Scope) -> Result<Local, Error> {
    locked(st, scope, |_, local| Ok(local.clone())).await
}

pub(super) async fn ensure(st: &AppState, scope: &Scope, state: &Local) -> Result<(), Error> {
    read(st, scope).await?.matches(state)
}

pub(super) async fn update(
    st: &AppState,
    scope: &Scope,
    expected: Local,
    change: impl FnOnce(&Path, &mut Local) -> Result<(), Error> + Send + 'static,
) -> Result<Local, Error> {
    locked(st, scope, move |root, current| {
        current.matches(&expected)?;
        change(root, current)?;
        Ok(current.clone())
    })
    .await
}

fn persist(root: &Path, file: &Path, old: &Local, next: &Local) -> Result<(), Error> {
    let bytes = serde_json::to_vec(next).map_err(|_| Error::Unavailable)?;
    let result =
        std::fs::create_dir_all(root.join("team-local")).and_then(|_| atomic_write(file, &bytes));
    if let Err(error) = result {
        // Um erro de sincronização após a troca do arquivo pode deixar o vínculo já publicado.
        let unchanged = match read_replaced(file) {
            Ok(data) => serde_json::from_slice::<Local>(&data).is_ok_and(|saved| saved == *old),
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        };
        if unchanged
            && old.binding.is_none()
            && let Some(link) = &next.binding
            && link.hosted
            && valid_id(&link.card.project)
        {
            let dir = root.join("projects").join(&link.card.project);
            if !dir.is_symlink() && !root.join("projects").is_symlink() {
                std::fs::remove_file(dir.join("decisions.sqlite3"))?;
                std::fs::remove_dir(dir)?;
            }
        }
        return Err(error.into());
    }
    Ok(())
}
