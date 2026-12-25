//! O diário do `hangar-core` e, nos testes, a leitura dele.
pub use hangar_core::diag::*;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
