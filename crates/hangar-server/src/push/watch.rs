//! Vigia sempre ligado (com ou sem lista aberta) que decide os avisos do celular: as transições dos
//! marcadores e do registro nativo ("aguardando", série de turnos e "terminou") e a varredura da lista
//! a cada `stall_poll_seconds` ("caiu", "travada", "limite" e o auto-resume). A memória dos avisos
//! fica em disco por sessão: reiniciar não perde um "terminou" nem repete um "travada".
mod terminal_notices;
mod finished;
mod settings;
use super::send::{Notice, Sender};
use crate::list::facts_files::HookStates;
use crate::routes::AppState;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::broadcast;

/// Fim de turno não é fim de trabalho: o "terminou" espera a sessão sossegar.
const FINISH_SETTLE: Duration = Duration::from_secs(20);
/// Parada mais longa que isto entre um turno e o próximo é trabalho novo.
const SERIES_GAP: f64 = 30.0 * 60.0;
/// O menu ou a pergunta podem atrasar um quadro em relação ao marcador.
const AWAITING_RETRY: Duration = Duration::from_millis(1500);
const TICK: Duration = Duration::from_secs(1);

/// Transição de estado de uma sessão (marcador ou registro nativo), para quem reage a fim de turno
/// (loop e encadeamento). `sid` é a chave da conversa (`locate::session_key` do transcript).
#[derive(Clone, Debug, PartialEq)]
pub struct TurnEvent { pub sid: String, pub state: String, pub ts: f64 }

fn turns() -> &'static broadcast::Sender<TurnEvent> {
    static TX: OnceLock<broadcast::Sender<TurnEvent>> = OnceLock::new();
    TX.get_or_init(|| broadcast::channel(256).0)
}

/// Assina as transições: só chegam as que acontecerem depois da assinatura, e quem atrasar mais de
/// 256 perde as mais velhas (`Lagged`).
pub fn subscribe() -> broadcast::Receiver<TurnEvent> { turns().subscribe() }

const SUPPRESS_DEAD_TTL: Duration = Duration::from_secs(120);
const SUPPRESS_FINISHED_MAX_AGE_SECS: f64 = 24.0 * 3600.0;

/// `(closing_in_flight, Instant, sid)`: enquanto `close_session` roda, a marca fica mesmo com a sessão viva;
/// depois, só uma vida diferente com o mesmo nome (outro `sid`) a descarta: a lista atrasada ainda mostra a
/// vida fechada e não pode liberar o "Caiu" dela.
fn suppressed_dead() -> &'static Mutex<HashMap<String, (bool, std::time::Instant, Option<String>)>> {
    static MAP: OnceLock<Mutex<HashMap<String, (bool, std::time::Instant, Option<String>)>>> = OnceLock::new();
    MAP.get_or_init(Mutex::default)
}

/// Instante (`wall_now`) em que a sessão recebeu `Notice::Scheduled`; suprime "Terminou" da série
/// iniciada antes desse instante (mesmo que o turno leve horas), e libera assim que começar uma série nova.
fn suppressed_finished() -> &'static Mutex<HashMap<String, f64>> {
    static MAP: OnceLock<Mutex<HashMap<String, f64>>> = OnceLock::new();
    MAP.get_or_init(Mutex::default)
}

/// Sessão encerrada de propósito pelo servidor (ex.: tarefa agendada oculta silenciosa) não gera push "Caiu".
/// Expira após `SUPPRESS_DEAD_TTL` para nunca engolir quedas futuras de outra execução com o mesmo nome.
pub(crate) fn suppress_dead(name: &str, sid: Option<String>) {
    let mut map = suppressed_dead().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, (_, at, _)| at.elapsed() < SUPPRESS_DEAD_TTL);
    map.insert(name.to_owned(), (true, std::time::Instant::now(), sid));
}

/// Sinaliza que `close_session` concluiu; a marca segue ativa até o `Notice::Dead` ser consumido ou
/// outra vida com o mesmo nome aparecer viva em `sweep_once`.
pub(crate) fn finish_suppressed_dead(name: &str) {
    let mut map = suppressed_dead().lock().unwrap_or_else(|e| e.into_inner());
    if let Some((in_flight, at, _)) = map.get_mut(name) {
        *in_flight = false;
        *at = std::time::Instant::now();
    }
}

/// Cancela a supressão quando o fechamento automático falha.
pub(crate) fn clear_suppressed_dead(name: &str) {
    suppressed_dead().lock().unwrap_or_else(|e| e.into_inner()).remove(name);
}

/// O fechamento de propósito já terminou: a ausência é ele, mesmo com a lista incompleta.
fn closed_on_purpose(name: &str) -> bool {
    suppressed_dead().lock().unwrap_or_else(|e| e.into_inner()).get(name)
        .is_some_and(|(in_flight, at, _)| !in_flight && at.elapsed() < SUPPRESS_DEAD_TTL)
}

fn take_suppressed_dead(name: &str) -> bool {
    let mut map = suppressed_dead().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, (_, at, _)| at.elapsed() < SUPPRESS_DEAD_TTL);
    map.remove(name).is_some()
}

/// Sessão já notificada como tarefa agendada oculta (`Notice::Scheduled`) não envia "Terminou" duplicado no mesmo turno.
pub(crate) fn suppress_finished(name: &str) {
    let now = crate::state::monitor::wall_now();
    let mut map = suppressed_finished().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, at| now - *at < SUPPRESS_FINISHED_MAX_AGE_SECS);
    map.insert(name.to_owned(), now);
}

/// `true` quando o aviso `Scheduled` aconteceu durante ou após o início desta série (`started`),
/// consumindo a marca; se a série atual começou depois do aviso, descarta a marca antiga e devolve `false`.
pub(super) fn take_suppressed_finished(name: &str, started: f64) -> bool {
    let mut map = suppressed_finished().lock().unwrap_or_else(|e| e.into_inner());
    let Some(marked_at) = map.remove(name) else {
        return false;
    };
    marked_at >= started
}

/// Uma linha da varredura: (nome, chave, travada, limite com o horário de volta).
pub type SweepRow = (String, Option<String>, bool, Option<Option<String>>);

/// O que o vigia lembra entre reinícios.
#[derive(Default, Serialize, Deserialize)]
pub struct Memory {
    /// Início da série de turnos por sessão.
    #[serde(default)] pub started: BTreeMap<String, f64>,
    #[serde(default)] pub last_idle: BTreeMap<String, f64>,
    #[serde(default)] pub stalled: BTreeSet<String>,
    #[serde(default)] pub limited: BTreeSet<String>,
    /// Sessões com push de término suprimido por resposta `[coord-interno]`: na próxima entrega final
    /// real, libera o piso `finish_min_seconds` mesmo após `SERIES_GAP` ou reinício do servidor.
    #[serde(default)] pub coord_suppressed: BTreeSet<String>,
    /// Vivas na varredura anterior desta execução: nome → chave da conversa. Fica fora do disco: quem
    /// não voltou depois do reinício (reboot, restauração em curso) não vira "caiu" em massa.
    #[serde(skip)] pub seen: BTreeMap<String, Option<String>>,
}

impl Memory {
    pub fn path(home: &Path) -> PathBuf { home.join(".hangar").join("push-watch.json") }

    pub fn load(path: &Path) -> Self {
        let raw = match std::fs::read(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(e) => {
                tracing::warn!(code = "push_memory_unreadable", kind = ?e.kind(), "memória dos avisos ilegível; recomeça vazia");
                return Self::default();
            }
        };
        serde_json::from_slice(&raw).unwrap_or_else(|_| {
            tracing::warn!(code = "push_memory_corrupt", "memória dos avisos corrompida; recomeça vazia");
            Self::default()
        })
    }


    /// "working": só o primeiro turno da série grava; parada longa antes dele abre série nova.
    pub fn working(&mut self, sid: &str, ts: f64) {
        let gap = self.last_idle.get(sid).is_some_and(|parou| ts - parou > SERIES_GAP);
        if !self.started.contains_key(sid) || gap { self.started.insert(sid.to_owned(), ts); }
    }

    /// A sessão morreu: a série dela acaba.
    pub fn forget(&mut self, sid: &str) {
        self.started.remove(sid);
        self.last_idle.remove(sid);
        self.coord_suppressed.remove(sid);
    }

    /// Uma varredura da lista: o que avisar (nome, aviso) e o que liberar.
    pub fn sweep(&mut self, rows: &[SweepRow], notify_dead: bool) -> Vec<(String, Notice)> {
        let (mut out, mut dead_sids) = (Vec::new(), Vec::new());
        let now_live: BTreeMap<String, Option<String>> = rows.iter().map(|(n, k, _, _)| (n.clone(), k.clone())).collect();
        for (name, sid) in &self.seen {
            if now_live.contains_key(name) { continue; }
            if notify_dead { out.push((name.clone(), Notice::Dead)); }
            if let Some(sid) = sid { dead_sids.push(sid.clone()); }
        }
        for sid in dead_sids { self.forget(&sid); }
        self.seen = now_live;
        let stalled: BTreeSet<String> = rows.iter().filter(|r| r.2).map(|r| r.0.clone()).collect();
        out.extend(stalled.difference(&self.stalled).map(|n| (n.clone(), Notice::Stalled)));
        self.stalled = stalled;
        let limited: BTreeMap<String, Option<String>> = rows.iter().filter_map(|r| r.3.clone().map(|reset| (r.0.clone(), reset))).collect();
        out.extend(limited.iter().filter(|(n, _)| !self.limited.contains(*n)).map(|(n, reset)| (n.clone(), Notice::Limited(reset.clone()))));
        self.limited = limited.into_keys().collect();
        out
    }
}

/// Grava a memória serializada se ela mudou desde a última gravação (`saved`) ou se o arquivo sumiu: sem ele, o
/// reinício começaria sem memória. `Ok(true)` = gravou.
fn save_changed(path: &Path, saved: &mut Option<Vec<u8>>, bytes: Vec<u8>) -> std::io::Result<bool> {
    if saved.as_deref() == Some(bytes.as_slice()) && path.exists() { return Ok(false); }
    std::fs::create_dir_all(path.parent().ok_or_else(|| std::io::Error::other("pasta ausente"))?)?;
    crate::runtime::queue::atomic_write(path, &bytes)?;
    *saved = Some(bytes);
    Ok(true)
}

/// Valor efetivo de um campo do `runtime_config`: o arquivo vence o ambiente, que vence o padrão.
fn config_value(claude: &Path, env: &BTreeMap<String, String>, key: &str) -> Option<Value> {
    let file = std::fs::read(claude.join("runtime-config.json")).ok().and_then(|raw| serde_json::from_slice::<Value>(&raw).ok());
    if let Some(v) = file.as_ref().and_then(|d| d.get(key)) { return Some(v.clone()); }
    env.get(&format!("CP_{}", key.to_uppercase())).map(|v| Value::String(v.trim().to_owned()))
}

/// Booleano como o pydantic lê do ambiente.
fn truthy(v: &Value, default: bool) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => match s.to_ascii_lowercase().as_str() {
            "1" | "true" | "t" | "yes" | "y" | "on" => true,
            "0" | "false" | "f" | "no" | "n" | "off" => false,
            _ => default,
        },
        _ => default,
    }
}

pub struct Settings { pub notify_dead: bool, pub notify_finished: bool, pub finish_min_seconds: f64, pub automations: bool, pub auto_resume: bool, pub poll: Duration }

impl Settings {
    pub fn read(claude: &Path, env: &BTreeMap<String, String>) -> Self {
        let flag = |k: &str, d: bool| config_value(claude, env, k).map_or(d, |v| truthy(&v, d));
        let num = |k: &str, d: f64| config_value(claude, env, k).and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok())).unwrap_or(d);
        Self {
            notify_dead: flag("notify_dead", true), notify_finished: flag("notify_finished", true),
            finish_min_seconds: num("finish_min_seconds", 45.0), automations: flag("automations", true),
            auto_resume: env.get("CP_AUTO_RESUME").is_some_and(|v| truthy(&Value::String(v.clone()), false)),
            poll: Duration::from_secs_f64(env.get("CP_STALL_POLL_SECONDS").and_then(|v| v.trim().parse::<f64>().ok()).filter(|s| *s > 0.0).unwrap_or(30.0)),
        }
    }
}

/// Segundos até o horário de volta do limite (`HH[:MM][am|pm]`, fuso do sistema), ou `None` sem
/// parse confiável: auto-resume não arma sobre chute.
pub fn reset_delay(reset: &str, now: chrono::NaiveDateTime) -> Option<f64> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^(\d{1,2})(?::(\d{2}))?\s*(am|pm)?$").unwrap());
    let m = RE.captures(reset.trim())?;
    let mut hour: u32 = m[1].parse().ok()?;
    let minute: u32 = m.get(2).map_or(Some(0), |v| v.as_str().parse().ok())?;
    match m.get(3).map(|v| v.as_str().to_ascii_lowercase()).as_deref() {
        Some("pm") if hour != 12 => hour += 12,
        Some("am") if hour == 12 => hour = 0,
        _ => {}
    }
    let target = now.date().and_hms_opt(hour, minute, 0)?;
    let target = if target <= now { target + chrono::Duration::days(1) } else { target };
    Some((target - now).num_milliseconds() as f64 / 1000.0)
}

/// Uma linha do começo da última resposta, sem a marcação do markdown (`_resumo_resposta`).
pub fn summary(text: Option<&str>) -> Option<String> {
    static LINK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\[([^\]]+)\]\([^)]*\)").unwrap());
    let space = |c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c);
    let line = text?.split(space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let line = LINK.replace_all(&line, "$1");
    let chars: Vec<char> = line.chars().collect();
    let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || *c == '_');
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if "`*#>|".contains(c) { i += 1; continue; }
        if c == '_' {
            let end = chars[i..].iter().position(|x| *x != '_').map_or(chars.len(), |p| i + p);
            // `(?<!\w)_+|_+(?!\w)`: some o trecho de `_` que não está entre dois caracteres de palavra.
            if !word(i.checked_sub(1).and_then(|p| chars.get(p))) || !word(chars.get(end)) {
                i = end;
                continue;
            }
            out.extend(&chars[i..end]);
            i = end;
            continue;
        }
        out.push(c);
        i += 1;
    }
    let line: String = out.trim_matches(space).to_owned();
    let n = line.chars().count();
    if n > 160 {
        let cut: String = line.chars().take(159).collect();
        return Some(format!("{}…", cut.trim_end_matches(space)));
    }
    (!line.is_empty()).then_some(line)
}

/// O que segue em segundo plano na sessão Claude e a última resposta (`background_open.scan`). `answered`: veio
/// mensagem do dono depois dela.
pub struct Scan { pub open: usize, pub last_reply: Option<String>, pub answered: bool }

const TAIL_BYTES: u64 = 4 * 1024 * 1024;
/// Lançamento sem notificação de fim depois disto não segura mais o aviso.
const STALE_AFTER: f64 = 30.0 * 60.0;

pub fn scan(jsonl: &Path, now: f64) -> std::io::Result<Scan> {
    use std::io::{Read, Seek, SeekFrom};
    use hangar_api::chat::ChatKind;
    static SHELL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"Command running in background with ID:\s*([A-Za-z0-9_-]+)").unwrap());
    let mut f = std::fs::File::open(jsonl)?;
    let size = f.seek(SeekFrom::End(0))?;
    f.seek(SeekFrom::Start(size.saturating_sub(TAIL_BYTES)))?;
    let mut data = Vec::new();
    f.read_to_end(&mut data)?;
    let text = String::from_utf8_lossy(&data);
    let mut lines: Vec<&str> = text.lines().collect();
    if size > TAIL_BYTES && !lines.is_empty() { lines.remove(0); }
    let (mut launched, mut closed, mut shells): (HashMap<String, f64>, BTreeSet<String>, BTreeSet<String>) = Default::default();
    let (mut reply, mut answered) = (None, false);
    let mut parser = crate::transcript::LineParser::new(crate::transcript::Provider::Claude);
    for line in lines {
        for e in parser.feed(line.as_bytes(), 0) {
            let tid = e.tool_use_id.clone().unwrap_or_default();
            match e.kind {
                ChatKind::AssistantMsg if e.text.as_deref().is_some_and(|t| !t.trim().is_empty()) => (reply, answered) = (e.text.clone(), false),
                ChatKind::UserMsg => answered = true,
                ChatKind::ToolUse if e.tool_name.as_deref() == Some("Bash")
                    && e.tool_input.as_ref().and_then(|i| i.get("run_in_background")).is_some_and(|v| truthy(v, false)) => { shells.insert(tid); }
                ChatKind::ToolResult => {
                    if let Some(task) = tid.strip_prefix("task:") {
                        closed.insert(task.to_owned());
                    } else if let Some(agent) = e.bg_agent_id.as_deref().filter(|a| !a.starts_with("teammate:")) {
                        launched.insert(agent.to_owned(), e.ts.unwrap_or(now));
                    } else if shells.contains(&tid) && let Some(m) = SHELL.captures(e.result.as_deref().unwrap_or("")) {
                        launched.insert(m[1].to_owned(), e.ts.unwrap_or(now));
                    }
                }
                _ => {}
            }
        }
    }
    let open = launched.iter().filter(|(id, at)| !closed.contains(*id) && now - **at < STALE_AFTER).count();
    Ok(Scan { open, last_reply: reply, answered })
}

/// Conversa do OpenCode parada com subagente dela rodando: o "terminou" é o de depois dele.
pub(crate) fn opencode_working(row: &hangar_api::session::SessionRow) -> bool { row.provider == "opencode" && row.subagents_running > 0 }

/// Provedores cujo fim de turno e vínculo são conduzidos no Rust.
pub(crate) fn turn_notices(provider: &str) -> bool { matches!(provider, "claude" | "codex" | "pi" | "omp" | "kimi" | "antigravity" | "opencode") }

/// Quem arma o auto-resume nesta varredura: o limite novo e, na primeira depois da subida, também o
/// que a memória já sabia (o timer da execução anterior morreu com ela).
pub fn resume_candidates(rows: &[SweepRow], notices: &[(String, Notice)], first: bool) -> Vec<(String, String)> {
    if first { return rows.iter().filter_map(|r| Some((r.0.clone(), r.3.clone().flatten()?))).collect(); }
    notices.iter().filter_map(|(n, x)| match x { Notice::Limited(Some(r)) => Some((n.clone(), r.clone())), _ => None }).collect()
}

/// Fila com entrada não entregue (`_has_undelivered_queue`): sem ela o drain não tem o que fazer.
pub fn undelivered(claude: &Path, name: &str) -> bool {
    std::fs::read(crate::locate::queue_path(claude, name)).is_ok_and(|raw| raw.split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .any(|e| e.get("delivered") == Some(&Value::Bool(false))))
}

/// Fim de turno que espera a escolha do dono. No Claude decide só o transcript lido agora (`scanned`: a resposta crua ainda
/// sem pedido depois), porque a linha pode ser de antes da resposta do dono; nos outros, a marca da lista. `orq`: os grupos
/// de `list::reply::orq_groups`. Com pedido aberto não há aviso das letras: ele não notifica.
pub fn awaits_choice(row: &hangar_api::session::SessionRow, scanned: Option<Option<&str>>, orq: &[String]) -> bool {
    match scanned {
        Some(reply) => reply.is_some_and(|text| {
            !hangar_delegation::coord_marker::is_coord_only_reply(text) && hangar_api::lettered::awaits_reply(text)
        }) && row.owner_ask.is_none() && crate::list::reply::may_await(row, orq),
        None => crate::list::reply::awaits_letters(row),
    }
}

/// Pergunta de verdade (`_real` do Python): aberta no sidecar, menu no estado ou painel de teclas no pane.
pub fn really_awaiting(ask: bool, state: &str, overlay: bool) -> bool { ask || state == "awaiting_input" || overlay }

/// As linhas da varredura. Com os fatos desconhecidos sessão viva pode faltar: a que `memory` viu e não veio fica
/// como estava, sem "caiu". A que o Hangar fechou sai agora, enquanto a marca que cala o aviso ainda vale.
pub fn rows_for_sweep(produced: &crate::list::bridge::Produced, memory: &Memory) -> Vec<SweepRow> {
    let mut rows: Vec<SweepRow> = produced.rows.iter().filter(|r| r.provider != "orq").map(|r| (r.name.clone(),
        r.jsonl.as_deref().map(crate::locate::session_key), r.stalled, r.limited.then(|| r.limit_reset.clone()))).collect();
    if produced.facts.unknown {
        let missing: Vec<SweepRow> = memory.seen.iter().filter(|(name, _)| !rows.iter().any(|r| r.0 == **name) && !closed_on_purpose(name))
            .map(|(name, sid)| (name.clone(), sid.clone(), memory.stalled.contains(name), memory.limited.contains(name).then_some(None))).collect();
        rows.extend(missing);
    }
    rows
}

/// Na primeira leitura depois da subida, a série aberta antes do reinício que já parou segue para o "terminou".
pub fn seed_resumes_finish(memory: &Memory, sid: &str, state: &str) -> bool { state == "idle" && memory.started.contains_key(sid) }

fn now_epoch() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) }

struct SweepSettings { notify_dead: bool, automations: bool, auto_resume: bool }

struct Watch {
    #[cfg(test)]
    finish_source: Option<Arc<dyn finished::FinishSources>>,
    st: Arc<AppState>,
    config: crate::config_sync::runtime::RuntimeConfig,
    frozen: settings::Frozen,
    sender: Arc<Sender>,
    hooks: Mutex<HookStates>,
    memory: Mutex<Memory>,
    memory_path: PathBuf,
    /// Bytes da última gravação da memória: igual a eles, o arquivo não é reescrito.
    saved: Mutex<Option<Vec<u8>>>,
}

async fn resolve_row<F, Fut>(mut lookup: F, fresh: bool) -> Option<hangar_api::session::SessionRow>
where
    F: FnMut(bool) -> Fut,
    Fut: std::future::Future<Output = Option<hangar_api::session::SessionRow>>,
{
    let row = lookup(fresh).await;
    // O marcador pode chegar antes de a sessão entrar no retrato compartilhado.
    if row.is_none() && !fresh { lookup(true).await } else { row }
}

impl Watch {
    fn finish_source(&self) -> &dyn finished::FinishSources {
        #[cfg(test)]
        if let Some(source) = &self.finish_source { return source.as_ref(); }
        self
    }
    fn settings(&self) -> SweepSettings {
        SweepSettings {notify_dead: settings::flag(&self.config, "notify_dead"), automations: settings::flag(&self.config, "automations"), auto_resume: self.frozen.auto_resume}
    }

    fn persist(&self) {
        // A trava da última gravação põe as escritas na ordem em que a memória foi lida; a da memória
        // já está solta quando o disco é tocado.
        let mut saved = self.saved.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = serde_json::to_vec(&*self.memory.lock().unwrap_or_else(|e| e.into_inner()));
        let write = || bytes.map_err(std::io::Error::from).and_then(|bytes| save_changed(&self.memory_path, &mut saved, bytes));
        let multi = tokio::runtime::Handle::try_current().is_ok_and(|runtime| runtime.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread);
        // O worker passa as outras tarefas adiante antes do fsync.
        let stored = if multi { tokio::task::block_in_place(write) } else { write() };
        if stored.is_err() { self.st.diag.report("rust.push_memory_unwritable", "push", "push_memory_unwritable", "memória dos avisos não gravou"); }
    }

    fn state_of(&self, sid: &str) -> Option<crate::list::facts_files::Marker> {
        let procs = crate::list::procs::SystemProcs::whole_machine();
        self.hooks.lock().unwrap_or_else(|e| e.into_inner()).get_state(Some(sid), |pid| crate::list::bridge::pid_alive(&procs, pid))
    }

    async fn row_of(&self, sid: &str, fresh: bool) -> Option<hangar_api::session::SessionRow> {
        resolve_row(|refresh| self.lookup_row(sid, refresh), fresh).await
    }

    async fn lookup_row(&self, sid: &str, fresh: bool) -> Option<hangar_api::session::SessionRow> {
        let produced = match if fresh { self.st.list.refresh().await } else { self.st.list.snapshot().await } {
            Ok(produced) => produced,
            Err(e) => {
                tracing::warn!(code = e.code, "vigia de avisos: lista indisponível; aviso da sessão perdido");
                self.st.diag.report("rust.push_list_unavailable", sid, e.code, "lista indisponível; aviso da sessão perdido");
                return None;
            }
        };
        produced.rows.iter().find(|r| r.jsonl.as_deref().is_some_and(|j| crate::locate::session_key(j) == sid)).cloned()
    }

    /// "Aguardando" só com pergunta de verdade: pergunta aberta no sidecar, o estado que o Rust
    /// publicou (pane com menu, ou a vista do runtime sem terminal) ou o painel de teclas que o
    /// `Monitor` viu no pane. Relê uma vez depois de 1,5 s.
    async fn awaiting(self: Arc<Self>, sid: String) {
        let mut last = None;
        for attempt in 0..2 {
            if attempt == 1 { tokio::time::sleep(AWAITING_RETRY).await; }
            let Some(row) = self.row_of(&sid, attempt == 1).await else { return };
            if terminal_notices::owns(&row.provider) {terminal_notices::awaiting(self.as_ref(),row).await;return;}
            if !turn_notices(&row.provider) { return; }
            let (ask, overlay) = if row.headless { (None, false) } else {
                let dirs = self.st.list.state_dirs_blocking().map(|(d, _)| d.to_vec()).unwrap_or_default();
                let stem = row.jsonl.as_deref().and_then(|j| Path::new(j).file_stem()).and_then(|s| s.to_str());
                (crate::list::facts_files::open_question(Some(&sid), &dirs).map(|q| q.question),
                    self.st.list.published.get(&row.name, stem).is_some_and(|ev| ev.overlay))
            };
            if really_awaiting(ask.is_some(), &row.state, overlay) {
                self.sender.awaiting(&row.name, ask.or_else(|| row.question.clone().filter(|q| !q.is_empty())));
                return;
            }
            last = Some(row);
        }
        // Sessão sem terminal que o Rust perdeu: o aviso não sai, e o motivo fica no log (TK-15).
        if let Some(row) = last.filter(|r| r.headless) && let Some(runtime) = self.st.side.runtime.get()
            && let Some(code) = runtime.runtime_lost(&row.name).await {
            tracing::warn!(session = %row.name, code, "push aguardando: sem a vista do Rust para a sessão sem terminal; push não enviado");
        }
    }

    /// "Terminou" depois de a sessão sossegar, sem trabalho de fundo aberto e com a série longa.
    async fn finished(self: Arc<Self>, sid: String, started: f64, idle_ts: f64) {
        let source = self.finish_source();
        let initial = match source.row(&sid).await {
            Ok(row) => row,
            Err(code) => { finished::FinishSources::failure(self.as_ref(), &sid, &code); return; }
        };
        if initial.is_some_and(|row| terminal_notices::owns(&row.provider)) {
            finished::confirm_and_finish(source, &sid, started, idle_ts).await;
            return;
        }
        source.sleep(FINISH_SETTLE).await;
        if !source.marker(&sid).is_some_and(|(state, ts)| state == "idle" && ts == idle_ts) { return; }
        let same = |me: &Self| me.memory.lock().unwrap_or_else(|e| e.into_inner()).started.get(&sid) == Some(&started);
        if !same(&self) { return; }
        let mut row = match source.row(&sid).await {
            Ok(row) => row,
            Err(code) => { source.failure(&sid, &code); return; }
        };
        // A sessão pode entrar na lista durante a espera, sem outro marcador idle.
        if row.as_ref().is_some_and(|row| terminal_notices::owns(&row.provider)) {
            finished::settled(source, &sid, started, idle_ts).await;
            return;
        }
        // No OpenCode quem sabe do subagente rodando é o ator: o transcript não diz quando um parado volta a rodar.
        let subagents = row.as_ref().is_some_and(opencode_working);
        let (mut reply, mut answered, mut scanned, mut open) = (None, false, false, subagents);
        if let Some(jsonl) = row.as_ref().filter(|r| r.provider == "claude").and_then(|r| r.jsonl.clone()) {
            match tokio::task::spawn_blocking(move || scan(Path::new(&jsonl), now_epoch())).await {
                Ok(Ok(s)) => (reply, answered, scanned, open) = (s.last_reply, s.answered, true, s.open > 0),
                _ => tracing::warn!(code = "push_finished_scan_failed", "terminou: transcript ilegível; aviso sai mesmo assim"),
            }
        }
        // Resposta interna ou boletim de andamento (`[coord-interno]` / `[coord-update]`): suprime ANTES de
        // consumir a série, para que o turno final posterior não caia no tempo mínimo nem perca a série.
        // Com `scanned`, uma resposta anterior a um novo pedido (`answered == true`) não pertence ao turno atual.
        let settled_reply = if scanned {
            reply.as_deref().filter(|_| !answered)
        } else {
            row.as_ref().and_then(|r| r.last_reply.as_deref())
        };
        if crate::coordination_beta::enabled(&self.st)
            && settled_reply.is_some_and(hangar_delegation::coord_marker::is_coord_only_reply)
        {
            {
                let mut m = self.memory.lock().unwrap_or_else(|e| e.into_inner());
                if m.started.get(&sid) != Some(&started) { return; }
                m.coord_suppressed.insert(sid.clone());
            }
            self.persist();
            return;
        }
        // Respondido no terminal, o pedido sai da linha, e as letras da resposta nova voltam a contar.
        if let Some(answered) = &row && source.settle_ask(answered).await {
            row = match source.row(&sid).await {
                Ok(row) => row,
                Err(code) => { source.failure(&sid, &code); return; }
            };
        }
        let orq = crate::list::reply::current_orq_groups(&self.st);
        let raw = scanned.then(|| reply.as_deref().filter(|_| !answered));
        let choice = row.as_ref().is_some_and(|row| turn_notices(&row.provider) && awaits_choice(row, raw, &orq));
        // Monitor ou build em segundo plano segura o "Terminou", nunca o pedido ao dono.
        if open && !choice {
            if !subagents { return; }
            // O fim do subagente acorda a conversa, e a série segue no turno dela. O que caiu com o serviço não acorda ninguém.
            // Duas leituras seguidas: enquanto a ligação volta, quem roda pode aparecer parado por um instante.
            let mut quiet = 0;
            while quiet < 2 {
                source.sleep(FINISH_SETTLE).await;
                if !source.marker(&sid).is_some_and(|(state, ts)| state == "idle" && ts == idle_ts) || !same(&self) { return; }
                row = match source.row(&sid).await {
                    Ok(row) => row,
                    Err(code) => { source.failure(&sid, &code); return; }
                };
                quiet = if row.as_ref().is_some_and(opencode_working) { 0 } else { quiet + 1 };
            }
        }
        // A leitura da conversa pode demorar: se a sessão voltou a trabalhar, a série segue para a parada seguinte.
        if !source.marker(&sid).is_some_and(|(state, ts)| state == "idle" && ts == idle_ts) { return; }
        // Sem espera entre a conferência do marcador e a retirada da série.
        let suppressed = {
            let mut m = self.memory.lock().unwrap_or_else(|e| e.into_inner());
            if m.started.get(&sid) != Some(&started) { return; }
            m.started.remove(&sid);
            m.coord_suppressed.remove(&sid)
        };
        self.persist();
        let bypass_min = suppressed;
        let Some(row) = row else {
            tracing::warn!(code = "push_finished_row_missing", "terminou: sessão fora da lista; aviso não saiu");
            return;
        };
        if !turn_notices(&row.provider) { return; }
        // Resposta que termina em opções com letras espera o dono: vai como "aguardando", sem o tempo mínimo do "terminou".
        if choice {
            source.awaiting(&row.name, summary(reply.as_deref().or(row.last_reply.as_deref())));
            return;
        }
        let (enabled, minimum) = match source.settings() {
            Ok(values) => values,
            Err(code) => {source.failure(&sid, &code); return;}
        };
        let allowed = match finished::permitted(&enabled, &minimum, idle_ts - started) {
            Ok(true) => Ok(true),
            Ok(false) if bypass_min => finished::permitted(&enabled, &serde_json::json!(0), idle_ts - started),
            other => other,
        };
        crate::orchestration::codec::discard(enabled);
        crate::orchestration::codec::discard(minimum);
        match allowed {
            Ok(true) => {}, Ok(false) => return,
            Err(code) => {source.failure(&sid, code); return;}
        }
        if self.st.scheduled_tasks.is_silencing_finished(&row.name)
            || take_suppressed_finished(&row.name, started)
        {
            return;
        }
        self.sender.notify(&row.name, Notice::Finished(summary(reply.as_deref())));
    }

    fn transition(self: &Arc<Self>, sid: &str, marker: &crate::list::facts_files::Marker) {
        let _ = turns().send(TurnEvent { sid: sid.to_owned(), state: marker.state.clone(), ts: marker.ts });
        match marker.state.as_str() {
            "awaiting_input" => { tokio::spawn(self.clone().awaiting(sid.to_owned())); }
            "working" => {
                self.memory.lock().unwrap_or_else(|e| e.into_inner()).working(sid, marker.ts);
                self.persist();
            }
            "idle" => self.idle(sid, marker.ts),
            _ => {}
        }
    }

    fn idle(self: &Arc<Self>, sid: &str, ts: f64) {
        let started = {
            let mut m = self.memory.lock().unwrap_or_else(|e| e.into_inner());
            m.last_idle.insert(sid.to_owned(), ts);
            m.started.get(sid).copied()
        };
        self.persist();
        if let Some(started) = started { tokio::spawn(self.clone().finished(sid.to_owned(), started, ts)); }
    }

    /// Marcadores e registro nativo a cada segundo; só o arquivo que mudou é relido.
    async fn transitions(self: Arc<Self>) {
        let mut last: HashMap<String, String> = HashMap::new();
        let mut seeded = false;
        loop {
            let me = self.clone();
            let changed = tokio::task::spawn_blocking(move || {
                let dirs = me.st.list.state_dirs_blocking().map(|(d, _)| d.to_vec()).unwrap_or_default();
                let procs = crate::list::procs::SystemProcs::whole_machine();
                let mut hooks = me.hooks.lock().unwrap_or_else(|e| e.into_inner());
                hooks.refresh(&dirs).into_iter()
                    .map(|sid| { let m = hooks.get_state(Some(&sid), |pid| crate::list::bridge::pid_alive(&procs, pid)); (sid, m) })
                    .collect::<Vec<_>>()
            }).await.unwrap_or_default();
            for (sid, marker) in changed {
                let Some(marker) = marker else { last.remove(&sid); continue };
                let before = last.insert(sid.clone(), marker.state.clone());
                // A primeira leitura semeia; a sessão já aguardando não avisa de novo por um ts novo.
                if seeded && before.as_deref() != Some(marker.state.as_str()) { self.transition(&sid, &marker); }
                let resume = !seeded && seed_resumes_finish(&self.memory.lock().unwrap_or_else(|e| e.into_inner()), &sid, &marker.state);
                if resume { self.idle(&sid, marker.ts); }
            }
            seeded = true;
            tokio::time::sleep(TICK).await;
        }
    }

    /// Varredura da lista: "caiu" pelo sumiço, "travada" e "limite" uma vez por janela, e o auto-resume.
    async fn sweep(self: Arc<Self>) {
        use futures_util::FutureExt;
        let (mut armed, mut first): (BTreeSet<String>, bool) = (BTreeSet::new(), true);
        loop {
            let s = self.settings();
            // Pânico num ciclo perde só o ciclo, como o try/log do `stall_watch`.
            match std::panic::AssertUnwindSafe(self.sweep_once(&s, &mut armed, first)).catch_unwind().await {
                Ok(done) => first &= !done,
                Err(_) => tracing::error!(code = "push_sweep_panicked", "vigia de avisos: ciclo da varredura entrou em pânico"),
            }
            if let Err(code) = self.frozen.poll.wait().await {
                self.st.diag.report("rust.push_config_failed", "push", code, "intervalo do vigia não pode ser representado; acompanhamento interrompido");
                return;
            }
        }
    }

    /// Um ciclo; `true` quando a lista respondeu com os fatos conhecidos.
    async fn sweep_once(&self, s: &SweepSettings, armed: &mut BTreeSet<String>, first: bool) -> bool {
        let produced = match self.st.list.snapshot().await {
            Ok(produced) => produced,
            // Retrato com erro perde o ciclo; nunca vira "todos morreram".
            Err(e) => { tracing::warn!(code = e.code, "vigia de avisos: lista indisponível; ciclo perdido"); return false; }
        };
        let (rows, notices) = {
            let mut memory = self.memory.lock().unwrap_or_else(|e| e.into_inner());
            let rows = rows_for_sweep(&produced, &memory);
            let notices = memory.sweep(&rows, s.notify_dead);
            (rows, notices)
        };
        self.persist();
        for (name, reset) in resume_candidates(&rows, &notices, first) { self.auto_resume(s, &name, &reset, armed); }
        for (name, notice) in notices {
            if matches!(notice, Notice::Dead) && take_suppressed_dead(&name) {
                continue;
            }
            self.sender.notify(&name, notice);
        }
        // Só uma vida com outro `sid` conhecido descarta a marca; sem identidade, ela fica até o aviso ou o TTL.
        suppressed_dead()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|name, (in_flight, at, sid)| {
                at.elapsed() < SUPPRESS_DEAD_TTL
                    && (*in_flight
                        || !rows.iter().any(|r| r.0 == *name && sid.is_some() && r.1.is_some() && r.1 != *sid))
            });
        let limited = self.memory.lock().unwrap_or_else(|e| e.into_inner()).limited.clone();
        armed.retain(|n| limited.contains(n));
        !produced.facts.unknown
    }

    /// Opt-in (`CP_AUTO_RESUME` e a chave mestra): drena a fila da sessão no horário de volta.
    fn auto_resume(&self, s: &SweepSettings, name: &str, reset: &str, armed: &mut BTreeSet<String>) {
        if !s.automations || !s.auto_resume || armed.contains(name) { return; }
        if !undelivered(&self.st.accounts.env.claude_base, name) { return; }
        let Some(delay) = reset_delay(reset, chrono::Local::now().naive_local()) else {
            tracing::info!(session = name, reset, "auto-resume: horário de volta não parseou; não arma");
            return;
        };
        let Some(registry) = self.st.side.runtime.get().cloned() else { return };
        armed.insert(name.to_owned());
        let name = name.to_owned();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs_f64(delay)).await;
            if let Err(e) = registry.drain(&name).await { tracing::warn!(session = name, code = e.code, "auto-resume: drain falhou"); }
        });
    }
}

/// Liga o vigia. As tarefas vivem enquanto os `JoinHandle` não forem abortados.
pub fn start(st: Arc<AppState>) -> Vec<tokio::task::JoinHandle<()>> {
    if st.state.runtime.get().is_none() { return Vec::new(); }
    let prepared = crate::config_sync::runtime::RuntimeConfig::from_state(&st).and_then(|config| {
        settings::Frozen::load(&config.settings).map(|frozen| (config, frozen)).map_err(str::to_owned)
    });
    let (config, frozen) = match prepared {
        Ok(values) => values,
        Err(_) => {
            st.diag.report("rust.push_config_failed", "push", "push_config_invalid", "configuração inválida impediu o vigia de avisos");
            return Vec::new();
        }
    };
    let sender=match Sender::from_state(st.clone()) {
        Ok(sender)=>sender,
        Err(code)=>{st.diag.report("rust.push_config_failed","push",code,"configuração inválida impediu o vigia de avisos");return Vec::new();}
    };
    let memory_path = Memory::path(&st.accounts.env.home);
    let w = Arc::new(Watch { #[cfg(test)] finish_source: None, sender, config, frozen, memory: Mutex::new(Memory::load(&memory_path)),
        memory_path, saved: Mutex::default(), hooks: Mutex::new(HookStates::default()), st });
    vec![tokio::spawn(w.clone().transitions()), tokio::spawn(w.sweep())]
}

#[cfg(test)]
mod tests;
