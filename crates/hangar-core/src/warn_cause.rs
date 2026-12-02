//! Causa fechada de um aviso do servidor: carrega só o identificador fixo, nunca texto livre.
//! Passada ao `tracing::warn!` como `cause = &cause as &dyn std::error::Error`, chega ao log limpo
//! (`cause=<nome>`) e ao contador `server_warn` sem aceitar texto solto no campo `cause`.
use std::io::ErrorKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WarnCause(&'static str);

impl WarnCause {
    pub const fn new(code: &'static str) -> Self { Self(code) }
    pub const fn as_str(self) -> &'static str { self.0 }

    /// Converte `io::ErrorKind` para o nome fechado de `WARN_CAUSES`; `ErrorKind::Other` vira `io_error`
    /// para separar erro genérico de E/S do SO de aviso sem causa tipada (`other`).
    pub const fn from_io_kind(kind: ErrorKind) -> Self {
        Self(match kind {
            ErrorKind::NotFound => "not_found",
            ErrorKind::PermissionDenied => "permission_denied",
            ErrorKind::ConnectionRefused => "connection_refused",
            ErrorKind::ConnectionReset => "connection_reset",
            ErrorKind::HostUnreachable => "host_unreachable",
            ErrorKind::NetworkUnreachable => "network_unreachable",
            ErrorKind::ConnectionAborted => "connection_aborted",
            ErrorKind::NotConnected => "not_connected",
            ErrorKind::AddrInUse => "addr_in_use",
            ErrorKind::AddrNotAvailable => "addr_not_available",
            ErrorKind::NetworkDown => "network_down",
            ErrorKind::BrokenPipe => "broken_pipe",
            ErrorKind::AlreadyExists => "already_exists",
            ErrorKind::WouldBlock => "would_block",
            ErrorKind::NotADirectory => "not_a_directory",
            ErrorKind::IsADirectory => "is_a_directory",
            ErrorKind::DirectoryNotEmpty => "directory_not_empty",
            ErrorKind::ReadOnlyFilesystem => "read_only_filesystem",
            ErrorKind::StaleNetworkFileHandle => "stale_network_file_handle",
            ErrorKind::InvalidInput => "invalid_input",
            ErrorKind::InvalidData => "invalid_data",
            ErrorKind::TimedOut => "timed_out",
            ErrorKind::WriteZero => "write_zero",
            ErrorKind::StorageFull => "storage_full",
            ErrorKind::NotSeekable => "not_seekable",
            ErrorKind::QuotaExceeded => "quota_exceeded",
            ErrorKind::FileTooLarge => "file_too_large",
            ErrorKind::ResourceBusy => "resource_busy",
            ErrorKind::ExecutableFileBusy => "executable_file_busy",
            ErrorKind::Deadlock => "deadlock",
            ErrorKind::CrossesDevices => "crosses_devices",
            ErrorKind::TooManyLinks => "too_many_links",
            ErrorKind::InvalidFilename => "invalid_filename",
            ErrorKind::ArgumentListTooLong => "argument_list_too_long",
            ErrorKind::Interrupted => "interrupted",
            ErrorKind::Unsupported => "unsupported",
            ErrorKind::UnexpectedEof => "unexpected_eof",
            ErrorKind::OutOfMemory => "out_of_memory",
            _ => "io_error",
        })
    }

    pub fn from_lock(error: &crate::config_lock::LockError) -> Self {
        match error {
            crate::config_lock::LockError::Busy => Self("lock_busy"),
            crate::config_lock::LockError::Abandoned => Self("lock_abandoned"),
            crate::config_lock::LockError::Io(io) => Self::from_io_kind(io.kind()),
        }
    }

    pub fn from_replace(error: &crate::fs_replace::Error) -> Self {
        match error {
            crate::fs_replace::Error::Io(io) => Self::from_io_kind(io.kind()),
            crate::fs_replace::Error::Changed(_) => Self("file_changed"),
            crate::fs_replace::Error::Displaced(_) => Self("file_displaced"),
        }
    }
}

impl std::fmt::Display for WarnCause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.0) }
}

impl std::error::Error for WarnCause {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_io_lock_and_replace_errors_to_closed_names() {
        assert_eq!(WarnCause::from_io_kind(ErrorKind::PermissionDenied).as_str(), "permission_denied");
        assert_eq!(WarnCause::from_io_kind(ErrorKind::StorageFull).as_str(), "storage_full");
        assert_eq!(WarnCause::from_io_kind(ErrorKind::Other).as_str(), "io_error");
        assert_eq!(WarnCause::from_lock(&crate::config_lock::LockError::Busy).as_str(), "lock_busy");
        assert_eq!(WarnCause::from_lock(&crate::config_lock::LockError::Abandoned).as_str(), "lock_abandoned");
        assert_eq!(
            WarnCause::from_lock(&crate::config_lock::LockError::Io(std::io::Error::from(ErrorKind::NotFound))).as_str(),
            "not_found"
        );
        assert_eq!(
            WarnCause::from_replace(&crate::fs_replace::Error::Changed("/segredo/a".into())).as_str(),
            "file_changed"
        );
        assert_eq!(
            WarnCause::from_replace(&crate::fs_replace::Error::Displaced("/segredo/b".into())).as_str(),
            "file_displaced"
        );
        assert_eq!(WarnCause::new("json_invalid").to_string(), "json_invalid");
    }
}
