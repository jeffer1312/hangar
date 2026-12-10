//! Mensagens v1 do frp: `[tipo:u8][tamanho:i64 big-endian][JSON]`, como em `frp:pkg/msg/msg.go`.

use std::collections::BTreeMap;
use std::fmt;
use std::io;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt};

/// Teto do corpo no `frps` (`MaxMsgLength` do golib): acima disso ele derruba a conexão.
pub const MAX_BODY: usize = 10240;
const HEADER: usize = 9;
const KINDS: &[u8] = b"o1p2crwsh4";

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Login(Login),
    LoginResp(LoginResp),
    NewProxy(NewProxy),
    NewProxyResp(NewProxyResp),
    CloseProxy(CloseProxy),
    ReqWorkConn(ReqWorkConn),
    NewWorkConn(NewWorkConn),
    StartWorkConn(StartWorkConn),
    Ping(Ping),
    Pong(Pong),
}

// Campos com `omitempty` no Go saem do JSON quando vazios.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Login {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hostname: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub os: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub arch: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub user: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub privilege_key: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub timestamp: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub run_id: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub metas: BTreeMap<String, String>,
    // O Go não omite struct vazia: `client_spec` sai sempre como `{}`.
    pub client_spec: ClientSpec,
    #[serde(skip_serializing_if = "is_zero")]
    pub pool_count: i64,
}

// Sem a assinatura do token nem o valor das metas (a chave da máquina): o Login aparece em log e em teste.
impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("version", &self.version)
            .field("hostname", &self.hostname)
            .field("os", &self.os)
            .field("arch", &self.arch)
            .field("user", &self.user)
            .field("timestamp", &self.timestamp)
            .field("run_id", &self.run_id)
            .field("metas", &self.metas.keys().collect::<Vec<_>>())
            .field("pool_count", &self.pool_count)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClientSpec {}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoginResp {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub run_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewProxy {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub proxy_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub proxy_type: String,
    #[serde(skip_serializing_if = "is_false")]
    pub use_encryption: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub use_compression: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub metas: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub custom_domains: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subdomain: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewProxyResp {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub proxy_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub remote_addr: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloseProxy {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub proxy_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReqWorkConn {}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewWorkConn {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub run_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub privilege_key: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub timestamp: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartWorkConn {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub proxy_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub src_addr: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub dst_addr: String,
    #[serde(skip_serializing_if = "is_zero_u16")]
    pub src_port: u16,
    #[serde(skip_serializing_if = "is_zero_u16")]
    pub dst_port: u16,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ping {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub privilege_key: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub timestamp: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pong {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug)]
pub enum CodecError {
    Io(io::Error),
    UnknownType(u8),
    /// Tamanho declarado no cabeçalho fora de `0..=MAX_BODY`.
    BadLength(i64),
    Json(serde_json::Error),
    /// A conexão fechou no meio de um quadro.
    Truncated,
}

/// Lê um quadro por vez sem passar do fim dele: quem troca o canal para cifrado depois do
/// LoginResp recebe o leitor sem nenhum byte do trecho cifrado consumido.
pub struct Decoder<R> {
    inner: R,
    buf: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Decoder<R> {
    pub fn new(inner: R) -> Self {
        Self { inner, buf: Vec::with_capacity(HEADER) }
    }

    /// Próxima mensagem; `None` quando a conexão fecha entre dois quadros. Pode ser cancelada
    /// (`select!`) sem perder bytes: o quadro parcial fica guardado para a chamada seguinte.
    pub async fn next(&mut self) -> Result<Option<Msg>, CodecError> {
        loop {
            let want = self.frame_len()?;
            if self.buf.len() == want {
                break;
            }
            let missing = (want - self.buf.len()) as u64;
            if (&mut self.inner).take(missing).read_buf(&mut self.buf).await? == 0 {
                return if self.buf.is_empty() { Ok(None) } else { Err(CodecError::Truncated) };
            }
        }
        let msg = decode_body(self.buf[0], &self.buf[HEADER..]);
        self.buf.clear();
        msg.map(Some)
    }

    pub fn into_inner(self) -> R {
        self.inner
    }

    /// Tamanho do quadro atual; tipo e tamanho são conferidos assim que o cabeçalho chega.
    fn frame_len(&self) -> Result<usize, CodecError> {
        if self.buf.len() < HEADER {
            return Ok(HEADER);
        }
        if !KINDS.contains(&self.buf[0]) {
            return Err(CodecError::UnknownType(self.buf[0]));
        }
        let mut len = [0u8; 8];
        len.copy_from_slice(&self.buf[1..HEADER]);
        let len = i64::from_be_bytes(len);
        match usize::try_from(len) {
            Ok(n) if n <= MAX_BODY => Ok(HEADER + n),
            _ => Err(CodecError::BadLength(len)),
        }
    }
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "leitura do túnel falhou: {e}"),
            Self::UnknownType(t) => write!(f, "tipo de mensagem desconhecido: 0x{t:02x}"),
            Self::BadLength(n) => write!(f, "tamanho de mensagem inválido: {n}"),
            Self::Json(e) => write!(f, "mensagem com JSON inválido: {e}"),
            Self::Truncated => f.write_str("conexão fechada no meio de uma mensagem"),
        }
    }
}

impl std::error::Error for CodecError {}

impl From<io::Error> for CodecError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<serde_json::Error> for CodecError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

pub fn encode(msg: &Msg) -> Vec<u8> {
    let (kind, body) = match msg {
        Msg::Login(m) => (b'o', serde_json::to_vec(m)),
        Msg::LoginResp(m) => (b'1', serde_json::to_vec(m)),
        Msg::NewProxy(m) => (b'p', serde_json::to_vec(m)),
        Msg::NewProxyResp(m) => (b'2', serde_json::to_vec(m)),
        Msg::CloseProxy(m) => (b'c', serde_json::to_vec(m)),
        Msg::ReqWorkConn(m) => (b'r', serde_json::to_vec(m)),
        Msg::NewWorkConn(m) => (b'w', serde_json::to_vec(m)),
        Msg::StartWorkConn(m) => (b's', serde_json::to_vec(m)),
        Msg::Ping(m) => (b'h', serde_json::to_vec(m)),
        Msg::Pong(m) => (b'4', serde_json::to_vec(m)),
    };
    // Só texto, número e mapa com chave de texto: serializar não tem como falhar.
    let body = body.expect("mensagem do frp sempre vira JSON");
    let mut out = Vec::with_capacity(HEADER + body.len());
    out.push(kind);
    out.extend_from_slice(&(body.len() as i64).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

fn decode_body(kind: u8, body: &[u8]) -> Result<Msg, CodecError> {
    Ok(match kind {
        b'o' => Msg::Login(serde_json::from_slice(body)?),
        b'1' => Msg::LoginResp(serde_json::from_slice(body)?),
        b'p' => Msg::NewProxy(serde_json::from_slice(body)?),
        b'2' => Msg::NewProxyResp(serde_json::from_slice(body)?),
        b'c' => Msg::CloseProxy(serde_json::from_slice(body)?),
        b'r' => Msg::ReqWorkConn(serde_json::from_slice(body)?),
        b'w' => Msg::NewWorkConn(serde_json::from_slice(body)?),
        b's' => Msg::StartWorkConn(serde_json::from_slice(body)?),
        b'h' => Msg::Ping(serde_json::from_slice(body)?),
        b'4' => Msg::Pong(serde_json::from_slice(body)?),
        other => return Err(CodecError::UnknownType(other)),
    })
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

fn is_zero_u16(n: &u16) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use serde_json::{json, Value};
    use tokio::io::ReadBuf;

    use super::*;

    fn frame(kind: u8, body: &str) -> Vec<u8> {
        let mut out = vec![kind];
        out.extend_from_slice(&(body.len() as i64).to_be_bytes());
        out.extend_from_slice(body.as_bytes());
        out
    }

    fn body_json(bytes: &[u8]) -> Value {
        serde_json::from_slice(&bytes[9..]).unwrap()
    }

    /// Entrega um byte por leitura, para o decodificador montar o quadro aos pedaços.
    struct OneByte<'a>(&'a [u8]);

    impl AsyncRead for OneByte<'_> {
        fn poll_read(mut self: Pin<&mut Self>, _: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
            if let Some((first, rest)) = self.0.split_first() {
                buf.put_slice(&[*first]);
                self.0 = rest;
            }
            Poll::Ready(Ok(()))
        }
    }

    #[test]
    fn debug_do_login_omite_as_chaves() {
        let login = Login {
            hostname: "pc-de-teste".into(),
            privilege_key: "assinatura-do-token".into(),
            metas: BTreeMap::from([("key".into(), "chave-da-maquina".into())]),
            ..Default::default()
        };
        let shown = format!("{:?}", Msg::Login(login));
        assert!(shown.contains("pc-de-teste"), "{shown}");
        assert!(!shown.contains("assinatura-do-token") && !shown.contains("chave-da-maquina"), "{shown}");
    }

    #[test]
    fn login_minimo_sai_com_client_spec_vazio() {
        let out = encode(&Msg::Login(Login { version: "0.71.0".into(), ..Default::default() }));
        // {"version":"0.71.0","client_spec":{}} tem 37 bytes.
        assert_eq!(&out[..9], &[b'o', 0, 0, 0, 0, 0, 0, 0, 37]);
        assert_eq!(body_json(&out), json!({"version": "0.71.0", "client_spec": {}}));
    }

    #[test]
    fn new_proxy_https_leva_tipo_e_dominio() {
        let out = encode(&Msg::NewProxy(NewProxy {
            proxy_name: "pc.conta.hangar.dev.br".into(),
            proxy_type: "https".into(),
            custom_domains: vec!["pc.conta.hangar.dev.br".into()],
            ..Default::default()
        }));
        assert_eq!(out[0], b'p');
        assert_eq!(&out[1..9], &((out.len() - 9) as i64).to_be_bytes());
        assert_eq!(
            body_json(&out),
            json!({
                "proxy_name": "pc.conta.hangar.dev.br",
                "proxy_type": "https",
                "custom_domains": ["pc.conta.hangar.dev.br"]
            })
        );
    }

    #[tokio::test]
    async fn start_work_conn_lido_aos_pedacos() {
        let bytes = frame(
            b's',
            r#"{"proxy_name":"pc.conta.hangar.dev.br","src_addr":"1.2.3.4","dst_addr":"10.0.0.1","src_port":5678,"dst_port":443}"#,
        );
        let mut dec = Decoder::new(OneByte(&bytes));
        let msg = dec.next().await.unwrap();
        assert_eq!(
            msg,
            Some(Msg::StartWorkConn(StartWorkConn {
                proxy_name: "pc.conta.hangar.dev.br".into(),
                src_addr: "1.2.3.4".into(),
                dst_addr: "10.0.0.1".into(),
                src_port: 5678,
                dst_port: 443,
                error: String::new(),
            }))
        );
        assert!(dec.next().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn nao_consome_bytes_depois_do_quadro() {
        let mut bytes = frame(b'1', r#"{"version":"0.71.0","run_id":"abc"}"#);
        bytes.extend_from_slice(b"cifrado");
        let mut dec = Decoder::new(&bytes[..]);
        let msg = dec.next().await.unwrap();
        assert_eq!(
            msg,
            Some(Msg::LoginResp(LoginResp { version: "0.71.0".into(), run_id: "abc".into(), error: String::new() }))
        );
        let mut rest = Vec::new();
        dec.into_inner().read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest, b"cifrado");
    }

    #[tokio::test]
    async fn tipo_desconhecido_recusado() {
        let bytes = frame(b'z', "{}");
        let err = Decoder::new(&bytes[..]).next().await.unwrap_err();
        assert!(matches!(err, CodecError::UnknownType(b'z')), "{err:?}");
    }

    #[tokio::test]
    async fn corpo_acima_do_teto_recusado() {
        let mut bytes = vec![b'h'];
        bytes.extend_from_slice(&10241i64.to_be_bytes());
        let err = Decoder::new(&bytes[..]).next().await.unwrap_err();
        assert!(matches!(err, CodecError::BadLength(10241)), "{err:?}");
    }

    #[tokio::test]
    async fn corpo_no_teto_aceito() {
        let body = format!(r#"{{"error":"{}"}}"#, "x".repeat(MAX_BODY - 12));
        assert_eq!(body.len(), MAX_BODY);
        let bytes = frame(b'4', &body);
        let msg = Decoder::new(&bytes[..]).next().await.unwrap();
        assert!(matches!(msg, Some(Msg::Pong(p)) if p.error.len() == MAX_BODY - 12));
    }

    #[tokio::test]
    async fn fim_no_meio_do_quadro_e_erro() {
        let bytes = frame(b'h', "{}");
        let err = Decoder::new(&bytes[..5]).next().await.unwrap_err();
        assert!(matches!(err, CodecError::Truncated), "{err:?}");
    }
}
