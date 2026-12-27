//! Grupos de sessões (pareamento): arquivos em `.hangar-pair` e as regras sobre eles.
pub mod bridge;
pub mod child_hold;
pub(crate) mod notice_hold;
pub mod context_cmd;
pub mod convert;
pub mod coord_parent;
pub mod exit;
pub mod fed_exit;
pub mod fed_notice;
pub mod federation;
pub mod idle_parent;
pub mod legacy;
pub mod link_orphans;
pub mod link_return;
pub use hangar_runtime::groups::link_state;
pub mod local;
pub mod model;
pub mod orq;
pub mod outbox;
pub mod peers;
pub mod routes;
pub mod service;
pub mod store;
pub mod sweep;
pub mod tag;
pub mod text;

use std::path::PathBuf;
use std::sync::Arc;

use crate::list::discover_other::Dirs;
use service::{GroupService, OrqFacts};
use store::PairDir;

/// Serviço do processo sobre o `.hangar-pair` da conta padrão (`settings.projects_dir.parent`, a
/// pasta `claude` da lista). Arquivo de contratos vem do Python (`HANGAR_PAIR_ARCHIVE`) e o id da
/// máquina de quem monta o `AppState` (o `main` lê `HANGAR_SERVER_ID`); sem as pastas da lista não há serviço.
pub fn from_env(dirs: Option<&Dirs>, server_id: String, orq: Arc<dyn OrqFacts>, list: Arc<crate::list::bridge::ListBridge>, diary: crate::diag::DiagClient, mission: Arc<hangar_mission::Store>) -> Option<Arc<GroupService>> {
    let dirs = dirs?;
    let var = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
    // Mesmo padrão do `pair._arquivo_dir`: o cofre `~/.hangar`, não a conta.
    let archive = var("HANGAR_PAIR_ARCHIVE").map(PathBuf::from).unwrap_or_else(|| dirs.home.join(".hangar").join("pair-arquivo"));
    let dir = PairDir::new(dirs.claude.join(".hangar-pair"), archive);
    // As outras máquinas guardam esta pelo id antigo; quem recusa as operações é quem as faz.
    match dir.identity_check(&server_id) {
        Ok(None) => {}
        Ok(Some(changed)) => tracing::error!(code = "erro_grupo_identificador_trocado", saved = %changed.saved, current = %changed.current,
            "groups: CP_SERVER_ID trocado com grupo entre máquinas vivo"),
        Err(error) => tracing::warn!(code = "groups_identity_unreadable", error = &error as &dyn std::error::Error, "groups: a identidade gravada não foi lida"),
    }
    // Mudou o grupo: a lista relê o disco na hora, em vez de servir a descoberta de até 1 s atrás, e
    // o retorno da filha ligada confere se passou a ter filha para vigiar.
    let home=dirs.home.clone();
    let program=list.env().capture_program.clone();
    let service = GroupService::new(dir.clone(), orq, server_id).with_diary(diary);
    let turn=Arc::new(std::sync::Mutex::new(()));
    Some(Arc::new(service.with_change_hook(Arc::new(move || {
        list.invalidate();link_return::wake();
        // O hook roda sob o lock de grupo; tmux e trava do mission.json vão para fora do runtime, em fila
        // para que a última leitura do disco seja a gravada.
        let (dir,mission,home,program,turn)=(dir.clone(),mission.clone(),home.clone(),program.clone(),turn.clone());
        let sync=move || {
            let _turn=turn.lock().unwrap_or_else(|e|e.into_inner());
            match dir.sidecars().map_err(|error|error.to_string()).and_then(|sidecars|
                mission.sync_groups(&crate::mission_notify::ticket_groups(&home,&program,sidecars)).map(|_|()).map_err(|error|error.to_string())) {
                Ok(())=>{},
                Err(_)=>tracing::warn!(code="ticket_group_sync_failed","não foi possível gravar os participantes dos tickets"),
            }
        };
        match tokio::runtime::Handle::try_current() {Ok(runtime)=>{runtime.spawn_blocking(sync);},Err(_)=>sync()}
    }))))
}

/// O livro das outras máquinas é resolvido no Rust, no mesmo lugar das rotas e do CLI.
pub fn peers_from_env() -> peers::PeerClient {
    let home = crate::accounts::environment::AccountEnvironment::capture().home;
    let backend = crate::session_open::cli::backend_dir();
    let path = match crate::user_data::path(&home, backend.as_deref(), "peers.json") {
        Ok(path) => path,
        Err(error) => { tracing::warn!(code="peers_unreadable", error = &error as &dyn std::error::Error, "não consegui resolver o livro das máquinas"); None }
    };
    peers::PeerClient::new(peers::PeerBook::new(path))
}
