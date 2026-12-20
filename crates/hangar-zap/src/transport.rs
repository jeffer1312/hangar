//! A conexão com o `zap serve` de uma conta. No Linux, o socket Unix 0600 é a autenticação. No
//! Windows, o mesmo caminho é um arquivo com a porta de `127.0.0.1` e uma chave nova a cada subida
//! do zap; a conexão começa pela linha `ZAP <chave>`, e o zap fecha a que não a manda.

use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};

/// Prefixo da primeira linha da conexão pela porta com chave.
const KEY_PREFIX: &str = "ZAP ";
/// Maior primeira linha que o zap aceita, com o `\n`.
const MAX_PREAMBLE: usize = 128;

/// O arquivo que o zap grava na pasta da conta: o socket no unix, a porta e a chave no Windows.
#[cfg(unix)]
const ENDPOINT_FILE: &str = "zap.sock";
#[cfg(not(unix))]
const ENDPOINT_FILE: &str = "zap.endereco";

pub(crate) trait Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send + 'static> Stream for T {}

/// Onde o zap de uma conta atende.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// O socket Unix.
    #[cfg(unix)]
    Unix(PathBuf),
    /// O arquivo de endereço (porta e chave) do Windows.
    KeyedPort(PathBuf),
}

/// A porta e a chave lidas do arquivo de endereço.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyedAddress {
    pub(crate) port: u16,
    pub(crate) key: String,
}

impl Endpoint {
    /// O endereço da conta `account` na pasta de dados do zap: `<dados>/contas/<nome>/zap.sock`
    /// (no Windows, `zap.endereco`), com o transporte da plataforma.
    pub fn for_account(data_dir: &Path, account: &str) -> Self {
        let path = data_dir.join("contas").join(account).join(ENDPOINT_FILE);
        #[cfg(unix)]
        {
            Self::Unix(path)
        }
        #[cfg(not(unix))]
        {
            Self::KeyedPort(path)
        }
    }

    /// O caminho do socket ou do arquivo de endereço.
    pub fn path(&self) -> &Path {
        match self {
            #[cfg(unix)]
            Self::Unix(path) => path,
            Self::KeyedPort(path) => path,
        }
    }

    pub(crate) async fn connect(&self) -> io::Result<Box<dyn Stream>> {
        match self {
            #[cfg(unix)]
            Self::Unix(path) => Ok(Box::new(tokio::net::UnixStream::connect(path).await?)),
            Self::KeyedPort(path) => {
                // A chave muda a cada subida do zap: o arquivo é relido a cada conexão.
                let text = tokio::fs::read_to_string(path).await?;
                let address = KeyedAddress::parse(&text)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "arquivo de endereço do zap inválido"))?;
                let mut stream = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, address.port)).await?;
                stream.set_nodelay(true)?;
                stream.write_all(address.preamble().as_bytes()).await?;
                Ok(Box::new(stream))
            }
        }
    }
}

impl KeyedAddress {
    /// A porta na primeira linha e a chave (só letras e números) na segunda, como o zap grava.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let port = lines.next()?.trim().parse::<u16>().ok().filter(|port| *port != 0)?;
        let key = lines.next().map(str::trim).unwrap_or_default();
        let valid = !key.is_empty()
            && key.len() + KEY_PREFIX.len() < MAX_PREAMBLE
            && key.bytes().all(|b| b.is_ascii_alphanumeric());
        valid.then(|| Self { port, key: key.to_owned() })
    }

    pub(crate) fn preamble(&self) -> String {
        format!("{KEY_PREFIX}{}\n", self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_file_is_port_then_key() {
        let address = KeyedAddress::parse("51234\r\nab01ff\r\n").expect("endereço");
        assert_eq!(address, KeyedAddress { port: 51234, key: "ab01ff".to_owned() });
        assert_eq!(address.preamble(), "ZAP ab01ff\n");
    }

    #[test]
    fn address_file_without_port_or_valid_key_is_refused() {
        let long = format!("1\n{}", "a".repeat(MAX_PREAMBLE));
        for text in ["", "51234", "0\nab", "porta\nab", "51234\n", "51234\na b", "70000\nab", long.as_str()] {
            assert_eq!(KeyedAddress::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn account_endpoint_lives_in_the_account_folder() {
        let endpoint = Endpoint::for_account(Path::new("/dados/zap"), "agente");
        let file = if cfg!(unix) { "zap.sock" } else { "zap.endereco" };
        assert_eq!(endpoint.path(), Path::new("/dados/zap/contas/agente").join(file));
    }
}
