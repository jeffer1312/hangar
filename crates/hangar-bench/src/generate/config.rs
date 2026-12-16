//! `generator.toml` na pasta da suíte: como o gerador lê o histórico de cada repositório. A bancada não o lê.
use std::collections::BTreeMap;
use std::path::Path;

use regex::Regex;
use serde::Deserialize;

use crate::suite::{Category, Suite};

pub(crate) const FILE: &str = "generator.toml";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    format: u32,
    repos: BTreeMap<String, RawRepo>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRepo {
    #[serde(default = "default_branch")]
    branch: String,
    #[serde(default)]
    helpers: Vec<String>,
    #[serde(default)]
    ignore: Vec<String>,
    #[serde(default = "default_max_files")]
    max_files: usize,
    #[serde(default = "default_max_lines")]
    max_lines: usize,
    #[serde(default)]
    id_pattern: Option<String>,
    grade: Vec<RawGrade>,
    #[serde(default)]
    category: RawCategory,
    #[serde(default)]
    statement: Statement,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGrade {
    tests: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
    command: String,
    #[serde(default)]
    setup: Vec<String>,
    #[serde(default)]
    category: Option<Category>,
    #[serde(default)]
    family: Option<String>,
    #[serde(default)]
    timeout_s: Option<u64>,
    #[serde(default)]
    agent_timeout_s: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCategory {
    #[serde(default)]
    front: Vec<String>,
    #[serde(default)]
    back: Vec<String>,
}

/// De onde vem o `prompt.md` do caso: sem `command`, a mensagem do commit.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Statement {
    /// Roda por shell na pasta da suíte; a saída padrão é o enunciado.
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default = "default_statement_timeout")]
    pub timeout_s: u64,
}

impl Default for Statement {
    fn default() -> Self {
        Self { command: None, timeout_s: default_statement_timeout() }
    }
}

/// Lista de globs (`**` atravessa pastas, `*` e `?` não, `{a,b}` alterna), casada com o caminho inteiro.
#[derive(Debug, Default)]
pub(crate) struct Globs(Vec<Regex>);

impl Globs {
    pub(crate) fn parse(field: &str, patterns: &[String]) -> Result<Self, String> {
        patterns.iter().map(|pattern| glob_regex(pattern).map_err(|error| format!("{field}: {pattern:?}: {error}"))).collect::<Result<_, _>>().map(Self)
    }

    pub(crate) fn matches(&self, path: &str) -> bool {
        self.0.iter().any(|pattern| pattern.is_match(path))
    }
}

fn glob_regex(pattern: &str) -> Result<Regex, String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::from("^");
    let mut in_brace = false;
    let mut at = 0;
    while at < chars.len() {
        match chars[at] {
            '*' if chars.get(at + 1) == Some(&'*') => {
                at += 2;
                if chars.get(at) == Some(&'/') {
                    at += 1;
                    out.push_str("(?:.*/)?");
                } else {
                    out.push_str(".*");
                }
                continue;
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '{' if !in_brace => {
                in_brace = true;
                out.push_str("(?:");
            }
            '}' if in_brace => {
                in_brace = false;
                out.push(')');
            }
            ',' if in_brace => out.push('|'),
            other => out.push_str(&regex::escape(&other.to_string())),
        }
        at += 1;
    }
    if in_brace {
        return Err("chave { sem fechar".to_owned());
    }
    out.push('$');
    Regex::new(&out).map_err(|error| error.to_string())
}

/// Um comando de nota e os testes que ele roda.
#[derive(Debug)]
pub(crate) struct GradeConfig {
    pub tests: Globs,
    /// Relativo à raiz do repositório, sem `/` no fim; vazio = a raiz.
    pub cwd: String,
    pub command: String,
    pub setup: Vec<String>,
    pub category: Option<Category>,
    pub family: Option<Regex>,
    pub timeout_s: Option<u64>,
    pub agent_timeout_s: Option<u64>,
}

impl GradeConfig {
    /// Começo do caminho dos testes deste comando: `<cwd>/`, ou nada na raiz.
    pub(crate) fn test_prefix(&self) -> String {
        if self.cwd.is_empty() { String::new() } else { format!("{}/", self.cwd) }
    }
}

#[derive(Debug)]
pub(crate) struct RepoConfig {
    pub branch: String,
    pub helpers: Globs,
    pub ignore: Globs,
    pub max_files: usize,
    pub max_lines: usize,
    pub id_pattern: Option<Regex>,
    pub grades: Vec<GradeConfig>,
    pub front: Globs,
    pub back: Globs,
    pub statement: Statement,
}

/// `generator.toml` lido e conferido contra o `suite.toml`.
#[derive(Debug)]
pub(crate) struct Generator {
    pub repos: BTreeMap<String, RepoConfig>,
}

impl Generator {
    /// # Errors
    ///
    /// Arquivo ilegível ou fora do formato; o texto começa pelo arquivo e diz o campo.
    pub(crate) fn load(suite: &Suite) -> Result<Self, String> {
        let file = suite.dir.join(FILE);
        let text = std::fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        Self::parse(&text, suite).map_err(|message| format!("{}: {message}", file.display()))
    }

    fn parse(text: &str, suite: &Suite) -> Result<Self, String> {
        let raw: RawFile = toml::from_str(text).map_err(|error| error.to_string().trim_end().to_owned())?;
        if raw.format != crate::suite::FORMAT {
            return Err(format!("format precisa ser {}, veio {}", crate::suite::FORMAT, raw.format));
        }
        let mut repos = BTreeMap::new();
        for (name, repo) in raw.repos {
            if !suite.repos.contains_key(&name) {
                let known = suite.repos.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
                return Err(format!("repos.{name} não está em [repos] do suite.toml (há: {known})"));
            }
            let config = repo_config(&name, repo)?;
            repos.insert(name, config);
        }
        if repos.is_empty() {
            return Err("nenhum repositório em [repos]".to_owned());
        }
        Ok(Self { repos })
    }
}

fn repo_config(name: &str, raw: RawRepo) -> Result<RepoConfig, String> {
    let field = |rest: &str| format!("repos.{name}.{rest}");
    if raw.grade.is_empty() {
        return Err(format!("{}: precisa de ao menos um [[repos.{name}.grade]]", field("grade")));
    }
    let id_pattern = raw.id_pattern.as_deref().map(|text| regex_with_group(&field("id_pattern"), text)).transpose()?;
    if raw.statement.command.as_deref().is_some_and(|command| command.trim().is_empty()) {
        return Err(format!("{}: vazio; tire o campo para usar a mensagem do commit", field("statement.command")));
    }
    let mut grades = Vec::with_capacity(raw.grade.len());
    for (at, grade) in raw.grade.into_iter().enumerate() {
        let field = |rest: &str| field(&format!("grade[{at}].{rest}"));
        for placeholder in ["{junit}", "{tests}"] {
            if !grade.command.contains(placeholder) {
                return Err(format!("{}: precisa de {placeholder}", field("command")));
            }
        }
        let cwd = grade.cwd.unwrap_or_default().trim_matches('/').to_owned();
        if cwd.split('/').any(|part| part == ".." || part == ".") || !super::scan::shell_safe(&cwd) {
            return Err(format!("{}: caminho relativo à raiz, sem . nem .. e sem caractere de shell", field("cwd")));
        }
        if grade.tests.is_empty() {
            return Err(format!("{}: vazio", field("tests")));
        }
        grades.push(GradeConfig {
            tests: Globs::parse(&field("tests"), &grade.tests)?,
            cwd,
            command: grade.command,
            setup: grade.setup,
            category: grade.category,
            family: grade.family.as_deref().map(|text| regex_with_group(&field("family"), text)).transpose()?,
            timeout_s: grade.timeout_s,
            agent_timeout_s: grade.agent_timeout_s,
        });
    }
    Ok(RepoConfig {
        branch: raw.branch,
        helpers: Globs::parse(&field("helpers"), &raw.helpers)?,
        ignore: Globs::parse(&field("ignore"), &raw.ignore)?,
        max_files: raw.max_files,
        max_lines: raw.max_lines,
        id_pattern,
        grades,
        front: Globs::parse(&field("category.front"), &raw.category.front)?,
        back: Globs::parse(&field("category.back"), &raw.category.back)?,
        statement: raw.statement,
    })
}

fn regex_with_group(field: &str, text: &str) -> Result<Regex, String> {
    let regex = Regex::new(text).map_err(|error| format!("{field}: regex inválida: {error}"))?;
    if regex.captures_len() < 2 {
        return Err(format!("{field}: a regex precisa de um grupo entre parênteses"));
    }
    Ok(regex)
}

fn default_branch() -> String {
    "main".to_owned()
}

const fn default_max_files() -> usize {
    30
}

const fn default_max_lines() -> usize {
    1500
}

const fn default_statement_timeout() -> u64 {
    120
}

/// Pasta da suíte a partir de um caminho de `--suite`.
pub(crate) fn suite_at(dir: &Path) -> Result<Suite, String> {
    Suite::load(&crate::cli::canonical(dir)?).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suite() -> Suite {
        toml::from_str::<Suite>("format = 1\nname = \"s\"\n[repos.app]\n").unwrap()
    }

    const VALID: &str = r#"
format = 1
[repos.app]
helpers = ["**/conftest.py", "tests/fixtures/**"]
id_pattern = "Merge pull request #(\\d+)"
[[repos.app.grade]]
tests = ["**/test_*.py", "src/**/*.{test,spec}.ts"]
cwd = "web/"
command = "pytest --junitxml={junit} {tests}"
"#;

    #[test]
    fn globs_follow_the_path_segments() {
        let generator = Generator::parse(VALID, &suite()).unwrap();
        let repo = &generator.repos["app"];
        let tests = &repo.grades[0].tests;
        assert!(tests.matches("test_a.py") && tests.matches("pkg/tests/test_a.py"));
        assert!(tests.matches("src/a/b.test.ts") && tests.matches("src/b.spec.ts"));
        assert!(!tests.matches("src/b.ts") && !tests.matches("lib/b.test.ts"));
        assert!(repo.helpers.matches("conftest.py") && repo.helpers.matches("tests/fixtures/a/b.json"));
        assert!(!repo.helpers.matches("tests/fixtures"));
        assert_eq!(repo.grades[0].cwd, "web");
        assert_eq!((repo.branch.as_str(), repo.max_files, repo.max_lines), ("main", 30, 1500));
    }

    #[test]
    fn unknown_field_and_repo_and_missing_placeholder_are_refused() {
        let error = Generator::parse(&VALID.replace("cwd =", "pasta ="), &suite()).unwrap_err();
        assert!(error.contains("pasta"), "{error}");
        let error = Generator::parse(&VALID.replace("[repos.app]", "[repos.outro]").replace("repos.app.grade", "repos.outro.grade"), &suite()).unwrap_err();
        assert!(error.contains("repos.outro"), "{error}");
        let error = Generator::parse(&VALID.replace(" {tests}", ""), &suite()).unwrap_err();
        assert!(error.contains("repos.app.grade[0].command") && error.contains("{tests}"), "{error}");
        let error = Generator::parse(&format!("{VALID}[repos.app.statement]\ncommand = \" \"\n"), &suite()).unwrap_err();
        assert!(error.contains("repos.app.statement.command"), "{error}");
        let error = Generator::parse(&VALID.replace("cwd = \"web/\"", "cwd = \"web app\""), &suite()).unwrap_err();
        assert!(error.contains("repos.app.grade[0].cwd"), "{error}");
    }
}
