//! "Escrever meu caso" pela tela: um pedido, os arquivos de teste e a solução de referência viram um caso da suíte. A
//! conferência é a do `case check --validate` (os testes falham na partida e passam com a solução), numa tarefa do
//! servidor com o estado em `~/.hangar/bench/case-checks/`, para a tela que fecha ou outro aparelho relerem; o caso só
//! vai para `<suíte>/cases/` depois dela. O comando de nota vem do `generator.toml` da suíte. Nenhum agente roda.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::config::{Generator, RepoConfig, suite_at};
use super::draft::{case_toml, solution_diff, write_blob};
use crate::suite::{Case, Category, MAX_ID, Suite, id_byte};

const CHECKS: &str = "case-checks";
const STATE: &str = "state.json";
const CASE_DIR: &str = "case";

/// Corpo do `POST cases/check`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaseRequest {
    pub suite: PathBuf,
    /// Chave de `[repos]` da suíte.
    pub repo: String,
    /// Clone local do repositório; sem ele, o da última rodada da suíte.
    #[serde(default)]
    pub clone: Option<PathBuf>,
    pub base_commit: String,
    #[serde(default)]
    pub category: Option<String>,
    pub prompt: String,
    /// Arquivos de teste no commit da solução, relativos à raiz do repositório.
    pub tests: Vec<String>,
    pub solution_commit: String,
    /// Sem ele, `case-<7 primeiros dígitos da solução>`.
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CheckPhase {
    Running,
    Passed,
    Failed,
    /// O servidor caiu no meio: conferir de novo.
    Interrupted,
    Saved,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CheckResult {
    /// Falham na partida e passam com a solução: a nota.
    pub new: Vec<String>,
    /// Passam nos dois.
    pub passing: Vec<String>,
    pub broken_with_solution: Vec<String>,
    pub start_tests: usize,
    pub start_passed: usize,
    pub solution_tests: usize,
    pub solution_passed: usize,
    pub warnings: Vec<String>,
}

/// `case-checks/<id>/state.json`: o que a tela mostra da conferência.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CheckState {
    pub check_id: String,
    pub state: CheckPhase,
    pub started_ts: f64,
    #[serde(default)]
    pub finished_ts: Option<f64>,
    pub request: CaseRequest,
    pub case_id: String,
    pub suite_path: PathBuf,
    pub clone: PathBuf,
    /// O comando de nota escolhido no `generator.toml`, como fica no `case.toml`.
    pub grade_command: String,
    #[serde(default)]
    pub category: Option<Category>,
    #[serde(default)]
    pub base_sha: Option<String>,
    #[serde(default)]
    pub solution_sha: Option<String>,
    #[serde(default)]
    pub result: Option<CheckResult>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub saved_path: Option<PathBuf>,
}

/// Falha de gravar o caso conferido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SaveError {
    Missing,
    /// A conferência não passou (ou ainda corre).
    NotChecked(String),
    Exists(PathBuf),
    Io(String),
}

fn check_dir(root: &Path, check_id: &str) -> PathBuf {
    root.join(CHECKS).join(check_id)
}

pub(crate) fn new_check_id() -> String {
    format!("chk-{}", hangar_core::ids::random_hex(8))
}

pub(crate) fn read_state(root: &Path, check_id: &str) -> Option<CheckState> {
    if !crate::view::safe_id(check_id) {
        return None;
    }
    let text = std::fs::read_to_string(check_dir(root, check_id).join(STATE)).ok()?;
    serde_json::from_str(&text).ok()
}

pub(crate) fn write_state(root: &Path, state: &CheckState) -> Result<(), String> {
    let dir = check_dir(root, &state.check_id);
    std::fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let path = dir.join(STATE);
    let bytes = serde_json::to_vec_pretty(state).map_err(|error| error.to_string())?;
    hangar_core::fs::atomic_write(&path, &bytes).map_err(|error| format!("{}: {error}", path.display()))
}

/// Todas as conferências em disco, a mais nova primeiro.
pub(crate) fn all_states(root: &Path) -> Vec<CheckState> {
    let mut out: Vec<CheckState> = std::fs::read_dir(root.join(CHECKS))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| read_state(root, &entry.file_name().to_string_lossy()))
        .collect();
    out.sort_by(|a, b| b.started_ts.total_cmp(&a.started_ts));
    out
}

/// Os avisos do `draft.toml` de um rascunho do gerador; `None` sem o arquivo legível.
pub(crate) fn draft_warnings(dir: &Path) -> Option<Vec<String>> {
    super::draft::read_info(dir).ok().map(|info| info.warnings)
}

/// Revisão sem opção do git disfarçada (`--…`) nem espaço.
fn revision(field: &str, value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() || value.starts_with('-') || value.chars().any(char::is_whitespace) {
        return Err(format!("{field}: diga o commit (SHA ou nome)"));
    }
    Ok(value.to_owned())
}

/// Sem id escrito pela pessoa: a conferência o tira do SHA da solução.
fn default_id(id: Option<&str>) -> bool {
    id.map(str::trim).is_none_or(str::is_empty)
}

/// A pasta do caso ou do rascunho que já tem este id.
fn taken(suite: &Suite, id: &str) -> Option<PathBuf> {
    ["cases", "drafts"].iter().map(|folder| suite.dir.join(folder).join(id)).find(|dir| dir.exists())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID && id.bytes().all(id_byte) && !id.contains("__")
}

/// O `[[repos.<nome>.grade]]` que cobre todos os testes, dentro do `cwd` dele.
fn pick_grade(name: &str, repo: &RepoConfig, tests: &[String]) -> Result<usize, String> {
    let at = repo
        .grades
        .iter()
        .position(|grade| tests.iter().all(|test| grade.tests.matches(test) && test.starts_with(&grade.test_prefix())))
        .ok_or_else(|| format!("nenhum [[repos.{name}.grade]] do generator.toml cobre todos estes testes; ele diz o comando de nota de cada tipo de teste"))?;
    Ok(at)
}

/// Confere o pedido sem tocar no git: suíte, repositório, comando de nota, id livre e clone. `remembered`: o clone da
/// última rodada da suíte.
pub(crate) fn plan(check_id: String, request: CaseRequest, remembered: Option<PathBuf>) -> Result<CheckState, String> {
    if request.prompt.trim().is_empty() {
        return Err("escreva o pedido que o agente recebe".to_owned());
    }
    let mut tests: Vec<String> = Vec::new();
    for test in request.tests.iter().map(|test| test.trim().replace('\\', "/")).filter(|test| !test.is_empty()) {
        let unsafe_path = test.starts_with('/') || test.split('/').any(|part| part == ".." || part == ".") || !super::scan::shell_safe(&test);
        if unsafe_path {
            return Err(format!("teste {test:?}: caminho relativo à raiz do repositório, sem . nem .. e sem caractere de shell"));
        }
        if !tests.contains(&test) {
            tests.push(test);
        }
    }
    if tests.is_empty() {
        return Err("diga ao menos um arquivo de teste de conferência".to_owned());
    }
    let base = revision("base_commit", &request.base_commit)?;
    let solution = revision("solution_commit", &request.solution_commit)?;
    let suite = suite_at(&request.suite)?;
    if !suite.repos.contains_key(&request.repo) {
        let known = suite.repos.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
        return Err(format!("repo {} não está no suite.toml (há: {known})", request.repo));
    }
    let generator = Generator::load(&suite).map_err(|error| format!("o comando de nota vem do generator.toml da suíte: {error}"))?;
    let repo = generator.repos.get(&request.repo).ok_or_else(|| format!("o generator.toml não tem [repos.{}]: ele diz o comando de nota", request.repo))?;
    let grade = &repo.grades[pick_grade(&request.repo, repo, &tests)?];
    let category = match request.category.as_deref().map(str::trim) {
        None | Some("") => grade.category,
        Some(text) => Some(Category::parse(text).ok_or("category: use back ou front")?),
    };
    let id = match request.id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => id.to_owned(),
        None => format!("case-{}", solution.chars().filter(char::is_ascii_alphanumeric).take(7).collect::<String>()),
    };
    if !valid_id(&id) {
        return Err(format!("id {id:?}: até {MAX_ID} letras, números, ponto, hífen ou _, sem \"__\""));
    }
    // O id padrão só fica certo depois de resolver o SHA; a colisão dele é conferida ali.
    if !default_id(request.id.as_deref())
        && let Some(taken) = taken(&suite, &id)
    {
        return Err(format!("{} já existe; escolha outro id", taken.display()));
    }
    let clone = request.clone.clone().filter(|clone| !clone.as_os_str().is_empty()).or(remembered)
        .ok_or_else(|| format!("diga o clone local do repositório {}", request.repo))?;
    let clone = crate::cli::canonical(&clone)?;
    if !clone.join(".git").exists() {
        return Err(format!("{} não é um clone git", clone.display()));
    }
    let grade_command = case_toml(&request.repo, grade, &tests, ("", ""), None, &id)
        .lines()
        .find_map(|line| line.strip_prefix("command = ").and_then(|quoted| quoted.parse::<toml::Value>().ok()).and_then(|value| value.as_str().map(str::to_owned)))
        .unwrap_or_default();
    let request = CaseRequest { tests, base_commit: base, solution_commit: solution, ..request };
    Ok(CheckState {
        check_id,
        state: CheckPhase::Running,
        started_ts: hangar_core::clock::wall_now(),
        finished_ts: None,
        case_id: id,
        suite_path: suite.dir,
        clone,
        grade_command,
        category,
        base_sha: None,
        solution_sha: None,
        result: None,
        error: None,
        saved_path: None,
        request,
    })
}

async fn resolve(clone: &Path, revision: &str) -> Result<String, String> {
    let spec = format!("{revision}^{{commit}}");
    let out = crate::copy::git(clone, ["rev-parse", "--verify", "--quiet", spec.as_str()]).await.map_err(|_| format!("o commit {revision} não está no clone"))?;
    Ok(String::from_utf8_lossy(&out).trim().to_owned())
}

/// Monta o caso em `case-checks/<id>/case/<caso>` e roda a conferência sob `work`; devolve o estado final.
pub(crate) async fn run(root: &Path, mut state: CheckState, work: &Path) -> CheckState {
    let outcome = assemble_and_check(root, &mut state, work).await;
    let _ = crate::copy::remove_entry(work);
    state.finished_ts = Some(hangar_core::clock::wall_now());
    match outcome {
        Ok(()) => state.state = if state.error.is_none() { CheckPhase::Passed } else { CheckPhase::Failed },
        Err(error) => {
            state.state = CheckPhase::Failed;
            state.error = Some(error);
        }
    }
    state
}

async fn assemble_and_check(root: &Path, state: &mut CheckState, work: &Path) -> Result<(), String> {
    let suite: Suite = suite_at(&state.suite_path)?;
    let generator = Generator::load(&suite)?;
    let request = state.request.clone();
    let repo = generator.repos.get(&request.repo).ok_or("o generator.toml mudou durante a conferência")?;
    let grade = &repo.grades[pick_grade(&request.repo, repo, &request.tests)?];
    let base = resolve(&state.clone, &request.base_commit).await?;
    let solution = resolve(&state.clone, &request.solution_commit).await?;
    if base == solution {
        return Err("o ponto de partida e a solução são o mesmo commit".to_owned());
    }
    (state.base_sha, state.solution_sha) = (Some(base.clone()), Some(solution.clone()));
    if default_id(request.id.as_deref()) {
        // O id padrão sai do SHA: `HEAD` ou um nome de branch dariam o mesmo id a soluções diferentes.
        state.case_id = format!("case-{}", &solution[..solution.len().min(7)]);
        if let Some(taken) = taken(&suite, &state.case_id) {
            return Err(format!("{} já existe; escolha outro id", taken.display()));
        }
    }
    let dir = check_dir(root, &state.check_id).join(CASE_DIR);
    crate::copy::remove_entry(&dir).map_err(|error| error.to_string())?;
    let case_dir = dir.join(&state.case_id);
    let io = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    std::fs::create_dir_all(&case_dir).map_err(|error| io(&case_dir, error))?;
    let prompt = if request.prompt.ends_with('\n') { request.prompt.clone() } else { format!("{}\n", request.prompt) };
    std::fs::write(case_dir.join("prompt.md"), prompt).map_err(|error| io(&case_dir, error))?;
    let toml = case_toml(&request.repo, grade, &request.tests, (&base, &solution), state.category, &state.case_id);
    std::fs::write(case_dir.join("case.toml"), toml).map_err(|error| io(&case_dir, error))?;
    for test in &request.tests {
        write_blob(&state.clone, &solution, test, &case_dir.join("hidden").join(test))
            .await
            .map_err(|_| format!("o teste {test} não está no commit da solução"))?;
    }
    // Auxiliares que a solução mudou (fixtures, conftest) vão junto, como no gerador.
    let changed = crate::copy::git(&state.clone, ["diff", "--name-only", "--no-renames", "-z", base.as_str(), solution.as_str()]).await.map_err(|error| error.to_string())?;
    let helpers: Vec<String> = changed
        .split(|byte| *byte == 0)
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .filter(|path| !path.is_empty() && !request.tests.contains(path) && repo.helpers.matches(path))
        .collect();
    for helper in &helpers {
        write_blob(&state.clone, &solution, helper, &case_dir.join("helpers").join(helper)).await?;
    }
    let patch = solution_diff(&state.clone, &base, &solution, request.tests.iter().chain(&helpers)).await?;
    std::fs::write(case_dir.join("solution.patch"), &patch).map_err(|error| io(&case_dir, error))?;
    let case = Case::load_unvalidated(&case_dir, &suite).map_err(|error| error.to_string())?;
    let found = crate::cli::discover(&state.clone, &case, work, &[]).await.map_err(|error| format!("{}: {error}", error.status()))?;
    let passed = |results: &crate::junit::Results| results.values().filter(|passed| **passed).count();
    state.result = Some(CheckResult {
        new: found.lists.new.clone(),
        passing: found.lists.passing.clone(),
        broken_with_solution: found.lists.broken_with_solution.clone(),
        start_tests: found.start.len(),
        start_passed: passed(&found.start),
        solution_tests: found.solution.len(),
        solution_passed: passed(&found.solution),
        warnings: found.warnings,
    });
    if found.lists.new.is_empty() {
        state.error = Some("nenhum teste falha no ponto de partida e passa com a solução; o caso não teria nota".to_owned());
        return Ok(());
    }
    crate::cli::write_lists(&case_dir.join("case.toml"), &found.lists).map_err(|error| error.to_string())
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Grava na suíte o caso que passou na conferência; repetir devolve o mesmo caminho.
pub(crate) fn save(root: &Path, check_id: &str) -> Result<CheckState, SaveError> {
    let mut state = read_state(root, check_id).ok_or(SaveError::Missing)?;
    match state.state {
        CheckPhase::Saved => return Ok(state),
        CheckPhase::Passed => {}
        CheckPhase::Running => return Err(SaveError::NotChecked("a conferência ainda está rodando".to_owned())),
        _ => return Err(SaveError::NotChecked(state.error.clone().unwrap_or_else(|| "confira o caso de novo".to_owned()))),
    }
    let suite = suite_at(&state.suite_path).map_err(SaveError::Io)?;
    let staged = check_dir(root, check_id).join(CASE_DIR).join(&state.case_id);
    // O formato inteiro, agora com as listas: a mesma leitura da rodada.
    Case::load(&staged, &suite).map_err(|error| SaveError::NotChecked(error.to_string()))?;
    let cases = suite.dir.join("cases");
    let target = cases.join(&state.case_id);
    let io = |path: &Path, error: std::io::Error| SaveError::Io(format!("{}: {error}", path.display()));
    // O caso igual ao conferido já na suíte é desta conferência, que caiu antes de gravar `saved`.
    let published = target.exists() && same_tree(&staged, &target).map_err(|error| io(&target, error))?;
    if target.exists() && !published {
        return Err(SaveError::Exists(target));
    }
    if !published {
        let partial = cases.join(format!(".{}.{check_id}", state.case_id));
        let _ = crate::copy::remove_entry(&partial);
        copy_tree(&staged, &partial).map_err(|error| io(&partial, error))?;
        std::fs::rename(&partial, &target).map_err(|error| io(&target, error))?;
    }
    crate::suite::load_case(&target).map_err(|error| SaveError::Io(error.to_string()))?;
    state.state = CheckPhase::Saved;
    state.saved_path = Some(target);
    write_state(root, &state).map_err(SaveError::Io)?;
    // Só depois do `saved` gravado: a repetição que achar o caso publicado ainda compara com ele.
    let _ = crate::copy::remove_entry(&staged);
    Ok(state)
}

/// As duas árvores têm os mesmos arquivos com o mesmo conteúdo.
fn same_tree(a: &Path, b: &Path) -> std::io::Result<bool> {
    let names = |dir: &Path| -> std::io::Result<Vec<std::ffi::OsString>> {
        let mut names = std::fs::read_dir(dir)?.map(|entry| entry.map(|entry| entry.file_name())).collect::<std::io::Result<Vec<_>>>()?;
        names.sort();
        Ok(names)
    };
    let listed = names(a)?;
    if listed != names(b)? {
        return Ok(false);
    }
    for name in listed {
        let (left, right) = (a.join(&name), b.join(&name));
        let same = match (left.is_dir(), right.is_dir()) {
            (true, true) => same_tree(&left, &right)?,
            (false, false) => std::fs::read(&left)? == std::fs::read(&right)?,
            _ => false,
        };
        if !same {
            return Ok(false);
        }
    }
    Ok(true)
}
