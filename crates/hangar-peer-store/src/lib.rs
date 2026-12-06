//! Catálogo persistente de servidores pares e lista compartilhada dos aplicativos.
#![forbid(unsafe_code)]

mod classify;
pub mod client;
mod error;
mod store;

pub use classify::classify;
pub use error::Error;
pub use store::{
    Book, OldRoute, Store, clean_temporary, is_device_entry, list, lock, mask_app_tokens,
    valid_device, valid_id,
};
