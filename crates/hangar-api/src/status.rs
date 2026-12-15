//! Retrato da tela Status (`GET /api/status` e cada evento `status` do SSE), lido pelo servidor,
//! pelo app nativo e pelo `packages/core`. Horários em RFC 3339 UTC, memória e disco em bytes, CPU
//! em porcentagem de um núcleo (100 = um núcleo cheio, como o `sysinfo`), salvo a da máquina
//! (`HostBlock.cpu_pct`) e a das faixas (`Share`, `BandPoint`), em porcentagem da máquina. Bloco ou campo ausente é
//! "sem fonte": o cliente esconde ou mostra "—", nunca um zero inventado.
use serde::{Deserialize, Serialize};

/// Raiz do retrato. Só `generated_at` e `attention` são obrigatórios: servidor que ainda não lê um
/// bloco simplesmente não o manda.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatusSnapshot {
    pub generated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exits: Option<ExitsBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machines: Option<Vec<Machine>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<SessionsBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slow: Option<SlowBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<HostBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<OutsideBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leftovers: Option<LeftoversBlock>,
    /// Memória e CPU da máquina nas três faixas: Hangar, agentes e o resto do PC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pc: Option<PcBlock>,
    #[serde(default)]
    pub attention: Vec<Attention>,
}

/// Ponto de série, em ordem de tempo. A unidade de `v` é a do campo que guarda a série.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub ts: String,
    pub v: f64,
}

/// O processo `hangar-server` desta máquina.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServerBlock {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub pid: u32,
    pub started_at: String,
    pub rss_bytes: u64,
    /// A CPU só tem valor a partir da segunda amostra.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_pct: Option<f64>,
    /// Última hora, um ponto por minuto; `v` em bytes.
    #[serde(default)]
    pub rss_series: Vec<Point>,
    /// Última hora, um ponto por minuto; `v` em porcentagem.
    #[serde(default)]
    pub cpu_series: Vec<Point>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_avg_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_avg_pct: Option<f64>,
}

/// Paradas do servidor nos últimos 7 dias.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExitsBlock {
    #[serde(default)]
    pub items: Vec<Exit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitKind {
    Crash,
    Update,
    Requested,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Exit {
    pub ts: String,
    pub kind: ExitKind,
    /// Código da causa; o texto sai da chave `status_exit_cause_<cause>` no cliente.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default)]
    pub error_lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UpdateBlock {
    pub channel: String,
    pub installed: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_result: Option<UpdateResult>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UpdateResult {
    pub ts: String,
    pub ok: bool,
    /// Passo em que falhou; ausente quando deu certo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineState {
    Ok,
    Down,
    Unknown,
}

/// Uma máquina do `peers.json`, com o app nativo que bate presença nela.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub this_machine: bool,
    pub state: MachineState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub down_since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
    #[serde(default)]
    pub outdated: bool,
    /// Respondeu pelo endereço da rede local, não pelo Tailscale.
    #[serde(default)]
    pub lan: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppReport>,
}

/// O que o app nativo informou na última presença.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppReport {
    pub version: String,
    pub rss_bytes: u64,
    pub cpu_pct: f64,
    pub platform: String,
    pub host: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionsBlock {
    pub open: u32,
    /// Chave = provider (`claude`, `codex`, `pi`, `omp`, `kimi`, `antigravity`).
    #[serde(default)]
    pub by_provider: Vec<Usage>,
    /// Chave = grupo de processo (`claude`, `codex_app_server`, `pi_omp_kimi` com o `agy`, `cano`, `tmux`).
    #[serde(default)]
    pub by_process: Vec<Usage>,
    #[serde(default)]
    pub dead: Vec<DeadSession>,
    #[serde(default)]
    pub asleep: u32,
    #[serde(default)]
    pub queued: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_queued_secs: Option<u64>,
    /// Uma por sessão aberta, na ordem da lista; ausente = servidor antigo, vazia = nenhuma sessão.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<SessionUse>>,
}

/// Consumo de uma sessão; a CPU em porcentagem de um núcleo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionUse {
    pub name: String,
    pub provider: String,
    pub headless: bool,
    pub asleep: bool,
    /// O mesmo da linha da lista (`working`, `idle`, `awaiting_input`, …).
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_pct: Option<f64>,
    /// Criação original da sessão, pelo `SessionSpec`; ausente sem spec.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// Até 20 pontos (5 min), mais antigo primeiro.
    #[serde(default)]
    pub cpu_series: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub key: String,
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_pct: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeadSession {
    pub name: String,
    /// Mesmo código da linha `dead` da lista (`terminal_out_of_memory`, `terminal_died`, …).
    pub cause: String,
}

/// Lentidão e erros das últimas 24 h, tirados do diário de uso.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlowBlock {
    /// 24 faixas de uma hora, a última é a hora corrente.
    #[serde(default)]
    pub hours: Vec<HourBucket>,
    #[serde(default)]
    pub top_routes: Vec<RouteStat>,
    #[serde(default)]
    pub watchdog: Vec<WatchdogEvent>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HourBucket {
    pub hour_start: String,
    pub slow: u32,
    pub errors: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteStat {
    /// Método e caminho em forma de modelo (`POST /api/sessions/{name}/input`).
    pub route: String,
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worst_ms: Option<u64>,
    pub last_code: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogKind {
    Late,
    Withheld,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WatchdogEvent {
    pub ts: String,
    pub kind: WatchdogKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
}

/// Memória, disco e carga desta máquina.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HostBlock {
    pub mem_total: u64,
    pub mem_available: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    /// Ausente no Windows, que não tem carga média.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<[f64; 3]>,
    pub cpus: u32,
    pub disk_home: DiskUse,
    /// Ausente quando o temporário não é um disco próprio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_tmp: Option<DiskUse>,
    pub dir_hangar: DirSize,
    pub dir_build_cache: DirSize,
    /// Máquina inteira, 0–100; ausente na primeira leitura.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_pct: Option<f64>,
}

/// As três faixas. CPU das faixas em porcentagem da máquina (0–100); a das partes, de um núcleo. CPU e
/// pontos de série saem com uma casa decimal. Na versão leve (`?light=1`, quem não mostra a tela),
/// `cpu_history` e o `cpu_series` de cada parte vêm vazios; o das sessões fica.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PcBlock {
    pub hangar: Share,
    pub agents: Share,
    pub rest: Share,
    /// Chave `server`, `app`, `cano`, `tmux` ou `helpers` (o que o Hangar abriu fora das sessões: o
    /// Chromium ou WebView2 do app, o que o servidor e as reservas lançaram); parte sem fonte não sai.
    #[serde(default)]
    pub hangar_parts: Vec<Part>,
    /// Até 3 programas de fora do Hangar, somados por nome de executável.
    #[serde(default)]
    pub rest_top: Vec<NamedUse>,
    /// Até 240 pontos (1 h), mais antigo primeiro.
    #[serde(default)]
    pub cpu_history: Vec<BandPoint>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Share {
    pub rss_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_pct: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub key: String,
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_pct: Option<f64>,
    #[serde(default)]
    pub cpu_series: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NamedUse {
    pub name: String,
    pub rss_bytes: u64,
}

/// CPU de cada faixa numa rodada, em porcentagem da máquina.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BandPoint {
    pub ts: String,
    pub hangar: f64,
    pub agents: f64,
    pub rest: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskUse {
    pub used: u64,
    pub total: u64,
}

/// Tamanho de pasta custa caro: `computing` diz que a conta está em andamento, e `bytes` é o último
/// valor conhecido (ausente se nunca terminou).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirSize {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(default)]
    pub computing: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutsideBlock {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<ConnectState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funnel: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyring_locked: Option<bool>,
}

/// `enabled`: a supervisão ligada pela pessoa; `running`: os dois filhos de pé.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectState {
    pub enabled: bool,
    pub running: bool,
    /// Último erro do supervisor (porta ocupada, subida que falhou, filho que cai); só com a máquina ligada ao Connect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Passo da ligação, o mesmo de `GET /api/connect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<ConnectStage>,
}

/// Passo da ligação ao Connect. Lista fechada: o cliente traduz o nome por tabela própria.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectStep {
    SigningIn,
    Registering,
    DownloadingCaddy,
    TunnelLogin,
    StartingSite,
    Certificate,
    CheckingOutside,
    Ready,
    Failed,
    /// Só na leitura: passo de um servidor mais novo não derruba o resto do estado.
    #[serde(other)]
    Unknown,
}

impl ConnectStep {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SigningIn => "signing_in",
            Self::Registering => "registering",
            Self::DownloadingCaddy => "downloading_caddy",
            Self::TunnelLogin => "tunnel_login",
            Self::StartingSite => "starting_site",
            Self::Certificate => "certificate",
            Self::CheckingOutside => "checking_outside",
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
}

/// `done_bytes`/`total_bytes` só no download do Caddy; `code` e `at` (o último passo atingido) só em `failed`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectStage {
    pub step: ConnectStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<ConnectStep>,
}

impl ConnectStage {
    /// Passo sem número nem código. `Failed` vai por `failed`, e o download com bytes por `downloading`.
    pub fn at(step: ConnectStep) -> Self {
        Self { step, done_bytes: None, total_bytes: None, code: None, at: None }
    }

    pub fn downloading(done: u64, total: Option<u64>) -> Self {
        Self { done_bytes: Some(done), total_bytes: total, ..Self::at(ConnectStep::DownloadingCaddy) }
    }

    pub fn failed(code: impl Into<String>) -> Self {
        Self { code: Some(code.into()), ..Self::at(ConnectStep::Failed) }
    }
}

/// Processos que sobraram sem dono.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LeftoversBlock {
    /// Nomes das sessões do multiplexador sem sessão do Hangar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux_orphans: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cano_orphans: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Bad,
    Warn,
}

/// Bloco da tela para onde o ponto de atenção leva.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionTarget {
    Server,
    Exits,
    Machines,
    Sessions,
    Slow,
    Host,
    Outside,
}

/// O texto é montado no cliente pela chave `status_attention_<code>` com `args`; nunca vem pronto,
/// para sair no idioma do aparelho.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Attention {
    pub severity: Severity,
    pub code: String,
    pub target: AttentionTarget,
    #[serde(default)]
    pub args: Vec<String>,
}
