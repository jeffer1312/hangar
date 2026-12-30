//! O Arquivo: as pastas (`GET /api/archive`), as conversas de uma pasta (`/api/archive/{project}`), as
//! mais novas de tudo (`/api/archive/recent`) e as de um cwd (`/api/archive-por-cwd`). Port de
//! `archive.list_folders`/`list_conversations`/`list_recent` e `archive_providers.conversas`.
//! Cabeçalho, se tem usuário, se é conversa interna e última mensagem vêm do índice da busca; arquivo
//! fora dele, ou mudado depois da última passada, é lido do disco como o Python lê.
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{ConnectInfo, Path as RoutePath, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use hangar_api::chat::{ChatEvent, ChatKind};
use serde_json::{Value, json};

use hangar_account_catalog::{Account, AccountCatalog, AccountError, Provider as AccountProvider};
use hangar_archive_resume::{self as archive, PROJECT, UUID, Where};
use hangar_core::account_env::AccountEnvironment;
use hangar_core::edge::route_failed;
use hangar_core::http::{cors, json_response};
use hangar_session_open_policy::{AgentProvider, OpenError};

use crate::ArchiveRow;
use crate::host::{Admitted, Agents, Guest, Host, Machine};

const FOLDER_CAP: usize = 100;
const RECENT_CAP: i64 = 40;
const BY_CWD_CAP: i64 = 12;
const PROVIDERS: [&str; 6] = ["pi", "omp", "kimi", "codex", "antigravity", "opencode"];
// `_RESERVA_JANELA_S`: a reserva pré-aquecida vive no máximo 10 min.
const RESERVE_WINDOW: f64 = 15.0 * 60.0;
const TAIL_BYTES: u64 = 64 * 1024;
const HEAD_LINES: usize = 60;

/// As quatro rotas, para o porteiro do convidado com login.
pub fn matches(method: &Method, path: &str) -> bool {
    *method == Method::GET && (matches!(path, "/api/archive" | "/api/archive-por-cwd")
        || path.strip_prefix("/api/archive/").is_some_and(|rest| !rest.is_empty() && !rest.contains('/')))
}

/// Um transcript Claude: `(mtime, arquivo, pasta, conta, rótulo)` do `_contas`/`_folder_files`.
struct Claude { mtime: f64, md: std::fs::Metadata, path: PathBuf, project: String, config_dir: Option<String>, label: String, account: usize }

/// Uma conversa de Pi, omp, Kimi, Codex, Antigravity ou OpenCode (`archive_providers.Conversa`), com a conta Codex dona.
pub(crate) struct Other {
    pub(crate) provider: &'static str, pub(crate) cwd: Option<String>, pub(crate) sid: String, pub(crate) path: PathBuf,
    pub(crate) mtime: f64, pub(crate) codex: Option<Account>,
}

/// O cwd que o índice já leu de um transcript que não mudou depois da leitura; `None` = ler do disco.
pub(crate) type KnownCwd<'a> = &'a dyn Fn(&Path) -> Option<Option<String>>;

/// O que o Arquivo sabe de um transcript Claude.
struct Facts { preview: String, cwd: Option<String>, listed: bool, last: Option<String> }

/// `os.stat().st_mtime` do Python: `sec + nsec * 1e-9`.
fn py_mtime(md: &std::fs::Metadata) -> f64 {
    let d = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    d.as_secs() as f64 + f64::from(d.subsec_nanos()) * 1e-9
}

fn real(path: &Path) -> PathBuf { std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned()) }

#[cfg(not(test))]
pub(crate) use hangar_archive_resume::header;

#[cfg(test)]
thread_local! {
    /// Quantos cabeçalhos esta thread abriu: os testes conferem que transcript parado não é reaberto.
    pub(crate) static HEADER_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn header(path: &Path, lines: usize, field: impl Fn(&Value) -> Option<String>) -> Option<String> {
    HEADER_OPENS.with(|n| n.set(n.get() + 1));
    hangar_archive_resume::header(path, lines, field)
}

/// `_projeto_de`: a pasta do Claude para o cwd de outro agente.
pub(crate) fn project_of(cwd: Option<&str>) -> Option<String> {
    let project = hangar_workspace::worktrees::sanitize_cwd(cwd.filter(|c| !c.is_empty())?);
    PROJECT.is_match(&project).then_some(project)
}

fn account_error(e: AccountError) -> OpenError { OpenError::new(e.status, e.code, e.message).with_params(e.params) }

/// O pedido, com o que a máquina sabe agora.
struct Ctx<'a> {
    m: &'a Machine,
    /// (caminho, rótulo) das contas Claude do catálogo, na ordem dele.
    catalog: Vec<(String, String)>,
    index: HashMap<String, ArchiveRow>,
    live: HashSet<PathBuf>,
    closed: HashMap<String, String>,
    now: f64,
    /// A pasta do convidado com login: só entram conversas com cwd dentro dela.
    root: Option<PathBuf>,
    /// O convidado que pediu, para saber que nome de sessão ele vê.
    viewer: Option<Arc<dyn Guest>>,
}

impl<'a> Ctx<'a> {
    fn new(m: &'a Machine, live: HashSet<PathBuf>, root: Option<PathBuf>, viewer: Option<Arc<dyn Guest>>) -> Result<Self, OpenError> {
        let catalog = AccountCatalog::new(m.env()).claude_catalog().map_err(account_error)?.as_array().into_iter().flatten()
            .filter_map(|row| Some((row["path"].as_str()?.to_owned(), row["label"].as_str().unwrap_or("").to_owned()))).collect();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        Ok(Self { m, catalog, index: m.index.archive_rows(), live, closed: closed_names(&m.env().claude_base), now, root, viewer })
    }

    /// As do convidado: o cwd de cada uma só é lido depois de quem chama filtrar o resto.
    fn mine(&self, mut files: Vec<Claude>) -> Vec<Claude> {
        if self.root.is_some() {
            files.retain(|f| f.path.file_stem().and_then(|stem| stem.to_str()).is_some_and(|sid|
                !hangar_memory::privacy::private_conversation(&self.m.hangar_dir, sid))
                && self.inside(self.cwd(f).as_deref()));
        }
        files
    }

    fn others_mine(&self) -> Vec<Other> {
        let mut out = self.others();
        out.retain(|c| self.inside(c.cwd.as_deref()));
        out
    }

    /// Sem convidado tudo entra; com ele, só cwd conhecido dentro da pasta dele.
    fn inside(&self, cwd: Option<&str>) -> bool {
        self.root.as_deref().is_none_or(|root| cwd.is_some_and(|c| inside_root(root, c)))
    }

    /// `config_dir` pedido na grafia do catálogo; `Err` = conta fora dele.
    fn config_dir(&self, dir: Option<String>) -> Result<Option<String>, OpenError> {
        let Some(dir) = dir else { return Ok(None) };
        hangar_session_open_policy::known_config_dir(self.catalog.iter().map(|(path, _)| path.as_str()), &dir)
            .map(|known| Some(known.to_owned()))
            .ok_or_else(|| OpenError::new(400, "erro_config_dir_invalido", "config_dir invalido"))
    }

    /// `_contas`: (conta, rótulo, `projects`); a do servidor por último, se ainda não veio.
    fn accounts(&self, only: Option<&str>) -> Vec<(Option<String>, String, PathBuf)> {
        if let Some(dir) = only {
            let label = self.catalog.iter().find(|(path, _)| path == dir).map(|(_, l)| l.clone()).unwrap_or_default();
            return vec![(Some(dir.to_owned()), label, Path::new(dir).join("projects"))];
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for (dir, label) in &self.catalog {
            let projects = Path::new(dir).join("projects");
            if seen.insert(hangar_archive_resume::resolve_lenient(&projects)) { out.push((Some(dir.clone()), label.clone(), projects)); }
        }
        let own = self.m.env().claude_base.join("projects");
        if seen.insert(hangar_archive_resume::resolve_lenient(&own)) { out.push((None, String::new(), own)); }
        out
    }

    /// Os transcripts `<uuid>.jsonl` das contas; a conversa que mudou de pasta fica só no caminho
    /// mais novo (F9). Pasta ilegível é pulada com linha no diário, stat que falha tira o arquivo.
    fn claude_files(&self, only: Option<&str>) -> Vec<Claude> {
        let mut out: Vec<Claude> = Vec::new();
        let mut newest: HashMap<String, usize> = HashMap::new();
        let read_dir = |dir: &Path| std::fs::read_dir(dir).inspect_err(|e| if e.kind() != std::io::ErrorKind::NotFound {
            self.m.index.report_once("arquivo.pasta_ilegivel", &dir.to_string_lossy(), || format!("{}: {e}", dir.display()));
        }).into_iter().flatten().flatten();
        for (i, (config_dir, label, base)) in self.accounts(only).into_iter().enumerate() {
            for project in read_dir(&base) {
                let dir = project.path();
                if !dir.is_dir() { continue; }
                for file in read_dir(&dir) {
                    let name = file.file_name().to_string_lossy().into_owned();
                    if !hangar_workspace::worktrees::is_conversation_file(&name) { continue; }
                    let path = file.path();
                    let Ok(md) = std::fs::metadata(&path) else { continue };
                    let sid = name.trim_end_matches(".jsonl").to_owned();
                    let entry = Claude { mtime: py_mtime(&md), md, path, project: project.file_name().to_string_lossy().into_owned(),
                        config_dir: config_dir.clone(), label: label.clone(), account: i };
                    match newest.get(&sid) {
                        Some(&at) if out[at].mtime >= entry.mtime => {}
                        Some(&at) => out[at] = entry,
                        None => { newest.insert(sid, out.len()); out.push(entry); }
                    }
                }
            }
        }
        out
    }

    /// A linha do índice, se o arquivo não mudou depois da leitura dela.
    fn row(&self, f: &Claude) -> Option<&ArchiveRow> { self.index.get(&*f.path.to_string_lossy()).filter(|r| r.fresh(&f.md)) }

    /// A linha do índice de um transcript de outro agente, se ele não mudou depois da leitura dela.
    fn agent_row(&self, path: &Path) -> Option<&ArchiveRow> {
        let row = self.index.get(&*path.to_string_lossy())?;
        std::fs::metadata(path).ok().filter(|md| row.fresh(md)).map(|_| row)
    }

    /// Prévia ou arquivo parado há mais de 15 min basta (`_tem_usuario`): há conversa com prévia e sem
    /// linha `user`.
    fn settled(&self, f: &Claude, preview: &str) -> bool { !preview.is_empty() || self.now - f.mtime > RESERVE_WINDOW }

    /// Entra no Arquivo. A conversa interna sai só quando o índice já a marcou (F8): fora dele,
    /// descobrir custaria ler o começo de cada transcript, o que o Python não fazia.
    fn row_listed(&self, f: &Claude, row: &ArchiveRow) -> bool { (row.has_user || self.settled(f, &row.preview)) && !row.internal }

    fn transfer_record(&self,f:&Claude) -> std::io::Result<Option<Value>> {
        self.m.records().native_record(&self.m.env().home,"claude",&hangar_transcript::location::session_key(&f.path.to_string_lossy()))
    }

    /// Uma transferência concluída continua localizável quando a origem fica indisponível.
    fn listed(&self, f: &Claude) -> bool {
        match self.transfer_record(f) {
            Ok(Some(_))=>true,Err(_)=>false,
            Ok(None)=>match self.row(f) {Some(row)=>self.row_listed(f,row),None=>self.settled(f,"") || has_user_line(&f.path)},
        }
    }

    /// O cwd do índice; fora dele, o do cabeçalho.
    fn cwd(&self, f: &Claude) -> Option<String> { self.row(f).map_or_else(|| read_head(&f.path).cwd, |row| row.cwd.clone()) }

    /// Prévia, cwd, se entra no Arquivo e a última mensagem do índice; arquivo fora dele ou mudado é
    /// lido do disco (`_head_info`).
    fn facts(&self, f: &Claude) -> Facts {
        let home = &self.m.env().home;
        match self.transfer_record(f) {
            Ok(Some(record)) => {
                if let Some(row) = self.row(f) {
                    return Facts {preview:row.preview.clone(),cwd:row.cwd.clone(),listed:true,last:Some(row.last_text.clone())};
                }
                let composed = self.m.records().archived_claude_tail(&record,&f.path,home,1);
                return match composed {
                    Ok(events) => {
                        let preview = record["source"]["path"].as_str().map(|path|read_head(Path::new(path)).preview).unwrap_or_default();
                        Facts {listed:true,preview,cwd:record["origin_meta"]["cwd"].as_str().map(str::to_owned),last:Some(last_message(events.iter().rev(), &f.path).unwrap_or_default())}
                    }
                    Err(_) => Facts {listed:true,preview:String::new(),cwd:record["origin_meta"]["cwd"].as_str().map(str::to_owned),last:Some(String::new())},
                };
            }
            Err(_) => return Facts {listed:false,preview:String::new(),cwd:None,last:None},
            Ok(None) => {}
        }

        if let Some(row) = self.row(f) {
            return Facts { preview: row.preview.clone(), cwd: row.cwd.clone(), listed: self.row_listed(f, row), last: Some(row.last_text.clone()) };
        }
        let head = read_head(&f.path);
        let listed = self.settled(f, &head.preview) || head.has_user || has_user_line(&f.path);
        Facts { listed, preview: head.preview, cwd: head.cwd, last: None }
    }

    /// O nome da sessão fechada; ao convidado, só o de sessão que ele vê.
    fn name(&self, path: &Path) -> Value {
        match self.closed.get(&*real(path).to_string_lossy()) {
            Some(name) if self.root.is_none() || self.viewer.as_ref().is_some_and(|guest| guest.sees(name)) => json!(name),
            _ => Value::Null,
        }
    }

    /// A conta e os caminhos das contas são do dono: o convidado não os recebe.
    fn for_viewer(&self, mut entry: Value) -> Value {
        if self.root.is_some() {
            for (key, empty) in [("config_dir", Value::Null), ("conta", json!("")), ("codex_home", Value::Null), ("codex_account", Value::Null)] {
                entry[key] = empty;
            }
        }
        entry
    }

    fn claude_entry(&self, f: &Claude, facts: Facts) -> Value {
        let ultima = facts.last.unwrap_or_else(|| tail_text(&f.path, AgentProvider::Claude));
        self.for_viewer(json!({"project": f.project, "cwd": facts.cwd, "session_id": f.path.file_stem().map(|s| s.to_string_lossy()), "mtime": f.mtime,
            "preview": facts.preview, "ultima": ultima, "live": self.live.contains(&real(&f.path)), "config_dir": f.config_dir,
            "conta": f.label, "provider": "claude", "codex_home": null, "codex_account": null, "name": self.name(&f.path)}))
    }

    fn other_entry(&self, c: &Other, project: &str) -> Value {
        self.for_viewer(json!({"project": project, "cwd": c.cwd, "session_id": c.sid, "mtime": c.mtime, "preview": "",
            "ultima": self.other_tail(c), "live": self.live.contains(&real(&c.path)), "config_dir": null, "conta": "",
            "provider": c.provider, "codex_home": c.codex.as_ref().map(|a| a.home.to_string_lossy().into_owned()),
            "codex_account": c.codex.as_ref().map(|a| a.id.clone()), "name": self.name(&c.path)}))
    }

    /// `_tail_info` de outro agente; o Codex transferido sai do histórico composto (ARQ-21).
    fn other_tail(&self, c: &Other) -> String {
        let provider = AgentProvider::parse(c.provider).unwrap_or(AgentProvider::Pi);
        if let Some(account) = &c.codex {
            let home = &self.m.env().home;
            let key = hangar_transcript::location::session_key(&c.path.to_string_lossy());
            let composed = self.m.records().archive_record(home, &account.home, &key)
                .and_then(|record| record.map(|r| self.m.records().archived_history(&r, &c.path, &account.home)).transpose());
            match composed {
                Ok(Some(events)) => return last_message(events.iter().rev(), &c.path).unwrap_or_default(),
                Ok(None) => {}
                Err(e) => {
                    // Fonte inválida nunca vira o fim do rollout cru.
                    tracing::warn!(error = %e, path = %c.path.display(), "arquivo: histórico da transferência indisponível");
                    return String::new();
                }
            }
        }
        match self.agent_row(&c.path) {
            Some(row) => row.last_text.clone(),
            None => tail_text(&c.path, provider),
        }
    }

    /// `archive_providers.conversas`: o que falha sai da lista com linha no diário, sem derrubar o resto.
    fn others(&self) -> Vec<Other> {
        let known = |path: &Path| self.agent_row(path).map(|row| row.cwd.clone());
        let (mut out, mut unread) = agent_conversations(self.m.env(), &known);
        match codex_conversations(&self.m.agents, &known) {
            Ok((codex, bad)) => { out.extend(codex); unread.extend(bad); }
            Err(e) => unread.push(Unread::new("codex", None, e)),
        }
        if self.root.is_some() {
            out.retain(|c| !hangar_memory::privacy::private_conversation(&self.m.hangar_dir, &c.sid));
        }
        self.m.index.failing("arquivo.conversa_ilegivel", unread.into_iter().map(|u| (u.key(), u.error)).collect());
        out
    }

    /// `list_folders`: as pastas com conversa, de todas as contas somadas; os outros agentes entram na
    /// pasta do Claude do cwd deles.
    fn folders(&self) -> Vec<Value> {
        struct Folder { project: String, cwd: Option<String>, count: usize, mtime: f64 }
        let mut files = self.mine(self.claude_files(None));
        files.sort_by(|a, b| b.mtime.total_cmp(&a.mtime));
        // Por (conta, pasta): quantas entram e o cwd da mais nova; depois somadas na ordem das contas.
        let mut groups: Vec<(usize, String, usize, f64, Option<String>)> = Vec::new();
        let mut at: HashMap<(usize, String), usize> = HashMap::new();
        for f in &files {
            if !self.listed(f) { continue; }
            match at.get(&(f.account, f.project.clone())) {
                Some(&i) => groups[i].2 += 1,
                None => {
                    at.insert((f.account, f.project.clone()), groups.len());
                    groups.push((f.account, f.project.clone(), 1, f.mtime, self.cwd(f)));
                }
            }
        }
        groups.sort_by_key(|g| g.0);
        let mut agg: Vec<Folder> = Vec::new();
        let mut merge = |project: String, cwd: Option<String>, count: usize, mtime: f64| {
            match agg.iter_mut().find(|f| f.project == project) {
                None => agg.push(Folder { project, cwd, count, mtime }),
                Some(f) => {
                    f.count += count;
                    if mtime > f.mtime { f.mtime = mtime; f.cwd = cwd.or(f.cwd.take()); }
                }
            }
        };
        for (_, project, count, mtime, cwd) in groups { merge(project, cwd, count, mtime); }
        for c in self.others_mine() {
            if let Some(project) = project_of(c.cwd.as_deref()) { merge(project, c.cwd, 1, c.mtime); }
        }
        agg.sort_by(|a, b| b.mtime.total_cmp(&a.mtime));
        agg.into_iter().map(|f| json!({"project": f.project, "cwd": f.cwd, "count": f.count, "mtime": f.mtime})).collect()
    }

    /// `list_conversations`: as conversas de uma pasta, de todas as contas (ou da pedida), mais novas
    /// primeiro, com o teto sobre o total; `session_id` deixa só as entradas daquela conversa.
    fn conversations(&self, project: &str, cap: usize, config_dir: Option<&str>, codex_account: Option<&str>, provider: Option<&str>,
        session_id: Option<&str>) -> Result<Vec<Value>, OpenError> {
        if !PROJECT.is_match(project) { return Err(OpenError::new(400, "erro_path_invalido", "invalid path")); }
        if let Some(id) = codex_account {
            AccountCatalog::new(self.m.env()).resolve(AccountProvider::Codex, id).map_err(account_error)?;
        }
        let mut others: Vec<Other> = if config_dir.is_some() || provider == Some("claude") { Vec::new() } else {
            self.others().into_iter().filter(|c| project_of(c.cwd.as_deref()).as_deref() == Some(project)
                && provider.is_none_or(|p| c.provider == p) && session_id.is_none_or(|s| c.sid == s) && self.inside(c.cwd.as_deref())).collect()
        };
        others.sort_by(|a, b| b.mtime.total_cmp(&a.mtime));
        let missing = || OpenError::new(404, "erro_projeto_nao_encontrado", "project not found");
        if self.root.is_none() && others.is_empty() && !self.accounts(config_dir).iter().any(|(_, _, base)| base.join(project).is_dir()) {
            return Err(missing());
        }
        let mut files: Vec<Claude> = if provider.is_some_and(|p| p != "claude") { Vec::new() } else {
            self.mine(self.claude_files(config_dir).into_iter().filter(|f| f.project == project
                && session_id.is_none_or(|s| f.path.file_stem().is_some_and(|stem| stem == s))).collect())
        };
        // O convidado não fica sabendo se uma pasta só com conversas de fora existe.
        if self.root.is_some() && files.is_empty() && others.is_empty() { return Err(missing()); }
        files.sort_by(|a, b| b.mtime.total_cmp(&a.mtime));
        let mut out: Vec<(f64, Value)> = Vec::new();
        for f in &files {
            if out.len() >= cap { break; }
            let facts = self.facts(f);
            if facts.listed { out.push((f.mtime, self.claude_entry(f, facts))); }
        }
        let others = others.into_iter().filter(|c| codex_account.is_none() || c.provider != "codex"
            || c.codex.as_ref().is_some_and(|a| Some(a.id.as_str()) == codex_account));
        out.extend(others.take(cap).map(|c| (c.mtime, self.other_entry(&c, project))));
        out.sort_by(|a, b| b.0.total_cmp(&a.0));
        Ok(out.into_iter().take(cap).map(|(_, v)| v).collect())
    }

    /// `list_recent`: as mais novas de tudo. A reserva sem usuário e a conversa interna não ocupam
    /// vaga (F7, F8): o filtro vem antes do teto.
    fn recent(&self, cap: usize) -> Vec<Value> {
        enum Item { Claude(Claude), Other(Other, String) }
        let mut items: Vec<(f64, Item)> = self.mine(self.claude_files(None)).into_iter().map(|f| (f.mtime, Item::Claude(f))).collect();
        items.extend(self.others_mine().into_iter().filter_map(|c| { let p = project_of(c.cwd.as_deref())?; Some((c.mtime, Item::Other(c, p))) }));
        items.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out = Vec::new();
        for (_, item) in &items {
            if out.len() >= cap { break; }
            match item {
                Item::Claude(f) => {
                    let facts = self.facts(f);
                    if facts.listed { out.push(self.claude_entry(f, facts)); }
                }
                Item::Other(c, project) => out.push(self.other_entry(c, project)),
            }
        }
        out
    }
}

fn mtime_of(path: &Path) -> f64 { std::fs::metadata(path).map_or(0.0, |md| py_mtime(&md)) }

/// `cwd` fica dentro de `root` (já real), pelo caminho real dos dois.
pub(crate) fn inside_root(root: &Path, cwd: &str) -> bool {
    !cwd.is_empty() && hangar_workspace::real(Path::new(cwd)).starts_with(root)
}

/// O convidado não escolhe conta: `config_dir` e `codex_account` saem do pedido dele.
pub(crate) fn without_accounts(query: Option<&str>) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form_urlencoded::parse(query.unwrap_or("").as_bytes()).filter(|(k, _)| k != "config_dir" && k != "codex_account"))
        .finish()
}

/// As cópias da conversa que o Arquivo do convidado mostra (caminho real) e a conta Claude delas.
pub struct Reached { paths: Vec<PathBuf>, pub(crate) config_dir: Option<String> }

impl Reached {
    /// O arquivo que a leitura abriu é uma das cópias autorizadas: a mesma conversa pode estar noutra
    /// conta, com a pasta de fora.
    pub fn opens(&self, path: &Path) -> bool { self.paths.contains(&real(path)) }
}

/// `None` = a conversa não aparece no Arquivo do convidado. `-` no lugar da pasta (o MCP) procura pelo id.
pub fn guest_copy(m: &Machine, root: &Path, project: &str, sid: &str, provider: AgentProvider) -> Result<Option<Reached>, OpenError> {
    if !PROJECT.is_match(project) { return Ok(None); }
    let any = project == "-";
    let ctx = Ctx::new(m, HashSet::new(), Some(root.to_owned()), None)?;
    let reached = if provider == AgentProvider::Claude {
        let files = ctx.mine(ctx.claude_files(None).into_iter()
            .filter(|f| (any || f.project == project) && f.path.file_stem().is_some_and(|stem| stem == sid)).collect());
        let listed: Vec<&Claude> = files.iter().filter(|f| ctx.facts(f).listed).collect();
        // A conta do servidor fora do catálogo não tem `config_dir`: a pasta dela leva a leitura à mesma cópia.
        let account = |f: &Claude| f.config_dir.clone().unwrap_or_else(|| m.env().claude_base.to_string_lossy().into_owned());
        Reached { config_dir: listed.first().map(|f| account(f)), paths: listed.iter().map(|f| real(&f.path)).collect() }
    } else {
        let paths = ctx.others().into_iter().filter(|c| c.provider == provider.name() && c.sid == sid
            && (any || project_of(c.cwd.as_deref()).as_deref() == Some(project)) && ctx.inside(c.cwd.as_deref())).map(|c| real(&c.path)).collect();
        Reached { paths, config_dir: None }
    };
    Ok((!reached.paths.is_empty()).then_some(reached))
}

/// O que não pôde ser lido agora: o agente, onde (`None` = o agente inteiro) e o erro com o lugar.
/// O índice da busca mantém o que já tem lá; o Arquivo lista o resto e registra no diário.
pub(crate) struct Unread { pub(crate) provider: &'static str, pub(crate) scope: Option<PathBuf>, pub(crate) error: String }

impl Unread {
    pub(crate) fn new(provider: &'static str, scope: Option<&Path>, error: impl std::fmt::Display) -> Self {
        let error = match scope { Some(p) => format!("{provider} {}: {error}", p.display()), None => format!("{provider}: {error}") };
        Self { provider, scope: scope.map(Path::to_owned), error }
    }

    /// Erro de leitura; a ausência não é falha (agente não instalado, pasta que nasce depois).
    fn io(provider: &'static str, scope: Option<&Path>, at: &Path, e: &std::io::Error, unread: &mut Vec<Unread>) {
        if e.kind() != std::io::ErrorKind::NotFound { unread.push(Self::new(provider, scope, format!("{}: {e}", at.display()))); }
    }

    pub(crate) fn key(&self) -> String {
        format!("{}:{}", self.provider, self.scope.as_deref().map_or(String::new(), |p| p.to_string_lossy().into_owned()))
    }

    /// O transcript `path` do agente `provider` está no que não pôde ser lido.
    pub(crate) fn covers(&self, provider: &str, path: &str) -> bool {
        self.provider == provider && self.scope.as_deref().is_none_or(|s| Path::new(path).starts_with(s))
    }
}

/// As conversas de Pi, omp, Kimi, Antigravity e OpenCode (o índice da busca lê as mesmas) e o que não pôde ser lido.
pub(crate) fn agent_conversations(env: &AccountEnvironment, known: KnownCwd) -> (Vec<Other>, Vec<Unread>) {
    let w = Where { home: &env.home, env: &env.base, server_projects: Path::new(""), config_dirs: &[], live: &[] };
    let sessions = archive::agent_root(&w, AgentProvider::Omp);
    agent_conversations_with(env, known, Ok((sessions,None)), false)
}

fn agent_conversations_with(env: &AccountEnvironment, known: KnownCwd,
    omp: Result<(PathBuf,Option<String>),String>, replace_bytes: bool) -> (Vec<Other>, Vec<Unread>) {
    let w = Where { home: &env.home, env: &env.base, server_projects: Path::new(""), config_dirs: &[], live: &[] };
    let lossy = |path: &Path| Some(worktree_cwd(path));
    let reader: KnownCwd = if replace_bytes { &lossy } else { known };
    let mut unread = Vec::new();
    let mut out = pi_conversations(&archive::agent_root(&w, AgentProvider::Pi), "pi", reader, &mut unread);
    match omp {
        Ok((sessions,warning)) => {
            if let Some(warning) = warning { unread.push(Unread::new("omp",None,warning)); }
            out.extend(pi_conversations(&sessions,"omp",reader,&mut unread));
        }
        Err(error) => unread.push(Unread::new("omp",None,error)),
    }
    out.extend(kimi_conversations(&hangar_archive_resume::kimi_home(&env.home, &env.base), &mut unread, replace_bytes));
    // O leitor de cabeçalho das worktrees procura a linha `session`, que o transcript do agy não tem.
    out.extend(antigravity_conversations(&env.home, known, &mut unread));
    out.extend(opencode_conversations(&env.home, known, &mut unread));
    (out, unread)
}

/// As conversas do OpenCode que nasceram no Hangar, pelo espelho de cada uma.
fn opencode_conversations(home: &Path, known: KnownCwd, unread: &mut Vec<Unread>) -> Vec<Other> {
    let dir = hangar_opencode::mirror::dir(home);
    let files = match std::fs::read_dir(&dir) {
        Ok(files) => files,
        Err(e) => { Unread::io("opencode", None, &dir, &e, unread); return Vec::new() }
    };
    files.flatten().filter_map(|file| {
        let path = file.path();
        let sid = path.file_name()?.to_str()?.strip_suffix(".jsonl").filter(|id| hangar_opencode::client::valid_id("ses_", id))?.to_owned();
        let cwd = known(&path).unwrap_or_else(|| opencode_cwd(&path));
        Some(Other { provider: "opencode", cwd, sid, mtime: mtime_of(&path), path, codex: None })
    }).collect()
}

/// A pasta da conversa, gravada em toda linha do espelho.
pub(crate) fn opencode_cwd(path: &Path) -> Option<String> {
    header(path, 5, |o| o["cwd"].as_str().filter(|c| !c.is_empty()).map(str::to_owned))
}

/// As conversas do Antigravity de cada conta Google (a padrão e as adicionais). O transcript não guarda a pasta: ela
/// sai do `history.jsonl` da conta, lido só se algum transcript mudou; conversa que não aparece lá fica fora, como a
/// sem cwd dos outros agentes.
fn antigravity_conversations(home: &Path, known: KnownCwd, unread: &mut Vec<Unread>) -> Vec<Other> {
    let mut out = Vec::new();
    for account in hangar_antigravity::paths::known_accounts(home) {
        let brain = account.brain_dir(home);
        let dirs = match std::fs::read_dir(&brain) {
            Ok(dirs) => dirs,
            Err(e) => { Unread::io("antigravity", Some(&brain), &brain, &e, unread); continue }
        };
        let mut workspaces: Option<HashMap<String, String>> = None;
        for dir in dirs.flatten() {
            let Some(sid) = dir.file_name().to_str().filter(|id| hangar_antigravity::paths::valid_conversation_id(id)).map(str::to_owned) else { continue };
            let Some(path) = account.transcript_path(home, &sid).filter(|p| p.is_file()) else { continue };
            let cwd = match known(&path) {
                Some(cwd) => cwd,
                None => workspaces.get_or_insert_with(|| {
                    let history = account.data_dir(home).join("history.jsonl");
                    antigravity_workspaces(&history).unwrap_or_else(|e| {
                        // Sem a pasta, a conversa sairia do índice: o que ele tem desta conta fica.
                        unread.push(Unread::new("antigravity", Some(&brain), format!("{}: {e}", history.display())));
                        HashMap::new()
                    })
                }).get(&sid).cloned(),
            };
            out.push(Other { provider: "antigravity", cwd, sid, mtime: mtime_of(&path), path, codex: None });
        }
    }
    out
}

/// Conversa → pasta pelo `history.jsonl` do `agy` (`{"conversationId", "workspace", …}` por pedido digitado); a última
/// linha de cada conversa vale. Arquivo ausente é conta sem conversa digitada, não erro.
pub(crate) fn antigravity_workspaces(history: &Path) -> std::io::Result<HashMap<String, String>> {
    hangar_costs::antigravity_workspaces(history)
}

/// O cabeçalho de uma conversa não muda depois de escrito, e a lista de worktrees relia o de cada
/// uma a cada pedido.
/// Vale enquanto data e tamanho do arquivo não mudam: a maioria dos rollouts é de conversas paradas.
static HEADER_CWD: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, ((SystemTime, u64), String)>>> =
    std::sync::LazyLock::new(Default::default);
const HEADER_CWD_LIMIT: usize = 8192;

fn worktree_cwd(path: &Path) -> Option<String> {
    header_cwd(path, read_worktree_cwd)
}

/// A pasta de uma conversa do Claude: a primeira que aparece no começo dela.
fn claude_cwd(path: &Path) -> Option<String> {
    header_cwd(path, |path| read_head_until(path, |st| st.cwd.is_some()).cwd)
}

fn header_cwd(path: &Path, read: impl FnOnce(&Path) -> Option<String>) -> Option<String> {
    let stamp = std::fs::metadata(path).ok().and_then(|md| Some((md.modified().ok()?, md.len())));
    let mut headers = HEADER_CWD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, cwd)) = headers.get(path) && Some(*at) == stamp {
        return Some(cwd.clone());
    }
    drop(headers);
    let cwd = read(path)?;
    headers = HEADER_CWD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if headers.len() >= HEADER_CWD_LIMIT {
        headers.retain(|path, _| path.exists());
    }
    if let Some(stamp) = stamp && (headers.len() < HEADER_CWD_LIMIT || headers.contains_key(path)) {
        headers.insert(path.to_owned(), (stamp, cwd.clone()));
    }
    Some(cwd)
}

fn read_worktree_cwd(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).inspect_err(|error| {
        tracing::warn!(path = %path.display(), kind = ?error.kind(), "worktrees: cabeçalho de conversa ilegível");
    }).ok()?;
    std::io::BufReader::new(file).split(b'\n').take(5).map_while(|result| {
        result.inspect_err(|error| tracing::warn!(path = %path.display(), kind = ?error.kind(), "worktrees: leitura de cabeçalho interrompida")).ok()
    }).filter_map(|line| hangar_transcript::decode_line(&line)).find_map(|value| {
            let object = hangar_core::orq_codec::codec::ValueGuard(value);
            let value = match object["type"].as_str() {
                Some("session") => &object["cwd"],
                Some("session_meta") => &object["payload"]["cwd"],
                _ => return None,
            };
            value.as_str().filter(|cwd| !cwd.is_empty()).map(str::to_owned)
        })
}

/// `_codex_conversas`: rollouts de cada conta só na conta dona, sem transferência em andamento.
/// Erro = catálogo de contas ilegível; rollout ambíguo ou com transferência ilegível sai sozinho.
pub(crate) fn codex_conversations(agents: &Agents, known: KnownCwd) -> Result<(Vec<Other>, Vec<Unread>), String> {
    codex_conversations_with(agents, known, true)
}

fn codex_conversations_with(agents: &Agents, known: KnownCwd,
    follow_directory_links: bool) -> Result<(Vec<Other>, Vec<Unread>), String> {
    let env = &agents.env;
    let accounts = AccountCatalog::new(env).snapshot(AccountProvider::Codex).map_err(|e| e.code.to_string())?;
    let (mut out, mut unread) = (Vec::new(), Vec::new());
    for account in &accounts {
        let paths = if follow_directory_links { codex_rollouts_with(&account.home, &mut unread, true) }
            else { codex_rollouts(&account.home, &mut unread) };
        for path in paths {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let sid: String = stem.chars().skip(stem.chars().count().saturating_sub(36)).collect();
            if !UUID.is_match(&sid) { continue; }
            let owner = match archive::codex_owner(&accounts, &path) {
                Ok(owner) => owner,
                Err(_) => { unread.push(Unread::new("codex", Some(&path), "codex_account_ambiguous_rollout")); continue }
            };
            let Some(owner) = owner.filter(|o| o.id == account.id) else { continue };
            let phase = match agents.records.thread_phase(&env.home, &owner.home, &sid) {
                Ok(phase) => phase,
                Err(e) => { unread.push(Unread::new("codex", Some(&path), e)); continue }
            };
            if phase.is_some_and(|p| p != "complete") { continue; }
            let cwd = known(&path).unwrap_or_else(|| header(&path, 5,
                |o| (o["type"] == "session_meta").then(|| o["payload"]["cwd"].as_str().filter(|c| !c.is_empty()).map(str::to_owned)).flatten()));
            out.push(Other { provider: "codex", cwd, sid, mtime: mtime_of(&path), path, codex: Some(owner.clone()) });
        }
    }
    Ok((out, unread))
}

/// `_pi_conversas`: o transcript mora direto no slug do cwd; subagente (`<stem>/…`) fica fora.
fn pi_conversations(root: &Path, provider: &'static str, known: KnownCwd, unread: &mut Vec<Unread>) -> Vec<Other> {
    let mut out = Vec::new();
    let dirs = match std::fs::read_dir(root) {
        Ok(dirs) => dirs,
        Err(e) => { Unread::io(provider, Some(root), root, &e, unread); return out }
    };
    for dir in dirs.flatten().map(|d| d.path()).filter(|d| d.is_dir()) {
        let files = match std::fs::read_dir(&dir) {
            Ok(files) => files,
            Err(e) => { Unread::io(provider, Some(&dir), &dir, &e, unread); continue }
        };
        for path in files.flatten().map(|f| f.path()) {
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") { continue; }
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let sid = stem.split_once('_').map_or(stem.as_str(), |(_, s)| s).to_owned();
            if !UUID.is_match(&sid) { continue; }
            let cwd = known(&path).unwrap_or_else(|| header(&path, 5,
                |o| (o["type"] == "session").then(|| o["cwd"].as_str().filter(|c| !c.is_empty()).map(str::to_owned)).flatten()));
            out.push(Other { provider, cwd, sid, mtime: mtime_of(&path), path, codex: None });
        }
    }
    out
}

/// `_kimi_conversas`: o índice de trás para frente, a entrada mais recente por sessão, só com o wire.
fn kimi_conversations(kimi_home: &Path, unread: &mut Vec<Unread>, replace_bytes: bool) -> Vec<Other> {
    let index = kimi_home.join("session_index.jsonl");
    let raw = match std::fs::read(&index) {
        Ok(raw) => raw,
        // Os wires moram fora do índice: sem ele, nenhuma conversa do Kimi pode sair do índice da busca.
        Err(e) => { Unread::io("kimi", None, &index, &e, unread); return Vec::new() }
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for value in raw.split(|b| *b == b'\n').rev().filter_map(|line| {
        if replace_bytes { hangar_transcript::decode_line(line) } else { serde_json::from_slice::<Value>(line).ok() }
    }) {
        let o = hangar_core::orq_codec::codec::ValueGuard(value);
        let (Some(sid), Some(dir)) = (o["sessionId"].as_str().filter(|s| !s.is_empty()), o["sessionDir"].as_str().filter(|s| !s.is_empty())) else { continue };
        if !seen.insert(sid.to_owned()) { continue; }
        let wire = Path::new(dir).join("agents").join("main").join("wire.jsonl");
        if !wire.is_file() { continue; }
        out.push(Other { provider: "kimi", cwd: o["workDir"].as_str().map(str::to_owned), sid: sid.to_owned(), mtime: mtime_of(&wire), path: wire, codex: None });
    }
    out
}

/// `_codex_rollouts`: `rollout-*.jsonl` em qualquer profundidade de `sessions` e `archived_sessions`,
/// sem repetir pelo caminho real.
fn codex_rollouts(home: &Path, unread: &mut Vec<Unread>) -> Vec<PathBuf> {
    codex_rollouts_with(home, unread, false)
}

fn codex_rollouts_with(home: &Path, unread: &mut Vec<Unread>, follow_directory_links: bool) -> Vec<PathBuf> {
    fn walk(dir: &Path, seen: &mut HashSet<PathBuf>, out: &mut Vec<PathBuf>, unread: &mut Vec<Unread>, follow_directory_links: bool) {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => return Unread::io("codex", Some(dir), dir, &e, unread),
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if follow_directory_links || entry.file_type().is_ok_and(|kind| !kind.is_symlink()) {
                    walk(&path, seen, out, unread, follow_directory_links);
                }
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !(name.starts_with("rollout-") && name.ends_with(".jsonl")) { continue; }
            if let Ok(canonical) = path.canonicalize() && seen.insert(canonical) { out.push(path); }
        }
    }
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for root in [home.join("sessions"), home.join("archived_sessions")] { walk(&root, &mut seen, &mut out, unread, follow_directory_links); }
    out
}

/// `closed_names.names()`: caminho real do transcript → nome da sessão fechada; ilegível é vazio.
pub(crate) fn closed_names(claude_base: &Path) -> HashMap<String, String> {
    let path = claude_base.join("closed-sessions.json");
    let raw = match std::fs::read(&path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return HashMap::new(),
        Err(e) => { tracing::warn!(error = %e, "arquivo: nomes de sessão fechada ilegíveis"); return HashMap::new() }
    };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&raw) else {
        tracing::warn!("arquivo: nomes de sessão fechada ilegíveis");
        return HashMap::new();
    };
    map.into_iter().filter_map(|(k, v)| Some((k, v.get("name")?.as_str()?.to_owned()))).collect()
}

/// As pastas com conversa sob `bases` e nos outros agentes, com a hora da mais nova de cada uma.
pub fn worktree_activities(m: &Machine, bases: &[PathBuf], now: f64) -> Vec<(String, f64)> {
    let mut folders: Vec<(String, Option<String>, f64)> = Vec::new();
    let mut merge = |project: String, cwd: Option<String>, mtime: f64| {
        match folders.iter_mut().find(|folder| folder.0 == project) {
            Some(folder) if mtime > folder.2 => { folder.2 = mtime; folder.1 = cwd.or_else(|| folder.1.take()); }
            Some(_) => {}
            None => folders.push((project, cwd, mtime)),
        }
    };
    for base in bases {
        let Ok(projects) = std::fs::read_dir(base) else { continue };
        for project in projects.flatten().filter(|entry| entry.path().is_dir()) {
            let Ok(files) = std::fs::read_dir(project.path()) else { continue };
            let mut files = files.flatten().filter_map(|entry| {
                let name = entry.file_name();
                if !hangar_workspace::worktrees::is_conversation_file(&name.to_string_lossy()) { return None; }
                let md = std::fs::metadata(entry.path()).ok()?;
                let mtime = py_mtime(&md);
                if now - mtime <= RESERVE_WINDOW && !has_user_line(&entry.path()) { return None; }
                Some((mtime, entry.path()))
            }).collect::<Vec<_>>();
            files.sort_by(|a, b| b.0.total_cmp(&a.0));
            if let Some((mtime, path)) = files.first() {
                merge(project.file_name().to_string_lossy().into_owned(), claude_cwd(path), *mtime);
            }
        }
    }
    let env = m.env();
    let omp = hangar_omp_sync::agent_directory(&env.home,&env.base,false)
        .map(|(agent,warning)|(agent.join("sessions"),warning));
    let (mut others, mut unread) = agent_conversations_with(env, &|_| None, omp, true);
    let known = |path: &Path| Some(worktree_cwd(path));
    match codex_conversations_with(&m.agents, &known, false) {
        Ok((codex, failures)) => { others.extend(codex); unread.extend(failures); }
        Err(error) => unread.push(Unread::new("codex", None, error)),
    }
    m.index.failing("arquivo.conversa_ilegivel", unread.into_iter().map(|failure| (failure.key(), failure.error)).collect());
    for other in others {
        if let Some(project) = project_of(other.cwd.as_deref()) { merge(project, other.cwd, other.mtime); }
    }
    folders.sort_by(|a, b| b.2.total_cmp(&a.2));
    folders.into_iter().filter_map(|(_, cwd, mtime)| cwd.filter(|cwd| !cwd.is_empty()).map(|cwd| (cwd, mtime))).collect()
}

/// `_head_info`: as primeiras linhas pelo mesmo leitor do índice, até achar prévia e cwd.
pub(crate) fn read_head(path: &Path) -> crate::FileState {
    read_head_until(path, |st| st.head_done)
}

fn read_head_until(path: &Path, done: impl Fn(&crate::FileState) -> bool) -> crate::FileState {
    let mut st = crate::FileState { conversation: Some(hangar_transcript::session_key(&path.to_string_lossy())), ..Default::default() };
    let Ok(file) = std::fs::File::open(path) else { return st };
    let prefixes = crate::internal_prefixes();
    let mut reader = std::io::BufReader::new(file);
    let mut line = Vec::new();
    for _ in 0..HEAD_LINES {
        line.clear();
        if !matches!(reader.read_until(b'\n', &mut line), Ok(n) if n > 0) { break; }
        crate::absorb_line(&mut st, &line, &prefixes);
        if done(&st) { break; }
    }
    st
}

/// A varredura do `_tem_usuario`: alguma linha `type: "user"`; arquivo ilegível conta como conversa.
fn has_user_line(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        tracing::warn!(path = %path.display(), "arquivo: transcript ilegível");
        return true;
    };
    std::io::BufReader::new(file).split(b'\n').map_while(Result::ok).any(|raw| {
        raw.windows(6).any(|w| w == b"\"user\"")
            && matches!(hangar_transcript::decode_line(&raw), Some(Value::Object(o)) if o.get("type").and_then(Value::as_str) == Some("user"))
    })
}

/// A última mensagem com texto, sem marcação e cortada.
fn last_message<'e>(events: impl Iterator<Item = &'e ChatEvent>, path: &Path) -> Option<String> {
    events.into_iter().find(|e| matches!(e.kind, ChatKind::UserMsg | ChatKind::AssistantMsg) && e.text.as_deref().is_some_and(|t| !t.is_empty()))
        .map(|e| {
            let conversation = hangar_transcript::session_key(&path.to_string_lossy());
            let shown = hangar_transcript::wire::clip_for_index(e.clone(), Some(&conversation));
            crate::cut(&hangar_transcript::plain::plain_text(shown.text.as_deref().unwrap_or("")))
        })
}

/// `_tail_info`: a última mensagem lida do fim (64 KB, depois 1 MB).
fn tail_text(path: &Path, provider: AgentProvider) -> String {
    for span in [TAIL_BYTES, TAIL_BYTES * 16] {
        let read = || -> std::io::Result<(Vec<u8>, bool)> {
            let mut file = std::fs::File::open(path)?;
            let size = file.metadata()?.len();
            let start = size.saturating_sub(span);
            file.seek(SeekFrom::Start(start))?;
            let mut raw = Vec::new();
            file.read_to_end(&mut raw)?;
            Ok((raw, start == 0))
        };
        let (raw, whole) = match read() {
            Ok(read) => read,
            Err(e) => {
                tracing::warn!(error = %e, path = %path.display(), "arquivo: não consegui ler o fim do transcript");
                return String::new();
            }
        };
        // O começo da janela pode cair no meio de uma linha.
        let lines: Vec<&[u8]> = raw.split(|b| *b == b'\n').skip(usize::from(!whole)).collect();
        for line in lines.iter().rev() {
            let events = if provider == AgentProvider::Claude {
                match hangar_transcript::decode_line(line) { Some(Value::Object(o)) => hangar_transcript::parse_claude_object(&o), _ => continue }
            } else {
                crate::archive_history::agent_line(provider, Some(path), line)
            };
            if let Some(text) = last_message(events.iter().rev(), path) { return text; }
        }
        if whole { break; }
    }
    String::new()
}

/// `int` do FastAPI na query; ausente é `default`.
pub fn int_param(query: Option<&str>, name: &str, default: i64) -> Result<i64, Value> {
    let Some(raw) = hangar_core::auth::query_param(query, name) else { return Ok(default) };
    let t = raw.trim();
    crate::search_context::PY_INT.is_match(t).then(|| t.replace('_', "").parse::<f64>().ok()).flatten().map(|n| n as i64)
        .ok_or_else(|| json!({"type": "int_parsing", "loc": ["query", name],
            "msg": "Input should be a valid integer, unable to parse string as an integer", "input": raw}))
}

fn unprocessable(errors: Vec<Value>) -> Response { json_response(StatusCode::UNPROCESSABLE_ENTITY, json!({"detail": errors})) }

type Work = Box<dyn FnOnce(&Ctx) -> Result<Value, OpenError> + Send>;

/// O que as quatro rotas fazem em volta da leitura: o dono ou o convidado com login (preso à pasta
/// dele), as sessões vivas da lista, o trabalho fora do laço e o erro com o código.
async fn serve(host: Arc<dyn Host>, peer: SocketAddr, req: Request, work: impl FnOnce(Option<&str>) -> Result<Work, Response>) -> Response {
    let Admitted { req, guest: viewer } = match host.admit(peer, req, Method::GET).await { Ok(admitted) => admitted, Err(response) => return response };
    let root = viewer.as_ref().map(|guest| hangar_workspace::real(guest.root()));
    let query = match root { Some(_) => Some(without_accounts(req.uri().query())), None => req.uri().query().map(str::to_owned) };
    let work = match work(query.as_deref()) { Ok(work) => work, Err(response) => return response };
    let live: HashSet<PathBuf> = match host.live_sessions().await {
        Ok(sessions) => sessions.iter().map(|session| real(Path::new(&session.jsonl))).collect(),
        Err(code) => return crate::archive_history::reply(OpenError::new(503, "erro_lista_indisponivel", "a lista de sessões está indisponível")
            .with_params(json!({"detalhe": code}))),
    };
    let worker = host.machine();
    let done = tokio::task::spawn_blocking(move || Ctx::new(&worker, live, root, viewer).and_then(|ctx| work(&ctx))).await;
    let mut response = match done {
        Ok(Ok(body)) => json_response(StatusCode::OK, body),
        Ok(Err(error)) => crate::archive_history::reply(error),
        Err(_) => route_failed(&host.diag(), req.headers(), "rust.archive_list_failed", "archive", "archive_list_panic", "a leitura do Arquivo caiu no servidor"),
    };
    cors(req.headers(), response.headers_mut());
    response
}

pub async fn folders(State(host): State<Arc<dyn Host>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    serve(host, peer, req, |_| Ok(Box::new(|ctx: &Ctx| Ok(Value::Array(ctx.folders()))))).await
}

pub async fn recent(State(host): State<Arc<dyn Host>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    serve(host, peer, req, |query| {
        let cap = int_param(query, "cap", RECENT_CAP).map_err(|e| unprocessable(vec![e]))?.clamp(1, FOLDER_CAP as i64) as usize;
        Ok(Box::new(move |ctx: &Ctx| Ok(Value::Array(ctx.recent(cap)))))
    }).await
}

pub async fn folder(State(host): State<Arc<dyn Host>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, RoutePath(project): RoutePath<String>, req: Request) -> Response {
    serve(host, peer, req, |query| {
        let codex_account = hangar_core::auth::query_param(query, "codex_account");
        // Agente desconhecido é ignorado: a rota já existia sem o filtro e cliente antigo não recebe 400.
        let provider = hangar_core::auth::query_param(query, "provider").filter(|p| p == "claude" || PROVIDERS.contains(&p.as_str()));
        // Uma conversa só: a que a busca achou pode estar além das 100 mais novas.
        let session_id = hangar_core::auth::query_param(query, "session_id");
        // A conta pedida: a mesma conversa em duas contas mostra a cópia dela, não a mais nova.
        let config_dir = hangar_core::auth::query_param(query, "config_dir");
        Ok(Box::new(move |ctx: &Ctx| {
            let config_dir = ctx.config_dir(config_dir)?;
            let cap = if session_id.is_some() { usize::MAX } else { FOLDER_CAP };
            ctx.conversations(&project, cap, config_dir.as_deref(), codex_account.as_deref(), provider.as_deref(), session_id.as_deref())
                .map(Value::Array)
        }))
    }).await
}

pub async fn by_cwd(State(host): State<Arc<dyn Host>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    serve(host, peer, req, |query| {
        let cwd = hangar_core::auth::query_param(query, "cwd");
        let mut errors = Vec::new();
        if cwd.is_none() { errors.push(json!({"type": "missing", "loc": ["query", "cwd"], "msg": "Field required", "input": null})); }
        let cap = int_param(query, "cap", BY_CWD_CAP).map_err(|e| errors.push(e)).unwrap_or(0);
        if !errors.is_empty() { return Err(unprocessable(errors)); }
        let (cwd, config_dir) = (cwd.unwrap_or_default(), hangar_core::auth::query_param(query, "config_dir"));
        let provider = hangar_core::auth::query_param(query, "provider").unwrap_or_else(|| "claude".into());
        let codex_account = hangar_core::auth::query_param(query, "codex_account");
        Ok(Box::new(move |ctx: &Ctx| {
            let config_dir = ctx.config_dir(config_dir)?;
            if provider != "claude" && !PROVIDERS.contains(&provider.as_str()) {
                return Err(OpenError::new(400, "erro_provider_invalido", "provider invalido"));
            }
            // shortcut: `cap` negativo vira 0 (o Python fatiava pelo fim), ninguém o manda.
            let cap = cap.max(0) as usize;
            let claude = provider == "claude";
            let found = ctx.conversations(&hangar_workspace::worktrees::sanitize_cwd(&cwd), cap,
                config_dir.as_deref().filter(|_| claude), codex_account.as_deref().filter(|_| provider == "codex"), Some(&provider), None);
            match found {
                Ok(list) => Ok(Value::Array(list.into_iter().filter(|e| e["provider"] == provider.as_str()).take(cap).collect())),
                Err(e) if matches!(e.code, Some("erro_path_invalido" | "erro_projeto_nao_encontrado")) => Ok(json!([])),
                Err(e) => Err(e),
            }
        }))
    }).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::test_support::FakeRecords;

    /// A máquina com a pasta pessoal em `home` e um índice que nunca abriu o banco.
    fn machine_at(home: &Path) -> Machine {
        let env = AccountEnvironment::from_map([("HOME".into(), home.to_string_lossy().into_owned())].into());
        let index = crate::Index::new(&home.join("idx"), Arc::new(|| Ok(Vec::new())), Arc::new(|_, _| {}), Default::default());
        Machine { agents: Agents { env, records: Arc::new(FakeRecords::default()) }, hangar_dir: home.join(".hangar"), index }
    }

    #[test]
    fn a_conversation_header_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let meta = |cwd: &str| format!("{}\n", json!({"type":"session_meta","payload":{"cwd":cwd}}));
        std::fs::write(&path, meta("/projeto/a")).unwrap();
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(worktree_cwd(&path).as_deref(), Some("/projeto/a"));
        // Mesmo tamanho e mesma data: o cabeçalho não é relido.
        std::fs::write(&path, meta("/projeto/b")).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(written).unwrap();
        assert_eq!(worktree_cwd(&path).as_deref(), Some("/projeto/a"));
        // Outro arquivo no mesmo caminho é lido de novo.
        let replacement = dir.path().join("novo.jsonl");
        std::fs::write(&replacement, meta("/projeto/outro")).unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        assert_eq!(worktree_cwd(&path).as_deref(), Some("/projeto/outro"));
        let empty = dir.path().join("vazio.jsonl");
        std::fs::write(&empty, "").unwrap();
        assert_eq!(worktree_cwd(&empty), None);
        std::fs::write(&empty, meta("/projeto/c")).unwrap();
        assert_eq!(worktree_cwd(&empty).as_deref(), Some("/projeto/c"));
    }

    #[test]
    fn the_folder_of_a_claude_conversation_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("conversa.jsonl");
        let lines = |cwd: &str| format!("{}\n{}\n", json!({"type":"summary","summary":"resumo"}),
            json!({"type":"user","cwd":cwd,"message":{"role":"user","content":"oi"}}));
        std::fs::write(&path, lines("/projeto/a")).unwrap();
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(claude_cwd(&path).as_deref(), Some("/projeto/a"));
        std::fs::write(&path, lines("/projeto/b")).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(written).unwrap();
        assert_eq!(claude_cwd(&path).as_deref(), Some("/projeto/a"), "mesmo tamanho e data não relê");
        std::fs::write(&path, lines("/projeto/outro")).unwrap();
        assert_eq!(claude_cwd(&path).as_deref(), Some("/projeto/outro"));
    }

    #[test]
    fn project_of_keeps_the_drive_root_and_drops_an_empty_cwd() {
        // ARQ-04 e ARQ-05 (`sanitize_cwd` + `_projeto_de`): a raiz do drive mantém a barra; cwd nulo
        // ou vazio não dá pasta.
        for (cwd, want) in [(Some("C:\\"), Some("C--")), (Some("C:\\x\\"), Some("C--x")), (Some("/"), Some("-")),
            (Some("/a/b/"), Some("-a-b")), (Some(""), None), (None, None)] {
            assert_eq!(project_of(cwd).as_deref(), want, "{cwd:?}");
        }
    }

    #[test]
    fn preview_text_drops_markdown_like_the_python() {
        // ARQ-18 (`test_previa_sai_sem_marcacao_de_markdown` e saídas do `_texto_simples`).
        for (text, want) in [
            ("**O backend responde certo** — veja `app.py`", "O backend responde certo — veja app.py"),
            ("## Titulo\n- item um\n- item dois", "Titulo item um item dois"),
            ("veja [o guia](http://x/y) agora", "veja o guia agora"),
            ("> citado\n> mais", "citado mais"),
            ("1. um\n2. dois", "um dois"),
            ("* a\n+ b", "a b"),
            ("_ênfase_ e ~~riscado~~", "ênfase e riscado"),
        ] {
            assert_eq!(hangar_transcript::plain::plain_text(text), want, "{text:?}");
        }
    }

    #[test]
    fn preview_cut_like_the_python() {
        // ARQ-19 (`_cortar`): corte na palavra só com espaço depois do 60º caractere, pontuação final
        // aparada, reticências.
        let a = |n| "a".repeat(n);
        let b = |n| "b".repeat(n);
        for (text, want) in [
            (a(130), format!("{}…", a(120))),
            (format!("{} {}", a(61), b(70)), format!("{}…", a(61))),
            (format!("{} {}", a(60), b(100)), format!("{} {}…", a(60), b(59))),
            (format!("{} {}", a(50), b(100)), format!("{} {}…", a(50), b(69))),
            ("fim, ".repeat(30), format!("{}…", "fim, ".repeat(24).trim_end_matches([' ', ',']))),
            (format!("{}.", "z".repeat(119)), format!("{}.", "z".repeat(119))),
        ] {
            assert_eq!(crate::cut(&text), want, "{text:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn worktree_rollouts_do_not_recurse_through_directory_links() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join("sessions");
        let archived = dir.path().join("archived_sessions");
        std::fs::create_dir(&sessions).unwrap();
        std::fs::create_dir(&archived).unwrap();
        let name = "rollout-2026-08-30T20-47-12-01a05511-e980-71b3-93a9-befda5704b20.jsonl";
        let target = archived.join(name);
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hangar-server/tests/fixtures/search/home/.codex/sessions/2026/08/30").join(name);
        std::fs::copy(source,&target).unwrap();
        std::os::unix::fs::symlink(&archived,sessions.join("linked")).unwrap();
        let mut unread = Vec::new();
        assert_eq!(codex_rollouts(dir.path(),&mut unread),vec![target]);
        assert!(unread.is_empty());
    }

    #[test]
    fn privacy_guest_cannot_reopen_the_owners_archive_in_a_shared_root() {
        let dir = tempfile::tempdir().unwrap();
        let home = hangar_workspace::real(dir.path());
        let m = machine_at(&home);
        let root = home.join("ana");
        std::fs::create_dir_all(&root).unwrap();
        let conversation = |cwd: &str, sid: &str| {
            let folder = home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(cwd));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(format!("{sid}.jsonl")), format!("{}\n", json!({"type": "user", "uuid": "u0", "cwd": cwd,
                "sessionId": sid, "message": {"role": "user", "content": "oi"}}))).unwrap();
        };
        let (hers, owners) = ("22222222-2222-4222-8222-222222222222", "11111111-1111-4111-8111-111111111111");
        conversation(&root.to_string_lossy(), hers);
        conversation(&root.to_string_lossy(),owners);
        hangar_memory::settings::set(&m.hangar_dir,true).unwrap();
        hangar_memory::privacy::disclose(&m.hangar_dir, hangar_memory::privacy::Identity {
            name:"owner",life:"k:owner",key:None,sid:Some(owners)
        }).unwrap();
        assert!(guest_copy(&m,&root,"-",hers,AgentProvider::Claude).unwrap().is_some());
        assert!(guest_copy(&m,&root,"-",owners,AgentProvider::Claude).unwrap().is_none());
        let ctx = Ctx::new(&m, HashSet::new(), Some(root.clone()), None).unwrap();
        let recent = ctx.recent(10);
        assert!(json!(recent).to_string().contains(hers));
        assert!(!json!(recent).to_string().contains(owners));
    }

    #[test]
    fn a_guest_finds_its_own_conversation_by_id_alone() {
        // O MCP retoma pelo id, com `-` no lugar da pasta: acha a conversa dentro da pasta do convidado e
        // continua sem achar a de fora.
        let dir = tempfile::tempdir().unwrap();
        let home = hangar_workspace::real(dir.path());
        let m = machine_at(&home);
        let root = home.join("ana");
        std::fs::create_dir_all(&root).unwrap();
        let conversation = |cwd: &str, sid: &str| {
            let folder = home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(cwd));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(format!("{sid}.jsonl")), format!("{}\n", json!({"type": "user", "uuid": "u0", "cwd": cwd,
                "sessionId": sid, "message": {"role": "user", "content": "oi"}}))).unwrap();
        };
        let (hers, owners) = ("22222222-2222-4222-8222-222222222222", "11111111-1111-4111-8111-111111111111");
        conversation(&root.to_string_lossy(), hers);
        conversation("/tmp/do-dono", owners);
        assert!(guest_copy(&m, &root, "-", hers, AgentProvider::Claude).unwrap().is_some());
        assert!(guest_copy(&m, &root, "-", owners, AgentProvider::Claude).unwrap().is_none());
    }

    #[test]
    fn mtime_of_a_missing_file_is_zero() {
        // PRV-06 (`_mtime`).
        assert_eq!(mtime_of(Path::new("/nao/existe/arquivo.jsonl")), 0.0);
    }

    #[test]
    fn last_message_of_a_file_shorter_than_the_window_keeps_the_first_line() {
        // `test_ultima_msg_com_arquivo_menor_que_o_span`: o começo do arquivo cai na janela e a 1ª
        // linha não é parcial.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("11111111-1111-1111-1111-111111111111.jsonl");
        std::fs::write(&path, format!("{}\n", json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": "unica msg"}}))).unwrap();
        assert_eq!(tail_text(&path, AgentProvider::Claude), "unica msg");
    }
}
