//! As marcas da telemetria que não passam pelo estado do servidor: o motor desta vida, o relógio de velocidade, as
//! falhas de saúde e as entradas do terminal. O que é do servidor entra pelo [`Host`].
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::{Arc, OnceLock, Weak};

use hangar_telemetry::Telemetry;
use hangar_telemetry::events::{Code, Dims, Event};

mod health;
mod message;
mod speed;
pub mod terminal;

pub use health::{record_health_now, report_health};
pub use message::{count_message_accepted, message_epoch};
pub use speed::{
    speed_attached, speed_awaits_ready, speed_delivered, speed_forget, speed_knows, speed_launched, speed_needs_profile, speed_opened,
    speed_ready, speed_ready_seen, speed_replied, speed_replied_seen, speed_steps, speed_touch, speed_untouch, speed_unwatch, speed_watch,
    start_uptime, uptime,
};

/// Fatos de `events::CONTEXT`: chave da lista e valor já fechado.
pub type Facts = Vec<(&'static str, String)>;

/// O que as marcas perguntam ao servidor desta vida.
pub trait Host: Send + Sync {
    /// A sessão é só do dono: sem convidado, convite nem par.
    fn owner_session(&self, name: &str) -> bool;
    /// A pasta do diário da telemetria; `None` quando não se grava.
    fn diary_base(&self) -> Option<PathBuf>;
    /// O retrato da sessão pela última lista boa.
    fn session_facts(&self, name: &str) -> Facts;
    /// O retrato da máquina agora. Bloqueante.
    fn machine_facts(&self) -> Facts;
    /// Uma tarefa bloqueante da telemetria caiu.
    fn task_failed(&self);
}

/// O servidor desta vida, sem segurá-lo vivo, e a leitura da carga da máquina.
struct Server {
    host: Weak<dyn Host>,
    pressure: fn(Dims) -> Dims,
}

static INSTALLED: OnceLock<Arc<Telemetry>> = OnceLock::new();
static SERVER: OnceLock<Server> = OnceLock::new();

/// Liga o motor e o servidor desta vida às marcas; só a primeira chamada do processo vale.
pub fn install(telemetry: Arc<Telemetry>, host: Weak<dyn Host>, pressure: fn(Dims) -> Dims) {
    // O servidor antes do motor: marca que já conta sempre acha a leitura da carga.
    let _ = SERVER.set(Server { host, pressure });
    let _ = INSTALLED.set(telemetry);
}

/// O motor desta vida, só contando, para os ganchos que não recebem o estado do servidor (lista, aviso
/// tirado da conversa, sessão caída). Vazio até a subida ligar.
pub fn installed() -> Option<&'static Telemetry> { INSTALLED.get().map(Arc::as_ref).filter(|t| t.enabled()) }

fn host() -> Option<Arc<dyn Host>> { SERVER.get()?.host.upgrade() }

/// A carga de agora nas dimensões da medida; sem servidor ligado (teste), a medida sai sem ela.
fn with_pressure(dims: Dims) -> Dims {
    match SERVER.get() {
        Some(server) => (server.pressure)(dims),
        None => dims,
    }
}

/// A checagem de versão nova do laço periódico: em dia, há versão, falhou (com o código do erro) ou nem foi ao
/// índice (`skipped`, com o portão que segurou).
pub fn update_check(result: &'static str, code: Option<&'static str>) {
    let Some(telemetry) = installed() else { return };
    let mut dims = Dims::new().with("result", Code::known(result, hangar_telemetry::events::UPDATE_CHECK_RESULTS));
    if let Some(code) = code { dims = dims.with("code", Code::fixed(code)); }
    telemetry.count(Event::UpdateCheck, dims, 1);
}

/// O motor dos testes do servidor; `consent` é a resposta gravada (sem resposta, a coleta liga pelo padrão).
#[cfg(any(test, feature = "test-support"))]
pub fn test_telemetry(home: &std::path::Path, consent: bool) -> Arc<Telemetry> {
    let telemetry = Telemetry::for_test(home, Arc::new(chrono::Utc::now));
    telemetry.set_consent(consent).unwrap();
    Arc::new(telemetry)
}

/// O motor de `installed()` nos testes: um por processo, com consentimento; cada teste confere só os
/// códigos dele, porque os outros contam no mesmo motor.
#[cfg(any(test, feature = "test-support"))]
pub fn installed_for_test() -> &'static Telemetry {
    INSTALLED.get_or_init(|| {
        let home = std::env::temp_dir().join(format!("hangar-telemetry-installed-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        test_telemetry(&home, true)
    }).as_ref()
}

/// Os contadores de `event` como (valor da dimensão `key`, contagem).
#[cfg(any(test, feature = "test-support"))]
pub fn counted(telemetry: &Telemetry, event: Event, key: &str) -> Vec<(String, u64)> {
    telemetry.counters().into_iter().filter(|c| c.event == event.as_str())
        .map(|c| (c.dims.get(key).cloned().unwrap_or_default(), c.count)).collect()
}
