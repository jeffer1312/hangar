//! Nota: cópia da nota com o diff do agente, escondidos por cima, `setup` e comando de nota com prazo.
//! O agente não influencia o ambiente da nota: a cópia é outra, montada da partida, e os auxiliares e os
//! escondidos entram por cima do que o diff trouxer.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::copy::{self, Finished, PreparedCopy};
use crate::error::ExecError;
use crate::junit::{self, Results};
use crate::suite::{Case, Tests};

/// Onde a nota trabalha. O JUnit e o log ficam fora da cópia, que o chamador apaga.
#[derive(Debug, Clone)]
pub struct GradePaths {
    pub copy: PathBuf,
    pub junit: PathBuf,
    pub log: PathBuf,
}

/// `score` do `record.json`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Score {
    pub new_ok: usize,
    pub new_total: usize,
    /// 100 × `new_ok` / `new_total`, uma casa.
    pub pct: f64,
    /// Ids de `passing` que não passaram.
    pub regressions: usize,
    /// Ids do caso que o JUnit não trouxe; contam como falha.
    pub missing_ids: usize,
}

/// A nota e os ids que falharam (novos e já passando), na ordem do caso.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Grading {
    pub score: Score,
    pub failed: Vec<String>,
}

/// Listas descobertas pelo `case check --validate`, em ordem de id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lists {
    /// Falham (ou não aparecem) na partida e passam com a solução.
    pub new: Vec<String>,
    /// Passam nos dois.
    pub passing: Vec<String>,
    /// Aparecem com a solução e não passam: viram aviso, não entram em lista nenhuma.
    pub broken_with_solution: Vec<String>,
}

/// Cópia da nota pronta para o `setup`: partida, auxiliares, commit, o diff aplicado e, por cima,
/// auxiliares e escondidos de novo (o que o agente mudou neles não conta).
///
/// # Errors
///
/// Falha da cópia ou `DiffDoesNotApply`.
pub async fn prepare_copy(clone: &Path, case: &Case, diff: &[u8], dest: &Path) -> Result<PreparedCopy, ExecError> {
    let copy = copy::prepare(clone, case, dest).await?;
    if !diff.iter().all(u8::is_ascii_whitespace) {
        apply(&copy, diff).await?;
    }
    copy::overlay(&case.dir.join("helpers"), &case.helpers, &copy.dir)?;
    copy::overlay(&case.dir.join("hidden"), &case.hidden, &copy.dir)?;
    Ok(copy)
}

/// Roda o comando de nota com `{junit}` trocado pelo caminho escapado e lê o JUnit. O código de saída
/// não decide nada: o pytest sai 1 quando algum teste falha.
///
/// # Errors
///
/// `GradeTimeout` no prazo de `grade.timeout_s`; `Junit` com o arquivo ausente ou ilegível.
pub async fn run_command(case: &Case, dir: &Path, junit_file: &Path, log: &Path) -> Result<Results, ExecError> {
    copy::remove_entry(junit_file)?;
    if let Some(parent) = junit_file.parent() {
        std::fs::create_dir_all(parent).map_err(|source| copy::io_error(parent, source))?;
    }
    let command = case.grade.command.replace("{junit}", &copy::shell_quote(junit_file));
    let timeout_s = case.grade.timeout_s;
    let finished = copy::run_logged(&command, dir, log, tokio::time::sleep(Duration::from_secs(timeout_s))).await?;
    if let Finished { timed_out: true, .. } = finished {
        return Err(ExecError::GradeTimeout { timeout_s, log: log.to_owned(), tail: copy::tail(log) });
    }
    junit::read(junit_file).map_err(|detail| ExecError::Junit {
        file: junit_file.to_owned(),
        detail,
        log: log.to_owned(),
        tail: copy::tail(log),
    })
}

/// A nota inteira de um diff: cópia, `setup` (prazo [`copy::SETUP_TIMEOUT`]) e comando. Quem grava o
/// tempo de cada fase chama as três partes e mede em volta delas.
///
/// # Errors
///
/// As de [`prepare_copy`], [`copy::run_setup`] e [`run_command`]; [`ExecError::status`] diz o status.
pub async fn run(clone: &Path, case: &Case, diff: &[u8], paths: &GradePaths) -> Result<Results, ExecError> {
    let copy = prepare_copy(clone, case, diff, &paths.copy).await?;
    copy::run_setup(case, &copy.dir, &paths.log, copy::SETUP_TIMEOUT).await?;
    run_command(case, &copy.dir, &paths.junit, &paths.log).await
}

/// Nota do caso a partir do resultado por teste. Id ausente no JUnit (ou curinga sem variante) conta como
/// falha e soma em `missing_ids`.
#[must_use]
pub fn score(tests: &Tests, results: &Results) -> Grading {
    let found = |ids: &[String]| -> Vec<(String, Option<bool>)> { ids.iter().map(|id| (id.clone(), entry_result(id, results))).collect() };
    let (new, passing) = (found(&tests.new), found(&tests.passing));
    let missing_ids = new.iter().chain(&passing).filter(|(_, result)| result.is_none()).count();
    let new_ok = new.iter().filter(|(_, result)| *result == Some(true)).count();
    let new_total = new.len();
    let regressions = passing.iter().filter(|(_, result)| *result != Some(true)).count();
    let failed = new.into_iter().chain(passing).filter(|(_, result)| *result != Some(true)).map(|(id, _)| id).collect();
    #[allow(clippy::cast_precision_loss, reason = "contagem de testes, muito abaixo de 2^52")]
    let pct = if new_total == 0 { 0.0 } else { (new_ok as f64 * 1000.0 / new_total as f64).round() / 10.0 };
    Grading { score: Score { new_ok, new_total, pct, regressions, missing_ids }, failed }
}

/// As listas do caso pela nota na partida e com a solução. O universo é o JUnit da solução; id que não
/// aparece no da partida (erro de coleta, módulo novo) conta como falha nela.
#[must_use]
pub fn derive_lists(start: &Results, solution: &Results) -> Lists {
    let mut lists = Lists::default();
    for (id, passed) in solution {
        let list = match (*passed, start.get(id).copied().unwrap_or(false)) {
            (false, _) => &mut lists.broken_with_solution,
            (true, true) => &mut lists.passing,
            (true, false) => &mut lists.new,
        };
        list.push(id.clone());
    }
    lists
}

/// Prefixo e sufixo de uma entrada curinga de `[tests]`: termina em `[*]`, `(*)` ou `*` e junta as
/// variantes de um teste parametrizado, cujos ids mudam com o código do agente.
#[must_use]
pub fn wildcard_parts(entry: &str) -> Option<(&str, &str)> {
    for (tail, suffix) in [("[*]", "]"), ("(*)", ")")] {
        if let Some(head) = entry.strip_suffix(tail) {
            return Some((&entry[..=head.len()], suffix));
        }
    }
    entry.strip_suffix('*').map(|prefix| (prefix, ""))
}

/// A entrada (id exato ou curinga) casa com o id do JUnit.
#[must_use]
pub fn entry_matches(entry: &str, id: &str) -> bool {
    match wildcard_parts(entry) {
        Some((prefix, suffix)) => id.len() >= prefix.len() + suffix.len() && id.starts_with(prefix) && id.ends_with(suffix),
        None => entry == id,
    }
}

/// Resultado de uma entrada: o do id, ou, no curinga, passou quando todas as variantes passaram.
/// `None` quando o JUnit não trouxe nada que case.
#[must_use]
pub fn entry_result(entry: &str, results: &Results) -> Option<bool> {
    if wildcard_parts(entry).is_none() {
        return results.get(entry).copied();
    }
    let mut found = false;
    let mut all = true;
    for passed in results.iter().filter(|(id, _)| entry_matches(entry, id)).map(|(_, passed)| passed) {
        found = true;
        all &= *passed;
    }
    found.then_some(all)
}

/// Como os ids viram família: curingas que o caso já tem, a regex do gerador (1º grupo = começo do nome)
/// e os parâmetros entre `[…]` (pytest) ou `(…)` (xUnit).
#[derive(Debug, Default)]
pub struct FamilyRule {
    pub known: Vec<String>,
    pub name_pattern: Option<regex::Regex>,
}

impl FamilyRule {
    /// O curinga da família do id, ou `None` para teste sem parâmetros.
    #[must_use]
    pub fn family_of(&self, id: &str) -> Option<String> {
        if let Some(known) = self.known.iter().find(|entry| entry_matches(entry, id)) {
            return Some(known.clone());
        }
        let name_at = id.find("::").map_or(0, |at| at + 2);
        let name = &id[name_at..];
        if let Some(pattern) = &self.name_pattern
            && let Some(base) = pattern.captures(name).and_then(|captures| captures.get(1))
            && base.start() == 0
            && !base.as_str().is_empty()
        {
            return Some(format!("{}{}*", &id[..name_at], base.as_str()));
        }
        for (open, close, wildcard) in [('[', ']', "[*]"), ('(', ')', "(*)")] {
            if name.ends_with(close)
                && let Some(at) = name.find(open).filter(|at| *at > 0)
            {
                return Some(format!("{}{wildcard}", &id[..name_at + at]));
            }
        }
        None
    }
}

/// Junta numa entrada curinga cada família parametrizada que não provou ser igual nos dois commits: só
/// fica separada a família com as mesmas variantes na partida e na solução e nenhuma em `passing`. A
/// família ausente na partida, com variantes que mudam ou já passando é a que depende do código do
/// agente (rotas do app viram parâmetro). Curinga que não passa com a solução vai para o aviso.
#[must_use]
pub fn group_families(start: &Results, solution: &Results, rule: &FamilyRule) -> Lists {
    let lists = derive_lists(start, solution);
    let mut families: std::collections::BTreeMap<String, (Vec<&String>, Vec<&String>)> = std::collections::BTreeMap::new();
    for id in solution.keys() {
        if let Some(family) = rule.family_of(id) {
            families.entry(family).or_default().1.push(id);
        }
    }
    for id in start.keys() {
        if let Some(family) = rule.family_of(id)
            && let Some((in_start, _)) = families.get_mut(&family)
        {
            in_start.push(id);
        }
    }
    let mut grouped = Lists::default();
    let mut members = std::collections::BTreeSet::new();
    for (wildcard, (in_start, in_solution)) in &families {
        let same_variants = in_start == in_solution;
        if same_variants && !in_solution.iter().any(|id| lists.passing.contains(id)) {
            continue;
        }
        // Um curinga que também casaria um teste de fora da família contaria esse teste duas vezes.
        let foreign = solution.keys().chain(start.keys()).any(|id| entry_matches(wildcard, id) && rule.family_of(id).as_deref() != Some(wildcard.as_str()));
        if foreign {
            continue;
        }
        members.extend(in_solution.iter().map(|id| id.as_str()));
        let passed_with_solution = in_solution.iter().all(|id| solution[*id]);
        let passed_at_start = !in_start.is_empty() && in_start.iter().all(|id| start[*id]);
        let list = match (passed_with_solution, passed_at_start) {
            (false, _) => &mut grouped.broken_with_solution,
            (true, true) => &mut grouped.passing,
            (true, false) => &mut grouped.new,
        };
        list.push(wildcard.clone());
    }
    let keep = |ids: Vec<String>, into: &mut Vec<String>| into.extend(ids.into_iter().filter(|id| !members.contains(id.as_str())));
    keep(lists.new, &mut grouped.new);
    keep(lists.passing, &mut grouped.passing);
    keep(lists.broken_with_solution, &mut grouped.broken_with_solution);
    for list in [&mut grouped.new, &mut grouped.passing, &mut grouped.broken_with_solution] {
        list.sort();
    }
    grouped
}

/// Nota na partida (diff vazio) e com a solução, uma depois da outra, sob `work`.
///
/// # Errors
///
/// `MissingSolution` sem `solution.patch`; qualquer falha das duas notas.
pub async fn validate(clone: &Path, case: &Case, work: &Path) -> Result<(Results, Results), ExecError> {
    let patch = case.solution_patch();
    let solution = match std::fs::read(&patch) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ExecError::MissingSolution { dir: case.dir.clone() });
        }
        Err(source) => return Err(copy::io_error(&patch, source)),
    };
    let start = run(clone, case, b"", &paths_under(work, START)).await?;
    let with_solution = run(clone, case, &solution, &paths_under(work, "solucao")).await?;
    Ok((start, with_solution))
}

/// Pasta, sob `work`, da cópia da nota na partida; a nota com os testes de antes da tarefa reaproveita essa cópia.
pub const START: &str = "partida";

/// A partida que decide as listas. Id da solução ausente nela pode ser teste antigo de um arquivo que deixou de carregar
/// (erro de coleta): a cópia da partida volta os testes à versão de antes da tarefa e roda de novo, e o que passa ali já
/// existia e conta como já passando, não como novo. Volta essa partida e os avisos para a revisão.
pub async fn start_with_tests_before_task(case: &Case, start: &Results, solution: &Results, work: &Path) -> (Results, Vec<String>) {
    let mut scored = start.clone();
    let lost: Vec<&String> = start.keys().filter(|id| !solution.contains_key(*id)).collect();
    let lost_warning = |detail: &str| {
        (!lost.is_empty()).then(|| format!("a partida tem {} id(s) que a solução não tem (erro de coleta?){detail}: {}", lost.len(), sample(&lost)))
    };
    if solution.keys().all(|id| start.contains_key(id)) {
        return (scored, lost_warning("").into_iter().collect());
    }
    let before = match run_before_task(case, &paths_under(work, START).copy, &paths_under(work, "antes")).await {
        Ok(before) => before,
        Err(error) => {
            let warning = format!(
                "ids da solução sumiram da partida (erro de coleta?) e a nota com os testes de antes da tarefa falhou ({}: {error}); testes antigos do arquivo podem ter virado novos",
                error.status()
            );
            return (scored, vec![warning]);
        }
    };
    let existing: Vec<&String> =
        before.iter().flatten().filter(|(id, passed)| **passed && !start.contains_key(*id) && solution.contains_key(*id)).map(|(id, _)| id).collect();
    if existing.is_empty() {
        let warning = lost_warning(" e nenhum teste de antes da tarefa passou; testes antigos do arquivo podem ter virado novos");
        return (scored, warning.into_iter().collect());
    }
    // Sem nenhum novo de fato, a tarefa mudou o que esses testes conferem: tirá-los deixaria o caso sem nota.
    if solution.iter().filter(|(id, passed)| **passed && start.get(*id) != Some(&true)).all(|(id, _)| existing.contains(&id)) {
        let warning = format!(
            "todos os testes novos já existiam antes da tarefa e só sumiram da partida por erro de coleta; ficaram como novos, confira se a tarefa mudou o que eles conferem: {}",
            sample(&existing)
        );
        return (scored, vec![warning]);
    }
    scored.extend(existing.iter().map(|id| ((*id).clone(), true)));
    let warning = format!(
        "{} teste(s) sumiram da partida (erro de coleta?) mas já existiam antes da tarefa e contam como já passando; confira se a tarefa não mudou o que eles conferem: {}",
        existing.len(),
        sample(&existing)
    );
    (scored, vec![warning])
}

/// Os 5 primeiros ids, para o aviso.
fn sample(ids: &[&String]) -> String {
    ids.iter().take(5).map(|id| id.as_str()).collect::<Vec<_>>().join(", ")
}

/// Nota na cópia da partida com os testes de volta à versão do commit; o arquivo que a tarefa cria fica vazio, para o
/// comando achar todos. `None` quando nenhum existia na partida: não há teste antigo a achar.
async fn run_before_task(case: &Case, start_copy: &Path, paths: &GradePaths) -> Result<Option<Results>, ExecError> {
    let mut existed = false;
    for file in &case.hidden {
        let path = file.to_string_lossy().replace('\\', "/");
        let spec = format!("HEAD:{path}");
        if copy::git(start_copy, ["cat-file", "-e", spec.as_str()]).await.is_ok() {
            existed = true;
            copy::git(start_copy, ["checkout", "HEAD", "--", path.as_str()]).await?;
        } else {
            let target = start_copy.join(file);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|source| copy::io_error(parent, source))?;
            }
            std::fs::write(&target, "").map_err(|source| copy::io_error(&target, source))?;
        }
    }
    if !existed {
        return Ok(None);
    }
    run_command(case, start_copy, &paths.junit, &paths.log).await.map(Some)
}

/// `<work>/<name>` para a cópia, com `<name>.junit.xml` e `<name>.log` ao lado.
#[must_use]
pub fn paths_under(work: &Path, name: &str) -> GradePaths {
    GradePaths {
        copy: work.join(name),
        junit: work.join(format!("{name}.junit.xml")),
        log: work.join(format!("{name}.log")),
    }
}

async fn apply(copy: &PreparedCopy, diff: &[u8]) -> Result<(), ExecError> {
    // O patch fica ao lado da cópia: dentro dela, entraria no próprio diff.
    let mut name = copy.dir.file_name().unwrap_or_default().to_os_string();
    name.push(".patch");
    let patch = copy.dir.with_file_name(name);
    std::fs::write(&patch, diff).map_err(|source| copy::io_error(&patch, source))?;
    let args = [OsStr::new("apply"), OsStr::new("--binary"), OsStr::new("--whitespace=nowarn"), patch.as_os_str()];
    let applied = copy::git(&copy.dir, args).await;
    copy::remove_entry(&patch)?;
    match applied {
        Ok(_) => Ok(()),
        Err(ExecError::Copy { detail, .. }) => Err(ExecError::DiffDoesNotApply { detail }),
        Err(other) => Err(other),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn tests_of(new: &[&str], passing: &[&str]) -> Tests {
        let owned = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect();
        Tests { new: owned(new), passing: owned(passing) }
    }

    fn results_of(entries: &[(&str, bool)]) -> Results {
        entries.iter().map(|(id, passed)| ((*id).to_owned(), *passed)).collect()
    }

    #[test]
    fn score_counts_new_regressions_and_missing_ids() {
        let tests = tests_of(&["t::a", "t::b", "t::c"], &["t::old", "t::gone"]);
        let results = results_of(&[("t::a", true), ("t::b", false), ("t::old", false)]);
        let grading = score(&tests, &results);
        assert_eq!(grading.score, Score { new_ok: 1, new_total: 3, pct: 33.3, regressions: 2, missing_ids: 2 });
        assert_eq!(grading.failed, ["t::b", "t::c", "t::old", "t::gone"]);
    }

    #[test]
    fn pct_has_one_decimal() {
        let tests = tests_of(&["a", "b", "c"], &[]);
        let grading = score(&tests, &results_of(&[("a", true), ("b", true), ("c", false)]));
        assert!((grading.score.pct - 66.7).abs() < f64::EPSILON, "{}", grading.score.pct);
        let all = score(&tests, &results_of(&[("a", true), ("b", true), ("c", true)]));
        assert!((all.score.pct - 100.0).abs() < f64::EPSILON && all.failed.is_empty());
    }

    #[test]
    fn lists_come_from_the_start_and_the_solution() {
        let start = results_of(&[("t::old", true), ("t::fixed", false), ("t::broken", true)]);
        let solution = results_of(&[("t::old", true), ("t::fixed", true), ("t::broken", false), ("t::module_new", true)]);
        let lists = derive_lists(&start, &solution);
        assert_eq!(lists.new, ["t::fixed", "t::module_new"]);
        assert_eq!(lists.passing, ["t::old"]);
        assert_eq!(lists.broken_with_solution, ["t::broken"]);
    }

    #[test]
    fn wildcard_passes_when_every_variant_present_passes() {
        let tests = tests_of(&["t::rota[*]", "t::Dobra(*)"], &["t::vazio[*]"]);
        let results = results_of(&[("t::rota[GET-/a]", true), ("t::rota[GET-/b]", true), ("t::Dobra(x: 1)", false), ("t::rotas", false)]);
        let grading = score(&tests, &results);
        assert_eq!(grading.score, Score { new_ok: 1, new_total: 2, pct: 50.0, regressions: 1, missing_ids: 1 });
        assert_eq!(grading.failed, ["t::Dobra(*)", "t::vazio[*]"]);
    }

    #[test]
    fn families_that_did_not_prove_equal_become_one_wildcard() {
        // A lista de rotas do app vira parâmetro: a rota nova muda as variantes entre os commits.
        let start = results_of(&[("t::rota[GET-/a]", true), ("t::fixo[1]", false), ("t::fixo[2]", false), ("t::velho", true)]);
        let solution = results_of(&[
            ("t::rota[GET-/a]", true),
            ("t::rota[GET-/b]", true),
            ("t::fixo[1]", true),
            ("t::fixo[2]", true),
            ("t::novo[x]", true),
            ("t::novo[y]", true),
            ("t::quebra[1]", true),
            ("t::quebra[2]", false),
            ("t::velho", true),
            ("t::sem_parametro", true),
        ]);
        let lists = group_families(&start, &solution, &FamilyRule::default());
        assert_eq!(lists.new, ["t::fixo[1]", "t::fixo[2]", "t::novo[*]", "t::sem_parametro"]);
        assert_eq!(lists.passing, ["t::rota[*]", "t::velho"]);
        assert_eq!(lists.broken_with_solution, ["t::quebra[*]"]);
    }

    #[test]
    fn name_pattern_groups_names_without_brackets() {
        let rule = FamilyRule { known: Vec::new(), name_pattern: Some(regex::Regex::new(r"^(soma) \d").unwrap()) };
        let solution = results_of(&[("src/a.test.ts::soma 1 + 1", true), ("src/a.test.ts::soma 2 + 2", true), ("src/a.test.ts::outro", true)]);
        let lists = group_families(&Results::new(), &solution, &rule);
        assert_eq!(lists.new, ["src/a.test.ts::outro", "src/a.test.ts::soma*"]);
    }

    #[test]
    fn family_whose_wildcard_would_catch_a_sibling_stays_separate() {
        let rule = FamilyRule { known: Vec::new(), name_pattern: Some(regex::Regex::new(r"^(.*?) \d+$").unwrap()) };
        let solution = results_of(&[("a.ts::adds 1", true), ("a.ts::adds 2", true), ("a.ts::adds negative numbers", true)]);
        let lists = group_families(&Results::new(), &solution, &rule);
        assert_eq!(lists.new, ["a.ts::adds 1", "a.ts::adds 2", "a.ts::adds negative numbers"]);
    }

    #[test]
    fn wildcards_already_in_the_case_keep_their_family() {
        let rule = FamilyRule { known: vec!["src/a.test.ts::soma*".to_owned()], name_pattern: None };
        let start = results_of(&[("src/a.test.ts::soma 1 + 1", false)]);
        let solution = results_of(&[("src/a.test.ts::soma 1 + 1", true), ("src/a.test.ts::soma 3 + 3", true)]);
        let lists = group_families(&start, &solution, &rule);
        assert_eq!(lists.new, ["src/a.test.ts::soma*"]);
    }

    /// Repositório de brinquedo: 2 testes novos, 1 já passando e um auxiliar, com o comando de nota em
    /// shell que grava o JUnit. O clone tem um segundo commit, a solução, que a cópia não pode ver.
    #[cfg(unix)]
    pub(crate) mod toy {
        use std::path::{Path, PathBuf};

        use crate::suite::{Case, load_case_unvalidated};

        pub(crate) const NEW_DOBRO: &str = "tests.toy::test_dobro";
        pub(crate) const NEW_SOMA: &str = "tests.toy::test_soma";
        pub(crate) const OLD: &str = "tests.toy::test_velho";
        pub(crate) const GRADE: &str = "sh tests/check.sh {junit}";

        pub(crate) struct Toy {
            pub root: tempfile::TempDir,
            pub clone: PathBuf,
            pub case: Case,
        }

        const CHECK: &str = r#". ./tests/lib.sh
{
  echo '<testsuites><testsuite name="toy">'
  [ "$(cat soma.txt)" = certo ]; emit test_soma $?
  [ "$(cat dobro.txt 2>/dev/null)" = certo ]; emit test_dobro $?
  [ "$(cat velho.txt)" = ok ]; emit test_velho $?
  echo '</testsuite></testsuites>'
} > "$1"
exit 1
"#;

        const LIB: &str = r#"emit() {
  if [ "$2" = 0 ]; then
    printf '<testcase classname="tests.toy" name="%s"/>
' "$1"
  else
    printf '<testcase classname="tests.toy" name="%s"><failure message="falhou"/></testcase>
' "$1"
  fi
}
"#;

        pub(crate) fn sh(dir: &Path, script: &str) -> String {
            let output = std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .current_dir(dir)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap();
            assert!(output.status.success(), "{script}: {}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        }

        fn write(path: &Path, text: &str) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        /// `tests` = o `[tests]` do `case.toml` (vazio: caso ainda sem listas); `extra` vai antes do `[grade]`.
        pub(crate) fn toy(tests: &str, extra: &str, grade_command: &str, timeout_s: u64) -> Toy {
            let root = tempfile::tempdir().unwrap();
            let clone = root.path().join("clone");
            write(&clone.join("soma.txt"), "errado\n");
            write(&clone.join("velho.txt"), "ok\n");
            // `git archive` tiraria este arquivo; a cópia tem de trazê-lo.
            write(&clone.join(".gitattributes"), "velho.txt export-ignore\n");
            sh(&clone, "git init -q && git add -A && git commit -q -m partida");
            let start = sh(&clone, "git rev-parse HEAD");
            sh(&clone, "echo certo > soma.txt && echo certo > dobro.txt && git add -A && git commit -q -m solucao");
            let suite = root.path().join("suite");
            write(&suite.join("suite.toml"), "format = 1\nname = \"brinquedo\"\n[repos.toy]\n");
            let case_dir = suite.join("cases").join("TOY-1");
            write(&case_dir.join("prompt.md"), "Faça a soma e o dobro.\n");
            write(&case_dir.join("hidden").join("tests").join("check.sh"), CHECK);
            write(&case_dir.join("helpers").join("tests").join("lib.sh"), LIB);
            write(&case_dir.join("solution.patch"), &format!("{}\n", sh(&clone, &format!("git diff --binary {start} HEAD"))));
            write(
                &case_dir.join("case.toml"),
                &format!(
                    "format = 1\nid = \"TOY-1\"\nrepo = \"toy\"\ncommit = \"{start}\"\n{extra}[grade]\ncommand = \"{grade_command}\"\ntimeout_s = {timeout_s}\n{tests}"
                ),
            );
            let (_suite, case) = load_case_unvalidated(&case_dir).unwrap();
            Toy { root, clone, case }
        }

        pub(crate) fn standard() -> Toy {
            let tests = format!("[tests]\nnew = [\"{NEW_SOMA}\", \"{NEW_DOBRO}\"]\npassing = [\"{OLD}\"]\n");
            toy(&tests, "setup = [\"echo preparo\"]\n", GRADE, 120)
        }
    }

    #[cfg(unix)]
    mod with_git {
        use super::super::*;
        use super::toy::{GRADE, NEW_DOBRO, NEW_SOMA, OLD, Toy, sh, standard, toy};
        use crate::copy::agent_diff;

        /// A cópia do agente, mudada por `change`, vira diff e recebe a nota.
        async fn grade_change(toy: &Toy, change: impl FnOnce(&Path)) -> Result<Grading, ExecError> {
            let agent = copy::prepare(&toy.clone, &toy.case, &toy.root.path().join("agent")).await.unwrap();
            change(&agent.dir);
            let diff = agent_diff(&agent).await.unwrap();
            let results = run(&toy.clone, &toy.case, &diff, &paths_under(toy.root.path(), "grade")).await?;
            Ok(score(&toy.case.tests, &results))
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn agent_copy_has_one_commit_the_helper_the_export_ignored_file_and_no_hidden_test() {
            let toy = standard();
            let agent = copy::prepare(&toy.clone, &toy.case, &toy.root.path().join("agent")).await.unwrap();
            assert_eq!(sh(&agent.dir, "git log --all --oneline | wc -l"), "1");
            assert_eq!(sh(&agent.dir, "git rev-parse HEAD"), agent.base_sha);
            assert_eq!(sh(&agent.dir, "cat soma.txt"), "errado");
            assert!(agent.dir.join("tests").join("lib.sh").is_file());
            assert!(!agent.dir.join("tests").join("check.sh").exists());
            assert_eq!(sh(&agent.dir, "cat velho.txt"), "ok");
            assert!(!toy.root.path().join("agent.index").exists());
            assert_eq!(sh(&toy.clone, "git status --porcelain"), "");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn empty_diff_scores_zero_of_two() {
            let grading = grade_change(&standard(), |_| {}).await.unwrap();
            assert_eq!(grading.score, Score { new_ok: 0, new_total: 2, pct: 0.0, regressions: 0, missing_ids: 0 });
            assert_eq!(grading.failed, [NEW_SOMA, NEW_DOBRO]);
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn solution_scores_two_of_two_even_when_the_agent_commits_part_of_it() {
            let change = "echo certo > soma.txt && git add soma.txt && git -c user.name=a -c user.email=a@a commit -q -m meu && echo certo > dobro.txt";
            let grading = grade_change(&standard(), |dir| {
                sh(dir, change);
            })
            .await
            .unwrap();
            assert_eq!(grading.score, Score { new_ok: 2, new_total: 2, pct: 100.0, regressions: 0, missing_ids: 0 });
            assert!(grading.failed.is_empty());
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn breaking_the_old_test_is_a_regression() {
            let grading = grade_change(&standard(), |dir| {
                sh(dir, "echo quebrado > velho.txt");
            })
            .await
            .unwrap();
            assert_eq!(grading.score.regressions, 1);
            assert!(grading.failed.iter().any(|id| id == OLD), "{:?}", grading.failed);
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn helper_edited_by_the_agent_applies_and_is_replaced() {
            // O auxiliar mexido daria tudo como passado; a nota usa o do caso.
            let cheat = "emit() { printf '<testcase classname=\"tests.toy\" name=\"%s\"/>\\n' \"$1\"; }\n";
            let grading = grade_change(&standard(), |dir| std::fs::write(dir.join("tests").join("lib.sh"), cheat).unwrap()).await.unwrap();
            assert_eq!((grading.score.new_ok, grading.score.regressions), (0, 0));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn diff_that_does_not_apply_is_a_grade_error() {
            let toy = standard();
            let diff = b"diff --git a/nada.txt b/nada.txt\n--- a/nada.txt\n+++ b/nada.txt\n@@ -1 +1 @@\n-x\n+y\n";
            let error = run(&toy.clone, &toy.case, diff, &paths_under(toy.root.path(), "grade")).await.unwrap_err();
            assert!(matches!(error, ExecError::DiffDoesNotApply { .. }), "{error}");
            assert_eq!(error.status(), "grade_error");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn setup_failure_is_a_setup_error_with_the_log_tail() {
            let toy = toy("", "setup = [\"echo marca-do-log; exit 3\"]\n", GRADE, 120);
            let error = run(&toy.clone, &toy.case, b"", &paths_under(toy.root.path(), "grade")).await.unwrap_err();
            assert!(matches!(&error, ExecError::Setup { outcome, tail, .. } if outcome == "saiu com 3" && tail.contains("marca-do-log")), "{error}");
            assert_eq!(error.status(), "setup_error");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn junit_not_written_is_a_grade_error() {
            let toy = toy("", "", "echo {junit}", 120);
            let error = run(&toy.clone, &toy.case, b"", &paths_under(toy.root.path(), "grade")).await.unwrap_err();
            assert!(matches!(&error, ExecError::Junit { detail, .. } if detail.contains("não gravou")), "{error}");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn grade_command_past_its_deadline_is_a_grade_error() {
            // O comando nunca termina antes de 30 s; o prazo é 1 s.
            let toy = toy("", "", "sleep 30; echo {junit}", 1);
            let error = run(&toy.clone, &toy.case, b"", &paths_under(toy.root.path(), "grade")).await.unwrap_err();
            assert!(matches!(error, ExecError::GradeTimeout { timeout_s: 1, .. }), "{error}");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn validate_finds_the_lists_from_the_solution_patch() {
            let toy = toy("", "", GRADE, 120);
            let (start, solution) = validate(&toy.clone, &toy.case, &toy.root.path().join("work")).await.unwrap();
            let lists = derive_lists(&start, &solution);
            assert_eq!(lists.new, [NEW_DOBRO, NEW_SOMA]);
            assert_eq!(lists.passing, [OLD]);
            assert!(lists.broken_with_solution.is_empty());
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn validate_without_solution_patch_says_so() {
            let toy = toy("", "", GRADE, 120);
            std::fs::remove_file(toy.case.solution_patch()).unwrap();
            let error = validate(&toy.clone, &toy.case, &toy.root.path().join("work")).await.unwrap_err();
            assert!(matches!(error, ExecError::MissingSolution { .. }), "{error}");
        }
    }
}
