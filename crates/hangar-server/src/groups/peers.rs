//! Cliente HTTP entre servidores pares: implementação em `hangar-peer-store::client`.
pub use hangar_peer_store::client::{
    CLONE_TIMEOUT, ConnectRoute, LONG_POLL_TIMEOUT, OPEN_TIMEOUT, OWNER_WAIT_TIMEOUT, PeerBook,
    PeerCfg, PeerClient, PeerError, Route, TOO_LARGE,
};
pub(crate) use hangar_peer_store::client::{
    MAX_BODY, chain, client, json_body, request, transport,
};
