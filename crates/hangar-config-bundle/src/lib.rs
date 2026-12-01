//! Leitura e aplicação de pacotes portáveis, sem estado global do servidor.
#![forbid(unsafe_code)]

mod install;

pub mod apply;
pub mod bundle;
pub mod files;
pub mod source;

use std::{collections::BTreeSet, future::Future, path::Path};

use serde_json::Value;

use crate::{apply::Apply, bundle::Error, source::Context};

pub use hangar_core::path_markers as paths;

/// Serviços vivos do destino; formatos e escritas pertencem ao motor.
pub trait Services: Sized + Send {
    fn new(context: &Context) -> Self;
    fn valid_account_name(name: &str) -> bool;
    fn is_own_hook(command: &str, own: &BTreeSet<String>) -> bool;
    fn apply_account(apply: &mut Apply<Self>, name: &str, entry: &Value) -> Result<(), Error>;
    fn apply_preferences(apply: &mut Apply<Self>) -> Result<(), Error>;
    /// O `statusLine` do Hangar como esta máquina o grava; `None` deixa a forma portável (a de antes).
    fn status_line_command(&self) -> Option<String>;
    fn edit_codex(
        &self,
        context: &Context,
        backups: &Path,
        config: &Value,
    ) -> impl Future<Output = Result<Vec<String>, Error>> + Send;
}

#[cfg(test)]
mod review_tests;
