//! Tipos de configuração e validação da troca automática por limite.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Ordem padrão de prioridade entre harnesses na troca automática.
pub const DEFAULT_ORDER: [Harness; 4] = [
    Harness::Claude,
    Harness::Antigravity,
    Harness::Codex,
    Harness::Kimi,
];

/// Harness suportado pela troca automática de conta por limite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    Claude,
    Antigravity,
    Codex,
    Kimi,
}

/// Configuração persistida da troca automática por limite de uso.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitSwitchConfig {
    pub enabled: bool,
    pub allow_cross_harness: bool,
    pub harness_order: Vec<Harness>,
    pub disabled_accounts: Vec<String>,
}

/// Erros de validação, desserialização ou persistência da troca automática por limite.
#[derive(Debug, thiserror::Error)]
pub enum LimitSwitchError {
    #[error("ordem de harnesses contém item duplicado: {0}")]
    DuplicateHarness(Harness),

    #[error("ordem de harnesses está incompleta; falta {0}")]
    MissingHarness(Harness),

    #[error("lista de contas desabilitadas contém identificador vazio")]
    EmptyDisabledAccount,

    #[error("configuração de troca por limite contém JSON inválido: {0}")]
    InvalidJson(#[from] serde_json::Error),

    #[error("falha de entrada e saída na configuração de troca por limite: {0}")]
    Io(#[from] std::io::Error),
}

impl Harness {
    /// Identificador textual canônico do harness.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
            Self::Codex => "codex",
            Self::Kimi => "kimi",
        }
    }

    /// Converte o identificador textual canônico no [`Harness`] correspondente.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "claude" => Some(Self::Claude),
            "antigravity" => Some(Self::Antigravity),
            "codex" => Some(Self::Codex),
            "kimi" => Some(Self::Kimi),
            _ => None,
        }
    }
}

impl fmt::Display for Harness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Default for LimitSwitchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_cross_harness: true,
            harness_order: DEFAULT_ORDER.to_vec(),
            disabled_accounts: Vec::new(),
        }
    }
}

/// Valida se a configuração contém todos os harnesses sem duplicatas e sem contas vazias.
///
/// # Errors
///
/// - [`LimitSwitchError::DuplicateHarness`] se algum harness aparecer mais de uma vez em `harness_order`.
/// - [`LimitSwitchError::MissingHarness`] se algum dos quatro harnesses faltar em `harness_order`.
/// - [`LimitSwitchError::EmptyDisabledAccount`] se algum item de `disabled_accounts` for vazio ou só espaços.
pub fn validate(config: &LimitSwitchConfig) -> Result<(), LimitSwitchError> {
    let mut seen = BTreeSet::new();
    for &harness in &config.harness_order {
        if !seen.insert(harness) {
            return Err(LimitSwitchError::DuplicateHarness(harness));
        }
    }
    for harness in DEFAULT_ORDER {
        if !seen.contains(&harness) {
            return Err(LimitSwitchError::MissingHarness(harness));
        }
    }
    if config
        .disabled_accounts
        .iter()
        .any(|id| id.trim().is_empty())
    {
        return Err(LimitSwitchError::EmptyDisabledAccount);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_as_str_and_parse_round_trip() {
        for harness in DEFAULT_ORDER {
            let text = harness.as_str();
            assert_eq!(Harness::parse(text), Some(harness));
        }
        assert_eq!(Harness::Claude.as_str(), "claude");
        assert_eq!(Harness::Antigravity.as_str(), "antigravity");
        assert_eq!(Harness::Codex.as_str(), "codex");
        assert_eq!(Harness::Kimi.as_str(), "kimi");
        assert_eq!(Harness::parse("unknown"), None);
        assert_eq!(Harness::parse(""), None);
    }

    #[test]
    fn config_defaults_and_partial_json_deserialization() {
        let empty: LimitSwitchConfig =
            serde_json::from_str("{}").expect("JSON vazio deve usar padrões");
        assert_eq!(empty, LimitSwitchConfig::default());
        assert!(empty.enabled);
        assert!(empty.allow_cross_harness);
        assert_eq!(empty.harness_order, DEFAULT_ORDER);
        assert!(empty.disabled_accounts.is_empty());

        let partial: LimitSwitchConfig = serde_json::from_str(r#"{"enabled":false}"#)
            .expect("JSON parcial deve herdar padrões dos campos ausentes");
        assert!(!partial.enabled);
        assert!(partial.allow_cross_harness);
        assert_eq!(partial.harness_order, DEFAULT_ORDER);
        assert!(partial.disabled_accounts.is_empty());
    }

    #[test]
    fn validate_accepts_default_and_custom_order() {
        validate(&LimitSwitchConfig::default()).expect("configuração padrão deve ser válida");

        let custom = LimitSwitchConfig {
            enabled: true,
            allow_cross_harness: false,
            harness_order: vec![
                Harness::Kimi,
                Harness::Codex,
                Harness::Antigravity,
                Harness::Claude,
            ],
            disabled_accounts: vec!["claude:/conta-a".to_owned()],
        };
        validate(&custom).expect("ordem customizada completa deve ser válida");
    }

    #[test]
    fn validate_rejects_duplicate_harness() {
        let config = LimitSwitchConfig {
            harness_order: vec![
                Harness::Claude,
                Harness::Claude,
                Harness::Codex,
                Harness::Kimi,
            ],
            ..LimitSwitchConfig::default()
        };
        assert!(matches!(
            validate(&config),
            Err(LimitSwitchError::DuplicateHarness(Harness::Claude))
        ));
    }

    #[test]
    fn validate_rejects_missing_harness() {
        let config = LimitSwitchConfig {
            harness_order: vec![Harness::Claude, Harness::Antigravity, Harness::Codex],
            ..LimitSwitchConfig::default()
        };
        assert!(matches!(
            validate(&config),
            Err(LimitSwitchError::MissingHarness(Harness::Kimi))
        ));
    }

    #[test]
    fn validate_rejects_empty_and_whitespace_disabled_account() {
        for invalid in ["", "   ", "\t\n"] {
            let config = LimitSwitchConfig {
                disabled_accounts: vec![invalid.to_owned()],
                ..LimitSwitchConfig::default()
            };
            assert!(
                matches!(
                    validate(&config),
                    Err(LimitSwitchError::EmptyDisabledAccount)
                ),
                "esperava rejeição para {invalid:?}"
            );
        }
    }
}
