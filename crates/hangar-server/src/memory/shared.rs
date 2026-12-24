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

use super::{MemoryState, Change, FallbackChange, failure, replication, summary};

pub(super) const PATH: &str = "/api/memory/settings/peer";
const FILE: &str = "settings-sync.json";
/// O esforço da mesma versão, à parte: a versão anterior do Hangar recusa campo novo no de cima.
const EFFORT_FILE: &str = "settings-sync-effort.json";

/// Carimbo da linha de base: as escolhas que uma máquina já tinha antes da atualização perdem
/// para qualquer escolha feita depois, mesmo que ela entre na frota mais tarde.
const BASELINE: i64 = 1;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
    stamp: i64,
    /// A máquina que fez a escolha: desempata duas escolhas feitas no mesmo milissegundo.
    #[serde(default)]
    origin: String,
    pushed: BTreeMap<String, i64>,
    /// O conteúdo desta versão. O que esta máquina deixou de aplicar (modo ou reserva sem a
    /// API ou a CLI aqui) continua nele, para ir às demais e para a próxima escolha daqui não
    /// apagá-lo nas outras.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    choices: Option<Choices>,
    /// Fica no `EFFORT_FILE`: a versão anterior do Hangar recusaria o campo aqui.
    #[serde(skip)]
    effort: Option<String>,
}

impl Stamp {
    fn version(&self) -> (i64, &str) {
        (self.stamp, &self.origin)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Choices {
    enabled: bool,
    summary: settings::SummaryMode,
    summary_model: Option<String>,
    summary_fallback: Option<settings::SummaryFallback>,
    semantic: bool,
    first_prompt: bool,
}

impl Choices {
    fn local(current: settings::Settings) -> Self {
        let (semantic, first_prompt) = current.semantic_choice();
        Self {
            enabled: current.enabled,
            summary: current.summary,
            summary_model: current.summary_model,
            summary_fallback: current.summary_fallback,
            semantic,
            first_prompt,
        }
    }
}

/// O que uma escolha feita aqui mudou; o resto da versão vigente segue como estava.
#[derive(Clone, Copy, Default)]
pub(super) struct Touched {
    pub(super) summary: bool,
    pub(super) fallback: bool,
    pub(super) semantic: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Shared {
    stamp: i64,
    origin: String,
    choices: Choices,
    /// Vazio é o padrão do modelo; ausente, quem mandou não conhece o esforço e o daqui fica.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    summary_effort: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct EffortStamp {
    stamp: i64,
    origin: String,
    effort: String,
}

/// O esforço que veio com esta versão das escolhas; `None` quando ela veio sem ele.
fn read_effort(hangar_dir: &Path, version: (i64, &str)) -> Option<String> {
    let data = read_replaced(&hangar_dir.join("memory").join(EFFORT_FILE)).ok()?;
    let saved: Vec<EffortStamp> = serde_json::from_slice(&data).ok()?;
    saved
        .into_iter()
        .find(|e| (e.stamp, e.origin.as_str()) == version)
        .map(|e| e.effort)
}

fn read(hangar_dir: &Path) -> Result<Stamp, Error> {
    let path = hangar_dir.join("memory").join(FILE);
    let mut stamp: Stamp = match read_replaced(&path) {
        Ok(data) => serde_json::from_slice(&data).map_err(|_| Error::Unavailable)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Stamp::default()),
        Err(e) => return Err(e.into()),
    };
    stamp.effort = read_effort(hangar_dir, stamp.version());
    Ok(stamp)
}

fn write(hangar_dir: &Path, value: &Stamp) -> Result<(), Error> {
    let dir = hangar_dir.join("memory");
    std::fs::create_dir_all(&dir)?;
    let current = read(hangar_dir)?;
    // O esforço vai antes do carimbo, com o da versão vigente junto: se o carimbo novo não chegar ao
    // disco, ela continua com o dela.
    if value.effort.is_some() && (value.version(), &value.effort) != (current.version(), &current.effort) {
        let kept = (current.version() != value.version()).then_some(&current);
        let saved: Vec<_> = kept
            .into_iter()
            .chain([value])
            .filter_map(|s| {
                Some(EffortStamp {
                    stamp: s.stamp,
                    origin: s.origin.clone(),
                    effort: s.effort.clone()?,
                })
            })
            .collect();
        let data = serde_json::to_vec(&saved).map_err(|_| Error::Invalid)?;
        atomic_write(&dir.join(EFFORT_FILE), &data)?;
    }
    let data = serde_json::to_vec(value).map_err(|_| Error::Invalid)?;
    Ok(atomic_write(&dir.join(FILE), &data)?)
}

/// Marca uma escolha feita nesta máquina para ir às outras. Chamar sob a trava das escolhas.
pub(super) fn changed(hangar_dir: &Path, machine: &str, touched: Touched) -> Result<(), Error> {
    let previous = read(hangar_dir)?;
    let current = settings::read(hangar_dir)?;
    let local_effort = current.summary_effort.clone().unwrap_or_default();
    let local = Choices::local(current);
    let mut effort = match previous.choices {
        Some(_) => previous.effort,
        None => Some(local_effort.clone()),
    };
    let mut choices = previous.choices.unwrap_or_else(|| local.clone());
    choices.enabled = local.enabled;
    if touched.summary {
        choices.summary = local.summary;
        choices.summary_model = local.summary_model;
        effort = Some(local_effort);
    }
    if touched.fallback {
        choices.summary_fallback = local.summary_fallback;
    }
    if touched.semantic {
        choices.semantic = local.semantic;
        choices.first_prompt = local.first_prompt;
    }
    let now = chrono::Utc::now().timestamp_millis();
    let stamp = now.max(previous.stamp.saturating_add(1));
    write(
        hangar_dir,
        &Stamp {
            stamp,
            origin: machine.to_owned(),
            pushed: BTreeMap::new(),
            choices: Some(choices),
            effort,
        },
    )
}

/// Entrega a escolha mais recente às máquinas da frota que ainda não a confirmaram.
pub(super) async fn push(st: &MemoryState) -> Result<(), Error> {
    let (_, peers) = replication::fleet(st);
    // A versão e o conteúdo se leem juntos: uma escolha gravada no meio não sai com o carimbo
    // da anterior. A trava fica de fora da rede.
    let (mut stamp, missing, shared) = {
        let _choices = st.memory_sync.choices.lock().await;
        let mut stamp = read(&st.hangar_dir)?;
        if stamp.stamp == 0 {
            // Logo depois da atualização nenhuma máquina tem carimbo: a que tem a memória ligada
            // manda as escolhas dela sem esperar que o dono mude alguma.
            let current = settings::read(&st.hangar_dir)?;
            if !current.enabled {
                return Ok(());
            }
            let effort = current.summary_effort.clone().unwrap_or_default();
            stamp = Stamp {
                stamp: BASELINE,
                origin: st.current_server_id(),
                pushed: BTreeMap::new(),
                choices: Some(Choices::local(current)),
                effort: Some(effort),
            };
            write(&st.hangar_dir, &stamp)?;
        }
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
        let choices = match &stamp.choices {
            Some(choices) => choices.clone(),
            None => Choices::local(settings::read(&st.hangar_dir)?),
        };
        let shared = Shared {
            stamp: stamp.stamp,
            origin: stamp.origin.clone(),
            choices,
            summary_effort: stamp.effort.clone(),
        };
        (stamp, missing, shared)
    };
    let mut delivered = false;
    for peer in missing {
        let mut sent =
            replication::call::<serde_json::Value>(st, &peer, PATH, &shared).await;
        let mut whole = true;
        // A máquina na versão anterior recusa o campo que não conhece: as demais escolhas vão sem ele, e a
        // entrega fica pendente até ela aceitar o esforço. Vazio é o padrão, que ela já usa.
        if shared.summary_effort.is_some() && matches!(sent, Err(Error::Invalid)) {
            whole = shared.summary_effort.as_deref() == Some("");
            let known = Shared {
                summary_effort: None,
                ..shared.clone()
            };
            sent = replication::call(st, &peer, PATH, &known).await;
        }
        if sent.is_ok() && whole {
            stamp.pushed.insert(peer, shared.stamp);
            delivered = true;
        }
    }
    // Uma escolha mais nova pode ter chegado enquanto a entrega estava em andamento.
    let _choices = st.memory_sync.choices.lock().await;
    let now = read(&st.hangar_dir)?;
    // Ou esta mesma pode ter ganhado o esforço que faltava: a entrega sem ele não conta.
    let same = (now.version(), &now.effort) == (stamp.version(), &stamp.effort);
    if delivered && same {
        write(&st.hangar_dir, &stamp)?;
    }
    Ok(())
}

pub(super) async fn receive_route(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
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
pub(super) async fn receive(st: &Arc<MemoryState>, shared: Shared) -> Result<bool, Error> {
    let _choices = st.memory_sync.choices.lock().await;
    let local = read(&st.hangar_dir)?;
    let version = (shared.stamp, shared.origin.as_str());
    // A mesma versão pode ter chegado antes por uma máquina que não conhece o esforço.
    let completes = version == local.version()
        && shared.summary_effort.is_some()
        && local.effort.is_none();
    if version <= local.version() && !completes {
        return Ok(false);
    }
    let apis = summary::available_apis(st).await;
    let api_id = apis.dictation.as_ref().map(|(id, _)| id.clone());
    let choices = &shared.choices;
    // A conta escolhida é desta máquina e não vale nas outras; a CLI precisa existir aqui.
    let summary = match &choices.summary {
        settings::SummaryMode::Account { .. } => false,
        settings::SummaryMode::Harness { provider } => apis.harness(provider),
        mode => apis.serves(mode, api_id.as_deref()),
    }
    .then(|| choices.summary.clone());
    // O modelo acompanha o modo: com o modo daqui mantido, o modelo daqui também fica.
    let summary_model = summary
        .is_some()
        .then(|| choices.summary_model.clone().unwrap_or_default());
    // Nível que só uma versão futura conhece não segura as outras escolhas.
    let summary_effort = shared
        .summary_effort
        .clone()
        .filter(|e| e.is_empty() || hangar_dream::config::EFFORTS.contains(&e.as_str()))
        .filter(|_| summary.is_some());
    let fallback = match &choices.summary_fallback {
        None => Some(FallbackChange {
            provider: String::new(),
            model: None,
        }),
        Some(fb) if apis.harness(&fb.provider) => Some(FallbackChange {
            provider: fb.provider.clone(),
            model: fb.model.clone(),
        }),
        Some(_) => None,
    };
    // Ligar ou desligar vai sozinho: a gravação recusa trocar o estado e editar no mesmo pedido.
    if settings::read(&st.hangar_dir)?.enabled != choices.enabled {
        let toggle = Change {
            enabled: choices.enabled,
            summary: None,
            summary_model: None,
            summary_effort: None,
            summary_fallback: None,
            api_id: api_id.clone(),
            storage_dir: None,
            semantic: None,
            first_prompt: None,
        };
        super::apply_change(st, &apis, toggle).await?;
    }
    if choices.enabled {
        let change = Change {
            enabled: true,
            summary,
            summary_model,
            summary_effort,
            summary_fallback: fallback,
            api_id,
            storage_dir: None,
            // A escolha fica guardada mesmo sem a chave aqui: a busca por significado começa
            // sozinha quando esta máquina tiver a chave do OpenRouter.
            semantic: Some(choices.semantic),
            first_prompt: Some(choices.first_prompt),
        };
        super::apply_change(st, &apis, change).await?;
    }
    // Só quem fez a escolha já a tem: as outras máquinas recebem também desta, que confirma
    // cada uma depois de entregar.
    let pushed = (shared.origin != st.current_server_id())
        .then(|| (shared.origin.clone(), shared.stamp))
        .into_iter()
        .collect();
    write(
        &st.hangar_dir,
        &Stamp {
            stamp: shared.stamp,
            origin: shared.origin,
            pushed,
            choices: Some(shared.choices),
            effort: shared.summary_effort,
        },
    )?;
    Ok(true)
}
