//! O servidor conectado roda nesta máquina? Só o endereço de loopback conta; IP de rede da própria máquina fica como remoto
//! (na dúvida, remoto: ler o disco local de uma sessão de outra máquina mostraria outro repositório).
use super::Api;

pub(crate) fn is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

impl Api {
    pub fn is_loopback(&self) -> bool {
        is_loopback(&self.base)
    }

    pub fn loopback_port(&self) -> Option<u16> {
        self.is_loopback().then(|| self.base.port_or_known_default()).flatten()
    }
}
