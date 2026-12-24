//! Sonho da memória (`crates/hangar-dream`): uma máquina, a escolhida, relê de noite as transcrições
//! de todas e corrige a pasta `memory/` do Claude Code de cada projeto. Aqui ficam o relógio, o
//! modelo pelo `claude` CLI, as rotas e as chamadas aos peers.

pub mod cli;
pub(crate) mod forget;
pub mod inventory;
pub mod peers;
pub mod progress;
pub mod round;
pub mod routes;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};

use chrono::Utc;
use hangar_dream::config::Config;
use hangar_dream::state::State;
use tokio::sync::Notify;

use crate::host::MemoryState;

pub struct Paths {
    pub dir: PathBuf,
}

impl Paths {
    pub fn of(st: &MemoryState) -> Self {
        Self { dir: st.hangar_dir.join("dream") }
    }
    pub fn config(&self) -> PathBuf {
        self.dir.join("config.json")
    }
    pub fn state(&self) -> PathBuf {
        self.dir.join("state.json")
    }
    pub fn runs(&self) -> PathBuf {
        self.dir.join("runs")
    }
    pub fn work(&self) -> PathBuf {
        self.dir.join("work")
    }
}

/// Id desta máquina no `servidor::sessao`; sem id, `local`.
pub fn this_machine(st: &MemoryState) -> String {
    machine_name(st.current_server_id())
}

/// [`this_machine`] para quem já tem o id do servidor.
pub fn machine_name(server_id: String) -> String {
    if server_id.is_empty() { "local".into() } else { server_id }
}

/// Serializa leitura, alteração e gravação de `dream/config.json` entre `/api/dream/config` e `api_keys`.
static CONFIG_LOCK: LazyLock<Mutex<()>> = LazyLock::new(Default::default);

pub(crate) fn with_config_lock<R>(f: impl FnOnce() -> R) -> R {
    let _guard = CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

pub(crate) fn load_config(st: &MemoryState) -> Result<Config, String> {
    Config::load(&Paths::of(st).config()).map_err(|e| format!("dream_config_unreadable: {e}"))
}

pub(crate) fn load_state(st: &MemoryState) -> Result<State, String> {
    State::load(&Paths::of(st).state()).map_err(|e| format!("dream_state_unreadable: {e}"))
}

/// A troca da beta e cada escrita antiga disputam a mesma trava.
async fn native_guard(dir: &std::path::Path, generation: Option<u64>) -> Result<std::fs::File, String> {
    let path = dir.to_owned();
    let guard = tokio::task::spawn_blocking(move || hangar_memory::settings::dream_guard(&path))
        .await.map_err(|_| "dream_io")?.map_err(|_| "dream_io")?;
    let settings = hangar_memory::settings::read(dir).map_err(|_| "dream_io")?;
    if settings.enabled || generation.is_some_and(|old| old != settings.generation) {
        return Err("dream_memory_changed".into());
    }
    Ok(guard)
}

/// Serializa ler-mudar-gravar do `state.json` nas rotas e a marcação da rodada: sem ela, duas gravações
/// partem do mesmo estado velho e uma apaga a outra, ou a rodada começa entre a conferência e a gravação.
static STATE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(Default::default);

pub(crate) fn with_state_lock<R>(f: impl FnOnce() -> R) -> R {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

/// Rodada em andamento (uma por servidor): o `run_id`.
pub(crate) static RUNNING: LazyLock<Mutex<Option<String>>> = LazyLock::new(Default::default);
/// A configuração mudou: o relógio refaz a conta do próximo horário.
pub(crate) static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);

pub fn spawn(st: Arc<MemoryState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        st.host.ready().await;
        loop {
            let wait = match next_wait(&st) {
                Ok(Some(wait)) => wait,
                Ok(None) => {
                    WAKE.notified().await;
                    continue;
                }
                // A leitura que falhou pode passar sozinha: esperar por uma mudança pararia o sonho de vez.
                Err(code) => {
                    st.diag.record_line(serde_json::json!({"evento": "dream.schedule_unreadable", "nivel": "aviso", "codigo": code}));
                    tokio::select! {
                        () = tokio::time::sleep(RETRY_AFTER_FAILURE) => {}
                        () = WAKE.notified() => {}
                    }
                    continue;
                }
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = WAKE.notified() => continue,
            }
            if let Err(e) = round::run(&st, round::Options::nightly()).await {
                st.diag.record_line(serde_json::json!({"evento": "dream.round_failed", "nivel": "aviso", "codigo": code_of(&e)}));
                // Sem isto a próxima espera sai zero (o horário conta da rodada anterior) e o laço gira.
                tokio::select! {
                    () = tokio::time::sleep(RETRY_AFTER_FAILURE) => {}
                    () = WAKE.notified() => {}
                }
            }
        }
    })
}

const RETRY_AFTER_FAILURE: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Antes do motivo da IA da Memória, que falhou antes do pagador do Sonho. Os apps separam por ela.
pub(crate) const MEMORY_AI_MARK: &str = "memory_ai:";

/// Só o código (`dream_xxx`) vai ao diário e ao estado: o detalhe pode trazer texto da conversa.
/// A recusa da conferência é exceção: o motivo é nosso (arquivo, contagem) e sem ele não se sabe o que
/// recusou. A que `after_memory_ai` montou passa inteira; a marca solta no texto de um erro não basta.
pub(crate) fn code_of(error: &str) -> String {
    if let Some((first, why)) = error.rsplit_once(MEMORY_AI_MARK)
        && matches!(why, " provider" | " cut" | " refused")
        && let Some(code) = first.strip_suffix(": ").or_else(|| first.strip_suffix("; "))
        && code_of(code) == code
    {
        return error.to_owned();
    }
    if error.starts_with("dream_rejected:") {
        return error.chars().take(240).collect();
    }
    error.split(':').next().unwrap_or("dream_failed").trim().to_string()
}

/// Quanto falta para o próximo sonho; `None` = esta máquina não sonha (desligado ou outra escolhida).
/// O erro é o código do que não deu para ler agora.
fn next_wait(st: &MemoryState) -> Result<Option<std::time::Duration>, String> {
    let zone = iana_time_zone::get_timezone().ok().and_then(|z| z.parse().ok());
    next_wait_at(st, Utc::now(), zone)
}

fn next_wait_at(st: &MemoryState, now: chrono::DateTime<Utc>, zone: Option<chrono_tz::Tz>) -> Result<Option<std::time::Duration>, String> {
    let config = load_config(st).map_err(|e| code_of(&e))?;
    if !config.enabled || config.machine != this_machine(st) {
        return Ok(None);
    }
    let Some(zone) = zone else {
        st.diag.report("dream.no_timezone", "", "dream_no_timezone", "fuso da máquina ilegível; o sonho noturno não agenda");
        return Err("dream_no_timezone".into());
    };
    let schedule = hangar_scheduled_tasks::Schedule::Weekly { time: config.hour.clone(), weekdays: (0..7).collect() };
    // Sem rodada anterior conta de agora: ligar o sonho espera o próximo horário, não sonha na hora.
    let last = match load_state(st) {
        Ok(state) => state.last_round_at,
        Err(e) => {
            st.diag.record_line(serde_json::json!({"evento": "dream.state_unreadable", "nivel": "aviso", "codigo": code_of(&e)}));
            None
        }
    }
    .unwrap_or(now);
    let next = hangar_scheduled_tasks::next_run(&schedule, last, &zone).ok().flatten().ok_or("dream_no_next_run")?;
    Ok(Some((next - now).to_std().unwrap_or_default()))
}
