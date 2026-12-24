//! O liga-sozinho do Assistente (`service::enable`) com esta máquina: os motores, as integrações e os peers dela.
use std::sync::Arc;

use chrono::{DateTime, Utc};
use futures_util::future::{BoxFuture, join_all};
use hangar_api::assistant::{Settings, Status};
use hangar_assistant::{Error, Store};
use reqwest::Method;

use super::{service, shared};
use crate::mcp::integrations as checked;
use crate::routes::AppState;

pub use super::service::enable::{Probe, integrations_changing};

/// Algum motor da rodada tem o programa instalado (`installed`, nomes de `placement::facts::AGENTS`) e uma linha de
/// cota lida.
fn any_engine_ready(rows: &[serde_json::Value], installed: &[&str]) -> bool {
    ["claude", "codex", "antigravity"]
        .into_iter()
        .filter(|provider| installed.contains(provider))
        .any(|provider| rows.iter().any(|row| row["provedor"] == provider && row["estado"] == "lida"))
}

/// Esta máquina, pelo `AppState`.
pub struct Machine {
    pub st: Arc<AppState>,
}

impl Probe for Machine {
    fn engine_ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            let installed = crate::placement::facts::installed_agents(&self.st.accounts.env);
            if installed.is_empty() {
                return false;
            }
            let bridge = crate::accounts::http::bridge(&self.st).ok();
            let rows = match self.st.accounts.quotas(bridge, false, false).await {
                Ok(rows) => rows.as_array().cloned().unwrap_or_default(),
                Err(error) => {
                    tracing::warn!(code = error.code, "cotas ilegíveis; o Assistente não liga sozinho agora");
                    return false;
                }
            };
            any_engine_ready(&rows, &installed)
        })
    }

    fn read_integration(&self) -> BoxFuture<'_, Result<bool, String>> {
        Box::pin(async move {
            let (configs, unread) = self.st.integrations.registry.load_with_unread().map_err(|error| {
                let reason = checked::map_registry_error(error);
                tracing::warn!(code = "assistant_registry_unreadable", %reason, "registro de integrações ilegível; o Assistente não liga nem desliga sozinho agora");
                reason
            })?;
            // A que o dono tirou do Assistente não conta para ele ligar nem ficar ligado.
            let excluded = super::with_store(&self.st, |store| Ok(store.settings()?.excluded_integrations)).await.map_err(|error| error.message)?;
            let usable = configs.iter().filter(|c| c.enabled && c.projects.is_empty() && !excluded.contains(&c.id));
            let answers = join_all(usable.map(|config| checked::assistant_reads(&self.st, config, true))).await;
            // A entrada ilegível pode ser justo a que o Assistente lê: sem outra que responda, não dá para saber.
            let mut unsure = unread.iter().find(|entry| !excluded.contains(&entry.id)).map(|entry| format!("integração {} ilegível no catálogo", entry.id));
            for (_, reads) in answers {
                match reads {
                    Ok(true) => return Ok(true),
                    Ok(false) => {}
                    Err(reason) => unsure = Some(reason),
                }
            }
            unsure.map_or(Ok(false), Err)
        })
    }

    fn peers(&self) -> BoxFuture<'_, Vec<(String, Result<Status, String>)>> {
        Box::pin(async move {
            // Com o próprio id no `peers.json`, esta máquina se acharia ligada noutra e se desligaria.
            let me = self.st.current_server_id();
            let ids = self.st.peers.enabled_ids().into_iter().filter(|id| me.is_empty() || *id != me);
            let asks = ids.map(|peer| async move {
                let answer = match self.st.peers.call(&peer, Method::GET, "/api/assistant", None).await {
                    Ok(Some(value)) => serde_json::from_value(value).map_err(|e| {
                        tracing::warn!(code = "assistant_peer_unreadable", %peer, error = %e, "peer respondeu o Assistente ilegível");
                        format!("resposta ilegível: {e}")
                    }),
                    Ok(None) => Err("resposta vazia".to_owned()),
                    // Versão sem o Assistente: lá ele nunca está ligado.
                    Err(error) if error.missing_route() => Ok(Status::default()),
                    Err(error) => Err(error.code().to_owned()),
                };
                (peer, answer)
            });
            join_all(asks).await
        })
    }
}

/// [`service::enable::auto_enable`] neste servidor.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub async fn auto_enable(st: &Arc<AppState>, probe: &dyn Probe) -> Result<bool, Error> {
    service::enable::auto_enable(&shared(st), probe).await
}

/// [`service::enable::auto_disable`] neste servidor.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub async fn auto_disable(st: &Arc<AppState>, probe: &dyn Probe) -> Result<bool, Error> {
    service::enable::auto_disable(&shared(st), probe).await
}

/// [`service::enable::settle_conflict`] neste servidor.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub async fn settle_conflict(st: &Arc<AppState>, probe: &dyn Probe) -> Result<Option<String>, Error> {
    service::enable::settle_conflict(&shared(st), probe).await
}

/// [`service::enable::save`] neste servidor. Lê e grava o banco: no async, só dentro de `blocking`.
///
/// # Errors
///
/// `assistant_invalid` para configuração inválida; `assistant_unavailable` quando o banco falha.
pub fn save(st: &AppState, store: &Store, settings: Settings, now: DateTime<Utc>) -> Result<Settings, Error> {
    service::enable::save(st, store, settings, now)
}

/// [`service::enable::save_patch`] neste servidor. Lê e grava o banco: no async, só dentro de `blocking`.
///
/// # Errors
///
/// `assistant_invalid` para campo do tipo errado ou valor fora da regra; `assistant_unavailable` quando o banco falha.
pub fn save_patch(st: &AppState, store: &Store, patch: &serde_json::Map<String, serde_json::Value>, now: DateTime<Utc>) -> Result<Settings, Error> {
    service::enable::save_patch(st, store, patch, now)
}

/// [`service::enable::set_beta`] neste servidor. Lê e grava o banco: no async, só dentro de `blocking`.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub fn set_beta(st: &AppState, store: &Store, beta: bool, now: DateTime<Utc>) -> Result<Settings, Error> {
    service::enable::set_beta(st, store, beta, now)
}

/// O gancho do registro de integrações, com esta máquina.
pub fn integrations_changed(st: Arc<AppState>) {
    service::enable::integrations_changed(st.clone(), Machine { st });
}

/// [`service::enable::run`] neste servidor.
pub async fn run(st: Arc<AppState>, probe: impl Probe) {
    service::enable::run(st, probe).await;
}

/// Na subida: `run` com esta máquina.
pub fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(run(st.clone(), Machine { st }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn any_engine_with_its_program_and_a_read_account_is_ready() {
        use serde_json::json;
        let codex = json!({"provedor": "codex", "estado": "lida"});
        let claude = json!({"provedor": "claude", "estado": "sem_credencial"});
        assert!(super::any_engine_ready(&[claude.clone(), codex.clone()], &["claude", "codex"]), "só o Codex logado basta");
        assert!(!super::any_engine_ready(&[codex], &["claude"]), "sem o programa do Codex");
        assert!(!super::any_engine_ready(&[claude], &["claude", "codex", "antigravity"]));
    }

    use std::sync::Arc;

    use chrono::{DateTime, TimeZone, Utc};
    use chrono_tz::Tz;
    use hangar_api::assistant::{AgentMessage, MessageKind, Round, RoundOrigin, RoundStatus, RoundTrigger, Settings};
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

        fn run_round(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>, _origin: Option<RoundOrigin>) -> HostFuture<'_, Result<Round, Error>> {
            Box::pin(async move {
                let round = self.store.start_round(trigger, since, self.now)?;
                self.calls.send((trigger, since)).unwrap();
                self.store.finish_round(&round.id, RoundStatus::Done, None, Vec::new(), self.now)
            })
        }

        fn refuse_messages(&self, _messages: Vec<AgentMessage>) {
            unreachable!("o teste não enfileira mensagens");
        }
    }

    /// A conta Codex da voz da ligação existe nesta máquina; a conferência só vale para o PUT que mexe na voz.
    #[test]
    fn save_patch_refuses_a_call_voice_codex_account_this_machine_does_not_have() {
        use hangar_api::assistant::CallVoice;
        use serde_json::{Map, Value, json};
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let work = home.join(".codex-work");
        std::fs::create_dir(&work).unwrap();
        std::fs::write(work.join(crate::accounts::storage::CODEX_MARKER), json!({"version": 1, "id": "work"}).to_string()).unwrap();
        let mut st = AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "s".into(),
            auth_token: "owner".into(),
            log_path: None,
            trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        st.hangar_dir = home.join(".hangar");
        st.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".to_owned(), home.to_string_lossy().into_owned())].into(),
        ));
        let store = st.assistant.store(&st.hangar_dir).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap();
        let patch = |value: Value| -> Map<String, Value> { value.as_object().unwrap().clone() };

        let saved = super::save_patch(&st, &store, &patch(json!({"call_voice": "codex", "call_voice_account": "work"})), now).unwrap();
        assert_eq!((saved.call_voice, saved.call_voice_account.as_deref()), (CallVoice::Codex, Some("work")));
        let refused = super::save_patch(&st, &store, &patch(json!({"call_voice_account": "sumida"})), now).unwrap_err();
        assert_eq!((refused.status, refused.code), (400, "assistant_invalid"), "conta que a máquina não tem");
        let refused = super::save_patch(&st, &store, &patch(json!({"call_voice_account": null})), now).unwrap_err();
        assert_eq!((refused.status, refused.code), (400, "assistant_invalid"), "codex sem conta");
        assert_eq!(store.settings().unwrap().call_voice_account.as_deref(), Some("work"), "a recusa não grava");

        // A conta sumiu depois de escolhida: mudar outro campo continua gravando.
        store.save_settings(Settings { call_voice: CallVoice::Codex, call_voice_account: Some("sumida".into()), ..store.settings().unwrap() }, now).unwrap();
        assert_eq!(super::save_patch(&st, &store, &patch(json!({"model": "opus"})), now).unwrap().model, "opus");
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
        store.save_settings(Settings { beta: true, ..Settings::default() }, Utc.with_ymd_and_hms(2026, 12, 12, 8, 0, 0).unwrap()).unwrap();
        // Desligado há três dias: a primeira rodada depois de religar olha só as 24 h antes do ligar.
        let old = store.start_round(RoundTrigger::Schedule, None, Utc.with_ymd_and_hms(2026, 12, 12, 8, 0, 0).unwrap()).unwrap();
        store.finish_round(&old.id, RoundStatus::Done, None, Vec::new(), Utc.with_ymd_and_hms(2026, 12, 12, 8, 1, 0).unwrap()).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 15, 11, 0, 0).unwrap();
        let (sender, mut calls) = mpsc::unbounded_channel();
        let (handle, dispatcher) = Dispatcher::new(store.clone(), Arc::new(Rounds { store: store.clone(), now, calls: sender }));
        assert!(st.assistant.set_dispatch(handle));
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
