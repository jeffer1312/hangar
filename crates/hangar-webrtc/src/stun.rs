//! O endereço desta máquina na internet, que ela mesma não conhece atrás do roteador: um servidor STUN público responde de onde
//! o pacote chegou. A pergunta sai pelo socket da chamada, porque a porta que o roteador abriu é a dele. O leitor do str0m não
//! serve aqui: ele recusa resposta sem assinatura, e a de um servidor público vem sem.
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const SERVERS: [&str; 2] = ["stun.cloudflare.com:3478", "stun.l.google.com:19302"];
const NAMES_FOR: Duration = Duration::from_millis(700);
const TRIES: usize = 3;
const TRY_FOR: Duration = Duration::from_millis(300);
const COOKIE: [u8; 4] = [0x21, 0x12, 0xA4, 0x42];
const BINDING_SUCCESS: [u8; 2] = [0x01, 0x01];
const XOR_MAPPED_ADDRESS: [u8; 2] = [0x00, 0x20];

/// Os servidores achados até [`NAMES_FOR`]: sem rede, o sistema segura a busca do nome por muitos segundos.
fn servers() -> Vec<SocketAddr> {
    let (found, names) = mpsc::channel();
    for name in SERVERS {
        let found = found.clone();
        std::thread::spawn(move || {
            let address = name.to_socket_addrs().ok().and_then(|mut all| all.find(SocketAddr::is_ipv4));
            let _ = found.send(address);
        });
    }
    let until = Instant::now() + NAMES_FOR;
    SERVERS.iter().map_while(|_| names.recv_timeout(until.saturating_duration_since(Instant::now())).ok()).flatten().collect()
}

/// Espera até [`NAMES_FOR`] mais [`TRIES`] × [`TRY_FOR`]; `None` sem internet ou com UDP bloqueado.
pub(crate) fn public_address(socket: &UdpSocket) -> Option<SocketAddr> {
    let servers = servers();
    if servers.is_empty() { return None; }
    let (id, mut buffer) = (fresh_id(), [0u8; 512]);
    for _ in 0..TRIES {
        for server in &servers { let _ = socket.send_to(&request(id), server); }
        let until = Instant::now() + TRY_FOR;
        while let Some(left) = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) {
            socket.set_read_timeout(Some(left)).ok()?;
            let (n, from) = match socket.recv_from(&mut buffer) {
                Ok(received) => received,
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                // No Windows, a recusa de um servidor chega aqui como erro; o outro ainda pode responder.
                Err(_) => continue,
            };
            if servers.contains(&from) && let Some(address) = mapped(&buffer[..n], id) { return Some(address); }
        }
    }
    None
}

fn fresh_id() -> [u8; 12] { std::array::from_fn(|_| RandomState::new().build_hasher().finish() as u8) }

fn request(id: [u8; 12]) -> [u8; 20] {
    let mut message = [0; 20];
    message[1] = 1;
    message[4..8].copy_from_slice(&COOKIE);
    message[8..].copy_from_slice(&id);
    message
}

/// O IPv4 que a resposta à pergunta `id` traz.
fn mapped(message: &[u8], id: [u8; 12]) -> Option<SocketAddr> {
    if message.get(..2)? != BINDING_SUCCESS || message.get(4..8)? != COOKIE || message.get(8..20)? != id { return None; }
    let mut rest = &message[20..];
    loop {
        let size = usize::from(u16::from_be_bytes([*rest.get(2)?, *rest.get(3)?]));
        let value = rest.get(4..4 + size)?;
        if rest[..2] == XOR_MAPPED_ADDRESS && value.len() == 8 && value[1] == 1 {
            let port = u16::from_be_bytes([value[2] ^ COOKIE[0], value[3] ^ COOKIE[1]]);
            let ip: [u8; 4] = std::array::from_fn(|i| value[4 + i] ^ COOKIE[i]);
            return Some(SocketAddr::new(IpAddr::from(ip), port));
        }
        rest = rest.get(4 + size.next_multiple_of(4)..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: [u8; 12] = *b"abcdefghijkl";

    /// A resposta com um atributo de tamanho ímpar antes do endereço.
    fn reply() -> Vec<u8> {
        let mut message = vec![0x01, 0x01, 0, 24, 0x21, 0x12, 0xA4, 0x42];
        message.extend(ID);
        message.extend([0x80, 0x22, 0, 5, b'h', b'e', b'l', b'l', b'o', 0, 0, 0]);
        message.extend([0x00, 0x20, 0, 8, 0, 1, 0x13 ^ 0x21, 0x88 ^ 0x12, 203 ^ 0x21, 0x12, 113 ^ 0xA4, 5 ^ 0x42]);
        message
    }

    #[test]
    fn the_answer_tells_the_address_seen_from_outside() {
        assert_eq!(mapped(&reply(), ID), Some(SocketAddr::from(([203, 0, 113, 5], 5000))));
    }

    #[test]
    fn what_is_not_the_answer_to_this_question_is_ignored() {
        assert_eq!(mapped(&reply(), *b"lkjihgfedcba"), None);
        assert_eq!(mapped(&request(ID), ID), None);
        for cut in 0..reply().len() { assert_eq!(mapped(&reply()[..cut], ID), None, "{cut}"); }
    }
}
