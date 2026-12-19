//! Varredura e rascunho num repositório git de brinquedo: merge e squash viram casos, o resto é descartado com
//! motivo, e o teste montado a partir das rotas do app (como no piloto) vira um curinga.
use std::path::{Path, PathBuf};
use std::process::Command;

use super::config::Generator;
use super::draft::{self, DraftInfo};
use super::interface;
use super::scan::{self, Range, Verdict};
use super::review;
use crate::suite::{Case, Suite};

const RUN: &str = r#"out=$1; shift
. ./tests/lib.sh
{ echo '<testsuites><testsuite name="toy">'; for t in "$@"; do . "./$t"; done; echo '</testsuite></testsuites>'; } > "$out"
"#;
const LIB: &str = r#"emit() {
  if [ "$2" = 0 ]; then printf '<testcase classname="tests.toy" name="%s"/>\n' "$1"
  else printf '<testcase classname="tests.toy" name="%s"><failure/></testcase>\n' "$1"; fi
}
"#;
const ROTAS_TEST: &str = "for r in $(cat rotas.txt); do [ -f \"auth/$r\" ]; emit \"test_rota[$r]\" $?; done\n";
const SOMA_TEST: &str = "[ \"$(cat soma.txt)\" = certo ]; emit test_soma $?\n";

struct Toy {
    _root: tempfile::TempDir,
    clone: PathBuf,
    suite: Suite,
    generator: Generator,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t.invalid")
        .args(["-c", "core.hooksPath=/dev/null", "-c", "init.defaultBranch=main", "-c", "commit.gpgSign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
}

fn commit(dir: &Path, message: &str) -> String {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
    git(dir, &["rev-parse", "HEAD"])
}

/// Linha principal, do mais velho ao mais novo: base; merge do PR 5 (soma + rota nova); squash do PR 6 (dobro);
/// só documentação; só teste; teste renomeado; o `git pull` na própria main.
fn toy() -> Toy {
    let root = tempfile::tempdir().unwrap();
    let clone = root.path().join("app");
    std::fs::create_dir_all(&clone).unwrap();
    git(&clone, &["init", "-q"]);
    write(&clone, &[
        ("tests/run.sh", RUN),
        ("tests/lib.sh", LIB),
        ("tests/test_rotas.sh", ROTAS_TEST),
        ("rotas.txt", "a\n"),
        ("auth/a", ""),
        ("soma.txt", "errado\n"),
        ("dobro.txt", "errado\n"),
        ("README.md", "app\n"),
    ]);
    commit(&clone, "base");
    git(&clone, &["checkout", "-q", "-b", "soma"]);
    write(&clone, &[
        ("soma.txt", "certo\n"),
        ("rotas.txt", "a\nb\n"),
        ("auth/b", ""),
        ("tests/test_soma.sh", SOMA_TEST),
        ("tests/test_rotas.sh", &format!("# rotas do app\n{ROTAS_TEST}")),
        ("tests/lib.sh", &format!("# auxiliar\n{LIB}")),
    ]);
    commit(&clone, "soma certa");
    git(&clone, &["checkout", "-q", "main"]);
    git(&clone, &["merge", "-q", "--no-ff", "soma", "-m", "Merge pull request #5 from dev/soma\n\nSoma certa"]);
    write(&clone, &[("dobro.txt", "certo\n"), ("tests/test_dobro.sh", "[ \"$(cat dobro.txt)\" = certo ]; emit test_dobro $?\n")]);
    commit(&clone, "Dobro certo (#6)");
    write(&clone, &[("README.md", "app\ndocs\n")]);
    commit(&clone, "docs");
    write(&clone, &[("tests/test_extra.sh", "emit test_extra 0\n")]);
    commit(&clone, "só teste");
    git(&clone, &["mv", "tests/test_extra.sh", "tests/test_outro.sh"]);
    write(&clone, &[("soma.txt", "certo\n\n")]);
    commit(&clone, "renomeia teste");
    git(&clone, &["checkout", "-q", "-b", "remoto", "HEAD~1"]);
    write(&clone, &[("soma.txt", "certo\n"), ("tests/test_soma.sh", &format!("# x\n{SOMA_TEST}"))]);
    commit(&clone, "trabalho de outra máquina");
    git(&clone, &["checkout", "-q", "main"]);
    git(&clone, &["merge", "-q", "--no-ff", "remoto", "-m", "Merge branch 'main' of example.com:g/app"]);
    let suite_dir = root.path().join("suite");
    write(&suite_dir, &[
        ("suite.toml", "format = 1\nname = \"toy\"\nforbidden_in_prompt = [\"Resumo das alterações\"]\n[repos.app]\n"),
        (
            "generator.toml",
            concat!(
                "format = 1\n[repos.app]\nhelpers = [\"tests/lib.sh\"]\nignore = [\"**/*.md\"]\n",
                "id_pattern = \"(?:pull request #|\\\\(#)(\\\\d+)\"\n",
                "[[repos.app.grade]]\ntests = [\"tests/test_*.sh\"]\ncommand = \"sh tests/run.sh {junit} {tests}\"\n",
                "[repos.app.statement]\ncommand = \"printf 'Pedido %s: %s' \\\"$BENCH_REF\\\" \\\"$BENCH_START\\\"\"\n",
            ),
        ),
    ]);
    let suite = super::config::suite_at(&suite_dir).unwrap();
    let generator = Generator::load(&suite).unwrap();
    Toy { _root: root, clone, suite, generator }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

fn scan_toy(toy: &Toy) -> scan::Scan {
    let known = review::known(&toy.suite).unwrap();
    let repo = &toy.generator.repos["app"];
    let naming = scan::Naming { repo_name: "app", pattern: repo.id_pattern.as_ref(), prefix_repo: false };
    runtime().block_on(scan::scan(&toy.clone, repo, &naming, &known, &Range::default(), None)).unwrap()
}

#[test]
fn merge_and_squash_become_candidates_and_the_rest_says_why_not() {
    let toy = toy();
    let scan = scan_toy(&toy);
    let mut seen: Vec<(String, String)> = scan
        .items
        .iter()
        .map(|item| match item {
            Verdict::Candidate(candidate) => (candidate.subject.clone(), format!("caso {}", candidate.id)),
            Verdict::Skipped(skipped) => (skipped.subject.clone(), skipped.reason.clone()),
        })
        .collect();
    seen.reverse();
    let expected = [
        ("base", "primeiro commit, sem partida"),
        ("Merge pull request #5 from dev/soma", "caso 5"),
        ("Dobro certo (#6)", "caso 6"),
        ("docs", "sem teste"),
        ("só teste", "sem código fora de teste e auxiliar"),
        ("renomeia teste", "teste apagado ou renomeado: tests/test_extra.sh"),
        ("Merge branch 'main' of example.com:g/app", "merge invertido: a linha principal entrou no trabalho local"),
    ];
    let expected: Vec<(String, String)> = expected.iter().map(|(subject, outcome)| ((*subject).to_owned(), (*outcome).to_owned())).collect();
    assert_eq!(seen, expected);
    let Some(Verdict::Candidate(merge)) = scan.items.iter().find(|item| matches!(item, Verdict::Candidate(candidate) if candidate.id == "5")) else { panic!() };
    assert_eq!(merge.tests, ["tests/test_rotas.sh", "tests/test_soma.sh"]);
    assert_eq!(merge.helpers, ["tests/lib.sh"]);
    assert_eq!(merge.code, ["auth/b", "rotas.txt", "soma.txt"]);
    assert!(merge.warnings.iter().any(|warning| warning.contains("tests/lib.sh")), "{:?}", merge.warnings);
}

#[test]
fn line_limit_discards_and_says_how_many() {
    let mut toy = toy();
    toy.generator.repos.get_mut("app").unwrap().max_lines = 2;
    let scan = scan_toy(&toy);
    assert!(scan.skipped().any(|item| item.id == "5" && item.reason.ends_with("linhas (máximo 2)")), "{:?}", scan.skipped().collect::<Vec<_>>());
}

#[test]
fn failing_statement_command_discards_and_a_taken_id_gets_the_short_sha() {
    let mut toy = toy();
    let scan = scan_toy(&toy);
    let candidate = scan.candidates().find(|candidate| candidate.id == "5").unwrap().clone();
    let work = tempfile::tempdir().unwrap();
    toy.generator.repos.get_mut("app").unwrap().statement.command = Some("echo sem ticket >&2; exit 3".to_owned());
    let error = runtime().block_on(draft::draft(&toy.suite, "app", &toy.generator.repos["app"], &toy.clone, &candidate, work.path())).unwrap_err();
    assert!(error.contains("saiu com 3") && error.contains("sem ticket"), "{error}");
    assert!(!toy.suite.dir.join("drafts").join("5").exists());
    std::fs::create_dir_all(toy.suite.dir.join("cases").join("5")).unwrap();
    toy.generator.repos.get_mut("app").unwrap().statement.command = None;
    let (id, info) = runtime().block_on(draft::draft(&toy.suite, "app", &toy.generator.repos["app"], &toy.clone, &candidate, work.path())).unwrap();
    assert_eq!(id, format!("5-{}", &candidate.commit[..7]));
    assert_eq!(std::fs::read_to_string(toy.suite.dir.join("drafts").join(&id).join("prompt.md")).unwrap(), "Soma certa\n");
    assert!(info.warnings.iter().any(|warning| warning.starts_with("enunciado = mensagem do commit")), "{:?}", info.warnings);
}

#[test]
fn draft_of_the_merge_validates_and_turns_the_route_family_into_a_wildcard() {
    let toy = toy();
    let scan = scan_toy(&toy);
    let Some(Verdict::Candidate(merge)) = scan.items.iter().find(|item| matches!(item, Verdict::Candidate(candidate) if candidate.id == "5")) else { panic!() };
    let work = tempfile::tempdir().unwrap();
    let repo = &toy.generator.repos["app"];
    let (id, info) = runtime().block_on(draft::draft(&toy.suite, "app", repo, &toy.clone, merge, work.path())).unwrap();
    assert_eq!(id, "5");
    let dir = toy.suite.dir.join("drafts").join("5");
    let case = Case::load(&dir, &toy.suite).unwrap();
    assert_eq!(case.tests.new, ["tests.toy::test_soma"]);
    assert_eq!(case.tests.passing, ["tests.toy::test_rota[*]"]);
    assert_eq!(case.commit, merge.start);
    assert_eq!(case.grade.command, "sh tests/run.sh {junit} tests/test_rotas.sh tests/test_soma.sh");
    assert_eq!(std::fs::read_to_string(dir.join("prompt.md")).unwrap(), format!("Pedido 5: {}\n", merge.start));
    let patch = std::fs::read_to_string(dir.join("solution.patch")).unwrap();
    assert!(patch.contains("b/soma.txt") && !patch.contains("tests/"), "{patch}");
    assert_eq!((info.new, info.passing), (1, 1));
    assert_eq!(review::known(&toy.suite).unwrap().get(&merge.commit).map(String::as_str), Some("drafts/5"));
}

/// A sessão da interface acha o pedido, os testes e a solução nos caminhos que o pedido dela cita.
#[test]
fn the_interface_session_finds_the_request_the_tests_and_the_solution() {
    let toy = toy();
    let scan = scan_toy(&toy);
    let merge = scan.candidates().find(|candidate| candidate.id == "5").unwrap();
    let work = tempfile::tempdir().unwrap();
    runtime().block_on(draft::draft(&toy.suite, "app", &toy.generator.repos["app"], &toy.clone, merge, work.path())).unwrap();
    let case = Case::load(&toy.suite.dir.join("drafts").join("5"), &toy.suite).unwrap();
    let side = work.path().join("copia").join("_interface");
    interface::fill_side(&case, &side).unwrap();
    let prompt = interface::prompt();
    for (cited, file) in [("_interface/prompt.md", "prompt.md"), ("_interface/solution.patch", "solution.patch"), ("_interface/tests/", "tests/tests/test_soma.sh")] {
        assert!(prompt.contains(cited), "o pedido não cita {cited}");
        assert!(side.join(file).is_file(), "falta {file}");
    }
    assert_eq!(std::fs::read_to_string(side.join("prompt.md")).unwrap(), std::fs::read_to_string(case.dir.join("prompt.md")).unwrap());
}

/// Repositório em que o arquivo de teste antigo passa a ler o que a tarefa cria: na partida ele não carrega (erro de
/// coleta) e o teste que já existia some junto. `solution_tests` vem depois da linha que carrega.
fn collection_error_toy(solution_tests: &str) -> (Toy, String, DraftInfo) {
    let root = tempfile::tempdir().unwrap();
    let clone = root.path().join("app");
    std::fs::create_dir_all(&clone).unwrap();
    git(&clone, &["init", "-q"]);
    write(&clone, &[("tests/run.sh", RUN), ("tests/lib.sh", LIB), ("soma.txt", "certo\n"), ("tests/test_conta.sh", SOMA_TEST)]);
    commit(&clone, "base");
    let loads = "[ -f desconto.txt ] || { emit test_conta.sh 1; return 0; }\n";
    write(&clone, &[("desconto.txt", "certo\n"), ("tests/test_conta.sh", &format!("{loads}{solution_tests}"))]);
    commit(&clone, "Desconto (#9)");
    let suite_dir = root.path().join("suite");
    write(&suite_dir, &[
        ("suite.toml", "format = 1\nname = \"toy\"\n[repos.app]\n"),
        (
            "generator.toml",
            concat!(
                "format = 1\n[repos.app]\nhelpers = [\"tests/lib.sh\"]\nid_pattern = \"\\\\(#(\\\\d+)\\\\)\"\n",
                "[[repos.app.grade]]\ntests = [\"tests/test_*.sh\"]\ncommand = \"sh tests/run.sh {junit} {tests}\"\n",
            ),
        ),
    ]);
    let suite = super::config::suite_at(&suite_dir).unwrap();
    let generator = Generator::load(&suite).unwrap();
    let toy = Toy { _root: root, clone, suite, generator };
    let scan = scan_toy(&toy);
    let candidate = scan.candidates().find(|candidate| candidate.id == "9").unwrap();
    let work = tempfile::tempdir().unwrap();
    let (id, info) = runtime().block_on(draft::draft(&toy.suite, "app", &toy.generator.repos["app"], &toy.clone, candidate, work.path())).unwrap();
    (toy, id, info)
}

/// O teste antigo que sumiu com o erro de coleta vai para os já passando, não para os novos.
#[test]
fn an_old_test_lost_to_a_collection_error_is_not_new() {
    let desconto = "[ \"$(cat desconto.txt)\" = certo ]; emit test_desconto $?\n";
    let (toy, id, info) = collection_error_toy(&format!("{SOMA_TEST}{desconto}"));
    let case = Case::load(&toy.suite.dir.join("drafts").join(id), &toy.suite).unwrap();
    assert_eq!(case.tests.new, ["tests.toy::test_desconto"]);
    assert_eq!(case.tests.passing, ["tests.toy::test_soma"]);
    assert!(info.warnings.iter().any(|warning| warning.contains("tests.toy::test_soma")), "{:?}", info.warnings);
}

/// A tarefa só mudou o que o teste antigo confere: sem outro novo, ele fica como novo para o caso ter nota.
#[test]
fn an_old_test_whose_check_changed_stays_new_when_it_is_the_only_one() {
    let (toy, id, info) = collection_error_toy("[ \"$(cat desconto.txt)\" = certo ]; emit test_soma $?\n");
    let case = Case::load(&toy.suite.dir.join("drafts").join(id), &toy.suite).unwrap();
    assert_eq!(case.tests.new, ["tests.toy::test_soma"]);
    assert!(case.tests.passing.is_empty(), "{:?}", case.tests.passing);
    assert!(info.warnings.iter().any(|warning| warning.contains("ficaram como novos")), "{:?}", info.warnings);
}
