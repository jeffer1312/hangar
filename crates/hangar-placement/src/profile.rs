//! Perfil da máquina (`~/.hangar/machine-profile.json`), serviços locais e normalização de nomes/apelidos.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::store::{Invalid, SaveError};

pub const MAX_LABEL_CHARS: usize = 80;
pub const MAX_NOTES_CHARS: usize = 400;
pub const MAX_ALIASES: usize = 16;
pub const MAX_ALIAS_CHARS: usize = 64;

/// Identidade legível configurada pelo dono em cada máquina (rótulo, apelidos e nota do papel).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MachineProfile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Serviço/projeto de desenvolvimento cadastrado em `~/.hangar/config/projects.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineService {
    pub name: String,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

/// Capacidades detectadas automaticamente nesta máquina.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MachineCapabilities {
    pub desktop: bool,
    pub whatsapp: bool,
    pub vault_owner: bool,
}

#[derive(Deserialize)]
struct RawProjectEntry {
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    port: Option<u16>,
}

impl MachineProfile {
    /// Verdadeiro quando nenhum campo de perfil está preenchido.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.label.as_deref().is_none_or(|s| s.trim().is_empty())
            && self.notes.as_deref().is_none_or(|s| s.trim().is_empty())
            && self.aliases.iter().all(|a| a.trim().is_empty())
    }

    /// Remove espaços das bordas, elimina campos vazios e remove apelidos duplicados (case-insensitive).
    #[must_use]
    pub fn normalized(&self) -> Self {
        let label = self.label.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let notes = self.notes.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let mut seen = Vec::new();
        let mut aliases = Vec::new();
        for alias in &self.aliases {
            let trimmed = alias.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = trimmed.to_lowercase();
            if !seen.contains(&key) {
                seen.push(key);
                aliases.push(trimmed.to_owned());
            }
        }
        Self { label, aliases, notes }
    }
}

/// Caminho do perfil desta máquina: `~/.hangar/machine-profile.json`.
#[must_use]
pub fn profile_path(home: &Path) -> PathBuf {
    home.join(".hangar").join("machine-profile.json")
}

/// Lê o perfil salvo desta máquina; ausente vale o padrão vazio.
///
/// # Errors
///
/// Retorna erro de I/O ou JSON inválido quando o arquivo existe mas não pode ser lido.
pub fn load_profile(home: &Path) -> io::Result<MachineProfile> {
    match hangar_core::fs::read_replaced(&profile_path(home)) {
        Ok(raw) => serde_json::from_slice::<MachineProfile>(&raw).map(|p| p.normalized()).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(MachineProfile::default()),
        Err(error) => Err(error),
    }
}

/// Valida e grava atomicamente o perfil desta máquina.
///
/// # Errors
///
/// - [`SaveError::Invalid`] se algum campo violar limite de tamanho ou contiver caractere de controle.
/// - [`SaveError::Io`] se não for possível criar o diretório ou gravar o arquivo.
pub fn save_profile(home: &Path, profile: &MachineProfile) -> Result<MachineProfile, SaveError> {
    let clean = profile.normalized();
    validate_profile(&clean).map_err(SaveError::Invalid)?;
    let path = profile_path(home);
    let parent = path.parent().ok_or_else(|| SaveError::Io(io::Error::other("sem pasta")))?;
    std::fs::create_dir_all(parent).map_err(SaveError::Io)?;
    let bytes = serde_json::to_vec_pretty(&clean).map_err(|e| SaveError::Io(io::Error::other(e)))?;
    hangar_core::fs::atomic_write(&path, &bytes).map_err(SaveError::Io)?;
    Ok(clean)
}

/// Valida limites e caracteres de controle de um [`MachineProfile`].
///
/// # Errors
///
/// Retorna [`Invalid`] indicando o campo rejeitado.
pub fn validate_profile(profile: &MachineProfile) -> Result<(), Invalid> {
    let bad = |field: String| Err(Invalid { field });
    if let Some(label) = &profile.label {
        if label.chars().count() > MAX_LABEL_CHARS || has_forbidden_control(label, false) {
            return bad("label".into());
        }
    }
    if let Some(notes) = &profile.notes {
        if notes.chars().count() > MAX_NOTES_CHARS || has_forbidden_control(notes, true) {
            return bad("notes".into());
        }
    }
    if profile.aliases.len() > MAX_ALIASES {
        return bad("aliases".into());
    }
    for (i, alias) in profile.aliases.iter().enumerate() {
        if alias.trim().is_empty()
            || alias.chars().count() > MAX_ALIAS_CHARS
            || alias.contains("::")
            || has_forbidden_control(alias, false)
        {
            return bad(format!("aliases[{i}]"));
        }
    }
    Ok(())
}

/// Lê os serviços/projetos configurados em `~/.hangar/config/projects.json`; ausente ou ilegível volta vazio.
#[must_use]
pub fn load_services(home: &Path) -> Vec<MachineService> {
    let path = home.join(".hangar").join("config").join("projects.json");
    match hangar_core::fs::read_replaced(&path) {
        Ok(raw) => parse_services(&raw),
        Err(_) => Vec::new(),
    }
}

/// Extrai a lista ordenada de [`MachineService`] a partir do JSON de `projects.json`.
#[must_use]
pub fn parse_services(raw: &[u8]) -> Vec<MachineService> {
    let Ok(map) = serde_json::from_slice::<BTreeMap<String, RawProjectEntry>>(raw) else {
        return Vec::new();
    };
    map.into_iter()
        .filter_map(|(name, entry)| {
            let name = name.trim().to_owned();
            let cwd = entry.cwd?.trim().to_owned();
            if name.is_empty() || cwd.is_empty() {
                return None;
            }
            Some(MachineService { name, cwd, port: entry.port })
        })
        .collect()
}

/// Normaliza identificadores e apelidos de máquina para comparação tolerante:
/// minúsculas, separa em blocos alfanuméricos, remove zeros à esquerda em blocos numéricos
/// (`"workstation 2"` e `"workstation-02"` viram `"workstation-2"`).
#[must_use]
pub fn normalize_machine_token(raw: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                current.push(lower);
            }
        } else if !current.is_empty() {
            parts.push(normalize_segment(&current));
            current.clear();
        }
    }
    if !current.is_empty() {
        parts.push(normalize_segment(&current));
    }
    parts.join("-")
}

fn normalize_segment(segment: &str) -> String {
    if segment.chars().all(|c| c.is_ascii_digit()) {
        let stripped = segment.trim_start_matches('0');
        if stripped.is_empty() { "0".to_owned() } else { stripped.to_owned() }
    } else {
        segment.to_owned()
    }
}

fn has_forbidden_control(text: &str, allow_newline: bool) -> bool {
    text.chars().any(|c| c.is_control() && !(allow_newline && matches!(c, '\n' | '\r' | '\t')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_profile_defaults_empty_and_round_trips() {
        let home = tempfile::tempdir().expect("tempdir");
        let empty = load_profile(home.path()).expect("load missing");
        assert!(empty.is_empty());

        let input = MachineProfile {
            label: Some("  Workstation 2  ".into()),
            aliases: vec![" workstation 2 ".into(), "WORKSTATION 2".into(), "".into(), "pc trabalho".into()],
            notes: Some("  Windows build server com GPU  ".into()),
        };
        let saved = save_profile(home.path(), &input).expect("save profile");
        assert_eq!(saved.label.as_deref(), Some("Workstation 2"));
        assert_eq!(saved.aliases, vec!["workstation 2", "pc trabalho"]);
        assert_eq!(saved.notes.as_deref(), Some("Windows build server com GPU"));
        assert_eq!(load_profile(home.path()).expect("reload"), saved);
    }

    #[test]
    fn invalid_profile_is_rejected_without_writing() {
        let home = tempfile::tempdir().expect("tempdir");
        let too_long_label = MachineProfile { label: Some("a".repeat(MAX_LABEL_CHARS + 1)), ..Default::default() };
        assert!(matches!(save_profile(home.path(), &too_long_label), Err(SaveError::Invalid(Invalid { field })) if field == "label"));

        let bad_alias = MachineProfile { aliases: vec!["a::b".into()], ..Default::default() };
        assert!(matches!(save_profile(home.path(), &bad_alias), Err(SaveError::Invalid(Invalid { field })) if field == "aliases[0]"));

        let ctrl_label = MachineProfile { label: Some("abc\ndef".into()), ..Default::default() };
        assert!(matches!(save_profile(home.path(), &ctrl_label), Err(SaveError::Invalid(Invalid { field })) if field == "label"));

        assert!(!profile_path(home.path()).exists());
    }

    #[test]
    fn normalize_machine_token_matches_human_variants() {
        assert_eq!(normalize_machine_token("workstation-02"), "workstation-2");
        assert_eq!(normalize_machine_token("workstation 2"), "workstation-2");
        assert_eq!(normalize_machine_token("Workstation_002"), "workstation-2");
        assert_eq!(normalize_machine_token("Laptop Home"), "laptop-home");
        assert_eq!(normalize_machine_token("laptop-home"), "laptop-home");
        assert_eq!(normalize_machine_token("srv-00"), "srv-0");
    }

    #[test]
    fn parse_services_reads_projects_json_shape() {
        let raw = br#"{
            "web-app": {"cwd": "/home/user/web-app", "command": "pnpm dev", "port": 3000},
            "sem-porta": {"cwd": "/home/user/app"},
            "invalido": {"command": "echo oi"}
        }"#;
        let services = parse_services(raw);
        assert_eq!(
            services,
            vec![
                MachineService { name: "sem-porta".into(), cwd: "/home/user/app".into(), port: None },
                MachineService { name: "web-app".into(), cwd: "/home/user/web-app".into(), port: Some(3000) },
            ]
        );
    }
}
