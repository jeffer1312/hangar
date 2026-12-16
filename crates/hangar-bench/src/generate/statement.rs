//! Enunciado do caso: a mensagem do commit ou a saída de um comando externo (ticket, PR, issue), que o
//! gerador não conhece. Texto que descreve a solução pronta fica a cargo da fonte e do `forbidden_in_prompt`.
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use super::config::Statement;
use super::scan::Candidate;
use crate::copy;

/// `work`: pasta onde ficam a saída e os erros do comando.
///
/// # Errors
///
/// Comando que falha, passa do prazo ou não devolve texto; o texto é o motivo do descarte.
pub(crate) async fn fetch(suite_dir: &Path, statement: &Statement, clone: &Path, candidate: &Candidate, work: &Path) -> Result<String, String> {
    let text = match statement.command.as_deref() {
        Some(line) => run(suite_dir, line, statement.timeout_s, clone, candidate, work).await?,
        None => without_merge_header(&candidate.message).to_owned(),
    };
    let text = text.trim();
    if text.is_empty() {
        return Err("enunciado vazio".to_owned());
    }
    Ok(format!("{text}\n"))
}

/// Sem a linha "Merge pull request #N from dono/branch" (ou "Merge branch …"): o nome da branch costuma contar a solução.
fn without_merge_header(message: &str) -> &str {
    let first = message.lines().next().unwrap_or_default();
    if first.starts_with("Merge pull request ") || first.starts_with("Merge branch ") {
        message[first.len()..].trim_start()
    } else {
        message
    }
}

async fn run(suite_dir: &Path, line: &str, timeout_s: u64, clone: &Path, candidate: &Candidate, work: &Path) -> Result<String, String> {
    std::fs::create_dir_all(work).map_err(|error| format!("{}: {error}", work.display()))?;
    let (out_file, err_file) = (work.join("enunciado.out"), work.join("enunciado.err"));
    let open = |file: &Path| std::fs::File::create(file).map_err(|error| format!("{}: {error}", file.display()));
    let mut command = copy::shell(line);
    command
        .current_dir(suite_dir)
        .env("BENCH_REPO_DIR", clone)
        .env("BENCH_COMMIT", &candidate.commit)
        .env("BENCH_START", &candidate.start)
        .env("BENCH_REF", candidate.reference.as_deref().unwrap_or_default())
        .env("BENCH_MESSAGE", &candidate.message)
        .env("BENCH_CASE_ID", &candidate.id)
        .stdout(Stdio::from(open(&out_file)?))
        .stderr(Stdio::from(open(&err_file)?));
    copy::scrub(&mut command);
    // O grupo inteiro cai no fim: um `gh` ou `curl` filho não fica rodando depois do prazo.
    let finished = copy::contained(command, tokio::time::sleep(Duration::from_secs(timeout_s)))
        .await
        .map_err(|error| format!("o comando de enunciado não abriu: {error}"))?;
    match finished {
        copy::Finished { timed_out: true, .. } => Err(format!("o comando de enunciado passou do prazo de {timeout_s} s")),
        copy::Finished { code: Some(0), .. } => std::fs::read_to_string(&out_file).map_err(|_| "o comando de enunciado devolveu texto fora de UTF-8".to_owned()),
        copy::Finished { code, .. } => Err(format!("o comando de enunciado saiu com {}: {}", code.unwrap_or(-1), copy::tail(&err_file))),
    }
}
