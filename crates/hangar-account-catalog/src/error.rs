use serde_json::{Value, json};

#[derive(Debug)]
pub struct AccountError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub params: Value,
}
impl AccountError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>, params: Value) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            params,
        }
    }
    pub fn codex(status: u16, code: &'static str, id: Option<&str>) -> Self {
        let message = match code {
            "codex_account_not_found" => "conta Codex não encontrada",
            "codex_account_exists" => "conta Codex já existe",
            "codex_account_default_protected" => "a conta padrão do Codex não pode ser apagada",
            "codex_account_invalid_marker" => "conta Codex inválida",
            "codex_account_in_use" => "conta Codex está em uso",
            "codex_account_prepare_required" => "prepare a conta Codex antes do login",
            "codex_account_auth_storage_invalid" => {
                "a conta Codex precisa usar armazenamento em arquivo"
            }
            "codex_login_attempt_mismatch" => "a tentativa de login já mudou",
            "codex_account_delete_failed" => "não foi possível apagar a conta Codex",
            "codex_account_sign_out_failed" => "o Codex não conseguiu sair da conta",
            "codex_account_sign_out_unconfirmed" => {
                "o Codex saiu, mas não consegui confirmar que a conta ficou deslogada"
            }
            _ => "operação de conta Codex recusada",
        };
        Self::new(
            status,
            code,
            message,
            id.map(|id| json!({"account_id":id}))
                .unwrap_or_else(|| json!({})),
        )
    }
    pub fn io() -> Self {
        Self::new(
            503,
            "account_storage_unavailable",
            "não foi possível consultar as contas",
            json!({}),
        )
    }
}
