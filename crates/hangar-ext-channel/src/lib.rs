//! Canal IPC bidirecional para serviços locais externos do Hangar (Linux Unix Domain Socket e
//! Windows Named Pipe).
mod discovery;
mod error;
mod floats;
mod framing;
mod hub;
mod protocol;
mod transport;

pub use discovery::{discovery_path, read_discovery, remove_discovery, run_dir, unix_socket_path, write_discovery};
pub use error::ChannelError;
pub use floats::{ABSENCE_GRACE, FloatBoard, FloatError, HelpRequest, RESTART_WINDOW};
pub use framing::{MAX_FRAME_BYTES, read_frame, write_frame};
pub use hub::{ChannelHub, ExtChannelHandle, ExtSink, PrimeGuard};
pub use protocol::{
    AbsenceNotice, ActionVariant, ClientMessage, DiscoveryInfo, ExternalPane, FloatAction, FloatItem, FloatKind,
    FloatSeverity, FloatSpec, GroupSummary, PROTOCOL_VERSION, SERVER_CAPABILITIES, ServerMessage, SessionSummary,
    ToastKind, UiPolicy,
};
pub use transport::{ChannelStream, ListenAddress};
#[cfg(windows)]
pub use transport::connect_named_pipe;
#[cfg(unix)]
pub use transport::connect_unix;
