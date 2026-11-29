use std::io;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Invalid(String),
    Changed(String),
    Displaced(String),
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Invalid(e) | Self::Changed(e) | Self::Displaced(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for Error {}
