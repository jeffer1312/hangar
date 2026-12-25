//! A pergunta das rotas à transferência: a sessão está no meio de uma troca?
use hangar_api::session::SessionRow;

use super::local_transfers::session_phase;

/// Por que não deu para saber se a sessão está em transferência; cada rota diz isso do seu jeito.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferCheckError { Identity, Life, Interrupted, Read }

/// Transferência ainda em curso para `name`, pelas linhas já descobertas; sem linha, pela vida do pane.
pub(crate) async fn transfer_active(env: &super::bridge::ListEnv, name: &str, rows: Vec<SessionRow>) -> Result<bool, TransferCheckError> {
    let dirs = env.dirs.clone().ok_or(TransferCheckError::Identity)?;
    let row = rows.into_iter().find(|row| row.name == name);
    let birth = if row.is_none() {
        env.mux.list_panes().await.map_err(|_| TransferCheckError::Life)?
            .into_iter().find(|pane| pane.session == name).and_then(|pane| pane.session_created)
    } else { None };
    let (name, program) = (name.to_owned(), env.capture_program.clone());
    tokio::task::spawn_blocking(move || {
        use crate::share::life_probe::LifeProbe;
        let life = if row.is_none() {
            let key = crate::share::life_probe::MuxProbe::new(program, dirs.home.clone()).sidecar(&name).map(|(key, _)| key);
            super::links::session_life(key.as_deref(), birth)
        } else { None };
        session_phase(&dirs.home, &name, row.as_ref(), life.as_deref())
            .map(|phase| phase.is_some_and(|phase| !matches!(phase.as_str(), "complete" | "rejected" | "rolled_back")))
            .map_err(|_| TransferCheckError::Read)
    }).await.map_err(|_| TransferCheckError::Interrupted)?
}
