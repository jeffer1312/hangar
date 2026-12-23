//! Formato da suíte (`suite.toml`), do caso (`cases/<id>/`) e dos competidores (`competitors.toml`).
//! Contrato em `docs/bench/formato.md`.
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use hangar_session_open_policy::{AgentProvider, ServiceTier};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::Error;

/// Versão do formato que este Hangar lê; o campo `format` é obrigatório.
pub const FORMAT: u32 = 1;

const SHA_LEN: usize = 40;

/// `suite.toml`: a raiz de uma suíte, que vive num repositório fora do Hangar.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suite {
    pub format: u32,
    pub name: String,
    /// Regras da execução, postas antes do enunciado; caminho relativo à pasta da suíte.
    #[serde(default)]
    pub preamble: Option<PathBuf>,
    /// Trechos que não podem aparecer no `prompt.md` (texto de entrega, como o resumo das alterações).
    #[serde(default)]
    pub forbidden_in_prompt: Vec<String>,
    pub repos: BTreeMap<String, Repo>,
    /// Pasta do `suite.toml`.
    #[serde(skip)]
    pub dir: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repo {
    /// Só informativo: a cópia vem do clone local dado em `--repo <nome>=<clone>`.
    #[serde(default)]
    #[allow(dead_code, reason = "aceito no formato para quem monta a suíte; a bancada não o usa")]
    pub url: Option<String>,
}

/// `cases/<id>/case.toml` com as pastas `hidden/` e `helpers/` ao lado.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub format: u32,
    pub id: String,
    /// Chave de `[repos]` da suíte.
    pub repo: String,
    /// Partida: SHA completo, nunca `sha^` nem branch.
    pub commit: String,
    /// A solução mesclada: só para reconhecer leitura da resposta.
    #[serde(default)]
    pub solution_commit: Option<String>,
    /// Comandos de preparo nas duas cópias, fora do tempo medido.
    #[serde(default)]
    pub setup: Vec<String>,
    #[serde(default = "default_agent_timeout")]
    pub agent_timeout_s: u64,
    pub grade: Grade,
    #[serde(default)]
    pub tests: Tests,
    /// Ausente = sem categoria.
    #[serde(default)]
    pub category: Option<Category>,
    /// Pasta do caso.
    #[serde(skip)]
    pub dir: PathBuf,
    /// Arquivos de `hidden/`, relativos a ela: só entram na cópia da nota.
    #[serde(skip)]
    pub hidden: Vec<PathBuf>,
    /// Arquivos de `helpers/`, relativos a ela: entram na cópia do agente e na da nota.
    #[serde(skip)]
    pub helpers: Vec<PathBuf>,
}

/// A parte do produto que o caso exercita: `--category` roda só uma delas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Back,
    Front,
}

impl Category {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Back => "back",
            Self::Front => "front",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        [Self::Back, Self::Front].into_iter().find(|category| category.as_str() == value)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grade {
    /// Roda por shell; `{junit}` vira o caminho do JUnit XML, já escapado.
    pub command: String,
    #[serde(default = "default_grade_timeout")]
    pub timeout_s: u64,
}

/// Ids `classname::name` do JUnit.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tests {
    /// Falham na partida e passam com a solução: a nota.
    #[serde(default)]
    pub new: Vec<String>,
    /// Passam nos dois: os que o agente não pode quebrar.
    #[serde(default)]
    pub passing: Vec<String>,
}

/// Um competidor de `competitors.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Competitor {
    /// Estável: agrupa o histórico do competidor.
    pub id: String,
    pub name: String,
    pub harness: Harness,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// `config_dir` (claude), `codex_account` (codex) ou a conta do agy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Motor do `hangar-engine`; só com `harness = "claude"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine_account: Option<String>,
    /// Sempre explícita na abertura: sem ela, o Codex herda a velocidade do `config.toml` de quem roda.
    pub service_tier: ServiceTier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    Claude,
    Codex,
    Antigravity,
}

/// Como está no arquivo: o `harness` chega como texto para o erro dizer o competidor.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompetitorsFile {
    #[serde(default)]
    competitor: Vec<CompetitorEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompetitorEntry {
    id: String,
    name: String,
    harness: String,
    model: String,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    engine_account: Option<String>,
    #[serde(default)]
    service_tier: Option<ServiceTier>,
    /// Criado pela troca de um agente na tela; quem lê é a limpeza do `roster`.
    #[serde(default, rename = "auto")]
    _auto: bool,
}

impl Suite {
    /// Lê `<dir>/suite.toml`.
    ///
    /// # Errors
    ///
    /// Arquivo ilegível ou fora do formato, ou `preamble` que não existe.
    pub fn load(dir: &Path) -> Result<Self, Error> {
        let file = dir.join("suite.toml");
        let mut suite: Self = read_toml(&file)?;
        check_format(&file, suite.format)?;
        if let Some(preamble) = &suite.preamble {
            read_text(&dir.join(preamble))?;
        }
        suite.dir = dir.to_owned();
        Ok(suite)
    }
}

impl Case {
    /// Lê `<dir>/case.toml`, o `prompt.md` e as pastas, conferidos contra a suíte.
    ///
    /// # Errors
    ///
    /// O primeiro campo fora do formato, com o arquivo e o campo.
    pub fn load(dir: &Path, suite: &Suite) -> Result<Self, Error> {
        Self::load_checked(dir, suite, true)
    }

    /// Como o [`Case::load`], mas aceita `tests.new` vazio: só para o `case check --validate`, que
    /// descobre as listas rodando a nota na partida e com a solução.
    ///
    /// # Errors
    ///
    /// Os mesmos do `load`, menos `EmptyNewTests`.
    pub fn load_unvalidated(dir: &Path, suite: &Suite) -> Result<Self, Error> {
        Self::load_checked(dir, suite, false)
    }

    /// A solução de referência, quando o caso traz uma.
    #[must_use]
    pub fn solution_patch(&self) -> PathBuf {
        self.dir.join("solution.patch")
    }

    fn load_checked(dir: &Path, suite: &Suite, require_new_tests: bool) -> Result<Self, Error> {
        let file = dir.join("case.toml");
        let mut case: Self = read_toml(&file)?;
        check_format(&file, case.format)?;
        check_id(&file, "id", &case.id)?;
        // A rodada acha o caso pela pasta (`--cases`, `--resume`) e grava pelo id: os dois precisam ser o mesmo.
        let folder = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        if case.id != folder {
            return Err(Error::IdNotFolder { file, id: case.id, folder });
        }
        check_sha(&file, "commit", &case.commit)?;
        case.commit.make_ascii_lowercase();
        if let Some(solution) = &mut case.solution_commit {
            check_sha(&file, "solution_commit", solution)?;
            solution.make_ascii_lowercase();
        }
        if !suite.repos.contains_key(&case.repo) {
            let known = suite.repos.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
            return Err(Error::UnknownRepo { file, repo: case.repo, known });
        }
        if !case.grade.command.contains("{junit}") {
            return Err(Error::MissingJunit { file });
        }
        // O caminho já entra escapado: entre aspas de novo, ele quebraria com espaço ou aspas no nome.
        if ["\"{junit}\"", "'{junit}'"].iter().any(|quoted| case.grade.command.contains(quoted)) {
            return Err(Error::QuotedJunit { file });
        }
        if require_new_tests && case.tests.new.is_empty() {
            return Err(Error::EmptyNewTests { file });
        }
        let mut seen = std::collections::BTreeSet::new();
        if let Some(id) = case.tests.new.iter().chain(&case.tests.passing).find(|id| !seen.insert(id.as_str())) {
            return Err(Error::DuplicateTest { file, id: id.clone() });
        }
        let entries: Vec<&String> = case.tests.new.iter().chain(&case.tests.passing).collect();
        for wildcard in entries.iter().filter(|entry| crate::grade::wildcard_parts(entry).is_some()) {
            if let Some(id) = entries.iter().find(|id| *id != wildcard && crate::grade::entry_matches(wildcard, id)) {
                return Err(Error::CoveredByWildcard { file, wildcard: (*wildcard).clone(), id: (*id).clone() });
            }
        }
        let prompt_file = dir.join("prompt.md");
        let prompt = read_text(&prompt_file)?;
        if let Some(term) = suite.forbidden_in_prompt.iter().find(|term| prompt.contains(term.as_str())) {
            return Err(Error::ForbiddenInPrompt { file: prompt_file, term: term.clone() });
        }
        // O `interface.md` entra no pedido junto do enunciado: vale a mesma proibição.
        let interface_file = dir.join("interface.md");
        if interface_file.is_file() {
            let interface = read_text(&interface_file)?;
            if let Some(term) = suite.forbidden_in_prompt.iter().find(|term| interface.contains(term.as_str())) {
                return Err(Error::ForbiddenInPrompt { file: interface_file, term: term.clone() });
            }
        }
        let hidden_dir = dir.join("hidden");
        case.hidden = list_files(&hidden_dir)?;
        if case.hidden.is_empty() {
            return Err(Error::EmptyHidden { dir: hidden_dir });
        }
        case.helpers = list_files(&dir.join("helpers"))?;
        if let Some(path) = case.hidden.iter().find(|path| case.helpers.contains(path)) {
            return Err(Error::HiddenInHelpers { case_dir: dir.to_owned(), path: path.clone() });
        }
        case.dir = dir.to_owned();
        Ok(case)
    }

    /// Os 12 primeiros dígitos da partida, para o resumo.
    #[must_use]
    pub fn short_commit(&self) -> &str {
        self.commit.get(..12).unwrap_or(&self.commit)
    }
}

impl Competitor {
    /// Lê um `competitors.toml`.
    ///
    /// # Errors
    ///
    /// Arquivo fora do formato, `id` repetido ou que vira o mesmo nome de sessão de outro, `harness` desconhecido
    /// ou `engine` fora do Claude.
    pub fn load_all(file: &Path) -> Result<Vec<Self>, Error> {
        let parsed: CompetitorsFile = read_toml(file)?;
        let mut competitors: Vec<Self> = Vec::with_capacity(parsed.competitor.len());
        for entry in parsed.competitor {
            check_id(file, "competidor id", &entry.id)?;
            if competitors.iter().any(|seen| seen.id == entry.id) {
                return Err(Error::DuplicateCompetitor { file: file.to_owned(), id: entry.id });
            }
            let session = crate::record::session_safe(&entry.id);
            if let Some(seen) = competitors.iter().find(|seen| crate::record::session_safe(&seen.id) == session) {
                return Err(Error::CompetitorSessionClash { file: file.to_owned(), first: seen.id.clone(), second: entry.id });
            }
            let Some(harness) = Harness::parse(&entry.harness) else {
                return Err(Error::UnknownHarness { file: file.to_owned(), id: entry.id, value: entry.harness });
            };
            if entry.engine.is_some() && harness != Harness::Claude {
                return Err(Error::EngineOutsideClaude { file: file.to_owned(), id: entry.id, harness });
            }
            // Fora do Codex (e do Claude por motor) o servidor descarta a velocidade: o placar mostraria uma que não rodou.
            if entry.service_tier.is_some_and(ServiceTier::is_fast) && harness != Harness::Codex && entry.engine.is_none() {
                return Err(Error::TierOutsideCodex { file: file.to_owned(), id: entry.id, harness });
            }
            competitors.push(Self {
                id: entry.id,
                name: entry.name,
                harness,
                model: entry.model,
                effort: entry.effort,
                account: entry.account,
                engine: entry.engine,
                engine_account: entry.engine_account,
                service_tier: entry.service_tier.unwrap_or(ServiceTier::Default),
            });
        }
        Ok(competitors)
    }
}

impl Harness {
    /// O nome usado no arquivo e no pedido de abertura.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        [Self::Claude, Self::Codex, Self::Antigravity].into_iter().find(|harness| harness.as_str() == value)
    }

    /// O agente do servidor que roda este harness.
    pub(crate) const fn provider(self) -> AgentProvider {
        match self {
            Self::Claude => AgentProvider::Claude,
            Self::Codex => AgentProvider::Codex,
            Self::Antigravity => AgentProvider::Antigravity,
        }
    }
}

impl fmt::Display for Harness {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Lê o caso em `<suíte>/cases/<id>` e a suíte duas pastas acima.
///
/// # Errors
///
/// Pasta inexistente ou qualquer erro de `Suite::load` e `Case::load`.
pub fn load_case(dir: &Path) -> Result<(Suite, Case), Error> {
    let (suite, dir) = load_suite_of(dir)?;
    let case = Case::load(&dir, &suite)?;
    Ok((suite, case))
}

/// Como o [`load_case`], com o caso lido por [`Case::load_unvalidated`].
///
/// # Errors
///
/// Os mesmos do `load_case`, menos `EmptyNewTests`.
pub fn load_case_unvalidated(dir: &Path) -> Result<(Suite, Case), Error> {
    let (suite, dir) = load_suite_of(dir)?;
    let case = Case::load_unvalidated(&dir, &suite)?;
    Ok((suite, case))
}

fn load_suite_of(dir: &Path) -> Result<(Suite, PathBuf), Error> {
    let dir = std::fs::canonicalize(dir).map_err(|source| Error::Read { file: dir.to_owned(), source })?;
    // Sem o prefixo `\\?\` do Windows: o caminho sai em mensagem e é comparado com o transcript.
    let dir = hangar_core::fs::without_verbatim(dir);
    let suite_dir = dir.parent().and_then(Path::parent).unwrap_or(&dir).to_owned();
    Ok((Suite::load(&suite_dir)?, dir))
}

const fn default_agent_timeout() -> u64 {
    1800
}

const fn default_grade_timeout() -> u64 {
    900
}

fn read_text(file: &Path) -> Result<String, Error> {
    std::fs::read_to_string(file).map_err(|source| Error::Read { file: file.to_owned(), source })
}

fn read_toml<T: DeserializeOwned>(file: &Path) -> Result<T, Error> {
    toml::from_str(&read_text(file)?)
        .map_err(|error| Error::Parse { file: file.to_owned(), message: error.to_string().trim_end().to_owned() })
}

fn check_format(file: &Path, found: u32) -> Result<(), Error> {
    if found == FORMAT { Ok(()) } else { Err(Error::Format { file: file.to_owned(), found }) }
}

fn check_sha(file: &Path, field: &'static str, value: &str) -> Result<(), Error> {
    if value.len() == SHA_LEN && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(());
    }
    Err(Error::NotSha { file: file.to_owned(), field, value: value.to_owned() })
}

/// Tamanho máximo de um id de caso ou competidor.
pub(crate) const MAX_ID: usize = 40;

/// Byte aceito num id: vira nome de pasta e de sessão.
pub(crate) const fn id_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
}

fn check_id(file: &Path, field: &'static str, value: &str) -> Result<(), Error> {
    let ok = !value.is_empty() && value.len() <= MAX_ID && value.bytes().all(id_byte);
    if !ok {
        return Err(Error::BadId { file: file.to_owned(), field, value: value.to_owned() });
    }
    if value.contains("__") {
        return Err(Error::DoubleUnderscoreId { file: file.to_owned(), field, value: value.to_owned() });
    }
    Ok(())
}

/// Arquivos sob `dir`, relativos a ela e em ordem; pasta que não existe é vazia.
fn list_files(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut files = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let current = dir.join(&relative);
        let entries = match std::fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && relative.as_os_str().is_empty() => {
                return Ok(files);
            }
            Err(source) => return Err(Error::Read { file: current, source }),
        };
        for entry in entries {
            let entry = entry.map_err(|source| Error::Read { file: current.clone(), source })?;
            let kind = entry.file_type().map_err(|source| Error::Read { file: entry.path(), source })?;
            let path = relative.join(entry.file_name());
            if kind.is_dir() { pending.push(path) } else { files.push(path) }
        }
    }
    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    /// Suíte com um caso válido em `cases/CASE-1`; `case_toml` troca o `case.toml`.
    fn fixture(case_toml: &str) -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let write = |relative: &str, text: &str| {
            let path = root.path().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("suite.toml", concat!(
            "format = 1\nname = \"exemplo\"\npreamble = \"preamble.md\"\n",
            "forbidden_in_prompt = [\"Resumo das alterações\"]\n[repos.app]\nurl = \"git@example.com:g/app.git\"\n",
        ));
        write("preamble.md", "Regras desta execução.\n");
        write("cases/CASE-1/case.toml", case_toml);
        write("cases/CASE-1/prompt.md", "Some a soma de dois números.\n");
        write("cases/CASE-1/hidden/tests/test_soma.py", "def test_soma(): pass\n");
        write("cases/CASE-1/helpers/tests/conftest.py", "\n");
        let case_dir = root.path().join("cases").join("CASE-1");
        (root, case_dir)
    }

    fn valid_case() -> String {
        format!(concat!(
            "format = 1\nid = \"CASE-1\"\nrepo = \"app\"\ncommit = \"{sha}\"\nsolution_commit = \"{sha}\"\n",
            "setup = [\"true\"]\nagent_timeout_s = 60\n",
            "[grade]\ncommand = \"pytest --junitxml={{junit}}\"\ntimeout_s = 30\n",
            "[tests]\nnew = [\"tests.test_soma::test_soma\"]\npassing = []\n",
        ), sha = SHA)
    }

    fn load_with(case_toml: &str) -> Result<(Suite, Case), Error> {
        let (_root, dir) = fixture(case_toml);
        load_case(&dir)
    }

    fn competitors(text: &str) -> Result<Vec<Competitor>, Error> {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("competitors.toml");
        std::fs::write(&file, text).unwrap();
        Competitor::load_all(&file)
    }

    #[test]
    fn valid_case_loads_with_its_folders() {
        let (_suite, case) = load_with(&valid_case()).unwrap();
        assert_eq!(case.hidden, vec![Path::new("tests").join("test_soma.py")]);
        assert_eq!(case.helpers, vec![Path::new("tests").join("conftest.py")]);
        assert_eq!((case.short_commit(), case.agent_timeout_s, case.grade.timeout_s), ("0123456789ab", 60, 30));
    }

    #[test]
    fn case_id_with_slash_is_refused() {
        let error = load_with(&valid_case().replace("id = \"CASE-1\"", "id = \"a/b\"")).unwrap_err();
        assert!(matches!(&error, Error::BadId { field: "id", value, .. } if value == "a/b"), "{error}");
    }

    #[test]
    fn case_id_other_than_its_folder_is_refused() {
        let error = load_with(&valid_case().replace("id = \"CASE-1\"", "id = \"CASE-2\"")).unwrap_err();
        assert!(matches!(&error, Error::IdNotFolder { id, folder, .. } if id == "CASE-2" && folder == "CASE-1"), "{error}");
        assert!(error.to_string().ends_with("case.toml: id \"CASE-2\" precisa ser o nome da pasta do caso (\"CASE-1\")"), "{error}");
    }

    #[test]
    fn forbidden_text_in_the_interface_is_refused() {
        let (_root, dir) = fixture(&valid_case());
        std::fs::write(dir.join("interface.md"), "## Interface esperada\nResumo das alterações: …\n").unwrap();
        let error = load_case(&dir).unwrap_err();
        assert!(matches!(&error, Error::ForbiddenInPrompt { file, .. } if file.ends_with("interface.md")), "{error}");
    }

    #[test]
    fn id_already_covered_by_a_wildcard_is_refused() {
        let text = valid_case().replace("passing = []", "passing = [\"tests.test_soma::test_soma[*]\", \"tests.test_soma::test_soma[2]\"]");
        let error = load_with(&text).unwrap_err();
        assert!(matches!(&error, Error::CoveredByWildcard { id, .. } if id == "tests.test_soma::test_soma[2]"), "{error}");
    }

    #[test]
    fn test_in_new_and_passing_is_refused() {
        let text = valid_case().replace("passing = []", "passing = [\"tests.test_soma::test_soma\"]");
        let error = load_with(&text).unwrap_err();
        assert!(matches!(&error, Error::DuplicateTest { id, .. } if id == "tests.test_soma::test_soma"), "{error}");
    }

    #[test]
    fn uppercase_sha_is_stored_lowercase() {
        let (_suite, case) = load_with(&valid_case().replace(&format!("commit = \"{SHA}\"\nsolution"), &format!("commit = \"{}\"\nsolution", SHA.to_ascii_uppercase()))).unwrap();
        assert_eq!(case.commit, SHA);
    }

    #[test]
    fn commit_with_caret_is_refused_with_the_message_of_the_contract() {
        let error = load_with(&valid_case().replace(&format!("commit = \"{SHA}\"\nsolution"), "commit = \"abc^\"\nsolution"))
            .unwrap_err();
        assert!(matches!(&error, Error::NotSha { field: "commit", value, .. } if value == "abc^"), "{error}");
        assert!(error.to_string().ends_with("case.toml: commit precisa ser o SHA completo (40 hex), veio \"abc^\""), "{error}");
    }

    #[test]
    fn branch_name_is_not_a_commit() {
        let error = load_with(&valid_case().replace(&format!("commit = \"{SHA}\"\nsolution"), "commit = \"main\"\nsolution"))
            .unwrap_err();
        assert!(matches!(error, Error::NotSha { field: "commit", .. }), "{error}");
    }

    #[test]
    fn solution_commit_must_be_a_full_sha() {
        let error = load_with(&valid_case().replace(&format!("solution_commit = \"{SHA}\""), "solution_commit = \"0123abc\""))
            .unwrap_err();
        assert!(matches!(error, Error::NotSha { field: "solution_commit", .. }), "{error}");
    }

    #[test]
    fn repo_outside_the_suite_is_refused() {
        let error = load_with(&valid_case().replace("repo = \"app\"", "repo = \"web\"")).unwrap_err();
        assert!(matches!(&error, Error::UnknownRepo { repo, known, .. } if repo == "web" && known == "app"), "{error}");
    }

    #[test]
    fn empty_hidden_folder_is_refused() {
        let (_root, dir) = fixture(&valid_case());
        std::fs::remove_dir_all(dir.join("hidden")).unwrap();
        std::fs::create_dir(dir.join("hidden")).unwrap();
        let error = load_case(&dir).unwrap_err();
        assert!(matches!(error, Error::EmptyHidden { .. }), "{error}");
    }

    #[test]
    fn case_without_new_tests_is_refused() {
        let error = load_with(&valid_case().replace("new = [\"tests.test_soma::test_soma\"]", "new = []")).unwrap_err();
        assert!(matches!(error, Error::EmptyNewTests { .. }), "{error}");
    }

    #[test]
    fn unvalidated_load_accepts_a_case_without_lists_and_keeps_the_other_checks() {
        let (_root, dir) = fixture(&valid_case().replace("[tests]\nnew = [\"tests.test_soma::test_soma\"]\npassing = []\n", ""));
        let (_suite, case) = load_case_unvalidated(&dir).unwrap();
        assert!(case.tests.new.is_empty() && case.tests.passing.is_empty());
        assert!(matches!(load_case(&dir).unwrap_err(), Error::EmptyNewTests { .. }));
        std::fs::write(dir.join("case.toml"), valid_case().replace("--junitxml={junit}", "-q")).unwrap();
        assert!(matches!(load_case_unvalidated(&dir).unwrap_err(), Error::MissingJunit { .. }));
    }

    #[test]
    fn grade_command_needs_the_junit_placeholder() {
        let error = load_with(&valid_case().replace("--junitxml={junit}", "-q")).unwrap_err();
        assert!(matches!(error, Error::MissingJunit { .. }), "{error}");
    }

    #[test]
    fn quoted_junit_placeholder_is_refused() {
        let error = load_with(&valid_case().replace("--junitxml={junit}", "--junitxml='{junit}'")).unwrap_err();
        assert!(matches!(error, Error::QuotedJunit { .. }), "{error}");
    }

    #[test]
    fn forbidden_text_in_the_prompt_is_refused() {
        let (_root, dir) = fixture(&valid_case());
        std::fs::write(dir.join("prompt.md"), "Faça X.\n\n## Resumo das alterações\nfeito\n").unwrap();
        let error = load_case(&dir).unwrap_err();
        assert!(matches!(&error, Error::ForbiddenInPrompt { term, .. } if term == "Resumo das alterações"), "{error}");
    }

    #[test]
    fn hidden_file_also_in_helpers_is_refused() {
        let (_root, dir) = fixture(&valid_case());
        std::fs::write(dir.join("helpers").join("tests").join("test_soma.py"), "\n").unwrap();
        let error = load_case(&dir).unwrap_err();
        let expected = Path::new("tests").join("test_soma.py");
        assert!(matches!(&error, Error::HiddenInHelpers { path, .. } if *path == expected), "{error}");
    }

    #[test]
    fn format_is_required_and_must_be_one() {
        let error = load_with(&valid_case().replace("format = 1\n", "format = 2\n")).unwrap_err();
        assert!(matches!(error, Error::Format { found: 2, .. }), "{error}");
        let error = load_with(&valid_case().replace("format = 1\n", "")).unwrap_err();
        assert!(matches!(&error, Error::Parse { message, .. } if message.contains("format")), "{error}");
    }

    #[test]
    fn category_is_back_front_or_absent() {
        let (_suite, case) = load_with(&valid_case()).unwrap();
        assert_eq!(case.category, None, "ausente = sem categoria");
        for (text, expected) in [("back", Category::Back), ("front", Category::Front)] {
            let (_suite, case) = load_with(&valid_case().replace("[grade]", &format!("category = \"{text}\"\n[grade]"))).unwrap();
            assert_eq!((case.category, case.category.map(Category::as_str)), (Some(expected), Some(text)));
        }
        let error = load_with(&valid_case().replace("[grade]", "category = \"meio\"\n[grade]")).unwrap_err();
        assert!(matches!(&error, Error::Parse { file, message } if file.ends_with("case.toml") && message.contains("meio")), "{error}");
    }

    #[test]
    fn unknown_field_is_refused() {
        let error = load_with(&valid_case().replace("[grade]", "timeout = 5\n[grade]")).unwrap_err();
        assert!(matches!(&error, Error::Parse { message, .. } if message.contains("timeout")), "{error}");
    }

    #[test]
    fn competitors_load_in_order() {
        let list = competitors(concat!(
            "[[competitor]]\nid = \"cc\"\nname = \"Claude\"\nharness = \"claude\"\nmodel = \"m\"\nengine = \"e\"\n",
            "[[competitor]]\nid = \"cx\"\nname = \"Codex\"\nharness = \"codex\"\nmodel = \"m\"\neffort = \"high\"\nservice_tier = \"priority\"\n",
        ))
        .unwrap();
        assert_eq!(list.iter().map(|c| (c.id.as_str(), c.harness)).collect::<Vec<_>>(), [("cc", Harness::Claude), ("cx", Harness::Codex)]);
        assert_eq!(list.iter().map(|c| c.service_tier).collect::<Vec<_>>(), [ServiceTier::Default, ServiceTier::Priority]);
        assert!(competitors("[[competitor]]\nid = \"c\"\nname = \"C\"\nharness = \"codex\"\nmodel = \"m\"\nservice_tier = \"turbo\"\n").is_err());
        let error = competitors("[[competitor]]\nid = \"c\"\nname = \"C\"\nharness = \"claude\"\nmodel = \"m\"\nservice_tier = \"priority\"\n").unwrap_err();
        assert!(matches!(&error, Error::TierOutsideCodex { id, .. } if id == "c"), "{error}");
    }

    #[test]
    fn repeated_competitor_id_is_refused() {
        let entry = "[[competitor]]\nid = \"cc\"\nname = \"Claude\"\nharness = \"claude\"\nmodel = \"m\"\n";
        let error = competitors(&format!("{entry}{entry}")).unwrap_err();
        assert!(matches!(&error, Error::DuplicateCompetitor { id, .. } if id == "cc"), "{error}");
    }

    #[test]
    fn ids_with_double_underscore_are_refused() {
        let error = load_with(&valid_case().replace("id = \"CASE-1\"", "id = \"a__b\"")).unwrap_err();
        assert!(matches!(&error, Error::DoubleUnderscoreId { field: "id", value, .. } if value == "a__b"), "{error}");
        let entry = |id: &str| format!("[[competitor]]\nid = \"{id}\"\nname = \"X\"\nharness = \"claude\"\nmodel = \"m\"\n");
        let error = competitors(&entry("b__c")).unwrap_err();
        assert!(matches!(&error, Error::DoubleUnderscoreId { field: "competidor id", value, .. } if value == "b__c"), "{error}");
        assert!(error.to_string().contains("não pode ter \"__\""), "{error}");
        assert!(competitors(&entry("cc_opus")).is_ok(), "um '_' só continua valendo");
    }

    #[test]
    fn competitor_ids_that_meet_in_the_session_name_are_refused() {
        let entry = |id: &str| format!("[[competitor]]\nid = \"{id}\"\nname = \"X\"\nharness = \"claude\"\nmodel = \"m\"\n");
        let error = competitors(&format!("{}{}", entry("opus-4.5"), entry("opus-4-5"))).unwrap_err();
        assert!(
            matches!(&error, Error::CompetitorSessionClash { first, second, .. } if first == "opus-4.5" && second == "opus-4-5"),
            "{error}"
        );
        let message = error.to_string();
        assert!(message.contains("\"opus-4.5\"") && message.contains("\"opus-4-5\""), "{message}");
    }

    #[test]
    fn unknown_harness_is_refused() {
        let error = competitors("[[competitor]]\nid = \"x\"\nname = \"X\"\nharness = \"cursor\"\nmodel = \"m\"\n").unwrap_err();
        assert!(matches!(&error, Error::UnknownHarness { value, .. } if value == "cursor"), "{error}");
    }

    #[test]
    fn engine_only_goes_with_claude() {
        let error = competitors("[[competitor]]\nid = \"x\"\nname = \"X\"\nharness = \"codex\"\nmodel = \"m\"\nengine = \"e\"\n")
            .unwrap_err();
        assert!(matches!(error, Error::EngineOutsideClaude { harness: Harness::Codex, .. }), "{error}");
    }
}
