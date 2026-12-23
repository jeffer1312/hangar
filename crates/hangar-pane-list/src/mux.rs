//! Listagem e identificação dos panes do multiplexador, com leitura direta conferida do psmux.
use std::ffi::OsString;
use std::time::Duration;

/// Falha que a descoberta contornou e que vai ao diário. `reason` é frase fixa do código e diz o
/// campo; `key` é o arquivo, o pid ou a sessão, nunca texto lido do disco.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadProblem {
    pub code: &'static str,
    pub key: String,
    pub reason: &'static str,
}

/// Uma chamada reúne os dados da sessão, o endereço do pane e o indicador de pane morto.
pub const LIST_PANES_FORMAT: &str = "#{session_name}\t#{pane_active}\t#{pane_pid}\t#{pane_current_path}\t#{pane_id}\t#{@cp_hidden}\t#{CP_PROVIDER}\t#{session_created}\t#{window_index}\t#{pane_index}\t#{pane_dead}";
const PROVIDERS: [&str; 7] = ["claude", "codex", "pi", "omp", "kimi", "antigravity", "opencode"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pane {
    pub session: String,
    pub active: bool,
    pub pid: Option<u32>,
    pub cwd: String,
    pub pane_id: String,
    pub hidden: bool,
    pub provider: Option<String>,
    pub session_created: Option<u64>,
    pub window_index: Option<u32>,
    pub pane_index: Option<u32>,
    pub dead: bool,
}

impl Pane {
    /// Endereço que mira este pane. O psmux numera `%N` por SESSÃO, e `-t %N` lá cai na sessão de
    /// quem chama (`tmux.py:alvo_de_pane`); `None` = sem alvo preciso, quem chama usa `=<sessão>:`.
    pub fn target(&self) -> Option<String> {
        if cfg!(windows) { self.psmux_target() } else { Some(self.pane_id.clone()) }
    }

    fn psmux_target(&self) -> Option<String> {
        Some(format!("={}:{}.{}", self.session, self.window_index?, self.pane_index?))
    }
}

/// O multiplexador não respondeu: a lista é desconhecida, não vazia.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MuxUnavailable { pub code: &'static str }

impl std::fmt::Display for MuxUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.code) }
}
impl std::error::Error for MuxUnavailable {}

struct ParsedLine<'a> {
    pane: Pane,
    fields: usize,
    raw_active: &'a str,
    raw_pid: &'a str,
    raw_hidden: &'a str,
    raw_provider: &'a str,
    raw_created: &'a str,
    raw_window: &'a str,
    raw_pane: &'a str,
    raw_dead: &'a str,
}

fn parse_lines(output: &str) -> (Vec<ParsedLine<'_>>, usize) {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut rows = Vec::new();
    let mut dropped = 0;
    for line in output.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 5 {
            dropped += usize::from(!line.trim().is_empty());
            continue;
        }
        // `pane_current_path` pode conter tab literal: acima de 11 colunas, ancora os 7 campos finais no fim.
        let (raw_cwd, pane_id, raw_hidden, raw_provider, raw_created, raw_window, raw_pane, raw_dead) = if parts.len() > 11 {
            let tail = parts.len() - 7;
            (
                std::borrow::Cow::Owned(parts[3..tail].join("\t")),
                parts[tail],
                parts[tail + 1],
                parts[tail + 2],
                parts[tail + 3],
                parts[tail + 4],
                parts[tail + 5],
                parts[tail + 6],
            )
        } else {
            let field = |i: usize| parts.get(i).copied().unwrap_or("");
            (
                std::borrow::Cow::Borrowed(parts[3]),
                parts[4],
                field(5),
                field(6),
                field(7),
                field(8),
                field(9),
                field(10),
            )
        };
        let pane = Pane {
            session: parts[0].to_string(),
            active: parts[1] == "1",
            pid: if digits(parts[2]) { parts[2].parse().ok() } else { None },
            cwd: live_cwd(&raw_cwd),
            pane_id: pane_id.to_string(),
            hidden: raw_hidden == "1",
            provider: PROVIDERS.contains(&raw_provider).then(|| raw_provider.to_string()),
            session_created: if digits(raw_created) { raw_created.parse().ok().filter(|n| *n > 0) } else { None },
            window_index: if digits(raw_window) { raw_window.parse().ok() } else { None },
            pane_index: if digits(raw_pane) { raw_pane.parse().ok() } else { None },
            dead: raw_dead == "1",
        };
        rows.push(ParsedLine {
            pane,
            fields: parts.len(),
            raw_active: parts[1],
            raw_pid: parts[2],
            raw_hidden,
            raw_provider,
            raw_created,
            raw_window,
            raw_pane,
            raw_dead,
        });
    }
    (rows, dropped)
}

/// Uma linha por pane, e quantas linhas não vazias ficaram de fora por terem menos de 5 campos
/// (cwd com `\n` parte o pane em dois). Os demais campos podem faltar (opção de usuário que o
/// multiplexador não interpola): faltando, a sessão aparece como sempre.
pub fn parse_list_panes(output: &str) -> (Vec<Pane>, usize) {
    let (rows, dropped) = parse_lines(output);
    (rows.into_iter().map(|row| row.pane).collect(), dropped)
}

/// Conferência estrutural entre a leitura direta e o CLI: tolera ordem de linhas, CRLF e campos
/// voláteis (`pane_active`, `pane_current_path`, `pane_dead`) que mudem em trânsito, mas exige os
/// mesmos panes, o mesmo número de colunas e nenhuma linha descartada ou variável sem expansão.
fn listings_match(direct: &str, cli: &str) -> bool {
    let (mut direct_rows, direct_dropped) = parse_lines(direct);
    let (mut cli_rows, cli_dropped) = parse_lines(cli);
    if direct_dropped > 0 || cli_dropped > 0 || direct_rows.is_empty() || direct_rows.len() != cli_rows.len() {
        return false;
    }
    fn sort_key<'a>(row: &'a ParsedLine<'_>) -> (&'a str, Option<u32>, Option<u32>, &'a str, Option<u32>, Option<u64>) {
        (
            row.pane.session.as_str(),
            row.pane.window_index,
            row.pane.pane_index,
            row.pane.pane_id.as_str(),
            row.pane.pid,
            row.pane.session_created,
        )
    }
    direct_rows.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    cli_rows.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    direct_rows.iter().zip(cli_rows.iter()).all(|(d, c)| {
        d.fields == c.fields
            && d.pane.session == c.pane.session
            && d.pane.pane_id == c.pane.pane_id
            && d.raw_pid == c.raw_pid
            && d.raw_hidden == c.raw_hidden
            && d.raw_provider == c.raw_provider
            && d.raw_created == c.raw_created
            && d.raw_window == c.raw_window
            && d.raw_pane == c.raw_pane
            && flag_compatible(d.raw_active, c.raw_active)
            && flag_compatible(d.raw_dead, c.raw_dead)
            && cwd_compatible(&d.pane.cwd, &c.pane.cwd)
    })
}

fn flag_compatible(direct: &str, cli: &str) -> bool {
    direct == cli || (matches!(direct, "0" | "1") && matches!(cli, "0" | "1"))
}

fn cwd_compatible(direct: &str, cli: &str) -> bool {
    direct == cli
        || (!direct.is_empty()
            && !cli.is_empty()
            && !direct.contains("#{")
            && !cli.contains("#{")
            && !direct.contains('\u{fffd}')
            && !cli.contains('\u{fffd}'))
}

/// Pasta apagada com o processo dentro: o Linux devolve o caminho com " (deleted)" no fim, e com
/// ele a pasta da conversa (`projects/<cwd>`) não é achada.
fn live_cwd(cwd: &str) -> String {
    match cwd.strip_suffix(" (deleted)") {
        Some(base) if !std::path::Path::new(cwd).exists() => base.to_string(),
        _ => cwd.to_string(),
    }
}

use hangar_core::terminal_process::mux_absence as is_absence;

pub struct Mux {
    program: OsString,
    timeout: Duration,
    direct: Option<Direct>,
    revalidate: Duration,
    stamp_check: Duration,
    direct_budget: Duration,
    version_budget: Duration,
    shared: SharedPanes,
}

/// Os panes que a lista acabou de ler, com a hora da leitura.
type SharedPanes = std::sync::Arc<std::sync::Mutex<Option<(std::time::Instant, std::sync::Arc<Vec<Pane>>)>>>;

/// A leitura é do programa, não do `Mux`: a lista e a vigia do Codex criam cada uma o seu.
fn shared_panes(program: &OsString) -> SharedPanes {
    static SHARED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<OsString, SharedPanes>>> =
        std::sync::LazyLock::new(Default::default);
    SHARED.lock().unwrap_or_else(|e| e.into_inner()).entry(program.clone()).or_default().clone()
}

/// A comparação com o CLI limita a leitura direta do psmux aos servidores conferidos.
struct Direct { dir: std::path::PathBuf, gate: std::sync::Arc<std::sync::Mutex<GateState>> }

/// O portão de uma pasta e o que ele já contou: quedas seguidas, para a espera, e o último motivo que foi ao
/// log e ao diário.
#[derive(Default)]
struct GateState { gate: Gate, strikes: u8, logged: Option<&'static str>, reported: Option<&'static str> }

type GateKey = (OsString, std::path::PathBuf);

/// Motivo de cada tentativa sem conferência, por pasta de dados: diagnóstico dos testes.
#[cfg(test)]
static MISSES: std::sync::Mutex<Vec<(std::path::PathBuf, &'static str)>> = std::sync::Mutex::new(Vec::new());
/// Uma entrada por leitura direta concluída, por pasta de dados: o que os testes contam.
#[cfg(test)]
static DIRECT_READS: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());
/// As quedas que foram ao diário, por pasta de dados.
#[cfg(test)]
static REPORTS: std::sync::Mutex<Vec<(std::path::PathBuf, DirectOff)>> = std::sync::Mutex::new(Vec::new());

/// A versão do programa como sai no diário: lista fechada, nunca o texto do `-V`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PsmuxVersion { BelowMin, MinOrNewer, Unreadable }

impl PsmuxVersion {
    pub fn as_str(self) -> &'static str {
        match self { Self::BelowMin => "below_min", Self::MinOrNewer => "min_or_newer", Self::Unreadable => "unreadable" }
    }

    /// `-V` sem resposta ou sem a versão do psmux é `Unreadable`; a causa da queda separa os dois.
    fn of(output: Option<&str>) -> Self {
        match output.and_then(hangar_psmux::version) {
            None => Self::Unreadable,
            Some(number) if number >= hangar_psmux::MIN_VERSION => Self::MinOrNewer,
            Some(_) => Self::BelowMin,
        }
    }
}

/// Classe fechada de divergência entre a listagem direta do psmux e a do CLI; nunca texto bruto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MismatchKind {
    CliFailed,
    EmptyServers,
    NonUtf8,
    Crlf,
    TrailingNewline,
    LineCount,
    Order,
    FieldDiff,
}

impl MismatchKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CliFailed => "cli_failed",
            Self::EmptyServers => "empty_servers",
            Self::NonUtf8 => "non_utf8",
            Self::Crlf => "crlf",
            Self::TrailingNewline => "trailing_newline",
            Self::LineCount => "line_count",
            Self::Order => "order",
            Self::FieldDiff => "field_diff",
        }
    }
}

/// Classifica por que a conferência da leitura direta contra o CLI falhou.
pub fn classify_mismatch(cli_ok: bool, servers_empty: bool, direct_text: &str, cli_stdout: &[u8]) -> MismatchKind {
    if !cli_ok { return MismatchKind::CliFailed; }
    if servers_empty { return MismatchKind::EmptyServers; }
    let Ok(cli_text) = std::str::from_utf8(cli_stdout) else { return MismatchKind::NonUtf8; };
    if direct_text != cli_text && direct_text.replace("\r\n", "\n") == cli_text.replace("\r\n", "\n") {
        return MismatchKind::Crlf;
    }
    if direct_text != cli_text && direct_text.trim_end_matches(['\r', '\n']) == cli_text.trim_end_matches(['\r', '\n']) {
        return MismatchKind::TrailingNewline;
    }
    let direct_lines: Vec<&str> = direct_text.lines().collect();
    let cli_lines: Vec<&str> = cli_text.lines().collect();
    if direct_lines.len() != cli_lines.len() {
        return MismatchKind::LineCount;
    }
    if direct_lines != cli_lines {
        let (mut sorted_direct, mut sorted_cli) = (direct_lines, cli_lines);
        sorted_direct.sort_unstable();
        sorted_cli.sort_unstable();
        if sorted_direct == sorted_cli {
            return MismatchKind::Order;
        }
    }
    MismatchKind::FieldDiff
}

/// A lista passou a ir pelo CLI: `cause` é o código `psmux_direct_*` da queda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirectOff { pub cause: &'static str, pub version: PsmuxVersion, pub mismatch: Option<MismatchKind> }

static DIRECT_OFF_HOOK: std::sync::OnceLock<fn(DirectOff) -> bool> = std::sync::OnceLock::new();

/// Quem grava cada queda no diário e diz se gravou; só o primeiro vale. Sem ele, ou sem gravar (telemetria
/// ainda sem aceite), a queda não conta como avisada e volta a ser avisada na próxima, para a da subida não
/// se perder antes de o servidor ligar o diário.
pub fn on_direct_off(hook: fn(DirectOff) -> bool) { let _ = DIRECT_OFF_HOOK.set(hook); }

/// Identidade do executável: outro caminho, tamanho ou data é outro programa, e só então o `-V` é lido de novo.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp { path: std::path::PathBuf, len: u64, modified: std::time::SystemTime }

fn stamp(program: &std::ffi::OsStr) -> Option<Stamp> {
    let env: Vec<(String, String)> = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
    let path = hangar_core::process::resolve_program(program.to_str()?, env.iter().map(|(k, v)| (k, v)))?;
    let meta = std::fs::metadata(&path).ok()?;
    Some(Stamp { path, len: meta.len(), modified: meta.modified().ok()? })
}

/// A versão lida de cada programa, com a identidade do executável na leitura. `-V` sem resposta não entra.
static VERSIONS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<OsString, (Stamp, PsmuxVersion)>>> =
    std::sync::LazyLock::new(Default::default);

/// A conferência é do programa e da pasta de dados, não do `Mux`: quem cria um por pedido a reaproveita.
type Gates = std::collections::HashMap<GateKey, std::sync::Arc<std::sync::Mutex<GateState>>>;
static GATES: std::sync::LazyLock<std::sync::Mutex<Gates>> = std::sync::LazyLock::new(Default::default);

fn shared_gate(program: &OsString, dir: &std::path::Path) -> std::sync::Arc<std::sync::Mutex<GateState>> {
    GATES.lock().unwrap_or_else(|e| e.into_inner()).entry((program.clone(), dir.to_path_buf())).or_default().clone()
}

/// A pasta do psmux cuja leitura direta de `program` está conferida agora para o servidor `base`. A
/// escrita da entrada só vai direto com isso: o servidor responde `OK` até a alvo errado, e só a
/// conferência da lista contra o CLI prova que aquele registro é o do programa.
pub fn verified_direct(program: &std::ffi::OsStr, base: &str) -> Option<std::path::PathBuf> {
    let gates: Vec<_> = GATES.lock().unwrap_or_else(|e| e.into_inner()).iter()
        .filter(|((p, _), _)| p.as_os_str() == program).map(|((_, dir), gate)| (dir.clone(), gate.clone())).collect();
    gates.into_iter().find(|(_, gate)| matches!(&gate.lock().unwrap_or_else(|e| e.into_inner()).gate,
        Gate::Verified { servers, at, .. } if at.elapsed() < REVALIDATE && servers.iter().any(|s| s.base == base)))
        .map(|(dir, _)| dir)
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn verify_for_test(program: &str, dir: &std::path::Path, servers: Vec<hangar_psmux::Server>) {
    let now = std::time::Instant::now();
    shared_gate(&program.into(), dir).lock().unwrap().gate = Gate::Verified {
        servers,
        stamp: None,
        checked_at: now,
        at: now,
    };
}

#[derive(Clone, Debug, Default)]
enum Gate {
    /// Versão do programa ainda não conferida.
    #[default]
    Unchecked,
    /// Comparações que não bateram (ou leituras que falharam) desde a última conferência.
    Trying(u8),
    /// Vale para estes servidores e este executável até `REVALIDATE` depois de `at`.
    Verified {
        servers: Vec<hangar_psmux::Server>,
        stamp: Option<Stamp>,
        checked_at: std::time::Instant,
        at: std::time::Instant,
    },
    /// Versão fora da lista: confere o executável de novo após `STAMP_CHECK`. `-V` sem resposta ou
    /// tentativas esgotadas (`backoff`): tenta de novo após a espera de `BACKOFF`.
    Off { at: std::time::Instant, backoff: bool },
}

/// Conferência periódica contra o CLI quando executável e servidores continuam iguais.
const REVALIDATE: Duration = Duration::from_secs(300);

/// Intervalo da conferência leve do executável (sem abrir processo) e base da espera após queda.
const STAMP_CHECK: Duration = Duration::from_secs(30);

/// Espera depois de cada queda seguida, em múltiplos de `STAMP_CHECK` (30 s, 1 min, 5 min e daí 30 min):
/// a resposta não muda sozinha, e cada tentativa abre o CLI e o servidor de novo.
const BACKOFF: [u32; 4] = [1, 2, 10, 60];

/// Reserva tempo para o CLI mesmo quando o servidor direto demora sob carga.
const DIRECT_BUDGET: Duration = Duration::from_millis(500);
/// Orçamento da sonda única de `-V` por binário: evita `psmux_direct_version_unread` no boot frio
/// do Windows sem pesar no caminho quente (o resultado fica em cache por identidade do executável).
const VERSION_BUDGET: Duration = Duration::from_secs(2);
const DIRECT_TRIES: u8 = 3;

enum DirectRead { Served(String), Compare(hangar_psmux::Listing, Option<Stamp>), Skip }

impl Direct {
    fn state(&self) -> std::sync::MutexGuard<'_, GateState> { self.gate.lock().unwrap_or_else(|e| e.into_inner()) }
    fn gate(&self) -> Gate { self.state().gate.clone() }
    fn set(&self, gate: Gate) { self.state().gate = gate; }
    /// Conferido: zera a espera, e a próxima queda volta a ser avisada.
    fn verified(&self, servers: Vec<hangar_psmux::Server>, stamp: Option<Stamp>) {
        let now = std::time::Instant::now();
        *self.state() = GateState {
            gate: Gate::Verified { servers, stamp, checked_at: now, at: now },
            ..GateState::default()
        };
    }
    /// Uma tentativa sem conferência; a terceira seguida desliga o direto até a espera vencer.
    fn missed(&self, code: &'static str) {
        self.missed_with(code, None);
    }
    fn missed_with(&self, code: &'static str, mismatch: Option<MismatchKind>) {
        #[cfg(test)]
        MISSES.lock().unwrap().push((self.dir.clone(), code));
        let tries = match self.gate() { Gate::Trying(n) => n + 1, _ => 1 };
        if tries < DIRECT_TRIES { self.set(Gate::Trying(tries)); return; }
        self.off(code, PsmuxVersion::MinOrNewer, None, mismatch, true);
    }
    /// Desliga o direto. O diário recebe a queda só quando o motivo muda, não a cada nova tentativa.
    fn off(&self, code: &'static str, version: PsmuxVersion, seen: Option<&str>, mismatch: Option<MismatchKind>, backoff: bool) {
        // O motivo fica reservado já sob a trava: duas leituras que caem juntas no mesmo servidor avisam uma vez só.
        let (new, before) = {
            let mut state = self.state();
            state.gate = Gate::Off { at: std::time::Instant::now(), backoff };
            if backoff { state.strikes = state.strikes.saturating_add(1); }
            let before = state.reported.replace(code);
            (state.logged.replace(code) != Some(code), (before != Some(code)).then_some(before))
        };
        // A versão recusada é reconferida a cada `STAMP_CHECK` sem abrir nada: só o motivo novo vai ao log.
        if (new || backoff) && hangar_core::warn_limit::allow(None, code) {
            let seen = seen.map(|v| v.split_whitespace().collect::<Vec<_>>().join(" "));
            if let Some(kind) = mismatch {
                let cause = hangar_core::warn_cause::WarnCause::new(kind.as_str());
                tracing::warn!(code, cause = &cause as &dyn std::error::Error, version = version.as_str(), ?seen,
                    "psmux: leitura direta desligada; a lista segue pelo CLI");
            } else {
                tracing::warn!(code, version = version.as_str(), ?seen, "psmux: leitura direta desligada; a lista segue pelo CLI");
            }
        }
        if let Some(before) = before && !self.report(DirectOff { cause: code, version, mismatch }) {
            let mut state = self.state();
            if state.reported == Some(code) { state.reported = before; }
        }
    }
    fn report(&self, off: DirectOff) -> bool {
        #[cfg(test)]
        REPORTS.lock().unwrap().push((self.dir.clone(), off));
        cfg!(test) || DIRECT_OFF_HOOK.get().is_some_and(|hook| hook(off))
    }
}

impl Default for Mux {
    fn default() -> Self { Self::with_program("tmux", Duration::from_secs(5)) }
}

impl Mux {
    pub fn with_program(program: impl Into<OsString>, timeout: Duration) -> Self {
        let dir = if cfg!(windows) { hangar_psmux::data_dir(|name| std::env::var_os(name)) } else { None };
        match dir {
            Some(dir) => Self::with_direct(program, timeout, dir),
            None => {
                let program = program.into();
                Self {
                    shared: shared_panes(&program),
                    program,
                    timeout,
                    direct: None,
                    revalidate: REVALIDATE,
                    stamp_check: STAMP_CHECK,
                    direct_budget: DIRECT_BUDGET,
                    version_budget: VERSION_BUDGET,
                }
            }
        }
    }

    /// A lista publica os panes que acabou de ler, para outro leitor do mesmo multiplexador não abrir o
    /// programa de novo logo em seguida. `at` é de antes da leitura: o que ela mostra pode ser dali.
    pub fn share(&self, at: std::time::Instant, panes: std::sync::Arc<Vec<Pane>>) {
        *self.shared.lock().unwrap_or_else(|e| e.into_inner()) = Some((at, panes));
    }

    /// Os panes publicados há menos de `max_age`. Servem para dizer que uma sessão está viva; o que falta
    /// neles não prova ausência (linha descartada, sessão que nasceu depois).
    pub fn shared(&self, max_age: Duration) -> Option<std::sync::Arc<Vec<Pane>>> {
        let shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        shared.as_ref().filter(|(at, _)| at.elapsed() < max_age).map(|(_, panes)| panes.clone())
    }

    /// Como `with_program`, lendo os servidores do psmux em `dir` direto quando o portão aceitar.
    pub fn with_direct(program: impl Into<OsString>, timeout: Duration, dir: std::path::PathBuf) -> Self {
        let program = program.into();
        let gate = shared_gate(&program, &dir);
        Self {
            shared: shared_panes(&program),
            program,
            timeout,
            direct: Some(Direct { dir, gate }),
            revalidate: REVALIDATE,
            stamp_check: STAMP_CHECK,
            direct_budget: DIRECT_BUDGET,
            version_budget: VERSION_BUDGET,
        }
    }

    /// Valor de uma variável no ambiente da sessão (`show-environment`); ausente ou erro = `None`.
    pub async fn session_env(&self, session: &str, var: &str) -> Option<String> {
        // O psmux não aceita o `=` de casamento exato nesse comando.
        let target = if cfg!(windows) { session.to_owned() } else { format!("={session}") };
        let mut command = hangar_core::terminal_process::child_command(&self.program);
        command.args(["show-environment", "-t", &target, var]).stdin(std::process::Stdio::null()).kill_on_drop(true);
        let out = tokio::time::timeout(self.timeout, command.output()).await.ok()?.ok()?;
        if !out.status.success() { return None; }
        let prefix = format!("{var}=");
        String::from_utf8_lossy(&out.stdout).lines().find_map(|line| line.trim().strip_prefix(prefix.as_str()).map(str::to_owned))
    }

    /// `tmux -V` (o psmux responde ao mesmo); `None` sem programa, no prazo estourado ou na recusa.
    pub async fn version(&self) -> Option<String> {
        self.version_until(tokio::time::Instant::now() + self.timeout).await
    }

    async fn version_until(&self, deadline: tokio::time::Instant) -> Option<String> {
        // O `timeout_at` sonda o futuro antes do prazo: vencido, o processo nem começa.
        if tokio::time::Instant::now() >= deadline { return None; }
        let mut command = hangar_core::terminal_process::child_command(&self.program);
        command.arg("-V").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true);
        let out = tokio::time::timeout_at(deadline, command.output()).await.ok()?.ok()?;
        if !out.status.success() { return None; }
        Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|v| !v.is_empty())
    }

    pub async fn list_panes(&self) -> Result<Vec<Pane>, MuxUnavailable> {
        self.list_panes_checked().await.map(|(panes, _)| panes)
    }

    /// Os panes e, se linhas do `list-panes` ficaram de fora, o problema para o diário: a sessão
    /// delas some da lista enquanto a lista em si responde.
    pub async fn list_panes_checked(&self) -> Result<(Vec<Pane>, Option<ReadProblem>), MuxUnavailable> {
        // Um prazo só para a leitura direta e o CLI que a confere ou substitui.
        let deadline = tokio::time::Instant::now() + self.timeout;
        let mut unverified = None;
        if let Some(direct) = &self.direct {
            match self.read_direct(direct, deadline).await {
                // Resposta autenticada que não vira pane inteiro volta ao CLI, nunca vira lista parcial.
                DirectRead::Served(text) => match panes_of(&text) {
                    Ok((panes, None)) => return Ok((panes, None)),
                    _ => direct.missed("psmux_direct_unparsed"),
                },
                DirectRead::Compare(listing, current_stamp) => unverified = Some((listing, current_stamp)),
                DirectRead::Skip => {}
            }
        }
        if tokio::time::Instant::now() >= deadline { return Err(unavailable("mux_timeout", None, None)); }
        let mut command = hangar_core::terminal_process::child_command(&self.program);
        command.args(["list-panes", "-a", "-F", LIST_PANES_FORMAT])
            .stdin(std::process::Stdio::null()).kill_on_drop(true);
        let out = match tokio::time::timeout_at(deadline, command.output()).await {
            Err(_) => return Err(unavailable("mux_timeout", None, None)),
            // Sem o programa não há sessão de terminal nenhuma; quem só pergunta por nome lê assim.
            Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => return Err(unavailable("mux_missing", Some(&error), None)),
            Ok(Err(error)) => return Err(unavailable("mux_spawn_failed", Some(&error), None)),
            Ok(Ok(out)) => out,
        };
        let cli_stdout = out.status.success().then(|| String::from_utf8_lossy(&out.stdout));
        if let (Some(direct), Some((listing, current_stamp))) = (&self.direct, unverified) {
            // Conferido estruturalmente e só para estes servidores: outro `-L` ou outra pasta não bate.
            if let Some(cli_text) = cli_stdout.as_deref()
                && !listing.servers.is_empty()
                && listings_match(&listing.text, cli_text)
            {
                direct.verified(listing.servers, current_stamp);
            } else {
                let mismatch = classify_mismatch(out.status.success(), listing.servers.is_empty(), &listing.text, &out.stdout);
                #[cfg(test)]
                MISSES.lock().unwrap().push((direct.dir.clone(), Box::leak(format!("cli {:?} {:?} x direto {:?}",
                    out.status.code(), String::from_utf8_lossy(&out.stdout), listing.text).into_boxed_str())));
                direct.missed_with("psmux_direct_mismatch", Some(mismatch));
            }
        }
        if let Some(cli_text) = cli_stdout {
            return panes_of(&cli_text);
        }
        // O Python lia qualquer recusa como "zero sessões"; só a ausência conhecida vira vazio.
        if out.status.code() == Some(1) && is_absence(&String::from_utf8_lossy(&out.stderr)) {
            Ok((Vec::new(), None))
        } else {
            Err(unavailable("mux_refused", None, out.status.code()))
        }
    }

    pub fn revalidating(mut self, every: Duration) -> Self { self.revalidate = every; self }

    #[cfg(test)]
    fn stamp_check(mut self, every: Duration) -> Self { self.stamp_check = every; self }

    #[cfg(test)]
    fn direct_budget(mut self, budget: Duration) -> Self { self.direct_budget = budget; self }

    #[cfg(test)]
    fn version_budget(mut self, budget: Duration) -> Self { self.version_budget = budget; self }

    /// Publica como se a leitura tivesse começado há `age`.
    #[cfg(test)]
    fn share_aged(&self, age: Duration, panes: std::sync::Arc<Vec<Pane>>) {
        self.share(std::time::Instant::now().checked_sub(age).unwrap(), panes);
    }

    /// Estado do portão e motivos das falhas desta pasta, para a mensagem de um teste que falhou.
    #[cfg(test)]
    fn why(&self) -> String {
        let Some(direct) = &self.direct else { return "sem leitura direta".into() };
        let misses: Vec<_> = MISSES.lock().unwrap().iter().filter(|(d, _)| *d == direct.dir).map(|(_, c)| *c).collect();
        format!("portão {:?}, falhas {misses:?}", direct.gate())
    }

    /// A versão do programa, relida só quando o executável muda. Sem a identidade do arquivo, lê sempre.
    /// Devolve também se o `-V` respondeu (só a resposta vai ao cache) e a identidade atual do binário.
    async fn version_band(&self, deadline: tokio::time::Instant) -> (PsmuxVersion, Option<String>, bool, Option<Stamp>) {
        let current_stamp = stamp(&self.program);
        if let Some(stamp) = &current_stamp
            && let Some((seen, band)) = VERSIONS.lock().unwrap_or_else(|e| e.into_inner()).get(&self.program)
            && seen == stamp { return (*band, None, true, current_stamp); }
        // Sonda única por binário: tem orçamento próprio para sobreviver ao boot frio do Windows sem
        // tomar mais da metade do prazo do `list-panes`.
        let now = tokio::time::Instant::now();
        let probe = now + version_window(deadline.saturating_duration_since(now), self.version_budget);
        let version = self.version_until(probe).await;
        let band = PsmuxVersion::of(version.as_deref());
        if let Some(stamp) = current_stamp.clone().filter(|_| version.is_some()) {
            VERSIONS.lock().unwrap_or_else(|e| e.into_inner()).insert(self.program.clone(), (stamp, band));
        }
        let answered = version.is_some();
        (band, version, answered, current_stamp)
    }

    async fn read_direct(&self, direct: &Direct, deadline: tokio::time::Instant) -> DirectRead {
        let (mut gate, strikes) = { let state = direct.state(); (state.gate.clone(), state.strikes) };
        let mut current_stamp = None;
        let mut probe_tries = None;
        match &gate {
            Gate::Off { at, backoff } => {
                if at.elapsed() < off_wait(self.revalidate.min(self.stamp_check), strikes, *backoff) { return DirectRead::Skip; }
                gate = Gate::Unchecked;
            }
            Gate::Verified { at, .. } if at.elapsed() >= self.revalidate => gate = Gate::Unchecked,
            Gate::Verified { stamp: seen_stamp, checked_at, .. } => {
                if checked_at.elapsed() >= self.stamp_check {
                    let now_stamp = stamp(&self.program);
                    if seen_stamp.is_none() || now_stamp != *seen_stamp {
                        gate = Gate::Unchecked;
                    } else {
                        let mut state = direct.state();
                        if let Gate::Verified { checked_at, .. } = &mut state.gate {
                            *checked_at = std::time::Instant::now();
                        }
                        current_stamp = now_stamp;
                    }
                } else {
                    current_stamp = seen_stamp.clone();
                }
            }
            Gate::Trying(tries) => {
                // Só reaproveita a versão aprovada se o executável continuar sendo o mesmo do cache.
                let now_stamp = stamp(&self.program);
                let approved = now_stamp.as_ref().is_some_and(|s| {
                    VERSIONS.lock().unwrap_or_else(|e| e.into_inner())
                        .get(&self.program)
                        .is_some_and(|(seen, band)| seen == s && *band == PsmuxVersion::MinOrNewer)
                });
                if approved {
                    current_stamp = now_stamp;
                } else {
                    // Sem identidade de arquivo, resonda `-V` preservando a conta de tentativas para o backoff agir.
                    if now_stamp.is_none() { probe_tries = Some(*tries); }
                    gate = Gate::Unchecked;
                }
            }
            Gate::Unchecked => {}
        }
        if matches!(gate, Gate::Unchecked) {
            let (band, seen, answered, resolved_stamp) = self.version_band(deadline).await;
            current_stamp = resolved_stamp;
            match band {
                PsmuxVersion::MinOrNewer => {
                    gate = Gate::Trying(probe_tries.unwrap_or(0));
                    direct.set(gate.clone());
                }
                // Sem resposta pode ser a máquina carregada: tenta de novo com a espera. Versão lida só muda com o executável,
                // e a resposta sem a versão do psmux também.
                PsmuxVersion::Unreadable if !answered => { direct.off("psmux_direct_version_unread", band, None, None, true); return DirectRead::Skip; }
                _ => { direct.off("psmux_direct_version", band, seen.as_deref(), None, false); return DirectRead::Skip; }
            }
        }
        let (until, wait) = direct_window(tokio::time::Instant::now(), deadline, self.direct_budget);
        let dir = direct.dir.clone();
        let read = tokio::time::timeout_at(wait,
            tokio::task::spawn_blocking(move || hangar_psmux::list_panes(&dir, LIST_PANES_FORMAT, until))).await;
        let code = match read {
            // Sem servidor no registro, a ausência (ou o registro sujo) é resposta do CLI.
            Ok(Ok(Ok(listing))) if listing.servers.is_empty() => return DirectRead::Skip,
            Ok(Ok(Ok(listing))) => {
                #[cfg(test)]
                DIRECT_READS.lock().unwrap().push(direct.dir.clone());
                return match gate {
                    Gate::Verified { servers, .. } if servers == listing.servers => DirectRead::Served(listing.text),
                    _ => DirectRead::Compare(listing, current_stamp),
                };
            }
            Ok(Ok(Err(failure))) => failure.code,
            Ok(Err(_)) => "psmux_direct_panicked",
            Err(_) => "psmux_direct_timeout",
        };
        if hangar_core::warn_limit::allow(None, code) {
            tracing::warn!(code, "psmux: leitura direta falhou; o pedido segue pelo CLI");
        }
        direct.missed(code);
        DirectRead::Skip
    }
}

/// Quanto o portão desligado espera antes de tentar de novo, depois da queda número `strikes`.
fn off_wait(every: Duration, strikes: u8, backoff: bool) -> Duration {
    if !backoff { return every; }
    every.saturating_mul(BACKOFF[usize::from(strikes.max(1) - 1).min(BACKOFF.len() - 1)])
}

/// Até quando a leitura direta pode ir (metade do que falta, no máximo `budget`) e até quando
/// esperar por ela: um pouco depois, para o erro do próprio cliente chegar, nunca além do prazo geral.
fn direct_window(now: tokio::time::Instant, deadline: tokio::time::Instant, budget: Duration) -> (std::time::Instant, tokio::time::Instant) {
    let (until, wait) = window(deadline.saturating_duration_since(now), budget);
    ((now + until).into_std(), now + wait)
}

/// `direct_window` contado a partir de agora, com `left` até o prazo geral.
fn window(left: Duration, budget: Duration) -> (Duration, Duration) {
    let until = budget.min(left / 2);
    (until, (until + Duration::from_millis(50)).min(left))
}

/// Orçamento da sonda `-V`: no máximo `budget`, sem consumir mais da metade do prazo restante do CLI.
fn version_window(left: Duration, budget: Duration) -> Duration {
    budget.min(left / 2)
}

/// Saída do `list-panes`, do CLI ou da leitura direta conferida estruturalmente.
fn panes_of(stdout: &str) -> Result<(Vec<Pane>, Option<ReadProblem>), MuxUnavailable> {
    let (panes, dropped) = parse_list_panes(stdout);
    if panes.is_empty() && !stdout.trim().is_empty() {
        return Err(unavailable("mux_unparsed", None, None));
    }
    let problem = if dropped > 0 && hangar_core::warn_limit::allow(Some("list-panes"), "mux_unparsed") {
        let problem = ReadProblem { code: "mux_unparsed", key: "list-panes".to_owned(),
            reason: "linha do list-panes com menos de 5 campos; sessão fora da lista" };
        tracing::warn!(code = problem.code, key = problem.key, reason = problem.reason, "list: descoberta contornou uma falha");
        Some(problem)
    } else { None };
    Ok((panes, problem))
}

/// Só código, tipo de erro e retorno: o stderr pode repetir o argv.
fn unavailable(code: &'static str, error: Option<&std::io::Error>, exit: Option<i32>) -> MuxUnavailable {
    if hangar_core::warn_limit::allow(None, code) {
        tracing::warn!(code, io_kind = ?error.map(|e| e.kind()), os_error = ?error.and_then(|e| e.raw_os_error()),
            exit = ?exit, "list-panes sem resposta");
    }
    MuxUnavailable { code }
}

#[cfg(test)]
mod tests;
