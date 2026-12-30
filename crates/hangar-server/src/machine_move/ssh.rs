//! O SSH desta máquina como caminho do pacote: endereço direto, SSH, Hangar Connect.
use crate::groups::peers::{PeerClient, SshLogin};
use crate::routes::AppState;

/// `None`: sem `ssh` no PATH do servidor.
async fn login(st: &AppState) -> Option<SshLogin> {
    let env = st.accounts.env.clone();
    tokio::task::spawn_blocking(move || {
        let program = crate::cli_probe::resolve_program("ssh", &env)?;
        let hosts = hangar_computer_control_setup::ssh_hosts(&hangar_computer_control_setup::Paths::new(env.home.clone(), Vec::new()));
        // A autoridade do servidor não vai ao ssh nem ao que ele abre.
        let kept = env.base.iter().filter(|(key, _)| !hangar_core::terminal_process::PRIVATE_ENV_KEYS.contains(&key.as_str()));
        Some(SshLogin { program, keygen: crate::cli_probe::resolve_program("ssh-keygen", &env), env: kept.map(|(key, value)| (key.clone(), value.clone())).collect(), hosts })
    }).await.ok().flatten()
}

/// O pacote para `machine` iria por SSH agora.
pub(super) async fn likely(st: &AppState, machine: &str) -> bool {
    match login(st).await { Some(login) => st.peers.might_go_by_ssh(machine, &login).await, None => false }
}

/// O cliente de um envio; o SSH dele dura enquanto ele viver.
pub(super) async fn sender(st: &AppState, machine: &str) -> PeerClient {
    match login(st).await { Some(login) => st.peers.with_ssh(machine, login), None => st.peers.as_ref().clone() }
}
