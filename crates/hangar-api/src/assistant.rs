//! Contrato do Assistente: mensagens, cartões, rodadas e configuração, comuns ao servidor e ao app nativo.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Anexos por mensagem do dono: o servidor recusa acima disso e os clientes não deixam passar.
pub const MAX_ATTACHMENTS: usize = 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    /// UTC, RFC 3339.
    pub at: String,
    #[serde(default)]
    pub round: Option<String>,
    pub kind: MessageKind,
    pub text: String,
    #[serde(default)]
    pub card: Option<Card>,
    /// O resumo da manhã, gravado por `assistant_post` com `summary: true`.
    #[serde(default)]
    pub summary: bool,
    /// Anexos da mensagem do dono: o nome de cada arquivo em `POST /api/assistant/uploads`, servido por
    /// `GET /api/assistant/uploads/{nome}`.
    #[serde(default)]
    pub attachments: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    Assistant,
    Owner,
    /// A rodada que não achou nada para avisar ("11:00 · nada novo").
    Quiet,
    System,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    #[serde(flatten)]
    pub body: CardBody,
    pub state: CardState,
    #[serde(default)]
    pub error: Option<String>,
    /// A sessão que o cartão de tarefa abriu: pelo Iniciar ou por `assistant_open_session`.
    #[serde(default)]
    pub session: Option<String>,
}

/// O conteúdo do cartão, pelo campo `type`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum CardBody {
    Task {
        title: String,
        /// Vira o pedido da sessão aberta pelo Iniciar.
        context: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        provider: Option<String>,
        #[serde(default)]
        links: Vec<String>,
    },
    Action {
        integration: String,
        tool: String,
        arguments: Value,
        /// Montada pelo servidor a partir dos argumentos, nunca pelo modelo.
        preview: String,
        /// A configuração da integração quando a ação foi proposta: mudou, o Aprovar recusa.
        config_fingerprint: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardState {
    Open,
    Started,
    Approved,
    Sent,
    Uncertain,
    Failed,
    Hidden,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Round {
    pub id: String,
    pub trigger: RoundTrigger,
    /// Desde quando a rodada procura novidades (UTC, RFC 3339).
    #[serde(default)]
    pub since: Option<String>,
    pub started_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
    pub status: RoundStatus,
    #[serde(default)]
    pub account: Option<String>,
    /// Só a ferramenta e os argumentos de cada chamada, nunca o que voltou.
    #[serde(default)]
    pub calls: Vec<RoundCall>,
    /// Rodada do dono: a última mensagem dele que estava no pedido ao começar. Terminada `done`, o que veio até ela
    /// está respondido e os anexos não voltam na rodada seguinte.
    #[serde(default)]
    pub last_owner_message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoundTrigger {
    Schedule,
    Catchup,
    Owner,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoundStatus {
    Running,
    Done,
    Failed,
    Limited,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoundCall {
    pub tool: String,
    pub arguments: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// O Assistente em teste (Configurações › Beta): desligado, nada roda nem aparece, mesmo com `enabled`. O `PUT` sem
    /// o campo mantém o valor gravado.
    pub beta: bool,
    /// O dono já mexeu na configuração: o ligar automático não a muda mais.
    pub configured: bool,
    /// Quando ligou (RFC 3339, UTC); com duas máquinas ligadas, fica a que ligou primeiro.
    pub enabled_at: Option<String>,
    /// "HH:MM" no fuso da máquina.
    pub times: Vec<String>,
    /// Domingo = 0, como nas tarefas agendadas.
    pub weekdays: Vec<u32>,
    pub model: String,
    /// Teto de gasto de cada rodada.
    pub budget_usd: f64,
    /// Só leitura para o app: o `PUT` da configuração ignora este campo; apagar é `DELETE /notes/{id}`.
    pub notes: Vec<Note>,
}

/// Uma integração na tela do Assistente (`GET /api/assistant`). Gmail, Google Agenda e Slack aparecem sempre;
/// a que não existe no servidor vem `not_connected`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Integration {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub logo: Option<IntegrationLogo>,
    pub status: IntegrationState,
    /// Tem ferramenta só de leitura entre as já descobertas: o Assistente consegue ler por ela.
    #[serde(default)]
    pub readable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IntegrationLogo {
    Gmail,
    GoogleCalendar,
    Slack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationState {
    Connected,
    AuthRequired,
    Disabled,
    Error,
    NotConnected,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub text: String,
    pub at: String,
}

impl Settings {
    /// Ligado e no Beta: só assim roda rodada, há próximo horário e a máquina disputa ser a dona.
    #[must_use]
    pub fn active(&self) -> bool {
        self.enabled && self.beta
    }
}

/// A chave da máquina dona: entre as máquinas com `Settings::active`, fica a de menor chave. `enabled_at` ausente
/// vem antes de qualquer data (ligou antes de existir o campo), depois a data, e o nome da máquina desempata.
#[must_use]
pub fn owner_key<'a>(settings: &'a Settings, machine: &'a str) -> (Option<&'a str>, &'a str) {
    (settings.enabled_at.as_deref(), machine)
}

/// `GET /api/assistant`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub settings: Settings,
    /// A máquina que respondeu.
    pub machine: String,
    pub running: bool,
    /// Próxima rodada agendada (RFC 3339, UTC), contada no fuso da máquina; só com `Settings::active`.
    pub next_run_at: Option<String>,
    pub integrations: Vec<Integration>,
}

/// O evento `assistant` do SSE da lista; só o dono recebe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListEvent {
    /// Houve gravação: a tela pede as mensagens depois da última que conhece (`after`). A primeira publicação só conta.
    pub messages_changed: bool,
    pub open_cards: usize,
    /// Há rodada em curso; o evento sai também quando ela começa.
    pub running: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            beta: false,
            configured: false,
            enabled_at: None,
            times: ["08:00", "11:00", "14:00", "17:00", "20:00"]
                .map(String::from)
                .to_vec(),
            weekdays: vec![1, 2, 3, 4, 5],
            model: "sonnet".into(),
            budget_usd: 0.5,
            notes: Vec::new(),
        }
    }
}
