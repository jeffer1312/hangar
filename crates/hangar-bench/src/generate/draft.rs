//! Rascunho em `<suíte>/drafts/<id>/`: o formato de um caso mais o `draft.toml`. Só fica o que passa na
//! validação: testes falham na partida e passam na solução, nas duas rodadas da solução com os mesmos ids.
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::config::RepoConfig;
use super::scan::{Candidate, case_id};
use super::statement;
use crate::copy;
use crate::grade::{self, FamilyRule, Lists};
use crate::junit::Results;
use crate::suite::{Case, Suite};

pub(crate) const DRAFT_FILE: &str = "draft.toml";

/// `draft.toml`: de onde o rascunho veio e o que a revisão precisa olhar. Sai no `approve`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DraftInfo {
    pub format: u32,
    pub commit: String,
    pub start: String,
    #[serde(default)]
    pub reference: Option<String>,
    pub subject: String,
    pub date: i64,
    pub new: usize,
    pub passing: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Ids que mudaram entre duas rodadas da solução: ficaram fora de [tests], e o `approve` não os cobra.
    #[serde(default)]
    pub unstable: Vec<String>,
    #[serde(default)]
    pub interface: Option<InterfaceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InterfaceInfo {
    pub competitor: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    /// Por que o custo não saiu do transcript.
    #[serde(default)]
    pub cost_error: Option<String>,
}

pub(crate) fn drafts_dir(suite: &Suite) -> PathBuf {
    suite.dir.join("drafts")
}

/// Monta, valida e grava o rascunho. `work`: pasta das cópias da validação.
///
/// # Errors
///
/// O motivo do descarte (enunciado, cópia, nota, nenhum teste novo).
pub(crate) async fn draft(suite: &Suite, repo_name: &str, repo: &RepoConfig, clone: &Path, candidate: &Candidate, work: &Path) -> Result<(String, DraftInfo), String> {
    let drafts = drafts_dir(suite);
    let taken = |id: &str| drafts.join(id).exists() || suite.dir.join("cases").join(id).exists();
    let mut id = candidate.id.clone();
    if taken(&id) {
        let suffix = format!("-{}", candidate.commit.get(..7).unwrap_or(&candidate.commit));
        let base: String = id.chars().take(crate::suite::MAX_ID - suffix.len()).collect();
        id = case_id(&format!("{base}{suffix}"), &candidate.commit);
        if taken(&id) {
            return Err(format!("o id {id} já existe em drafts/ ou cases/"));
        }
    }
    let prompt = statement::fetch(&suite.dir, &repo.statement, clone, candidate, work).await?;
    if let Some(term) = suite.forbidden_in_prompt.iter().find(|term| prompt.contains(term.as_str())) {
        return Err(format!("o enunciado contém {term:?}, proibido por forbidden_in_prompt"));
    }
    let staging = drafts.join(format!(".tmp-{id}"));
    copy::remove_entry(&staging).map_err(|error| error.to_string())?;
    let case_dir = staging.join(&id);
    let result = assemble(suite, repo_name, repo, clone, candidate, &id, &prompt, &case_dir, work).await;
    let outcome = match result {
        Ok(info) => {
            let target = drafts.join(&id);
            std::fs::rename(&case_dir, &target).map(|()| (id, info)).map_err(|error| format!("{}: {error}", target.display()))
        }
        Err(reason) => Err(reason),
    };
    let _ = copy::remove_entry(&staging);
    outcome
}

#[allow(clippy::too_many_arguments, reason = "um passo só, chamado de um lugar")]
async fn assemble(
    suite: &Suite,
    repo_name: &str,
    repo: &RepoConfig,
    clone: &Path,
    candidate: &Candidate,
    id: &str,
    prompt: &str,
    case_dir: &Path,
    work: &Path,
) -> Result<DraftInfo, String> {
    let grade_config = &repo.grades[candidate.grade];
    let io = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    std::fs::create_dir_all(case_dir).map_err(|error| io(case_dir, error))?;
    std::fs::write(case_dir.join("prompt.md"), prompt).map_err(|error| io(case_dir, error))?;
    std::fs::write(case_dir.join("case.toml"), case_toml(repo_name, grade_config, candidate, id)).map_err(|error| io(case_dir, error))?;
    for (folder, files) in [("hidden", &candidate.tests), ("helpers", &candidate.helpers)] {
        for file in files {
            write_blob(clone, &candidate.commit, file, &case_dir.join(folder).join(file)).await?;
        }
    }
    let mut args: Vec<String> = [
        "diff",
        "--binary",
        "--full-index",
        "--no-renames",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ]
    .map(str::to_owned)
    .into();
    args.extend([candidate.start.clone(), candidate.commit.clone(), "--".to_owned(), ".".to_owned()]);
    args.extend(candidate.tests.iter().chain(&candidate.helpers).map(|path| format!(":(exclude,literal){path}")));
    let patch = copy::git(clone, &args).await.map_err(|error| error.to_string())?;
    std::fs::write(case_dir.join("solution.patch"), &patch).map_err(|error| io(case_dir, error))?;
    let case = Case::load_unvalidated(case_dir, suite).map_err(|error| error.to_string())?;
    let (start, first, second) = run_three(clone, &case, &patch, work).await?;
    let mut warnings = Vec::new();
    // Id da solução ausente na partida pode ser teste antigo de um arquivo que deixou de carregar (erro de coleta).
    let before = if first.keys().any(|id| !start.contains_key(id)) {
        match grade::run_before_task(clone, &case, &grade::paths_under(work, "antes")).await {
            Ok(results) => Some(results),
            Err(error) => {
                warnings.push(format!(
                    "ids da solução sumiram da partida (erro de coleta?) e a nota com os testes de antes da tarefa falhou ({}: {error}); testes antigos do arquivo podem ter virado novos",
                    error.status()
                ));
                None
            }
        }
    } else {
        None
    };
    let rule = FamilyRule { known: Vec::new(), name_pattern: grade_config.family.clone() };
    let (lists, list_warnings, unstable) = stable_lists(&start, before.as_ref(), &first, &second, &rule);
    warnings.extend(list_warnings);
    warnings.extend(candidate.warnings.iter().cloned());
    if repo.statement.command.is_none() {
        warnings.push("enunciado = mensagem do commit; confira se ela não descreve a solução".to_owned());
    }
    if lists.new.is_empty() {
        return Err("nenhum teste falha na partida e passa com a solução".to_owned());
    }
    crate::cli::write_lists(&case_dir.join("case.toml"), &lists).map_err(|error| error.to_string())?;
    let info = DraftInfo {
        format: crate::suite::FORMAT,
        commit: candidate.commit.clone(),
        start: candidate.start.clone(),
        reference: candidate.reference.clone(),
        subject: candidate.subject.clone(),
        date: candidate.date,
        new: lists.new.len(),
        passing: lists.passing.len(),
        warnings,
        unstable,
        interface: None,
    };
    write_info(case_dir, &info)?;
    Ok(info)
}

pub(crate) fn write_info(case_dir: &Path, info: &DraftInfo) -> Result<(), String> {
    let file = case_dir.join(DRAFT_FILE);
    let text = toml::to_string(info).map_err(|error| format!("{}: {error}", file.display()))?;
    hangar_core::fs::atomic_write(&file, text.as_bytes()).map_err(|error| format!("{}: {error}", file.display()))
}

pub(crate) fn read_info(case_dir: &Path) -> Result<DraftInfo, String> {
    let file = case_dir.join(DRAFT_FILE);
    let text = std::fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    let info: DraftInfo = toml::from_str(&text).map_err(|error| format!("{}: {}", file.display(), error.to_string().trim_end()))?;
    if info.format != crate::suite::FORMAT {
        return Err(format!("{}: format precisa ser {}, veio {}", file.display(), crate::suite::FORMAT, info.format));
    }
    Ok(info)
}

fn case_toml(repo_name: &str, grade: &super::config::GradeConfig, candidate: &Candidate, id: &str) -> String {
    let quote = |text: &str| toml::Value::String(text.to_owned()).to_string();
    let prefix = grade.test_prefix();
    let tests: Vec<&str> = candidate.tests.iter().map(|test| test.strip_prefix(&prefix).unwrap_or(test)).collect();
    let mut command = grade.command.replace("{tests}", &tests.join(" "));
    if !grade.cwd.is_empty() {
        command = format!("cd {} && {command}", grade.cwd);
    }
    let mut out = String::new();
    let _ = writeln!(out, "format = {}", crate::suite::FORMAT);
    let _ = writeln!(out, "id = {}", quote(id));
    let _ = writeln!(out, "repo = {}", quote(repo_name));
    let _ = writeln!(out, "commit = {}", quote(&candidate.start));
    let _ = writeln!(out, "solution_commit = {}", quote(&candidate.commit));
    if let Some(category) = candidate.category {
        let _ = writeln!(out, "category = {}", quote(category.as_str()));
    }
    let setup: Vec<toml::Value> = grade.setup.iter().map(|line| toml::Value::String(line.clone())).collect();
    let _ = writeln!(out, "setup = {}", toml::Value::Array(setup));
    if let Some(timeout) = grade.agent_timeout_s {
        let _ = writeln!(out, "agent_timeout_s = {timeout}");
    }
    let _ = writeln!(out, "\n[grade]\ncommand = {}", quote(&command));
    if let Some(timeout) = grade.timeout_s {
        let _ = writeln!(out, "timeout_s = {timeout}");
    }
    out
}

/// O arquivo como está no commit, com o bit de executável.
async fn write_blob(clone: &Path, commit: &str, path: &str, dest: &Path) -> Result<(), String> {
    let spec = format!("{commit}:{path}");
    let bytes = copy::git(clone, ["cat-file", "blob", spec.as_str()]).await.map_err(|error| error.to_string())?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    std::fs::write(dest, bytes).map_err(|error| format!("{}: {error}", dest.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let tree = copy::git(clone, ["ls-tree", commit, "--", path]).await.map_err(|error| error.to_string())?;
        if tree.starts_with(b"100755") {
            std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o755)).map_err(|error| format!("{}: {error}", dest.display()))?;
        }
    }
    Ok(())
}

/// Nota na partida e duas vezes na mesma cópia da solução (a segunda sem `setup`).
async fn run_three(clone: &Path, case: &Case, patch: &[u8], work: &Path) -> Result<(Results, Results, Results), String> {
    let text = |error: crate::error::ExecError| format!("{}: {error}", error.status());
    let start = grade::run(clone, case, b"", &grade::paths_under(work, "partida")).await.map_err(text)?;
    let paths = grade::paths_under(work, "solucao");
    let copy = grade::prepare_copy(clone, case, patch, &paths.copy).await.map_err(text)?;
    copy::run_setup(case, &copy.dir, &paths.log, copy::SETUP_TIMEOUT).await.map_err(text)?;
    let first = grade::run_command(case, &copy.dir, &paths.junit, &paths.log).await.map_err(text)?;
    let again = work.join("solucao-2.junit.xml");
    let second = grade::run_command(case, &copy.dir, &again, &paths.log).await.map_err(text)?;
    Ok((start, first, second))
}

/// As listas sem os testes que mudaram entre as duas rodadas da solução, com as famílias juntas e os avisos
/// para a revisão. `before`: a nota da partida com os testes de antes da tarefa; o id que sumiu da partida e passava
/// nela já existia, e conta como já passando.
pub(crate) fn stable_lists(start: &Results, before: Option<&Results>, first: &Results, second: &Results, rule: &FamilyRule) -> (Lists, Vec<String>, Vec<String>) {
    let unstable: BTreeSet<&String> = first.keys().chain(second.keys()).filter(|id| first.get(*id) != second.get(*id)).collect();
    let (start, existing) = before.map_or_else(|| (start.clone(), Vec::new()), |before| grade::with_tests_before_task(start, before));
    let mut lists = grade::group_families(&start, first, rule);
    let mut warnings = Vec::new();
    if !unstable.is_empty() {
        let dropped = |list: &mut Vec<String>| {
            let before = list.len();
            list.retain(|entry| !unstable.iter().any(|id| grade::entry_matches(entry, id)));
            before - list.len()
        };
        let count = dropped(&mut lists.new) + dropped(&mut lists.passing);
        warnings.push(format!(
            "{count} entrada(s) fora porque mudaram entre duas rodadas da solução: {}",
            unstable.iter().take(5).map(|id| id.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if !existing.is_empty() {
        warnings.push(format!(
            "{} teste(s) sumiram da partida (erro de coleta?) mas já existiam antes da tarefa e contam como já passando; confira se a tarefa não mudou o que eles conferem: {}",
            existing.len(),
            existing.iter().take(5).map(|id| id.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if !lists.broken_with_solution.is_empty() {
        warnings.push(format!("não passam com a solução e ficaram fora: {}", lists.broken_with_solution.join(", ")));
    }
    (lists, warnings, unstable.into_iter().cloned().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn results(entries: &[(&str, bool)]) -> Results {
        entries.iter().map(|(id, passed)| ((*id).to_owned(), *passed)).collect()
    }

    #[test]
    fn tests_that_change_between_two_solution_runs_are_dropped() {
        let start = results(&[("t::velho", true), ("t::novo", false), ("t::rota[a]", false)]);
        let first = results(&[("t::velho", true), ("t::novo", true), ("t::rota[a]", true), ("t::sorte", true)]);
        let second = results(&[("t::velho", true), ("t::novo", true), ("t::rota[b]", true), ("t::sorte", false)]);
        let (lists, warnings, unstable) = stable_lists(&start, None, &first, &second, &FamilyRule::default());
        assert_eq!(unstable, ["t::rota[a]", "t::rota[b]", "t::sorte"]);
        assert_eq!(lists.new, ["t::novo"]);
        assert_eq!(lists.passing, ["t::velho"]);
        assert!(warnings.iter().any(|warning| warning.contains("t::sorte")), "{warnings:?}");
    }

    #[test]
    fn an_old_test_lost_to_a_collection_error_counts_as_passing() {
        let start = results(&[("t.test_conta", false)]);
        let before = results(&[("t::soma", true), ("t::quebrado", false)]);
        let first = results(&[("t::soma", true), ("t::quebrado", true), ("t::desconto", true)]);
        let (lists, warnings, _) = stable_lists(&start, Some(&before), &first, &first, &FamilyRule::default());
        assert_eq!(lists.new, ["t::desconto", "t::quebrado"]);
        assert_eq!(lists.passing, ["t::soma"]);
        assert!(warnings.iter().any(|warning| warning.contains("t::soma")), "{warnings:?}");
    }
}
