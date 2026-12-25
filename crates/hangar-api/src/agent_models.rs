//! Os modelos que cada conta dos agentes oferece (`GET /api/agent-models`): o `@` do campo de mensagem e a tool `accounts`.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentModels {
    #[serde(default)]
    pub agents: Vec<AgentAccount>,
    /// Contas cuja primeira leitura ainda não terminou.
    #[serde(default)]
    pub loading: Vec<AgentPending>,
    /// Contas cuja última leitura falhou; a lista anterior, quando existe, continua em `agents`.
    #[serde(default)]
    pub failed: Vec<AgentPending>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentAccount {
    pub provider: String,
    /// O valor de `conta` (Claude, Antigravity) ou `codex_account` na abertura; nulo em Kimi, Pi, omp e OpenCode.
    #[serde(default)]
    pub account: Option<String>,
    pub label: String,
    /// Id da conta em `/api/credenciais` e `/api/cotas`.
    #[serde(default)]
    pub credential: Option<String>,
    #[serde(default)]
    pub used_pct: Option<f64>,
    #[serde(default)]
    pub models: Vec<AgentModel>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentModel {
    /// O valor de `model` na abertura da sessão.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    /// Só no OpenCode, que junta modelos de vários provedores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<ModelOffer>,
}

/// Quem oferece um modelo do OpenCode, por quanto, e o que o agrupa no seletor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelOffer {
    pub provider: String,
    pub provider_name: String,
    #[serde(default)]
    pub free: bool,
    /// Igual nas ofertas do mesmo modelo, em qualquer provedor.
    pub same: String,
    #[serde(default)]
    pub family: Option<String>,
    #[serde(default)]
    pub family_order: u32,
    /// Lançamento em milissegundos Unix; 0 quando o OpenCode não sabe.
    #[serde(default)]
    pub released: i64,
    /// US$ por milhão de tokens, entrada e saída.
    #[serde(default)]
    pub price: Option<(f64, f64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentPending {
    pub provider: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}
