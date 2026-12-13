//! Registro de decisões do projeto na máquina da equipe. Não acessa as notas privadas.

mod ledger;
mod policy;

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::Error;

pub use policy::{validate, validate_query};

/// O servidor fornece a identidade e os membros atuais do Connect a cada operação.
/// A identificação nunca é obtida do texto da decisão.
pub struct Context<'a> {
    pub root: &'a Path,
    pub project: &'a str,
    pub org: &'a str,
    pub account: &'a str,
    pub members: &'a [String],
    pub memberships: &'a BTreeMap<String, String>,
    pub local: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Admin,
    Publisher,
    Reader,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub account: String,
    pub role: Role,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub id: Option<String>,
    pub expected_revision: u64,
    pub title: String,
    pub body: String,
    pub rationale: String,
    pub applies_to: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status,
    Search { query: String, before: Option<u64> },
    Grant { account: String, role: Option<Role> },
    Preview { digest: String },
    Publish { draft: Draft, token: String },
    Withdraw { id: String, expected_revision: u64 },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub can_revise: bool,
    pub id: String,
    pub revision: u64,
    pub sequence: u64,
    pub author: String,
    pub editor: String,
    pub updated_at: DateTime<Utc>,
    pub title: String,
    pub body: String,
    pub rationale: String,
    pub applies_to: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub draft: Option<Draft>,
    pub token: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub project: String,
    pub name: String,
    pub org: String,
    pub account: String,
    pub role: Role,
    pub sequence: u64,
    pub audience: Vec<Member>,
    pub decisions: Vec<Decision>,
    pub preview: Option<Preview>,
    pub next_before: Option<u64>,
}

/// A prévia remota recebe apenas a impressão do rascunho validado na origem.
///
/// # Errors
/// Retorna [Error::Invalid] pelos mesmos motivos de [validate].
pub fn preview_digest(draft: &Draft) -> Result<String, Error> {
    validate(draft)?;
    digest(draft)
}

/// Cria o registro na máquina do administrador, sob a trava da memória ativa.
///
/// # Errors
/// Recusa identificadores inválidos, membro ausente, projeto existente ou falha de gravação.
pub fn create(ctx: &Context<'_>, name: &str) -> Result<Response, Error> {
    ledger::create(ctx, name)
}

/// Confere o vínculo sem fornecer o conteúdo. A operação efetiva repete a autorização.
///
/// # Errors
/// Recusa conta, empresa ou projeto sem vínculo ativo e registro ilegível.
pub fn authorize(ctx: &Context<'_>) -> Result<Role, Error> {
    ledger::authorize(ctx)
}

/// Executa uma operação já autenticada com a lista de membros atual do Connect.
///
/// # Errors
/// Recusa operação sem permissão, texto impróprio, prévia vencida, conflito ou falha no registro.
pub fn execute(ctx: &Context<'_>, request: Request) -> Result<Response, Error> {
    ledger::execute(ctx, request, Utc::now())
}

fn digest<T: Serialize>(data: &T) -> Result<String, Error> {
    serde_json::to_vec(data)
        .map(|bytes| crate::fingerprint(&bytes))
        .map_err(|_| Error::Invalid)
}

#[cfg(test)]
mod tests;
