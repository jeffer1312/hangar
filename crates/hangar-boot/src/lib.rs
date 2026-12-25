//! Subida do `hangar-server`: configuração, vida do processo e aviso ao systemd.
pub mod life;
#[cfg(unix)]
pub mod locale;
pub mod notify;
pub mod settings;
pub mod trace;
