//! Novo competidor e tirar competidor pela tela. O arquivo muda por texto, um bloco `[[competitor]]` por vez, para
//! os comentários escritos à mão ficarem; na primeira gravação o arquivo de antes fica copiado ao lado.
use std::collections::{BTreeMap, BTreeSet};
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

/// Corpo do `POST /api/bench/competitors/variant`: a troca de modelo, esforço ou conta de um agente na tela.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariantRequest {
    pub harness: String,
    pub model: String,
    /// O modelo como a tela o mostra; entra no nome.
    pub model_label: String,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub account_label: Option<String>,
    /// O competidor trocado: dele vêm a velocidade (mesmo harness) e o motor (mesmo modelo).
    #[serde(default)]
    pub from: Option<String>,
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

/// Harness, modelo, esforço e conta de um pedido, conferidos.
fn choice(harness: &str, model: &str, effort: Option<&str>, account: Option<&str>) -> Result<(Harness, String, Option<String>, Option<String>), RosterError> {
    let harness = Harness::parse(harness.trim()).ok_or_else(|| RosterError::Invalid("harness: use claude, codex ou antigravity".to_owned()))?;
    let model = text_field(model, "model", 200)?.ok_or_else(|| RosterError::Invalid("escolha o modelo".to_owned()))?;
    let effort = effort.map(|e| text_field(e, "effort", 20)).transpose()?.flatten();
    if effort.as_deref().is_some_and(|e| !EFFORTS.contains(&e)) {
        return Err(RosterError::Invalid(format!("effort: use {}", EFFORTS.join(", "))));
    }
    let account = account.map(|a| text_field(a, "account", MAX_FIELD)).transpose()?.flatten();
    Ok((harness, model, effort, account))
}

fn append(text: &mut String, entry: &toml::Table) -> Result<(), RosterError> {
    let block = toml::to_string(entry).map_err(|error| RosterError::Io(error.to_string()))?;
    if !text.is_empty() {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
    }
    text.push_str("[[competitor]]\n");
    text.push_str(&block);
    Ok(())
}

/// Acrescenta o competidor no fim do arquivo e devolve como ele ficou.
pub(crate) fn add(file: &Path, request: &NewCompetitor) -> Result<Value, RosterError> {
    let (harness, model, effort, account) = choice(&request.harness, &request.model, request.effort.as_deref(), request.account.as_deref())?;
    let name = text_field(&request.name, "name", MAX_NAME)?.ok_or_else(|| RosterError::Invalid("dê um nome ao competidor".to_owned()))?;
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
    let mut text = before.clone();
    append(&mut text, &entry)?;
    let saved = replace(file, &before, &text)?;
    let made = saved.iter().find(|c| c.id == id).ok_or_else(|| RosterError::Io(format!("{id} não ficou no arquivo")))?;
    Ok(json!({"id": made.id, "name": made.name, "harness": made.harness, "model": made.model, "effort": made.effort, "account": made.account}))
}

/// O texto antes do primeiro bloco e cada bloco `[[competitor]]` com as linhas dele.
fn blocks(text: &str) -> (String, Vec<String>) {
    let (mut head, mut out) = (String::new(), Vec::<String>::new());
    for line in text.split_inclusive('\n') {
        let header: String = line.split('#').next().unwrap_or_default().split_whitespace().collect();
        if header == "[[competitor]]" {
            out.push(String::new());
        }
        match out.last_mut() {
            Some(block) => block.push_str(line),
            None => head.push_str(line),
        }
    }
    (head, out)
}

/// O id de um bloco e se ele nasceu da troca de um agente na tela (`auto`). Trecho com mais de um competidor não é bloco.
fn block_entry(block: &str) -> Option<(Option<String>, bool)> {
    let table = toml::from_str::<toml::Table>(block).ok()?;
    let [entry] = table.get("competitor")?.as_array()?.as_slice() else { return None };
    Some((entry.get("id").and_then(|id| id.as_str()).map(str::to_owned), entry.get("auto").and_then(toml::Value::as_bool).unwrap_or(false)))
}

/// O comentário depois do último campo de um bloco é do bloco seguinte: fica quando o bloco sai.
fn comments_after(block: &str) -> String {
    let lines: Vec<&str> = block.split_inclusive('\n').collect();
    let end = lines.iter().rposition(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#')).map_or(0, |at| at + 1);
    let rest = lines[end..].concat();
    if rest.trim().is_empty() { String::new() } else { rest }
}

/// O texto sem os competidores criados pela tela que nunca rodaram e que o rascunho não usa, e os ids que saíram.
fn without_stale(ran: &BTreeSet<String>, text: &str, draft: &[String]) -> (String, BTreeSet<String>) {
    let (mut out, found) = blocks(text);
    let mut gone = BTreeSet::new();
    for block in found {
        match block_entry(&block) {
            Some((Some(id), true)) if !ran.contains(&id) && !draft.contains(&id) => {
                out.push_str(&comments_after(&block));
                gone.insert(id);
            }
            _ => out.push_str(&block),
        }
    }
    (out, gone)
}

/// Os competidores que a tela pediu e quando um rascunho os citou por último. Ficam no arquivo até um rascunho os gravar
/// e, depois de ele os largar, até o prazo vencer: outro aparelho pode ainda mostrar a escolha e gravá-la por cima.
#[derive(Default)]
pub(crate) struct Asked(BTreeMap<String, Option<f64>>);

impl Asked {
    const KEPT_S: f64 = 86_400.0;

    /// Um rascunho gravado cita, ou citava até agora, os de `draft`.
    pub(crate) fn saved(&mut self, draft: &[String], now: f64) {
        for id in draft {
            if let Some(seen) = self.0.get_mut(id) {
                *seen = Some(now);
            }
        }
    }

    /// Quem fica no arquivo: os do rascunho e os pedidos que ainda valem.
    pub(crate) fn kept(&mut self, mut draft: Vec<String>, now: f64) -> Vec<String> {
        self.saved(&draft, now);
        // O vencido continua anotado: pedido de novo, ganha outro prazo, e não a proteção de quem nenhum rascunho gravou.
        draft.extend(self.0.iter().filter(|(_, seen)| seen.is_none_or(|at| now - at < Self::KEPT_S)).map(|(id, _)| id.clone()));
        draft
    }

    /// Pedido de novo, o que um rascunho já gravou ganha outro prazo em vez de esperar gravação para sempre.
    pub(crate) fn note(&mut self, id: Option<&str>, now: f64) {
        if let Some(id) = id {
            self.0.entry(id.to_owned()).and_modify(|seen| *seen = seen.map(|_| now)).or_insert(None);
        }
    }
}

const fn harness_label(harness: Harness) -> &'static str {
    match harness {
        Harness::Claude => "Claude Code",
        Harness::Codex => "Codex",
        Harness::Antigravity => "Antigravity",
    }
}

/// O nome mais curto ainda livre: o modelo, depois com o esforço, com a conta e, por fim, numerado.
fn free_name(base: &str, effort: Option<&str>, account: Option<&str>, taken: impl Fn(&str) -> bool) -> String {
    let mut name = base.to_owned();
    let mut details: Vec<&str> = Vec::new();
    for detail in [effort, account].into_iter().flatten() {
        if !taken(&name) {
            return name;
        }
        details.push(detail);
        name = format!("{base} ({})", details.join(", "));
    }
    if !taken(&name) {
        return name;
    }
    (2_u32..).map(|n| format!("{name} {n}")).find(|numbered| !taken(numbered)).unwrap_or(name)
}

fn free_id(text: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = id_from_name(text);
    if !taken(&base) {
        return base;
    }
    let numbered = |n: u32| {
        let suffix = format!("-{n}");
        // O id é ASCII: cortar por byte não parte letra.
        format!("{}{suffix}", base[..base.len().min(MAX_ID - suffix.len())].trim_end_matches('-'))
    };
    (2_u32..).map(numbered).find(|id| !taken(id)).unwrap_or(base)
}

/// Acha o competidor igual ao pedido ou cria um com `auto = true`; ao criar, os que a tela criou antes e ninguém usa
/// saem do arquivo. Volta `{id, name, created}`.
pub(crate) fn variant(root: &Path, file: &Path, draft: &[String], request: &VariantRequest) -> Result<Value, RosterError> {
    let (harness, model, effort, account) = choice(&request.harness, &request.model, request.effort.as_deref(), request.account.as_deref())?;
    let model_label = text_field(&request.model_label, "model_label", MAX_NAME)?.unwrap_or_else(|| model.clone());
    let account_label = request.account_label.as_deref().map(|label| text_field(label, "account_label", MAX_NAME)).transpose()?.flatten();
    let (before, list) = current(file)?;
    let from = request.from.as_deref().and_then(|id| list.iter().find(|c| c.id == id)).filter(|c| c.harness == harness);
    let motor = from.filter(|c| c.model == model);
    let (engine, engine_account) = (motor.and_then(|c| c.engine.clone()), motor.and_then(|c| c.engine_account.clone()));
    // Fora do motor, o servidor descarta a velocidade do Claude, e o arquivo a recusa.
    let tier = from.filter(|_| harness == Harness::Codex || engine.is_some()).map_or(ServiceTier::Default, |c| c.service_tier);
    let home = |account: &Option<String>| account.as_deref().map(crate::driver::expand_home);
    let same = |c: &&Competitor| {
        (c.harness, &c.model, &c.effort, home(&c.account)) == (harness, &model, &effort, home(&account))
            && (c.service_tier, &c.engine, &c.engine_account) == (tier, &engine, &engine_account)
    };
    if let Some(found) = list.iter().find(same) {
        return Ok(json!({"id": found.id, "name": found.name, "created": false}));
    }
    let ran = ran_ids(root);
    let (mut text, gone) = without_stale(&ran, &before, draft);
    let kept: Vec<&Competitor> = list.iter().filter(|c| !gone.contains(&c.id)).collect();
    let name = free_name(&format!("{} · {model_label}", harness_label(harness)), effort.as_deref(), account_label.as_deref(), |name| {
        kept.iter().any(|c| c.name.trim() == name)
    });
    // A marca da configuração separa os ids: outro aparelho que recriasse o nome livre daria o mesmo id a outra conta.
    let mark = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        (harness.as_str(), &model, &effort, &account, &engine, &engine_account, tier.name()).hash(&mut hasher);
        format!("{:08x}", hasher.finish() >> 32)
    };
    let readable = id_from_name(&[Some(harness_label(harness)), Some(model.as_str()), effort.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" "));
    // O id é ASCII: cortar por byte não parte letra.
    let base = format!("{} {mark}", &readable[..readable.len().min(MAX_ID - mark.len() - 1)]);
    // O id de quem já rodou e saiu do arquivo à mão juntaria os dois históricos.
    let id = free_id(&base, |id| ran.contains(id) || kept.iter().any(|c| session_safe(&c.id) == session_safe(id)));
    let mut entry = toml::Table::new();
    let fields = [
        ("id", Some(id.clone())),
        ("name", Some(name.clone())),
        ("harness", Some(harness.as_str().to_owned())),
        ("model", Some(model)),
        ("effort", effort),
        ("account", account),
        ("engine", engine),
        ("engine_account", engine_account),
        ("service_tier", (tier != ServiceTier::Default).then(|| tier.name().to_owned())),
    ];
    entry.extend(fields.into_iter().filter_map(|(key, value)| Some((key.to_owned(), value?.into()))));
    entry.insert("auto".into(), true.into());
    append(&mut text, &entry)?;
    replace(file, &before, &text)?;
    Ok(json!({"id": id, "name": name, "created": true}))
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
    let kept: Vec<&String> = found.iter().filter(|block| block_entry(block).as_ref().and_then(|(id, _)| id.as_deref()) != Some(id)).collect();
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

    fn change(model: &str, effort: Option<&str>, account_label: Option<&str>, from: Option<&str>) -> VariantRequest {
        VariantRequest {
            harness: "claude".into(),
            model: model.into(),
            model_label: "Modelo".into(),
            effort: effort.map(str::to_owned),
            account: account_label.map(|label| format!("/contas/{label}")),
            account_label: account_label.map(str::to_owned),
            from: from.map(str::to_owned),
            file: None,
        }
    }

    /// Dois aparelhos trocam o agente antes de qualquer rascunho chegar: o de um não apaga o do outro. Só sai o que um
    /// rascunho gravou e largou, vencido o prazo.
    #[test]
    fn a_variant_stays_until_a_draft_left_it_a_day_ago() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("competitors.toml");
        let mut asked = Asked::default();
        let mut ask = |model: &str, draft: &[&String], now: f64| {
            let keep = asked.kept(draft.iter().map(|id| (*id).clone()).collect(), now);
            let made = variant(dir.path(), &file, &keep, &change(model, None, None, None)).unwrap();
            asked.note(made["id"].as_str(), now);
            made["id"].as_str().unwrap().to_owned()
        };
        let ids = || Competitor::load_all(&file).unwrap().into_iter().map(|c| c.id).collect::<Vec<_>>();
        let (first, second) = (ask("m1", &[], 0.0), ask("m2", &[], 0.0));
        assert_eq!(ids(), [first.clone(), second.clone()]);
        let third = ask("m3", &[&first], 10.0);
        let fourth = ask("m4", &[&third], 20.0);
        assert_eq!(ids(), [first, second.clone(), third.clone(), fourth.clone()], "o que o rascunho largou agora fica");
        let fifth = ask("m5", &[&third], 10.0 + Asked::KEPT_S);
        assert_eq!(ids(), [second, third, fourth, fifth]);
    }

    /// O prazo conta de quando o rascunho largou o competidor, e pedir de novo o que ele já gravou só o renova.
    #[test]
    fn the_day_counts_from_when_the_draft_left_the_variant() {
        let (mut asked, x) = (Asked::default(), vec!["x".to_owned()]);
        let day = Asked::KEPT_S;
        asked.note(Some("x"), 0.0);
        assert_eq!(asked.kept(Vec::new(), 9.0 * day), x, "nenhum rascunho o gravou");
        asked.saved(&x, 10.0 * day);
        asked.saved(&x, 15.0 * day);
        assert_eq!(asked.kept(Vec::new(), 15.5 * day), x);
        asked.note(Some("x"), 15.5 * day);
        assert_eq!(asked.kept(Vec::new(), 16.4 * day), x);
        assert!(asked.kept(Vec::new(), 16.5 * day).is_empty());
        asked.note(Some("x"), 17.0 * day);
        assert_eq!(asked.kept(Vec::new(), 17.5 * day), x, "pedido depois do prazo");
        assert!(asked.kept(Vec::new(), 18.0 * day).is_empty());
    }

    /// A troca acha o competidor igual que já está no arquivo, com a velocidade e o motor do trocado.
    #[test]
    fn a_variant_finds_the_equal_competitor() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("competitors.toml");
        let text = "[[competitor]]\nid = \"lento\"\nname = \"Lento\"\nharness = \"codex\"\nmodel = \"m\"\n\n\
            [[competitor]]\nid = \"rapido\"\nname = \"Rápido\"\nharness = \"codex\"\nmodel = \"m\"\neffort = \"high\"\nservice_tier = \"priority\"\n\n\
            [[competitor]]\nid = \"motor\"\nname = \"Motor\"\nharness = \"claude\"\nmodel = \"m\"\nengine = \"e\"\n";
        std::fs::write(&file, text).unwrap();
        let ask = |request: VariantRequest| variant(dir.path(), &file, &[], &request).unwrap();
        let codex = |effort: Option<&str>, from: Option<&str>| VariantRequest { harness: "codex".into(), ..change("m", effort, None, from) };
        assert_eq!(ask(codex(None, None)), json!({"id": "lento", "name": "Lento", "created": false}));
        assert_eq!(ask(codex(Some("high"), Some("rapido")))["id"], "rapido");
        assert_eq!(ask(change("m", None, None, Some("motor")))["id"], "motor");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "achar não grava");

        let faster = ask(codex(Some("low"), Some("rapido")));
        let plain = ask(change("outro", None, None, Some("motor")));
        let list = Competitor::load_all(&file).unwrap();
        let of = |made: &Value| list.iter().find(|c| made["id"] == c.id.as_str()).cloned();
        assert_eq!(of(&faster), None, "o criado antes e que ninguém usa saiu");
        let plain = of(&plain).unwrap();
        assert_eq!((plain.engine, plain.service_tier), (None, ServiceTier::Default), "o motor só vale com o mesmo modelo");
        let again = ask(codex(Some("low"), Some("rapido")));
        let list = Competitor::load_all(&file).unwrap();
        assert_eq!(list.iter().find(|c| again["id"] == c.id.as_str()).unwrap().service_tier, ServiceTier::Priority);
        assert!(matches!(variant(dir.path(), &file, &[], &change("m", Some("enorme"), None, None)), Err(RosterError::Invalid(_))));
    }

    /// O nome cresce só até ficar livre: esforço, conta e número.
    #[test]
    fn a_variant_gets_the_shortest_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("competitors.toml");
        let mut draft: Vec<String> = Vec::new();
        let mut names = Vec::new();
        for request in [
            change("m1", Some("high"), Some("casa"), None),
            change("m2", Some("high"), Some("casa"), None),
            change("m3", Some("high"), Some("casa"), None),
            change("m4", Some("high"), Some("casa"), None),
            change("m5", None, None, None),
        ] {
            let made = variant(dir.path(), &file, &draft, &request).unwrap();
            assert_eq!(made["created"], true);
            draft.push(made["id"].as_str().unwrap().to_owned());
            names.push(made["name"].as_str().unwrap().to_owned());
        }
        assert_eq!(names, ["Claude Code · Modelo", "Claude Code · Modelo (high)", "Claude Code · Modelo (high, casa)", "Claude Code · Modelo (high, casa) 2", "Claude Code · Modelo 2"]);
        assert_eq!(draft.iter().collect::<BTreeSet<_>>().len(), names.len(), "ids distintos: {draft:?}");
        assert!(draft.iter().all(|id| id.len() <= MAX_ID));
        // Criado, largado e recriado com outra conta: o id não volta com outro dono, mesmo com o modelo de nome comprido.
        let model = "m".repeat(MAX_ID);
        let [first, second] = ["casa", "obra"].map(|account| variant(dir.path(), &file, &[], &change(&model, Some("high"), Some(account), None)).unwrap());
        assert_eq!((first["name"] == second["name"], first["id"] == second["id"]), (true, false), "{first} {second}");
        let long = "x".repeat(MAX_ID);
        let other = free_id(&long, |id| id == long);
        assert!(other.len() <= MAX_ID && other.ends_with("-2"), "{other}");
    }

    /// Criar limpa os que a tela criou e ninguém usa; o escrito à mão, o do rascunho, o que já rodou e o comentário ficam.
    #[test]
    fn creating_a_variant_removes_the_unused_ones_the_screen_made() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("competitors.toml");
        let run = dir.path().join("runs").join("r1");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("run.json"), json!({"run_id": "r1", "created_ts": 1.0, "competitors": [{"id": "rodou"}]}).to_string()).unwrap();
        let block = |id: &str, auto: bool| format!("[[competitor]]\nid = \"{id}\"\nname = \"{id}\"\nharness = \"claude\"\nmodel = \"{id}\"\n{}\n", if auto { "auto = true\n" } else { "" });
        let commented = block("comentado", false).replacen("[[competitor]]", "[[ competitor ]] # meu motor", 1);
        let text = [block("sobra", true), "# escrito à mão\n".to_owned(), block("mao", false), block("resto", true), commented, block("rodou", true), block("rascunho", true)].concat();
        std::fs::write(&file, text).unwrap();
        let made = variant(dir.path(), &file, &["rascunho".to_owned()], &change("novo", None, None, None)).unwrap();
        let ids: Vec<String> = Competitor::load_all(&file).unwrap().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["mao", "comentado", "rodou", "rascunho", made["id"].as_str().unwrap()]);
        assert!(std::fs::read_to_string(&file).unwrap().contains("# escrito à mão"));
        assert!(std::fs::read_to_string(dir.path().join("competitors.toml.original")).unwrap().contains("sobra"), "a cópia de antes fica ao lado");
    }
}
