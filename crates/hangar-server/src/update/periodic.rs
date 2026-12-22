//! Verificação periódica do modo pacote (o `_auto_update_loop` do Python, sem `git fetch`): a cada
//! hora lê o índice e, com as automações ligadas e versão mais nova publicada, lança o executor.
//! Cada portão que recusa vira um log; a próxima hora tenta de novo.
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::executor::{Args, Origin, StartError, Task};
use super::{Layout, Release};
use crate::accounts::environment::AccountEnvironment;

/// O `_AUTO_UPDATE_INTERVALO` do Python.
pub const INTERVAL: Duration = Duration::from_secs(3600);
/// Adiado, confere de novo cedo para pegar a janela ociosa.
pub const RECHECK: Duration = Duration::from_secs(300);
/// Atualização que falhou segura novas tentativas por 24 h.
const FAILURE_WINDOW: chrono::TimeDelta = chrono::TimeDelta::hours(24);
/// Nada segura a atualização para sempre: nem sessão ou fila que nunca param, nem a entrega incerta cuja
/// desistência não roda (campo ocupado por placeholder de colagem ou rascunho).
pub(crate) const DEFER_CEILING: chrono::TimeDelta = chrono::TimeDelta::hours(24);

/// A última leitura do índice que respondeu, do laço ou da tela de atualização; vale só nesta vida
/// do servidor.
static LAST_CHECK: std::sync::Mutex<Option<chrono::DateTime<chrono::Utc>>> = std::sync::Mutex::new(None);

/// Hora da última verificação de versão nova que deu resposta (tela Status).
pub fn last_check() -> Option<chrono::DateTime<chrono::Utc>> {
    *LAST_CHECK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn note_check() {
    *LAST_CHECK.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(chrono::Utc::now());
}

/// O que um tique pergunta à máquina; o teste troca.
pub trait Machine {
    /// O canal que o Atualizar segue (`super::channel`); `None` fora do modo pacote.
    fn package_channel(&self) -> Option<String>;
    fn automations(&self) -> bool;
    /// O lançador sobe o binário de teste (`super::executor::test_server_bin`).
    fn test_server_bin(&self) -> bool;
    fn state(&self) -> super::StateSnapshot;
    /// A versão publicada quando é mais nova que a instalada.
    fn newer(&self, channel: &str) -> impl Future<Output = Result<Option<String>, String>> + Send;
    /// O que segura a atualização agora (`busy`).
    fn busy(&self) -> impl Future<Output = Result<Option<Busy>, String>> + Send;
    fn launch(&self) -> impl Future<Output = Result<(), String>> + Send;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Tick {
    Launched { version: String },
    Skipped(String),
    Deferred(String),
}

/// O que segura a atualização, do mais forte ao mais fraco.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy { Night, Uncertain, Working, Queue }

impl Busy {
    pub(crate) fn why(self) -> &'static str {
        match self { Busy::Night => "modo noite ligado", Busy::Uncertain => "entrega incerta", Busy::Working => "sessao trabalhando", Busy::Queue => "fila com mensagem esperando" }
    }
}

/// O que segura a atualização nesta máquina; fila ilegível segura como fila esperando.
pub async fn busy_now(list: &crate::list::bridge::ListBridge, state: &crate::state::live::StateEnv) -> Result<Option<Busy>, String> {
    if let Some(home) = list.env().dirs.as_ref().map(|dirs| dirs.home.clone())
        && tokio::task::spawn_blocking(move || crate::night::active(&home, crate::state::monitor::wall_now())).await.unwrap_or(true) {
        return Ok(Some(Busy::Night));
    }
    let produced = list.snapshot().await.map_err(|e| e.code.to_owned())?;
    let working = produced.rows.iter().any(|row| row.state == "working");
    let Some(registry) = state.runtime.get() else { return Ok(working.then_some(Busy::Working)) };
    let files = registry.queue_files().await;
    let queues = tokio::task::spawn_blocking(move || {
        files.into_values().filter_map(|(_, path, created)| queue_hold(&path, created)).collect::<Vec<_>>()
    }).await.map_err(|e| e.to_string())?;
    if queues.contains(&Busy::Uncertain) { return Ok(Some(Busy::Uncertain)); }
    Ok(if working { Some(Busy::Working) } else { queues.first().copied() })
}

/// Ilegível (antivírus, escrita em curso, arquivo estragado) não prova que nada espera: segura como fila,
/// que o teto de 24 h ainda solta, em vez de reiniciar o servidor no escuro.
fn queue_hold(path: &std::path::Path, created: f64) -> Option<Busy> {
    let unreadable = |why: String| {
        if crate::warn_limit::allow(path.to_str(), "update_queue_unreadable") {
            tracing::warn!(path = %path.display(), code = "update_queue_unreadable", "update: fila ilegível segura a atualização: {why}");
        }
        Some(Busy::Queue)
    };
    let state = match crate::runtime::queue::load_state(path) {
        Ok(Some(state)) => state,
        Ok(None) => return None,
        Err(error) => return unreadable(error.to_string()),
    };
    if state.delivery_uncertain() { return Some(Busy::Uncertain); }
    (!crate::runtime::queue::waiting_ids(&state, created).is_empty()).then_some(Busy::Queue)
}

type Time = chrono::DateTime<chrono::FixedOffset>;

/// Desde quando está adiado e quanto esperar até o próximo tique.
pub fn next(since: Option<Time>, outcome: &Tick, now: Time) -> (Option<Time>, Duration) {
    match outcome {
        Tick::Deferred(_) => (Some(since.unwrap_or(now)), RECHECK),
        _ => (None, INTERVAL),
    }
}

/// Desde quando a entrega incerta segura a atualização: conta da primeira vez que ela apareceu.
pub fn next_uncertain(uncertain: Option<Time>, outcome: &Tick, now: Time) -> Option<Time> {
    match outcome {
        Tick::Deferred(why) if why == Busy::Uncertain.why() => Some(uncertain.unwrap_or(now)),
        // Só a máquina lida sem incerta encerra o marco; lista ou índice que falharam não dizem nada.
        Tick::Deferred(why) if why == Busy::Working.why() || why == Busy::Queue.why() => None,
        Tick::Deferred(_) => uncertain,
        _ => None,
    }
}

/// Um tique com o adiamento e a entrega incerta contados juntos (os testes de antes do teto próprio).
pub async fn tick(machine: &impl Machine, now: Time, since: Option<Time>) -> Tick { tick_held(machine, now, since, since).await.0 }

/// Um tique. `now` vem de fora (relógio do teste); `since` é desde quando a atualização está adiada, e
/// `uncertain` desde quando uma entrega incerta a segura. Devolve também o marco da incerta que valeu.
pub async fn tick_held(machine: &impl Machine, now: Time, since: Option<Time>, uncertain: Option<Time>) -> (Tick, Option<Time>) {
    let mut mark = uncertain;
    let tick = tick_inner(machine, now, since, &mut mark).await;
    (tick, mark)
}

async fn tick_inner(machine: &impl Machine, now: Time, since: Option<Time>, uncertain: &mut Option<Time>) -> Tick {
    // Segura enquanto o motivo não completou 24 h; a entrega incerta conta da primeira vez que apareceu. O modo noite tem hora
    // para acabar e segura até lá.
    let holds = |busy: Busy, uncertain: Option<Time>| busy == Busy::Night || (if busy == Busy::Uncertain { uncertain } else { since }).is_none_or(|start| now - start < DEFER_CEILING);
    let skip = |why: &str| Tick::Skipped(why.to_owned());
    // O portão que segurou antes do índice vai à telemetria: sem ele, máquina parada numa versão não diz por quê.
    let gate = |code: &'static str, why: &str| { crate::telemetry_hooks::update_check("skipped", Some(code)); skip(why) };
    let Some(channel) = machine.package_channel() else { return gate("not_package", "fora do modo pacote") };
    // Trocar a versão não troca o binário de teste: o reinício subiria o mesmo, sem pacote para provar.
    if machine.test_server_bin() { return gate("test_server_bin", super::executor::TEST_SERVER); }
    // Como no motor `git`: o automático segue só a main; canal de teste atualiza pelo botão.
    if channel != "latest" { return gate("test_channel", "canal de teste"); }
    if !machine.automations() { return gate("automations_off", "automações desligadas"); }
    let state = machine.state();
    if state.get("fase").and_then(Value::as_str) == Some("rodando") { return gate("already_running", "atualizacao ja rodando"); }
    // Falha passageira (`is_harmless`) não segura.
    if state.get("ok") == Some(&Value::Bool(false)) && !super::is_harmless(state.get("codigo").and_then(Value::as_str).unwrap_or("")) {
        let at = state.get("ts").and_then(Value::as_str).and_then(|ts| chrono::DateTime::parse_from_rfc3339(ts).ok());
        // Hora ilegível abre, como no Python, com aviso.
        if at.is_none() { tracing::warn!("update: hora ilegível no estado da atualização; a janela de repetição não segura"); }
        if at.is_some_and(|at| now - at < FAILURE_WINDOW) { return gate("last_failed_hold", "ultima atualizacao falhou"); }
    }
    // Já adiada, a máquina ainda ocupada responde sem ir ao índice a cada `RECHECK`.
    let early = if since.is_some() { Some(machine.busy().await) } else { None };
    // Lida sem incerta, a de antes acabou: uma nova que apareça durante o índice conta do zero.
    if let Some(Ok(busy)) = &early && !matches!(busy, Some(Busy::Uncertain | Busy::Night)) { *uncertain = None; }
    if let Some(Ok(Some(busy))) = &early && holds(*busy, *uncertain) {
        return Tick::Deferred(busy.why().to_owned());
    }
    let version = match machine.newer(&channel).await {
        Ok(Some(version)) => version,
        Ok(None) => return skip("em dia"),
        // Já adiada, o índice fora não encerra o adiamento nem zera o teto.
        Err(e) if since.is_some() => {
            if since.is_some_and(|since| now - since >= DEFER_CEILING) && crate::warn_limit::allow(None, "update_deferred_index_down") {
                tracing::warn!(code = "update_deferred_index_down", "update: adiada há mais de 24 h e o índice não responde ({e}); segue adiada");
            }
            return Tick::Deferred(format!("índice ilegível: {e}"));
        }
        Err(e) => return Tick::Skipped(format!("índice ilegível: {e}")),
    };
    // A leitura de antes do índice não vale depois dele: durante a busca uma sessão começa ou uma entrega fica incerta.
    let busy = machine.busy().await;
    match busy {
        Ok(None) => {}
        Ok(Some(busy)) if holds(busy, *uncertain) => {
            return Tick::Deferred(busy.why().to_owned());
        }
        Ok(Some(busy)) => tracing::warn!("update: adiada há 24 h ({}); atualiza assim mesmo", busy.why()),
        // Já adiada, não saber se a máquina parou não solta nem zera o teto.
        Err(e) if since.is_some() => {
            if since.is_some_and(|since| now - since >= DEFER_CEILING) && crate::warn_limit::allow(None, "update_deferred_list_down") {
                tracing::warn!(code = "update_deferred_list_down", "update: adiada há mais de 24 h e a lista não responde ({e}); segue adiada");
            }
            return Tick::Deferred(format!("lista indisponível: {e}"));
        }
        Err(e) => return Tick::Skipped(format!("lista indisponível: {e}")),
    }
    match machine.launch().await {
        Ok(()) => Tick::Launched { version },
        Err(e) => Tick::Skipped(format!("executor não lançado: {e}")),
    }
}

/// A máquina de verdade.
pub struct Live {
    pub env: AccountEnvironment,
    pub list: Arc<crate::list::bridge::ListBridge>,
    pub state: Arc<crate::state::live::StateEnv>,
    pub listen: SocketAddr,
    pub client: reqwest::Client,
    pub runtime: crate::config_sync::runtime::RuntimeConfig,
}

impl Live {
    fn layout(&self) -> Layout { Layout::new(&self.env.home) }

}

impl Machine for Live {
    fn package_channel(&self) -> Option<String> {
        matches!(super::http::mode(&self.env.home), super::http::Mode::Package(_)).then(|| super::channel(&self.layout()))
    }

    fn automations(&self) -> bool {
        let value=self.runtime.get("automations");
        let enabled=crate::orchestration::truthy(&value);
        crate::orchestration::codec::discard(value);
        enabled
    }

    fn test_server_bin(&self) -> bool { super::executor::test_server_bin() }

    fn state(&self) -> super::StateSnapshot {
        super::for_screen(&super::state_dir(&self.env.claude_base), &self.layout(), super::running_package().map(|p| p.version.as_str()))
    }

    async fn newer(&self, channel: &str) -> Result<Option<String>, String> {
        // Canal trocado na tela: o publicado no outro vale mesmo com número menor, como no Atualizar; a mesma
        // versão não é troca nenhuma.
        let manifest = super::installed(&self.layout());
        let installed = manifest.as_ref().filter(|m| m.channel == channel).and_then(|m| m.version.parse().ok());
        let release = Release::github(channel);
        let entry = super::check(&self.client, &release, &super::platform(), installed).await
            .inspect_err(|e| crate::telemetry_hooks::update_check("failed", Some(e.code()))).map_err(|e| e.to_string())?;
        note_check();
        let newer = entry.map(|e| e.version).filter(|v| manifest.as_ref().is_none_or(|m| *v != m.version));
        crate::telemetry_hooks::update_check(if newer.is_some() { "available" } else { "up_to_date" }, None);
        Ok(newer)
    }

    async fn busy(&self) -> Result<Option<Busy>, String> { busy_now(&self.list, &self.state).await }

    async fn launch(&self) -> Result<(), String> {
        let (home, claude) = (self.env.home.clone(), self.env.claude_base.clone());
        let args = Args { task: Task::Update { channel: None, origin: Origin::Auto }, listen: self.listen };
        let require_scope = super::http::topology().await == super::restart::Topology::Systemd;
        tokio::task::spawn_blocking(move || {
            super::executor::launch(&home, &claude, &args, require_scope).map(|_| ()).map_err(|e| match e {
                StartError::Busy => "ja rodando".to_owned(),
                StartError::Launch(why) | StartError::Refused(why) => why,
            })
        }).await.map_err(|e| e.to_string())?
    }
}

/// O laço: o primeiro tique depois de um intervalo (nunca na subida). Só o `main` liga.
pub fn spawn(machine: Live) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let (mut since, mut uncertain, mut wait) = (None, None, INTERVAL);
        loop {
            tokio::time::sleep(wait).await;
            let now = chrono::Local::now().fixed_offset();
            let (outcome, mark) = tick_held(&machine, now, since, uncertain).await;
            let first = since.is_none();
            (since, wait) = next(since, &outcome, now);
            uncertain = next_uncertain(mark, &outcome, now);
            match outcome {
                Tick::Launched { version } => tracing::info!(version, "update: atualização automática lançada"),
                Tick::Skipped(why) if why == "fora do modo pacote" || why == "em dia" => tracing::debug!("update: automático: {why}"),
                Tick::Skipped(why) => tracing::info!("update: automático pulado: {why}"),
                Tick::Deferred(why) if first => tracing::info!("update: automático adiado: {why}"),
                Tick::Deferred(why) => tracing::debug!("update: automático ainda adiado: {why}"),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    struct Fake {
        channel: Option<&'static str>,
        automations: bool,
        test_server: bool,
        state: Value,
        newer: Option<&'static str>,
        busy: Option<Busy>,
        list_down: bool,
        index_down: bool,
        // Uma entrega fica incerta enquanto o índice é buscado.
        uncertain_after_index: bool,
        launched: AtomicUsize,
        newer_calls: AtomicUsize,
    }

    impl Default for Fake {
        fn default() -> Fake {
            Fake { channel: Some("latest"), automations: true, test_server: false, state: json!({"fase": "pronto", "ok": true}), newer: Some("0.1.0.9"),
                busy: None, list_down: false, index_down: false, uncertain_after_index: false, launched: AtomicUsize::new(0), newer_calls: AtomicUsize::new(0) }
        }
    }

    impl Machine for Fake {
        fn package_channel(&self) -> Option<String> { self.channel.map(str::to_owned) }
        fn automations(&self) -> bool { self.automations }
        fn test_server_bin(&self) -> bool { self.test_server }
        fn state(&self) -> crate::update::StateSnapshot { self.state.as_object().cloned().unwrap().into() }
        async fn newer(&self, _channel: &str) -> Result<Option<String>, String> {
            self.newer_calls.fetch_add(1, Ordering::SeqCst);
            if self.index_down { Err("index_timeout".into()) } else { Ok(self.newer.map(str::to_owned)) }
        }
        async fn busy(&self) -> Result<Option<Busy>, String> {
            if self.list_down { return Err("list_timeout".into()); }
            if self.uncertain_after_index && self.newer_calls.load(Ordering::SeqCst) > 0 { return Ok(Some(Busy::Uncertain)); }
            Ok(self.busy)
        }
        async fn launch(&self) -> Result<(), String> { self.launched.fetch_add(1, Ordering::SeqCst); Ok(()) }
    }

    fn now() -> chrono::DateTime<chrono::FixedOffset> { chrono::DateTime::parse_from_rfc3339("2026-10-24T12:00:00-03:00").unwrap() }

    async fn launches(fake: Fake) -> usize {
        tick(&fake, now(), None).await;
        fake.launched.load(Ordering::SeqCst)
    }

    #[tokio::test]
    async fn update_periodic_launches_only_with_automations_on_and_a_newer_version() {
        let fake = Fake::default();
        assert_eq!(tick(&fake, now(), None).await, Tick::Launched { version: "0.1.0.9".into() });
        assert_eq!(fake.launched.load(Ordering::SeqCst), 1);
        assert_eq!(launches(Fake { automations: false, ..Fake::default() }).await, 0);
        assert_eq!(launches(Fake { newer: None, ..Fake::default() }).await, 0);
        assert_eq!(launches(Fake { channel: None, ..Fake::default() }).await, 0, "modo desenvolvedor e máquina não migrada");
        assert_eq!(launches(Fake { channel: Some("beta"), ..Fake::default() }).await, 0);
        assert_eq!(launches(Fake { state: json!({"fase": "rodando"}), ..Fake::default() }).await, 0);
    }

    #[tokio::test]
    async fn update_periodic_skips_while_a_test_server_is_up() {
        let fake = Fake { test_server: true, ..Fake::default() };
        assert_eq!(tick(&fake, now(), None).await, Tick::Skipped(crate::update::executor::TEST_SERVER.into()));
        assert_eq!((fake.newer_calls.load(Ordering::SeqCst), fake.launched.load(Ordering::SeqCst)), (0, 0), "nem vai ao índice");
    }

    #[tokio::test]
    async fn update_periodic_waits_a_day_after_a_failure() {
        let failed = |ts: &str| Fake { state: json!({"fase": "pronto", "ok": false, "ts": ts}), ..Fake::default() };
        assert_eq!(launches(failed("2026-10-24T08:00:00-03:00")).await, 0, "falhou há 4 h");
        assert_eq!(launches(failed("2026-10-23T11:00:00-03:00")).await, 1, "falhou há 25 h");
        assert_eq!(launches(failed("lixo")).await, 1, "hora ilegível abre, como no Python");
    }

    /// A rodada de uma vida anterior parada pela máquina desligada não falhou em nada: o mesmo tique lança.
    /// O índice que não respondeu também não trocou nada, e o próprio tique o lê antes de lançar.
    #[tokio::test]
    async fn update_periodic_does_not_hold_after_an_interrupted_round_or_an_unread_index() {
        let ended = |codigo: &str| Fake { state: json!({"fase": "pronto", "ok": false, "codigo": codigo, "ts": "2026-10-24T11:00:00-03:00"}), ..Fake::default() };
        assert_eq!(launches(ended(crate::update::INTERRUPTED)).await, 1);
        assert_eq!(launches(ended("update_index_unreachable")).await, 1, "504 do GitHub no índice");
        assert_eq!(launches(ended("update_download_unreachable")).await, 1, "conexão caída no meio do pacote");
        assert_eq!(launches(ended("update_index_unavailable")).await, 0, "índice quebrado na publicação segura 24 h");
        assert_eq!(launches(ended("update_restart_wmi_unavailable")).await, 1, "reinício que o WMI recusou antes de parar algo");
        assert_eq!(launches(ended("update_restart_failed")).await, 0, "reinício que falhou por outro motivo segura 24 h");
        assert_eq!(launches(ended(crate::update::ABANDONED)).await, 0, "abandonada nesta vida segura 24 h");
    }

    #[tokio::test]
    async fn update_periodic_defers_while_a_session_works_a_queue_waits_or_a_delivery_is_uncertain() {
        for (busy, why) in [(Busy::Working, "sessao trabalhando"), (Busy::Queue, "fila com mensagem esperando"), (Busy::Uncertain, "entrega incerta")] {
            let fake = Fake { busy: Some(busy), ..Fake::default() };
            assert_eq!(tick(&fake, now(), None).await, Tick::Deferred(why.into()));
            assert_eq!(fake.launched.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn update_periodic_ceiling_releases_work_queue_and_a_stuck_uncertain_delivery() {
        let run = |busy, hours| async move {
            tick(&Fake { busy: Some(busy), ..Fake::default() }, now(), Some(now() - chrono::TimeDelta::hours(hours))).await
        };
        assert_eq!(run(Busy::Working, 23).await, Tick::Deferred("sessao trabalhando".into()), "adiado há 23 h ainda segura");
        assert_eq!(run(Busy::Working, 24).await, Tick::Launched { version: "0.1.0.9".into() });
        assert_eq!(run(Busy::Queue, 25).await, Tick::Launched { version: "0.1.0.9".into() });
        assert_eq!(run(Busy::Uncertain, 23).await, Tick::Deferred("entrega incerta".into()), "incerta há 23 h ainda segura");
        // A desistência não roda com o campo ocupado (placeholder de colagem, rascunho): sem teto a máquina nunca atualizava.
        assert_eq!(run(Busy::Uncertain, 24).await, Tick::Launched { version: "0.1.0.9".into() }, "incerta há 24 h solta");
    }

    #[test]
    fn update_periodic_rechecks_every_5_minutes_while_deferred() {
        let (later, deferred) = (now() + chrono::TimeDelta::minutes(5), Tick::Deferred("sessao trabalhando".into()));
        assert_eq!(next(None, &deferred, now()), (Some(now()), RECHECK));
        assert_eq!(next(Some(now()), &deferred, later), (Some(now()), RECHECK), "o adiamento conta desde o primeiro");
        assert_eq!(next(Some(now()), &Tick::Launched { version: "0.1.0.9".into() }, later), (None, INTERVAL));
        assert_eq!(next(Some(now()), &Tick::Skipped("em dia".into()), later), (None, INTERVAL));
    }

    #[tokio::test]
    async fn update_periodic_unknown_busy_keeps_a_deferral_without_resetting_the_ceiling() {
        let down = || Fake { list_down: true, ..Fake::default() };
        assert!(matches!(tick(&down(), now(), Some(now() - chrono::TimeDelta::hours(23))).await, Tick::Deferred(_)), "já adiada, segue adiada");
        assert!(matches!(tick(&down(), now(), None).await, Tick::Skipped(_)), "sem adiamento, só pula como antes");
        let (since, wait) = next(Some(now()), &tick(&down(), now(), Some(now())).await, now());
        assert_eq!((since, wait), (Some(now()), RECHECK), "o teto conta do primeiro adiamento");
    }

    #[tokio::test]
    async fn update_periodic_busy_deferral_does_not_fetch_the_index() {
        let since = Some(now() - chrono::TimeDelta::hours(1));
        let busy = Fake { busy: Some(Busy::Working), ..Fake::default() };
        assert!(matches!(tick(&busy, now(), since).await, Tick::Deferred(_)));
        assert_eq!(busy.newer_calls.load(Ordering::SeqCst), 0, "ocupada, nem vai ao índice");
    }

    #[tokio::test]
    async fn update_periodic_unreadable_index_keeps_the_deferral_start() {
        let first = now() - chrono::TimeDelta::hours(23);
        // Livre agora: o tique chega ao índice, que está fora.
        let down = Fake { index_down: true, ..Fake::default() };
        let (since, _) = next(Some(first), &tick(&down, now(), Some(first)).await, now());
        assert_eq!(down.newer_calls.load(Ordering::SeqCst), 1, "foi ao índice");
        assert_eq!(since, Some(first), "índice fora não zera o teto de 24 h");
        let later = now() + chrono::TimeDelta::hours(1);
        let queued = Fake { busy: Some(Busy::Queue), ..Fake::default() };
        assert_eq!(tick(&queued, later, since).await, Tick::Launched { version: "0.1.0.9".into() });
    }

    #[tokio::test]
    async fn update_periodic_uncertain_counts_its_own_24h_not_the_older_deferral() {
        // Adiada há 24 h por sessão trabalhando; a entrega que acabou de ficar incerta não solta o reinício.
        let old = now() - chrono::TimeDelta::hours(24);
        let fake = Fake { busy: Some(Busy::Uncertain), ..Fake::default() };
        assert_eq!(tick_held(&fake, now(), Some(old), None).await.0, Tick::Deferred(Busy::Uncertain.why().to_owned()));
        assert_eq!(tick_held(&fake, now(), Some(old), Some(now() - chrono::TimeDelta::hours(23))).await.0, Tick::Deferred(Busy::Uncertain.why().to_owned()));
        assert_eq!(tick_held(&fake, now(), Some(old), Some(old)).await.0, Tick::Launched { version: "0.1.0.9".into() });
        let held = Tick::Deferred(Busy::Uncertain.why().to_owned());
        assert_eq!(next_uncertain(None, &held, now()), Some(now()), "começa na primeira vez");
        assert_eq!(next_uncertain(Some(old), &held, now()), Some(old), "segue do começo");
        assert_eq!(next_uncertain(Some(old), &Tick::Deferred(Busy::Working.why().to_owned()), now()), None, "resolvida, acaba");
        // Leitura que falhou não diz que a incerta acabou: o marco fica.
        assert_eq!(next_uncertain(Some(old), &Tick::Deferred("lista indisponível: list_timeout".into()), now()), Some(old));
        assert_eq!(next_uncertain(Some(old), &Tick::Deferred("índice ilegível: index_timeout".into()), now()), Some(old));
        // Incerta antiga resolvida antes do índice e outra nova depois dele: a nova conta do zero.
        let renewed = Fake { uncertain_after_index: true, ..Fake::default() };
        let (outcome, mark) = tick_held(&renewed, now(), Some(old), Some(old)).await;
        assert_eq!(outcome, Tick::Deferred(Busy::Uncertain.why().to_owned()), "marco velho não solta a incerta nova");
        assert_eq!(next_uncertain(mark, &outcome, now()), Some(now()));
    }

    #[tokio::test]
    async fn update_periodic_past_the_ceiling_rereads_busy_after_the_index() {
        // Livre antes do índice, incerta depois dele: a leitura nova segura a atualização.
        let first = now() - chrono::TimeDelta::hours(23);
        let fake = Fake { uncertain_after_index: true, ..Fake::default() };
        assert_eq!(tick(&fake, now(), Some(first)).await, Tick::Deferred(Busy::Uncertain.why().to_owned()));
        assert_eq!(fake.launched.load(Ordering::SeqCst), 0);
        // Teto vencido por sessão trabalhando: a incerta nova depois do índice ainda segura.
        let late = Fake { busy: Some(Busy::Working), uncertain_after_index: true, ..Fake::default() };
        let old = Some(now() - chrono::TimeDelta::hours(25));
        assert_eq!(tick_held(&late, now(), old, None).await.0, Tick::Deferred(Busy::Uncertain.why().to_owned()));
        assert_eq!(late.launched.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn update_periodic_unreadable_queue_holds_like_a_waiting_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fila.json");
        assert_eq!(queue_hold(&path, 0.0), None, "sem arquivo, nada espera");
        std::fs::write(&path, b"{estragado").unwrap();
        assert_eq!(queue_hold(&path, 0.0), Some(Busy::Queue));
    }
}
