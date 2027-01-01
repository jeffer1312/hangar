use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::OpenFacts;

/// Agente da sessão. O `session_write::Provider` (Claude e Codex) é o recorte que o Rust escreve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentProvider { Claude, Codex, Pi, Omp, Kimi, Antigravity, OpenCode }

impl AgentProvider {
    /// Também a ordem de preferência do provedor padrão (`session_defaults.choose_provider`).
    pub const ALL: [AgentProvider; 7] = [Self::Claude, Self::Codex, Self::Pi, Self::Omp, Self::Kimi, Self::Antigravity, Self::OpenCode];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude", Self::Codex => "codex", Self::Pi => "pi", Self::Omp => "omp", Self::Kimi => "kimi",
            Self::Antigravity => "antigravity", Self::OpenCode => "opencode",
        }
    }

    pub fn parse(name: &str) -> Option<Self> { Self::ALL.into_iter().find(|p| p.name() == name) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Surface { Terminal, Headless }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceTier { Default, Priority, Ultrafast }

impl ServiceTier {
    /// Os valores aceitos onde o tier chega como texto (CLI, corpo de rota, catálogo).
    pub const NAMES: [&'static str; 3] = ["default", "priority", "ultrafast"];
    pub fn name(self) -> &'static str { match self { Self::Default => "default", Self::Priority => "priority", Self::Ultrafast => "ultrafast" } }
    /// Fast ou Ultra Fast: os dois só valem em modelo que aceita Fast.
    pub fn is_fast(self) -> bool { self != Self::Default }
}

/// Modos de permissão aceitos pelo lançador de cada agente.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionMode {
    #[serde(rename = "acceptEdits")] AcceptEdits,
    #[serde(rename = "auto")] Auto,
    #[serde(rename = "yolo")] Yolo,
    #[serde(rename = "bypassPermissions")] BypassPermissions,
    #[serde(rename = "manual")] Manual,
    #[serde(rename = "dontAsk")] DontAsk,
    #[serde(rename = "plan")] Plan,
    #[serde(rename = "Ask for approval")] AskForApproval,
    #[serde(rename = "Approve for me")] ApproveForMe,
    #[serde(rename = "Full Access")] FullAccess,
}

impl PermissionMode {
    /// Na ordem do `MODOS_PERMISSAO_CLAUDE`: a mensagem de recusa lista assim.
    pub const CLAUDE: [Self; 6] = [Self::AcceptEdits, Self::Auto, Self::BypassPermissions, Self::Manual, Self::DontAsk, Self::Plan];
    pub const CODEX: [Self; 3] = [Self::AskForApproval, Self::ApproveForMe, Self::FullAccess];
    /// Os modos do `agy` com os nomes do Claude: `manual` é o `default` dele, `bypassPermissions` o
    /// `--dangerously-skip-permissions`.
    pub const ANTIGRAVITY: [Self; 5] = [Self::Manual, Self::AcceptEdits, Self::Auto, Self::Plan, Self::BypassPermissions];
    /// Os modos que o Hangar traduz em regras de permissão da conversa do OpenCode.
    pub const OPENCODE: [Self; 4] = [Self::Manual, Self::AcceptEdits, Self::Plan, Self::BypassPermissions];

    pub fn name(self) -> &'static str {
        match self {
            Self::AcceptEdits => "acceptEdits", Self::Auto => "auto", Self::BypassPermissions => "bypassPermissions",
            Self::Yolo => "yolo", Self::Manual => "manual", Self::DontAsk => "dontAsk", Self::Plan => "plan",
            Self::AskForApproval => "Ask for approval", Self::ApproveForMe => "Approve for me", Self::FullAccess => "Full Access",
        }
    }

    /// Modos que a CLI do Kimi aceita por flag na abertura; sem flag vale a configuração dele.
    pub fn kimi(name: &str) -> Option<Self> {
        [Self::Yolo, Self::Auto].into_iter().find(|mode| mode.name() == name)
    }

    pub fn claude(name: &str) -> Option<Self> { Self::CLAUDE.into_iter().find(|m| m.name() == name) }

    /// O agente age sem pedir aprovação a uma pessoa: bypass, Full Access, o `auto` (classificador do
    /// Claude, `auto` do `agy`, `Never Ask` do Kimi) e o `yolo` do Kimi. Nenhum vale para o convidado.
    /// O `Approve for me` do Codex fica de fora: o sandbox `workspace-write` prende o agente à pasta.
    pub fn acts_alone(self) -> bool { matches!(self, Self::BypassPermissions | Self::FullAccess | Self::Auto | Self::Yolo) }

    /// O nome que algum provedor roda sem pedir aprovação. Nenhum nome age sozinho num e pergunta noutro,
    /// e a tarefa agendada guarda o pedido antes de saber o provedor.
    pub fn named_acts_alone(name: &str) -> bool {
        let parsers: [fn(&str) -> Option<Self>; 4] = [Self::claude, Self::codex, Self::antigravity, Self::kimi];
        parsers.into_iter().any(|parse| parse(name).is_some_and(Self::acts_alone))
    }

    /// O modo de uma sessão de convidado sem escolha: o que pede aprovação. O `agy` com terminal não abre
    /// nele e fica no plano, que não age; Pi, omp e Kimi não recebem modo na abertura.
    pub fn guest_default(provider: AgentProvider, surface: Surface) -> Option<Self> {
        match provider {
            AgentProvider::Claude => Some(Self::Manual),
            AgentProvider::Codex => Some(Self::AskForApproval),
            AgentProvider::Antigravity if surface == Surface::Headless => Some(Self::Manual),
            AgentProvider::Antigravity => Some(Self::Plan),
            AgentProvider::OpenCode => Some(Self::Manual),
            AgentProvider::Pi | AgentProvider::Omp | AgentProvider::Kimi => None,
        }
    }

    pub fn antigravity(name: &str) -> Option<Self> {
        // Aceita também o nome que o `agy --mode` usa.
        let name = match name { "default" => "manual", "accept-edits" => "acceptEdits", other => other };
        Self::ANTIGRAVITY.into_iter().find(|m| m.name() == name)
    }

    pub fn opencode(name: &str) -> Option<Self> { Self::OPENCODE.into_iter().find(|m| m.name() == name) }

    /// Sem diferenciar maiúscula nem espaço nas pontas, como o `sem_terminal.MODOS` do Python.
    pub fn codex(name: &str) -> Option<Self> {
        let name = name.trim();
        Self::CODEX.into_iter().find(|m| m.name().eq_ignore_ascii_case(name))
    }
}

/// De onde vem a conta, credencial e configuração da sessão. Tipo fechado: cada provedor tem a sua.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Account {
    /// Conta padrão do provedor (Claude: a do servidor; Pi, omp e Kimi sem pasta própria).
    Default,
    /// Pasta de conta Claude escolhida; Pi e omp leem a mesma pasta.
    Claude { config_dir: String },
    Codex { account_id: String },
    Omp { profile: String, config_dir: Option<String> },
    /// Conta Google do Antigravity: `None` = a do `~/.gemini`; senão a pasta usada como `GEMINI_HOME`.
    Antigravity {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gemini_home: Option<String>,
    },
    /// Claude num motor do `engines.json`; `account` é a conta ChatGPT fixa do CLIProxyAPI.
    /// `context_window_unknown`: o catálogo do motor não respondeu na abertura; a janela é
    /// relida a cada reabertura (`SessionSpec::refresh_engine_window`).
    Engine {
        name: String, account: Option<String>, config_dir: Option<String>, context_window: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        binding: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        context_window_unknown: bool,
    },
}

impl Account {
    /// Pasta de conta Claude que a sessão lê (`None` = a padrão).
    pub fn config_dir(&self) -> Option<&str> {
        match self {
            Self::Claude { config_dir } => Some(config_dir),
            Self::Omp { config_dir, .. } | Self::Engine { config_dir, .. } => config_dir.as_deref(),
            Self::Default | Self::Codex { .. } | Self::Antigravity { .. } => None,
        }
    }

    /// Pasta `GEMINI_HOME` de conta adicional do Antigravity (`None` = conta padrão `~/.gemini` ou outro provedor).
    pub fn gemini_home(&self) -> Option<&str> {
        match self {
            Self::Antigravity { gemini_home } => gemini_home.as_deref(),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountSource { Explicit, Inherited, Default, Quota }

/// O ambiente de uma sessão da bancada (`hangar-bench`). `Clean`: só harness, modelo e instruções do
/// repositório; `User`: o ambiente de quem roda; `UserNoMemory`: o de quem roda sem a memória de conversas
/// antigas. Todas param no limite sem trocar conta nem agente e não continuam sozinhas: a nota de uma
/// execução não pode depender de outra conta nem de um "continue".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchEnv { Clean, User, UserNoMemory }

impl BenchEnv {
    pub fn name(self) -> &'static str {
        match self { Self::Clean => "clean", Self::User => "user", Self::UserNoMemory => "user_no_memory" }
    }

    /// A marca gravada no sidecar da sessão (`bench_env`). Ausente ou valor desconhecido = sessão normal: a única
    /// leitura do sidecar, para o lançador e o spec remontado não divergirem sobre o que é bancada.
    pub fn of_meta(meta: &Value) -> Option<Self> { Self::deserialize(&meta["bench_env"]).ok() }

    /// Sem memória de conversas antigas: a automática do harness e a privada do Hangar ficam desligadas.
    pub fn memory_off(self) -> bool { self != Self::User }

    /// A recusa (código, texto) do ambiente num agente que não o tem: o limpo e o sem memória só existem no Claude e
    /// no Codex, porque o `agy acp` não desliga as personalizações nem a memória do usuário. A mesma no servidor e na
    /// bancada, que recusa antes de abrir.
    pub fn unsupported_by(self, provider: AgentProvider) -> Option<(&'static str, String)> {
        if matches!(provider, AgentProvider::Claude | AgentProvider::Codex) {
            return None;
        }
        let (code, what, why) = match self {
            Self::User => return None,
            Self::Clean => ("bench_clean_unsupported", "o ambiente limpo", "as personalizações"),
            Self::UserNoMemory => ("bench_no_memory_unsupported", "o ambiente do usuário sem memória", "a memória"),
        };
        Some((code, format!("{what} da bancada não existe no {}: ele não desliga {why} do usuário", provider.name())))
    }
}

impl AccountSource {
    /// `account_source` do `CreatedSessionInfo` (`models.py:224`): só herança e cota aparecem.
    pub fn wire(self) -> Option<&'static str> {
        match self { Self::Inherited => Some("inherited"), Self::Quota => Some("quota"), Self::Explicit | Self::Default => None }
    }
}

/// `ClaudeCustomizationBody`: só plugins, skills e skills bloqueadas; nada de `env` livre.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeCustomizations {
    #[serde(default)]
    pub plugins: IndexMap<String, bool>,
    #[serde(default)]
    pub skills: IndexMap<String, bool>,
    #[serde(default)]
    pub blocked_skills: Vec<String>,
}

/// O código e a frase de quem tenta abrir a bancada sem ser o dono pela tela.
pub const BENCH_OPEN_REFUSED: &str = "bench_open_owner_only";
pub const BENCH_OWNER_ONLY: &str = "só o dono abre sessão da bancada, pela tela da Bancada de agentes";

/// O pedido de abertura no fio: os 23 campos do `CreateBody` (`api.py`) mais `inherit`.
/// Ausente e `null` são casos diferentes onde o Python os distingue: `provider` ausente é o padrão
/// do servidor e `null` é recusado; booleanos não aceitam `null` nem texto.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionOpenRequest {
    /// Omitido: o servidor deriva da pasta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub cwd: String,
    /// No lugar de `cwd`: a pasta do assistente próprio, `<pasta dele>/<name>`, que o servidor cria (`own_assistant`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub assistant_folder: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub new_branch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<String>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub remember_provider: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_binding: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<ServiceTier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_model: Option<String>,
    /// Code Mode experimental do Claude Code (`CLAUDE_CODE_EXPERIMENTAL_CODE_MODE`); só vale para o Claude.
    /// Omitido, vale o padrão do servidor (`session-options.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_customizations: Option<ClaudeCustomizations>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jev: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omp_profile: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headless: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherit: Option<bool>,
    /// Liga a sessão nova à criadora: `true` exige (a falha vira `link_error`), `false` nunca liga, omitido liga onde cabe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<bool>,
    /// Filha ligada que não aparece na lista de sessões enquanto a criadora vive: é vista de dentro da conversa dela.
    #[serde(default, skip_serializing_if = "is_false")]
    pub subagent: bool,
    /// A conta pedida (`config_dir`/`codex_account`) fica mesmo com 95% ou mais de uso.
    #[serde(default, skip_serializing_if = "is_false")]
    pub force_account: bool,
    /// Sessão da bancada: ambiente limpo ou o do usuário, sem troca de conta no limite. Omitido = sessão normal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bench_env: Option<BenchEnv>,
    /// Envelope de leitura da execução da bancada: só com `bench_env`. Em caixa: o pedido viaja nos futuros da
    /// abertura, e o tamanho deles conta para a pilha das threads do tokio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bench_isolation: Option<Box<hangar_bench_isolation::Request>>,
    /// `auto`: o servidor escolhe a máquina (`placement`); id de máquina: abre nela. Omitido, abre aqui.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// A reserva pré-aquecida (`PUT /api/sessions/prewarm`) que esta abertura adota se couber.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prewarm: Option<String>,
    /// O corpo que outra máquina encaminhou pela escolha (`placement::forward::body`): a worktree nasce do remoto
    /// e não abre por cima de mudança local. `machine` igual ao id daqui, pedido direto, não é isso.
    #[serde(default, skip_serializing_if = "is_false")]
    pub placed: bool,
    /// Fora do fio: o nome derivado da pasta que só uma reserva pré-aquecida segura fica para esta
    /// abertura (a reserva sai). A abertura do dono liga; a resolução da própria reserva não.
    #[serde(skip)]
    pub take_reserved_name: bool,
    /// Fora do fio: a conversa retomada mora na pasta desta conta e não muda com ela (Codex), então
    /// a regra dos 95% não a troca.
    #[serde(skip)]
    pub account_bound: bool,
    #[serde(skip)]
    pub resume_existing: bool,
    #[serde(skip)]
    pub resume_engine_binding: Option<String>,
    /// Fora do fio: a sessão nasce com `disableAllHooks`, que desliga também as travas do Hangar (cofre).
    /// Só a sessão de conserto de hook que bloqueia liga; cliente nenhum pede.
    #[serde(skip)]
    pub disable_hooks: bool,
    /// Fora do fio: a base do nome quando `name` falta, no lugar da pasta (a tarefa agendada dá a dela).
    #[serde(skip)]
    pub name_base: Option<String>,
    /// Fora do fio: com `new_branch` e sem `branch`, a branch nova leva o nome decidido para a sessão.
    #[serde(skip)]
    pub branch_from_name: bool,
    /// Fora do fio: a tarefa agendada que abre a sessão; vai ao spec.
    #[serde(skip)]
    pub scheduled_task: Option<String>,
    /// Fora do fio: quem pede é a própria bancada. Só o `POST /api/sessions` liga, pela chave dela; todo outro
    /// caminho fica sem, e o `bench_env` dele é recusado.
    #[serde(skip)]
    pub from_bench: bool,
}

fn is_false(value: &bool) -> bool { !value }

/// Presente vira `Some`; `null` é recusado (o `provider: str` do Pydantic).
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

impl SessionOpenRequest {
    /// A recusa da sessão da bancada que não veio da bancada: a senha do dono não basta, porque o agente usa a mesma.
    pub fn bench_refusal(&self) -> Option<OpenError> {
        (self.bench_env.is_some() && !self.from_bench).then(|| OpenError::new(403, BENCH_OPEN_REFUSED, BENCH_OWNER_ONLY))
    }

    /// Corpo estrito; o que não serve é 422 `erro_corpo_invalido`, sem nada decidido.
    pub fn parse(body: &[u8]) -> Result<Self, OpenError> {
        // Valor primeiro: chave repetida fica com o último valor, como o `json.loads`.
        let mut value: Value = serde_json::from_slice(body).map_err(|e| OpenError::invalid_body(&e.to_string()))?;
        let assistant_folder = value["assistant_folder"] == true;
        if assistant_folder {
            if value.get("cwd").is_some() || value["name"].as_str().is_none() {
                return Err(OpenError::invalid_body("assistant_folder: vai com name e sem cwd"));
            }
            value["cwd"] = json!("");
        }
        let request: Self = serde_json::from_value(value).map_err(|e| OpenError::invalid_body(&e.to_string()))?;
        // `min_length=1` do Pydantic: só o texto vazio cai, espaço passa.
        let short = [("name", request.name.as_ref()), ("cwd", Some(&request.cwd).filter(|_| !assistant_folder)), ("branch", request.branch.as_ref()),
            ("base", request.base.as_ref()), ("creator", request.creator.as_ref()), ("machine", request.machine.as_ref())]
            .into_iter().find(|(_, value)| value.is_some_and(|v| v.is_empty()));
        if let Some((field, _)) = short {
            return Err(OpenError::invalid_body(&format!("{field}: texto vazio")));
        }
        Ok(request)
    }
}

/// Recusa da abertura no envelope do Python: `{"detail": {code, params, msg}}`, ou `{"detail": msg}`
/// nos 400 que o Python manda sem código (`model_args`).
#[derive(Clone, Debug, PartialEq)]
pub struct OpenError {
    pub status: u16,
    pub code: Option<&'static str>,
    pub msg: String,
    pub params: Value,
    /// A causa fechada da recusa (`events::HEALTH` de `erro_criacao_sessao`), só para a telemetria.
    pub cause: Option<&'static str>,
}

impl OpenError {
    pub fn new(status: u16, code: &'static str, msg: impl Into<String>) -> Self {
        Self { status, code: Some(code), msg: msg.into(), params: json!({}), cause: None }
    }

    /// A tarefa da abertura caiu antes de responder.
    pub fn unfinished(msg: &'static str) -> Self { Self::new(500, "erro_criacao_sessao", msg).because("task_panic") }

    pub fn because(mut self, cause: &'static str) -> Self {
        self.cause = Some(cause);
        self
    }

    pub fn with_params(mut self, params: Value) -> Self {
        self.params = params;
        self
    }

    pub fn plain(status: u16, msg: impl Into<String>) -> Self {
        Self { status, code: None, msg: msg.into(), params: json!({}), cause: None }
    }

    pub fn invalid_body(detail: &str) -> Self {
        Self::new(422, "erro_corpo_invalido", format!("Pedido em formato inválido: {detail}"))
    }

    pub fn body(&self) -> Value {
        match self.code {
            Some(code) => hangar_core::http::detail_body(code, &self.msg, self.params.clone()),
            None => json!({"detail": self.msg}),
        }
    }
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}: {}", self.status, self.code.unwrap_or("-"), self.msg)
    }
}

impl std::error::Error for OpenError {}

/// Versão do registro gravado: leitor de versão desconhecida recusa em vez de adivinhar.
pub const SPEC_VERSION: u32 = 1;

/// Worktree pedida; `path` só existe depois que a abertura a cria.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeSpec {
    pub branch: String,
    pub new_branch: bool,
    pub base: Option<String>,
    pub path: Option<String>,
    /// Pedida com `machine` desta máquina (a abertura que outra encaminhou): a worktree parte do remoto
    /// recém-buscado, nunca de uma branch velha daqui nem de pasta com trabalho daqui.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fresh: bool,
    /// A pasta de onde a worktree saiu: com a worktree apagada, a sessão volta a subir nela.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

/// A sessão decidida: nada fica implícito. Ausente em `model`, `effort` e `service_tier` quer dizer
/// "o padrão do binário"; o modo de permissão do Claude e do Codex sai sempre explícito.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionSpec {
    pub version: u32,
    pub key: String,
    pub name: String,
    pub cwd: String,
    pub provider: AgentProvider,
    pub surface: Surface,
    pub account: Account,
    pub account_source: AccountSource,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<ServiceTier>,
    pub permission_mode: Option<PermissionMode>,
    pub subagent_model: Option<String>,
    pub customizations: Option<ClaudeCustomizations>,
    pub jev: bool,
    /// Code Mode experimental do Claude Code; registro anterior ao campo = desligado.
    #[serde(default, skip_serializing_if = "is_false")]
    pub code_mode: bool,
    pub read_only: bool,
    pub worktree: Option<WorktreeSpec>,
    /// O repositório principal quando `cwd` é a raiz de uma worktree que o Hangar não criou: com ela apagada, a sessão
    /// volta a subir nele. Só `record` preenche; a criada pelo Hangar usa `WorktreeSpec::origin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_origin: Option<String>,
    pub creator: Option<String>,
    pub created_at: f64,
    /// A conversa com que a vida de agora nasceu (`--session-id`/`--resume` do Claude, o id do Pi e do
    /// omp, a do Kimi retomado): o restore depois do reboot volta nela.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// O nome veio da pasta (`folder_name`), não de alguém. Ausente = registro anterior à marca: vale o
    /// padrão do nome (`rename_suggestion::is_generic`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_auto: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename_suggestion: Option<String>,
    /// A sugestão saiu com pouco contexto, de uma conversa com este número de pedidos: um pedido a
    /// mais a refaz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename_weak_at: Option<u32>,
    /// "Agora não" do dono: a sugestão não volta nesta sessão.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rename_dismissed: bool,
    /// Texto curto sob o nome no cabeçalho do chat, já normalizado (`normalize_description`). Um escritor
    /// só, a rota `PUT /description`: quem regrava o registro a partir de um spec lido antes conserva o do disco.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Descrição que o modelo sugeriu junto com o nome; some com o nome sugerido (renomear ou "agora não").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description_suggestion: Option<String>,
    /// A descrição já foi definida (manualmente, apagada pelo dono ou preenchida automaticamente): o
    /// preenchimento automático não volta a rodar nem sobrescreve o que o dono apagou.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub description_auto_done: bool,
    /// Nasceu sem hooks (`SessionOpenRequest::disable_hooks`): a reabertura mantém.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hooks_off: bool,
    /// O dono desligou o continuar sozinho depois de queda passageira; propriedade da sessão, não opção
    /// de abertura. Ausente = ligado.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_continue_off: bool,
    /// A tarefa agendada que abriu a sessão: a lista marca a linha enquanto a tarefa existir.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_task: Option<String>,
    /// Sessão da bancada: vale em toda subida (religar, reabrir), não só na abertura.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bench_env: Option<BenchEnv>,
    /// Envelope de leitura da bancada: como o `bench_env`, vale em toda subida.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bench_isolation: Option<Box<hangar_bench_isolation::Request>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeReason { ModeSwitch, AccountSwitch, Bypass, Reload, Resume, RebootRestore, ParkWake, LimitSwitch, Sleep }

/// O que uma reabertura muda; o campo ausente fica como está no spec gravado.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionChange {
    pub reason: ChangeReason,
    pub surface: Option<Surface>,
    pub account: Option<Account>,
    pub permission_mode: Option<PermissionMode>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<ServiceTier>,
}

impl SessionSpec {
    /// Janela do motor que ficou desconhecida é lida de novo; o catálogo ainda fora a deixa
    /// desconhecida, e a sessão abre sem ela, como na criação.
    pub fn refresh_engine_window(&mut self, facts: &dyn OpenFacts) {
        let Account::Engine { name, account, context_window, context_window_unknown: unknown @ true, .. } = &mut self.account else { return };
        let Some(model) = self.model.as_deref().filter(|m| !m.is_empty()) else { return };
        if let Ok(window) = facts.engine_window(name, model, account.as_deref()) {
            *context_window = window;
            *unknown = false;
        }
    }

    /// Read-only estacionada à espera do terminal protegido: trocar de conta a reabre no terminal.
    pub fn parked(&self) -> bool { self.read_only && self.surface == Surface::Headless }

    /// Sessão de convidado aberta pelo spec gravado (restauração, reabertura da caída): o modo que age
    /// sozinho volta ao que pede aprovação. O ausente também, porque cada lançador o troca pelo padrão
    /// dele (Full Access, o da conta, o `auto` do `agy`), e o `manual` do `agy` com terminal, que abre sem flag.
    /// `true` quando trocou o modo.
    pub fn keep_guest_mode(&mut self) -> bool {
        let agy_terminal_manual = self.provider == AgentProvider::Antigravity && self.surface == Surface::Terminal
            && self.permission_mode == Some(PermissionMode::Manual);
        let asks = PermissionMode::guest_default(self.provider, self.surface);
        let changed = (agy_terminal_manual || self.permission_mode.is_none_or(PermissionMode::acts_alone)) && self.permission_mode != asks;
        if changed { self.permission_mode = asks; }
        changed
    }

    /// Reabrir = spec gravado ⊕ mudança.
    pub fn with(&self, change: &SessionChange) -> SessionSpec {
        let mut next = self.clone();
        if let Some(surface) = change.surface { next.surface = surface; }
        if let Some(account) = &change.account { next.account = account.clone(); }
        if let Some(mode) = change.permission_mode { next.permission_mode = Some(mode); }
        if let Some(model) = &change.model { next.model = Some(model.clone()); }
        if let Some(effort) = &change.effort { next.effort = Some(effort.clone()); }
        if let Some(tier) = change.service_tier { next.service_tier = Some(tier); }
        next
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Defaults { pub model: String, pub effort: String, pub permission: String }

/// As opções da tela Beta que a abertura aplica ao que o pedido não disse. Arquivo próprio: o
/// `session-defaults.json` é lido estrito pela versão anterior, e uma chave nova nele a faria recusar
/// toda criação depois de voltar a atualização.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SessionOptions { pub conversation_beta: bool, pub code_mode: bool }
