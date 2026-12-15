//! Site publicado no endereço local da máquina da sessão: a porta a repassar e a troca de origem entre lá e aqui.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Porta e loopback do site publicado no endereço local da máquina da sessão (`localhost`, `*.localhost`, loopback ou
/// `0.0.0.0`): de outra máquina ele só abre aqui pelo repasse dessa porta. `None` abre como veio.
pub(super) fn loopback_site(url: &str) -> Option<(u16, Option<IpAddr>)> {
    let url = url::Url::parse(url).ok()?;
    let host = match url.host()? {
        url::Host::Ipv4(ip) if ip == Ipv4Addr::LOCALHOST => Some(IpAddr::V4(ip)),
        url::Host::Ipv6(ip) if ip == Ipv6Addr::LOCALHOST => Some(IpAddr::V6(ip)),
        url::Host::Ipv4(ip) if ip.is_loopback() || ip.is_unspecified() => None,
        url::Host::Ipv6(ip) if ip.is_unspecified() => None,
        url::Host::Domain(name) if name == "localhost" || name.ends_with(".localhost") => None,
        _ => return None,
    };
    Some((url.port_or_known_default()?, host))
}

/// `url` na origem de `to` (esquema, host e porta), com o mesmo caminho, busca e âncora, quando está na origem de
/// `from`; fora dela, como veio.
pub(super) fn swap_origin(url: &str, from: &str, to: &str) -> String {
    let (Ok(at), Ok(from), Ok(mut out)) = (url::Url::parse(url), url::Url::parse(from), url::Url::parse(to)) else { return url.to_owned() };
    if at.origin() != from.origin() { return url.to_owned(); }
    out.set_path(at.path());
    out.set_query(at.query());
    out.set_fragment(at.fragment());
    out.into()
}

#[cfg(test)]
mod tests {
    use super::{loopback_site, swap_origin};

    #[test]
    fn local_site_of_another_machine_goes_through_the_port_forward() {
        use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
        assert_eq!(loopback_site("http://127.0.0.1:3000/a"), Some((3000, Some(IpAddr::V4(Ipv4Addr::LOCALHOST)))));
        assert_eq!(loopback_site("http://[::1]:5173"), Some((5173, Some(IpAddr::V6(Ipv6Addr::LOCALHOST)))));
        assert_eq!(loopback_site("http://localhost/x"), Some((80, None)), "sem porta: a do esquema");
        assert_eq!(loopback_site("https://app.localhost"), Some((443, None)));
        assert_eq!(loopback_site("http://0.0.0.0:8080"), Some((8080, None)));
        assert_eq!(loopback_site("https://x.dev:3000"), None, "site de fora abre como veio");
        assert_eq!(loopback_site("http://192.168.0.5:3000"), None);

        let (there, here) = ("http://127.0.0.1:3000/", "http://localhost:41000");
        let local = swap_origin("http://127.0.0.1:3000/c/d?q=1#f", there, here);
        assert_eq!(local, "http://localhost:41000/c/d?q=1#f", "mesmo caminho, busca e âncora");
        assert_eq!(swap_origin(&local, here, there), "http://127.0.0.1:3000/c/d?q=1#f", "e volta");
        assert_eq!(swap_origin("https://x.dev/a", there, here), "https://x.dev/a", "outra origem fica como veio");
        assert_eq!(swap_origin("https://localhost/a", "https://localhost/", "https://localhost:41001"), "https://localhost:41001/a");
    }
}
