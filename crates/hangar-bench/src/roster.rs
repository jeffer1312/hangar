//! Novo competidor e tirar competidor pela tela. O arquivo muda por texto, um bloco `[[competitor]]` por vez, para
//! os comentários escritos à mão ficarem; na primeira gravação o arquivo de antes fica copiado ao lado.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hangar_session_open_policy::ServiceTier;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::record::session_safe;
use crate::suite::{Competitor, Harness, MAX_ID};
use crate::view;

const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const MAX_NAME: usize = 80;
const MAX_FIELD: usize = 500;

/// Corpo do `POST /api/bench/competitors`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCompetitor {
    pub harness: String,
    pub model: String,
    #[serde(default)]
    pub effort: Option<String>,
    /// `config_dir` (Claude e Antigravity) ou `codex_account` (Codex); sem ela, a conta padrão do harness.
    #[serde(default)]
    pub account: Option<String>,
    pub name: String,
    #[serde(default)]
    pub file: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RosterError {
    Invalid(String),
    /// Mesmo nome (id) ou mesma combinação de outro competidor.
    Exists(String),
    /// O competidor já entrou numa rodada: o histórico dele depende do id.
    Ran,
    Missing(String),
    Io(String),
}

/// O id que o nome vira: minúsculas sem acento, letras e números; o resto vira hífen.
pub(crate) fn id_from_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        };
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(MAX_ID);
    let out = out.trim_end_matches('-').to_owned();
    if out.is_empty() { "competidor".to_owned() } else { out }
}

/// Os competidores que já entraram em alguma rodada desta bancada.
pub(crate) fn ran_ids(root: &Path) -> BTreeSet<String> {
    view::run_ids(root)
        .into_iter()
        .filter_map(|run_id| view::read_run(root, &run_id).ok())
        .flat_map(|run| run["competitors"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()).map(str::to_owned).collect::<Vec<_>>())
        .collect()
}

fn text_field(value: &str, field: &str, max: usize) -> Result<Option<String>, RosterError> {
    let value = value.trim();
    if value.len() > max || value.chars().any(char::is_control) {
        return Err(RosterError::Invalid(format!("{field}: até {max} caracteres, sem quebra de linha")));
    }
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

fn current(file: &Path) -> Result<(String, Vec<Competitor>), RosterError> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((String::new(), Vec::new())),
        Err(error) => return Err(RosterError::Io(format!("{}: {error}", file.display()))),
    };
    let list = Competitor::load_all(file).map_err(|error| RosterError::Invalid(format!("o arquivo de competidores não lê ({error}); corrija à mão antes")))?;
    Ok((text, list))
}

/// `competitors.toml` → `competitors.toml.original`, só uma vez: é o arquivo como a pessoa deixou.
fn keep_original(file: &Path) -> Result<(), RosterError> {
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(".original");
    let copy = file.with_file_name(name);
    if !file.exists() || copy.exists() {
        return Ok(());
    }
    std::fs::copy(file, &copy).map(|_| ()).map_err(|error| RosterError::Io(format!("{}: {error}", copy.display())))
}

/// Grava o texto novo e confere que o arquivo ainda lê; não lendo, volta o de antes.
fn replace(file: &Path, before: &str, text: &str) -> Result<Vec<Competitor>, RosterError> {
    let io = |error: &dyn std::fmt::Display| RosterError::Io(format!("{}: {error}", file.display()));
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| io(&error))?;
    }
    keep_original(file)?;
    hangar_core::fs::atomic_write(file, text.as_bytes()).map_err(|error| io(&error))?;
    Competitor::load_all(file).map_err(|error| {
        let _ = hangar_core::fs::atomic_write(file, before.as_bytes());
        RosterError::Invalid(error.to_string())
    })
}

/// Acrescenta o competidor no fim do arquivo e devolve como ele ficou.
pub(crate) fn add(file: &Path, request: &NewCompetitor) -> Result<Value, RosterError> {
    let harness = Harness::parse(request.harness.trim()).ok_or_else(|| RosterError::Invalid("harness: use claude, codex ou antigravity".to_owned()))?;
    let model = text_field(&request.model, "model", 200)?.ok_or_else(|| RosterError::Invalid("escolha o modelo".to_owned()))?;
    let name = text_field(&request.name, "name", MAX_NAME)?.ok_or_else(|| RosterError::Invalid("dê um nome ao competidor".to_owned()))?;
    let effort = request.effort.as_deref().map(|e| text_field(e, "effort", 20)).transpose()?.flatten();
    if effort.as_deref().is_some_and(|e| !EFFORTS.contains(&e)) {
        return Err(RosterError::Invalid(format!("effort: use {}", EFFORTS.join(", "))));
    }
    let account = request.account.as_deref().map(|a| text_field(a, "account", MAX_FIELD)).transpose()?.flatten();
    let id = id_from_name(&name);
    let (before, list) = current(file)?;
    if let Some(same) = list.iter().find(|c| c.id == id || session_safe(&c.id) == session_safe(&id) || c.name.trim() == name) {
        return Err(RosterError::Exists(format!("já há um competidor com esse nome: {} ({})", same.name, same.id)));
    }
    // O novo nasce na velocidade padrão: o igual no resto com outra velocidade roda diferente.
    let twin = |c: &&Competitor| c.harness == harness && c.model == model && c.effort == effort && c.account == account && c.engine.is_none() && c.service_tier == ServiceTier::Default;
    if let Some(same) = list.iter().find(twin) {
        return Err(RosterError::Exists(format!("{} já é esse harness, modelo, esforço e conta", same.name)));
    }
    let mut entry = toml::Table::new();
    entry.insert("id".into(), id.clone().into());
    entry.insert("name".into(), name.into());
    entry.insert("harness".into(), harness.as_str().into());
    entry.insert("model".into(), model.into());
    if let Some(effort) = &effort {
        entry.insert("effort".into(), effort.clone().into());
    }
    if let Some(account) = &account {
        entry.insert("account".into(), account.clone().into());
    }
    let block = toml::to_string(&entry).map_err(|error| RosterError::Io(error.to_string()))?;
    let mut text = before.clone();
    if !text.is_empty() {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
    }
    text.push_str("[[competitor]]\n");
    text.push_str(&block);
    let saved = replace(file, &before, &text)?;
    let made = saved.iter().find(|c| c.id == id).ok_or_else(|| RosterError::Io(format!("{id} não ficou no arquivo")))?;
    Ok(json!({"id": made.id, "name": made.name, "harness": made.harness, "model": made.model, "effort": made.effort, "account": made.account}))
}

/// O texto antes do primeiro bloco e cada bloco `[[competitor]]` com as linhas dele.
fn blocks(text: &str) -> (String, Vec<String>) {
    let (mut head, mut out) = (String::new(), Vec::<String>::new());
    for line in text.split_inclusive('\n') {
        if line.trim() == "[[competitor]]" {
            out.push(String::new());
        }
        match out.last_mut() {
            Some(block) => block.push_str(line),
            None => head.push_str(line),
        }
    }
    (head, out)
}

/// Tira o competidor que nunca entrou numa rodada.
pub(crate) fn remove(root: &Path, file: &Path, id: &str) -> Result<(), RosterError> {
    let (before, list) = current(file)?;
    if !list.iter().any(|c| c.id == id) {
        return Err(RosterError::Missing(format!("competidor {id} não está em {}", file.display())));
    }
    if ran_ids(root).contains(id) {
        return Err(RosterError::Ran);
    }
    let (head, found) = blocks(&before);
    let block_id = |block: &str| toml::from_str::<toml::Table>(block).ok()?.get("competitor")?.as_array()?.first()?.get("id")?.as_str().map(str::to_owned);
    let kept: Vec<&String> = found.iter().filter(|block| block_id(block).as_deref() != Some(id)).collect();
    if kept.len() + 1 != found.len() {
        return Err(RosterError::Invalid(format!("{id} não está num bloco [[competitor]] próprio; tire à mão em {}", file.display())));
    }
    let mut text = head;
    for block in kept {
        text.push_str(block);
    }
    replace(file, &before, &text).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(name: &str, model: &str) -> NewCompetitor {
        NewCompetitor { harness: "codex".into(), model: model.into(), effort: Some("high".into()), account: None, name: name.into(), file: None }
    }

    #[test]
    fn the_id_comes_from_the_name() {
        assert_eq!(id_from_name("Codex · GPT Ótimo 2"), "codex-gpt-otimo-2");
        assert_eq!(id_from_name("  ··  "), "competidor");
        assert!(id_from_name(&"x ".repeat(60)).len() <= MAX_ID);
    }

    /// O primeiro novo copia o arquivo de antes ao lado; o comentário escrito à mão fica; o mesmo nome e a mesma
    /// combinação são recusados.
    #[test]
    fn a_new_competitor_is_appended_once_and_the_original_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("competitors.toml");
        let original = "# escrito à mão\n[[competitor]]\nid = \"base\"\nname = \"Base\"\nharness = \"claude\"\nmodel = \"modelo-a\"\n";
        std::fs::write(&file, original).unwrap();
        let made = add(&file, &request("Codex · Modelo B", "modelo-b")).unwrap();
        assert_eq!((&made["id"], &made["harness"], &made["effort"]), (&json!("codex-modelo-b"), &json!("codex"), &json!("high")));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with(original), "{text}");
        assert_eq!(std::fs::read_to_string(dir.path().join("competitors.toml.original")).unwrap(), original);
        let ids: Vec<String> = Competitor::load_all(&file).unwrap().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["base", "codex-modelo-b"]);
        add(&file, &request("Outro", "modelo-c")).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("competitors.toml.original")).unwrap(), original, "a cópia é a de antes da primeira gravação");
        assert!(matches!(add(&file, &request("codex modelo b", "modelo-z")), Err(RosterError::Exists(_))), "o mesmo id");
        assert!(matches!(add(&file, &request("Mais um", "modelo-b")), Err(RosterError::Exists(_))), "a mesma combinação");
        assert!(matches!(add(&file, &NewCompetitor { harness: "pi".into(), ..request("X", "m") }), Err(RosterError::Invalid(_))));
        assert!(matches!(add(&file, &NewCompetitor { effort: Some("enorme".into()), ..request("Y", "m") }), Err(RosterError::Invalid(_))));
        assert!(matches!(add(&file, &request("Z", "  ")), Err(RosterError::Invalid(_))));
    }

    /// O mesmo modelo, esforço e conta noutra velocidade roda diferente: a referência na padrão entra ao lado.
    #[test]
    fn the_default_tier_is_not_the_same_setup_as_fast() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("competitors.toml");
        std::fs::write(&file, "[[competitor]]\nid = \"rapido\"\nname = \"Rápido\"\nharness = \"codex\"\nmodel = \"modelo-b\"\neffort = \"high\"\nservice_tier = \"priority\"\n").unwrap();
        add(&file, &request("Padrão", "modelo-b")).unwrap();
        assert!(matches!(add(&file, &request("De novo", "modelo-b")), Err(RosterError::Exists(_))), "dois na padrão continuam iguais");
    }

    #[test]
    fn a_missing_file_is_created_without_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bench").join("competitors.toml");
        add(&file, &request("Primeiro", "m")).unwrap();
        assert_eq!(Competitor::load_all(&file).unwrap().len(), 1);
        assert!(!dir.path().join("bench").join("competitors.toml.original").exists());
    }

    /// Só sai quem nunca entrou numa rodada; os outros blocos e comentários ficam.
    #[test]
    fn only_a_competitor_that_never_ran_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("bench");
        let file = root.join("competitors.toml");
        add(&file, &request("Rodou", "m1")).unwrap();
        add(&file, &request("Nunca", "m2")).unwrap();
        add(&file, &request("Fica", "m3")).unwrap();
        let run = root.join("runs").join("r1");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("run.json"), json!({"run_id": "r1", "created_ts": 1.0, "competitors": [{"id": "rodou"}]}).to_string()).unwrap();
        assert_eq!(remove(&root, &file, "rodou"), Err(RosterError::Ran));
        assert!(matches!(remove(&root, &file, "ninguem"), Err(RosterError::Missing(_))));
        remove(&root, &file, "nunca").unwrap();
        let ids: Vec<String> = Competitor::load_all(&file).unwrap().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["rodou", "fica"]);
        assert_eq!(ran_ids(&root), BTreeSet::from(["rodou".to_owned()]));
    }
}
