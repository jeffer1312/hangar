//! A abertura da onda: worktree (numa onda paralela), executor e revisor pelo `## Quem é quem`, a
//! prova do que nasceu, o `task_inicio` e os kick-offs, na ordem de passagem do árbitro.
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use hangar_core::orq_codec::conductor::decimal;
use hangar_core::orq_codec::integers::{Integer, literal_integer};
use hangar_core::pycompat::py;

use super::{StepError, failed_since, gid, integrated, kickoff, say};
use crate::cli::process::{self, Ended};
use crate::cli::project::{self, Project};
use crate::cli::roster::SUBAGENT;
use crate::cli::rounds::{field, same};
use crate::cli::{Failure, check, event, follow, jev, run};

/// Backend que não responde não pendura a passada.
const OPEN_TIMEOUT: Duration = Duration::from_secs(150);
const MUX_TIMEOUT: Duration = Duration::from_secs(10);

static BRACKET_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[.*?\]$").expect("regex fixa"));
static SERVICE_TIER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"--service-tier (\S+)").expect("regex fixa"));

/// A onda corrente (a primeira com Task não integrada) abre Tasks enquanto o `Paralelo:` tiver
/// vaga; uma onda posterior espera a anterior inteira.
pub(super) fn open_ready(d: &Path, cfg: &Value, acts: &mut Vec<String>) -> Result<(), StepError> {
    let text = project::plan_text(&py::py_str(&cfg["plan"]))?;
    let pj = project::project(&text);
    let tasks = crate::plan::tasks(&text);
    let evs = run::events(d)?;
    let started: Vec<&Value> = evs.iter().filter(|e| crate::kind(e) == "task_inicio").map(|e| field(e, "task")).collect();
    let done = integrated(d, &evs)?;
    let is_done = |task: &Value| crate::integer(task).is_some_and(|n| done.contains(&n));
    let wave_of = |t: &Value| wave_number(crate::text(&t["wave"]));
    let mut waves: Vec<Integer> = tasks.iter().filter_map(wave_of).collect();
    waves.sort();
    waves.dedup();
    let current = waves.into_iter().find(|w| tasks.iter().any(|t| wave_of(t).as_ref() == Some(w) && !is_done(&t["n"])));
    let Some(wave) = current else { return Ok(()) };
    // A abertura que falhou guarda a vaga: o árbitro pode abrir a Task à mão a qualquer hora.
    let failed = evs.iter().filter(|e| crate::kind(e) == "advance_falhou" && field(e, "passo") == "open").map(|e| field(e, "task"));
    let mut busy: Vec<&Value> = Vec::new();
    for task in started.iter().copied().chain(failed) {
        if !is_done(task) && !busy.iter().any(|b| same(b, task)) {
            busy.push(task);
        }
    }
    let mut room = parallel(&pj) - i64::try_from(busy.len()).unwrap_or(i64::MAX);
    for t in &tasks {
        if room <= 0 {
            return Ok(());
        }
        let n = &t["n"];
        let skip = wave_of(t).as_ref() != Some(&wave)
            || started.iter().any(|s| same(s, n))
            || failed_since(&evs, "open", n, &Value::Null);
        if skip {
            continue;
        }
        room -= 1;
        match open_task(d, cfg, &pj, t) {
            Ok(line) => acts.push(line),
            Err(error) => acts.push(super::fail(d, "open", n, error.message())?),
        }
    }
    Ok(())
}

/// Worktree (numa onda), executor e revisor, a prova do que nasceu, `task_inicio` e os kick-offs.
/// O que falha depois de algo existir sai com a lista do que ficou, para o árbitro terminar ou
/// limpar à mão.
fn open_task(d: &Path, cfg: &Value, pj: &Project, t: &Value) -> Result<String, StepError> {
    let n_value = t["n"].clone();
    let n = py::py_str(&n_value);
    let number = crate::integer(&n_value).ok_or_else(|| Failure::Orq(format!("Task {n}: no number")))?;
    let repo = py::py_str(&cfg["repo"]);
    let title = Some(crate::text(&t["title"])).filter(|t| !t.is_empty()).map_or_else(|| format!("Task {n}"), str::to_owned);
    let contract = fs::read_to_string(py::py_str(&cfg["contract"]))?;
    let rows = crate::roles::cli_rows(&contract);
    let risk = crate::text(&t["risk"]);
    let ex_row = role_row(&rows, "executor", &number, risk)?;
    let rev_row = if pj.revisao.as_deref() == Some("subagente") { None } else { Some(role_row(&rows, "revisor", &number, risk)?) };
    let ex = session_name(crate::text(&ex_row["sessao"]), &n)?;
    let rev = match &rev_row {
        Some(row) => session_name(crate::text(&row["sessao"]), &n)?,
        None => SUBAGENT.to_owned(),
    };
    let mut branch = py::strip(&process::git(&repo, &["branch", "--show-current"])?).to_owned();
    if branch.is_empty() {
        return Err(Failure::Orq(format!("{repo} is on a detached HEAD: no branch to work on")).into());
    }
    let wave = parallel(pj) > 1;
    // O gid impede que outra execução na mesma branch encontre as sobras desta.
    let gid = gid(d)?;
    let cwd = if wave {
        let repo_path = Path::new(&repo);
        let name = repo_path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        repo_path.parent().unwrap_or(Path::new("")).join(format!("{name}-{gid}-t{n}")).to_string_lossy().into_owned()
    } else {
        repo.clone()
    };
    if wave {
        branch = format!("{branch}-{gid}-t{n}");
    }
    // O HEAD esperado do executor: a linha principal depois dos merges, e a base da onda.
    let base = py::strip(&process::git(&repo, &["rev-parse", "HEAD"])?).to_owned();
    // Um a um, nunca "os do contrato".
    let untouchables: Vec<String> = crate::array(&cfg["untouchables"]).iter().map(|u| format!("- {}", py::py_str(u))).collect();
    let fields = [
        ("task", n.clone()),
        ("title", title.clone()),
        ("worktree", cwd.clone()),
        ("branch", branch.clone()),
        ("run_dir", d.display().to_string()),
        ("plan", py::py_str(&cfg["plan"])),
        ("contract", py::py_str(&cfg["contract"])),
        ("executor", ex.clone()),
        ("reviewer", rev.clone()),
        ("arbiter", py::py_str(&run::state(d)?["arbiter"])),
        ("base", base.clone()),
        ("untouchables", if untouchables.is_empty() { "- none".to_owned() } else { untouchables.join("\n") }),
    ];
    // Antes de abrir qualquer coisa: molde quebrado não custa sessão.
    let mut kicks = Vec::new();
    for (role, target) in [("revisor", &rev), ("executor", &ex)] {
        if target != SUBAGENT {
            kicks.push((role, target.clone(), kickoff::render(role, &fields)?));
        }
    }
    // Só execução auto abre sessões: a chave que a tela de configuração gravou também vale.
    let with_jev = !jev::config(true).key.is_empty();
    let sessions = [(&ex, Some(&ex_row), "executor"), (&rev, rev_row.as_ref(), "revisor")];
    let mut made: Vec<String> = Vec::new();
    let mut recorded = false;
    let mut open = || -> Result<(), StepError> {
        if wave {
            process::git(&repo, &["worktree", "add", &cwd, "-b", &branch, &base])?;
            made.push(format!("worktree {cwd} on branch {branch}"));
            run::journal_append(d, &format!("T{n} worktree {cwd}, branch {branch}, base {}", super::head(&base, 12)))?;
        }
        for (name, row, role) in &sessions {
            let Some(row) = row else { continue };
            // Cada abertura pode levar o prazo inteiro: o batimento impede o vigia de ver a passada como presa.
            check::touch(&d.join("advance.lock"));
            hangar_new(name, &cwd, &open_flags(row, *role == "revisor", with_jev)?)?;
            made.push(format!("session {name} in {cwd}"));
            if let Some(why) = prove_born(name, row)? {
                return Err(Failure::Orq(format!("born wrong: {why}")).into());
            }
            follow::record_session(d, name, Some(*role), &n_value);
        }
        let ev = event::append(d, json!({"tipo": "task_inicio", "task": n_value, "titulo": title, "executor": ex, "par": rev}))?;
        recorded = true;
        run::journal_append(d, &event::line(&ev))?;
        for (role, target, text) in &kicks {
            let path = d.join("kickoffs").join(format!("task{n}-{role}.md"));
            fs::create_dir_all(d.join("kickoffs"))?;
            fs::write(&path, text)?;
            made.push(format!("kick-off {} (not yet sent to {target})", path.display()));
            say(d, target, text)?;
            if let Some(last) = made.last_mut() {
                *last = format!("kick-off {} sent to {target}", path.display());
            }
        }
        Ok(())
    };
    if let Err(error) = open() {
        if made.is_empty() && !recorded {
            return Err(error);
        }
        let (kicked, mut left): (Vec<String>, Vec<String>) = made.into_iter().partition(|x| x.starts_with("kick-off"));
        left.push(if recorded { "task_inicio recorded" } else { "task_inicio NOT recorded" }.to_owned());
        if kicked.is_empty() {
            left.push("no kick-off written".to_owned());
        } else {
            left.extend(kicked);
        }
        return Err(StepError::Failed(format!(
            "{}. Left behind (finish or clean by hand): {}",
            error.message(),
            left.join("; ")
        )));
    }
    let who: Vec<String> = sessions
        .iter()
        .filter_map(|(name, row, _)| {
            row.map(|row| format!("{name} ({}, {})", or(row, "provider", "claude"), or(row, "modelo", "modelo padrão")))
        })
        .collect();
    follow::timeline(d, "advance", &format!("T{n}: abriu {} e entregou o kick-off", who.join(" e ")), &n_value);
    Ok(format!("opened T{n}: {ex} + {rev}"))
}

/// A linha do papel para a Task N: `vez` numérica gira por (N-1) % total; low/high segue o Risk
/// da Task (arbitro-lancamento.md, "A rotating role").
pub(super) fn role_row(rows: &[Value], role: &str, n: &Integer, risk: &str) -> Result<Value, Failure> {
    let mine: Vec<&Value> =
        rows.iter().filter(|r| crate::markdown::normalize(crate::text(&r["papel"])) == role).collect();
    if mine.is_empty() {
        return Err(Failure::Orq(format!("no '{role}' row in ## Quem é quem")));
    }
    if mine.len() == 1 {
        return Ok(mine[0].clone());
    }
    let turns: Vec<&str> = mine.iter().map(|r| crate::text(&r["vez"])).collect();
    if turns.iter().all(|v| is_digits(v)) {
        let total = num_bigint::BigInt::from(mine.len());
        let index = ((&n.0 - num_bigint::BigInt::from(1)) % &total + &total) % &total;
        return Ok(mine[usize::try_from(&index).unwrap_or(0)].clone());
    }
    let hit: Vec<&&Value> = mine.iter().filter(|r| crate::text(&r["vez"]).to_lowercase() == risk).collect();
    if let [one] = hit.as_slice() {
        return Ok((**one).clone());
    }
    Err(Failure::Orq(format!(
        "cannot pick the {role} row for Task {n} (vez {}, Risk {})",
        py::py_repr(&json!(turns)),
        if risk.is_empty() { "none" } else { risk }
    )))
}

/// Uma sessão por Task: `x-t*` vira `x-t4`; nome fixo ganha a Task no fim, para duas Tasks de
/// uma onda nunca dividirem sessão. Sai o nome que a sessão de fato recebe, para recados, eventos e
/// o sidecar baterem.
pub(super) fn session_name(pattern: &str, n: &str) -> Result<String, Failure> {
    if pattern.is_empty() {
        return Err(Failure::Orq("a row without a session name".into()));
    }
    let raw = if pattern.contains('*') { pattern.replace('*', n) } else { format!("{pattern}-t{n}") };
    let ascii: String = raw.nfkd().filter(char::is_ascii).collect();
    let dashed: String = py::strip(&ascii)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '-' })
        .collect();
    Ok(dashed.trim_matches('-').to_owned())
}

/// A linha como flags do `hangar-send --new` (arbitro-lancamento.md, "Opening a session"); a
/// célula `abertura` vai no fim, como escrita.
pub(super) fn open_flags(row: &Value, read_only: bool, with_jev: bool) -> Result<Vec<String>, Failure> {
    let provider = or(row, "provider", "claude").to_lowercase();
    let mut flags = vec!["--provider".to_owned(), provider.clone()];
    let account = crate::text(&row["conta"]);
    if matches!(provider.as_str(), "claude" | "codex") && !matches!(account, "" | "padrao" | "default") {
        flags.extend(["--conta".to_owned(), account.to_owned()]);
    }
    let model = crate::text(&row["modelo"]);
    if !matches!(model, "" | "default") {
        flags.extend(["--model".to_owned(), model.to_owned()]);
    }
    let effort = crate::text(&row["esforco"]);
    if !effort.is_empty() && provider != "kimi" {
        flags.extend(["--effort".to_owned(), effort.to_owned()]);
    }
    let extra = crate::roles::split(crate::text(&row["abertura"])).map_err(Failure::Orq)?;
    let has = |flag: &str| extra.iter().any(|x| x == flag);
    let protected = read_only || has("--read-only");
    // O backend recusa proteção com --headless; a proteção pedida é preservada.
    if protected && has("--headless") {
        let who = row.get("sessao").map_or("?", crate::text);
        return Err(Failure::Orq(format!(
            "row `{who}`: a read-only session cannot open with --headless; remove --headless from its `abertura` cell"
        )));
    }
    if read_only && !has("--read-only") {
        flags.push("--read-only".to_owned());
    }
    if protected && !has("--terminal") {
        flags.push("--terminal".to_owned());
    }
    if with_jev && !has("--jev") && !has("--sem-jev") {
        flags.push("--jev".to_owned());
    }
    flags.extend(extra);
    Ok(flags)
}

/// `opus[1m]` nasce como `opus` mais uma janela, e a sessão viva pode trazer o id inteiro: basta o
/// nome base de um lado ou do outro.
pub(super) fn model_matches(want: &str, got: Option<&str>) -> bool {
    let base = BRACKET_SUFFIX.replace(want, "").to_lowercase();
    got.map(str::to_lowercase).is_some_and(|got| !got.is_empty() && (got.contains(&base) || base.contains(&got)))
}

/// O que nasceu, nunca o que foi pedido: o sidecar da sessão sem terminal, ou o comando de partida
/// do pane, traz o provider, o modelo e o service tier da linha. `None`: bate.
pub(super) fn prove_born(name: &str, row: &Value) -> Result<Option<String>, Failure> {
    let provider = or(row, "provider", "claude").to_lowercase();
    let model = crate::text(&row["modelo"]);
    let want = if matches!(model, "" | "default") { "" } else { model };
    let extra = crate::roles::split(crate::text(&row["abertura"])).map_err(Failure::Orq)?;
    let tier = extra
        .iter()
        .position(|x| x == "--service-tier")
        .and_then(|i| extra.get(i + 1))
        .cloned()
        .unwrap_or_default();
    let home = crate::common::home();
    for (sub, default) in [("claude-headless", "claude"), ("codex-sessions", "codex")] {
        let sidecar = home.join(".hangar").join(sub).join(format!("{name}.json"));
        if !sidecar.exists() {
            continue;
        }
        let found = crate::runs::json(&sidecar)?;
        let got = found.get("provider").filter(|p| crate::truthy(p)).map_or_else(|| default.to_owned(), py::py_str);
        if got != provider {
            return Ok(Some(format!("{name}: born on {got}, row says {provider}")));
        }
        let model = found.get("model").unwrap_or(&Value::Null);
        if !want.is_empty() && !model_matches(want, model.as_str()) {
            return Ok(Some(format!("{name}: born on model {}, row says {want}", py::py_str(model))));
        }
        let born = found.get("service_tier").filter(|t| crate::truthy(t)).map_or_else(|| "default".to_owned(), py::py_str);
        if !tier.is_empty() && born != tier {
            return Ok(Some(format!("{name}: born on service tier {born}, row says {tier}")));
        }
        return Ok(None);
    }
    let target = format!("={name}:");
    let shown = crate::bounded("tmux", &["display", "-p", "-t", &target, "#{pane_start_command}"], None, MUX_TIMEOUT);
    let command = match shown {
        Ok(out) if out.status.success() => py::strip(&String::from_utf8_lossy(&out.stdout)).to_owned(),
        _ => return Ok(Some(format!("{name}: no sidecar and no tmux pane to prove what was born"))),
    };
    if !command.contains(&provider) || (!want.is_empty() && !model_matches(want, Some(&command))) {
        let said = format!("{name}: pane started `{}`, row says {provider} {want}", super::head(&command, 160));
        return Ok(Some(run::rstrip(&said).to_owned()));
    }
    // Só o prefixo do hangar-engine, antes do `--`: o resto do comando pode ter qualquer texto.
    let prefix = command.split(" -- ").next().unwrap_or("");
    let born = SERVICE_TIER.captures(prefix).map_or_else(|| "default".to_owned(), |c| c[1].trim_matches(['\'', '"']).to_owned());
    if !tier.is_empty() && born != tier {
        return Ok(Some(format!("{name}: born on service tier {born}, row says {tier}")));
    }
    Ok(None)
}

fn hangar_new(name: &str, cwd: &str, flags: &[String]) -> Result<(), Failure> {
    let program = std::env::var_os("ORQ_SEND").unwrap_or_else(|| "hangar-send".into());
    let mut command = Command::new(program);
    command.arg("--new").arg(name).arg(cwd).args(flags);
    match process::captured(&mut command, OPEN_TIMEOUT) {
        Ok((Ended::Exited(status), _, _)) if status.success() => Ok(()),
        Ok((Ended::Exited(status), out, err)) => {
            let said = if err.is_empty() { out } else { err };
            Err(Failure::Orq(format!(
                "hangar-send --new {name} failed (rc={}): {}",
                process::return_code(status),
                super::head(py::strip(&said), 300)
            )))
        }
        Ok((Ended::TimedOut, _, _)) => {
            Err(Failure::Orq(format!("hangar-send --new {name} did not answer in {}s", OPEN_TIMEOUT.as_secs())))
        }
        Err(error) => Err(Failure::Orq(format!("hangar-send --new {name} not started: {error}"))),
    }
}

/// `Paralelo:` ausente ou ilegível (0) é sequencial.
fn parallel(pj: &Project) -> i64 {
    match &pj.paralelo {
        Some(n) if n.0 != num_bigint::BigInt::from(0) => i64::try_from(&n.0).unwrap_or(i64::MAX),
        _ => 1,
    }
}

/// O número da onda, como `int(wave)` quando `wave.isdigit()`.
fn wave_number(wave: &str) -> Option<Integer> {
    if is_digits(wave) { literal_integer(wave) } else { None }
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| decimal(c).is_some())
}

/// `row.get(k) or default`.
fn or<'a>(row: &'a Value, key: &str, default: &'a str) -> &'a str {
    Some(crate::text(&row[key])).filter(|v| !v.is_empty()).unwrap_or(default)
}
