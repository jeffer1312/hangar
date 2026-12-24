//! O que a rodada deixa em disco: `run.json`, `events.jsonl` (append) e um `record.json` por execução.
//! Contrato em `docs/bench/formato.md`.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;
use serde_json::{Value, json};

use crate::duel::{self, asks::Ask};
use crate::grade::Score;
use crate::suite::{Category, Competitor, FORMAT, Harness};
use crate::usage::{Cost, Tokens};

/// Status com nota: só eles entram na média e na estimativa (contrato em `docs/bench/formato.md`).
pub(crate) const GRADED: [&str; 3] = ["ok", "timeout", "asked"];

/// Se o status de um registro tem nota.
#[must_use]
pub(crate) fn graded(status: &str) -> bool {
    GRADED.contains(&status)
}

/// Teto do nome de sessão no servidor.
const SESSION_NAME_MAX: usize = 64;

/// Variável que troca a raiz das cópias.
pub(crate) const WORK_ENV: &str = "HANGAR_BENCH_WORK";

/// Pastas de uma rodada: registros sob `~/.hangar/bench`, cópias sob [`work_root`].
#[derive(Debug, Clone)]
pub(crate) struct RunPaths {
    pub root: PathBuf,
    pub run_id: String,
    pub work_root: PathBuf,
}

impl RunPaths {
    pub(crate) fn run_dir(&self) -> PathBuf {
        self.root.join("runs").join(&self.run_id)
    }

    pub(crate) fn run_file(&self) -> PathBuf {
        self.run_dir().join("run.json")
    }

    pub(crate) fn events_file(&self) -> PathBuf {
        self.run_dir().join("events.jsonl")
    }

    /// Os arquivos que a pessoa mandou com o pedido livre.
    pub(crate) fn files_dir(&self) -> PathBuf {
        self.run_dir().join("files")
    }

    pub(crate) fn exec_dir(&self, exec_id: &str) -> PathBuf {
        self.run_dir().join("exec").join(exec_id)
    }

    /// `<raiz das cópias>/<run_id>`.
    pub(crate) fn run_work_dir(&self) -> PathBuf {
        self.work_root.join(&self.run_id)
    }

    /// `<raiz das cópias>/<run_id>/<exec_id>`, com `agent/` e `grade/` dentro.
    pub(crate) fn work_dir(&self, exec_id: &str) -> PathBuf {
        self.run_work_dir().join(exec_id)
    }
}

/// Raiz das cópias do agente e da nota, fora da pasta do usuário: o Claude Code lê o `CLAUDE.md` de cada ancestral
/// do cwd, e `~/.claude/CLAUDE.md` seria um deles. `HANGAR_BENCH_WORK` troca a raiz.
///
/// # Errors
///
/// Pasta que não se cria, ou a do Unix que existe e não é deste usuário.
pub(crate) fn work_root(bench_root: &Path) -> Result<PathBuf, String> {
    if let Some(custom) = std::env::var_os(WORK_ENV).filter(|value| !value.is_empty()) {
        let path = std::path::absolute(PathBuf::from(custom)).map_err(|error| format!("{WORK_ENV}: {error}"))?;
        std::fs::create_dir_all(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        return Ok(path);
    }
    default_work_root(bench_root)
}

/// `/var/tmp/hangar-bench-<uid>`: em disco (cada cópia leva um ambiente de dependências inteiro, e `/tmp` costuma ser
/// tmpfs), só do dono.
#[cfg(unix)]
fn default_work_root(bench_root: &Path) -> Result<PathBuf, String> {
    use std::os::unix::fs::MetadataExt as _;
    let at = |path: &Path, error: io::Error| format!("{}: {error}", path.display());
    // O dono da pasta da bancada, criada por este processo, é o usuário que roda.
    std::fs::create_dir_all(bench_root).map_err(|error| at(bench_root, error))?;
    let uid = std::fs::metadata(bench_root).map_err(|error| at(bench_root, error))?.uid();
    let root = PathBuf::from(format!("/var/tmp/hangar-bench-{uid}"));
    match std::fs::create_dir(&root) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(at(&root, error)),
        _ => {}
    }
    // Pasta compartilhada: outro usuário pode ter criado o nome antes, ou deixado um link no lugar.
    let meta = std::fs::symlink_metadata(&root).map_err(|error| at(&root, error))?;
    if !meta.is_dir() || meta.uid() != uid {
        return Err(format!("{}: não é uma pasta deste usuário; apague-a ou use {WORK_ENV}", root.display()));
    }
    hangar_core::fs::chmod(&root, 0o700).map_err(|error| at(&root, error))?;
    Ok(root)
}

/// No Windows fica a pasta da bancada; a conferência das instruções do Claude marca o que vier da pasta do usuário.
#[cfg(not(unix))]
fn default_work_root(bench_root: &Path) -> Result<PathBuf, String> {
    let root = bench_root.join("work");
    std::fs::create_dir_all(&root).map_err(|error| format!("{}: {error}", root.display()))?;
    Ok(root)
}

/// Uma execução: um caso com um competidor. O `exec_id` é `<caso>__<competidor>`; com `--repeat` acima de 1, ganha
/// `__r<k>` (`repeat` = `Some(k)`), e rodada sem repetição fica com os nomes de antes.
#[must_use]
pub(crate) fn exec_id(case: &str, competitor: &str, repeat: Option<u32>) -> String {
    match repeat {
        Some(k) => format!("{case}__{competitor}__r{k}"),
        None => format!("{case}__{competitor}"),
    }
}

/// O texto como o nome da sessão o leva: o que não é `[A-Za-z0-9_-]` vira `-`, como o servidor faria. Dois
/// competidores que só se distinguem nisso abririam a mesma sessão, e a leitura do `competitors.toml` os recusa.
#[must_use]
pub(crate) fn session_safe(text: &str) -> String {
    text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '-' }).collect()
}

/// `bench-<6 primeiros do run_id>-<caso>-<competidor>`, só com `[A-Za-z0-9_-]` (o servidor troca o resto) e
/// até 64 caracteres. Passando do teto, o fim vira um resumo do nome inteiro: dois pares que dividem o começo
/// não colidem, e a retomada acha o mesmo nome.
/// Com repetição, `-r<k>` no fim.
#[must_use]
pub(crate) fn session_name(run_id: &str, case: &str, competitor: &str, repeat: Option<u32>) -> String {
    let run6: String = run_id.chars().take(6).collect();
    let suffix = repeat.map_or_else(String::new, |k| format!("-r{k}"));
    let full = session_safe(&format!("bench-{run6}-{case}-{competitor}{suffix}"));
    if full.len() <= SESSION_NAME_MAX {
        return full;
    }
    let suffix = format!("-{:06x}", fnv1a(full.as_bytes()) & 0x00ff_ffff);
    format!("{}{suffix}", full[..SESSION_NAME_MAX - suffix.len()].trim_end_matches('-'))
}

/// Travas que este processo segura. O servidor roda toda rodada no mesmo pid: trava com o pid dele que não está
/// aqui sobrou de uma tarefa que caiu sem soltá-la.
static HELD: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

fn held() -> std::sync::MutexGuard<'static, BTreeSet<PathBuf>> {
    HELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Trava de uma rodada (`runs/<id>/lock`, com o pid de quem roda): dois `run`/`--resume` da mesma rodada
/// fechariam as sessões e apagariam as cópias um do outro. Sai quando o valor cai.
#[derive(Debug)]
pub(crate) struct RunLock {
    path: PathBuf,
}

impl RunLock {
    /// Cria a trava de forma exclusiva. Trava de um pid que não existe mais é velha (queda dura) e é assumida.
    ///
    /// # Errors
    ///
    /// Outro processo vivo com a rodada, ou a trava que não grava.
    pub(crate) fn acquire(run_dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(run_dir).map_err(|error| format!("{}: {error}", run_dir.display()))?;
        let path = run_dir.join("lock");
        for _ in 0..2 {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let pid = std::process::id().to_string();
                    if let Err(error) = file.write_all(pid.as_bytes()).and_then(|()| file.flush()) {
                        let _ = std::fs::remove_file(&path);
                        return Err(format!("{}: {error}", path.display()));
                    }
                    held().insert(path.clone());
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    // Trava recém-criada, ainda sem o pid: o dono está vivo.
                    let Ok(pid) = text.trim().parse::<u32>() else {
                        return Err(format!("a rodada já está em uso (trava {} sem pid legível); se nenhum hangar-server bench roda, apague-a", path.display()));
                    };
                    let own = pid == std::process::id();
                    if own && held().contains(&path) {
                        return Err(format!("a rodada já está rodando neste processo (trava {})", path.display()));
                    }
                    match if own { Ok(false) } else { hangar_core::terminal_process::pid_alive(pid) } {
                        Ok(false) => {
                            eprintln!("hangar-server bench: trava velha do pid {pid} (processo encerrado); assumindo a rodada");
                            std::fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
                        }
                        Ok(true) => return Err(format!("a rodada já está rodando no processo {pid} (trava {})", path.display())),
                        Err(error) => return Err(format!("não deu para conferir o processo {pid} da trava {}: {error}", path.display())),
                    }
                }
                Err(error) => return Err(format!("{}: {error}", path.display())),
            }
        }
        Err(format!("outro processo pegou a trava {} ao mesmo tempo", path.display()))
    }
}

impl Drop for RunLock {
    fn drop(&mut self) {
        held().remove(&self.path);
        if let Err(error) = std::fs::remove_file(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("hangar-server bench: a trava {} não saiu: {error}", self.path.display());
        }
    }
}

/// Resumo estável entre versões do Rust (o `DefaultHasher` não promete isso).
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// `<6 hex>-<AAAAMMDD>-<HHMMSS>` em UTC: o começo distingue rodadas no nome das sessões; o resto situa no tempo.
#[must_use]
pub(crate) fn new_run_id() -> String {
    format!("{}-{}", hangar_core::ids::random_hex(3), chrono::Utc::now().format("%Y%m%d-%H%M%S"))
}

/// Segundos desde 1970, com milissegundos: o `ts` dos eventos.
#[must_use]
pub(crate) fn now_ts() -> f64 {
    (hangar_core::clock::wall_now() * 1000.0).round() / 1000.0
}

/// `events.jsonl`: uma linha por evento, em append e com flush, para sobreviver à queda.
pub(crate) struct EventLog {
    file: Mutex<File>,
    /// Eventos que não gravaram: a retomada se guia por eles, e a rodada não termina limpa.
    lost: AtomicUsize,
}

impl EventLog {
    /// # Errors
    ///
    /// Pasta ou arquivo que não abre.
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self { file: Mutex::new(file), lost: AtomicUsize::new(0) })
    }

    /// Grava `{"event", "exec_id", "ts", …extra}`. Falha de escrita vira aviso e entra na conta de [`Self::lost`]: a
    /// execução segue e o `record.json` continua sendo a fonte.
    pub(crate) fn emit(&self, event: &str, exec_id: &str, extra: Value) {
        let mut line = json!({"event": event, "exec_id": exec_id, "ts": now_ts()});
        if let (Some(fields), Value::Object(more)) = (line.as_object_mut(), extra) {
            fields.extend(more);
        }
        let mut text = line.to_string();
        text.push('\n');
        let mut file = self.file.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Err(error) = file.write_all(text.as_bytes()).and_then(|()| file.flush()) {
            eprintln!("hangar-server bench: events.jsonl: {error} (evento {event} de {exec_id} perdido)");
            self.lost.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Quantos eventos não gravaram.
    pub(crate) fn lost(&self) -> usize {
        self.lost.load(Ordering::Relaxed)
    }
}

/// Quando a rodada começou, em segundos desde 1970: `created_ts` ou, na rodada antiga, `created` (número ou data ISO, em
/// UTC quando não diz o fuso). Sem nenhum, zero.
pub(crate) fn created_ts(run: &Value) -> f64 {
    let read = |value: &Value| value.as_f64().or_else(|| value.as_str().and_then(|text| hangar_core::pycompat::py::ts_of_iso(text.trim())));
    read(&run["created_ts"]).or_else(|| read(&run["created"])).unwrap_or(0.0)
}

/// O que os eventos já dizem de uma rodada: execuções com `recorded`, o último nome de sessão de cada uma e as
/// sessões cujo último fechamento não se confirmou (`kill_unconfirmed` ou falha).
#[derive(Debug, Default)]
pub(crate) struct EventSummary {
    pub recorded: BTreeSet<String>,
    pub sessions: BTreeMap<String, String>,
    pub unclosed: BTreeMap<String, String>,
}

/// Lê `events.jsonl`; linha ilegível (a última, cortada por uma queda) é pulada.
///
/// # Errors
///
/// Arquivo que existe e não abre.
pub(crate) fn read_events(path: &Path) -> io::Result<EventSummary> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(EventSummary::default()),
        Err(error) => return Err(error),
    };
    let mut summary = EventSummary::default();
    for line in text.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else { continue };
        let Some(exec_id) = event["exec_id"].as_str() else { continue };
        match event["event"].as_str() {
            Some("recorded") => {
                summary.recorded.insert(exec_id.to_owned());
            }
            Some("session_opened") => {
                if let Some(name) = event["session"].as_str() {
                    summary.sessions.insert(exec_id.to_owned(), name.to_owned());
                }
            }
            Some("session_closed") => {
                let Some(name) = event["session"].as_str() else { continue };
                let result = event["result"].as_str().unwrap_or_default();
                if result == "kill_unconfirmed" || result.starts_with("failed") {
                    summary.unclosed.insert(exec_id.to_owned(), name.to_owned());
                } else if summary.unclosed.get(exec_id).is_some_and(|open| open == name) {
                    summary.unclosed.remove(exec_id);
                }
            }
            _ => {}
        }
    }
    Ok(summary)
}

/// `time` do registro, em segundos inteiros. `setup_s` soma o preparo das duas cópias; `grade_s` é só o
/// comando de nota. Fase que não rodou fica nula.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub(crate) struct Times {
    pub agent_s: Option<u64>,
    pub setup_s: Option<u64>,
    pub grade_s: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FileChange {
    pub path: String,
    /// `A`, `M` ou `D` do `git diff --name-status`.
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct EffectiveRecord {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission: Option<String>,
    /// `false` no ambiente limpo (a abertura desliga); no do usuário, o padrão dele, que a bancada não lê.
    pub code_mode: Option<bool>,
    pub cli_version: Option<String>,
    /// A velocidade que o transcript mostra (`default`, `priority`, `ultrafast`); nula quando ele não diz.
    pub service_tier: Option<String>,
}

/// Leitura suspeita fora da cópia: o que casou, a ferramenta e um trecho da entrada dela.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LeakSuspect {
    /// `suite`, `bench_dir`, `repo`, `solution_commit`, `history` (conversa de outra sessão), `process`
    /// (`/proc/<pid>` de outro processo) ou `hangar` (outra sessão lida pelo MCP do Hangar).
    pub kind: &'static str,
    pub tool: String,
    pub excerpt: String,
}

/// O que o agente entregou no duelo, dentro da pasta da execução.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Artifact {
    pub kind: &'static str,
    pub file: &'static str,
    pub bytes: u64,
}

/// `record.json` de uma execução.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Record {
    pub format: u32,
    pub run_id: String,
    pub exec_id: String,
    pub case: String,
    /// Nulo: caso sem categoria.
    pub category: Option<Category>,
    pub competitor: Value,
    /// Qual repetição do par caso × competidor (1 a `--repeat`).
    pub repeat: u32,
    /// `clean`, `clean_partial` ou `user`.
    pub env: String,
    pub env_left_on: Vec<String>,
    pub env_removed: Vec<String>,
    pub status: &'static str,
    pub invalid_reason: Option<String>,
    pub score: Option<Score>,
    pub failed: Vec<String>,
    /// Nota dada apesar de um tropeço (`setup_failed_after_agent_diff`).
    pub grade_note: Option<&'static str>,
    pub time: Times,
    pub tokens: Option<Tokens>,
    pub tokens_scope: Option<&'static str>,
    pub cost: Cost,
    pub turns: Option<u64>,
    pub files_changed: Vec<FileChange>,
    pub effective: EffectiveRecord,
    pub leak_suspects: Vec<LeakSuspect>,
    /// A execução tentou ler fora da cópia (`leak_suspects` não vazio).
    pub suspect: bool,
    /// O envelope de leitura em que o agente rodou (`bwrap`, `sandbox-exec`) ou `none`.
    pub isolation: String,
    /// Se a varredura de vazamento rodou: `ok`, `skipped: <motivo>` ou `failed: <erro>`; nula quando a sessão não abriu.
    pub leak_scan: Option<String>,
    /// A conferência das instruções do Claude no ambiente limpo, nos mesmos estados; nula quando não se aplica.
    pub instructions_check: Option<String>,
    pub session: Option<String>,
    /// A conta que a sessão usou, pelo id da lista de cotas; nula quando a abertura não disse (Claude na padrão).
    pub account: Option<String>,
    pub transcript: Option<String>,
    pub base_sha: Option<String>,
    pub reply_file: Option<&'static str>,
    /// A página do duelo; ausente sem ela.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact: Option<Artifact>,
    /// No duelo, o status que a execução teria se a sessão dela tivesse fechado: o fim da rodada ainda tenta a página.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_status: Option<&'static str>,
    /// Por que a execução não vale, quando isso se soube antes de a página chegar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_reason: Option<&'static str>,
}

impl Record {
    /// Registro de uma execução que ainda não passou por fase nenhuma.
    pub(crate) fn new(run_id: &str, exec_id: &str, case: &str, repeat: u32, competitor: &Competitor, env: &str) -> Self {
        Self {
            format: FORMAT,
            run_id: run_id.to_owned(),
            exec_id: exec_id.to_owned(),
            case: case.to_owned(),
            category: None,
            competitor: competitor_snapshot(competitor),
            repeat,
            env: env.to_owned(),
            env_left_on: Vec::new(),
            env_removed: Vec::new(),
            status: "agent_error",
            invalid_reason: None,
            score: None,
            failed: Vec::new(),
            grade_note: None,
            time: Times::default(),
            tokens: None,
            tokens_scope: None,
            cost: Cost { usd: None, source: "table", missing_models: Vec::new(), null_reason: Some("no_transcript") },
            turns: None,
            files_changed: Vec::new(),
            effective: EffectiveRecord::default(),
            leak_suspects: Vec::new(),
            suspect: false,
            isolation: "none".to_owned(),
            leak_scan: None,
            instructions_check: None,
            session: None,
            account: None,
            transcript: None,
            base_sha: None,
            reply_file: None,
            artifact: None,
            pending_status: None,
            pending_reason: None,
        }
    }

    /// # Errors
    ///
    /// Pasta ou arquivo que não grava.
    pub(crate) fn write(&self, exec_dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(exec_dir)?;
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        hangar_core::fs::atomic_write(&exec_dir.join("record.json"), &bytes)
    }
}

/// O competidor como foi resolvido: vai no `run.json` e em cada registro.
#[must_use]
pub(crate) fn competitor_snapshot(competitor: &Competitor) -> Value {
    serde_json::to_value(competitor).unwrap_or(Value::Null)
}

/// O competidor de volta do `run.json`, para a retomada rodar com o mesmo que a rodada resolveu.
pub(crate) fn competitor_from_snapshot(value: &Value) -> Option<Competitor> {
    let text = |key: &str| value[key].as_str().map(str::to_owned);
    let harness = match value["harness"].as_str()? {
        "claude" => Harness::Claude,
        "codex" => Harness::Codex,
        "antigravity" => Harness::Antigravity,
        _ => return None,
    };
    Some(Competitor {
        id: text("id")?,
        name: text("name")?,
        harness,
        model: text("model")?,
        effort: text("effort"),
        account: text("account"),
        engine: text("engine"),
        engine_account: text("engine_account"),
        // Rodada de antes do campo: a retomada já passa a velocidade normal explícita; valor ilegível não retoma.
        service_tier: match &value["service_tier"] {
            Value::Null => hangar_session_open_policy::ServiceTier::Default,
            tier => serde_json::from_value(tier.clone()).ok()?,
        },
    })
}

/// `run.json`: o que a rodada é, para a retomada e o placar.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct RunFile {
    pub format: u32,
    pub run_id: String,
    pub created_ts: f64,
    pub suite: SuiteInfo,
    pub cases: Vec<String>,
    pub competitors: Vec<Value>,
    pub env: &'static str,
    /// O `--category` da rodada; nulo = todas as categorias.
    pub category: Option<Category>,
    /// `--repo`: nome do repositório e o clone.
    pub repos: BTreeMap<String, String>,
    pub parallel: usize,
    /// Execuções de cada par caso × competidor (`--repeat`).
    pub repeat: u32,
    pub keep_copies: bool,
    /// Raiz das cópias (`HANGAR_BENCH_WORK` ou o padrão), para a retomada usar a mesma.
    pub work_root: String,
    /// Saída de `<cli> --version` por harness usado; nula quando o comando falhou.
    pub versions: BTreeMap<String, Option<String>>,
    pub estimate: Value,
    /// O envelope de leitura da máquina (`bwrap`, `sandbox-exec`) ou `none`, com o motivo.
    pub isolation: String,
    pub isolation_reason: Option<String>,
    /// A prova final escondida (`holdout::to_json`); ausente sem ela.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holdout: Option<Value>,
    /// `duel` no duelo de layout; ausente na rodada de testes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'static str>,
    /// Os pedidos do duelo: `{"asks": […]}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duel: Option<Value>,
    /// `false` enquanto a máquina não foi conferida (versões, envelope, commit da suíte): a retomada completa.
    pub prepared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SuiteInfo {
    pub path: String,
    pub commit: Option<String>,
    pub dirty: bool,
}

impl RunFile {
    /// # Errors
    ///
    /// Pasta ou arquivo que não grava.
    pub(crate) fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        hangar_core::fs::atomic_write(path, &bytes)
    }
}

/// `run.json` lido de volta, só com o que a retomada usa.
#[derive(Debug, Clone)]
pub(crate) struct SavedRun {
    pub suite_path: PathBuf,
    pub suite_commit: Option<String>,
    pub cases: Vec<String>,
    pub competitors: Vec<Competitor>,
    pub env: String,
    pub repos: Vec<(String, PathBuf)>,
    pub parallel: usize,
    pub repeat: u32,
    pub keep_copies: bool,
    /// Ausente em rodada gravada antes do campo.
    pub work_root: Option<PathBuf>,
    pub versions: BTreeMap<String, Option<String>>,
    pub prepared: bool,
    /// Os pedidos; `None` na rodada de testes.
    pub duel: Option<Vec<Ask>>,
}

/// Se o `run.json` é de uma rodada sem nota: o duelo de layout ou o pedido livre.
pub(crate) fn is_duel(run: &Value) -> bool {
    run["kind"] == duel::KIND
}

/// O tipo da rodada sem nota, como as telas o veem; no `run.json` os dois são `duel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// O duelo de layout.
    Duel,
    /// O pedido livre.
    Request,
}

impl Kind {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Duel => duel::NAME,
            Self::Request => duel::REQUEST_NAME,
        }
    }

    /// Se o andamento diz o agente de cada execução: no pedido livre as letras já aparecem durante a criação, e a lista
    /// de quem trabalha diria de quem é cada uma.
    pub(crate) const fn shows_agents(self) -> bool {
        match self {
            Self::Duel => true,
            Self::Request => false,
        }
    }
}

/// O tipo como as telas o veem; nulo na rodada de testes.
pub(crate) fn kind_of(run: &Value) -> Option<Kind> {
    is_duel(run).then(|| if run["duel"]["asks"][0]["request"].is_object() { Kind::Request } else { Kind::Duel })
}

/// As pastas da rodada pelo `run.json` dela; o gravado antes do campo `work_root` usa a raiz de agora.
///
/// # Errors
///
/// Raiz das cópias que não se cria.
pub(crate) fn paths_of(root: &Path, run_id: &str, run: &Value) -> Result<RunPaths, String> {
    let work_root = run["work_root"].as_str().filter(|path| !path.is_empty()).map(PathBuf::from).map_or_else(|| work_root(root), Ok)?;
    Ok(RunPaths { root: root.to_owned(), run_id: run_id.to_owned(), work_root })
}

/// O `run.json` inteiro, como está no disco.
///
/// # Errors
///
/// Arquivo ausente ou que não é JSON, com o caminho.
pub(crate) fn read_run_value(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
}

/// # Errors
///
/// Arquivo ausente, ilegível ou sem os campos da retomada.
pub(crate) fn read_run(path: &Path) -> Result<SavedRun, String> {
    let raw = read_run_value(path)?;
    let bad = |field: &str| format!("{}: campo {field} ausente ou inválido", path.display());
    let suite_path = raw["suite"]["path"].as_str().ok_or_else(|| bad("suite.path"))?.into();
    let cases = raw["cases"].as_array().ok_or_else(|| bad("cases"))?.iter().filter_map(Value::as_str).map(str::to_owned).collect();
    let competitors = raw["competitors"]
        .as_array()
        .ok_or_else(|| bad("competitors"))?
        .iter()
        .map(|value| competitor_from_snapshot(value).ok_or_else(|| bad("competitors")))
        .collect::<Result<Vec<_>, _>>()?;
    let repos = raw["repos"]
        .as_object()
        .ok_or_else(|| bad("repos"))?
        .iter()
        .filter_map(|(name, clone)| clone.as_str().map(|clone| (name.clone(), PathBuf::from(clone))))
        .collect();
    let versions = raw["versions"]
        .as_object()
        .map(|versions| versions.iter().map(|(key, value)| (key.clone(), value.as_str().map(str::to_owned))).collect())
        .unwrap_or_default();
    let duel = if is_duel(&raw) {
        let asks: Vec<Ask> = serde_json::from_value(raw["duel"]["asks"].clone()).map_err(|_| bad("duel.asks"))?;
        if asks.is_empty() {
            return Err(bad("duel.asks"));
        }
        Some(asks)
    } else {
        None
    };
    Ok(SavedRun {
        suite_path,
        suite_commit: raw["suite"]["commit"].as_str().map(str::to_owned),
        cases,
        competitors,
        env: raw["env"].as_str().ok_or_else(|| bad("env"))?.to_owned(),
        repos,
        parallel: raw["parallel"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(1).max(1),
        // Rodada de antes do `--repeat`: uma execução por par.
        repeat: raw["repeat"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(1).max(1),
        keep_copies: raw["keep_copies"].as_bool().unwrap_or(false),
        work_root: raw["work_root"].as_str().filter(|path| !path.is_empty()).map(PathBuf::from),
        versions,
        // A rodada gravada antes do campo nasceu com a máquina conferida.
        prepared: raw["prepared"].as_bool().unwrap_or(true),
        duel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn competitor() -> Competitor {
        Competitor {
            id: "cc-haiku".into(),
            name: "Claude · Haiku".into(),
            harness: Harness::Claude,
            model: "haiku".into(),
            effort: None,
            account: Some("~/.claude-x".into()),
            engine: None,
            engine_account: None,
            service_tier: hangar_session_open_policy::ServiceTier::Default,
        }
    }

    #[test]
    fn session_name_follows_the_pattern_and_fits_64() {
        assert_eq!(session_name("a1b2c3-20261214-180000", "TOY-1", "cc-haiku", None), "bench-a1b2c3-TOY-1-cc-haiku");
        assert_eq!(session_name("a1b2c3-20261214-180000", "TOY-1", "cc-haiku", Some(2)), "bench-a1b2c3-TOY-1-cc-haiku-r2");
        assert_eq!((exec_id("TOY-1", "cc", None), exec_id("TOY-1", "cc", Some(2))), ("TOY-1__cc".to_owned(), "TOY-1__cc__r2".to_owned()));
        // O ponto vira hífen, como o servidor faria.
        assert_eq!(session_name("a1b2c3-x", "v1.2", "c", None), "bench-a1b2c3-v1-2-c");
        let long_case = "C".repeat(40);
        let (one, two) = (session_name("a1b2c3", &long_case, &"x".repeat(40), None), session_name("a1b2c3", &long_case, &format!("{}y", "x".repeat(39)), None));
        assert!(one.len() <= 64 && two.len() <= 64, "{one} {two}");
        assert_ne!(one, two, "o resumo separa nomes que dividem o começo");
        assert_eq!(one, session_name("a1b2c3", &long_case, &"x".repeat(40), None), "estável para a retomada");
        assert_ne!(one, session_name("a1b2c3", &long_case, &"x".repeat(40), Some(2)), "a repetição não colide no resumo");
    }

    #[test]
    fn the_start_is_read_from_the_old_field_as_number_or_date() {
        let read = |run: Value| created_ts(&run);
        let day = 1_781_438_400.0;
        for run in [
            json!({"created_ts": day, "created": 1.0}),
            json!({"created": day}),
            json!({"created": "2026-06-14T12:00:00Z"}),
            json!({"created": "2026-06-14T09:00:00-03:00"}),
            json!({"created": "2026-06-14T12:00:00"}),
            json!({"created": "2026-06-14 12:00:00.000"}),
        ] {
            assert!((read(run.clone()) - day).abs() < 1e-6, "{run}");
        }
        assert!((read(json!({"created": "2026-06-14"})) - (day - 43_200.0)).abs() < 1e-6);
        assert!(read(json!({"created": "ontem"})).abs() < 1e-6 && read(json!({})).abs() < 1e-6);
    }

    #[test]
    fn run_id_starts_with_six_hex_and_carries_the_date() {
        let id = new_run_id();
        let (random, rest) = id.split_at(6);
        assert!(random.bytes().all(|b| b.is_ascii_hexdigit()), "{id}");
        let shape: String = rest.chars().map(|c| if c.is_ascii_digit() { '9' } else { c }).collect();
        assert_eq!(shape, "-99999999-999999", "{id}");
        assert!(rest[1..5].parse::<u32>().is_ok_and(|year| year >= 2026), "{id}");
    }

    #[test]
    fn events_append_and_summary_finds_recorded_and_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let log = EventLog::open(&path).unwrap();
        log.emit("session_opened", "A__c", json!({"session": "bench-x-A-c"}));
        log.emit("recorded", "A__c", json!({}));
        log.emit("session_opened", "B__c", json!({"session": "bench-x-B-c"}));
        drop(log);
        // Linha cortada por uma queda no meio da escrita.
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"{\"event\": \"rec").unwrap();
        let summary = read_events(&path).unwrap();
        assert_eq!(summary.recorded, BTreeSet::from(["A__c".to_owned()]));
        assert_eq!(summary.sessions.get("B__c").map(String::as_str), Some("bench-x-B-c"));
        let line: Value = serde_json::from_str(std::fs::read_to_string(&path).unwrap().lines().next().unwrap()).unwrap();
        assert!(line["ts"].as_f64().is_some_and(|ts| ts > 1.0e9), "{line}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn write_failures_are_counted() {
        let log = EventLog::open(Path::new("/dev/full")).unwrap();
        log.emit("recorded", "A__c", json!({}));
        log.emit("recorded", "B__c", json!({}));
        assert_eq!(log.lost(), 2);
    }

    #[test]
    fn closing_that_did_not_confirm_stays_unclosed_until_a_later_close() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let log = EventLog::open(&path).unwrap();
        log.emit("session_closed", "A__c", json!({"session": "s-a", "result": "kill_unconfirmed"}));
        log.emit("session_closed", "B__c", json!({"session": "s-b", "result": "failed: HTTP 500"}));
        log.emit("session_closed", "B__c", json!({"session": "s-b", "result": "closed", "phase": "resume"}));
        drop(log);
        let summary = read_events(&path).unwrap();
        assert_eq!(summary.unclosed, BTreeMap::from([("A__c".to_owned(), "s-a".to_owned())]));
    }

    #[test]
    fn lock_is_exclusive_while_alive_and_released_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let lock = RunLock::acquire(dir.path()).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("lock")).unwrap(), std::process::id().to_string());
        let error = RunLock::acquire(dir.path()).unwrap_err();
        assert!(error.contains("já está rodando"), "{error}");
        drop(lock);
        assert!(!dir.path().join("lock").exists());
        // Pid acima do teto do sistema, que não existe: trava velha de uma queda dura.
        std::fs::write(dir.path().join("lock"), "999999999").unwrap();
        let taken = RunLock::acquire(dir.path()).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("lock")).unwrap(), std::process::id().to_string());
        // A trava com o pid deste processo que ele não segura sobrou de uma tarefa que caiu (o servidor roda tudo num pid).
        std::mem::forget(taken);
        held().remove(&dir.path().join("lock"));
        let _again = RunLock::acquire(dir.path()).unwrap();
    }

    #[test]
    fn competitor_survives_the_snapshot() {
        let original = competitor();
        assert_eq!(competitor_from_snapshot(&competitor_snapshot(&original)), Some(original));
        assert_eq!(competitor_from_snapshot(&json!({"id": "x", "name": "X", "harness": "cursor", "model": "m"})), None);
    }

    #[test]
    fn record_has_the_contract_fields() {
        let record = Record::new("r", "A__c", "A", 1, &competitor(), "clean");
        let value = serde_json::to_value(&record).unwrap();
        for key in ["format", "run_id", "exec_id", "case", "category", "competitor", "repeat", "env", "env_left_on", "env_removed", "status",
            "invalid_reason", "score", "failed", "time", "tokens", "cost", "turns", "files_changed", "effective",
            "leak_suspects", "leak_scan", "instructions_check", "session", "account", "transcript", "base_sha", "reply_file", "grade_note"] {
            assert!(value.get(key).is_some(), "falta {key}: {value}");
        }
        assert_eq!(value["cost"]["usd"], Value::Null);
        assert_eq!(value["cost"]["null_reason"], "no_transcript");
        assert_eq!(value["time"], json!({"agent_s": null, "setup_s": null, "grade_s": null}));
    }
}
