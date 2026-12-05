//! Regras puras de domínio da Empresa no Hangar Connect: validação de campos, normalização de
//! código de entrada e políticas de permissão para agentes (MCP / hangar-send).
#![deny(unsafe_code)]

use serde::{Deserialize, Serialize};

pub const MAX_ORG_NAME_CHARS: usize = 64;
pub const MAX_DISPLAY_NAME_CHARS: usize = 64;
pub const MAX_NOTE_CHARS: usize = 200;
pub const ORG_INVITE_TTL_SECS: f64 = 30.0 * 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrgRole {
    Admin,
    Member,
}

impl OrgRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InviteLevel {
    View,
    Full,
}

impl InviteLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Full => "full",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrgValidationError {
    InvalidSlug,
    InvalidName,
    InvalidDisplayName,
    InvalidNote,
    InvalidJoinCode,
    InvalidRole,
    AgentFullForbidden,
    OrgAmbiguous(Vec<String>),
    NoOrg,
}

impl OrgValidationError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidSlug => "erro_org_slug_invalido",
            Self::InvalidName => "erro_org_nome_invalido",
            Self::InvalidDisplayName => "erro_org_display_name_invalido",
            Self::InvalidNote => "erro_org_nota_invalida",
            Self::InvalidJoinCode => "erro_org_codigo_invalido",
            Self::InvalidRole => "erro_org_papel_invalido",
            Self::AgentFullForbidden => "erro_org_agente_so_view",
            Self::OrgAmbiguous(_) => "erro_org_ambigua",
            Self::NoOrg => "erro_org_sem_empresa",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::InvalidSlug => "identificador da empresa inválido (use 1 a 32 letras minúsculas, números ou hífen)".into(),
            Self::InvalidName => "nome da empresa inválido (1 a 64 caracteres)".into(),
            Self::InvalidDisplayName => "nome de exibição inválido (máximo 64 caracteres)".into(),
            Self::InvalidNote => "recado inválido (máximo 200 caracteres)".into(),
            Self::InvalidJoinCode => "código ou link de convite da empresa inválido".into(),
            Self::InvalidRole => "papel inválido (use admin ou member)".into(),
            Self::AgentFullForbidden => "agentes só podem pedir par no nível view".into(),
            Self::OrgAmbiguous(slugs) => format!("você pertence a mais de uma empresa ({}); informe --org", slugs.join(", ")),
            Self::NoOrg => "esta conta ainda não faz parte de nenhuma empresa no Connect".into(),
        }
    }
}

impl std::fmt::Display for OrgValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for OrgValidationError {}

pub fn normalize_slug(raw: &str) -> Result<String, OrgValidationError> {
    let s = raw.trim().to_ascii_lowercase();
    let b = s.as_bytes();
    let edge = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let ok = (1..=32).contains(&b.len())
        && b.iter().all(|&c| edge(c) || c == b'-')
        && edge(b[0])
        && edge(b[b.len() - 1])
        && !s.contains("--");
    if ok { Ok(s) } else { Err(OrgValidationError::InvalidSlug) }
}

pub fn normalize_org_name(raw: &str) -> Result<String, OrgValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_ORG_NAME_CHARS || trimmed.chars().any(|c| c.is_control()) {
        return Err(OrgValidationError::InvalidName);
    }
    Ok(trimmed.to_owned())
}

pub fn normalize_display_name(raw: Option<&str>) -> Result<Option<String>, OrgValidationError> {
    let Some(raw) = raw else { return Ok(None) };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_DISPLAY_NAME_CHARS || trimmed.chars().any(|c| c.is_control()) {
        return Err(OrgValidationError::InvalidDisplayName);
    }
    Ok(Some(trimmed.to_owned()))
}

pub fn normalize_note(raw: Option<&str>) -> Result<Option<String>, OrgValidationError> {
    let Some(raw) = raw else { return Ok(None) };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_NOTE_CHARS || trimmed.chars().any(|c| c.is_control()) {
        return Err(OrgValidationError::InvalidNote);
    }
    Ok(Some(trimmed.to_owned()))
}

/// Aceita `ORG-...` ou `hangar://org/ORG-...` e devolve o código canônico em maiúsculas.
pub fn normalize_join_code(raw: &str) -> Result<String, OrgValidationError> {
    let upper = raw.trim().to_ascii_uppercase();
    let stripped = upper.strip_prefix("HANGAR://ORG/").unwrap_or(&upper).trim_end_matches('/');
    let ok = stripped.starts_with("ORG-")
        && (8..=32).contains(&stripped.len())
        && stripped[4..].bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    if ok { Ok(stripped.to_owned()) } else { Err(OrgValidationError::InvalidJoinCode) }
}

/// Política fixa para agentes (MCP e `hangar-send`): só podem pedir par em nível `view`, nunca `full`.
pub fn resolve_agent_pair_level(requested: Option<&str>) -> Result<InviteLevel, OrgValidationError> {
    match requested {
        None | Some("view") => Ok(InviteLevel::View),
        Some("full") | Some(_) => Err(OrgValidationError::AgentFullForbidden),
    }
}

/// Resolve a empresa alvo quando `--org` é opcional: auto-seleciona com 1 empresa e pede `--org` com 2+.
pub fn select_org_slug(explicit: Option<&str>, available: &[String]) -> Result<String, OrgValidationError> {
    if let Some(raw) = explicit {
        return normalize_slug(raw);
    }
    match available {
        [] => Err(OrgValidationError::NoOrg),
        [one] => Ok(one.clone()),
        many => Err(OrgValidationError::OrgAmbiguous(many.to_vec())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_join_code_from_raw_and_deep_link() {
        assert_eq!(normalize_join_code("org-pm82k9x4t2q1").unwrap(), "ORG-PM82K9X4T2Q1");
        assert_eq!(normalize_join_code("  hangar://org/ORG-PM82K9X4T2Q1/ ").unwrap(), "ORG-PM82K9X4T2Q1");
        assert!(normalize_join_code("https://connect.hangar.dev.br/org/ORG-1234").is_err());
        assert!(normalize_join_code("ORG-12").is_err());
    }

    #[test]
    fn agent_pair_policy_forbids_full() {
        assert_eq!(resolve_agent_pair_level(None).unwrap(), InviteLevel::View);
        assert_eq!(resolve_agent_pair_level(Some("view")).unwrap(), InviteLevel::View);
        assert_eq!(resolve_agent_pair_level(Some("full")).unwrap_err(), OrgValidationError::AgentFullForbidden);
    }

    #[test]
    fn select_org_slug_handles_zero_one_and_many() {
        assert_eq!(select_org_slug(None, &[]).unwrap_err(), OrgValidationError::NoOrg);
        assert_eq!(select_org_slug(None, &["promedico".into()]).unwrap(), "promedico");
        assert!(matches!(select_org_slug(None, &["a".into(), "b".into()]), Err(OrgValidationError::OrgAmbiguous(_))));
        assert_eq!(select_org_slug(Some("Promedico"), &["a".into(), "b".into()]).unwrap(), "promedico");
    }

    #[test]
    fn note_and_display_name_enforce_limits() {
        assert_eq!(normalize_note(Some("  oi  ")).unwrap().as_deref(), Some("oi"));
        assert_eq!(normalize_note(Some("   ")).unwrap(), None);
        assert_eq!(normalize_note(Some(&"a".repeat(201))).unwrap_err(), OrgValidationError::InvalidNote);
        assert_eq!(normalize_display_name(Some(&"a".repeat(65))).unwrap_err(), OrgValidationError::InvalidDisplayName);
    }
}
