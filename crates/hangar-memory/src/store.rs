//! Notas privadas de um único projeto em bundle OKF v0.2 com repositório Git local.

pub(crate) mod git;
mod hit;
mod index;
pub(crate) mod okf;
mod query;

pub(crate) use query::content_words;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use hangar_core::fs::{atomic_write, lock_file};
use hangar_dream::secrets::scrub;

use crate::Error;

pub use hit::{EvidenceStatus, Moved, Origin, SearchHit};
pub use okf::relative_link;

pub const REVIEW_SOURCES: usize = 128;
const MAX_NOTE_BYTES: u64 = 128 * 1024;
pub(crate) const RUNTIME_DIR: &str = ".hangar";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Note,
    Summary,
    Decision,
    Solution,
    Inbox,
}

/// Subpasta OKF padrão correspondente a cada categoria de nota.
pub fn category_dir(kind: Kind) -> &'static str {
    match kind {
        Kind::Decision => "decisions",
        Kind::Solution => "solutions",
        Kind::Note => "notes",
        Kind::Summary => "sessions",
        Kind::Inbox => "inbox",
    }
}

/// Normaliza texto livre em um slug ASCII seguro para Concept ID OKF (1..=48 caracteres).
pub fn slugify(text: &str) -> String {
    slug_of(text).unwrap_or_else(|| "nota".to_owned())
}

/// O slug de `text`, ou `None` quando não sobra letra nem número para formar um.
pub(crate) fn slug_of(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len().min(48));
    let mut last_dash = true;
    for ch in text.chars() {
        let mapped = match ch {
            'a'..='z' | '0'..='9' => Some(ch),
            'A'..='Z' => Some(ch.to_ascii_lowercase()),
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => Some('e'),
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => Some('i'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => Some('o'),
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => Some('u'),
            'ç' | 'Ç' => Some('c'),
            'ñ' | 'Ñ' => Some('n'),
            _ => None,
        };
        if let Some(c) = mapped {
            if out.len() >= 48 {
                break;
            }
            out.push(c);
            last_dash = false;
        } else if !last_dash && out.len() < 48 {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    valid_segment(&trimmed).then_some(trimmed)
}

/// Gera um Concept ID OKF no formato `<categoria>/<slug>` (com sufixo opcional).
pub fn slug_id(kind: Kind, title: &str, suffix: Option<&str>) -> String {
    slug_id_in(category_dir(kind), title, suffix)
}

pub(crate) fn slug_id_in(dir: &str, title: &str, suffix: Option<&str>) -> String {
    let mut slug = slugify(title);
    if let Some(sfx) = suffix.filter(|s| !s.is_empty()) {
        let max_base = 63usize.saturating_sub(sfx.len());
        if slug.len() > max_base {
            slug.truncate(max_base);
            slug = slug.trim_end_matches('-').to_owned();
        }
        if slug.is_empty() {
            slug = "nota".to_owned();
        }
        slug = format!("{slug}-{sfx}");
    }
    if !valid_segment(&slug) {
        slug = "nota".to_owned();
    }
    format!("{dir}/{slug}")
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

/// Ordem da listagem do dono. `Kept` mantém a ordem recebida (a relevância de uma busca).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Order {
    Kept,
    #[default]
    Recent,
    Used,
    /// Só as notas nunca lidas, as mais novas primeiro.
    Never,
}

/// Teto de notas por página da listagem do dono.
pub const PAGE_MAX: usize = 30;

pub struct Page {
    pub notes: Vec<SearchHit>,
    /// Notas que passam no filtro, em todas as páginas.
    pub total: usize,
}

/// Filtra, ordena e recorta notas já lidas. `reads` recebe os IDs locais e só é chamado quando
/// a ordem depende das leituras; ID ausente conta zero.
///
/// # Errors
/// Os erros de `reads`.
pub fn page(
    mut hits: Vec<SearchHit>,
    kind: Option<Kind>,
    order: Order,
    offset: usize,
    limit: usize,
    reads: impl FnOnce(&[String]) -> Result<BTreeMap<String, u64>, Error>,
) -> Result<Page, Error> {
    if let Some(kind) = kind {
        hits.retain(|hit| hit.note.kind == kind);
    }
    let newest = |a: &SearchHit, b: &SearchHit| {
        b.note
            .updated_at
            .cmp(&a.note.updated_at)
            .then_with(|| a.note.id.cmp(&b.note.id))
    };
    match order {
        Order::Kept => (),
        Order::Recent => hits.sort_by(newest),
        Order::Used | Order::Never => {
            let ids: Vec<String> = hits.iter().map(|hit| hit.note.id.clone()).collect();
            let counts = reads(&ids)?;
            let count = |hit: &SearchHit| counts.get(&hit.note.id).copied().unwrap_or(0);
            if order == Order::Never {
                hits.retain(|hit| count(hit) == 0);
                hits.sort_by(newest);
            } else {
                hits.sort_by(|a, b| count(b).cmp(&count(a)).then_with(|| newest(a, b)));
            }
        }
    }
    let total = hits.len();
    let notes = hits
        .into_iter()
        .skip(offset)
        .take(limit.clamp(1, PAGE_MAX))
        .collect();
    Ok(Page { notes, total })
}

/// Versões de uma nota para mostrar na tela, da mais recente para a mais antiga.
#[derive(Clone, Debug, Serialize)]
pub struct HistoryView {
    pub notes: Vec<Note>,
    /// Revisões que existem e não puderam ser lidas.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<u64>,
}

/// Nota que ficou fora da lista e da busca porque o arquivo dela não pôde ser lido.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Unreadable {
    pub id: String,
    /// `not_a_file`, `too_large`, `not_text`, `no_header`, `bad_header`, `revision_mismatch`,
    /// `folder` (a pasta da nota) ou `io`; na versão recusada de outra máquina, só `bad_id`,
    /// `bad_content`, `taken`, `folder`, `not_a_file` ou `io`.
    pub reason: String,
}

/// O defeito do arquivo de uma nota. Sem `stamp`, a falha pode passar sozinha e a leitura
/// seguinte tenta de novo; com ele, só quando o arquivo (ou a revisão publicada) mudar.
pub(crate) struct Fault {
    pub(crate) reason: &'static str,
    pub(crate) stamp: Option<String>,
}

pub(crate) enum Reading {
    Note(Note),
    /// Excluída, desfeita ou nunca publicada.
    Gone,
    /// Publicada, mas sem o arquivo: some da lista, e volta se o arquivo voltar.
    Missing,
    Unreadable(Fault),
}

const ABSENT: &str = "absent";
const MISMATCH: &str = "revision_mismatch";
/// Defeitos em que não há um arquivo que se possa tirar do lugar.
const IMMOVABLE: [&str; 3] = ["io", "folder", "not_a_file"];

pub struct LocalSearch {
    pub hits: Vec<SearchHit>,
    pub confident: bool,
    pub identifier: bool,
}

/// Tamanho e mtime de dois arquivos, de [Store::status_stamp] ou [Store::notes_stamp].
pub type Stamp = (Option<(u64, u128)>, Option<(u64, u128)>);

#[derive(Clone)]
pub struct Store {
    pub(crate) root: PathBuf,
    project: Option<String>,
    label: Option<String>,
}

/// O desenho de um lugar: o que o mapa da memória mostra.
pub struct Outline {
    pub notes: Vec<NoteHead>,
    /// `(de, para)`.
    pub links: Vec<(String, String)>,
}

/// Uma nota sem o texto dela.
pub struct NoteHead {
    pub id: String,
    pub title: String,
    pub kind: String,
}

impl Store {
    /// # Errors
    /// Sem nome de diretório em UTF-8, a captura não pode verificar a pausa do projeto.
    pub fn project_id(&self) -> Result<&str, Error> {
        if let Some(id) = self.project.as_deref() {
            return Ok(id);
        }
        self.root
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(Error::UnknownProject)
    }

    pub fn new(root: &Path) -> Self {
        let (project, label) = read_project_meta(root);
        Self {
            root: root.to_owned(),
            project,
            label,
        }
    }

    pub fn with_project(
        root: &Path,
        project_id: impl Into<String>,
        label: Option<String>,
    ) -> Self {
        let id = project_id.into();
        let (existing_id, existing_label) = read_project_meta(root);
        let project = if id.is_empty() { existing_id } else { Some(id) };
        let label = label.filter(|s| !s.is_empty()).or(existing_label);
        Self {
            root: root.to_owned(),
            project,
            label,
        }
    }

    /// Caminho da pasta no disco onde o bundle OKF deste projeto está armazenado.
    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Diretório oculto `.hangar/` onde ficam arquivos internos (SQLite, locks, réplica).
    pub(crate) fn runtime_dir(&self) -> PathBuf {
        self.root.join(RUNTIME_DIR)
    }

    /// Garante a existência de `.hangar/` (sem symlinks) e devolve o caminho do arquivo interno.
    pub(crate) fn runtime_path(&self, name: &str) -> Result<PathBuf, Error> {
        private_directory(&self.root)?;
        let dir = self.runtime_dir();
        private_directory(&dir)?;
        if let Some(id) = self.project.as_deref() {
            let meta_path = dir.join("project.json");
            if !meta_path.try_exists()? {
                reject_symlink(&meta_path)?;
                let fallback_name = self
                    .root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|name| {
                        !(name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()))
                    });
                let data = match self.label.as_deref().or(fallback_name) {
                    Some(label) => serde_json::json!({"id": id, "label": label}).to_string(),
                    None => serde_json::json!({"id": id}).to_string(),
                };
                let _ = atomic_write(&meta_path, data.as_bytes());
            }
        }
        let path = dir.join(name);
        reject_symlink(&path)?;
        Ok(path)
    }

    /// Carimbo leve (tamanho e mtime de `index.md` e `.hangar/vectors.sqlite3`) para cache de status na UI.
    pub fn status_stamp(&self) -> Stamp {
        (
            path_stamp(&self.root.join("index.md")),
            path_stamp(&self.runtime_dir().join("vectors.sqlite3")),
        )
    }

    /// Do que uma contagem de notas depende: `index.md` e o índice de busca, que muda quando uma
    /// nota fica ilegível ou volta (a edição à mão não mexe no `index.md`).
    pub fn notes_stamp(&self) -> Stamp {
        (
            path_stamp(&self.root.join("index.md")),
            path_stamp(&self.runtime_dir().join(index::FILE)),
        )
    }

    /// Notas deixadas fora da lista e da busca. A consertada no disco sai daqui sozinha.
    ///
    /// # Errors
    /// [Error::Unavailable] se o bundle inteiro ou o índice não puder ser lido.
    pub fn unreadable_notes(&self) -> Result<Vec<Unreadable>, Error> {
        let _lock = self.lock()?;
        self.unreadable_locked()
    }

    pub(crate) fn unreadable_locked(&self) -> Result<Vec<Unreadable>, Error> {
        index::with_connection(self, |db| index::unreadable(db))
    }

    /// Lê a nota separando o defeito do arquivo dela da falha do bundle inteiro, que segue erro.
    /// Chamar com a trava.
    pub(crate) fn inspect(&self, id: &str) -> Result<Reading, Error> {
        match self.latest(id) {
            Ok(note) => return Ok(Reading::Note(note)),
            Err(Error::NotFound) => return Ok(Reading::Gone),
            Err(Error::Invalid) => return Err(Error::Invalid),
            Err(_) => (),
        }
        // Antes da leitura: uma troca no meio deixa o carimbo velho, nunca adiantado.
        let file = self.note_stamp(id);
        let read = match self.read_alone(id) {
            // O arquivo já prova o defeito, sem depender do Git.
            Err(fault) if fault.stamp.is_some() => return Ok(Reading::Unreadable(fault)),
            read => read,
        };
        // Pasta ou Git que não respondem não são defeito de uma nota.
        let _ = fs::read_dir(&self.root)?;
        let _ = git::current_revisions_snapshot(&self.root)?;
        let note = match read {
            Ok(note) => note,
            Err(fault) if fault.reason == ABSENT => return Ok(Reading::Missing),
            Err(fault) => return Ok(Reading::Unreadable(fault)),
        };
        // O arquivo vale sozinho: o que não confere é a revisão publicada no Git. Se agora ela
        // confere, a falha foi passageira.
        let published = self.published(id).ok().flatten();
        Ok(Reading::Unreadable(Fault {
            reason: MISMATCH,
            stamp: file
                .zip(published.filter(|revision| *revision != note.revision))
                .map(|(file, revision)| mismatch_stamp(&file, revision)),
        }))
    }

    /// Só o arquivo da nota, sem conferir a revisão publicada.
    fn read_alone(&self, id: &str) -> Result<Note, Fault> {
        let read = read_note_file(&self.root.join(format!("{id}.md")), id, None);
        match &read {
            Err(fault) if matches!(fault.reason, ABSENT | "not_a_file" | "io") => read,
            _ if self.note_path(id).is_err() => Err(Fault { reason: "folder", stamp: None }),
            _ => read,
        }
    }

    /// Carimbo do arquivo da nota, para saber se ele mudou desde a última leitura que falhou.
    pub(crate) fn note_stamp(&self, id: &str) -> Option<String> {
        match fs::symlink_metadata(self.root.join(format!("{id}.md"))) {
            Ok(meta) => stamp_text(&meta),
            Err(error) if error.kind() == ErrorKind::NotFound => Some(ABSENT.to_owned()),
            Err(_) => None,
        }
    }

    /// O carimbo de agora daquilo que causou `reason`: diferente do anotado, vale tentar de novo.
    pub(crate) fn fault_stamp(&self, id: &str, reason: &str) -> Option<String> {
        let file = self.note_stamp(id)?;
        if reason != MISMATCH {
            return Some(file);
        }
        let revision = self.published(id).ok().flatten()?;
        Some(mismatch_stamp(&file, revision))
    }

    /// Como [Self::latest], anotando a nota ilegível em vez de falhar. Chamar com a trava.
    pub(crate) fn latest_or_mark(&self, id: &str) -> Result<Option<Note>, Error> {
        match self.latest(id) {
            Ok(note) => Ok(Some(note)),
            Err(Error::NotFound) => Ok(None),
            Err(_) => index::with_connection(self, |db| index::read_or_mark(db, self, id)),
        }
    }

    /// O texto de um arquivo ilegível só existe nele: gravar por cima o perderia sem ninguém ver.
    pub(crate) fn refuse_unreadable(&self, id: &str) -> Result<(), Error> {
        // Markdown solto na inbox é justamente o que a ingestão leu e troca pela nota.
        if id.split_once('/').is_some_and(|(dir, _)| dir == category_dir(Kind::Inbox))
            && git::revisions(&self.root, id)?.is_empty()
        {
            return Ok(());
        }
        match self.inspect(id)? {
            Reading::Unreadable(_) => Err(Error::Unavailable),
            Reading::Note(_) | Reading::Gone | Reading::Missing => Ok(()),
        }
    }

    /// Se o problema é só desta nota; a falha do bundle inteiro segue erro.
    pub(crate) fn is_unreadable(&self, id: &str) -> Result<bool, Error> {
        let _lock = self.lock()?;
        Ok(matches!(self.inspect(id)?, Reading::Unreadable(_) | Reading::Missing))
    }

    fn fault(&self, id: &str) -> Result<Option<&'static str>, Error> {
        Ok(match self.inspect(id)? {
            Reading::Unreadable(fault) => Some(fault.reason),
            Reading::Note(_) | Reading::Gone | Reading::Missing => None,
        })
    }

    /// O que impede tirar do lugar o arquivo da nota para receber a versão de outra máquina. Chamar
    /// com a trava.
    pub(crate) fn obstacle(&self, id: &str) -> Result<Option<&'static str>, Error> {
        if self.folder_swapped(id) {
            return Ok(Some("folder"));
        }
        let reason = self.fault(id)?.filter(|reason| IMMOVABLE.contains(reason));
        // A nota que ainda não existe aqui não acusa defeito, mas o lugar dela pode não servir.
        Ok(reason.or_else(|| self.note_path(id).is_err().then_some("folder")))
    }

    /// Um atalho ou arquivo comum no lugar da subpasta da nota.
    fn folder_swapped(&self, id: &str) -> bool {
        id.split_once('/').is_some_and(|(dir, _)| {
            fs::symlink_metadata(self.root.join(dir)).is_ok_and(|meta| !meta.is_dir())
        })
    }

    /// Como [Self::note_stamp], mudando também quando a subpasta trocada volta a ser uma pasta.
    pub(crate) fn place_stamp(&self, id: &str) -> Option<String> {
        if self.folder_swapped(id) {
            return Some("folder".to_owned());
        }
        self.note_stamp(id)
    }

    /// Guarda ao lado o arquivo que a versão de outra máquina vai trocar ou apagar quando o texto dele
    /// só existe ali: ilegível, ou diferente do que está no Git. Chamar com a trava.
    pub(crate) fn set_aside(&self, id: &str) -> Result<(), Error> {
        let (kind, reason) = match self.fault(id)? {
            Some(reason) if IMMOVABLE.contains(&reason) => return Err(Error::Unavailable),
            Some(reason) => ("unreadable", reason),
            None if self.only_on_disk(id)? => ("edited", "edited"),
            None => return Ok(()),
        };
        let copy = format!("{id}.md.{kind}-{}", hangar_core::ids::random_hex(4));
        fs::rename(self.note_path(id)?, self.root.join(&copy))?;
        self.warn_aside(id, reason, &copy);
        Ok(())
    }

    /// Copia ao lado o arquivo que vai ser regravado no lugar e não está assim no Git: a regravação só
    /// leva os campos conhecidos. O nome sai do conteúdo, para a repetição não juntar cópias.
    pub(crate) fn copy_aside(&self, id: &str) -> Result<(), Error> {
        if !self.only_on_disk(id)? {
            return Ok(());
        }
        let bytes = fs::read(self.note_path(id)?)?;
        let digest = crate::fingerprint(&bytes);
        let copy = format!("{id}.md.edited-{}", &digest[..8]);
        let target = self.root.join(&copy);
        reject_symlink(&target)?;
        if !target.try_exists()? {
            atomic_write(&target, &bytes)?;
            self.warn_aside(id, "edited", &copy);
        }
        Ok(())
    }

    fn only_on_disk(&self, id: &str) -> Result<bool, Error> {
        let bytes = match fs::read(self.note_path(id)?) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let Some(revision) = git::revisions(&self.root, id)?.first().copied() else {
            return Ok(true);
        };
        // Sem conseguir comparar, uma cópia a mais não perde nada.
        Ok(git::read_blob(&self.root, id, revision).map_or(true, |text| text.as_bytes() != bytes))
    }

    /// Guarda ao lado a versão recebida cujo lugar já foi tomado. O nome se repete a cada retomada.
    pub(crate) fn keep_received(&self, note: &Note) -> Result<(), Error> {
        let path = self.note_path(&note.id)?;
        if let Some(parent) = path.parent() {
            private_directory(parent)?;
        }
        let copy = format!("{}.md.received-r{}", note.id, note.revision);
        let target = self.root.join(&copy);
        reject_symlink(&target)?;
        atomic_write(&target, okf::render_note(note)?.as_bytes())?;
        self.warn_aside(&note.id, "taken", &copy);
        Ok(())
    }

    fn warn_aside(&self, id: &str, reason: &str, copy: &str) {
        tracing::warn!(
            code = "memory_note_set_aside",
            project = self.project_id().unwrap_or_default(),
            id,
            reason,
            copy,
            "texto guardado ao lado da nota ao receber a versão de outra máquina"
        );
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
        let (incoming, named) =
            index::with_connection(self, |db| Ok((index::backlinks(db, id)?, index::named_links(db, id)?)))?;
        Ok(SearchHit::new(note, String::new(), incoming, named))
    }

    /// As notas vigentes, sem os resumos de sessão, e as ligações do lugar.
    /// Sai do índice, sem abrir os arquivos: a trava fica presa pouco tempo mesmo com milhares de notas.
    ///
    /// # Errors
    /// Falha ao abrir ou refazer o índice.
    pub fn outline(&self) -> Result<Outline, Error> {
        let _lock = self.lock()?;
        index::with_connection(self, |db| Ok(Outline { notes: index::note_heads(db)?, links: index::all_links(db)? }))
    }

    /// Lê documentos especiais OKF (`index`, `log`, ou `<categoria>/index`, com ou sem `.md`)
    /// para permitir navegação do catálogo e auditoria do log pelos agentes.
    /// Retorna `Ok(None)` quando `id` não é um documento especial.
    ///
    /// # Errors
    /// Retorna [Error::NotFound] se o arquivo especial ainda não existir, ou [Error::Unavailable]
    /// em falhas de leitura / symlink.
    pub fn read_meta_doc(&self, id: &str) -> Result<Option<Note>, Error> {
        let trimmed = id.trim();
        let clean = trimmed.strip_suffix(".md").unwrap_or(trimmed);
        let (canonical_id, title, rel_path) = if clean == "index" {
            ("index".to_owned(), "Índice do projeto".to_owned(), PathBuf::from("index.md"))
        } else if clean == "log" {
            ("log".to_owned(), "Log de alterações".to_owned(), PathBuf::from("log.md"))
        } else if let Some(cat) = clean.strip_suffix("/index")
            && !cat.is_empty()
            && !cat.contains('/')
            && valid_id(cat)
        {
            (
                format!("{cat}/index"),
                format!("Índice — {cat}"),
                PathBuf::from(cat).join("index.md"),
            )
        } else {
            return Ok(None);
        };
        let _lock = self.lock()?;
        if let Some(parent) = rel_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            reject_symlink(&self.root.join(parent))?;
        }
        let path = self.root.join(&rel_path);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => return Err(Error::NotFound),
            Err(err) => return Err(err.into()),
        };
        if meta.is_symlink() || !meta.is_file() {
            return Err(Error::Unavailable);
        }
        const MAX_META_DOC_BYTES: u64 = 256 * 1024;
        if meta.len() > MAX_META_DOC_BYTES {
            return Err(Error::Invalid);
        }
        // Editado fora do Store, o catálogo pode trazer credencial, como uma nota comum.
        let body = scrub(&fs::read_to_string(&path)?).into_owned();
        let updated_at = meta
            .modified()
            .ok()
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(Utc::now);
        Ok(Some(Note {
            id: canonical_id,
            revision: 0,
            title,
            body,
            kind: Kind::Note,
            evidence: None,
            pinned: false,
            validity: Validity::Current,
            updated_at,
            links: Vec::new(),
            backlinks: Vec::new(),
            reviewed_versions: Vec::new(),
        }))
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
        let indexes = self.build_indexes(None, Some(id))?;
        git::commit_delete(&self.root, id, expected_revision, &indexes)
    }

    /// [Self::mark_deleted] de várias de uma vez. Chamar com a trava.
    pub(crate) fn mark_deleted_batch(&self, items: &[(String, u64)], catalog: &mut Option<Catalog>) -> Result<(), Error> {
        if items.is_empty() {
            return Ok(());
        }
        private_directory(&self.root)?;
        let ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();
        for id in &ids {
            let _ = self.note_path(id)?;
        }
        index::invalidate_batch(self, &ids)?;
        let catalog = self.loaded(catalog)?;
        for id in &ids {
            catalog.remove(id);
        }
        git::commit_delete_batch(&self.root, items, &catalog.render())
    }

    /// Exclui o ID de uma nota que nunca entrou aqui, sem tocar no que ocupa o lugar dela. Sem isso, uma
    /// nota criada depois com o mesmo ID ficaria só nesta máquina. Chamar com a trava.
    pub(crate) fn mark_absent_deleted(&self, id: &str) -> Result<(), Error> {
        private_directory(&self.root)?;
        git::commit_absent_delete(&self.root, id)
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

    /// As notas da abertura da sessão: as fixadas e as mais novas, sem os relatórios do Sonho.
    ///
    /// # Errors
    /// Retorna os mesmos erros de [Self::search].
    pub fn newest(&self, limit: usize) -> Result<Vec<Note>, Error> {
        let _lock = self.lock()?;
        let ids = index::with_connection(self, |db| index::newest(db, limit))?;
        Ok(ids.iter().filter_map(|id| self.latest(id).ok()).collect())
    }

    /// Inclui o trecho relevante, a origem e os tipos dos vínculos nas duas direções.
    ///
    /// # Errors
    /// Retorna os mesmos erros de [Self::search].
    pub fn search_hits(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, Error> {
        Ok(self.search_local(query, limit)?.hits)
    }

    /// Em quantas notas cada palavra do texto aparece, para escolher as mais raras.
    ///
    /// # Errors
    /// Retorna [Error::Unavailable] se não conseguir ler o índice.
    pub fn word_counts(&self, text: &str) -> Result<Vec<(String, usize)>, Error> {
        let _lock = self.lock()?;
        index::with_connection(self, |db| index::word_counts(db, text))
    }

    /// Busca local com pontuação (IDF, título, BM25, proximidade) e indicação de confiança
    /// para decidir se uma consulta precisa escalar para busca vetorial externa.
    ///
    /// # Errors
    /// Retorna os mesmos erros de [Self::search].
    pub fn search_local(&self, query: &str, limit: usize) -> Result<LocalSearch, Error> {
        self.search_local_bounded(query, limit, limit)
    }

    /// Variante usada pela cascata: lê do disco apenas `limit` notas quando o resultado local já
    /// tem alta confiança, evitando parsear `escalate_limit` arquivos sem necessidade.
    ///
    /// # Errors
    /// Retorna os mesmos erros de [Self::search].
    pub fn search_local_bounded(
        &self,
        query: &str,
        limit: usize,
        escalate_limit: usize,
    ) -> Result<LocalSearch, Error> {
        if query.len() > 1024 || query.contains('\0') {
            return Err(Error::Invalid);
        }
        self.find(
            query.trim(),
            limit.min(100),
            escalate_limit.max(limit).min(100),
        )
    }

    /// Uma página das notas vigentes para a página do dono, filtrada por tipo e ordenada.
    ///
    /// # Errors
    /// Retorna os erros de [Self::current_notes] e os de `reads`.
    pub fn list(
        &self,
        kind: Option<Kind>,
        order: Order,
        offset: usize,
        limit: usize,
        reads: impl FnOnce(&[String]) -> Result<BTreeMap<String, u64>, Error>,
    ) -> Result<Page, Error> {
        let hits = self.find("", i64::MAX as usize, i64::MAX as usize)?.hits;
        page(hits, kind, order, offset, limit, reads)
    }

    /// As notas vigentes de um projeto, sem o teto da busca interativa. A ilegível fica de fora e
    /// aparece em [Self::unreadable_notes].
    ///
    /// # Errors
    /// Retorna [Error::Unavailable] se a leitura ou a reconstrução do índice falhar.
    pub fn current_notes(&self) -> Result<Vec<Note>, Error> {
        Ok(self
            .find("", i64::MAX as usize, i64::MAX as usize)?
            .hits
            .into_iter()
            .map(|hit| hit.note)
            .collect())
    }

    /// [Self::current_notes] ou erro se alguma ficou de fora: uma cópia incompleta passaria por
    /// inteira. A nota sem arquivo sai com a versão publicada no Git.
    ///
    /// # Errors
    /// [Error::Unreadable] com a primeira nota que não pôde ser lida; demais erros de
    /// [Self::current_notes].
    pub fn complete_notes(&self) -> Result<Vec<Note>, Error> {
        self.completed(self.current_notes()?)
    }

    /// Junta a `notes` as vigentes publicadas que faltam nela: a que ficou sem arquivo e a consertada
    /// depois da leitura, que já não consta como ilegível.
    fn completed(&self, mut notes: Vec<Note>) -> Result<Vec<Note>, Error> {
        let _lock = self.lock()?;
        if let Some(note) = self.unreadable_locked()?.into_iter().next() {
            return Err(Error::Unreadable(note.id));
        }
        let known: BTreeSet<String> = notes.iter().map(|note| note.id.clone()).collect();
        for (id, revision) in git::current_revisions_snapshot(&self.root)? {
            if known.contains(&id) {
                continue;
            }
            let read = match self.note_stamp(&id).as_deref() {
                Some(ABSENT) => read_committed_revision(self, &id, revision),
                Some(_) => self
                    .note_path(&id)
                    .and_then(|path| read_working_file(&path, &id, Some(revision))),
                None => Err(Error::Unavailable),
            };
            let Ok(note) = read else {
                return Err(Error::Unreadable(id));
            };
            if note.validity == Validity::Current {
                notes.push(note);
            }
        }
        Ok(notes)
    }

    fn find(
        &self,
        query: &str,
        limit: usize,
        escalate_limit: usize,
    ) -> Result<LocalSearch, Error> {
        let _lock = self.lock()?;
        index::with_connection(self, |db| {
            let outcome = index::search(db, query, escalate_limit)?;
            let take = if outcome.confident {
                limit
            } else {
                escalate_limit
            };
            let snapshot = git::current_revisions_snapshot(&self.root)?;
            let mut hits = Vec::new();
            let mut top_delivered = false;
            for (rank, (id, snippet)) in outcome.rows.into_iter().take(take).enumerate() {
                // Fora do snapshot fica a nota sem histórico Git, que `get` lê; excluída ou desfeita sai.
                let read = match snapshot.get(&id) {
                    Some(&revision) => self
                        .note_path(&id)
                        .and_then(|path| read_working_file(&path, &id, Some(revision))),
                    None => self.latest(&id),
                };
                let note = match read {
                    Ok(note) => Some(note),
                    Err(Error::NotFound) => None,
                    Err(_) => index::read_or_mark(db, self, &id)?,
                };
                let Some(note) = note.filter(|note| note.validity == Validity::Current) else {
                    continue;
                };
                top_delivered |= rank == 0;
                hits.push(SearchHit::new(note, snippet, index::backlinks(db, &id)?, index::named_links(db, &id)?));
            }
            Ok(LocalSearch {
                // A confiança é do primeiro candidato: descartado, a cascata precisa escalar.
                confident: outcome.confident && (query.is_empty() || top_delivered),
                identifier: outcome.identifier && !hits.is_empty(),
                hits,
            })
        })
    }

    /// Substitui só o SQLite a partir dos arquivos OKF de cada nota, sem as ilegíveis.
    ///
    /// # Errors
    /// Retorna [Error::Unavailable] para falhas de acesso ao bundle.
    pub fn rebuild(&self) -> Result<(), Error> {
        let _lock = self.lock()?;
        index::rebuild(self)?;
        Ok(())
    }

    /// A criação exige revisão zero. Uma revisão obsoleta retorna [Error::Conflict].
    pub fn save(&self, draft: Draft) -> Result<Note, Error> {
        self.write(draft, Vec::new())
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
        self.write(draft, versions)
    }

    pub(crate) fn import_batch(&self, batch: &str, drafts: Vec<Draft>) -> Result<Vec<Note>, Error> {
        if drafts.is_empty() {
            return Ok(Vec::new());
        }
        let _lock = self.lock()?;
        let mut seen = std::collections::HashSet::new();
        let mut notes = Vec::with_capacity(drafts.len());
        let now = Utc::now();
        for draft in drafts {
            let id = draft
                .id
                .unwrap_or_else(|| hangar_core::ids::random_hex(16));
            if !seen.insert(id.clone()) {
                return Err(Error::Invalid);
            }
            let _ = self.note_path(&id)?;
            if git::deleted(&self.root, &id)? {
                return Err(Error::Conflict);
            }
            let current = git::revisions(&self.root, &id)?
                .first()
                .copied()
                .unwrap_or_default();
            let undone = current > 0 && git::import_undone(&self.root, &id, current)?;
            if !(current == 0 || undone) || (current > 0 && crate::replica::has_conflict(self, &id)?)
            {
                return Err(Error::Conflict);
            }
            self.refuse_unreadable(&id)?;
            let mut note = Note {
                id,
                revision: current.checked_add(1).ok_or(Error::Unavailable)?,
                title: draft.title,
                body: draft.body,
                kind: draft.kind,
                evidence: draft.evidence,
                reviewed_versions: Vec::new(),
                pinned: draft.pinned,
                validity: draft.validity,
                updated_at: now,
                links: Vec::new(),
                backlinks: Vec::new(),
            };
            sanitize(&mut note)?;
            notes.push(note);
        }
        private_directory(&self.root)?;
        crate::replica::dirty(self)?;
        let ids: Vec<String> = notes.iter().map(|n| n.id.clone()).collect();
        index::invalidate_batch(self, &ids)?;
        let indexes = self.build_indexes_batch(&notes, &[])?;
        git::commit_batch(&self.root, batch, &notes, &indexes)?;
        // O lote já está publicado e o recibo depende deste retorno; os IDs seguem em `pending`
        // e a próxima consulta reindexa se o FTS falhar aqui.
        let _ = index::index_batch(self, &notes);
        Ok(notes)
    }

    /// Absorve arquivos `.md` soltos em `inbox/` (colocados manualmente pelo usuário)
    /// para o formato OKF versionado no Git local, passando por `scrub`.
    ///
    /// # Errors
    /// Retorna [Error::Unavailable] em falhas de leitura/escrita ou symlinks inválidos.
    pub fn ingest_inbox(&self) -> Result<Vec<Note>, Error> {
        let inbox_dir = self.root.join("inbox");
        reject_symlink(&inbox_dir)?;
        let entries = match fs::read_dir(&inbox_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err.into()),
        };
        let mut raw_files = Vec::new();
        for entry in entries {
            let entry = entry?;
            let ft = entry.file_type()?;
            if ft.is_symlink() || !ft.is_file() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with('.')
                || !name.ends_with(".md")
                || name.eq_ignore_ascii_case("index.md")
                || name.eq_ignore_ascii_case("log.md")
            {
                continue;
            }
            raw_files.push((name, entry.path()));
        }
        if raw_files.is_empty() {
            return Ok(Vec::new());
        }
        raw_files.sort_by(|a, b| a.0.cmp(&b.0));

        let mut ingested = Vec::new();
        for (file_name, path) in raw_files {
            let stem = file_name.strip_suffix(".md").unwrap_or(&file_name);
            let candidate_id = format!("inbox/{stem}");
            // O arquivo com o nome de uma nota já apagada é outro: ele entra com ID novo.
            let (gone, tracked) = {
                let _lock = self.lock()?;
                let valid = valid_id(&candidate_id);
                let gone = valid && git::deleted(&self.root, &candidate_id)?;
                (gone, valid && !gone && !git::revisions(&self.root, &candidate_id)?.is_empty())
            };
            if tracked {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_symlink()
                || !meta.is_file()
                || meta.len() == 0
                || meta.len() > MAX_NOTE_BYTES
            {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            if raw.contains('\0') {
                continue;
            }
            let clean = raw.replace("\r\n", "\n");
            let trimmed = clean.trim_start_matches('\u{feff}').trim();
            if trimmed.is_empty() {
                continue;
            }
            let (title, body) = if let Ok(concept) = okf::parse_concept(trimmed, Some(&file_name)) {
                (concept.title, concept.body)
            } else {
                let (first, rest) = trimmed.split_once('\n').unwrap_or((trimmed, ""));
                if let Some(h1) = first.strip_prefix("# ").map(str::trim).filter(|s| !s.is_empty())
                {
                    let body = if rest.trim().is_empty() {
                        trimmed.to_owned()
                    } else {
                        rest.trim().to_owned()
                    };
                    (h1.to_owned(), body)
                } else {
                    (stem.replace(['_', '-'], " "), trimmed.to_owned())
                }
            };
            let title = scrub(&title).into_owned();
            let body = scrub(&body).into_owned();
            let desired_id = if !gone && valid_id(&candidate_id) {
                Some(candidate_id)
            } else {
                None
            };
            // A gravação também limpa a evidência; a cópia já salva só é achada na mesma forma.
            let evidence = scrub(&format!("Inbox: {file_name}")).into_owned();
            if desired_id.is_none() {
                match self.ingested_copy(&title, &body, &evidence) {
                    Ok(false) => (),
                    Ok(true) => {
                        // Rodada anterior salvou a nota e não conseguiu apagar a origem: só falta a limpeza.
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    // Sem saber se já entrou, o arquivo espera a próxima rodada; os outros seguem.
                    Err(error) => {
                        tracing::warn!(code = "memory_inbox_skipped", file = %scrub(&file_name), %error,
                            "arquivo da inbox ficou para a próxima rodada");
                        continue;
                    }
                }
            }
            let saved = match self.save(Draft {
                id: desired_id,
                title,
                body,
                kind: Kind::Inbox,
                evidence: Some(evidence),
                ..Draft::default()
            }) {
                Ok(note) => note,
                Err(Error::Invalid | Error::Conflict) => continue,
                Err(err) => return Err(err),
            };
            let target_path = self.root.join(format!("{}.md", saved.id));
            if target_path != path {
                let _ = fs::remove_file(&path);
            }
            ingested.push(saved);
        }
        Ok(ingested)
    }

    /// Procura, nos IDs que [Self::allocate_slug_id] tentaria, a nota já salva deste arquivo da inbox.
    fn ingested_copy(&self, title: &str, body: &str, evidence: &str) -> Result<bool, Error> {
        let _lock = self.lock()?;
        for n in 1..=99u32 {
            let suffix = (n > 1).then(|| n.to_string());
            let id = slug_id(Kind::Inbox, title, suffix.as_deref());
            if !valid_id(&id) || self.id_is_free(&id)? {
                return Ok(false);
            }
            match self.latest(&id) {
                Ok(note)
                    if note.title == title
                        && note.evidence.as_deref() == Some(evidence)
                        && note.body == body =>
                {
                    return Ok(true);
                }
                Ok(_) | Err(Error::NotFound) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(false)
    }

    fn allocate_slug_id(&self, kind: Kind, title: &str) -> Result<String, Error> {
        self.allocate_id_in(category_dir(kind), title)
    }

    /// ID livre `<pasta>/<slug do título>`, como o tema de uma nota do Conhecimento.
    ///
    /// # Errors
    /// [Error::Invalid] para pasta inválida; falhas de leitura do bundle.
    pub fn allocate_id_in(&self, dir: &str, title: &str) -> Result<String, Error> {
        if !valid_segment(dir) {
            return Err(Error::Invalid);
        }
        let title = scrub(title);
        let base = slug_id_in(dir, &title, None);
        if self.id_is_free(&base)? {
            return Ok(base);
        }
        for n in 2..=99 {
            let candidate = slug_id_in(dir, &title, Some(&n.to_string()));
            if self.id_is_free(&candidate)? {
                return Ok(candidate);
            }
        }
        Ok(slug_id_in(dir, &title, Some(&hangar_core::ids::random_hex(4))))
    }

    fn id_is_free(&self, id: &str) -> Result<bool, Error> {
        if !valid_id(id) {
            return Ok(false);
        }
        // Atalho ou pasta no lugar do arquivo ocupa só este ID; o próximo candidato serve.
        let Ok(path) = self.note_path(id) else {
            return Ok(false);
        };
        Ok(!path.try_exists()?
            && !git::deleted(&self.root, id)?
            && git::revisions(&self.root, id)?.is_empty())
    }

    fn write(&self, draft: Draft, reviewed_versions: Vec<String>) -> Result<Note, Error> {
        let _lock = self.lock()?;
        let id = match draft.id {
            Some(id) => id,
            // O slug vira nome de arquivo e ref Git: segredo no título não pode chegar lá.
            None => self.allocate_slug_id(draft.kind, &scrub(&draft.title))?,
        };
        let _ = self.note_path(&id)?;
        if git::deleted(&self.root, &id)? {
            return Err(Error::Conflict);
        }
        let current = git::revisions(&self.root, &id)?
            .first()
            .copied()
            .unwrap_or_default();
        let undone = current > 0 && git::import_undone(&self.root, &id, current)?;
        let allowed = !undone && draft.expected_revision == current;
        if !allowed || (current > 0 && crate::replica::has_conflict(self, &id)?) {
            return Err(Error::Conflict);
        }
        self.refuse_unreadable(&id)?;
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
        if current > 0 && note.kind == Kind::Summary && is_dream_note_id(&note.id) {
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
        note.backlinks = index::invalidate(self, &note.id)?;
        let indexes = self.build_indexes(Some(&note), None)?;
        git::commit_write(&self.root, &note, current == 0, &indexes)?;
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

    /// O histórico tolerante: a versão que não pode ser lida sai marcada em vez de esconder as outras.
    /// Serve a quem mostra ou depende de uma revisão só e recusa quando é ela que falta; quem precisa
    /// de todas, como conferir se a gravação valeu, usa [Self::history].
    ///
    /// # Errors
    /// Os de [Self::history]; [Error::Unreadable] quando nenhuma versão pôde ser lida.
    pub fn history_view(&self, id: &str) -> Result<HistoryView, Error> {
        if !valid_id(id) {
            return Err(Error::Invalid);
        }
        let _lock = self.lock_for(Some(id))?;
        if git::deleted(&self.root, id)? {
            return Err(Error::NotFound);
        }
        let versions = git::revisions(&self.root, id)?;
        if versions.is_empty() || git::import_undone(&self.root, id, versions[0])? {
            return Err(Error::NotFound);
        }
        let mut view = HistoryView { notes: Vec::new(), unreadable: Vec::new() };
        for revision in versions {
            // Arquivo de trabalho estragado ainda tem a mesma revisão publicada no Git.
            match read_revision(self, id, revision).or_else(|_| read_committed_revision(self, id, revision)) {
                Ok(note) => view.notes.push(note),
                Err(_) => view.unreadable.push(revision),
            }
        }
        let project = self.project_id().unwrap_or_default();
        if !view.unreadable.is_empty() && hangar_core::warn_limit::allow(Some(project), "memory_history_unreadable") {
            tracing::warn!(
                code = "memory_history_unreadable",
                project,
                versions = view.unreadable.len(),
                "versões da nota que não puderam ser lidas ficaram fora do histórico"
            );
        }
        if view.notes.is_empty() {
            return Err(Error::Unreadable(id.to_owned()));
        }
        Ok(view)
    }

    /// Arquiva notas num commit só: saem da busca, da abertura e das ligações, com o mesmo ID e o mesmo texto.
    ///
    /// # Errors
    /// [Error::Conflict] se alguma mudou depois da revisão dada; falha de leitura ou escrita.
    pub fn archive_batch(&self, versions: &[(String, u64)]) -> Result<(), Error> {
        if versions.is_empty() {
            return Ok(());
        }
        let _lock = self.lock()?;
        let now = Utc::now();
        let conflicts = crate::replica::conflicts(self)?;
        let mut notes = Vec::with_capacity(versions.len());
        for (id, revision) in versions {
            let mut note = self.latest(id)?;
            if note.revision != *revision || conflicts.contains(id) {
                return Err(Error::Conflict);
            }
            note.revision += 1;
            note.validity = Validity::Superseded;
            note.updated_at = now;
            notes.push(note);
        }
        crate::replica::dirty(self)?;
        let ids: Vec<String> = notes.iter().map(|note| note.id.clone()).collect();
        index::invalidate_batch(self, &ids)?;
        let indexes = self.build_indexes_batch(&notes, &[])?;
        git::commit_batch(&self.root, git::ARCHIVE_BATCH, &notes, &indexes)
    }

    /// As notas que [Self::archive_batch] arquivou nesta máquina antes de `limit`, com a revisão de cada uma. A arquivada
    /// à mão ou por uma importação tem o próprio desfazer e fica, como a fixada e a que espera o dono resolver um conflito.
    ///
    /// # Errors
    /// Falha ao abrir o índice ou listar o acervo.
    pub fn archived_before(&self, limit: DateTime<Utc>) -> Result<Vec<(String, u64)>, Error> {
        let _lock = self.lock()?;
        let current = index::with_connection(self, |db| index::ids(db))?;
        let mut old = Vec::new();
        for id in self.active_ids()?.into_iter().filter(|id| !current.contains(id)) {
            // A ilegível não diz se está arquivada.
            let Ok(note) = self.latest(&id) else { continue };
            if note.validity == Validity::Superseded && !note.pinned && note.updated_at < limit {
                old.push((id, note.revision));
            }
        }
        if !old.is_empty() {
            let (archived, conflicts) = (git::archived(&self.root)?, crate::replica::conflicts(self)?);
            old.retain(|note| archived.contains(note) && !conflicts.contains(&note.0));
        }
        Ok(old)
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
        if let Some(batch) = batch {
            if !pending.is_empty() {
                private_directory(&self.root)?;
                let items: Vec<(String, u64)> = pending
                    .into_iter()
                    .map(|(id, rev)| (id.to_owned(), rev))
                    .collect();
                let ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();
                index::invalidate_batch(self, &ids)?;
                let indexes = self.build_indexes_batch(&[], &ids)?;
                git::commit_undo_batch(&self.root, batch, &items, &indexes)?;
            }
        } else {
            let items: Vec<(String, u64)> = pending.into_iter().map(|(id, rev)| (id.to_owned(), rev)).collect();
            self.mark_deleted_batch(&items, &mut None)?;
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

    /// Versões de uma nota excluída, da mais recente para a mais antiga; vazio se ela não foi excluída.
    pub(crate) fn deleted_history(&self, id: &str) -> Result<HistoryView, Error> {
        let _lock = self.lock_for(Some(id))?;
        let _ = self.note_path(id)?;
        let mut view = HistoryView { notes: Vec::new(), unreadable: Vec::new() };
        if !git::deleted(&self.root, id)? {
            return Ok(view);
        }
        for revision in git::revisions(&self.root, id)? {
            match read_committed_revision(self, id, revision) {
                Ok(note) => view.notes.push(note),
                Err(_) => view.unreadable.push(revision),
            }
        }
        Ok(view)
    }

    /// Se a exclusão foi pedida nesta máquina para esta nota só. As do Sonho e as que chegam de outra máquina saem
    /// em lote: nelas não dá para saber de quem partiu.
    pub(crate) fn deleted_by_person(&self, id: &str) -> Result<bool, Error> {
        let _lock = self.lock_for(Some(id))?;
        let _ = self.note_path(id)?;
        git::deleted_alone(&self.root, id)
    }

    pub(crate) fn deleted_revision(&self, id: &str) -> Result<Option<u64>, Error> {
        let _lock = self.lock_for(Some(id))?;
        let _ = self.note_path(id)?;
        git::deleted_revision(&self.root, id)
    }

    /// Uma versão da nota que o Sonho apagou.
    ///
    /// # Errors
    /// [Error::NotFound] se ela não foi excluída ou se foi a pessoa que a esqueceu; versão ausente ou falha de leitura do Git.
    pub fn dropped_version(&self, id: &str, revision: u64) -> Result<Note, Error> {
        let _lock = self.lock_for(Some(id))?;
        let _ = self.note_path(id)?;
        if !git::deleted(&self.root, id)? || git::deleted_alone(&self.root, id)? {
            return Err(Error::NotFound);
        }
        read_committed_revision(self, id, revision)
    }

    pub(crate) fn deleted_at(&self, id: &str) -> Result<Option<DateTime<Utc>>, Error> {
        let _lock = self.lock_for(Some(id))?;
        let _ = self.note_path(id)?;
        git::deleted_at(&self.root, id)
    }

    pub(crate) fn latest(&self, id: &str) -> Result<Note, Error> {
        let path = self.note_path(id)?;
        let revision = self.published(id)?;
        if revision.is_none() && !path.try_exists()? {
            return Err(Error::NotFound);
        }
        read_working_file(&path, id, revision)
    }

    /// A revisão vigente no Git; `None` na nota sem histórico. Excluída ou desfeita é
    /// [Error::NotFound].
    fn published(&self, id: &str) -> Result<Option<u64>, Error> {
        if git::deleted(&self.root, id)? {
            return Err(Error::NotFound);
        }
        let revision = git::revisions(&self.root, id)?.first().copied();
        if let Some(revision) = revision
            && git::import_undone(&self.root, id, revision)?
        {
            return Err(Error::NotFound);
        }
        Ok(revision)
    }

    pub(crate) fn lock(&self) -> Result<fs::File, Error> {
        self.lock_for(None)
    }

    fn lock_for(&self, history: Option<&str>) -> Result<fs::File, Error> {
        let path = self.runtime_path("store.lock")?;
        let lock = lock_file(&path)?;
        self.migrate_legacy_runtime_files()?;
        git::recover(self)?;
        crate::replica::recover(self, history)?;
        Ok(lock)
    }

    /// Move arquivos internos antigos da raiz do projeto para `.hangar/`.
    fn migrate_legacy_runtime_files(&self) -> Result<(), Error> {
        fn plain_file(path: &Path) -> bool {
            fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !m.is_symlink())
        }
        let runtime = self.runtime_dir();
        for removable in [
            "store.lock",
            "index.sqlite3",
            "index.sqlite3-journal",
            "index.sqlite3-wal",
            "index.sqlite3-shm",
        ] {
            let old = self.root.join(removable);
            if fs::symlink_metadata(&old).is_ok_and(|m| m.is_file() && !m.is_symlink()) {
                let _ = fs::remove_file(old);
            }
        }
        for movable in [
            "vectors.sqlite3",
            "vectors.sqlite3-journal",
            "vectors.sqlite3-wal",
            "vectors.sqlite3-shm",
        ] {
            let old = self.root.join(movable);
            let dst = runtime.join(movable);
            if plain_file(&old) {
                if !dst.exists() {
                    let _ = fs::rename(&old, &dst);
                } else {
                    let _ = fs::remove_file(&old);
                }
            }
        }
        // Sem estes arquivos a recuperação seguiria sem a operação pendente. Com o destino ocupado,
        // a origem não é apagada: um diário pendente passa numa trava seguinte, depois que a
        // recuperação limpar o destino.
        for state in ["replica.json", "replica.pending", "replica.dirty", "git.pending"] {
            let old = self.root.join(state);
            let dst = runtime.join(state);
            if plain_file(&old) && !dst.try_exists()? {
                fs::rename(&old, &dst)?;
            }
        }
        // Recibos `import-<lote>.json` da versão anterior: sem eles o Undo do lote falha.
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(file) = name.to_str() else {
                continue;
            };
            let receipt = file
                .strip_prefix("import-")
                .and_then(|rest| rest.strip_suffix(".json"))
                .is_some_and(|batch| {
                    batch.len() == 32 && batch.bytes().all(|b| b.is_ascii_hexdigit())
                });
            let old = entry.path();
            let dst = runtime.join(file);
            if receipt && plain_file(&old) && !dst.try_exists()? {
                let _ = fs::rename(&old, &dst);
            }
        }
        Ok(())
    }

    // A réplica já conferiu a causalidade e mantém a trava até confirmar o cursor.
    /// `catalog`: o de um lote inteiro, lido na primeira publicação dele.
    pub(crate) fn publish_replica(&self, note: &Note, catalog: &mut Option<Catalog>) -> Result<(), Error> {
        let _ = self.note_path(&note.id)?;
        private_directory(&self.root)?;
        if git::deleted(&self.root, &note.id)? {
            return Err(Error::Conflict);
        }
        index::invalidate(self, &note.id)?;
        let is_create = git::revisions(&self.root, &note.id)?.is_empty();
        let catalog = self.loaded(catalog)?;
        catalog.put(note);
        git::commit_write(&self.root, note, is_create, &catalog.render())
    }

    pub(crate) fn undo_revision(&self, id: &str, revision: u64, catalog: &mut Option<Catalog>) -> Result<(), Error> {
        let _ = self.note_path(id)?;
        private_directory(&self.root)?;
        index::invalidate(self, id)?;
        let catalog = self.loaded(catalog)?;
        catalog.remove(id);
        git::commit_undo(&self.root, id, revision, &catalog.render())
    }

    fn loaded<'a>(&self, catalog: &'a mut Option<Catalog>) -> io::Result<&'a mut Catalog> {
        if catalog.is_none() {
            *catalog = Some(self.catalog(&Default::default())?);
        }
        Ok(catalog.as_mut().expect("catálogo recém-lido"))
    }

    /// Caminho do `.md` de uma nota (que pode ainda não existir), recusando atalho e ID inválido.
    ///
    /// # Errors
    /// [Error::Invalid] para ID inválido; [Error::Unavailable] para atalho ou pasta trocada.
    pub fn note_path(&self, id: &str) -> Result<PathBuf, Error> {
        if !valid_id(id) {
            return Err(Error::Invalid);
        }
        if let Some((dir, _)) = id.split_once('/') {
            let parent = self.root.join(dir);
            match fs::symlink_metadata(&parent) {
                Ok(meta) if meta.is_symlink() || !meta.is_dir() => return Err(Error::Unavailable),
                Ok(_) => (),
                Err(error) if error.kind() == ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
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

    /// Lista os IDs presentes como arquivos `.md` de conceito no working tree do bundle
    /// (na raiz e em subpastas OKF de 1 nível, como `decisions/`, `solutions/`, `notes/`, `sessions/`, `inbox/`).
    /// Link simbólico ou pasta com nome de nota também entra: quem lê diz que ela não serve.
    pub(crate) fn active_ids(&self) -> io::Result<Vec<String>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(file) = name.to_str() else {
                continue;
            };
            if file.starts_with('.') || matches!(file, "index.md" | "log.md") {
                continue;
            }
            let file_type = entry.file_type()?;
            if let Some(id) = file.strip_suffix(".md") {
                if !valid_id(id) {
                    continue;
                }
                ids.push(id.to_owned());
            } else if file_type.is_dir() && !file_type.is_symlink() && valid_segment(file) {
                for child in fs::read_dir(entry.path())? {
                    let child = child?;
                    let child_name = child.file_name();
                    let Some(child_file) = child_name.to_str() else {
                        continue;
                    };
                    if child_file.starts_with('.') || matches!(child_file, "index.md" | "log.md") {
                        continue;
                    }
                    let Some(stem) = child_file.strip_suffix(".md") else {
                        continue;
                    };
                    let id = format!("{file}/{stem}");
                    if !valid_id(&id) {
                        continue;
                    }
                    // Markdown solto na inbox só é nota depois da ingestão; antes não é OKF,
                    // mesmo que nem seja arquivo.
                    if file == category_dir(Kind::Inbox)
                        && git::revisions(&self.root, &id)?.is_empty()
                    {
                        continue;
                    }
                    ids.push(id);
                }
            }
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

    pub(crate) fn build_indexes(
        &self,
        override_note: Option<&Note>,
        exclude_id: Option<&str>,
    ) -> io::Result<okf::RenderedIndexes> {
        let upsert = override_note.map(|n| vec![n.clone()]).unwrap_or_default();
        let remove = exclude_id.map(|id| vec![id.to_owned()]).unwrap_or_default();
        self.build_indexes_batch(&upsert, &remove)
    }

    pub(crate) fn build_indexes_batch(
        &self,
        upsert: &[Note],
        remove: &[String],
    ) -> io::Result<okf::RenderedIndexes> {
        let skip: std::collections::HashSet<&str> = remove
            .iter()
            .map(String::as_str)
            .chain(upsert.iter().map(|n| n.id.as_str()))
            .collect();
        let mut catalog = self.catalog(&skip)?;
        for note in upsert {
            catalog.put(note);
        }
        Ok(catalog.render())
    }

    /// As notas vigentes do arquivo de cada uma, menos as de `skip`. Lê o acervo inteiro.
    fn catalog(&self, skip: &std::collections::HashSet<&str>) -> io::Result<Catalog> {
        let mut catalog = Catalog::default();
        let snapshot = git::current_revisions_snapshot(&self.root)?;
        for id in self.active_ids()? {
            if skip.contains(id.as_str()) {
                continue;
            }
            let read = match snapshot.get(&id) {
                Some(&revision) => {
                    let Ok(path) = self.note_path(&id) else {
                        continue;
                    };
                    read_working_file(&path, &id, Some(revision))
                }
                None => self.latest(&id),
            };
            if let Ok(note) = read
                && note.validity == Validity::Current
            {
                catalog.0.insert(id, note);
            }
        }
        Ok(catalog)
    }
}

/// O que entra nos `index.md`. Vale enquanto a trava do projeto não for solta.
#[derive(Default)]
pub(crate) struct Catalog(std::collections::BTreeMap<String, Note>);

impl Catalog {
    fn put(&mut self, note: &Note) {
        if note.validity == Validity::Current {
            self.0.insert(note.id.clone(), note.clone());
        } else {
            self.0.remove(&note.id);
        }
    }

    fn remove(&mut self, id: &str) {
        self.0.remove(id);
    }

    fn render(&self) -> okf::RenderedIndexes {
        okf::render_indexes(&self.0.values().collect::<Vec<_>>())
    }
}

pub(crate) fn deleted(store: &Store, id: &str) -> Result<bool, Error> {
    git::deleted(&store.root, id)
}

pub(crate) fn import_undone(store: &Store, id: &str, revision: u64) -> Result<bool, Error> {
    git::import_undone(&store.root, id, revision)
}

pub(crate) fn current_revisions_snapshot(
    store: &Store,
) -> Result<std::collections::BTreeMap<String, u64>, Error> {
    Ok(git::current_revisions_snapshot(&store.root)?)
}

pub(crate) fn revisions(store: &Store, id: &str) -> Result<Vec<u64>, Error> {
    Ok(git::revisions(&store.root, id)?)
}

pub(crate) fn private_directory(path: &Path) -> io::Result<()> {
    reject_symlink(path)?;
    let mut options = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        options.mode(0o700);
    }
    options.recursive(true).create(path)
}

fn read_project_meta(root: &Path) -> (Option<String>, Option<String>) {
    #[derive(Deserialize)]
    struct ProjectMeta {
        id: String,
        #[serde(default)]
        label: Option<String>,
    }
    let path = root.join(RUNTIME_DIR).join("project.json");
    if reject_symlink(&path).is_err() {
        return (None, None);
    }
    let Ok(bytes) = fs::read(path) else {
        return (None, None);
    };
    let Ok(meta) = serde_json::from_slice::<ProjectMeta>(&bytes) else {
        return (None, None);
    };
    if meta.id.is_empty() {
        (None, None)
    } else {
        (Some(meta.id), meta.label.filter(|s| !s.is_empty()))
    }
}

fn stamp_of(meta: &fs::Metadata) -> Option<(u64, u128)> {
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some((meta.len(), modified))
}

fn path_stamp(path: &Path) -> Option<(u64, u128)> {
    stamp_of(&fs::symlink_metadata(path).ok()?)
}

fn stamp_text(meta: &fs::Metadata) -> Option<String> {
    stamp_of(meta).map(|(len, modified)| format!("{len}-{modified}"))
}

fn mismatch_stamp(file: &str, revision: u64) -> String {
    format!("{file}@{revision}")
}

fn is_dream_note_id(id: &str) -> bool {
    id.starts_with("dream-") || id.starts_with("sessions/dream-")
}

pub(crate) fn open_database(path: &Path, create: bool) -> Result<Connection, Error> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    flags.set(OpenFlags::SQLITE_OPEN_CREATE, create);
    // No Unix, NOFOLLOW recusa atalho em qualquer pasta do caminho. As de cima podem ser um (/var no macOS);
    // o arquivo e as duas pastas da memória que o guardam seguem sem resolver, para a recusa valer neles.
    #[cfg(unix)]
    let path = &{
        let above = path.ancestors().nth(3).ok_or(Error::Invalid)?;
        let own = path.strip_prefix(above).map_err(|_| Error::Invalid)?;
        above.canonicalize()?.join(own)
    };
    Ok(Connection::open_with_flags(path, flags)?)
}

pub(crate) fn reject_symlink(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_symlink() => Err(io::Error::other("atalho no lugar de um arquivo da memória")),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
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
            || !is_dream_note_id(&note.id)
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
    note.links = note.relations();
    note.backlinks.clear();
    Ok(())
}

// Dentro de pasta, `rev`, `undone` e `deleted` colidiriam com as refs da nota plana de mesmo nome.
pub(crate) fn valid_segment(seg: &str) -> bool {
    valid_name(seg) && !matches!(seg, "rev" | "undone" | "deleted")
}

fn valid_name(seg: &str) -> bool {
    (1..=64).contains(&seg.len())
        && seg
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
        && !matches!(
            seg,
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
}

pub(crate) fn valid_id(id: &str) -> bool {
    if !(1..=128).contains(&id.len()) || id.starts_with('/') || id.ends_with('/') {
        return false;
    }
    let mut parts = id.split('/');
    let Some(first) = parts.next() else {
        return false;
    };
    let valid = match parts.next() {
        // IDs planos gravados antes das pastas podem usar `rev`, `undone` e `deleted`.
        None => valid_name(first),
        Some(second) => {
            valid_segment(first) && valid_segment(second) && parts.next().is_none()
        }
    };
    valid && scrub(id) == id
}

fn read_working_file(path: &Path, id: &str, expected_revision: Option<u64>) -> Result<Note, Error> {
    read_note_file(path, id, expected_revision).map_err(|_| Error::Unavailable)
}

/// Lê o arquivo de uma nota ou diz por que ele não serve.
fn read_note_file(path: &Path, id: &str, expected_revision: Option<u64>) -> Result<Note, Fault> {
    let passing = |reason: &'static str| Fault { reason, stamp: None };
    let meta = fs::symlink_metadata(path).map_err(|error| {
        passing(if error.kind() == ErrorKind::NotFound { ABSENT } else { "io" })
    })?;
    let lasting = |reason: &'static str| Fault {
        reason,
        stamp: stamp_text(&meta),
    };
    if meta.is_symlink() || !meta.is_file() {
        return Err(lasting("not_a_file"));
    }
    if meta.len() > MAX_NOTE_BYTES {
        return Err(lasting("too_large"));
    }
    let text = fs::read_to_string(path).map_err(|error| {
        if error.kind() == ErrorKind::InvalidData {
            lasting("not_text")
        } else {
            passing("io")
        }
    })?;
    let note = okf::parse_note(&text, id, None).map_err(|_| {
        lasting(if okf::split_frontmatter(&text).is_none() {
            "no_header"
        } else {
            "bad_header"
        })
    })?;
    if expected_revision.is_some_and(|revision| note.revision != revision) {
        return Err(passing(MISMATCH));
    }
    Ok(note)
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
