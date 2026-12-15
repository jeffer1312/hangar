//! Ferramentas dos agentes nas camadas Pessoal e Conhecimento: o ID qualificado
//! (`pessoal:decisions/x`) escolhe o store, e as respostas devolvem IDs qualificados.
use std::path::Path;

use hangar_memory::layer::{self, Layer};
use hangar_memory::store::{Draft, Kind, Store};
use serde_json::{Value, json};

use super::{Action, Error, SaveInput};

const RELATED: usize = 5;

/// Camada que a ação alcança. Busca e abertura ficam com o projeto; as demais ações sem ID de
/// camada também.
pub(super) fn target(action: &Action) -> Result<Layer, Error> {
    Ok(match action {
        Action::Read { id } | Action::History { id } | Action::Forget { id, .. } => layer::split(id).0,
        Action::Save { note } => {
            let declared = match note.layer.as_deref() {
                None => None,
                Some(name) => Some(Layer::parse(name).ok_or(Error::Invalid)?),
            };
            let by_id = note.id.as_deref().map(|id| layer::split(id).0);
            let chosen = match (by_id, declared) {
                (Some(a), Some(b)) if a != b => return Err(Error::Invalid),
                (Some(a), _) => a,
                (None, Some(b)) => b,
                (None, None) => Layer::Project,
            };
            if note.topic.is_some() && (chosen != Layer::Knowledge || note.id.is_some()) {
                return Err(Error::Invalid);
            }
            if chosen == Layer::Knowledge
                && note.id.is_none()
                && !note.topic.as_deref().is_some_and(layer::valid_topic)
            {
                return Err(Error::Invalid);
            }
            chosen
        }
        _ => Layer::Project,
    })
}

/// Executa leitura, histórico, gravação ou exclusão no store da camada.
pub(super) fn execute(store: &Store, which: Layer, action: Action, agent: bool) -> Result<Value, Error> {
    let local = |id: &str| -> Result<String, Error> {
        match layer::split(id) {
            (found, local) if found == which => Ok(local.to_owned()),
            _ => Err(Error::Invalid),
        }
    };
    let mut result = match action {
        Action::Read { id } => json!({"note": store.read_hit(&local(&id)?)?}),
        Action::History { id } => json!({"notes": store.history(&local(&id)?)?}),
        Action::Forget { id, expected_revision, confirm: true } => {
            store.delete(&local(&id)?, expected_revision)?;
            json!({"deleted": true, "id": id})
        }
        Action::Save { mut note } => {
            note.id = note.id.as_deref().map(local).transpose()?;
            let draft = match (&note.id, note.topic.take()) {
                (Some(_), _) if agent => edit_draft(store, note)?,
                (None, Some(topic)) => {
                    let id = store.allocate_id_in(&topic, &note.title)?;
                    let mut draft = note.into_draft();
                    draft.id = Some(id);
                    draft
                }
                _ => note.into_draft(),
            };
            json!({"note": store.save(draft)?})
        }
        _ => return Err(Error::Invalid),
    };
    qualify_response(&mut result, which);
    Ok(result)
}

/// Edição de agente: preserva a fixação e a evidência de resumo da revisão atual.
pub(super) fn edit_draft(store: &Store, note: SaveInput) -> Result<Draft, Error> {
    let id = note.id.as_deref().ok_or(Error::Invalid)?;
    let existing = store.read_hit(id)?;
    if existing.note.revision != note.expected_revision {
        return Err(Error::Conflict);
    }
    let evidence = if existing.note.kind == Kind::Summary {
        existing.note.evidence
    } else {
        note.evidence.or(existing.note.evidence)
    };
    Ok(Draft {
        id: note.id,
        expected_revision: note.expected_revision,
        title: note.title,
        body: note.body,
        kind: note.kind.unwrap_or(existing.note.kind),
        evidence,
        pinned: existing.note.pinned,
        validity: note.validity.unwrap_or(existing.note.validity),
    })
}

/// Qualifica `note.id`, `notes[].id` e os links que apontam para o mesmo store.
pub(super) fn qualify_response(result: &mut Value, which: Layer) {
    if let Some(note) = result.get_mut("note") {
        qualify_hit(note, which);
    }
    if let Some(notes) = result.get_mut("notes").and_then(Value::as_array_mut) {
        for note in notes {
            qualify_hit(note, which);
        }
    }
}

fn qualify_hit(hit: &mut Value, which: Layer) {
    let qualify = |value: &mut Value| {
        if let Some(id) = value.as_str()
            && layer::split(id).0 == Layer::Project
        {
            *value = json!(layer::qualify(which, id));
        }
    };
    if let Some(id) = hit.get_mut("id") {
        qualify(id);
    }
    for field in ["links", "backlinks"] {
        if let Some(list) = hit.get_mut(field).and_then(Value::as_array_mut) {
            list.iter_mut().for_each(qualify);
        }
    }
    for field in ["relations", "incoming_relations"] {
        if let Some(list) = hit.get_mut(field).and_then(Value::as_array_mut) {
            for relation in list {
                if let Some(id) = relation.get_mut("id") {
                    qualify(id);
                }
            }
        }
    }
    hit["layer"] = json!(match which {
        Layer::Project => "projeto",
        other => other.prefix(),
    });
}

/// Acrescenta à busca do agente os acertos das camadas, depois dos do projeto.
pub(super) fn append_search(root: &Path, query: &str, limit: usize, result: &mut Value) -> Result<(), Error> {
    let notes = result["notes"].as_array_mut().ok_or(Error::Unavailable)?;
    for note in notes.iter_mut() {
        note["layer"] = json!("projeto");
    }
    for which in Layer::EXTRA {
        let store = layer::open(root, which)?;
        if !store.path().is_dir() {
            continue;
        }
        for hit in store.search_hits(query, limit)? {
            let mut value = serde_json::to_value(hit).map_err(|_| Error::Unavailable)?;
            qualify_hit(&mut value, which);
            notes.push(value);
        }
    }
    Ok(())
}

/// Notas parecidas nas três camadas para o agente ligar à que acabou de gravar.
pub(super) fn attach_related(root: &Path, project: &Store, saved: Layer, result: &mut Value) -> Result<(), Error> {
    let Some(note) = result.get("note") else { return Ok(()) };
    let (Some(id), Some(title)) = (note["id"].as_str(), note["title"].as_str()) else {
        return Ok(());
    };
    let (_, from) = layer::split(id);
    let (from, query) = (from.to_owned(), title.to_owned());
    let mut related = Vec::new();
    let mut add = |store: &Store, which: Layer| -> Result<(), Error> {
        if !store.path().is_dir() {
            return Ok(());
        }
        for hit in store.search_hits(&query, RELATED + 1)? {
            let target = layer::qualify(which, &hit.note.id);
            if which == saved && hit.note.id == from {
                continue;
            }
            let link = link_path(saved, &from, which, &hit.note.id);
            related.push(json!({"id": target, "title": hit.note.title, "layer": which.prefix(), "link": link}));
        }
        Ok(())
    };
    add(project, Layer::Project)?;
    for which in Layer::EXTRA {
        add(&layer::open(root, which)?, which)?;
    }
    related.truncate(RELATED);
    result["related"] = Value::Array(related);
    Ok(())
}

/// Caminho relativo OKF da nota gravada até o alvo. Sem caminho estável (camada para projeto,
/// cuja pasta muda por máquina) não há link, só o ID.
fn link_path(from_layer: Layer, from: &str, to_layer: Layer, to: &str) -> Option<String> {
    if from_layer == to_layer {
        return Some(hangar_memory::store::relative_link(from, to));
    }
    let dir = to_layer.dir()?;
    let depth = from.matches('/').count() + 1;
    Some(format!("{}{dir}/{to}.md", "../".repeat(depth)))
}
