//! Localiza conversas arquivadas e prepara sua retomada na conta e na pasta escolhidas.
#![forbid(unsafe_code)]

mod agent_paths;
mod lenient;
pub mod portable;

pub use agent_paths::{kimi_home, omp_agent_dir};
pub use lenient::resolve_lenient;

use std::collections::BTreeMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};

use hangar_core::account_env::Account;
use hangar_session_open_policy::{AgentProvider, OpenError, SessionOpenRequest, SessionSpec, sanitize_session_name};

/// O corpo do Python (`ResumeArchivedBody`): estrito e todo opcional.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveBody {
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub engine_account: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub config_dir: Option<String>,
    #[serde(default = "claude")]
    pub provider: String,
    #[serde(default)]
    pub codex_account: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Com ou sem terminal acima do padrão do servidor (`None`: o padrão).
    #[serde(default)]
    pub headless: Option<bool>,
    /// A pasta que a pessoa escolheu quando a da conversa sumiu; vence a gravada.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Fora do fio: as escolhas de abertura que a retomada repete; o que a localização da conversa decide vence.
    #[serde(skip)]
    pub options: Option<Box<SessionOpenRequest>>,
}

fn claude() -> String { "claude".into() }

impl ArchiveBody {
    /// Corpo ausente vale o padrão.
    pub fn parse(bytes: &[u8]) -> Result<Self, OpenError> {
        if bytes.iter().all(u8::is_ascii_whitespace) { return Ok(Self { provider: claude(), ..Default::default() }); }
        serde_json::from_slice(bytes).map_err(|e| OpenError::invalid_body(&e.to_string()))
    }
}

pub static PROJECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9-]+\z").unwrap());
pub static UUID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\z").unwrap());
static KIMI_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\Asession_[0-9a-fA-F-]{36}\z").unwrap());

/// Como os `ValueError`/`FileNotFoundError` do Python viram resposta na rota.
#[derive(Debug)]
pub enum Miss { Invalid, Absent, Coded(OpenError) }

impl From<Miss> for OpenError {
    fn from(miss: Miss) -> Self {
        match miss {
            Miss::Invalid => OpenError::new(400, "erro_path_invalido", "invalid path"),
            Miss::Absent => OpenError::new(404, "erro_transcript_nao_encontrado", "transcript not found"),
            Miss::Coded(error) => error,
        }
    }
}

/// As contas elegíveis para a retomada e o catálogo completo para conferir a dona do rollout.
pub struct CodexAccounts {
    pub candidates: Vec<Account>,
    pub all: Vec<Account>,
}

/// Registros que a máquina consulta quando o provedor da conversa precisa deles.
pub trait ArchiveRecords {
    /// Consulta a conta pedida e o catálogo que permite identificar a dona da conversa.
    ///
    /// # Erros
    /// Propaga a recusa da conta pedida ou uma falha de leitura do catálogo.
    fn codex_accounts(&self, env: &BTreeMap<String, String>, requested: Option<&str>) -> Result<CodexAccounts, OpenError>;
    /// Última configuração conhecida da conversa Claude, incluindo o vínculo com a conta do motor.
    fn archived_claude(&self, home: &Path, sid: &str) -> Option<SessionSpec>;
}

/// O que a abertura precisa saber da máquina para achar a conversa.
pub struct Where<'a> {
    pub home: &'a Path,
    pub env: &'a BTreeMap<String, String>,
    /// `projects` da conta do servidor (a do processo, `None` no `_contas`).
    pub server_projects: &'a Path,
    /// As contas Claude do catálogo, pela ordem dele.
    pub config_dirs: &'a [String],
    /// As sessões vivas e o transcript de cada uma.
    pub live: &'a [(String, String)],
}

/// `_contas`: (conta, `projects`) das contas Claude a varrer; a do servidor por último, se ainda não veio.
fn claude_accounts(w: &Where, only: Option<&str>) -> Vec<(Option<String>, PathBuf)> {
    if let Some(dir) = only { return vec![(Some(dir.to_owned()), Path::new(dir).join("projects"))]; }
    let real = |p: &Path| p.canonicalize().ok();
    let mut out: Vec<(Option<String>, PathBuf)> = Vec::new();
    let mut seen = Vec::new();
    for dir in w.config_dirs {
        let projects = Path::new(dir).join("projects");
        let Some(r) = real(&projects) else { continue };
        if seen.contains(&r) { continue; }
        seen.push(r);
        out.push((Some(dir.clone()), projects));
    }
    if real(w.server_projects).is_some_and(|r| !seen.contains(&r)) { out.push((None, w.server_projects.to_owned())); }
    out
}

/// `conta_de`: a conta que guarda a conversa (`None` = a do servidor).
fn claude_owner(w: &Where, project: &str, sid: &str) -> Result<Option<String>, Miss> {
    if !PROJECT.is_match(project) || !UUID.is_match(sid) { return Err(Miss::Invalid); }
    claude_accounts(w, None).into_iter().find(|(_, base)| base.join(project).join(format!("{sid}.jsonl")).is_file())
        .map(|(cfg, _)| cfg).ok_or(Miss::Absent)
}

/// `archive_jsonl` do Claude: sem conta, a primeira que tiver o arquivo.
fn claude_jsonl(w: &Where, project: &str, sid: &str, config_dir: Option<&str>) -> Result<PathBuf, Miss> {
    if !PROJECT.is_match(project) || !UUID.is_match(sid) { return Err(Miss::Invalid); }
    claude_accounts(w, config_dir).into_iter().map(|(_, base)| base.join(project).join(format!("{sid}.jsonl")))
        .find(|p| p.is_file()).ok_or(Miss::Absent)
}

/// O primeiro valor que `field` acha nas `lines` primeiras linhas JSON do arquivo.
pub fn header(path: &Path, lines: usize, field: impl Fn(&Value) -> Option<String>) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    std::io::BufReader::new(file).split(b'\n').take(lines).flatten()
        .filter_map(|line| serde_json::from_slice::<Value>(&line).ok()).find_map(|obj| field(&obj))
}

fn mtime(path: &Path) -> std::time::SystemTime { path.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH) }

pub(crate) fn text(value: &Value) -> Option<String> { value.as_str().filter(|s| !s.is_empty()).map(str::to_owned) }

/// `_pi_jsonl`: o mais novo `*/*_<id>.jsonl` da raiz do agente.
fn pi_jsonl(root: &Path, sid: &str) -> Result<PathBuf, Miss> {
    if !UUID.is_match(sid) { return Err(Miss::Invalid); }
    let suffix = format!("_{sid}.jsonl");
    std::fs::read_dir(root).into_iter().flatten().flatten().map(|d| d.path()).filter(|d| d.is_dir())
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()).collect::<Vec<_>>())
        .filter(|f| f.is_file() && f.file_name().is_some_and(|n| n.to_string_lossy().ends_with(&suffix)))
        .max_by_key(|f| mtime(f)).ok_or(Miss::Absent)
}

/// O transcript de uma conversa do Antigravity e a conta Google que o guarda, procurado em todas as contas: o id é
/// UUID e não se repete entre elas; se repetir, vale o mais novo.
pub fn agy_found(home: &Path, sid: &str) -> Result<(PathBuf, hangar_antigravity::Account), Miss> {
    if !hangar_antigravity::paths::valid_conversation_id(sid) { return Err(Miss::Invalid); }
    hangar_antigravity::paths::known_accounts(home).into_iter()
        .filter_map(|account| account.transcript_path(home, sid).filter(|p| p.is_file()).map(|p| (p, account)))
        .max_by_key(|(p, _)| mtime(p)).ok_or(Miss::Absent)
}

/// O espelho da conversa do OpenCode; a conversa mesma mora no banco dele.
fn opencode_jsonl(home: &Path, sid: &str) -> Result<PathBuf, Miss> {
    if !hangar_opencode::client::valid_id("ses_", sid) { return Err(Miss::Invalid); }
    Some(hangar_opencode::mirror::file(home, sid)).filter(|path| path.is_file()).ok_or(Miss::Absent)
}

/// `_kimi_conversas`: a entrada mais recente do índice com o wire gravado (o wire e a pasta da sessão).
pub fn kimi_jsonl(kimi_home: &Path, sid: &str) -> Result<(PathBuf, Option<String>), Miss> {
    if !KIMI_ID.is_match(sid) { return Err(Miss::Invalid); }
    let index = std::fs::read(kimi_home.join("session_index.jsonl")).map_err(|_| Miss::Absent)?;
    index.split(|b| *b == b'\n').rev().filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .find(|o| o["sessionId"] == sid && o["sessionDir"].as_str().is_some_and(|d| !d.is_empty()))
        .and_then(|o| {
            let wire = Path::new(o["sessionDir"].as_str()?).join("agents").join("main").join("wire.jsonl");
            wire.is_file().then(|| (wire, text(&o["workDir"])))
        }).ok_or(Miss::Absent)
}

/// `_under` do `codex_contas`: o caminho real dentro da raiz.
fn under(path: &Path, root: &Path) -> bool {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| std::path::absolute(p).unwrap_or_else(|_| p.to_owned()));
    real(path).starts_with(real(root))
}

/// `account_for_rollout`: a conta Codex cuja `sessions`/`archived_sessions` guarda o rollout.
pub fn codex_owner<'a>(accounts: &'a [Account], rollout: &Path) -> Result<Option<&'a Account>, Miss> {
    let found: Vec<&Account> = accounts.iter()
        .filter(|a| under(rollout, &a.home.join("sessions")) || under(rollout, &a.home.join("archived_sessions"))).collect();
    if found.len() > 1 {
        return Err(Miss::Coded(OpenError::new(409, "codex_account_ambiguous_rollout", "o rollout está em mais de uma conta Codex")
            .with_params(json!({"path": rollout, "accounts": found.iter().map(|a| a.id.clone()).collect::<Vec<_>>()}))));
    }
    Ok(found.into_iter().next())
}

/// Os rollouts `rollout-*-<id>.jsonl` da conta, nas duas raízes.
pub(crate) fn codex_rollouts(home: &Path, sid: &str) -> Vec<PathBuf> {
    fn walk(dir: &Path, suffix: &str, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() { walk(&path, suffix, out); }
            else if path.file_name().is_some_and(|n| { let n = n.to_string_lossy(); n.starts_with("rollout-") && n.ends_with(suffix) }) { out.push(path); }
        }
    }
    let mut out = Vec::new();
    let suffix = format!("-{sid}.jsonl");
    for root in [home.join("sessions"), home.join("archived_sessions")] { walk(&root, &suffix, &mut out); }
    out
}

/// `_codex_jsonl`: o rollout da conversa e a conta dona; conta pedida que não é a dona é conflito.
fn codex_jsonl(accounts: &[Account], sid: &str, asked: Option<&str>) -> Result<(PathBuf, String), Miss> {
    let mismatch = |origin: &str| Miss::Coded(OpenError::new(409, "codex_account_archive_mismatch", "a conversa é de outra conta Codex")
        .with_params(json!({"account_id": asked, "origin_account": origin})));
    let mut found: Vec<(PathBuf, String)> = Vec::new();
    for account in accounts.iter().filter(|a| asked.is_none_or(|id| a.id == id)) {
        for path in codex_rollouts(&account.home, sid) {
            if let Some(owner) = codex_owner(accounts, &path)? && owner.id == account.id { found.push((path, owner.id.clone())); }
        }
    }
    if let Some(asked) = asked && found.is_empty() {
        for account in accounts.iter().filter(|a| a.id != asked) {
            for path in codex_rollouts(&account.home, sid) {
                if let Some(owner) = codex_owner(accounts, &path)? && owner.id != asked { return Err(mismatch(&owner.id)); }
            }
        }
    }
    let mut ids: Vec<&String> = found.iter().map(|(_, id)| id).collect();
    ids.sort();
    ids.dedup();
    if asked.is_none() && ids.len() > 1 {
        return Err(Miss::Coded(OpenError::new(409, "codex_account_ambiguous_rollout", "a conversa está em mais de uma conta Codex")
            .with_params(json!({"session_id": sid, "accounts": ids}))));
    }
    found.into_iter().max_by_key(|(p, _)| mtime(p)).ok_or(Miss::Absent)
}

/// O rollout que veio de uma transferência com histórico composto: retomá-lo exige conferir a fronteira
/// dela. Índice ou registro ilegível também recusa; troca de sessão nova sem histórico (`source` e
/// `boundary` nulos) é uma thread Codex nativa e pode ser retomada normalmente.
fn from_transfer(home: &Path, codex_home: &Path, thread: &str) -> bool {
    let home_text = codex_home.canonicalize().unwrap_or_else(|_| codex_home.to_owned()).to_string_lossy().into_owned();
    let key = format!("[{}, {}]", serde_json::to_string(&home_text).unwrap_or_default(), serde_json::to_string(thread).unwrap_or_default());
    let digest: String = ring::digest::digest(&ring::digest::SHA256, key.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let base = home.join(".hangar").join("conversation-transfers");
    let ids = match std::fs::read(base.join("indexes").join(format!("thread-{digest}.json"))) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
        Ok(raw) => match serde_json::from_slice::<Value>(&raw).ok().and_then(|v| v.as_array().cloned()) {
            Some(ids) => ids,
            None => return true,
        },
    };
    for id in ids {
        let Some(id) = id.as_str().filter(|s| s.len() == 36 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')) else {
            return true;
        };
        let Ok(raw) = std::fs::read(base.join(format!("{id}.json"))) else { return true };
        let Ok(record) = serde_json::from_slice::<Value>(&raw) else { return true };
        let empty_complete = record["phase"] == "complete" && record["source"].is_null() && record["boundary"].is_null();
        if !empty_complete {
            return true;
        }
    }
    false
}

/// A raiz das conversas do Pi ou do omp.
pub fn agent_root(w: &Where, provider: AgentProvider) -> PathBuf { sessions_root(w.home, w.env, provider, None) }

/// A pasta das conversas do Pi, ou do omp no perfil dado.
pub fn sessions_root(home: &Path, env: &BTreeMap<String, String>, provider: AgentProvider, omp_profile: Option<&str>) -> PathBuf {
    match provider {
        AgentProvider::Pi => env.get("PI_CODING_AGENT_SESSION_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)
            .unwrap_or_else(|| home.join(".pi").join("agent").join("sessions")),
        _ => omp_agent_dir(home, env, omp_profile).join("sessions"),
    }
}

/// O rollout Codex da conversa, a conta dona e a casa dela; conta pedida desconhecida é o erro dela.
fn codex_found(w: &Where, records: &dyn ArchiveRecords, sid: &str, asked: Option<&str>) -> Result<(PathBuf, String, PathBuf), OpenError> {
    let CodexAccounts { candidates, all } = records.codex_accounts(w.env, asked)?;
    let (transcript, owner) = match codex_jsonl(&all, sid, asked) {
        Ok(found) if candidates.iter().any(|a| a.id == found.1) => found,
        Ok(_) => return Err(Miss::Absent.into()),
        Err(miss) => return Err(miss.into()),
    };
    let home = all.iter().find(|a| a.id == owner).map(|a| a.home.clone()).unwrap_or_default();
    Ok((transcript, owner, home))
}

/// `archive_jsonl` das leituras do Arquivo: o transcript e, no Codex, a casa da conta dona. Sem a
/// conta, o Claude vale a primeira conta que tiver o arquivo.
pub fn locate(w: &Where, records: &dyn ArchiveRecords, project: &str, sid: &str, config_dir: Option<&str>, provider: AgentProvider, codex_account: Option<&str>)
    -> Result<(PathBuf, Option<PathBuf>), OpenError> {
    Ok(match provider {
        AgentProvider::Claude => {
            let project = claude_project(w, project, sid)?;
            (claude_jsonl(w, &project, sid, config_dir)?, None)
        }
        AgentProvider::Pi | AgentProvider::Omp => (pi_jsonl(&agent_root(w, provider), sid)?, None),
        AgentProvider::Kimi => (kimi_jsonl(&kimi_home(w.home, w.env), sid)?.0, None),
        AgentProvider::Antigravity => (agy_found(w.home, sid)?.0, None),
        AgentProvider::OpenCode => (opencode_jsonl(w.home, sid)?, None),
        AgentProvider::Codex => {
            if !UUID.is_match(sid) { return Err(Miss::Invalid.into()); }
            let (transcript, _, home) = codex_found(w, records, sid, codex_account)?;
            (transcript, Some(home))
        }
    })
}

/// `worktrees.redirect`: a worktree apagada pelo Hangar retoma na pasta principal.
pub fn redirect(home: &Path, cwd: String) -> String {
    if Path::new(&cwd).is_dir() { return cwd; }
    let removed = hangar_workspace::worktrees::removed_at(&home.join(".hangar").join("worktrees-removidas.json"));
    removed.into_iter().find(|(path, _)| Path::new(&cwd).starts_with(path)).map_or(cwd, |(_, main)| main)
}

/// O cabeçalho do transcript segue com a pasta antiga: sem este registro, a próxima retomada voltaria a ela.
fn chosen_folders(home: &Path) -> PathBuf { home.join(".hangar").join("resume-folders.json") }

fn chosen_folder(file: &Path, sid: &str) -> Option<String> {
    let folders: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    folders[sid].as_str().map(str::to_owned)
}

fn remember_folder(file: &Path, sid: &str, cwd: &str) {
    // Duas retomadas ao mesmo tempo: sem a fila, a segunda gravação apagaria a primeira.
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = WRITE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut folders = match std::fs::read(file) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({}),
        read => match read.ok().and_then(|raw| serde_json::from_slice::<Value>(&raw).ok()).filter(Value::is_object) {
            Some(folders) => folders,
            // Regravar por cima apagaria as pastas das outras conversas.
            None => return tracing::warn!(file = %file.display(), "registro de pastas ilegivel; a pasta escolhida nao foi guardada"),
        },
    };
    folders[sid] = json!(cwd);
    // A sessão já abriu: sem o registro, a próxima retomada só pergunta a pasta de novo.
    if hangar_workspace::worktree_settings::write_json(file, &folders).is_err() {
        tracing::warn!(file = %file.display(), "nao consegui guardar a pasta escolhida");
    }
}

/// A conversa achada: o transcript, a pasta dela e, no Claude, a conta dona (no Antigravity, a pasta da conta Google
/// adicional); no Codex, a conta.
pub struct Found { pub transcript: PathBuf, pub cwd: String, pub owner: Option<String>, pub codex_account: Option<String> }

/// O pedido de abertura da retomada e o que a rota faz em volta dele.
pub struct Plan { pub request: SessionOpenRequest, pub found: Found, pub provider: AgentProvider, pub project: String, pub relocated: bool, pub remember: Option<PathBuf> }

impl Plan {
    /// Guarda a escolha de pasta depois que a sessão abriu.
    pub fn remember_folder(&self, sid: &str) {
        if let Some(file) = &self.remember {
            remember_folder(file, sid, &self.found.cwd);
        }
    }
}

/// `-` no lugar do projeto: a pasta que guarda a conversa Claude, em qualquer conta (o id é único).
fn claude_project(w: &Where, project: &str, sid: &str) -> Result<String, Miss> {
    if project != "-" { return Ok(project.to_owned()); }
    if !UUID.is_match(sid) { return Err(Miss::Invalid); }
    let file = format!("{sid}.jsonl");
    claude_accounts(w, None).into_iter().find_map(|(_, base)| std::fs::read_dir(base).ok()?.flatten()
        .find(|e| e.path().join(&file).is_file())?.file_name().into_string().ok()).ok_or(Miss::Absent)
}

/// As validações e a busca do `resume_archived`, na ordem dele; o nome livre vem por último.
pub fn plan(
    w: &Where,
    records: &dyn ArchiveRecords,
    name_in_use: impl Fn(&str) -> Result<bool, OpenError>,
    project: &str,
    sid: &str,
    body: ArchiveBody,
) -> Result<Plan, OpenError> {
    if body.config_dir.as_ref().is_some_and(|dir| !w.config_dirs.contains(dir)) {
        return Err(OpenError::new(400, "erro_config_dir_invalido", "config_dir invalido"));
    }
    let provider = AgentProvider::parse(&body.provider).ok_or_else(|| OpenError::new(400, "erro_provider_invalido", "provider invalido"))?;
    if body.codex_account.is_some() && provider != AgentProvider::Codex {
        return Err(OpenError::new(400, "codex_account_so_codex", "codex_account só vale para provider codex"));
    }
    if provider == AgentProvider::Codex && !UUID.is_match(sid) {
        return Err(OpenError::new(400, "erro_rollout_sem_id", "nome de rollout sem id de conversa"));
    }
    let project = if provider == AgentProvider::Claude { claude_project(w, project, sid)? } else { project.to_owned() };
    let project = project.as_str();
    let found = match provider {
        AgentProvider::Claude => {
            // A conta pedida vence; sem ela, a dona (a conversa noutra conta morre com "No conversation found").
            // Pedida outra conta, a conversa é procurada onde está e muda de conta depois da resolução.
            let lookup = match claude_owner(w, project, sid) {
                Ok(owner) => owner,
                Err(_) => body.config_dir.clone(),
            };
            let transcript = claude_jsonl(w, project, sid, lookup.as_deref())?;
            let cwd = header(&transcript, 60, |o| text(&o["cwd"]));
            Found { transcript, cwd: cwd.unwrap_or_default(), owner: lookup, codex_account: None }
        }
        AgentProvider::Pi | AgentProvider::Omp => {
            let profile = body.options.as_ref().and_then(|options| options.omp_profile.as_deref());
            let transcript = pi_jsonl(&sessions_root(w.home, w.env, provider, profile), sid)?;
            let cwd = header(&transcript, 5, |o| (o["type"] == "session").then(|| text(&o["cwd"])).flatten());
            Found { transcript, cwd: cwd.unwrap_or_default(), owner: None, codex_account: None }
        }
        AgentProvider::Kimi => {
            let (transcript, cwd) = kimi_jsonl(&kimi_home(w.home, w.env), sid)?;
            Found { transcript, cwd: cwd.unwrap_or_default(), owner: None, codex_account: None }
        }
        AgentProvider::Antigravity => {
            // A conversa só existe na pasta da conta que a criou: a retomada abre nessa conta.
            let (transcript, account) = agy_found(w.home, sid)?;
            let cwd = hangar_antigravity::paths::workspace_of(&account, w.home, sid);
            let owner = account.gemini_home.map(|dir| dir.to_string_lossy().into_owned());
            Found { transcript, cwd: cwd.unwrap_or_default(), owner, codex_account: None }
        }
        AgentProvider::OpenCode => {
            let transcript = opencode_jsonl(w.home, sid)?;
            let cwd = header(&transcript, 5, |o| text(&o["cwd"]));
            Found { transcript, cwd: cwd.unwrap_or_default(), owner: None, codex_account: None }
        }
        AgentProvider::Codex => {
            let (transcript, owner, home) = codex_found(w, records, sid, body.codex_account.as_deref())?;
            if from_transfer(w.home, &home, sid) {
                return Err(OpenError::new(409, "session_transfer_resume_unsupported",
                    "esta conversa veio de uma transferência do Claude para o Codex; retomá-la pelo Arquivo ainda não é possível"));
            }
            let cwd = header(&transcript, 5, |o| (o["type"] == "session_meta").then(|| text(&o["payload"]["cwd"])).flatten());
            Found { transcript, cwd: cwd.unwrap_or_default(), owner: None, codex_account: Some(owner) }
        }
    };
    if found.cwd.is_empty() { return Err(OpenError::new(422, "erro_cwd_ausente", "cwd not found in transcript")); }
    let chosen = body.cwd.clone().filter(|cwd| !cwd.is_empty());
    // O Pi cria uma sessão vazia quando não acha o id na pasta nova; omp e Kimi também guardam a conversa pela pasta.
    if chosen.is_some() && !matches!(provider, AgentProvider::Claude | AgentProvider::Codex) {
        return Err(OpenError::new(422, "erro_outra_pasta_sem_suporte", "este agente nao retoma em outra pasta"));
    }
    let folders = chosen_folders(w.home);
    let remember = chosen.is_some().then(|| folders.clone());
    let cwd = chosen.or_else(|| chosen_folder(&folders, sid)).unwrap_or_else(|| redirect(w.home, found.cwd.clone()));
    // Pasta escolhida igual ao cabeçalho: a conversa pode estar noutro projeto, de uma retomada anterior.
    let relocated = remember.is_some() || cwd != found.cwd;
    let found = Found { cwd, ..found };
    // Um segundo processo no mesmo arquivo corromperia a conversa.
    let real = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p));
    let target = real(&found.transcript.to_string_lossy());
    if let Some((name, _)) = w.live.iter().find(|(_, jsonl)| real(jsonl) == target) {
        return Err(OpenError::new(409, "erro_conversa_viva", "conversa já está aberta").with_params(json!({"sessao": name})));
    }
    let base = sanitize_session_name(body.name.as_deref()
        .unwrap_or_else(|| Path::new(&found.cwd).file_name().and_then(|n| n.to_str()).unwrap_or("")));
    let base = if base.is_empty() { "sessao".to_owned() } else { base };
    let mut name = base.clone();
    for i in 2.. {
        if !name_in_use(&name)? { break; }
        name = format!("{base}-{i}");
    }
    let config_dir = body.config_dir.clone().or_else(|| found.owner.clone());
    let mut request = SessionOpenRequest { name: Some(name), cwd: found.cwd.clone(), config_dir, provider: Some(provider.name().into()),
        codex_account: found.codex_account.clone(), account_bound: provider == AgentProvider::Codex,
        engine: body.engine, engine_account: body.engine_account, model: body.model,
        headless: body.headless, resume_existing: true, ..body.options.map(|options| *options).unwrap_or_default() };
    if provider == AgentProvider::Claude
        && let Some(previous) = records.archived_claude(w.home, sid)
        && let hangar_session_open_policy::Account::Engine { name, account: Some(account), binding: Some(binding), .. } = previous.account {
        if request.engine.as_deref().is_some_and(|value| value != name) {
            return Err(OpenError::new(409, "erro_cliproxy_conta", "A conversa arquivada usa outra conta ChatGPT. Retome com o motor original."));
        }
        request.engine = Some(name);
        request.engine_account = request.engine_account.filter(|requested| requested != &account);
        request.resume_engine_binding = Some(binding);
        request.model = request.model.or(previous.model);
    }
    Ok(Plan { request, found, provider, project: project.to_owned(), relocated, remember })
}

/// O que já existe no destino fica: é da retomada que o criou. O resto chega à pasta que a sessão lê.
fn move_missing(rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>, from: &Path, to: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(from)? {
        let path = entry?.path();
        let Some(name) = path.file_name() else { continue };
        let dst = to.join(name);
        if !dst.exists() { rename(&path, &dst)?; } else if path.is_dir() && dst.is_dir() { move_missing(rename, &path, &dst)?; }
    }
    Ok(())
}

/// `move_conversation`: a conversa vai inteira para a conta `to` e a pasta de projeto `target` (o
/// `<id>.jsonl` e a pasta irmã), sem cópia na origem. Já estava lá: `false`.
pub fn move_conversation(server_projects: &Path, project: &str, target: &str, sid: &str, from: Option<&str>, to: Option<&str>) -> Result<bool, OpenError> {
    move_with(&|a, b| std::fs::rename(a, b), server_projects, project, target, sid, from, to)
}

pub(crate) fn move_with(rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>, server_projects: &Path, project: &str, target: &str, sid: &str, from: Option<&str>, to: Option<&str>)
    -> Result<bool, OpenError> {
    let projects = |dir: Option<&str>| dir.map_or_else(|| server_projects.to_owned(), |d| Path::new(d).join("projects"));
    let (src, dst) = (projects(from).join(project), projects(to).join(target));
    // A conta padrão pode vir pelo nome da pasta e pela ausência: a mesma pasta não é mudança.
    let real = |p: &Path| p.parent().and_then(|p| p.canonicalize().ok());
    let same_account = from == to || real(&src).is_some_and(|s| real(&dst) == Some(s));
    if same_account && project == target { return Ok(false); }
    let file = format!("{sid}.jsonl");
    // Link deixado no destino: o arquivo já é o mesmo.
    if dst.join(&file).canonicalize().is_ok_and(|d| src.join(&file).canonicalize().is_ok_and(|s| s == d)) { return Ok(false); }
    if dst.join(&file).exists() || (project == target && dst.join(sid).exists()) {
        return Err(OpenError::new(409, "erro_conversa_ja_na_conta", "a conta destino ja tem esta conversa"));
    }
    let failed = |e: std::io::Error| OpenError::new(500, "erro_mover_conversa", format!("nao consegui mover a conversa de conta: {e}"))
        .with_params(json!({"erro": e.to_string()}));
    std::fs::create_dir_all(&dst).map_err(failed)?;
    rename(&src.join(&file), &dst.join(&file)).map_err(failed)?;
    if src.join(sid).is_dir() && !dst.join(sid).exists() && let Err(error) = rename(&src.join(sid), &dst.join(sid)) {
        // Sem a pasta irmã a conversa perde tool-results e subagentes: melhor inteira na origem.
        if let Err(back) = rename(&dst.join(&file), &src.join(&file)) {
            let message = format!("nao consegui mover a conversa de conta: {error}; a conversa ficou partida entre as contas: {} e {}",
                dst.join(&file).display(), src.join(sid).display());
            tracing::error!(back = %back, "{message}");
            let line = json!({"evento": "sessao.conversa_partida", "nivel": "erro", "codigo": "erro_mover_conversa", "detalhe": message});
            // O teste deste caminho não suja o diário da máquina (as linhas com `/tmp/.tmp…` iam aos relatórios).
            let diary = if cfg!(test) { None } else { hangar_core::diag::diary_dir() };
            hangar_core::diag::record_blocking(diary.as_deref(), &[line], "conversa partida");
            return Err(OpenError::new(500, "erro_mover_conversa", message).with_params(json!({"erro": error.to_string()})));
        }
        return Err(failed(error));
    }
    // Retomada anterior em outra pasta já criou a irmã no destino. O que não passar fica na origem, sem barrar a abertura.
    if src.join(sid).is_dir() && let Err(error) = move_missing(rename, &src.join(sid), &dst.join(sid)) {
        tracing::warn!(error = %error, "parte da pasta irma ficou na origem");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    /// SF8: a pasta irmã que não muda e o arquivo que não volta deixam a conversa partida entre as
    /// contas, e o erro diz isso.
    #[test]
    fn a_move_that_cannot_be_undone_says_the_conversation_is_split() {
        let root = tempfile::tempdir().unwrap();
        let (a, b) = (root.path().join("a"), root.path().join("b"));
        std::fs::create_dir_all(a.join("projects/p/s1")).unwrap();
        std::fs::write(a.join("projects/p/s1.jsonl"), "{}").unwrap();
        let calls = std::cell::Cell::new(0);
        let rename = |_: &std::path::Path, _: &std::path::Path| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 { Ok(()) } else { Err(std::io::Error::other("ocupado")) }
        };
        let error = super::move_with(&rename, root.path(), "p", "p", "s1", a.to_str(), b.to_str()).unwrap_err();
        assert_eq!(calls.get(), 3, "a volta foi tentada");
        assert!(error.msg.contains("partida"), "{}", error.msg);
    }

    #[test]
    fn a_conversation_follows_its_new_folder_in_the_same_account() {
        let root = tempfile::tempdir().unwrap();
        let projects = root.path().join("projects");
        std::fs::create_dir_all(projects.join("velha/s1/subagents")).unwrap();
        std::fs::write(projects.join("velha/s1.jsonl"), "{}").unwrap();
        assert!(super::move_conversation(&projects, "velha", "nova", "s1", None, None).unwrap());
        assert!(projects.join("nova/s1.jsonl").is_file() && projects.join("nova/s1/subagents").is_dir());
        assert!(!projects.join("velha/s1.jsonl").exists());
    }

    #[test]
    fn a_sibling_left_by_an_earlier_resume_does_not_block_the_move() {
        let root = tempfile::tempdir().unwrap();
        let projects = root.path().join("projects");
        std::fs::create_dir_all(projects.join("velha/s1/subagents")).unwrap();
        std::fs::create_dir_all(projects.join("velha/s1/tool-results")).unwrap();
        std::fs::create_dir_all(projects.join("nova/s1/tool-results")).unwrap();
        std::fs::write(projects.join("velha/s1/tool-results/igual.txt"), "antigo").unwrap();
        std::fs::write(projects.join("nova/s1/tool-results/igual.txt"), "novo").unwrap();
        std::fs::write(projects.join("velha/s1/tool-results/so-antigo.txt"), "antigo").unwrap();
        std::fs::write(projects.join("velha/s1.jsonl"), "{}").unwrap();
        assert!(super::move_conversation(&projects, "velha", "nova", "s1", None, None).unwrap());
        assert!(projects.join("nova/s1.jsonl").is_file());
        assert!(projects.join("nova/s1/subagents").is_dir(), "a sessão só lê a irmã do destino");
        assert!(projects.join("nova/s1/tool-results/so-antigo.txt").is_file());
        assert_eq!(std::fs::read_to_string(projects.join("nova/s1/tool-results/igual.txt")).unwrap(), "novo");
    }

    #[test]
    fn an_antigravity_conversation_is_found_in_the_account_that_holds_it() {
        let home = tempfile::tempdir().unwrap();
        let extra = home.path().join(".antigravity-trabalho");
        std::fs::create_dir_all(&extra).unwrap();
        std::fs::write(extra.join(hangar_antigravity::paths::MARKER), "{}").unwrap();
        let (own, other) = ("11111111-1111-1111-1111-111111111111", "22222222-2222-2222-2222-222222222222");
        for (account, sid) in [(hangar_antigravity::Account::default(), own), (hangar_antigravity::Account::extra(extra.clone()), other)] {
            let path = account.transcript_path(home.path(), sid).unwrap();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "{}\n").unwrap();
        }
        let (path, account) = super::agy_found(home.path(), other).unwrap();
        assert_eq!(account.gemini_home.as_deref(), Some(extra.as_path()));
        assert!(path.starts_with(&extra));
        assert!(super::agy_found(home.path(), own).unwrap().1.is_default());
        assert!(matches!(super::agy_found(home.path(), "33333333-3333-3333-3333-333333333333"), Err(super::Miss::Absent)));
        assert!(matches!(super::agy_found(home.path(), "../../etc"), Err(super::Miss::Invalid)));
    }

    #[test]
    fn the_chosen_folder_stays_for_the_next_resume() {
        let root = tempfile::tempdir().unwrap();
        let file = super::chosen_folders(root.path());
        assert_eq!(super::chosen_folder(&file, "s1"), None);
        super::remember_folder(&file, "s1", "/primeira");
        super::remember_folder(&file, "s2", "/segunda");
        super::remember_folder(&file, "s1", "/outra");
        assert_eq!(super::chosen_folder(&file, "s1").as_deref(), Some("/outra"));
        assert_eq!(super::chosen_folder(&file, "s2").as_deref(), Some("/segunda"));
    }

    /// O perfil também diz onde o omp guarda a conversa.
    #[test]
    fn the_repeated_options_reach_the_opening_and_the_place_of_the_conversation_wins() {
        struct NoRecords;
        impl super::ArchiveRecords for NoRecords {
            fn codex_accounts(&self, _: &std::collections::BTreeMap<String, String>, _: Option<&str>) -> Result<super::CodexAccounts, super::OpenError> { unreachable!() }
            fn archived_claude(&self, _: &std::path::Path, _: &str) -> Option<super::SessionSpec> { None }
        }
        let home = tempfile::tempdir().unwrap();
        let (env, sid) = (std::collections::BTreeMap::new(), "00000000-0000-4000-8000-000000000001");
        let folder = super::omp_agent_dir(home.path(), &env, Some("trabalho")).join("sessions/w");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("1_{sid}.jsonl")), r#"{"type":"session","cwd":"/w"}"#).unwrap();
        let w = super::Where { home: home.path(), env: &env, server_projects: home.path(), config_dirs: &[], live: &[] };
        let options = super::SessionOpenRequest { cwd: "/outra".into(), read_only: true, effort: Some("high".into()), omp_profile: Some("trabalho".into()),
            ..Default::default() };
        let body = super::ArchiveBody { provider: "omp".into(), options: Some(Box::new(options)), ..Default::default() };
        let request = super::plan(&w, &NoRecords, |_| Ok(false), "-", sid, body).unwrap().request;
        assert!(request.read_only && request.resume_existing);
        assert_eq!((request.cwd.as_str(), request.effort.as_deref(), request.omp_profile.as_deref()), ("/w", Some("high"), Some("trabalho")));
    }

    #[test]
    fn empty_context_transfer_does_not_block_codex_archive_resume() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let codex_home = home.join(".codex");
        std::fs::create_dir_all(&codex_home).unwrap();
        let base = home.join(".hangar/conversation-transfers");
        std::fs::create_dir_all(base.join("indexes")).unwrap();

        let write_index = |thread: &str, id: &str| {
            let home_text = codex_home.canonicalize().unwrap().to_string_lossy().into_owned();
            let key = format!("[{}, {}]", serde_json::to_string(&home_text).unwrap(), serde_json::to_string(thread).unwrap());
            let digest: String = ring::digest::digest(&ring::digest::SHA256, key.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect();
            std::fs::write(base.join("indexes").join(format!("thread-{digest}.json")), format!("[\"{id}\"]")).unwrap();
        };

        let empty_id = "11111111-1111-4111-8111-111111111111";
        write_index("thread-empty", empty_id);
        std::fs::write(
            base.join(format!("{empty_id}.json")),
            r#"{"id":"11111111-1111-4111-8111-111111111111","phase":"complete","source":null,"boundary":null}"#,
        ).unwrap();
        assert!(!super::from_transfer(home, &codex_home, "thread-empty"));

        let with_source_id = "22222222-2222-4222-8222-222222222222";
        write_index("thread-imported", with_source_id);
        std::fs::write(
            base.join(format!("{with_source_id}.json")),
            r#"{"id":"22222222-2222-4222-8222-222222222222","phase":"complete","source":{"path":"/s"},"boundary":null}"#,
        ).unwrap();
        assert!(super::from_transfer(home, &codex_home, "thread-imported"));

        write_index("thread-orphan", "33333333-3333-4333-8333-333333333333");
        assert!(super::from_transfer(home, &codex_home, "thread-orphan"));
    }
}
