//! Contrato do Assistente: mensagens, cartões, rodadas e configuração, comuns ao servidor e ao app nativo.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Anexos por mensagem do dono: o servidor recusa acima disso e os clientes não deixam passar.
pub const MAX_ATTACHMENTS: usize = 10;
/// Menções de sessão (`@`) por mensagem do dono.
pub const MAX_MENTIONS: usize = 10;
/// Teto do rótulo amigável de máquina em `SessionMention`.
pub const MENTION_LABEL_MAX: usize = 128;

/// Uma sessão referenciada com `@` numa mensagem do dono, ligada ao alvo canônico dela.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMention {
    /// O texto exato que aparece na mensagem do dono (ex.: `@hangar` ou `@delphi-02::hangar`).
    pub token: String,
    /// O alvo canônico que as tools do Hangar aceitam, relativo à máquina dona (`nome` ou `servidor::nome`).
    pub target: String,
    /// Nome da sessão, sem prefixo de máquina.
    pub name: String,
    /// Id da máquina (peer); `None` = máquina dona do Assistente.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// Rótulo amigável da máquina no momento do envio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_label: Option<String>,
}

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
    /// Sessões referenciadas com `@` na mensagem do dono, com o alvo exato (`nome` ou `servidor::nome`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<SessionMention>,
    /// As pendências que a mensagem mostra (`Pending::id`): no resumo, agrupadas por `PendingKind`; nas outras, em lista.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pendings: Vec<String>,
    /// O que a rodada deixou de fora, para a linha "Deixei de fora" do resumo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filtered: Vec<Filtered>,
    /// Na rodada "nada novo": quantas pendências seguiam abertas quando ela terminou.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_pendings: Option<u32>,
    /// A ação que o Assistente fez (ou tentou) direto, na mensagem `System`: os clientes desenham o cartão dela; o
    /// cliente antigo segue mostrando `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<DoneAction>,
    /// A rodada mudou a aparência: o id que `POST /api/assistant/look/undo` volta, com tudo o que ela mudou. Só vale enquanto
    /// for o `undo` de `GET /api/assistant/look`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_undo: Option<String>,
}

/// O registro de uma ação direta do Assistente. Os clientes montam o título pelo `kind` no idioma deles; os outros
/// campos são dados (nomes, pasta, motivo da falha como o servidor escreveu).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DoneAction {
    pub kind: DoneKind,
    /// O que fica em destaque no título: a sessão, a tarefa, a nota, o destinatário ou a ação na integração.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// O texto que foi junto (recado, mensagem, descrição), cortado.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// A sessão que abriu ou recebeu o recado (`nome` ou `servidor::nome`), para o "Abrir sessão".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Tarefa agendada: a próxima vez que ela roda (UTC, RFC 3339).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Sessão renomeada: o nome de antes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Integração: o nome dela, o id, o logo e a ferramenta.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub integration: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo: Option<IntegrationLogo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// Não deu: o motivo, como o servidor escreveu.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// Deu, com um porém (a sessão abriu sem a ligação pedida): o aviso, como o servidor escreveu.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Saiu sem resposta (o envio pode ter acontecido): o motivo. Nem feita nem falha: confira antes de repetir.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uncertain: Option<String>,
    /// O endereço do que a ação criou ou mudou fora do Hangar (a PM no Help), para o "Abrir no Help".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// O que a ação fez. `Other` é o tipo que este cliente ainda não conhece: ele mostra o título genérico.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoneKind {
    Send,
    NewSession,
    CloseSession,
    RenameSession,
    DescribeSession,
    TaskCreate,
    TaskDelete,
    TaskChange,
    TaskRun,
    TaskEnable,
    TaskDisable,
    Memory,
    /// Mensagem mandada por uma integração (Slack, e-mail).
    Message,
    /// Outra escrita numa integração.
    Integration,
    /// PM criada no Help (pelo `ppc help-pm`).
    HelpCreate,
    /// Comentário numa PM do Help.
    HelpComment,
    #[default]
    #[serde(other)]
    Other,
}

/// Uma pendência: conversa em que a última palavra não é do dono, promessa dele sem entrega, ou sessão do Hangar que
/// precisa dele. Fica gravada entre as rodadas até haver prova de que foi resolvida.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub id: String,
    /// Chave estável do assunto (`slack:<canal>:<thread_ts>`, `gmail:<thread_id>`, `hangar:<sessão>`): o mesmo assunto,
    /// dito de outro jeito, não vira uma segunda pendência.
    pub key: String,
    pub kind: PendingKind,
    /// A integração de onde veio (o id dela), ou `hangar`.
    pub source: String,
    #[serde(default)]
    pub who: Option<String>,
    pub title: String,
    /// Uma linha escrita pelo modelo: onde, há quanto tempo e por que é pendência.
    pub why: String,
    #[serde(default)]
    pub quote: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    /// A última mensagem da outra pessoa no assunto (UTC, RFC 3339); mais nova que a gravada reabre a pendência.
    pub at: String,
    pub state: PendingState,
    /// A sessão que trabalha no assunto (`servidor::nome` ou o nome local).
    #[serde(default)]
    pub session: Option<String>,
    /// O cartão de ação com a resposta pronta.
    #[serde(default)]
    pub reply_card: Option<String>,
    /// O cartão de tarefa que faz o pedido numa sessão.
    #[serde(default)]
    pub task_card: Option<String>,
    /// Até quando ela fica guardada (`Snoozed`); passou, volta a contar como aberta.
    #[serde(default)]
    pub snooze_until: Option<String>,
    /// Por que fechou, escrito pelo modelo ("Você respondeu na DM às 11:20"); fechada pelo dono ou pelo envio, vazio.
    #[serde(default)]
    pub resolved_reason: Option<String>,
    /// A sessão parada que espera a resposta do dono, com as respostas prontas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<PendingAsk>,
    /// Por que ela parece não precisar mais do dono, sem prova para fechar: a tela junta estas para ele tirar de uma vez.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale: Option<String>,
    /// O que outra pessoa ficou de entregar ao dono. Vai com `kind` `waiting`: o app anterior a `OWED_API`, que não conhece o
    /// campo, a lista entre as que esperam o dono em vez de recusar a lista inteira.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owed: Option<Owed>,
    /// O cartão cujo "Já resolvi" a fechou, ou cujo Ignorar guardou a entrega (`owed`): só o Desfazer dele a reabre, e um
    /// envio depois disso tira esse direito.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by_card: Option<String>,
    /// Como ela estava antes do descarte de `resolved_by_card`: o Desfazer dele a devolve assim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_from: Option<PendingBefore>,
    pub created_at: String,
    pub updated_at: String,
}

/// Uma entrega prometida ao dono (`Pending::owed`); quem prometeu é `Pending::who`, e quando, `Pending::at`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owed {
    /// O dia combinado (`AAAA-MM-DD`), quando a pessoa disse um.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    /// Guardada até o prazo passar: o dono ainda não a viu.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
}

/// Teto de `PendingAsk::answers`.
pub const PENDING_ANSWERS_MAX: usize = 3;
/// Teto, em caracteres, do texto que o `POST /pendings/{id}/answer` manda à sessão.
pub const PENDING_ANSWER_MAX: usize = 2000;

/// O que uma sessão parada perguntou ao dono (`Pending::ask`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingAsk {
    /// Quem perguntou: o nome local ou `servidor::nome`.
    pub session: String,
    /// A pergunta em uma linha.
    pub question: String,
    /// As respostas prontas. Uma só: basta um sim, e ela entra no "Responder todas"; mais de uma é escolha do dono.
    #[serde(default)]
    pub answers: Vec<String>,
    /// A resposta da sessão que fez a pergunta, posta pelo servidor: outra no lugar dela, a sessão já andou e a resposta
    /// pronta não vale mais.
    #[serde(default)]
    pub reply: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PendingKind {
    /// Alguém espera resposta ou entrega do dono.
    Waiting,
    /// O dono prometeu algo e não entregou.
    Promised,
    /// Sessão, tarefa agendada ou máquina do Hangar que precisa dele.
    Hangar,
}

/// O estado e o adiamento de uma pendência antes do "Já resolvi" de um cartão.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingBefore {
    pub state: PendingState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snooze_until: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PendingState {
    Open,
    /// Uma sessão trabalha nela: aparece "em andamento" e não pede nada ao dono.
    Working,
    Snoozed,
    Resolved,
    /// "Não me avise disso": não volta nem com mensagem nova.
    Dismissed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filtered {
    pub title: String,
    pub reason: FilteredReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilteredReason {
    Bot,
    /// Só para saber: não pede nada ao dono.
    Fyi,
    /// O dono dispensou o assunto.
    Dismissed,
    Other,
}

/// As opções de `Settings::pending_after_hours`.
pub const PENDING_AFTER_HOURS: [u32; 5] = [1, 2, 4, 8, 24];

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
    /// A sessão que o Iniciar do cartão de tarefa abriu, ou a que recebeu o pedido pelo Mandar (`CardBody::Task::send_to`).
    #[serde(default)]
    pub session: Option<String>,
    /// O que o Iniciar abriu de fato, contado pelo cliente: a conta real (também a automática), a máquina e o agente.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened: Option<Opened>,
    /// Por que o dono descartou o cartão (`CardState::Hidden`); o Desfazer limpa.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed: Option<DismissReason>,
    /// O id deste descarte, dado pelo cliente ou pelo servidor: o Desfazer o cita, e o de um descarte já desfeito não
    /// reabre um descarte posterior do mesmo cartão.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissal: Option<String>,
    /// Chave estável de assunto do cartão: um cartão novo com a mesma chave substitui o anterior, e concluir o
    /// assunto por outro caminho fecha o cartão aberto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic_key: Option<String>,
    /// Prazo de vencimento (UTC, RFC 3339) para cartões de ação novos; `None` em tarefas e cartões criados antes da regra.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// Instante em que o cartão venceu sem aprovação (`state` fica `hidden` por compatibilidade com versões anteriores).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expired_at: Option<String>,
    /// Id do cartão mais novo (ou `"direct"` quando concluído por outro caminho) que substituiu este cartão
    /// (`state` fica `hidden` por compatibilidade com versões anteriores).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
}

impl Card {
    /// O cartão venceu sem aprovação.
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.expired_at.is_some()
    }

    /// O cartão foi substituído por outro mais recente ou concluído por outro caminho.
    #[must_use]
    pub fn is_superseded(&self) -> bool {
        self.superseded_by.is_some()
    }
}

/// Um cartão aberto na lista centralizada (`GET /api/assistant/cards?state=open`), com a mensagem e a data dele.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenCardItem {
    pub message_id: String,
    /// UTC, RFC 3339.
    pub at: String,
    pub card: Card,
}

/// O que o Iniciar do cartão de tarefa abriu de fato. `account` como a lista de contas do agente a identifica.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Opened {
    pub machine: Option<String>,
    pub cwd: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub account: Option<String>,
    /// A conta foi a automática (a de mais folga na hora de abrir): os clientes mostram "· automática" ao lado dela.
    pub account_auto: bool,
}

/// O descarte do dono: "Já resolvi" resolve a pendência ligada, "Não me sugira isso" entra na lista que a rodada não
/// sugere de novo, "Agora não" só esconde.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DismissReason {
    Done,
    Later,
    Never,
}

/// Por que o Assistente escolheu cada parte da frase de abertura; cada uma até `TASK_REASON_MAX` caracteres.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskReasons {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

impl TaskReasons {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.machine.is_none() && self.cwd.is_none() && self.agent.is_none() && self.account.is_none()
    }
}

/// Teto de cada motivo de `TaskReasons`.
pub const TASK_REASON_MAX: usize = 200;
/// Teto do modelo do cartão de tarefa e do que o Iniciar abriu.
pub const TASK_MODEL_MAX: usize = 80;
/// Teto da sessão do cartão (`nome` ou `servidor::nome`): a que o Iniciar abriu e a que recebe o Mandar.
pub const CARD_SESSION_MAX: usize = 256;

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
        /// A máquina (peer) onde abrir; `None` = a dona do Assistente.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        machine: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// Um nível que a criação de sessão aceita para o agente.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        /// A conta como a lista do agente a identifica (Claude: o config dir; Codex: o id); `None` = automática, a de mais
        /// folga na hora de abrir.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<String>,
        /// Sessão viva (`nome` ou `servidor::nome`) que já cuida do assunto: o cartão manda o pedido a ela em vez de abrir outra.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        send_to: Option<String>,
        #[serde(default, skip_serializing_if = "TaskReasons::is_empty")]
        reasons: TaskReasons,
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

impl CardBody {
    /// O pedido que a sessão recebe do cartão de tarefa: título, contexto e os links, um por linha. `None` no de ação.
    #[must_use]
    pub fn task_prompt(&self) -> Option<String> {
        let Self::Task { title, context, links, .. } = self else {
            return None;
        };
        let mut prompt = format!("{title}\n\n{context}");
        if !links.is_empty() {
            prompt.push_str("\n\n");
            prompt.push_str(&links.join("\n"));
        }
        Some(prompt)
    }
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
    /// As tools do Hangar que agiram direto nesta rodada (as que viraram cartão não entram).
    #[serde(default)]
    pub actions: Vec<RoundCall>,
    /// O gasto da rodada que o `claude -p` informou no fim.
    #[serde(default)]
    pub cost_usd: Option<f64>,
    /// Rodada do dono: a última mensagem dele que estava no pedido ao começar. Terminada `done`, o que veio até ela
    /// está respondido e os anexos não voltam na rodada seguinte.
    #[serde(default)]
    pub last_owner_message: Option<String>,
    /// O que a rodada conferiu e fez, em frases do dia a dia; montado pelo servidor a partir de `calls` e `actions`.
    /// Rodada antiga: vazio, e o app mostra só as chamadas cruas.
    #[serde(default)]
    pub steps: Vec<RoundStep>,
    /// O lote que a rodada atende além do gatilho; ausente na rodada sem lote e na gravada antes dele.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<RoundOrigin>,
    /// A rodada parou a pedido (o Assistente foi desligado no meio dela): `failed` sem culpa do motor.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
}

/// De onde veio o lote da rodada. O gatilho continua um de `RoundTrigger`: variante nova ali quebraria quem lê a
/// rodada gravada.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RoundOrigin {
    Whatsapp { messages: Vec<AgentMessage> },
    /// A sessão que o Assistente abriu ou acionou parou: `session` é o alvo (`nome` ou `servidor::nome`) e `followup`, o
    /// acompanhamento dela.
    #[serde(rename = "session_followup")]
    SessionFollowUp { followup: String, session: String, event: FollowUpEvent },
    /// Contatos vigiados do WhatsApp pessoal com mensagem nova.
    #[serde(rename = "personal_whatsapp")]
    PersonalWhatsapp { chats: Vec<WatchedChat> },
    /// Origem que esta versão não conhece: a rodada ainda se lê.
    #[serde(other)]
    Other,
}

/// Uma conversa vigiada do WhatsApp pessoal que acordou o Assistente. Sem o texto: a rodada o lê do `hangar-whatsapp`, e a
/// mensagem não ganha outra cópia no disco.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedChat {
    pub jid: String,
    pub name: String,
    pub mode: WatchMode,
    /// A mensagem nova mais antiga ainda sem rodada.
    pub since: String,
}

/// Por que a sessão acompanhada pelo Assistente pediu uma rodada.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FollowUpEvent {
    Finished,
    Question,
    Permission,
    Limited,
    Stalled,
    Died,
    /// Motivo que esta versão não conhece: a rodada ainda se lê.
    #[serde(other)]
    Unknown,
}

impl FollowUpEvent {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Question => "question",
            Self::Permission => "permission",
            Self::Limited => "limited",
            Self::Stalled => "stalled",
            Self::Died => "died",
            Self::Unknown => "unknown",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        [Self::Finished, Self::Question, Self::Permission, Self::Limited, Self::Stalled, Self::Died]
            .into_iter()
            .find(|event| event.as_str() == raw)
            .unwrap_or(Self::Unknown)
    }
}

/// Uma mensagem que chegou ao número de agente do WhatsApp; `seq` é o da fila do zap.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentMessage {
    pub seq: i64,
    /// O id da mensagem no zap: com o `seq`, separa o pedido novo que herdou o `seq` de uma mensagem apagada. A rodada
    /// gravada antes do campo lê vazio.
    #[serde(default)]
    pub id: String,
    pub contact: String,
    pub text: String,
    /// Quem mandou é o dono do número, conferido pelo servidor no `/conta` do zap; a rodada gravada antes do campo
    /// lê como não sendo.
    #[serde(default)]
    pub owner: bool,
    /// Veio de um grupo: a resposta chega ao grupo inteiro, mesmo quando quem pediu é o dono.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub group: bool,
    /// O tipo do zap quando a mensagem não é texto (`audio`, `imagem`...): o conteúdo não vem, só o texto que veio junto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// A conversa está entre os contatos vigiados do número de agente: o modo limita a resposta. Ausente é o atendimento
    /// de sempre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<WatchMode>,
}

/// Uma linha de "O que ele conferiu": o título é texto pronto do servidor (pt-BR), não chave de tradução.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoundStep {
    pub app: RoundStepApp,
    pub title: String,
    #[serde(default)]
    pub detail: Option<String>,
    /// Na linha "Mudou a aparência": o mesmo id de `Message::look_undo`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_undo: Option<String>,
}

/// O ícone da linha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoundStepApp {
    Slack,
    Gmail,
    Calendar,
    Whatsapp,
    Hangar,
    Other,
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
    /// O resultado voltou com erro (`is_error`) ou não voltou (rodada interrompida no meio): a linha da rodada não conta
    /// esta chamada.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// A fonte não entregou o que a chamada ia ler (o áudio que a transcrição não ouviu): a linha da rodada diz que não
    /// leu. A recusa de um pedido errado do modelo não marca.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    /// `assistant_media`: o arquivo que o servidor resolveu do caminho pedido. Dois caminhos que dão no mesmo arquivo
    /// (relativo, absoluto, apelido) são a mesma leitura, sem resolver de novo ao ler a rodada.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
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
    /// O modelo do Claude na ordem automática (`engines` vazia), e o único que a máquina anterior a `ENGINES_API` lê.
    pub model: String,
    /// Esforço de raciocínio nas rodadas (`None` = padrão do motor; `"low"`, `"medium"`, `"high"` ou `"max"`).
    /// Aplicado a Claude (`--effort`) e Codex (`model_reasoning_effort`).
    pub effort: Option<String>,
    /// Os motores em que a rodada roda, na ordem em que tenta; vazia é a ordem automática (as contas Claude, depois
    /// as Codex, depois as Antigravity). Até `ENGINES_MAX`.
    pub engines: Vec<EngineSlot>,
    /// Uso da conta Claude (janela de 5 h ou semana, a mais cheia) a partir do qual a rodada não roda nela; de
    /// `QUOTA_CEILING_MIN` a 100.
    pub quota_ceiling_pct: u32,
    /// O teto em dólar do servidor anterior ao teto de uso: o app o devolve no `PUT` inteiro da máquina antiga, que zeraria
    /// sem ele. O servidor de agora não usa o campo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_usd: Option<f64>,
    /// Só leitura para o app: o `PUT` da configuração ignora este campo; apagar é `DELETE /notes/{id}`.
    pub notes: Vec<Note>,
    /// O que o dono escreveu para o Assistente seguir, depois das regras do Hangar, em toda rodada.
    pub instructions: String,
    /// Ids das integrações conectadas que o Assistente não usa (Configurações › Assistente › "Ele usa").
    pub excluded_integrations: Vec<String>,
    /// Canais do Slack que a rodada lê por inteiro desde a última, além do que chega ao dono (Configurações › Assistente).
    pub watched_channels: Vec<WatchedChannel>,
    /// Acompanha quem espera o dono (`PendingKind::Waiting`).
    pub watch_waiting: bool,
    /// Acompanha o que o dono prometeu (`PendingKind::Promised`).
    pub watch_promised: bool,
    /// Acompanha as sessões, tarefas e máquinas do Hangar (`PendingKind::Hangar`).
    pub watch_hangar: bool,
    /// Acompanha o que outras pessoas ficaram de entregar ao dono (`Pending::owed`).
    pub watch_owed: bool,
    /// Horas sem resposta até a conversa virar pendência; uma de `PENDING_AFTER_HOURS`.
    pub pending_after_hours: u32,
    /// Canais, pessoas ou e-mails que ele não lê ("#alertas", "@bot alerta", "news@x.com"), como o dono escreveu.
    pub ignored: Vec<String>,
    /// Quem fala na ligação do número de agente no WhatsApp.
    pub call_voice: CallVoice,
    /// A conta Codex da ligação quando `call_voice` é `codex`: o `id` do catálogo, como o `codex_account` da voz ao vivo
    /// (`default` é a padrão).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_voice_account: Option<String>,
    /// O `assistant_post` com aviso também vai ao dono pelo número de agente do WhatsApp, fora do horário de silêncio.
    pub whatsapp_notify: bool,
    /// O Assistente liga para o dono pelo número de agente numa pendência marcada como urgente. O `PUT` sem o campo mantém
    /// o valor gravado.
    pub call_owner_urgent: bool,
    /// Os contatos vigiados de cada número do WhatsApp (Configurações › WhatsApp), até `WATCHED_CONTACTS_MAX` por número.
    pub watched_contacts: Vec<WatchedContact>,
}

/// Um número do WhatsApp do dono.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WhatsappNumber {
    /// O número de agente, do zap: o do Assistente.
    Agent,
    /// O número pessoal do dono (`hangar-whatsapp`).
    Personal,
}

/// O que o Assistente faz com a mensagem de um contato vigiado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WatchMode {
    /// Só avisa o dono; não responde.
    Notify,
    /// A resposta vira cartão que o dono aprova.
    Draft,
    /// Responde direto; só no número de agente.
    Reply,
}

/// Um contato vigiado num número do WhatsApp.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedContact {
    pub number: WhatsappNumber,
    /// A conversa: `<número>@s.whatsapp.net` ou o grupo `<id>@g.us`.
    pub jid: String,
    /// O nome que a tela mostra.
    #[serde(default)]
    pub name: String,
    pub mode: WatchMode,
}

impl WatchedContact {
    /// A conversa é um grupo.
    #[must_use]
    pub fn is_group(&self) -> bool {
        self.jid.ends_with("@g.us")
    }
}

/// Teto de `Settings::watched_contacts` em cada número: cada mensagem de vigiado acorda uma rodada.
pub const WATCHED_CONTACTS_MAX: usize = 10;

/// `GET /api/assistant/whatsapp`: os números da semana do número de agente, os contatos vigiados e quem o dono recusou.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WhatsappOverview {
    /// Pedidos que chegaram ao número de agente nos últimos 7 dias.
    pub requests_week: u32,
    /// Cartões que o dono decidiu pelo código no WhatsApp (aprovar ou recusar) nos últimos 7 dias.
    pub text_decisions_week: u32,
    /// Ligações atendidas pelo número de agente nos últimos 7 dias, as que ele fez e as que recebeu.
    pub calls_week: u32,
    pub watched_contacts: Vec<WatchedContact>,
    /// Quem escreveu ao número de agente sem estar na lista e o dono recusou: não pergunta de novo.
    pub ignored: Vec<IgnoredContact>,
}

/// Uma pessoa que o dono recusou no número de agente.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgnoredContact {
    pub jid: String,
    #[serde(default)]
    pub name: String,
    /// Quando o dono recusou (UTC, RFC 3339).
    pub at: String,
}

/// O fornecedor da voz da ligação do número de agente.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CallVoice {
    /// O agy com `/voice live`, na conta Google padrão.
    #[default]
    Gemini,
    /// O realtime do `codex app-server`, na conta de `Settings::call_voice_account`.
    Codex,
}

/// Um motor da lista do Assistente.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineSlot {
    pub provider: EngineProvider,
    /// Como a lista de contas do motor a identifica: no Claude a pasta de config, no Codex o id do catálogo, no
    /// Antigravity o nome da conta. `None` é a padrão.
    #[serde(default)]
    pub account: Option<String>,
    /// Vazio é o modelo padrão do motor.
    pub model: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineProvider {
    Claude,
    Codex,
    Antigravity,
}

impl EngineProvider {
    /// O nome no JSON, que é também o `provedor` das linhas de cota.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }
}

/// A API do servidor em que as pendências ganharam a lista (`GET /pendings?state=open`), `ask`, `stale` e o
/// `POST /pendings/{id}/answer`.
pub const PENDING_INBOX_API: u32 = 68;
/// A API do servidor em que as pendências ganharam `owed` e a configuração, `watch_owed`.
pub const OWED_API: u32 = 85;
/// A API do servidor em que o Assistente ganhou a aparência (`/api/assistant/look`) e o evento, `look_rev`.
pub const LOOK_API: u32 = 87;
/// A API do servidor em que o Assistente muda a aparência a pedido (`look_undo`) e segue a personalidade escolhida.
pub const PERSONALITY_API: u32 = 88;
/// A API do servidor em que o Assistente ganhou a agenda de hoje (`GET /api/assistant/agenda`).
pub const AGENDA_API: u32 = 89;
/// A API do servidor em que a pessoa cria o próprio personagem (`/api/assistant/look/characters` e `/look/drawing`).
pub const CHARACTER_API: u32 = 90;
/// Teto da descrição em `POST /api/assistant/look/drawing`, em caracteres.
pub const DRAWING_DESCRIPTION_MAX: usize = 500;
/// A API do servidor em que a configuração ganhou `effort` (esforço de raciocínio do Assistente).
pub const EFFORT_API: u32 = 60;
/// Níveis válidos para `Settings::effort` (`None` = padrão do motor).
pub const EFFORT_LEVELS: [&str; 4] = ["low", "medium", "high", "max"];
/// A API do servidor em que o Assistente ganhou badge de novidades (`unseen_cards`), lista/ignorar em lote de cartões,
/// substituição por assunto e vencimento de cartões de ação.
pub const CARDS_INBOX_API: u32 = 59;
/// A API do servidor em que `POST /api/assistant/messages` ganhou `mentions`.
pub const MENTIONS_API: u32 = 58;
/// A API do servidor em que a configuração ganhou `engines`: antes dela a rodada só roda no Claude.
pub const ENGINES_API: u32 = 57;
/// Teto de `Settings::engines`.
pub const ENGINES_MAX: usize = 8;

/// O menor `Settings::quota_ceiling_pct` aceito.
pub const QUOTA_CEILING_MIN: u32 = 50;
/// A API do servidor em que a configuração ganhou `quota_ceiling_pct`: antes dela o teto de uso não existe lá.
pub const QUOTA_API: u32 = 53;

/// Teto de `Settings::ignored` e do tamanho de cada item.
pub const IGNORED_MAX: usize = 50;
pub const IGNORED_ITEM_MAX: usize = 80;

/// Teto do texto de `Settings::instructions`.
pub const MAX_INSTRUCTIONS: usize = 2000;

/// Um canal do Slack que o Assistente acompanha: o id é o que a busca usa; o nome é o que a tela e o pedido mostram.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedChannel {
    pub id: String,
    pub name: String,
    /// A integração do Slack de onde ele veio (`GET /api/assistant/slack/channels` devolve o id); sem ela, o canal vale
    /// para o Slack em uso.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration: Option<String>,
}

/// Teto de `Settings::watched_channels`: cada canal é uma busca a mais numa rodada que tem 10 min.
pub const WATCHED_MAX: usize = 10;

/// A API do servidor em que a configuração ganhou `watched_channels` e a rota `GET /api/assistant/slack/channels`.
pub const WATCHED_API: u32 = 54;

/// Um canal da lista de `GET /api/assistant/slack/channels`, para marcar ou desmarcar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlackChannel {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub is_private: bool,
    #[serde(default)]
    pub num_members: Option<u64>,
}

/// A agenda de hoje (`GET /api/assistant/agenda`), no fuso da máquina do Assistente.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agenda {
    pub state: AgendaState,
    /// `2027-01-01`.
    pub day: String,
    /// O nome IANA (`America/Sao_Paulo`).
    pub time_zone: String,
    /// Dia todo primeiro, depois pela hora; vazio fora de `Ready`.
    pub events: Vec<AgendaEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgendaState {
    Ready,
    /// Nenhuma Google Agenda ligada nesta máquina.
    Missing,
    /// Há, mas o dono a tirou do Assistente (`Settings::excluded_integrations`).
    Excluded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgendaEvent {
    pub id: String,
    pub title: Option<String>,
    /// RFC 3339 com fuso; `None` no dia todo.
    pub start: Option<String>,
    pub end: Option<String>,
    pub all_day: bool,
}

/// O personagem que a IA desenha, um por vez na máquina (`GET /api/assistant/look/drawing`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drawing {
    pub state: DrawingState,
    /// `None` só em `Idle`, como `source`.
    pub id: Option<String>,
    pub source: Option<DrawingSource>,
    /// O que a pessoa escreveu; `None` no desenho da foto.
    pub description: Option<String>,
    /// Só em `Failed`.
    pub error: Option<DrawingError>,
    /// Há conta Codex com login e o programa `codex` nesta máquina.
    pub available: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DrawingState {
    Idle,
    Drawing,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DrawingSource {
    Photo,
    Description,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawingError {
    /// `look_drawing_limit`, `look_drawing_refused`, `look_drawing_timeout`, `look_drawing_no_codex` ou `look_drawing_failed`.
    pub code: String,
    /// Em `look_drawing_failed`, o motivo.
    pub msg: String,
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
    /// O dono não a tirou do Assistente (`Settings::excluded_integrations`).
    #[serde(default = "yes")]
    pub used: bool,
}

const fn yes() -> bool { true }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IntegrationLogo {
    Gmail,
    GoogleCalendar,
    Slack,
}

/// Cada logo com o ícone da marca no catálogo de integrações (`Brand::icon`) e os presets dela.
const LOGO_BRANDS: [(IntegrationLogo, &str, &[&str]); 3] = [
    (IntegrationLogo::Gmail, "gmail", &["google-gmail", "google-gmail-app"]),
    (IntegrationLogo::GoogleCalendar, "googlecalendar", &["google-calendar", "google-calendar-app"]),
    (IntegrationLogo::Slack, "slack", &["slack", "slack-app"]),
];

impl IntegrationLogo {
    /// O logo pelo ícone da marca no catálogo (`Brand::icon`).
    #[must_use]
    pub fn from_icon(icon: &str) -> Option<Self> {
        LOGO_BRANDS.iter().find(|(_, brand, _)| *brand == icon).map(|(logo, ..)| *logo)
    }

    /// O logo pelo id da integração: o do preset, ou ele com o sufixo que os apps põem na segunda (`slack-app-2`).
    #[must_use]
    pub fn from_integration_id(id: &str) -> Option<Self> {
        let of_preset = |preset: &&str| id.strip_prefix(preset).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'));
        LOGO_BRANDS.iter().find(|(_, _, presets)| presets.iter().any(of_preset)).map(|(logo, ..)| *logo)
    }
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

/// `GET /api/assistant/overview`: os números dos últimos 7 dias e as últimas rodadas, para Configurações › Assistente.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overview {
    /// Sete dias, do mais antigo a hoje, no fuso da máquina.
    pub days: Vec<Day>,
    /// As rodadas terminadas mais novas primeiro, até 8.
    pub activity: Vec<Activity>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    /// `AAAA-MM-DD` no fuso da máquina.
    pub date: String,
    pub rounds: u32,
    /// Rodadas que deixaram mensagem ou cartão (não "nada novo").
    pub with_news: u32,
    pub cards: u32,
    /// Cartões aprovados ou iniciados pelo dono.
    pub cards_accepted: u32,
    /// `new_session` que agiu direto.
    pub sessions_opened: u32,
    pub cost_usd: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub round: String,
    /// Fim da rodada (UTC, RFC 3339).
    pub at: String,
    pub trigger: RoundTrigger,
    pub status: RoundStatus,
    /// Postou mensagem ao dono.
    #[serde(default)]
    pub posted: bool,
    /// Foi o resumo da manhã.
    #[serde(default)]
    pub summary: bool,
    #[serde(default)]
    pub cards: u32,
    /// As tools do Hangar que agiram direto (`Round::actions`).
    #[serde(default)]
    pub actions: Vec<RoundCall>,
    /// Ids das integrações que a rodada leu.
    #[serde(default)]
    pub integrations_read: Vec<String>,
    /// Quantas sessões ela leu (`sessions`, `session_read`).
    #[serde(default)]
    pub sessions_read: u32,
}

/// O evento `assistant` do SSE da lista; só o dono recebe.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListEvent {
    /// Houve gravação: a tela pede as mensagens depois da última que conhece (`after`). A primeira publicação só conta.
    pub messages_changed: bool,
    pub open_cards: usize,
    /// Cartões e pendências abertos ainda não vistos pelo dono desde a última abertura do Assistente (`POST /api/assistant/seen`).
    /// `None` em servidores anteriores a `CARDS_INBOX_API` (clientes usam `open_cards`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unseen_cards: Option<usize>,
    /// Há rodada em curso; o evento sai também quando ela começa.
    pub running: bool,
    /// Pendências abertas (`Open`, ou `Snoozed` vencida). Mudou sem mensagem nova: a tela relê as pendências que mostra.
    #[serde(default)]
    pub open_pendings: usize,
    /// O que espera o dono: as pendências abertas mais os cartões abertos que nenhuma delas cita. `None` em servidor
    /// anterior a `PENDING_INBOX_API`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbox: Option<usize>,
    /// Sobe a cada gravação de pendência: mudou, a tela relê as pendências que mostra (a contagem sozinha não vê troca de estado).
    #[serde(default)]
    pub pendings_rev: u64,
    /// O que a rodada em curso lê agora, texto pronto (pt-BR): o nome da integração ou "suas sessões". Sem ele a tela
    /// diz o genérico.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
    /// Muda com o `look.json`, o `personality.md`, a lista de imagens e o Desfazer: a tela relê a aparência. `None` antes da primeira leitura e em servidor anterior a `LOOK_API`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_rev: Option<String>,
}

/// O argumento de texto que o Editar do cartão de ação troca: o primeiro entre `text`, `body` e `message` que seja texto.
#[must_use]
pub fn editable_field(arguments: &Value) -> Option<&'static str> {
    ["text", "body", "message"].into_iter().find(|key| arguments.get(key).is_some_and(Value::is_string))
}

/// O nome da origem de uma pendência para a tela: o da integração com esse id, "Hangar" para `hangar`, "WhatsApp" para
/// `whatsapp` (o número pessoal), senão o próprio id.
#[must_use]
pub fn source_name<'a>(source: &'a str, integrations: &'a [Integration]) -> &'a str {
    if source == "hangar" {
        return "Hangar";
    }
    if source == "whatsapp" {
        return "WhatsApp";
    }
    integrations.iter().find(|i| i.id == source).map_or(source, |i| i.name.as_str())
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
            effort: None,
            engines: Vec::new(),
            quota_ceiling_pct: 90,
            budget_usd: None,
            notes: Vec::new(),
            instructions: String::new(),
            excluded_integrations: Vec::new(),
            watched_channels: Vec::new(),
            watch_waiting: true,
            watch_promised: true,
            watch_hangar: true,
            watch_owed: true,
            pending_after_hours: 4,
            ignored: Vec::new(),
            call_voice: CallVoice::Gemini,
            call_voice_account: None,
            whatsapp_notify: false,
            call_owner_urgent: false,
            watched_contacts: Vec::new(),
        }
    }
}
