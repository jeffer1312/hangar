//! Falhas do catálogo; a camada HTTP decide como apresentá-las.
#[derive(Debug, Clone)]
pub struct Error {
    pub status: u16,
    pub code: &'static str,
    pub msg: String,
}

impl Error {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self {
            status: 400,
            code: "peers_registro_invalido",
            msg: msg.into(),
        }
    }
    pub fn missing(msg: impl Into<String>) -> Self {
        Self {
            status: 404,
            code: "peers_desconhecido",
            msg: msg.into(),
        }
    }
    pub fn unavailable() -> Self {
        Self {
            status: 503,
            code: "peers_arquivo_ilegivel",
            msg: "não foi possível ler ou gravar a configuração das máquinas".into(),
        }
    }
    pub fn failed() -> Self {
        Self {
            status: 500,
            code: "peers_response_failed",
            msg: String::new(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.msg)
    }
}

impl std::error::Error for Error {}
