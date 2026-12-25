//! A carga e a memória da máquina nas dimensões de uma medida de tempo, e a amostra do processador no Windows.
use std::sync::{LazyLock, Mutex};

use hangar_telemetry::events;

/// A carga e a memória livre de agora nas dimensões de uma medida de tempo: sem disco, barato a cada medida.
pub fn with_pressure(dims: events::Dims) -> events::Dims {
    let (load, cpu, mem) = pressure();
    events::with_pressure(dims, load, cpu, mem)
}

/// O teste não lê a máquina de verdade: a faixa sairia diferente a cada rodada.
fn pressure() -> (Option<f64>, Option<f32>, Option<u64>) {
    if hangar_core::process::cargo_test_binary() { return (None, None, None); }
    use sysinfo::{CpuRefreshKind, MemoryRefreshKind, System};
    static SYSTEM: LazyLock<Mutex<System>> = LazyLock::new(|| {
        let mut system = System::new();
        system.refresh_cpu_list(CpuRefreshKind::nothing());
        Mutex::new(system)
    });
    let mut system = SYSTEM.lock().unwrap_or_else(|e| e.into_inner());
    system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    let mem = (system.total_memory() > 0).then(|| system.available_memory().saturating_mul(100) / system.total_memory());
    let cpus = system.cpus().len();
    let load = (!cfg!(windows) && cpus > 0).then(|| System::load_average().one / cpus as f64);
    (load, load.is_none().then(cpu_pct).flatten(), mem)
}

/// O Windows não tem carga média: uso dos últimos segundos, de uma amostra a cada 5 s numa tarefa só. Medir entre
/// duas leituras avulsas daria a média desde a falha ou a medida anterior, que pode ter sido horas antes.
#[cfg(windows)]
static CPU_PCT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);

/// Liga a amostra do processador no runtime principal (um runtime de vida curta a levaria junto ao acabar).
#[cfg(windows)]
pub fn start_cpu_sampler() {
    static SAMPLER: std::sync::Once = std::sync::Once::new();
    SAMPLER.call_once(|| drop(tokio::spawn(async {
        let mut system = sysinfo::System::new();
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
        tick.tick().await;
        system.refresh_cpu_usage();
        loop {
            tick.tick().await;
            // Coleta desligada: ninguém lê a amostra; a primeira depois de religar sai da média desde a última.
            if hangar_telemetry_marks::installed().is_none() { continue; }
            system.refresh_cpu_usage();
            CPU_PCT.store(system.global_cpu_usage().to_bits(), std::sync::atomic::Ordering::Relaxed);
        }
    })));
}

#[cfg(not(windows))]
pub fn start_cpu_sampler() {}

#[cfg(windows)]
pub fn cpu_pct() -> Option<f32> {
    Some(CPU_PCT.load(std::sync::atomic::Ordering::Relaxed)).filter(|bits| *bits != u32::MAX).map(f32::from_bits)
}

#[cfg(not(windows))]
pub fn cpu_pct() -> Option<f32> { None }
