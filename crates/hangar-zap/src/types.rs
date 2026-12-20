//! Os formatos do zap que o Hangar lê e grava, com só os campos usados. Os nomes no JSON são os do
//! `zap-api`; campo ausente fica com o valor zero, como no zap.

use serde::{Deserialize, Serialize};

/// `GET /status`: a conta conectada ao WhatsApp e o número dela.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Status {
    #[serde(rename = "conectado")]
    pub connected: bool,
    /// O que chegou com a conta fora já foi gravado.
    #[serde(rename = "sincronizado")]
    pub synced: bool,
    /// O JID de telefone da conta; vazio sem sessão.
    pub jid: String,
}

/// `GET /api/perfil`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub jid: String,
    #[serde(rename = "nome")]
    pub name: String,
}

/// `GET /api/estado`: a conexão e, com a conta sem sessão, o pareamento em andamento.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Connection {
    #[serde(rename = "conectado")]
    pub connected: bool,
    #[serde(rename = "eu")]
    pub jid: String,
    #[serde(rename = "pareamento")]
    pub pairing: Option<PairingState>,
}

/// O pareamento da conta sem sessão: em `GET /api/estado` e no evento `pareamento`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PairingState {
    /// O texto do QR code da vez; vazio enquanto não chega.
    pub qr: String,
    /// Os QR codes da rodada acabaram sem leitura.
    #[serde(rename = "qrVencido")]
    pub qr_expired: bool,
    #[serde(rename = "codigo")]
    pub code: Option<PairingCode>,
    /// O celular aceitou e a conta está conectando.
    #[serde(rename = "confirmado")]
    pub confirmed: bool,
    /// A conta foi desconectada pelo celular.
    #[serde(rename = "desconectada")]
    pub disconnected: bool,
    #[serde(rename = "erro")]
    pub error: String,
}

/// Código para digitar no celular: resposta de `POST /api/pareamento/codigo`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PairingCode {
    #[serde(rename = "codigo")]
    pub code: String,
    #[serde(rename = "telefone")]
    pub phone: String,
    /// Segundos Unix.
    #[serde(rename = "validoAte")]
    pub valid_until: i64,
}

/// `GET` e `POST /conta`: quem pode pedir ao agente, em JIDs completos. O zap recusa campo a
/// mais no corpo, então só estes três vão.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentAccount {
    #[serde(rename = "dono")]
    pub owner: String,
    /// Na resposta, já traz o dono.
    #[serde(rename = "autorizados")]
    pub allowed: Vec<String>,
    #[serde(rename = "grupos")]
    pub groups: Vec<String>,
}

/// Um pedido de `GET /agente/pendentes`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AgentRequest {
    pub seq: i64,
    /// O id da mensagem do pedido: o zap reaproveita o `seq` de mensagem apagada.
    pub id: String,
    /// A conversa do pedido: a direta de quem pediu ou o grupo da menção.
    #[serde(rename = "conversa")]
    pub chat: String,
    #[serde(rename = "remetente")]
    pub sender: String,
    /// O nome de quem mandou, pela agenda.
    #[serde(rename = "autor")]
    pub author: String,
    /// Quem pediu: no grupo, o autor da menção.
    #[serde(rename = "solicitante")]
    pub requester: String,
    #[serde(rename = "tipo")]
    pub kind: String,
    #[serde(rename = "texto")]
    pub text: String,
    #[serde(rename = "mencaoDireta")]
    pub direct_mention: bool,
}

impl AgentRequest {
    /// O pedido veio de um grupo: a resposta precisa provar que o gateway o assumiu.
    pub fn is_group(&self) -> bool {
        self.chat.ends_with("@g.us")
    }
}

/// O motivo que o `/agente/iniciar` grava no pedido que outro gateway deixou em execução.
const RESTART_REASON: &str = "O agente reiniciou durante o processamento; confira o resultado antes de repetir.";

/// A fila do agente em `GET /automacao`, só com as ocorrências.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AgentState {
    /// As últimas falhas e incertezas, de pedidos e de respostas misturados.
    #[serde(rename = "ocorrencias")]
    pub occurrences: Vec<AgentOccurrence>,
}

/// Pedido ou resposta do agente com falha ou resultado incerto.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AgentOccurrence {
    /// `Pedido` ou `Resposta`.
    #[serde(rename = "origem")]
    pub origin: String,
    /// O `seq` do pedido, em texto; a chave da resposta.
    #[serde(rename = "identidade")]
    pub identity: String,
    /// A conversa do pedido.
    #[serde(rename = "destino")]
    pub chat: String,
    /// O começo do texto do pedido.
    #[serde(rename = "descricao")]
    pub text: String,
    #[serde(rename = "erro")]
    pub error: String,
    /// Do pedido, a hora da mensagem em segundos Unix: separa o pedido novo que reaproveitou o `seq`.
    #[serde(rename = "em")]
    pub at: i64,
}

impl AgentOccurrence {
    /// O pedido que o `/agente/iniciar` de um gateway novo marcou como incerto: estava em execução
    /// quando o agente anterior parou.
    pub fn left_by_restart(&self) -> bool {
        // A ocorrência não traz o estado: só o motivo que o iniciar grava separa o incerto da falha.
        self.origin == "Pedido" && self.error == RESTART_REASON
    }
}

/// Resposta de `POST /agente/enviar`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SentMessage {
    pub id: String,
    /// RFC 3339.
    #[serde(rename = "em")]
    pub at: String,
}

/// Como um pedido assumido termina, em `POST /agente/concluir`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Failed,
    /// A ação pode ter acontecido: quem lê confere antes de repetir.
    Uncertain,
}

impl Outcome {
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Done => "concluida",
            Self::Failed => "falha",
            Self::Uncertain => "incerto",
        }
    }
}

/// Mensagem do evento `mensagem`: nova ou alterada (edição, reação, voto, estado), inclusive as
/// enviadas pela própria conta.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ChatMessage {
    pub seq: i64,
    #[serde(rename = "conversa")]
    pub chat: String,
    pub id: String,
    #[serde(rename = "remetente")]
    pub sender: String,
    #[serde(rename = "autor")]
    pub author: String,
    #[serde(rename = "deMim")]
    pub from_me: bool,
    #[serde(rename = "tipo")]
    pub kind: String,
    #[serde(rename = "texto")]
    pub text: String,
    #[serde(rename = "editada")]
    pub edited: bool,
    #[serde(rename = "apagada")]
    pub deleted: bool,
    #[serde(rename = "reacoes")]
    pub reactions: Vec<Reaction>,
    #[serde(rename = "votos")]
    pub votes: Vec<Vote>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Reaction {
    #[serde(rename = "remetente")]
    pub sender: String,
    pub emoji: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Vote {
    #[serde(rename = "votante")]
    pub voter: String,
}

/// Evento de `GET /eventos`, tipado só nos que o Hangar usa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZapEvent {
    Message(Box<ChatMessage>),
    Pairing(PairingState),
    /// Outro evento (ou um conhecido com payload que não se lê): só acorda.
    Other(String),
}

impl ZapEvent {
    /// O evento pelo nome da linha `event:` e o texto das linhas `data:`.
    pub(crate) fn parse(name: &str, data: &str) -> Self {
        let parsed = match name {
            "mensagem" => serde_json::from_str(data).map(|m| Self::Message(Box::new(m))),
            "pareamento" => serde_json::from_str(data).map(Self::Pairing),
            _ => return Self::Other(name.to_owned()),
        };
        parsed.unwrap_or_else(|error| {
            tracing::warn!("evento {name} do zap com payload que não se lê: {error}");
            Self::Other(name.to_owned())
        })
    }
}
