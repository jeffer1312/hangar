//! Eventos e dimensões do pacote. Toda dimensão é enum daqui, bool, `Code` conferido contra uma lista
//! ou versão de release: `DimValue` não tem construtor a partir de texto, então nada livre sai.
use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::wire::is_name;

mod catalog;
pub use catalog::{API_ROUTES, SERVER_CODES, WARN_CODES, WARN_MODULES};

macro_rules! named_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self { $($name::$variant => $wire),+ }
            }

            /// O nome no fio de volta ao valor.
            pub fn parse(value: &str) -> Option<$name> {
                $name::ALL.iter().copied().find(|known| known.as_str() == value)
            }
        }
    };
}

macro_rules! dim_enum {
    ($(#[$meta:meta])* $name:ident { $($body:tt)+ }) => {
        named_enum!($(#[$meta])* $name { $($body)+ });

        impl From<$name> for DimValue {
            fn from(value: $name) -> Self { DimValue(Cow::Borrowed(value.as_str())) }
        }
    };
}

named_enum!(Event {
    AppVisibleMinutes => "app_visible_minutes",
    MessageSent => "message_sent",
    TurnFinished => "turn_finished",
    TurnTokens => "turn_tokens",
    SessionOpened => "session_opened",
    FeatureUsed => "feature_used",
    McpTool => "mcp_tool",
    VoiceCall => "voice_call",
    Dictation => "dictation",
    SessionOpenFailed => "session_open_failed",
    SendFailed => "send_failed",
    ClientFatal => "client_fatal",
    UpdateFinished => "update_finished",
    UpdateStep => "update_step",
    UpdateFailedCode => "update_failed_code",
    Peers => "peers",
    ClientRoute => "client_route",
    ServerStartup => "server_startup",
    ServerWarn => "server_warn",
    UpdateCheck => "update_check",
    ChatOpen => "chat_open",
    SessionPlaced => "session_placed",
    LogDropped => "log_dropped",
    Settings => "settings",
    DiaryDropped => "diary_dropped",
    SessionReady => "session_ready",
    SessionFirstSend => "session_first_send",
    FirstReply => "first_reply",
    AppReady => "app_ready",
    SessionOpenStep => "session_open_step",
    SendAck => "send_ack",
    ServerStartupStep => "server_startup_step",
    LinkReturn => "link_return",
    MachineMove => "machine_move",
    ConnectLink => "connect_link",
    MemoryUse => "memory_use",
    ListReturn => "list_return",
    AppMemory => "app_memory",
});

named_enum!(
    /// Nível de uma linha de log que vai no pacote.
    LogLevel { Warn => "warn", Error => "error" }
);

/// Valor de uma dimensão; só nasce dos tipos deste módulo.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DimValue(Cow<'static, str>);

impl DimValue {
    pub const OTHER: DimValue = DimValue(Cow::Borrowed("other"));

    /// Versão de release: três ou quatro segmentos numéricos; outra forma vira `other`.
    pub fn version(value: &str) -> DimValue {
        let parts = value.split('.');
        let numeric = parts.clone().all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
        if is_name(value) && numeric && (3..=4).contains(&parts.count()) {
            DimValue(Cow::Owned(value.to_owned()))
        } else {
            DimValue::OTHER
        }
    }

    /// Id de passo de `docs/atualizacoes/` (`AAAA-MM-DD-nome`, minúsculas, números e hífen): o nome de um arquivo do
    /// pacote, que a versão que conta pode não conhecer; outra forma vira `other`.
    pub fn step_id(value: &str) -> DimValue {
        let (Some(date), Some(name)) = (value.get(..11), value.get(11..)) else { return DimValue::OTHER };
        let date_ok = date.bytes().enumerate().all(|(i, b)| if matches!(i, 4 | 7 | 10) { b == b'-' } else { b.is_ascii_digit() });
        // 53 depois da data: o id inteiro cabe nos 64 de `is_name`.
        let name_ok = !name.is_empty() && name.len() <= 53 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if date_ok && name_ok && is_name(value) { DimValue(Cow::Owned(value.to_owned())) } else { DimValue::OTHER }
    }

    pub fn as_str(&self) -> &str { &self.0 }
}

impl From<bool> for DimValue {
    fn from(value: bool) -> Self { DimValue(Cow::Borrowed(if value { "true" } else { "false" })) }
}

impl From<Code> for DimValue {
    fn from(code: Code) -> Self { DimValue(Cow::Borrowed(code.0)) }
}

/// Dimensões de um contador, por chave.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dims(BTreeMap<&'static str, DimValue>);

impl Dims {
    pub fn new() -> Dims { Dims::default() }

    pub fn with(mut self, key: &'static str, value: impl Into<DimValue>) -> Dims {
        debug_assert!(is_name(key), "chave de dimensão fora do formato: {key}");
        self.0.insert(key, value.into());
        self
    }

    pub fn into_wire(self) -> BTreeMap<String, String> {
        self.0.into_iter().map(|(key, value)| (key.to_owned(), value.0.into_owned())).collect()
    }
}

/// Código conferido contra uma lista conhecida; o que não está nela sai `other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Code(&'static str);

impl Code {
    pub const OTHER: Code = Code("other");
    pub const ENGINE: Code = Code("engine");

    /// Código que já é texto fixo do binário (nunca texto de fora); fora do formato do receptor vira `other`.
    pub const fn fixed(code: &'static str) -> Code {
        if is_name(code) { Code(code) } else { Code::OTHER }
    }

    /// Item da lista fora do formato do receptor também vira `other`: ele recusaria o pacote inteiro.
    pub fn known(value: &str, list: &[&'static str]) -> Code {
        list.iter().copied().find(|known| *known == value && is_name(known)).map_or(Code::OTHER, Code)
    }

    pub const fn as_str(self) -> &'static str { self.0 }
}

dim_enum!(Provider {
    Claude => "claude", Codex => "codex", Pi => "pi", Omp => "omp", Kimi => "kimi",
    Antigravity => "antigravity", OpenCode => "opencode", Other => "other",
});

dim_enum!(Surface { Terminal => "terminal", Headless => "headless" });

dim_enum!(
    /// Ação de agente na memória do `memory_use`; a importação do dono não sai.
    MemoryAction { Search => "search", Read => "read", Save => "save", Forget => "forget", Recall => "recall", Brief => "brief" }
);

dim_enum!(MemoryResult { Hit => "hit", Empty => "empty" });

dim_enum!(MemoryLayer { Project => "projeto", Personal => "pessoal", Knowledge => "conhecimento" });

dim_enum!(
    /// Faixa do total do dia de uma combinação do `memory_use`: o número exato nunca sai.
    MemoryBand { Lt10 => "lt10", Lt100 => "lt100", Lt1k => "lt1k", Ge1k => "ge1k" }
);

impl MemoryBand {
    /// `None` para zero: combinação sem uso não vira linha.
    pub fn of(total: u64) -> Option<MemoryBand> {
        Some(match total {
            0 => return None,
            1..10 => MemoryBand::Lt10,
            10..100 => MemoryBand::Lt100,
            100..1_000 => MemoryBand::Lt1k,
            _ => MemoryBand::Ge1k,
        })
    }
}

dim_enum!(
    /// Quem mandou o evento; `Server` só no retrato de preferências do próprio servidor.
    ClientKind { Ios => "ios", Android => "android", Pwa => "pwa", Native => "native", Server => "server", Other => "other" }
);

dim_enum!(
    /// Dimensão antiga inferida pelo prefixo do texto, mantida para leitores antigos.
    SenderOrigin { Person => "person", Session => "session" }
);

dim_enum!(
    /// Autoria do envio aceito. `Unknown` só vale para operações autorizadas a contar.
    MessageSource { Person => "person", Hangar => "hangar", Agent => "agent", Unknown => "unknown" }
);

dim_enum!(
    /// Quem pediu a sessão: a pessoa pela tela, um agente (`creator`), a restauração depois de reboot ou uma tarefa agendada.
    OpenedBy { Person => "person", Agent => "agent", Restore => "restore", Scheduled => "scheduled", Other => "other" }
);

dim_enum!(UpdateStepName {
    Download => "download", Swap => "swap", Steps => "steps", Restart => "restart", Other => "other",
});

impl UpdateStepName {
    /// A etapa com o nome que o `estado.json` da atualização grava.
    pub fn from_stage(stage: &str) -> UpdateStepName {
        match stage {
            "baixar" => UpdateStepName::Download,
            "trocar" => UpdateStepName::Swap,
            "passos" => UpdateStepName::Steps,
            "reiniciar" => UpdateStepName::Restart,
            _ => UpdateStepName::Other,
        }
    }
}

dim_enum!(UpdateOrigin { Manual => "manual", Auto => "auto", Other => "other" });

dim_enum!(
    /// Onde a abertura com `machine: "auto"` ficou: nesta máquina, em outra, ou recusada (Ask, máquina fora, clone).
    PlacementOutcome { Here => "here", Elsewhere => "elsewhere", Refused => "refused" }
);

/// O `code` de cada `ReasonCode` do `hangar-placement`; motivo novo sai `other` até entrar aqui.
pub const PLACEMENT_REASONS: &[&str] = &[
    "same_folder", "unpublished", "plain_dir", "project_rule", "local_within_limits", "least_loaded", "no_candidate", "not_balanced",
];

/// As telas do app do celular pelo arquivo de rota do Expo Router (`mobile/app`), sem os segmentos dinâmicos (`[name]`)
/// e de grupo; `index` é a pasta, a raiz é `home` e antes do primeiro quadro é `startup`.
pub const MOBILE_SCREENS: &[&str] = &[
    "archive", "assistant", "assistant-start", "config", "config.advanced", "config.aparencia", "config.api-keys", "config.assistant", "config.attachments", "config.atualizacoes",
    "config.bench", "config.beta", "config.cofre", "config.company", "config.contas", "config.convidados", "config.geral", "config.group", "config.harnesses", "config.heavy-commands", "config.integrations",
    "config.jev", "config.limit-switch", "config.manual", "config.maquina", "config.maquinas", "config.memoria", "config.memoria-call", "config.memoria-note", "config.memoria-place", "config.memoria-team-access",
    "config.memoria-calls", "config.memoria-folders", "config.memoria-habits", "config.memoria-how", "config.memoria-machines", "config.memoria-outside", "config.memoria-project", "config.memoria-run", "config.memoria-search", "config.memoria-writer",
    "config.memoria.ajustes", "config.memoria.gasto", "config.memoria.projetos", "config.memoria.sonho", "config.notifications",
    "config.orchestration", "config.orchestration-history", "config.outside-apps", "config.placement", "config.plugin", "config.plugins", "config.project-folders",
    "config.resource-catalog", "config.scheduled-tasks", "config.sessions", "config.shared-config", "config.shortcuts",
    "config.sobre", "config.status", "config.sync", "config.usage-log", "config.voice", "config.webhooks", "config.whatsapp",
    "config.worktrees", "connect", "connect-login", "convite", "costs", "costs.comparar", "costs.gastos", "costs.quem", "costs.semana", "create", "help", "home", "importar", "install", "login",
    "night", "night-history", "night-list", "night-report", "reviews",
    "reviews.detail", "row-layout", "s", "s.account", "s.activity", "s.ask", "s.attachments", "s.bastao", "s.codex-limits",
    "s.files", "s.git", "s.loop", "s.machine-move", "s.orchestration", "s.orchestration-team", "s.page", "s.pair", "s.port", "s.share",
    "s.terminal", "s.work-review", "search", "search-point", "share-to", "slack.callback", "startup", "stats", "tours", "update-confirm", "whats-new",
];

/// A tela do celular pela rota que o app grava na queda (`/s/[server]/[name]/activity` → `s.activity`).
pub fn mobile_screen(route: &str) -> Code {
    let parts: Vec<&str> = route.split('/').filter(|part| !part.is_empty() && !part.starts_with('[') && !part.starts_with('(')).collect();
    let name = if parts.is_empty() { "home".to_owned() } else { parts.join(".") };
    Code::known(&name, MOBILE_SCREENS)
}

/// Como a chamada de voz acabou: sem falha (`stopped`), o aparelho ou o motor que sumiu, ou o código da falha que a encerrou.
pub const VOICE_ENDS: &[&str] = &[
    "stopped", "device_gone", "engine_gone", "microphone", "speaker", "app_server", "realtime", "account_without_voice", "network", "timeout",
    "audio_stopped", "closed", "audio_lost", "google_open", "google_closed",
];

/// Como o passo da atualização que falhou saiu: prazo estourado, código 1, outro código, ou rodou sem deixar a prova.
pub const STEP_EXITS: &[&str] = &["timeout", "code_1", "code_other", "proof_missing"];

/// Como terminou a devolução da resposta de uma filha ligada ao pai (`link_return`).
pub const LINK_RETURNS: &[&str] = &[
    "delivered", "maybe_delivered", "notice_rate_limited", "notice_no_answer", "notice_unchecked", "turn_unknown", "too_old",
    "api_error", "no_transcript", "history_failed", "refused", "unreachable",
];

dim_enum!(
    /// Como andou uma mudança de sessão para outra máquina (`machine_move`), contada em A.
    MoveResult {
        Requested => "requested", Completed => "completed", Refused => "refused", Failed => "failed", Undone => "undone",
        BackHere => "back_here",
    }
);

/// Etapa em que a mudança falhou: as fases de A e as etapas de B que voltam no erro dele.
pub const MOVE_STAGES: &[&str] = &[
    "checking", "waiting_idle", "parked", "packed", "sent", "opening", "restoring", "recovery", "target",
    "package", "clone", "name", "git", "files", "resolve", "conversation", "open", "envelope", "queue",
];
/// Como a conversa foi: inteira (`native`) ou só o resumo (`summary`).
pub const MOVE_CONVERSATIONS: &[&str] = &["native", "summary"];
/// Códigos da mudança fora do `machine_move_*` de `SERVER_CODES`.
const MOVE_CODES: &[&str] = &["session_transfer_busy", "session_transfer_gate_unavailable"];

/// O código de recusa ou falha da mudança; fora das listas sai `other`.
pub fn move_code(code: &str) -> Code {
    let listed = Code::known(code, SERVER_CODES);
    if listed == Code::OTHER { Code::known(code, MOVE_CODES) } else { listed }
}

dim_enum!(PeerKind {
    Lan => "lan", Tailscale => "tailscale", Connect => "connect", Public => "public", Disabled => "disabled",
});

dim_enum!(
    /// Etapa da abertura, na ordem em que acontece. `agent_up`: o servidor ligou no agente (Codex com terminal: o
    /// app-server do pane foi adotado); `ready_wait`: do fim do lançamento (ou do `agent_up`) até a sessão aceitar mensagem.
    OpenStep {
        Account => "account", Worktree => "worktree", Validate => "validate", TrustFolder => "trust_folder",
        PrepareCommand => "prepare_command", CreateTerminal => "create_terminal", ClearPrevious => "clear_previous",
        AgentUp => "agent_up", ReadyWait => "ready_wait", Other => "other",
    }
);

impl OpenStep {
    /// A etapa com o nome que o diário da abertura (`sessao.criar_etapa`) grava.
    pub fn from_diary(step: &str) -> OpenStep {
        match step {
            "validar" => OpenStep::Validate,
            "confiar_pasta" => OpenStep::TrustFolder,
            "preparar_comando" => OpenStep::PrepareCommand,
            "criar_terminal" => OpenStep::CreateTerminal,
            "limpar_estado_anterior" => OpenStep::ClearPrevious,
            _ => OpenStep::Other,
        }
    }
}

dim_enum!(
    /// Etapa da subida do servidor; cada uma conta do nascimento do processo até ela terminar.
    StartupStep {
        Listen => "listen", UpdateSteps => "update_steps", Harness => "harness", PrepareSessions => "prepare_sessions",
        Restore => "restore",
    }
);

/// Até onde a ligação ao Connect chegou (`connect_link`): `ready` é o site conferido de fora; os outros, o passo em que parou.
pub const CONNECT_LINK_STEPS: &[&str] = &[
    "signing_in", "registering", "downloading_caddy", "tunnel_login", "starting_site", "certificate", "checking_outside", "ready",
];

/// Caminho que o app usou para chegar ao servidor (`client_route`, `chat_open`, `app_ready`).
pub const CLIENT_ROUTES: &[&str] = &["principal", "rede_local", "tailscale", "connect"];
/// Esforço do pedido de abertura, como o spec grava.
pub const EFFORTS: &[&str] = &["default", "none", "minimal", "low", "medium", "high", "xhigh", "max"];
/// A conversa aberta já estava guardada no aparelho (`warm`) ou veio inteira do servidor (`cold`).
pub const CACHE: &[&str] = &["cold", "warm"];
/// Serviço de transcrição pelo `kind` da configuração; a chave Groq antiga sem lista sai `groq`.
pub const DICTATION_PROVIDERS: &[&str] = &["openai", "groq", "elevenlabs", "whisper_cpp"];

/// Itens do histórico carregado ao abrir a conversa.
pub fn history_band(n: u64) -> Code {
    Code::fixed(match n { 0 => "0", 1..50 => "lt50", 50..200 => "lt200", 200..500 => "lt500", _ => "ge500" })
}

/// Duração do áudio do ditado; `unknown` quando o formato não diz (lida do cabeçalho de WAV e MP4/M4A).
pub fn audio_band(duration: Option<std::time::Duration>) -> Code {
    let Some(secs) = duration.map(|d| d.as_secs()) else { return Code::fixed("unknown") };
    Code::fixed(match secs { 0..5 => "lt5s", 5..15 => "lt15s", 15..30 => "lt30s", 30..60 => "lt1m", 60..120 => "lt2m", _ => "ge2m" })
}

/// Catálogo de modelos, por família e versão; id fora dele sai pela família, e família desconhecida sai `other`.
/// `default`: a sessão não escolheu modelo; `unavailable`: a resposta não disse qual usou.
pub const MODELS: &[&str] = &[
    "default", "best", "opusplan", "opus", "sonnet", "haiku", "fable",
    "opus-4", "opus-4-1", "opus-4-5", "opus-4-6", "opus-4-7", "opus-5", "opus-5-1", "opus-5-5",
    "sonnet-4", "sonnet-4-5", "sonnet-4-6", "sonnet-5", "sonnet-5-5", "haiku-4-5", "haiku-5", "haiku-5-5",
    "fable-5", "fable-5-1", "fable-5-2",
    "gpt", "gpt-oss", "gpt-5.5", "gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna", "gpt-6-sol", "gpt-6-astra", "gpt-6-luna",
    "gpt-6.1-sol", "gpt-6.1-astra", "gpt-6.1-luna", "gpt-6.2-sol", "gpt-6.2-astra", "gpt-6.2-luna",
    "kimi", "kimi-k3", "kimi-for-coding",
    "gemini", "gemini-4-neon", "gemini-4-hydrogen", "gemini-4-argon", "gemini-4-carbon", "gemini-3.8-flash",
    "gemini-pro-orchestrator", "gemini-flash-worker",
    "deepseek", "qwen", "glm", "engine", "unavailable", "other",
];
const CLAUDE_FAMILIES: &[&str] = &["opus", "sonnet", "haiku", "fable"];
const AGY_EFFORT_SUFFIXES: &[&str] = &["-minimal", "-low", "-medium", "-high", "-xhigh", "-max"];

/// Modelo pelo catálogo `MODELS`, igual para todo agente: o Pi e o omp rodam modelos de qualquer provedor, e o
/// Antigravity roda Claude. Motor de `engines.json` sai só `engine`: o nome dele é escolha da pessoa. O prefixo do
/// provedor (`kimi-code/k3`), a janela (`opus[1m]`), a data e o esforço do fim (`gemini-4-neon-high`) caem.
pub fn model(value: &str, engine: bool) -> Code {
    if engine {
        return Code::ENGINE;
    }
    let lower = value.trim().to_ascii_lowercase();
    let id = lower.rsplit('/').next().unwrap_or_default();
    let id = id.split_once('[').map_or(id, |(base, _)| base);
    if id.is_empty() {
        return Code::fixed("default");
    }
    let listed = Code::known(id, MODELS);
    if listed != Code::OTHER {
        return listed;
    }
    // Versão fora do catálogo sai pela família, nunca por uma versão parecida (`opus-4-8` não vira `opus-4`).
    let version_or = |candidate: String, family: &str| match Code::known(&candidate, MODELS) {
        Code::OTHER => Code::known(family, MODELS),
        known => known,
    };
    let parts: Vec<&str> = id.split(|c: char| !c.is_ascii_alphanumeric() && c != '.').filter(|p| !p.is_empty()).collect();
    // Versão curta (`5`, `5.5`); a data do fim (`20250805`) não é versão.
    let version = |part: &str| part.len() <= 4 && part.bytes().all(|b| b.is_ascii_digit() || b == b'.') && part.bytes().any(|b| b.is_ascii_digit());
    if let Some(at) = parts.iter().position(|p| CLAUDE_FAMILIES.contains(p)) {
        let family = parts[at];
        // O OpenRouter escreve `claude-sonnet-4.5` onde a Anthropic escreve `claude-sonnet-4-5`.
        let numbers: Vec<&str> = parts[at + 1..].iter().take_while(|p| version(p)).flat_map(|p| p.split('.')).filter(|n| !n.is_empty()).take(2).collect();
        if numbers.is_empty() { Code::known(family, MODELS) } else { version_or(format!("{family}-{}", numbers.join("-")), family) }
    } else if let Some(rest) = id.strip_prefix("gpt-") {
        if rest.starts_with("oss") {
            Code::fixed("gpt-oss")
        } else {
            let mut pieces = rest.split('-');
            let number = pieces.next().unwrap_or_default();
            // Variante fora do catálogo (`gpt-5.5-codex`) fica com a versão, que é a mesma.
            let base = version_or(format!("gpt-{number}"), "gpt");
            match pieces.next() {
                Some(variant) => match Code::known(&format!("gpt-{number}-{variant}"), MODELS) { Code::OTHER => base, known => known },
                None => base,
            }
        }
    } else if id.starts_with("kimi-for-coding") {
        Code::fixed("kimi-for-coding")
    } else if let Some(rest) = id.strip_prefix("kimi-").unwrap_or(id).strip_prefix('k') && rest.starts_with(|c: char| c.is_ascii_digit()) {
        let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        version_or(format!("kimi-k{number}"), "kimi")
    } else if id.starts_with("kimi") {
        Code::fixed("kimi")
    } else if let Some(rest) = id.strip_prefix("gemini-") {
        let rest = AGY_EFFORT_SUFFIXES.iter().find_map(|suffix| rest.strip_suffix(suffix)).unwrap_or(rest);
        if rest.starts_with("pro-orchestrator") {
            Code::fixed("gemini-pro-orchestrator")
        } else if rest.starts_with("flash-worker") {
            Code::fixed("gemini-flash-worker")
        } else {
            // O rodapé do terminal escreve `3-8` onde o id tem `3.8`.
            let pieces: Vec<&str> = rest.split('-').collect();
            let numbers: Vec<&str> = pieces.iter().take_while(|p| version(p)).copied().collect();
            let variant = pieces.get(numbers.len()).copied().unwrap_or_default();
            version_or(format!("gemini-{}-{variant}", numbers.join(".")), "gemini")
        }
    } else {
        ["deepseek", "qwen", "glm"].into_iter().find(|family| id.starts_with(family)).map_or(Code::OTHER, Code::fixed)
    }
}

/// O que a resposta não informou: tokens ausentes, permissão de agente sem modo, leitura que falhou.
pub const UNAVAILABLE: Code = Code("unavailable");

/// Modelo lido da sessão ou da resposta: motor continua `engine` mesmo sem id, e id ausente é `unavailable`
/// (`default` diria que ninguém escolheu).
pub fn model_read(value: Option<&str>, engine: bool) -> Code {
    match value {
        Some(id) => model(id, engine),
        None if engine => Code::ENGINE,
        None => UNAVAILABLE,
    }
}
/// Esforço que a resposta usou, como cada agente grava (o `thinkingLevel` do Pi tem `off`); `default`: o do agente.
pub const TURN_EFFORTS: &[&str] = &["default", "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra", "off", "unavailable"];
/// Modo rápido: o `speed` do Claude (`standard`, `fast`) e o nível de serviço do Codex (`default` sai `standard`).
pub const TIERS: &[&str] = &["standard", "fast", "priority", "ultrafast", "flex", "unavailable"];
/// Modo de permissão da resposta: os nomes do `session_opened` e o sandbox do Codex.
pub const PERMISSIONS: &[&str] = &[
    "default", "accept_edits", "plan", "bypass_permissions", "dont_ask", "auto", "manual", "yolo", "full_access",
    "ask_for_approval", "approve_for_me", "workspace_write", "read_only", "unavailable",
];
const FLAGS: &[&str] = &["true", "false", "unavailable"];

dim_enum!(
    /// Como a resposta acabou; `unavailable` quando o transcript não foi lido.
    TurnOutcome { Completed => "completed", Failed => "failed", Interrupted => "interrupted", Unavailable => "unavailable" }
);

fn read_or_unavailable(value: Option<&str>, list: &[&'static str]) -> Code {
    value.map_or(UNAVAILABLE, |value| Code::known(&value.trim().to_ascii_lowercase(), list))
}

pub fn turn_effort(value: Option<&str>) -> Code { read_or_unavailable(value, TURN_EFFORTS) }

pub fn tier(value: Option<&str>) -> Code {
    read_or_unavailable(value.map(str::trim).map(|tier| if tier.eq_ignore_ascii_case("default") { "standard" } else { tier }), TIERS)
}

/// O modo cru de cada agente (`acceptEdits` do Claude, `danger-full-access` do Codex, `yolo` do Kimi) no nome do fio.
pub fn permission(value: Option<&str>) -> Code {
    let Some(value) = value else { return UNAVAILABLE };
    let name = match value {
        "acceptEdits" => "accept_edits",
        "bypassPermissions" => "bypass_permissions",
        "dontAsk" => "dont_ask",
        "danger-full-access" => "full_access",
        "workspace-write" => "workspace_write",
        "read-only" => "read_only",
        other => other,
    };
    Code::known(name, PERMISSIONS)
}

pub fn flag(value: Option<bool>) -> Code { Code::known(value.map_or("unavailable", |on| if on { "true" } else { "false" }), FLAGS) }

/// Duração da resposta além das faixas de tempo, que param em 30 s.
pub fn turn_length(took: std::time::Duration) -> Code {
    Code::fixed(match took.as_secs() {
        0..30 => "lt30s", 30..60 => "lt1m", 60..120 => "lt2m", 120..300 => "lt5m", 300..600 => "lt10m", 600..1800 => "lt30m",
        1800..3600 => "lt1h", _ => "ge1h",
    })
}

/// Tokens de um tipo na resposta; ausente é `unavailable`, nunca zero.
pub fn token_band(value: Option<u64>) -> Code {
    let Some(n) = value else { return UNAVAILABLE };
    Code::fixed(match n {
        0 => "0", 1..1_000 => "lt1k", 1_000..10_000 => "lt10k", 10_000..100_000 => "lt100k", 100_000..1_000_000 => "lt1m",
        1_000_000..10_000_000 => "lt10m", _ => "ge10m",
    })
}

const ON_OFF: &[&str] = &["on", "off"];

/// Onde cada peça da linha da sessão está, no editor das linhas do PC (`row_layout` do app nativo) e do celular
/// (`row_list_*`: a lista de sessões, com as mesmas linhas).
const ROW_SIDEBAR_SLOTS: &[&str] = &["line1", "line2", "line3", "line4", "line5", "hidden"];
const ROW_TAB_SLOTS: &[&str] = &["main", "below", "plate", "hidden"];
const ROW_MARK: &[&str] = &["large", "small", "none"];
const ROW_STATE: &[&str] = &["auto", "badge", "end", "text"];
const ROW_HEIGHT: &[&str] = &["fit", "same"];
const GROUP_LINES: &[&str] = &["tree", "strip", "none"];

/// As preferências do retrato diário (`Event::Settings`) e os valores de cada uma. Os clientes já mandam
/// nestes nomes; valor livre (nome de fonte, cor, modelo) não tem nome aqui e sai `other`.
pub const SETTINGS: &[(&str, &[&str])] = &[
    ("theme", &["auto", "light", "dark", "desktop"]),
    ("panels", &["attached", "floating"]),
    ("window_layout", &["sheet", "divided"]),
    ("palette", &["classic", "neutral"]),
    ("background", &["plain", "texture", "aurora", "image", "desktop"]),
    ("background_effect", &["none", "dither", "ascii", "halftone", "scanlines"]),
    ("wallpaper", &["window", "glass"]),
    ("surface_material", &["glass", "opaque"]),
    ("reading", &["auto", "none", "text", "sheet"]),
    ("font", &["system", "mono", "custom"]),
    ("code_font", &["jetbrains_mono", "system", "custom"]),
    // Comparado ao tamanho de fábrica do cliente: menor, igual ou maior.
    ("text_size", &["small", "normal", "large"]),
    ("tool_look", &["classic", "chips", "tree", "terminal", "claude_desktop", "steps"]),
    ("thinking_tools", &["none", "search", "all"]),
    ("thinking_collapsed", ON_OFF),
    ("task_list", ON_OFF),
    ("table_chart", ON_OFF),
    ("ask_highlight", &["accent", "amber"]),
    ("answer_buttons", &["subtle", "prominent"]),
    ("delivery", &["queue", "direct", "jev", "conversation"]),
    ("hands_free", ON_OFF),
    ("compact_style", ON_OFF),
    ("navigation", &["tabs", "bottom_tabs", "conversations", "sidebar"]),
    ("sidebar_compact", ON_OFF),
    ("sidebar_height", &["full", "content"]),
    ("sidebar_group", &["none", "project", "machine"]),
    ("session_order", &["auto", "manual"]),
    ("tabs_full", ON_OFF),
    ("tab_width", &["classic", "auto", "custom"]),
    ("music_player", &["card", "strip", "hidden"]),
    ("list_group", &["none", "server", "project"]),
    ("list_organize", &["sessions", "conversations"]),
    ("home_screen", &["sessions", "new_conversation"]),
    ("tablet_bar", &["left", "bottom", "top"]),
    ("language", &["system", "pt", "en"]),
    ("tips", ON_OFF),
    ("tour", &["done", "skipped", "none"]),
    ("conversation_beta", ON_OFF),
    ("code_mode", ON_OFF),
    ("default_provider", &["claude", "codex", "pi", "omp", "kimi", "antigravity", "opencode"]),
    ("default_effort", &["unset", "off", "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"]),
    ("auto_report", &["on", "off", "unanswered"]),
    ("dictation_org", &["none", "harness", "external_api"]),
    ("dictation_provider", &["openai", "groq", "elevenlabs", "whisper_cpp", "none"]),
    ("connect", ON_OFF),
    ("computer_use", ON_OFF),
    ("whatsapp", &["installed", "no"]),
    ("jev", &["configured", "no"]),
    ("row_layout", &["default", "custom"]),
    ("row_sidebar_lines", &["base", "plus_one", "plus_two"]),
    ("row_sidebar_mark", ROW_MARK),
    ("row_sidebar_state", ROW_STATE),
    ("row_sidebar_ring", ON_OFF),
    ("row_sidebar_height", ROW_HEIGHT),
    ("row_sidebar_group_lines", GROUP_LINES),
    ("row_conversations_lines", &["base", "plus_one", "plus_two"]),
    ("row_conversations_mark", ROW_MARK),
    ("row_conversations_state", ROW_STATE),
    ("row_conversations_ring", ON_OFF),
    ("row_conversations_height", ROW_HEIGHT),
    ("row_conversations_group_lines", GROUP_LINES),
    ("row_tabs_mark", ROW_MARK),
    ("row_tabs_state", ROW_STATE),
    ("row_tabs_ring", ON_OFF),
    ("row_tabs_height", ROW_HEIGHT),
    ("row_sidebar_number", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_no_terminal", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_badges", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_group", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_review", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_questions", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_orphan", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_engine", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_sync", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_diff", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_context", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_model", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_plan", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_loop", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_limit", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_dirty", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_working_time", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_children", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_ports", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_cost", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_waiting", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_queue", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_account", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_time", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_summary", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_machine", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_folder", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_branch", ROW_SIDEBAR_SLOTS),
    ("row_sidebar_repo", ROW_SIDEBAR_SLOTS),
    ("row_conversations_number", ROW_SIDEBAR_SLOTS),
    ("row_conversations_no_terminal", ROW_SIDEBAR_SLOTS),
    ("row_conversations_badges", ROW_SIDEBAR_SLOTS),
    ("row_conversations_group", ROW_SIDEBAR_SLOTS),
    ("row_conversations_review", ROW_SIDEBAR_SLOTS),
    ("row_conversations_questions", ROW_SIDEBAR_SLOTS),
    ("row_conversations_orphan", ROW_SIDEBAR_SLOTS),
    ("row_conversations_engine", ROW_SIDEBAR_SLOTS),
    ("row_conversations_sync", ROW_SIDEBAR_SLOTS),
    ("row_conversations_diff", ROW_SIDEBAR_SLOTS),
    ("row_conversations_context", ROW_SIDEBAR_SLOTS),
    ("row_conversations_model", ROW_SIDEBAR_SLOTS),
    ("row_conversations_plan", ROW_SIDEBAR_SLOTS),
    ("row_conversations_loop", ROW_SIDEBAR_SLOTS),
    ("row_conversations_limit", ROW_SIDEBAR_SLOTS),
    ("row_conversations_dirty", ROW_SIDEBAR_SLOTS),
    ("row_conversations_working_time", ROW_SIDEBAR_SLOTS),
    ("row_conversations_children", ROW_SIDEBAR_SLOTS),
    ("row_conversations_ports", ROW_SIDEBAR_SLOTS),
    ("row_conversations_cost", ROW_SIDEBAR_SLOTS),
    ("row_conversations_waiting", ROW_SIDEBAR_SLOTS),
    ("row_conversations_queue", ROW_SIDEBAR_SLOTS),
    ("row_conversations_account", ROW_SIDEBAR_SLOTS),
    ("row_conversations_time", ROW_SIDEBAR_SLOTS),
    ("row_conversations_summary", ROW_SIDEBAR_SLOTS),
    ("row_conversations_machine", ROW_SIDEBAR_SLOTS),
    ("row_conversations_folder", ROW_SIDEBAR_SLOTS),
    ("row_conversations_branch", ROW_SIDEBAR_SLOTS),
    ("row_conversations_repo", ROW_SIDEBAR_SLOTS),
    ("row_tabs_number", ROW_TAB_SLOTS),
    ("row_tabs_no_terminal", ROW_TAB_SLOTS),
    ("row_tabs_badges", ROW_TAB_SLOTS),
    ("row_tabs_group", ROW_TAB_SLOTS),
    ("row_tabs_review", ROW_TAB_SLOTS),
    ("row_tabs_questions", ROW_TAB_SLOTS),
    ("row_tabs_orphan", ROW_TAB_SLOTS),
    ("row_tabs_engine", ROW_TAB_SLOTS),
    ("row_tabs_sync", ROW_TAB_SLOTS),
    ("row_tabs_diff", ROW_TAB_SLOTS),
    ("row_tabs_context", ROW_TAB_SLOTS),
    ("row_tabs_model", ROW_TAB_SLOTS),
    ("row_tabs_plan", ROW_TAB_SLOTS),
    ("row_tabs_loop", ROW_TAB_SLOTS),
    ("row_tabs_limit", ROW_TAB_SLOTS),
    ("row_tabs_dirty", ROW_TAB_SLOTS),
    ("row_tabs_working_time", ROW_TAB_SLOTS),
    ("row_tabs_children", ROW_TAB_SLOTS),
    ("row_tabs_ports", ROW_TAB_SLOTS),
    ("row_tabs_cost", ROW_TAB_SLOTS),
    ("row_tabs_waiting", ROW_TAB_SLOTS),
    ("row_tabs_queue", ROW_TAB_SLOTS),
    ("row_tabs_account", ROW_TAB_SLOTS),
    ("row_tabs_time", ROW_TAB_SLOTS),
    ("row_tabs_summary", ROW_TAB_SLOTS),
    ("row_tabs_machine", ROW_TAB_SLOTS),
    ("row_tabs_folder", ROW_TAB_SLOTS),
    ("row_tabs_branch", ROW_TAB_SLOTS),
    ("row_tabs_repo", ROW_TAB_SLOTS),
    ("row_list_lines", &["three", "four", "five"]),
    ("row_list_mark", ROW_MARK),
    ("row_list_state", ROW_STATE),
    ("row_list_ring", ON_OFF),
    ("row_list_height", ROW_HEIGHT),
    ("row_list_group_lines", GROUP_LINES),
    ("row_list_no_terminal", ROW_SIDEBAR_SLOTS),
    ("row_list_badges", ROW_SIDEBAR_SLOTS),
    ("row_list_group", ROW_SIDEBAR_SLOTS),
    ("row_list_review", ROW_SIDEBAR_SLOTS),
    ("row_list_questions", ROW_SIDEBAR_SLOTS),
    ("row_list_orphan", ROW_SIDEBAR_SLOTS),
    ("row_list_engine", ROW_SIDEBAR_SLOTS),
    ("row_list_sync", ROW_SIDEBAR_SLOTS),
    ("row_list_diff", ROW_SIDEBAR_SLOTS),
    ("row_list_context", ROW_SIDEBAR_SLOTS),
    ("row_list_model", ROW_SIDEBAR_SLOTS),
    ("row_list_plan", ROW_SIDEBAR_SLOTS),
    ("row_list_loop", ROW_SIDEBAR_SLOTS),
    ("row_list_limit", ROW_SIDEBAR_SLOTS),
    ("row_list_dirty", ROW_SIDEBAR_SLOTS),
    ("row_list_working_time", ROW_SIDEBAR_SLOTS),
    ("row_list_children", ROW_SIDEBAR_SLOTS),
    ("row_list_ports", ROW_SIDEBAR_SLOTS),
    ("row_list_cost", ROW_SIDEBAR_SLOTS),
    ("row_list_waiting", ROW_SIDEBAR_SLOTS),
    ("row_list_queue", ROW_SIDEBAR_SLOTS),
    ("row_list_account", ROW_SIDEBAR_SLOTS),
    ("row_list_time", ROW_SIDEBAR_SLOTS),
    ("row_list_summary", ROW_SIDEBAR_SLOTS),
    ("row_list_machine", ROW_SIDEBAR_SLOTS),
    ("row_list_folder", ROW_SIDEBAR_SLOTS),
    ("row_list_branch", ROW_SIDEBAR_SLOTS),
    ("row_list_repo", ROW_SIDEBAR_SLOTS),
    // Melhorias opcionais da lista (`RowOption` do nativo, `ROW_OPTIONS` do core): ligada ou não, por vista.
    ("row_sidebar_waiting_group_on_top", ON_OFF),
    ("row_sidebar_group_colors", ON_OFF),
    ("row_sidebar_machine_remote_only", ON_OFF),
    ("row_sidebar_group_rows_trim", ON_OFF),
    ("row_sidebar_row_ask_fill", ON_OFF),
    ("row_sidebar_collapsed_summary", ON_OFF),
    ("row_sidebar_filter_chips", ON_OFF),
    ("row_sidebar_row_compact", ON_OFF),
    ("row_sidebar_collapse_all", ON_OFF),
    ("row_sidebar_current_tool", ON_OFF),
    ("row_conversations_waiting_group_on_top", ON_OFF),
    ("row_conversations_group_colors", ON_OFF),
    ("row_conversations_machine_remote_only", ON_OFF),
    ("row_conversations_group_rows_trim", ON_OFF),
    ("row_conversations_row_ask_fill", ON_OFF),
    ("row_conversations_collapsed_summary", ON_OFF),
    ("row_conversations_filter_chips", ON_OFF),
    ("row_conversations_row_compact", ON_OFF),
    ("row_conversations_collapse_all", ON_OFF),
    ("row_conversations_current_tool", ON_OFF),
    ("row_tabs_group_colors", ON_OFF),
    ("row_tabs_group_rows_trim", ON_OFF),
    ("row_tabs_row_ask_fill", ON_OFF),
    ("row_tabs_current_tool", ON_OFF),
    ("row_tabs_hide_child_tags", ON_OFF),
    ("row_tabs_hide_child_count", ON_OFF),
    ("list_waiting_group_on_top", ON_OFF),
    ("list_group_colors", ON_OFF),
    ("list_machine_remote_only", ON_OFF),
    ("list_group_rows_trim", ON_OFF),
    ("list_row_ask_fill", ON_OFF),
    ("list_collapsed_summary", ON_OFF),
    ("list_filter_chips", ON_OFF),
    ("list_row_compact", ON_OFF),
    ("list_collapse_all", ON_OFF),
    ("list_current_tool", ON_OFF),
];

/// A preferência e o valor dela pela lista `SETTINGS`: preferência fora da lista é `None`, valor fora sai `other`.
pub fn setting(name: &str, value: &str) -> Option<(Code, Code)> {
    SETTINGS.iter().find(|(known, _)| *known == name).map(|(known, values)| (Code::fixed(known), Code::known(value, values)))
}

/// O fallback de upload conta este recurso sem um modelo de rota do axum.
pub const SESSION_UPLOAD_FEATURE: &str = "session.upload";

/// Método e modelo de rota do axum (`MatchedPath`) que contam como `feature_used`, e o código no fio.
/// Conta o recurso usado, não a consulta: leitura que os clientes repetem (lista, `/history`,
/// `/events`, custos, status, plugins, cofre…) fica fora, e o método separa a escrita da leitura do
/// mesmo modelo. Fora também: WebSocket (nunca responde 2xx), rotas do plugin, de máquina para
/// máquina, as atendidas pelo `dispatch` de reserva (sem `MatchedPath`), as de curinga
/// (`{*rest}`, que não separam o recurso) e as já contadas por outro evento (`/input`, voz, ditado).
pub const FEATURE_ROUTES: &[(&str, &str, &str)] = &[
    ("POST", "/api/sessions/{name}/answer", "session.answer"),
    ("POST", "/api/sessions/{name}/select", "session.select"),
    ("POST", "/api/sessions/{name}/select/submit", "session.select"),
    ("POST", "/api/sessions/{name}/question/skip", "session.question_skip"),
    ("POST", "/api/sessions/{name}/interrupt", "session.interrupt"),
    ("POST", "/api/sessions/{name}/tasks/{task_id}/stop", "session.task_stop"),
    ("POST", "/api/sessions/{name}/btw", "session.btw"),
    ("POST", "/api/sessions/{name}/rename", "session.rename"),
    ("POST", "/api/sessions/{name}/reopen", "session.reopen"),
    ("POST", "/api/sessions/{name}/dismiss", "session.dismiss"),
    ("DELETE", "/api/sessions/{name}", "session.close"),
    ("POST", "/api/sessions/{name}/resume", "session.resume"),
    ("POST", "/api/sessions/{name}/recarregar", "session.reload"),
    ("POST", "/api/sessions/{name}/modo-execucao", "session.surface"),
    ("POST", "/api/sessions/{name}/conta", "session.account"),
    ("POST", "/api/sessions/{name}/model", "session.model"),
    ("POST", "/api/sessions/{name}/model-effort", "session.model"),
    ("POST", "/api/sessions/{name}/engine/model", "session.model"),
    ("POST", "/api/sessions/{name}/engine/provider", "session.provider"),
    ("POST", "/api/sessions/{name}/permission-mode", "session.permission_mode"),
    ("POST", "/api/sessions/{name}/codex/mode", "session.codex_mode"),
    ("POST", "/api/sessions/{name}/codex/plan/implement", "session.plan_implement"),
    ("POST", "/api/sessions/{name}/service-tier", "session.service_tier"),
    ("POST", "/api/sessions/{name}/notice/fix", "session.notice_fix"),
    ("POST", "/api/sessions/{name}/queue/reorder", "session.queue"),
    ("PATCH", "/api/sessions/{name}/queue/{entry_id}", "session.queue"),
    ("DELETE", "/api/sessions/{name}/queue/{entry_id}", "session.queue"),
    ("POST", "/api/sessions/{name}/queue/{entry_id}/steer", "session.queue"),
    ("PUT", "/api/sessions/{name}/hidden", "session.hide"),
    ("POST", "/api/sessions/{name}/shell", "session.shell"),
    ("POST", "/api/sessions/{name}/open-editor", "session.open_editor"),
    ("GET", "/api/sessions/{name}/navegador", "session.browser"),
    ("POST", "/api/sessions/{name}/loop", "session.loop"),
    ("PUT", "/api/sessions/{name}/then", "session.then"),
    ("POST", "/api/sessions/{name}/subagents/{agent_id}/message", "session.subagent_message"),
    ("POST", "/api/sessions/{name}/ports/{port}/stop", "session.port_stop"),
    ("POST", "/api/sessions/{name}/pair", "session.pair"),
    ("POST", "/api/sessions/{name}/pair-remote", "session.pair"),
    ("POST", "/api/sessions/{name}/pair-invite", "session.pair_external"),
    ("POST", "/api/sessions/{name}/group-message", "session.group_message"),
    ("POST", "/api/sessions/{name}/share", "session.share"),
    ("PUT", "/api/sessions/{name}/auto-continue", "session.auto_continue"),
    ("POST", "/api/sessions/{name}/bastao", "session.baton"),
    ("POST", "/api/sessions/{name}/rename-suggestion", "session.rename_suggestion"),
    ("POST", "/api/sessions/{name}/codex-permissions", "session.codex_permissions"),
    ("POST", "/api/sessions/{name}/plugin/press", "session.mod_press"),
    ("POST", "/api/placement/clone", "placement.clone"),
    ("GET", "/api/search", "search"),
    ("POST", "/api/ask-history", "ask_history"),
    ("POST", "/api/archive/{project}/{session_id}/resume", "archive.resume"),
    ("POST", "/api/broadcast", "broadcast"),
    ("POST", "/api/plugins/{id}/install", "plugins.install"),
    ("POST", "/api/plugins/{id}/update", "plugins.update"),
    ("POST", "/api/plugins/{id}/enable", "plugins.enable"),
    ("POST", "/api/plugins/{id}/disable", "plugins.disable"),
    ("DELETE", "/api/plugins/{id}", "plugins.uninstall"),
    ("POST", "/api/plugins/marketplaces", "plugins.marketplace_add"),
    ("POST", "/api/integrations", "integrations.add"),
    ("GET", "/api/resource-catalog", "resource_catalog"),
    ("POST", "/api/vault/entries", "vault.add"),
    ("POST", "/api/vault/use", "vault.use"),
    ("POST", "/api/keyring/unlock", "keyring_unlock"),
    ("POST", "/api/diag/report", "diag_report"),
    ("POST", "/api/config-sync/apply", "config_sync"),
    ("PUT", "/api/tags", "tags"),
    ("POST", "/api/push/mute", "push.mute"),
];


// ---- Contexto das falhas: ambiente da máquina, retrato na hora e causa específica ----

/// Faixa de quantidade (sessões, contas).
pub const COUNT_BANDS: &[&str] = &["0", "1", "2-3", "4-9", "ge10"];
/// Faixa de idade (servidor de pé, sessão).
pub const AGE_BANDS: &[&str] = &["lt1m", "lt10m", "lt1h", "lt1d", "ge1d"];
const UP_VALUES: &[&str] = &["lt1m", "lt10m", "lt1h", "lt1d", "ge1d", "down"];
const MEM_BANDS: &[&str] = &["lt5", "lt10", "lt20", "lt40", "ge40"];
const DISK_BANDS: &[&str] = &["lt1g", "lt5g", "lt20g", "ge20g"];
const LOAD_BANDS: &[&str] = &["lt0_5", "lt1", "lt2", "ge2"];
const CPU_PCT_BANDS: &[&str] = &["lt50", "lt80", "ge80"];
const CPU_BANDS: &[&str] = &["1-2", "3-4", "5-8", "9-16", "17-32", "ge33"];
const RAM_BANDS: &[&str] = &["lt4g", "4-8g", "8-16g", "16-32g", "32-64g", "ge64g"];
const STATES: &[&str] = &["working", "idle", "awaiting_input", "other"];
const RESUMED: &[&str] = &["no", "lt5s", "lt30s"];
const OS_KINDS: &[&str] = &["linux", "windows", "macos", "other"];
/// A última etapa da subida que a vida que parou terminou (`StartupStep`); `start` antes de qualquer uma.
const STARTUP_REACHED: &[&str] = &["start", "listen", "update_steps", "harness", "prepare_sessions", "restore"];
/// O que a saúde respondeu ao lançador do Windows na rodada que o fez encerrar o servidor travado.
pub const HEALTH_REPLIES: &[&str] = &["ok", "refused", "timeout", "closed", "not_http", "http_error", "no_address"];
const SWAP_BANDS: &[&str] = &["none", "lt10", "lt50", "lt90", "ge90"];
/// O sinal ou o pedido que parou o servidor (`stop_requested` e as marcas de intenção).
pub const STOP_CAUSES: &[&str] = &["sigterm", "sigint", "ctrl_c", "ctrl_break", "ctrl_close", "ctrl_logoff", "ctrl_shutdown", "none"];
/// Onde mora o login do Claude: arquivo legível, sem arquivo, ilegível, chaveiro do macOS ou apagado pelo CLI.
const CREDENTIALS: &[&str] = &["file", "no_file", "unreadable", "keychain", "cleared"];
/// Quanto falta para um token vencer.
const VALIDITY: &[&str] = &["none", "expired", "lt1h", "lt24h", "ok"];
/// Distribuições conhecidas pelo `ID` do `/etc/os-release`; Windows e macOS levam o próprio nome.
const OS_NAMES: &[&str] = &[
    "arch", "cachyos", "manjaro", "endeavouros", "ubuntu", "debian", "linuxmint", "pop", "fedora", "nixos",
    "opensuse-tumbleweed", "opensuse-leap", "rhel", "centos", "rocky", "almalinux", "alpine", "gentoo", "void", "kali",
    "elementary", "zorin", "garuda", "windows_10", "windows_11", "macos",
];
const MUXES: &[&str] = &["tmux", "psmux", "none"];
const PRESENCE: &[&str] = &["present", "missing"];

/// Como o valor de uma chave do ambiente ou do retrato é conferido.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    List(&'static [&'static str]),
    /// Número de versão público: 1 a 4 segmentos numéricos, com letra final opcional, ou `absent`.
    Number,
    /// Lugar de um pânico no código do Hangar (`crates.hangar-server.src.x:12`, `desktop-native.src.x:12`) ou `dependency` (no app de desktop, `dependency.<crate>`).
    Site,
    /// Quadro da queda nativa do iPhone ou do servidor travado, `<binário>+0x<deslocamento>`, que sai como `<binário>:<deslocamento>`.
    Frame,
}

/// O ambiente da máquina que vai em `Batch::machine`.
pub const MACHINE: &[(&str, Kind)] = &[
    ("os", Kind::List(OS_KINDS)), ("os_name", Kind::List(OS_NAMES)), ("os_version", Kind::Number),
    ("cpus", Kind::List(CPU_BANDS)), ("ram_total", Kind::List(RAM_BANDS)),
    ("mux", Kind::List(MUXES)), ("mux_version", Kind::Number),
    ("file.launcher", Kind::List(PRESENCE)), ("file.hooks", Kind::List(PRESENCE)), ("file.current", Kind::List(PRESENCE)),
    ("file.service", Kind::List(PRESENCE)),
    ("cli.claude", Kind::Number), ("cli.codex", Kind::Number), ("cli.pi", Kind::Number), ("cli.omp", Kind::Number),
    ("cli.kimi", Kind::Number), ("cli.antigravity", Kind::Number), ("cli.opencode", Kind::Number),
    ("accounts.claude", Kind::List(COUNT_BANDS)), ("accounts.codex", Kind::List(COUNT_BANDS)),
    ("accounts.pi", Kind::List(COUNT_BANDS)), ("accounts.omp", Kind::List(COUNT_BANDS)),
    ("accounts.kimi", Kind::List(COUNT_BANDS)), ("accounts.antigravity", Kind::List(COUNT_BANDS)),
    ("connect", Kind::List(ON_OFF)), ("tailscale", Kind::List(ON_OFF)),
];

pub const PSMUX_MISMATCHES: &[&str] = &[
    "cli_failed", "empty_servers", "non_utf8", "crlf", "trailing_newline", "line_count", "order", "field_diff",
];
/// Verbos fechados do navegador embutido que podem aparecer no retrato de uma falha MCP (`browser_verb`).
pub const BROWSER_VERBS: &[&str] = &[
    "snapshot", "form", "query", "click", "fill", "type", "press", "hover", "wait", "eval", "upload", "tema", "layout", "console",
    "network", "text", "url", "shot", "close", "goto", "back", "reload", "dialog", "login", "estado", "tab-list",
    "tab-new", "tab-switch", "tab-close", "downloads", "open", "fill-secret",
];
/// O retrato de cada falha (`Record::ctx_first`/`ctx_last`). `sessions.<provider>.<surface>` também vale.
pub const CONTEXT: &[(&str, Kind)] = &[
    ("up", Kind::List(UP_VALUES)), ("mem_free", Kind::List(MEM_BANDS)), ("disk_free", Kind::List(DISK_BANDS)),
    ("load", Kind::List(LOAD_BANDS)), ("cpu", Kind::List(CPU_PCT_BANDS)),
    ("sessions", Kind::List(COUNT_BANDS)), ("working", Kind::List(COUNT_BANDS)),
    ("provider", Kind::List(&["claude", "codex", "pi", "omp", "kimi", "antigravity", "opencode", "other"])),
    ("surface", Kind::List(&["terminal", "headless"])), ("model", Kind::List(MODELS)),
    ("age", Kind::List(AGE_BANDS)), ("state", Kind::List(STATES)), ("cli", Kind::Number),
    ("client", Kind::List(&["ios", "android", "pwa", "native", "server", "other"])), ("client_version", Kind::Number),
    // O `native-N` do Expo sem o prefixo: o binário que recebeu a atualização pelo ar.
    ("runtime", Kind::Number),
    ("resumed", Kind::List(RESUMED)),
    ("step", Kind::List(STARTUP_REACHED)), ("health_reply", Kind::List(HEALTH_REPLIES)), ("swap_used", Kind::List(SWAP_BANDS)),
    ("stop_cause", Kind::List(STOP_CAUSES)), ("credential", Kind::List(CREDENTIALS)), ("access_left", Kind::List(VALIDITY)),
    ("login_left", Kind::List(VALIDITY)),
    ("accounts", Kind::List(COUNT_BANDS)), ("no_login", Kind::List(COUNT_BANDS)), ("spent", Kind::List(COUNT_BANDS)),
    ("quota_unread", Kind::List(COUNT_BANDS)), ("full", Kind::List(COUNT_BANDS)),
    ("panic_at", Kind::Site),
    ("exit", Kind::List(&["code_0", "code_1", "code_other", "sigkill", "sigterm", "sigsegv", "sigabrt", "sigbus", "sigtrap", "signal_other", "none"])),
    ("psmux_version", Kind::List(&["below_min", "min_or_newer", "unreadable"])),
    ("psmux_mismatch", Kind::List(PSMUX_MISMATCHES)),
    ("browser_verb", Kind::List(BROWSER_VERBS)),
    ("frame_0", Kind::Frame), ("frame_1", Kind::Frame), ("frame_2", Kind::Frame), ("frame_3", Kind::Frame),
    ("frame_4", Kind::Frame), ("frame_5", Kind::Frame), ("frame_6", Kind::Frame), ("frame_7", Kind::Frame),
];

/// O valor que sai para `key` numa das tabelas: `None` para chave desconhecida (fica fora), `other` para
/// valor fora da lista.
pub fn closed(table: &[(&str, Kind)], key: &str, value: &str) -> Option<String> {
    let kind = table.iter().find(|(known, _)| *known == key).map(|(_, kind)| *kind)
        .or_else(|| table.iter().any(|(known, _)| *known == "sessions").then(|| sessions_key(key)).flatten())?;
    Some(match kind {
        Kind::List(values) => Code::known(value, values).as_str().to_owned(),
        Kind::Number => if value == "absent" || is_number(value) { value.to_owned() } else { "other".to_owned() },
        Kind::Site => if value == "dependency" || (["crates.", "desktop-native.", "dependency."].iter().any(|p| value.starts_with(p)) && is_name(value)) { value.to_owned() } else { "other".to_owned() },
        Kind::Frame => native_frame(value).unwrap_or_else(|| "other".to_owned()),
    })
}

/// Só nome de biblioteca e endereço: qualquer outro texto (caminho, mensagem) vira `other`.
fn native_frame(value: &str) -> Option<String> {
    let (binary, offset) = value.rsplit_once("+0x")?;
    let hex = !offset.is_empty() && offset.len() <= 12 && offset.bytes().all(|b| b.is_ascii_hexdigit());
    let frame = format!("{}:{}", binary.to_ascii_lowercase(), offset.to_ascii_lowercase());
    (hex && !binary.is_empty() && is_name(&frame)).then_some(frame)
}

fn sessions_key(key: &str) -> Option<Kind> {
    let mut parts = key.strip_prefix("sessions.")?.split('.');
    let (provider, surface) = (parts.next()?, parts.next()?);
    (parts.next().is_none() && Provider::parse(provider).is_some() && Surface::parse(surface).is_some()).then_some(Kind::List(COUNT_BANDS))
}

fn is_number(value: &str) -> bool {
    let digits = value.strip_suffix(|c: char| c.is_ascii_lowercase()).unwrap_or(value);
    let parts: Vec<&str> = digits.split('.').collect();
    value.len() <= 24 && (1..=4).contains(&parts.len()) && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Faixas: os limites são os do nome (`lt1m` = menos de um minuto).
pub fn count_band(n: u64) -> Code { Code::fixed(match n { 0 => "0", 1 => "1", 2..=3 => "2-3", 4..=9 => "4-9", _ => "ge10" }) }
pub fn age_band(secs: u64) -> Code {
    Code::fixed(match secs { 0..60 => "lt1m", 60..600 => "lt10m", 600..3600 => "lt1h", 3600..86_400 => "lt1d", _ => "ge1d" })
}
pub fn mem_free_band(available: u64, total: u64) -> Option<Code> {
    let pct = (total > 0).then(|| available.saturating_mul(100) / total)?;
    Some(Code::fixed(match pct { 0..5 => "lt5", 5..10 => "lt10", 10..20 => "lt20", 20..40 => "lt40", _ => "ge40" }))
}
pub fn disk_free_band(bytes: u64) -> Code {
    const G: u64 = 1 << 30;
    Code::fixed(match bytes { b if b < G => "lt1g", b if b < 5 * G => "lt5g", b if b < 20 * G => "lt20g", _ => "ge20g" })
}
/// Carga de 1 min dividida pelos núcleos.
pub fn load_band(load1: f64, cpus: u32) -> Option<Code> {
    let per = (cpus > 0 && load1.is_finite()).then(|| load1 / f64::from(cpus))?;
    Some(Code::fixed(if per < 0.5 { "lt0_5" } else if per < 1.0 { "lt1" } else if per < 2.0 { "lt2" } else { "ge2" }))
}
pub fn cpu_pct_band(pct: f32) -> Code { Code::fixed(if pct < 50.0 { "lt50" } else if pct < 80.0 { "lt80" } else { "ge80" }) }

/// O estado da máquina que mediu, nas faixas do retrato, para as medidas de tempo: carga de 1 min por núcleo em
/// `load` (sem carga média, como no Windows, o uso do processador em `cpu`) e memória livre em `mem_free`.
/// Separa a lentidão do Hangar da máquina sobrecarregada; leitura ausente fica fora.
pub fn with_pressure(dims: Dims, load_per_cpu: Option<f64>, cpu_pct: Option<f32>, mem_free_pct: Option<u64>) -> Dims {
    let mut dims = match (load_per_cpu.and_then(|load| load_band(load, 1)), cpu_pct) {
        (Some(load), _) => dims.with("load", load),
        (None, Some(pct)) => dims.with("cpu", cpu_pct_band(pct)),
        (None, None) => dims,
    };
    if let Some(mem) = mem_free_pct.and_then(|pct| mem_free_band(pct, 100)) { dims = dims.with("mem_free", mem); }
    dims
}
/// Swap em uso, em porcentagem do total; `none` sem swap.
pub fn swap_band(used: u64, total: u64) -> Code {
    if total == 0 { return Code::fixed("none"); }
    Code::fixed(match used.saturating_mul(100) / total { 0..10 => "lt10", 10..50 => "lt50", 50..90 => "lt90", _ => "ge90" })
}
/// Quanto falta para um prazo (`at`, segundos desde a época) passar, visto em `now`; `none` sem prazo.
pub fn validity_band(at: Option<f64>, now: f64) -> Code {
    let Some(left) = at.map(|at| at - now) else { return Code::fixed("none") };
    Code::fixed(if left <= 0.0 { "expired" } else if left < 3600.0 { "lt1h" } else if left < 86_400.0 { "lt24h" } else { "ok" })
}
pub fn cpus_band(n: u32) -> Code { Code::fixed(match n { 0..=2 => "1-2", 3..=4 => "3-4", 5..=8 => "5-8", 9..=16 => "9-16", 17..=32 => "17-32", _ => "ge33" }) }
pub fn ram_band(bytes: u64) -> Code {
    const G: u64 = 1 << 30;
    Code::fixed(match bytes / G { 0..4 => "lt4g", 4..8 => "4-8g", 8..16 => "8-16g", 16..32 => "16-32g", 32..64 => "32-64g", _ => "ge64g" })
}

/// Memória que o sistema cobra do app do celular.
pub fn app_mem_band(mb: u64) -> Code {
    Code::fixed(match mb { 0..300 => "lt300m", 300..600 => "lt600m", 600..1000 => "lt1g", 1000..1500 => "lt1_5g", 1500..2000 => "lt2g", _ => "ge2g" })
}
/// Maior congelamento da tela do app numa transição.
pub fn freeze_band(ms: u64) -> Code {
    Code::fixed(match ms { 0..50 => "lt50ms", 50..100 => "lt100ms", 100..300 => "lt300ms", 300..700 => "lt700ms", 700..2000 => "lt2s", _ => "ge2s" })
}

/// Falha que o servidor percebe sozinho: código, evento do diário, causas possíveis e descrição fixa.
pub struct Health { pub code: &'static str, pub event: &'static str, pub causes: &'static [&'static str], pub description: &'static str }

/// As falhas de saúde do servidor. Causa fora da lista do código sai `other`.
pub const HEALTH: &[Health] = &[
    Health { code: "state_facts_unavailable", event: "health.state", description: "O estado da sessão não pôde ser lido; ficou o último valor.",
        causes: &["runtime_unbound", "binding_missing", "binding_changed", "plugin_store_unavailable", "plugin_facts_invalid",
            "permission_store_poisoned", "askq_sidecar_unreadable", "askq_sidecar_malformed", "askq_race", "askq_lock_poisoned",
            "askq_frame_missing", "askq_timeout", "plan_notice_missing", "interaction_id_missing", "files_dirs_missing",
            "files_timeout", "task_panic", "dead_unproven", "plugin_question_invalid", "feed_binding_changed"] },
    Health { code: "terminal_observacao_falhou", event: "health.state", description: "A tela do terminal da sessão não pôde ser lida.",
        causes: &["runtime_unbound", "binding_missing", "binding_changed", "permission_store_poisoned", "observer_spawn_failed",
            "startup_timeout", "command_timeout", "capture_timeout", "observer_died", "observer_io", "mux_command_failed",
            "protocol_error", "target_changed", "target_invalid", "pool_saturated", "mux_unavailable", "mux_process_failed"] },
    Health { code: "permission_observe_failed", event: "health.state", description: "O modo de permissão da sessão não pôde ser confirmado.",
        causes: &["runtime_unbound", "binding_missing", "binding_changed", "frame_lock_poisoned", "store_poisoned",
            "capture_stale", "mode_unconfirmed", "mode_unknown"] },
    Health { code: "plugin_identity_missing", event: "health.plugin", description: "O plugin da sessão Claude não foi reconhecido pelo servidor.",
        causes: &["no_runtime_entry", "duplicate_entry", "terminal_target_stale", "headless_unbound", "name_lookup_failed",
            "unbound_live_missing", "unbound_live_error", "unbound_binding_missing", "unbound_binding_key",
            "unbound_binding_generation", "unbound_conversation_empty", "unbound_terminal_stale", "unbound_duplicate_name",
            "unbound_other_provider", "unbound_facts_refused", "unbound_facts_failed", "unbound_not_listed",
            "key_not_found", "identity_incomplete", "name_mismatch", "key_mismatch", "token_without_key",
            "pull_without_conversation", "orphan_process", "adoption_cooldown", "adoption_refused", "source_unbound",
            "runtime_absent", "source_failed"] },
    Health { code: "work_review_refresh_failed", event: "health.work_review", description: "A revisão do trabalho não pôde ser relida no conector.",
        causes: &["timeout", "unavailable", "auth_required", "permission_denied", "protocol_error", "invalid_params",
            "connector_disabled", "registry_invalid", "registry_unavailable", "mission_unavailable", "mission_unreadable"] },
    Health { code: "limit_switch_no_room", event: "health.limit_switch", description: "A sessão bateu o limite e nenhuma outra conta tinha folga.",
        causes: &["no_other_account", "no_login", "all_spent", "quota_unread", "quota_no_window", "all_full"] },
    Health { code: "headless_processo_caiu", event: "health.headless", description: "O processo da sessão sem terminal terminou sozinho.",
        causes: &["sigkill", "exit_nonzero", "signal_other", "exit_while_working", "cano_died_socket_down", "pipe_closed_no_rc",
            "respawn_failed", "not_logged_in"] },
    Health { code: "headless_caiu", event: "health.headless", description: "O processo da sessão sem terminal terminou sozinho.",
        causes: &["sigkill", "exit_nonzero", "signal_other", "exit_while_working", "cano_died_socket_down", "pipe_closed_no_rc",
            "respawn_failed", "not_logged_in"] },
    Health { code: "psmux_direct_off", event: "health.psmux", description: "A lista das sessões deixou de ler o psmux direto e voltou a abrir o tmux.exe.",
        causes: &["psmux_direct_version", "psmux_direct_version_unread", "psmux_direct_mismatch", "psmux_direct_unparsed",
            "psmux_direct_timeout", "psmux_direct_registry", "psmux_direct_auth", "psmux_direct_empty", "psmux_direct_connect",
            "psmux_direct_io", "psmux_direct_reset", "psmux_direct_aborted", "psmux_direct_oversized", "psmux_direct_encoding",
            "psmux_direct_panicked"] },
    Health { code: "server_exit", event: "health.server_exit", description: "O servidor do Hangar parou.",
        causes: &["out_of_memory", "timeout", "signal", "exit_code", "core_dump", "watchdog", "resources", "start_limit_hit",
            "serve_failed", "panic", "os_reboot", "launcher_gone", "launch_wait_failed", "none"] },
    Health { code: "server_stalled", event: "health.server_stalled", description: "O servidor do Hangar parou de responder ao sistema.",
        causes: &["thread_running", "thread_disk", "all_waiting", "threads_unread"] },
    Health { code: "erro_criacao_sessao", event: "health.session_open", description: "A sessão pedida não pôde ser criada.",
        causes: &["name_invalid", "headless_provider_unsupported", "headless_read_only", "omp_profile_invalid",
            "permission_mode_invalid", "fast_unsupported", "ultrafast_refused", "branch_name_missing", "root_not_allowed",
            "read_only_unavailable", "read_only_refused", "worktree_undo_failed", "worktree_failed", "git_status_failed",
            "account_invalid", "account_lock_io", "engine_missing", "launcher_missing", "choices_unwritten", "prewarm_unwritten",
            "record_unwritten", "sidecar_unwritten", "first_message_unqueued", "service_tier_unchecked",
            "tmux_new_session_failed", "terminal_died_at_birth", "session_id_invalid", "resume_transcript_missing",
            "provider_not_here", "transfer_index_invalid", "owner_unregistered", "task_panic", "baton_invalid", "prewarm_failed"] },
    Health { code: "server_stopped", event: "health.server_stop", description: "O servidor do Hangar foi parado por fora do Hangar.",
        causes: &["system", "unknown"] },
    Health { code: "terminal_fallen", event: "health.session", description: "O terminal da sessão foi encerrado pelo sistema.",
        causes: &["out_of_memory", "died"] },
    Health { code: "claude_refresh_failed", event: "health.claude_login", description: "A renovação do login de uma conta Claude falhou.",
        causes: &["account_key", "previous_window_close", "validate", "nonce", "login_record", "login_record_write", "window_refresh",
            "window_close", "timeout", "login_needed_missing", "login_needed_expired", "quick_cli"] },
    Health { code: "claude_login_lost", event: "health.claude_login", description: "O login de uma conta Claude foi recusado ou apagado.",
        causes: &["authentication_failed", "api_401", "wake_login_needed", "relaunch_login_refused", "oauth_org_not_allowed",
            "account_on_hold", "verification_required", "hangar_renewal"] },
];

/// Causas de `mcp.tool` com código `tool_failed`: o lugar onde a ferramenta parou.
pub const MCP_CAUSES: &[&str] = &[
    "caller_unknown", "voice_needs_session", "self_target", "invalid_verb_args", "unknown_verb", "shot_dir_failed",
    "desktop_registry_unreadable", "desktop_app_restarting", "desktop_app_closed", "desktop_app_dead", "desktop_app_unreachable",
    "desktop_app_timeout", "browser_not_open", "browser_not_ready", "browser_paused", "browser_verb_refused", "jev_off", "jev_unconfigured",
    "browser_host_none", "browser_host_stale", "browser_host_not_allowed", "browser_host_gone", "browser_host_timeout",
    "browser_host_verb_unsupported", "browser_host_app_outdated", "browser_host_lost", "browser_host_pinned",
    "page_gone", "browser_starting", "browser_start_failed", "app_closing", "app_no_answer", "cdp_closed", "dialog_open",
    "queue_deadline", "verb_unconfirmed", "target_missing", "target_ambiguous", "ref_invalid", "wait_timeout",
    "browser_picking", "cdp_error", "input_not_delivered", "focus_not_editable", "eval_timeout", "eval_exception", "navigation_failed", "no_frame",
    "upload_failed", "dialog_missing", "login_not_approved", "tab_missing", "tabs_full", "app_without_code",
    "command_too_large", "token_refused", "bad_request", "shot_write_failed", "unclassified", "login_not_finished",
    "browser_not_ready_no_record", "browser_not_ready_stale_record", "browser_not_ready_url_failed", "goal_failed",
    "erro_pagina_invalida", "erro_pagina_html_ou_url", "erro_pagina_endereco_recusado", "erro_sessao_desconhecida",
    "erro_pagina_sem_info", "erro_pagina_sem_transcript", "erro_pagina_imagem_ausente", "erro_pagina_nao_e_imagem",
    "erro_pagina_imagem_grande", "erro_pagina_grande", "erro_pagina_nao_gravada", "erro_paginas_indisponivel",
    "voice_has_no_child", "child_remote_unsupported", "groups_unavailable", "group_file_unreadable", "erro_nao_ligada",
    "erro_permissao_do_dono", "erro_sem_resposta", "erro_resposta_nao_entregue", "erro_envio_falhou",
    "erro_interacao_desatualizada", "erro_sessao_inexistente", "erro_sessao_recado_nao_enfileirado", "runtime_unhealthy",
    "erro_corpo_invalido", "locate_timeout", "erro_aguarde_clear", "erro_sem_turno", "erro_par_endereco_ambiguo", "erro_par_encerrado", "session_transfer_busy",
    "server_id_missing", "peer_unknown", "peer_refused", "peer_transport", "peer_old_version", "peer_identity_mismatch",
    "headless_provider_unsupported", "invalid_target_name", "target_conflict", "remote_inherit_refused", "remote_account_unknown",
    "bench_open_owner_only",
    "placement_forward_refused", "placement_machine_unknown", "placement_uncertain", "erro_nome_em_uso", "erro_cwd_inexistente",
    "erro_conta_sem_login", "erro_provedor_offline", "link_failed",
    "http_400", "http_403", "http_404", "http_409", "http_410", "http_422", "http_429", "http_500", "http_502", "http_503", "http_504",
];

/// Códigos que os apps mandam nas falhas; status HTTP sai exato (`http_409`) e, fora da lista, na família (`http_4xx`).
pub const CLIENT_CODES: &[&str] = &[
    "route_timeout", "aborted", "type_error", "panic", "native_crash", "rede", "timeout", "silencio", "servidor_fechou", "abertura",
    "http_4xx", "http_5xx", "primeiro_quadro_timeout", "stream_fechado", "stream_interrompido", "json_invalido",
    "produtor_falhou", "conexao", "sincronia", "par_attach", "page", "list_base_unknown",
    "http_2xx", "http_3xx", "http_400", "http_401", "http_403", "http_404", "http_405", "http_408", "http_409", "http_410",
    "http_413", "http_422", "http_429", "http_500", "http_501", "http_502", "http_503", "http_504",
    "js_error", "cancelled", "network", "erro", "server_parked", "server_identity_unconfirmed", "outside_apps_close_failed", "outside_apps_stray_read_failed",
    "tour_progress_get_failed", "tour_progress_put_failed", "tour_progress_sync_failed",
    "update_arrived_failed", "update_arrived_invalid", "update_arrived_seen_failed", "update_arrived_absent",
    "video_thumb_failed", "video_aspect_failed", "orientation_lock_failed", "subagents_read_failed", "ceiling_refresh_failed", "ceiling_refresh_timeout",
    "connect_install_id_invalid", "connect_install_id_no_random", "connect_install_id_unreadable", "connect_install_id_unsaved",
    "pending_corrupt", "save_failed", "state_missing",
    "connect_account_unreadable", "connect_account_delete_failed", "connect_events", "connect_online", "connect_route_store_failed", "connect_screen_failed",
    "connect_vouch_network", "connect_apple_network", "connect_apple_unavailable", "connect_google_session_failed", "err_request_unknown", "err_request_failed",
    "device_identity_timeout", "dictation_already_left", "dictation_audio_not_stored",
    "ack_mismatch", "record_invalid", "organized_not_stored", "pieces_failed", "pieces_upload_failed", "recording_status_failed", "wav_prepare_failed", "notifications_denied",
    "session_hold_failed", "session_hold_not_playing",
    "connection_lost", "audio_restore", "sync_vault_missing", "sync_vault_unreadable", "servers_vault_read_failed",
    "servers_vault_write_failed", "servers_vault_corrupt", "legacy_guest_unreadable", "telemetry_doc_open_failed",
    "etapa_inventariando", "termos_prazo", "asset_failed", "asset_failed_after_retry", "media_services_reset", "recording_error",
    "row_layout_bad_json", "row_layout_save_failed", "row_layout_unreadable", "page_exception", "company_inbox_poll_failed", "campo_ilegivel",
    "ai_consent_host_missing", "ai_consent_present_timeout", "ai_consent_save_failed", "camera_permission_request_failed", "night_seen_failed",
    "expo_push_register_failed", "main_machine_failed", "app_memory_failed",
    "leftover_unreadable", "stored_files_not_relocated", "renamed_draft_unread", "ownerless_audio_unread", "pending_audio_missing",
    "pending_audio_unreadable", "pending_unreadable", "pending_not_stored", "local_copy_failed", "local_copy_not_removed", "retry_failed",
];

/// A família de um evento de tela pelo prefixo do nome (`tour.sync_failed` → `tour`). Servidor mais velho que o
/// app troca o nome novo por `other`, mas a família do prefixo ainda diz de onde veio.
pub const FAMILIES: &[&str] = &[
    "acao", "leitura", "activity", "ai_consent", "anexos", "aparelho", "api", "app", "atualizacao", "atualizar", "auto_report", "busca",
    "chat", "connect", "cota", "cotacao", "dictation", "docs", "esfriamento", "gallery", "guests", "heavy_commands", "integrations", "js",
    "lista", "login", "machines", "main_machine", "night", "orientation", "outside_apps", "page", "push", "rede", "rota", "row_layout", "servidor", "servidores", "sse", "status", "sync", "tela", "telemetry",
    "tour", "update", "update_all", "voice", "voz", "work_review",
];

/// Classe do erro que o app manda em `classe`, decidida no aparelho pelo tipo do erro, nunca pelo texto enviado.
pub const ERROR_CLASSES: &[&str] = &[
    "tls", "unreachable", "dns", "refused", "reset", "timeout", "cancelled", "route_unproven", "server_starting",
    "json_invalid", "http_400", "http_401", "http_403", "http_404", "http_405", "http_408", "http_409", "http_410",
    "http_413", "http_422", "http_429", "http_500", "http_501", "http_502", "http_503", "http_504",
];

/// De quem é a falha de rede: a máquina que o app tem aberta (`self`) ou outra das cadastradas (`peer`).
pub const TARGETS: &[&str] = &["self", "peer"];

/// Desfecho da checagem de versão nova (`update_check`).
pub const UPDATE_CHECK_RESULTS: &[&str] = &["up_to_date", "available", "failed", "skipped"];

/// Motivo do `server_warn`, tirado do erro tipado do aviso: o `io::ErrorKind`, a trava do `.claude.json`
/// (`lock_busy`, `lock_abandoned`), causas fechadas de domínio (`WarnCause`) ou o status HTTP. Aviso que só traz texto sai `other`.
pub const WARN_CAUSES: &[&str] = &[
    "not_found", "permission_denied", "connection_refused", "connection_reset", "host_unreachable",
    "network_unreachable", "connection_aborted", "not_connected", "addr_in_use", "addr_not_available", "network_down",
    "broken_pipe", "already_exists", "would_block", "not_a_directory", "is_a_directory", "directory_not_empty",
    "read_only_filesystem", "stale_network_file_handle", "invalid_input", "invalid_data", "timed_out", "write_zero",
    "storage_full", "not_seekable", "quota_exceeded", "file_too_large", "resource_busy", "executable_file_busy",
    "deadlock", "crosses_devices", "too_many_links", "invalid_filename", "argument_list_too_long", "interrupted",
    "unsupported", "unexpected_eof", "out_of_memory", "io_error",
    "lock_busy", "lock_abandoned",
    "empty_file", "json_invalid", "mcp_servers_invalid", "env_invalid", "file_changed", "file_displaced",
    "not_migrated", "config_unreadable", "accounts_unavailable", "target_unavailable",
    "queue_state_invalid", "queue_generation_mismatch", "queue_op_invalid", "queue_full", "queue_dispatch_invalid",
    "queue_uncertain_protected", "queue_closed", "queue_payload_invalid", "queue_refusal",
    "cli_failed", "empty_servers", "non_utf8", "crlf", "trailing_newline", "line_count", "order", "field_diff",
    "no_runtime_entry", "unbound_duplicate_name", "unbound_terminal_stale", "unbound_conversation_empty",
    "unbound_live_missing", "unbound_live_error", "unbound_binding_missing", "unbound_binding_key",
    "unbound_binding_generation", "conversation_mismatch", "life_mismatch", "live_binding_changed",
    "billing", "auth", "parameter_refused", "model_not_found", "prompt_too_long", "request_invalid",
    "http_400", "http_401", "http_403", "http_404", "http_405", "http_408", "http_409", "http_410", "http_413",
    "http_422", "http_429", "http_4xx", "http_500", "http_501", "http_502", "http_503", "http_504", "http_5xx",
    "other",
];

const IO_CAUSES: &[(std::io::ErrorKind, &str)] = {
    use std::io::ErrorKind as K;
    &[
        (K::NotFound, "not_found"), (K::PermissionDenied, "permission_denied"),
        (K::ConnectionRefused, "connection_refused"), (K::ConnectionReset, "connection_reset"),
        (K::HostUnreachable, "host_unreachable"), (K::NetworkUnreachable, "network_unreachable"),
        (K::ConnectionAborted, "connection_aborted"), (K::NotConnected, "not_connected"), (K::AddrInUse, "addr_in_use"),
        (K::AddrNotAvailable, "addr_not_available"), (K::NetworkDown, "network_down"), (K::BrokenPipe, "broken_pipe"),
        (K::AlreadyExists, "already_exists"), (K::WouldBlock, "would_block"), (K::NotADirectory, "not_a_directory"),
        (K::IsADirectory, "is_a_directory"), (K::DirectoryNotEmpty, "directory_not_empty"),
        (K::ReadOnlyFilesystem, "read_only_filesystem"), (K::StaleNetworkFileHandle, "stale_network_file_handle"),
        (K::InvalidInput, "invalid_input"), (K::InvalidData, "invalid_data"), (K::TimedOut, "timed_out"),
        (K::WriteZero, "write_zero"), (K::StorageFull, "storage_full"), (K::NotSeekable, "not_seekable"),
        (K::QuotaExceeded, "quota_exceeded"), (K::FileTooLarge, "file_too_large"), (K::ResourceBusy, "resource_busy"),
        (K::ExecutableFileBusy, "executable_file_busy"), (K::Deadlock, "deadlock"), (K::CrossesDevices, "crosses_devices"),
        (K::TooManyLinks, "too_many_links"), (K::InvalidFilename, "invalid_filename"),
        (K::ArgumentListTooLong, "argument_list_too_long"), (K::Interrupted, "interrupted"), (K::Unsupported, "unsupported"),
        (K::UnexpectedEof, "unexpected_eof"), (K::OutOfMemory, "out_of_memory"),
    ]
};

/// O motivo de um `io::ErrorKind`; `Other` e o tipo sem nome na lista saem `other`.
pub fn io_cause(kind: std::io::ErrorKind) -> Code {
    IO_CAUSES.iter().find(|(known, _)| *known == kind).map_or(Code::OTHER, |(_, cause)| Code(cause))
}

/// O motivo pelo nome da variante (`NotFound`), que é como o `kind = ?error.kind()` de um aviso chega ao log.
pub fn io_cause_named(name: &str) -> Option<Code> {
    IO_CAUSES.iter().find(|(kind, _)| format!("{kind:?}") == name).map(|(_, cause)| Code(cause))
}

/// O status HTTP de erro: os mais comuns pelo número, os outros pela centena; o que não é erro não tem motivo.
pub fn http_cause(status: u64) -> Option<Code> {
    let family = match status {
        400..=499 => "http_4xx",
        500..=599 => "http_5xx",
        _ => return None,
    };
    let exact = Code::known(&format!("http_{status}"), WARN_CAUSES);
    Some(if exact == Code::OTHER { Code::known(family, WARN_CAUSES) } else { exact })
}

/// O código de recurso de um pedido; `None` quando ele não conta.
pub fn feature(method: &str, route: &str) -> Option<Code> {
    FEATURE_ROUTES.iter().find(|(m, template, _)| *m == method && *template == route).map(|(_, _, code)| Code(*code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warn_cause_is_a_closed_name_from_the_kind_or_the_status() {
        use std::io::ErrorKind;
        assert_eq!(io_cause(ErrorKind::PermissionDenied).as_str(), "permission_denied");
        assert_eq!(io_cause(ErrorKind::Other).as_str(), "other");
        assert_eq!(io_cause_named("NotFound").map(Code::as_str), Some("not_found"));
        assert_eq!(io_cause_named("Access is denied. (os error 5)"), None);
        assert_eq!(http_cause(404).map(Code::as_str), Some("http_404"));
        assert_eq!(http_cause(418).map(Code::as_str), Some("http_4xx"));
        assert_eq!(http_cause(599).map(Code::as_str), Some("http_5xx"));
        assert_eq!(http_cause(200), None);
        for (kind, cause) in IO_CAUSES {
            assert!(WARN_CAUSES.contains(cause), "{cause}");
            assert_eq!(io_cause_named(&format!("{kind:?}")).map(Code::as_str), Some(*cause));
        }
    }

    #[test]
    fn context_values_pass_only_through_their_table() {
        assert_eq!(closed(CONTEXT, "mem_free", "lt10").as_deref(), Some("lt10"));
        assert_eq!(closed(CONTEXT, "mem_free", "12%").as_deref(), Some("other"));
        assert_eq!(closed(CONTEXT, "nome_da_sessao", "x"), None, "chave fora da tabela fica fora");
        assert_eq!(closed(CONTEXT, "sessions.claude.headless", "2-3").as_deref(), Some("2-3"));
        assert_eq!(closed(CONTEXT, "sessions.meu-motor.headless", "2-3"), None);
        assert_eq!(closed(CONTEXT, "model", "meu-motor").as_deref(), Some("other"));
        assert_eq!(closed(MACHINE, "sessions.claude.terminal", "1"), None, "o padrão de sessões só vale no retrato");
        assert_eq!(closed(MACHINE, "cli.claude", "2.1.195").as_deref(), Some("2.1.195"));
        assert_eq!(closed(MACHINE, "mux_version", "3.5a").as_deref(), Some("3.5a"));
        assert_eq!(closed(MACHINE, "cli.codex", "absent").as_deref(), Some("absent"));
        assert_eq!(closed(MACHINE, "cli.codex", "codex-cli 0.120.0").as_deref(), Some("other"));
        assert_eq!(closed(MACHINE, "os_version", "24.04").as_deref(), Some("24.04"));
        assert_eq!(closed(MACHINE, "os_name", "Minha Distro").as_deref(), Some("other"));
        assert_eq!(closed(CONTEXT, "panic_at", "crates.hangar-server.src.runtime.claude:12").as_deref(), Some("crates.hangar-server.src.runtime.claude:12"));
        assert_eq!(closed(CONTEXT, "panic_at", "desktop-native.src.interaction:171").as_deref(), Some("desktop-native.src.interaction:171"));
        assert_eq!(closed(CONTEXT, "panic_at", "dependency.accesskit_consumer").as_deref(), Some("dependency.accesskit_consumer"));
        assert_eq!(closed(CONTEXT, "panic_at", "home.jefferson.cargo:1").as_deref(), Some("other"));
        // A queda nativa do iPhone: o trap do Swift e o erro de barramento também têm nome.
        assert_eq!(closed(CONTEXT, "exit", "sigtrap").as_deref(), Some("sigtrap"));
        assert_eq!(closed(CONTEXT, "exit", "sigbus").as_deref(), Some("sigbus"));
        assert_eq!(closed(CONTEXT, "exit", "Abort trap: 6").as_deref(), Some("other"));
        for (table, _) in [(MACHINE, 0), (CONTEXT, 1)] {
            for (key, kind) in table {
                assert!(is_name(key), "{key}");
                if let Kind::List(values) = kind { assert!(values.iter().all(|v| is_name(v)), "{key}"); }
            }
        }
        for health in HEALTH {
            assert!(is_name(health.code) && is_name(health.event) && health.causes.iter().all(|c| is_name(c)), "{}", health.code);
        }
        assert!(MCP_CAUSES.iter().chain(CLIENT_CODES).all(|c| is_name(c)));
    }

    #[test]
    fn bands_follow_their_names() {
        assert_eq!(count_band(0).as_str(), "0");
        assert_eq!(count_band(3).as_str(), "2-3");
        assert_eq!(count_band(10).as_str(), "ge10");
        assert_eq!(age_band(59).as_str(), "lt1m");
        assert_eq!(age_band(3600).as_str(), "lt1d");
        assert_eq!(mem_free_band(9, 100).map(Code::as_str), Some("lt10"));
        assert_eq!(mem_free_band(1, 0), None);
        assert_eq!(disk_free_band(4 << 30).as_str(), "lt5g");
        assert_eq!(load_band(6.0, 4).map(Code::as_str), Some("lt2"));
        assert_eq!(cpus_band(12).as_str(), "9-16");
        assert_eq!(ram_band(31 << 30).as_str(), "16-32g");
        assert_eq!(swap_band(0, 0).as_str(), "none");
        assert_eq!(swap_band(5, 100).as_str(), "lt10");
        assert_eq!(swap_band(95, 100).as_str(), "ge90");
        assert_eq!(validity_band(None, 100.0).as_str(), "none");
        assert_eq!(validity_band(Some(100.0), 100.0).as_str(), "expired");
        assert_eq!(validity_band(Some(1000.0), 100.0).as_str(), "lt1h");
        assert_eq!(validity_band(Some(100_000.0), 100.0).as_str(), "ok");
        assert_eq!(app_mem_band(299).as_str(), "lt300m");
        assert_eq!(app_mem_band(1_900).as_str(), "lt2g");
        assert_eq!(freeze_band(650).as_str(), "lt700ms");
        assert_eq!(freeze_band(3_000).as_str(), "ge2s");
        assert_eq!(history_band(0).as_str(), "0");
        assert_eq!(history_band(49).as_str(), "lt50");
        assert_eq!(history_band(120).as_str(), "lt200");
        assert_eq!(history_band(5_000).as_str(), "ge500");
        assert_eq!(audio_band(None).as_str(), "unknown");
        assert_eq!(audio_band(Some(std::time::Duration::from_secs(4))).as_str(), "lt5s");
        assert_eq!(audio_band(Some(std::time::Duration::from_secs(45))).as_str(), "lt1m");
        assert_eq!(audio_band(Some(std::time::Duration::from_secs(600))).as_str(), "ge2m");
    }

    #[test]
    fn timings_carry_the_machine_state_in_the_failure_bands() {
        let wire = |dims: Dims| dims.into_wire().into_iter().collect::<Vec<_>>();
        let pair = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        assert_eq!(wire(with_pressure(Dims::new(), Some(1.5), Some(90.0), Some(8))), [pair("load", "lt2"), pair("mem_free", "lt10")],
            "com carga média, o uso do processador não entra");
        assert_eq!(wire(with_pressure(Dims::new(), None, Some(90.0), Some(55))), [pair("cpu", "ge80"), pair("mem_free", "ge40")]);
        assert_eq!(wire(with_pressure(Dims::new(), Some(f64::NAN), None, None)), [], "leitura inválida ou ausente fica fora");
    }

    /// Tela nova no app do celular entra na lista no mesmo commit: senão a queda dela sai `other`.
    #[test]
    fn the_mobile_screens_cover_every_expo_route() {
        fn routes(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() { routes(&path, base, out); continue; }
                let name = path.file_name().unwrap().to_string_lossy();
                if !name.ends_with(".tsx") || name.starts_with('_') || name.starts_with('+') { continue; }
                let relative = path.strip_prefix(base).unwrap().with_extension("").to_string_lossy().replace('\\', "/");
                out.push(format!("/{}", relative.strip_suffix("index").unwrap_or(&relative)));
            }
        }
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mobile/app");
        let mut found = Vec::new();
        routes(&base, &base, &mut found);
        assert!(!found.is_empty(), "sem rotas em {}", base.display());
        for route in found {
            assert_ne!(mobile_screen(&route), Code::OTHER, "{route} fora de MOBILE_SCREENS");
        }
        assert_eq!(mobile_screen("/s/[server]/[name]/activity").as_str(), "s.activity");
        assert_eq!(mobile_screen("/").as_str(), "home");
        assert_eq!(mobile_screen("/startup").as_str(), "startup");
        assert_eq!(mobile_screen("/minha-sessao/segredo"), Code::OTHER);
    }

    #[test]
    fn connect_link_counts_where_the_link_stopped_and_never_a_free_step() {
        assert_eq!(Event::parse("connect_link"), Some(Event::ConnectLink));
        assert_eq!(Code::known("checking_outside", CONNECT_LINK_STEPS).as_str(), "checking_outside");
        assert_eq!(Code::known("failed", CONNECT_LINK_STEPS), Code::OTHER, "a falha conta pelo passo em que parou");
    }

    #[test]
    fn machine_move_values_pass_only_through_their_lists() {
        assert_eq!(Event::parse("machine_move"), Some(Event::MachineMove));
        assert_eq!(MoveResult::parse("back_here"), Some(MoveResult::BackHere));
        assert_eq!(Code::known("opening", MOVE_STAGES).as_str(), "opening");
        assert_eq!(Code::known("clone", MOVE_STAGES).as_str(), "clone", "etapa de B que volta no erro dele");
        assert_eq!(Code::known("/home/x/projeto", MOVE_STAGES), Code::OTHER);
        assert_eq!(Code::known("summary", MOVE_CONVERSATIONS).as_str(), "summary");
        assert_eq!(Code::known("resumo", MOVE_CONVERSATIONS), Code::OTHER);
        assert_eq!(move_code("machine_move_package_too_big").as_str(), "machine_move_package_too_big");
        assert_eq!(move_code("session_transfer_busy").as_str(), "session_transfer_busy");
        assert_eq!(move_code("nb recusou: nome em uso"), Code::OTHER);
    }

    #[test]
    fn open_steps_follow_the_diary_names() {
        assert_eq!(OpenStep::from_diary("criar_terminal"), OpenStep::CreateTerminal);
        assert_eq!(OpenStep::from_diary("confiar_pasta"), OpenStep::TrustFolder);
        assert_eq!(OpenStep::from_diary("etapa_nova"), OpenStep::Other);
    }

    #[test]
    fn unknown_code_is_other() {
        assert_eq!(Code::known("x", &["a"]), Code::OTHER);
        assert_eq!(Code::known("a", &["a"]).as_str(), "a");
        assert_eq!(Code::known("Bad", &["Bad"]), Code::OTHER);
        assert_eq!(Code::known("", &[]), Code::OTHER);
        const FIXED: Code = Code::fixed("session.answer");
        assert_eq!(FIXED.as_str(), "session.answer");
        assert_eq!(Code::fixed("Bad"), Code::OTHER);
        assert_eq!(Code::fixed(""), Code::OTHER);
    }

    #[test]
    fn engine_never_leaves_its_name() {
        assert_eq!(model("meu-motor", true), Code::ENGINE);
        assert_eq!(model("opus", true), Code::ENGINE);
        assert_eq!(model("opus", false).as_str(), "opus");
        assert_eq!(model("meu-motor", false), Code::OTHER);
        assert_eq!(model("anthropic/claude-x", false), Code::OTHER);
    }

    #[test]
    fn model_ids_keep_family_and_version_from_the_catalog() {
        let name = |value| model(value, false).as_str();
        assert_eq!(name("claude-opus-5-5"), "opus-5-5");
        assert_eq!(name("claude-opus-5-5-20261001"), "opus-5-5", "a data não é versão");
        assert_eq!(name("opus[1m]"), "opus");
        assert_eq!(name("claude-sonnet-5-5[1m]"), "sonnet-5-5");
        assert_eq!(name("claude-3-5-haiku-20241022"), "haiku");
        assert_eq!(name("claude-fable-5-2"), "fable-5-2");
        assert_eq!(name("claude-opus-9-9"), "opus", "versão nova sai pela família");
        assert_eq!(name("claude-opus-4-8"), "opus", "versão fora do catálogo não vira a vizinha opus-4");
        assert_eq!(name("claude-opus-5"), "opus-5");
        assert_eq!(name("anthropic/claude-sonnet-4.5"), "sonnet-4-5", "formato do OpenRouter");
        assert_eq!(name("gpt-5.5"), "gpt-5.5");
        assert_eq!(name("gpt-5.5-codex"), "gpt-5.5", "variante nova fica com a versão");
        assert_eq!(name("gpt-6.3-sol"), "gpt", "versão nova sai pela família");
        assert_eq!(name("opusplan"), "opusplan");
        assert_eq!(name("gpt-6.1-sol"), "gpt-6.1-sol");
        assert_eq!(name("gpt-6.2-astra"), "gpt-6.2-astra");
        assert_eq!(name("openai-codex/gpt-5.6-luna"), "gpt-5.6-luna", "o omp grava provedor/modelo");
        assert_eq!(name("gpt-7-sol"), "gpt");
        assert_eq!(name("gpt-oss-120b-medium"), "gpt-oss");
        assert_eq!(name("gemini-4-neon-high"), "gemini-4-neon");
        assert_eq!(name("gemini-3-8-flash-low"), "gemini-3.8-flash", "rodapé do terminal do agy");
        assert_eq!(name("gemini-4-hydrogen-xhigh"), "gemini-4-hydrogen");
        assert_eq!(name("gemini-pro-orchestrator-neon"), "gemini-pro-orchestrator");
        assert_eq!(name("gemini-flash-worker-agy"), "gemini-flash-worker");
        assert_eq!(name("gemini-4-neonx"), "gemini");
        assert_eq!(name("kimi-code/k3"), "kimi-k3");
        assert_eq!(name("apikey/k3-256k"), "kimi-k3");
        assert_eq!(name("moonshotai/kimi-k3-free"), "kimi-k3");
        assert_eq!(name("kimi-code/kimi-for-coding-highspeed"), "kimi-for-coding");
        assert_eq!(name("deepseek-v4-flash"), "deepseek");
        assert_eq!(name("Orchestrator (Neon)"), "other", "rótulo de tela não é id");
    }

    /// Causa do `model=other` de toda sessão Codex e Antigravity: sem modelo escolhido o spec é nulo, e `default`
    /// só existia na lista do Claude.
    #[test]
    fn session_without_a_chosen_model_is_default_for_every_agent() {
        assert_eq!(model("default", false).as_str(), "default");
        assert_eq!(model("", false).as_str(), "default");
        assert_eq!(model("  ", false).as_str(), "default");
    }

    #[test]
    fn every_model_value_is_in_the_catalog() {
        for value in ["claude-opus-5-5", "gpt-7-sol", "gemini-4-neon-high", "k3", "qwen3.8-max", "x/y", "Bad Label"] {
            assert!(MODELS.contains(&model(value, false).as_str()), "{value}");
        }
    }

    #[test]
    fn turn_values_close_each_raw_name_and_absence_is_unavailable() {
        assert_eq!(permission(Some("acceptEdits")).as_str(), "accept_edits");
        assert_eq!(permission(Some("danger-full-access")).as_str(), "full_access");
        assert_eq!(permission(Some("yolo")).as_str(), "yolo");
        assert_eq!(permission(Some("modo-novo")), Code::OTHER);
        assert_eq!(permission(None), UNAVAILABLE);
        assert_eq!(model_read(None, false), UNAVAILABLE);
        assert_eq!(model_read(None, true), Code::ENGINE);
        assert_eq!(model_read(Some(""), false).as_str(), "default");
        assert_eq!(tier(Some("default")).as_str(), "standard");
        assert_eq!(tier(Some("fast")).as_str(), "fast");
        assert_eq!(tier(Some(" DEFAULT ")).as_str(), "standard");
        assert_eq!(tier(None), UNAVAILABLE);
        assert_eq!(turn_effort(Some("XHigh")).as_str(), "xhigh");
        assert_eq!(turn_effort(None), UNAVAILABLE);
        assert_eq!(turn_effort(Some("default")).as_str(), "default", "sessão sem esforço escolhido não vira other");
        assert_eq!(flag(Some(true)).as_str(), "true");
        assert_eq!(flag(None), UNAVAILABLE);
        assert_eq!(token_band(None), UNAVAILABLE, "ausente nunca vira zero");
        assert_eq!(token_band(Some(0)).as_str(), "0");
        assert_eq!(token_band(Some(999)).as_str(), "lt1k");
        assert_eq!(token_band(Some(1_000)).as_str(), "lt10k");
        assert_eq!(token_band(Some(10_000_000)).as_str(), "ge10m");
        assert_eq!(MemoryBand::of(0), None, "combinação sem uso não sai");
        assert_eq!(MemoryBand::of(9).map(MemoryBand::as_str), Some("lt10"));
        assert_eq!(MemoryBand::of(12).map(MemoryBand::as_str), Some("lt100"));
        assert_eq!(MemoryBand::of(999).map(MemoryBand::as_str), Some("lt1k"));
        assert_eq!(MemoryBand::of(1_000).map(MemoryBand::as_str), Some("ge1k"));
        assert_eq!(turn_length(std::time::Duration::from_secs(29)).as_str(), "lt30s");
        assert_eq!(turn_length(std::time::Duration::from_secs(300)).as_str(), "lt10m");
        assert_eq!(turn_length(std::time::Duration::from_secs(7200)).as_str(), "ge1h");
    }

    #[test]
    fn every_wire_name_fits_the_receiver_format() {
        let mut names: Vec<&str> = Event::ALL.iter().map(|e| e.as_str()).collect();
        names.extend(Provider::ALL.iter().map(|v| v.as_str()));
        names.extend(Surface::ALL.iter().map(|v| v.as_str()));
        names.extend(ClientKind::ALL.iter().map(|v| v.as_str()));
        names.extend(SenderOrigin::ALL.iter().map(|v| v.as_str()));
        names.extend(MessageSource::ALL.iter().map(|v| v.as_str()));
        names.extend(OpenedBy::ALL.iter().map(|v| v.as_str()));
        names.extend(UpdateStepName::ALL.iter().map(|v| v.as_str()));
        names.extend(UpdateOrigin::ALL.iter().map(|v| v.as_str()));
        names.extend(PeerKind::ALL.iter().map(|v| v.as_str()));
        names.extend(OpenStep::ALL.iter().map(|v| v.as_str()));
        names.extend(StartupStep::ALL.iter().map(|v| v.as_str()));
        names.extend([CLIENT_ROUTES, CONNECT_LINK_STEPS, EFFORTS, CACHE, DICTATION_PROVIDERS, CLIENT_CODES, FAMILIES, ERROR_CLASSES, TARGETS,
            UPDATE_CHECK_RESULTS, SERVER_CODES, WARN_CODES, WARN_MODULES, WARN_CAUSES].concat());
        names.extend(API_ROUTES.iter().map(|(_, code)| *code));
        names.extend(PlacementOutcome::ALL.iter().map(|v| v.as_str()));
        names.extend(PLACEMENT_REASONS);
        names.extend(MoveResult::ALL.iter().map(|v| v.as_str()));
        names.extend([MOVE_STAGES, MOVE_CONVERSATIONS, MOVE_CODES].concat());
        names.extend([LINK_RETURNS, HEALTH_REPLIES, STOP_CAUSES, STEP_EXITS, VOICE_ENDS, MOBILE_SCREENS, PSMUX_MISMATCHES, BROWSER_VERBS].concat());
        names.extend(LogLevel::ALL.iter().map(|v| v.as_str()));
        names.extend(FEATURE_ROUTES.iter().map(|(_, _, code)| *code));
        names.extend([MODELS, TURN_EFFORTS, TIERS, PERMISSIONS, FLAGS].concat());
        names.extend(TurnOutcome::ALL.iter().map(|v| v.as_str()));
        names.extend(MemoryAction::ALL.iter().map(|v| v.as_str()));
        names.extend(MemoryResult::ALL.iter().map(|v| v.as_str()));
        names.extend(MemoryLayer::ALL.iter().map(|v| v.as_str()));
        names.extend(MemoryBand::ALL.iter().map(|v| v.as_str()));
        for (setting, values) in SETTINGS {
            names.push(setting);
            names.extend(values.iter().copied());
        }
        for name in names {
            assert!(is_name(name), "{name}");
        }
        let unique: std::collections::BTreeSet<&str> = Event::ALL.iter().map(|e| e.as_str()).collect();
        assert_eq!(unique.len(), Event::ALL.len());
    }

    #[test]
    fn settings_pass_only_through_their_list() {
        let pair = |name, value| setting(name, value).map(|(s, v)| (s.as_str(), v.as_str()));
        assert_eq!(pair("theme", "dark"), Some(("theme", "dark")));
        assert_eq!(pair("theme", "#ff0000"), Some(("theme", "other")));
        assert_eq!(pair("font", "custom"), Some(("font", "custom")));
        assert_eq!(pair("font", "Fira Code"), Some(("font", "other")), "nome de fonte nunca sai");
        assert_eq!(pair("default_provider", "meu-motor"), Some(("default_provider", "other")));
        assert_eq!(pair("modelo", "opus"), None);
        assert_eq!(pair("row_sidebar_model", "line4"), Some(("row_sidebar_model", "line4")));
        assert_eq!(pair("row_tabs_cost", "line1"), Some(("row_tabs_cost", "other")), "faixa da barra lateral não vale na aba");
        assert_eq!(pair("row_conversations_model", "line4"), Some(("row_conversations_model", "line4")), "a vista Conversas conta como a barra lateral");
        assert_eq!(pair("row_conversations_group_colors", "on"), Some(("row_conversations_group_colors", "on")));
        assert_eq!(pair("row_sidebar_group_lines", "tree"), Some(("row_sidebar_group_lines", "tree")));
        assert_eq!(pair("row_list_group_lines", "none"), Some(("row_list_group_lines", "none")));
        assert_eq!(pair("row_list_cost", "line5"), Some(("row_list_cost", "line5")));
        assert_eq!(pair("row_list_lines", "plus_one"), Some(("row_list_lines", "other")), "a lista do celular conta as linhas que tem");
        assert_eq!(pair("row_sidebar_group_colors", "on"), Some(("row_sidebar_group_colors", "on")));
        assert_eq!(pair("list_current_tool", "off"), Some(("list_current_tool", "off")));
        assert_eq!(pair("row_tabs_row_compact", "on"), None, "a aba não oferece a lista compacta");
        let unique: std::collections::BTreeSet<&str> = SETTINGS.iter().map(|(s, _)| *s).collect();
        assert_eq!(unique.len(), SETTINGS.len());
    }

    #[test]
    fn feature_counts_only_listed_method_and_template() {
        assert_eq!(feature("GET", "/api/sessions/{name}/navegador").map(Code::as_str), Some("session.browser"));
        assert_eq!(feature("GET", "/api/sessions/{name}/history"), None);
        assert_eq!(feature("GET", "/api/sessions/minha-sessao/navegador"), None);
        assert_eq!(feature("PUT", "/api/tags").map(Code::as_str), Some("tags"));
        assert_eq!(feature("GET", "/api/tags"), None);
        assert_eq!(feature("GET", "/api/vault/entries"), None);
        let mut seen = std::collections::BTreeSet::new();
        for (method, template, _) in FEATURE_ROUTES {
            assert!(matches!(*method, "GET" | "POST" | "PUT" | "PATCH" | "DELETE"), "{method}");
            assert!(seen.insert((*method, *template)), "repetida: {method} {template}");
        }
    }

    #[test]
    fn parse_and_fallbacks() {
        assert_eq!(Provider::parse("codex"), Some(Provider::Codex));
        assert_eq!(Provider::parse("Codex"), None);
        assert_eq!(Event::parse("message_sent"), Some(Event::MessageSent));
        assert_eq!(UpdateOrigin::parse("cron").unwrap_or(UpdateOrigin::Other), UpdateOrigin::Other);
        assert_eq!(UpdateStepName::from_stage("baixar"), UpdateStepName::Download);
        assert_eq!(UpdateStepName::from_stage("prova"), UpdateStepName::Other);
        assert_eq!(DimValue::version("0.42.0").as_str(), "0.42.0");
        assert_eq!(DimValue::version("../etc"), DimValue::OTHER);
        assert_eq!(DimValue::version("dev build"), DimValue::OTHER);
        assert_eq!(DimValue::version("0.1.0.9010").as_str(), "0.1.0.9010");
        assert_eq!(DimValue::version("1-cliente-acme"), DimValue::OTHER);
        assert_eq!(DimValue::version("1.2.3-acme"), DimValue::OTHER);
        assert_eq!(DimValue::from(true).as_str(), "true");
        assert_eq!(DimValue::step_id("2026-11-17-atalhos-windows-sem-python").as_str(), "2026-11-17-atalhos-windows-sem-python");
        assert_eq!(DimValue::step_id("2026-11-17-Meu Passo"), DimValue::OTHER);
        assert_eq!(DimValue::step_id("/home/x/2026-11-17-a"), DimValue::OTHER);
        assert_eq!(DimValue::step_id("2026-11-17-"), DimValue::OTHER);
        let long = |n: usize| format!("2026-11-17-{}", "a".repeat(n));
        assert_eq!(DimValue::step_id(&long(53)).as_str(), long(53), "o id inteiro cabe nos 64 do receptor");
        assert_eq!(DimValue::step_id(&long(54)), DimValue::OTHER);
    }

    /// Passo novo de `docs/atualizacoes/` com nome longo demais sairia `other` na falha dele.
    #[test]
    fn every_shipped_update_step_has_a_telemetry_id() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/atualizacoes");
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|ext| ext != "md") { continue; }
            let id = path.file_stem().unwrap().to_string_lossy().into_owned();
            if id == "README" { continue; }
            assert_ne!(DimValue::step_id(&id), DimValue::OTHER, "{id}");
            seen += 1;
        }
        assert!(seen > 10, "sem passos em {}", dir.display());
    }
}
