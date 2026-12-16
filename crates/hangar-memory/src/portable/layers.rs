//! Importação para as camadas Pessoal e Conhecimento, e a troca da cópia que uma importação
//! anterior deixou no projeto.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use hangar_core::fs::atomic_write;
use serde::{Deserialize, Serialize};

use super::{Entry, Preview, assign_ids, content_sig, finish, import, relink, undo};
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
/// [Error::Invalid] para o projeto; demais como em [import].
pub fn import_layer(
    memory_root: &Path,
    layer: Layer,
    preview: Preview,
    digest: &str,
    selected: Vec<String>,
) -> Result<(String, usize), Error> {
    import(&layer::open(memory_root, layer)?, preview, digest, selected)
}

/// Desfaz o lote da camada e devolve ao projeto as cópias que ele tinha trocado. Cópia editada
/// depois da troca fica como está: quem a editou já decidiu o que fazer com ela.
///
/// # Errors
/// Como em [undo]; falha ao devolver uma cópia interrompe e pode ser repetida.
pub fn undo_layer(memory_root: &Path, layer: Layer, batch: &str) -> Result<Vec<String>, Error> {
    let store = layer::open(memory_root, layer)?;
    let undone = undo(&store, batch)?;
    let file = store.runtime_path(&receipt(batch))?;
    if file.is_symlink() {
        return Err(Error::Invalid);
    }
    let copies: Vec<Replaced> = match fs::read(&file) {
        Ok(data) => serde_json::from_slice(&data).map_err(|_| Error::Unavailable)?,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(undone),
        Err(err) => return Err(err.into()),
    };
    for copy in copies {
        restore(memory_root, &copy)?;
    }
    Ok(undone)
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
        .history(&copy.id)?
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
