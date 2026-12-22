//! Notas de um lugar da memória pela página do dono, sem sessão: um projeto desta máquina pelo id
//! ou as camadas Pessoal e Conhecimento. Agente continua preso à própria vida e ao próprio projeto.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use hangar_core::http::json_response;
use hangar_memory::layer::{self, Layer};
use hangar_memory::store::{self, Draft, Kind, Order, Store};
use hangar_memory::team::Draft as TeamDraft;
use hangar_memory::{Error, portable, project, settings, usage};
use serde::Deserialize;
use serde_json::{Value, json};

use super::team::{self, ShareError};
use super::{Action, SaveInput, denied, embedding, failure, layers, replication};
use crate::mcp::identity;
use crate::routes::AppState;

pub(super) const PATH: &str = "/api/memory/place";

const DRAFT_EXISTS: &str = "memory_team_draft_exists";
// Uma busca devolve no máximo isto; a listagem com texto pagina dentro desse teto.
const SEARCH_MAX: usize = 100;

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Sort {
    #[default]
    Recent,
    Used,
    Never,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum PlaceRequest {
    List {
        #[serde(default)]
        sort: Sort,
        kind: Option<Kind>,
        #[serde(default)]
        query: String,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    Search {
        #[serde(default)]
        query: String,
        limit: Option<usize>,
    },
    Read {
        id: String,
    },
    History {
        id: String,
    },
    Save {
        note: SaveInput,
    },
    Forget {
        id: String,
        expected_revision: u64,
        #[serde(default)]
        confirm: bool,
    },
    Pin {
        id: String,
        pinned: bool,
        expected_revision: u64,
    },
    Pause {
        paused: bool,
    },
    Export,
    Preview {
        markdown: Option<String>,
        okf_base64: Option<String>,
        claude_project: Option<String>,
        topic: Option<String>,
    },
    Import {
        markdown: Option<String>,
        okf_base64: Option<String>,
        claude_project: Option<String>,
        topic: Option<String>,
        digest: String,
        selected: Vec<String>,
    },
    UndoImport {
        batch: String,
    },
    Share {
        id: String,
        #[serde(default)]
        replace: bool,
    },
    Sync {
        command: replication::Command,
    },
}

#[derive(Clone)]
enum Place {
    Project(String),
    Layer(Layer),
}

impl Place {
    fn parse(raw: &str) -> Result<Self, Error> {
        if let Some(id) = raw.strip_prefix("projeto:") {
            // O id de uma camada tem o mesmo formato: pelo prefixo de projeto, ela não abre.
            if !team::valid_id(id) || Layer::from_id(id).is_some() {
                return Err(Error::UnknownProject);
            }
            return Ok(Self::Project(id.to_owned()));
        }
        match Layer::parse(raw) {
            Some(Layer::Project) | None => Err(Error::Invalid),
            Some(which) => Ok(Self::Layer(which)),
        }
    }

    fn layer(&self) -> Layer {
        match self {
            Self::Project(_) => Layer::Project,
            Self::Layer(which) => *which,
        }
    }

    /// O id do lugar no uso e nas últimas ações: o do projeto ou o fixo da camada.
    fn key(&self) -> String {
        match self {
            Self::Project(id) => id.clone(),
            Self::Layer(which) => which.id().unwrap_or_default(),
        }
    }

    /// O id local de um id recebido; numa camada ele vem qualificado (`pessoal:x`), como as
    /// respostas o devolvem.
    fn local<'a>(&self, id: &'a str) -> Result<&'a str, Error> {
        match layer::split(id) {
            (found, local) if found == self.layer() => Ok(local),
            _ => Err(Error::Invalid),
        }
    }
}

/// `POST /api/memory/place`: só do dono, por lugar e sem sessão.
pub(super) async fn route(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    if identity::presented(&parts.headers) {
        return denied();
    }
    let owner_device = replication::owner_device(&st, &parts);
    let Ok(bytes) = to_bytes(body, 4 * 1024 * 1024).await else {
        return failure(Error::Invalid);
    };
    let Ok(input) = serde_json::from_slice::<serde_json::Map<String, Value>>(&bytes) else {
        return failure(Error::Invalid);
    };
    handle(st, input, owner_device, chrono::Utc::now().timestamp()).await
}

/// O pedido do dono, com a identidade já conferida; o relógio vem de quem chama.
pub(super) async fn handle(
    st: Arc<AppState>,
    mut input: serde_json::Map<String, Value>,
    owner_device: bool,
    now: i64,
) -> Response {
    let Some(Value::String(raw)) = input.remove("place") else {
        return failure(Error::Invalid);
    };
    let Ok(request) = serde_json::from_value::<PlaceRequest>(Value::Object(input)) else {
        return failure(Error::Invalid);
    };
    // Equipe e sincronização são da máquina, como no caminho com sessão.
    if matches!(request, PlaceRequest::Share { .. } | PlaceRequest::Sync { .. }) && !owner_device {
        return denied();
    }
    let place = match Place::parse(&raw) {
        Ok(place) => place,
        Err(error) => return failure(error),
    };
    match execute(st, place, request, now).await {
        Ok(value) => json_response(StatusCode::OK, value),
        Err(ShareError::Memory(error)) => failure(error),
        Err(ShareError::DraftExists) => json_response(
            StatusCode::CONFLICT,
            json!({"code": DRAFT_EXISTS, "detail": {"code": DRAFT_EXISTS}}),
        ),
    }
}

async fn execute(st: Arc<AppState>, place: Place, request: PlaceRequest, now: i64) -> Result<Value, ShareError> {
    let cfg = settings::read(&st.hangar_dir)?;
    if !cfg.enabled {
        return Err(Error::Disabled.into());
    }
    let generation = cfg.generation;
    if let PlaceRequest::Share { id, replace } = request {
        let Place::Project(project) = place.clone() else {
            return Err(Error::Invalid.into());
        };
        let dir = st.hangar_dir.clone();
        let (draft, source) = tokio::task::spawn_blocking(move || {
            settings::with_enabled(&dir, generation, |root| {
                let note = open(root, &place)?.get(place.local(&id)?)?;
                let source = evidence_provider(note.evidence.as_deref());
                let draft = TeamDraft {
                    id: None,
                    expected_revision: 0,
                    title: note.title,
                    body: note.body,
                    rationale: String::new(),
                    applies_to: String::new(),
                };
                Ok((draft, source))
            })
        })
        .await
        .map_err(|_| Error::Unavailable)??;
        return team::share_draft(&st, &project, draft, source.as_deref(), replace).await;
    }
    // A pausa devolve o status da busca por significado, como no caminho com sessão.
    let available = matches!(request, PlaceRequest::Pause { .. }) && embedding::available(&st).await;
    let state = st.clone();
    let (value, event) = tokio::task::spawn_blocking(move || {
        let home = state.accounts.env.home.clone();
        settings::with_enabled(&state.hangar_dir, generation, |root| {
            let store = open(root, &place)?;
            let mut job = Job {
                st: &state,
                root,
                home: &home,
                place: &place,
                store: &store,
                generation,
                now,
                available,
                pending: None,
            };
            let value = job.run(request)?;
            Ok((value, job.event()))
        })
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    // Esperado, não solto: a próxima leitura das últimas ações já mostra a ação do dono.
    if let Some(event) = event {
        super::usage::record(&st, event).await;
    }
    Ok(value)
}

/// O agente que escreveu a nota, quando ela veio do resumo de uma conversa (`{provider,
/// conversation}`); nota do dono, importada ou de texto livre fica como "você preparou".
fn evidence_provider(evidence: Option<&str>) -> Option<String> {
    let value: Value = serde_json::from_str(evidence?.trim()).ok()?;
    value["conversation"].as_str()?;
    let provider = value["provider"].as_str()?.trim();
    (!provider.is_empty()).then(|| provider.to_owned())
}

/// O store do lugar, já sob a trava da memória. Projeto só abre se está na lista desta máquina
/// e a pasta dele existe.
fn open(root: &Path, place: &Place) -> Result<Store, Error> {
    let id = match place {
        Place::Layer(which) => return layer::open(root, *which),
        Place::Project(id) => id,
    };
    if !project::list_projects(root)?.iter().any(|info| &info.id == id) {
        return Err(Error::UnknownProject);
    }
    let private = settings::private_root(root)?;
    let path = project::project_dir(root, id, None)?;
    if private.is_symlink() || path.is_symlink() || !path.is_dir() {
        return Err(Error::UnknownProject);
    }
    project::open_store(root, id, None)
}

struct Job<'a> {
    st: &'a Arc<AppState>,
    root: &'a Path,
    home: &'a Path,
    place: &'a Place,
    store: &'a Store,
    generation: u64,
    now: i64,
    available: bool,
    /// A ação do dono que entra nas últimas ações, gravada depois de soltar a trava.
    pending: Option<usage::Event>,
}

impl Job<'_> {
    fn run(&mut self, request: PlaceRequest) -> Result<Value, Error> {
        let which = self.place.layer();
        Ok(match request {
            PlaceRequest::List { sort, kind, query, offset, limit } => self.list(sort, kind, &query, offset, limit)?,
            PlaceRequest::Search { query, limit } => {
                let clamped = limit.unwrap_or(10).clamp(1, store::PAGE_MAX);
                let local = self.store.search_local_bounded(&query, clamped, clamped)?;
                let mut result = embedding::local_results(local, &query, limit);
                self.finish_notes(&mut result, None)?;
                result
            }
            PlaceRequest::Read { id } => self.read(id)?,
            PlaceRequest::History { id } => self.note_action(Action::History { id })?,
            PlaceRequest::Save { mut note } => {
                if self.place.layer() != Layer::Project && note.layer.is_none() {
                    note.layer = Some(which.name().to_owned());
                }
                let creating = note.id.is_none();
                let result = self.note_action(Action::Save { note })?;
                self.changed();
                if creating && let Some(id) = result["note"]["id"].as_str() {
                    let title = result["note"]["title"].as_str().map(str::to_owned);
                    self.record(usage::Action::Save, vec![layer::qualify(which, layer::split(id).1)], title, 1);
                }
                result
            }
            PlaceRequest::Forget { id, expected_revision, confirm } => {
                let local = self.place.local(&id)?;
                let title = self.store.get(local).ok().map(|note| note.title);
                let qualified = layer::qualify(which, local);
                let result = self.note_action(Action::Forget { id, expected_revision, confirm })?;
                // Sem confirmação é só a prévia: a nota continua, e o uso dela também.
                if confirm {
                    self.changed();
                    self.record(usage::Action::Forget, vec![qualified], title, 1);
                }
                result
            }
            PlaceRequest::Pin { id, pinned, expected_revision } => {
                let current = self.store.get(self.place.local(&id)?)?;
                if current.revision != expected_revision {
                    return Err(Error::Conflict);
                }
                let note = self.store.save(Draft {
                    id: Some(current.id),
                    expected_revision,
                    title: current.title,
                    body: current.body,
                    kind: current.kind,
                    evidence: current.evidence,
                    pinned,
                    validity: current.validity,
                })?;
                self.changed();
                let mut result = json!({"note": note});
                self.qualify(&mut result);
                result
            }
            PlaceRequest::Pause { paused } => {
                let Place::Project(id) = self.place else {
                    return Err(Error::Invalid);
                };
                settings::pause(self.root, id, paused)?;
                self.st.embeddings.changed();
                let mut result = json!({"paused": paused});
                embedding::attach_status(self.st, self.store, &mut result, self.available);
                result
            }
            PlaceRequest::Export => super::perform(self.store, Action::Export, self.home)?,
            PlaceRequest::Preview { markdown, okf_base64, claude_project, topic } => match self.place {
                Place::Project(_) if topic.is_none() => {
                    super::perform(self.store, Action::Preview { markdown, okf_base64, claude_project }, self.home)?
                }
                Place::Layer(which) if claude_project.is_none() => {
                    let data = super::preview(markdown, okf_base64, None, self.home)?;
                    json!(portable::for_layer(data, *which, topic.as_deref())?)
                }
                _ => return Err(Error::Invalid),
            },
            PlaceRequest::Import { markdown, okf_base64, claude_project, topic, digest, selected } => {
                let result = match self.place {
                    Place::Project(_) if topic.is_none() => super::perform(
                        self.store,
                        Action::Import { markdown, okf_base64, claude_project, digest, selected },
                        self.home,
                    )?,
                    Place::Layer(which) if claude_project.is_none() => {
                        let data = super::preview(markdown, okf_base64, None, self.home)?;
                        let data = portable::for_layer(data, *which, topic.as_deref())?;
                        let (batch, imported) = portable::import_layer(self.root, *which, data, &digest, selected)?;
                        json!({"batch": batch, "imported": imported})
                    }
                    _ => return Err(Error::Invalid),
                };
                let imported = result["imported"].as_u64().unwrap_or(0);
                if imported > 0 {
                    self.changed();
                    self.record(usage::Action::Import, Vec::new(), None, u32::try_from(imported).unwrap_or(u32::MAX));
                }
                result
            }
            PlaceRequest::UndoImport { batch } => {
                let (undone, left) = match self.place {
                    Place::Project(_) => (portable::undo(self.store, &batch)?, Vec::new()),
                    Place::Layer(which) => portable::undo_layer(self.root, *which, &batch)?,
                };
                self.changed();
                super::usage::forget(self.st, &self.place.key(), &undone);
                super::layers::undone_reply(&left)
            }
            PlaceRequest::Sync { command } => {
                // A sincronização das camadas nasce da sessão de um projeto, como no caminho com sessão.
                if !matches!(self.place, Place::Project(_)) {
                    return Err(Error::Invalid);
                }
                replication::manage(self.st, self.root, self.generation, self.store, command)?
            }
            PlaceRequest::Share { .. } => return Err(Error::Invalid),
        })
    }

    /// Leitura, histórico, gravação e exclusão pelos mesmos caminhos do dono com sessão.
    fn note_action(&self, action: Action) -> Result<Value, Error> {
        let which = self.place.layer();
        if layers::target(&action)? != which {
            return Err(Error::Invalid);
        }
        match which {
            Layer::Project => super::perform(self.store, action, self.home),
            _ => layers::execute(self.store, which, action, false),
        }
    }

    fn read(&self, id: String) -> Result<Value, Error> {
        let mut result = self.note_action(Action::Read { id })?;
        let shown = result["note"]["id"].as_str().ok_or(Error::Unavailable)?.to_owned();
        let local = layer::split(&shown).1;
        let file = self.store.note_path(local)?;
        let qualified = layer::qualify(self.place.layer(), local);
        let uses = self.uses(std::slice::from_ref(&qualified))?.remove(&qualified).unwrap_or_default();
        result["file"] = json!(file.to_string_lossy());
        result["uses"] = json!(uses);
        Ok(result)
    }

    fn list(&self, sort: Sort, kind: Option<Kind>, query: &str, offset: usize, limit: Option<usize>) -> Result<Value, Error> {
        let which = self.place.layer();
        // A ordem por uso já lê o uso de todas as notas; a página reaproveita a mesma leitura.
        let mut loaded = None;
        let reads = |ids: &[String]| -> Result<BTreeMap<String, u64>, Error> {
            let qualified: Vec<String> = ids.iter().map(|id| layer::qualify(which, id)).collect();
            let uses = self.uses(&qualified)?;
            let counts = uses.iter().map(|(id, uses)| (layer::split(id).1.to_owned(), uses.reads)).collect();
            loaded = Some(uses);
            Ok(counts)
        };
        let limit = limit.unwrap_or(store::PAGE_MAX);
        let searching = !query.trim().is_empty();
        let order = match sort {
            // Com texto, a ordem é a da relevância.
            Sort::Recent if searching => Order::Kept,
            Sort::Recent => Order::Recent,
            Sort::Used => Order::Used,
            Sort::Never => Order::Never,
        };
        let (page, mode, capped) = if searching {
            let local = self.store.search_local_bounded(query, SEARCH_MAX, SEARCH_MAX)?;
            let identifier = !local.hits.is_empty() && (local.identifier || local.hits[0].note.id == query.trim());
            // No teto, o total é só o dos acertos lidos: a tela avisa que pode haver mais.
            let capped = local.hits.len() >= SEARCH_MAX;
            let page = store::page(local.hits, kind, order, offset, limit, reads)?;
            (page, if identifier { "identifier" } else { "text" }, Some(capped))
        } else {
            (self.store.list(kind, order, offset, limit, reads)?, "text", None)
        };
        let mut result = json!({"notes": page.notes, "total": page.total, "search_mode": mode});
        if let Some(capped) = capped {
            result["total_capped"] = json!(capped);
        }
        let next = offset.saturating_add(result["notes"].as_array().map_or(0, Vec::len));
        if next < page.total {
            result["next_offset"] = json!(next);
        }
        self.finish_notes(&mut result, loaded)?;
        Ok(result)
    }

    /// Junta o uso de cada nota da lista, a pausa do projeto e os ids qualificados da camada.
    /// `loaded`: o uso já lido para ordenar, que cobre as notas da página.
    fn finish_notes(&self, result: &mut Value, loaded: Option<BTreeMap<String, usage::NoteUses>>) -> Result<(), Error> {
        let which = self.place.layer();
        let notes = result["notes"].as_array_mut().ok_or(Error::Unavailable)?;
        let ids: Vec<String> = notes
            .iter()
            .filter_map(|note| note["id"].as_str().map(|id| layer::qualify(which, id)))
            .collect();
        let uses = match loaded {
            Some(uses) => uses,
            None => self.uses(&ids)?,
        };
        for (note, id) in notes.iter_mut().zip(&ids) {
            let found = uses.get(id).cloned().unwrap_or_default();
            note["uses"] = json!({
                "reads": found.reads,
                "shown": found.shown,
                "last_at": found.last_at,
                "last_provider": found.last_provider,
            });
        }
        if let Place::Project(id) = self.place {
            result["paused"] = json!(settings::paused(self.root, id));
        }
        self.qualify(result);
        Ok(())
    }

    fn uses(&self, qualified: &[String]) -> Result<BTreeMap<String, usage::NoteUses>, Error> {
        usage::note_uses(self.root, &self.place.key(), qualified, self.now)
    }

    fn qualify(&self, result: &mut Value) {
        if let Place::Layer(which) = self.place {
            layers::qualify_response(result, *which);
        }
    }

    fn changed(&self) {
        self.st.embeddings.changed();
        self.st.memory_sync.wake.notify_one();
    }

    fn record(&mut self, action: usage::Action, note_ids: Vec<String>, label: Option<String>, hits: u32) {
        self.pending = Some(usage::Event {
            at: self.now,
            project: self.place.key(),
            provider: usage::OWNER.to_owned(),
            action,
            result: usage::Outcome::Hit,
            layer: self.place.layer(),
            note_ids,
            hits,
            label,
        });
    }

    fn event(self) -> Option<usage::Event> {
        self.pending
    }
}
