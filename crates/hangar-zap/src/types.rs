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

/// O número de um JID de telefone, limpo como o zap limpa o dono (`normalizar_destino`), sem o aparelho (`:12`);
/// `None` para o que não é número de telefone (grupo, `@lid`).
fn phone_number(jid: &str) -> Option<String> {
    let jid = jid.trim();
    let user = jid.strip_suffix("@s.whatsapp.net").unwrap_or(jid);
    let user = user.split(':').next().unwrap_or_default();
    let cleaned: String = user.chars().filter(|c| !matches!(c, ' ' | '-' | '(' | ')' | '.')).collect();
    let digits = cleaned.strip_prefix('+').unwrap_or(&cleaned);
    let valid = (10..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0');
    valid.then(|| digits.to_owned())
}

/// O número sem o nono dígito do celular brasileiro: o WhatsApp registra as contas antigas sem ele, e a pessoa digita com.
fn without_ninth_digit(number: &str) -> String {
    match number.as_bytes() {
        [b'5', b'5', _, _, b'9', b'6'..=b'9', ..] if number.len() == 13 => format!("{}{}", &number[..4], &number[5..]),
        _ => number.to_owned(),
    }
}

/// O que a pessoa digitou parece um número do Brasil sem o 55: DDD e celular com o nono dígito, ou dez algarismos. O `+` na
/// frente diz que o código do país está ali.
pub(crate) fn lacks_country_code(typed: &str) -> bool {
    let digits: Vec<u8> = typed.bytes().filter(u8::is_ascii_digit).collect();
    !typed.trim_start().starts_with('+') && (digits.len() == 10 || (digits.len() == 11 && digits[1] != b'0' && digits[2] == b'9'))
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

impl AgentAccount {
    /// `jid` é o dono, pelo número: sem o aparelho (`:7`), com ou sem `@s.whatsapp.net` e com ou sem o nono dígito.
    pub fn is_owner(&self, jid: &str) -> bool {
        matches!((phone_number(jid), phone_number(&self.owner)), (Some(who), Some(owner)) if without_ninth_digit(&who) == without_ninth_digit(&owner))
    }

    /// A conversa direta `chat` já pode pedir: é o dono ou está nos autorizados, como o zap confere.
    pub fn allows(&self, chat: &str) -> bool {
        self.owner == chat || self.allowed.iter().any(|allowed| allowed == chat)
    }

    /// A lista com `jid` entre os autorizados, para gravar no `/conta`; `None` quando ele já pode pedir ou não é
    /// conversa direta de telefone.
    pub fn with_allowed(&self, jid: &str) -> Option<Self> {
        let number = jid.strip_suffix("@s.whatsapp.net")?;
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) || self.allows(jid) {
            return None;
        }
        let mut next = self.clone();
        next.allowed.push(jid.to_owned());
        Some(next)
    }
}

/// Um contato ou grupo de `GET /contatos?q=`: a agenda e as conversas da conta, as mais recentes primeiro. O zap grava
/// as chaves em minúsculas e lê também `JID`, `Nome` e `Numero`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Contact {
    #[serde(alias = "JID")]
    pub jid: String,
    #[serde(rename = "nome", alias = "Nome")]
    pub name: String,
    #[serde(rename = "numero", alias = "Numero")]
    pub number: String,
    /// Quantas pessoas o grupo tem, contando a conta; 0 no contato e no grupo de tamanho que o zap ainda não sabe, que
    /// o zap manda sem o campo.
    #[serde(rename = "participantes")]
    pub participants: u32,
}

impl Contact {
    /// A conversa que a lista de quem pode falar aceita e se é grupo: o `/conta` do zap guarda o JID de telefone, então o
    /// `@lid` com número vira o do telefone. Canal, transmissão e `@lid` sem número ficam fora.
    pub fn chat(&self) -> Option<(String, bool)> {
        let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        if self.jid.ends_with("@g.us") {
            return Some((self.jid.clone(), true));
        }
        if self.jid.strip_suffix("@s.whatsapp.net").is_some_and(digits) {
            return Some((self.jid.clone(), false));
        }
        (self.jid.ends_with("@lid") && digits(&self.number)).then(|| (format!("{}@s.whatsapp.net", self.number), false))
    }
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
    /// Segundos Unix: a hora da mensagem, que na ocorrência do `/automacao` separa o pedido novo que reaproveitou o `seq`.
    #[serde(rename = "em")]
    pub at: i64,
}

impl AgentRequest {
    /// O pedido veio de um grupo: a resposta precisa provar que o gateway o assumiu.
    pub fn is_group(&self) -> bool {
        self.chat.ends_with("@g.us")
    }
}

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
    /// `falha` ou `incerto`.
    #[serde(rename = "estado")]
    pub state: String,
}

impl AgentOccurrence {
    /// O pedido que o `/agente/iniciar` de um gateway novo marcou como incerto: estava em execução
    /// quando o agente anterior parou.
    pub fn left_by_restart(&self) -> bool {
        self.origin == "Pedido" && self.state == "incerto"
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

/// Como acabou o `POST /agente/ligar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum OwnerCallResult {
    #[serde(rename = "atendida")]
    Answered,
    #[serde(rename = "nao_atendida")]
    NotAnswered,
    #[serde(rename = "recusada")]
    Refused,
}

/// Resposta de `POST /agente/ligar`: o desfecho e o id da ligação.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OwnerCall {
    #[serde(rename = "resultado")]
    pub result: OwnerCallResult,
    #[serde(default)]
    pub id: String,
}

/// Quem falou numa linha da transcrição.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Speaker {
    /// A pessoa do outro lado.
    #[serde(rename = "pessoa")]
    Person,
    /// A voz do agente.
    #[serde(rename = "agente")]
    Agent,
}

/// Uma fala da transcrição de `POST /agente/chamadas/transcricao`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranscriptLine {
    #[serde(rename = "quem")]
    pub who: Speaker,
    #[serde(rename = "texto")]
    pub text: String,
    /// Milissegundos desde o começo da ligação.
    pub em_ms: i64,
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
    /// Segundos Unix: a hora da mensagem, que a edição e a reação não mudam.
    #[serde(rename = "em")]
    pub at: i64,
    #[serde(rename = "tipo")]
    pub kind: String,
    #[serde(rename = "texto")]
    pub text: String,
    /// Das mensagens da própria conta: `enviada`, `entregue`, `lida`.
    #[serde(rename = "estado")]
    pub state: String,
    #[serde(rename = "editada")]
    pub edited: bool,
    #[serde(rename = "apagada")]
    pub deleted: bool,
    #[serde(rename = "reacoes")]
    pub reactions: Vec<Reaction>,
    #[serde(rename = "votos")]
    pub votes: Vec<Vote>,
}

impl ChatMessage {
    /// Texto novo de outra pessoa numa conversa direta de telefone: o que pode ser de quem ainda não está na lista. O
    /// evento repete a mensagem a cada edição, reação, voto e recibo, e manda também as da própria conta.
    pub fn is_new_direct_text(&self) -> bool {
        !self.from_me
            && self.chat.ends_with("@s.whatsapp.net")
            && self.kind == "texto"
            && !self.text.trim().is_empty()
            && !self.edited
            && !self.deleted
            && self.reactions.is_empty()
            && self.votes.is_empty()
            && self.state.is_empty()
    }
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
