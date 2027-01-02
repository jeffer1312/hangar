//! O que as duas máquinas dizem uma à outra.
use base64::Engine;
use hangar_machine_move::git::GitManifest;
use serde::{Deserialize, Serialize};

/// Maior pedaço de saída numa resposta: em base64 cabe no teto de 1 MiB do cliente entre máquinas.
pub const CHUNK_BYTES: usize = 512 * 1024;
/// O pacote vai num pedido só.
pub const MAX_PACKAGE_BYTES: u64 = hangar_machine_move::git::MAX_PACKAGE_BYTES;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRequest {
    pub id: String,
    /// A máquina que pede, como esta a conhece.
    pub from: String,
    /// O `origin` sem usuário e senha.
    pub origin: String,
    /// A pasta do checkout na origem, para trocar os caminhos.
    pub checkout: String,
    pub argv: Vec<String>,
    /// Pasta do comando dentro do checkout.
    pub cwd_rel: String,
    pub env: Vec<(String, String)>,
    /// Versão e arquitetura do cargo na origem: outra dá outro resultado.
    pub toolchain: String,
}

impl RunRequest {
    /// O que chega de outra máquina é conferido antes de virar pasta ou argumento.
    pub fn valid(&self) -> bool {
        valid_id(&self.id) && !self.argv.is_empty() && self.checkout.starts_with('/') && !self.origin.is_empty()
            && crate::paths::inside(&self.cwd_rel)
            && self.env.iter().all(|(name, _)| crate::carried::travels(name))
            && self.argv.iter().chain(self.env.iter().map(|(_, value)| value)).all(|text| !text.contains('\0'))
            && crate::eligible::portable(&self.argv).is_ok()
    }
}

pub fn valid_id(id: &str) -> bool { id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailReason {
    /// O pacote não chegou ou não abriu.
    Transfer,
    /// A máquina não tem o repositório, ou a cópia não foi criada.
    Prepare,
    NoTool,
    NoDisk,
    Memory,
    LostContact,
    Cancelled,
    /// A vez de usar a cópia ou de compilar não chegou.
    Busy,
    /// Sem o systemd do usuário, reiniciar o servidor mataria o comando.
    NoScope,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Preparing,
    /// A cópia está pronta; `have` são os commits que ela tem.
    AwaitingPackage { have: Vec<String> },
    /// Outro comando usa a cópia, a memória ou a vez de compilar.
    Waiting,
    Running,
    Exited { code: i32 },
    Failed { reason: FailReason, detail: String },
}

impl RunState {
    pub fn finished(&self) -> bool { matches!(self, Self::Exited { .. } | Self::Failed { .. }) }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub state: RunState,
    /// A pasta da cópia lá, para trocar os caminhos da saída.
    #[serde(default)]
    pub copy: String,
    /// O que foi instalado para o comando rodar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub installed: Vec<String>,
}

/// O estado e a saída a partir de onde a origem parou.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Chunk {
    pub status: Status,
    pub next: u64,
    /// Registros do `output`, em base64.
    data: String,
}

impl Chunk {
    pub fn new(status: Status, next: u64, raw: &[u8]) -> Self {
        Self { status, next, data: base64::engine::general_purpose::STANDARD.encode(raw) }
    }
    pub fn raw(&self) -> Option<Vec<u8>> { base64::engine::general_purpose::STANDARD.decode(&self.data).ok() }
}

/// O que vai junto do pacote, no endereço do envio: o corpo é só o pacote.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Package {
    pub manifest: GitManifest,
    pub sha256: String,
    /// O resumo dos arquivos no disco da origem, sem as conversões do git.
    pub disk: String,
}

impl Package {
    pub fn to_param(&self) -> serde_json::Result<String> {
        serde_json::to_vec(self).map(|raw| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw))
    }
    pub fn from_param(text: &str) -> Option<Self> {
        serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text).ok()?).ok()
    }
}

/// O que o comando pede ao servidor da própria máquina.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Outgoing {
    pub machine: String,
    pub request: RunRequest,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> RunRequest {
        RunRequest {
            id: "a".repeat(32), from: "nb".into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(),
            argv: vec!["cargo".into(), "test".into()], cwd_rel: "crates".into(), env: vec![("RUST_BACKTRACE".into(), "1".into())],
            toolchain: "cargo 1".into(),
        }
    }

    #[test]
    fn a_request_that_leaves_the_copy_or_carries_a_secret_is_refused() {
        assert!(request().valid());
        for broken in [
            RunRequest { id: "../x".into(), ..request() },
            RunRequest { cwd_rel: "../fora".into(), ..request() },
            RunRequest { argv: vec!["bash".into(), "-c".into(), "x".into()], ..request() },
            RunRequest { env: vec![("CARGO_REGISTRY_TOKEN".into(), "x".into())], ..request() },
            RunRequest { env: vec![("LD_PRELOAD".into(), "x".into())], ..request() },
        ] {
            assert!(!broken.valid(), "{broken:?}");
        }
    }

    #[test]
    fn state_and_output_survive_the_trip() {
        let status = Status { state: RunState::Exited { code: 101 }, copy: "/c".into(), installed: Vec::new() };
        let text = serde_json::to_string(&Chunk::new(status.clone(), 7, b"\x01ok\xff")).unwrap();
        let back: Chunk = serde_json::from_str(&text).unwrap();
        assert_eq!((back.raw().unwrap().as_slice(), back.next), (&b"\x01ok\xff"[..], 7));
        assert_eq!(back.status, status);
    }
}
