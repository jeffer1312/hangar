//! A memória privada, o Sonho e o cadastro de chaves de API que os dois usam. Saem juntos porque se chamam entre si; os
//! motores são o `hangar-memory` e o `hangar-dream`. O servidor só liga as rotas e implementa o [`host::Host`].
#![forbid(unsafe_code)]

pub mod api_keys;
pub mod dream;
pub mod host;
pub mod memory;

pub use host::{Host, MemoryState, Services};
