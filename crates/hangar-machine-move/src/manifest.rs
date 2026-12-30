//! Manifesto do pacote: o que a sessão é, o git, a conversa, a fila e a origem.
use serde::{Deserialize, Serialize};

/// Sobe quando o formato muda de um jeito que a versão anterior leria errado.
pub const FORMAT: u32 = 1;

/// Os mesmos da abertura de sessão: no manifesto, em minúsculas.
pub use hangar_session_open_policy::{AgentProvider, Surface};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub id: String,
    pub session: SessionManifest,
    pub git: crate::git::GitManifest,
    pub conversation: Conversation,
    /// Linhas da fila durável que esperam entrega, na ordem, como a fila as grava.
    #[serde(default)]
    pub queue: Vec<serde_json::Value>,
    /// Arquivos fora do git que a pessoa escolheu; só vão a quem disse que os recebe (`Intake::files`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<crate::extra::ExtraFile>,
    /// Os itens da lista de ignorados que trouxeram os `files`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
    /// Os `items` que não vieram porque a outra sessão da pasta já os trouxe: só valem se esta entrar na mesma.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub there: Vec<String>,
    pub source: SourceManifest,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionManifest {
    pub name: String,
    pub provider: AgentProvider,
    pub surface: Surface,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission: Option<String>,
    pub engine: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Conversation {
    Native { session_id: String, files: Vec<ConversationFile> },
    Summary { text: String },
}

/// Arquivo da conversa dentro do pacote (caminho relativo a ele).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationFile {
    pub path: String,
    /// Vai vazio: ninguém compara, mas a versão anterior recusa o manifesto sem o campo.
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceManifest {
    pub machine: String,
    pub os: String,
    pub cwd: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("formato de manifesto {0} desconhecido")]
    Version(u32),
    #[error("manifesto inválido: {0}")]
    Invalid(#[from] serde_json::Error),
}

impl ManifestError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Version(_) => "machine_move_manifest_version",
            Self::Invalid(_) => "machine_move_manifest_invalid",
        }
    }
}

impl Manifest {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("manifesto sempre serializa")
    }

    /// A versão é lida antes do resto: formato de outra versão recusa com o código dela.
    pub fn parse(raw: &[u8]) -> Result<Self, ManifestError> {
        #[derive(Deserialize)]
        struct Head { format: u32 }
        let head: Head = serde_json::from_slice(raw)?;
        if head.format != FORMAT { return Err(ManifestError::Version(head.format)); }
        Ok(serde_json::from_slice(raw)?)
    }
}
