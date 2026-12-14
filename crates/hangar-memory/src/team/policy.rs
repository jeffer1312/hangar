use std::sync::LazyLock;

use regex::RegexSet;

use hangar_dream::secrets::scrub;

use super::Draft;
use crate::{Error, summary};

static RESTRICTED: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new([
        // Endereços, caminhos absolutos, anexos e referências do acervo particular.
        r"(?i)(?:[a-z][a-z0-9+.-]*://|www\.|mailto:|file:|data:\w+/|localhost\b|\.local\b|\.internal\b|\.ts\.net\b|hangar\.dev\.br\b)",
        r#"(?i)(?:^|[\s(<=':\x60"\[])(?:[a-z]:)?/|~/|\\|(?:^|/)\.\./|%[0-9a-f]{2}"#,
        r"(?i)(?:\$\{?(?:home|userprofile|appdata|localappdata|temp|tmp|xdg_[a-z_]+)\}?|%[a-z_][a-z0-9_]*%|~[a-z0-9_-]*)[/\\]",
        r"(?i)(?:^|[^\w])(?:\.ssh|\.aws|\.gnupg|\.kube|\.config|\.env|\.npmrc|\.netrc|id_rsa|id_ed25519)(?:\b|/)",
        r"(?i)\b(?:memory|session|transcript|conversation|chat|conversa|memória|nota|sessão|arquivo)[/_-](?:private|local|privad[oa]|[0-9a-f]{8,})\b",
        r"(?i)\b(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b|\b[0-9a-f]*::[0-9a-f]*:[0-9a-f]*\b",
        r"(?i)@|\[\[|\]\s*\(|\]\s*\[|<[^>]*>|\.(?:jsonl|sqlite3?|env|pem)\b",
        r"(?i)\b(?:memory|note|session|conversation|transcript|hangar-ref|memória|sessão)[-_ ]?(?:id)?\s*[:=]|(?:\.hangar|\.claude|\.codex|\.ssh)\b",
        r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b",
        r#"(?i)\b(?:accessToken|refreshToken|idToken|apiKey|clientSecret|dbPassword|authToken|privateKey|accessKey)["']?\s*[:=]"#,
        // Também recusa credenciais que já tenham passado por uma máscara parcial.
        r#"(?i)\b(?:[a-z0-9]+_)*(?:password|passwd|senha|segredo|chave|key|secret|token|authorization|credencial|credential)["']?\s*[:=]|\b(?:bearer|basic)\s+\S+"#,
        r"(?i)\b(?:password|passwd|senha|segredo|token|credencial|credential|secret|chave(?:\s+(?:de\s+)?api)?|api[-_ ]?key)\b\s*(?:é|eh|is|vale|igual a|->|=>)\s*\S",
        r"(?i)\b(?:senha|password|token|secret|credencial|chave)(?:\s+(?:de|do|da)\s+[\w.-]+){1,3}\s*[:=]",
        r"(?i)\b(?:authorization|cookie|x-api-key|access[_-]?key|secret[_-]?key|set-cookie|private[_-]?key|passphrase|pwd|api[_-]?token|pat|oauth|sessionid|session_token)\s*[:=]",
        r"(?i)-----BEGIN|\b(?:sk-|glpat-|github_pat_|gh[pousr]_|xox[abpr]-|tskey-|hf_|AKIA|AIza)[a-z0-9_-]{6,}",
        r"[\w+/=-]{32,}",
        // Um trecho estruturado do chat não é uma decisão publicável.
        r#"(?im)^\s*(?:[-*>\x60"]\s*)*(?:human|system|user|assistant|tool|developer|usuário|usuario|assistente|sistema|agente|ferramenta|claude|codex)\s*[:>]"#,
        r#"(?i)["'](?:messages|role|tool_calls?|session_id|conversation_id|transcript)["']\s*:|\x60{3}|<\|"#,
    ])
    .expect("filtros de publicação")
});

/// Recusa referências privadas e credenciais em vez de alterar o texto que será publicado.
///
/// # Errors
/// [Error::Invalid] para dados restritos, revisão inválida ou campo fora dos limites.
pub fn validate(draft: &Draft) -> Result<(), Error> {
    match &draft.id {
        None if draft.expected_revision == 0 => (),
        Some(id) if hex_id(id) && draft.expected_revision > 0 => (),
        _ => return Err(Error::Invalid),
    }
    field(&draft.title, 200, false)?;
    field(&draft.body, 4096, true)?;
    field(&draft.rationale, 1024, true)?;
    if !draft.applies_to.is_empty() {
        field(&draft.applies_to, 1024, true)?;
    }
    Ok(())
}

/// Verifica também o texto da consulta antes de ele sair da máquina do solicitante.
///
/// # Errors
/// [Error::Invalid] para consulta extensa, sensível ou com caracteres de controle.
pub fn validate_query(query: &str) -> Result<(), Error> {
    if query.is_empty() {
        return Ok(());
    }
    field(query, 512, false)
}

pub(super) fn hex_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

pub(super) fn slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
}

pub(super) fn field(value: &str, max: usize, multiline: bool) -> Result<(), Error> {
    if value.len() > max
        || value.trim().is_empty()
        || value.chars().any(|c| {
            (c.is_control() && !(multiline && c == '\n'))
                || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
        || value.lines().any(|line| summary::injected(line.trim()))
        || scrub(value) != value
        || RESTRICTED.is_match(value)
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
