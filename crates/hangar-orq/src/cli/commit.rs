//! `orq commit`: a conferência do passo 5.1 do árbitro (ponta, arquivos e conteúdo da rodada aprovada,
//! intocáveis) e o fechamento da Task, para o árbitro acordar uma vez por Task.
use std::collections::BTreeSet;
use std::path::Path;

use regex::Regex;
use serde_json::{Value, json};

use hangar_core::orq_codec::integers::Integer;
use hangar_core::pycompat::{py, pyjson};

use super::args::Parsed;
use super::process::{self, git};
use super::rounds::{field, same};
use super::{Failure, Report, batch, follow, project, rounds, run};

pub(crate) fn commit(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    parsed.require(&["task", "hash"])?;
    let task = parsed.int("task")?.ok_or_else(|| Failure::Usage("argument --task: expected one argument".into()))?;
    let hash = parsed.required("hash")?;
    let d = run::base_dir(dir)?;
    let config = run::config(&d)?;
    let repo = run::repo(parsed, &config)?;
    let task_value = json!(task);
    let full = py::strip(&git(&repo, &["rev-parse", "--verify", &format!("{hash}^{{commit}}")])?).to_owned();
    let head = py::strip(&git(&repo, &["rev-parse", "HEAD"])?).to_owned();
    let mut problems = Vec::new();
    if full != head {
        problems.push(format!("{hash} is not the tip (HEAD={})", short(&head)));
    }
    let mut files = BTreeSet::new();
    match rounds::approved(&d, &task_value, false)? {
        None => problems.push(format!("no APROVA for Task {task} with a delivered round object")),
        // Stash tem dois pais (base e índice); a rodada do contrato antigo era um arquivo de diff.
        Some(object) if !process::git_succeeds(&repo, &["rev-parse", "--verify", "--quiet", &format!("{object}^2")])? => {
            problems.push(format!(
                "round object {object} is not a stash commit; freeze rounds with git stash create + git stash store (executor.md step 5)"
            ));
        }
        Some(object) => {
            files = round_problems(&repo, &object, &full, &config, &mut problems)?;
        }
    }
    if !problems.is_empty() {
        return Ok(Report::line(format!("REFUSED:\n- {}", problems.join("\n- "))).with_code(1));
    }
    let row = json!({"ts": run::now(), "task": task, "hash": full});
    run::append_line(&d.join("closed.jsonl"), &pyjson::dumps(&row, false))?;
    run::journal_append(&d, &format!("commit T{task} {} checked ({} file(s))", short(&full), files.len()))?;
    // O closed.jsonl já está gravado: plano ilegível não engole o aviso de fechamento.
    let (extra, queue_error) = match queue_proof(&d, &task, &full) {
        Ok(extra) => (extra, None),
        Err(Failure::Orq(error)) => (format!(" (proof queue skipped: {error})"), Some(error)),
        Err(other) => return Err(other),
    };
    if crate::truthy(&config["auto"]) {
        // O orquestrador integra e libera a próxima Task; o árbitro só acorda se ele não puder.
        if let Some(error) = &queue_error {
            let head: String = error.chars().take(200).collect();
            follow::wake_or_journal(
                &d,
                &format!(
                    "[decisao] Task {task} closed, but its proof was NOT queued ({error}): no batch will carry it. Run it by hand or take it to the user."
                ),
                &format!("falhou ao enfileirar a prova da T{task}: {head}"),
                &task_value,
            );
        }
        let spawned = follow::spawn_advance(&d);
        let state = match &spawned {
            Some(error) => format!("not started ({error})"),
            None => "started".to_owned(),
        };
        run::journal_append(&d, &format!("commit T{task}: orq advance {state}{extra}"))?;
        if let Some(error) = spawned {
            follow::advance_not_started(&d, &format!("commit T{task}"), &task_value, &error);
        }
        return Ok(Report::line("ok"));
    }
    let arbiter = py::py_str(&run::state(&d)?["arbiter"]);
    follow::send(
        &arbiter,
        &format!(
            "[decisao] Task {task} closed and checked: {}, {} file(s), tip = hash, matches the approved round. Release the next ready Task(s).{extra}",
            short(&full),
            files.len()
        ),
        false,
        false,
    )?;
    Ok(Report::line("ok"))
}

fn short(object: &str) -> String {
    object.chars().take(12).collect()
}

/// Arquivos e conteúdo iguais aos da rodada aprovada, e nenhum intocável no histórico; devolve os
/// arquivos do commit.
fn round_problems(
    repo: &str,
    object: &str,
    full: &str,
    config: &Value,
    problems: &mut Vec<String>,
) -> Result<BTreeSet<String>, Failure> {
    let base = format!("{object}^1");
    let names = |args: &[&str]| -> Result<BTreeSet<String>, Failure> {
        Ok(git(repo, args)?.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect())
    };
    // --no-renames: arquivo renomeado mostra os dois nomes, e nenhum lado se esconde atrás do outro.
    // Tudo desde a base da rodada, para os commits de correção contarem juntos.
    let files = names(&["diff", "--name-only", "--no-renames", &base, full])?;
    // ^2 é o índice que o executor montou: os caminhos da Task, não o plano sujo do árbitro.
    let round = names(&["diff", "--name-only", "--no-renames", &base, &format!("{object}^2")])?;
    if files != round {
        problems.push(format!(
            "files differ from the approved round {}: only in commit {}, only in round {}",
            short(object),
            listed(files.difference(&round)),
            listed(round.difference(&files))
        ));
    }
    if !round.is_empty() {
        // Contra a árvore que o revisor julgou (o próprio stash), com as edições fora do índice.
        let mut args = vec!["--literal-pathspecs", "diff", "--name-only", "--no-renames", object, full, "--"];
        args.extend(round.iter().map(String::as_str));
        let changed = names(&args)?;
        if !changed.is_empty() {
            problems.push(format!("content differs from the approved round in: {}", listed(changed.iter())));
        }
    }
    // Por commit, não o diff líquido: o histórico nunca é reescrito, então o intocável revertido
    // continua nele e só o árbitro ou o usuário podem aceitar isso.
    let touched = names(&["log", "--no-renames", "--name-only", "--format=", &format!("{base}..{full}")])?;
    let patterns: Vec<Regex> = crate::array(&config["untouchables"])
        .iter()
        .filter_map(Value::as_str)
        .filter_map(fnmatch)
        .collect();
    let bad: BTreeSet<&String> = touched.iter().filter(|f| patterns.iter().any(|p| p.is_match(&normcase(f)))).collect();
    if !bad.is_empty() {
        problems.push(format!("untouchable in commit history: {}", listed(bad.into_iter())));
    }
    Ok(files)
}

/// `sorted(...)` impresso como lista do Python.
fn listed<'a>(names: impl Iterator<Item = &'a String>) -> String {
    py::py_repr(&Value::Array(names.map(|n| json!(n)).collect()))
}

/// lote/manual: a prova da Task commitada entra na fila; devolve o texto do aviso de fechamento.
fn queue_proof(d: &Path, task: &Integer, full: &str) -> Result<String, Failure> {
    let Some((kind, size)) = project::plan_of(d)?.prova.filter(|(kind, _)| matches!(kind.as_str(), "lote" | "manual")) else {
        return Ok(String::new());
    };
    let plan = py::py_str(&run::config(d)?["plan"]);
    let tasks = crate::plan::tasks(&project::plan_text(&plan)?);
    let task_value = json!(task);
    let me = tasks.iter().find(|t| same(&t["n"], &task_value));
    let roteiro = me.map(|t| crate::text(&t["roteiro"])).filter(|r| !r.is_empty());
    let queue = d.join("prova-fila.jsonl");
    // `orq commit` repetido não conta a mesma Task duas vezes para o N.
    let queued = run::jsonl(&queue)?.iter().any(|f| same(field(f, "task"), &task_value));
    if let Some(roteiro) = roteiro
        && !queued
    {
        let row = json!({"ts": run::now(), "task": task, "roteiro": roteiro, "hash": full});
        run::append_line(&queue, &pyjson::dumps(&row, false))?;
    }
    // Manual: o árbitro pega a fila no fim, para o teste do próprio usuário; nada a anunciar.
    if kind == "manual" {
        return Ok(String::new());
    }
    let pending = batch::pending_proofs(d, &run::jsonl(&d.join("prova-lotes.jsonl"))?)?;
    if pending.is_empty() {
        return Ok(String::new());
    }
    let closed = crate::state::closed(d).map_err(Failure::Orq)?;
    // Pela onda, não pelas Tasks abertas: execução sequencial não tem nenhuma aberta a cada commit.
    // Task sem roteiro ainda pode ser a que fecha a onda.
    let wave_over = me.is_none_or(|me| {
        tasks
            .iter()
            .filter(|t| t["wave"] == me["wave"])
            .all(|t| crate::integer(&t["n"]).is_some_and(|n| closed.contains_key(&n)))
    });
    if Integer(pending.len().into()) >= size || wave_over {
        let names: Vec<String> = pending.iter().map(|p| format!("T{}", py::py_str(field(p, "task")))).collect();
        return Ok(format!(
            " Proof batch ready: {}. Run `orq batch take` and open one proof session for those roteiros on the integrated code.",
            names.join(", ")
        ));
    }
    if roteiro.is_none() {
        return Ok(String::new());
    }
    Ok(format!(" Proof queued ({}/{size}).", pending.len()))
}

/// `fnmatch.fnmatch`: `*` atravessa `/`; no Windows sem caixa e com `\\`, como o `normcase`.
fn fnmatch(pattern: &str) -> Option<Regex> {
    Regex::new(&format!(r"\A{}", translate(&normcase(pattern)))).ok()
}

fn normcase(path: &str) -> String {
    if cfg!(windows) { path.to_lowercase().replace('/', "\\") } else { path.to_owned() }
}

/// `fnmatch.translate`.
fn translate(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '*' => {
                out.push_str(".*");
                while chars.get(i) == Some(&'*') {
                    i += 1;
                }
            }
            '?' => out.push('.'),
            '[' => {
                let mut j = i;
                if chars.get(j) == Some(&'!') {
                    j += 1;
                }
                if chars.get(j) == Some(&']') {
                    j += 1;
                }
                while j < chars.len() && chars[j] != ']' {
                    j += 1;
                }
                if j == chars.len() {
                    out.push_str(r"\[");
                } else {
                    out.push_str(&translate_set(&chars[i..j]));
                    i = j + 1;
                }
            }
            _ => out.push_str(&regex::escape(&c.to_string())),
        }
    }
    format!("(?s:{out})\\z")
}

fn translate_set(chars: &[char]) -> String {
    let mut chunks: Vec<Vec<char>> = Vec::new();
    let mut start = 0;
    let mut search = if chars.first() == Some(&'!') { 2 } else { 1 };
    while let Some(offset) = chars.get(search..).and_then(|s| s.iter().position(|c| *c == '-')) {
        let index = search + offset;
        chunks.push(chars[start..index].to_vec());
        start = index + 1;
        search = index + 3;
    }
    if start < chars.len() {
        chunks.push(chars[start..].to_vec());
    } else if let Some(last) = chunks.last_mut() {
        last.push('-');
    }
    for index in (1..chunks.len()).rev() {
        if chunks[index - 1].last() > chunks[index].first() {
            chunks[index - 1].pop();
            let tail: Vec<char> = chunks[index].iter().skip(1).copied().collect();
            chunks[index - 1].extend(tail);
            chunks.remove(index);
        }
    }
    let mut stuff = chunks
        .iter()
        .map(|chunk| {
            chunk
                .iter()
                .map(|c| match c {
                    '\\' | '-' | '&' | '~' | '|' | '[' | ']' | '^' => format!("\\{c}"),
                    _ => c.to_string(),
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("-");
    if stuff.is_empty() {
        return r"[^\s\S]".into();
    }
    if stuff == "!" {
        return ".".into();
    }
    if stuff.starts_with('!') {
        stuff.replace_range(..1, "^");
    }
    format!("[{stuff}]")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(name: &str, pattern: &str) -> bool {
        fnmatch(pattern).is_some_and(|p| p.is_match(&normcase(name)))
    }

    #[test]
    fn fnmatch_star_crosses_directories_and_sets_work() {
        assert!(matches("secret/decisão.txt", "secret/*"));
        assert!(matches("secret/a/b.txt", "secret/*"));
        assert!(!matches("src/secret/k.txt", "secret/*"));
        assert!(matches("a1.txt", "a[0-9].txt"));
        assert!(!matches("ab.txt", "a[!b].txt"));
        assert!(matches("x?", "x[?]"));
        assert!(matches("[", "["));
        assert!(!matches("abc", "ab"));
    }
}
