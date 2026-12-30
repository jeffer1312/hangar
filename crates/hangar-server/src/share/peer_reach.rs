//! Se a máquina do outro lado de cada par de fora abre daqui. O par pode nascer ou ficar funcionando num sentido só, e
//! sem esta conferência quem manda recado só descobre pela falha do envio.
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use super::ShareState;
use crate::share_reach::{OPEN_PAGE, Probe, online};

pub const EVERY: Duration = Duration::from_secs(60);
/// Queda de um instante não vira aviso: só a segunda falha seguida conta.
const CONFIRM_AFTER: Duration = Duration::from_secs(5);
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

pub const CERTIFICATE: &str = "certificate";
pub const OFFLINE: &str = "offline";

/// Endereço da máquina de fora e o motivo de ela não abrir; quem abre não está aqui.
#[derive(Default)]
pub struct PeerReach { down: Mutex<HashMap<String, &'static str>>, round: tokio::sync::Mutex<()> }

impl PeerReach {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, &'static str>> { self.down.lock().unwrap_or_else(|e| e.into_inner()) }

    pub fn down(&self, address: &str) -> Option<&'static str> { self.lock().get(address).copied() }

    pub fn all_down(&self) -> HashMap<String, &'static str> { self.lock().clone() }
}

async fn knock(address: &str) -> Option<&'static str> {
    let client = match crate::http_client().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(CALL_TIMEOUT).build() {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(code = "external_pair_check_failed", %error, "par externo: cliente HTTP indisponível");
            return None;
        }
    };
    match client.get(format!("{}{OPEN_PAGE}", address.trim_end_matches('/'))).send().await {
        // 5xx vem do Caddy ou do Funnel com o Hangar de lá fechado.
        Ok(reply) if reply.status().is_server_error() => Some(OFFLINE),
        Ok(_) => None,
        Err(error) if hangar_core::net::lacks_certificate(&error) => Some(CERTIFICATE),
        Err(_) => Some(OFFLINE),
    }
}

/// Confere cada máquina com par vivo. `confirm`: quanto esperar para bater de novo em quem falhou.
pub async fn check(share: &ShareState, probe: &Probe, confirm: Duration) {
    let _one = share.peer_reach.round.lock().await;
    let store_unreadable = share.store.unreadable();
    let addresses: BTreeSet<String> = share.pairs.all().into_iter()
        .filter(|rec| store_unreadable || share.store.has_active_pair_root(&rec.share_id))
        .map(|rec| rec.peer_address).collect();
    let before = share.peer_reach.all_down();
    let results = futures_util::future::join_all(addresses.into_iter().map(|address| {
        let known = before.contains_key(&address);
        async move {
            let mut cause = knock(&address).await;
            if cause.is_some() && !known {
                tokio::time::sleep(confirm).await;
                cause = knock(&address).await;
            }
            (address, cause)
        }
    })).await;
    // Quem abriu, ou recusou por falta de certificado, já prova a internet daqui.
    let all_offline = !results.is_empty() && results.iter().all(|(_, cause)| *cause == Some(OFFLINE));
    // Sem internet aqui, todo par pareceria fora do ar por culpa do outro lado.
    if all_offline && !online(probe).await { return }
    let now: HashMap<String, &'static str> = results.into_iter().filter_map(|(address, cause)| Some((address, cause?))).collect();
    for (address, cause) in &now {
        if before.get(address) != Some(cause) {
            tracing::warn!(code = "external_pair_unreachable", %address, cause, "par externo: a máquina do outro lado não abre daqui");
        }
    }
    for address in before.keys().filter(|address| !now.contains_key(*address)) {
        tracing::info!(%address, "par externo: a máquina do outro lado voltou a abrir ou o par acabou");
    }
    *share.peer_reach.lock() = now;
}

pub async fn watch(share: Arc<ShareState>) {
    let probe = Probe::production();
    loop {
        check(&share, &probe, CONFIRM_AFTER).await;
        tokio::time::sleep(EVERY).await;
    }
}
