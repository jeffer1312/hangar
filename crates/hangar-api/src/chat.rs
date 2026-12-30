//! Mensagem da conversa (`ChatEvent`, backend/app/models.py:191).
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

/// `ChatKind` de models.py:9. `Other` guarda o tipo que este crate ainda não conhece: quem lê não
/// quebra e o valor volta igual quando é reenviado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatKind {
    UserMsg,
    AssistantMsg,
    ToolUse,
    ToolResult,
    Thinking,
    Notice,
    Other(String),
}

impl ChatKind {
    pub fn as_str(&self) -> &str {
        match self {
            Self::UserMsg => "user_msg",
            Self::AssistantMsg => "assistant_msg",
            Self::ToolUse => "tool_use",
            Self::ToolResult => "tool_result",
            Self::Thinking => "thinking",
            Self::Notice => "notice",
            Self::Other(kind) => kind,
        }
    }
}

impl From<&str> for ChatKind {
    fn from(kind: &str) -> Self {
        match kind {
            "user_msg" => Self::UserMsg,
            "assistant_msg" => Self::AssistantMsg,
            "tool_use" => Self::ToolUse,
            "tool_result" => Self::ToolResult,
            "thinking" => Self::Thinking,
            "notice" => Self::Notice,
            other => Self::Other(other.to_owned()),
        }
    }
}

// Vazio, como o `String` que o desktop usava antes do crate.
impl Default for ChatKind {
    fn default() -> Self {
        Self::Other(String::new())
    }
}

impl PartialEq<&str> for ChatKind {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl Serialize for ChatKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ChatKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from(String::deserialize(deserializer)?.as_str()))
    }
}

/// Um trecho do `structuredPatch` (`patch` do models.py): linhas com prefixo ` `, `-` ou `+`.
/// Posições em `u32`: o Python recusa o que passa disso, para os dois parsers ficarem iguais.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchHunk {
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<String>,
}

/// Os dois lados do divisor da troca de agente: quem respondia antes e quem responde agora.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffDivider {
    pub from_provider: Option<String>,
    pub from_model: Option<String>,
    pub to_provider: Option<String>,
    pub to_model: Option<String>,
    pub to_effort: Option<String>,
    /// A origem tinha imagens que o novo agente não recebeu.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub images_omitted: bool,
}

/// O que um trecho de raciocínios e chamadas fez, no lugar dele na parte antiga da conversa. O `id` do evento é o do
/// primeiro item do trecho: serve de cursor da página seguinte.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkSummary {
    /// Id do último item do trecho.
    pub to: String,
    pub thoughts: u32,
    pub read: u32,
    pub searched: u32,
    pub edited: u32,
    pub created: u32,
    pub ran: u32,
    pub other: u32,
    pub failures: u32,
    pub memories: u32,
}

/// O pedido que uma tarefa agendada mandou: a tela mostra um cartão no lugar da bolha, e `text` do evento é a versão
/// sem as chaves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskCard {
    pub task_id: String,
    /// Nome da tarefa na hora do envio.
    pub name: String,
    /// `webhook` ou `schedule`. Texto solto: valor novo não pode derrubar a leitura do evento num aplicativo antigo.
    pub source: String,
    /// O horário no formato da lista de tarefas; ausente no webhook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// Nunca vazio: sem o da tarefa, é a primeira frase do pedido.
    pub title: String,
    /// Segundos desde 1970.
    pub sent_at: f64,
}

/// O que a linha fechada mostra do texto que ficou no servidor. Presente, mesmo vazio, diz que o evento veio cortado: a
/// chamada inteira se pede pelo id dela.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiteCall {
    /// Linhas do `result`, que não veio; 0 quando ele era só espaço.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_lines: Option<u32>,
}

/// Campos na ordem de models.py: o JSON sai com as chaves na ordem do `model_dump_json`.
/// Contagens sem sinal porque o Python nunca manda negativo, e são os tipos que o desktop já lia.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatEvent {
    pub kind: ChatKind,
    pub id: String,
    pub text: Option<String>,
    pub tool_name: Option<String>,
    pub tool_input: Option<Map<String, Value>>,
    pub tool_use_id: Option<String>,
    pub result: Option<String>,
    pub is_error: Option<bool>,
    /// Só em `tool_result` de Edit/Write do Claude: os trechos do `structuredPatch`, com a linha real do arquivo.
    pub patch: Option<Vec<PatchHunk>>,
    /// Só em `tool_result` do Agent lançado em segundo plano: o id do subagente, do campo estruturado.
    pub bg_agent_id: Option<String>,
    pub ts: Option<f64>,
    pub cache_read: Option<u64>,
    pub cache_ttl_s: Option<u64>,
    pub desistiu: Option<bool>,
    pub hook_error: Option<String>,
    pub skill: Option<Map<String, Value>>,
    pub orq: Option<Map<String, Value>>,
    pub queued_delivered: Option<bool>,
    pub queued_ts: Option<f64>,
    pub queued_confirmed: Option<bool>,
    /// Aceita com a sessão parada: não está na fila interna do Claude, falta só o registro real.
    pub queued_consumed: Option<bool>,
    pub image_count: Option<u32>,
    /// Só em aviso da CLI do Claude: o mapa presente, mesmo vazio, faz do evento um aviso. `key` é a chave de
    /// ignorar, `subject` o hook e `count` o total de falhas. Não existe no `models.py`: ausente, não sai no JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_meta: Option<Map<String, Value>>,
    /// Só em `queued-<id>` mandada "Na conversa": a bolha fica na conversa, fora do painel da fila. Ausente
    /// no JSON quando não vale, para cliente e goldens antigos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_conversation: Option<bool>,
    /// Só no divisor da troca de agente (`kind: handoff`). Ausente no JSON quando não vale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<HandoffDivider>,
    /// Só em `thinking` do Claude: a frase de andamento que o Claude Code mostra aberta, como fala, e não o
    /// raciocínio. Segue sendo `thinking` para quem procura a última resposta. Ausente no JSON quando não vale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_update: Option<bool>,
    /// Só no aviso `compacted` de compactação automática do Claude: os tokens da conversa quando ela compactou.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacted_tokens: Option<u64>,
    /// Só no resumo de um trecho de ferramentas (`kind: work`), que a página antiga traz a quem pede.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<WorkSummary>,
    /// Só em `user_msg` que uma tarefa agendada mandou. Ausente no JSON quando não vale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_card: Option<TaskCard>,
    /// Só na cauda do `/history` pedida com `lite=1`, em chamada e resultado que perderam texto. Ausente quando não vale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lite: Option<LiteCall>,
    /// Byte logo após a linha do transcript: vira o `id:` do SSE e nunca vai no JSON (`exclude=True`).
    #[serde(skip)]
    pub offset: Option<u64>,
    /// Só em `user_msg` do Claude com vários blocos de texto: o texto de cada bloco, que vira chave de
    /// commit do `/history` além das linhas. Nunca vai no JSON (`exclude=True` no Python).
    #[serde(skip)]
    pub commit_blocks: Option<Vec<String>>,
    /// Só em `user_msg` do Claude sem `ts`: a hora da linha, para casar o pedido de uma tarefa. Nunca vai no JSON: os
    /// aplicativos tratam a mensagem sem `ts` como a digitada.
    #[serde(skip)]
    pub line_ts: Option<f64>,
}

/// Começo do id da nota que mostra um aviso guardado na hora em que ele chegou.
pub const HELD_NOTICE: &str = "notice-";

impl ChatEvent {
    /// Aviso guardado: aparece na conversa, e o agente só o lê com a próxima mensagem.
    pub fn is_held_notice(&self) -> bool {
        self.kind == ChatKind::UserMsg && self.id.strip_prefix("local-").is_some_and(|id| id.starts_with(HELD_NOTICE))
    }

    /// Mensagem que chegou ao agente: encerra o que ele perguntou e abre ou segue um turno. A da fila, a que um hook barrou
    /// e o aviso guardado não chegaram.
    pub fn reached_agent(&self) -> bool {
        self.kind == ChatKind::UserMsg && !self.id.starts_with("queued-") && !self.id.starts_with("held:") && !self.is_held_notice()
    }

    /// A frase de andamento que as telas mostram como fala do agente, fora do bloco de raciocínio.
    pub fn is_progress_update(&self) -> bool {
        self.kind == ChatKind::Thinking && self.progress_update == Some(true) && self.text.as_deref().is_some_and(|t| !t.trim().is_empty())
    }

    /// O que as telas mostram como fala do agente. Quem procura a resposta final usa só `AssistantMsg`.
    pub fn is_agent_speech(&self) -> bool {
        self.kind == ChatKind::AssistantMsg || self.is_progress_update()
    }
}
