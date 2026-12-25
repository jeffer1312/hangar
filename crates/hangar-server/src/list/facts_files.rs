//! Arquivos que as sessões Claude escrevem e a lista lê: marcador do hook
//! (`.hangar-state/<sid>.json`), registro nativo do Claude Code (`<config>/sessions/<pid>.json`),
//! pergunta aberta (`.hangar-askq/<sid>.json`) e statusline inteira (`.hangar-status/<sid>.json`).
//! Porte de `hook_state.py`, `askquestion.py` e `statusline.py`.
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::capped::Capped;
use hangar_transcript::ts_of_iso;

const MARKER_DIR: &str = ".hangar-state";
const NATIVE_DIR: &str = "sessions";
pub(crate) const ASKQ_DIR: &str = ".hangar-askq";
const STATUS_DIR: &str = ".hangar-status";
/// Teto para sidecar esquecido de uma sessão antiga cujo stem voltou a existir.
const STATUS_MAX_AGE: f64 = 86_400.0;
/// Rabo do transcript lido para achar a resposta da pergunta.
const ANSWER_SPAN: u64 = 256 * 1024;
/// Prazo para a chamada da pergunta aparecer no transcript depois do sidecar.
pub(crate) const ASK_GRACE: f64 = 5.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub state: String,
    pub ts: f64,
}

#[derive(Clone, Debug, PartialEq)]
struct Native {
    state: &'static str,
    ts: f64,
    pid: i64,
    /// Status `shell`: parada com comando de fundo vivo (`hook_state.shells`).
    shell: bool,
}

/// Status do registro nativo. `shell` é a sessão parada com comando de fundo vivo: aceita mensagem.
fn native_state(status: &str) -> Option<&'static str> {
    match status {
        "idle" | "shell" => Some("idle"),
        "busy" => Some("working"),
        "waiting" => Some("awaiting_input"),
        _ => None,
    }
}

/// Versão de um arquivo: muda a cada escrita.
pub(crate) type FileKey = (SystemTime, u64);

/// Mais novo que isto, a versão não prova que o conteúdo é o mesmo (granularidade do mtime).
pub(crate) const RACY_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);

pub(crate) fn file_key(meta: &std::fs::Metadata) -> Option<FileKey> { Some((meta.modified().ok()?, meta.len())) }

#[derive(Clone, PartialEq)]
enum Parsed {
    Marker(Option<Marker>),
    Native(Option<(String, Native)>),
}

/// Marcadores e registro nativo lidos do disco, por session id. Atravessa os tiques: `refresh`
/// relê só o arquivo cuja versão mudou.
#[derive(Default)]
pub struct HookStates {
    markers: HashMap<String, Marker>,
    /// Todos os registros de cada conversa: o mesmo id em dois processos acontece (um deles esquecido
    /// num multiplexador que ninguém alcança), e um mapa de um só escolheria pela ordem da leitura.
    native: HashMap<String, Vec<Native>>,
    files: HashMap<PathBuf, (FileKey, Parsed)>,
    /// Registros nativos rebaixados, compartilhados entre a lista e o `Monitor`.
    demoted: std::sync::Arc<crate::state::demote::Demoted>,
    #[cfg(test)]
    reads: usize,
}

/// `float()` do Python sobre número ou texto numérico.
fn py_float(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

fn py_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `str()` do Python para id e status.
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::Null => "None".to_owned(),
        other => other.to_string(),
    }
}

/// Booleano como o pydantic em modo lax aceita.
fn lax_bool(v: &Value) -> bool {
    match v {
        Value::Bool(_) => true,
        Value::Number(n) => matches!(n.as_f64(), Some(x) if x == 0.0 || x == 1.0),
        Value::String(s) => matches!(s.to_ascii_lowercase().as_str(),
            "0" | "1" | "true" | "false" | "t" | "f" | "yes" | "no" | "y" | "n" | "on" | "off"),
        _ => false,
    }
}

/// Ausente é normal (sessão sem o arquivo, ou apagado no meio da varredura); outro erro avisa:
/// calado, a sessão perderia o estado sem ninguém saber por quê.
/// `Err` = leitura falhou e o arquivo tem de ser tentado de novo no próximo tique.
fn read_file(path: &Path, what: &'static str) -> Result<Option<Vec<u8>>, ()> {
    match std::fs::read(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => {
            if hangar_core::warn_limit::allow(None, "list_state_file_unreadable") {
                tracing::warn!(code = "list_state_file_unreadable", what, kind = ?e.kind(), "arquivo de estado ilegível");
            }
            Err(())
        }
    }
}

/// JSON torto fica `None` como no Python, mas avisa: a sessão perderia o estado sem rastro, e a
/// versão do arquivo o guarda até a próxima escrita.
fn read_json(path: &Path, what: &'static str) -> Result<Option<Value>, ()> {
    let Some(raw) = read_file(path, what)? else { return Ok(None) };
    match serde_json::from_slice(&raw) {
        Ok(v) => Ok(Some(v)),
        Err(e) => {
            warn_file(&stem(path), "list_state_file_invalid", &format!("{what}:{:?}", e.classify()), Some(path));
            Ok(None)
        }
    }
}

fn stem(path: &Path) -> String { path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() }

fn read_marker(path: &Path) -> Result<Option<Marker>, ()> {
    let Some(o) = read_json(path, MARKER_DIR)? else { return Ok(None) };
    // ponytail: o Python aceita `state` de qualquer tipo; só texto é estado que a lista conhece.
    let state = o.get("state").and_then(Value::as_str);
    let ts = o.get("ts").and_then(py_float);
    match (state, ts) {
        (Some(state), Some(ts)) => Ok(Some(Marker { state: state.to_owned(), ts })),
        (None, _) => {
            warn_file(&stem(path), "list_state_file_invalid", "state", Some(path));
            Ok(None)
        }
        (_, None) => {
            warn_file(&stem(path), "list_state_file_invalid", "ts", Some(path));
            Ok(None)
        }
    }
}

/// (session id, entrada), ou o campo que impediu a leitura. Status desconhecido avisa uma vez.
fn read_native(path: &Path) -> Result<(String, Native), &'static str> {
    let o = read_json(path, NATIVE_DIR).map_err(|()| "io")?.ok_or("json")?;
    let sid = py_str(o.get("sessionId").ok_or("sessionId")?);
    let pid = match o.get("pid").ok_or("pid")? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .ok_or("pid")?;
    let status = py_str(o.get("status").ok_or("status")?);
    let ts_raw = o.get("statusUpdatedAt").filter(|v| py_truthy(v)).or_else(|| o.get("updatedAt"));
    let ts = ts_raw.and_then(py_float).ok_or("updatedAt")? / 1000.0;
    let Some(state) = native_state(&status) else {
        // Texto do disco: curto, e com o teto do `warn_limit` em vez de um conjunto sem fim.
        let status: String = status.chars().take(32).collect();
        if hangar_core::warn_limit::allow(None, &format!("list_native_status:{status}")) {
            tracing::warn!(status, "registro nativo com status desconhecido; a sessão cai no marcador ou no pane");
        }
        // Código fixo: o texto do disco fica só no log.
        super::facts::note("rust.list_native_status_unknown", "", "list_native_status_unknown".into(), "registro nativo com status desconhecido");
        return Err("status");
    };
    Ok((sid, Native { state, ts, pid, shell: status == "shell" }))
}

/// Entradas da pasta; ausente é normal (vazia), outro erro (permissão, disco) avisa e devolve
/// `None`: quem chama mantém o que já sabia da pasta.
fn entries(dir: &Path, what: &'static str) -> Option<Vec<std::fs::DirEntry>> {
    match std::fs::read_dir(dir) {
        Ok(it) => Some(it.flatten().collect()),
        Err(e) if e.kind() == ErrorKind::NotFound => Some(Vec::new()),
        Err(e) => {
            let code = format!("{what}:{:?}", e.kind());
            if hangar_core::warn_limit::allow(None, &format!("list_state_dir_unreadable:{code}")) {
                tracing::warn!(what, kind = ?e.kind(), "pasta de estado ilegível");
            }
            super::facts::note("rust.list_state_dir_unreadable", "", code, "pasta de estado ilegível; fica o último estado lido");
            None
        }
    }
}

/// `<conta>/<sub>` resolvido, sem repetir.
fn unique(dirs: &[PathBuf], sub: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::with_capacity(dirs.len());
    for base in dirs {
        let d = base.join(sub);
        let d = std::fs::canonicalize(&d).unwrap_or(d);
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

/// Regrava `awaiting_input` como `idle` no marcador da sessão, com o `ts` original: o boot e o
/// Python releem do disco, e sem isto o fantasma volta. Marcador que já mudou fica como está.
pub fn demote_marker(dirs: &[PathBuf], sid: &str) {
    for d in unique(dirs, MARKER_DIR) {
        let path = d.join(format!("{sid}.json"));
        let Ok(Some(m)) = read_marker(&path) else { continue };
        if m.state != "awaiting_input" { continue; }
        let body = serde_json::json!({"state": "idle", "ts": m.ts}).to_string();
        if let Err(e) = hangar_core::fs::atomic_write(&path, body.as_bytes()) {
            let code = format!("list_demote_write:{:?}", e.kind());
            if hangar_core::warn_limit::allow(None, &code) {
                tracing::warn!(code, "lista: marcador fantasma não regravado; o próximo tique tenta de novo");
            }
            super::facts::note("rust.list_demote_failed", "", code, "marcador fantasma não regravado");
        }
    }
}

/// Pastas cuja escrita muda o estado de uma sessão Claude: marcadores, registro nativo e pergunta
/// aberta de cada conta, resolvidas e sem repetir.
pub fn state_dirs(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = unique(dirs, MARKER_DIR);
    for sub in [NATIVE_DIR, ASKQ_DIR] {
        out.extend(unique(dirs, sub).into_iter().filter(|d| !out.contains(d)).collect::<Vec<_>>());
    }
    out
}

/// Session id de uma pergunta aberta (`.hangar-askq/<sid>.json`); os demais arquivos de estado
/// dizem a sessão pelo `HookStates::refresh`.
pub fn askq_sid(path: &Path) -> Option<String> {
    let parent = path.parent()?.file_name()?;
    (parent == ASKQ_DIR && path.extension().is_some_and(|x| x == "json")).then(|| stem(path))
}

fn is_native_name(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

impl HookStates {
    /// Primeira leitura; nos tiques seguintes, `refresh`.
    pub fn load(dirs: &[PathBuf]) -> Self {
        let mut me = Self::default();
        me.refresh(dirs);
        me
    }

    /// Marcadores de cada `<config>/.hangar-state` e o registro nativo de cada `<config>/sessions`
    /// (resolvido: as contas são symlink para o principal, e um só basta). Arquivo ou pasta que não
    /// leu vale o último estado bom, sem mudança (`hook_state._apply` do Python); arquivo sumido sai.
    /// Devolve os session ids cujo marcador ou registro nativo mudou desde a leitura anterior: a
    /// lista acordada por arquivo reclassifica só essas sessões.
    pub fn refresh(&mut self, dirs: &[PathBuf]) -> Vec<String> {
        self.refresh_inner(dirs, true)
    }

    /// Relê apenas `.hangar-state` (sem varrer `sessions/`): usado por `other_terminal`, que nunca
    /// lê registros nativos do Claude Code.
    pub fn refresh_markers(&mut self, dirs: &[PathBuf]) -> Vec<String> {
        self.refresh_inner(dirs, false)
    }

    fn refresh_inner(&mut self, dirs: &[PathBuf], include_native: bool) -> Vec<String> {
        let mut previous = std::mem::take(&mut self.files);
        let mut changed = Vec::new();
        let mut unreadable: Vec<PathBuf> = Vec::new();
        // `parse` devolve `None` quando a leitura falhou: fica o último estado, guardado com a versão
        // velha para o próximo tique reler.
        let mut visit = |path: PathBuf, parse: &dyn Fn(&Path) -> Option<Parsed>, files: &mut HashMap<PathBuf, (FileKey, Parsed)>| {
            // Segue o symlink; sem versão não há como saber se mudou, e o arquivo fica de fora.
            let Some(key) = std::fs::metadata(&path).ok().as_ref().and_then(file_key) else { return };
            // Escrito há pouco pode ser reescrito no mesmo tique do relógio com o mesmo tamanho.
            let settled = key.0.elapsed().is_ok_and(|age| age > RACY_WINDOW);
            let stored = match previous.remove(&path) {
                Some((k, parsed)) if k == key && settled => (key, parsed),
                before => {
                    #[cfg(test)]
                    { self.reads += 1; }
                    let Some(parsed) = parse(&path) else {
                        if let Some(last) = before { files.insert(path, last); }
                        return;
                    };
                    // Marcador rasgado (lido no meio da escrita): vale o último bom, como o `hook_state` do Python.
                    let parsed = match (parsed, &before) {
                        (Parsed::Marker(None), Some((_, last @ Parsed::Marker(Some(_))))) => last.clone(),
                        (parsed, _) => parsed,
                    };
                    // Reler o mesmo conteúdo (escrita recente, dentro da janela do mtime) não é mudança.
                    if before.as_ref().is_none_or(|(_, b)| *b != parsed) {
                        changed.extend(before.and_then(|(_, b)| parsed_sid(&path, &b)));
                        changed.extend(parsed_sid(&path, &parsed));
                    }
                    (key, parsed)
                }
            };
            files.insert(path, stored);
        };
        let mut files = HashMap::new();
        // Contas com link para a mesma pasta: um `stat` por marcador, não um por conta.
        for d in unique(dirs, MARKER_DIR) {
            let Some(found) = entries(&d, MARKER_DIR) else { unreadable.push(d); continue };
            for e in found {
                let path = e.path();
                if path.extension().is_some_and(|x| x == "json") {
                    visit(path, &|p| read_marker(p).ok().map(Parsed::Marker), &mut files);
                }
            }
        }
        if include_native {
            for d in unique(dirs, NATIVE_DIR) {
                let Some(found) = entries(&d, NATIVE_DIR) else { unreadable.push(d); continue };
                for e in found {
                    let name = e.file_name();
                    if !name.to_str().is_some_and(is_native_name) {
                        continue;
                    }
                    visit(e.path(), &|p| Some(Parsed::Native(match read_native(p) {
                        Ok(v) => Some(v),
                        Err("io") => return None,
                        Err("status") => None,
                        // JSON torto o `read_json` já avisou.
                        Err("json") => None,
                        // Formato novo do Claude aparece aqui; escrita no meio é relida no tique seguinte.
                        Err(field) => {
                            warn_file(&stem(p), "list_native_file_invalid", field, Some(p));
                            None
                        }
                    })), &mut files);
                }
            }
        }
        // Pasta que não leu: os arquivos dela ficam como estavam, sem mudança.
        for d in &unreadable {
            let kept: Vec<PathBuf> = previous.keys().filter(|p| p.parent() == Some(d.as_path())).cloned().collect();
            for path in kept {
                if let Some(entry) = previous.remove(&path) { files.insert(path, entry); }
            }
        }
        // Arquivo apagado também muda o estado da sessão dele.
        changed.extend(previous.iter().filter_map(|(path, (_, p))| parsed_sid(path, p)));
        let (mut markers, mut native) = (HashMap::new(), HashMap::new());
        for (path, (_, parsed)) in &files {
            match parsed {
                Parsed::Marker(Some(m)) => {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) { markers.insert(stem.to_owned(), m.clone()); }
                }
                Parsed::Native(Some((sid, n))) => native.entry(sid.clone()).or_insert_with(Vec::new).push(n.clone()),
                _ => {}
            }
        }
        self.files = files;
        self.markers = markers;
        self.native = native;
        changed.sort_unstable();
        changed.dedup();
        changed
    }

    pub fn set_demoted(&mut self, demoted: std::sync::Arc<crate::state::demote::Demoted>) { self.demoted = demoted; }

    pub fn demoted(&self) -> &crate::state::demote::Demoted { &self.demoted }

    /// O registro nativo vivo da conversa, quando há um só. Dois vivos não dizem qual é o da sessão.
    fn live_native(&self, sid: &str, alive: impl Fn(i64) -> bool) -> Option<&Native> {
        let mut live = self.native.get(sid)?.iter().filter(|n| alive(n.pid));
        let first = live.next()?;
        live.next().is_none().then_some(first)
    }

    /// Registro nativo enquanto o pid dele vive (é o estado que a TUI tem); senão o marcador.
    pub fn get_state(&self, sid: Option<&str>, alive: impl Fn(i64) -> bool) -> Option<Marker> {
        let sid = sid.filter(|s| !s.is_empty())?;
        if let Some(n) = self.live_native(sid, alive) {
            let demoted = n.state == "awaiting_input" && self.demoted.applies(sid, n.ts);
            return Some(Marker { state: if demoted { "idle" } else { n.state }.to_owned(), ts: n.ts });
        }
        self.markers.get(sid).cloned()
    }

    /// Pid do agente quando o registro nativo diz `shell` e o pid vive: só aí vale ler os filhos.
    pub fn shell_pid(&self, sid: Option<&str>, alive: impl Fn(i64) -> bool) -> Option<i64> {
        let n = self.live_native(sid.filter(|s| !s.is_empty())?, alive)?;
        n.shell.then_some(n.pid)
    }
}

/// Cache compartilhado de marcadores (`.hangar-state`) com TTL por conjunto de pastas de conta:
/// evita N varreduras simultâneas em disco quando várias sessões `other_terminal` observam juntas.
#[derive(Clone, Default)]
pub struct SharedHookStates {
    inner: std::sync::Arc<Mutex<HashMap<Vec<PathBuf>, CachedMarkers>>>,
}

struct CachedMarkers {
    states: HookStates,
    refreshed_at: std::time::Instant,
    #[cfg(test)]
    refreshes: usize,
}

impl SharedHookStates {
    /// Lê o marcador da conversa, compartilhando a última varredura se estiver dentro de `max_age`.
    pub fn marker(&self, dirs: &[PathBuf], sid: &str, max_age: std::time::Duration) -> Option<Marker> {
        if dirs.is_empty() || sid.is_empty() {
            return None;
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get_mut(dirs) {
            if entry.refreshed_at.elapsed() >= max_age {
                entry.states.refresh_markers(dirs);
                entry.refreshed_at = std::time::Instant::now();
                #[cfg(test)]
                { entry.refreshes += 1; }
            }
            return entry.states.get_state(Some(sid), |_| false);
        }
        let mut states = HookStates::default();
        states.refresh_markers(dirs);
        let marker = states.get_state(Some(sid), |_| false);
        // Poda chaves antigas caso o conjunto de pastas de conta mude ao longo da vida do servidor.
        if guard.len() >= 16 {
            let stale_after = std::time::Duration::from_secs(60);
            guard.retain(|_, cached| cached.refreshed_at.elapsed() < stale_after);
            if guard.len() >= 16
                && let Some(oldest) = guard.iter().min_by_key(|(_, cached)| cached.refreshed_at).map(|(k, _)| k.clone())
            {
                guard.remove(&oldest);
            }
        }
        guard.insert(dirs.to_vec(), CachedMarkers {
            states,
            refreshed_at: std::time::Instant::now(),
            #[cfg(test)]
            refreshes: 1,
        });
        marker
    }
}

/// Pids do agente que o registro nativo de cada conta dá para a sessão `sid`.
pub fn native_pids(dirs: &[PathBuf], sid: &str) -> Vec<i64> {
    let mut out = Vec::new();
    for d in unique(dirs, NATIVE_DIR) {
        for e in entries(&d, NATIVE_DIR).unwrap_or_default() {
            if !e.file_name().to_str().is_some_and(is_native_name) {
                continue;
            }
            if let Ok((found, native)) = read_native(&e.path()) && found == sid && !out.contains(&native.pid) {
                out.push(native.pid);
            }
        }
    }
    out
}

/// Apaga os registros nativos da conversa deixados por agentes que já saíram sem limpá-los (`SIGKILL`).
pub fn forget_native(dirs: &[PathBuf], sid: &str, pids: &[i64]) {
    for d in unique(dirs, NATIVE_DIR) {
        for e in entries(&d, NATIVE_DIR).unwrap_or_default() {
            if !e.file_name().to_str().is_some_and(is_native_name) {
                continue;
            }
            if let Ok((found, native)) = read_native(&e.path()) && found == sid && pids.contains(&native.pid)
                && let Err(error) = std::fs::remove_file(e.path()) && error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(code = "native_record_unremoved", kind = ?error.kind(), "o registro nativo do agente encerrado ficou");
            }
        }
    }
}

/// Session id do arquivo lido: o nome do marcador, o `sessionId` do registro nativo.
fn parsed_sid(path: &Path, parsed: &Parsed) -> Option<String> {
    match parsed {
        Parsed::Marker(_) => path.file_stem().and_then(|s| s.to_str()).map(str::to_owned),
        Parsed::Native(n) => n.as_ref().map(|(sid, _)| sid.clone()),
    }
}

/// A lista roda a cada 1,5 s: um aviso por minuto por sessão e código, no log e no diário. `session` é o
/// nome do arquivo (o id da conversa); `file`, o arquivo recusado, que diz também a pasta da conta.
pub fn warn_file(session: &str, code: &'static str, field: &str, file: Option<&Path>) {
    if hangar_core::warn_limit::allow(Some(session), code) {
        tracing::warn!(code, session, field, path = ?file, "list: arquivo da sessão recusado");
    }
    let fields = file.map_or(Value::Null, |file| serde_json::json!({
        "arquivo": file.file_name().map(|n| n.to_string_lossy().into_owned()),
        "pasta": file.parent().map(|p| p.to_string_lossy().into_owned()), "campo": field}));
    super::facts::note_with("rust.list_file_rejected", session, format!("{code}:{field}"), "arquivo da sessão recusado pela lista", fields);
}

/// Pergunta pendente que o pane pode não mostrar, e as opções dela (só a primeira pergunta).
#[derive(Clone, Debug, PartialEq)]
pub struct OpenQuestion {
    pub question: String,
    pub options: Vec<String>,
}

/// O `AskQuestion` do pydantic: cada pergunta com `header` e `question` em texto e cada opção com
/// `label`; `description`/`preview` em texto e `multiSelect` booleano quando vierem.
/// Lista vazia o pydantic aceita, mas a lista do Python quebra no `questions[0]`; aqui é recusa.
fn first_question(data: &Value) -> Result<OpenQuestion, &'static str> {
    let questions = data.get("tool_input").and_then(|t| t.get("questions")).and_then(Value::as_array)
        .ok_or("questions")?;
    let opt_str = |o: &Value, k| o.get(k).is_none_or(Value::is_string);
    let mut parsed = Vec::with_capacity(questions.len());
    for q in questions {
        if !q.get("header").is_some_and(Value::is_string) {
            return Err("header");
        }
        if !q.get("multiSelect").is_none_or(lax_bool) {
            return Err("multiSelect");
        }
        let question = q.get("question").and_then(Value::as_str).ok_or("question")?;
        let options = q.get("options").and_then(Value::as_array).ok_or("options")?.iter()
            .map(|o| {
                let label = o.get("label").and_then(Value::as_str).ok_or("label")?;
                if !opt_str(o, "description") || !opt_str(o, "preview") {
                    return Err("description");
                }
                Ok(label.to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?;
        parsed.push(OpenQuestion { question: question.to_owned(), options });
    }
    parsed.into_iter().next().ok_or("questions")
}

/// A pergunta já foi respondida depois de `since` (mtime do sidecar)? Sem como provar que não,
/// responde sim: ficar do outro lado prenderia a sessão em `awaiting_input` para sempre.
/// `(respondida, a leitura valeu)`: leitura que falhou não pode ser guardada.
fn answered_after(session: &str, jsonl: &str, since: f64, call: Option<&str>) -> (bool, bool) {
    #[cfg(test)]
    ANSWER_READS.with(|n| n.set(n.get() + 1));
    let read = || -> std::io::Result<(u64, Vec<u8>)> {
        let mut fh = std::fs::File::open(jsonl)?;
        let size = fh.seek(SeekFrom::End(0))?;
        let start = size.saturating_sub(ANSWER_SPAN);
        fh.seek(SeekFrom::Start(start))?;
        let mut buf = Vec::new();
        fh.read_to_end(&mut buf)?;
        Ok((start, buf))
    };
    let (start, buf) = match read() {
        Ok(v) => v,
        Err(e) => {
            // Transcript apagado é o fim normal da sessão; outra falha some com a pergunta calada.
            if e.kind() != ErrorKind::NotFound {
                warn_file(session, "list_askq_transcript_unreadable", &format!("transcript_path:{:?}", e.kind()), Some(Path::new(jsonl)));
            }
            return (true, false);
        }
    };
    let when = |obj: &Value| obj.get("timestamp").and_then(Value::as_str).and_then(ts_of_iso).unwrap_or(0.0);
    let mut ids: Vec<Value> = Vec::new();
    let mut oldest: Option<f64> = None;
    // Com o seek no meio do arquivo, a primeira linha vem cortada.
    for line in buf.split(|&b| b == b'\n').skip(usize::from(start > 0)) {
        if line.trim_ascii().is_empty() {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<Value>(&String::from_utf8_lossy(line)) else { continue };
        if !obj.is_object() {
            continue;
        }
        let t = when(&obj);
        if t != 0.0 && oldest.is_none_or(|o| t < o) {
            oldest = Some(t);
        }
        let blocks = obj.get("message").and_then(|m| m.get("content")).and_then(Value::as_array);
        for b in blocks.into_iter().flatten() {
            let kind = b.get("type").and_then(Value::as_str);
            if kind == Some("tool_use") && b.get("name").and_then(Value::as_str) == Some("AskUserQuestion") {
                ids.push(b.get("id").cloned().unwrap_or(Value::Null));
            } else if kind == Some("tool_result")
                && ids.contains(b.get("tool_use_id").unwrap_or(&Value::Null))
                && t > since
            {
                return (true, true);
            }
        }
    }
    // A janela é contada do fim e envelhece: quando a linha mais antiga lida já é posterior ao
    // sidecar, não vi a resposta porque não cheguei lá.
    // Como o Python, conta como respondida (senão a sessão ficaria presa em `awaiting_input`), mas
    // avisa: a sessão sai de `awaiting_input` sem prova.
    let out_of_reach = start > 0 && oldest.is_none_or(|o| o > since);
    if out_of_reach {
        tracing::debug!(session, "askq: janela do transcript não alcança a pergunta; trata como respondida");
        note_once(session, since, "list_askq_out_of_reach", "transcript_path");
        return (true, true);
    }
    // Pergunta aberta já tem a chamada no transcript (gravada junto com o sidecar). Sem ela, o
    // sidecar ficou para trás e prenderia a sessão num cartão que nenhuma resposta alcança.
    if let Some(call) = call && !ids.iter().any(|id| id.as_str() == Some(call)) {
        let age = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) - since;
        if age < ASK_GRACE { return (false, false); }
        note_once(session, since, "list_askq_orphan", "tool_use_id");
        return (true, true);
    }
    (false, true)
}

/// Uma vez por versão do sidecar: o transcript cresce a cada tique e a conta se refaz.
fn note_once(session: &str, since: f64, code: &'static str, field: &str) {
    let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
    if noted.peek(session) != Some(&since) {
        noted.insert(session.to_owned(), since);
        warn_file(session, code, field, None);
    }
}

static NOTED: LazyLock<Mutex<Capped<String, f64>>> = LazyLock::new(Default::default);

#[cfg(test)]
thread_local! {
    static ANSWER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Resposta por transcript: (versão do transcript, mtime do sidecar) → respondida. O rabo de
/// 256 KB só é relido quando um dos dois muda.
static ANSWERED: LazyLock<Mutex<Capped<String, ((FileKey, f64), bool)>>> = LazyLock::new(Default::default);

fn answered_cached(session: &str, jsonl: &str, since: f64, call: Option<&str>) -> bool {
    let Some(key) = std::fs::metadata(jsonl).ok().as_ref().and_then(file_key).map(|k| (k, since)) else {
        return answered_after(session, jsonl, since, call).0;
    };
    if let Some((k, answered)) = ANSWERED.lock().unwrap_or_else(|e| e.into_inner()).get(jsonl)
        && *k == key
    {
        return *answered;
    }
    let (answered, read) = answered_after(session, jsonl, since, call);
    if read {
        ANSWERED.lock().unwrap_or_else(|e| e.into_inner()).insert(jsonl.to_owned(), (key, answered));
    }
    answered
}

/// Pergunta pendente da sessão `stem` pelo sidecar do hook PreToolUse, se o transcript não a
/// respondeu depois dele. O primeiro diretório que tem sidecar válido decide.
pub fn open_question(stem: Option<&str>, dirs: &[PathBuf]) -> Option<OpenQuestion> {
    let stem = stem.filter(|s| !s.is_empty())?;
    for base in dirs {
        let f = base.join(ASKQ_DIR).join(format!("{stem}.json"));
        let read = std::fs::read(&f).and_then(|raw| Ok((raw, f.metadata()?.modified()?)));
        let (raw, mtime) = match read {
            Ok(v) => v,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => {
                // Calar faria toda sessão da conta dizer "sem pergunta" para sempre.
                warn_file(stem, "list_askq_sidecar_unreadable", &format!("file:{:?}", e.kind()), Some(&f));
                continue;
            }
        };
        let Ok(data) = serde_json::from_slice::<Value>(&raw) else {
            warn_file(stem, "list_askq_sidecar_invalid", "json", Some(&f));
            continue;
        };
        let Some(tp) = data.get("transcript_path").and_then(Value::as_str) else {
            warn_file(stem, "list_askq_sidecar_invalid", "transcript_path", Some(&f));
            continue;
        };
        let since = mtime.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        // O fim da chamada (ou da vida) visto pelo plugin vale antes da leitura do transcript.
        if crate::state::ask::ended_by_plugin(stem, data.get("tool_use_id").and_then(Value::as_str), since) { continue; }
        if answered_cached(stem, tp, since, data.get("tool_use_id").and_then(Value::as_str)) {
            continue;
        }
        match first_question(&data) {
            Ok(q) => return Some(q),
            Err(field) => warn_file(stem, "list_askq_sidecar_invalid", field, Some(&f)),
        }
    }
    None
}

/// Statusline inteira publicada por quem a renderiza, com o modelo e o esforço em uso.
#[derive(Clone, Debug, PartialEq)]
pub struct Published {
    pub line: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Quando foi escrita (época em s), para quem confere a vida da sessão.
    pub ts: Option<f64>,
}

/// Sidecar da statusline da sessão `stem`, com até 1 dia de idade em `now` (época em s).
pub fn published_status(stem: Option<&str>, dirs: &[PathBuf], now: f64) -> Option<Published> {
    published_status_where(stem, dirs, now, |_| true)
}

/// A primeira publicação que `accept` aceita: a recusada numa pasta não esconde a da pasta seguinte.
pub fn published_status_where(stem: Option<&str>, dirs: &[PathBuf], now: f64, accept: impl Fn(&Published) -> bool) -> Option<Published> {
    let stem = stem.filter(|s| !s.is_empty())?;
    let text = |o: &Value, k| o.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    for base in dirs {
        let f = base.join(STATUS_DIR).join(format!("{stem}.json"));
        let raw = match std::fs::read(&f) {
            Ok(raw) => raw,
            // Ausente é o caso normal: sessão sem a statusline do Hangar.
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => {
                warn_file(stem, "list_status_sidecar_unreadable", &format!("file:{:?}", e.kind()), Some(&f));
                continue;
            }
        };
        // Quem publica grava por tmp+rename: JSON torto é bug de escrita, não sessão sem sidecar.
        let Ok(o) = serde_json::from_slice::<Value>(&raw) else {
            warn_file(stem, "list_status_sidecar_invalid", "json", Some(&f));
            continue;
        };
        if !o.is_object() {
            warn_file(stem, "list_status_sidecar_invalid", "object", Some(&f));
            continue;
        }
        let Some(line) = o.get("line").and_then(Value::as_str).filter(|l| !l.trim().is_empty()) else { continue };
        if o.get("ts").and_then(Value::as_f64).is_some_and(|ts| now - ts > STATUS_MAX_AGE) {
            continue;
        }
        let ts = o.get("ts").and_then(Value::as_f64).filter(|ts| ts.is_finite());
        let published = Published { line: line.to_owned(), model: text(&o, "model"), effort: text(&o, "effort"), ts };
        if accept(&published) { return Some(published); }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn native_registry_wins_only_while_pid_lives() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join(".claude");
        write(&cfg.join(".hangar-state/s1.json"), r#"{"state": "working", "ts": "12.5"}"#);
        write(&cfg.join("sessions/7.json"),
              r#"{"sessionId": "s1", "pid": 7, "status": "shell", "statusUpdatedAt": 0, "updatedAt": 9000}"#);
        write(&cfg.join("sessions/8.json"), r#"{"sessionId": "s2", "pid": 8, "status": "novo", "updatedAt": 1}"#);
        write(&cfg.join("sessions/x.json"), r#"{"sessionId": "s3", "pid": 9, "status": "busy", "updatedAt": 1}"#);
        let hs = HookStates::load(std::slice::from_ref(&cfg));
        assert_eq!(hs.get_state(Some("s1"), |p| p == 7), Some(Marker { state: "idle".into(), ts: 9.0 }));
        assert_eq!(hs.get_state(Some("s1"), |_| false), Some(Marker { state: "working".into(), ts: 12.5 }));
        assert_eq!(hs.get_state(Some("s2"), |_| true), None, "status desconhecido não vale");
        assert_eq!(hs.get_state(Some("s3"), |_| true), None, "nome fora de <pid>.json não é registro");
        assert_eq!(hs.get_state(None, |_| true), None);
    }

    /// Dois processos vivos na mesma conversa (um esquecido num multiplexador que ninguém alcança): o
    /// registro nativo não diz qual é o da sessão, e escolher pela ordem do mapa fazia a lista alternar.
    /// Só sai o registro do pid encerrado e da conversa dele.
    #[test]
    fn forget_native_removes_only_the_ended_agents_records() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join(".claude");
        write(&cfg.join("sessions/7.json"), r#"{"sessionId": "s1", "pid": 7, "status": "busy", "updatedAt": 10000}"#);
        write(&cfg.join("sessions/8.json"), r#"{"sessionId": "s1", "pid": 8, "status": "idle", "updatedAt": 10000}"#);
        write(&cfg.join("sessions/9.json"), r#"{"sessionId": "s2", "pid": 9, "status": "idle", "updatedAt": 10000}"#);
        forget_native(std::slice::from_ref(&cfg), "s1", &[7, 9]);
        assert_eq!(native_pids(std::slice::from_ref(&cfg), "s1"), [8]);
        assert_eq!(native_pids(std::slice::from_ref(&cfg), "s2"), [9]);
    }

    #[test]
    fn two_live_native_records_of_one_conversation_fall_back_to_the_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join(".claude");
        write(&cfg.join(".hangar-state/s1.json"), r#"{"state": "awaiting_input", "ts": 30}"#);
        write(&cfg.join("sessions/7.json"), r#"{"sessionId": "s1", "pid": 7, "status": "busy", "updatedAt": 10000}"#);
        write(&cfg.join("sessions/8.json"), r#"{"sessionId": "s1", "pid": 8, "status": "shell", "updatedAt": 20000}"#);
        let marker = Some(Marker { state: "awaiting_input".into(), ts: 30.0 });
        let mut hs = HookStates::default();
        for _ in 0..8 {
            hs.refresh(std::slice::from_ref(&cfg));
            assert_eq!(hs.get_state(Some("s1"), |_| true), marker);
            assert_eq!(hs.shell_pid(Some("s1"), |_| true), None);
        }
        // Morto um dos dois, o que sobrou volta a valer.
        assert_eq!(hs.get_state(Some("s1"), |p| p == 7), Some(Marker { state: "working".into(), ts: 10.0 }));
        assert_eq!(hs.shell_pid(Some("s1"), |p| p == 8), Some(8));
    }

    #[test]
    fn refresh_rereads_only_changed_files() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join(".claude");
        for i in 0..5 {
            write(&cfg.join(format!(".hangar-state/s{i}.json")), r#"{"state": "working", "ts": 1}"#);
        }
        write(&cfg.join("sessions/7.json"), r#"{"sessionId": "s0", "pid": 7, "status": "busy", "updatedAt": 2000}"#);
        let dirs = [cfg.clone()];
        // Fora da janela de escrita recente: só aí a versão vale.
        for f in std::fs::read_dir(cfg.join(".hangar-state")).unwrap().chain(std::fs::read_dir(cfg.join("sessions")).unwrap()) {
            // Windows só muda o mtime com o arquivo aberto para escrita.
            std::fs::File::options().write(true).open(f.unwrap().path()).unwrap().set_modified(SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
        }
        let mut hs = HookStates::load(&dirs);
        assert_eq!(hs.reads, 6);
        assert!(hs.refresh(&dirs).is_empty());
        assert_eq!(hs.reads, 6, "nada mudou, nada relido");
        let f = cfg.join(".hangar-state/s1.json");
        write(&f, r#"{"state": "idle", "ts": 22}"#);
        std::fs::File::options().write(true).open(&f).unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(30)).unwrap();
        std::fs::remove_file(cfg.join(".hangar-state/s2.json")).unwrap();
        assert_eq!(hs.refresh(&dirs), ["s1", "s2"], "o reescrito e o apagado, uma vez cada");
        assert_eq!(hs.reads, 7);
        assert_eq!(hs.get_state(Some("s1"), |_| false), Some(Marker { state: "idle".into(), ts: 22.0 }));
        assert_eq!(hs.get_state(Some("s2"), |_| false), None, "arquivo sumido sai do mapa");
        assert_eq!(hs.get_state(Some("s0"), |p| p == 7), Some(Marker { state: "working".into(), ts: 2.0 }));
        write(&cfg.join(".hangar-state/s4.json"), r#"{"state": "idle", "ts": 3}"#);
        assert_eq!(hs.refresh(&dirs), ["s4"]);
        assert!(hs.refresh(&dirs).is_empty(), "escrita recente relida igual não é mudança");
        // Leitura que falhou vale o último estado bom, sem mudança (`hook_state._apply` do Python);
        // consertada a permissão, a versão nova é lida.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let f = cfg.join(".hangar-state/s3.json");
            write(&f, r#"{"state": "idle", "ts": 5}"#);
            std::fs::File::options().write(true).open(&f).unwrap()
                .set_modified(SystemTime::now() - std::time::Duration::from_secs(20)).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).unwrap();
            let changed = hs.refresh(&dirs);
            let blocked = hs.get_state(Some("s3"), |_| false);
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(changed.is_empty(), "erro de leitura não é mudança de estado");
            assert_eq!(hs.refresh(&dirs), ["s3"]);
            assert_eq!((blocked, hs.get_state(Some("s3"), |_| false)),
                (Some(Marker { state: "working".into(), ts: 1.0 }), Some(Marker { state: "idle".into(), ts: 5.0 })));
        }
    }

    /// Pasta de marcadores ilegível por um instante: nenhuma sessão perde o estado nem "muda".
    #[cfg(unix)]
    #[test]
    fn unreadable_state_dir_keeps_every_marker() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join(".claude");
        let dir = cfg.join(".hangar-state");
        write(&dir.join("a.json"), r#"{"state": "awaiting_input", "ts": 1}"#);
        let dirs = [cfg.clone()];
        let mut hs = HookStates::load(&dirs);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let changed = hs.refresh(&dirs);
        let kept = hs.get_state(Some("a"), |_| false);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(changed.is_empty());
        assert_eq!(kept, Some(Marker { state: "awaiting_input".into(), ts: 1.0 }));
        assert!(hs.refresh(&dirs).is_empty(), "voltou igual: nada mudou");
    }

    #[test]
    /// Parity estado B3: o marcador lido no meio da escrita não derruba o estado; vale o último bom.
    fn torn_marker_keeps_the_last_good_state() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join(".claude");
        let marker = cfg.join(".hangar-state/torn.json");
        write(&marker, r#"{"state": "working", "ts": 1}"#);
        let mut hs = HookStates::default();
        let dirs = vec![cfg];
        hs.refresh(&dirs);
        write(&marker, r#"{"state": "wor"#);
        hs.refresh(&dirs);
        assert_eq!(hs.get_state(Some("torn"), |_| false).map(|m| m.state).as_deref(), Some("working"));
    }

    #[test]
    fn broken_marker_and_unreachable_question_reach_the_diary() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join(".claude");
        write(&cfg.join(".hangar-state/ff-torto.json"), "{");
        write(&cfg.join(".hangar-state/ff-sem-estado.json"), r#"{"ts": 1}"#);
        HookStates::load(std::slice::from_ref(&cfg));
        let notes = |s| super::super::facts::notes_for(s);
        assert_eq!(notes("ff-torto"), ["list_state_file_invalid:.hangar-state:Eof"]);
        assert_eq!(notes("ff-sem-estado"), ["list_state_file_invalid:state"]);
        // Rabo de 256 KB só com linhas posteriores ao sidecar: sem prova, vale como respondida, com aviso.
        let jsonl = tmp.path().join("longo.jsonl");
        let line = format!("{{\"timestamp\": \"2099-01-01T00:00:00Z\", \"pad\": \"{}\"}}\n", "x".repeat(1000));
        write(&jsonl, &line.repeat(300));
        assert_eq!(answered_after("ff-longe", jsonl.to_str().unwrap(), 10.0, None), (true, true));
        assert_eq!(answered_after("ff-longe", jsonl.to_str().unwrap(), 10.0, None), (true, true));
        assert_eq!(notes("ff-longe"), ["list_askq_out_of_reach:transcript_path"], "uma vez por versão do sidecar");
    }

    #[cfg(unix)]
    #[test]
    fn linked_accounts_read_each_marker_once() {
        let tmp = tempfile::tempdir().unwrap();
        let (main, other) = (tmp.path().join(".claude"), tmp.path().join(".claude-2"));
        write(&main.join(".hangar-state/s.json"), r#"{"state": "idle", "ts": 1}"#);
        std::fs::create_dir_all(&other).unwrap();
        std::os::unix::fs::symlink(main.join(".hangar-state"), other.join(".hangar-state")).unwrap();
        assert_eq!(HookStates::load(&[main, other]).reads, 1);
    }

    #[test]
    fn status_sidecar_age_and_shape() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        write(&a.join(".hangar-status/s.json"), r#"{"line": "   ", "ts": 100}"#);
        write(&b.join(".hangar-status/s.json"), r#"{"line": "L", "model": "", "effort": "high", "ts": 100}"#);
        write(&a.join(".hangar-status/n.json"), "null");
        let dirs = [a, b];
        let want = Published { line: "L".into(), model: None, effort: Some("high".into()), ts: Some(100.0) };
        assert_eq!(published_status(Some("s"), &dirs, 100.0 + STATUS_MAX_AGE), Some(want));
        assert_eq!(published_status(Some("s"), &dirs, 101.0 + STATUS_MAX_AGE), None);
        assert_eq!(published_status(Some("n"), &dirs, 0.0), None);
    }

    #[test]
    fn open_question_needs_unanswered_and_valid_shape() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join(".claude");
        let jsonl = tmp.path().join("t.jsonl");
        write(&jsonl, "{\"type\": \"user\"}\n");
        let q = r#"{"questions": [{"question": "Q?", "header": "h", "options": [{"label": "A"}]}]}"#;
        let sidecar = format!(r#"{{"tool_input": {q}, "transcript_path": {:?}}}"#, jsonl.to_str().unwrap());
        write(&cfg.join(".hangar-askq/s.json"), &sidecar);
        let dirs = [cfg.clone()];
        assert_eq!(open_question(Some("s"), &dirs),
                   Some(OpenQuestion { question: "Q?".into(), options: vec!["A".into()] }));
        // multiSelect 1 o pydantic aceita; lista vazia e sem header, não.
        write(&cfg.join(".hangar-askq/s.json"), &sidecar.replace(r#""header": "h""#, r#""header": "h", "multiSelect": 1"#));
        assert!(open_question(Some("s"), &dirs).is_some());
        write(&cfg.join(".hangar-askq/s.json"), &sidecar.replace(q, r#"{"questions": []}"#));
        assert_eq!(open_question(Some("s"), &dirs), None);
        write(&cfg.join(".hangar-askq/s.json"), &sidecar.replace(r#""header": "h", "#, ""));
        assert_eq!(open_question(Some("s"), &dirs), None);
        write(&cfg.join(".hangar-askq/s.json"), &sidecar);
        assert!(open_question(Some("s"), &dirs).is_some());
        // Mesma versão do transcript e do sidecar: o rabo não é relido.
        let reads = ANSWER_READS.with(|n| n.get());
        assert!(open_question(Some("s"), &dirs).is_some());
        assert_eq!(ANSWER_READS.with(|n| n.get()), reads, "nada mudou, o rabo do transcript não é relido");
        std::fs::OpenOptions::new().append(true).open(&jsonl).unwrap().write_all(b"{}\n").unwrap();
        assert!(open_question(Some("s"), &dirs).is_some());
        assert_eq!(ANSWER_READS.with(|n| n.get()), reads + 1, "transcript cresceu, relido");
        // Transcript sumido: não há como provar que segue aberta.
        std::fs::remove_file(&jsonl).unwrap();
        assert_eq!(open_question(Some("s"), &dirs), None);
    }

    #[test]
    fn question_without_its_call_in_the_transcript_expires() {
        let tmp = tempfile::tempdir().unwrap();
        let jsonl = tmp.path().join("t.jsonl");
        let ask = r#"{"timestamp": "2026-01-01T00:00:00Z", "message": {"content": [{"type": "tool_use", "name": "AskUserQuestion", "id": "toolu_viva"}]}}"#;
        write(&jsonl, &format!("{ask}\n"));
        let path = jsonl.to_str().unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64();
        assert_eq!(answered_after("ff-viva", path, 10.0, Some("toolu_viva")), (false, true), "chamada no transcript: aberta");
        assert_eq!(answered_after("ff-orfa", path, now, Some("toolu_outra")), (false, false), "na carência: aberta, sem guardar");
        assert_eq!(answered_after("ff-orfa", path, 10.0, Some("toolu_outra")), (true, true), "sem a chamada depois da carência: descartada");
        assert_eq!(super::super::facts::notes_for("ff-orfa"), ["list_askq_orphan:tool_use_id"]);
    }

    #[test]
    fn shared_hook_states_reuses_refresh_within_ttl_and_skips_native_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join(".claude");
        write(&cfg.join(".hangar-state/s1.json"), r#"{"state": "working", "ts": 10}"#);
        write(&cfg.join(".hangar-state/s2.json"), r#"{"state": "idle", "ts": 11}"#);
        write(&cfg.join("sessions/7.json"), r#"{"sessionId": "s1", "pid": 7, "status": "busy", "updatedAt": 20000}"#);
        let dirs = [cfg];
        let shared = SharedHookStates::default();
        let ttl = std::time::Duration::from_secs(10);

        assert_eq!(shared.marker(&dirs, "s1", ttl), Some(Marker { state: "working".into(), ts: 10.0 }));
        assert_eq!(shared.marker(&dirs, "s2", ttl), Some(Marker { state: "idle".into(), ts: 11.0 }));
        {
            let guard = shared.inner.lock().unwrap();
            let entry = guard.get(dirs.as_slice()).unwrap();
            assert_eq!(entry.refreshes, 1, "segunda sessão reutiliza a mesma varredura dentro do TTL");
            assert_eq!(entry.states.reads, 2, "lê apenas os marcadores de .hangar-state, sem varrer sessions/");
        }

        // TTL zero força nova varredura.
        assert_eq!(shared.marker(&dirs, "s1", std::time::Duration::ZERO), Some(Marker { state: "working".into(), ts: 10.0 }));
        let guard = shared.inner.lock().unwrap();
        assert_eq!(guard.get(dirs.as_slice()).unwrap().refreshes, 2);
    }
}
