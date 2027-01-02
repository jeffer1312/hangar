//! Pacote do git para continuar a sessão noutra máquina: bundle com os commits locais e dois retratos
//! (I = índice, W = pasta) que nunca viram ref nem mexem no índice, na pasta ou no stash da origem.
use hangar_workspace::process::{self, Output};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

/// Teto do pacote num pedido só: o corpo máximo que o destino aceita. Em partes vale o `intake::MAX_WHOLE_BYTES`.
pub const MAX_PACKAGE_BYTES: u64 = 100 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(600);
const LARGEST_SHOWN: usize = 10;
/// A base de quem só conta com o que o origin publicou.
const PUBLISHED: &str = "--remotes=origin";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitManifest {
    pub id: String,
    /// Vazio = HEAD solto.
    pub branch: Option<String>,
    pub tip: String,
    pub index: String,
    pub worktree: String,
    pub origin: String,
    /// Vai vazio: ninguém compara, mas a versão anterior recusa o manifesto sem o campo.
    pub bundle_sha256: String,
    pub bytes: u64,
    /// O estado exato da pasta (commit, stage e arquivos): duas sessões com o mesmo estado saíram da mesma pasta.
    #[serde(default)]
    pub state: Option<String>,
}

#[derive(Debug)]
pub struct Export {
    pub bundle: PathBuf,
    pub manifest: GitManifest,
}

/// O que o pacote de uma cópia leva além do manifesto.
#[derive(Debug)]
pub struct Sent {
    /// Os arquivos que o commit de agora não tem.
    pub added: Vec<String>,
    /// O `disk_digest` da origem, que a cópia precisa repetir.
    pub disk: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BranchChange {
    /// HEAD solto ou branch que já estava no commit.
    Untouched,
    Created,
    Advanced { from: String },
}

/// O que o import fez em B, guardado no registro para o desfazer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Imported {
    pub repo: PathBuf,
    pub dest: PathBuf,
    pub id: String,
    pub branch: Option<String>,
    pub change: BranchChange,
    pub tip: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LargeFile {
    pub path: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, thiserror::Error)]
#[error("{code}: {detail}")]
pub struct GitError {
    pub code: &'static str,
    pub detail: String,
    /// Só em `machine_move_git_too_big`.
    pub largest: Vec<LargeFile>,
    /// O que o desfazer não conseguiu voltar.
    pub not_undone: Vec<String>,
}

pub const IN_PROGRESS: &str = "machine_move_git_in_progress";
pub const SUBMODULE: &str = "machine_move_git_submodule";
pub const LFS: &str = "machine_move_git_lfs";
pub const ALTERED: &str = "machine_move_git_altered";
pub const SPARSE: &str = "machine_move_git_sparse";
pub const NO_ORIGIN: &str = "machine_move_git_no_origin";
pub const EMPTY: &str = "machine_move_git_empty";
pub const TOO_BIG: &str = "machine_move_git_too_big";
pub const BASE_MISSING: &str = "machine_move_git_base_missing";
pub const BRANCH_DIVERGED: &str = "machine_move_git_branch_diverged";
pub const BRANCH_CHECKED_OUT: &str = "machine_move_git_branch_checked_out";
pub const DEST_EXISTS: &str = "machine_move_git_dest_exists";
pub const INVALID: &str = "machine_move_git_invalid_manifest";
pub const VERIFY_FAILED: &str = "machine_move_git_verify_failed";
pub const UNDO_INCOMPLETE: &str = "machine_move_git_undo_incomplete";
pub const FAILED: &str = "machine_move_git_failed";

impl GitError {
    pub fn new(code: &'static str, detail: impl Into<String>) -> Self {
        GitError { code, detail: detail.into(), largest: Vec::new(), not_undone: Vec::new() }
    }
}

pub(crate) fn fail(code: &'static str, detail: impl Into<String>) -> GitError {
    GitError::new(code, detail)
}

pub(crate) type Result<T> = std::result::Result<T, GitError>;

pub(crate) fn git(cwd: &Path) -> Command {
    let mut c = process::git_command(None);
    // GIT_DIR e afins herdados do processo trocariam o repositório de todos os comandos.
    for var in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY"] {
        c.env_remove(var);
    }
    c.arg("-C").arg(cwd)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "submodule.recurse=false"])
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    c
}

pub(crate) fn run(c: &mut Command) -> Result<Output> {
    process::run_program(c, TIMEOUT).map_err(|e| fail(FAILED, e.detail.as_str().unwrap_or("git falhou").to_owned()))
}

pub(crate) fn ok(c: &mut Command) -> Result<String> {
    let out = run(c)?;
    if out.code != 0 {
        return Err(fail(FAILED, hangar_workspace::git::scrub(&out.reason("git falhou"))));
    }
    Ok(out.stdout.trim_end_matches('\n').to_owned())
}

pub(crate) fn git_ok(cwd: &Path, args: &[&str]) -> Result<String> {
    ok(git(cwd).args(args))
}

/// Ref ou commit; None quando não existe.
pub(crate) fn resolve(cwd: &Path, rev: &str) -> Result<Option<String>> {
    let out = run(git(cwd).args(["rev-parse", "-q", "--verify", "--end-of-options", rev]))?;
    Ok((out.code == 0).then(|| out.stdout.trim().to_owned()))
}

/// Caminhos dentro do .git, na ordem pedida. Saída fora de UTF-8 vira erro: nunca agir num caminho corrompido.
fn git_paths(cwd: &Path, names: &[&str]) -> Result<Vec<PathBuf>> {
    let mut c = git(cwd);
    c.args(["rev-parse", "--path-format=absolute"]);
    for n in names {
        c.args(["--git-path", n]);
    }
    let out = ok(&mut c)?;
    if out.contains('\u{FFFD}') {
        return Err(fail(FAILED, "caminho do repositório fora de UTF-8"));
    }
    let paths: Vec<PathBuf> = out.lines().map(PathBuf::from).collect();
    if paths.len() != names.len() {
        return Err(fail(FAILED, "git rev-parse --git-path respondeu fora do esperado"));
    }
    Ok(paths)
}

fn has_gitlink(staged: &str) -> bool {
    staged.split('\0').any(|e| e.starts_with("160000 "))
}

/// Recusas da origem, antes de qualquer efeito.
pub fn check(git_cwd: &Path) -> Result<()> {
    if resolve(git_cwd, "HEAD^{commit}")?.is_none() {
        return Err(fail(EMPTY, "o repositório ainda não tem commit"));
    }
    let names = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply", "BISECT_LOG"];
    for (name, path) in names.iter().zip(git_paths(git_cwd, &names)?) {
        if path.exists() {
            return Err(fail(IN_PROGRESS, format!("termine ou aborte a operação em andamento ({name})")));
        }
    }
    if !git_ok(git_cwd, &["ls-files", "-u", "-z"])?.is_empty() {
        return Err(fail(IN_PROGRESS, "há arquivos em conflito"));
    }
    if has_gitlink(&git_ok(git_cwd, &["ls-files", "-s", "-z"])?) {
        return Err(fail(SUBMODULE, "repositório com submódulo"));
    }
    // Repositório dentro da pasta aparece como "pasta/" e entraria no retrato como submódulo.
    if untracked(git_cwd)?.iter().any(|entry| entry.ends_with('/')) {
        return Err(fail(SUBMODULE, "há um repositório git dentro da pasta"));
    }
    let sparse = run(git(git_cwd).args(["config", "--type=bool", "core.sparseCheckout"]))?;
    if sparse.stdout.trim() == "true" {
        return Err(fail(SPARSE, "sparse checkout ligado"));
    }
    check_lfs(git_cwd)?;
    origin_url(git_cwd)?;
    // Sem refs do origin, --not --remotes=origin não exclui nada e o histórico inteiro iria no pacote.
    if git_ok(git_cwd, &["for-each-ref", "--count=1", "refs/remotes/origin/"])?.is_empty() {
        return Err(fail(NO_ORIGIN, "origin nunca buscado"));
    }
    Ok(())
}

/// LFS em qualquer .gitattributes do stage ou da pasta (rastreado ou novo) e no info/attributes.
fn check_lfs(cwd: &Path) -> Result<()> {
    for scope in ["--cached", "--untracked"] {
        let found = run(git(cwd).args(["grep", "-q", scope, "-e", "filter=lfs", "--", ":(glob)**/.gitattributes"]))?;
        match found.code {
            0 => return Err(fail(LFS, "repositório com Git LFS")),
            1 => {}
            _ => return Err(fail(FAILED, hangar_workspace::git::scrub(&found.reason("git grep falhou")))),
        }
    }
    let info = git_paths(cwd, &["info/attributes"])?.remove(0);
    if fs::read_to_string(info).unwrap_or_default().contains("filter=lfs") {
        return Err(fail(LFS, "repositório com Git LFS"));
    }
    Ok(())
}

/// Os arquivos novos que o git não ignora, relativos à raiz.
pub fn untracked(root: &Path) -> Result<Vec<String>> {
    paths(root, &["ls-files", "--others", "--exclude-standard", "-z"])
}

/// Os que estão no stage e o commit não tem.
pub fn staged_new(root: &Path) -> Result<Vec<String>> { paths(root, &["diff-index", "--cached", "--name-only", "--no-renames", "--diff-filter=A", "-z", "HEAD"]) }

/// A resposta de um git que sai com 0 para sim e 1 para não.
fn yes_or_no(out: &Output, failed: &str) -> Result<bool> {
    match out.code {
        0 => Ok(true),
        1 => Ok(false),
        _ => Err(fail(FAILED, hangar_workspace::git::scrub(&out.reason(failed)))),
    }
}

/// O que o checkout tem no disco: os versionados e os novos que o git não ignora, entrando nos submódulos e nos repositórios de
/// dentro pelo que está na pasta deles, e não pelo commit anotado.
#[derive(Debug, Default)]
pub struct Tree {
    /// A raiz e os repositórios de dentro.
    pub repos: Vec<PathBuf>,
    /// Os de dentro que nenhum commit de quem os contém anota, relativos à raiz e com `/` no fim.
    pub loose: Vec<String>,
    /// Relativos à raiz; `true` é o que nenhum commit tem. O versionado que já saiu do disco continua aqui.
    pub files: BTreeMap<String, bool>,
}

pub fn tree(root: &Path) -> Result<Tree> {
    let mut walk = Walk { root, links: HashMap::new(), known: HashSet::new(), tree: Tree::default() };
    walk.enter("", false)?;
    Ok(walk.tree)
}

struct Walk<'a> {
    root: &'a Path,
    /// As pastas já olhadas, e se cada uma é um link.
    links: HashMap<String, bool>,
    /// Os repositórios em que já se entrou, como o `repository_of` os chama.
    known: HashSet<String>,
    tree: Tree,
}

impl Walk<'_> {
    /// `inside`: a pasta do repositório, com `/` no fim; vazio é a raiz. `loose`: o projeto não o versiona, e por isso nem o que
    /// ele tem em commit foi entregue junto com o projeto.
    fn enter(&mut self, inside: &str, loose: bool) -> Result<()> {
        let repo = self.root.join(inside);
        // Com o `.git` da pasta estragado, quem responderia é o repositório de cima.
        if !git_ok(&repo, &["rev-parse", "--show-prefix"])?.is_empty() {
            return Err(fail(SUBMODULE, format!("{inside} não é um repositório inteiro")));
        }
        // Outra worktree de um repositório que já vai é outro checkout do mesmo código.
        if !self.known.insert(repository_of(&repo)?) && loose { return Ok(()); }
        if loose { self.tree.loose.push(inside.to_owned()); }
        let committed = match resolve(&repo, "HEAD^{commit}")? {
            Some(head) => git_ok(&repo, &["ls-tree", "-r", "-z", &head])?,
            None => String::new(),
        };
        // `true`: o commit anota um submódulo, e não o conteúdo de um arquivo com esse nome.
        let committed: HashMap<&str, bool> = committed.split('\0').filter_map(|entry| entry.split_once('\t')).map(|(kind, name)| (name, kind.starts_with("160000 "))).collect();
        let mut nested = Vec::new();
        let staged = git_ok(&repo, &["ls-files", "--stage", "-z"])?;
        for (kind, name) in staged.split('\0').filter_map(|entry| entry.split_once('\t')) {
            let path = format!("{inside}{name}");
            if self.beyond_link(&path) { continue; }
            let folder = fs::symlink_metadata(self.root.join(&path)).is_ok_and(|meta| meta.is_dir());
            let new = loose || committed.get(name) != Some(&folder);
            if folder && kind.starts_with("160000 ") { nested.push((path, new)); } else { self.tree.files.insert(path, new); }
        }
        for name in untracked(&repo)? {
            match name.strip_suffix('/') {
                Some(folder) => nested.push((format!("{inside}{folder}"), true)),
                None => { self.tree.files.insert(format!("{inside}{name}"), true); }
            }
        }
        self.tree.repos.push(repo);
        for (path, loose) in nested {
            let folder = self.root.join(&path);
            if fs::symlink_metadata(folder.join(".git")).is_ok() {
                self.enter(&format!("{path}/"), loose)?;
            } else if fs::read_dir(&folder).map_err(|e| fail(FAILED, format!("ler {path}: {e}")))?.next().is_some() {
                return Err(fail(SUBMODULE, format!("o submódulo {path} não foi iniciado, e a pasta dele tem arquivos que o git não lista")));
            }
        }
        Ok(())
    }

    /// Uma pasta do caminho virou link: o git dá o arquivo por apagado, e o que se leria é de outro lugar.
    fn beyond_link(&mut self, path: &str) -> bool {
        path.match_indices('/').any(|(at, _)| {
            let folder = &path[..at];
            if let Some(known) = self.links.get(folder) { return *known; }
            let link = fs::symlink_metadata(self.root.join(folder)).is_ok_and(|meta| meta.is_symlink());
            self.links.insert(folder.to_owned(), link);
            link
        })
    }
}

/// A pasta do repositório, a mesma para todas as worktrees dele.
pub fn repository_of(cwd: &Path) -> Result<String> {
    let dir = git_ok(cwd, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    Ok(dir.strip_suffix("/.git").unwrap_or(&dir).to_owned())
}

/// Algum arquivo de `patterns` cita a palavra `word`, contando os novos.
pub fn mentions(root: &Path, word: &str, patterns: &[&str]) -> Result<bool> {
    let found = run(git(root).args(["-c", "submodule.recurse=false", "grep", "-qwF", "--untracked", "-e", word, "--"]).args(patterns))?;
    yes_or_no(&found, "git grep falhou")
}

/// Algum arquivo de `files`, de `folder` para dentro e contando os novos, casa com a expressão. Ela vai pela entrada: pode ser longa.
pub fn matches(folder: &Path, expression: &str, files: &[&str]) -> Result<bool> {
    let found = process::run_program_with_input(git(folder).args(["grep", "-qE", "--untracked", "-f", "-", "--"]).args(files), expression.as_bytes(), TIMEOUT)
        .map_err(|e| fail(FAILED, e.detail.as_str().unwrap_or("git falhou").to_owned()))?;
    yes_or_no(&found, "git grep falhou")
}

/// Os caminhos que o git lista com `-z`.
pub(crate) fn paths(root: &Path, args: &[&str]) -> Result<Vec<String>> {
    Ok(git_ok(root, args)?.split('\0').filter(|path| !path.is_empty()).map(str::to_owned).collect())
}

/// Os arquivos do índice.
pub fn listed(root: &Path) -> Result<Vec<String>> { paths(root, &["ls-files", "-z"]) }

/// O que existe na pasta e o git ignora. A pasta em que nada é versionado aparece ela mesma, com `/` no fim.
pub fn all_ignored(root: &Path) -> Result<Vec<String>> { paths(root, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"]) }

/// O git ignora o arquivo. O que já está no índice não conta como ignorado.
pub fn ignored(root: &Path, path: &Path) -> Result<bool> {
    let out = run(git(root).args(["check-ignore", "-q", "--"]).arg(path))?;
    yes_or_no(&out, "git check-ignore falhou")
}

/// O resumo do que está no disco: bytes, bit de execução e destino de link. O git compara o conteúdo já convertido: filtro,
/// quebra de linha e arquivo que ele foi mandado não olhar passariam iguais. `git`: com o índice que diz quais arquivos.
pub(crate) fn disk_digest(root: &Path, git: &dyn Fn() -> Command) -> Result<String> {
    let listed = ok(git().args(["ls-files", "--cached", "-z"]))?;
    let mut all = String::new();
    for name in listed.split('\0').filter(|name| !name.is_empty()) {
        let path = root.join(name);
        let (kind, bytes) = on_disk(&path).map_err(|e| fail(FAILED, format!("ler {name}: {e}")))?;
        all.push_str(&format!("{kind} {} {name}\0", hangar_core::ids::sha256_hex(&bytes)));
    }
    Ok(hangar_core::ids::sha256_hex(all.as_bytes()))
}

fn on_disk(path: &Path) -> std::io::Result<(&'static str, Vec<u8>)> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_symlink() { return Ok(("link", fs::read_link(path)?.into_os_string().into_encoded_bytes())); }
    #[cfg(unix)]
    let runs = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o100 != 0;
    #[cfg(not(unix))]
    let runs = false;
    Ok((if runs { "program" } else { "file" }, fs::read(path)?))
}

/// O `origin` sem usuário e senha: é o que vai na oferta, no manifesto e nos registros.
pub fn origin_url(cwd: &Path) -> Result<String> {
    let out = run(git(cwd).args(["remote", "get-url", "origin"]))?;
    if out.code != 0 || out.stdout.trim().is_empty() {
        return Err(fail(NO_ORIGIN, "o repositório não tem o remoto origin"));
    }
    Ok(without_userinfo(out.stdout.trim()))
}

/// URL sem usuário e senha: o manifesto vai a outra máquina e ao registro em disco.
fn without_userinfo(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    match rest[..authority_end].rfind('@') {
        Some(at) => format!("{scheme}://{}", &rest[at + 1..]),
        None => url.to_owned(),
    }
}

/// O commit do retrato e a árvore dele.
fn snapshot_commit(git: &dyn Fn() -> Command, index: &Path, parent: &str, message: &str) -> Result<(String, String)> {
    let tree = ok(git().env("GIT_INDEX_FILE", index).arg("write-tree"))?;
    // Identidade fixa: a origem pode não ter user.email, e o retrato não é commit de ninguém.
    let commit = ok(git()
        .env("GIT_AUTHOR_NAME", "Hangar").env("GIT_AUTHOR_EMAIL", "hangar@localhost")
        .env("GIT_COMMITTER_NAME", "Hangar").env("GIT_COMMITTER_EMAIL", "hangar@localhost")
        .args(["commit-tree", "--no-gpg-sign", &tree, "-p", parent, "-m", message]))?;
    Ok((commit, tree))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.starts_with('.')
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(crate) fn out_ref(id: &str) -> String {
    format!("refs/hangar/machine-move/{id}")
}
pub(crate) fn in_ref(id: &str) -> String {
    format!("refs/hangar/machine-move-in/{id}")
}

/// Monta o bundle em `out_dir` (absoluto) sem mudar refs, índice, pasta nem stash da origem.
/// `leave`: os arquivos novos, sem commit, que ficam na origem.
pub fn export(git_cwd: &Path, id: &str, out_dir: &Path, max_bytes: u64, leave: &[String]) -> Result<Export> {
    check(git_cwd)?;
    export_unchecked(git_cwd, id, out_dir, max_bytes, leave)
}

/// Tira a ref que um `export` interrompido deixou na origem; sem ela, não faz nada.
pub fn forget_export(git_cwd: &Path, id: &str) -> Result<()> {
    if !valid_id(id) {
        return Err(fail(INVALID, "id inválido"));
    }
    git_ok(git_cwd, &["update-ref", "-d", &out_ref(id)]).map(drop)
}

/// O `export` para quem acabou de passar pelo `check`.
pub fn export_unchecked(git_cwd: &Path, id: &str, out_dir: &Path, max_bytes: u64, leave: &[String]) -> Result<Export> {
    export_with(git_cwd, id, out_dir, max_bytes, leave, &[PUBLISHED.to_owned()], false, |_, _| Ok(())).map(|(export, ())| export)
}

/// O pacote para uma cópia que já existe lá: parte dos commits que ela tem (`have`), e não do que o origin publicou.
/// Sem nenhum deles aqui, não há de onde partir.
pub fn export_from(git_cwd: &Path, id: &str, out_dir: &Path, max_bytes: u64, leave: &[String], have: &[String]) -> Result<(Export, Sent)> {
    check(git_cwd)?;
    let asked: String = have.iter().filter(|sha| is_hex(sha)).map(|sha| format!("{sha}^{{commit}}\n")).collect();
    let found = process::run_program_with_input(git(git_cwd).args(["cat-file", "--batch-check=%(objectname) %(objecttype)"]), asked.as_bytes(), TIMEOUT)
        .map_err(|e| fail(FAILED, e.detail.as_str().unwrap_or("git falhou").to_owned()))?;
    let here: Vec<String> = found.stdout.lines().filter_map(|line| line.strip_suffix(" commit")).map(str::to_owned).collect();
    if here.is_empty() {
        return Err(fail(BASE_MISSING, "a outra máquina não tem nenhum commit deste repositório em comum com esta"));
    }
    export_with(git_cwd, id, out_dir, max_bytes, leave, &here, false, |job, export| {
        let git = || { let mut git = job.git(); git.env("GIT_INDEX_FILE", &job.temp_index); git };
        let disk = disk_digest(git_cwd, &git)?;
        // Salvo depois do retrato, ele não bateria com o resumo, e a cópia regravaria tudo à toa.
        if run(git().args(["diff-files", "--quiet"]))?.code != 0 { return Err(fail(FAILED, "um arquivo mudou enquanto o pacote era montado")); }
        Ok(Sent { added: job.added(&export.manifest)?, disk })
    })
}

/// O pacote da prévia, sem teto, e o que cada um de `items` (arquivos e pastas novos) pesa nele, já comprimido.
pub fn export_weighed(git_cwd: &Path, id: &str, out_dir: &Path, items: &[String]) -> Result<(Export, BTreeMap<String, u64>)> {
    export_with(git_cwd, id, out_dir, u64::MAX, &[], &[PUBLISHED.to_owned()], true, |job, _| job.weights(items))
}

/// `weighed`: os objetos soltos saem comprimidos como no pacote. `inspect` corre com os retratos ainda no disco.
fn export_with<T>(git_cwd: &Path, id: &str, out_dir: &Path, max_bytes: u64, leave: &[String], base: &[String], weighed: bool, inspect: impl FnOnce(&ExportJob, &Export) -> Result<T>) -> Result<(Export, T)> {
    if !valid_id(id) {
        return Err(fail(INVALID, "id inválido"));
    }
    if !out_dir.is_absolute() {
        return Err(fail(INVALID, "a pasta do pacote precisa ser absoluta"));
    }
    fs::create_dir_all(out_dir).map_err(|e| fail(FAILED, format!("criar a pasta do pacote: {e}")))?;
    // Sobra de uma tentativa anterior com o mesmo id (processo que caiu no meio).
    forget_export(git_cwd, id)?;
    let [index, real] = <[PathBuf; 2]>::try_from(git_paths(git_cwd, &["index", "objects"])?)
        .map_err(|_| fail(FAILED, "git rev-parse --git-path respondeu fora do esperado"))?;
    let job = ExportJob {
        cwd: git_cwd,
        id,
        max_bytes,
        leave,
        base,
        weighed,
        temp_index: out_dir.join(format!("{id}.index")),
        bundle: out_dir.join(format!("{id}.bundle")),
        objects: out_dir.join(format!("{id}.objects")),
        real,
    };
    fs::create_dir_all(&job.objects).map_err(|e| fail(FAILED, format!("criar a pasta dos objetos: {e}")))?;
    fs::copy(&index, &job.temp_index).map_err(|e| fail(FAILED, format!("copiar o índice: {e}")))?;
    let result = job.run().and_then(|export| { let seen = inspect(&job, &export)?; Ok((export, seen)) });
    let _ = fs::remove_file(&job.temp_index);
    let _ = fs::remove_dir_all(&job.objects);
    if result.is_err() {
        let _ = fs::remove_file(&job.bundle);
    }
    result
}

struct ExportJob<'a> {
    cwd: &'a Path,
    id: &'a str,
    max_bytes: u64,
    leave: &'a [String],
    /// O que o destino já tem, e por isso não vai no pacote.
    base: &'a [String],
    weighed: bool,
    temp_index: PathBuf,
    bundle: PathBuf,
    /// Os objetos dos retratos: numa pasta à parte que lê os da origem, porque só o pacote os leva.
    objects: PathBuf,
    real: PathBuf,
}

/// A branch aberta; `None` = HEAD solto.
pub fn branch_of(cwd: &Path) -> Result<Option<String>> {
    let out = run(git(cwd).args(["symbolic-ref", "-q", "HEAD"]))?;
    if out.code != 0 {
        return Ok(None);
    }
    let full = out.stdout.trim();
    match full.strip_prefix("refs/heads/") {
        Some(b) if !b.contains('\u{FFFD}') => Ok(Some(b.to_owned())),
        _ => Err(fail(FAILED, format!("branch atual ilegível: {full}"))),
    }
}

/// A raiz da pasta de trabalho: a sessão pode estar aberta numa subpasta.
pub fn root_of(cwd: &Path) -> Result<PathBuf> { git_ok(cwd, &["rev-parse", "--show-toplevel"]).map(PathBuf::from) }

/// Solta a branch da pasta, no mesmo commit e com os arquivos como estão: a pasta que ficou não impede a sessão de voltar.
pub fn detach(cwd: &Path) -> Result<()> { git_ok(cwd, &["checkout", "-q", "--detach"]).map(drop) }

/// Dos `items` que chegaram com `files`, os que nada ignora aqui entram no `info/exclude`: a regra era só da outra máquina, e
/// sem ela o `.env` iria no próximo commit.
pub fn ignore_here(cwd: &Path, items: &[String], files: &[crate::extra::ExtraFile]) -> Result<()> {
    if files.is_empty() { return Ok(()); }
    let input = files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>().join("\0");
    let out = process::run_program_with_input(git(cwd).args(["check-ignore", "-z", "--stdin"]), input.as_bytes(), TIMEOUT)
        .map_err(|e| fail(FAILED, e.detail.as_str().unwrap_or("git falhou").to_owned()))?;
    // 1: nenhum deles é ignorado.
    if !matches!(out.code, 0 | 1) { return Err(fail(FAILED, hangar_workspace::git::scrub(&out.reason("git check-ignore falhou")))); }
    let known: std::collections::HashSet<&str> = out.stdout.split('\0').collect();
    let items = crate::extra::sorted(items);
    let seen: std::collections::BTreeSet<&str> = files.iter().filter(|file| !known.contains(file.path.as_str()))
        .filter_map(|file| crate::extra::holder(&items, &file.path)).map(|at| items[at].as_str()).filter(|item| !item.contains('\n')).collect();
    if seen.is_empty() { return Ok(()); }
    let exclude = git_paths(cwd, &["info/exclude"])?.remove(0);
    let io = |e: std::io::Error| fail(FAILED, format!("gravar as regras do que é ignorado: {e}"));
    // Em bytes e só acrescentando: as regras que a pessoa já tinha não são reescritas.
    let before = match fs::read(&exclude) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        read => read.map_err(io)?,
    };
    let rules: String = seen.into_iter().map(exclude_rule).filter(|rule| !before.split(|byte| *byte == b'\n').any(|line| line == rule.as_bytes()))
        .map(|rule| format!("{rule}\n")).collect();
    if rules.is_empty() { return Ok(()); }
    let gap = if before.is_empty() || before.ends_with(b"\n") { "" } else { "\n" };
    if let Some(dir) = exclude.parent() { fs::create_dir_all(dir).map_err(io)?; }
    fs::OpenOptions::new().create(true).append(true).open(&exclude)
        .and_then(|mut file| std::io::Write::write_all(&mut file, format!("{gap}{rules}").as_bytes())).map_err(io)
}

/// O caminho como regra que só casa com ele, a partir da raiz.
fn exclude_rule(path: &str) -> String {
    let mut rule = String::from("/");
    for c in path.chars() {
        if matches!(c, '*' | '?' | '[' | '\\') { rule.push('\\'); }
        rule.push(c);
    }
    if rule.ends_with(' ') { rule.insert(rule.len() - 1, '\\'); }
    rule
}

impl ExportJob<'_> {
    /// Lido dos retratos, e não do stage, que pode mudar durante a montagem. O do índice conta: o arquivo que saiu da pasta
    /// depois de ir ao stage viaja nele.
    fn added(&self, manifest: &GitManifest) -> Result<Vec<String>> {
        let mut all = Vec::new();
        for shot in [&manifest.index, &manifest.worktree] {
            let list = ok(self.git().args(["diff-tree", "-r", "--no-renames", "--name-only", "--diff-filter=A", "-z", &manifest.tip, shot]))?;
            all.extend(list.split('\0').filter(|path| !path.is_empty()).map(str::to_owned));
        }
        Ok(all)
    }

    fn weights(&self, items: &[String]) -> Result<BTreeMap<String, u64>> {
        let items = crate::extra::sorted(items);
        let staged = ok(self.git().env("GIT_INDEX_FILE", &self.temp_index).args(["ls-files", "-s", "-z"]))?;
        let new: Vec<(usize, &str)> = staged.split('\0').filter_map(|entry| {
            let (meta, path) = entry.split_once('\t')?;
            Some((crate::extra::holder(&items, path)?, meta.split(' ').nth(1)?))
        }).collect();
        let mut out: BTreeMap<String, u64> = items.iter().map(|item| (item.clone(), 0)).collect();
        if new.is_empty() { return Ok(out); }
        // O conteúdo que está em mais de um item segue no pacote quando só um sai: não é peso de nenhum.
        let mut owners: BTreeMap<&str, Option<usize>> = BTreeMap::new();
        for (at, sha) in new { owners.entry(sha).and_modify(|owner| if *owner != Some(at) { *owner = None; }).or_insert(Some(at)); }
        let input: String = owners.keys().map(|sha| format!("{sha}\n")).collect();
        // Só a pasta dos objetos novos: o que o repositório já tinha não pesa no pacote por causa do item.
        let sizes = process::run_program_with_input(self.git().env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES").env("GIT_NO_LAZY_FETCH", "1")
            .args(["cat-file", "--batch-check=%(objectsize:disk)"]), input.as_bytes(), TIMEOUT)
            .map_err(|e| fail(FAILED, e.detail.as_str().unwrap_or("git falhou").to_owned()))?;
        for (owner, size) in owners.values().zip(sizes.stdout.lines()) {
            if let Some(total) = owner.and_then(|at| out.get_mut(&items[at])) { *total += size.trim().parse::<u64>().unwrap_or(0); }
        }
        Ok(out)
    }

    /// O git da origem com os objetos novos na pasta à parte.
    fn git(&self) -> Command {
        let mut c = git(self.cwd);
        c.env("GIT_OBJECT_DIRECTORY", &self.objects).env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &self.real);
        c
    }

    fn run(&self) -> Result<Export> {
        let (cwd, id, temp_index, bundle) = (self.cwd, self.id, self.temp_index.as_path(), &self.bundle);
        let git = || self.git();
        let origin = origin_url(cwd)?;
        let tip = git_ok(cwd, &["rev-parse", "HEAD^{commit}"])?;
        let branch = branch_of(cwd)?;
        let (index, index_tree) = snapshot_commit(&git, temp_index, &tip, &format!("hangar machine move {id} index"))?;
        let mut add = git();
        if self.weighed { add.args(["-c", "core.looseCompression=-1"]); }
        add.env("GIT_INDEX_FILE", temp_index).args(["add", "--all", "--", ":/"]);
        // `literal`: nome com `*` ou `[` não vira padrão e não deixa outro arquivo para trás.
        for path in self.leave { add.arg(format!(":(exclude,literal){}", path.trim_end_matches('/'))); }
        ok(&mut add)?;
        // Pasta com repositório próprio dentro entra como submódulo no retrato.
        if has_gitlink(&ok(git().env("GIT_INDEX_FILE", temp_index).args(["ls-files", "-s", "-z"]))?) {
            return Err(fail(SUBMODULE, "há um repositório git dentro da pasta"));
        }
        let (worktree, worktree_tree) = snapshot_commit(&git, temp_index, &index, &format!("hangar machine move {id} worktree"))?;
        let reference = out_ref(id);
        ok(git().args(["update-ref", &reference, &worktree, ""]))?;
        let created = ok(git().args(["bundle", "create", "-q"]).arg(bundle).args([reference.as_str(), "--not"]).args(self.base));
        let dropped = ok(git().args(["update-ref", "-d", &reference, &worktree]));
        created?;
        dropped?;
        let bytes = fs::metadata(bundle).map_err(|e| fail(FAILED, format!("ler o pacote: {e}")))?.len();
        if bytes > self.max_bytes {
            let mut e = fail(TOO_BIG, format!("pacote de {bytes} bytes passa do teto de {}", self.max_bytes));
            e.largest = largest_new(&git, &worktree, self.base)?;
            return Err(e);
        }
        let mut state = crate::archive::Sha256::new();
        for part in [cwd.to_string_lossy().as_ref(), &tip, &index_tree, &worktree_tree] {
            state.update(part.as_bytes());
            state.update(b"\0");
        }
        Ok(Export {
            bundle: bundle.clone(),
            manifest: GitManifest { id: id.to_owned(), branch, tip, index, worktree, origin, bundle_sha256: String::new(), bytes, state: Some(state.hex()) },
        })
    }
}

/// Os maiores arquivos de W cujo conteúdo vai no pacote (fora do que o destino já tem).
fn largest_new(git: &dyn Fn() -> Command, worktree: &str, base: &[String]) -> Result<Vec<LargeFile>> {
    let objects = ok(git().args(["rev-list", "--objects", worktree, "--not"]).args(base))?;
    let new: std::collections::HashSet<&str> = objects.lines().filter_map(|l| l.split(' ').next()).collect();
    let tree = ok(git().args(["ls-tree", "-r", "-l", "-z", worktree]))?;
    let mut files: Vec<LargeFile> = tree.split('\0').filter_map(|entry| {
        let (meta, path) = entry.split_once('\t')?;
        let mut parts = meta.split_whitespace();
        let (_mode, kind, sha, size) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        (kind == "blob" && new.contains(sha)).then(|| LargeFile { path: path.to_owned(), bytes: size.parse().unwrap_or(0) })
    }).collect();
    files.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    files.truncate(LARGEST_SHOWN);
    Ok(files)
}

pub(crate) fn is_hex(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn validate(repo: &Path, m: &GitManifest) -> Result<()> {
    if !valid_id(&m.id) || ![&m.tip, &m.index, &m.worktree].iter().all(|s| is_hex(s)) {
        return Err(fail(INVALID, "manifesto do git inválido"));
    }
    if let Some(b) = &m.branch {
        let bad = b.starts_with('-')
            || run(git(repo).args(["check-ref-format", &format!("refs/heads/{b}")]))?.code != 0;
        if bad {
            return Err(fail(INVALID, format!("nome de branch inválido: {b}")));
        }
    }
    Ok(())
}

/// O chamador grava o registro aqui; chamado antes de cada efeito, com o que ele vai fazer.
pub type OnEffect<'a> = &'a mut dyn FnMut(&Imported) -> Result<()>;

/// Importa o pacote numa worktree nova em `dest` (que não pode existir). Falha desfaz o que fez.
/// `on_effect` vem antes de cada efeito; erro dele aborta sem o efeito. O bundle já chegou conferido no
/// sha256 do pacote inteiro: aqui não é relido.
pub fn import(repo: &Path, bundle: &Path, manifest: &GitManifest, dest: &Path, on_effect: OnEffect) -> Result<Imported> {
    validate(repo, manifest)?;
    // Absolutos: nunca começam com "-", então não viram opção do git.
    if !dest.is_absolute() || !bundle.is_absolute() {
        return Err(fail(INVALID, "o pacote e a pasta de destino precisam ser absolutos"));
    }
    if dest.exists() {
        return Err(fail(DEST_EXISTS, format!("a pasta {} já existe", dest.display())));
    }
    if run(git(repo).args(["bundle", "verify", "-q"]).arg(bundle))?.code != 0 {
        // Faltou a base: o destino está atrasado ou raso.
        ok(git(repo).args(["fetch", "--no-tags", "origin"]))?;
        let again = run(git(repo).args(["bundle", "verify", "-q"]).arg(bundle))?;
        if again.code != 0 {
            return Err(fail(BASE_MISSING, hangar_workspace::git::scrub(&again.reason("faltam commits da base"))));
        }
    }
    if let Some(b) = &manifest.branch
        && let Some(folder) = checked_out_at(repo, b)?
    {
        return Err(fail(BRANCH_CHECKED_OUT, format!("a branch {b} já está aberta em {folder}")));
    }
    let mut done = Imported {
        repo: repo.to_owned(), dest: dest.to_owned(), id: manifest.id.clone(),
        branch: manifest.branch.clone(), change: BranchChange::Untouched, tip: manifest.tip.clone(),
    };
    match import_steps(bundle, manifest, &mut done, on_effect) {
        Ok(()) => Ok(done),
        Err(mut e) => {
            if let Err(u) = undo(&done) {
                e.not_undone = u.not_undone;
            }
            Err(e)
        }
    }
}

/// O que chegou em `reference` é o retrato do manifesto: pasta, índice e commit, um em cima do outro.
pub(crate) fn check_chain(repo: &Path, reference: &str, m: &GitManifest) -> Result<()> {
    for (rev, want) in [(reference.to_owned(), &m.worktree), (format!("{reference}^1"), &m.index), (format!("{reference}^1^1"), &m.tip)] {
        if resolve(repo, &format!("{rev}^{{commit}}"))?.as_deref() != Some(want.as_str()) {
            return Err(fail(VERIFY_FAILED, format!("o pacote não traz a cadeia esperada ({rev})")));
        }
    }
    Ok(())
}

fn import_steps(bundle: &Path, m: &GitManifest, done: &mut Imported, on_effect: OnEffect) -> Result<()> {
    let repo = done.repo.clone();
    let reference = in_ref(&m.id);
    on_effect(done)?;
    ok(git(&repo).args(["fetch", "--no-tags", "-q"]).arg(bundle)
        .arg(format!("{}:{reference}", out_ref(&m.id))))?;
    check_chain(&repo, &reference, m)?;
    if let Some(b) = &m.branch {
        let full = format!("refs/heads/{b}");
        match resolve(&repo, &full)? {
            None => {
                done.change = BranchChange::Created;
                on_effect(done)?;
                git_ok(&repo, &["update-ref", &full, &m.tip, ""])?;
            }
            Some(at) if at == m.tip => {}
            Some(at) => {
                if run(git(&repo).args(["merge-base", "--is-ancestor", &at, &m.tip]))?.code != 0 {
                    return Err(fail(BRANCH_DIVERGED, format!("a branch {b} daqui divergiu da que chega")));
                }
                done.change = BranchChange::Advanced { from: at.clone() };
                on_effect(done)?;
                git_ok(&repo, &["update-ref", &full, &m.tip, &at])?;
            }
        }
    }
    let mut add = git(&repo);
    add.args(["worktree", "add", "--no-checkout"]);
    // Nome curto: com refs/heads/<b> o worktree add abre HEAD solto. Já passou pelo check-ref-format.
    match &m.branch {
        Some(b) => add.arg("--").arg(&done.dest).arg(b),
        None => add.args(["--detach", "--"]).arg(&done.dest).arg(&m.tip),
    };
    on_effect(done)?;
    ok(&mut add)?;
    // Caminho que o sistema daqui recusa sai como "error:" com código 0; o erro do git vai a quem pediu.
    let checkout = run(git(&done.dest).args(["checkout", "--no-overlay", &m.worktree, "--", ":/"]))?;
    if checkout.code != 0 || checkout.stderr.lines().any(|l| l.starts_with("error:")) {
        return Err(fail(FAILED, hangar_workspace::git::scrub(&checkout.reason("git checkout falhou"))));
    }
    git_ok(&done.dest, &["read-tree", &m.index])?;
    git_ok(&repo, &["update-ref", "-d", &reference])?;
    verify(&done.dest, m)
}

/// Pasta onde a branch está aberta neste repositório, se estiver.
pub fn checked_out_at(repo: &Path, branch: &str) -> Result<Option<String>> {
    let list = git_ok(repo, &["worktree", "list", "--porcelain", "-z"])?;
    let wanted = format!("branch refs/heads/{branch}");
    let mut folder = None;
    for field in list.split('\0') {
        if let Some(path) = field.strip_prefix("worktree ") {
            folder = Some(path.to_owned());
        } else if field == wanted {
            return Ok(folder);
        }
    }
    Ok(None)
}

/// Confere a pasta logo depois do import: HEAD, stage e arquivos iguais aos da origem.
pub fn verify(dest: &Path, m: &GitManifest) -> Result<()> {
    let head = resolve(dest, "HEAD^{commit}")?;
    if head.as_deref() != Some(m.tip.as_str()) {
        return Err(fail(VERIFY_FAILED, "HEAD diferente da origem"));
    }
    let tree_of = |rev: &str| git_ok(dest, &["rev-parse", &format!("{rev}^{{tree}}")]);
    if git_ok(dest, &["write-tree"])? != tree_of(&m.index)? {
        return Err(fail(VERIFY_FAILED, "o stage difere do da origem"));
    }
    let index = git_paths(dest, &["index"])?.remove(0);
    let temp = index.with_file_name(format!("hangar-machine-move-{}.index", m.id));
    fs::copy(&index, &temp).map_err(|e| fail(FAILED, format!("copiar o índice: {e}")))?;
    // --force: na worktree recém-criada todo arquivo veio de W; as regras de ignorar daqui não contam.
    let tree = ok(git(dest).env("GIT_INDEX_FILE", &temp).args(["add", "--all", "--force", "--", ":/"]))
        .and_then(|_| ok(git(dest).env("GIT_INDEX_FILE", &temp).arg("write-tree")));
    let _ = fs::remove_file(&temp);
    if tree? != tree_of(&m.worktree)? {
        return Err(fail(VERIFY_FAILED, "os arquivos da pasta diferem dos da origem"));
    }
    Ok(())
}

/// Desfaz o import: worktree, branch (troca condicionada) e ref privada. Repetível.
pub fn undo(done: &Imported) -> Result<()> {
    let repo = &done.repo;
    let mut not_undone = Vec::new();
    let worktree = if done.dest.exists() {
        ok(git(repo).args(["worktree", "remove", "--force", "--"]).arg(&done.dest))
    } else {
        git_ok(repo, &["worktree", "prune"])
    };
    if let Err(e) = worktree {
        not_undone.push(format!("worktree {}: {}", done.dest.display(), e.detail));
    }
    if let Some(b) = &done.branch {
        let full = format!("refs/heads/{b}");
        let back = match (&done.change, resolve(repo, &full)) {
            (BranchChange::Untouched, _) => Ok(()),
            (_, Err(e)) => Err(e.detail),
            (BranchChange::Created, Ok(None)) => Ok(()),
            (BranchChange::Created, Ok(Some(at))) if at == done.tip => {
                git_ok(repo, &["update-ref", "-d", &full, &done.tip]).map(drop).map_err(|e| e.detail)
            }
            (BranchChange::Advanced { from }, Ok(Some(at))) if at == *from => Ok(()),
            (BranchChange::Advanced { from }, Ok(Some(at))) if at == done.tip => {
                git_ok(repo, &["update-ref", &full, from, &done.tip]).map(drop).map_err(|e| e.detail)
            }
            (_, Ok(at)) => Err(format!("a branch mudou depois do import ({})", at.unwrap_or_default())),
        };
        if let Err(e) = back {
            not_undone.push(format!("branch {b}: {e}"));
        }
    }
    if let Err(e) = git_ok(repo, &["update-ref", "-d", &in_ref(&done.id)]) {
        not_undone.push(format!("ref {}: {}", in_ref(&done.id), e.detail));
    }
    if not_undone.is_empty() {
        return Ok(());
    }
    let mut e = fail(UNDO_INCOMPLETE, not_undone.join("; "));
    e.not_undone = not_undone;
    Err(e)
}
