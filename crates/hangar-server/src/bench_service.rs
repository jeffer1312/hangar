//! Liga a bancada (`hangar-bench`) ao servidor: as sessões da rodada abrem no próprio servidor, a rodada marcada
//! ativa volta na subida e o fim vira aviso no celular.
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use crate::routes::AppState;

/// Quanto a retomada espera o restauro das sessões antes de seguir sem ele.
const RESTORATION_DEADLINE: Duration = Duration::from_secs(300);

/// De quanto em quanto o servidor relê se a bancada tem uso: a rodada pelo terminal e o `competitors.toml` escrito à
/// mão não passam por ele, e o app esconde a página até saber.
const AVAILABLE_EVERY: Duration = Duration::from_secs(30);

/// As sessões abrem pelo loopback quando o servidor escuta em todas as interfaces. O build `bench-demo` já nasce com
/// as sessões simuladas (`AppState::build`).
pub(crate) fn bind(state: &AppState, local: SocketAddr) {
    #[cfg(feature = "bench-demo")]
    let _ = (state, local);
    #[cfg(not(feature = "bench-demo"))]
    {
        let host = match local.ip() {
            ip if ip.is_unspecified() && ip.is_ipv6() => SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, local.port())),
            ip if ip.is_unspecified() => SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, local.port())),
            _ => local,
        };
        if let Err(error) = state.bench.bind_http(&format!("http://{host}"), state.cfg.auth_token.clone()) {
            tracing::warn!(code = "bench_bind_failed", %error, "bancada sem como abrir sessões");
        }
    }
}

/// A bancada já tem uso neste servidor (`hangar_bench::Service::available`), lido fora do laço do servidor.
pub(crate) async fn available(state: &AppState) -> bool {
    let bench = state.bench.clone();
    tokio::task::spawn_blocking(move || bench.available()).await.unwrap_or_else(|error| {
        tracing::warn!(code = "bench_available_failed", %error, "leitura da bancada caiu; a novidade dela fica de fora");
        false
    })
}

/// Depois do restauro das sessões (a retomada fecha pelo nome as que sobraram da queda), a rodada marcada ativa volta;
/// cada fim que não é o Parar do dono vira aviso. O uso da bancada é relido de tempos em tempos.
pub(crate) fn spawn(state: Arc<AppState>, restoration: crate::startup::Readiness) -> tokio::task::JoinHandle<()> {
    // Antes de as rotas abrirem: a rodada que começa e termina enquanto o restauro corre ainda vira aviso.
    let mut feed = state.bench.subscribe();
    let mut told = feed.borrow_and_update().finished.clone();
    tokio::spawn(async move {
        let ready = async {
            state.startup.wait().await;
            restoration.wait().await;
        };
        if tokio::time::timeout(RESTORATION_DEADLINE, ready).await.is_err() {
            tracing::warn!(code = "bench_restoration_timeout", "restauro das sessões sem fim; a bancada retoma sem ele");
        }
        state.bench.boot().await;
        let mut reread = tokio::time::interval(AVAILABLE_EVERY);
        reread.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                changed = feed.changed() => if changed.is_err() { break },
                _ = reread.tick() => {
                    let bench = state.bench.clone();
                    if let Err(error) = tokio::task::spawn_blocking(move || bench.note_available()).await {
                        tracing::warn!(code = "bench_available_failed", %error, "releitura do uso da bancada caiu");
                    }
                    continue;
                }
            }
            let finished = feed.borrow_and_update().finished.clone();
            if finished == told {
                continue;
            }
            told.clone_from(&finished);
            let Some(end) = finished.filter(|end| matches!(end.state, hangar_bench::Phase::Done | hangar_bench::Phase::Interrupted)) else { continue };
            match crate::push::send::Sender::from_state(state.clone()) {
                Ok(sender) => sender.bench(&state.current_server_id(), &end.run_id, &end.text),
                Err(code) => tracing::warn!(code, "aviso do fim da bancada sem push"),
            }
        }
    })
}
