//! Leitura e aplicação de pacotes portáveis, sem estado global do servidor.
#![forbid(unsafe_code)]

mod install;

pub mod apply;
pub mod bundle;
pub mod files;
pub mod rules;
pub mod source;

use std::{collections::BTreeSet, future::Future, path::Path};

use serde_json::{Map, Value};

use crate::{
    apply::Apply,
    bundle::{Bundle, Error, Fingerprint},
    source::{Context, Edit},
};

pub use hangar_core::path_markers as paths;
pub use install::login_site;

/// O nome da conta e o que saiu dela: o caminho no arquivo e o valor.
pub type TakenFromAccount = (String, Vec<(Vec<String>, Value)>);

/// O que uma limpeza das contas fez.
#[derive(Debug, Default)]
pub struct ErasedFromAccounts {
    pub taken: Vec<TakenFromAccount>,
    /// As que não se leem: ficam como estão, com o motivo, e não impedem.
    pub unread: Vec<String>,
    /// As que têm o valor e não deram para mexer agora, com o motivo.
    pub blocked: Vec<String>,
}

/// Serviços vivos do destino; formatos e escritas pertencem ao motor.
pub trait Services: Sized + Send {
    fn new(context: &Context) -> Self;
    fn valid_account_name(name: &str) -> bool;
    fn is_own_hook(command: &str, own: &BTreeSet<String>) -> bool;
    fn apply_account(apply: &mut Apply<Self>, name: &str, entry: &Value) -> Result<(), Error>;
    fn apply_preferences(apply: &mut Apply<Self>) -> Result<(), Error>;
    /// Lê e regrava um item `chave → valor` (`engines`, `api_keys`, `hangar_settings`) sob a trava do dono. `bundle` diz
    /// o que mais vem junto.
    fn edit_values(&self, context: &Context, bundle: &Bundle, item: &str, change: Edit) -> Result<(), Error>;
    /// O valor como esta versão o guarda, ou o código da recusa. `shared`: o que é só de uma máquina não entra.
    fn accept_value(
        &self,
        context: &Context,
        item: &str,
        key: &str,
        value: Value,
        entries: &Map<String, Value>,
        shared: bool,
    ) -> Result<Value, &'static str>;
    /// O impresso da entrada de arquivos como está aqui; `None` = não existe.
    fn fingerprint(context: &Context, item: &str, name: &str) -> Result<Option<Fingerprint>, Error>;
    /// O `statusLine` do Hangar como esta máquina o grava; `None` mantém a barra que já está aqui.
    fn status_line_command(&self) -> Option<String>;
    /// Tira das contas espelhadas o que está saindo do principal, onde o valor é o mesmo; plugin, com qualquer valor. `file` é o nome do arquivo na pasta
    /// da conta, e cada item, o caminho dentro dele. `spared` ficam de fora.
    fn erase_from_accounts(&self, context: &Context, file: &str, gone: &[(Vec<String>, Value)], spared: &BTreeSet<String>) -> ErasedFromAccounts;
    /// Devolve às contas o que `erase_from_accounts` tirou, onde a chave continua ausente.
    fn give_back_to_accounts(&self, context: &Context, file: &str, taken: &[TakenFromAccount]);
    /// `null` em `config` tira a chave. `exact`: a lista de servidores fica como veio, sem juntar com a daqui.
    fn edit_codex(
        &self,
        context: &Context,
        backups: &Path,
        config: &Value,
        exact: bool,
    ) -> impl Future<Output = Result<Vec<String>, Error>> + Send;
}

#[cfg(test)]
mod review_tests;
