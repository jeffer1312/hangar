//! Varredura da linha principal: cada commit vira candidato (partida = 1º pai, solução = o commit) ou
//! descarte com motivo. Serve para merge, squash e rebase (no rebase, só o commit com teste e código).
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use regex::Regex;
use serde::Serialize;

use super::config::RepoConfig;
use crate::copy;
use crate::suite::Category;

/// Arquivos que mudam o `setup`: o agente teria de acertá-los, senão a nota zera.
const MANIFESTS: [&str; 14] = [
    "package.json",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "uv.lock",
    "poetry.lock",
    "pyproject.toml",
    "requirements.txt",
    "Cargo.toml",
    "Cargo.lock",
    "go.mod",
    "go.sum",
    "packages.lock.json",
    "Directory.Packages.props",
];

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Candidate {
    pub id: String,
    pub commit: String,
    pub start: String,
    pub date: i64,
    pub subject: String,
    #[serde(skip)]
    pub message: String,
    /// O 1º grupo do `id_pattern` (número do PR, chave do ticket).
    pub reference: Option<String>,
    pub grade: usize,
    pub tests: Vec<String>,
    pub helpers: Vec<String>,
    pub code: Vec<String>,
    pub lines: usize,
    pub category: Option<Category>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Skipped {
    pub id: String,
    pub commit: String,
    pub date: i64,
    pub subject: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum Verdict {
    Candidate(Candidate),
    Skipped(Skipped),
}

#[derive(Debug, Serialize)]
pub(crate) struct Scan {
    pub branch: String,
    pub tip: String,
    pub tip_date: i64,
    /// Commits de `origin/<branch>` que a ponta local ainda não tem.
    pub behind: Option<usize>,
    pub items: Vec<Verdict>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Range {
    pub since: Option<String>,
    pub until: Option<String>,
}

/// Onde cada commit já está: `cases/<id>`, `drafts/<id>` ou `drafts/discarded.toml`.
pub(crate) type Known = BTreeMap<String, String>;

struct Change {
    status: char,
    old_mode: String,
    new_mode: String,
    old_path: String,
    path: String,
}

impl Scan {
    pub(crate) fn candidates(&self) -> impl Iterator<Item = &Candidate> {
        self.items.iter().filter_map(|item| if let Verdict::Candidate(candidate) = item { Some(candidate) } else { None })
    }

    pub(crate) fn skipped(&self) -> impl Iterator<Item = &Skipped> {
        self.items.iter().filter_map(|item| if let Verdict::Skipped(skipped) = item { Some(skipped) } else { None })
    }
}

/// Como o caso se chama: o 1º grupo do `id_pattern` (ou o SHA curto), com o repositório na frente quando a suíte
/// tem mais de um.
pub(crate) struct Naming<'a> {
    pub repo_name: &'a str,
    pub pattern: Option<&'a Regex>,
    pub prefix_repo: bool,
}

impl Naming<'_> {
    fn of(&self, message: &str, commit: &str) -> (Option<String>, String) {
        let reference = self.pattern.and_then(|pattern| pattern.captures(message)).and_then(|captures| captures.get(1)).map(|found| found.as_str().to_owned());
        let base = reference.clone().unwrap_or_else(|| commit.get(..12).unwrap_or(commit).to_owned());
        let id = case_id(&if self.prefix_repo { format!("{}-{base}", self.repo_name) } else { base }, commit);
        (reference, id)
    }
}

/// `wanted`: só esses commits (id do caso ou SHA de 7+ dígitos); os outros nem entram na saída.
///
/// # Errors
///
/// Branch que não existe no clone ou `git` que falhou.
pub(crate) async fn scan(clone: &Path, repo: &RepoConfig, naming: &Naming<'_>, known: &Known, range: &Range, wanted: Option<&[String]>) -> Result<Scan, String> {
    let git = |args: Vec<String>| async move { copy::git(clone, &args).await.map(|out| String::from_utf8_lossy(&out).into_owned()).map_err(|error| error.to_string()) };
    let tip = git(vec!["rev-parse".into(), "--verify".into(), format!("{}^{{commit}}", repo.branch)])
        .await
        .map_err(|error| format!("branch {} no clone {}: {error}", repo.branch, clone.display()))?
        .trim()
        .to_owned();
    let tip_date = git(vec!["log".into(), "-1".into(), "--format=%ct".into(), tip.clone()]).await?.trim().parse().unwrap_or(0);
    let remote = format!("refs/remotes/origin/{}", repo.branch);
    let behind = match git(vec!["rev-parse".into(), "--verify".into(), "--quiet".into(), remote.clone()]).await {
        Ok(_) => git(vec!["rev-list".into(), "--count".into(), format!("{tip}..{remote}")]).await?.trim().parse().ok(),
        Err(_) => None,
    };
    let mainline: std::collections::HashSet<String> = git(vec!["rev-list".into(), "--first-parent".into(), tip.clone()]).await?.lines().map(str::to_owned).collect();
    let reverts = reverted(&git(vec!["log".into(), "--format=%B".into(), "--grep=This reverts commit".into(), tip.clone()]).await?);
    let mut log_args = vec!["log".to_owned(), "--first-parent".to_owned(), "--format=%H%x1f%P%x1f%ct%x1f%s%x1f%B%x1e".to_owned()];
    log_args.extend(range.since.iter().map(|since| format!("--since={since}")));
    log_args.extend(range.until.iter().map(|until| format!("--until={until}")));
    log_args.push(tip.clone());
    let log = git(log_args).await?;
    let mut items = Vec::new();
    for record in log.split('\u{1e}').map(|record| record.trim_start_matches('\n')).filter(|record| !record.is_empty()) {
        let fields: Vec<&str> = record.splitn(5, '\u{1f}').collect();
        let [commit, parents, date, subject, message] = fields.as_slice() else { continue };
        let date: i64 = date.parse().unwrap_or(0);
        let (reference, id) = naming.of(message, commit);
        if let Some(wanted) = wanted
            && !wanted.iter().any(|want| *want == id || (want.len() >= 7 && commit.starts_with(want.as_str())))
        {
            continue;
        }
        let skip = |reason: String| Verdict::Skipped(Skipped { id: id.clone(), commit: (*commit).to_owned(), date, subject: (*subject).to_owned(), reason });
        if let Some(place) = known.get(*commit) {
            items.push(skip(format!("já em {place}")));
            continue;
        }
        let parents: Vec<&str> = parents.split_whitespace().collect();
        let verdict = match parents.as_slice() {
            [] => skip("primeiro commit, sem partida".to_owned()),
            [_, _, _, ..] => skip(format!("merge com {} pais", parents.len())),
            [_, second] if mainline.contains(*second) || is_reverse_merge(subject, &repo.branch) => {
                skip("merge invertido: a linha principal entrou no trabalho local".to_owned())
            }
            [start, ..] => {
                let changes = changes(clone, start, commit).await?;
                let lines = lines(&git(vec!["diff".into(), "--numstat".into(), "-z".into(), "-M".into(), (*start).to_owned(), (*commit).to_owned()]).await?, repo);
                let info = Info { commit, start, date, subject, message, reverted: reverts.contains(*commit), reference, id: id.clone() };
                match classify(repo, &changes, lines, info) {
                    // Só quem virou candidato paga a consulta de atributos.
                    Ok(candidate) => match lfs_paths(clone, commit, &changes).await?.into_iter().next() {
                        Some(path) => skip(format!("{path} está no Git LFS")),
                        None => Verdict::Candidate(candidate),
                    },
                    Err(reason) => skip(reason),
                }
            }
        };
        items.push(verdict);
    }
    Ok(Scan { branch: repo.branch.clone(), tip, tip_date, behind, items })
}

struct Info<'a> {
    commit: &'a str,
    start: &'a str,
    date: i64,
    subject: &'a str,
    message: &'a str,
    reverted: bool,
    reference: Option<String>,
    id: String,
}

/// O candidato, ou o motivo do descarte.
fn classify(repo: &RepoConfig, changes: &[Change], lines: usize, info: Info<'_>) -> Result<Candidate, String> {
    let (mut tests, mut helpers, mut code) = (Vec::new(), Vec::new(), Vec::new());
    let mut grades = BTreeSet::new();
    let mut manifests = Vec::new();
    for change in changes {
        if change.old_mode == "160000" || change.new_mode == "160000" {
            return Err(format!("submódulo em {}", change.path));
        }
        let matches = |globs: &super::config::Globs| globs.matches(&change.path) || globs.matches(&change.old_path);
        let test_grade = repo.grades.iter().position(|grade| matches(&grade.tests));
        let kept = match test_grade {
            Some(grade) => {
                grades.insert(grade);
                Some(("teste", &mut tests))
            }
            None if matches(&repo.helpers) => Some(("auxiliar", &mut helpers)),
            None => None,
        };
        if let Some((kind, list)) = kept {
            if matches!(change.status, 'R' | 'D') {
                return Err(format!("{kind} apagado ou renomeado: {}", change.old_path));
            }
            if change.new_mode == "120000" {
                return Err(format!("{kind} é link simbólico: {}", change.path));
            }
            list.push(change.path.clone());
        } else if !repo.ignore.matches(&change.path) {
            code.push(change.path.clone());
        }
        let name = change.path.rsplit('/').next().unwrap_or(&change.path);
        if MANIFESTS.contains(&name) || name.ends_with(".csproj") {
            manifests.push(change.path.clone());
        }
    }
    if tests.is_empty() {
        return Err("sem teste".to_owned());
    }
    if code.is_empty() {
        return Err("sem código fora de teste e auxiliar".to_owned());
    }
    if grades.len() > 1 {
        return Err("testes de mais de um comando de nota".to_owned());
    }
    let grade_at = grades.into_iter().next().unwrap_or_default();
    let grade = &repo.grades[grade_at];
    let files = tests.len() + helpers.len() + code.len();
    if files > repo.max_files {
        return Err(format!("{files} arquivos (máximo {})", repo.max_files));
    }
    if lines > repo.max_lines {
        return Err(format!("{lines} linhas (máximo {})", repo.max_lines));
    }
    let prefix = grade.test_prefix();
    for test in &tests {
        if !test.starts_with(&prefix) {
            return Err(format!("teste {test} fora do cwd {}", grade.cwd));
        }
        if !shell_safe(test) {
            return Err(format!("caminho de teste com caractere de shell: {test}"));
        }
    }
    let mut warnings = Vec::new();
    if !manifests.is_empty() {
        warnings.push(format!("muda dependências ({}): o agente tem de acertá-las, senão o setup da nota falha", manifests.join(", ")));
    }
    if !helpers.is_empty() {
        warnings.push(format!("auxiliares mudados vão para a cópia do agente; confira se não entregam a solução: {}", helpers.join(", ")));
    }
    if info.reverted {
        warnings.push("a mudança foi revertida depois na linha principal".to_owned());
    }
    let category = grade.category.or_else(|| suggested_category(repo, &code));
    Ok(Candidate {
        id: info.id,
        commit: info.commit.to_owned(),
        start: info.start.to_owned(),
        date: info.date,
        subject: info.subject.to_owned(),
        message: info.message.trim().to_owned(),
        reference: info.reference,
        grade: grade_at,
        tests,
        helpers,
        code,
        lines,
        category,
        warnings,
    })
}

/// `Merge branch 'main' of …` e afins: o `git pull` na própria linha principal.
fn is_reverse_merge(subject: &str, branch: &str) -> bool {
    let rest = subject.strip_prefix("Merge remote-tracking branch '").or_else(|| subject.strip_prefix("Merge branch '"));
    rest.and_then(|rest| rest.split_once('\''))
        .is_some_and(|(merged, _)| merged.strip_prefix("origin/").unwrap_or(merged) == branch.strip_prefix("origin/").unwrap_or(branch))
}

/// Sem aspas no `{tests}` expandido nem no `cd` do `cwd`: o caso vale no `sh` e no `cmd`.
pub(crate) fn shell_safe(path: &str) -> bool {
    path.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/' | b'+' | b'@' | b'=' | b','))
}

/// Id no formato do `case.toml` (letras, dígitos, `.`, `_`, `-`, até 40, sem `__`).
pub(crate) fn case_id(text: &str, commit: &str) -> String {
    let mut id: String = text.chars().map(|char| if char.is_ascii() && crate::suite::id_byte(char as u8) { char } else { '-' }).collect();
    while id.contains("__") {
        id = id.replace("__", "_");
    }
    let id: String = id.trim_matches('-').chars().take(crate::suite::MAX_ID).collect();
    if id.is_empty() { commit.chars().take(12).collect() } else { id }
}

fn suggested_category(repo: &RepoConfig, code: &[String]) -> Option<Category> {
    let front = code.iter().filter(|path| repo.front.matches(path)).count();
    let back = code.iter().filter(|path| repo.back.matches(path)).count();
    match front.cmp(&back) {
        std::cmp::Ordering::Greater => Some(Category::Front),
        std::cmp::Ordering::Less => Some(Category::Back),
        std::cmp::Ordering::Equal => None,
    }
}

fn reverted(log: &str) -> BTreeSet<String> {
    let Ok(pattern) = Regex::new(r"This reverts commit ([0-9a-f]{40})") else { return BTreeSet::new() };
    pattern.captures_iter(log).filter_map(|captures| captures.get(1)).map(|found| found.as_str().to_owned()).collect()
}

/// `git diff --raw -z -M`: status, modos e caminhos (o de antes e o de depois na renomeação).
async fn changes(clone: &Path, start: &str, commit: &str) -> Result<Vec<Change>, String> {
    let raw = copy::git(clone, ["diff", "--raw", "-z", "-M", "--no-abbrev", start, commit]).await.map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&raw);
    let mut tokens = text.split('\0').filter(|token| !token.is_empty());
    let mut out = Vec::new();
    while let Some(meta) = tokens.next() {
        let fields: Vec<&str> = meta.trim_start_matches(':').split_whitespace().collect();
        let [old_mode, new_mode, _, _, status] = fields.as_slice() else { return Err(format!("git diff --raw fora do formato: {meta:?}")) };
        let status = status.chars().next().unwrap_or('M');
        let first = tokens.next().unwrap_or_default().to_owned();
        let (old_path, path) = if matches!(status, 'R' | 'C') { (first, tokens.next().unwrap_or_default().to_owned()) } else { (first.clone(), first) };
        out.push(Change { status, old_mode: (*old_mode).to_owned(), new_mode: (*new_mode).to_owned(), old_path, path });
    }
    Ok(out)
}

/// Linhas somadas (`+` e `-`) fora do `ignore`; binário conta 0.
fn lines(numstat: &str, repo: &RepoConfig) -> usize {
    let mut tokens = numstat.split('\0');
    let mut total = 0;
    while let Some(token) = tokens.next() {
        if token.is_empty() {
            continue;
        }
        let mut parts = token.splitn(3, '\t');
        let (added, deleted, path) = (parts.next().unwrap_or("-"), parts.next().unwrap_or("-"), parts.next().unwrap_or(""));
        let path = if path.is_empty() {
            tokens.next();
            tokens.next().unwrap_or_default()
        } else {
            path
        };
        if repo.ignore.matches(path) {
            continue;
        }
        total += added.parse::<usize>().unwrap_or(0) + deleted.parse::<usize>().unwrap_or(0);
    }
    total
}

/// Caminhos com `filter=lfs` no commit: a cópia leria só o ponteiro.
async fn lfs_paths(clone: &Path, commit: &str, changes: &[Change]) -> Result<BTreeSet<String>, String> {
    if changes.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut args = vec!["check-attr".to_owned(), "-z".to_owned(), format!("--source={commit}"), "filter".to_owned(), "--".to_owned()];
    args.extend(changes.iter().map(|change| change.path.clone()));
    let out = match copy::git(clone, &args).await {
        Ok(out) => out,
        // `check-attr --source` nasceu no git 2.40; antes dele, o `.gitattributes` da raiz do commit.
        Err(error) if error.to_string().contains("source") => return lfs_by_root_attributes(clone, commit, changes).await,
        Err(error) => return Err(error.to_string()),
    };
    let text = String::from_utf8_lossy(&out);
    let fields: Vec<&str> = text.split('\0').collect();
    Ok(fields.chunks(3).filter(|chunk| chunk.len() == 3 && chunk[2] == "lfs").map(|chunk| chunk[0].to_owned()).collect())
}

async fn lfs_by_root_attributes(clone: &Path, commit: &str, changes: &[Change]) -> Result<BTreeSet<String>, String> {
    let spec = format!("{commit}:.gitattributes");
    let Ok(text) = copy::git(clone, ["show", spec.as_str()]).await else { return Ok(BTreeSet::new()) };
    let patterns: Vec<String> = String::from_utf8_lossy(&text)
        .lines()
        .filter(|line| line.split_whitespace().skip(1).any(|attribute| attribute == "filter=lfs"))
        .filter_map(|line| line.split_whitespace().next())
        .map(|pattern| match pattern.strip_prefix('/') {
            Some(rooted) => rooted.to_owned(),
            None if pattern.contains('/') => pattern.to_owned(),
            None => format!("**/{pattern}"),
        })
        .collect();
    let globs = super::config::Globs::parse("filter=lfs do .gitattributes", &patterns)?;
    Ok(changes.iter().filter(|change| globs.matches(&change.path)).map(|change| change.path.clone()).collect())
}
