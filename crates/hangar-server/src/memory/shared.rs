//! Escolhas da memória que valem em todas as máquinas do dono: ligada, resumos, modelo, conta
//! reserva e busca por significado. A pasta das memórias é de cada máquina e não viaja.
//! Vence a mudança mais recente; o carimbo fica fora do `settings.json`, que a versão anterior
//! lê recusando campos desconhecidos.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::StatusCode,
    response::Response,
};
use hangar_core::fs::{atomic_write, read_replaced};
use hangar_core::http::json_response;
use hangar_memory::{Error, settings};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{AppState, Change, FallbackChange, failure, replication, summary};

pub(super) const PATH: &str = "/api/memory/settings/peer";
const FILE: &str = "settings-sync.json";

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
    stamp: i64,
    /// A máquina que fez a escolha: desempata duas escolhas feitas no mesmo milissegundo.
    #[serde(default)]
    origin: String,
    pushed: BTreeMap<String, i64>,
}

impl Stamp {
    fn version(&self) -> (i64, &str) {
        (self.stamp, &self.origin)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Shared {
    stamp: i64,
    origin: String,
    enabled: bool,
    summary: settings::SummaryMode,
    summary_model: Option<String>,
    summary_fallback: Option<settings::SummaryFallback>,
    semantic: bool,
    first_prompt: bool,
}

fn read(hangar_dir: &Path) -> Result<Stamp, Error> {
    let path = hangar_dir.join("memory").join(FILE);
    match read_replaced(&path) {
        Ok(data) => serde_json::from_slice(&data).map_err(|_| Error::Unavailable),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Stamp::default()),
        Err(e) => Err(e.into()),
    }
}

fn write(hangar_dir: &Path, value: &Stamp) -> Result<(), Error> {
    let dir = hangar_dir.join("memory");
    std::fs::create_dir_all(&dir)?;
    let data = serde_json::to_vec(value).map_err(|_| Error::Invalid)?;
    Ok(atomic_write(&dir.join(FILE), &data)?)
}

/// Marca uma escolha feita nesta máquina para ir às outras.
pub(super) fn changed(hangar_dir: &Path, machine: &str) -> Result<(), Error> {
    let previous = read(hangar_dir)?.stamp;
    let now = chrono::Utc::now().timestamp_millis();
    write(
        hangar_dir,
        &Stamp {
            stamp: now.max(previous.saturating_add(1)),
            origin: machine.to_owned(),
            pushed: BTreeMap::new(),
        },
    )
}

/// Entrega a escolha mais recente às máquinas da frota que ainda não a confirmaram.
pub(super) async fn push(st: &AppState) -> Result<(), Error> {
    let mut stamp = read(&st.hangar_dir)?;
    if stamp.stamp == 0 {
        // Logo depois da atualização nenhuma máquina tem carimbo: a que tem a memória ligada
        // manda as escolhas dela sem esperar que o dono mude alguma.
        if !settings::read(&st.hangar_dir)?.enabled {
            return Ok(());
        }
        let _choices = st.memory_sync.choices.lock().await;
        if read(&st.hangar_dir)?.stamp == 0 {
            changed(&st.hangar_dir, &st.current_server_id())?;
        }
        stamp = read(&st.hangar_dir)?;
    }
    let (_, peers) = replication::fleet(st);
    let missing: Vec<_> = peers
        .into_iter()
        .filter(|peer| {
            stamp
                .pushed
                .get(peer)
                .is_none_or(|sent| *sent < stamp.stamp)
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let current = settings::read(&st.hangar_dir)?;
    let (semantic, first_prompt) = current.semantic_choice();
    let shared = Shared {
        stamp: stamp.stamp,
        origin: stamp.origin.clone(),
        enabled: current.enabled,
        summary: current.summary,
        summary_model: current.summary_model,
        summary_fallback: current.summary_fallback,
        semantic,
        first_prompt,
    };
    let mut delivered = false;
    for peer in missing {
        if replication::call::<serde_json::Value>(st, &peer, PATH, &shared)
            .await
            .is_ok()
        {
            stamp.pushed.insert(peer, shared.stamp);
            delivered = true;
        }
    }
    // Uma escolha mais nova pode ter chegado enquanto a entrega estava em andamento.
    let _choices = st.memory_sync.choices.lock().await;
    let now = read(&st.hangar_dir)?;
    if delivered && now.version() == stamp.version() {
        write(&st.hangar_dir, &stamp)?;
    }
    Ok(())
}

pub(super) async fn receive_route(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let shared = match replication::parse::<Shared>(req).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    match receive(&st, shared).await {
        Ok(applied) => json_response(StatusCode::OK, json!({ "applied": applied })),
        Err(error) => failure(error),
    }
}

/// Aplica a escolha de outra máquina quando ela é mais nova que a desta. Modo de resumo ou
/// reserva que depende de algo que esta máquina não tem (API, conta, CLI) fica como está aqui.
pub(super) async fn receive(st: &Arc<AppState>, shared: Shared) -> Result<bool, Error> {
    let _choices = st.memory_sync.choices.lock().await;
    let local = read(&st.hangar_dir)?;
    if (shared.stamp, shared.origin.as_str()) <= local.version() {
        return Ok(false);
    }
    let apis = summary::available_apis(st).await;
    let api_id = apis.dictation.as_ref().map(|(id, _)| id.clone());
    // A conta escolhida é desta máquina e não vale nas outras; a CLI precisa existir aqui.
    let summary = match &shared.summary {
        settings::SummaryMode::Account { .. } => false,
        settings::SummaryMode::Harness { provider } => apis.harness(provider),
        mode => apis.serves(mode, api_id.as_deref()),
    }
    .then(|| shared.summary.clone());
    let fallback = match shared.summary_fallback {
        None => Some(FallbackChange {
            provider: String::new(),
            model: None,
        }),
        Some(fb) if apis.harness(&fb.provider) => Some(FallbackChange {
            provider: fb.provider,
            model: fb.model,
        }),
        Some(_) => None,
    };
    // Ligar ou desligar vai sozinho: a gravação recusa trocar o estado e editar no mesmo pedido.
    if settings::read(&st.hangar_dir)?.enabled != shared.enabled {
        let toggle = Change {
            enabled: shared.enabled,
            summary: None,
            summary_model: None,
            summary_fallback: None,
            api_id: api_id.clone(),
            storage_dir: None,
            semantic: None,
            first_prompt: None,
        };
        super::apply_change(st, &apis, toggle).await?;
    }
    if shared.enabled {
        let change = Change {
            enabled: true,
            summary,
            summary_model: Some(shared.summary_model.unwrap_or_default()),
            summary_fallback: fallback,
            api_id,
            storage_dir: None,
            // A escolha fica guardada mesmo sem a chave aqui: a busca por significado começa
            // sozinha quando esta máquina tiver a chave do OpenRouter.
            semantic: Some(shared.semantic),
            first_prompt: Some(shared.first_prompt),
        };
        super::apply_change(st, &apis, change).await?;
    }
    let (_, peers) = replication::fleet(st);
    let pushed = peers.into_iter().map(|peer| (peer, shared.stamp)).collect();
    write(
        &st.hangar_dir,
        &Stamp {
            stamp: shared.stamp,
            origin: shared.origin,
            pushed,
        },
    )?;
    Ok(true)
}
