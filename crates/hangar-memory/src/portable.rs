//! Importação e exportação em formato OKF v0.2. Os identificadores não dependem do caminho absoluto de origem.
mod archive;
mod claude;
pub(crate) use claude::valid_folder_name;
mod layers;

pub use claude::{
    ClaudeProjectGroup, ClaudeSource, GlobalImportReport, ProjectImportResult, SkippedNote,
    import_by_project as import_claude_by_project,
    list_project_groups as list_claude_project_groups,
    list_sources as list_claude_sources, preview_dir as preview_claude,
};
pub use layers::{for_layer, import_layer, undo_layer};

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use hangar_core::fs::atomic_write;
use hangar_dream::secrets::scrub;
use serde::Serialize;

use crate::{
    Error, fingerprint,
    store::{Draft, Kind, Store, okf, slug_id},
};

const BREAK: &str = "\n\n<!-- hangar-note -->\n\n";
const DOCUMENT_LIMIT: usize = 64 * 1024;
pub(super) const MAX_ENTRIES: usize = 2048;

#[derive(Clone, Serialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub kind: Kind,
    // Identidade das importações anteriores ao nome legível: repetir a mesma origem não duplica a nota.
    #[serde(skip)]
    legacy_id: String,
    /// Pasta do ID fora das categorias: o tema, quando a nota vai para o Conhecimento.
    #[serde(skip)]
    dir: Option<String>,
}

impl Entry {
    fn slug(&self, suffix: Option<&str>) -> String {
        match &self.dir {
            Some(dir) => crate::store::slug_id_in(dir, &self.title, suffix),
            None => slug_id(self.kind, &self.title, suffix),
        }
    }
}

#[derive(Serialize)]
pub struct Preview {
    pub entries: Vec<Entry>,
    pub digest: String,
    /// Arquivos do Claude que ficaram de fora; não entram no `digest`. Só com eles, `entries` vem vazia.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped_notes: Vec<SkippedNote>,
}

/// A prévia aceita documentos OKF v0.2 ou Markdown simples e recusa notas vazias ou grandes demais.
pub fn preview(markdown: &str) -> Result<Preview, Error> {
    let mut entries = decode(markdown)?;
    assign_ids(&mut entries);
    finish(entries)
}

/// Recusa caminhos inseguros e pacotes fora dos limites do OKF 0.2.
pub fn okf(bytes: &[u8]) -> Result<Preview, Error> {
    archive::parse(bytes)
}

/// Empacota as notas vigentes do projeto em um bundle OKF v0.2 (`.tar.gz`).
///
/// # Errors
/// Falhas de leitura impedem a exportação para evitar um pacote incompleto.
pub fn export_okf(store: &Store) -> Result<Vec<u8>, Error> {
    archive::pack(store)
}

pub(super) fn decode_okf(markdown: &str, name: &str) -> Result<Entry, Error> {
    let scrubbed = scrub(markdown.trim());
    let concept = okf::parse_concept(scrubbed.as_ref(), Some(name))?;
    build_entry(Some(name), concept.title, concept.body, concept.kind)
}

fn decode(markdown: &str) -> Result<Vec<Entry>, Error> {
    let clean = markdown.replace("\r\n", "\n");
    clean
        .split(BREAK)
        .map(|part| {
            let text = scrub(part.trim());
            let raw = text.as_ref();
            if raw.contains('\0') {
                return Err(Error::Invalid);
            }
            if okf::split_frontmatter(raw).is_some() {
                let concept = okf::parse_concept(raw, None)?;
                return build_entry(None, concept.title, concept.body, concept.kind);
            }
            let (first, rest) = raw.split_once('\n').unwrap_or((raw, ""));
            let title = first.strip_prefix("# ").unwrap_or(first).trim();
            let body = if first.starts_with("# ") && !rest.trim().is_empty() {
                rest.trim()
            } else {
                raw
            };
            build_entry(None, title.to_owned(), body.to_owned(), Kind::Note)
        })
        .collect()
}

fn build_entry(
    name: Option<&str>,
    title: String,
    body: String,
    kind: Kind,
) -> Result<Entry, Error> {
    let title = title.trim().to_owned();
    let body = body.trim().to_owned();
    if title.is_empty()
        || title.len() > 512
        || body.is_empty()
        || body.len() > DOCUMENT_LIMIT
        || title.contains('\0')
        || body.contains('\0')
    {
        return Err(Error::Invalid);
    }
    let legacy_id = fingerprint(
        format!(
            "import\0{}\0{}\0{title}\0{body}",
            name.unwrap_or_default(),
            okf::kind_to_type(kind)
        )
        .as_bytes(),
    );
    Ok(Entry {
        id: slug_id(kind, &title, None),
        title,
        body,
        kind,
        legacy_id,
        dir: None,
    })
}

fn content_sig(kind: Kind, title: &str, body: &str) -> String {
    fingerprint(format!("{}\0{title}\0{body}", okf::kind_to_type(kind)).as_bytes())
}

fn content_id(entry: &Entry) -> String {
    let sig = content_sig(entry.kind, &entry.title, &entry.body);
    entry.slug(Some(&sig[..6]))
}

/// Homônimos de conteúdos diferentes levam todos o sufixo do conteúdo, então a identidade
/// não depende da ordem dos arquivos nem de qual deles foi importado primeiro.
fn assign_ids<'a>(entries: impl IntoIterator<Item = &'a mut Entry>) {
    let mut entries: Vec<&mut Entry> = entries.into_iter().collect();
    let mut contents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for entry in &entries {
        contents
            .entry(entry.slug(None))
            .or_default()
            .insert(content_sig(entry.kind, &entry.title, &entry.body));
    }
    for entry in &mut entries {
        let plain = entry.slug(None);
        entry.id = if contents.get(&plain).is_some_and(|sigs| sigs.len() > 1) {
            content_id(&**entry)
        } else {
            plain
        };
    }
}

/// ID final de cada entrada, na ordem dada. A que repete o conteúdo de outra recebe o ID dela.
fn final_ids(entries: &[Entry]) -> Vec<String> {
    let mut by_content: BTreeMap<String, String> = BTreeMap::new();
    let mut seen_ids = BTreeSet::new();
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let sig = content_sig(entry.kind, &entry.title, &entry.body);
        if let Some(kept) = by_content.get(&sig) {
            out.push(kept.clone());
            continue;
        }
        let mut id = entry.id.clone();
        if !seen_ids.insert(id.clone()) {
            let short = &sig[..6];
            id = entry.slug(Some(short));
            let mut n = 2usize;
            while !seen_ids.insert(id.clone()) {
                id = entry.slug(Some(&format!("{short}-{n}")));
                n += 1;
            }
        }
        by_content.insert(sig, id.clone());
        out.push(id);
    }
    out
}

fn finish(entries: Vec<Entry>) -> Result<Preview, Error> {
    let ids = final_ids(&entries);
    let mut kept = BTreeSet::new();
    let mut out = Vec::with_capacity(entries.len());
    for (mut entry, id) in entries.into_iter().zip(ids) {
        // A repetida pelo conteúdo herdou o ID da primeira e fica de fora.
        if kept.insert(id.clone()) {
            entry.id = id;
            out.push(entry);
        }
    }
    if out.is_empty()
        || out.len() > MAX_ENTRIES
        || out.iter().any(|e| e.body.len() > DOCUMENT_LIMIT)
    {
        return Err(Error::Invalid);
    }
    let digest = fingerprint(&serde_json::to_vec(&out).map_err(|_| Error::Invalid)?);
    Ok(Preview {
        entries: out,
        digest,
        skipped_notes: Vec::new(),
    })
}

/// O que uma importação gravou e o que ela deixou de fora.
#[derive(Debug, Default, Serialize)]
pub struct Imported {
    /// Vazio quando nenhuma nota entrou.
    pub batch: String,
    pub imported: usize,
    /// Notas cujo lugar no destino guarda algo que não pôde ser lido: a memória fica como está.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped_notes: Vec<SkippedNote>,
}

/// Como [import_notes], só com o lote e a contagem.
///
/// # Errors
/// Os de [import_notes].
pub fn import(
    store: &Store,
    preview: Preview,
    digest: &str,
    selected: Vec<String>,
) -> Result<(String, usize), Error> {
    import_notes(store, preview, digest, selected).map(|done| (done.batch, done.imported))
}

/// Importa só as notas marcadas. A mesma origem e o mesmo texto geram a mesma identidade.
///
/// # Errors
/// Recusa alteração após a prévia, seleção inválida ou conflito de gravação.
pub fn import_notes(
    store: &Store,
    preview: Preview,
    digest: &str,
    selected: Vec<String>,
) -> Result<Imported, Error> {
    let mut ids: BTreeSet<_> = selected.into_iter().collect();
    if preview.digest != digest || ids.is_empty() {
        return Err(Error::Invalid);
    }
    let entries = preview.entries;
    // Só as marcadas são gravadas; as demais ainda dizem para onde apontam os links das marcadas.
    let chosen: Vec<bool> = entries.iter().map(|entry| ids.remove(&entry.id)).collect();
    if !ids.is_empty() {
        return Err(Error::Invalid);
    }
    // O mesmo conteúdo já presente, com qualquer identidade, conta como importado.
    let present: BTreeMap<String, String> = store
        .current_notes()?
        .into_iter()
        .map(|note| (content_sig(note.kind, &note.title, &note.body), note.id))
        .collect();
    // Os corpos citam os IDs da prévia; aqui fica onde cada nota foi parar de fato.
    let mut moved = BTreeMap::new();
    // A nota já gravada guarda os links reescritos: só é reconhecida depois dos destinos dela.
    // Um destino ainda pendente pode ir para outro ID, então quem aponta para ele espera.
    let targets: Vec<BTreeSet<String>> = entries.iter().map(link_targets).collect();
    let mut pending: Vec<(usize, Option<String>)> = (0..entries.len()).map(|i| (i, None)).collect();
    // O que já ficou de fora na origem vai junto: quem importa por aqui só recebe este relatório.
    let mut skipped_notes = preview.skipped_notes;
    let from_source = skipped_notes.len();
    let mut skip = |i: usize, title: &str| {
        if chosen[i] {
            skipped_notes.push(SkippedNote {
                source: String::new(),
                file: title.to_owned(),
                reason: "destination_unreadable",
            });
        }
    };
    loop {
        let before = pending.len();
        let waiting: BTreeSet<&str> = pending
            .iter()
            .map(|(i, _)| entries[*i].id.as_str())
            .collect();
        let mut unresolved = Vec::with_capacity(pending.len());
        for (i, checked) in pending {
            let entry = &entries[i];
            if targets[i]
                .iter()
                .any(|id| *id != entry.id && waiting.contains(id.as_str()))
            {
                unresolved.push((i, None));
                continue;
            }
            let body = relink(entry, &moved);
            if checked.as_ref() == Some(&body) {
                unresolved.push((i, checked));
                continue;
            }
            match known(store, &present, entry, &body)? {
                Slot::Known(id) => {
                    if id != entry.id {
                        moved.insert(entry.id.clone(), id);
                    }
                }
                Slot::Unreadable => skip(i, &entry.title),
                Slot::Free(_) => unresolved.push((i, Some(body))),
            }
        }
        pending = unresolved;
        if pending.len() == before {
            break;
        }
    }
    // Quem esperou por destinos é conferido depois deles, com os links já no lugar final.
    let deferred: BTreeSet<usize> = pending
        .iter()
        .filter(|(_, checked)| checked.is_none())
        .map(|(i, _)| *i)
        .collect();
    let order: Vec<usize> = pending
        .iter()
        .map(|(i, _)| *i)
        .filter(|i| !deferred.contains(i))
        .chain(deferred.iter().copied())
        .collect();
    let mut slots: Vec<Option<Entry>> = entries.into_iter().map(Some).collect();
    let mut taken = BTreeSet::new();
    let mut add = Vec::new();
    for i in order {
        let Some(mut entry) = slots[i].take() else {
            continue;
        };
        let body = relink(&entry, &moved);
        if deferred.contains(&i) {
            match known(store, &present, &entry, &body)? {
                Slot::Known(id) => {
                    if id != entry.id {
                        moved.insert(entry.id, id);
                    }
                    continue;
                }
                Slot::Unreadable => {
                    skip(i, &entry.title);
                    continue;
                }
                Slot::Free(_) => {}
            }
        }
        // A não marcada que ainda não existe no projeto não reserva ID.
        if !chosen[i] {
            continue;
        }
        match free_id(store, &entry, &body, &taken)? {
            Slot::Known(id) => {
                if id != entry.id {
                    moved.insert(entry.id, id);
                }
            }
            Slot::Unreadable => skip(i, &entry.title),
            Slot::Free(id) => {
                taken.insert(id.clone());
                if id != entry.id {
                    moved.insert(entry.id.clone(), id.clone());
                }
                entry.id = id;
                add.push(entry);
            }
        }
    }
    if skipped_notes.len() > from_source {
        tracing::warn!(
            code = "memory_import_notes_skipped",
            project = store.project_id().unwrap_or_default(),
            notes = skipped_notes.len() - from_source,
            "notas ficaram fora da importação porque o lugar delas no destino não pôde ser lido"
        );
    }
    if add.is_empty() {
        return Ok(Imported { skipped_notes, ..Imported::default() });
    }
    for entry in &mut add {
        entry.body = relink(entry, &moved);
    }
    let batch = hangar_core::ids::random_hex(16);
    let evidence = format!("Importação {batch}");
    // Preparar o recibo antes de publicar: depois do lote, só a escrita dele pode falhar.
    let file = store.runtime_path(&format!("import-{batch}.json"))?;
    let ids: Vec<String> = add.iter().map(|entry| entry.id.clone()).collect();
    let drafts: Vec<Draft> = add
        .into_iter()
        .map(|entry| Draft {
            id: Some(entry.id),
            title: entry.title,
            body: entry.body,
            kind: entry.kind,
            evidence: Some(evidence.clone()),
            ..Draft::default()
        })
        .collect();
    let versions: Vec<(String, u64)> = match store.import_batch(&batch, drafts) {
        Ok(saved) => saved.into_iter().map(|n| (n.id, n.revision)).collect(),
        // A limpeza pode falhar com o lote já publicado; sem recibo, o Desfazer não o alcançaria.
        Err(e) => published(store, &ids, &evidence).ok_or(e)?,
    };
    let receipt = serde_json::to_vec(&versions)
        .map_err(|_| Error::Unavailable)
        .and_then(|data| atomic_write(&file, &data).map_err(Error::from));
    if let Err(e) = receipt {
        store.undo_import(&batch, &versions)?;
        return Err(e);
    }
    Ok(Imported { batch, imported: versions.len(), skipped_notes })
}

/// Revisões do lote que já estão vigentes com a evidência dele; `None` se faltar alguma.
fn published(store: &Store, ids: &[String], evidence: &str) -> Option<Vec<(String, u64)>> {
    ids.iter()
        .map(|id| {
            let note = store.get(id).ok()?;
            (note.evidence.as_deref() == Some(evidence)).then_some((note.id, note.revision))
        })
        .collect()
}

/// IDs da prévia citados pelos links da entrada.
fn link_targets(entry: &Entry) -> BTreeSet<String> {
    let found = std::cell::RefCell::new(BTreeSet::new());
    archive::rewrite_links(&format!("{}.md", entry.id), &entry.body, |key| {
        if let Some(id) = key.strip_suffix(".md") {
            found.borrow_mut().insert(id.to_owned());
        }
        None
    });
    found.into_inner()
}

/// Corpo da entrada com os links trocados para onde as notas citadas foram parar.
fn relink(entry: &Entry, moved: &BTreeMap<String, String>) -> String {
    archive::rewrite_links(&format!("{}.md", entry.id), &entry.body, |key| {
        key.strip_suffix(".md")
            .and_then(|old| moved.get(old))
            .map(|new| (new.as_str(), ""))
    })
}

/// Se alguma nota já guarda esta entrada (vigente, excluída ou de importação antiga), com `body`
/// sendo o corpo com os links resolvidos.
fn known(
    store: &Store,
    present: &BTreeMap<String, String>,
    entry: &Entry,
    body: &str,
) -> Result<Slot, Error> {
    if let Some(id) = present.get(&content_sig(entry.kind, &entry.title, body)) {
        return Ok(Slot::Known(id.clone()));
    }
    if let Some(slot) = imported_before(store, &entry.legacy_id)? {
        return Ok(slot);
    }
    match free_id(store, entry, body, &BTreeSet::new()) {
        // Sem ID livre agora: quem grava é que recusa.
        Err(Error::Conflict) => Ok(Slot::Free(entry.id.clone())),
        slot => slot,
    }
}

fn imported_before(store: &Store, legacy_id: &str) -> Result<Option<Slot>, Error> {
    if legacy_id.is_empty() {
        return Ok(None);
    }
    if store.is_deleted(legacy_id)? {
        return Ok(Some(Slot::Known(legacy_id.to_owned())));
    }
    match store.get(legacy_id) {
        Ok(_) => Ok(Some(Slot::Known(legacy_id.to_owned()))),
        Err(Error::NotFound) => Ok(None),
        Err(_) if store.is_unreadable(legacy_id)? => Ok(Some(Slot::Unreadable)),
        Err(e) => Err(e),
    }
}

/// Onde a entrada da prévia fica no projeto.
enum Slot {
    /// ID livre onde gravá-la.
    Free(String),
    /// Já importada (mesmo editada depois) ou excluída: nada a gravar, os links apontam para cá.
    Known(String),
    /// Um dos IDs dela guarda algo que não pôde ser lido: gravar noutro lugar poderia duplicar a
    /// nota ou trazer de volta a que foi excluída.
    Unreadable,
}

/// Escolhe onde gravar a entrada, comparando `body` (o corpo com os links resolvidos). A exclusão
/// vale para o conteúdo, não para o ID que a prévia escolheu, que muda com os homônimos do mesmo
/// lote. O nome legível ocupado por outro conteúdo cede lugar ao sufixo do conteúdo, em vez de
/// descartar a nota.
fn free_id(
    store: &Store,
    entry: &Entry,
    body: &str,
    taken: &BTreeSet<String>,
) -> Result<Slot, Error> {
    let mut candidates = vec![entry.id.clone()];
    for id in [entry.slug(None), content_id(entry)] {
        if !candidates.contains(&id) {
            candidates.push(id);
        }
    }
    let mut free = None;
    let mut unreadable = false;
    for id in candidates {
        let versions = if store.is_deleted(&id)? {
            store.deleted_history(&id)
        } else {
            store.history_view(&id)
        };
        match versions {
            Ok(view) => {
                if view.notes.iter().any(|note| same(note, entry, body)) {
                    return Ok(Slot::Known(id));
                }
                // O histórico vem do Git mesmo com o arquivo estragado, e o ID continua sendo daquela nota.
                unreadable |= !view.unreadable.is_empty() || store.is_unreadable(&id)?;
            }
            Err(Error::Unreadable(_)) => unreadable = true,
            // Sem histórico, o arquivo copiado à mão ainda ocupa o caminho.
            Err(Error::NotFound) => match store.get(&id) {
                Ok(note) if same(&note, entry, body) => return Ok(Slot::Known(id)),
                Ok(_) => {}
                Err(Error::NotFound) => {
                    if free.is_none() && !taken.contains(&id) {
                        free = Some(id);
                    }
                }
                Err(_) if store.is_unreadable(&id)? => unreadable = true,
                Err(e) => return Err(e),
            },
            Err(e) => return Err(e),
        }
    }
    if unreadable {
        return Ok(Slot::Unreadable);
    }
    free.map(Slot::Free).ok_or(Error::Conflict)
}

fn same(note: &crate::store::Note, entry: &Entry, body: &str) -> bool {
    note.kind == entry.kind && note.title == entry.title && note.body == body
}

/// Desfaz o lote inteiro apenas se nenhuma nota tiver sido editada. Devolve os IDs do lote, que
/// saem do store: quem desfaz apaga o uso delas.
///
/// # Errors
/// Retorna conflito se as revisões divergirem.
pub fn undo(store: &Store, batch: &str) -> Result<Vec<String>, Error> {
    if batch.len() != 32 || !batch.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Invalid);
    }
    let name = format!("import-{batch}.json");
    let mut file = store.runtime_path(&name)?;
    // Recibo da versão anterior só passa para `.hangar/` quando o Store pega a trava.
    if !file.is_symlink() && !file.try_exists()? {
        file = store.path().join(&name);
    }
    if file.is_symlink() {
        return Err(Error::Invalid);
    }
    let versions: Vec<(String, u64)> =
        serde_json::from_slice(&fs::read(file)?).map_err(|_| Error::Unavailable)?;
    store.undo_import(batch, &versions)?;
    Ok(versions.into_iter().map(|(id, _)| id).collect())
}

/// Exporta as notas vigentes em Markdown no formato OKF v0.2.
///
/// # Errors
/// Falhas de leitura impedem a exportação para evitar uma cópia incompleta.
pub fn export(store: &Store) -> Result<String, Error> {
    let mut docs = Vec::new();
    for note in store.complete_notes()? {
        docs.push(okf::render_note(&note)?);
    }
    Ok(docs.join(BREAK))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_preview_moves_notes_into_the_topic_and_keeps_their_links() {
        use crate::layer::Layer;
        let md = format!("# Alfa\n\nVer [Beta](beta.md).{BREAK}# Beta\n\nSegunda.");
        let preview = for_layer(preview(&md).unwrap(), Layer::Knowledge, Some("rust")).unwrap();
        let ids: Vec<&str> = preview.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["rust/alfa", "rust/beta"]);
        assert!(preview.entries[0].body.contains("](/rust/beta.md)"), "{}", preview.entries[0].body);
        for (layer, topic) in [(Layer::Knowledge, None), (Layer::Personal, Some("rust")), (Layer::Project, None)] {
            assert!(matches!(for_layer(super::preview(&md).unwrap(), layer, topic), Err(Error::Invalid)));
        }
    }
    use crate::store::Draft;

    fn apply(store: &Store, data: Preview) -> Result<(String, usize), Error> {
        let digest = data.digest.clone();
        let selected = data.entries.iter().map(|entry| entry.id.clone()).collect();
        import(store, data, &digest, selected)
    }

    #[test]
    fn undo_reads_a_receipt_left_in_the_project_root_by_the_previous_version() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let data = preview("# Projeto\n\nRecibo antigo.").unwrap();
        let (batch, _) = apply(&store, data).unwrap();
        let name = format!("import-{batch}.json");
        fs::rename(store.runtime_path(&name).unwrap(), store.path().join(&name)).unwrap();
        undo(&store, &batch).unwrap();
        store.rebuild().unwrap();
        assert!(store.current_notes().unwrap().is_empty());
    }

    #[test]
    fn reimport_preserves_history_without_replaying_an_old_undo_or_reviving_deletions() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let md = "# Projeto\n\nConservar o histórico.";
        let data = preview(md).unwrap();
        let id = data.entries[0].id.clone();
        let (first, _) = apply(&store, data).unwrap();
        undo(&store, &first).unwrap();
        undo(&store, &first).unwrap();
        store.rebuild().unwrap();
        assert!(matches!(store.get(&id), Err(Error::NotFound)));
        assert!(store.current_notes().unwrap().is_empty());
        let stale = Draft {
            id: Some(id.clone()),
            expected_revision: 1,
            title: "Tentativa atrasada".into(),
            body: "Não publicar".into(),
            ..Draft::default()
        };
        assert!(matches!(store.save(stale), Err(Error::Conflict)));

        let store = Store::new(dir.path());
        let (second, count) = apply(&store, preview(md).unwrap()).unwrap();
        assert_eq!(count, 1);
        assert_ne!(first, second);
        assert!(matches!(undo(&store, &first), Err(Error::Conflict)));
        store.rebuild().unwrap();
        let note = store.get(&id).unwrap();
        assert_eq!(note.revision, 2);
        assert_eq!(note.body, "Conservar o histórico.");
        assert_eq!(store.history(&id).unwrap()[1].revision, 1);
        assert_eq!(apply(&store, preview(md).unwrap()).unwrap().1, 0);

        store.delete(&id, 2).unwrap();
        undo(&store, &second).unwrap();
        assert_eq!(apply(&store, preview(md).unwrap()).unwrap().1, 0);
        assert!(store.is_deleted(&id).unwrap());
        assert!(matches!(store.get(&id), Err(Error::NotFound)));
    }

    #[test]
    fn reimport_restores_documents_rolled_back_after_a_later_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let md = format!("# Alfa\n\nPrimeira.{BREAK}# Beta\n\nSegunda.");
        let mut invalid = preview(&md).unwrap().entries;
        let first = invalid[0].id.clone();
        invalid[1].title.clear();
        assert!(matches!(
            apply(&store, finish(invalid).unwrap()),
            Err(Error::Invalid)
        ));
        assert!(store.current_notes().unwrap().is_empty());
        let (batch, count) = apply(&store, preview(&md).unwrap()).unwrap();
        assert_eq!(count, 2);
        // A validação em lote rejeita entradas inválidas antes da escrita, preservando revisão 1.
        assert_eq!(store.get(&first).unwrap().revision, 1);
        undo(&store, &batch).unwrap();
        assert!(store.current_notes().unwrap().is_empty());
    }

    #[test]
    fn homonyms_with_different_bodies_are_both_imported_in_any_order() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let a = "# Regra\n\nCorpo A.";
        let b = "# Regra\n\nCorpo B.";
        assert_eq!(apply(&store, preview(a).unwrap()).unwrap().1, 1);
        assert_eq!(apply(&store, preview(b).unwrap()).unwrap().1, 1);
        assert_eq!(store.current_notes().unwrap().len(), 2);
        let together = format!("{b}{BREAK}{a}");
        assert_eq!(apply(&store, preview(&together).unwrap()).unwrap().1, 0);
        assert_eq!(apply(&store, preview(b).unwrap()).unwrap().1, 0);
        assert_eq!(store.current_notes().unwrap().len(), 2);
    }

    #[test]
    fn a_deletion_survives_reimporting_the_note_in_another_grouping() {
        let a = "# Regra\n\nCorpo A.";
        let b = "# Regra\n\nCorpo B.";
        let together = format!("{a}{BREAK}{b}");
        let deleted_a = |store: &Store| {
            let note = store
                .current_notes()
                .unwrap()
                .into_iter()
                .find(|n| n.body == "Corpo A.")
                .unwrap();
            store.delete(&note.id, note.revision).unwrap();
        };

        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        assert_eq!(apply(&store, preview(&together).unwrap()).unwrap().1, 2);
        deleted_a(&store);
        assert_eq!(apply(&store, preview(a).unwrap()).unwrap().1, 0);

        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        assert_eq!(apply(&store, preview(a).unwrap()).unwrap().1, 1);
        deleted_a(&store);
        assert_eq!(apply(&store, preview(&together).unwrap()).unwrap().1, 1);
        let notes = store.current_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].body, "Corpo B.");
    }

    #[test]
    fn a_deletion_does_not_block_another_body_under_the_same_name() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let a = "# Regra\n\nCorpo A.";
        let b = "# Regra\n\nCorpo B.";
        assert_eq!(apply(&store, preview(a).unwrap()).unwrap().1, 1);
        let deleted = store.current_notes().unwrap().remove(0);
        store.delete(&deleted.id, deleted.revision).unwrap();
        assert_eq!(apply(&store, preview(b).unwrap()).unwrap().1, 1);
        assert_eq!(apply(&store, preview(a).unwrap()).unwrap().1, 0);
        let notes = store.current_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].body, "Corpo B.");
        assert_ne!(notes[0].id, deleted.id);
    }

    #[test]
    fn reimport_recognizes_a_note_from_the_previous_identity() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let legacy = fingerprint("import\0\0Note\0Projeto\0Corpo antigo.".as_bytes());
        store
            .save(Draft {
                id: Some(legacy.clone()),
                title: "Projeto".into(),
                body: "Corpo antigo.".into(),
                ..Draft::default()
            })
            .unwrap();
        store
            .save(Draft {
                id: Some(legacy),
                expected_revision: 1,
                title: "Projeto".into(),
                body: "Corpo editado.".into(),
                ..Draft::default()
            })
            .unwrap();
        let md = "# Projeto\n\nCorpo antigo.";
        assert_eq!(apply(&store, preview(md).unwrap()).unwrap().1, 0);
        assert_eq!(store.current_notes().unwrap().len(), 1);
    }

    #[test]
    fn preview_import_undo_never_replaces_a_later_edit() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let md = "# Reenvio\n\nUsar a mesma chave. token=rascunho";
        let first = preview(md).unwrap();
        let selected = vec![first.entries[0].id.clone()];
        assert_eq!(first.entries[0].title, "Reenvio");
        assert!(!first.entries[0].body.contains("rascunho"));
        let digest = first.digest.clone();
        assert!(
            import(
                &store,
                preview("# Outra").unwrap(),
                &digest,
                selected.clone()
            )
            .is_err()
        );
        let (batch, count) = import(&store, first, &digest, selected.clone()).unwrap();
        assert_eq!(count, 1);
        assert_eq!(
            import(&store, preview(md).unwrap(), &digest, selected.clone())
                .unwrap()
                .1,
            0
        );
        let exported = export(&store).unwrap();
        assert!(exported.contains("type: Note"));
        assert!(exported.contains("Usar a mesma chave."));
        let changed = store
            .save(Draft {
                id: Some(selected[0].clone()),
                expected_revision: 1,
                title: "Correção".to_owned(),
                body: "Validar antes.".to_owned(),
                ..Draft::default()
            })
            .unwrap();
        assert!(matches!(undo(&store, &batch), Err(Error::Conflict)));
        assert_eq!(store.get(&changed.id).unwrap().body, "Validar antes.");
    }
}

#[cfg(test)]
mod okf_tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    fn apply(store: &Store, data: Preview) -> Result<(String, usize), Error> {
        let digest = data.digest.clone();
        let selected = data.entries.iter().map(|entry| entry.id.clone()).collect();
        import(store, data, &digest, selected)
    }

    fn bundle(links: bool) -> Vec<u8> {
        let mut archive = tar::Builder::new(Vec::new());
        for (name, body) in [
            ("index.md", "---\nokf_version: \"0.2\"\n---\n# Índice\n"),
            (
                "notes/a.md",
                "---\ntype: Decision\ntitle: Primeira\n---\nVer [Segunda](b.md).",
            ),
            (
                "notes/b.md",
                "---\ntype: Note\ntitle: Segunda\n---\nO servidor mantém o estado.",
            ),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o600);
            if links && name == "notes/b.md" {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_link_name("../../outra").unwrap();
            }
            header.set_cksum();
            archive
                .append_data(&mut header, name, body.as_bytes())
                .unwrap();
        }
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&archive.into_inner().unwrap()).unwrap();
        gz.finish().unwrap()
    }

    fn pack_files(files: &[(&str, &str)]) -> Vec<u8> {
        let mut archive = tar::Builder::new(Vec::new());
        for (name, body) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o600);
            header.set_cksum();
            archive
                .append_data(&mut header, name, body.as_bytes())
                .unwrap();
        }
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&archive.into_inner().unwrap()).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn okf_links_follow_the_final_id_of_a_homonym() {
        let bytes = pack_files(&[
            ("index.md", "---\nokf_version: \"0.2\"\n---\n# Índice\n"),
            ("notes/a.md", "---\ntype: Note\ntitle: Mesmo\n---\nCorpo A."),
            ("notes/b.md", "---\ntype: Note\ntitle: Mesmo\n---\nCorpo B."),
            ("notes/c.md", "---\ntype: Note\ntitle: Ponte\n---\nVer [B](b.md)."),
        ]);
        let data = okf(&bytes).unwrap();
        let b = data.entries.iter().find(|e| e.body == "Corpo B.").unwrap();
        let c = data.entries.iter().find(|e| e.title == "Ponte").unwrap();
        assert!(c.body.contains(&format!("[B](/{}.md)", b.id)));
        let a = data.entries.iter().find(|e| e.body == "Corpo A.").unwrap();
        assert_ne!(a.id, b.id);
    }

    #[test]
    fn okf_links_keep_their_target_when_resolving_them_splits_or_merges_homonyms() {
        let index = ("index.md", "---\nokf_version: \"0.2\"\n---\n# Índice\n");
        let page = |title: &str, body: &str| format!("---\ntype: Note\ntitle: {title}\n---\n{body}");
        let alvo_a = page("Alvo", "Alvo A.");
        let alvo_b = page("Alvo", "Alvo B.");
        let ref_page = page("Ref", "Ver [x](alvo.md).");
        let ponte_md = page("Ponte", "[a](a/ref.md) e [b](b/ref.md).");
        // Os dois Ref são iguais até os links apontarem para Alvos diferentes.
        let data = okf(&pack_files(&[
            index,
            ("a/alvo.md", alvo_a.as_str()),
            ("b/alvo.md", alvo_b.as_str()),
            ("a/ref.md", ref_page.as_str()),
            ("b/ref.md", ref_page.as_str()),
            ("ponte.md", ponte_md.as_str()),
        ]))
        .unwrap();
        let find = |body: &str| data.entries.iter().find(|e| e.body.contains(body)).unwrap();
        let (ref_a, ref_b) = (
            find(find("Alvo A.").id.as_str()),
            find(find("Alvo B.").id.as_str()),
        );
        assert_ne!(ref_a.id, ref_b.id);
        let ponte = find("[a](");
        assert!(ponte.body.contains(&format!("[a](/{}.md)", ref_a.id)));
        assert!(ponte.body.contains(&format!("[b](/{}.md)", ref_b.id)));

        // Corpos diferentes que ficam iguais: o link para o descartado vai para o que ficou.
        let via_b = page("Ref", "Ver [x](../a/alvo.md).");
        let data = okf(&pack_files(&[
            index,
            ("a/alvo.md", alvo_a.as_str()),
            ("a/ref.md", ref_page.as_str()),
            ("b/ref.md", via_b.as_str()),
            ("ponte.md", ponte_md.as_str()),
        ]))
        .unwrap();
        let refs: Vec<_> = data.entries.iter().filter(|e| e.title == "Ref").collect();
        assert_eq!(refs.len(), 1);
        let ponte = data.entries.iter().find(|e| e.title == "Ponte").unwrap();
        assert_eq!(ponte.body.matches(&format!("/{}.md)", refs[0].id)).count(), 2);
    }

    fn occupied_store(path: &std::path::Path) -> (Store, String) {
        let store = Store::new(path);
        let occupied = slug_id(Kind::Note, "Base", None);
        store
            .save(Draft {
                id: Some(occupied.clone()),
                title: "Base".into(),
                body: "Outra base.".into(),
                ..Draft::default()
            })
            .unwrap();
        store
            .save(Draft {
                id: Some("notes/copia".into()),
                title: "Igual".into(),
                body: "Já existe.".into(),
                ..Draft::default()
            })
            .unwrap();
        (store, occupied)
    }

    fn base_and_bridge() -> Preview {
        okf(&pack_files(&[
            ("index.md", "---\nokf_version: \"0.2\"\n---\n# Índice\n"),
            ("notes/base.md", "---\ntype: Note\ntitle: Base\n---\nNova base."),
            ("notes/igual.md", "---\ntype: Note\ntitle: Igual\n---\nJá existe."),
            (
                "notes/ponte.md",
                "---\ntype: Note\ntitle: Ponte\n---\nVer [B](base.md) e [I](igual.md).",
            ),
        ]))
        .unwrap()
    }

    fn import_titles(store: &Store, data: Preview, titles: &[&str]) -> usize {
        let digest = data.digest.clone();
        let selected = data
            .entries
            .iter()
            .filter(|e| titles.contains(&e.title.as_str()))
            .map(|e| e.id.clone())
            .collect();
        import(store, data, &digest, selected).unwrap().1
    }

    #[test]
    fn okf_import_relinks_a_note_moved_off_an_occupied_name() {
        let temp = tempfile::tempdir().unwrap();
        let (store, occupied) = occupied_store(temp.path());
        let all = ["Base", "Igual", "Ponte"];
        assert_eq!(import_titles(&store, base_and_bridge(), &all), 2);
        let notes = store.current_notes().unwrap();
        let base = notes.iter().find(|n| n.body == "Nova base.").unwrap();
        assert_ne!(base.id, occupied);
        let ponte = notes.iter().find(|n| n.title == "Ponte").unwrap();
        let mut expected = vec![base.id.clone(), "notes/copia".to_owned()];
        expected.sort();
        assert_eq!(ponte.links, expected);
        // A Ponte gravada tem os links reescritos e ainda conta como a mesma nota.
        assert_eq!(import_titles(&store, base_and_bridge(), &all), 0);
        assert_eq!(store.current_notes().unwrap().len(), 4);
    }

    #[test]
    fn okf_partial_import_links_to_notes_already_in_the_project() {
        let temp = tempfile::tempdir().unwrap();
        let (store, _) = occupied_store(temp.path());
        assert_eq!(import_titles(&store, base_and_bridge(), &["Base"]), 1);
        assert_eq!(import_titles(&store, base_and_bridge(), &["Ponte"]), 1);
        let notes = store.current_notes().unwrap();
        let base = notes.iter().find(|n| n.body == "Nova base.").unwrap();
        let ponte = notes.iter().find(|n| n.title == "Ponte").unwrap();
        let mut expected = vec![base.id.clone(), "notes/copia".to_owned()];
        expected.sort();
        assert_eq!(ponte.links, expected);
    }

    #[test]
    fn okf_import_does_not_reuse_a_bridge_whose_target_moved() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path());
        let bundle = |base: &str| {
            okf(&pack_files(&[
                ("index.md", "---\nokf_version: \"0.2\"\n---\n# Índice\n"),
                ("notes/base.md", base),
                (
                    "notes/ponte.md",
                    "---\ntype: Note\ntitle: Ponte\n---\nVer [B](base.md).",
                ),
            ]))
            .unwrap()
        };
        let first = "---\ntype: Note\ntitle: Base\n---\nCorpo A.";
        let second = "---\ntype: Note\ntitle: Base\n---\nCorpo B.";
        assert_eq!(import_titles(&store, bundle(first), &["Base", "Ponte"]), 2);
        // A Ponte do pacote tem o mesmo texto, mas a Base dela vai para outro ID.
        assert_eq!(import_titles(&store, bundle(second), &["Base", "Ponte"]), 2);
        let notes = store.current_notes().unwrap();
        let base = notes.iter().find(|n| n.body == "Corpo B.").unwrap();
        let pontes: Vec<_> = notes.iter().filter(|n| n.title == "Ponte").collect();
        assert_eq!(pontes.len(), 2);
        assert!(pontes.iter().any(|p| p.links == vec![base.id.clone()]));
        assert_eq!(import_titles(&store, bundle(second), &["Base", "Ponte"]), 0);
    }

    #[test]
    fn import_keeps_a_note_copied_without_history() {
        let source = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let id = slug_id(Kind::Note, "Base", None);
        let origin = Store::new(source.path());
        origin
            .save(Draft {
                id: Some(id.clone()),
                title: "Base".into(),
                body: "Corpo A.".into(),
                ..Draft::default()
            })
            .unwrap();
        let store = Store::new(temp.path());
        let copy = store.note_path(&id).unwrap();
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::copy(origin.note_path(&id).unwrap(), &copy).unwrap();
        let data = preview("# Base\n\nCorpo B.").unwrap();
        assert_eq!(apply(&store, data).unwrap().1, 1);
        assert_eq!(store.get(&id).unwrap().body, "Corpo A.");
        let notes = store.current_notes().unwrap();
        assert!(notes.iter().any(|n| n.id != id && n.body == "Corpo B."));
    }

    #[test]
    fn import_leaves_out_only_the_note_whose_place_cannot_be_read() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path());
        apply(&store, preview("# Vizinha\n\nIntacta.").unwrap()).unwrap();
        apply(&store, preview("# Base\n\nAntiga.").unwrap()).unwrap();
        // A única versão de Base aponta para um commit sem ela e o arquivo não é texto.
        let refs = store.path().join(".git/refs/hangar/notes/notes");
        fs::copy(refs.join("vizinha/rev/1"), refs.join("base/rev/1")).unwrap();
        // Copiada à mão, sem histórico.
        let broken = ["notes/base", "notes/copiada"].map(|id| store.note_path(id).unwrap());
        for file in &broken {
            fs::write(file, [0xff, 0xfe]).unwrap();
        }
        let data = || {
            let docs = ["# Base\n\nNova.", "# Copiada\n\nNova.", "# Livre\n\nEntra."];
            preview(&docs.join(BREAK)).unwrap()
        };
        let run = |data: Preview| {
            let digest = data.digest.clone();
            let selected = data.entries.iter().map(|e| e.id.clone()).collect();
            import_notes(&store, data, &digest, selected).unwrap()
        };
        let done = run(data());
        assert_eq!(done.imported, 1);
        let mut left: Vec<_> = done.skipped_notes.iter().map(|n| (n.file.as_str(), n.reason)).collect();
        left.sort_unstable();
        let reason = "destination_unreadable";
        assert_eq!(left, [("Base", reason), ("Copiada", reason)]);
        for file in &broken {
            assert_eq!(fs::read(file).unwrap(), [0xff, 0xfe]);
        }
        assert_eq!(store.get("notes/livre").unwrap().body, "Entra.");
        // Repetir não cria cópia das que ficaram de fora.
        let again = run(data());
        assert_eq!((again.imported, again.batch.as_str(), again.skipped_notes.len()), (0, "", 2));
    }

    #[test]
    fn import_never_moves_a_note_whose_file_is_broken_to_another_id() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path());
        apply(&store, preview("# Base\n\nAntiga.").unwrap()).unwrap();
        // O Git ainda devolve a versão publicada; só o arquivo está estragado.
        let file = store.note_path("notes/base").unwrap();
        fs::write(&file, [0xff, 0xfe]).unwrap();
        assert_eq!(store.history_view("notes/base").unwrap().notes[0].body, "Antiga.");
        let run = |text: &str| {
            let data = preview(text).unwrap();
            let digest = data.digest.clone();
            let selected = data.entries.iter().map(|e| e.id.clone()).collect();
            import_notes(&store, data, &digest, selected).unwrap()
        };
        let done = run("# Base\n\nNova.");
        assert_eq!((done.imported, done.batch.as_str()), (0, ""));
        assert_eq!(done.skipped_notes.iter().map(|n| (n.file.as_str(), n.reason)).collect::<Vec<_>>(), [("Base", "destination_unreadable")]);
        assert_eq!(fs::read(&file).unwrap(), [0xff, 0xfe]);
        // O texto que já está no histórico segue conhecido.
        let known = run("# Base\n\nAntiga.");
        assert_eq!((known.imported, known.skipped_notes.len()), (0, 0));
    }

    #[test]
    fn a_published_batch_is_recovered_for_the_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let (batch, _) = apply(&store, preview("# Projeto\n\nLote publicado.").unwrap()).unwrap();
        let file = store.runtime_path(&format!("import-{batch}.json")).unwrap();
        let receipt: Vec<(String, u64)> = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        let ids: Vec<String> = receipt.iter().map(|(id, _)| id.clone()).collect();
        let evidence = format!("Importação {batch}");
        assert_eq!(published(&store, &ids, &evidence), Some(receipt));
        assert_eq!(published(&store, &ids, "Importação outra"), None);
    }

    #[test]
    fn okf_import_links_and_undo_are_limited_to_the_reviewed_batch() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path());
        assert!(okf(&bundle(true)).is_err());
        let preview = okf(&bundle(false)).unwrap();
        assert_eq!(preview.entries[0].kind, Kind::Decision);
        let digest = preview.digest.clone();
        let ids: Vec<_> = preview
            .entries
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        let (batch, total) = import(&store, preview, &digest, ids.clone()).unwrap();
        assert_eq!(total, 2);
        let first = store.get(&ids[0]).unwrap();
        assert_eq!(first.kind, Kind::Decision);
        assert_eq!(first.links, vec![ids[1].clone()]);
        assert!(first.body.contains(&format!("[Segunda](/{}.md)", ids[1])));
        undo(&store, &batch).unwrap();
        assert!(store.current_notes().unwrap().is_empty());
    }

    #[test]
    fn okf_export_and_reimport_round_trips_conformant_bundle() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();
        let src = Store::new(src_dir.path());
        let dst = Store::new(dst_dir.path());
        src.save(Draft {
            id: Some("base".into()),
            title: "Base".into(),
            body: "Contrato principal.".into(),
            kind: Kind::Solution,
            ..Default::default()
        })
        .unwrap();
        src.save(Draft {
            id: Some("derivada".into()),
            title: "Derivada".into(),
            body: "Usa [Base](/base.md).".into(),
            kind: Kind::Decision,
            ..Default::default()
        })
        .unwrap();

        let bytes = export_okf(&src).unwrap();
        let preview = okf(&bytes).unwrap();
        assert_eq!(preview.entries.len(), 2);
        let digest = preview.digest.clone();
        let selected: Vec<_> = preview.entries.iter().map(|e| e.id.clone()).collect();
        let (_, imported) = import(&dst, preview, &digest, selected).unwrap();
        assert_eq!(imported, 2);
        let notes = dst.current_notes().unwrap();
        let derivada = notes.iter().find(|n| n.title == "Derivada").unwrap();
        let base = notes.iter().find(|n| n.title == "Base").unwrap();
        assert_eq!(derivada.kind, Kind::Decision);
        assert_eq!(base.kind, Kind::Solution);
        assert_eq!(derivada.links, vec![base.id.clone()]);
    }

    #[test]
    fn okf_round_trip_keeps_underscore_ids_and_distinct_kinds() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();
        let src = Store::new(src_dir.path());
        let dst = Store::new(dst_dir.path());
        src.save(Draft {
            id: Some("_interna".into()),
            title: "Interna".into(),
            body: "Nota com sublinhado inicial.".into(),
            kind: Kind::Note,
            ..Default::default()
        })
        .unwrap();
        src.save(Draft {
            id: Some("comum".into()),
            title: "Comum".into(),
            body: "Liga para [Interna](/_interna.md \"Fonte\").".into(),
            kind: Kind::Decision,
            ..Default::default()
        })
        .unwrap();

        let bytes = export_okf(&src).unwrap();
        let data = okf(&bytes).unwrap();
        assert_eq!(data.entries.len(), 2);
        let digest = data.digest.clone();
        let selected: Vec<_> = data.entries.iter().map(|e| e.id.clone()).collect();
        let (_, imported) = import(&dst, data, &digest, selected).unwrap();
        assert_eq!(imported, 2);
        let notes = dst.current_notes().unwrap();
        let interna = notes.iter().find(|n| n.title == "Interna").unwrap();
        let comum = notes.iter().find(|n| n.title == "Comum").unwrap();
        assert_eq!(comum.links, vec![interna.id.clone()]);

        let pasted = format!(
            "---\ntype: Note\ntitle: Mesmo\n---\nCorpo igual.{BREAK}---\ntype: Decision\ntitle: Mesmo\n---\nCorpo igual."
        );
        let previewed = preview(&pasted).unwrap();
        assert_eq!(previewed.entries.len(), 2);
        assert_ne!(previewed.entries[0].id, previewed.entries[1].id);
    }
}
