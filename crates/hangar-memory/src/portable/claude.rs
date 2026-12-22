//! Descoberta e conversão das memórias antigas do Claude Code
//! (`~/.claude/projects/*/memory/*.md` e `~/.claude-*/projects/*/memory/*.md`)
//! para prévia e importação no formato OKF v0.2, por sessão ou em lote por projeto.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::{Component, Path, PathBuf};

use hangar_dream::project::{canonical_root, sanitize};
use hangar_dream::secrets::scrub;
use serde::Serialize;

use super::layers::{GENERAL, in_topic, supersede};
use super::{DOCUMENT_LIMIT, Entry, Imported, MAX_ENTRIES, Preview, assign_ids, build_entry, content_sig, finish, import_notes};
use crate::layer::{self, Layer};
use crate::store::{Kind, reject_symlink};
use crate::{Error, fingerprint, project};

const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_JSONL_SCAN_FILES: usize = 3;
const MAX_JSONL_SCAN_LINES: usize = 25;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ClaudeSource {
    /// Identificador estável da origem (`<conta>/<pasta>`, ex.: `.claude/-home-user-app`).
    pub source_id: String,
    /// Diretório da conta Claude no `$HOME` (ex.: `.claude`, `.claude-jr-2`).
    pub account: String,
    /// Nome da pasta dentro de `<conta>/projects/`.
    pub folder: String,
    /// Rótulo legível da pasta (sem prefixo do `$HOME`).
    pub label: String,
    /// Nome curto do projeto de destino (ex.: `hangar-dev`).
    pub project_label: String,
    /// Caminho real descoberto no disco, quando ainda existe.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_cwd: Option<String>,
    pub note_count: usize,
    pub matches_current: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ClaudeProjectGroup {
    pub project_id: String,
    pub project_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_cwd: Option<String>,
    pub total_notes: usize,
    pub existing_notes: usize,
    pub sources: Vec<ClaudeSource>,
}

/// Nota que a importação deixou de fora; o original fica onde está.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SkippedNote {
    /// Pasta de origem do Claude (`<conta>/<pasta>`); vazia em `destination_unreadable`.
    pub source: String,
    /// O arquivo ou, em `destination_unreadable`, o título da nota.
    pub file: String,
    /// `too_large`, `not_text`, `invalid`, `io` ou `destination_unreadable`.
    pub reason: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ProjectImportResult {
    /// Vazio quando a pasta do projeto existe mas não pôde ser resolvida (`error` diz por quê).
    pub project_id: String,
    pub project_label: String,
    /// Camada em que o lote entrou (`pessoal` ou `conhecimento`): é nela que o lote se desfaz.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer: Option<&'static str>,
    pub imported: usize,
    pub skipped: usize,
    pub batch: String,
    /// Origens que não puderam ser lidas ou passaram do limite de notas; nada delas foi importado.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failed_sources: Vec<String>,
    /// Arquivos que ficaram de fora sozinhos; as outras notas da pasta entraram.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped_notes: Vec<SkippedNote>,
    /// Falha ao gravar o projeto; os demais seguem e o relatório não se perde.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct GlobalImportReport {
    pub imported_notes: usize,
    pub projects: Vec<ProjectImportResult>,
    /// Fontes selecionadas que não existem mais no disco; nada delas foi importado.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing_sources: Vec<String>,
}

/// Lista pastas com memórias do Claude Code em `<home>/.claude*/projects/*/memory/`.
///
/// # Errors
/// Retorna erro quando o `$HOME` ou a pasta `projects` de uma conta não pôde ser listada:
/// uma lista parcial pareceria completa.
pub fn list_sources(home: &Path, current_cwd: &Path) -> Result<Vec<ClaudeSource>, Error> {
    let mut expected = BTreeSet::new();
    if let Some(s) = current_cwd.to_str() {
        expected.insert(sanitize(s));
    }
    if let Ok(canon) = current_cwd.canonicalize()
        && let Some(s) = canon.to_str()
    {
        expected.insert(sanitize(s));
    }
    if let Some(root) = canonical_root(current_cwd) {
        if let Some(s) = root.to_str() {
            expected.insert(sanitize(s));
        }
        if let Ok(canon) = root.canonicalize()
            && let Some(s) = canon.to_str()
        {
            expected.insert(sanitize(s));
        }
    }

    let mut sources = scan_all_sources(home, Some(&expected), false)?;
    sources.sort_by(|a, b| {
        b.matches_current
            .cmp(&a.matches_current)
            .then_with(|| b.note_count.cmp(&a.note_count))
            .then_with(|| a.project_label.to_lowercase().cmp(&b.project_label.to_lowercase()))
            .then_with(|| a.source_id.cmp(&b.source_id))
    });
    Ok(sources)
}

/// Descobre todas as memórias do Claude em todas as contas (`~/.claude*`) e agrupa por
/// projeto de destino real no Hangar (unificando worktrees e contas diferentes do mesmo repo).
///
/// # Errors
/// Retorna erro se a raiz de memória estiver inacessível ou se as pastas do Claude não puderem
/// ser listadas.
pub fn list_project_groups(
    home: &Path,
    memory_root: &Path,
) -> Result<Vec<ClaudeProjectGroup>, Error> {
    let sources = scan_all_sources(home, None, false)?;
    let mut groups: BTreeMap<String, (String, Option<String>, Vec<ClaudeSource>)> =
        BTreeMap::new();
    for src in sources {
        // A listagem só agrupa: a fonte sem destino resolvido é recusada na importação.
        let (project_id, project_label) =
            resolve_source_target(memory_root, &src).unwrap_or_else(|_| archive_target(&src));
        let entry = groups.entry(project_id).or_insert_with(|| {
            (
                project_label.clone(),
                src.resolved_cwd.clone(),
                Vec::new(),
            )
        });
        if entry.1.is_none() && src.resolved_cwd.is_some() {
            entry.1 = src.resolved_cwd.clone();
        }
        entry.2.push(src);
    }

    let mut out = Vec::with_capacity(groups.len());
    for (project_id, (project_label, resolved_cwd, mut srcs)) in groups {
        srcs.sort_by(|a, b| {
            b.note_count
                .cmp(&a.note_count)
                .then_with(|| a.source_id.cmp(&b.source_id))
        });
        let total_notes: usize = srcs.iter().map(|s| s.note_count).sum();
        let existing_notes = count_existing_notes(memory_root, &project_id);
        out.push(ClaudeProjectGroup {
            project_id,
            project_label,
            resolved_cwd,
            total_notes,
            existing_notes,
            sources: srcs,
        });
    }
    out.sort_by(|a, b| {
        b.total_notes
            .cmp(&a.total_notes)
            .then_with(|| {
                a.project_label
                    .to_lowercase()
                    .cmp(&b.project_label.to_lowercase())
            })
            .then_with(|| a.project_id.cmp(&b.project_id))
    });
    Ok(out)
}

/// Importa automaticamente os projetos/pastas selecionados do Claude para a pasta OKF certa de
/// cada projeto em `memory_root`. Se `selected_sources` for `None`, importa todos os encontrados.
///
/// # Errors
/// Retorna [Error::Invalid] para seleção vazia ou com ID malformado; ID válido cuja pasta sumiu vai
/// em `missing_sources`, mesmo que nenhuma reste; a que existe sem notas não é ausente. A falha
/// ao resolver ou gravar um projeto vai no campo `error` dele, sem descartar os já gravados.
pub fn import_by_project(
    home: &Path,
    memory_root: &Path,
    selected_sources: Option<&[String]>,
) -> Result<GlobalImportReport, Error> {
    // Na seleção, a pasta esvaziada depois da busca ainda existe: entra sem notas, não como ausente.
    let all = scan_all_sources(home, None, selected_sources.is_some())?;
    let (chosen, missing_sources): (Vec<ClaudeSource>, Vec<String>) = match selected_sources {
        None => (all, Vec::new()),
        Some(list) => {
            if list.is_empty() || list.iter().any(|id| parse_source_spec(id).is_err()) {
                return Err(Error::Invalid);
            }
            let wanted: BTreeSet<&str> = list.iter().map(String::as_str).collect();
            let filtered: Vec<ClaudeSource> = all
                .into_iter()
                .filter(|s| wanted.contains(s.source_id.as_str()) || wanted.contains(s.folder.as_str()))
                .collect();
            // A seleção veio de uma busca anterior: a pasta apagada desde então vai no relatório.
            let missing = wanted
                .iter()
                .filter(|w| {
                    !filtered
                        .iter()
                        .any(|s| s.source_id == **w || s.folder == **w)
                })
                .map(|w| (*w).to_owned())
                .collect();
            (filtered, missing)
        }
    };

    // Agrupa por projeto de destino real para fazer 1 lote/commit limpo por projeto.
    let mut by_project: BTreeMap<String, (String, Option<PathBuf>, Vec<ClaudeSource>)> =
        BTreeMap::new();
    // Pasta existente que não resolve fica fora: o ID de arquivo gravaria num acervo à parte.
    let mut unresolved: BTreeMap<String, (String, String)> = BTreeMap::new();
    for src in chosen {
        let (project_id, project_label) = match resolve_source_target(memory_root, &src) {
            Ok(target) => target,
            Err(err) => {
                unresolved
                    .entry(src.resolved_cwd.clone().unwrap_or_default())
                    .or_insert_with(|| (src.project_label.clone(), err.to_string()));
                continue;
            }
        };
        let cwd = src.resolved_cwd.as_deref().map(PathBuf::from);
        let entry = by_project
            .entry(project_id)
            .or_insert_with(|| (project_label, cwd.clone(), Vec::new()));
        if entry.1.is_none() && cwd.is_some() {
            entry.1 = cwd;
        }
        entry.2.push(src);
    }

    let homes = home_folders(home);
    let accounts: BTreeSet<String> = by_project
        .values()
        .flat_map(|(_, _, srcs)| srcs.iter().map(|s| s.account.clone()))
        .collect();
    let mut layers: BTreeMap<Layer, Routed> = BTreeMap::new();
    let (rules, skipped_rules) = user_rules(home, &accounts);
    for entry in rules {
        layers.entry(Layer::Personal).or_default().push(None, entry);
    }
    if !skipped_rules.is_empty() {
        layers.entry(Layer::Personal).or_default().skipped = skipped_rules;
    }
    let mut total_imported = 0usize;
    let mut projects = Vec::new();
    for (project_id, (project_label, cwd, srcs)) in by_project {
        let mut combined_entries = Vec::new();
        let mut seen = BTreeSet::new();
        let mut failed_sources = Vec::new();
        let mut skipped_notes = Vec::new();
        // Só as que trouxeram notas caem junto quando o projeto passa do limite.
        let mut contributed = Vec::new();
        for src in &srcs {
            let at_home = homes.contains(&src.folder);
            match read_typed(home, &src.source_id) {
                Ok((entries, skipped)) => {
                    if !entries.is_empty() {
                        contributed.push(src.source_id.clone());
                    } else if !skipped.is_empty() {
                        failed_sources.push(src.source_id.clone());
                    }
                    skipped_notes.extend(skipped);
                    for (entry, user) in entries {
                        // O que vale em todo projeto sai do projeto: o perfil do usuário e, na
                        // home, as regras; o resto da home é referência sem projeto.
                        let target = if user || (at_home && entry.kind == Kind::Decision) {
                            Layer::Personal
                        } else if at_home {
                            Layer::Knowledge
                        } else {
                            Layer::Project
                        };
                        if target != Layer::Project {
                            layers.entry(target).or_default().push(Some(&project_id), entry);
                            continue;
                        }
                        // Passar uma nota do limite basta para o `finish` recusar o projeto inteiro;
                        // várias contas do mesmo projeto não acumulam todos os corpos.
                        if combined_entries.len() > MAX_ENTRIES {
                            break;
                        }
                        push_unique(&mut combined_entries, &mut seen, entry);
                    }
                }
                Err(_) => failed_sources.push(src.source_id.clone()),
            }
        }
        // Projeto lido sem nota nova fica no relatório com zero, não como falha de leitura.
        if combined_entries.is_empty() {
            projects.push(ProjectImportResult {
                project_id,
                project_label,
                layer: None,
                imported: 0,
                skipped: 0,
                batch: String::new(),
                failed_sources,
                skipped_notes,
                error: None,
            });
            continue;
        }
        assign_ids(&mut combined_entries);
        // A falha fica no relatório: sumir com o projeto pareceria uma importação sem novidades.
        let preview = match finish(combined_entries) {
            Ok(p) => Ok(p),
            Err(Error::Invalid) => {
                failed_sources.extend(contributed);
                projects.push(ProjectImportResult {
                    project_id,
                    project_label,
                    layer: None,
                    imported: 0,
                    skipped: 0,
                    batch: String::new(),
                    failed_sources,
                    skipped_notes,
                    error: None,
                });
                continue;
            }
            Err(err) => Err(err),
        };
        let total_candidates = preview.as_ref().map_or(0, |p| p.entries.len());
        // Projetos já gravados ficam no relatório mesmo se um seguinte falhar.
        let outcome = preview.and_then(|preview| -> Result<Imported, Error> {
            let selected: Vec<String> = preview.entries.iter().map(|e| e.id.clone()).collect();
            let digest = preview.digest.clone();
            let store = match cwd.as_deref() {
                Some(path) => project::open_store(memory_root, &project_id, Some(path))?,
                None => {
                    project::open_store_with_label(memory_root, &project_id, Some(&project_label))?
                }
            };
            import_notes(&store, preview, &digest, selected)
        });
        let (batch, imported, skipped, error) = match outcome {
            Ok(done) => {
                skipped_notes.extend(done.skipped_notes);
                (done.batch, done.imported, total_candidates.saturating_sub(done.imported), None)
            }
            Err(err) => (String::new(), 0, 0, Some(err.to_string())),
        };
        total_imported += imported;
        projects.push(ProjectImportResult {
            project_id,
            project_label,
            layer: None,
            imported,
            skipped,
            batch,
            failed_sources,
            skipped_notes,
            error,
        });
    }
    // Camada sem nota não entra no relatório.
    for (layer, routed) in layers.into_iter().filter(|(_, r)| !r.entries.is_empty() || !r.skipped.is_empty()) {
        let result = import_routed(memory_root, layer, routed);
        total_imported += result.imported;
        projects.push(result);
    }
    for (project_label, error) in unresolved.into_values() {
        projects.push(ProjectImportResult {
            project_id: String::new(),
            project_label,
            layer: None,
            imported: 0,
            skipped: 0,
            batch: String::new(),
            failed_sources: Vec::new(),
            skipped_notes: Vec::new(),
            error: Some(error),
        });
    }

    Ok(GlobalImportReport {
        imported_notes: total_imported,
        projects,
        missing_sources,
    })
}

/// Lê os arquivos `.md` de `<home>/<conta>/projects/<folder>/memory/` e devolve a prévia OKF.
/// Aceita tanto `<conta>/<folder>` (ex.: `.claude/-home-user-repo`) quanto apenas `<folder>`
/// (assumindo `.claude`).
///
/// # Errors
/// Retorna [Error::Invalid] para pasta inválida ou sem notas, e [Error::NotFound] quando o diretório
/// não existe. Pasta em que nenhuma nota serviu volta sem entradas, com os motivos em `skipped_notes`.
pub fn preview_dir(home: &Path, spec: &str) -> Result<Preview, Error> {
    let (typed, skipped_notes) = read_typed(home, spec)?;
    let mut entries: Vec<Entry> = typed.into_iter().map(|(entry, _)| entry).collect();
    if entries.is_empty() && !skipped_notes.is_empty() {
        return Ok(Preview { entries, digest: String::new(), skipped_notes });
    }
    assign_ids(&mut entries);
    Ok(Preview { skipped_notes, ..finish(entries)? })
}

/// Notas que vão para uma camada, com o projeto de onde cada uma saiu.
#[derive(Default)]
struct Routed {
    entries: Vec<Entry>,
    seen: BTreeSet<String>,
    /// Projeto de origem de cada nota roteada, repetidas inclusive: toda cópia antiga é trocada.
    origins: Vec<(String, Entry)>,
    /// Arquivos de regras do usuário que não puderam ser lidos.
    skipped: Vec<SkippedNote>,
}

impl Routed {
    fn push(&mut self, project: Option<&str>, entry: Entry) {
        if let Some(project) = project {
            self.origins.push((project.to_owned(), entry.clone()));
        }
        push_unique(&mut self.entries, &mut self.seen, entry);
    }
}

fn import_routed(memory_root: &Path, layer: Layer, routed: Routed) -> ProjectImportResult {
    let mut result = ProjectImportResult {
        project_id: layer.id().unwrap_or_default(),
        project_label: layer.label().to_owned(),
        layer: Some(layer.name()),
        imported: 0,
        skipped: 0,
        batch: String::new(),
        failed_sources: Vec::new(),
        skipped_notes: routed.skipped,
        error: None,
    };
    if routed.entries.is_empty() {
        return result;
    }
    let outcome = (|| -> Result<(), Error> {
        let mut entries = routed.entries;
        let preview = if layer == Layer::Knowledge {
            in_topic(entries, GENERAL)?
        } else {
            assign_ids(&mut entries);
            finish(entries)?
        };
        let total = preview.entries.len();
        let selected = preview.entries.iter().map(|e| e.id.clone()).collect();
        let digest = preview.digest.clone();
        let Imported { batch, imported, skipped_notes } =
            import_notes(&layer::open(memory_root, layer)?, preview, &digest, selected)?;
        result.imported = imported;
        result.skipped = total.saturating_sub(imported);
        result.skipped_notes.extend(skipped_notes);
        result.batch.clone_from(&batch);
        if !batch.is_empty() {
            let origins: Vec<(String, &Entry)> =
                routed.origins.iter().map(|(p, e)| (p.clone(), e)).collect();
            supersede(memory_root, layer, &batch, &origins)?;
        }
        Ok(())
    })();
    if let Err(err) = outcome {
        result.error = Some(err.to_string());
    }
    result
}

/// Nomes que a pasta da home recebe em `projects/`, pelo caminho dado e pelo real.
fn home_folders(home: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for path in [Some(home.to_path_buf()), home.canonicalize().ok()].into_iter().flatten() {
        if let Some(s) = path.to_str() {
            out.insert(sanitize(s));
        }
    }
    out
}

/// `rules/memoria-do-usuario.md` das contas, uma nota por seção `## `. O `rules/` de uma conta
/// pode ser link para o de outra: segue o link só dentro da home e lê cada arquivo real uma vez.
fn user_rules(home: &Path, accounts: &BTreeSet<String>) -> (Vec<Entry>, Vec<SkippedNote>) {
    const FILE: &str = "memoria-do-usuario.md";
    let Ok(root) = home.canonicalize() else {
        return (Vec::new(), Vec::new());
    };
    let mut read = BTreeSet::new();
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    let mut seen = BTreeSet::new();
    for account in accounts {
        let Ok(path) = home.join(account).join("rules").join(FILE).canonicalize() else {
            continue;
        };
        if !path.starts_with(&root) || !read.insert(path.clone()) {
            continue;
        }
        let source = format!("{account}/rules");
        let raw = match read_note_text(&path) {
            Ok(Some(raw)) => raw,
            Ok(None) => continue,
            Err(reason) => {
                skipped.push(SkippedNote { source, file: FILE.to_owned(), reason });
                continue;
            }
        };
        for (title, body) in rule_sections(&raw) {
            let name = format!("claude:rules/{FILE}#{title}");
            match build_entry(Some(&name), scrub(&title).into_owned(), scrub(&body).into_owned(), Kind::Decision) {
                Ok(entry) => push_unique(&mut out, &mut seen, entry),
                Err(_) => push_skipped(&mut skipped, &source, FILE, refused(&body)),
            }
        }
    }
    warn_skipped(&skipped);
    (out, skipped)
}

/// O texto de um arquivo do Claude, ou por que ele fica de fora. `None` = vazio, link ou não é arquivo.
fn read_note_text(path: &Path) -> Result<Option<String>, &'static str> {
    let meta = fs::symlink_metadata(path).map_err(|_| "io")?;
    if meta.is_symlink() || !meta.is_file() || meta.len() == 0 {
        return Ok(None);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err("too_large");
    }
    let raw = String::from_utf8(fs::read(path).map_err(|_| "io")?).map_err(|_| "not_text")?;
    if raw.contains('\0') { Err("not_text") } else { Ok(Some(raw)) }
}

/// Por que [build_entry] recusou a nota.
fn refused(body: &str) -> &'static str {
    if body.trim().len() > DOCUMENT_LIMIT { "too_large" } else { "invalid" }
}

/// Várias seções recusadas do mesmo arquivo contam uma vez por motivo.
fn push_skipped(skipped: &mut Vec<SkippedNote>, source: &str, file: &str, reason: &'static str) {
    let note = SkippedNote { source: source.to_owned(), file: file.to_owned(), reason };
    if !skipped.contains(&note) {
        skipped.push(note);
    }
}

fn warn_skipped(skipped: &[SkippedNote]) {
    if !skipped.is_empty() {
        tracing::warn!(code = "memory_claude_notes_skipped", notes = skipped.len(), "arquivos do Claude ficaram fora da importação; os outros entraram");
    }
}

/// Seções `## ` com o título do documento na frente: "Respostas" sozinho não diz do que trata.
fn rule_sections(raw: &str) -> Vec<(String, String)> {
    let text = raw.replace("\r\n", "\n").trim_start_matches('\u{feff}').to_owned();
    let mut document = None;
    let mut sections: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(h1) = line.strip_prefix("# ") {
            document.get_or_insert_with(|| h1.trim().to_owned());
        } else if let Some(h2) = line.strip_prefix("## ") {
            let title = match &document {
                Some(doc) => format!("{doc} — {}", h2.trim()),
                None => h2.trim().to_owned(),
            };
            sections.push((title, String::new()));
        } else if let Some((_, body)) = sections.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    sections
        .into_iter()
        .filter_map(|(title, body)| {
            let body = body.trim().to_owned();
            (!title.is_empty() && !body.is_empty()).then_some((title, body))
        })
        .collect()
}

// Pasta legível sem nota aproveitável devolve lista vazia. Nota que não pôde ser lida ou que a
// importação recusa sai sozinha, com o motivo na segunda lista.
// Cada nota sai com a marca do tipo `user` do Claude, o perfil de quem usa.
fn read_typed(home: &Path, spec: &str) -> Result<(Vec<(Entry, bool)>, Vec<SkippedNote>), Error> {
    let (account, folder) = parse_source_spec(spec)?;
    let claude = home.join(account);
    let projects = claude.join("projects");
    let project_dir = projects.join(folder);
    let mem_dir = project_dir.join("memory");
    for path in [&claude, &projects, &project_dir, &mem_dir] {
        reject_symlink(path)?;
    }
    let read_dir = match fs::read_dir(&mem_dir) {
        Ok(dir) => dir,
        Err(err) if err.kind() == ErrorKind::NotFound => return Err(Error::NotFound),
        Err(err) => return Err(err.into()),
    };

    let mut files = Vec::new();
    // `MEMORY.md` e `memory.md` convivem onde o nome diferencia caixa: os dois são lidos.
    let mut index_files = Vec::new();
    for entry in read_dir {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.eq_ignore_ascii_case("memory.md") {
            index_files.push((name, entry.path()));
            continue;
        }
        if !is_note_file(&name) {
            continue;
        }
        files.push((name, entry.path()));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    index_files.sort_by(|a, b| a.0.cmp(&b.0));

    // O limite vale para notas distintas, lidas de arquivo ou do índice: a repetida sai já aqui,
    // como sairia no `finish`. Cortar a pasta no limite deixaria as seguintes sempre de fora.
    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    let source = format!("{account}/{folder}");
    let mut seen = BTreeSet::new();
    for (name, path) in files {
        let raw = match read_note_text(&path) {
            Ok(Some(raw)) => raw,
            Ok(None) => continue,
            Err(reason) => {
                push_skipped(&mut skipped, &source, &name, reason);
                continue;
            }
        };
        let Some((title, body, kind, user)) = convert_claude_note(&name, &raw) else {
            continue;
        };
        let scrubbed_title = scrub(&title).into_owned();
        let scrubbed_body = scrub(&body).into_owned();
        let source_name = format!("claude:{account}/{folder}/{name}");
        let reason = refused(&scrubbed_body);
        let Ok(entry) = build_entry(Some(&source_name), scrubbed_title, scrubbed_body, kind) else {
            push_skipped(&mut skipped, &source, &name, reason);
            continue;
        };
        if seen.insert(content_sig(entry.kind, &entry.title, &entry.body)) {
            entries.push((entry, user));
        }
        if entries.len() > MAX_ENTRIES {
            return Err(Error::Invalid);
        }
    }
    for (idx_name, idx_path) in index_files {
        let raw = match read_note_text(&idx_path) {
            Ok(Some(raw)) => raw,
            Ok(None) => continue,
            Err(reason) => {
                push_skipped(&mut skipped, &source, &idx_name, reason);
                continue;
            }
        };
        for (idx, (title, body, kind)) in extract_memory_index_notes(&raw).into_iter().enumerate() {
            let scrubbed_title = scrub(&title).into_owned();
            let scrubbed_body = scrub(&body).into_owned();
            let source_name = format!("claude:{account}/{folder}/{idx_name}#{idx}:{scrubbed_title}");
            let reason = refused(&scrubbed_body);
            let Ok(entry) = build_entry(Some(&source_name), scrubbed_title, scrubbed_body, kind) else {
                push_skipped(&mut skipped, &source, &idx_name, reason);
                continue;
            };
            if seen.insert(content_sig(entry.kind, &entry.title, &entry.body)) {
                entries.push((entry, false));
            }
            if entries.len() > MAX_ENTRIES {
                return Err(Error::Invalid);
            }
        }
    }
    warn_skipped(&skipped);
    Ok((entries, skipped))
}

fn push_unique(entries: &mut Vec<Entry>, seen: &mut BTreeSet<String>, entry: Entry) {
    if seen.insert(content_sig(entry.kind, &entry.title, &entry.body)) {
        entries.push(entry);
    }
}

// `keep_empty` mantém a pasta `memory` existente sem notas, que a listagem esconde.
fn scan_all_sources(
    home: &Path,
    expected: Option<&BTreeSet<String>>,
    keep_empty: bool,
) -> Result<Vec<ClaudeSource>, Error> {
    let home_prefix = home.to_str().map(sanitize).unwrap_or_default();
    let mut accounts = Vec::new();
    for entry in fs::read_dir(home)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        // A mesma regra do ID: conta listada que a importação recusasse derrubaria a seleção.
        if valid_account_name(&name) && !name.ends_with(".lock") {
            accounts.push(name);
        }
    }
    accounts.sort();

    let mut sources = Vec::new();
    for account in accounts {
        let projects_dir = home.join(&account).join("projects");
        if is_symlink(&projects_dir) {
            continue;
        }
        // Conta sem `projects` não tem memória; outra falha deixaria a lista incompleta.
        let entries = match fs::read_dir(&projects_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => return Err(err.into()),
        };
        for entry in entries {
            let entry = entry?;
            let ft = entry.file_type()?;
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let Some(folder) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !valid_folder_name(&folder) {
                continue;
            }
            let mem_dir = entry.path().join("memory");
            if is_symlink(&mem_dir) {
                continue;
            }
            // Pasta que não pôde ser contada fica na lista com zero: a importação relê e põe a
            // falha em `failed_sources`, em vez de a pasta sumir como se estivesse vazia.
            let note_count = match count_notes(&mem_dir) {
                Ok(0) if !keep_empty || !mem_dir.is_dir() => continue,
                Ok(count) => count,
                Err(_) => 0,
            };
            let resolved = discover_real_cwd(&entry.path(), &folder);
            let label = format_label(&folder, &home_prefix);
            let project_label = resolved
                .as_deref()
                .map(project::label_from_cwd)
                .unwrap_or_else(|| derive_short_label(&label));
            let matches_current = expected.is_some_and(|exp| {
                exp.contains(&folder)
                    || resolved
                        .as_deref()
                        .and_then(|p| p.to_str())
                        .is_some_and(|s| exp.contains(&sanitize(s)))
            });
            let source_id = format!("{account}/{folder}");
            sources.push(ClaudeSource {
                source_id,
                account: account.clone(),
                folder,
                label,
                project_label,
                resolved_cwd: resolved.and_then(|p| p.to_str().map(str::to_owned)),
                note_count,
                matches_current,
            });
        }
    }
    Ok(sources)
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink())
}

fn parse_source_spec(spec: &str) -> Result<(&str, &str), Error> {
    if let Some((account, folder)) = spec.split_once('/') {
        if !valid_account_name(account) || !valid_folder_name(folder) {
            return Err(Error::Invalid);
        }
        Ok((account, folder))
    } else if valid_folder_name(spec) {
        Ok((".claude", spec))
    } else {
        Err(Error::Invalid)
    }
}

fn valid_account_name(account: &str) -> bool {
    (account == ".claude" || account.starts_with(".claude-"))
        && account.len() <= 128
        && !account.contains(['/', '\\', '\0', ':'])
        && {
            let mut comps = Path::new(account).components();
            matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
        }
}

fn resolve_source_target(
    memory_root: &Path,
    src: &ClaudeSource,
) -> Result<(String, String), Error> {
    if let Some(cwd_str) = src.resolved_cwd.as_deref() {
        let cwd = Path::new(cwd_str);
        // Pasta que existe e não resolve (vínculo em conflito, Git ilegível) é erro, não arquivo.
        if cwd.is_dir() {
            let id = project::resolve(memory_root, cwd)?;
            return Ok((id, project::label_from_cwd(cwd)));
        }
    }
    Ok(archive_target(src))
}

/// Projeto cujo diretório original não existe mais: ID estável pelo nome da pasta do Claude.
fn archive_target(src: &ClaudeSource) -> (String, String) {
    let id = fingerprint(format!("claude-archive:{}", src.folder).as_bytes());
    (id, src.project_label.clone())
}

fn count_existing_notes(memory_root: &Path, project_id: &str) -> usize {
    let Ok(store) = project::open_store(memory_root, project_id, None) else {
        return 0;
    };
    if !store.path().is_dir() {
        return 0;
    }
    store.current_notes().map(|v| v.len()).unwrap_or(0)
}

/// Descobre o `cwd` real da pasta do Claude olhando o campo `"cwd"` dos `.jsonl` ou
/// reconstruindo o caminho a partir do filesystem existente.
fn discover_real_cwd(project_dir: &Path, folder: &str) -> Option<PathBuf> {
    if let Some(cwd) = read_cwd_from_jsonl(project_dir, folder)
        && cwd.is_dir()
    {
        return Some(cwd);
    }
    reconstruct_existing_path(folder)
}

/// Só vale o `cwd` cujo nome sanitizado é o da pasta: outro (sessão aberta num diretório e
/// apontada para outro, ou o original apagado) gravaria as notas no projeto errado.
fn read_cwd_from_jsonl(project_dir: &Path, folder: &str) -> Option<PathBuf> {
    // Listagem que falhou no meio deixa o `cwd` desconhecido; vale a reconstrução pelo nome.
    let entries = fs::read_dir(project_dir).ok()?;
    let mut jsonls: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries {
        let entry = entry.ok()?;
        let ft = entry.file_type().ok()?;
        if !ft.is_file() || ft.is_symlink() {
            continue;
        }
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.ends_with(".jsonl"))
        {
            // Só ordena: sem data, o arquivo ainda é lido, por último.
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            jsonls.push((mtime, entry.path()));
        }
    }
    jsonls.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in jsonls.into_iter().take(MAX_JSONL_SCAN_FILES) {
        let Ok(file) = fs::File::open(&path) else {
            continue;
        };
        let reader = BufReader::new(file);
        for line in reader.lines().take(MAX_JSONL_SCAN_LINES) {
            // Linha ilegível encerra este arquivo: o resto dele não é confiável.
            let Ok(line) = line else {
                break;
            };
            if !line.contains("\"cwd\"") {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line)
                && let Some(cwd) = val.get("cwd").and_then(|v| v.as_str())
                && sanitize(cwd) == folder
            {
                let path = PathBuf::from(cwd);
                if path.is_absolute() && path.is_dir() {
                    return Some(path);
                }
            }
        }
    }
    None
}

/// Reconstrói um diretório real cujo `sanitize(path)` coincide com `folder`.
/// O nome sanitizado não distingue `/` de `-`: com mais de um caminho possível, nenhum é escolhido.
fn reconstruct_existing_path(folder: &str) -> Option<PathBuf> {
    let (root, rest) = split_sanitized_root(folder)?;
    let mut steps = 0usize;
    let mut found = Vec::new();
    // `false` quando a busca parou antes de provar que o caminho é único.
    fn walk(
        current: &Path,
        remaining: &str,
        steps: &mut usize,
        found: &mut Vec<PathBuf>,
    ) -> bool {
        if *steps > 200 {
            return false;
        }
        *steps += 1;
        if remaining.is_empty() {
            if current.is_dir() {
                found.push(current.to_path_buf());
            }
            return found.len() <= 1;
        }
        // Pasta que não pôde ser listada pode esconder outro caminho possível.
        let Ok(entries) = fs::read_dir(current) else {
            return false;
        };
        let mut candidates: Vec<(PathBuf, &str)> = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            let Ok(ft) = entry.file_type() else {
                return false;
            };
            if !ft.is_dir() && !ft.is_symlink() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let san = sanitize(&name);
            if san.is_empty() {
                continue;
            }
            let tail = if remaining == san {
                Some("")
            } else {
                remaining
                    .strip_prefix(&san)
                    .and_then(|tail| tail.strip_prefix('-'))
            };
            let Some(tail) = tail else {
                continue;
            };
            // Symlink com o nome do ramo pode ser o caminho original: sem segui-lo, outro
            // caminho que sobrar não prova ser o único.
            if ft.is_symlink() {
                return false;
            }
            candidates.push((entry.path(), tail));
        }
        candidates
            .into_iter()
            .all(|(next_path, next_rem)| walk(&next_path, next_rem, steps, found))
    }
    if walk(&root, rest, &mut steps, &mut found) && found.len() == 1 {
        found.pop()
    } else {
        None
    }
}

/// Raiz do nome sanitizado: `-home-x` parte de `/`; `C--work-app` (`C:\work\app`), de `C:\`.
fn split_sanitized_root(folder: &str) -> Option<(PathBuf, &str)> {
    if let Some(rest) = folder.strip_prefix('-') {
        return Some((PathBuf::from("/"), rest));
    }
    let mut chars = folder.chars();
    let drive = chars.next().filter(char::is_ascii_alphabetic)?;
    let rest = chars.as_str().strip_prefix("--")?;
    Some((PathBuf::from(format!("{drive}:\\")), rest))
}

fn derive_short_label(label: &str) -> String {
    let trimmed = label.trim_matches('-');
    if trimmed.is_empty() {
        return "projeto".to_owned();
    }
    trimmed.to_owned()
}

pub(crate) fn valid_folder_name(folder: &str) -> bool {
    if folder.is_empty() || folder.len() > 255 || folder.contains(['/', '\\', '\0', ':']) {
        return false;
    }
    let mut comps = Path::new(folder).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

fn is_note_file(name: &str) -> bool {
    name.ends_with(".md")
        && !name.starts_with('.')
        && !name.eq_ignore_ascii_case("memory.md")
}

// Conta só o que a importação traria. Sem nenhuma nota boa e com arquivo ruim, falha: contar zero
// esconderia a pasta como se não tivesse memória.
fn count_notes(mem_dir: &Path) -> Result<usize, Error> {
    let entries = match fs::read_dir(mem_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err.into()),
    };
    let mut count = 0usize;
    let mut bad = false;
    for entry in entries {
        let entry = entry?;
        let ft = entry.file_type()?;
        if !ft.is_file() || ft.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let is_index = name.eq_ignore_ascii_case("memory.md");
        if !is_index && !is_note_file(&name) {
            continue;
        }
        if is_index {
            match read_note_text(&entry.path()) {
                Ok(Some(raw)) => count += extract_memory_index_notes(&raw).len(),
                Ok(None) => {}
                Err(_) => bad = true,
            }
            continue;
        }
        // Só o tamanho: abrir cada nota deixaria a listagem de todas as contas lenta.
        match entry.metadata()?.len() {
            0 => {}
            1..=MAX_FILE_BYTES => count += 1,
            _ => bad = true,
        }
    }
    if count == 0 && bad { Err(Error::Invalid) } else { Ok(count) }
}

/// Extrai anotações próprias escritas diretamente dentro de `MEMORY.md`. Linhas de índice
/// `- [título](outro.md) — resumo` ficam de fora com o resumo: ele descreve o arquivo ligado, que
/// já é importado como nota própria.
fn extract_memory_index_notes(raw: &str) -> Vec<(String, String, Kind)> {
    let clean = raw.replace("\r\n", "\n");
    let text = clean.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Vec::new();
    }
    let mut doc_title: Option<String> = None;
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    let mut current_heading: Option<String> = None;
    let mut current_lines: Vec<String> = Vec::new();

    let flush = |heading: Option<String>,
                 lines: &mut Vec<String>,
                 doc_title: &Option<String>,
                 out: &mut Vec<(String, Vec<String>)>| {
        let kept: Vec<String> = lines
            .drain(..)
            .filter(|line| {
                let t = line.trim();
                // Só link para nota local; o de site (`https://…/x.md`) não tem nota importada.
                let is_index_link = t
                    .strip_prefix('-')
                    .or_else(|| t.strip_prefix('*'))
                    .is_some_and(|rest| {
                        let rest = rest.trim_start();
                        rest.starts_with('[')
                            && rest
                                .split_once("](")
                                .and_then(|(_, after)| after.split_once(')'))
                                .is_some_and(|(target, _)| {
                                    target.ends_with(".md") && !target.contains(':')
                                })
                    });
                !is_index_link
            })
            .collect();
        if !kept.iter().any(|l| !l.trim().is_empty()) {
            return;
        }
        let title = heading
            .or_else(|| doc_title.clone())
            .unwrap_or_else(|| "Memória do projeto".to_owned());
        out.push((title, kept));
    };

    for line in text.lines() {
        if let Some(h1) = line.strip_prefix("# ").map(str::trim)
            && !h1.is_empty()
            && doc_title.is_none()
            && current_heading.is_none()
            && current_lines.is_empty()
        {
            doc_title = Some(h1.to_owned());
            continue;
        }
        if let Some(h2) = line.strip_prefix("## ").map(str::trim)
            && !h2.is_empty()
        {
            flush(current_heading.take(), &mut current_lines, &doc_title, &mut sections);
            current_heading = Some(h2.to_owned());
            continue;
        }
        current_lines.push(line.to_owned());
    }
    flush(current_heading.take(), &mut current_lines, &doc_title, &mut sections);

    let mut notes = Vec::new();
    for (title, lines) in sections {
        let body = lines.join("\n").trim().to_owned();
        if body.len() < 15 {
            continue;
        }
        let lower = title.to_lowercase();
        let kind = if [
            "regra",
            "rule",
            "decis",
            "prefer",
            "feedback",
            "proibid",
            "conven",
        ]
        .iter()
        .any(|k| lower.contains(k))
        {
            Kind::Decision
        } else if [
            "erro",
            "error",
            "fix",
            "gotcha",
            "pitfall",
            "solu",
            "bug",
            "workaround",
            "troubleshoot",
        ]
        .iter()
        .any(|k| lower.contains(k))
        {
            Kind::Solution
        } else {
            Kind::Note
        };
        notes.push((title, body, kind));
    }
    notes
}

fn format_label(folder: &str, home_prefix: &str) -> String {
    let stripped = if !home_prefix.is_empty() {
        folder
            .strip_prefix(home_prefix)
            .map(|s| s.trim_start_matches('-'))
            .filter(|s| !s.is_empty())
            .unwrap_or(folder)
    } else {
        folder
    };
    stripped.trim_start_matches('-').to_owned()
}

fn convert_claude_note(file_name: &str, raw: &str) -> Option<(String, String, Kind, bool)> {
    let clean = raw.replace("\r\n", "\n");
    let text = clean.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return None;
    }
    let (meta, body_raw, has_frontmatter) = parse_claude_frontmatter(text);
    let mut body = body_raw.trim().to_owned();
    let mut h1 = None;
    if let Some(first_line) = body.lines().next()
        && let Some(stripped) = first_line.strip_prefix("# ")
    {
        let heading = stripped.trim();
        if !heading.is_empty() {
            h1 = Some(heading.to_owned());
            let rest = body[first_line.len()..].trim();
            if !rest.is_empty() {
                body = rest.to_owned();
            }
        }
    }

    let stem = file_name
        .strip_suffix(".md")
        .unwrap_or(file_name)
        .replace(['_', '-'], " ");
    let title = meta
        .name
        .filter(|s| !s.trim().is_empty())
        .or(h1.clone())
        .unwrap_or(stem);
    let title = title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() || body.is_empty() {
        return None;
    }

    if let Some(desc) = meta.description.filter(|s| !s.trim().is_empty()) {
        let head: String = body.chars().take(240).collect();
        if !head.to_lowercase().contains(&desc.to_lowercase()) {
            body = format!("{desc}\n\n{body}");
        }
    }

    let lower_stem = file_name.to_lowercase();
    let user = meta.kind.as_deref().is_some_and(|k| k.eq_ignore_ascii_case("user"));
    let kind = match meta.kind.as_deref().map(str::to_lowercase).as_deref() {
        Some("feedback" | "rule" | "decision") => Kind::Decision,
        Some("solution" | "resolution" | "fix") => Kind::Solution,
        Some("project" | "user" | "reference" | "note") => Kind::Note,
        _ if ["fix", "erro", "bug", "gotcha", "solucao"]
            .iter()
            .any(|kw| lower_stem.contains(kw)) =>
        {
            Kind::Solution
        }
        _ if ["feedback", "regra", "decisao", "decision"]
            .iter()
            .any(|kw| lower_stem.contains(kw)) =>
        {
            Kind::Decision
        }
        _ if has_frontmatter || h1.is_some() => Kind::Note,
        // Arquivo solto sem frontmatter nem heading vai para `inbox/` para o Sonho organizar.
        _ => Kind::Inbox,
    };

    Some((title, body, kind, user))
}

#[derive(Default)]
struct ClaudeFrontmatter {
    name: Option<String>,
    description: Option<String>,
    kind: Option<String>,
}

fn parse_claude_frontmatter(text: &str) -> (ClaudeFrontmatter, &str, bool) {
    let Some(rest) = text.strip_prefix("---\n") else {
        return (ClaudeFrontmatter::default(), text, false);
    };
    let Some(end) = rest.find("\n---") else {
        return (ClaudeFrontmatter::default(), text, false);
    };
    let block = &rest[..end];
    let after = &rest[end + 4..];
    let body = after.strip_prefix('\n').unwrap_or(after);
    let mut fm = ClaudeFrontmatter::default();
    let mut in_metadata = false;
    for line in block.lines() {
        let indented = line.starts_with([' ', '\t']);
        if line.starts_with('-') {
            continue;
        }
        let Some((key, val)) = line.split_once(':') else {
            if !indented {
                in_metadata = false;
            }
            continue;
        };
        let key_lc = key.trim().to_ascii_lowercase();
        let val = val
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .trim()
            .to_owned();
        if !indented {
            in_metadata = key_lc == "metadata" && val.is_empty();
            if val.is_empty() {
                continue;
            }
            match key_lc.as_str() {
                "name" | "title" => fm.name = Some(val),
                "description" => fm.description = Some(val),
                "type" => fm.kind = Some(val),
                _ => {}
            }
        } else if in_metadata && !val.is_empty() && key_lc == "type" && fm.kind.is_none() {
            fm.kind = Some(val);
        }
    }
    (fm, body, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    // O TEMP do Windows pode vir com nome curto (`RUNNER~1`); o Claude grava o `cwd` com o nome longo.
    fn long_path(path: &Path) -> PathBuf {
        hangar_core::fs::without_verbatim(fs::canonicalize(path).unwrap())
    }

    #[test]
    fn claude_import_discovers_matching_project_and_converts_frontmatter_to_okf_entries() {
        let dir = tempfile::tempdir().unwrap();
        let home = &long_path(dir.path());
        let repo = home.join("projetos/meu-app");
        fs::create_dir_all(&repo).unwrap();
        let folder = sanitize(repo.to_str().unwrap());
        let mem = home.join(".claude/projects").join(&folder).join("memory");
        fs::create_dir_all(&mem).unwrap();
        fs::write(mem.join("MEMORY.md"), "# Index\n- [a](a.md)\n").unwrap();
        fs::write(
            mem.join("feedback_branch.md"),
            "---\nname: Regra de branch\ndescription: MRs vão sempre para main\ntype: feedback\n---\nSempre abrir MR para main, nunca develop.\n",
        )
        .unwrap();
        fs::write(
            mem.join("fix_erro_nuget.md"),
            "# Erro 401 no NuGet\n\nCarregar variáveis pelo zsh interativo.\n",
        )
        .unwrap();
        fs::write(
            mem.join("rascunho.md"),
            "Anotação solta sem cabeçalho nem frontmatter.\n",
        )
        .unwrap();

        let sources = list_sources(home, &repo).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].folder, folder);
        assert_eq!(sources[0].source_id, format!(".claude/{folder}"));
        assert_eq!(sources[0].project_label, "meu-app");
        assert_eq!(sources[0].note_count, 3);
        assert!(sources[0].matches_current);

        let preview = preview_dir(home, &sources[0].source_id).unwrap();
        assert_eq!(preview.entries.len(), 3);
        let fb = preview
            .entries
            .iter()
            .find(|e| e.title == "Regra de branch")
            .unwrap();
        assert_eq!(fb.kind, Kind::Decision);
        assert_eq!(fb.id, "decisions/regra-de-branch");
        assert!(fb.body.contains("MRs vão sempre para main"));
        let fix = preview
            .entries
            .iter()
            .find(|e| e.title == "Erro 401 no NuGet")
            .unwrap();
        assert_eq!(fix.kind, Kind::Solution);
        assert_eq!(fix.id, "solutions/erro-401-no-nuget");
        let raw = preview
            .entries
            .iter()
            .find(|e| e.title == "rascunho")
            .unwrap();
        assert_eq!(raw.kind, Kind::Inbox);
        assert_eq!(raw.id, "inbox/rascunho");
    }

    #[test]
    fn claude_global_import_scans_multiple_accounts_and_routes_each_project_to_readable_folder() {
        let dir = tempfile::tempdir().unwrap();
        let home = &long_path(dir.path());
        let memory_root = home.join(".hangar/memory");
        let app_a = home.join("projetos/app-alfa");
        let app_b = home.join("projetos/app-beta");
        fs::create_dir_all(&app_a).unwrap();
        fs::create_dir_all(&app_b).unwrap();

        let folder_a = sanitize(app_a.to_str().unwrap());
        let folder_b = sanitize(app_b.to_str().unwrap());
        let mem_a = home.join(".claude/projects").join(&folder_a).join("memory");
        let mem_b = home
            .join(".claude-conta-2/projects")
            .join(&folder_b)
            .join("memory");
        fs::create_dir_all(&mem_a).unwrap();
        fs::create_dir_all(&mem_b).unwrap();

        fs::write(
            home.join(".claude/projects")
                .join(&folder_a)
                .join("sess.jsonl"),
            format!("{}\n", serde_json::json!({ "cwd": app_a })),
        )
        .unwrap();
        fs::write(
            mem_a.join("feedback_a.md"),
            "---\nname: Regra Alfa\ntype: feedback\n---\nSempre validar entrada.\n",
        )
        .unwrap();
        fs::write(
            mem_b.join("fix_b.md"),
            "# Correção Beta\n\nReiniciar serviço após troca.\n",
        )
        .unwrap();

        let groups = list_project_groups(home, &memory_root).unwrap();
        assert_eq!(groups.len(), 2);
        let report = import_by_project(home, &memory_root, None).unwrap();
        assert_eq!(report.imported_notes, 2);
        assert_eq!(report.projects.len(), 2);

        let private = crate::settings::private_root(&memory_root).unwrap();
        assert!(private.join("app-alfa/decisions/regra-alfa.md").is_file());
        assert!(private.join("app-beta/solutions/correcao-beta.md").is_file());
        assert!(private.join("index.md").is_file());

        // Segunda execução é idempotente (0 novas notas).
        let second = import_by_project(home, &memory_root, None).unwrap();
        assert_eq!(second.imported_notes, 0);
    }

    #[test]
    fn claude_import_routes_personal_and_home_notes_to_the_layers_and_supersedes_old_copies() {
        use crate::layer::Layer;
        use crate::store::{Draft, Validity};
        let dir = tempfile::tempdir().unwrap();
        let home = &long_path(dir.path());
        let memory_root = home.join(".hangar/memory");
        let app = home.join("projetos/app");
        fs::create_dir_all(&app).unwrap();
        let source_in = |account: &str, cwd: &Path| {
            let folder = sanitize(cwd.to_str().unwrap());
            let base = home.join(account).join("projects").join(&folder);
            fs::create_dir_all(base.join("memory")).unwrap();
            let line = format!("{}\n", serde_json::json!({ "cwd": cwd }));
            fs::write(base.join("sess.jsonl"), line).unwrap();
            base.join("memory")
        };
        let source = |cwd: &Path| source_in(".claude", cwd);
        let mem = source(&app);
        let note = |name: &str, kind: &str, body: &str| {
            format!("---\nname: {name}\ntype: {kind}\n---\n{body}\n")
        };
        fs::write(mem.join("user_role.md"), note("Papel do usuário", "user", "Programador Rust.")).unwrap();
        fs::write(mem.join("feedback_app.md"), note("Regra do app", "feedback", "Validar entrada.")).unwrap();
        // A segunda conta do Claude tem a mesma nota no mesmo projeto: a cópia antiga é trocada uma vez.
        let other = source_in(".claude-2", &app);
        fs::write(other.join("user_role.md"), note("Papel do usuário", "user", "Programador Rust.")).unwrap();
        let mem_home = source(home);
        fs::write(mem_home.join("feedback_emoji.md"), note("Sem emojis", "feedback", "Nunca usar emojis.")).unwrap();
        fs::write(mem_home.join("reference_kubectl.md"), note("Contexto do kubectl", "reference", "Use --context.")).unwrap();
        let linked = "Ver [o contexto](reference_kubectl.md).";
        fs::write(mem_home.join("reference_logs.md"), note("Logs do kubectl", "reference", linked)).unwrap();
        fs::create_dir_all(home.join(".claude/rules")).unwrap();
        fs::write(
            home.join(".claude/rules/memoria-do-usuario.md"),
            "# Preferências\n\n## Decisões\n- Decida pelo recomendado.\n\n## Respostas\n- Responda direto.\n",
        )
        .unwrap();
        // A importação anterior gravou a nota do usuário no projeto.
        let app_id = project::resolve(&memory_root, &app).unwrap();
        let app_store = project::open_store(&memory_root, &app_id, Some(&app)).unwrap();
        let old = app_store
            .save(Draft {
                id: Some("notes/papel-do-usuario".into()),
                title: "Papel do usuário".into(),
                body: "Programador Rust.".into(),
                kind: Kind::Note,
                ..Draft::default()
            })
            .unwrap();

        // A importação anterior também gravou na pasta da home a nota com link.
        let home_id = project::resolve(&memory_root, home).unwrap();
        let home_store = project::open_store(&memory_root, &home_id, Some(home)).unwrap();
        home_store
            .save(Draft {
                id: Some("notes/logs-do-kubectl".into()),
                title: "Logs do kubectl".into(),
                body: linked.into(),
                kind: Kind::Note,
                ..Draft::default()
            })
            .unwrap();

        let report = import_by_project(home, &memory_root, None).unwrap();
        let private = crate::settings::private_root(&memory_root).unwrap();
        for path in [
            "_pessoal/notes/papel-do-usuario.md",
            "_pessoal/decisions/sem-emojis.md",
            "_pessoal/decisions/preferencias-decisoes.md",
            "_pessoal/decisions/preferencias-respostas.md",
            "_conhecimento/geral/contexto-do-kubectl.md",
            "app/decisions/regra-do-app.md",
        ] {
            assert!(private.join(path).is_file(), "{path}");
        }
        // A nota com link para outra nota da memória também tem a cópia antiga trocada.
        let logs = home_store.get("notes/logs-do-kubectl").unwrap();
        assert_eq!(logs.validity, Validity::Superseded, "{}", logs.body);
        let copy = app_store.get("notes/papel-do-usuario").unwrap();
        assert_eq!(copy.validity, Validity::Superseded);
        assert!(copy.body.contains("](../../_pessoal/notes/papel-do-usuario.md)"), "{}", copy.body);
        let personal = report
            .projects
            .iter()
            .find(|p| p.project_id == Layer::Personal.id().unwrap())
            .unwrap();
        assert_eq!((personal.imported, personal.project_label.as_str()), (4, "Pessoal"));
        assert_eq!(personal.error, None);

        let again = import_by_project(home, &memory_root, None).unwrap();
        assert_eq!(again.imported_notes, 0);

        super::super::undo_layer(&memory_root, Layer::Personal, &personal.batch).unwrap();
        assert!(!private.join("_pessoal/notes/papel-do-usuario.md").exists());
        let restored = app_store.get("notes/papel-do-usuario").unwrap();
        assert_eq!(restored.validity, Validity::Current);
        assert_eq!(restored.body, "Programador Rust.");
        assert!(restored.revision > old.revision);
    }

    #[test]
    fn claude_import_reports_a_source_over_the_note_limit_instead_of_truncating_it() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let memory_root = home.join(".hangar/memory");
        let folder = "-arquivo-grande";
        let mem = home.join(".claude/projects").join(folder).join("memory");
        fs::create_dir_all(&mem).unwrap();
        for i in 0..=MAX_ENTRIES {
            fs::write(mem.join(format!("n{i:04}.md")), format!("# Nota {i}\n\nCorpo {i}.\n"))
                .unwrap();
        }
        let source = format!(".claude/{folder}");
        assert!(matches!(preview_dir(home, &source), Err(Error::Invalid)));
        let report = import_by_project(home, &memory_root, None).unwrap();
        assert_eq!(report.imported_notes, 0);
        assert_eq!(report.projects.len(), 1);
        assert_eq!(report.projects[0].failed_sources, vec![source]);
    }

    #[test]
    fn claude_import_brings_the_good_notes_and_lists_the_ones_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let memory_root = home.join(".hangar/memory");
        let folder = "-nota-grande";
        let mem = home.join(".claude/projects").join(folder).join("memory");
        fs::create_dir_all(&mem).unwrap();
        fs::write(mem.join("a.md"), "# Pequena\n\nCabe.\n").unwrap();
        // Cabe no limite do arquivo, mas não no da nota.
        fs::write(mem.join("b.md"), format!("# Grande\n\n{}\n", "x".repeat(70 * 1024))).unwrap();
        fs::write(mem.join("c.md"), b"# Cortada\n\n\xff\xfe\n").unwrap();
        let source = format!(".claude/{folder}");
        let skipped = [("b.md", "too_large"), ("c.md", "not_text")]
            .map(|(file, reason)| SkippedNote { source: source.clone(), file: file.to_owned(), reason });
        let preview = preview_dir(home, &source).unwrap();
        assert_eq!((preview.entries.len(), preview.skipped_notes.as_slice()), (1, skipped.as_slice()));
        // Quem importa a prévia direto também recebe o que ficou de fora na origem.
        let (digest, selected) = (preview.digest.clone(), preview.entries.iter().map(|e| e.id.clone()).collect());
        let direct = import_notes(&crate::store::Store::new(&home.join("direto")), preview, &digest, selected).unwrap();
        assert_eq!((direct.imported, direct.skipped_notes.as_slice()), (1, skipped.as_slice()));
        let report = import_by_project(home, &memory_root, None).unwrap();
        assert_eq!(report.imported_notes, 1);
        assert_eq!(report.projects[0].skipped_notes, skipped);
        assert!(report.projects[0].failed_sources.is_empty());
        assert!(mem.join("b.md").exists() && mem.join("c.md").exists());

        // O lote das que entraram se desfaz sozinho, como antes.
        let store = project::open_store(&memory_root, &report.projects[0].project_id, None).unwrap();
        assert_eq!(super::super::undo(&store, &report.projects[0].batch).unwrap().len(), 1);
    }

    #[test]
    fn claude_import_lists_a_user_rules_file_that_cannot_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let mem = home.join(".claude/projects/-app/memory");
        fs::create_dir_all(&mem).unwrap();
        fs::write(mem.join("a.md"), "# Pequena\n\nCabe.\n").unwrap();
        fs::create_dir_all(home.join(".claude/rules")).unwrap();
        fs::write(home.join(".claude/rules/memoria-do-usuario.md"), b"## Regra\n\xff\xfe\n").unwrap();
        let report = import_by_project(home, &home.join(".hangar/memory"), None).unwrap();
        assert_eq!(report.imported_notes, 1);
        let personal = report.projects.iter().find(|p| p.layer == Some("pessoal")).unwrap();
        assert_eq!((personal.skipped_notes[0].source.as_str(), personal.skipped_notes[0].reason), (".claude/rules", "not_text"));
        assert_eq!((personal.imported, personal.error.as_deref()), (0, None));
    }

    #[cfg(unix)]
    #[test]
    fn claude_path_reconstruction_does_not_guess_between_homonym_folders() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let nested = base.join("work/app");
        fs::create_dir_all(&nested).unwrap();
        let folder = sanitize(nested.to_str().unwrap());
        assert_eq!(reconstruct_existing_path(&folder), Some(nested));
        fs::create_dir_all(base.join("work-app")).unwrap();
        assert_eq!(reconstruct_existing_path(&folder), None);
    }

    #[test]
    fn claude_import_extracts_standalone_rules_written_directly_in_memory_md() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let repo = home.join("projetos/ms-devops");
        fs::create_dir_all(&repo).unwrap();
        let folder = sanitize(repo.to_str().unwrap());
        let mem = home.join(".claude/projects").join(&folder).join("memory");
        fs::create_dir_all(&mem).unwrap();
        fs::write(
            mem.join("MEMORY.md"),
            "# Memória do Projeto\n\n## Índice\n- [Regra](regra.md)\n\n## Regras de PDF\n- Gerar PDF via WeasyPrint a partir de templates Jinja2.\n- Não usar async diretamente no WeasyPrint.\n",
        )
        .unwrap();
        fs::write(
            mem.join("regra_nested.md"),
            "---\nname: Testes sem mock\ndescription: Usar banco real nos testes\nmetadata:\n  type: feedback\n---\nNão mockar o banco nos testes de integração.\n",
        )
        .unwrap();

        let sources = list_sources(home, &repo).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].note_count, 2);

        let preview = preview_dir(home, &sources[0].source_id).unwrap();
        assert_eq!(preview.entries.len(), 2);
        let pdf = preview
            .entries
            .iter()
            .find(|e| e.title == "Regras de PDF")
            .unwrap();
        assert_eq!(pdf.kind, Kind::Decision);
        assert!(pdf.body.contains("WeasyPrint"));
        let nested = preview
            .entries
            .iter()
            .find(|e| e.title == "Testes sem mock")
            .unwrap();
        assert_eq!(nested.kind, Kind::Decision);
    }

    #[test]
    fn claude_import_reports_missing_sources_even_when_none_survive() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let memory_root = home.join(".hangar/memory");
        let gone = ".claude/-pasta-apagada".to_owned();
        let report =
            import_by_project(home, &memory_root, Some(std::slice::from_ref(&gone))).unwrap();
        assert_eq!(report.imported_notes, 0);
        assert!(report.projects.is_empty());
        assert_eq!(report.missing_sources, vec![gone]);
        for bad in [Vec::new(), vec!["../etc".to_owned()]] {
            assert!(matches!(
                import_by_project(home, &memory_root, Some(bad.as_slice())),
                Err(Error::Invalid)
            ));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn claude_import_reads_both_memory_indexes_when_names_differ_only_in_case() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let mem = home.join(".claude/projects/-dois-indices/memory");
        fs::create_dir_all(&mem).unwrap();
        fs::write(
            mem.join("MEMORY.md"),
            "## Regra maiúscula\nSempre revisar o diff antes do push.\n",
        )
        .unwrap();
        fs::write(
            mem.join("memory.md"),
            "## Regra minúscula\nNunca publicar às sextas-feiras.\n",
        )
        .unwrap();
        let preview = preview_dir(home, ".claude/-dois-indices").unwrap();
        let mut titles: Vec<&str> = preview.entries.iter().map(|e| e.title.as_str()).collect();
        titles.sort_unstable();
        assert_eq!(titles, ["Regra maiúscula", "Regra minúscula"]);
        assert_eq!(count_notes(&mem).unwrap(), 2);
    }

    #[test]
    fn claude_import_blames_the_source_only_when_none_of_its_notes_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let memory_root = home.join(".hangar/memory");
        let big = format!("# Grande\n\n{}\n", "x".repeat(MAX_FILE_BYTES as usize));
        let mixed = home.join(".claude/projects/-com-pequena/memory");
        fs::create_dir_all(&mixed).unwrap();
        fs::write(mixed.join("a.md"), "# Pequena\n\nCabe.\n").unwrap();
        fs::write(mixed.join("MEMORY.md"), &big).unwrap();
        let alone = home.join(".claude/projects/-so-grande/memory");
        fs::create_dir_all(&alone).unwrap();
        fs::write(alone.join("b.md"), &big).unwrap();

        let only_bad = preview_dir(home, ".claude/-so-grande").unwrap();
        assert!(only_bad.entries.is_empty());
        assert_eq!(only_bad.skipped_notes[0].reason, "too_large");
        let report = import_by_project(home, &memory_root, None).unwrap();
        assert_eq!(report.imported_notes, 1);
        let failed: Vec<&str> = report
            .projects
            .iter()
            .flat_map(|p| p.failed_sources.iter().map(String::as_str))
            .collect();
        assert_eq!(failed, [".claude/-so-grande"]);
        let mut skipped: Vec<(&str, &str)> = report
            .projects
            .iter()
            .flat_map(|p| p.skipped_notes.iter().map(|n| (n.source.as_str(), n.file.as_str())))
            .collect();
        skipped.sort_unstable();
        assert_eq!(skipped, [(".claude/-com-pequena", "MEMORY.md"), (".claude/-so-grande", "b.md")]);
    }

    #[test]
    fn claude_listing_keeps_a_source_whose_memory_index_cannot_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let memory_root = home.join(".hangar/memory");
        let repo = home.join("projetos/app");
        fs::create_dir_all(&repo).unwrap();
        let folder = sanitize(repo.to_str().unwrap());
        let mem = home.join(".claude/projects").join(&folder).join("memory");
        fs::create_dir_all(&mem).unwrap();
        fs::write(mem.join("MEMORY.md"), b"## Regra\n\xff\xfe nunca publicar\n").unwrap();
        let source = format!(".claude/{folder}");

        let sources = list_sources(home, &repo).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].source_id, source);
        let report = import_by_project(home, &memory_root, None).unwrap();
        assert_eq!(report.imported_notes, 0);
        assert_eq!(report.projects[0].failed_sources, vec![source]);
    }

    #[test]
    fn claude_cwd_from_jsonl_must_match_the_claude_folder() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let app_a = base.join("app-a");
        let app_b = base.join("app-b");
        fs::create_dir_all(&app_a).unwrap();
        fs::create_dir_all(&app_b).unwrap();
        let folder = sanitize(app_a.to_str().unwrap());
        let project_dir = base.join("claude-project");
        fs::create_dir_all(&project_dir).unwrap();
        let line = |cwd: &Path| serde_json::json!({ "cwd": cwd }).to_string();

        fs::write(project_dir.join("s.jsonl"), format!("{}\n", line(app_b.as_path()))).unwrap();
        assert_eq!(read_cwd_from_jsonl(&project_dir, &folder), None);
        fs::write(
            project_dir.join("s.jsonl"),
            format!("{}\n{}\n", line(app_b.as_path()), line(app_a.as_path())),
        )
        .unwrap();
        assert_eq!(read_cwd_from_jsonl(&project_dir, &folder), Some(app_a));
    }

    #[test]
    fn claude_folder_root_handles_unix_and_windows_drive_prefixes() {
        assert_eq!(
            split_sanitized_root("-home-dev-app"),
            Some((PathBuf::from("/"), "home-dev-app"))
        );
        assert_eq!(
            split_sanitized_root("C--work-app"),
            Some((PathBuf::from("C:\\"), "work-app"))
        );
        assert_eq!(split_sanitized_root("work-app"), None);
    }

    #[test]
    fn claude_import_rejects_traversal_folder_names() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["", "..", "../etc", "a/b", "a\\b", ".claude/../etc", "outra/proj"] {
            assert!(matches!(preview_dir(dir.path(), bad), Err(Error::Invalid)));
        }
    }

    #[test]
    fn claude_import_rejects_account_ids_with_forbidden_characters() {
        let dir = tempfile::tempdir().unwrap();
        for bad in [".claude-a:b/-proj", ".claude-a\0b/-proj", ".claude-a\\b/-proj"] {
            assert!(matches!(preview_dir(dir.path(), bad), Err(Error::Invalid)));
        }
    }

    #[test]
    fn claude_listing_skips_accounts_whose_id_the_import_would_reject() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let memory_root = home.join(".hangar/memory");
        let long = format!(".claude-{}", "a".repeat(121));
        for account in [".claude", long.as_str()] {
            let mem = home.join(account).join("projects/-conta-longa/memory");
            fs::create_dir_all(&mem).unwrap();
            fs::write(mem.join("a.md"), "# Nota\n\nCorpo da nota.\n").unwrap();
        }
        let groups = list_project_groups(home, &memory_root).unwrap();
        let ids: Vec<&str> = groups
            .iter()
            .flat_map(|g| g.sources.iter().map(|s| s.source_id.as_str()))
            .collect();
        assert_eq!(ids, [".claude/-conta-longa"]);
    }

    #[test]
    fn claude_selected_import_does_not_report_an_emptied_source_as_missing() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let memory_root = home.join(".hangar/memory");
        fs::create_dir_all(home.join(".claude/projects/-pasta-esvaziada/memory")).unwrap();
        let source = ".claude/-pasta-esvaziada".to_owned();
        let report =
            import_by_project(home, &memory_root, Some(std::slice::from_ref(&source))).unwrap();
        assert!(report.missing_sources.is_empty());
        assert_eq!(report.imported_notes, 0);
        assert_eq!(report.projects.len(), 1);
        assert!(report.projects[0].failed_sources.is_empty());
        assert!(report.projects[0].error.is_none());
    }

    #[test]
    fn claude_import_does_not_blame_an_empty_source_for_another_account_failure() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let memory_root = home.join(".hangar/memory");
        let folder = "-projeto-misto";
        let empty = home.join(".claude/projects").join(folder).join("memory");
        fs::create_dir_all(&empty).unwrap();
        fs::write(empty.join("a.md"), " ").unwrap();
        let broken = home.join(".claude-b/projects").join(folder).join("memory");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("MEMORY.md"), b"## Regra\n\xff\xfe nunca publicar\n").unwrap();

        let report = import_by_project(home, &memory_root, None).unwrap();
        assert_eq!(report.imported_notes, 0);
        assert_eq!(report.projects.len(), 1);
        assert_eq!(
            report.projects[0].failed_sources,
            vec![format!(".claude-b/{folder}")]
        );
    }

    #[test]
    fn claude_note_limit_counts_distinct_notes_in_files_and_index_alike() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let mem = home.join(".claude/projects/-limite-indice/memory");
        fs::create_dir_all(&mem).unwrap();
        for i in 0..MAX_ENTRIES {
            fs::write(
                mem.join(format!("n{i:04}.md")),
                format!("# Nota {i}\n\nCorpo da nota {i}.\n"),
            )
            .unwrap();
        }
        // A mesma nota repetida no índice não conta de novo.
        fs::write(mem.join("MEMORY.md"), "## Nota 0\nCorpo da nota 0.\n").unwrap();
        let preview = preview_dir(home, ".claude/-limite-indice").unwrap();
        assert_eq!(preview.entries.len(), MAX_ENTRIES);
        fs::write(mem.join("MEMORY.md"), "## Nota nova\nCorpo de uma nota a mais.\n").unwrap();
        assert!(matches!(
            preview_dir(home, ".claude/-limite-indice"),
            Err(Error::Invalid)
        ));
    }

    #[test]
    fn claude_import_applies_the_note_limit_to_the_whole_project_across_accounts() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let memory_root = home.join(".hangar/memory");
        let folder = "-projeto-grande";
        let half = MAX_ENTRIES / 2 + 1;
        for (account, range) in [(".claude", 0..half), (".claude-b", half..2 * half)] {
            let mem = home.join(account).join("projects").join(folder).join("memory");
            fs::create_dir_all(&mem).unwrap();
            for i in range {
                fs::write(mem.join(format!("n{i:04}.md")), format!("# Nota {i}\n\nCorpo {i}.\n"))
                    .unwrap();
            }
        }
        let report = import_by_project(home, &memory_root, None).unwrap();
        assert_eq!(report.imported_notes, 0);
        assert_eq!(report.projects.len(), 1);
        assert_eq!(
            report.projects[0].failed_sources,
            vec![format!(".claude/{folder}"), format!(".claude-b/{folder}")]
        );
    }

    #[test]
    fn claude_import_does_not_send_an_unresolved_existing_project_to_the_archive() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let memory_root = home.join(".hangar/memory");
        let repo = home.join("projetos/app-vinculado");
        fs::create_dir_all(&repo).unwrap();
        let folder = sanitize(repo.to_str().unwrap());
        let project_dir = home.join(".claude/projects").join(&folder);
        let mem = project_dir.join("memory");
        fs::create_dir_all(&mem).unwrap();
        fs::write(
            project_dir.join("s.jsonl"),
            format!("{}\n", serde_json::json!({ "cwd": repo })),
        )
        .unwrap();
        fs::write(mem.join("a.md"), "# Regra\n\nSempre revisar o diff.\n").unwrap();
        // Vínculo ilegível: a pasta existe, mas o projeto dela não resolve.
        fs::create_dir_all(&memory_root).unwrap();
        fs::write(memory_root.join("bindings.json"), "{").unwrap();

        let report = import_by_project(home, &memory_root, None).unwrap();
        assert_eq!(report.imported_notes, 0);
        assert_eq!(report.projects.len(), 1);
        assert!(report.projects[0].project_id.is_empty());
        assert_eq!(report.projects[0].project_label, "app-vinculado");
        assert!(report.projects[0].error.is_some());
        let private = crate::settings::private_root(&memory_root).unwrap();
        assert!(!private.join("app-vinculado").exists());
    }

    #[cfg(unix)]
    #[test]
    fn claude_path_reconstruction_gives_up_when_a_symlink_matches_the_branch() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        fs::create_dir_all(base.join("real/app")).unwrap();
        let only = base.join("work-app");
        fs::create_dir_all(&only).unwrap();
        std::os::unix::fs::symlink(base.join("real"), base.join("work")).unwrap();
        let folder = sanitize(base.join("work/app").to_str().unwrap());
        assert_eq!(reconstruct_existing_path(&folder), None);
        fs::remove_file(base.join("work")).unwrap();
        assert_eq!(reconstruct_existing_path(&folder), Some(only));
    }

    #[test]
    fn claude_memory_index_keeps_notes_that_only_link_to_external_markdown() {
        let notes = extract_memory_index_notes(
            "## Deploy\n- [Manual](https://example.org/deploy.md) — mantenha o ambiente anterior até validar a reversão.\n- [Regra](regra.md) — resumo da nota local\n",
        );
        assert_eq!(notes.len(), 1);
        assert!(notes[0].1.contains("example.org"));
        assert!(!notes[0].1.contains("regra.md"));
    }
}
