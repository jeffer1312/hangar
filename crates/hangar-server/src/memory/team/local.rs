//! A associação e o rascunho ficam fora do acervo replicado. A leitura nunca abre a base privada.
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use hangar_core::fs::{atomic_write, read_replaced};
use hangar_memory::{
    Error,
    layer::Layer,
    privacy, project, settings,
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

/// Id local de projeto: 64 hexadecimais minúsculos.
pub(in crate::memory) fn valid_id(id: &str) -> bool {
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

/// O projeto que o pedido alcança. Com sessão, cada passo confere que ela segue nele; a página do
/// dono escolhe o projeto pelo id, sem sessão.
#[derive(Clone)]
pub(super) struct Target {
    pub(super) project: String,
    pub(super) generation: u64,
    pub(super) session: Option<Scope>,
}

impl Target {
    pub(super) fn session(scope: &Scope) -> Self {
        Self {
            project: scope.project.clone(),
            generation: scope.generation,
            session: Some(scope.clone()),
        }
    }

    pub(super) fn project(project: String, generation: u64) -> Self {
        Self {
            project,
            generation,
            session: None,
        }
    }

    fn check(&self, dir: &Path, home: &Path, root: &Path) -> Result<(), Error> {
        match &self.session {
            Some(scope) => {
                if project::resolve(root, &scope.cwd)? != scope.project
                    || privacy::excluded(dir, scope.identity())
                    || crate::machine_move::guard::blocks(home, &scope.name)
                {
                    return Err(Error::ScopeChanged);
                }
            }
            None => {
                // Sem sessão, só projeto que existe nesta máquina; as camadas não têm equipe.
                let known = path(root, &self.project)?.is_file()
                    || project::list_projects(root)?
                        .iter()
                        .any(|info| info.id == self.project);
                if Layer::from_id(&self.project).is_some() || !known {
                    return Err(Error::UnknownProject);
                }
            }
        }
        Ok(())
    }
}

fn path(root: &Path, project: &str) -> Result<PathBuf, Error> {
    if !valid_id(project) {
        return Err(Error::UnknownProject);
    }
    let dir = root.join("team-local");
    let path = dir.join(format!("{project}.json"));
    if dir.is_symlink() || path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

// A origem fica ao lado: `Local` e `Draft` recusam campo desconhecido e o `Draft` vai à empresa.
fn source_path(root: &Path, project: &str) -> Result<PathBuf, Error> {
    let file = path(root, project)?.with_extension("source.json");
    if file.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(file)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    source: String,
}

/// Grava quem preparou o rascunho do projeto (o agente da nota de origem).
fn write_source(root: &Path, project: &str, source: &str) -> Result<(), Error> {
    let source = source.trim();
    if source.is_empty() || source.len() > 200 {
        return Err(Error::Invalid);
    }
    let file = source_path(root, project)?;
    let bytes = serde_json::to_vec(&Source {
        source: source.into(),
    })
    .map_err(|_| Error::Unavailable)?;
    std::fs::create_dir_all(root.join("team-local"))?;
    atomic_write(&file, &bytes)?;
    Ok(())
}

/// `None` quando o próprio dono escreveu o rascunho.
pub(super) fn read_source(root: &Path, project: &str) -> Result<Option<String>, Error> {
    match read_replaced(&source_path(root, project)?) {
        Ok(raw) => Ok(Some(
            serde_json::from_slice::<Source>(&raw)
                .map_err(|_| Error::Unavailable)?
                .source,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Os vínculos e rascunhos desta máquina, por projeto; os ilegíveis voltam à parte pelo id.
pub(super) fn saved(root: &Path) -> Result<(Vec<(String, Local)>, Vec<String>), Error> {
    let dir = root.join("team-local");
    if dir.is_symlink() {
        return Err(Error::Unavailable);
    }
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((vec![], vec![])),
        Err(e) => return Err(e.into()),
    };
    let (mut found, mut unreadable) = (Vec::new(), Vec::new());
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
            continue;
        };
        if !valid_id(id) || !entry.file_type()?.is_file() {
            continue;
        }
        match load(&entry.path()) {
            Ok(local) => found.push((id.to_owned(), local)),
            Err(_) => unreadable.push(id.to_owned()),
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    unreadable.sort();
    Ok((found, unreadable))
}

fn load(file: &Path) -> Result<Local, Error> {
    match read_replaced(file) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|_| Error::Unavailable),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Local::default()),
        Err(e) => Err(e.into()),
    }
}

pub(super) async fn locked<T: Send + 'static>(
    st: &AppState,
    target: &Target,
    work: impl FnOnce(&Path, &mut Local) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let target = target.clone();
    let dir = st.hangar_dir.clone();
    let home = st.accounts.env.home.clone();
    tokio::task::spawn_blocking(move || {
        settings::with_enabled(&dir, target.generation, |root| {
            target.check(&dir, &home, root)?;
            let file = path(root, &target.project)?;
            let mut local = load(&file)?;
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

pub(super) async fn read(st: &AppState, target: &Target) -> Result<Local, Error> {
    locked(st, target, |_, local| Ok(local.clone())).await
}

pub(super) async fn ensure(st: &AppState, target: &Target, state: &Local) -> Result<(), Error> {
    read(st, target).await?.matches(state)
}

pub(super) async fn update(
    st: &AppState,
    target: &Target,
    expected: Local,
    change: impl FnOnce(&Path, &mut Local) -> Result<(), Error> + Send + 'static,
) -> Result<Local, Error> {
    locked(st, target, move |root, current| {
        current.matches(&expected)?;
        change(root, current)?;
        Ok(current.clone())
    })
    .await
}

fn persist(root: &Path, file: &Path, old: &Local, next: &Local) -> Result<(), Error> {
    let bytes = serde_json::to_vec(next).map_err(|_| Error::Unavailable)?;
    if old.draft.is_some() != next.draft.is_some() {
        // A origem sai antes do rascunho mudar: falhar depois deixa no máximo um rascunho sem
        // origem ("você preparou"), nunca a origem de um rascunho velho num novo.
        remove_source(file)?;
    }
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

fn remove_source(file: &Path) -> Result<(), Error> {
    match std::fs::remove_file(file.with_extension("source.json")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Troca o rascunho pelo de uma nota numa volta só da trava. A origem nova é gravada por último,
/// depois do rascunho: uma falha no meio deixa o rascunho sem origem. `None` quando já existe
/// rascunho e `replace` não veio.
pub(super) async fn share(
    st: &AppState,
    target: &Target,
    draft: Draft,
    source: Option<String>,
    replace: bool,
) -> Result<Option<Local>, Error> {
    let target = target.clone();
    let dir = st.hangar_dir.clone();
    let home = st.accounts.env.home.clone();
    tokio::task::spawn_blocking(move || {
        settings::with_enabled(&dir, target.generation, |root| {
            target.check(&dir, &home, root)?;
            let file = path(root, &target.project)?;
            let old = load(&file)?;
            if old.draft.is_some() && !replace {
                return Ok(None);
            }
            remove_source(&file)?;
            let mut next = old.clone();
            next.draft = Some(draft);
            next.preview = None;
            if old != next {
                persist(root, &file, &old, &next)?;
            }
            if let Some(source) = source {
                write_source(root, &target.project, &source)?;
            }
            Ok(Some(next))
        })
    })
    .await
    .map_err(|_| Error::Unavailable)?
}
