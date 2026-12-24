//! O Assistente liga sozinho quando a máquina tem integração com login válido e ferramenta de leitura, e se
//! desliga sozinho se, ligado assim, ficar sem nenhuma antes de o dono mexer na configuração. Uma máquina só fica
//! com ele: com duas ligadas, vence a que ligou primeiro (`Settings::enabled_at`).
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures_util::future::{BoxFuture, join_all};
use hangar_api::assistant::{CallVoice, MessageKind, RoundTrigger, Settings, Status, owner_key};
use hangar_assistant::{Error, Store, stamp};
use reqwest::Method;

use super::with_store;
use crate::mcp::integrations as checked;
use crate::routes::AppState;

const WELCOME: &str = "Olá! Sou o Assistente do Hangar. Algumas vezes por dia olho as suas integrações (como o Slack) \
e aviso aqui o que pede a sua atenção, com cartões para começar uma tarefa ou aprovar uma resposta. \
Dá para mudar os horários ou desligar nas configurações do Assistente.";
const NOTHING_TO_READ: &str = "O Assistente foi desligado aqui: nenhum app desta máquina está conectado com login válido, \
e sem isso ele não tem o que ler. Conecte um (como o Slack) nas integrações para ele voltar a ligar.";
/// A máquina que ligou depois descobre a outra ligada (a dona voltando de desligada) sem reiniciar.
const CONFLICT_EVERY: Duration = Duration::from_secs(15 * 60);

/// Leitura, conferência e gravação da configuração numa peça só: o liga-sozinho e o PUT não se cruzam.
static SETTINGS: Mutex<()> = Mutex::new(());
/// O gancho das integrações: (um liga-sozinho rodando, outro pedido chegou durante ele).
static READY: Mutex<(bool, bool)> = Mutex::new((false, false));
/// Muda antes de cada mudança de integração (`integrations_changing`) e no gancho depois dela: o desliga-sozinho que
/// leu antes ou durante a mudança não grava com a leitura velha.
static INTEGRATIONS: AtomicU64 = AtomicU64::new(0);

/// O que o liga-sozinho pergunta à máquina e aos peers; o teste troca.
pub trait Probe: Send + Sync {
    /// Algum motor da rodada (Claude, Codex, Antigravity) tem o programa nesta máquina e uma conta com a cota lida.
    fn engine_ready(&self) -> BoxFuture<'_, bool>;
    /// `Ok(true)`: há integração que a rodada lê (`checked::assistant_reads`). `Err`: nenhuma serviu e alguma não deu
    /// para conferir (registro, cofre ou ferramentas ilegíveis, última chamada falhou) ou tem o login vencido; o
    /// liga-sozinho não liga e o desliga-sozinho não desliga. `Ok(false)` só sem login nenhum, sem leitura ou desligada.
    fn read_integration(&self) -> BoxFuture<'_, Result<bool, String>>;
    /// `GET /api/assistant` de cada peer, fora esta máquina; `Err` = não respondeu ou respondeu ilegível.
    fn peers(&self) -> BoxFuture<'_, Vec<(String, Result<Status, String>)>>;
    /// O relógio; lido depois da consulta aos peers, que pode demorar.
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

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

/// Liga o Assistente com a boas-vindas e a primeira rodada quando: o Beta está ligado, o dono nunca mexeu na configuração, há
/// motor com programa e conta lida (`Probe::engine_ready`), há integração com login válido e ferramenta de leitura (`Probe::read_integration`) e nenhum
/// peer o tem ligado nem configurado.
/// Peer calado não bloqueia: se voltar ligado, a conferência das máquinas desliga a mais nova.
/// `true` = ligou agora.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub async fn auto_enable(st: &Arc<AppState>, probe: &dyn Probe) -> Result<bool, Error> {
    if !untouched(&with_store(st, |store| store.settings()).await?) || !probe.engine_ready().await || probe.read_integration().await != Ok(true) {
        return Ok(false);
    }
    for (peer, answer) in probe.peers().await {
        match answer {
            // Desligar numa máquina (`configured`) não deixa outra ligar sozinha.
            Ok(status) if status.settings.enabled || status.settings.configured => return Ok(false),
            Ok(_) => {}
            Err(reason) => {
                tracing::info!(code = "assistant_auto_enable_peer_silent", %peer, %reason, "peer calado; o liga-sozinho segue");
            }
        }
    }
    let now = probe.now();
    let state = st.clone();
    let turned = with_store(st, move |store| {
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
        // O `mark_changed` daqui acorda a conferência das máquinas (`run`).
        turned_on(&state, store, now);
        Ok(true)
    })
    .await?;
    if turned {
        tracing::info!(code = "assistant_auto_enabled", "o Assistente ligou sozinho");
    }
    Ok(turned)
}

/// O liga-sozinho só mexe na configuração que o dono nunca tocou, com o Beta ligado.
fn untouched(settings: &Settings) -> bool {
    settings.beta && !settings.enabled && !settings.configured
}

/// Ligado pelo liga-sozinho: no Beta e o dono nunca mexeu na configuração.
fn self_enabled(settings: &Settings) -> bool {
    settings.beta && settings.enabled && !settings.configured
}

/// Desfaz o liga-sozinho que ficou sem o que ler: ligado por ele, e a máquina sem integração com login válido e
/// ferramenta de leitura. Desliga sem marcar `configured` (outra máquina com o que ler pode assumir, e esta religa
/// sozinha quando ganhar uma), para a rodada em curso e diz o porquê na conversa. Sem certeza (`Err` do `probe`,
/// inclusive o login que venceu), fica como está: a rodada diz o que não conseguiu ler. `true` = desligou agora.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub async fn auto_disable(st: &Arc<AppState>, probe: &dyn Probe) -> Result<bool, Error> {
    let seen = INTEGRATIONS.load(Ordering::SeqCst);
    if !self_enabled(&with_store(st, |store| store.settings()).await?) || probe.read_integration().await != Ok(false) {
        return Ok(false);
    }
    let now = probe.now();
    let state = st.clone();
    // Uma integração que mudou no meio (login refeito) torna a leitura velha: a conferência que o gancho pede decide.
    let still = move |settings: &Settings| self_enabled(settings) && INTEGRATIONS.load(Ordering::SeqCst) == seen;
    let turned = with_store(st, move |store| turn_off(&state, store, now, NOTHING_TO_READ, false, still)).await?;
    if turned {
        tracing::info!(code = "assistant_auto_disabled", "o Assistente se desligou sozinho: nenhuma integração com login válido e leitura");
    }
    Ok(turned)
}

/// O `PUT /settings`: o dono mexeu (`configured`). O Beta fica como está gravado: só o `PUT /beta` (`set_beta`) o
/// muda. Lê e grava o banco: no async, só dentro de `blocking`.
///
/// # Errors
///
/// `assistant_invalid` para configuração inválida; `assistant_unavailable` quando o banco falha.
pub fn save(st: &AppState, store: &Store, mut settings: Settings, now: DateTime<Utc>) -> Result<Settings, Error> {
    store_settings(st, store, now, |before| {
        settings.beta = before.beta;
        settings.configured = true;
        settings
    })
}

/// O `PUT /settings`: junta o que veio à configuração gravada dentro da trava da gravação, para duas telas mudando campos
/// diferentes ao mesmo tempo não desfazerem uma a outra; o campo ausente fica como está. Lê e grava o banco: no async, só
/// dentro de `blocking`.
///
/// # Errors
///
/// `assistant_invalid` para campo do tipo errado ou valor fora da regra; `assistant_unavailable` quando o banco falha.
pub fn save_patch(st: &AppState, store: &Store, patch: &serde_json::Map<String, serde_json::Value>, now: DateTime<Utc>) -> Result<Settings, Error> {
    // Os tipos se conferem antes da trava, para o erro sair como `assistant_invalid`.
    let wanted = merged(&store.settings()?, patch)?;
    // Só o PUT que mexe na voz da ligação confere a conta: a que sumiu depois não trava o resto da configuração.
    if ["call_voice", "call_voice_account"].iter().any(|key| patch.contains_key(*key)) {
        check_call_voice_account(st, &wanted)?;
    }
    store_settings(st, store, now, |before| {
        let mut settings = merged(before, patch).unwrap_or_else(|_| before.clone());
        settings.beta = before.beta;
        settings.configured = true;
        settings
    })
}

/// A conta Codex da ligação existe nesta máquina, pelo mesmo `id` do catálogo que a voz ao vivo usa. Sem conta, quem
/// recusa é a validação do `Store`. Lê o disco.
fn check_call_voice_account(st: &AppState, settings: &Settings) -> Result<(), Error> {
    let wanted = settings.call_voice_account.as_deref().map(str::trim).filter(|account| !account.is_empty());
    let (CallVoice::Codex, Some(wanted)) = (settings.call_voice, wanted) else {
        return Ok(());
    };
    let accounts = st.accounts.visible_codex_accounts().map_err(|error| {
        Error::new(503, "assistant_unavailable", format!("Não deu para ler as contas Codex desta máquina ({}).", error.code))
    })?;
    if accounts.iter().any(|account| account.id == wanted) {
        Ok(())
    } else {
        Err(Error::invalid(format!("A conta Codex '{wanted}' não existe nesta máquina.")))
    }
}

fn merged(before: &Settings, patch: &serde_json::Map<String, serde_json::Value>) -> Result<Settings, Error> {
    let mut value = serde_json::to_value(before).map_err(|e| Error::invalid(e.to_string()))?;
    if let Some(fields) = value.as_object_mut() {
        fields.extend(patch.clone());
    }
    serde_json::from_value(value).map_err(|e| Error::invalid(format!("Configuração inválida: {e}")))
}

/// O `PUT /beta`: grava só o Beta. Não é o dono mexendo no Assistente (`configured` e `enabled` ficam), para o
/// liga-sozinho seguir valendo; religar o Beta com ele ligado é ligar de novo (`enabled_at`). Lê e grava o banco: no
/// async, só dentro de `blocking`.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub fn set_beta(st: &AppState, store: &Store, beta: bool, now: DateTime<Utc>) -> Result<Settings, Error> {
    store_settings(st, store, now, |before| Settings { beta, ..before.clone() })
}

/// Grava o que `next` monta da configuração gravada. Ligar (ou religar o Beta com ele ligado) grava quando; ligar
/// também grava a boas-vindas e pede a primeira rodada, e a conferência das máquinas (`run`) roda na hora; desligar
/// (ou sair do Beta) para a rodada em curso e mantém as mensagens.
fn store_settings(st: &AppState, store: &Store, now: DateTime<Utc>, next: impl FnOnce(&Settings) -> Settings) -> Result<Settings, Error> {
    let (before, saved) = {
        let _guard = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
        let before = store.settings()?;
        let mut settings = next(&before);
        // Fora do Beta ele não roda: voltar a rodar (ligar, ou religar o Beta com ele ligado) é ligar de novo, e a
        // primeira rodada olha no máximo 24 h antes disso, sem recuperar os dias parados.
        settings.enabled_at = match (before.enabled, settings.enabled) {
            (_, false) => None,
            (true, true) if before.active() || !settings.beta => before.enabled_at.clone(),
            (_, true) => Some(stamp(now)),
        };
        let saved = store.save_settings(settings, now)?;
        // Sob a trava: um ligar logo depois não tem a rodada que pediu parada por este desligar.
        if before.active() && !saved.active() {
            st.assistant.stop_round();
        }
        (before, saved)
    };
    st.assistant.mark_changed();
    if let Some(dispatch) = st.assistant.dispatch() {
        dispatch.settings_changed();
    }
    if !before.enabled && saved.enabled {
        turned_on(st, store, now);
    }
    Ok(saved)
}

/// Com esta máquina e um peer ativos (`Settings::active`), fica a de menor `owner_key` (a que ligou primeiro;
/// empate, ou ligada antes de existir a data, decide pelo nome da máquina). A outra se desliga com uma mensagem
/// `system` dizendo qual ficou, e fica `configured`: não religa sozinha quando a outra for desligada. Devolve a
/// máquina que ficou quando esta se desligou.
///
/// # Errors
///
/// `assistant_unavailable` quando o banco falha.
pub async fn settle_conflict(st: &Arc<AppState>, probe: &dyn Probe) -> Result<Option<String>, Error> {
    if !with_store(st, |store| store.settings()).await?.active() {
        return Ok(None);
    }
    let winner = probe
        .peers()
        .await
        .into_iter()
        .filter_map(|(peer, answer)| {
            let status = answer
                .inspect_err(|reason| {
                    tracing::warn!(code = "assistant_peer_silent", %peer, %reason, "peer sem resposta na conferência das máquinas");
                })
                .ok()
                .filter(|status| status.settings.active())?;
            let machine = if status.machine.is_empty() { peer } else { status.machine };
            Some((status.settings, machine))
        })
        .min_by(|(a, a_machine), (b, b_machine)| owner_key(a, a_machine).cmp(&owner_key(b, b_machine)));
    let Some((peer_settings, peer)) = winner else { return Ok(None) };
    let me = crate::dream::this_machine(&st.memory_state());
    let now = probe.now();
    let state = st.clone();
    with_store(st, move |store| {
        let text = format!("O Assistente já estava ligado em {peer}, que fica com ele. Aqui ele foi desligado.");
        let loses = |settings: &Settings| settings.active() && owner_key(settings, &me) >= owner_key(&peer_settings, &peer);
        Ok(turn_off(&state, store, now, &text, true, loses)?.then_some(peer))
    })
    .await
}

/// Desliga se `still` ainda vale na configuração relida sob a trava (o PUT pode ter corrido junto), para a rodada em
/// curso e diz `why` na conversa. `configured` marca a decisão como do dono: ele não religa sozinho. Lê e grava o
/// banco: só dentro de `blocking`. `true` = desligou agora.
fn turn_off(
    st: &AppState,
    store: &Store,
    now: DateTime<Utc>,
    why: &str,
    configured: bool,
    still: impl FnOnce(&Settings) -> bool,
) -> Result<bool, Error> {
    {
        let _guard = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = store.settings()?;
        if !still(&settings) {
            return Ok(false);
        }
        settings.enabled = false;
        settings.enabled_at = None;
        settings.configured |= configured;
        store.save_settings(settings, now)?;
        // Sob a trava: um ligar logo depois não tem a rodada que pediu parada por este desligar.
        st.assistant.stop_round();
    }
    // O desligado já está gravado: a tela e o despachante precisam saber mesmo sem o aviso na conversa.
    let notice = store.add_message(MessageKind::System, why, None, None, now);
    st.assistant.mark_changed();
    if let Some(dispatch) = st.assistant.dispatch() {
        dispatch.settings_changed();
    }
    if let Err(error) = notice {
        tracing::warn!(code = error.code, detail = ?error.detail, "aviso do desligamento do Assistente não gravado");
    }
    Ok(true)
}

/// A boas-vindas, só na conversa vazia (religar não a repete), e a primeira rodada na hora; o despachante limita
/// até onde o `since` dela olha antes do ligar.
fn turned_on(st: &AppState, store: &Store, now: DateTime<Utc>) {
    let welcome = store.messages(None, 1).and_then(|seen| {
        if seen.is_empty() { store.add_message(MessageKind::System, WELCOME, None, None, now).map(drop) } else { Ok(()) }
    });
    if let Err(error) = welcome {
        tracing::warn!(code = error.code, detail = ?error.detail, "boas-vindas do Assistente não gravada");
    }
    st.assistant.mark_changed();
    match st.assistant.dispatch() {
        Some(dispatch) => dispatch.request(RoundTrigger::Manual),
        // Na subida, antes do despachante: ele roda a primeira rodada que faltar quando subir.
        None => tracing::info!(code = "assistant_dispatch_missing", "Assistente ligado antes do despachante; a primeira rodada fica para a subida dele"),
    }
}

/// Antes de gravar uma mudança de integração: o desliga-sozinho em curso, que leu a integração velha, não desliga.
/// O gancho (`integrations_changed`) confere de novo depois dela.
pub fn integrations_changing() {
    INTEGRATIONS.fetch_add(1, Ordering::SeqCst);
}

/// O gancho do registro: uma integração mudou (criada, autorizada, testada, alterada, desligada, apagada ou
/// desconectada), ou o Beta ligou. Uma conferência (`self_check`) por vez; os pedidos que chegam durante ela viram um
/// só, depois dela: cada POST de integração não relê cotas, ferramentas e peers.
pub fn integrations_changed(st: Arc<AppState>) {
    INTEGRATIONS.fetch_add(1, Ordering::SeqCst);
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
            self_check(&st, &probe).await;
            let mut ready = READY.lock().unwrap_or_else(PoisonError::into_inner);
            if !std::mem::take(&mut ready.1) {
                ready.0 = false;
                return;
            }
        }
    });
}

/// O desliga-sozinho, depois o liga-sozinho: outra máquina assume a que se soltou, e quem já tinha integração antes
/// desta versão liga. Quem acabou de se desligar não tenta religar na mesma volta.
async fn self_check(st: &Arc<AppState>, probe: &dyn Probe) {
    let turned_off = auto_disable(st, probe).await.unwrap_or_else(|error| {
        tracing::warn!(code = error.code, detail = ?error.detail, "desliga-sozinho do Assistente falhou");
        false
    });
    if !turned_off && let Err(error) = auto_enable(st, probe).await {
        tracing::warn!(code = error.code, detail = ?error.detail, "liga-sozinho do Assistente falhou");
    }
}

/// A cada `CONFLICT_EVERY`, e a primeira na subida: `self_check` (o login que vence sozinho não passa pelo gancho das
/// integrações), depois a conferência das máquinas ligadas. A conferência roda também logo que esta máquina liga (à
/// mão ou sozinha), pelo `Assistant::changed`.
pub async fn run(st: Arc<AppState>, probe: impl Probe) {
    let mut changed = st.assistant.changed();
    let mut every = tokio::time::interval(CONFLICT_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut was_on = false;
    loop {
        // `st` guarda o emissor do `changed`: o `Err` dele não acontece.
        let due = tokio::select! {
            _ = every.tick() => true,
            _ = changed.changed() => false,
        };
        // A primeira volta do `interval` é na hora: a subida passa aqui.
        if due {
            self_check(&st, &probe).await;
        }
        let on = match with_store(&st, |store| store.settings()).await {
            Ok(settings) => settings.active(),
            Err(error) => {
                tracing::warn!(code = error.code, detail = ?error.detail, "configuração do Assistente ilegível; a conferência das máquinas espera");
                false
            }
        };
        if on && (due || !was_on)
            && let Err(error) = settle_conflict(&st, &probe).await
        {
            tracing::warn!(code = error.code, detail = ?error.detail, "conferência das máquinas do Assistente falhou");
        }
        was_on = on;
    }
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
