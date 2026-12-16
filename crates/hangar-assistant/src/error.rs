#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    /// A causa técnica (SQLite, JSON) só para o log: a resposta HTTP leva `code` e `message`.
    pub detail: Option<String>,
}

impl Error {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(400, "assistant_invalid", message)
    }

    pub fn unavailable() -> Self {
        Self::new(
            503,
            "assistant_unavailable",
            "O armazenamento do Assistente está indisponível.",
        )
    }

    pub fn missing(what: &str) -> Self {
        Self::new(
            404,
            "assistant_not_found",
            format!("{what} não existe mais."),
        )
    }

    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            detail: None,
        }
    }

    fn unavailable_by(detail: impl std::fmt::Display) -> Self {
        Self { detail: Some(detail.to_string()), ..Self::unavailable() }
    }
}

/// Banco ou corpo gravado ilegível: o armazenamento está indisponível, com a causa só no `detail`.
impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::unavailable_by(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::unavailable_by(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for Error {}
