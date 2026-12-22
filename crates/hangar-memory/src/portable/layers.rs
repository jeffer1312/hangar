//! Importação para as camadas Pessoal e Conhecimento, e a troca da cópia que uma importação
//! anterior deixou no projeto.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use hangar_core::fs::atomic_write;
use serde::{Deserialize, Serialize};

use super::{Entry, Imported, Preview, assign_ids, content_sig, finish, import_notes, relink, undo};
use crate::layer::{self, Layer};
use crate::store::{Draft, Store, Validity};
use crate::{Error, project};

/// Tema do Conhecimento que não veio de uma pasta de linguagem ou ferramenta.
pub(super) const GENERAL: &str = "geral";

/// Cópia de projeto trocada pela nota da camada, para o desfazer devolvê-la.
#[derive(Deserialize, Serialize)]
struct Replaced {
    project: String,
    id: String,
    revision: u64,
}

/// Aponta a prévia para a camada. O Conhecimento exige tema e grava em `<tema>/`; a Pessoal usa
/// as categorias, como o projeto. Os links entre as notas da prévia seguem os IDs novos.
///
/// # Errors
/// [Error::Invalid] para o projeto, tema ausente ou inválido no Conhecimento e tema na Pessoal.
pub fn for_layer(preview: Preview, layer: Layer, topic: Option<&str>) -> Result<Preview, Error> {
    match (layer, topic) {
        (Layer::Personal, None) => Ok(preview),
        (Layer::Knowledge, Some(topic)) if layer::valid_topic(topic) => {
            in_topic(preview.entries, topic)
        }
        _ => Err(Error::Invalid),
    }
}

pub(super) fn in_topic(mut entries: Vec<Entry>, topic: &str) -> Result<Preview, Error> {
    let old: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
    for entry in &mut entries {
        entry.dir = Some(topic.to_owned());
    }
    assign_ids(&mut entries);
    let moved: BTreeMap<String, String> = old
        .iter()
        .zip(&entries)
        .map(|(from, entry)| (from.clone(), entry.id.clone()))
        .collect();
    // Os links foram escritos a partir do ID antigo; tema e categoria têm a mesma profundidade.
    for (entry, from) in entries.iter_mut().zip(old) {
        let id = std::mem::replace(&mut entry.id, from);
        entry.body = relink(entry, &moved);
        entry.id = id;
    }
    finish(entries)
}

/// Importa as notas marcadas na camada.
///
/// # Errors
/// [Error::Invalid] para o projeto; demais como em [import_notes].
pub fn import_layer(
    memory_root: &Path,
    layer: Layer,
    preview: Preview,
    digest: &str,
    selected: Vec<String>,
) -> Result<Imported, Error> {
    import_notes(&layer::open(memory_root, layer)?, preview, digest, selected)
}

/// Desfaz o lote da camada e devolve ao projeto as cópias que ele tinha trocado. Cópia editada
/// depois da troca fica como está: quem a editou já decidiu o que fazer com ela.
///
/// Devolve as notas tiradas da camada e as cópias que não voltaram: uma falha não segura as outras, e
/// repetir o pedido só mexe nas que faltam.
///
/// # Errors
/// Como em [undo]; recibo ilegível.
pub fn undo_layer(memory_root: &Path, layer: Layer, batch: &str) -> Result<(Vec<String>, Vec<String>), Error> {
    let store = layer::open(memory_root, layer)?;
    let undone = undo(&store, batch)?;
    let file = store.runtime_path(&receipt(batch))?;
    if file.is_symlink() {
        return Err(Error::Invalid);
    }
    let copies: Vec<Replaced> = match fs::read(&file) {
        Ok(data) => serde_json::from_slice(&data).map_err(|_| Error::Unavailable)?,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok((undone, Vec::new())),
        Err(err) => return Err(err.into()),
    };
    let mut left = Vec::new();
    for copy in copies {
        if let Err(err) = restore(memory_root, &copy) {
            // O erro de nota ilegível traz o id dela, que não vai ao diário.
            let reason = if matches!(err, Error::Unreadable(_)) { "nota ilegível".to_owned() } else { err.to_string() };
            tracing::warn!(code = "memory_undo_copy_left", project = %copy.project, reason, "a cópia de uma nota não voltou ao projeto; as outras seguem");
            left.push(copy.id);
        }
    }
    Ok((undone, left))
}

fn receipt(batch: &str) -> String {
    format!("supersede-{batch}.json")
}

fn restore(memory_root: &Path, copy: &Replaced) -> Result<(), Error> {
    let Some(store) = existing_project(memory_root, &copy.project)? else {
        return Ok(());
    };
    let current = match store.get(&copy.id) {
        Ok(note) => note,
        Err(Error::NotFound) => return Ok(()),
        Err(err) => return Err(err),
    };
    if current.revision != copy.revision || current.validity != Validity::Superseded {
        return Ok(());
    }
    let previous = store
        .history_view(&copy.id)?
        .notes
        .into_iter()
        .find(|note| note.revision + 1 == copy.revision)
        .ok_or(Error::Conflict)?;
    store.save(Draft {
        id: Some(copy.id.clone()),
        expected_revision: current.revision,
        title: previous.title,
        body: previous.body,
        kind: previous.kind,
        evidence: previous.evidence,
        pinned: previous.pinned,
        validity: previous.validity,
    })?;
    Ok(())
}

/// Store do projeto só se a pasta dele já existe: conferir cópias não cria projeto.
fn existing_project(memory_root: &Path, id: &str) -> Result<Option<Store>, Error> {
    if !project::project_dir(memory_root, id, None)?.is_dir() {
        return Ok(None);
    }
    project::open_store_with_label(memory_root, id, None).map(Some)
}

/// Marca como substituída a cópia que um lote anterior gravou no projeto de origem de cada
/// entrada, com link para a nota da camada. Guarda o recibo para o desfazer do lote.
///
/// # Errors
/// Falha de leitura ou gravação. O recibo é gravado antes das trocas, com a revisão que cada cópia
/// terá: o desfazer só devolve a que está nela e substituída, então a troca que não chegou a ser
/// gravada fica como está.
pub(super) fn supersede(
    memory_root: &Path,
    layer: Layer,
    batch: &str,
    origins: &[(String, &Entry)],
) -> Result<(), Error> {
    let target = layer::open(memory_root, layer)?;
    let placed: BTreeMap<String, String> = layer::current_notes(&target)?
        .into_iter()
        .map(|note| (content_sig(note.kind, &note.title, &note.body), note.id))
        .collect();
    let mut by_project: BTreeMap<&str, Vec<&Entry>> = BTreeMap::new();
    for (project, entry) in origins {
        by_project.entry(project.as_str()).or_default().push(entry);
    }
    let mut plans: Vec<(Store, Vec<Draft>)> = Vec::new();
    let mut planned = Vec::new();
    for (project, entries) in by_project {
        let Some(store) = existing_project(memory_root, project)? else {
            continue;
        };
        let notes = store.current_notes()?;
        // A mesma nota pode vir de duas fontes do projeto (duas contas do Claude): troca uma vez.
        let mut replaced = BTreeSet::new();
        let mut drafts = Vec::new();
        for entry in entries {
            let sig = content_sig(entry.kind, &entry.title, &entry.body);
            let Some(new_id) = placed.get(&sig) else {
                continue;
            };
            let Some(note) = notes.iter().find(|note| {
                content_sig(note.kind, &note.title, &note.body) == sig || note.id == entry.legacy_id
            }) else {
                continue;
            };
            if !replaced.insert(note.id.clone()) {
                continue;
            }
            let link = layer::link(Layer::Project, &note.id, layer, new_id).ok_or(Error::Invalid)?;
            drafts.push(Draft {
                id: Some(note.id.clone()),
                expected_revision: note.revision,
                title: note.title.clone(),
                body: format!(
                    "{}\n\nSubstituída por [{}]({link}), na camada {}.",
                    note.body,
                    entry.title,
                    layer.label()
                ),
                kind: note.kind,
                evidence: Some(format!("Movida para a camada {} ({batch})", layer.label())),
                pinned: note.pinned,
                validity: Validity::Superseded,
            });
            planned.push(Replaced {
                project: project.to_owned(),
                id: note.id.clone(),
                revision: note.revision + 1,
            });
        }
        if !drafts.is_empty() {
            plans.push((store, drafts));
        }
    }
    if planned.is_empty() {
        return Ok(());
    }
    let data = serde_json::to_vec(&planned).map_err(|_| Error::Unavailable)?;
    atomic_write(&target.runtime_path(&receipt(batch))?, &data)?;
    for (store, drafts) in plans {
        for draft in drafts {
            store.save(draft)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::preview;
    use super::*;

    #[test]
    fn undoing_a_layer_batch_goes_on_past_a_copy_that_fails_and_repeats_only_that_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(".hangar/memory");
        let preview = preview("# Papel\n\nPrograma em Rust.").unwrap();
        let entry = preview.entries[0].clone();
        let mut projects: Vec<(String, Store)> = ["alfa", "beta"]
            .map(|name| {
                let path = dir.path().join(name);
                fs::create_dir_all(&path).unwrap();
                let id = project::resolve(&root, &path).unwrap();
                let store = project::open_store(&root, &id, Some(&path)).unwrap();
                store
                    .save(Draft {
                        id: Some("notes/papel".into()),
                        title: entry.title.clone(),
                        body: entry.body.clone(),
                        kind: entry.kind,
                        ..Draft::default()
                    })
                    .unwrap();
                (id, store)
            })
            .into();
        // As cópias voltam na ordem do id: a quebrada é a primeira.
        projects.sort_by(|a, b| a.0.cmp(&b.0));
        let digest = preview.digest.clone();
        let Imported { batch, imported, .. } =
            import_layer(&root, Layer::Personal, preview, &digest, vec![entry.id.clone()]).unwrap();
        assert_eq!(imported, 1);
        let origins: Vec<(String, &Entry)> = projects.iter().map(|(id, _)| (id.clone(), &entry)).collect();
        supersede(&root, Layer::Personal, &batch, &origins).unwrap();
        let validity = |n: usize| projects[n].1.get("notes/papel").unwrap().validity;
        assert_eq!([validity(0), validity(1)], [Validity::Superseded, Validity::Superseded]);

        let file = projects[0].1.path().join("notes/papel.md");
        let good = fs::read(&file).unwrap();
        fs::write(&file, b"\xff").unwrap();
        let (undone, left) = undo_layer(&root, Layer::Personal, &batch).unwrap();
        assert_eq!((undone.len(), left), (1, vec!["notes/papel".to_owned()]));
        assert_eq!(fs::read(&file).unwrap(), b"\xff");
        let other = projects[1].1.get("notes/papel").unwrap();
        assert_eq!(other.validity, Validity::Current);

        fs::write(&file, good).unwrap();
        assert!(undo_layer(&root, Layer::Personal, &batch).unwrap().1.is_empty());
        assert_eq!(validity(0), Validity::Current);
        assert_eq!(projects[1].1.get("notes/papel").unwrap().revision, other.revision);
    }
}
