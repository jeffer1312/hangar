use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{CardFields, Schedule};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Target {
    New {
        launch: Value,
        worktree: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
        /// O nome da conversa, com `{{campo}}` do aviso como no pedido; sem ele, o da tarefa.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_name: Option<String>,
    },
    Session {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_key: Option<String>,
        /// A conversa da sessão quando a tarefa foi vinculada: o `/clear` troca a conversa e conserva a chave.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversation: Option<String>,
    },
}

/// Como a conversa executada pela tarefa aparece na lista do dono.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    #[default]
    Visible,
    /// Roda oculta na lista (sem push de "terminou"); conversa nova fecha sozinha ao concluir em silêncio.
    Hidden,
    /// Roda oculta e aparece com push só quando precisar falar com o dono (tool, sinais determinísticos ou Jev).
    HiddenNotify,
}
impl Visibility {
    pub fn is_visible(&self) -> bool {
        matches!(self, Self::Visible)
    }
    pub fn is_hidden(self) -> bool {
        !matches!(self, Self::Visible)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskInput {
    pub name: String,
    pub prompt: String,
    pub enabled: bool,
    pub schedule: Schedule,
    pub target: Target,
    #[serde(default, skip_serializing_if = "Visibility::is_visible")]
    pub visibility: Visibility,
    #[serde(default, skip_serializing_if = "CardFields::is_empty")]
    pub card: CardFields,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub revision: u64,
    #[serde(flatten)]
    pub input: TaskInput,
    pub next_run_at: Option<String>,
    pub last_run_at: Option<String>,
    pub last_status: Status,
    pub last_error: Option<String>,
    pub last_session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub(crate) attempt: Option<String>,
    /// Novas tentativas já marcadas depois de envios que falharam em seguida.
    #[serde(skip_serializing_if = "is_zero", default)]
    pub(crate) retries: u32,
    /// O convidado com login dono da tarefa; `None` é o dono do servidor. Mora na coluna, não no corpo.
    #[serde(skip)]
    pub guest: Option<String>,
}
fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// A linha gravada que esta versão não consegue ler: aparece para a pessoa, que só pode apagá-la.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unreadable {
    pub id: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip)]
    pub guest: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Never,
    Dispatching,
    Sent,
    Failed,
    Uncertain,
    /// A ocorrência não abriu nada: a conversa da execução anterior ainda está aberta.
    Skipped,
}

#[derive(Clone, Debug)]
pub struct Attempt {
    pub task: Task,
    pub id: String,
    /// A base do nome da conversa nova: o `session_name` ou o nome da tarefa, saneado; a abertura acrescenta `-2`… se
    /// estiver em uso.
    pub session_name: String,
    /// A conversa que já atende avisos como este (`continue_by`): a execução segue nela em vez de abrir outra.
    pub linked: Option<Target>,
    /// Pedida pelo "Executar agora": não é repetida nem pulada.
    pub manual: bool,
    /// O aviso de webhook ainda volta sozinho se esta execução falhar.
    pub retries_left: bool,
    /// A sessão que a execução anterior deixou, antes de esta reserva gravar a dela.
    pub previous_session: Option<String>,
    /// O aviso de webhook que esta execução atende; o pedido em `task` já vai montado com ele.
    pub(crate) delivery: Option<i64>,
    /// A chave do vínculo que o resultado grava.
    pub(crate) thread: Option<String>,
    /// O cartão da mensagem na conversa: quem envia o grava antes, com o texto que vai ao agente.
    pub card: hangar_task_cards::Sent,
}

/// A edição: o campo ausente fica como está gravado.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskPatch {
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub enabled: Option<bool>,
    pub schedule: Option<Schedule>,
    pub target: Option<Target>,
    pub visibility: Option<Visibility>,
    /// Troca os dois campos de uma vez; `{}` os tira.
    pub card: Option<CardFields>,
}
impl TaskPatch {
    pub fn apply(self, base: TaskInput) -> TaskInput {
        TaskInput {
            name: self.name.unwrap_or(base.name),
            prompt: self.prompt.unwrap_or(base.prompt),
            enabled: self.enabled.unwrap_or(base.enabled),
            schedule: self.schedule.unwrap_or(base.schedule),
            target: self.target.unwrap_or(base.target),
            visibility: self.visibility.unwrap_or(base.visibility),
            card: self.card.unwrap_or(base.card),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub status: Status,
    pub error: Option<String>,
    pub session: Option<String>,
    /// A tarefa nunca mais pode rodar (o convidado dono foi removido): sai desligada, sem nova tentativa.
    pub disable: bool,
    /// A conversa que recebeu o pedido, para o próximo aviso do mesmo assunto segui-la.
    pub conversation: Option<Target>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for Error {}
impl Error {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            code: "scheduled_task_invalid",
            message: message.into(),
        }
    }
    pub fn request_id() -> Self {
        Self {
            status: 400,
            code: "scheduled_task_invalid",
            message: "O request_id deve ter de 1 a 64 letras, números, _ ou -.".into(),
        }
    }
    pub fn unavailable() -> Self {
        Self {
            status: 503,
            code: "scheduled_tasks_unavailable",
            message: "O armazenamento das tarefas está indisponível.".into(),
        }
    }
    pub fn missing() -> Self {
        Self {
            status: 404,
            code: "scheduled_task_not_found",
            message: "A tarefa não existe mais.".into(),
        }
    }
    /// 409: a falha é desta tarefa, não do armazenamento.
    pub(crate) fn unreadable() -> Self {
        Self {
            status: 409,
            code: "scheduled_task_unreadable",
            message: "Esta versão do Hangar não consegue ler esta tarefa. Atualize a lista para poder apagá-la.".into(),
        }
    }
    pub(crate) fn is_unreadable(&self) -> bool {
        self.code == "scheduled_task_unreadable"
    }
    pub(crate) fn request_conflict() -> Self {
        Self {
            status: 409,
            code: "scheduled_request_conflict",
            message: "Esta criação já foi gravada com outro conteúdo. Atualize a lista e edite a tarefa criada."
                .into(),
        }
    }
    pub fn conflict() -> Self {
        Self {
            status: 409,
            code: "scheduled_revision_conflict",
            message: "A tarefa mudou. Atualize a lista antes de tentar novamente.".into(),
        }
    }
    pub fn not_webhook() -> Self {
        Self {
            status: 409,
            code: "scheduled_task_not_webhook",
            message: "Esta tarefa não roda por webhook.".into(),
        }
    }
}

/// O `/clear` agendado troca a conversa a cada execução: o vínculo fica só na vida da sessão.
pub(crate) fn unbind_clear(input: &mut TaskInput) {
    if input.prompt.split_whitespace().next() == Some("/clear")
        && let Target::Session { conversation, .. } = &mut input.target
    {
        *conversation = None;
    }
}
