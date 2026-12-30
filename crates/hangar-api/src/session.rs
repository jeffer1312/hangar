//! Linha da lista de sessões (`SessionInfo`, backend/app/models.py:73).
use serde::{Deserialize, Serialize};
/// A geração pertence à vida observada; arquivos e specs continuam pertencendo à chave.
pub fn runtime_key(lifecycle: Option<&str>) -> Option<&str> {
    let key=lifecycle?.strip_prefix("k:")?;
    if let Some((owner,generation))=key.rsplit_once(":g:")
        && owner.len()==32 && owner.bytes().all(|byte|byte.is_ascii_hexdigit())
        && generation.parse::<u64>().is_ok_and(|generation|generation>0) {return Some(owner);}
    Some(key)
}
use serde_json::{Map, Value};

/// As duas linhas são a mesma vida da sessão, na mesma conta.
pub fn same_life(before: &SessionRow, now: &SessionRow) -> bool {
    let generation = |r: &SessionRow| r.lifecycle_id.clone().or_else(|| r.jsonl.clone());
    generation(before) == generation(now) && before.provider == now.provider && before.conta == now.conta
        && before.codex_home == now.codex_home
}

fn is_zero(n: &u32) -> bool { *n == 0 }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeProviderSwitch {
    pub source: ClaudeProviderSource,
    pub engine: String,
    pub engine_account: String,
    pub engine_binding: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeProviderSource {
    pub lifecycle_id: String,
    pub jsonl: String,
    pub headless: bool,
    pub engine: Option<String>,
    pub engine_account: Option<String>,
    pub engine_binding: Option<String>,
}

/// Campo de `/api/config` com o limite do autocompact do Claude, em milhares de tokens; `null` = o Claude escolhe.
pub const AUTO_COMPACT_KEY: &str = "auto_compact_thousands";
/// Abaixo disto o Claude ignora o limite.
pub const AUTO_COMPACT_FLOOR: u64 = 100_000;
/// O Claude compacta esse tanto antes do limite configurado: o espaço do resumo e a folga dele.
const COMPACT_RESERVE: u64 = 33_000;

/// Onde o Claude compacta com esse limite, que a janela do modelo corta. Em tokens.
pub fn compact_point(limit: u64, window: Option<u64>) -> u64 {
    window.map_or(limit, |window| limit.min(window)).saturating_sub(COMPACT_RESERVE)
}

/// Contexto da sessão Claude lido do transcript, em tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUse {
    pub used: u64,
    pub window: u64,
    /// Onde o Claude compacta sozinho; ausente sem limite configurado ou com o autocompact desligado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_at: Option<u64>,
    /// Sem limite escolhido e com o autocompact ligado: o ponto é do Claude, que não o publica.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compact_auto: bool,
}

/// Janela de uso que vale para o modelo da sessão, dita pelo próprio agente.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsageWindow {
    /// `5h`, `7d` ou `30d`.
    pub label: String,
    pub pct: f64,
    #[serde(default)]
    pub reset_ts: Option<f64>,
}

/// Troca de agente pedida pelo seletor de modelos (`POST /conta` com `when_idle`): espera a sessão
/// ficar livre (`waiting`), troca (`running`) ou falhou (`failed`, com o código). Só existe no Rust.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HandoffState { #[default] Waiting, Running, Failed }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    pub state: HandoffState,
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Mudança de máquina: o id da máquina de destino. Presente = não é troca de agente.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_id: Option<String>,
    /// A fase da mudança em A (`checking` … `failed`), em snake_case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_phase: Option<String>,
    /// O que não voltou quando a mudança falhou.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_undone: Vec<String>,
    /// A outra máquina não respondeu no `opening`: a sessão fica parada aqui.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncertain: bool,
    /// O tamanho do pacote montado, o que de fato é enviado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_bytes: Option<u64>,
    /// Quanto do pacote a outra máquina já recebeu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_bytes: Option<u64>,
}

/// Etiqueta do grupo da sessão: texto curto e chave de cor das etiquetas (`slate`…`violet`), nunca valor de cor.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PairTag {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
}

impl PairTag {
    /// Caracteres do texto, contados como a pessoa os vê na lista.
    pub const MAX_LABEL: usize = 12;

    /// O texto que o servidor aceita, já aparado: até `MAX_LABEL` caracteres, sem quebra de linha nem caractere de controle.
    pub fn label_ok(label: &str) -> bool {
        let label = label.trim();
        label.chars().count() <= Self::MAX_LABEL && !label.chars().any(char::is_control)
    }
}

/// Família da ferramenta em uso, que os clientes traduzem ("Lendo", "Rodando"…). Valor novo cai em `other` neles
/// e aqui: a voz lê a lista de outra máquina, e uma família desconhecida não pode derrubar a lista inteira.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolFamily { Read, Edit, Create, Search, Run, Agent, Mcp, Web, #[serde(other)] Other }

impl ToolFamily {
    /// O nome no JSON, que os clientes usam na chave do texto (`current_tool_<família>`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Read => "read", Self::Edit => "edit", Self::Create => "create", Self::Search => "search", Self::Run => "run",
            Self::Agent => "agent", Self::Mcp => "mcp", Self::Web => "web", Self::Other => "other",
        }
    }
}

/// O que a sessão faz agora, só na linha da lista e só com `working`: rótulo curto, nunca argumento da ferramenta.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CurrentTool {
    pub family: ToolFamily,
    pub name: String,
    #[serde(default)]
    pub target: Option<String>,
}

/// Par de fora do grupo da sessão. `level` é o acesso DESTA sessão sob ele (`full`/`view`);
/// `pending` = o par tem acesso completo e esta sessão ainda não (espera o "Liberar");
/// `requested` = a outra pessoa pediu acesso completo a esta sessão e o dono ainda não respondeu;
/// `person` = quem é, quando o par veio da empresa no Hangar Connect;
/// `down` = a máquina dele não abre daqui: `certificate` (o endereço está sem certificado) ou `offline`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairExternal {
    pub alias: String,
    pub owner: String,
    pub session: String,
    pub address: String,
    pub level: String,
    pub pending: bool,
    #[serde(default)]
    pub requested: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<PairPerson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub down: Option<String>,
}

/// A pessoa da empresa do outro lado de um par ou convite. `display_name` vazio = nome desconhecido: o
/// cliente mostra a conta. A foto não vem aqui: sai da lista de membros pela conta e pela empresa.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairPerson {
    pub account: String,
    #[serde(default)]
    pub display_name: String,
    pub org_slug: String,
}

impl PairPerson {
    /// O nome de exibição, senão a conta.
    pub fn shown_name(&self) -> &str { shown_name(Some(self.display_name.as_str()), &self.account) }
}

/// O nome de exibição sem espaços nas pontas; vazio conta como sem nome.
pub fn display_name(name: Option<&str>) -> Option<&str> { name.map(str::trim).filter(|n| !n.is_empty()) }

/// O nome que aparece de uma pessoa da empresa: o de exibição, senão a conta.
pub fn shown_name<'a>(name: Option<&'a str>, account: &'a str) -> &'a str { display_name(name).unwrap_or(account) }

/// Campos na ordem de models.py, para o JSON sair igual ao `model_dump_json`. `state` e `provider`
/// ficam em texto como no `StateEvent`: valor novo do Python passa adiante igual. Só `name` é
/// obrigatório; o resto tem o padrão do pydantic.
/// Pedido que a sessão abriu pelo `notify_owner`; `at` identifica o pedido.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OwnerAsk {
    pub reason: String,
    pub at: f64,
    /// A resposta que a sessão sugeriu; lista porque versões antigas mandavam mais de uma, e a tela mostra a última.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<String>,
    /// A última resposta e a marca de espera que o pedido cobre na linha; só o servidor usa.
    #[serde(skip)]
    pub behind: (Option<String>, bool),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionRow {
    pub name: String,
    #[serde(default)]
    pub lifecycle_id: Option<String>,
    #[serde(default)]
    pub transfer_id: Option<String>,
    #[serde(default)]
    pub transfer_phase: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub jsonl: Option<String>,
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default)]
    pub headless: bool,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub engine_account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_binding: Option<String>,
    /// Sessão que a bancada de agentes abriu: o cliente a mostra na página da bancada, não na lista de sessões.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bench_env: Option<String>,
    #[serde(default)]
    pub codex_home: Option<String>,
    /// Nível de serviço do Codex (`default`/`priority`): do sidecar, e o snapshot ao vivo vence.
    #[serde(default)]
    pub codex_service_tier: Option<String>,
    #[serde(default)]
    pub conta: Option<String>,
    #[serde(default = "default_state")]
    pub state: String,
    #[serde(default)]
    pub last_activity: Option<f64>,
    #[serde(default)]
    pub last_reply: Option<String>,
    #[serde(default)]
    pub last_reply_at: Option<f64>,
    #[serde(default = "default_tracked")]
    pub tracked: bool,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub worktree: bool,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub worktree_gone: bool,
    #[serde(default)]
    pub git_cwd: Option<String>,
    /// Nome do repositório (a pasta do checkout principal), o mesmo em todas as worktrees dele.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default)]
    pub git_dirty: Option<u32>,
    #[serde(default)]
    pub git_ahead: Option<u32>,
    #[serde(default)]
    pub git_behind: Option<u32>,
    #[serde(default)]
    pub git_added: Option<u32>,
    #[serde(default)]
    pub git_removed: Option<u32>,
    #[serde(default)]
    pub avisos: Vec<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub startup_steps: Vec<String>,
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub pending_questions: u32,
    /// Mensagens esperando a vez na fila do Hangar (as do painel "Na fila"). Zero não vai ao JSON:
    /// cliente e servidor antigos seguem iguais.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub queue_waiting: u32,
    /// A resposta final terminou com opções em letras para o dono escolher (`lettered::awaits_reply`): o cliente a
    /// trata como "Esperando você". O estado segue `idle`, para fila, filha e loop verem a sessão livre. Só existe
    /// no Rust; `false` não vai ao JSON.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub awaiting_reply: bool,
    /// O mesmo na filha ligada, que o pai responde antes do dono: o modo noite a segue quando ninguém responde. Só o servidor usa.
    #[serde(skip)]
    pub awaiting_parent: bool,
    /// A última resposta tem opções em letras, que a conversa mostra com botões, mesmo sem terminar nelas; só o servidor usa.
    #[serde(skip)]
    pub lettered_options: bool,
    /// O pedido ao dono ainda sem resposta, também enquanto a sessão trabalha. Só existe no Rust.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_ask: Option<OwnerAsk>,
    /// Subagentes rodando agora (`list::subagents_count`); zero não vai ao JSON. Só existe no Rust. Vai também ao
    /// convidado da sessão, por token e por login (`list::hub`): é atividade da sessão que ele já vê, como o estado.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub subagents_running: u32,
    /// Começo (segundos desde a época) do subagente rodando mais antigo; ausente quando algum começo é desconhecido.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagents_since: Option<f64>,
    #[serde(default)]
    pub options: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_id: Option<String>,
    /// Formulário da pergunta aberta (`AskUserQuestion`), com o `interaction_id` dele: o card responde pelo
    /// `/answer`, como o passo a passo do chat. Vale também a pergunta segurada pelo plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_form: Option<Value>,
    #[serde(default)]
    pub stalled: bool,
    #[serde(default)]
    pub problema: Option<String>,
    #[serde(default)]
    pub limited: bool,
    #[serde(default)]
    pub limit_reset: Option<String>,
    #[serde(default)]
    pub shared: bool,
    #[serde(default)]
    pub guest_kind: Option<String>,
    /// Só na lista do convidado de par: o pedido de acesso completo dele (`pending`/`declined`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_request: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub then_target: Option<String>,
    #[serde(default)]
    pub status_line: Option<String>,
    #[serde(default)]
    pub context: Option<ContextUse>,
    #[serde(default)]
    pub model: Option<String>,
    /// Esforço em uso (Claude), pela ordem de `list::choices`; os clientes só leem a statusline sem ele.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Custo da sessão em US$ pelo servidor: Claude (transcript × tarifas; ausente em sessão de motor) e OpenCode (o que ele
    /// calcula, com o dos subagentes; ausente quando é zero).
    /// Os clientes só leem o 💵 da statusline sem ele.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    /// Franquia do OpenCode Go e limite de gasto do Console (o mensal sai como `30d`); vazio em quem publica a cota na
    /// statusline ou não a informa.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub usage_windows: Vec<UsageWindow>,
    #[serde(default)]
    pub pair_peers: Option<Vec<String>>,
    #[serde(default)]
    pub pair_external: Option<Map<String, Value>>,
    /// Todos os pares de fora do grupo; `pair_external` fica com o primeiro para cliente antigo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair_externals: Option<Vec<PairExternal>>,
    #[serde(default)]
    pub pair_gid: Option<String>,
    #[serde(default)]
    pub pair_task: Option<String>,
    /// `server_id` da máquina dona do grupo entre máquinas (`fed.owner`); só existe no Rust.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair_owner: Option<String>,
    /// Etiqueta do grupo (a mesma em todos os membros); só existe no Rust.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair_tag: Option<PairTag>,
    /// A ferramenta em uso, saneada (`hangar_transcript::current_tool`); só com `working` e igual em duas voltas da lista.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_tool: Option<CurrentTool>,
    /// Sessão que abriu esta como filha ligada; só vale se ela ainda está no grupo (`pair_peers`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_by: Option<String>,
    /// Pai que esta filha ligada perdeu (fechou ou morreu); ela segue aberta. Só sem `linked_by`. Só existe no Rust.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orphaned_from: Option<String>,
    /// Filha ligada aberta como subagente: fora da lista de sessões, só dentro da conversa de quem a abriu. Só com `linked_by`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subagent: bool,
    /// O nome com que o subagente abriu, que é o da chamada na conversa do pai; ausente se ele não mudou de nome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_as: Option<String>,
    /// Sessão que formou o grupo (`lead` do sidecar), a principal da aba no app; só vale se é esta
    /// ou se ainda está em `pair_peers`. Só existe no Rust.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair_lead: Option<String>,
    /// Servidores MCP criados por plugin (`$.tool.register`): o Claude Code mostra as chamadas deles
    /// sozinhas, e a pele Terminal copia. Só existe no Rust; vazio não vai ao JSON, como no Python.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugin_tool_servers: Vec<String>,
    #[serde(default)]
    pub orq_arbiter: Option<String>,
    #[serde(default)]
    pub loop_status: Option<String>,
    #[serde(default)]
    pub loop_iter: Option<u32>,
    #[serde(default)]
    pub loop_max: Option<u32>,
    #[serde(default)]
    pub plan_name: Option<String>,
    #[serde(default)]
    pub plan_task: Option<u32>,
    #[serde(default)]
    pub plan_task_total: Option<u32>,
    #[serde(default)]
    pub plan_done: Option<u32>,
    #[serde(default)]
    pub plan_total: Option<u32>,
    #[serde(default)]
    pub plan_complete: Option<bool>,
    /// `(feitos, total)` por Task do plano: sai como lista de pares, igual à tupla do pydantic.
    #[serde(default)]
    pub plan_tasks: Option<Vec<(u32, u32)>>,
    #[serde(default)]
    pub plan_hidden: Option<bool>,
    /// Nome sugerido para a sessão de nome genérico, sem "agora não" do dono; só existe no Rust.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename_suggestion: Option<String>,
    /// A sugestão saiu com pouco contexto e se refaz no próximo pedido.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rename_weak: bool,
    /// Texto curto sob o nome no cabeçalho do chat (do spec); sem ele o cliente mostra `pair_task`. Só existe no Rust.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Descrição sugerida junto com `rename_suggestion`, aplicada só se o dono aceitar. Só existe no Rust.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description_suggestion: Option<String>,
    /// Fora da lista principal pela marca do dono ou por tempo parada; só existe no Rust.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden_from_list: bool,
    /// Sem terminal e sem processo vivo: acorda na próxima mensagem. Só existe no Rust.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asleep: bool,
    /// Onde a sessão adormecida reabre ao acordar (`terminal` ou `headless`), quando a marca diz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_surface: Option<String>,
    /// Troca de agente pedida e ainda não concluída; só existe no Rust.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<Handoff>,
    /// O dono desligou o continuar sozinho nesta sessão (marca do spec); só existe no Rust.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_continue_off: bool,
    /// Portas TCP em LISTEN dos processos da sessão, por porta; só a lista do dono as leva.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<PortEntry>,
    /// A tarefa agendada da sessão (a que a abriu ou a que manda nela); só a lista do dono a leva.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled: Option<ScheduledMark>,
}

/// A marca de agendamento da linha. `next_run_at` (RFC 3339) é `null` com a tarefa desligada ou sem próxima execução.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledMark {
    pub task: String,
    pub name: String,
    pub next_run_at: Option<String>,
}

/// Um servidor da sessão: a porta e quem escuta nela (`process` = nome curto do executável).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortEntry {
    pub port: u16,
    pub process: String,
    pub pid: u32,
    /// Outro processo, fora da sessão, também escuta nesta porta: `localhost:<port>` pode cair nele.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
}

fn default_provider() -> String {
    "claude".to_owned()
}

fn default_state() -> String {
    "idle".to_owned()
}

fn default_tracked() -> bool {
    true
}

/// A resposta final da filha ligada volta sozinha a quem a abriu; Pi, omp, Kimi e OpenCode não têm esse retorno.
pub fn reply_returns_to_parent(provider: &str) -> bool {
    matches!(provider, "claude" | "claude-headless" | "codex" | "antigravity")
}
