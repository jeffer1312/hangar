//! O Assistente liga sozinho na primeira integração com ferramenta de leitura, e uma máquina só fica com
//! ele: com duas ligadas, vence a que ligou primeiro (`Settings::enabled_at`).
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use futures_util::future::{BoxFuture, join_all};
use hangar_api::assistant::{MessageKind, RoundTrigger, Settings};
use hangar_assistant::{Error, Store};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::routes::AppState;

const WELCOME: &str = "Olá! Sou o Assistente do Hangar. Algumas vezes por dia olho as suas integrações (como o Slack) \
e aviso aqui o que pede a sua atenção, com cartões para começar uma tarefa ou aprovar uma resposta. \
Dá para mudar os horários ou desligar nas configurações do Assistente.";
/// A máquina que ligou depois descobre a outra ligada (a dona voltando de desligada) sem reiniciar.
const CONFLICT_EVERY: Duration = Duration::from_secs(15 * 60);

/// Leitura, conferência e gravação da configuração numa peça só: o liga-sozinho e o PUT não se cruzam.
static SETTINGS: Mutex<()> = Mutex::new(());
/// Ligou à mão: a conferência das máquinas roda já, sem esperar os 15 min.
static TURNED_ON: Notify = Notify::const_new();

/// O que o liga-sozinho pergunta à máquina e aos peers; o teste troca.
pub trait Probe: Send + Sync {
    /// Existe o `claude` e uma conta Claude com a cota lida.
    fn claude_ready(&self) -> BoxFuture<'_, bool>;
    /// Há integração ligada, fora de projeto, com ferramenta de leitura (`read_only_hint == Some(true)`).
    fn read_integration(&self) -> BoxFuture<'_, bool>;
    /// `GET /api/assistant` de cada peer; `Err` = não respondeu.
    fn peers(&self) -> BoxFuture<'_, Vec<(String, Result<Value, String>)>>;
}

/// Esta máquina, pelo `AppState`.
pub struct Machine {
    pub st: Arc<AppState>,
}

impl Probe for Machine {
    fn claude_ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            if self.st.accounts.claude_program().is_none() {
                return false;
            }
            let bridge = crate::accounts::http::bridge(&self.st).ok();
            let rows = self.st.accounts.quotas(bridge, false, false).await.ok().and_then(|rows| rows.as_array().cloned());
            rows.into_iter().flatten().any(|row| row["provedor"] == "claude" && row["estado"] == "lida")
        })
    }

    fn read_integration(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            let configs = self.st.integrations.registry.list().unwrap_or_default();
            for config in configs.into_iter().filter(|c| c.enabled && c.projects.is_empty()) {
                let tools = match self.st.integrations.tools_cache.get(&config.id) {
                    Some(tools) => tools,
                    None => self.st.integrations.clients.list_tools(&config.id).await.unwrap_or_default(),
                };
                if tools.iter().any(|tool| tool.read_only_hint == Some(true)) {
                    return true;
                }
            }
            false
        })
    }

    fn peers(&self) -> BoxFuture<'_, Vec<(String, Result<Value, String>)>> {
        Box::pin(async move {
            let asks = self.st.peers.enabled_ids().into_iter().map(|peer| async move {
                let answer = match self.st.peers.call(&peer, Method::GET, "/api/assistant", None).await {
                    Ok(Some(value)) => Ok(value),
                    Ok(None) => Err("resposta vazia".to_owned()),
                    // Versão sem o Assistente: lá ele nunca está ligado.
                    Err(error) if error.missing_route() => Ok(json!({"enabled": false})),
                    Err(error) => Err(error.code().to_owned()),
                };
                (peer, answer)
            });
            join_all(asks).await
        })
    }
}

/// Liga o Assistente com a boas-vindas e a primeira rodada quando: o dono nunca mexeu na configuração, há
/// `claude` e conta lida, há integração com ferramenta de leitura e todo peer respondeu desligado. Peer
/// calado bloqueia: a tela de integrações oferece ligar à mão. `true` = ligou agora.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub async fn auto_enable(st: &AppState, probe: &dyn Probe, now: DateTime<Utc>) -> Result<bool, Error> {
    let store = st.assistant.store(&st.hangar_dir)?;
    let untouched = |s: &Settings| !s.enabled && !s.configured;
    if !untouched(&store.settings()?) || !probe.claude_ready().await || !probe.read_integration().await {
        return Ok(false);
    }
    for (peer, answer) in probe.peers().await {
        match answer {
            Ok(value) if value["enabled"] == true => return Ok(false),
            Ok(_) => {}
            Err(reason) => {
                tracing::info!(code = "assistant_auto_enable_peer_silent", %peer, %reason, "peer calado; o Assistente não liga sozinho");
                return Ok(false);
            }
        }
    }
    {
        let _guard = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = store.settings()?;
        if !untouched(&settings) {
            return Ok(false);
        }
        settings.enabled = true;
        settings.enabled_at = Some(stamp(now));
        store.save_settings(settings, now)?;
    }
    turned_on(st, &store, now);
    tracing::info!(code = "assistant_auto_enabled", "o Assistente ligou sozinho");
    Ok(true)
}

/// O `PUT /settings`: o dono mexeu (`configured`). Ligar grava quando, a boas-vindas e pede a primeira rodada;
/// desligar para a rodada em curso e mantém as mensagens.
///
/// # Errors
///
/// `assistant_invalid` para configuração inválida; `assistant_unavailable` quando o banco falha.
pub fn save(st: &AppState, store: &Store, mut settings: Settings, now: DateTime<Utc>) -> Result<Settings, Error> {
    let (before, saved) = {
        let _guard = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
        let before = store.settings()?;
        settings.configured = true;
        settings.enabled_at = match (before.enabled, settings.enabled) {
            (_, false) => None,
            (true, true) => before.enabled_at.clone(),
            (false, true) => Some(stamp(now)),
        };
        (before, store.save_settings(settings, now)?)
    };
    if before.enabled && !saved.enabled {
        st.assistant.stop_round();
    }
    st.assistant.mark_changed();
    if let Some(dispatch) = st.assistant.dispatch() {
        dispatch.settings_changed();
    }
    if !before.enabled && saved.enabled {
        turned_on(st, store, now);
        // Com outra máquina já ligada, esta é a mais nova e se desliga.
        TURNED_ON.notify_one();
    }
    Ok(saved)
}

/// Com esta máquina e um peer ligados, a que ligou depois se desliga com uma mensagem `system` dizendo qual
/// ficou. Empate (ou ligada antes de existir a data) decide pelo nome da máquina. Devolve a máquina que ficou
/// quando esta se desligou.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub async fn settle_conflict(st: &AppState, probe: &dyn Probe, now: DateTime<Utc>) -> Result<Option<String>, Error> {
    let store = st.assistant.store(&st.hangar_dir)?;
    if !store.settings()?.enabled {
        return Ok(None);
    }
    let me = crate::dream::this_machine(st);
    let winner = probe.peers().await.into_iter().filter_map(|(peer, answer)| {
        let value = answer.ok().filter(|v| v["enabled"] == true)?;
        let machine = value["machine"].as_str().filter(|m| !m.is_empty()).map_or(peer, str::to_owned);
        Some((value["settings"]["enabled_at"].as_str().map(str::to_owned), machine))
    }).min();
    let Some((peer_at, peer)) = winner else { return Ok(None) };
    let text = format!("O Assistente já estava ligado em {peer}, que fica com ele. Aqui ele foi desligado.");
    {
        let _guard = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = store.settings()?;
        // `None` vem antes de qualquer data: quem ligou antes de existir o campo ligou primeiro.
        if !settings.enabled || (settings.enabled_at.clone(), me) < (peer_at, peer.clone()) {
            return Ok(None);
        }
        settings.enabled = false;
        settings.enabled_at = None;
        store.save_settings(settings, now)?;
    }
    st.assistant.stop_round();
    store.add_message(MessageKind::System, &text, None, None, now)?;
    st.assistant.mark_changed();
    if let Some(dispatch) = st.assistant.dispatch() {
        dispatch.settings_changed();
    }
    Ok(Some(peer))
}

/// A boas-vindas e a primeira rodada na hora; o despachante limita o `since` dela a 24 h antes do ligar.
fn turned_on(st: &AppState, store: &Store, now: DateTime<Utc>) {
    if let Err(error) = store.add_message(MessageKind::System, WELCOME, None, None, now) {
        tracing::warn!(code = error.code, "boas-vindas do Assistente não gravada");
    }
    st.assistant.mark_changed();
    match st.assistant.dispatch() {
        Some(dispatch) => dispatch.request(RoundTrigger::Manual),
        None => tracing::warn!(code = "assistant_dispatch_missing", "Assistente ligado sem despachante para a primeira rodada"),
    }
}

/// O gancho do registro: uma integração ficou pronta (criada, autorizada, testada ou alterada).
pub fn integration_ready(st: Arc<AppState>) {
    tokio::spawn(async move {
        let probe = Machine { st: st.clone() };
        if let Err(error) = auto_enable(&st, &probe, Utc::now()).await {
            tracing::warn!(code = error.code, "liga-sozinho do Assistente falhou");
        }
    });
}

/// Na subida: o liga-sozinho para quem já tinha integração antes desta versão, depois a conferência das duas
/// máquinas ligadas, repetida a cada 15 min e logo depois de ligar à mão.
pub fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let probe = Machine { st: st.clone() };
        if let Err(error) = auto_enable(&st, &probe, Utc::now()).await {
            tracing::warn!(code = error.code, "liga-sozinho do Assistente falhou");
        }
        loop {
            if let Err(error) = settle_conflict(&st, &probe, Utc::now()).await {
                tracing::warn!(code = error.code, "conferência das máquinas do Assistente falhou");
            }
            tokio::select! {
                () = tokio::time::sleep(CONFLICT_EVERY) => {}
                () = TURNED_ON.notified() => {}
            }
        }
    })
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}
