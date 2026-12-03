//! `orq advance`: a passada do orquestrador de uma execução auto. Integra o que fechou, abre a
//! onda seguinte, anuncia o lote de prova e chama a revisão final; cada passo vira evento, linha do
//! registro e linha do tempo.
mod integrate;
mod kickoff;
mod merge;
mod open;

use std::collections::HashSet;
use std::fs;
use std::io::{self, Seek, SeekFrom, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use serde_json::{Map, Value, json};

use hangar_core::orq_codec::integers::Integer;
use hangar_core::pycompat::py;

use super::args::Parsed;
use super::rounds::{field, same};
use super::{Failure, Report, batch, event, follow, process, project, run};

/// Recado ao árbitro que falha esta vez seguida vira falha do passo.
const SEND_TRIES: u32 = 3;

/// Por que um passo parou: o recado ao árbitro que não chegou é tentado de novo na próxima
/// passada; o resto é falha do passo, avisada uma vez.
pub(super) enum StepError {
    Send(String),
    Failed(String),
}

impl StepError {
    pub(super) fn message(&self) -> &str {
        match self {
            Self::Send(message) | Self::Failed(message) => message,
        }
    }
}

impl From<Failure> for StepError {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure.message().to_owned())
    }
}

impl From<io::Error> for StepError {
    fn from(error: io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

pub(crate) fn advance(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    let d = run::base_dir(dir)?;
    let cfg = run::config(&d)?;
    if !crate::truthy(&cfg["auto"]) {
        return Ok(Report::default());
    }
    if parsed.flag("detach") {
        return Ok(Report::default().with_code(u8::from(follow::spawn_advance(&d).is_some())));
    }
    match passes(&d, &cfg) {
        Ok(acts) => Ok(Report { out: acts.iter().map(|act| format!("{act}\n")).collect(), ..Report::default() }),
        // Fora da passada (trava, gravar uma falha): ainda é do árbitro saber.
        Err(failure) => {
            let error = crash_text(&failure);
            match fail(&d, "advance", &Value::Null, &error) {
                Ok(line) => Ok(Report::line(line).with_code(1)),
                Err(again) => Ok(Report {
                    err: format!("orq: advance failed ({error}) and the arbiter was not told: {}\n", again.message()),
                    code: 1,
                    ..Report::default()
                }),
            }
        }
    }
}

/// Uma passada por vez, por `flock` no `advance.lock` (o vigia o procura em `/proc/locks`; no
/// Windows, `LockFileEx`). Quem acha a trava presa deixa `advance.again`, e quem a segura roda
/// mais uma passada por ela.
fn passes(d: &Path, cfg: &Value) -> Result<Vec<String>, Failure> {
    let again = d.join("advance.again");
    fs::OpenOptions::new().create(true).append(true).open(&again)?;
    let lock_path = d.join("advance.lock");
    // Sem truncar ao abrir: quem acha a trava presa não apaga o pid de quem a segura.
    let lock = fs::OpenOptions::new().create(true).write(true).truncate(false).open(&lock_path)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Ok(Vec::new()),
        Err(fs::TryLockError::Error(error)) => return Err(error.into()),
    }
    let lock = Held { file: lock, dir: d };
    locked_passes(d, cfg, &again, &lock_path, &lock.file)
}

/// Fechar não basta: um filho que outra thread acabou de criar divide o descritor até o exec, e
/// com ele a trava, e a passada seguinte a acharia presa.
struct Held<'a> {
    file: fs::File,
    dir: &'a Path,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.file.unlock() {
            follow::journal_or_warn(self.dir, &format!("advance: lock not released before closing: {error}"));
        }
    }
}

fn locked_passes(d: &Path, cfg: &Value, again: &Path, lock_path: &Path, mut lock: &fs::File) -> Result<Vec<String>, Failure> {
    // O pid diz quem segura; a idade do arquivo é o que o Hangar e o vigia leem como "trabalhando".
    lock.set_len(0)?;
    lock.seek(SeekFrom::Start(0))?;
    lock.write_all(format!("{}\n", std::process::id()).as_bytes())?;
    lock.flush()?;
    let mut acts = Vec::new();
    // Marca deixada entre a última conferência e o fim da trava espera o próximo gatilho (no pior
    // caso, o ciclo do vigia).
    while again.exists() {
        fs::remove_file(again)?;
        super::check::touch(lock_path);
        let crashed = match catch_unwind(AssertUnwindSafe(|| one_pass(d, cfg, &mut acts))) {
            Ok(Ok(true)) => None,
            Ok(Ok(false)) => break,
            Ok(Err(failure)) => Some(crash_text(&failure)),
            Err(panic) => Some(format!("panic: {}", panic_text(panic.as_ref()))),
        };
        // A passada que quebrou chega ao árbitro e espera um fechamento novo, como o recado promete.
        if let Some(error) = crashed {
            acts.push(fail(d, "advance", &Value::Null, &error)?);
            break;
        }
    }
    Ok(acts)
}

/// `false`: a execução acabou, ou a passada que quebrou antes espera um fechamento novo (o
/// árbitro soube que ela não seria repetida e pode estar fazendo à mão).
fn one_pass(d: &Path, cfg: &Value, acts: &mut Vec<String>) -> Result<bool, Failure> {
    if crate::truthy(&run::state(d)?["ended"]) {
        return Ok(false);
    }
    if failed_since(&run::events(d)?, "advance", &Value::Null, &latest_close(d)?) {
        return Ok(false);
    }
    run_pass(d, cfg, acts)?;
    Ok(true)
}

/// A integração primeiro: nada abre nem vai à prova numa linha principal vermelha ou parada.
fn run_pass(d: &Path, cfg: &Value, acts: &mut Vec<String>) -> Result<(), Failure> {
    if let Some(off) = off_branch(d, &py::py_str(&cfg["repo"]))? {
        notice_once(d, &off, &Value::Null)?;
        return Ok(());
    }
    if !integrate::integrate_all(d, cfg, acts)? {
        return Ok(());
    }
    let evs = run::events(d)?;
    // Passo que falhou inteiro espera um fechamento novo; a abertura que falhou leva o número da
    // Task e é pulada dentro do `open_ready`.
    let since = latest_close(d)?;
    for step in ["batch", "open", "final"] {
        if failed_since(&evs, step, &Value::Null, &since) {
            continue;
        }
        let done = match step {
            "batch" => announce_batch(d, cfg, acts),
            "open" => open::open_ready(d, cfg, acts),
            _ => final_review(d, cfg, acts),
        };
        match done.and_then(|()| forget_tries(d, step)) {
            Ok(()) => {}
            Err(StepError::Send(error)) => {
                if send_retry(d, step)? {
                    acts.push(format!("{step}: arbiter not reached ({error}), retried on the next pass"));
                } else {
                    acts.push(fail(d, step, &Value::Null, &error)?);
                }
            }
            Err(StepError::Failed(error)) => acts.push(fail(d, step, &Value::Null, &error)?),
        }
    }
    Ok(())
}

/// `Prova: lote(N)`: o lote sai cheio, ou quando uma onda acaba, e só com código integrado; o
/// árbitro abre a sessão de prova (prova-lote.md).
fn announce_batch(d: &Path, cfg: &Value, acts: &mut Vec<String>) -> Result<(), StepError> {
    let proof = project::plan_of(d)?.proof;
    let pending = batch::pending_proofs(d, &run::jsonl(&d.join("prova-lotes.jsonl"))?)?;
    let Some((_, size)) = proof.filter(|(kind, _)| kind == "lote") else { return Ok(()) };
    if pending.is_empty() {
        return Ok(());
    }
    let done = integrated(d, &run::events(d)?)?;
    let is_done = |task: &Value| crate::integer(task).is_some_and(|n| done.contains(&n));
    if !pending.iter().all(|p| is_done(field(p, "task"))) {
        return Ok(());
    }
    let tasks = crate::plan::tasks(&project::plan_text(&py::py_str(&cfg["plan"]))?);
    let closed = crate::state::closed(d).map_err(Failure::Orq)?;
    let wave_over = pending.iter().any(|p| {
        let wave = tasks.iter().rev().find(|t| same(&t["n"], field(p, "task"))).map(|t| &t["wave"]);
        tasks
            .iter()
            .filter(|t| Some(&t["wave"]) == wave)
            .all(|t| crate::integer(&t["n"]).is_some_and(|n| closed.contains_key(&n)))
    });
    if Integer(pending.len().into()) < size && !wave_over {
        return Ok(());
    }
    // Tirado só depois do recado ao árbitro: o envio que falha deixa as provas pendentes.
    let line = batch::take_batch(d, true, Some(&pending))?.unwrap_or_default();
    let names: Vec<String> = pending.iter().map(|p| format!("T{}", py::py_str(field(p, "task")))).collect();
    wake(
        d,
        &format!("[decisao] Proof batch ready — {line}. Open one proof session for those roteiros on the integrated code (prova-lote.md)."),
        &format!("acordou o árbitro: lote de prova pronto ({})", names.join(", ")),
        &Value::Null,
        "woke",
    )?;
    batch::take_batch(d, false, Some(&pending))?;
    acts.push(format!("batch: {line}"));
    Ok(())
}

fn final_review(d: &Path, cfg: &Value, acts: &mut Vec<String>) -> Result<(), StepError> {
    let tasks = crate::plan::tasks(&project::plan_text(&py::py_str(&cfg["plan"]))?);
    let evs = run::events(d)?;
    // Integração depois do aviso muda a versão que a revisão final precisa conferir.
    let after_last = evs.iter().rposition(|e| crate::kind(e) == "integrada").map_or(0, |i| i + 1);
    if tasks.is_empty() || evs[after_last..].iter().any(|e| crate::kind(e) == "tudo_integrado") {
        return Ok(());
    }
    let done = integrated(d, &evs)?;
    if !tasks.iter().all(|t| crate::integer(&t["n"]).is_some_and(|n| done.contains(&n))) {
        return Ok(());
    }
    wake(
        d,
        "[decisao] Every Task of the plan is integrated: your turn for the final review (arbitro-encerramento.md, \"Phase 4\").",
        "acordou o árbitro: todas as Tasks integradas, hora da revisão final",
        &Value::Null,
        "woke",
    )?;
    // Depois do recado: gravado antes, o recado que falhou nunca seria tentado de novo.
    event::append(d, json!({"tipo": "tudo_integrado"}))?;
    acts.push("all integrated: arbiter woken for the final review".to_owned());
    Ok(())
}

/// O passo que quebrou: gravado e o árbitro acordado, uma vez. Quem chama pula o (passo, Task) que
/// já falhou, para nunca repetir em laço.
pub(super) fn fail(d: &Path, step: &str, task: &Value, error: &str) -> Result<String, Failure> {
    let reason = head(error, 1200);
    let mut ev = Map::new();
    ev.insert("tipo".into(), json!("advance_falhou"));
    ev.insert("passo".into(), json!(step));
    ev.insert("motivo".into(), json!(reason));
    if !task.is_null() {
        ev.insert("task".into(), task.clone());
    }
    event::append(d, Value::Object(ev))?;
    let (place, on_task) = if task.is_null() {
        (step.to_owned(), String::new())
    } else {
        (format!("{step} T{}", py::py_str(task)), format!(" a T{}", py::py_str(task)))
    };
    let woke = wake(
        d,
        &format!("[decisao] orq advance failed at {place}: {reason}. It will not retry this step: do it by hand or take it to the user."),
        &format!("falhou ao {}{on_task}: {}", step_label(step), head(error, 200)),
        task,
        "failed",
    );
    if let Err(not_woken) = woke {
        follow::journal_or_warn(d, &format!("advance: arbiter not woken about {place}: {}", not_woken.message()));
    }
    Ok(format!("failed {place}: {error}"))
}

/// O árbitro, pelo orquestrador. Registro e linha do tempo antes: o envio que falha ainda deixa rastro.
pub(super) fn wake(d: &Path, text: &str, line: &str, task: &Value, kind: &str) -> Result<(), StepError> {
    run::journal_append(d, &format!("orchestrator → arbiter: {text}"))?;
    follow::timeline(d, kind, line, task);
    let arbiter = py::py_str(&run::state(d)?["arbiter"]);
    say(d, &arbiter, text)
}

/// Aviso do painel: ninguém responde a ele como se fosse uma sessão.
pub(super) fn say(d: &Path, target: &str, text: &str) -> Result<(), StepError> {
    let tag = follow::orchestrator_tag(d)?;
    follow::send(target, &format!("{tag}{text}"), false, true).map_err(|failure| StepError::Send(failure.message().to_owned()))
}

/// Uma espera pela qual o orquestrador passa de novo: uma linha do tempo por episódio, não por passada.
pub(super) fn notice_once(d: &Path, text: &str, task: &Value) -> Result<(), Failure> {
    let rows = run::jsonl(&crate::runs::timeline_path(d))?;
    if rows.last().is_none_or(|last| field(last, "text") != text) {
        follow::timeline(d, "notice", text, task);
    }
    Ok(())
}

/// As Tasks fechadas cuja última saída depois do fechamento é `integrada`.
pub(super) fn integrated(d: &Path, evs: &[Value]) -> Result<HashSet<Integer>, Failure> {
    Ok(crate::state::closes(d)
        .map_err(Failure::Orq)?
        .into_iter()
        .filter(|(n, close)| crate::state::outcome(evs, n.clone(), close).as_deref() == Some("integrada"))
        .map(|(n, _)| n)
        .collect())
}

/// Um `advance_falhou` deste passo e desta Task (`null`: o passo inteiro) desde `since`.
pub(super) fn failed_since(evs: &[Value], step: &str, task: &Value, since: &Value) -> bool {
    evs.iter().any(|ev| {
        crate::kind(ev) == "advance_falhou"
            && field(ev, "passo") == step
            && same(field(ev, "task"), task)
            && crate::state::at_or_after(field(ev, "ts"), since)
    })
}

/// O identificador da execução nos nomes de worktree e branch: o `gid` do início, senão a pasta.
pub(super) fn gid(d: &Path) -> Result<String, Failure> {
    let start = run_start(d)?;
    let gid = field(&start, "gid");
    Ok(if crate::truthy(gid) {
        py::py_str(gid)
    } else {
        d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    })
}

/// `texto[:n]` do Python.
pub(super) fn head(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// O `ts` mais novo dos fechamentos, `null` sem nenhum.
fn latest_close(d: &Path) -> Result<Value, Failure> {
    let closes = crate::state::closes(d).map_err(Failure::Orq)?;
    let latest = closes
        .values()
        .map(|close| if crate::truthy(&close["ts"]) { py::py_str(&close["ts"]) } else { String::new() })
        .max()
        .unwrap_or_default();
    Ok(if latest.is_empty() { Value::Null } else { json!(latest) })
}

fn run_start(d: &Path) -> Result<Value, Failure> {
    let evs = run::events(d)?;
    Ok(evs.into_iter().rev().find(|e| crate::kind(e) == "execucao_inicio").unwrap_or_else(|| json!({})))
}

/// Por que o checkout principal não está onde a execução integra e abre; `None`: está. A pessoa
/// pode trocar o checkout no meio, e o merge cairia no que estivesse lá.
fn off_branch(d: &Path, repo: &str) -> Result<Option<String>, Failure> {
    let start = run_start(d)?;
    let want = Some(field(&start, "branch")).filter(|w| crate::truthy(w)).map(py::py_str);
    let current = py::strip(&process::git(repo, &["branch", "--show-current"])?).to_owned();
    if !current.is_empty() && want.as_deref().is_none_or(|want| want == current) {
        return Ok(None);
    }
    let place = if current.is_empty() { "em HEAD destacado".to_owned() } else { format!("na branch {current}") };
    Ok(Some(format!(
        "o checkout principal está {place}, não na {} da execução; integrar e abrir Tasks esperam ele voltar",
        want.as_deref().unwrap_or("branch")
    )))
}

/// `true`: o recado que falhou deste passo é tentado de novo na próxima passada; a falha de
/// número `SEND_TRIES` é definitiva e zera a conta.
fn send_retry(d: &Path, step: &str) -> Result<bool, Failure> {
    let file = d.join(format!("send-tries-{step}"));
    let tries = fs::read_to_string(&file)
        .ok()
        .and_then(|text| py::strip(&text).parse::<u32>().ok())
        .map_or(1, |n| n.saturating_add(1));
    if tries >= SEND_TRIES {
        remove_if_present(&file)?;
        Ok(false)
    } else {
        fs::write(&file, tries.to_string())?;
        Ok(true)
    }
}

fn forget_tries(d: &Path, step: &str) -> Result<(), StepError> {
    Ok(remove_if_present(&d.join(format!("send-tries-{step}")))?)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn step_label(step: &str) -> &'static str {
    match step {
        "integrate" => "integrar",
        "open" => "abrir",
        "batch" => "anunciar o lote de prova",
        "final" => "pedir a revisão final",
        _ => "rodar a passada",
    }
}

/// O `f"{type(e).__name__}: {e}"` do Python, com o tipo da falha.
fn crash_text(failure: &Failure) -> String {
    match failure {
        Failure::Orq(message) | Failure::Usage(message) => format!("OrqError: {message}"),
        Failure::Unexpected(message) => format!("Error: {message}"),
    }
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "sem mensagem".to_owned())
}

#[cfg(test)]
mod tests;
