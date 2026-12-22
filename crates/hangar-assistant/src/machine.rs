//! Em qual máquina o Assistente está: a regra que o número de agente segue para instalar e atender.
use hangar_api::assistant::{Settings, owner_key};

/// O Assistente é desta máquina (`me`, com `local`): nenhum peer (`peers`, com o nome de cada um) o tem ativo antes
/// dela pela `owner_key`, a mesma conta da conferência das máquinas, em que o peer ativo de chave maior se desliga.
/// Vale com ele desligado aqui e em todos os peers: quem fala com o número de agente fica sabendo que está desligado.
#[must_use]
pub fn assistant_here(local: &Settings, me: &str, peers: &[(Settings, String)]) -> bool {
    peers
        .iter()
        .filter(|(settings, _)| settings.active())
        .all(|(settings, peer)| local.active() && owner_key(local, me) < owner_key(settings, peer))
}
