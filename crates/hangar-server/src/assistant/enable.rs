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

use crate::routes::AppState;

const WELCOME: &str = "Olá! Sou o Assistente do Hangar. Algumas vezes por dia olho as suas integrações (como o Slack) \
e aviso aqui o que pede a sua atenção, com cartões para começar uma tarefa ou aprovar uma resposta. \
Dá para mudar os horários ou desligar nas configurações do Assistente.";
/// A máquina que ligou depois descobre a outra ligada (a dona voltando de desligada) sem reiniciar.
const CONFLICT_EVERY: Duration = Duration::from_secs(15 * 60);

/// Leitura, conferência e gravação da configuração numa peça só: o liga-sozinho e o PUT não se cruzam.
static SETTINGS: Mutex<()> = Mutex::new(());
/// O gancho das integrações: (um liga-sozinho rodando, outro pedido chegou durante ele).
static READY: Mutex<(bool, bool)> = Mutex::new((false, false));

/// O que o liga-sozinho pergunta à máquina e aos peers; o teste troca.
pub trait Probe: Send + Sync {
    /// Existe o `claude` e uma conta Claude com a cota lida.
    fn claude_ready(&self) -> BoxFuture<'_, bool>;
    /// Há integração ligada, fora de projeto, com ferramenta de leitura (`read_only_hint == Some(true)`).
    fn read_integration(&self) -> BoxFuture<'_, bool>;
    /// `GET /api/assistant` de cada peer, fora esta máquina; `Err` = não respondeu.
    fn peers(&self) -> BoxFuture<'_, Vec<(String, Result<Value, String>)>>;
    /// O relógio; lido depois da consulta aos peers, que pode demorar.
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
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
            // Com o próprio id no `peers.json`, esta máquina se acharia ligada noutra e se desligaria.
            let me = self.st.current_server_id();
            let ids = self.st.peers.enabled_ids().into_iter().filter(|id| me.is_empty() || *id != me);
            let asks = ids.map(|peer| async move {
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

/// Liga o Assistente com a boas-vindas e a primeira rodada quando: o Beta está ligado, o dono nunca mexeu na configuração, há
/// `claude` e conta lida, há integração com ferramenta de leitura e nenhum peer o tem ligado nem configurado.
/// Peer calado não bloqueia: se voltar ligado, a conferência das máquinas desliga a mais nova.
/// `true` = ligou agora.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub async fn auto_enable(st: &AppState, probe: &dyn Probe) -> Result<bool, Error> {
    let store = st.assistant.store(&st.hangar_dir)?;
    let untouched = |s: &Settings| s.beta && !s.enabled && !s.configured;
    if !untouched(&store.settings()?) || !probe.claude_ready().await || !probe.read_integration().await {
        return Ok(false);
    }
    for (peer, answer) in probe.peers().await {
        match answer {
            // Desligar numa máquina (`configured`) não deixa outra ligar sozinha.
            Ok(value) if value["enabled"] == true || value["settings"]["configured"] == true => return Ok(false),
            Ok(_) => {}
            Err(reason) => {
                tracing::info!(code = "assistant_auto_enable_peer_silent", %peer, %reason, "peer calado; o liga-sozinho segue");
            }
        }
    }
    let now = {
        let _guard = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = store.settings()?;
        if !untouched(&settings) {
            return Ok(false);
        }
        let now = probe.now();
        settings.enabled = true;
        settings.enabled_at = Some(stamp(now));
        store.save_settings(settings, now)?;
        now
    };
    // O `mark_changed` daqui acorda a conferência das máquinas (`run`).
    turned_on(st, &store, now);
    tracing::info!(code = "assistant_auto_enabled", "o Assistente ligou sozinho");
    Ok(true)
}

/// O `PUT /settings`: o dono mexeu (`configured`), menos quando só o Beta mudou, para o liga-sozinho seguir valendo.
/// Ligar (ou religar o Beta com ele ligado) grava quando; ligar também grava a boas-vindas e pede a primeira rodada, e
/// a conferência das máquinas (`run`) roda na hora; desligar (ou sair do Beta) para a rodada em curso e mantém as
/// mensagens.
///
/// # Errors
///
/// `assistant_invalid` para configuração inválida; `assistant_unavailable` quando o banco falha.
pub fn save(st: &AppState, store: &Store, mut settings: Settings, now: DateTime<Utc>) -> Result<Settings, Error> {
    let (before, saved) = {
        let _guard = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
        let before = store.settings()?;
        let beta_only = settings.beta != before.beta
            && Settings { beta: before.beta, configured: before.configured, enabled_at: before.enabled_at.clone(), notes: before.notes.clone(), ..settings.clone() } == before;
        settings.configured = before.configured || !beta_only;
        // Fora do Beta ele não roda: voltar a rodar (ligar, ou religar o Beta com ele ligado) é ligar de novo, e a
        // primeira rodada olha no máximo 24 h antes disso, sem recuperar os dias parados.
        let running = |s: &Settings| s.enabled && s.beta;
        settings.enabled_at = match (before.enabled, settings.enabled) {
            (_, false) => None,
            (true, true) if running(&before) || !settings.beta => before.enabled_at.clone(),
            (_, true) => Some(stamp(now)),
        };
        (before, store.save_settings(settings, now)?)
    };
    if before.enabled && before.beta && !(saved.enabled && saved.beta) {
        st.assistant.stop_round();
    }
    st.assistant.mark_changed();
    if let Some(dispatch) = st.assistant.dispatch() {
        dispatch.settings_changed();
    }
    if !before.enabled && saved.enabled {
        turned_on(st, store, now);
    }
    Ok(saved)
}

/// Com esta máquina e um peer ligados, a que ligou depois se desliga com uma mensagem `system` dizendo qual
/// ficou, e fica `configured`: não religa sozinha quando a outra for desligada. Empate (ou ligada antes de
/// existir a data) decide pelo nome da máquina. Devolve a máquina que ficou quando esta se desligou.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub async fn settle_conflict(st: &AppState, probe: &dyn Probe) -> Result<Option<String>, Error> {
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
    let now = {
        let _guard = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = store.settings()?;
        // `None` vem antes de qualquer data: quem ligou antes de existir o campo ligou primeiro.
        if !settings.enabled || (settings.enabled_at.clone(), me) < (peer_at, peer.clone()) {
            return Ok(None);
        }
        let now = probe.now();
        settings.enabled = false;
        settings.enabled_at = None;
        settings.configured = true;
        store.save_settings(settings, now)?;
        now
    };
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

/// O gancho do registro: uma integração ficou pronta (criada, autorizada, testada ou alterada). Um liga-sozinho
/// por vez; os pedidos que chegam durante ele viram um só, depois dele: cada POST de integração não relê cotas,
/// ferramentas e peers.
pub fn integration_ready(st: Arc<AppState>) {
    {
        let mut ready = READY.lock().unwrap_or_else(PoisonError::into_inner);
        if ready.0 {
            ready.1 = true;
            return;
        }
        *ready = (true, false);
    }
    tokio::spawn(async move {
        let probe = Machine { st: st.clone() };
        loop {
            if let Err(error) = auto_enable(&st, &probe).await {
                tracing::warn!(code = error.code, "liga-sozinho do Assistente falhou");
            }
            let mut ready = READY.lock().unwrap_or_else(PoisonError::into_inner);
            if !std::mem::take(&mut ready.1) {
                ready.0 = false;
                return;
            }
        }
    });
}

/// O liga-sozinho para quem já tinha integração antes desta versão, depois a conferência das máquinas ligadas:
/// a cada 15 min e logo que esta máquina liga (à mão ou sozinha), pelo `Assistant::changed`.
pub async fn run(st: Arc<AppState>, probe: impl Probe) {
    let mut changed = st.assistant.changed();
    if let Err(error) = auto_enable(&st, &probe).await {
        tracing::warn!(code = error.code, "liga-sozinho do Assistente falhou");
    }
    let mut every = tokio::time::interval(CONFLICT_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut was_on = false;
    loop {
        // `st` guarda o emissor do `changed`: o `Err` dele não acontece.
        let due = tokio::select! {
            _ = every.tick() => true,
            _ = changed.changed() => false,
        };
        let on = st.assistant.store(&st.hangar_dir).and_then(|store| store.settings()).is_ok_and(|s| s.enabled);
        if on && (due || !was_on)
            && let Err(error) = settle_conflict(&st, &probe).await
        {
            tracing::warn!(code = error.code, "conferência das máquinas do Assistente falhou");
        }
        was_on = on;
    }
}

/// Na subida: `run` com esta máquina.
pub fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(run(st.clone(), Machine { st }))
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::{DateTime, TimeZone, Utc};
    use chrono_tz::Tz;
    use hangar_api::assistant::{MessageKind, Round, RoundStatus, RoundTrigger, Settings};
    use hangar_assistant::{Dispatcher, Error, Host, HostFuture, Store};
    use tokio::sync::mpsc;

    use crate::routes::AppState;

    type Call = (RoundTrigger, Option<DateTime<Utc>>);

    /// Relógio parado; cada rodada é gravada pronta e avisada ao teste.
    struct Rounds {
        store: Arc<Store>,
        now: DateTime<Utc>,
        calls: mpsc::UnboundedSender<Call>,
    }

    impl Host for Rounds {
        fn now(&self) -> DateTime<Utc> {
            self.now
        }

        fn timezone(&self) -> Tz {
            chrono_tz::UTC
        }

        fn run_round(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>) -> HostFuture<'_, Result<Round, Error>> {
            Box::pin(async move {
                let round = self.store.start_round(trigger, since, self.now)?;
                self.calls.send((trigger, since)).unwrap();
                self.store.finish_round(&round.id, RoundStatus::Done, None, Vec::new(), self.now)
            })
        }
    }

    #[tokio::test]
    async fn save_turning_on_by_hand_welcomes_and_runs_a_manual_round_over_the_last_24h() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "s".into(),
            auth_token: "owner".into(),
            log_path: None,
            trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        st.hangar_dir = dir.path().to_path_buf();
        let st = Arc::new(st);
        let store = st.assistant.store(&st.hangar_dir).unwrap();
        // Desligado há três dias: a primeira rodada depois de religar olha só as 24 h antes do ligar.
        let old = store.start_round(RoundTrigger::Schedule, None, Utc.with_ymd_and_hms(2026, 12, 12, 8, 0, 0).unwrap()).unwrap();
        store.finish_round(&old.id, RoundStatus::Done, None, Vec::new(), Utc.with_ymd_and_hms(2026, 12, 12, 8, 1, 0).unwrap()).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 15, 11, 0, 0).unwrap();
        let (sender, mut calls) = mpsc::unbounded_channel();
        let (handle, dispatcher) = Dispatcher::new(store.clone(), Arc::new(Rounds { store: store.clone(), now, calls: sender }));
        assert!(st.assistant.dispatch.set(handle).is_ok());
        tokio::spawn(dispatcher.run());
        let changed = st.assistant.changed();

        let saved = super::save(&st, &store, Settings { enabled: true, beta: true, ..Settings::default() }, now).unwrap();

        assert!(saved.configured, "ligar à mão é o dono mexendo");
        assert_eq!(saved.enabled_at.as_deref(), Some("2026-12-15T11:00:00Z"));
        let welcome = store.messages(None, 50).unwrap();
        assert_eq!(welcome.len(), 1);
        assert_eq!(welcome[0].kind, MessageKind::System);
        assert!(changed.has_changed().unwrap(), "a mudança acorda a conferência das máquinas na hora");
        let first = tokio::time::timeout(std::time::Duration::from_secs(10), calls.recv()).await.expect("a primeira rodada roda na hora");
        assert_eq!(first, Some((RoundTrigger::Manual, Some(Utc.with_ymd_and_hms(2026, 12, 14, 11, 0, 0).unwrap()))));
    }
}
