use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;

#[non_exhaustive]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ClaudeCustomizationSkill {
    pub name: String,
    #[serde(default)] pub description: String,
    pub enabled: bool,
    #[serde(default)] pub blocked: bool,
}

#[non_exhaustive]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ClaudeCustomizationPlugin {
    pub id: String,
    pub name: String,
    #[serde(default)] pub description: String,
    pub enabled: bool,
    #[serde(default)] pub skills: Vec<ClaudeCustomizationSkill>,
}

#[non_exhaustive]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ClaudeCustomizationCatalog {
    pub plugins: Vec<ClaudeCustomizationPlugin>,
    pub skills: Vec<ClaudeCustomizationSkill>,
    #[serde(default)] pub warnings: Vec<String>,
}

#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ClaudeCustomizations {
    pub plugins: std::collections::BTreeMap<String, bool>,
    pub skills: std::collections::BTreeMap<String, bool>,
    pub blocked_skills: Vec<String>,
}

/// `GET /api/plugins` e a resposta de toda mudança da página Plugins (o `result` vem à parte).
#[non_exhaustive]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginsState {
    pub plugins: Vec<InstalledPlugin>,
    pub marketplaces: Vec<PluginMarketplace>,
    #[serde(default)] pub checked_at: Option<String>,
}

#[non_exhaustive]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct InstalledPlugin {
    pub id: String,
    pub name: String,
    pub marketplace: String,
    pub version: String,
    pub last_updated: String,
    pub enabled: bool,
    #[serde(default)] pub available_version: Option<String>,
    /// Falso na fonte externa: a versão nova só aparece ao atualizar.
    #[serde(default)] pub update_known: bool,
    #[serde(default)] pub description: Option<String>,
}

#[non_exhaustive]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginMarketplace {
    pub name: String,
    pub source_label: String,
    #[serde(default)] pub last_updated: Option<String>,
    #[serde(default)] pub auto_update: bool,
    #[serde(default)] pub auto_update_editable: bool,
    #[serde(default)] pub builtin: bool,
}

#[non_exhaustive]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct AvailablePlugin {
    pub id: String,
    pub name: String,
    pub marketplace: String,
    #[serde(default)] pub version: Option<String>,
    #[serde(default)] pub description: Option<String>,
}

#[non_exhaustive]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginDetails {
    pub inventory: PluginInventory,
    #[serde(default)] pub always_on_tokens: Option<u64>,
}

#[non_exhaustive]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginInventory {
    #[serde(default)] pub skills: Option<u32>,
    #[serde(default)] pub agents: Option<u32>,
    #[serde(default)] pub hooks: Option<u32>,
    #[serde(default)] pub mcp: Option<u32>,
    #[serde(default)] pub lsp: Option<u32>,
}

/// O `result` de uma mudança: `outcome` do `update` é `up_to_date` ou `updated`.
#[non_exhaustive]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginOperation {
    pub outcome: String,
    #[serde(default)] pub new_version: Option<String>,
}

// Os formatos da conversa vêm do crate que o hangar-server também usa; os nomes antigos ficam para o
// resto do app não mudar.
pub use hangar_api::chat::{ChatEvent, PatchHunk};
pub use hangar_api::preview::PreviewEvent as Preview;
pub use hangar_api::state::{ShellVivo as ShellAlive, StateEvent as SessionState};
/// `pair_tag` e `current_tool` da linha, os tipos do servidor.
pub use hangar_api::session::{CurrentTool, PairPerson, PairTag as GroupTag, ScheduledMark, ToolFamily};

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ContextUse {
    pub used: f64,
    pub window: f64,
    #[serde(default)] pub compact_at: Option<f64>,
    #[serde(default)] pub compact_auto: bool,
}

/// `at`: a hora em que o pedido abriu.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct OwnerAsk { pub reason: String, pub at: f64, #[serde(default)] pub replies: Vec<String> }

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct SessionInfo {
    pub name: String,
    pub cwd: Option<String>,
    pub jsonl: Option<String>,
    pub lifecycle_id: Option<String>,
    pub transfer_id: Option<String>,
    pub transfer_phase: Option<String>,
    #[serde(default)] pub provider: String,
    #[serde(default)] pub avisos: Vec<String>,
    pub engine: Option<String>,
    pub engine_account: Option<String>,
    pub engine_binding: Option<String>,
    #[serde(default)] pub headless: bool,
    #[serde(default)] pub state: String,
    pub tracked: Option<bool>,
    pub question: Option<String>,
    pub options: Option<Vec<String>>,
    #[serde(default)] pub interaction_id: Option<String>,
    /// Formulário da pergunta aberta (`AskUserQuestion`, também a segurada pelo plugin), com o ID dele: o
    /// passo a passo responde pelo `/answer` logo ao abrir a sessão, sem esperar o stream.
    #[serde(default)] pub ask_form: Option<Value>,
    /// Perguntas esperando resposta fora do terminal (as assíncronas do Codex); a aba mostra "? N".
    #[serde(default)] pub pending_questions: u32,
    /// Mensagens no painel "Na fila" desta sessão; servidor antigo não manda, e fica zero.
    #[serde(default)] pub queue_waiting: u32,
    /// A resposta final terminou com opções em letras para a pessoa escolher; o estado segue `idle`. Servidor antigo não
    /// manda, e fica falso.
    #[serde(default)] pub awaiting_reply: bool,
    /// Pedido que a sessão abriu para a pessoa e segue sem resposta, também com ela trabalhando.
    #[serde(default)] pub owner_ask: Option<OwnerAsk>,
    /// Subagentes rodando agora, pela lista do servidor; servidor antigo não manda, e fica zero.
    #[serde(default)] pub subagents_running: u32,
    /// Começo (segundos desde a época) do subagente rodando mais antigo, quando o servidor sabe.
    #[serde(default)] pub subagents_since: Option<f64>,
    pub problema: Option<String>,
    pub label: Option<String>,
    #[serde(default)] pub startup_steps: Vec<String>,
    pub last_activity: Option<f64>,
    pub branch: Option<String>,
    pub git_added: Option<i64>,
    pub git_removed: Option<i64>,
    pub git_dirty: Option<i64>,
    /// Commits a enviar / a trazer do upstream: o "↑N ↓M" da linha.
    pub git_ahead: Option<i64>,
    pub git_behind: Option<i64>,
    pub status_line: Option<String>,
    /// Contexto da sessão Claude lido do transcript pelo backend; vale quando a linha não o traz.
    #[serde(default)] pub context: Option<ContextUse>,
    /// Id do modelo em uso na sessão Claude, resolvido pelo backend; vale quando a linha não traz o nome.
    pub model: Option<String>,
    /// Esforço em uso na sessão Claude, resolvido pelo backend; vence o da linha.
    pub effort: Option<String>,
    /// Custo da sessão Claude em US$ calculado pelo backend; vence o 💵 da linha.
    pub cost_usd: Option<f64>,
    /// Janelas de uso que valem para o modelo da sessão OpenCode; vencem as da linha.
    #[serde(default)] pub usage_windows: Vec<hangar_api::session::UsageWindow>,
    pub codex_service_tier: Option<String>,
    pub loop_status: Option<String>,
    pub loop_iter: Option<u32>,
    pub loop_max: Option<u32>,
    pub limited: Option<bool>,
    pub limit_reset: Option<String>,
    /// Sessão que recebe um prompt quando esta terminar (`PUT …/then`).
    pub then_target: Option<String>,
    /// Conta que a sessão usa ("claude:<pasta>", "codex:<pasta>"): selo da linha e id da lista de contas.
    pub conta: Option<String>,
    /// Id da conta Codex da sessão, o mesmo das listas de contas; ausente na conta padrão.
    #[serde(default)] pub codex_account: Option<String>,
    /// Sessão aberta pela Bancada de agentes (o ambiente dela): fica fora das listas e aparece só na página da bancada.
    #[serde(default)] pub bench_env: Option<String>,
    /// Pasta da conta Claude com que a sessão abriu; só a resposta da criação traz.
    #[serde(default)] pub config_dir: Option<String>,
    pub last_reply: Option<String>,
    pub last_reply_at: Option<f64>,
    pub worktree: Option<bool>,
    /// Raiz da worktree onde o agente está agora; `None` fora de worktree.
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub worktree_gone: bool,
    /// Raiz do repositório onde o agente trabalha quando saiu do da pasta de abertura; `None` = o cwd.
    pub git_cwd: Option<String>,
    /// Servidores MCP criados por plugin (`$.tool.register`); a pele Terminal deixa as chamadas deles fora da dobra.
    #[serde(default)]
    pub plugin_tool_servers: Vec<String>,
    /// Membros do grupo de trabalho além dela; `srv::nome` é par de outro servidor.
    pub pair_peers: Option<Vec<String>>,
    /// Id estável do grupo: a lista junta num bloco quem tem o mesmo.
    pub pair_gid: Option<String>,
    /// Tarefa do grupo (ex: ABC-1234 …), o rótulo do cabeçalho do bloco.
    pub pair_task: Option<String>,
    /// Identificador da máquina dona do grupo entre máquinas; `None` = grupo de uma máquina só.
    #[serde(default)] pub pair_owner: Option<String>,
    /// Etiqueta do grupo gravada pela dona; ler por `grouping::header_tag`, que escolhe entre as linhas do grupo.
    #[serde(default)] pub pair_tag: Option<GroupTag>,
    /// Ferramenta em uso agora; o servidor só manda com `working` e depois de igual em duas voltas da lista.
    #[serde(default)] pub current_tool: Option<CurrentTool>,
    /// Sessão que abriu esta como filha ligada; o servidor só manda se ela está em `pair_peers`.
    #[serde(default)] pub linked_by: Option<String>,
    /// Filha ligada fora da lista de sessões, vista só de dentro da conversa do pai; ler por `is_subagent`.
    #[serde(default)] pub subagent: bool,
    /// Nome com que o subagente abriu; ausente se não mudou de nome.
    #[serde(default)] pub opened_as: Option<String>,
    /// Pai que esta filha ligada perdeu (fechou ou morreu); ela segue aberta, sem `linked_by`.
    #[serde(default)] pub orphaned_from: Option<String>,
    /// O dono desligou o continuar sozinho depois de queda passageira nesta sessão.
    #[serde(default)] pub auto_continue_off: bool,
    /// Sessão que formou o grupo (`--pair`/`--link`), na visão da máquina desta; o servidor só manda enquanto vale.
    #[serde(default)] pub pair_lead: Option<String>,
    /// Há convite ativo desta sessão (pendente ou já usado): o 🔗 da linha.
    #[serde(default)] pub shared: bool,
    /// Fora da lista principal (à mão ou pelo automático do servidor); a sessão segue rodando.
    #[serde(default)] pub hidden_from_list: bool,
    /// Oculta e parada, com o processo fechado pelo servidor; a próxima mensagem a reabre na mesma conversa.
    #[serde(default)] pub asleep: bool,
    /// Tarefa agendada que abriu esta sessão ou manda pedidos para ela; servidor antigo não manda.
    #[serde(default)] pub scheduled: Option<ScheduledMark>,
    /// Troca de agente pedida pelo seletor de modelos, esperando o turno acabar, em curso ou que falhou.
    #[serde(default)] pub handoff: Option<hangar_api::session::Handoff>,
    /// Portas em LISTEN dos processos da sessão; só a lista do dono as traz.
    #[serde(default)] pub ports: Vec<hangar_api::session::PortEntry>,
    /// Nome do convidado que criou a sessão; `None` = dono do servidor.
    pub owner: Option<String>,
    /// Só na linha `orq`: a sessão do árbitro atual, que o "Falar com o árbitro" abre.
    pub orq_arbiter: Option<String>,
    /// Task em andamento do plano que a sessão executa, e o total delas.
    pub plan_task: Option<u32>,
    pub plan_task_total: Option<u32>,
    /// Passos feitos e total do plano inteiro.
    pub plan_done: Option<u32>,
    pub plan_total: Option<u32>,
    /// Como o convidado vê esta sessão: "pair" = só leitura.
    #[serde(default)] pub guest_kind: Option<String>,
    /// Só na sessão de outra pessoa: o meu pedido de acesso completo (`pending`/`declined`).
    #[serde(default)] pub access_request: Option<String>,
    /// Par com a sessão de outra pessoa (outra máquina, outro usuário).
    #[serde(default)] pub pair_external: Option<PairExternal>,
    /// Todos os pares de fora do grupo, com o nível desta sessão sob cada um.
    #[serde(default)] pub pair_externals: Option<Vec<PairExternalEntry>>,
    /// Nome que o servidor sugere para a sessão de nome genérico; só vem enquanto não houve "Agora não".
    #[serde(default)] pub rename_suggestion: Option<String>,
    /// A sugestão saiu com pouco contexto: o servidor a refaz no próximo pedido.
    #[serde(default)] pub rename_weak: bool,
    /// Descrição da sessão, escrita no cabeçalho, por um agente ou pelo `ppc`; sem ela o cabeçalho mostra a tarefa do grupo.
    #[serde(default)] pub description: Option<String>,
    /// Descrição que acompanha a sugestão de nome; só é gravada quando a pessoa aceita o nome.
    #[serde(default)] pub description_suggestion: Option<String>,
    /// Só no app: a linha é a sessão de outra pessoa posta dentro do grupo local; nunca vem do servidor.
    #[serde(skip)] pub outside: Option<OutsideMark>,
    /// Campos que este app não leu e ficaram de fora desta linha (`read_session`).
    #[serde(skip)] pub unread: Option<String>,
}

/// Os campos de `raw` que este app lê, e os nomes dos que não lê. `required` são os textos obrigatórios de `T`; o que
/// falta conta como não lido. Só nomes: o erro do serde repete o valor, que pode ser um token.
pub(crate) fn split_fields<T: serde::de::DeserializeOwned>(raw: &Map<String, Value>, required: &[&str]) -> (Map<String, Value>, String) {
    let (good, bad): (Map<String, Value>, Map<String, Value>) = raw.clone().into_iter().partition(|(key, value)| {
        let mut probe: Map<String, Value> = required.iter().map(|field| ((*field).to_owned(), Value::from(""))).collect();
        probe.insert(key.clone(), value.clone());
        T::deserialize(Value::Object(probe)).is_ok()
    });
    let missing = required.iter().copied().filter(|field| !raw.contains_key(*field));
    let bad = bad.keys().map(String::as_str).chain(missing).collect::<Vec<_>>().join(", ");
    (good, bad)
}

/// Uma linha da lista. O campo que este app não lê sai sozinho e fica em `unread`: sem a linha, a sessão viva passaria
/// por fechada. `None` só quando falta o nome.
fn read_session(raw: &Value) -> Option<SessionInfo> {
    if let Ok(session) = SessionInfo::deserialize(raw) { return Some(session); }
    let (good, bad) = split_fields::<SessionInfo>(raw.as_object()?, &["name"]);
    let mut session = SessionInfo::deserialize(Value::Object(good)).ok()?;
    session.unread = Some(bad);
    Some(session)
}

/// A lista de sessões, linha a linha; `None` quando não veio uma lista.
pub fn read_sessions(list: &Value) -> Option<Vec<SessionInfo>> { Some(list.as_array()?.iter().filter_map(read_session).collect()) }

/// A sessão de fora dentro do grupo: `own` é a chave do servidor próprio onde mora o par, e é lá que ele se desfaz.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutsideMark { pub own: String, pub alias: String, pub owner: String }

/// `level`: "full" ou "view"; `pending` = o par tem acesso completo e esta sessão espera o "Liberar".
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct PairExternalEntry {
    pub alias: String,
    pub owner: String,
    pub session: String,
    pub address: String,
    pub level: String,
    pub pending: bool,
    /// A outra pessoa pediu acesso completo a esta sessão e o dono ainda não respondeu.
    #[serde(default)]
    pub requested: bool,
    /// Quem é, quando o par veio da empresa no Hangar Connect; sem ela, vale o nome de sempre (`owner`).
    #[serde(default)]
    pub person: Option<PairPerson>,
}

impl PairExternalEntry {
    /// O nome no selo: a pessoa da empresa, senão quem deu a sessão.
    pub fn shown_name(&self) -> &str { self.person.as_ref().map_or(self.owner.as_str(), PairPerson::shown_name) }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct CliProxyAccount {
    pub account: String,
    pub credential_id: String,
    pub email: String,
    pub label: String,
    pub prefix: Option<String>,
    pub binding: Option<String>,
    pub plan: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct PairExternal { pub alias: String, pub owner: String, pub session: String }

impl SessionInfo {
    /// O aviso de que parte desta linha não foi lida, com os campos.
    pub fn unread_note(&self) -> Option<String> {
        self.unread.as_ref().map(|fields| crate::i18n::tr("session_unread_fields").replace("{campos}", fields))
    }
    /// Onde o git da sessão roda: a worktree do agente, ou o cwd.
    pub fn git_dir(&self) -> Option<&str> { self.git_cwd.as_deref().or(self.cwd.as_deref()) }
    pub fn uses_engine_account(&self) -> bool {
        self.provider == "claude" && self.engine_account.as_deref().is_some_and(|a| !a.is_empty())
    }
    pub fn readable(&self) -> bool { self.tracked != Some(false) && self.jsonl.is_some() }
    /// No OpenCode o terminal é só mais um cliente da conversa: aberto ou não, o chat é direto.
    pub fn direct_chat(&self) -> bool { self.headless || self.provider == "opencode" }
    /// O Kimi e o Antigravity criam o histórico no primeiro envio. A vida gerenciada já identifica o destino.
    pub fn waiting_for_first_input(&self) -> bool {
        matches!(self.provider.as_str(), "kimi" | "antigravity") && self.tracked == Some(false) && self.jsonl.is_none()
            && !self.headless && self.state != "dead" && self.guest_kind.is_none()
            && hangar_api::session::runtime_key(self.lifecycle_id.as_deref()).is_some_and(|key| !key.is_empty())
    }
    pub fn display_state(&self) -> &str {
        if self.provider == "codex" && !self.readable() && !matches!(self.state.as_str(), "awaiting_input" | "dead") { "loading" }
        else { self.shown_state() }
    }
    /// Parada com opções em letras na última resposta: o estado é `idle` (fila, filha e botão de parar a veem livre), mas
    /// quem responde é a pessoa.
    pub fn replied_with_options(&self) -> bool { self.state == "idle" && self.awaiting_reply }
    /// O estado como a pessoa o vê: a parada com opções em letras aparece como "Esperando você". Só para aviso visual;
    /// o que decide se a sessão está ocupada lê `state`.
    pub fn shown_state(&self) -> &str { if self.replied_with_options() { "awaiting_input" } else { &self.state } }
    /// As letras são da resposta final, e não do pedido aberto, que acende a mesma marca.
    pub fn replied_with_letters(&self) -> bool { self.replied_with_options() && self.owner_ask.is_none() }
    /// Esperando a pessoa: pergunta aberta, perguntas pendentes ou opções em letras na resposta final.
    pub fn waits_for_user(&self) -> bool { self.shown_state() == "awaiting_input" || self.pending_questions > 0 }
    /// O nome com que o subagente abriu, que é o da chamada na conversa do pai.
    pub fn opening_name(&self) -> &str { self.opened_as.as_deref().unwrap_or(&self.name) }
    pub fn peers(&self) -> &[String] { self.pair_peers.as_deref().unwrap_or_default() }
    /// Fora de toda lista de sessões. Sem pai ela volta: sem ninguém para mostrá-la, sumiria.
    pub fn is_subagent(&self) -> bool { self.subagent && self.linked_by.as_deref().is_some_and(|parent| !parent.is_empty()) }
    /// O orquestrador sem LLM: tem linha do tempo, mas não recebe mensagem, nome novo, fechar nem interromper.
    pub fn orq(&self) -> bool { self.provider == "orq" }
    /// Tem compositor: a linha `orq` lê a linha do tempo, mas ninguém escreve nela.
    pub fn takes_messages(&self) -> bool {
        (self.readable() || self.waiting_for_first_input()) && !self.orq() && !self.read_only()
    }
    /// A sessão da outra pessoa num par externo: acompanha, sem escrever nem mexer nela.
    pub fn read_only(&self) -> bool { self.guest_kind.as_deref() == Some("pair") }
    /// Pares de fora do grupo; servidor sem `pair_externals` manda só o primeiro, sem nível nem endereço (ver e recado).
    /// Lido a cada quadro: emprestado; só o servidor antigo paga a cópia.
    pub fn outside_pairs(&self) -> std::borrow::Cow<'_, [PairExternalEntry]> {
        if let Some(all) = &self.pair_externals { return std::borrow::Cow::Borrowed(all); }
        self.pair_external.iter().map(|p| PairExternalEntry { alias: p.alias.clone(), owner: p.owner.clone(), session: p.session.clone(),
            level: "view".into(), ..Default::default() }).collect()
    }
    /// O árbitro que esta linha `orq` aponta, entre as sessões da mesma lista.
    pub fn arbiter<'a>(&self, sessions: &'a [SessionInfo]) -> Option<&'a SessionInfo> {
        let name = self.orq_arbiter.as_deref()?;
        sessions.iter().find(|s| s.name == name)
    }
}

/// Resposta de juntar ou sair do grupo (`POST|DELETE …/pair`): o vínculo já mudou; `warning` diz quem não recebeu o aviso.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PairResult { pub warning: Option<String> }

impl PairResult {
    pub fn from_value(value: &Value) -> Self {
        let warning = value.get("warning").filter(|w| !w.is_null()).map(super::warning_text);
        Self { warning }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SkillLoaded {
    pub name: String,
    #[serde(default)] pub body: String,
}

/// Linha da linha do tempo do orquestrador sem LLM, já enriquecida pelo backend (só sessão `orq`).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqEntry {
    /// `advance` | `woke` | `would_drop` | `dropped` | `failed` | `notice`; vazio conta como `notice`.
    #[serde(default)] pub kind: String,
    pub task: Option<u32>,
    pub line: Option<OrqLine>,
    /// `notify` | `orchestrator`.
    pub origin: Option<String>,
    pub sender: Option<String>,
    pub mark: Option<String>,
    #[serde(default)] pub alarm: bool,
    pub rejected_round: Option<u32>,
    #[serde(default)] pub body: String,
    pub question: Option<String>,
    pub parecer: Option<String>,
    pub error: Option<String>,
    pub decided_by: Option<OrqDecidedBy>,
}

/// Frase curta pelo código; código que este app não conhece cai em `Unknown` em vez de derrubar a leitura.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum OrqLine {
    Opened { #[serde(default)] sessions: Vec<OrqSessionRef> },
    Integrated { #[serde(default)] merge: bool },
    Delivered { round: Option<u32>, commit: Option<String> },
    RedBack { executor: Option<String> },
    RedRetry,
    #[serde(other)] Unknown,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqSessionRef {
    #[serde(default)] pub name: String,
    pub provider: Option<String>,
    pub model: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqDecidedBy {
    /// `rule` | `alarm` | `jev` | `regex`.
    #[serde(default)] pub source: String,
    /// `mark` | `orchestrator`.
    pub rule: Option<String>,
    pub jev: Option<OrqJev>,
    pub regex: Option<OrqRegex>,
    pub regex_agreed: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqJev {
    pub mode: Option<String>,
    pub choice: Option<String>,
    pub p: Option<f64>,
    #[serde(default)] pub probs: HashMap<String, Option<f64>>,
    /// Mapa aberto (`context`, `user`, `problem`, `deviation`, ...): o backend pode acrescentar chave.
    pub veto: Option<HashMap<String, Option<f64>>>,
    #[serde(default)] pub held: Vec<String>,
    pub would_drop: Option<bool>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqRegex {
    /// `drop` | `wake`.
    #[serde(default)] pub verdict: String,
    pub category: Option<String>,
}

/// `GET /api/sessions/{name}/orq/panel`.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqPanel {
    #[serde(default)] pub run: String,
    pub metadata: Option<OrqRunMetadata>,
    #[serde(default)] pub gid: String,
    #[serde(default)] pub errors: Vec<OrqFileError>,
    #[serde(default)] pub empty: bool,
    #[serde(default)] pub timing: OrqTiming,
    #[serde(default)] pub tasks: OrqPanelTasks,
    #[serde(default)] pub team: Vec<OrqTeamMember>,
    #[serde(default)] pub decisions: Vec<OrqDecision>,
    #[serde(default)] pub automation: OrqAutomation,
    /// `null` enquanto o backend ainda soma os transcripts.
    pub consumption: Option<OrqConsumption>,
    #[serde(default)] pub integration: OrqIntegration,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqRunMetadata {
    #[serde(default)] pub title: String,
    #[serde(default)] pub plan: String,
    #[serde(default)] pub repo: String,
    pub total_tasks: Option<u32>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqFileError {
    #[serde(default)] pub file: String,
    #[serde(default)] pub error: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqPanelTasks {
    #[serde(default)] pub integrated: u32,
    #[serde(default)] pub total: u32,
    #[serde(default)] pub total_known: bool,
    #[serde(default)] pub rows: Vec<OrqPanelTask>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqPanelTask {
    #[serde(default)] pub n: u32,
    #[serde(default)] pub title: String,
    /// `queued` | `executing` | `in_review` | `rejected` | `approved` | `integrated` | `integration_red`.
    #[serde(default)] pub state: String,
    pub round: Option<u32>,
    #[serde(default)] pub timing: OrqTiming,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqTiming {
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub elapsed_seconds: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqTeamMember {
    #[serde(default)] pub name: String,
    /// `arbiter` | `executor` | `reviewer`.
    #[serde(default)] pub role: String,
    pub task: Option<u32>,
    #[serde(default)] pub current: bool,
    pub last: Option<OrqLast>,
}

/// Último gesto do membro do time: `started` | `delivered` | `approved` | `rejected` | `swapped_in`.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqLast {
    #[serde(default)] pub code: String,
    pub round: Option<u32>,
    pub ts: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqDecision {
    pub task: Option<u32>,
    pub ts: Option<String>,
    #[serde(default)] pub question: String,
    pub parecer: Option<String>,
    #[serde(default)] pub event_id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqAutomation {
    #[serde(default)] pub mode: OrqAutoMode,
    #[serde(default)] pub woke: OrqAutoWoke,
    #[serde(default)] pub alone: OrqAutoAlone,
    #[serde(default)] pub dropped_by_jev: u32,
    #[serde(default)] pub advanced: OrqAutoAdvanced,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqAutoMode {
    /// `on` | `shadow` | `off`.
    pub jev: Option<String>,
    pub regex: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqAutoWoke {
    #[serde(default)] pub total: u32,
    #[serde(default)] pub decisions: u32,
    #[serde(default)] pub alarms: u32,
    #[serde(default)] pub messages: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqAutoAlone {
    #[serde(default)] pub total: u32,
    #[serde(default)] pub opened: u32,
    #[serde(default)] pub integrated: u32,
    #[serde(default)] pub dropped: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqAutoAdvanced {
    #[serde(default)] pub would_drop: u32,
    #[serde(default)] pub disagree: u32,
    #[serde(default)] pub judged: u32,
    pub min_confidence: Option<OrqMinConfidence>,
    #[serde(default)] pub by_rule: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqMinConfidence {
    pub p: Option<f64>,
    pub choice: Option<String>,
    pub ts: Option<String>,
    #[serde(default)] pub text: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqConsumption {
    pub computed_at: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
    #[serde(default)] pub sessions: OrqConsumptionSessions,
    #[serde(default)] pub totals: OrqConsumptionTotals,
    #[serde(default)] pub providers: Vec<OrqConsumptionProvider>,
    #[serde(default)] pub missing_prices: Vec<String>,
    #[serde(default)] pub subagents: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqConsumptionSessions {
    #[serde(default)] pub team: u32,
    #[serde(default)] pub measured: u32,
    /// Nomes do time sem transcript.
    #[serde(default)] pub missing: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqConsumptionTotals {
    #[serde(default)] pub new: u64,
    #[serde(default)] pub cache_read: u64,
    /// `null` quando nenhum modelo tem preço.
    pub usd: Option<f64>,
    #[serde(default)] pub usd_partial: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqConsumptionProvider {
    #[serde(default)] pub provider: String,
    #[serde(default)] pub sessions: u32,
    #[serde(default)] pub new: u64,
    #[serde(default)] pub cache_read: u64,
    pub usd: Option<f64>,
    #[serde(default)] pub models: Vec<OrqConsumptionModel>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqConsumptionModel {
    #[serde(default)] pub model: String,
    #[serde(default)] pub sessions: u32,
    #[serde(default)] pub new: u64,
    #[serde(default)] pub cache_read: u64,
    pub usd: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqIntegration {
    /// `null` quando a execução não registrou o início ou o bloco falhou.
    pub branch: Option<String>,
    pub last: Option<OrqIntegrationLast>,
    /// `green` | `red` | `conflict` | `failed`.
    pub outcome: Option<String>,
    pub red_log: Option<String>,
    #[serde(default)] pub delivery_checks: OrqDeliveryChecks,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqIntegrationLast {
    pub task: Option<u32>,
    pub commit: Option<String>,
    pub ts: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct OrqDeliveryChecks {
    #[serde(default)] pub ok: u32,
    #[serde(default)] pub total: u32,
    /// Números das Tasks com check vermelho.
    #[serde(default)] pub failing: Vec<u32>,
}

/// O aviso que fica no lugar do evento que este app não lê. `fallback` identifica o que veio sem `id`.
pub fn unreadable_event(raw: &Value, fallback: &str) -> ChatEvent {
    ChatEvent {
        kind: "notice".into(),
        id: raw["id"].as_str().map_or_else(|| format!("unreadable-{fallback}"), str::to_owned),
        ts: raw["ts"].as_f64(),
        text: Some(crate::i18n::tr("event_unreadable").replace("{tipo}", raw["kind"].as_str().unwrap_or("?"))),
        // Sem ele a mensagem da fila ficaria pendente para sempre.
        queued_confirmed: raw["queued_confirmed"].as_bool(),
        ..Default::default()
    }
}

/// Os eventos de uma conversa, um a um: o ilegível vira aviso e os outros seguem. `None` quando não veio uma lista.
pub fn read_events(list: &Value) -> Option<Vec<ChatEvent>> {
    Some(list.as_array()?.iter().enumerate()
        .map(|(n, raw)| ChatEvent::deserialize(raw).unwrap_or_else(|_| unreadable_event(raw, &n.to_string()))).collect())
}

/// O que o desktop tira de uma mensagem; o formato em si é o do `hangar-api`.
pub trait ChatEventExt {
    fn queued(&self) -> bool;
    fn body(&self) -> String;
    /// Skill de um notice `skill_loaded`; sem `name` em texto fica sem skill, sem derrubar a mensagem.
    fn loaded_skill(&self) -> Option<SkillLoaded>;
    /// Entrada da linha do tempo de uma sessão `orq`; formato que este app não lê fica sem entrada.
    fn orq_entry(&self) -> Option<OrqEntry>;
}

impl ChatEventExt for ChatEvent {
    fn queued(&self) -> bool { self.id.starts_with("queued-") }
    fn body(&self) -> String {
        self.text.clone().or_else(|| self.result.clone()).unwrap_or_else(|| {
            self.tool_input.as_ref().map(|v| serde_json::to_string_pretty(v).unwrap_or_default()).unwrap_or_default()
        })
    }
    fn loaded_skill(&self) -> Option<SkillLoaded> {
        let skill = self.skill.as_ref()?;
        let name = skill.get("name")?.as_str()?.to_owned();
        let body = skill.get("body").and_then(Value::as_str).unwrap_or_default().to_owned();
        Some(SkillLoaded { name, body })
    }
    fn orq_entry(&self) -> Option<OrqEntry> {
        serde_json::from_value(Value::Object(self.orq.clone()?)).ok()
    }
}

/// Evento SSE `stats`: só turns/steps/in/out são garantidos; o resto aparece quando o backend mede.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Stats {
    #[serde(default)] pub turns: u64,
    #[serde(default)] pub steps: u64,
    #[serde(default)] pub in_tok: u64,
    #[serde(default)] pub out_tok: u64,
    pub llm_ms: Option<f64>,
    pub tool_ms: Option<f64>,
    pub tok_s: Option<f64>,
    pub cache_pct: Option<f64>,
    #[serde(default)] pub cache_read_tok: u64,
    pub ttft_ms: Option<f64>,
    pub tok_s_now: Option<f64>,
    pub tok_s_recent: Option<f64>,
    #[serde(default)] pub tok_s_exact: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct PlanPending {
    #[serde(default)] pub plan: String,
    pub path: Option<String>,
}

/// Plano do Claude sem terminal esperando aprovação, lido do mapa que o estado traz.
pub fn plan_pending(state: &SessionState) -> Option<PlanPending> {
    let pending = state.claude_plan_pending.as_ref()?;
    let text = |key: &str| pending.get(key).and_then(Value::as_str).map(str::to_owned);
    Some(PlanPending { plan: text("plan").unwrap_or_default(), path: text("path") })
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AskOption {
    #[serde(default)] pub label: String,
    #[serde(default)] pub description: String,
    #[serde(default)] pub preview: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AskItem {
    pub id: Option<String>,
    #[serde(default)] pub header: String,
    #[serde(default)] pub question: String,
    #[serde(default)] pub multi_select: bool,
    #[serde(default)] pub options: Vec<AskOption>,
    #[serde(default)] pub is_other: bool,
    #[serde(default)] pub is_secret: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AskPayload {
    pub provider: Option<String>,
    // Valor cru: o Codex recusa id com outro tipo JSON (número × texto).
    pub request_id: Option<Value>,
    #[serde(default)] pub interaction_id: Option<String>,
    #[serde(default)] pub is_async: bool,
    #[serde(default)] pub questions: Vec<AskItem>,
    /// Outras chamadas do mesmo turno esperando depois desta (o Claude Code as abre juntas).
    #[serde(default)] pub more_after: usize,
    /// Antigravity sem terminal: a resposta volta pelo formulário do ACP, que aceita texto livre na múltipla escolha.
    #[serde(default)] pub form: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Delivery {
    pub ok: bool,
    #[serde(default)] pub delivered: bool,
    #[serde(default)] pub consumed: bool,
    #[serde(default)] pub timing_note: Option<String>,
    /// Pedida "Na conversa": `Some(false)` é a fila comum (servidor que não leva o modo a esta sessão ou anterior a ele).
    #[serde(default)] pub conversation: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CommandInfo {
    pub name: String,
    #[serde(default)] pub display: String,
    pub description: Option<String>,
    pub argument_hint: Option<String>,
    #[serde(default)] pub source: String,
    #[serde(default)] pub destructive: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Uploaded {
    pub path: String,
    #[serde(default)] pub frames: Vec<String>,
    pub transcript: Option<String>,
    /// Vídeo que seguiu sem quadros nem fala, e por quê: o envio continua, mas a pessoa precisa saber.
    #[serde(skip)] pub note: Option<MediaGap>,
}

/// Por que a espera de `upload-media` desistiu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaGap {
    /// 404: o servidor não tem mais registro do vídeo (reiniciou no meio).
    Unknown,
    /// Outro 4xx definitivo.
    Refused(u16),
    /// Três minutos sem resposta.
    Timeout,
    /// `done` sem quadros nem fala.
    Empty,
}

impl MediaGap {
    /// Código para o diário: sem texto de tela.
    pub fn code(self) -> String {
        match self {
            MediaGap::Unknown => "unknown".into(),
            MediaGap::Refused(status) => format!("refused_{status}"),
            MediaGap::Timeout => "timeout".into(),
            MediaGap::Empty => "empty".into(),
        }
    }

    /// "vídeo enviado sem quadros/fala: <motivo>".
    pub fn shown(self) -> String {
        let reason = match self {
            MediaGap::Unknown => crate::i18n::tr("attach_video_gap_unknown"),
            MediaGap::Refused(status) => crate::i18n::tr("attach_video_gap_refused").replace("{status}", &status.to_string()),
            MediaGap::Timeout => crate::i18n::tr("attach_video_gap_timeout"),
            MediaGap::Empty => crate::i18n::tr("attach_video_gap_empty"),
        };
        crate::i18n::tr("attach_video_gap").replace("{reason}", &reason)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct UploadFile {
    pub filename: String,
    #[serde(default)] pub size: u64,
    #[serde(default)] pub mtime: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Steered {
    #[serde(default)] pub promoted: bool,
    #[serde(default)] pub confirmed: u32,
    #[serde(default)] pub queued_ids: Vec<String>,
}

// Revisão do trabalho (`work_review/v1`) como a rota da sessão manda: texto e rótulo são do conector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkReviewState { Running, Waiting, Applying, Done }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkReviewTone { Warning, Success, Info }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewBadge { pub text: String, pub tone: WorkReviewTone }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewSteps { pub labels: Vec<String>, pub current: u32 }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewHeadline { pub value: String, pub text: String, #[serde(default)] pub detail: Option<String> }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewProgress { pub label: String, pub done: u64, pub total: u64 }

/// `box` em px do asset: x, y, largura, altura.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewSide {
    pub label: String,
    #[serde(default)] pub value: Option<String>,
    pub asset: String,
    pub width: u32,
    pub height: u32,
    #[serde(default, rename = "box")] pub frame: Option<[u32; 4]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewChoice {
    pub id: String,
    pub label: String,
    #[serde(default)] pub hint: Option<String>,
    #[serde(default)] pub requires_reason: bool,
    #[serde(default)] pub default_reason: Option<String>,
    #[serde(default)] pub reason_prompt: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewDecision {
    pub id: String,
    #[serde(default)] pub tag: Option<String>,
    pub title: String,
    #[serde(default)] pub reason: Option<String>,
    #[serde(default)] pub reason_label: Option<String>,
    #[serde(default)] pub left: Option<WorkReviewSide>,
    #[serde(default)] pub right: Option<WorkReviewSide>,
    pub choices: Vec<WorkReviewChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewResolvedItem { pub title: String, #[serde(default)] pub before: Option<String>, #[serde(default)] pub after: Option<String> }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewResolved { pub label: String, #[serde(default)] pub count: Option<u64>, pub items: Vec<WorkReviewResolvedItem> }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewKeptItem { pub title: String, pub reason: String }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewKept { pub label: String, #[serde(default)] pub count: Option<u64>, pub items: Vec<WorkReviewKeptItem> }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewLink { pub label: String, pub url: String, #[serde(default)] pub local: bool }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReview {
    pub id: String,
    pub title: String,
    #[serde(default)] pub subject: Option<String>,
    pub updated_at: String,
    pub state: WorkReviewState,
    #[serde(default)] pub steps: Option<WorkReviewSteps>,
    #[serde(default)] pub headline: Option<WorkReviewHeadline>,
    #[serde(default)] pub progress: Option<WorkReviewProgress>,
    #[serde(default)] pub badge: Option<WorkReviewBadge>,
    #[serde(default)] pub decisions: Vec<WorkReviewDecision>,
    #[serde(default)] pub resolved: Option<WorkReviewResolved>,
    #[serde(default)] pub kept: Option<WorkReviewKept>,
    #[serde(default)] pub links: Vec<WorkReviewLink>,
}

/// `GET /api/sessions/{nome}/work-review`; `linked: false` chega como `None` em `via`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewResponse {
    pub linked: bool,
    #[serde(default)] pub via: Option<String>,
    #[serde(default)] pub supported: bool,
    #[serde(default)] pub review: Option<WorkReview>,
    /// O que a pessoa marcou nesta rodada e ainda não enviou, guardado no servidor.
    #[serde(default)] pub draft: HashMap<String, WorkReviewDraftPick>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewDraftPick { pub choice: String, #[serde(default)] pub reason: String }

/// Uma linha do evento `work_reviews` da lista do dono.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkReviewSummary {
    pub review_id: String,
    pub state: WorkReviewState,
    #[serde(default)] pub badge: Option<WorkReviewBadge>,
    pub updated_at: String,
}

#[cfg(test)]
mod tests {
    use super::{ChatEvent, ChatEventExt, OrqEntry, OrqLine, OrqPanel, SessionInfo, SessionState, plan_pending, read_events, read_sessions};
    use serde_json::json;

    #[test]
    fn a_session_with_an_unreadable_field_stays_in_the_list_and_says_which() {
        let list = read_sessions(&json!([
            {"name": "api", "state": "idle", "provider": "claude"},
            {"name": "web", "state": "working", "provider": "codex", "queue_waiting": "muitas", "ports": 3},
            {"state": "idle"},
        ])).unwrap();
        assert_eq!(list.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["api", "web"], "sem nome não há linha");
        assert!(list[0].unread_note().is_none());
        assert_eq!((list[1].state.as_str(), list[1].provider.as_str(), list[1].queue_waiting), ("working", "codex", 0));
        let note = list[1].unread_note().unwrap();
        assert!(note.contains("queue_waiting") && note.contains("ports") && !note.contains("muitas"));
        assert!(read_sessions(&json!({"detail": "x"})).is_none());
    }

    #[test]
    fn an_unreadable_event_becomes_a_notice_in_its_place() {
        let events = read_events(&json!([
            {"kind": "user_msg", "id": "1", "text": "oi"},
            {"kind": "tool_use", "id": "2", "ts": 3.0, "text": {"novo": true}},
            {"kind": "assistant_msg", "id": "3", "text": "pronto"},
            {"kind": "user_msg", "id": "queued-4", "text": {"novo": true}, "queued_confirmed": true},
        ])).unwrap();
        assert_eq!(events.iter().map(|e| (e.id.as_str(), e.kind.as_str())).collect::<Vec<_>>(),
            [("1", "user_msg"), ("2", "notice"), ("3", "assistant_msg"), ("queued-4", "notice")]);
        assert!(events[1].ts == Some(3.0) && events[1].body().contains("tool_use"));
        assert_eq!((events[1].queued_confirmed, events[3].queued_confirmed), (None, Some(true)));
    }

    #[test]
    fn session_info_without_plugin_servers_reads_empty() {
        let old: SessionInfo = serde_json::from_value(serde_json::json!({"name": "s"})).unwrap();
        assert!(old.plugin_tool_servers.is_empty());
        let new: SessionInfo = serde_json::from_value(serde_json::json!({"name": "s", "plugin_tool_servers": ["pmedico"]})).unwrap();
        assert_eq!(new.plugin_tool_servers, vec!["pmedico".to_owned()]);
    }

    #[test]
    fn session_reads_worktree_location() {
        let s: SessionInfo = serde_json::from_value(json!({"name": "a", "worktree": true,
            "worktree_path": "/r/hangar-x", "worktree_gone": false})).unwrap();
        assert_eq!(s.worktree_path.as_deref(), Some("/r/hangar-x"));
        let old: SessionInfo = serde_json::from_value(json!({"name": "a"})).unwrap();
        assert!(!old.worktree_gone && old.worktree_path.is_none());
    }

    #[test]
    fn orq_entry_reads_a_real_decision() {
        let entry: OrqEntry = serde_json::from_value(json!({"kind": "woke", "task": 4, "mark": "decisao",
            "parecer": "/home/jefferson/.hangar/orq/2026-09-29-cad3e6fe/pareceres/task-4-r1-revisor.md",
            "question": "Incluir `MessageList.tsx:104` em T4 (passar `ev.text` cru) ou deixar para T11?",
            "body": "…", "origin": "notify", "alarm": false,
            "decided_by": {"source": "rule", "rule": "mark", "jev": null, "regex": null, "regex_agreed": null}})).unwrap();
        assert_eq!(entry.task, Some(4));
        assert_eq!(entry.mark.as_deref(), Some("decisao"));
        let by = entry.decided_by.unwrap();
        assert_eq!(by.source, "rule");
        assert!(by.jev.is_none() && by.regex_agreed.is_none());
        assert!(entry.parecer.unwrap().ends_with("task-4-r1-revisor.md"));
    }

    #[test]
    fn orq_entry_reads_a_dropped_message_with_the_jev() {
        let entry: OrqEntry = serde_json::from_value(json!({"kind": "dropped", "task": null, "body": "ok", "alarm": false,
            "decided_by": {"source": "jev", "rule": null, "regex": {"verdict": "drop", "category": "janela"}, "regex_agreed": true,
                "jev": {"mode": "judge", "choice": "nothing", "p": 0.97, "probs": {"nothing": 0.97, "act": 0.03},
                    "veto": {"context": 0.1, "user": null, "problem": 0.0, "deviation": 0.0}, "held": [],
                    "would_drop": null, "error": null}}})).unwrap();
        let by = entry.decided_by.unwrap();
        let jev = by.jev.unwrap();
        assert_eq!(jev.probs["nothing"], Some(0.97));
        assert_eq!(jev.veto.as_ref().unwrap()["context"], Some(0.1));
        assert_eq!(jev.veto.unwrap()["user"], None);
        assert_eq!(jev.p, Some(0.97));
        assert_eq!(by.regex_agreed, Some(true));
        assert_eq!(by.regex.unwrap().category.as_deref(), Some("janela"));
    }

    #[test]
    fn orq_entry_tolerates_missing_kind_and_null_probability() {
        let entry: OrqEntry = serde_json::from_value(json!({"body": "x",
            "decided_by": {"source": "jev", "jev": {"probs": {"act": null}}}})).unwrap();
        assert_eq!(entry.kind, "");
        assert_eq!(entry.decided_by.unwrap().jev.unwrap().probs["act"], None);
    }

    #[test]
    fn orq_line_unknown_code_does_not_fail() {
        let line: OrqLine = serde_json::from_value(json!({"code": "novo"})).unwrap();
        assert!(matches!(line, OrqLine::Unknown));
        let opened: OrqLine = serde_json::from_value(json!({"code": "opened",
            "sessions": [{"name": "t1", "provider": "claude", "model": "opus"}]})).unwrap();
        assert!(matches!(&opened, OrqLine::Opened { sessions } if sessions[0].name == "t1"));
        let delivered: OrqLine = serde_json::from_value(json!({"code": "delivered", "round": 2, "commit": "3b799e6"})).unwrap();
        assert!(matches!(delivered, OrqLine::Delivered { round: Some(2), .. }));
        assert!(matches!(serde_json::from_value(json!({"code": "red_retry"})).unwrap(), OrqLine::RedRetry));
    }

    #[test]
    fn orq_panel_reads_the_contract() {
        let mut panel = json!({"run": "2026-09-29-cad3e6fe", "gid": "g1", "errors": [{"file": "x.json", "error": "torto"}], "empty": false,
            "tasks": {"integrated": 4, "total": 11, "total_known": true,
                "rows": [{"n": 1, "title": "Backend", "state": "integrated", "round": 1}, {"n": 5, "title": "Web", "state": "queued", "round": null}]},
            "team": [{"name": "arb", "role": "arbiter", "task": null, "current": true,
                "last": {"code": "delivered", "round": 2, "ts": "2026-09-29T21:00:00Z"}}, {"name": "t1", "role": "executor", "task": 5, "current": false, "last": null}],
            "decisions": [{"task": 4, "ts": "2026-09-29T21:00:00Z", "question": "?", "parecer": null, "event_id": "e1"}],
            "automation": {"mode": {"jev": "on", "regex": "shadow"}, "woke": {"total": 5, "decisions": 1, "alarms": 1, "messages": 3},
                "alone": {"total": 6, "opened": 2, "integrated": 3, "dropped": 1}, "dropped_by_jev": 4,
                "advanced": {"would_drop": 2, "disagree": 1, "judged": 7,
                    "min_confidence": {"p": 0.61, "choice": "act", "ts": "2026-09-29T21:00:00Z", "text": "oi"}, "by_rule": 2}},
            "consumption": {"computed_at": "2026-09-29T21:00:00Z", "since": "2026-09-29T18:00:00Z",
                "sessions": {"team": 11, "measured": 7, "missing": ["t1"]},
                "totals": {"new": 12345678901u64, "cache_read": 2, "usd": null, "usd_partial": true},
                "providers": [{"provider": "claude", "sessions": 3, "new": 5, "cache_read": 6, "usd": 1.5,
                    "models": [{"model": "opus", "sessions": 3, "new": 5, "cache_read": 6, "usd": null}]}],
                "missing_prices": ["x"], "subagents": true},
            "integration": {"branch": "main", "last": {"task": 4, "commit": "3b799e6", "ts": "2026-09-29T21:00:00Z"}, "outcome": "green",
                "red_log": null, "delivery_checks": {"ok": 2, "total": 3, "failing": [3, 5]}}});
        let read: OrqPanel = serde_json::from_value(panel.clone()).unwrap();
        assert_eq!(read.tasks.integrated, 4);
        assert_eq!((read.automation.mode.jev.as_deref(), read.automation.mode.regex.as_deref()), (Some("on"), Some("shadow")));
        assert_eq!(read.tasks.rows[1].round, None);
        assert_eq!(read.team[0].last.as_ref().unwrap().code, "delivered");
        assert_eq!(read.automation.advanced.min_confidence.unwrap().p, Some(0.61));
        assert_eq!(read.integration.delivery_checks.failing, [3, 5]);
        assert_eq!(read.integration.branch.as_deref(), Some("main"));
        let use_ = read.consumption.unwrap();
        assert_eq!(use_.totals.new, 12_345_678_901);
        assert!(use_.totals.usd.is_none() && use_.totals.usd_partial);
        assert_eq!(use_.sessions.missing, ["t1"]);
        assert!(use_.providers[0].models[0].usd.is_none());
        panel["consumption"] = json!(null);
        assert!(serde_json::from_value::<OrqPanel>(panel).unwrap().consumption.is_none());
    }

    #[test]
    fn orq_panel_accepts_the_fallback_blocks_with_nulls() {
        // O bloco que falha no backend sai com estes nulls; o estado de erro não pode virar erro de parse.
        let panel = json!({"run": "r", "gid": "", "errors": [{"file": "integration", "error": "x"}], "empty": false,
            "tasks": {"integrated": 0, "total": 0, "total_known": false, "rows": []}, "team": [], "decisions": [],
            "automation": {"mode": {"jev": null, "regex": null}, "woke": {"total": 0, "decisions": 0, "alarms": 0, "messages": 0},
                "alone": {"total": 0, "opened": 0, "integrated": 0, "dropped": 0}, "dropped_by_jev": 0,
                "advanced": {"would_drop": 0, "disagree": 0, "judged": 0, "min_confidence": null, "by_rule": 0}},
            "consumption": null,
            "integration": {"branch": null, "last": null, "outcome": null, "red_log": null,
                "delivery_checks": {"ok": 0, "total": 0, "failing": []}}});
        let read: OrqPanel = serde_json::from_value(panel).unwrap();
        assert!(read.integration.branch.is_none() && read.automation.mode.jev.is_none());
    }

    #[test]
    fn chat_event_without_orq_is_unchanged() {
        let event: ChatEvent = serde_json::from_value(json!({"kind": "notice", "id": "n1", "text": "aviso", "ts": 1.5})).unwrap();
        assert!(event.orq.is_none());
        assert_eq!(event.body(), "aviso");
        let with: ChatEvent = serde_json::from_value(json!({"kind": "notice", "id": "n2", "text": "x",
            "orq": {"kind": "notice", "body": "x"}})).unwrap();
        assert_eq!(with.orq_entry().unwrap().kind, "notice");
    }

    #[test]
    fn unreadable_codex_is_loading_except_for_user_question_or_failure() {
        let mut session: SessionInfo = serde_json::from_value(json!({"name": "codex", "provider": "codex", "state": "idle",
            "startup_steps": ["Preparing", "Starting"]})).unwrap();
        assert_eq!(session.startup_steps, ["Preparing", "Starting"]);
        for state in ["idle", "working"] { session.state = state.into(); assert_eq!(session.display_state(), "loading"); }
        for state in ["awaiting_input", "dead"] { session.state = state.into(); assert_eq!(session.display_state(), state); }
        session.state = "idle".into();
        session.jsonl = Some("/tmp/thread.jsonl".into());
        assert_eq!(session.display_state(), "idle");
        session.jsonl = None;
        session.provider = "claude".into();
        assert_eq!(session.display_state(), "idle");
    }

    #[test]
    fn lettered_reply_waits_for_the_user_but_the_state_stays_idle() {
        let row = |value: serde_json::Value| serde_json::from_value::<SessionInfo>(value).unwrap();
        let old = row(json!({"name": "a", "provider": "claude", "state": "idle"}));
        assert!(!old.awaiting_reply && !old.waits_for_user(), "servidor sem o campo: parada");
        let replied = row(json!({"name": "a", "provider": "claude", "state": "idle", "jsonl": "/t.jsonl", "awaiting_reply": true}));
        assert!(replied.waits_for_user() && replied.replied_with_options());
        assert_eq!((replied.state.as_str(), replied.shown_state(), replied.display_state()), ("idle", "awaiting_input", "awaiting_input"),
            "o estado de verdade segue idle; só o que a pessoa vê muda");
        let working = row(json!({"name": "a", "state": "working", "awaiting_reply": true}));
        assert!(!working.waits_for_user() && working.shown_state() == "working", "trabalhando de novo, a marca velha não vale");
        assert!(row(json!({"name": "a", "state": "awaiting_input"})).waits_for_user());
        assert!(row(json!({"name": "a", "state": "working", "pending_questions": 1})).waits_for_user());
    }

    #[test]
    fn orq_row_reads_the_arbiter_and_finds_it_in_the_list() {
        let orq: SessionInfo = serde_json::from_value(json!({"name": "g1-orq", "provider": "orq", "jsonl": "/r/timeline-x.jsonl",
            "orq_arbiter": "arb"})).unwrap();
        assert!(orq.orq() && orq.readable(), "a linha do tempo é lida como conversa");
        let list = [SessionInfo { name: "arb".into(), ..Default::default() }, orq.clone()];
        assert_eq!(orq.arbiter(&list).map(|s| s.name.as_str()), Some("arb"));
        let old: SessionInfo = serde_json::from_value(json!({"name": "a", "provider": "claude"})).unwrap();
        assert!(!old.orq() && old.orq_arbiter.is_none(), "backend sem o campo continua lendo");
        let gone = SessionInfo { orq_arbiter: Some("sumiu".into()), ..orq };
        assert!(gone.arbiter(&list).is_none(), "árbitro fora da lista: o botão fica desligado");
    }

    #[test]
    fn orq_and_unreadable_claude_rows_do_not_take_the_composer_focus() {
        let orq = SessionInfo { provider: "orq".into(), jsonl: Some("/r/t.jsonl".into()), ..Default::default() };
        assert!(orq.readable() && !orq.takes_messages(), "o compositor da linha `orq` não é desenhado");
        let chat = SessionInfo { provider: "claude".into(), ..orq.clone() };
        assert!(chat.takes_messages());
        assert!(!SessionInfo { jsonl: None, ..chat }.takes_messages());
    }

    #[test]
    fn opencode_chat_is_direct_even_with_its_terminal_open() {
        let row = |provider: &str, headless: bool| SessionInfo { provider: provider.into(), headless, ..Default::default() };
        assert!(row("opencode", false).direct_chat() && row("opencode", true).direct_chat());
        assert!(!row("claude", false).direct_chat() && row("claude", true).direct_chat());
        assert!(!row("antigravity", false).direct_chat());
    }

    #[test]
    fn pair_session_is_read_only() {
        let chat = SessionInfo { provider: "claude".into(), jsonl: Some("/r/t.jsonl".into()), ..Default::default() };
        let ro = SessionInfo { guest_kind: Some("pair".into()), ..chat.clone() };
        assert!(ro.read_only() && !ro.takes_messages());
        assert!(!SessionInfo { guest_kind: Some("share".into()), ..chat }.read_only());
    }

    #[test]
    fn outside_pairs_fall_back_to_the_legacy_single_pair_as_view() {
        use super::{PairExternal, PairExternalEntry};
        let old = SessionInfo { pair_external: Some(PairExternal { alias: "ana".into(), owner: "Ana".into(), session: "Y".into() }), ..Default::default() };
        let got = old.outside_pairs();
        assert_eq!((got.len(), got[0].level.as_str(), got[0].address.as_str(), got[0].pending), (1, "view", "", false));
        let entry = PairExternalEntry { alias: "bia".into(), level: "full".into(), ..Default::default() };
        let new = SessionInfo { pair_externals: Some(vec![entry.clone()]), ..old };
        assert_eq!(new.outside_pairs(), vec![entry], "a lista nova vence o campo antigo");
    }

    #[test]
    fn the_pair_person_is_read_and_names_the_chip() {
        let row: SessionInfo = serde_json::from_value(json!({"name": "api", "pair_externals": [
            {"alias": "a", "owner": "maquina-a", "session": "s", "address": "", "level": "view", "pending": false,
                "person": {"account": "ana", "display_name": "Ana Souza", "org_slug": "acme"}},
            {"alias": "b", "owner": "maquina-b", "session": "s", "address": "", "level": "full", "pending": false,
                "person": {"account": "bia", "display_name": "  ", "org_slug": "acme"}},
            {"alias": "c", "owner": "maquina-c", "session": "s", "address": "", "level": "view", "pending": false}]})).unwrap();
        let pairs = row.outside_pairs();
        assert_eq!(pairs[0].person.as_ref().map(|p| (p.account.as_str(), p.org_slug.as_str())), Some(("ana", "acme")));
        let names: Vec<&str> = pairs.iter().map(|p| p.shown_name()).collect();
        assert_eq!(names, ["Ana Souza", "bia", "maquina-c"], "sem nome vale a conta; sem pessoa, o nome de sempre");
        assert!(pairs[2].person.is_none());
    }

    #[test]
    fn chat_event_from_the_crate_keeps_the_desktop_reading() {
        let event: ChatEvent = serde_json::from_value(json!({"kind": "tipo_futuro", "id": "k1",
            "skill": {"name": "pdf", "path": "/s/pdf/SKILL.md", "body": "# PDF"}, "tool_input": {"command": "ls"}})).unwrap();
        assert_eq!(event.kind, "tipo_futuro");
        assert_eq!(event.loaded_skill().map(|s| (s.name, s.body)), Some(("pdf".to_owned(), "# PDF".to_owned())));
        assert_eq!(event.body(), "{\n  \"command\": \"ls\"\n}");
        let bad_skill: ChatEvent = serde_json::from_value(json!({"kind": "notice", "id": "n", "skill": {"body": "x"}})).unwrap();
        assert!(bad_skill.loaded_skill().is_none(), "skill sem nome não derruba a mensagem");
        let state: SessionState = serde_json::from_value(json!({"session": "s", "state": "idle",
            "claude_plan_pending": {"plan": "# Plano", "path": "/p.md", "tool_use_id": "t"}})).unwrap();
        let plan = plan_pending(&state).unwrap();
        assert_eq!((plan.plan.as_str(), plan.path.as_deref()), ("# Plano", Some("/p.md")));
        assert!(plan_pending(&SessionState::default()).is_none());
    }
}
