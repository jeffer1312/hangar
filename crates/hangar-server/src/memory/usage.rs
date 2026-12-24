//! Registro do uso da memória pelos agentes, depois de a resposta estar decidida. Dono, resumo
//! e Sonho não passam por aqui.
use std::sync::Arc;

use hangar_memory::layer::{self, Layer};
use hangar_memory::usage::{self, Event, Outcome};
use serde_json::Value;

use super::{Action, MemoryState, Scope, layers};

/// O que a ação do agente vai registrar, tirado antes de a ação ser consumida.
pub(super) enum Plan {
    Read(String),
    Save(Layer),
    Forget(String),
    Brief,
}

impl Plan {
    pub(super) fn of(action: &Action) -> Option<Self> {
        Some(match action {
            Action::Read { id } => Plan::Read(id.clone()),
            Action::Save { .. } => Plan::Save(layers::target(action).ok()?),
            Action::Forget { id, .. } => Plan::Forget(id.clone()),
            Action::Brief => Plan::Brief,
            _ => return None,
        })
    }
}

fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

fn event(scope: &Scope, action: usage::Action, ids: Vec<String>, layer: Layer, label: Option<String>) -> Event {
    let hits = count(ids.len());
    let result = if hits == 0 { Outcome::Empty } else { Outcome::Hit };
    Event {
        at: chrono::Utc::now().timestamp(),
        project: scope.project.clone(),
        provider: scope.provider.clone(),
        action,
        result,
        layer,
        note_ids: ids,
        hits,
        label,
    }
}

fn first_layer(ids: &[String]) -> Layer {
    ids.first().map_or(Layer::Project, |id| layer::split(id).0)
}

/// Leitura, gravação, exclusão ou abertura que o agente concluiu.
pub(super) fn executed(scope: &Scope, plan: Plan, result: &Value, shown: &[(String, u64)]) -> Option<Event> {
    let note = &result["note"];
    let title = note["title"].as_str().map(str::to_owned);
    Some(match plan {
        // Índice e log do projeto não são notas.
        Plan::Read(id) => {
            let (which, local) = layer::split(&id);
            let local = local.trim().trim_end_matches(".md");
            if which == Layer::Project && (local == "index" || local == "log" || local.ends_with("/index")) {
                return None;
            }
            event(scope, usage::Action::Read, vec![id], which, title)
        }
        Plan::Save(which) => {
            let id = note["id"].as_str()?;
            let id = layer::qualify(which, layer::split(id).1);
            event(scope, usage::Action::Save, vec![id], which, title)
        }
        Plan::Forget(id) => {
            let which = layer::split(&id).0;
            event(scope, usage::Action::Forget, vec![id], which, None)
        }
        Plan::Brief => {
            let ids: Vec<String> = shown.iter().map(|(id, _)| id.clone()).collect();
            event(scope, usage::Action::Brief, ids, Layer::Project, None)
        }
    })
}

/// Busca do agente; a camada é a do primeiro acerto.
pub(super) fn search(scope: &Scope, query: &str, result: &Value) -> Event {
    let notes = result["notes"].as_array().map(Vec::as_slice).unwrap_or_default();
    let ids: Vec<String> = notes.iter().filter_map(|n| n["id"].as_str().map(str::to_owned)).collect();
    let which = notes
        .first()
        .and_then(|n| n["layer"].as_str())
        .and_then(Layer::parse)
        .unwrap_or(Layer::Project);
    event(scope, usage::Action::Search, ids, which, Some(query.to_owned()))
}

/// Consulta automática que chegou a buscar e não achou nada. O pedido da conversa nunca é guardado.
pub(super) fn recall_empty(scope: &Scope) -> Event {
    event(scope, usage::Action::Recall, Vec::new(), Layer::Project, None)
}

/// Consulta automática entregue: `hits` notas sugeridas, `read` as que foram inteiras no texto.
pub(super) fn recall_delivered(scope: &Scope, hits: &[String], read: Vec<String>) -> Event {
    let mut event = event(scope, usage::Action::Recall, read, first_layer(hits), None);
    event.result = Outcome::Hit;
    event.hits = count(hits.len());
    event
}

/// Grava fora do caminho do agente; a falha vai ao diário e não muda a resposta.
pub(super) fn spawn(st: &Arc<MemoryState>, event: Event) {
    let st = st.clone();
    tokio::task::spawn_blocking(move || {
        if usage::record(&st.hangar_dir.join("memory"), &event).is_err() {
            unrecorded(&st);
        }
    });
}

/// Grava e espera, para quem responde depois de a ação constar; a falha vai ao diário.
pub(super) async fn record(st: &Arc<MemoryState>, event: Event) {
    let root = st.hangar_dir.join("memory");
    let recorded = tokio::task::spawn_blocking(move || usage::record(&root, &event)).await;
    if !matches!(recorded, Ok(Ok(()))) {
        unrecorded(st);
    }
}

/// Apaga o uso das notas que saíram sem passar por [usage::record]; a falha vai ao diário e não
/// muda a resposta, porque a nota já saiu.
pub(super) fn forget(st: &MemoryState, place: &str, ids: &[String]) {
    if usage::forget_notes(&st.hangar_dir.join("memory"), place, ids).is_err() {
        unrecorded(st);
    }
}

pub(super) fn unrecorded(st: &MemoryState) {
    st.diag.report(
        "rust.memory_usage_unavailable",
        "",
        "memory_usage_unavailable",
        "uso da memória não registrado",
    );
}
