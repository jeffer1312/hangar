//! O fechamento reserva só os metadados da leitura. Nenhuma chamada ao modelo segura o fechamento.
use super::{AppState, End, Error, Project, Refusal, Retries, Scope, SessionRow, Settings, settings};
use crate::telemetry_hooks::uptime;
use hangar_core::fs::atomic_write;
use hangar_memory::forget;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Fim do trecho já escrito no fechamento que prova que o arquivo só cresceu desde então.
const PROOF_BYTES: u64 = 4096;

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Job {
    pub scope: Scope,
    pub created: f64,
    row: SessionRow,
    resumed: u64,
    pub size: u64,
    /// Impressão do fim do arquivo até `size`; as pendências antigas não a têm.
    #[serde(default)]
    proof: Option<String>,
}

fn proof(file: &Path, size: u64) -> std::io::Result<String> {
    let mut source = fs::File::open(file)?;
    source.seek(SeekFrom::Start(size.saturating_sub(PROOF_BYTES)))?;
    let mut end = Vec::new();
    source.take(size.min(PROOF_BYTES)).read_to_end(&mut end)?;
    Ok(hangar_core::ids::sha256_hex(&end))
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
    /// Por que o transcript do fechamento não existe mais; `None` quando ele está lá, inteiro ou só
    /// com linhas a mais, que o agente costuma escrever ao sair.
    fn lost(&self) -> Result<Option<&'static str>, Error> {
        let file = Path::new(
            self.scope
                .transcript
                .as_deref()
                .ok_or(Error::UnknownProject)?,
        );
        let info = match fs::symlink_metadata(file) {
            Ok(info) => info,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Some("transcript_gone")),
            Err(error) => return Err(error.into()),
        };
        let kept = info.is_file()
            && info.len() >= self.size
            && match &self.proof {
                Some(expected) => proof(file, self.size)? == *expected,
                None => true,
            };
        Ok((!kept).then_some("transcript_replaced"))
    }

    /// Motivo definitivo para desistir da pendência; `None` quando a falha ainda pode passar.
    fn settled(&self, dir: &Path) -> Option<&'static str> {
        if let Ok(Some(reason)) = self.lost() {
            return Some(reason);
        }
        let root = dir.join("memory");
        let id = &self.scope.project;
        if forget::forgotten(&root, id).unwrap_or(false) {
            return Some("project_forgotten");
        }
        let project = |resumed| Project { id: id.clone(), resumed };
        let current = project(settings::resume_since(&root, id));
        // A origem é gravada uma vez só e, perdida ou trocada, não volta para esta pendência. A pasta
        // que hoje aponta para outro projeto volta (remote desfeito, worktree no meio da remoção), por
        // isso aqui vale o projeto do fechamento e `Moved` nunca encerra.
        match super::refusal(dir, &root, &self.scope, &current, Some(&project(self.resumed))).ok()?? {
            Refusal::OriginMissing => Some("origin_missing"),
            Refusal::OriginChanged => Some("origin_changed"),
            Refusal::Paused | Refusal::Resumed => Some("project_paused"),
            Refusal::Shared => Some("shared_session"),
            Refusal::OriginUnreadable | Refusal::Moved | Refusal::StorageLinked => None,
        }
    }

    /// Trocar só o modelo ou a pasta muda a geração e mantém a autorização. Religar a memória ou
    /// trocar o destino recomeça a captura, e a conversa fechada antes disso fica de fora.
    fn renew(&mut self, current: &Settings) -> bool {
        let authorized = self.scope.generation == current.generation
            || self.created > current.capture_since as f64;
        if authorized {
            self.scope.generation = current.generation;
        }
        authorized
    }

    fn validate(&self, dir: &Path) -> Result<(), Error> {
        if self.lost()?.is_some() {
            return Err(Error::UnknownProject);
        }
        let (project, _) = super::in_scope(dir, &self.scope, None, |_| Ok(()))?;
        if project.resumed != self.resumed {
            return Err(Error::Disabled);
        }
        Ok(())
    }

    pub(super) async fn check(&self, st: &AppState) -> Result<(), Error> {
        // Outra sessão pode já usar o mesmo nome: só a própria, ainda de pé, segura a pendência.
        if st
            .list
            .fresh_session(&self.scope.name)
            .await
            .map_err(|_| Error::Unavailable)?
            .is_some_and(|(row, _)| {
                row.lifecycle_id.as_ref() == Some(&self.scope.life)
                    || row.jsonl == self.scope.transcript
            })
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
        let size = info.len();
        let proof = Some(proof(Path::new(file), size)?);
        let job = Job {
            scope,
            created,
            row,
            resumed: project.resumed,
            proof,
            size,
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

/// O que fazer com a pendência depois de tentá-la.
#[derive(Debug, PartialEq, Eq)]
enum Fate {
    /// Encerrar, com o motivo que vai ao diário.
    Close(&'static str),
    /// Ainda há conversa a ler.
    Keep,
    /// Sem vaga local: volta logo, sem contar falha.
    Hold,
}

impl From<End> for Fate {
    fn from(end: End) -> Self {
        match end {
            End::Done => Self::Close("done"),
            End::Refused => Self::Close("reply_refused"),
            End::More => Self::Keep,
            End::Busy => Self::Hold,
        }
    }
}

async fn outcome(
    st: &Arc<AppState>,
    job: &mut Job,
    current: &Settings,
) -> Result<Fate, Error> {
    if !job.renew(current) {
        return Ok(Fate::Close("memory_disabled"));
    }
    match super::process(st, &job.row, current, true, Some(&*job)).await {
        Ok(end) => Ok(end.into()),
        Err(Error::NotFound) => Ok(Fate::Close("transcript_unreadable")),
        Err(error) => job.settled(&st.hangar_dir).map(Fate::Close).ok_or(error),
    }
}

pub(super) async fn drain(
    st: &Arc<AppState>,
    current: &Settings,
    retry: &mut Retries,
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
        if path.is_symlink() || retry.waiting(&key, uptime()) {
            continue;
        }
        let read = fs::read(&path).map_err(Error::from).and_then(|bytes| {
            let job = serde_json::from_slice::<Job>(&bytes).map_err(|_| Error::Invalid)?;
            Ok((bytes, job))
        });
        let (bytes, mut job) = match read {
            Ok(read) => read,
            Err(error) => {
                super::postpone(retry, &key, "", &error);
                continue;
            }
        };
        let reason = match outcome(st, &mut job, current).await {
            Ok(Fate::Close(reason)) => reason,
            Ok(Fate::Keep) => {
                retry.done(&key);
                continue;
            }
            Ok(Fate::Hold) => {
                super::hold(retry, &key, &job.scope.name);
                continue;
            }
            Err(error) => {
                super::postpone(retry, &key, &job.scope.name, &error);
                continue;
            }
        };
        retry.done(&key);
        tracing::info!(
            code = "memory_pending_dropped",
            session = job.scope.name.as_str(),
            reason,
            "pendência de resumo encerrada"
        );
        if fs::read(&path).ok().as_ref() == Some(&bytes) && fs::remove_file(&path).is_err() {
            tracing::warn!(
                code = "memory_pending_cleanup",
                "não foi possível retirar a pendência de resumo"
            );
            retry.postpone(&key, uptime());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uma conversa fechada com 13 bytes no transcript.
    fn closed(dir: &Path) -> (Job, PathBuf) {
        let key = "a";
        let cwd = dir.join("work");
        fs::create_dir(&cwd).unwrap();
        settings::set(dir, true).unwrap();
        let current = settings::configure(dir, true, Some(settings::SummaryMode::Session)).unwrap();
        super::super::remember_project(dir, key, &cwd);
        let project = hangar_memory::project::resolve(&dir.join("memory"), &cwd).unwrap();
        let transcript = dir.join("file.jsonl");
        fs::write(&transcript, "linha privada").unwrap();
        let size = fs::metadata(&transcript).unwrap().len();
        let job = Job {
            scope: Scope {
                provider: "claude".to_owned(),
                key: Some(key.into()),
                name: "nome".into(),
                life: "k:a".into(),
                public_life: "k:a".into(),
                sid: Some("file".into()),
                project,
                cwd,
                generation: current.generation,
                claude_terminal: false,
                transfer: None,
                transcript: Some(transcript.to_string_lossy().into_owned()),
            },
            created: current.capture_since as f64 + 1.0,
            resumed: 0,
            size,
            proof: Some(proof(&transcript, size).unwrap()),
            row: serde_json::from_value(serde_json::json!({"name":"nome"})).unwrap(),
        };
        (job, transcript)
    }

    #[test]
    fn memory_summary_pending_survives_restart_and_a_transcript_that_only_grew() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let (job, transcript) = closed(dir);
        let text = serde_json::to_string(&job).unwrap();
        assert!(!text.contains("linha privada"));
        let restored: Job = serde_json::from_str(&text).unwrap();
        restored.validate(dir).unwrap();
        // O agente escreve mais uma linha ao sair.
        fs::write(&transcript, "linha privada\nresumo de custo\n").unwrap();
        restored.validate(dir).unwrap();
        assert_eq!(restored.settled(dir), None);
        // Mesmo tamanho e outro conteúdo, arquivo menor e arquivo apagado não são mais a conversa.
        fs::write(&transcript, "linha trocada").unwrap();
        assert!(matches!(restored.validate(dir), Err(Error::UnknownProject)));
        assert_eq!(restored.settled(dir), Some("transcript_replaced"));
        fs::write(&transcript, "linha").unwrap();
        assert!(restored.validate(dir).is_err());
        assert_eq!(restored.settled(dir), Some("transcript_replaced"));
        fs::remove_file(&transcript).unwrap();
        assert!(restored.validate(dir).is_err());
        assert_eq!(restored.settled(dir), Some("transcript_gone"));
    }

    #[test]
    fn memory_summary_pending_written_by_the_previous_version_is_still_read() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let (job, transcript) = closed(dir);
        let mut old = serde_json::to_value(&job).unwrap();
        old.as_object_mut().unwrap().remove("proof");
        old["modified"] = serde_json::json!({"secs_since_epoch":1,"nanos_since_epoch":0});
        let old: Job = serde_json::from_value(old).unwrap();
        fs::write(&transcript, "linha privada\nmais uma\n").unwrap();
        old.validate(dir).unwrap();
        fs::write(&transcript, "linha").unwrap();
        assert!(old.validate(dir).is_err());
    }

    #[test]
    fn memory_summary_pending_is_only_dropped_for_reasons_that_do_not_pass() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let (job, _) = closed(dir);
        let root = dir.join("memory");
        let project = job.scope.project.clone();
        // Projeto que não se resolve agora: a pendência falha e fica.
        let mut elsewhere = job.clone();
        elsewhere.scope.cwd = dir.join("file.jsonl");
        assert!(matches!(elsewhere.validate(dir), Err(Error::UnknownProject)));
        assert_eq!(elsewhere.settled(dir), None);
        // Nem a pasta que hoje é de outro projeto.
        let mut moved = job.clone();
        moved.scope.cwd = dir.join("outra");
        fs::create_dir(&moved.scope.cwd).unwrap();
        assert!(matches!(moved.validate(dir), Err(Error::UnknownProject)));
        assert_eq!(moved.settled(dir), None);
        // Já a origem não é regravada para uma conversa fechada.
        let origin = super::super::origin_path(&root, "a").unwrap();
        fs::write(&origin, "outro projeto").unwrap();
        assert!(matches!(job.validate(dir), Err(Error::UnknownProject)));
        assert_eq!(job.settled(dir), Some("origin_changed"));
        fs::remove_file(&origin).unwrap();
        assert!(matches!(job.validate(dir), Err(Error::UnknownProject)));
        assert_eq!(job.settled(dir), Some("origin_missing"));
        fs::write(&origin, &project).unwrap();
        // A pasta apagada depois do fechamento não tira a conversa do projeto dela.
        fs::remove_dir(&job.scope.cwd).unwrap();
        job.validate(dir).unwrap();
        settings::pause(&root, &project, true).unwrap();
        assert!(matches!(job.validate(dir), Err(Error::UnknownProject)));
        assert_eq!(job.settled(dir), Some("project_paused"));
        forget::add(&root, std::slice::from_ref(&project)).unwrap();
        assert_eq!(job.settled(dir), Some("project_forgotten"));
    }

    #[test]
    fn memory_summary_pending_says_when_the_last_batch_was_refused() {
        assert_eq!(Fate::from(End::Done), Fate::Close("done"));
        assert_eq!(Fate::from(End::Refused), Fate::Close("reply_refused"));
        assert_eq!(Fate::from(End::More), Fate::Keep);
        // Sem vaga local a pendência fica, e sem contar como falha.
        assert_eq!(Fate::from(End::Busy), Fate::Hold);
    }

    #[test]
    fn memory_summary_pending_follows_a_new_model_but_not_a_new_authorization() {
        let temp = tempfile::tempdir().unwrap();
        let (mut job, _) = closed(temp.path());
        let mut current = settings::read(temp.path()).unwrap();
        current.generation += 1;
        assert!(job.renew(&current));
        assert_eq!(job.scope.generation, current.generation);
        // Religar ou trocar o destino recomeça a captura depois desta conversa.
        current.generation += 1;
        current.capture_since += 60;
        assert!(!job.renew(&current));
        assert_ne!(job.scope.generation, current.generation);
    }
}
