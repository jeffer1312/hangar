//! Chaves independentes do cofre e da memória no chaveiro do sistema.
// O Credential Manager exige FFI no Windows; o restante do crate não usa código inseguro.
#![cfg_attr(not(windows), forbid(unsafe_code))]

mod key;

#[cfg(windows)]
pub use key::CredentialManager;
#[cfg(target_os = "linux")]
pub use key::SecretService;
pub use key::{KEY_LEN, Key, KeyError, KeyStore, create, memory_key, open, system, webhook_key};

#[cfg(test)]
mod tests;
#[cfg(all(test, windows))]
mod tests_credman;
