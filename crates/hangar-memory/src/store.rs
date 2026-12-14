//! Notas privadas de um único projeto em bundle OKF v0.2 com repositório Git local.

pub(crate) mod git;
mod hit;
mod index;
pub(crate) mod okf;

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use hangar_core::fs::lock_file;
use hangar_dream::secrets::scrub;

use crate::Error;

pub use hit::{EvidenceStatus, Origin, Relation, SearchHit};

pub const REVIEW_SOURCES: usize = 128;
const MAX_NOTE_BYTES: u64 = 128 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Note,
    Summary,
    Decision,
    Solution,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Validity {
    #[default]
    Current,
    Superseded,
    Invalid,
    Conflicted,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub id: Option<String>,
    #[serde(default)]
    pub expected_revision: u64,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub kind: Kind,
    pub evidence: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub validity: Validity,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Note {
    pub id: String,
    pub revision: u64,
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub kind: Kind,
    pub evidence: Option<String>,
    pub pinned: bool,
    pub validity: Validity,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub links: Vec<String>,
    #[serde(default)]
    pub backlinks: Vec<String>,
    // A entrada comum (Draft) nunca declara quais fontes o Sonho revisou.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) reviewed_versions: Vec<String>,
}

impl Note {
    pub fn reviewed_versions(&self) -> &[String] {
        &self.reviewed_versions
    }
}

pub struct Store {
    pub(crate) root: PathBuf,
}

impl Store {
    /// # Errors
    /// Sem nome de diretório em UTF-8, a captura não pode verificar a pausa do projeto.
    pub fn project_id(&self) -> Result<&str, Error> {
        self.root
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(Error::UnknownProject)
    }

    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
        }
    }

    /// Uma nota excluída também retorna [Error::NotFound].
    pub fn get(&self, id: &str) -> Result<Note, Error> {
        Ok(self.read_hit(id)?.note)
    }

    /// Lê a mesma revisão de [Self::get] com as relações do índice.
    ///
    /// # Errors
    /// Retorna os mesmos erros de [Self::get].
    pub fn read_hit(&self, id: &str) -> Result<SearchHit, Error> {
        let _lock = self.lock()?;
        let note = self.latest(id)?;
        let incoming = index::with_connection(self, |db| index::backlinks(db, id))?;
        Ok(SearchHit::new(note, String::new(), incoming))
    }

    /// O marcador prevalece sobre o histórico e impede a recriação pelo mesmo ID.
    ///
    /// # Errors
    /// Retorna os erros de [Self::get] ou [Error::Conflict] se a revisão mudou.
    pub fn delete(&self, id: &str, expected_revision: u64) -> Result<(), Error> {
        let _lock = self.lock()?;
        let current = self.latest(id)?;
        if current.revision != expected_revision {
            return Err(Error::Conflict);
        }
        crate::replica::dirty(self)?;
        self.mark_deleted(id, expected_revision)
    }

    pub(crate) fn mark_deleted(&self, id: &str, expected_revision: u64) -> Result<(), Error> {
        let _ = self.note_path(id)?;
        private_directory(&self.root)?;
        index::invalidate(self, id)?;
        let index_md = self.build_index(None, Some(id))?;
        git::commit_delete(&self.root, id, expected_revision, &index_md)
    }

    /// Busca até 100 notas vigentes. Sem termos, lista as fixadas primeiro.
    ///
    /// # Errors
    /// Retorna [Error::Invalid] para consulta grande ou [Error::Unavailable]
    /// se não conseguir ler as notas ou reconstruir o índice.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Note>, Error> {
        Ok(self
            .search_hits(query, limit)?
            .into_iter()
            .map(|hit| hit.note)
            .collect())
    }

    /// Inclui o trecho relevante, a origem e os tipos dos vínculos nas duas direções.
    ///
    /// # Errors
    /// Retorna os mesmos erros de [Self::search].
    pub fn search_hits(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, Error> {
        if query.len() > 1024 || query.contains('\0') {
            return Err(Error::Invalid);
        }
        self.find(query.trim(), limit.min(100))
    }

    /// Exporta as notas vigentes de um projeto, sem o teto da busca interativa.
    ///
    /// # Errors
    /// Retorna [Error::Unavailable] se a leitura ou a reconstrução do índice falhar.
    pub fn current_notes(&self) -> Result<Vec<Note>, Error> {
        Ok(self
            .find("", i64::MAX as usize)?
            .into_iter()
            .map(|hit| hit.note)
            .collect())
    }

    fn find(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, Error> {
        let _lock = self.lock()?;
        index::with_connection(self, |db| {
            let mut notes = Vec::new();
            for (id, snippet) in index::search(db, query, limit)? {
                let note = match self.latest(&id) {
                    Ok(note) if note.validity == Validity::Current => note,
                    Ok(_) | Err(Error::NotFound) => continue,
                    Err(error) => return Err(error),
                };
                notes.push(SearchHit::new(note, snippet, index::backlinks(db, &id)?));
            }
            Ok(notes)
        })
    }

    /// Substitui só o SQLite a partir dos arquivos OKF de cada nota.
    ///
    /// # Errors
    /// Retorna [Error::Unavailable] para falhas de acesso ou revisões corrompidas.
    pub fn rebuild(&self) -> Result<(), Error> {
        let _lock = self.lock()?;
        index::rebuild(self)?;
        Ok(())
    }

    /// A criação exige revisão zero. Uma revisão obsoleta retorna [Error::Conflict].
    pub fn save(&self, draft: Draft) -> Result<Note, Error> {
        self.write(draft, false, Vec::new())
    }

    /// Vincula a revisão às versões lidas sem copiar referências de arquivo ou tarefas.
    ///
    /// # Errors
    /// [Error::Invalid] para fontes inválidas ou tentativa de editar uma revisão.
    /// Demais erros como em [Self::save].
    pub fn save_review(&self, draft: Draft, mut versions: Vec<String>) -> Result<Note, Error> {
        if versions.is_empty() || draft.expected_revision != 0 {
            return Err(Error::Invalid);
        }
        versions.sort_unstable();
        self.write(draft, false, versions)
    }

    pub(crate) fn import_note(&self, draft: Draft) -> Result<Note, Error> {
        self.write(draft, true, Vec::new())
    }

    fn write(
        &self,
        draft: Draft,
        importing: bool,
        reviewed_versions: Vec<String>,
    ) -> Result<Note, Error> {
        let id = draft.id.unwrap_or_else(|| hangar_core::ids::random_hex(16));
        let _lock = self.lock()?;
        let _ = self.note_path(&id)?;
        if git::deleted(&self.root, &id)? {
            return Err(Error::Conflict);
        }
        let current = git::revisions(&self.root, &id)?
            .first()
            .copied()
            .unwrap_or_default();
        let undone = current > 0 && git::import_undone(&self.root, &id, current)?;
        let allowed = if importing {
            current == 0 || undone
        } else {
            !undone && draft.expected_revision == current
        };
        if !allowed || (current > 0 && crate::replica::has_conflict(self, &id)?) {
            return Err(Error::Conflict);
        }
        let mut note = Note {
            id,
            revision: current.checked_add(1).ok_or(Error::Unavailable)?,
            title: draft.title,
            body: draft.body,
            kind: draft.kind,
            evidence: draft.evidence,
            reviewed_versions,
            pinned: draft.pinned,
            validity: draft.validity,
            updated_at: Utc::now(),
            links: Vec::new(),
            backlinks: Vec::new(),
        };
        sanitize(&mut note)?;
        if current > 0 && !importing && note.kind == Kind::Summary && note.id.starts_with("dream-")
        {
            let previous = read_revision(self, &note.id, current)?;
            // Fixar a síntese não torna as mesmas fontes pendentes em outra máquina.
            if previous.kind == note.kind
                && previous.title == note.title
                && previous.body == note.body
                && previous.evidence == note.evidence
                && previous.validity == note.validity
            {
                note.reviewed_versions = previous.reviewed_versions;
            }
        }
        private_directory(&self.root)?;
        crate::replica::dirty(self)?;
        note.backlinks = hit::ids(&index::invalidate(self, &note.id)?);
        let index_md = self.build_index(Some(&note), None)?;
        git::commit_write(&self.root, &note, current == 0, &index_md)?;
        Ok(note)
    }

    /// Versões da mais recente para a mais antiga, lidas do repositório Git do bundle.
    ///
    /// # Errors
    /// Retorna [Error::Invalid] para ID inválido, [Error::NotFound] para
    /// nota ausente e [Error::Unavailable] para falhas de leitura.
    pub fn history(&self, id: &str) -> Result<Vec<Note>, Error> {
        let _lock = self.lock_for(Some(id))?;
        let _ = self.note_path(id)?;
        if git::deleted(&self.root, id)? {
            return Err(Error::NotFound);
        }
        let versions = git::revisions(&self.root, id)?;
        if versions.is_empty() || git::import_undone(&self.root, id, versions[0])? {
            return Err(Error::NotFound);
        }
        versions
            .into_iter()
            .map(|revision| read_revision(self, id, revision))
            .collect()
    }

    /// IDs repetidos invalidam o lote inteiro.
    pub fn delete_batch(&self, versions: &[(String, u64)]) -> Result<(), Error> {
        self.remove_batch(versions, None)
    }

    pub(crate) fn undo_import(&self, batch: &str, versions: &[(String, u64)]) -> Result<(), Error> {
        self.remove_batch(versions, Some(batch))
    }

    // A validação precede a primeira escrita. Após falha de disco, o lote pode ser retomado.
    fn remove_batch(&self, versions: &[(String, u64)], batch: Option<&str>) -> Result<(), Error> {
        let _lock = self.lock()?;
        let mut seen = std::collections::HashSet::new();
        let mut pending = Vec::new();
        for (id, revision) in versions {
            if !seen.insert(id) {
                return Err(Error::Invalid);
            }
            let _ = self.note_path(id)?;
            if git::deleted(&self.root, id)? {
                if git::deleted_revision(&self.root, id)? != Some(*revision) {
                    return Err(Error::Conflict);
                }
            } else if let Some(batch) = batch {
                if git::revisions(&self.root, id)?.first() != Some(revision) {
                    return Err(Error::Conflict);
                }
                if !git::import_undone(&self.root, id, *revision)? {
                    let note = read_revision(self, id, *revision)?;
                    if note.evidence != Some(format!("Importação {batch}")) {
                        return Err(Error::Conflict);
                    }
                    pending.push((id, *revision));
                }
            } else if self.latest(id)?.revision != *revision {
                return Err(Error::Conflict);
            } else {
                pending.push((id, *revision));
            }
        }
        crate::replica::dirty(self)?;
        for (id, revision) in pending {
            if batch.is_some() {
                self.undo_revision(id, revision)?;
            } else {
                self.mark_deleted(id, revision)?;
            }
        }
        Ok(())
    }

    /// # Errors
    /// ID inválido ou falha de leitura impedem confirmar a exclusão permanente.
    pub fn is_deleted(&self, id: &str) -> Result<bool, Error> {
        let _lock = self.lock()?;
        let _ = self.note_path(id)?;
        git::deleted(&self.root, id)
    }

    pub(crate) fn latest(&self, id: &str) -> Result<Note, Error> {
        let path = self.note_path(id)?;
        if git::deleted(&self.root, id)? {
            return Err(Error::NotFound);
        }
        let versions = git::revisions(&self.root, id)?;
        if let Some(&revision) = versions.first() {
            if git::import_undone(&self.root, id, revision)? {
                return Err(Error::NotFound);
            }
            return read_working_file(&path, id, Some(revision));
        }
        if !path.try_exists()? {
            return Err(Error::NotFound);
        }
        read_working_file(&path, id, None)
    }

    pub(crate) fn lock(&self) -> Result<fs::File, Error> {
        self.lock_for(None)
    }

    fn lock_for(&self, history: Option<&str>) -> Result<fs::File, Error> {
        private_directory(&self.root)?;
        let path = self.root.join("store.lock");
        reject_symlink(&path)?;
        let lock = lock_file(&path)?;
        git::recover(self)?;
        crate::replica::recover(self, history)?;
        Ok(lock)
    }

    // A réplica já conferiu a causalidade e mantém a trava até confirmar o cursor.
    pub(crate) fn publish_replica(&self, note: &Note) -> Result<(), Error> {
        let _ = self.note_path(&note.id)?;
        private_directory(&self.root)?;
        if git::deleted(&self.root, &note.id)? {
            return Err(Error::Conflict);
        }
        index::invalidate(self, &note.id)?;
        let is_create = git::revisions(&self.root, &note.id)?.is_empty();
        let index_md = self.build_index(Some(note), None)?;
        git::commit_write(&self.root, note, is_create, &index_md)
    }

    pub(crate) fn undo_revision(&self, id: &str, revision: u64) -> Result<(), Error> {
        let _ = self.note_path(id)?;
        private_directory(&self.root)?;
        index::invalidate(self, id)?;
        let index_md = self.build_index(None, Some(id))?;
        git::commit_undo(&self.root, id, revision, &index_md)
    }

    pub(crate) fn note_path(&self, id: &str) -> Result<PathBuf, Error> {
        if !valid_id(id) {
            return Err(Error::Invalid);
        }
        let path = self.root.join(format!("{id}.md"));
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_symlink() || !metadata.is_file() => {
                return Err(Error::Unavailable);
            }
            Ok(_) => (),
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
        Ok(path)
    }

    /// Lista os IDs presentes como arquivos `.md` de conceito no working tree do bundle.
    pub(crate) fn active_ids(&self) -> Result<Vec<String>, Error> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(file) = name.to_str() else {
                continue;
            };
            if matches!(file, "index.md" | "log.md") {
                continue;
            }
            let Some(id) = file.strip_suffix(".md") else {
                continue;
            };
            if !valid_id(id) {
                continue;
            }
            let file_type = entry.file_type()?;
            if file_type.is_symlink() || !file_type.is_file() {
                return Err(Error::Unavailable);
            }
            ids.push(id.to_owned());
        }
        ids.sort_unstable();
        Ok(ids)
    }

    /// Todos os IDs conhecidos no working tree ou no histórico Git (incluindo deletados/desfeitos).
    pub(crate) fn known_ids(&self) -> Result<Vec<String>, Error> {
        let mut ids: BTreeSet<String> = self.active_ids()?.into_iter().collect();
        ids.extend(git::tracked_ids(&self.root)?);
        Ok(ids.into_iter().collect())
    }

    pub(crate) fn build_index(
        &self,
        override_note: Option<&Note>,
        exclude_id: Option<&str>,
    ) -> Result<String, Error> {
        let mut notes = Vec::new();
        for id in self.active_ids()? {
            if exclude_id == Some(id.as_str()) || override_note.is_some_and(|n| n.id == id) {
                continue;
            }
            if let Ok(note) = self.latest(&id)
                && note.validity == Validity::Current
            {
                notes.push(note);
            }
        }
        if let Some(note) = override_note
            && note.validity == Validity::Current
        {
            notes.push(note.clone());
        }
        Ok(okf::render_index(&notes))
    }
}

pub(crate) fn deleted(store: &Store, id: &str) -> Result<bool, Error> {
    git::deleted(&store.root, id)
}

pub(crate) fn import_undone(store: &Store, id: &str, revision: u64) -> Result<bool, Error> {
    git::import_undone(&store.root, id, revision)
}

pub(crate) fn revisions(store: &Store, id: &str) -> Result<Vec<u64>, Error> {
    git::revisions(&store.root, id)
}

fn private_directory(path: &Path) -> Result<(), Error> {
    reject_symlink(path)?;
    let mut options = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        options.mode(0o700);
    }
    Ok(options.recursive(true).create(path)?)
}

pub(crate) fn reject_symlink(path: &Path) -> Result<(), Error> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_symlink() => Err(Error::Unavailable),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn sanitize(note: &mut Note) -> Result<(), Error> {
    fn clean(value: &mut String, max: usize) -> Result<(), Error> {
        if value.len() > max || value.trim().is_empty() || value.contains('\0') {
            return Err(Error::Invalid);
        }
        if let std::borrow::Cow::Owned(cleaned) = scrub(value) {
            if cleaned.len() > max {
                return Err(Error::Invalid);
            }
            *value = cleaned;
        }
        Ok(())
    }
    let versions = &note.reviewed_versions;
    if !versions.is_empty()
        && (note.kind != Kind::Summary
            || !note.id.starts_with("dream-")
            || !note
                .evidence
                .as_deref()
                .is_some_and(|s| s.starts_with("Sonho "))
            || versions.len() > REVIEW_SOURCES
            || versions.windows(2).any(|pair| pair[0] >= pair[1])
            || versions
                .iter()
                .any(|hash| hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit())))
    {
        return Err(Error::Invalid);
    }
    clean(&mut note.title, 512)?;
    clean(&mut note.body, 64 * 1024)?;
    if let Some(evidence) = &mut note.evidence {
        clean(evidence, 4096)?;
    }
    note.links = hit::ids(&note.relations());
    note.backlinks.clear();
    Ok(())
}

pub(crate) fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
        && !matches!(
            id,
            "index"
                | "log"
                | "con"
                | "prn"
                | "aux"
                | "nul"
                | "com1"
                | "com2"
                | "com3"
                | "com4"
                | "com5"
                | "com6"
                | "com7"
                | "com8"
                | "com9"
                | "lpt1"
                | "lpt2"
                | "lpt3"
                | "lpt4"
                | "lpt5"
                | "lpt6"
                | "lpt7"
                | "lpt8"
                | "lpt9"
        )
        && scrub(id) == id
}

fn read_working_file(path: &Path, id: &str, expected_revision: Option<u64>) -> Result<Note, Error> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_symlink() || !meta.is_file() || meta.len() > MAX_NOTE_BYTES {
        return Err(Error::Unavailable);
    }
    let text = fs::read_to_string(path)?;
    okf::parse_note(&text, id, expected_revision)
}

pub(crate) fn read_revision(store: &Store, id: &str, revision: u64) -> Result<Note, Error> {
    let path = store.note_path(id)?;
    let latest = git::revisions(&store.root, id)?.first().copied();
    if latest == Some(revision)
        && !git::deleted(&store.root, id)?
        && !git::import_undone(&store.root, id, revision)?
        && path.try_exists()?
    {
        return read_working_file(&path, id, Some(revision));
    }
    read_committed_revision(store, id, revision)
}

/// Lê sempre do blob Git da ref já confirmada, sem consultar o arquivo mutável no working tree.
pub(crate) fn read_committed_revision(
    store: &Store,
    id: &str,
    revision: u64,
) -> Result<Note, Error> {
    let text = git::read_blob(&store.root, id, revision)?;
    okf::parse_note(&text, id, Some(revision))
}

/// Lê uma nota já gravada no working tree (antes do commit final), usada na recuperação de falha.
pub(crate) fn read_uncommitted_file(
    store: &Store,
    id: &str,
    revision: u64,
) -> Result<Option<Note>, Error> {
    let path = store.note_path(id)?;
    if !path.try_exists()? {
        return Ok(None);
    }
    let note = read_working_file(&path, id, None)?;
    Ok((note.revision == revision).then_some(note))
}

#[cfg(test)]
mod tests;
