#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl Error {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::new(400, "assistant_invalid", message)
    }

    pub(crate) fn unavailable() -> Self {
        Self::new(
            503,
            "assistant_unavailable",
            "O armazenamento do Assistente está indisponível.",
        )
    }

    pub(crate) fn missing(what: &str) -> Self {
        Self::new(
            404,
            "assistant_not_found",
            format!("{what} não existe mais."),
        )
    }

    pub(crate) fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for Error {}
