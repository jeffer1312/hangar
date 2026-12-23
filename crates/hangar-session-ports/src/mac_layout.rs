//! Os bytes que o `libproc` e o `KERN_PROCARGS2` do macOS devolvem, lidos por posição: o `libc` não traz
//! a `socket_fdinfo` do `sys/proc_info.h`. Compilado também nos testes dos outros sistemas.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Posições dentro de `socket_fdinfo`.
const KIND: usize = 256;
const LOCAL_PORT: usize = 268;
const VERSION: usize = 288;
const LOCAL_ADDR: usize = 312;
const TCP_STATE: usize = 344;

const KIND_TCP: i32 = 2;
const STATE_LISTEN: i32 = 1;
const IS_IPV6: u8 = 2;

fn int(raw: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_ne_bytes(raw.get(at..at + 4)?.try_into().ok()?))
}

/// (porta, endereço) quando o socket é TCP em LISTEN.
pub(crate) fn listening(raw: &[u8]) -> Option<(u16, IpAddr)> {
    if int(raw, KIND)? != KIND_TCP || int(raw, TCP_STATE)? != STATE_LISTEN { return None; }
    // A porta vem na ordem da rede, nos dois primeiros bytes de um `int`.
    let port = u16::from_be_bytes(raw.get(LOCAL_PORT..LOCAL_PORT + 2)?.try_into().ok()?);
    let addr: [u8; 16] = raw.get(LOCAL_ADDR..LOCAL_ADDR + 16)?.try_into().ok()?;
    // O `::` de duas pilhas traz as duas marcas; o IPv4 ocupa os últimos quatro bytes do endereço.
    let addr = if raw.get(VERSION)? & IS_IPV6 != 0 {
        IpAddr::V6(Ipv6Addr::from(addr))
    } else {
        IpAddr::V4(Ipv4Addr::new(addr[12], addr[13], addr[14], addr[15]))
    };
    Some((port, addr))
}

/// (argumentos, ambiente) de um `KERN_PROCARGS2`: `argc`, o executável, zeros de alinhamento, os
/// argumentos e as variáveis, cada texto terminado em zero.
pub(crate) fn procargs(raw: &[u8]) -> Option<(Vec<&[u8]>, &[u8])> {
    let argc = usize::try_from(int(raw, 0)?).ok()?;
    let rest = &raw[4..];
    let rest = &rest[rest.iter().position(|b| *b == 0)?..];
    let mut rest = &rest[rest.iter().position(|b| *b != 0)?..];
    let mut args = Vec::new();
    for _ in 0..argc {
        let end = rest.iter().position(|b| *b == 0)?;
        args.push(&rest[..end]);
        rest = &rest[end + 1..];
    }
    Some((args, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn socket(kind: i32, state: i32, version: u8, port: u16, addr: [u8; 16]) -> Vec<u8> {
        let mut raw = vec![0u8; 792];
        raw[KIND..KIND + 4].copy_from_slice(&kind.to_ne_bytes());
        raw[TCP_STATE..TCP_STATE + 4].copy_from_slice(&state.to_ne_bytes());
        raw[LOCAL_PORT..LOCAL_PORT + 2].copy_from_slice(&port.to_be_bytes());
        raw[VERSION] = version;
        raw[LOCAL_ADDR..LOCAL_ADDR + 16].copy_from_slice(&addr);
        raw
    }

    #[test]
    fn only_a_listening_tcp_socket_gives_port_and_address() {
        let v4 = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 127, 0, 0, 1];
        assert_eq!(listening(&socket(2, 1, 1, 3000, v4)), Some((3000, IpAddr::V4(Ipv4Addr::LOCALHOST))));
        assert_eq!(listening(&socket(2, 1, 2, 5173, Ipv6Addr::LOCALHOST.octets())), Some((5173, IpAddr::V6(Ipv6Addr::LOCALHOST))));
        assert_eq!(listening(&socket(2, 1, 3, 8080, [0; 16])), Some((8080, IpAddr::V6(Ipv6Addr::UNSPECIFIED))));
        assert_eq!(listening(&socket(2, 4, 1, 3000, v4)), None, "conexão aberta");
        assert_eq!(listening(&socket(1, 1, 1, 3000, v4)), None, "UDP");
        assert_eq!(listening(&socket(2, 1, 1, 3000, v4)[..300]), None, "resposta curta");
    }

    #[test]
    fn arguments_end_where_the_environment_begins() {
        let mut raw = 2i32.to_ne_bytes().to_vec();
        raw.extend(b"/opt/node\0\0\0\0node\0server.js\0HOME=/h\0CP_SESSION_KEY=k\0\0");
        let (args, environ) = procargs(&raw).unwrap();
        assert_eq!(args, [&b"node"[..], b"server.js"]);
        assert_eq!(crate::environ_var(environ, b"CP_SESSION_KEY").as_deref(), Some("k"));
        assert_eq!(procargs(&raw[..12]), None);
        assert_eq!(procargs(b""), None);
    }
}
