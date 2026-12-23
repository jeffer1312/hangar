//! Demonstração sem gastar: uma suíte de brinquedo com dados inventados e um driver que simula as sessões (alguns
//! segundos de "trabalho", arquivos gravados na cópia, transcript com uso). O servidor só a usa com a feature
//! `bench-demo`.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::driver::{Closed, Driver, DriverError, Opened, Row};
use crate::duel::{asks, page};

/// Casos da suíte: id, categoria, título e quantos dos quatro testes novos cada competidor resolve (`None`: a sessão
/// cai sem nota).
const CASES: [(&str, &str, &str, [Option<u32>; 3]); 6] = [
    ("DEMO-1", "back", "Somar o frete no total do pedido", [Some(4), Some(4), Some(3)]),
    ("DEMO-2", "back", "Recusar cupom vencido", [Some(3), Some(4), Some(2)]),
    ("DEMO-3", "back", "Guardar o histórico de preços", [Some(2), Some(1), Some(2)]),
    ("DEMO-4", "front", "Mostrar o estoque na vitrine", [Some(4), Some(2), Some(3)]),
    ("DEMO-5", "front", "Filtro de categorias no catálogo", [Some(3), Some(1), Some(1)]),
    ("DEMO-6", "front", "Botão de favoritar produto", [Some(4), None, Some(2)]),
];

/// Competidores: id, nome e o modelo do transcript (preço da tabela embutida).
const COMPETITORS: [(&str, &str, &str); 3] = [
    ("demo-a", "Agente A (demonstração)", "claude-opus-5-5"),
    ("demo-b", "Agente B (demonstração)", "claude-sonnet-4-5"),
    (NOT_STARTING, "Agente C (demonstração)", "claude-sonnet-4-5"),
];

/// O que não inicia: recusa as duas primeiras aberturas, o que o pausa, e depois do Tentar de novo funciona.
const NOT_STARTING: &str = "demo-c";
const REFUSALS: u32 = 2;

const NEW_TESTS: u32 = 4;

/// Os quatro do duelo de layout; nele todos iniciam.
const DUEL_COMPETITORS: [(&str, &str, &str); 4] = [COMPETITORS[0], COMPETITORS[1], COMPETITORS[2], ("demo-d", "Agente D (demonstração)", "claude-opus-5-5")];
const DUEL_FILE: &str = "duel-competitors.toml";

/// A página que não vem, para a votação ter um lado a menos: o pedido e o agente.
const UNDELIVERED: (&str, &str) = ("duel-sales", "demo-b");

/// O visual de cada agente no duelo: fundo, texto, destaque, canto e colunas.
const LOOKS: [(&str, &str, &str, u32, u32); 4] =
    [("#f7f3ea", "#23201a", "#b4532a", 4, 3), ("#10141c", "#e8ecf4", "#5b9dff", 18, 2), ("#ffffff", "#101010", "#0a7a4b", 0, 4), ("#f3eefc", "#2a1f45", "#7a3ff2", 28, 1)];

struct Session {
    cwd: PathBuf,
    opened: Instant,
    delay: Duration,
    solved: Option<u32>,
    case_index: usize,
    jsonl: String,
    done: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Page,
    Text,
}

pub(crate) struct DemoDriver {
    sessions: Mutex<BTreeMap<String, Session>>,
    transcripts: PathBuf,
    pace: Duration,
    /// Aberturas que ainda vão ser recusadas.
    refusals: Mutex<u32>,
    /// Como cada sessão de pedido livre responde.
    answers: Mutex<BTreeMap<String, Answer>>,
}

impl DemoDriver {
    pub(crate) fn new(transcripts: PathBuf) -> Self {
        // A prova manual da tela precisa de tempo para sair, fechar o app e voltar com a rodada andando.
        let pace = std::env::var("HANGAR_BENCH_DEMO_PACE_MS").ok().and_then(|ms| ms.parse().ok()).map_or(Duration::from_secs(2), Duration::from_millis);
        Self::with_pace(transcripts, pace)
    }

    pub(crate) fn with_pace(transcripts: PathBuf, pace: Duration) -> Self {
        Self { sessions: Mutex::new(BTreeMap::new()), transcripts, pace, refusals: Mutex::new(REFUSALS), answers: Mutex::default() }
    }

    fn answers(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Answer>> {
        self.answers.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Session>> {
        self.sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// O caso e o competidor pela pasta da execução (`<rodada>/<caso>__<competidor>[__r<k>]/agent`).
fn names_of(cwd: &Path) -> (String, String) {
    let exec = cwd.parent().and_then(Path::file_name).map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let mut parts = exec.split("__").map(str::to_owned);
    (parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
}

fn exec_of(case: &str, competitor: &str) -> (usize, usize) {
    let case_index = CASES.iter().position(|entry| entry.0 == case).unwrap_or(0);
    let competitor_index = COMPETITORS.iter().position(|entry| entry.0 == competitor).unwrap_or(0);
    (case_index, competitor_index)
}

/// O lado do agente no duelo; o de fora da lista ganha um pelo id.
fn duel_side(competitor: &str) -> usize {
    let known = DUEL_COMPETITORS.iter().position(|entry| entry.0 == competitor);
    known.unwrap_or_else(|| competitor.bytes().map(usize::from).sum::<usize>() % LOOKS.len())
}

/// A resposta em texto da demonstração, uma por agente.
fn told(side: usize) -> String {
    let tone = ["direto", "acolhedor", "detalhado", "bem-humorado"][side % 4];
    format!("## Uma sugestão em tom {tone}\n\nResposta inventada da demonstração, para comparar com as outras.\n\n- Primeiro ponto\n- Segundo ponto\n- **Terceiro ponto**, com destaque\n")
}

/// O `index.html` que a sessão entrega no fim; nulo na rodada de testes e no lado que não entrega.
fn delivered(cwd: &Path) -> Option<String> {
    let (ask, competitor) = names_of(cwd);
    let delivers = ask.starts_with("duel-") && (ask.as_str(), competitor.as_str()) != UNDELIVERED;
    delivers.then(|| duel_page(&ask, duel_side(&competitor)))
}

/// Uma página simples que não diz quem a fez; o botão conta os toques no `localStorage`, que a votação substitui.
fn duel_page(ask: &str, look: usize) -> String {
    let title = asks::ready().iter().find(|ready| ready.id == ask).map_or("Pedido escrito por você", |ready| ready.title.as_str());
    let (paper, ink, accent, corner, columns) = LOOKS[look];
    let cards: String = (1..=6).map(|n| format!("<article><h2>Bloco {n}</h2><p>Conteúdo inventado da demonstração.</p></article>")).collect();
    format!(
        r#"<!doctype html>
<html lang="pt-BR">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
body {{ margin: 0; padding: 24px; background: {paper}; color: {ink}; font: 16px/1.5 system-ui, sans-serif; }}
main {{ display: grid; gap: 16px; grid-template-columns: repeat({columns}, minmax(0, 1fr)); }}
article {{ border: 1px solid {accent}; border-radius: {corner}px; padding: 16px; }}
button {{ margin: 0 0 24px; min-height: 44px; padding: 0 20px; border: 0; border-radius: {corner}px; background: {accent}; color: {paper}; font: inherit; }}
@media (max-width: 720px) {{ main {{ grid-template-columns: 1fr; }} }}
</style>
</head>
<body>
<h1>{title}</h1>
<button type="button">Toques: <span>0</span></button>
<main>{cards}</main>
<script>
const count = document.querySelector("span");
count.textContent = localStorage.getItem("toques") ?? 0;
document.querySelector("button").addEventListener("click", () => {{
  localStorage.setItem("toques", Number(count.textContent) + 1);
  count.textContent = localStorage.getItem("toques");
}});
</script>
</body>
</html>
"#
    )
}

fn transcript(path: &Path, model: &str, solved: u32) -> std::io::Result<()> {
    let output = 1500 + 900 * i64::from(solved);
    let line = json!({"type": "assistant", "timestamp": "2026-12-17T12:00:00.000Z", "requestId": "demo", "message": {
        "id": "demo-1", "model": model, "role": "assistant", "content": [{"type": "tool_use", "name": "Bash", "input": {"command": "ls"}}],
        "usage": {"input_tokens": 40, "cache_read_input_tokens": 60_000, "cache_creation_input_tokens": 8_000, "output_tokens": output}}});
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, format!("{line}\n"))
}

impl Driver for DemoDriver {
    async fn open(&self, body: Value) -> Result<Opened, DriverError> {
        let name = body["name"].as_str().unwrap_or_default().to_owned();
        let cwd = PathBuf::from(body["cwd"].as_str().unwrap_or_default());
        let (case, competitor) = names_of(&cwd);
        let duel = case.starts_with("duel-");
        let (case_index, competitor_index) = exec_of(&case, &competitor);
        if !duel && COMPETITORS[competitor_index].0 == NOT_STARTING {
            let mut left = self.refusals.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if *left > 0 {
                *left -= 1;
                return Err(DriverError::Refused { status: 409, code: None, message: "a conta deste agente está sem login".to_owned() });
            }
        }
        let steps = |turn: usize| u32::try_from(turn % 3 + 1).unwrap_or(1);
        let (model, solved, steps) = if duel {
            let side = duel_side(&competitor);
            (DUEL_COMPETITORS[side].2, Some(0), steps(side))
        } else {
            (COMPETITORS[competitor_index].2, CASES[case_index].3[competitor_index], steps(case_index + competitor_index))
        };
        let jsonl = self.transcripts.join(format!("{name}.jsonl"));
        transcript(&jsonl, model, solved.unwrap_or(1)).map_err(|error| DriverError::Unknown(error.to_string()))?;
        let jsonl = jsonl.to_string_lossy().into_owned();
        // Só o enunciado do pedido livre fala do arquivo da resposta; os agentes alternam entre página e texto.
        if body["initial_prompt"].as_str().is_some_and(|prompt| prompt.contains(page::ANSWER)) {
            self.answers().insert(name.clone(), if duel_side(&competitor) % 2 == 0 { Answer::Page } else { Answer::Text });
        }
        self.sessions().insert(
            name.clone(),
            Session { cwd, opened: Instant::now(), delay: self.pace * steps, solved, case_index, jsonl: jsonl.clone(), done: false },
        );
        Ok(Opened { name, jsonl: Some(jsonl), ..Opened::default() })
    }

    async fn list(&self) -> Result<Vec<Row>, DriverError> {
        let mut rows = Vec::new();
        for (name, session) in self.sessions().iter_mut() {
            let elapsed = session.opened.elapsed();
            let mut row = Row { name: name.clone(), state: "working".to_owned(), jsonl: Some(session.jsonl.clone()), ..Row::default() };
            match session.solved {
                // Cai no meio: some da lista e fica sem nota.
                None if elapsed >= session.delay / 2 => continue,
                _ if elapsed < session.delay => {}
                None => continue,
                Some(solved) => {
                    if !session.done {
                        let case = CASES[session.case_index].0;
                        for test in 1..=solved {
                            let _ = std::fs::write(session.cwd.join(format!("pedido_{case}_{test}.txt")), "ok\n");
                        }
                        let answer = self.answers().get(name).copied();
                        let file = if answer.is_some() { page::ANSWER } else { page::PAGE };
                        if let Some(page) = delivered(&session.cwd).filter(|_| answer != Some(Answer::Text)) {
                            let _ = std::fs::write(session.cwd.join(file), page);
                        }
                        session.done = true;
                    }
                    row.state = "idle".to_owned();
                    row.last_reply_at = Some(hangar_core::clock::wall_now());
                }
            }
            rows.push(row);
        }
        Ok(rows)
    }

    async fn history(&self, name: &str) -> Result<Vec<Value>, DriverError> {
        let texts = self.answers().get(name) == Some(&Answer::Text);
        let side = self.sessions().get(name).filter(|_| texts).map(|session| duel_side(&names_of(&session.cwd).1));
        let reply = side.map_or_else(|| "Pronto: gravei os arquivos do pedido.".to_owned(), told);
        Ok(vec![json!({"kind": "user_msg", "text": "faça o caso"}), json!({"kind": "assistant_msg", "text": reply})])
    }

    async fn close(&self, name: &str) -> Closed {
        if self.sessions().remove(name).is_some() { Closed::Confirmed } else { Closed::Gone }
    }

    async fn quotas(&self) -> Result<Value, DriverError> {
        Ok(json!([]))
    }
}

const LIB: &str = r#"emit() {
  if [ "$3" = 0 ]; then
    printf '<testcase classname="%s" name="%s"/>\n' "$1" "$2"
  else
    printf '<testcase classname="%s" name="%s"><failure message="falhou"/></testcase>\n' "$1" "$2"
  fi
}
"#;

fn check_script(case: &str) -> String {
    let class = format!("loja.{}", case.to_lowercase().replace('-', "_"));
    let mut tests = String::new();
    for test in 1..=NEW_TESTS {
        tests.push_str(&format!("  [ \"$(cat pedido_{case}_{test}.txt 2>/dev/null)\" = ok ]; emit {class} t{test} $?\n"));
    }
    format!(
        ". ./tests/lib.sh\n{{\n  echo '<testsuites><testsuite name=\"demo\">'\n{tests}  [ \"$(cat base.txt)\" = base ]; emit {class} base $?\n  echo '</testsuite></testsuites>'\n}} > \"$1\"\n"
    )
}

fn write_file(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("{}: {error}", path.display()))
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "demo")
        .env("GIT_AUTHOR_EMAIL", "demo@example.com")
        .env("GIT_COMMITTER_NAME", "demo")
        .env("GIT_COMMITTER_EMAIL", "demo@example.com")
        .output()
        .map_err(|error| format!("git: {error}"))?;
    if !output.status.success() {
        return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&output.stderr)));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn competitors_toml(list: &[(&str, &str, &str)]) -> String {
    list.iter().map(|(id, name, model)| format!("[[competitor]]\nid = \"{id}\"\nname = \"{name}\"\nharness = \"claude\"\nmodel = \"{model}\"\n\n")).collect()
}

/// Grava em `dir` a suíte (`suite/`), o clone do repositório (`repos/loja`) e os competidores
/// (`competitors.toml`), e devolve o corpo pronto do `POST /api/bench/runs` com os dois que iniciam; o terceiro
/// fica no arquivo. Os quatro do duelo vão em `duel-competitors.toml`: o duelo só lê o arquivo da pasta da bancada.
///
/// # Errors
///
/// Pasta que não grava ou `git` que falha.
pub fn write_suite(dir: &Path) -> Result<Value, String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let dir = crate::cli::canonical(dir)?;
    let clone = dir.join("repos").join("loja");
    if clone.exists() {
        return Err(format!("{} já existe; use uma pasta vazia", clone.display()));
    }
    write_file(&clone.join("base.txt"), "base\n")?;
    write_file(&clone.join("README.md"), "# Loja de demonstração\n")?;
    git(&clone, &["init", "-q"])?;
    git(&clone, &["add", "-A"])?;
    git(&clone, &["commit", "-q", "-m", "partida"])?;
    let commit = git(&clone, &["rev-parse", "HEAD"])?;
    let suite = dir.join("suite");
    write_file(&suite.join("suite.toml"), "format = 1\nname = \"loja de demonstração\"\n[repos.loja]\n")?;
    for (case, category, title, _) in CASES {
        let case_dir = suite.join("cases").join(case);
        let class = format!("loja.{}", case.to_lowercase().replace('-', "_"));
        let new: Vec<String> = (1..=NEW_TESTS).map(|test| format!("\"{class}::t{test}\"")).collect();
        write_file(&case_dir.join("prompt.md"), &format!("# {title}\n\nGrave `ok` em pedido_{case}_1.txt a pedido_{case}_{NEW_TESTS}.txt.\n"))?;
        write_file(&case_dir.join("hidden").join("tests").join("check.sh"), &check_script(case))?;
        write_file(&case_dir.join("helpers").join("tests").join("lib.sh"), LIB)?;
        write_file(
            &case_dir.join("case.toml"),
            &format!(
                "format = 1\nid = \"{case}\"\nrepo = \"loja\"\ncommit = \"{commit}\"\ncategory = \"{category}\"\nagent_timeout_s = 120\n[grade]\ncommand = \"sh tests/check.sh {{junit}}\"\ntimeout_s = 60\n[tests]\nnew = [{}]\npassing = [\"{class}::base\"]\n",
                new.join(", ")
            ),
        )?;
    }
    let competitors_file = dir.join("competitors.toml");
    write_file(&competitors_file, &competitors_toml(&COMPETITORS))?;
    write_file(&dir.join(DUEL_FILE), &competitors_toml(&DUEL_COMPETITORS))?;
    Ok(json!({
        "suite": suite, "competitors": COMPETITORS[..2].iter().map(|entry| entry.0).collect::<Vec<_>>(), "competitors_file": competitors_file,
        "repos": {"loja": clone}, "env": "clean", "repeat": 1, "parallel": 2, "request_id": "demo-1",
    }))
}

/// `hangar-server bench demo-suite <pasta>`.
#[must_use]
pub fn cli(args: &[String]) -> ExitCode {
    let [dir] = args else {
        eprintln!("uso: hangar-server bench demo-suite <pasta vazia>");
        return ExitCode::from(2);
    };
    match write_suite(Path::new(dir)) {
        Ok(mut body) => {
            body["competitors"] = json!(COMPETITORS.map(|entry| entry.0));
            println!("suíte de demonstração em {dir}; comece a rodada com POST /api/bench/runs e este corpo:\n{body}");
            println!("para o duelo de layout, copie {} para competitors.toml na pasta da bancada", Path::new(dir).join(DUEL_FILE).display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("hangar-server bench demo-suite: {error}");
            ExitCode::from(1)
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::runner::tests::FAST;
    use crate::service::{Feed, Phase, Service, StartRequest};

    /// A suíte de brinquedo roda inteira com as sessões simuladas: empate no geral e no back, vitória do A no front e
    /// a sessão do B que cai sem nota.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_demo_suite_runs_with_simulated_sessions_and_gives_a_tie_a_win_and_a_drop() {
        let dir = tempfile::tempdir().unwrap();
        let body = write_suite(&dir.path().join("demo")).unwrap();
        let service = Service::build(dir.path().join("bench"), Some(dir.path().join("work")), FAST, false, Some(dir.path().join("pricing")), Duration::from_millis(50));
        service.bind(Arc::new(DemoDriver::with_pace(dir.path().join("transcripts"), Duration::from_millis(60))));
        let service = Arc::new(service);
        let request: StartRequest = serde_json::from_value(body).unwrap();
        let run_id = service.start(request).await.unwrap();
        let mut feed = service.subscribe();
        let done = |feed: &Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && end.state == Phase::Done);
        let feed = tokio::time::timeout(Duration::from_secs(120), feed.wait_for(done)).await.expect("a demonstração terminou").unwrap().clone();
        let detail = service.run(&run_id).unwrap();
        let verdict = &detail["verdict"];
        assert_eq!((&verdict["all"]["kind"], &verdict["back"]["kind"]), (&json!("tie"), &json!("tie")), "{verdict}");
        assert_eq!((&verdict["front"]["kind"], &verdict["front"]["a"]), (&json!("win"), &json!("demo-a")), "{verdict}");
        let failed: Vec<&str> = detail["execs"].as_array().unwrap().iter().filter(|exec| exec["state"] != "done").map(|exec| exec["exec_id"].as_str().unwrap()).collect();
        assert_eq!(failed, ["DEMO-6__demo-b"]);
        assert!(detail["summary"]["cost_usd"].as_f64().unwrap() > 0.0);
        assert_eq!(detail["cases"][3]["title"], "Mostrar o estoque na vitrine");
        assert!(matches!(feed.finished.unwrap().headline, Some(crate::Headline::Tie { .. })));
    }

    /// O duelo de demonstração vai até o fim com os quatro agentes, uma página por lado menos a que não vem.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_demo_duel_ends_with_a_page_of_each_agent() {
        let dir = tempfile::tempdir().unwrap();
        write_suite(&dir.path().join("demo")).unwrap();
        let root = dir.path().join("bench");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::copy(dir.path().join("demo").join(DUEL_FILE), root.join("competitors.toml")).unwrap();
        let service = Service::build(root.clone(), Some(dir.path().join("work")), FAST, false, Some(dir.path().join("pricing")), Duration::from_millis(50));
        service.bind(Arc::new(DemoDriver::with_pace(dir.path().join("transcripts"), Duration::from_millis(60))));
        let service = Arc::new(service);
        let competitors = DUEL_COMPETITORS.map(|entry| entry.0);
        let request = json!({"request_id": "duelo", "competitors": competitors, "asks": ["duel-sales", "duel-pricing"]});
        let run_id = service.start_duel(serde_json::from_value(request).unwrap()).await.unwrap();
        let mut feed = service.subscribe();
        let done = |feed: &Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && end.state == Phase::Done);
        tokio::time::timeout(Duration::from_secs(120), feed.wait_for(done)).await.expect("o duelo terminou").unwrap();
        let mut pages = std::collections::BTreeSet::new();
        for ask in ["duel-sales", "duel-pricing"] {
            for competitor in competitors {
                let exec = root.join("runs").join(&run_id).join("exec").join(format!("{ask}__{competitor}"));
                assert!(exec.join("record.json").is_file(), "{ask} {competitor}");
                match std::fs::read_to_string(exec.join("page.html")) {
                    Ok(page) => {
                        assert!(!page.contains("Agente") && !page.contains("demo-"), "a página não diz quem a fez");
                        pages.insert(page);
                    }
                    Err(_) => assert_eq!((ask, competitor), UNDELIVERED),
                }
            }
        }
        assert_eq!(pages.len(), 7, "cada lado é diferente");
        assert!(!dir.path().join("work").join(&run_id).exists(), "nenhuma cópia sobrou");
    }

    /// O terceiro agente da demonstração não inicia: os outros terminam, a comparação para esperando por ele e o Tentar
    /// de novo a leva até o fim.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_third_demo_agent_pauses_and_works_after_a_retry() {
        let dir = tempfile::tempdir().unwrap();
        let mut body = write_suite(&dir.path().join("demo")).unwrap();
        body["competitors"] = json!(["demo-a", NOT_STARTING]);
        body["cases"] = json!(["DEMO-1"]);
        body["parallel"] = json!(1);
        let service = Service::build(dir.path().join("bench"), Some(dir.path().join("work")), FAST, false, Some(dir.path().join("pricing")), Duration::from_millis(50));
        service.bind(Arc::new(DemoDriver::with_pace(dir.path().join("transcripts"), Duration::from_millis(60))));
        let service = Arc::new(service);
        let run_id = service.start(serde_json::from_value::<StartRequest>(body).unwrap()).await.unwrap();
        let mut feed = service.subscribe();
        let ended = |phase: Phase| {
            let run_id = run_id.clone();
            move |feed: &Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && end.state == phase)
        };
        tokio::time::timeout(Duration::from_secs(120), feed.wait_for(ended(Phase::Interrupted))).await.expect("parou esperando o terceiro").unwrap();
        let summary = service.run(&run_id).unwrap()["summary"].clone();
        assert_eq!((&summary["paused"][0]["competitor"], &summary["done"], &summary["failed"]), (&json!(NOT_STARTING), &json!(1), &json!(0)), "{summary}");
        service.retry_competitor(&run_id, NOT_STARTING).await.unwrap();
        tokio::time::timeout(Duration::from_secs(120), feed.wait_for(ended(Phase::Done))).await.expect("terminou depois do Tentar de novo").unwrap();
        let summary = service.run(&run_id).unwrap()["summary"].clone();
        assert_eq!((&summary["paused"], &summary["done"], &summary["total"]), (&json!([]), &json!(2), &json!(2)), "{summary}");
    }
}
