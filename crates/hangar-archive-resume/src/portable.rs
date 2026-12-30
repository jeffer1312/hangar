//! Conversa nativa levada a outra máquina: coletar na origem, pôr no destino e aposentar na origem.
//!
//! Os nomes no pacote são relativos à raiz das conversas do agente. Em B a raiz é: Claude, a pasta da
//! conta (\`projects/\` dentro dela); Codex, o \`CODEX_HOME\`; Pi e omp, a pasta \`sessions\`
//! (\`agent_root\`); Kimi, o \`kimi_home\`. A confiança na pasta fica com a abertura de lá.
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use hangar_session_open_policy::{AgentProvider, OpenError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{UUID, codex_rollouts, header, move_with, text};

const INDEX: &str = "session_index.jsonl";

/// A conversa posta em B e como retomá-la.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub session_id: String,
    /// O arquivo principal posto (no omp, o caminho da retomada; no Pi com \`fork\`, o do \`--fork\`).
    pub transcript: PathBuf,
    /// Pi em outra pasta: \`pi --fork <transcript>\`, que dá id novo à conversa.
    pub fork: bool,
    pub undo: Undo,
}

/// O que \`place\` fez, para desfazer; serializável para o registro durável de B. A cópia velha
/// guardada fica dentro da pasta do pacote e some com ela.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Undo {
    /// Arquivos postos.
    pub placed: Vec<PathBuf>,
    /// Pastas criadas, da mais funda à mais rasa; só saem vazias (o agente de lá pode ter gravado outra conversa nelas).
    pub created: Vec<PathBuf>,
    /// Cópia velha do mesmo id: (onde ficou guardada, de onde saiu).
    pub replaced: Vec<(PathBuf, PathBuf)>,
    /// Linha acrescentada ao índice do Kimi.
    pub index_line: Option<(PathBuf, String)>,
}

impl Undo {
    /// Desfaz e devolve o que não voltou (vazio = tudo desfeito).
    pub fn run(&self) -> Vec<String> {
        let mut left = Vec::new();
        for path in &self.placed {
            if let Err(error) = std::fs::remove_file(path) && error.kind() != std::io::ErrorKind::NotFound {
                left.push(format!("{}: {error}", path.display()));
            }
        }
        for dir in &self.created {
            // ponytail: pasta com outra coisa dentro fica; ela já não é só nossa.
            let _ = std::fs::remove_dir(dir);
        }
        for (kept, original) in &self.replaced {
            let back = if original.exists() { Err(std::io::Error::other("o lugar está ocupado")) } else { std::fs::rename(kept, original) };
            if let Err(error) = back { left.push(format!("{} -> {}: {error}", kept.display(), original.display())); }
        }
        if let Some((index, line)) = &self.index_line && let Err(error) = drop_line(index, line) {
            left.push(format!("{}: {error}", index.display()));
        }
        left
    }
}

fn drop_line(index: &Path, line: &str) -> std::io::Result<()> {
    let raw = std::fs::read_to_string(index)?;
    let mut lines: Vec<&str> = raw.lines().collect();
    if let Some(at) = lines.iter().rposition(|l| *l == line) { lines.remove(at); }
    let mut out = lines.join("\n");
    if !out.is_empty() { out.push('\n'); }
    hangar_core::fs::atomic_write(index, out.as_bytes())
}

fn refused(status: u16, code: &'static str, msg: impl Into<String>) -> OpenError { OpenError::new(status, code, msg) }

fn io_failed(what: &str, path: &Path, error: &std::io::Error) -> OpenError {
    refused(500, "machine_move_conversation_io", format!("{what} {}: {error}", path.display()))
        .with_params(json!({"path": path, "erro": error.to_string()}))
}

fn name_of(path: &Path) -> String { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }

/// O id no fim do \`<ts>_<id>.jsonl\` do Pi e do omp.
fn pi_id(name: &str) -> Option<&str> { name.strip_suffix(".jsonl")?.rsplit_once('_').map(|(_, id)| id).filter(|id| UUID.is_match(id)) }

/// O id e a pasta \`AAAA/MM/DD\` do \`rollout-AAAA-MM-DDThh-mm-ss-<id>.jsonl\`.
fn codex_name(name: &str) -> Option<(&str, String)> {
    let stem = name.strip_prefix("rollout-")?.strip_suffix(".jsonl")?;
    let id = stem.get(stem.len().checked_sub(36)?..).filter(|id| UUID.is_match(id))?;
    let date = stem.get(..10)?;
    let parts: Vec<&str> = date.split('-').collect();
    (parts.len() == 3 && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()))).then(|| (id, parts.join("/")))
}

/// As peças da conversa na origem: (raiz das conversas, \`(nome no pacote, peça)\`); peça é arquivo ou pasta.
fn units(provider: AgentProvider, transcript: &Path) -> Result<Vec<(String, PathBuf)>, OpenError> {
    let bad = || refused(400, "machine_move_conversation_unknown_layout", format!("conversa fora do lugar esperado: {}", transcript.display()));
    let name = name_of(transcript);
    let parent = transcript.parent().ok_or_else(bad)?;
    let folder = name_of(parent);
    let beside = |stem: &str| Some(parent.join(stem)).filter(|dir| dir.is_dir());
    Ok(match provider {
        AgentProvider::Claude => {
            let sid = name.strip_suffix(".jsonl").filter(|s| UUID.is_match(s)).ok_or_else(bad)?;
            let mut out = vec![(format!("projects/{folder}/{name}"), transcript.to_owned())];
            out.extend(beside(sid).map(|dir| (format!("projects/{folder}/{sid}"), dir)));
            out
        }
        AgentProvider::Codex => {
            let (_, date) = codex_name(&name).ok_or_else(bad)?;
            vec![(format!("sessions/{date}/{name}"), transcript.to_owned())]
        }
        AgentProvider::Pi | AgentProvider::Omp => {
            pi_id(&name).ok_or_else(bad)?;
            let mut out = vec![(format!("{folder}/{name}"), transcript.to_owned())];
            out.extend(beside(name.trim_end_matches(".jsonl")).map(|dir| (format!("{folder}/{}", name.trim_end_matches(".jsonl")), dir)));
            out
        }
        AgentProvider::Kimi => {
            // \`<kimi_home>/sessions/<wd>/<sid>/agents/main/wire.jsonl\`
            let session = transcript.ancestors().nth(3).ok_or_else(bad)?;
            let wd = session.parent().ok_or_else(bad)?;
            vec![(format!("sessions/{}/{}", name_of(wd), name_of(session)), session.to_owned())]
        }
        AgentProvider::Antigravity => return Err(refused(409, "machine_move_conversation_not_portable",
            "a conversa do Antigravity só vai por resumo")),
        AgentProvider::OpenCode => return Err(refused(409, "machine_move_conversation_not_portable",
            "a conversa do OpenCode mora no banco dele e não vai para outra máquina")),
    })
}

fn files_under(name: &str, path: &Path, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            files_under(&format!("{name}/{}", entry.file_name().to_string_lossy()), &entry.path(), out)?;
        }
    } else if meta.is_file() {
        out.push((name.to_owned(), path.to_owned()));
    }
    // ponytail: atalho dentro da pasta da conversa não vai (o pacote só leva arquivo comum).
    Ok(())
}

fn listed(provider: AgentProvider, transcript: &Path) -> Result<Vec<(String, PathBuf)>, OpenError> {
    let mut out = Vec::new();
    for (name, unit) in units(provider, transcript)? {
        files_under(&name, &unit, &mut out).map_err(|e| io_failed("não consegui ler", &unit, &e))?;
    }
    Ok(out)
}

/// O índice do Kimi e a linha desta sessão nele; os outros agentes não têm.
fn index_line(provider: AgentProvider, transcript: &Path) -> Result<Option<String>, OpenError> {
    if provider != AgentProvider::Kimi { return Ok(None); }
    let session = transcript.ancestors().nth(3).unwrap_or(transcript);
    let index = session.ancestors().nth(3).unwrap_or(session).join(INDEX);
    let sid = name_of(session);
    let raw = std::fs::read(&index).map_err(|e| io_failed("não consegui ler", &index, &e))?;
    raw.split(|b| *b == b'\n').rev().filter_map(|l| serde_json::from_slice::<Value>(l).ok())
        .find(|o| o["sessionId"] == sid.as_str()).map(|line| Some(format!("{line}\n")))
        .ok_or_else(|| refused(404, "machine_move_conversation_unknown_layout", format!("a sessão {sid} não está no índice do Kimi")))
}

/// O tamanho de cada arquivo que o `collect` levaria, sem gravar nada: o que a prévia mede.
///
/// # Errors
/// As mesmas recusas do `collect`.
pub fn sizes(provider: AgentProvider, transcript: &Path) -> Result<Vec<u64>, OpenError> {
    let files = listed(provider, transcript)?;
    let index = index_line(provider, transcript)?.map(|line| line.len() as u64);
    Ok(files.iter().map(|(_, file)| std::fs::metadata(file).map_or(0, |meta| meta.len())).chain(index).collect())
}

/// Os arquivos da conversa na origem, \`(nome no pacote, arquivo)\`. Sem \`file-history\` (com outra pasta o
/// \`/rewind\` pula o código), sem índices sqlite. No Kimi a linha do índice é gravada em \`staging\`.
///
/// # Erros
/// Antigravity (\`machine_move_conversation_not_portable\`), conversa fora do lugar esperado, falha de leitura.
pub fn collect(provider: AgentProvider, transcript: &Path, staging: &Path) -> Result<Vec<(String, PathBuf)>, OpenError> {
    let mut out = listed(provider, transcript)?;
    if let Some(line) = index_line(provider, transcript)? {
        let staged = staging.join(INDEX);
        std::fs::create_dir_all(staging).and_then(|()| std::fs::write(&staged, line))
            .map_err(|e| io_failed("não consegui gravar", &staged, &e))?;
        out.push((INDEX.to_owned(), staged));
    }
    Ok(out)
}

/// \`a\` é prefixo, em bytes, de \`b\`.
fn is_prefix(a: &Path, b: &Path) -> std::io::Result<bool> {
    if std::fs::metadata(a)?.len() > std::fs::metadata(b)?.len() { return Ok(false); }
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut x, mut y) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 { return Ok(true); }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] { return Ok(false); }
    }
}

/// Cópias do mesmo id já em B: (arquivo principal, peças a guardar).
fn old_copies(provider: AgentProvider, root: &Path, sid: &str, main_name: &str) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let dirs = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
    let with_beside = |file: PathBuf, stem: &str| {
        let dir = file.with_file_name(stem);
        let mut parts = vec![file.clone()];
        if dir.is_dir() { parts.push(dir); }
        (file, parts)
    };
    match provider {
        AgentProvider::Claude => dirs(&root.join("projects")).into_iter().map(|p| p.join(format!("{sid}.jsonl")))
            .filter(|f| f.is_file()).map(|f| with_beside(f, sid)).collect(),
        AgentProvider::Codex => codex_rollouts(root, sid).into_iter().map(|f| (f.clone(), vec![f])).collect(),
        AgentProvider::Pi | AgentProvider::Omp => dirs(root).into_iter()
            .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>())
            .filter(|f| f.is_file() && pi_id(&name_of(f)) == Some(sid))
            .map(|f| { let stem = name_of(&f).trim_end_matches(".jsonl").to_owned(); with_beside(f, &stem) }).collect(),
        AgentProvider::Kimi => {
            let session = root.join(Path::new(main_name).ancestors().nth(3).unwrap_or(Path::new("")));
            let wire = session.join("agents/main/wire.jsonl");
            if session.is_dir() { vec![(wire, vec![session])] } else { Vec::new() }
        }
        AgentProvider::Antigravity | AgentProvider::OpenCode => Vec::new(),
    }
}

/// Põe em B a conversa descompactada em \`unpacked\` (\`files\` são os nomes do pacote), na raiz \`root\` da
/// conta já resolvida pela abertura e no lugar nativo do \`cwd\` de lá. Cópia velha do mesmo id é trocada
/// só quando é prefixo da nova. Falha no meio desfaz o que fez.
///
/// # Erros
/// \`machine_move_conversation_other_path\` (omp e Kimi em outra pasta), \`machine_move_conversation_diverged\`
/// (cópia velha que não é prefixo), pacote sem a conversa, falha de disco.
pub fn place(provider: AgentProvider, unpacked: &Path, files: &[String], root: &Path, cwd: &str) -> Result<Placed, OpenError> {
    let missing = || refused(400, "machine_move_conversation_unknown_layout", "o pacote não traz a conversa");
    let depth = |n: &str| n.split('/').count();
    let main_name = files.iter().find(|n| match provider {
        AgentProvider::Claude => depth(n) == 3 && n.strip_suffix(".jsonl").and_then(|n| n.rsplit('/').next()).is_some_and(|s| UUID.is_match(s)),
        AgentProvider::Codex => depth(n) == 5 && codex_name(&name_of(Path::new(n.as_str()))).is_some(),
        AgentProvider::Pi | AgentProvider::Omp => depth(n) == 2 && pi_id(&name_of(Path::new(n.as_str()))).is_some(),
        AgentProvider::Kimi => depth(n) == 6 && n.ends_with("/agents/main/wire.jsonl"),
        AgentProvider::Antigravity | AgentProvider::OpenCode => false,
    }).ok_or_else(missing)?.clone();
    let main = unpacked.join(&main_name);
    let file = name_of(&main);
    let header_cwd = || header(&main, 5, |o| (o["type"] == "session").then(|| text(&o["cwd"])).flatten());
    let mut index_line = None;
    let (sid, fork) = match provider {
        AgentProvider::Claude => (file.trim_end_matches(".jsonl").to_owned(), false),
        AgentProvider::Codex => (codex_name(&file).map(|(id, _)| id.to_owned()).ok_or_else(missing)?, false),
        AgentProvider::Pi => (pi_id(&file).ok_or_else(missing)?.to_owned(), header_cwd().as_deref() != Some(cwd)),
        AgentProvider::Omp => {
            if header_cwd().as_deref() != Some(cwd) { return Err(other_path()); }
            (pi_id(&file).ok_or_else(missing)?.to_owned(), false)
        }
        AgentProvider::Kimi => {
            let raw = std::fs::read(unpacked.join(INDEX)).map_err(|_| missing())?;
            let line: Value = serde_json::from_slice(raw.trim_ascii()).map_err(|_| missing())?;
            if line["workDir"].as_str() != Some(cwd) { return Err(other_path()); }
            index_line = Some(line);
            (name_of(Path::new(&main_name).ancestors().nth(3).unwrap_or(Path::new(""))), false)
        }
        AgentProvider::Antigravity | AgentProvider::OpenCode => return Err(missing()),
    };
    // Claude: o projeto do cwd de lá; os outros, o mesmo nome relativo.
    let claude_from = main_name.split('/').nth(1).unwrap_or_default().to_owned();
    let target = hangar_workspace::worktrees::sanitize_cwd(cwd);
    let dest = |name: &str| match provider {
        AgentProvider::Claude => root.join("projects").join(&target).join(name.splitn(3, '/').nth(2).unwrap_or_default()),
        _ => root.join(name),
    };
    let mine: Vec<&String> = files.iter().filter(|n| n.as_str() != INDEX).collect();

    let olds = old_copies(provider, root, &sid, &main_name);
    for (old, _) in &olds {
        let prefix = is_prefix(old, &main).map_err(|e| io_failed("não consegui comparar", old, &e))?;
        if !prefix {
            return Err(refused(409, "machine_move_conversation_diverged", format!("{} já tem esta conversa com outro conteúdo", old.display()))
                .with_params(json!({"path": old})));
        }
    }
    let mut undo = Undo::default();
    let result = (|| {
        let kept = unpacked.join(".replaced");
        for (i, part) in olds.iter().flat_map(|(_, parts)| parts).enumerate() {
            let to = kept.join(i.to_string()).join(name_of(part));
            std::fs::create_dir_all(to.parent().unwrap_or(&kept)).and_then(|()| std::fs::rename(part, &to))
                .map_err(|e| io_failed("não consegui guardar a cópia velha", part, &e))?;
            undo.replaced.push((to, part.clone()));
        }
        // Pastas que ainda não existem, contadas antes de pôr qualquer arquivo.
        let mut created = BTreeSet::new();
        for name in &mine {
            for dir in dest(name).ancestors().skip(1).take_while(|d| !d.exists() && d.starts_with(root)) { created.insert(dir.to_owned()); }
        }
        undo.created = created.into_iter().rev().collect();
        undo.placed = mine.iter().map(|n| dest(n)).collect();
        if let Some(busy) = undo.placed.iter().find(|p| p.exists()) {
            let busy = busy.clone();
            undo.placed.clear();
            return Err(refused(409, "machine_move_conversation_diverged", format!("{} já existe", busy.display())).with_params(json!({"path": busy})));
        }
        if provider == AgentProvider::Claude {
            // O mover do Arquivo leva \`<sid>.jsonl\` e a pasta irmã para o projeto de lá.
            move_with(&|a, b| std::fs::rename(a, b), root, &claude_from, &target, &sid, unpacked.to_str(), root.to_str())?;
        } else {
            for name in &mine {
                let (from, to) = (unpacked.join(name), dest(name));
                std::fs::create_dir_all(to.parent().unwrap_or(root)).and_then(|()| std::fs::rename(&from, &to))
                    .map_err(|e| io_failed("não consegui pôr", &to, &e))?;
            }
        }
        if let Some(mut line) = index_line.take() {
            line["sessionDir"] = json!(dest(Path::new(&main_name).ancestors().nth(3).and_then(Path::to_str).unwrap_or_default()));
            let index = root.join(INDEX);
            let text = line.to_string();
            append(&index, &text).map_err(|e| io_failed("não consegui gravar", &index, &e))?;
            undo.index_line = Some((index, text));
        }
        Ok(())
    })();
    if let Err(error) = result {
        let left = undo.run();
        return Err(if left.is_empty() { error } else {
            let msg = format!("{}; não voltou: {}", error.msg, left.join("; "));
            OpenError { msg, params: json!({"nao_desfeito": left}), ..error }
        });
    }
    let transcript = dest(&main_name);
    Ok(Placed { session_id: sid, transcript, fork, undo })
}

fn other_path() -> OpenError {
    refused(409, "machine_move_conversation_other_path", "este agente só retoma a conversa na mesma pasta")
}

/// Acrescenta a linha, começando outra se o arquivo não terminar em quebra.
fn append(index: &Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    let ends_open = std::fs::read(index).ok().and_then(|raw| raw.last().copied()).is_some_and(|b| b != b'\n');
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(index)?;
    write!(out, "{}{line}\n", if ends_open { "\n" } else { "" })
}

/// Aposenta a conversa em A: as peças dela vão para \`trash\` (a lixeira do Hangar) e saem do Arquivo.
///
/// # Erros
/// O que não saiu do lugar, com o caminho; o que já saiu fica na lixeira.
pub fn retire(provider: AgentProvider, transcript: &Path, trash: &Path) -> Result<(), OpenError> {
    let mut left = Vec::new();
    for (name, unit) in units(provider, transcript)? {
        let to = trash.join(&name);
        if let Err(error) = std::fs::create_dir_all(to.parent().unwrap_or(trash)).and_then(|()| std::fs::rename(&unit, &to)) {
            left.push(format!("{}: {error}", unit.display()));
        }
    }
    if left.is_empty() { return Ok(()); }
    Err(refused(500, "machine_move_conversation_retire", format!("a conversa não saiu toda: {}", left.join("; ")))
        .with_params(json!({"nao_desfeito": left})))
}
