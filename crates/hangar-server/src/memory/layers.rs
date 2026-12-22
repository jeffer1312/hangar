//! Ferramentas dos agentes nas camadas Pessoal e Conhecimento: o ID qualificado
//! (`pessoal:decisions/x`) escolhe o store, e as respostas devolvem IDs qualificados. A rota do
//! dono importa nas camadas e desfaz o lote.
use std::path::Path;
use std::sync::Arc;

use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use hangar_core::http::json_response;
use hangar_memory::layer::{self, Layer};
use hangar_memory::portable;
use hangar_memory::store::{Draft, Kind, Store};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Action, Error, SaveInput, settings};
use crate::mcp::identity;
use crate::routes::AppState;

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
        Action::History { id } => json!(store.history_view(&local(&id)?)?),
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
pub(crate) fn qualify_response(result: &mut Value, which: Layer) {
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
    hit["layer"] = json!(which.name());
}

/// Acrescenta à busca do agente os acertos das camadas, depois dos do projeto e só no espaço que
/// eles deixaram: a resposta inteira respeita o `limit`, como a busca do primeiro pedido. A camada
/// que falha fica de fora, com aviso no log.
pub(crate) fn append_search(root: &Path, query: &str, limit: usize, result: &mut Value) -> Result<(), Error> {
    let notes = result["notes"].as_array_mut().ok_or(Error::Unavailable)?;
    for note in notes.iter_mut() {
        note["layer"] = json!(Layer::Project.name());
    }
    for (which, store) in layer::available(root) {
        let room = limit.saturating_sub(notes.len());
        if room == 0 {
            break;
        }
        let hits = layer::or_left_out(which, store.path(), store.search_hits(query, room));
        for hit in hits.unwrap_or_default() {
            let mut value = serde_json::to_value(hit).map_err(|_| Error::Unavailable)?;
            qualify_hit(&mut value, which);
            notes.push(value);
        }
    }
    Ok(())
}

/// Notas parecidas nas três camadas para o agente ligar à que acabou de gravar. A nota já está
/// gravada: falha ao ler o projeto deixa a lista vazia, e a de uma camada tira só ela.
pub(super) fn attach_related(root: &Path, project: &Store, saved: Layer, result: &mut Value) {
    if related(root, project, saved, result).is_err() {
        result["related"] = json!([]);
    }
}

fn related(root: &Path, project: &Store, saved: Layer, result: &mut Value) -> Result<(), Error> {
    let Some(note) = result.get("note") else { return Ok(()) };
    let (Some(id), Some(title)) = (note["id"].as_str(), note["title"].as_str()) else {
        return Ok(());
    };
    let (_, from) = layer::split(id);
    let (from, query) = (from.to_owned(), title.to_owned());
    let mut related = Vec::new();
    let mut add = |store: &Store, which: Layer| -> Result<(), Error> {
        for hit in store.search_hits(&query, RELATED + 1)? {
            let target = layer::qualify(which, &hit.note.id);
            if which == saved && hit.note.id == from {
                continue;
            }
            let link = hangar_memory::layer::link(saved, &from, which, &hit.note.id);
            related.push(json!({"id": target, "title": hit.note.title, "layer": which.name(), "link": link}));
        }
        Ok(())
    };
    add(project, Layer::Project)?;
    for (which, store) in layer::available(root) {
        layer::or_left_out(which, store.path(), add(&store, which));
    }
    related.truncate(RELATED);
    result["related"] = Value::Array(related);
    Ok(())
}

/// Pedido do dono para importar numa camada (o ai-memory exporta em OKF) ou desfazer o lote.
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum LayerRequest {
    Preview {
        layer: String,
        topic: Option<String>,
        markdown: Option<String>,
        okf_base64: Option<String>,
    },
    Import {
        layer: String,
        topic: Option<String>,
        markdown: Option<String>,
        okf_base64: Option<String>,
        digest: String,
        selected: Vec<String>,
    },
    Undo {
        layer: String,
        batch: String,
    },
}

/// `POST /api/memory/layer`: só do dono; o agente grava nas camadas pelo `memory_save`.
pub(super) async fn route(State(st): State<Arc<AppState>>, req: Request) -> Response {
    if identity::presented(req.headers()) {
        return super::denied();
    }
    let Ok(raw) = to_bytes(req.into_body(), 4 * 1024 * 1024).await else {
        return super::failure(Error::Invalid);
    };
    let Ok(request) = serde_json::from_slice::<LayerRequest>(&raw) else {
        return super::failure(Error::Invalid);
    };
    let state = st.clone();
    let home = st.accounts.env.home.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let cfg = settings::read(&state.hangar_dir)?;
        if !cfg.enabled {
            return Err(Error::Disabled);
        }
        settings::with_enabled(&state.hangar_dir, cfg.generation, |root| layer_action(&state, root, &home, request))
    })
    .await;
    match outcome {
        Ok(Ok(value)) => {
            if value["imported"].as_u64().is_some_and(|n| n > 0) || value["undone"] == true {
                st.embeddings.changed();
                st.memory_sync.wake.notify_one();
            }
            json_response(StatusCode::OK, value)
        }
        Ok(Err(e)) => super::failure(e),
        Err(_) => super::failure(Error::Unavailable),
    }
}

/// A resposta do desfazer; `not_restored` só vai quando alguma cópia não voltou ao projeto.
pub(super) fn undone_reply(left: &[String]) -> Value {
    if left.is_empty() { json!({"undone": true}) } else { json!({"undone": true, "not_restored": left}) }
}

fn layer_action(st: &AppState, root: &Path, home: &Path, request: LayerRequest) -> Result<Value, Error> {
    let target = |name: &str| match Layer::parse(name) {
        Some(Layer::Project) | None => Err(Error::Invalid),
        Some(layer) => Ok(layer),
    };
    Ok(match request {
        LayerRequest::Preview { layer, topic, markdown, okf_base64 } => {
            let data = super::preview(markdown, okf_base64, None, home)?;
            json!(portable::for_layer(data, target(&layer)?, topic.as_deref())?)
        }
        LayerRequest::Import { layer, topic, markdown, okf_base64, digest, selected } => {
            let which = target(&layer)?;
            let data = super::preview(markdown, okf_base64, None, home)?;
            let data = portable::for_layer(data, which, topic.as_deref())?;
            let (batch, imported) = portable::import_layer(root, which, data, &digest, selected)?;
            json!({"batch":batch,"imported":imported})
        }
        LayerRequest::Undo { layer, batch } => {
            let which = target(&layer)?;
            let (undone, left) = portable::undo_layer(root, which, &batch)?;
            super::usage::forget(st, &which.id().unwrap_or_default(), &undone);
            undone_reply(&left)
        }
    })
}
