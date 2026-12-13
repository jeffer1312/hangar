//! Importação por prévia. Os identificadores não dependem do caminho absoluto de origem.
mod archive;

use std::collections::BTreeSet;
use std::fs;

use hangar_core::fs::atomic_write;
use hangar_dream::secrets::scrub;
use serde::Serialize;

use crate::{
    Error, fingerprint,
    store::{Draft, Store},
};

const BREAK: &str = "\n\n<!-- hangar-note -->\n\n";
const DOCUMENT_LIMIT: usize = 64 * 1024;

#[derive(Serialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub body: String,
}

#[derive(Serialize)]
pub struct Preview {
    pub entries: Vec<Entry>,
    pub digest: String,
}

/// Prepara o Markdown sem escrever nada no projeto.
///
/// # Errors
/// Recusa documentos vazios ou maiores que o limite das notas.
pub fn preview(markdown: &str) -> Result<Preview, Error> {
    finish(decode(markdown, None)?)
}

/// Lê um pacote OKF 0.2 sem extrair os arquivos no sistema.
///
/// # Errors
/// Recusa arquivos de outra versão, caminhos inseguros ou conteúdo grande.
pub fn okf(bytes: &[u8]) -> Result<Preview, Error> {
    archive::parse(bytes)
}

fn decode(markdown: &str, name: Option<&str>) -> Result<Vec<Entry>, Error> {
    let clean = markdown.replace("\r\n", "\n");
    clean
        .split(BREAK)
        .map(|part| {
            let text = scrub(part.trim());
            let mut content = text.as_ref();
            let mut heading = None;
            if let Some((meta, body)) = content
                .strip_prefix("---\n")
                .and_then(|s| s.split_once("\n---\n"))
            {
                heading = meta
                    .lines()
                    .find_map(|line| line.strip_prefix("title:"))
                    .map(|s| s.trim().trim_matches(['"', '\'']));
                content = body.trim();
            }
            let (first, rest) = content.split_once('\n').unwrap_or((content, ""));
            let title = first
                .strip_prefix("# ")
                .or(heading)
                .unwrap_or_else(|| name.unwrap_or(first))
                .trim();
            let body = if first.starts_with("# ") && !rest.trim().is_empty() {
                rest.trim()
            } else {
                content
            };
            if title.is_empty()
                || title.len() > 512
                || body.is_empty()
                || body.len() > DOCUMENT_LIMIT
                || text.contains('\0')
            {
                return Err(Error::Invalid);
            }
            let id = fingerprint(
                format!("import\0{}\0{title}\0{body}", name.unwrap_or_default()).as_bytes(),
            );
            Ok(Entry {
                id,
                title: title.to_owned(),
                body: body.to_owned(),
            })
        })
        .collect()
}

fn finish(mut entries: Vec<Entry>) -> Result<Preview, Error> {
    let mut ids = BTreeSet::new();
    entries.retain(|e| ids.insert(e.id.clone()));
    if entries.is_empty()
        || entries.len() > 2048
        || entries.iter().any(|e| e.body.len() > DOCUMENT_LIMIT)
    {
        return Err(Error::Invalid);
    }
    let digest = fingerprint(&serde_json::to_vec(&entries).map_err(|_| Error::Invalid)?);
    Ok(Preview { entries, digest })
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
    let mut add = Vec::new();
    for entry in preview.entries {
        if !ids.remove(&entry.id) || store.is_deleted(&entry.id)? {
            continue;
        }
        match store.get(&entry.id) {
            Ok(_) => {}
            Err(Error::NotFound) => add.push(entry),
            Err(e) => return Err(e),
        }
    }
    if !ids.is_empty() {
        return Err(Error::Invalid);
    }
    if add.is_empty() {
        return Ok((String::new(), 0));
    }
    let batch = hangar_core::ids::random_hex(16);
    let mut versions = Vec::new();
    for entry in add {
        let saved = store.import_note(Draft {
            id: Some(entry.id),
            title: entry.title,
            body: entry.body,
            evidence: Some(format!("Importação {batch}")),
            ..Draft::default()
        });
        match saved {
            Ok(note) => versions.push((note.id, note.revision)),
            Err(e) => {
                store.undo_import(&batch, &versions)?;
                return Err(e);
            }
        }
    }
    let file = store.root.join(format!("import-{batch}.json"));
    let data = serde_json::to_vec(&versions).map_err(|_| Error::Unavailable)?;
    if let Err(e) = atomic_write(&file, &data) {
        store.undo_import(&batch, &versions)?;
        return Err(e.into());
    }
    Ok((batch, versions.len()))
}

/// Desfaz o lote inteiro apenas se nenhuma nota tiver sido editada.
///
/// # Errors
/// Retorna conflito se as revisões divergirem.
pub fn undo(store: &Store, batch: &str) -> Result<(), Error> {
    if batch.len() != 32 || !batch.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Invalid);
    }
    let file = store.root.join(format!("import-{batch}.json"));
    if file.is_symlink() {
        return Err(Error::Invalid);
    }
    let versions: Vec<(String, u64)> =
        serde_json::from_slice(&fs::read(file)?).map_err(|_| Error::Unavailable)?;
    store.undo_import(batch, &versions)
}

/// Exporta o texto das notas vigentes em um arquivo legível.
///
/// # Errors
/// Propaga falhas na leitura do projeto.
pub fn export(store: &Store) -> Result<String, Error> {
    Ok(store
        .current_notes()?
        .into_iter()
        .map(|n| format!("# {}\n\n{}", n.title, n.body))
        .collect::<Vec<_>>()
        .join(BREAK))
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
        assert_eq!(store.get(&first).unwrap().revision, 2);
        undo(&store, &batch).unwrap();
        assert!(store.current_notes().unwrap().is_empty());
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
        assert!(export(&store).unwrap().contains("Usar a mesma chave."));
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
            ("index.md", "---\nokf_version: \"0.2\"\n---\n# Índice"),
            ("notes/a.md", "# Primeira\n[Segunda](b.md)"),
            ("notes/b.md", "# Segunda\nO servidor mantém o estado."),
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

    #[test]
    fn okf_import_links_and_undo_are_limited_to_the_reviewed_batch() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path());
        assert!(okf(&bundle(true)).is_err());
        let preview = okf(&bundle(false)).unwrap();
        let digest = preview.digest.clone();
        let ids: Vec<_> = preview
            .entries
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        let (batch, total) = import(&store, preview, &digest, ids.clone()).unwrap();
        assert_eq!(total, 2);
        assert_eq!(store.get(&ids[0]).unwrap().links, vec![ids[1].clone()]);
        undo(&store, &batch).unwrap();
        assert!(store.current_notes().unwrap().is_empty());
    }
}
