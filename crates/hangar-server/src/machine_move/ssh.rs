//! O SSH desta máquina como caminho do pacote: endereço direto, SSH, Hangar Connect.
use std::sync::Arc;

use crate::groups::peers::{PeerClient, SshLogin, Tunnel};
use crate::routes::AppState;

/// `None`: sem `ssh` no PATH do servidor.
async fn login(st: &AppState) -> Option<SshLogin> {
    let env = st.accounts.env.clone();
    tokio::task::spawn_blocking(move || {
        let program = crate::cli_probe::resolve_program("ssh", &env)?;
        let hosts = hangar_computer_control_setup::ssh_hosts(&hangar_computer_control_setup::Paths::new(env.home.clone(), Vec::new()));
        // A autoridade do servidor não vai ao ssh nem ao que ele abre.
        let kept = env.base.iter().filter(|(key, _)| !hangar_core::terminal_process::PRIVATE_ENV_KEYS.contains(&key.as_str()));
        Some(SshLogin { program, env: kept.map(|(key, value)| (key.clone(), value.clone())).collect(), hosts })
    }).await.ok().flatten()
}

/// Por onde o pacote para `machine` iria agora, para a tela.
pub(super) async fn route(st: &AppState, machine: &str) -> Option<&'static str> {
    let usual = st.peers.upload_route(machine).await?;
    match login(st).await {
        Some(login) if st.peers.goes_by_ssh(machine, &login).await => Some("ssh"),
        _ => Some(usual),
    }
}

/// O cliente do envio, pelo túnel quando o endereço direto não abre. O túnel dura enquanto o par viver.
pub(super) async fn sender(st: &AppState, machine: &str) -> (Arc<PeerClient>, Option<Tunnel>) {
    let tunnel = match login(st).await { Some(login) => st.peers.ssh_tunnel(machine, &login).await, None => None };
    let peers = tunnel.as_ref().map_or_else(|| st.peers.clone(), |tunnel| Arc::new(st.peers.through(machine, tunnel.base())));
    (peers, tunnel)
}
