//! Aba Casos: os casos de uma suíte com a última nota de cada competidor, os testes que todos erraram na última rodada
//! (o problema costuma ser do caso) e os avisos do gerador. Manter fica em `~/.hangar/bench/review.json`, fora da suíte;
//! tirar um teste muda o `case.toml` da suíte, com cópia do original ao lado e uma linha no `review.log` do caso.
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::grade::{self, Lists};
use crate::record;
use crate::service::Phase;
use crate::suite::Suite;
use crate::view::{self, Loaded};

const REVIEW_FILE: &str = "review.json";
const CASE_LOG: &str = "review.log";
/// Texto de cada arquivo mostrado em "Ver teste e pedido".
const SHOWN_BYTES: usize = 64 * 1024;

/// O instante da ação, dado por quem chama: a rota usa o relógio, o teste uma hora fixa.
pub type Now = chrono::DateTime<chrono::Utc>;

/// Um teste que todos erraram e que a pessoa decidiu manter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Kept {
    suite: String,
    case: String,
    test: String,
    ts: f64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ReviewFile {
    #[serde(default)]
    kept: Vec<Kept>,
}

/// Falha das ações da revisão.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReviewError {
    Missing(String),
    /// Tirar o teste deixaria o caso sem teste que dá nota.
    LastTest,
    Io(String),
}

/// Corpo de `POST suites/cases/keep` e `POST suites/cases/drop-test`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequest {
    pub suite: PathBuf,
    pub case: String,
    pub test: String,
    /// Por que tirar; sem ele, o motivo da revisão (todos erraram).
    #[serde(default)]
    pub reason: Option<String>,
}

pub(crate) struct Reviews {
    path: PathBuf,
    lock: Mutex<()>,
}

fn suite_key(suite: &Suite) -> String {
    suite.dir.to_string_lossy().into_owned()
}

impl Reviews {
    pub(crate) fn new(root: &Path) -> Self {
        Self { path: root.join(REVIEW_FILE), lock: Mutex::new(()) }
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn read(&self) -> ReviewFile {
        let Ok(text) = std::fs::read_to_string(&self.path) else { return ReviewFile::default() };
        serde_json::from_str(&text).unwrap_or_else(|error| {
            eprintln!("hangar-server bench: {}: {error}; os testes mantidos voltam à revisão", self.path.display());
            ReviewFile::default()
        })
    }

    fn kept(&self, suite: &Suite) -> Vec<(String, String)> {
        let key = suite_key(suite);
        self.read().kept.into_iter().filter(|kept| kept.suite == key).map(|kept| (kept.case, kept.test)).collect()
    }

    /// Manter: o teste sai da revisão desta suíte; a suíte não muda.
    pub(crate) fn keep(&self, suite: &Suite, case: &str, test: &str, now: Now) -> Result<(), ReviewError> {
        let _guard = self.guard();
        let mut file = self.read();
        let key = suite_key(suite);
        if !file.kept.iter().any(|kept| kept.suite == key && kept.case == case && kept.test == test) {
            file.kept.push(Kept { suite: key, case: case.to_owned(), test: test.to_owned(), ts: now.timestamp() as f64 });
        }
        let bytes = serde_json::to_vec_pretty(&file).map_err(|error| ReviewError::Io(error.to_string()))?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| ReviewError::Io(format!("{}: {error}", parent.display())))?;
        }
        hangar_core::fs::atomic_write(&self.path, &bytes).map_err(|error| ReviewError::Io(format!("{}: {error}", self.path.display())))
    }

    /// Tira o teste do `case.toml` do caso, com cópia do original ao lado e linha no registro do caso.
    pub(crate) fn drop_test(&self, suite: &Suite, case: &str, test: &str, reason: &str, now: Now) -> Result<Value, ReviewError> {
        let _guard = self.guard();
        let row = find_row(suite, case).ok_or_else(|| ReviewError::Missing(format!("caso {case} não está na suíte")))?;
        let file = row.dir.join("case.toml");
        let (new, passing) = row.lists();
        let removed = |list: &[String]| -> Vec<String> {
            // O id exato vence a família que o cobre.
            let exact: Vec<String> = list.iter().filter(|entry| *entry == test).cloned().collect();
            if exact.is_empty() { list.iter().filter(|entry| grade::entry_matches(entry, test)).cloned().collect() } else { exact }
        };
        let (from_new, from_passing) = (removed(&new), removed(&passing));
        if from_new.is_empty() && from_passing.is_empty() {
            return Err(ReviewError::Missing(format!("o teste {test} não está nas listas do caso {case}")));
        }
        let keep = |list: Vec<String>, out: &[String]| list.into_iter().filter(|entry| !out.contains(entry)).collect::<Vec<_>>();
        let lists = Lists { new: keep(new, &from_new), passing: keep(passing, &from_passing), broken_with_solution: Vec::new() };
        if lists.new.is_empty() {
            return Err(ReviewError::LastTest);
        }
        let io = |path: &Path, error: &dyn std::fmt::Display| ReviewError::Io(format!("{}: {error}", path.display()));
        let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
        let mut backup = row.dir.join(format!("case.toml.{stamp}.bak"));
        let mut n = 1;
        while backup.exists() {
            n += 1;
            backup = row.dir.join(format!("case.toml.{stamp}-{n}.bak"));
        }
        std::fs::copy(&file, &backup).map_err(|error| io(&backup, &error))?;
        crate::cli::write_lists(&file, &lists).map_err(|error| io(&file, &error))?;
        let entries: Vec<String> = from_new.iter().chain(&from_passing).cloned().collect();
        let list = if from_new.is_empty() { "passing" } else { "new" };
        let line = format!("{}\ttirado {} de tests.{list}\t{reason}\n", now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true), entries.join(", "));
        let log = row.dir.join(CASE_LOG);
        let appended = std::fs::OpenOptions::new().create(true).append(true).open(&log).and_then(|mut out| out.write_all(line.as_bytes()));
        if let Err(error) = appended {
            // Sem a linha no registro, a edição volta: repetir a ação depois acha o teste de novo.
            let restored = std::fs::copy(&backup, &file).map(|_| ()).and_then(|()| std::fs::remove_file(&backup));
            return Err(match restored {
                Ok(()) => io(&log, &error),
                Err(restore) => ReviewError::Io(format!("{}: {error}; o case.toml não voltou ({restore}), o original está em {}", log.display(), backup.display())),
            });
        }
        Ok(json!({"case": case, "removed": entries, "list": list, "backup": backup, "log": log}))
    }
}

/// A rodada ainda pode dar nota com as listas de agora: anda, para, ou parou com execução sem registro que o Continuar
/// refaria. Tirar um teste no meio deixaria a mesma rodada com notas de listas diferentes.
pub(crate) fn unfinished(run: &view::RunSummary) -> bool {
    run.state.is_active() || (matches!(run.state, Phase::Interrupted | Phase::Stopped) && run.done < run.total)
}

/// Um caso da suíte, aprovado (`cases/`) ou rascunho do gerador (`drafts/`), lido sem as conferências do formato:
/// um caso quebrado ainda aparece na lista.
struct Row {
    id: String,
    dir: PathBuf,
    approved: bool,
    table: Option<toml::Table>,
}

impl Row {
    fn field(&self, key: &str) -> Option<String> {
        self.table.as_ref()?.get(key)?.as_str().map(str::to_owned)
    }

    fn lists(&self) -> (Vec<String>, Vec<String>) {
        let list = |key: &str| -> Vec<String> {
            let items = self.table.as_ref().and_then(|table| table.get("tests")).and_then(|tests| tests.get(key)).and_then(toml::Value::as_array);
            items.into_iter().flatten().filter_map(|item| item.as_str().map(str::to_owned)).collect()
        };
        (list("new"), list("passing"))
    }

    fn covers(&self, test: &str) -> bool {
        let (new, passing) = self.lists();
        new.iter().chain(&passing).any(|entry| grade::entry_matches(entry, test))
    }

    fn title(&self) -> Option<String> {
        std::fs::read_to_string(self.dir.join("prompt.md")).ok().as_deref().and_then(view::title)
    }
}

fn rows(suite: &Suite) -> Vec<Row> {
    let mut out = Vec::new();
    for (folder, approved) in [("cases", true), ("drafts", false)] {
        let Ok(entries) = std::fs::read_dir(suite.dir.join(folder)) else { continue };
        let mut found: Vec<Row> = entries
            .flatten()
            .filter(|entry| entry.path().is_dir() && !entry.file_name().to_string_lossy().starts_with('.'))
            .map(|entry| {
                let dir = entry.path();
                let table = std::fs::read_to_string(dir.join("case.toml")).ok().and_then(|text| text.parse::<toml::Table>().ok());
                Row { id: entry.file_name().to_string_lossy().into_owned(), dir, approved, table }
            })
            .collect();
        found.sort_by(|a, b| a.id.cmp(&b.id));
        out.extend(found);
    }
    out
}

fn find_row(suite: &Suite, case: &str) -> Option<Row> {
    if !view::safe_id(case) {
        return None;
    }
    rows(suite).into_iter().find(|row| row.id == case)
}

/// A nota média de cada competidor no caso, na rodada; a prova final escondida não mostra caso a caso.
fn scores(loaded: Option<&Loaded>, case: &str) -> BTreeMap<String, Option<f64>> {
    let Some(loaded) = loaded else { return BTreeMap::new() };
    let hidden = loaded.hidden.contains(case);
    loaded
        .summary
        .competitors
        .iter()
        .map(|competitor| {
            let pcts: Vec<f64> = loaded
                .records
                .values()
                .filter(|exec| !hidden && exec.case == case && exec.competitor.id == competitor.id && record::graded(&exec.status))
                .filter_map(|exec| exec.score.map(|score| score.0))
                .collect();
            let mean = (!pcts.is_empty()).then(|| pcts.iter().sum::<f64>() / pcts.len() as f64);
            (competitor.id.clone(), mean)
        })
        .collect()
}

/// `GET suites/cases`: `latest` é a rodada mais nova da suíte; `clones`, o clone de cada repositório que ela usou.
pub(crate) fn listing(suite: &Suite, latest: Option<&Loaded>, reviews: &Reviews, clones: &BTreeMap<String, PathBuf>) -> Value {
    let rows = rows(suite);
    let in_run = |case: &str| latest.is_some_and(|loaded| loaded.summary.cases.iter().any(|known| known == case));
    let cases: Vec<Value> = rows
        .iter()
        .map(|row| {
            let record_category = latest.and_then(|loaded| loaded.records.values().find(|exec| exec.case == row.id).and_then(|exec| exec.category.clone()));
            let (new, _) = row.lists();
            json!({
                "id": row.id, "title": row.title(), "repo": row.field("repo"), "category": record_category.or_else(|| row.field("category")),
                "new_tests": new.len(), "state": if row.approved { "approved" } else { "draft" },
                "scores": if in_run(&row.id) { json!(scores(latest, &row.id)) } else { json!({}) },
                "hidden": latest.is_some_and(|loaded| loaded.hidden.contains(&row.id)),
            })
        })
        .collect();
    let kept = reviews.kept(suite);
    let mut review = Vec::new();
    if let Some(loaded) = latest {
        for suspect in &loaded.report.suspect_tests {
            let Some(row) = rows.iter().find(|row| row.id == suspect.case) else { continue };
            let failed_by: Vec<&str> = loaded
                .summary
                .competitors
                .iter()
                .filter(|competitor| loaded.records.values().any(|exec| exec.case == row.id && exec.competitor.id == competitor.id && record::graded(&exec.status)))
                .map(|competitor| competitor.name.as_str())
                .collect();
            for test in &suspect.tests {
                // Mantido pela pessoa, ou já tirado do caso depois da rodada.
                if kept.iter().any(|(case, kept)| *case == row.id && kept == test) || !row.covers(test) {
                    continue;
                }
                review.push(json!({
                    "case": row.id, "test": test, "title": row.title(), "repo": row.field("repo"), "category": row.field("category"),
                    "failed_by": failed_by, "run_id": loaded.summary.run_id,
                }));
            }
        }
    }
    let generator: Vec<Value> = rows
        .iter()
        .filter(|row| !row.approved)
        .filter_map(|row| {
            let warnings = crate::generate::write::draft_warnings(&row.dir)?;
            (!warnings.is_empty()).then(|| json!({"case": row.id, "warnings": warnings}))
        })
        .collect();
    let run = latest.map(|loaded| json!({"run_id": loaded.summary.run_id, "created_ts": loaded.summary.created_ts}));
    json!({
        "suite": {"path": suite.dir, "name": suite.name},
        "repos": suite.repos.keys().collect::<Vec<_>>(),
        "clones": clones,
        "run": run,
        "competitors": latest.map(|loaded| json!(loaded.summary.competitors)).unwrap_or_else(|| json!([])),
        "cases": cases,
        "review": review,
        "generator": generator,
    })
}

/// O começo do arquivo em texto, e se ele foi cortado.
fn shown(path: &Path) -> (String, bool) {
    let bytes = std::fs::read(path).unwrap_or_default();
    let truncated = bytes.len() > SHOWN_BYTES;
    (String::from_utf8_lossy(&bytes[..bytes.len().min(SHOWN_BYTES)]).into_owned(), truncated)
}

/// Arquivos sob `dir`, relativos a ela e em ordem.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        for entry in std::fs::read_dir(dir.join(&relative)).into_iter().flatten().flatten() {
            let path = relative.join(entry.file_name());
            if entry.path().is_dir() { pending.push(path) } else { out.push(path) }
        }
    }
    out.sort();
    out
}

/// `GET suites/case`: o pedido que o agente recebe e os testes escondidos, para "Ver teste e pedido".
pub(crate) fn case_detail(suite: &Suite, case: &str) -> Result<Value, ReviewError> {
    let row = find_row(suite, case).ok_or_else(|| ReviewError::Missing(format!("caso {case} não está na suíte")))?;
    let (prompt, _) = shown(&row.dir.join("prompt.md"));
    let interface = row.dir.join("interface.md");
    let interface = interface.is_file().then(|| shown(&interface).0);
    let hidden_dir = row.dir.join("hidden");
    let hidden: Vec<Value> = files_under(&hidden_dir)
        .into_iter()
        .map(|path| {
            let (text, truncated) = shown(&hidden_dir.join(&path));
            json!({"path": path.to_string_lossy().replace('\\', "/"), "text": text, "truncated": truncated})
        })
        .collect();
    let (new, passing) = row.lists();
    Ok(json!({"id": row.id, "state": if row.approved { "approved" } else { "draft" }, "prompt": prompt, "interface": interface,
        "hidden": hidden, "new": new, "passing": passing}))
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use serde_json::{Value, json};

    use crate::demo::DemoDriver;
    use crate::grade::tests::toy::sh;
    use crate::runner::tests::FAST;
    use crate::service::{Feed, Phase, Service, ServiceError, StartRequest};

    fn service(dir: &std::path::Path) -> Arc<Service> {
        let service = Service::build(dir.join("bench"), Some(dir.join("work")), FAST, false, Some(dir.join("pricing")), Duration::from_millis(50));
        service.bind(Arc::new(DemoDriver::with_pace(dir.join("transcripts"), Duration::from_millis(60))));
        Arc::new(service)
    }

    fn now() -> super::Now {
        chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap()
    }

    fn review(suite: &std::path::Path, case: &str, test: &str) -> crate::cases::ReviewRequest {
        serde_json::from_value(json!({"suite": suite, "case": case, "test": test})).unwrap()
    }

    fn tests_of(listing: &Value) -> Vec<(String, String)> {
        listing["review"].as_array().unwrap().iter().map(|item| (item["case"].as_str().unwrap().to_owned(), item["test"].as_str().unwrap().to_owned())).collect()
    }

    /// A rodada da demonstração termina com testes que os dois erraram (DEMO-3 t3 e t4, DEMO-5 t4); eles e o aviso do
    /// rascunho do gerador aparecem para revisar. Manter tira da revisão sem mudar a suíte; tirar o teste muda o
    /// `case.toml` com cópia do original e linha no registro do caso, e o último teste que dá nota não sai.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_cases_tab_lists_what_everyone_missed_and_keep_and_drop_act_on_it() {
        let dir = tempfile::tempdir().unwrap();
        let body = crate::demo::write_suite(&dir.path().join("demo")).unwrap();
        let suite = std::path::PathBuf::from(body["suite"].as_str().unwrap());
        let draft = suite.join("drafts").join("DEMO-9");
        std::fs::create_dir_all(&draft).unwrap();
        std::fs::write(draft.join("case.toml"), "format = 1\nid = \"DEMO-9\"\nrepo = \"loja\"\n[tests]\nnew = [\"loja.x::t1\"]\n").unwrap();
        std::fs::write(draft.join("prompt.md"), "# Rascunho de teste\n").unwrap();
        let info = format!("format = 1\ncommit = \"{}\"\nstart = \"{}\"\nsubject = \"s\"\ndate = 0\nnew = 1\npassing = 0\nwarnings = [\"o pedido conta a implementação\"]\n", "c".repeat(40), "d".repeat(40));
        std::fs::write(draft.join("draft.toml"), info).unwrap();

        let service = service(dir.path());
        let run_id = service.start(serde_json::from_value::<StartRequest>(body).unwrap()).await.unwrap();
        let mut feed = service.subscribe();
        let done = |feed: &Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && end.state == Phase::Done);
        tokio::time::timeout(Duration::from_secs(120), feed.wait_for(done)).await.expect("a demonstração terminou").unwrap();

        let listing = service.suite_cases(&suite).unwrap();
        let pair = |case: &str, test: &str| (case.to_owned(), test.to_owned());
        assert_eq!(tests_of(&listing), [pair("DEMO-3", "loja.demo_3::t3"), pair("DEMO-3", "loja.demo_3::t4"), pair("DEMO-5", "loja.demo_5::t4")], "{listing}");
        assert_eq!(listing["review"][0]["failed_by"], json!(["Agente A (demonstração)", "Agente B (demonstração)"]));
        assert_eq!((&listing["run"]["run_id"], &listing["clones"]["loja"]), (&json!(run_id), &json!(dir.path().join("demo").canonicalize().unwrap().join("repos").join("loja"))));
        let rows = listing["cases"].as_array().unwrap();
        assert_eq!(rows.len(), 7);
        assert_eq!((&rows[2]["id"], &rows[2]["title"], &rows[2]["new_tests"], &rows[2]["state"]), (&json!("DEMO-3"), &json!("Guardar o histórico de preços"), &json!(4), &json!("approved")));
        assert_eq!(rows[2]["scores"], json!({"demo-a": 50.0, "demo-b": 25.0}));
        assert_eq!((&rows[6]["id"], &rows[6]["state"], &rows[6]["scores"]), (&json!("DEMO-9"), &json!("draft"), &json!({})));
        assert_eq!(listing["generator"], json!([{"case": "DEMO-9", "warnings": ["o pedido conta a implementação"]}]));

        let original = std::fs::read_to_string(suite.join("cases").join("DEMO-3").join("case.toml")).unwrap();
        service.keep_test(&review(&suite, "DEMO-3", "loja.demo_3::t3"), now()).unwrap();
        assert_eq!(std::fs::read_to_string(suite.join("cases").join("DEMO-3").join("case.toml")).unwrap(), original, "manter não muda a suíte");
        assert!(dir.path().join("bench").join("review.json").is_file());
        assert_eq!(tests_of(&service.suite_cases(&suite).unwrap()).len(), 2, "o mantido sai da revisão");

        let case_dir = suite.join("cases").join("DEMO-5");
        let before = std::fs::read_to_string(case_dir.join("case.toml")).unwrap();
        let dropped = service.drop_test(&review(&suite, "DEMO-5", "loja.demo_5::t4"), now()).await.unwrap();
        assert_eq!((&dropped["removed"], &dropped["list"]), (&json!(["loja.demo_5::t4"]), &json!("new")));
        let (_, case) = crate::suite::load_case(&case_dir).unwrap();
        assert_eq!(case.tests.new, ["loja.demo_5::t1", "loja.demo_5::t2", "loja.demo_5::t3"]);
        assert_eq!(std::fs::read_to_string(dropped["backup"].as_str().unwrap()).unwrap(), before, "a cópia é o original");
        let log = std::fs::read_to_string(case_dir.join("review.log")).unwrap();
        assert!(log.starts_with("2027-01-15T08:00:00Z\ttirado loja.demo_5::t4 de tests.new") && log.contains(&format!("rodada {run_id}")), "{log}");
        assert!(dropped["backup"].as_str().unwrap().ends_with("case.toml.20270115T080000Z.bak"));
        assert_eq!(tests_of(&service.suite_cases(&suite).unwrap()), [pair("DEMO-3", "loja.demo_3::t4")], "o tirado sai da revisão");
        assert!(matches!(service.drop_test(&review(&suite, "DEMO-5", "loja.demo_5::t4"), now()).await, Err(ServiceError::Missing(_))));
        // Registro que não grava: a edição volta e repetir depois tira o teste.
        let toml_before = std::fs::read_to_string(case_dir.join("case.toml")).unwrap();
        let log_path = case_dir.join("review.log");
        let kept_log = case_dir.join("review.log.kept");
        std::fs::rename(&log_path, &kept_log).unwrap();
        std::fs::create_dir(&log_path).unwrap();
        let backups = || std::fs::read_dir(&case_dir).unwrap().flatten().filter(|entry| entry.file_name().to_string_lossy().ends_with(".bak")).count();
        let backups_before = backups();
        assert!(matches!(service.drop_test(&review(&suite, "DEMO-5", "loja.demo_5::t1"), now()).await, Err(ServiceError::Io(_))));
        assert_eq!(std::fs::read_to_string(case_dir.join("case.toml")).unwrap(), toml_before, "o case.toml voltou");
        assert_eq!(backups(), backups_before, "a cópia da tentativa que voltou sai");
        std::fs::remove_dir(&log_path).unwrap();
        std::fs::rename(&kept_log, &log_path).unwrap();
        for test in ["t1", "t2"] {
            service.drop_test(&review(&suite, "DEMO-5", &format!("loja.demo_5::{test}")), now()).await.unwrap();
        }
        assert_eq!(service.drop_test(&review(&suite, "DEMO-5", "loja.demo_5::t3"), now()).await, Err(ServiceError::LastTest));
        let detail = service.suite_case(&suite, "DEMO-3").unwrap();
        assert!(detail["prompt"].as_str().unwrap().starts_with("# Guardar o histórico de preços"));
        assert_eq!(detail["hidden"][0]["path"], "tests/check.sh");
        assert!(matches!(service.suite_case(&suite, "../x"), Err(ServiceError::Missing(_))));
    }

    /// Tirar um teste enquanto a última rodada da suíte ainda pode dar nota com ele deixaria a mesma rodada com notas
    /// de listas diferentes: andando, parando, ou interrompida e parada com execução sem registro, o Tirar recusa sem
    /// mexer no caso; com tudo registrado, tira.
    #[tokio::test(flavor = "multi_thread")]
    async fn dropping_a_test_waits_for_the_latest_run_of_the_suite() {
        let dir = tempfile::tempdir().unwrap();
        let body = crate::demo::write_suite(&dir.path().join("demo")).unwrap();
        let suite = std::path::PathBuf::from(body["suite"].as_str().unwrap());
        let service = service(dir.path());
        let run_id = service.start(serde_json::from_value::<StartRequest>(body).unwrap()).await.unwrap();
        let mut feed = service.subscribe();
        let done = |feed: &Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && end.state == Phase::Done);
        tokio::time::timeout(Duration::from_secs(120), feed.wait_for(done)).await.expect("a demonstração terminou").unwrap();

        let run_dir = dir.path().join("bench").join("runs").join(&run_id);
        let rewrite = |file: &str, change: &dyn Fn(&mut Value)| {
            let path = run_dir.join(file);
            let mut value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            change(&mut value);
            std::fs::write(&path, value.to_string()).unwrap();
        };
        let case_file = suite.join("cases").join("DEMO-5").join("case.toml");
        let before = std::fs::read_to_string(&case_file).unwrap();
        let request = review(&suite, "DEMO-5", "loja.demo_5::t4");
        let refused = |phase: &str| {
            rewrite("service.json", &|state: &mut Value| state["state"] = json!(phase));
            service.drop_test(&request, now())
        };
        for phase in ["running", "stopping"] {
            assert_eq!(refused(phase).await, Err(ServiceError::RunUnfinished { run_id: run_id.clone() }), "{phase}");
        }
        // Repetir duas vezes planeja execuções que nenhum registro cobre.
        rewrite("run.json", &|run: &mut Value| run["repeat"] = json!(2));
        for phase in ["interrupted", "stopped"] {
            assert_eq!(refused(phase).await, Err(ServiceError::RunUnfinished { run_id: run_id.clone() }), "{phase} com execução sem registro");
        }
        assert_eq!(std::fs::read_to_string(&case_file).unwrap(), before, "a recusa não mexe no caso");
        // Uma rodada mais nova terminada não libera a de antes, que o Continuar ainda refaz.
        let newer_id = format!("{run_id}-nova");
        let newer = dir.path().join("bench").join("runs").join(&newer_id);
        sh(dir.path(), &format!("cp -R '{}' '{}'", run_dir.display(), newer.display()));
        let mut newer_run: Value = serde_json::from_str(&std::fs::read_to_string(newer.join("run.json")).unwrap()).unwrap();
        newer_run["run_id"] = json!(newer_id);
        newer_run["created_ts"] = json!(newer_run["created_ts"].as_f64().unwrap() + 1.0);
        newer_run["repeat"] = json!(1);
        std::fs::write(newer.join("run.json"), newer_run.to_string()).unwrap();
        let mut newer_state: Value = serde_json::from_str(&std::fs::read_to_string(newer.join("service.json")).unwrap()).unwrap();
        newer_state["state"] = json!("done");
        std::fs::write(newer.join("service.json"), newer_state.to_string()).unwrap();
        assert_eq!(refused("stopped").await, Err(ServiceError::RunUnfinished { run_id: run_id.clone() }), "a rodada antiga parada no meio segura o caso");
        std::fs::remove_dir_all(&newer).unwrap();
        rewrite("run.json", &|run: &mut Value| run["repeat"] = json!(1));
        let dropped = refused("interrupted").await.unwrap();
        assert_eq!(dropped["removed"], json!(["loja.demo_5::t4"]), "interrompida com tudo registrado não segura o caso");
    }

    const CHECK: &str = r#"{
  echo '<testsuites><testsuite name="toy">'
  if [ "$(cat soma.txt)" = certo ]; then echo '<testcase classname="tests.toy" name="test_soma"/>'; else echo '<testcase classname="tests.toy" name="test_soma"><failure message="x"/></testcase>'; fi
  echo '<testcase classname="tests.toy" name="test_velho"/>'
  echo '</testsuite></testsuites>'
} > "$1"
"#;

    /// Um clone com a partida e a solução (que traz o teste) e uma suíte com o comando de nota no `generator.toml`.
    fn written_case(root: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf, String) {
        let clone = root.join("clone");
        std::fs::create_dir_all(clone.join("tests")).unwrap();
        std::fs::write(clone.join("soma.txt"), "errado\n").unwrap();
        sh(&clone, "git init -q && git add -A && git commit -q -m partida");
        let base = sh(&clone, "git rev-parse HEAD");
        std::fs::write(clone.join("tests").join("check.sh"), CHECK).unwrap();
        sh(&clone, "echo certo > soma.txt && git add -A && git commit -q -m solucao");
        let suite = root.join("suite");
        std::fs::create_dir_all(&suite).unwrap();
        std::fs::write(suite.join("suite.toml"), "format = 1\nname = \"escrita\"\n[repos.toy]\n").unwrap();
        std::fs::write(suite.join("generator.toml"), "format = 1\n[repos.toy]\n[[repos.toy.grade]]\ntests = [\"tests/*.sh\"]\ncommand = \"sh {tests} {junit}\"\ncategory = \"back\"\n").unwrap();
        (suite, clone, base)
    }

    /// O caso escrito na tela: a conferência roda numa tarefa do servidor, outra instância na mesma pasta relê o estado,
    /// a queda no meio vira `interrupted` na subida, e só o caso conferido vai para a suíte.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_written_case_is_checked_in_a_server_task_and_saved_only_after_passing() {
        let dir = tempfile::tempdir().unwrap();
        let (suite, clone, base) = written_case(dir.path());
        let request = json!({"suite": suite, "repo": "toy", "clone": clone, "base_commit": &base[..7], "prompt": "# Soma\n\nCorrija a soma.",
            "tests": ["tests/check.sh"], "solution_commit": "HEAD", "id": "SOMA-1"});
        let first = service(dir.path());
        assert!(matches!(first.save_case("chk-nada"), Err(ServiceError::Missing(_))));
        let mut ended = first.check_ended();
        let check_id = first.start_check(serde_json::from_value(request.clone()).unwrap()).await.unwrap();
        let other = service(dir.path());
        let seen = other.check(Some(&check_id)).unwrap();
        assert!(matches!(seen["state"].as_str(), Some("running" | "passed")), "{seen}");
        assert_eq!((&seen["case_id"], &seen["grade_command"]), (&json!("SOMA-1"), &json!("sh tests/check.sh {junit}")));
        tokio::time::timeout(Duration::from_secs(120), ended.wait_for(|id| id.as_deref() == Some(check_id.as_str()))).await.expect("a conferência terminou").unwrap();

        let done = other.check(None).unwrap();
        assert_eq!((&done["check_id"], &done["state"], &done["error"]), (&json!(check_id), &json!("passed"), &Value::Null), "{done}");
        assert_eq!((&done["result"]["new"], &done["result"]["passing"]), (&json!(["tests.toy::test_soma"]), &json!(["tests.toy::test_velho"])));
        assert_eq!((&done["base_sha"], &done["category"]), (&json!(base), &json!("back")));

        // A queda entre publicar o caso e gravar `saved`: a repetição reconhece o caso igual, e só ele.
        let staged = dir.path().join("bench").join("case-checks").join(&check_id).join("case").join("SOMA-1");
        let published = suite.join("cases").join("SOMA-1");
        std::fs::create_dir_all(suite.join("cases")).unwrap();
        sh(dir.path(), &format!("cp -R '{}' '{}'", staged.display(), published.display()));
        std::fs::write(published.join("prompt.md"), "outro pedido\n").unwrap();
        assert!(matches!(other.save_case(&check_id), Err(ServiceError::CaseExists(_))), "caso diferente no lugar não é substituído");
        std::fs::copy(staged.join("prompt.md"), published.join("prompt.md")).unwrap();
        let saved = other.save_case(&check_id).unwrap();
        assert!(!staged.exists(), "a montagem sai depois do saved gravado");
        let target = suite.canonicalize().unwrap().join("cases").join("SOMA-1");
        assert_eq!((&saved["state"], &saved["saved_path"]), (&json!("saved"), &json!(target)));
        let (_, case) = crate::suite::load_case(&target).unwrap();
        assert_eq!((case.commit.as_str(), case.tests.new.as_slice(), case.hidden.len()), (base.as_str(), ["tests.toy::test_soma".to_owned()].as_slice(), 1));
        assert_eq!(std::fs::read_to_string(target.join("prompt.md")).unwrap(), "# Soma\n\nCorrija a soma.\n");
        assert_eq!(first.save_case(&check_id).unwrap(), saved, "o segundo clique devolve o mesmo caso");
        let again = first.start_check(serde_json::from_value(request.clone()).unwrap()).await.unwrap_err();
        assert!(matches!(&again, ServiceError::Invalid(message) if message.contains("já existe")), "{again:?}");

        let mut stale: crate::generate::write::CheckState = serde_json::from_value(done).unwrap();
        stale.check_id = "chk-caiu".into();
        stale.state = crate::generate::write::CheckPhase::Running;
        stale.started_ts += 1.0;
        crate::generate::write::write_state(&dir.path().join("bench"), &stale).unwrap();
        assert_eq!(other.check(Some("chk-caiu")).unwrap()["state"], "running", "sem a subida, ninguém sabe que caiu");
        let rebooted = service(dir.path());
        rebooted.boot().await;
        assert_eq!(rebooted.check(None).unwrap()["state"], "interrupted");
        assert!(matches!(rebooted.save_case("chk-caiu"), Err(ServiceError::NotChecked(_))));

        // Sem id, ele sai do SHA da solução, não do nome `HEAD` que a pessoa escreveu.
        let mut unnamed = request;
        unnamed.as_object_mut().unwrap().remove("id");
        let named_by_sha = first.start_check(serde_json::from_value(unnamed).unwrap()).await.unwrap();
        tokio::time::timeout(Duration::from_secs(120), ended.wait_for(|id| id.as_deref() == Some(named_by_sha.as_str()))).await.expect("a conferência terminou").unwrap();
        let solution = sh(&clone, "git rev-parse HEAD");
        assert_eq!(first.check(Some(&named_by_sha)).unwrap()["case_id"], json!(format!("case-{}", &solution[..7])));
    }
}
