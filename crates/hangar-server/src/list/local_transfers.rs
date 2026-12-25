//! Transferência de conversa vista pela lista: leitura dos registros duráveis do
//! `hangar-conversation-transfer`, sem depender do coordenador em execução.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use hangar_api::session::SessionRow;
use serde_json::{Map, Value};

use super::discover::Problems;
use super::discover_other::Dirs;

const TERMINAL: [&str; 3] = ["complete", "rejected", "rolled_back"];
const SOURCE_PROVIDERS: [&str; 5] = ["claude", "antigravity", "codex", "kimi", "opencode"];
const PHASES: [&str; 9] = ["preparing", "source_stopped", "imported", "publishing", "complete", "restoring",
    "restore_failed", "rejected", "rolled_back"];
/// Fase do registro que não diz a dele: conta como troca em curso.
const PHASE_UNREADABLE: &str = "unreadable";
const META_FIELDS: [&str; 30] = ["name", "provider", "cwd", "jsonl", "session_id", "key", "config_dir", "headless",
    "engine", "model", "effort", "context_window", "permission_mode", "previous_non_plan", "subagent_model", "jev",
    "thread_id", "rollout_path", "codex_home", "codex_account", "lifecycle_id", "endpoint", "app_pid", "tui_pid",
    "launcher_pid", "pane_id", "pane_pid", "tool_output_token_limit", "transfer_id", "images_omitted"];

#[derive(Clone, Debug)]
pub struct Record {
    pub id: String,
    pub name: String,
    pub source_life: String,
    pub phase: String,
    source_path: Option<String>,
    origin: Map<String, Value>,
    destination: Option<Map<String, Value>>,
    boundary_thread: Option<String>,
    pub error_code: Option<String>,
}

impl Record {
    fn terminal(&self) -> bool { TERMINAL.contains(&self.phase.as_str()) }

    /// `_destination`: (codex_home, thread) do destino, pelo metadado ou pela fronteira importada.
    fn destination(&self) -> Option<(String, String)> {
        let meta = self.destination.as_ref();
        let home = meta.and_then(|m| m.get("codex_home")).and_then(text)?;
        let thread = meta.and_then(|m| m.get("thread_id")).and_then(text).map(str::to_owned).or_else(|| self.boundary_thread.clone())?;
        (!thread.is_empty()).then(|| (home.to_owned(), thread))
    }
}

fn text(v: &Value) -> Option<&str> { v.as_str().filter(|s| !s.is_empty()) }

/// `str(uuid.UUID(value))`: a forma canônica, em minúsculas e com hífens.
fn uuid_id(value: &str) -> Result<String, String> {
    let raw = value.trim().trim_start_matches("urn:uuid:").trim_matches(|c| c == '{' || c == '}').replace('-', "");
    if raw.len() != 32 || !raw.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("transfer_id_invalid".into());
    }
    let h = raw.to_ascii_lowercase();
    Ok(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

pub(crate) fn sha256_hex(text: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, text.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// `_thread_key`: `json.dumps([home resolvido, thread], ensure_ascii=False)`, com o espaço do separador.
pub(crate) fn thread_key(codex_home: &str, thread: &str) -> String {
    let home = super::links::resolve_lenient(&expand_user(codex_home));
    format!("[{}, {}]", serde_json::to_string(&home.to_string_lossy()).unwrap_or_default(), serde_json::to_string(thread).unwrap_or_default())
}

fn expand_user(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') =>
            std::env::home_dir().unwrap_or_default().join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(path),
    }
}

fn exact(obj: &Map<String, Value>, fields: &[&str]) -> Result<(), String> {
    if obj.len() != fields.len() || fields.iter().any(|f| !obj.contains_key(*f)) {
        return Err("transfer_record_fields".into());
    }
    Ok(())
}

fn string(v: &Value) -> Result<String, String> { text(v).map(str::to_owned).ok_or_else(|| "transfer_record_text".into()) }

fn digest(v: &Value) -> Result<(), String> {
    let d = string(v)?;
    if d.len() != 64 || !d.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) { return Err("transfer_record_digest".into()); }
    Ok(())
}

/// `_metadata`: só campos conhecidos, com o tipo de cada um.
fn metadata(v: &Value) -> Result<Map<String, Value>, String> {
    let obj = v.as_object().ok_or("transfer_record_meta")?;
    for (key, item) in obj {
        if !META_FIELDS.contains(&key.as_str()) { return Err("transfer_record_meta".into()); }
        if item.is_null() { continue; }
        let ok = match key.as_str() {
            "headless" | "jev" | "images_omitted" => item.is_boolean(),
            "context_window" | "app_pid" | "tui_pid" | "launcher_pid" | "pane_pid" | "tool_output_token_limit" => item.is_i64() || item.is_u64(),
            _ => item.is_string(),
        };
        if !ok { return Err("transfer_record_meta".into()); }
    }
    Ok(obj.clone())
}

/// `_decode`: o registro inteiro, recusado ao primeiro campo fora da forma.
fn decode(v: &Value) -> Result<Record, String> {
    let data = v.as_object().ok_or("transfer_record_fields")?;
    let required = ["id", "name", "source_life", "phase", "source", "origin_meta", "destination_meta", "boundary", "error_code"];
    if required.iter().any(|field| !data.contains_key(*field))
        || data.keys().any(|key| !required.contains(&key.as_str()) && key != "inline_pending")
    {
        return Err("transfer_record_fields".into());
    }
    if let Some(inline) = data.get("inline_pending") && !inline.is_null() {
        string(inline)?;
    }
    let mut source_path = None;
    if !data["source"].is_null() {
        let s = data["source"].as_object().ok_or("transfer_record_fields")?;
        exact(s, &["path", "provider", "digest", "selected_uuids"])?;
        digest(&s["digest"])?;
        if !s["provider"].as_str().is_some_and(|p| SOURCE_PROVIDERS.contains(&p)) {
            return Err("transfer_record_source".into());
        }
        let uuids = s["selected_uuids"].as_array().ok_or("transfer_record_list")?;
        for u in uuids { string(u)?; }
        source_path = Some(string(&s["path"])?);
    }
    let mut boundary_thread = None;
    if !data["boundary"].is_null() {
        let b = data["boundary"].as_object().ok_or("transfer_record_boundary")?;
        let mut b = b.clone();
        b.entry("prefix_digest").or_insert(Value::Null);
        exact(&b, &["thread_id", "rollout_path", "min_offset", "imported_item_ids", "prefix_digest"])?;
        if !b["prefix_digest"].is_null() { digest(&b["prefix_digest"])?; }
        if !(b["min_offset"].is_i64() || b["min_offset"].is_u64()) || b["min_offset"].as_i64().is_some_and(|n| n < 0) {
            return Err("transfer_record_boundary".into());
        }
        string(&b["rollout_path"])?;
        for u in b["imported_item_ids"].as_array().ok_or("transfer_record_list")? { string(u)?; }
        boundary_thread = Some(string(&b["thread_id"])?);
    }
    let error_code = if data["error_code"].is_null() { None } else { Some(string(&data["error_code"])?) };
    let destination = if data["destination_meta"].is_null() { None } else { Some(metadata(&data["destination_meta"])?) };
    if let (Some(thread), Some(dest)) = (&boundary_thread, &destination)
        && let Some(t) = dest.get("thread_id").filter(|t| !t.is_null()) && t.as_str() != Some(thread) {
        return Err("transfer_record_thread".into());
    }
    let phase = data["phase"].as_str().filter(|p| PHASES.contains(p)).ok_or("transfer_record_phase")?.to_owned();
    Ok(Record { id: uuid_id(&string(&data["id"])?)?, name: string(&data["name"])?, source_life: string(&data["source_life"])?,
        phase, source_path, origin: metadata(&data["origin_meta"])?, destination, boundary_thread, error_code })
}

/// O registro ou o índice que não deu para ler, e por quê.
struct Failure { item: String, code: String }

impl Failure {
    fn new(item: &str, code: impl Into<String>) -> Self { Self { item: item.chars().take(80).collect(), code: code.into() } }
}

/// Os registros e os índices de uma rodada: cada registro lido uma vez, também o que falhou.
struct Reader {
    base: PathBuf,
    records: HashMap<String, Result<Option<Record>, String>>,
}

impl Reader {
    fn new(home: &Path) -> Self {
        Self { base: home.join(".hangar").join("conversation-transfers"), records: HashMap::new() }
    }

    /// `load_transfer`: só a ausência do arquivo é ausência; o resto é corrupção.
    fn load(&mut self, id: &str) -> Result<Option<Record>, Failure> {
        let id = uuid_id(id).map_err(|code| Failure::new(id, code))?;
        if let Some(known) = self.records.get(&id) { return known.clone().map_err(|code| Failure::new(&id, code)); }
        let read = self.read_record(&id);
        self.records.insert(id.clone(), read.clone());
        read.map_err(|code| Failure::new(&id, code))
    }

    fn read_record(&self, id: &str) -> Result<Option<Record>, String> {
        match hangar_core::fs::read_replaced(&self.base.join(format!("{id}.json"))) {
            Ok(raw) => {
                let v: Value = serde_json::from_slice(&raw).map_err(|_| "transfer_record_json")?;
                let r = decode(&v)?;
                if r.id != id { return Err("transfer_record_identity".into()); }
                Ok(Some(r))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err("transfer_record_unreadable".into()),
        }
    }

    /// O que ainda se lê de um registro recusado (campo de versão mais nova, por exemplo): de quem é e em que fase.
    /// Serve só para a sessão continuar na lista; quem autoriza escrita usa `load` e recusa.
    fn partial(&self, id: &str) -> Option<Record> {
        let id = uuid_id(id).ok()?;
        let raw = hangar_core::fs::read_replaced(&self.base.join(format!("{id}.json"))).ok()?;
        let data: Value = serde_json::from_slice(&raw).ok()?;
        let phase = text(&data["phase"]).unwrap_or(PHASE_UNREADABLE).to_owned();
        let record = Record { id, name: text(&data["name"])?.to_owned(), source_life: text(&data["source_life"]).unwrap_or_default().to_owned(),
            phase, source_path: None, origin: data["origin_meta"].as_object().cloned().unwrap_or_default(), destination: None,
            boundary_thread: None, error_code: None };
        (!record.terminal()).then_some(record)
    }

    fn index_ids(&self, kind: &str, key: &str) -> Result<Vec<String>, Failure> {
        let name = format!("{kind}-{}", sha256_hex(key));
        self.read_index(&name).map_err(|code| Failure::new(&name, code))
    }

    fn read_index(&self, name: &str) -> Result<Vec<String>, String> {
        // O índice ausente é o caso comum: a leitura simples não espera por ele no Windows.
        let raw = match std::fs::read(self.base.join("indexes").join(format!("{name}.json"))) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err("transfer_index_unreadable".into()),
        };
        let values: Value = serde_json::from_slice(&raw).map_err(|_| "transfer_index_json")?;
        values.as_array().ok_or("transfer_index_invalid")?.iter().map(|v| uuid_id(&string(v)?)).collect()
    }

    /// Os registros da pasta, em ordem de nome de arquivo. Só a falha da pasta é erro: cada registro responde por si.
    fn stems(&self) -> Result<Vec<String>, String> {
        let open = |dir: &Path| match std::fs::read_dir(dir) {
            Ok(entries) => Ok(Some(entries)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(String::from("transfer_dir_unreadable")),
        };
        open(&self.base.join("indexes"))?;
        let mut stems: Vec<String> = open(&self.base)?.into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned())).collect();
        stems.sort();
        Ok(stems)
    }
}

/// `cx_sessions.load(name) or hl_sessions.load(name)`.
fn session_meta(home: &Path, name: &str) -> Option<Map<String, Value>> {
    [crate::state::parked::codex_sidecar_path(name, home), crate::state::parked::sidecar_path(name, home)].into_iter()
        .find_map(|p| serde_json::from_slice::<Value>(&std::fs::read(p).ok()?).ok()?.as_object().cloned().filter(|m| !m.is_empty()))
}

fn same_file(a: &str, b: &str) -> bool {
    let real = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| super::links::resolve_lenient(Path::new(p)));
    real(a) == real(b)
}

/// `_belongs`: o registro é desta sessão (pela marca no sidecar, pela vida ou pelo transcript).
fn belongs(r: &Record, life: Option<&str>, meta: Option<&Map<String, Value>>, source_path: Option<&str>) -> bool {
    let marked = meta.and_then(|m| m.get("transfer_id")).and_then(Value::as_str) == Some(r.id.as_str());
    if r.phase == "complete" {
        let dest_life = r.destination.as_ref().and_then(|d| d.get("lifecycle_id")).and_then(Value::as_str);
        if !marked && (life.is_none_or(str::is_empty) || life != dest_life) { return false; }
        if let Some(m) = meta.filter(|m| m.get("provider").and_then(Value::as_str) == Some("codex")) {
            let Some((home, thread)) = r.destination() else { return false };
            if m.get("thread_id").and_then(Value::as_str) != Some(thread.as_str()) { return false; }
            return match m.get("codex_home").and_then(text) {
                None => true,
                Some(h) => thread_key(h, &thread) == thread_key(&home, &thread),
            };
        }
        return true;
    }
    if marked { return true; }
    if life.is_none() || life != Some(r.source_life.as_str()) { return false; }
    let origin_sid = r.origin.get("session_id").and_then(text);
    if let Some(sp) = source_path.filter(|s| !s.is_empty()) {
        let origin_path = r.origin.get("jsonl").and_then(text);
        if let Some(op) = origin_path && !same_file(sp, op) { return false; }
        if origin_path.is_none() && let Some(sid) = origin_sid
            && Path::new(sp).file_stem().map(|s| s.to_string_lossy()) != Some(sid.into()) { return false; }
    }
    if let (Some(m), Some(sid)) = (meta, origin_sid)
        && let Some(own) = m.get("session_id").and_then(text) && own != sid { return false; }
    true
}

/// `transfer_for_session` com a vida dada (a da linha).
fn for_session(reader: &mut Reader, home: &Path, row: &SessionRow, parked: bool) -> Result<Option<Record>, Failure> {
    let meta = session_meta(home, &row.name);
    let life = row.lifecycle_id.as_deref();
    let parked = parked && life.is_none() && meta.is_none();
    let source = row.jsonl.as_deref();
    if let Some(id) = meta.as_ref().and_then(|m| m.get("transfer_id")).and_then(text) {
        let r = reader.load(id)?.ok_or_else(|| Failure::new(id, "transfer_record_missing"))?;
        if r.name == row.name && belongs(&r, life, meta.as_ref(), source) { return Ok(Some(r)); }
    }
    for id in reader.index_ids("session", &row.name)?.iter().rev() {
        if let Some(r) = reader.load(id)? && r.name == row.name
            && belongs(&r, if parked && !r.terminal() {Some(&r.source_life)} else {life}, meta.as_ref(), source) {
            return Ok(Some(r));
        }
    }
    if SOURCE_PROVIDERS.contains(&row.provider.as_str()) && let Some(path) = row.jsonl.as_deref() {
        let conversation = crate::locate::session_key(path);
        let failed = |code: String| Failure::new(&format!("conversation-{conversation}"), code);
        if let Some(record) = hangar_conversation_transfer::Store::new(reader.base.clone()).for_conversation(&row.provider,&conversation)
            .map_err(|e|failed(e.code))? {
            return serde_json::to_value(record).map_err(|_|"transfer_record_json".to_owned()).and_then(|v|decode(&v)).map(Some).map_err(failed);
        }
    }
    Ok(None)
}

/// Fase do alvo, pela vida conferida; sem linha, só ausência de vida E de sidecar admite a origem parada.
pub(crate) fn session_phase(home: &Path, name: &str, row: Option<&SessionRow>, resolved_life: Option<&str>) -> Result<Option<String>, String> {
    let mut reader = Reader::new(home);
    let record = match row {
        Some(row) if row.name != name => return Err("transfer_record_identity".into()),
        Some(row) => for_session(&mut reader, home, row, false).map_err(|f| f.code)?,
        None => {
            let mut absent = super::links::blank_row(name);
            absent.lifecycle_id = resolved_life.map(str::to_owned);
            for_session(&mut reader, home, &absent, true).map_err(|f| f.code)?
        }
    };
    Ok(record.map(|record| record.phase))
}

/// Por que não deu para saber se a sessão está em transferência; cada rota diz isso do seu jeito.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferCheckError { Identity, Life, Interrupted, Read }

/// Transferência ainda em curso para `name`, pelas linhas já descobertas; sem linha, pela vida do pane.
pub(crate) async fn transfer_active(env: &super::bridge::ListEnv, name: &str, rows: Vec<SessionRow>) -> Result<bool, TransferCheckError> {
    let dirs = env.dirs.clone().ok_or(TransferCheckError::Identity)?;
    let row = rows.into_iter().find(|row| row.name == name);
    let birth = if row.is_none() {
        env.mux.list_panes().await.map_err(|_| TransferCheckError::Life)?
            .into_iter().find(|pane| pane.session == name).and_then(|pane| pane.session_created)
    } else { None };
    let (name, program) = (name.to_owned(), env.capture_program.clone());
    tokio::task::spawn_blocking(move || {
        use crate::share::life_probe::LifeProbe;
        let life = if row.is_none() {
            let key = crate::share::life_probe::MuxProbe::new(program, dirs.home.clone()).sidecar(&name).map(|(key, _)| key);
            super::links::session_life(key.as_deref(), birth)
        } else { None };
        session_phase(&dirs.home, &name, row.as_ref(), life.as_deref())
            .map(|phase| phase.is_some_and(|phase| !matches!(phase.as_str(), "complete" | "rejected" | "rolled_back")))
            .map_err(|_| TransferCheckError::Read)
    }).await.map_err(|_| TransferCheckError::Interrupted)?
}

/// A mesma vida da sessão antes e depois de entrar na porta: troca de conversa, pasta ou superfície recusa.
pub(crate) fn same_life(a: Option<&SessionRow>, b: Option<&SessionRow>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.lifecycle_id == b.lifecycle_id && a.cwd == b.cwd && a.jsonl == b.jsonl
            && a.provider == b.provider && a.headless == b.headless,
        _ => false,
    }
}

pub(crate) fn session_transfer_id(home: &Path, row: &SessionRow) -> Result<Option<String>, String> {
    Ok(session_record(home, row)?.map(|record| record.id))
}

pub(crate) fn session_record(home: &Path, row: &SessionRow) -> Result<Option<Record>, String> {
    for_session(&mut Reader::new(home), home, row, false).map_err(|f| f.code)
}

/// `transfer_for_thread`.
fn for_thread(reader: &mut Reader, codex_home: &str, thread: &str) -> Result<Option<Record>, Failure> {
    let key = thread_key(codex_home, thread);
    for id in reader.index_ids("thread", &key)?.iter().rev() {
        if let Some(r) = reader.load(id)? && r.destination().is_some_and(|(h, t)| thread_key(&h, &t) == key) {
            return Ok(Some(r));
        }
    }
    Ok(None)
}

/// A fase da transferência que tem a thread Codex como destino (`transfer_for_thread`).
pub(crate) fn thread_phase(home: &Path, codex_home: &str, thread: &str) -> Result<Option<String>, String> {
    Ok(for_thread(&mut Reader::new(home), codex_home, thread).map_err(|f| f.code)?.map(|r| r.phase))
}

/// O registro que ficou de fora da rodada: `session` é a dona, quando dá para saber.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Skipped { pub session: Option<String>, pub item: String, pub code: String }

/// O que as transferências dizem numa rodada da lista.
#[derive(Clone, Debug, Default)]
pub struct Transfers {
    /// As linhas que a transferência marca, substitui ou cria.
    pub rows: Vec<SessionRow>,
    /// As em curso, fora de classificação e decoração.
    pub frozen: HashSet<String>,
    pub skipped: Vec<Skipped>,
    /// As linhas montadas de um registro recusado; a última leitura boa vale mais que elas.
    partial: HashSet<String>,
    /// As vidas de cada sessão em `rows`: a descoberta, a de origem e a de destino. A linha leva só a de origem.
    lives: HashMap<String, Vec<String>>,
}

impl Transfers {
    fn know(&mut self, name: &str, found: Option<&str>, record: &Record) {
        let target = record.destination.as_ref().and_then(|d| d.get("lifecycle_id")).and_then(text);
        let lives = [found, Some(record.source_life.as_str()), target].into_iter().flatten().filter(|life| !life.is_empty());
        self.lives.entry(name.to_owned()).or_default().extend(lives.map(str::to_owned));
    }

    pub fn unreadable(&self, session: &str) -> bool { self.skipped.iter().any(|s| s.session.as_deref() == Some(session)) }

    /// O registro ilegível agora vale pela última leitura boa: a sessão no meio da troca segue congelada,
    /// e a linha que só o registro mostra não some.
    pub fn keep_last(&mut self, last: &Self, found: &[SessionRow]) {
        for skipped in &mut self.skipped {
            let Some(before) = last.rows.iter().find(|row| skipped.session.as_ref().map_or_else(
                || row.transfer_id.as_deref() == Some(skipped.item.as_str()), |name| row.name == *name)) else { continue };
            let (partial, was_partial) = (self.partial.contains(&before.name), last.partial.contains(&before.name));
            let settled = if partial { was_partial } else { self.rows.iter().any(|row| row.name == before.name) };
            if settled { continue; }
            let frozen = last.frozen.contains(&before.name);
            let lives = last.lives.get(&before.name);
            let row = match found.iter().find(|row| row.name == before.name) {
                // Outra vida com o nome não herda a troca da anterior.
                Some(now) if now.lifecycle_id.as_ref().is_some_and(|life| !lives.is_some_and(|known| known.contains(life))) => continue,
                Some(now) if !frozen => SessionRow { transfer_id: before.transfer_id.clone(),
                    transfer_phase: before.transfer_phase.clone(), ..now.clone() },
                None if !frozen => continue,
                _ => before.clone(),
            };
            self.rows.retain(|row| row.name != before.name);
            self.rows.push(row);
            self.partial.remove(&before.name);
            if was_partial { self.partial.insert(before.name.clone()); }
            if let Some(lives) = lives { self.lives.insert(before.name.clone(), lives.clone()); }
            if frozen { self.frozen.insert(before.name.clone()); }
            skipped.session = Some(before.name.clone());
        }
    }
}

fn row_record(reader: &mut Reader, home: &Path, row: &SessionRow) -> Result<Option<Record>, Failure> {
    let record = for_session(reader, home, row, false)?;
    if record.is_none() && row.provider == "codex" && let Some(codex_home) = row.codex_home.as_deref().filter(|h| !h.is_empty())
        && let Some(thread) = session_meta(home, &row.name).and_then(|m| m.get("thread_id").and_then(text).map(str::to_owned))
    {
        return Ok(for_thread(reader, codex_home, &thread)?.filter(|r| r.name == row.name && !r.terminal()));
    }
    Ok(record)
}

/// As transferências vistas pela lista, como `list_facts._transfers`. Um registro que não dá para ler tira só ele:
/// a linha da sessão dona fica, e `skipped` diz qual e por quê. `Err`: a pasta inteira não pôde ser lida.
pub fn transfers(rows: &[SessionRow], dirs: &Dirs) -> Result<Transfers, String> {
    let mut reader = Reader::new(&dirs.home);
    let stems = reader.stems()?;
    let mut now = Transfers::default();
    let mut skipped: Vec<Skipped> = Vec::new();
    let mut out: Vec<SessionRow> = rows.to_vec();
    for row in out.iter_mut() {
        match row_record(&mut reader, &dirs.home, row) {
            Ok(Some(r)) => {
                now.know(&row.name, row.lifecycle_id.as_deref(), &r);
                row.transfer_id = Some(r.id);
                row.transfer_phase = Some(r.phase);
            }
            Ok(None) => {}
            Err(f) => skipped.push(Skipped { session: Some(row.name.clone()), item: f.item, code: f.code }),
        }
    }
    for stem in stems {
        let r = match reader.load(&stem) {
            Ok(Some(r)) if !r.terminal() => r,
            Ok(_) => continue,
            Err(f) => {
                if skipped.iter().any(|s| s.item == f.item) { continue; }
                // Sem linha de ninguém, a sessão sumiria da lista e passaria por encerrada.
                let lost = reader.partial(&f.item).filter(|r| !out.iter().any(|row| row.name == r.name));
                skipped.push(Skipped { session: lost.as_ref().map(|r| r.name.clone()), item: f.item, code: f.code });
                let Some(lost) = lost else { continue };
                now.partial.insert(lost.name.clone());
                lost
            }
        };
        let at = out.iter().position(|row| row.name == r.name);
        // Uma sessão recriada com o nome antigo não pertence à recuperação.
        if let Some(i) = at && out[i].transfer_id.as_deref() != Some(r.id.as_str()) { continue; }
        if at.is_none() { now.know(&r.name, None, &r); }
        let i = at.unwrap_or_else(|| { out.push(super::links::blank_row(&r.name)); out.len() - 1 });
        let row = &mut out[i];
        let origin = &r.origin;
        row.cwd = origin.get("cwd").and_then(Value::as_str).map(str::to_owned);
        row.jsonl = origin.get("jsonl").and_then(Value::as_str).map(str::to_owned).or_else(||r.source_path.clone());
        row.provider = origin.get("provider").and_then(Value::as_str).filter(|p| SOURCE_PROVIDERS.contains(p)).unwrap_or("claude").into();
        row.headless = origin.get("headless").and_then(Value::as_bool).unwrap_or(false);
        row.engine = origin.get("engine").and_then(Value::as_str).map(str::to_owned);
        row.codex_home = origin.get("codex_home").and_then(text).map(str::to_owned);
        row.conta = match row.provider.as_str() {
            "codex" => row.codex_home.as_deref().map(|h| format!("codex:{}", super::links::resolve_lenient(Path::new(h)).to_string_lossy())),
            "kimi" => origin.get("config_dir").and_then(text).map(|v| if v.starts_with("kimi:") { v.to_owned() } else { format!("kimi:{v}") }),
            "opencode" => None,
            _ => {
                let cdir = origin.get("config_dir").and_then(text).map(PathBuf::from).unwrap_or_else(|| dirs.home.join(".claude"));
                Some(format!("{}:{}", row.provider, super::links::resolve_lenient(&cdir).to_string_lossy()))
            }
        };
        row.lifecycle_id = Some(r.source_life.clone());
        row.transfer_id = Some(r.id.clone());
        row.transfer_phase = Some(r.phase.clone());
        row.problema = r.error_code.clone();
        super::links::fill_links(row, dirs, &mut Problems::default());
    }
    let touched: Vec<SessionRow> = out.into_iter().filter(|r| r.transfer_id.is_some()).collect();
    let frozen = touched.iter().filter(|r| r.transfer_phase.as_deref().is_some_and(|p| !TERMINAL.contains(&p)))
        .map(|r| r.name.clone()).collect();
    Ok(Transfers { rows: touched, frozen, skipped, ..now })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_record(source_provider: &str) -> Value {
        json!({
            "id": "11111111-1111-4111-8111-111111111111",
            "name": "sessao",
            "source_life": "k:key",
            "phase": "complete",
            "source": {
                "path": "/tmp/snapshot.jsonl",
                "provider": source_provider,
                "digest": "a".repeat(64),
                "selected_uuids": ["u1"]
            },
            "origin_meta": {"provider": source_provider, "key": "key"},
            "destination_meta": {"provider": "antigravity", "key": "key", "lifecycle_id": "k:key"},
            "boundary": null,
            "error_code": null
        })
    }

    #[test]
    fn decode_accepts_legacy_nine_fields_and_inline_pending_for_every_source_provider() {
        for provider in SOURCE_PROVIDERS {
            let legacy = sample_record(provider);
            let decoded = decode(&legacy).unwrap_or_else(|e| panic!("provedor {provider} legado deve decodificar: {e}"));
            assert_eq!(decoded.phase, "complete");

            let mut with_inline = legacy.clone();
            with_inline["inline_pending"] = json!("<hangar-handoff-context transfer_id=\"1\">\ndossiê\n</hangar-handoff-context>");
            assert!(decode(&with_inline).is_ok(), "inline_pending string deve ser aceito para {provider}");

            let mut with_null = legacy;
            with_null["inline_pending"] = Value::Null;
            assert!(decode(&with_null).is_ok(), "inline_pending nulo deve ser aceito para {provider}");
        }

        let unknown = sample_record("pi");
        assert_eq!(decode(&unknown).unwrap_err(), "transfer_record_source");

        let mut empty_inline = sample_record("claude");
        empty_inline["inline_pending"] = json!("");
        assert!(decode(&empty_inline).is_err(), "inline_pending vazio deve ser recusado");

        let mut bad_type_inline = sample_record("claude");
        bad_type_inline["inline_pending"] = json!(123);
        assert!(decode(&bad_type_inline).is_err(), "inline_pending numérico deve ser recusado");

        let mut extra = sample_record("claude");
        extra["desconhecido"] = json!(true);
        assert_eq!(decode(&extra).unwrap_err(), "transfer_record_fields");
    }

    const ID: &str = "11111111-1111-4111-8111-111111111111";

    fn dirs(home: &Path) -> Dirs {
        Dirs { home: home.into(), claude: home.join(".claude"), codex_home: home.join(".codex"), pi_sessions: home.join("pi"),
            omp_config: home.join("omp"), omp_agent: home.join("omp/agent"), kimi_home: home.join("kimi") }
    }

    fn row(name: &str, life: &str) -> SessionRow {
        serde_json::from_value(json!({"name": name, "provider": "claude", "lifecycle_id": life})).unwrap()
    }

    /// Troca em curso de `sessao`, com o índice que a liga ao nome.
    fn in_progress(home: &Path) -> PathBuf {
        let base = home.join(".hangar/conversation-transfers");
        std::fs::create_dir_all(base.join("indexes")).unwrap();
        let mut record = sample_record("claude");
        record["phase"] = json!("source_stopped");
        std::fs::write(base.join(format!("{ID}.json")), record.to_string()).unwrap();
        std::fs::write(base.join("indexes").join(format!("session-{}.json", sha256_hex("sessao"))), json!([ID]).to_string()).unwrap();
        base
    }

    /// Um registro ilegível marca a sessão dona e deixa as outras; a leitura seguinte, boa, volta sozinha.
    #[test]
    fn unreadable_record_skips_only_its_session_and_recovers() {
        let home = tempfile::tempdir().unwrap();
        let base = in_progress(home.path());
        let rows = [row("sessao", "k:key"), row("outra", "k:other")];
        let good = transfers(&rows, &dirs(home.path())).unwrap();
        assert!(good.frozen.contains("sessao") && good.skipped.is_empty());

        let raw = std::fs::read(base.join(format!("{ID}.json"))).unwrap();
        std::fs::write(base.join(format!("{ID}.json")), "{").unwrap();
        // Sem dona conhecida: nem o índice de ninguém aponta, nem o nome é de um registro.
        std::fs::write(base.join("rascunho.json"), "{}").unwrap();
        let bad = transfers(&rows, &dirs(home.path())).unwrap();
        assert!(bad.rows.is_empty() && bad.unreadable("sessao") && !bad.unreadable("outra"));
        assert_eq!(bad.skipped, [
            Skipped { session: Some("sessao".into()), item: ID.into(), code: "transfer_record_json".into() },
            Skipped { session: None, item: "rascunho".into(), code: "transfer_id_invalid".into() },
        ]);
        assert!(session_phase(home.path(), "sessao", Some(&rows[0]), None).is_err(), "a porta de escrita desta sessão segue recusando");
        assert_eq!(session_phase(home.path(), "outra", Some(&rows[1]), None), Ok(None));

        std::fs::write(base.join(format!("{ID}.json")), raw).unwrap();
        std::fs::remove_file(base.join("rascunho.json")).unwrap();
        let back = transfers(&rows, &dirs(home.path())).unwrap();
        assert!(back.frozen.contains("sessao") && back.skipped.is_empty());
    }

    /// Com a última leitura boa em mãos, a troca em curso segue congelada, também sem a linha de origem; outra vida
    /// com o nome não a herda.
    #[test]
    fn unreadable_record_keeps_the_last_good_reading_of_its_session() {
        let home = tempfile::tempdir().unwrap();
        let base = in_progress(home.path());
        let rows = [row("sessao", "k:key")];
        let last = transfers(&rows, &dirs(home.path())).unwrap();
        std::fs::write(base.join(format!("{ID}.json")), "{").unwrap();
        let read = |rows: &[SessionRow]| {
            let mut now = transfers(rows, &dirs(home.path())).unwrap();
            now.keep_last(&last, rows);
            now
        };
        for found in [&rows[..], &[]] {
            let kept = read(found);
            assert!(kept.frozen.contains("sessao") && kept.unreadable("sessao"));
            assert_eq!((kept.rows.len(), kept.rows[0].transfer_phase.as_deref()), (1, Some("source_stopped")));
        }
        let reborn = read(&[row("sessao", "k:new")]);
        assert!(reborn.frozen.is_empty() && reborn.rows.is_empty() && reborn.unreadable("sessao"));
    }

    /// Com o destino já no ar, a linha descoberta tem a vida dele e a do registro é a de origem: segue a mesma troca.
    #[test]
    fn unreadable_record_keeps_the_session_frozen_on_the_life_of_the_destination() {
        let home = tempfile::tempdir().unwrap();
        let base = in_progress(home.path());
        let path = base.join(format!("{ID}.json"));
        let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        record["phase"] = json!("publishing");
        record["destination_meta"]["lifecycle_id"] = json!("k:new");
        std::fs::write(&path, record.to_string()).unwrap();
        let last = transfers(&[row("sessao", "k:key")], &dirs(home.path())).unwrap();
        assert!(last.frozen.contains("sessao"));
        std::fs::write(&path, "{").unwrap();
        let target = [row("sessao", "k:new")];
        let mut now = transfers(&target, &dirs(home.path())).unwrap();
        now.keep_last(&last, &target);
        assert!(now.frozen.contains("sessao") && now.unreadable("sessao"));
    }

    /// Logo após reiniciar não há leitura boa anterior: o registro de outra versão ainda diz de quem é, e a sessão que
    /// só ele mostra não some da lista.
    #[test]
    fn record_of_another_version_keeps_its_session_listed_without_a_previous_reading() {
        let home = tempfile::tempdir().unwrap();
        let base = in_progress(home.path());
        let path = base.join(format!("{ID}.json"));
        let good = std::fs::read(&path).unwrap();
        let mut newer: Value = serde_json::from_slice(&good).unwrap();
        newer["future"] = json!(true);
        std::fs::write(&path, newer.to_string()).unwrap();
        let read = |last: &Transfers| {
            let mut now = transfers(&[row("outra", "k:other")], &dirs(home.path())).unwrap();
            now.keep_last(last, &[]);
            now
        };
        let first = read(&Transfers::default());
        let names = |t: &Transfers| t.rows.iter().map(|row| row.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&first), ["sessao"]);
        assert!(first.frozen.contains("sessao") && first.unreadable("sessao") && !first.unreadable("outra"));
        assert_eq!(names(&read(&first)), ["sessao"], "a rodada seguinte não a duplica nem a perde");

        // Troca já encerrada não segura ninguém na lista.
        newer["phase"] = json!("complete");
        std::fs::write(&path, newer.to_string()).unwrap();
        let ended = read(&Transfers::default());
        assert!(ended.rows.is_empty() && ended.skipped[0].session.is_none());
    }

    #[test]
    fn decode_accepts_images_omitted_boolean_and_rejects_non_boolean() {
        let mut with_omitted = sample_record("claude");
        with_omitted["destination_meta"]["images_omitted"] = json!(true);
        assert!(
            decode(&with_omitted).is_ok(),
            "images_omitted booleano deve ser aceito em destination_meta"
        );

        let mut bad = sample_record("claude");
        bad["destination_meta"]["images_omitted"] = json!("sim");
        assert_eq!(decode(&bad).unwrap_err(), "transfer_record_meta");
    }
}
