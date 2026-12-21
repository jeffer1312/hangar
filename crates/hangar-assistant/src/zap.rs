//! O número de agente do WhatsApp: quando a resposta sai direto e quando vira cartão, o que conta como leitura de dado
//! do dono e o código curto com que o dono decide um cartão pela conversa.
use hangar_api::assistant::{AgentMessage, WatchMode, WatchedContact, WhatsappNumber};
use serde_json::Value;

use crate::tools::{HangarToolKind, hangar_tool_kind};

/// A resposta pelo número de agente; também a ferramenta do cartão que o dono aprova.
pub const ZAP_REPLY: &str = "zap_reply";
/// O aviso ao dono pelo número de agente.
pub const ZAP_NOTIFY: &str = "zap_notify";
/// A ligação ao dono pelo número de agente, numa pendência urgente.
pub const ZAP_CALL_OWNER: &str = "zap_call_owner";

/// O cartão que pergunta ao dono se quem escreveu ao número de agente sem estar na lista pode falar com ele; aprovado,
/// grava a pessoa no `/conta` do zap.
pub const NEWCOMER: &str = "zap_allow_contact";

/// Por onde sai a resposta de `zap_reply`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyRoute {
    Direct,
    /// O dono aprova antes de sair.
    Card,
    /// Contato vigiado em "Só avisar": nada sai para ele.
    NotifyOnly,
}

/// Ao dono na conversa direta, sempre direto. O contato vigiado manda pelo modo dele: "Só avisar" não recebe resposta e
/// "Rascunho" recebe só o que o dono aprovar. No grupo a resposta chega a todos, então vale a regra de quem não é o dono:
/// depois de a rodada ler dado do dono, nada sai sem ele aprovar.
#[must_use]
pub fn reply_route(message: &AgentMessage, owner_data_read: bool) -> ReplyRoute {
    if message.owner && !message.group {
        return ReplyRoute::Direct;
    }
    match message.watch {
        Some(WatchMode::Notify) => ReplyRoute::NotifyOnly,
        Some(WatchMode::Draft) => ReplyRoute::Card,
        _ if owner_data_read => ReplyRoute::Card,
        _ => ReplyRoute::Direct,
    }
}

/// O modo da conversa `chat` entre os vigiados do número `number`.
#[must_use]
pub fn watched_mode(contacts: &[WatchedContact], number: WhatsappNumber, chat: &str) -> Option<WatchMode> {
    contacts.iter().find(|contact| contact.number == number && contact.jid == chat).map(|contact| contact.mode)
}

/// A frase do cartão de quem escreveu ao número de agente sem estar na lista, com o começo do que ele mandou.
#[must_use]
pub fn newcomer_preview(name: &str, jid: &str, text: &str) -> String {
    const EXCERPT_MAX: usize = 200;
    let number = jid.split('@').next().unwrap_or(jid);
    let name = name.trim();
    let who = if name.is_empty() || name == number { number.to_owned() } else { format!("{name} ({number})") };
    let mut excerpt: String = text.trim().chars().take(EXCERPT_MAX).collect();
    if text.trim().chars().count() > EXCERPT_MAX {
        excerpt.push('\u{2026}');
    }
    format!(
        "{who} quer falar com o Assistente pelo WhatsApp do agente e não está na lista: \u{201c}{excerpt}\u{201d}. Aprovar põe na lista \
         de quem pode falar; recusar não pergunta de novo."
    )
}

/// A mensagem é de quem não é o dono, ou de um grupo, onde a resposta chega a todos.
#[must_use]
pub fn from_third_party(message: &AgentMessage) -> bool {
    !message.owner || message.group
}

/// As ferramentas do Assistente que só escrevem, preparam ou leem o que não é do dono.
/// O `assistant_suggest_task` e o `integrations_list` ficam fora: o erro de um diz pastas, máquinas e sessões do dono, e o
/// outro lista as integrações dele.
const WITHOUT_OWNER_DATA: [&str; 12] = [
    "assistant_post", "assistant_pending_track", "assistant_pending_resolve", "assistant_propose_action",
    "assistant_remember", "assistant_memory_save", "assistant_journal_update", "integration_tools", "assistant_web_read",
    ZAP_REPLY, ZAP_NOTIFY, ZAP_CALL_OWNER,
];

/// A chamada traz dado do dono (e-mail, agenda, Memória, diário, sessões, máquinas, tarefas, o WhatsApp pessoal). A tool
/// do Hangar que age não conta aqui: só a que executa direto traz o resultado, e quem a executa marca. O que esta lista
/// não conhece conta como leitura: a ferramenta nova não abre a resposta a terceiros por esquecimento.
#[must_use]
pub fn reads_owner_data(tool: &str, action: Option<&str>) -> bool {
    match hangar_tool_kind(tool, action) {
        Some(HangarToolKind::Read) => tool != "hangar_help",
        Some(HangarToolKind::External) => true,
        Some(HangarToolKind::Act) => false,
        None => !WITHOUT_OWNER_DATA.contains(&tool),
    }
}

/// A decisão do dono num cartão, pela resposta com o código.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Approve,
    Dismiss,
}

/// As letras e os algarismos do código: sem I, O, 0 e 1, que se confundem na tela do celular.
const LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &[u8] = b"23456789";
/// Teto da chave do `/agente/enviar` no zap.
pub const KEY_MAX: usize = 200;

/// O código do cartão de índice `index` (a ordem em que ganhou código): uma letra e o resto em algarismos, curto nos
/// primeiros e nunca repetido, para um "1 A7" atrasado não aprovar outro cartão.
#[must_use]
pub fn approval_code(index: u64) -> String {
    let letter = LETTERS[usize::try_from(index % LETTERS.len() as u64).unwrap_or_default()];
    let mut rest = index / LETTERS.len() as u64;
    let base = DIGITS.len() as u64;
    let mut digits = Vec::new();
    loop {
        digits.push(DIGITS[usize::try_from(rest % base).unwrap_or_default()]);
        rest /= base;
        if rest == 0 {
            break;
        }
    }
    digits.push(letter);
    digits.iter().rev().map(|&b| char::from(b)).collect()
}

/// O índice do código, em qualquer caixa; `None` para o que `approval_code` não gera.
#[must_use]
pub fn approval_index(code: &str) -> Option<u64> {
    let code = code.to_ascii_uppercase();
    let (letter, digits) = code.as_bytes().split_first()?;
    let letter = LETTERS.iter().position(|b| b == letter)? as u64;
    // Algarismo do começo que vale zero só no código de um algarismo: o mesmo índice não tem dois códigos.
    if digits.is_empty() || (digits.len() > 1 && digits[0] == DIGITS[0]) {
        return None;
    }
    let mut rest: u64 = 0;
    for digit in digits {
        let value = DIGITS.iter().position(|b| b == digit)? as u64;
        rest = rest.checked_mul(DIGITS.len() as u64)?.checked_add(value)?;
    }
    rest.checked_mul(LETTERS.len() as u64)?.checked_add(letter)
}

/// A resposta do dono que decide: "1 <código>" aprova, "2 <código>" recusa, e nada mais na mensagem. Devolve o código
/// em maiúsculas.
#[must_use]
pub fn approval_reply(text: &str) -> Option<(Decision, String)> {
    let mut words = text.split_whitespace();
    let (choice, code) = (words.next()?, words.next()?);
    if words.next().is_some() {
        return None;
    }
    let decision = match choice {
        "1" => Decision::Approve,
        "2" => Decision::Dismiss,
        _ => return None,
    };
    approval_index(code)?;
    Some((decision, code.to_ascii_uppercase()))
}

/// O começo de `key` que cabe em `KEY_MAX` bytes, em limite de caractere.
fn capped_key(key: String) -> String {
    if key.len() <= KEY_MAX {
        return key;
    }
    let end = key.char_indices().map(|(at, c)| at + c.len_utf8()).take_while(|end| *end <= KEY_MAX).last().unwrap_or(0);
    key[..end].to_owned()
}

/// A chave da resposta ao pedido `seq` (mensagem `id`) na rodada `round`: a reconexão que repete o envio repete a chave, e
/// o zap não manda duas vezes. Na mesma rodada não há dois pedidos com o mesmo `seq`, então o corte do `id` não junta dois.
#[must_use]
pub fn reply_key(round: &str, seq: i64, id: &str) -> String {
    capped_key(format!("hangar-{round}-{seq}-{id}"))
}

/// A chave do aviso ao dono: o mesmo texto na mesma rodada sai uma vez só.
#[must_use]
pub fn notify_key(round: &str, text: &str) -> String {
    let digest = hangar_core::ids::sha256_hex(text.as_bytes());
    capped_key(format!("hangar-notify-{round}-{}", &digest[..digest.len().min(32)]))
}

/// A frase do cartão de resposta que o dono aprova: para quem vai, o grupo (pelo id: o pedido não traz o nome) e o texto inteiro.
#[must_use]
pub fn reply_preview(arguments: &Value) -> Option<String> {
    let field = |key: &str| arguments.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty());
    let text = field("text")?;
    let number = field("contact").map(|jid| jid.split('@').next().unwrap_or(jid).to_owned());
    let who = match (field("author"), number) {
        (Some(name), Some(number)) => format!("{name} ({number})"),
        (Some(name), None) => name.to_owned(),
        (None, Some(number)) => number,
        (None, None) => "quem mandou".to_owned(),
    };
    Some(if arguments.get("group").and_then(Value::as_bool) == Some(true) {
        let group = field("chat").map(|jid| jid.split('@').next().unwrap_or(jid)).unwrap_or("sem id");
        format!("Responder no grupo {group} do WhatsApp do agente, ao pedido de {who}: {text}")
    } else {
        format!("Responder a {who} no WhatsApp do agente: {text}")
    })
}

/// A mensagem ao dono com o cartão aberto de um pedido do WhatsApp e as duas respostas que o decidem.
#[must_use]
pub fn approval_prompt(preview: &str, code: &str) -> String {
    format!("{preview}\n\nResponda 1 {code} para aprovar ou 2 {code} para recusar.")
}
