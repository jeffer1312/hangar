//! O fechamento reserva só os metadados da leitura. Nenhuma chamada ao modelo segura o fechamento.
use super::{AppState, Error, HashMap, Instant, RETRY, Scope, SessionRow, Settings, SystemTime};
use hangar_core::fs::atomic_write;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Job {
    pub scope: Scope,
    pub created: f64,
    row: SessionRow,
    resumed: u64,
    modified: SystemTime,
    size: u64,
}

fn location(dir: &Path) -> Result<PathBuf, Error> {
    let root = dir.join("memory");
    let path = root.join("closing");
    if root.is_symlink() || path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

impl Job {
    fn validate(&self, dir: &Path) -> Result<(), Error> {
        let file = Path::new(
            self.scope
                .transcript
                .as_deref()
                .ok_or(Error::UnknownProject)?,
        );
        let info = fs::symlink_metadata(file).map_err(|_| Error::UnknownProject)?;
        if !info.is_file() || info.len() != self.size || info.modified()? != self.modified {
            return Err(Error::UnknownProject);
        }
        let (project, _) = super::in_scope(dir, &self.scope, None, |_| Ok(()))?;
        if project.resumed != self.resumed {
            return Err(Error::Disabled);
        }
        Ok(())
    }

    pub(super) async fn check(&self, st: &AppState) -> Result<(), Error> {
        if st
            .list
            .fresh_session(&self.scope.name)
            .await
            .map_err(|_| Error::Unavailable)?
            .is_some()
        {
            return Err(Error::Conflict);
        }
        let job = self.clone();
        let dir = st.hangar_dir.clone();
        tokio::task::spawn_blocking(move || job.validate(&dir))
            .await
            .map_err(|_| Error::Unavailable)?
    }
}

pub(super) async fn enqueue(
    st: &AppState,
    row: &SessionRow,
    config: &Settings,
) -> Result<(), Error> {
    let scope = super::scope(st, &row.name).await?;
    if scope.generation != config.generation
        || scope.transcript != row.jsonl
        || row.lifecycle_id.as_ref() != Some(&scope.life)
        || row.orq_arbiter.is_some()
        || row.provider == "orq"
        || row.shared
        || row.owner.is_some()
        || row.guest_kind.is_some()
    {
        return Err(Error::UnknownProject);
    }
    let dir = st.hangar_dir.clone();
    let home = st.accounts.env.home.clone();
    let since = config.capture_since;
    // Lista explícita para que prévias, perguntas e argumentos de ferramentas não entrem no arquivo.
    let minimal = serde_json::json!({
        "name":row.name,"provider":row.provider,"jsonl":row.jsonl,"cwd":row.cwd,
        "lifecycle_id":row.lifecycle_id,"headless":row.headless,"engine":row.engine,
        "engine_account":row.engine_account,"engine_binding":row.engine_binding,
        "codex_home":row.codex_home,"conta":row.conta,"limited":row.limited
    });
    tokio::task::spawn_blocking(move || {
        let row: SessionRow = serde_json::from_value(minimal).map_err(|_| Error::Invalid)?;
        let key = scope.key.as_deref().ok_or(Error::UnknownProject)?;
        let created = super::creation(&home, key, &row.provider, since)?;
        let file = scope.transcript.as_deref().ok_or(Error::UnknownProject)?;
        let info = fs::symlink_metadata(file)?;
        if !info.is_file() {
            return Err(Error::UnknownProject);
        }
        super::remember_project(&dir, key, &scope.cwd);
        let (project, _) = super::in_scope(&dir, &scope, None, |_| Ok(()))?;
        let folder = location(&dir)?;
        fs::create_dir_all(&folder)?;
        let path = folder.join(hangar_core::ids::sha256_hex(key.as_bytes()));
        let job = Job {
            scope,
            created,
            row,
            resumed: project.resumed,
            modified: info.modified()?,
            size: info.len(),
        };
        atomic_write(
            &path,
            &serde_json::to_vec(&job).map_err(|_| Error::Invalid)?,
        )?;
        Ok(())
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

pub(super) async fn drain(
    st: &Arc<AppState>,
    settings: &Settings,
    retry: &mut HashMap<String, Instant>,
) {
    let Ok(folder) = location(&st.hangar_dir) else {
        return;
    };
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let key = format!("closed:{}", entry.file_name().to_string_lossy());
        if path.is_symlink() || retry.get(&key).is_some_and(|time| *time > Instant::now()) {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else { continue };
        let Ok(job) = serde_json::from_slice::<Job>(&bytes) else {
            continue;
        };
        let result = super::process(st, &job.row, settings, true, Some(&job)).await;
        match result {
            Ok(true) | Err(Error::Disabled | Error::UnknownProject | Error::NotFound) => {
                if fs::read(&path).ok().as_ref() == Some(&bytes) && fs::remove_file(&path).is_err()
                {
                    tracing::warn!(
                        code = "memory_pending_cleanup",
                        "não foi possível retirar a pendência de resumo"
                    );
                }
            }
            Ok(false) => {}
            Err(_) => {
                retry.insert(key, Instant::now() + RETRY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_memory::settings;

    #[test]
    fn memory_summary_pending_survives_restart_but_rejects_a_changed_file_or_pause() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let key = "a";
        let cwd = dir.join("work");
        fs::create_dir(&cwd).unwrap();
        settings::set(dir, true).unwrap();
        let current = settings::configure(dir, true, Some(settings::SummaryMode::Session)).unwrap();
        super::super::remember_project(dir, key, &cwd);
        let project = hangar_memory::project::resolve(&dir.join("memory"), &cwd).unwrap();
        let transcript = cwd.join("file.jsonl");
        fs::write(&transcript, "linha privada").unwrap();
        let meta = fs::metadata(&transcript).unwrap();
        let job = Job {
            scope: Scope {
                provider: "claude".to_owned(),
                key: Some(key.into()),
                name: "nome".into(),
                life: "k:a".into(),
                public_life: "k:a".into(),
                sid: Some("file".into()),
                project: project.clone(),
                cwd,
                generation: current.generation,
                claude_terminal: false,
                transfer: None,
                transcript: Some(transcript.to_string_lossy().into_owned()),
            },
            created: 1.0,
            resumed: 0,
            size: meta.len(),
            modified: meta.modified().unwrap(),
            row: serde_json::from_value(serde_json::json!({"name":"nome"})).unwrap(),
        };
        let text = serde_json::to_string(&job).unwrap();
        assert!(!text.contains("linha privada"));
        let restored: Job = serde_json::from_str(&text).unwrap();
        restored.validate(dir).unwrap();
        settings::pause(&dir.join("memory"), &project, true).unwrap();
        assert!(matches!(restored.validate(dir), Err(Error::UnknownProject)));
        fs::write(&transcript, "outra linha com tamanho distinto").unwrap();
        assert!(restored.validate(dir).is_err());
    }
}
