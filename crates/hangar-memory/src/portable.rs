//! Importação e exportação em formato OKF v0.2. Os identificadores não dependem do caminho absoluto de origem.
mod archive;
mod claude;

pub use claude::{
    ClaudeProjectGroup, ClaudeSource, GlobalImportReport, ProjectImportResult,
    import_by_project as import_claude_by_project,
    list_project_groups as list_claude_project_groups,
    list_sources as list_claude_sources, preview_dir as preview_claude,
};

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

#[derive(Serialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub kind: Kind,
    // Identidade das importações anteriores ao nome legível: repetir a mesma origem não duplica a nota.
    #[serde(skip)]
    legacy_id: String,
}

#[derive(Serialize)]
pub struct Preview {
    pub entries: Vec<Entry>,
    pub digest: String,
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
    })
}

fn content_sig(kind: Kind, title: &str, body: &str) -> String {
    fingerprint(format!("{}\0{title}\0{body}", okf::kind_to_type(kind)).as_bytes())
}

fn content_id(entry: &Entry) -> String {
    let sig = content_sig(entry.kind, &entry.title, &entry.body);
    slug_id(entry.kind, &entry.title, Some(&sig[..6]))
}

/// Homônimos de conteúdos diferentes levam todos o sufixo do conteúdo, então a identidade
/// não depende da ordem dos arquivos nem de qual deles foi importado primeiro.
fn assign_ids<'a>(entries: impl IntoIterator<Item = &'a mut Entry>) {
    let mut entries: Vec<&mut Entry> = entries.into_iter().collect();
    let mut contents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for entry in &entries {
        contents
            .entry(slug_id(entry.kind, &entry.title, None))
            .or_default()
            .insert(content_sig(entry.kind, &entry.title, &entry.body));
    }
    for entry in &mut entries {
        let plain = slug_id(entry.kind, &entry.title, None);
        entry.id = if contents.get(&plain).is_some_and(|sigs| sigs.len() > 1) {
            content_id(&**entry)
        } else {
            plain
        };
    }
}

fn finish(entries: Vec<Entry>) -> Result<Preview, Error> {
    let mut seen_content = BTreeSet::new();
    let mut seen_ids = BTreeSet::new();
    let mut out = Vec::with_capacity(entries.len());
    for mut entry in entries {
        let sig = content_sig(entry.kind, &entry.title, &entry.body);
        if !seen_content.insert(sig.clone()) {
            continue;
        }
        if !seen_ids.insert(entry.id.clone()) {
            let short = &sig[..6];
            let disambiguated = slug_id(entry.kind, &entry.title, Some(short));
            if seen_ids.insert(disambiguated.clone()) {
                entry.id = disambiguated;
            } else {
                let mut n = 2usize;
                loop {
                    let cand = slug_id(entry.kind, &entry.title, Some(&format!("{short}-{n}")));
                    if seen_ids.insert(cand.clone()) {
                        entry.id = cand;
                        break;
                    }
                    n += 1;
                }
            }
        }
        out.push(entry);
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
    })
}

/// Importa só as notas marcadas. A mesma origem e o mesmo texto geram a mesma identidade.
///
/// # Errors
/// Recusa alteração após a prévia, seleção inválida ou conflito de gravação.
pub fn import(
    store: &Store,
    preview: Preview,
    digest: &str,
    selected: Vec<String>,
) -> Result<(String, usize), Error> {
    let mut ids: BTreeSet<_> = selected.into_iter().collect();
    if preview.digest != digest || ids.is_empty() {
        return Err(Error::Invalid);
    }
    // O mesmo conteúdo já presente, com qualquer identidade, conta como importado.
    let present: BTreeSet<String> = store
        .current_notes()?
        .iter()
        .map(|note| content_sig(note.kind, &note.title, &note.body))
        .collect();
    let mut taken = BTreeSet::new();
    let mut add = Vec::new();
    for mut entry in preview.entries {
        if !ids.remove(&entry.id)
            || present.contains(&content_sig(entry.kind, &entry.title, &entry.body))
            || imported_before(store, &entry.legacy_id)?
        {
            continue;
        }
        let Some(id) = free_id(store, &entry, &taken)? else {
            continue;
        };
        taken.insert(id.clone());
        entry.id = id;
        add.push(entry);
    }
    if !ids.is_empty() {
        return Err(Error::Invalid);
    }
    if add.is_empty() {
        return Ok((String::new(), 0));
    }
    let batch = hangar_core::ids::random_hex(16);
    let drafts: Vec<Draft> = add
        .into_iter()
        .map(|entry| Draft {
            id: Some(entry.id),
            title: entry.title,
            body: entry.body,
            kind: entry.kind,
            evidence: Some(format!("Importação {batch}")),
            ..Draft::default()
        })
        .collect();
    let saved = store.import_batch(&batch, drafts)?;
    let versions: Vec<(String, u64)> = saved.into_iter().map(|n| (n.id, n.revision)).collect();
    let file = store.runtime_path(&format!("import-{batch}.json"))?;
    let data = serde_json::to_vec(&versions).map_err(|_| Error::Unavailable)?;
    if let Err(e) = atomic_write(&file, &data) {
        store.undo_import(&batch, &versions)?;
        return Err(e.into());
    }
    Ok((batch, versions.len()))
}

fn imported_before(store: &Store, legacy_id: &str) -> Result<bool, Error> {
    if legacy_id.is_empty() {
        return Ok(false);
    }
    if store.is_deleted(legacy_id)? {
        return Ok(true);
    }
    match store.get(legacy_id) {
        Ok(_) => Ok(true),
        Err(Error::NotFound) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Escolhe onde gravar a entrada. `None` quando ela já foi importada (mesmo editada depois) ou
/// quando a exclusão do mesmo ID deve prevalecer. O nome legível ocupado por outro conteúdo
/// cede lugar ao sufixo do conteúdo, em vez de descartar a nota.
fn free_id(
    store: &Store,
    entry: &Entry,
    taken: &BTreeSet<String>,
) -> Result<Option<String>, Error> {
    let mut candidates = vec![entry.id.clone()];
    for id in [slug_id(entry.kind, &entry.title, None), content_id(entry)] {
        if !candidates.contains(&id) {
            candidates.push(id);
        }
    }
    let mut free = None;
    for id in candidates {
        if store.is_deleted(&id)? {
            if id == entry.id {
                return Ok(None);
            }
            continue;
        }
        match store.history(&id) {
            Ok(versions) => {
                if versions.iter().any(|note| {
                    note.kind == entry.kind && note.title == entry.title && note.body == entry.body
                }) {
                    return Ok(None);
                }
            }
            Err(Error::NotFound) => {
                if free.is_none() && !taken.contains(&id) {
                    free = Some(id);
                }
            }
            Err(e) => return Err(e),
        }
    }
    free.map(Some).ok_or(Error::Conflict)
}

/// Desfaz o lote inteiro apenas se nenhuma nota tiver sido editada.
///
/// # Errors
/// Retorna conflito se as revisões divergirem.
pub fn undo(store: &Store, batch: &str) -> Result<(), Error> {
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
    store.undo_import(batch, &versions)
}

/// Exporta as notas vigentes em Markdown no formato OKF v0.2.
///
/// # Errors
/// Falhas de leitura impedem a exportação para evitar uma cópia incompleta.
pub fn export(store: &Store) -> Result<String, Error> {
    let mut docs = Vec::new();
    for note in store.current_notes()? {
        docs.push(okf::render_note(&note)?);
    }
    Ok(docs.join(BREAK))
}

#[cfg(test)]
mod tests {
    use super::*;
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
