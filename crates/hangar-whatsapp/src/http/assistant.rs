//! O que o Assistente usa do número pessoal, em processo: ler uma conversa e mandar a resposta que o dono aprovou no cartão
//! dele. O envio passa pelo mesmo rascunho do binário, com os tetos e a recusa a contato novo dele.
use std::time::Duration;

use tokio::time::{Instant, timeout, timeout_at};

use super::*;

/// Do clique ao desfecho. O binário leva até 6 s no "digitando" e 75 s na entrega.
const SEND_WITHIN: Duration = Duration::from_secs(90);
const END_POLL: Duration = Duration::from_secs(1);
/// O binário só registra `desktop` ou `mobile`, e o Aprovar do Assistente não diz de qual veio.
const APPROVED_VIA: &str = "desktop";
const MAYBE_SENT: &str = "a mensagem pode ter saído; confira no WhatsApp antes de repetir";
const BUSY_SENDING: &str = "outro envio pelo WhatsApp ainda não terminou; nada saiu";
const NO_ANSWER: &str = "o serviço do WhatsApp não respondeu ao envio; nada saiu";
const MAYBE_DRAFT: &str = "o serviço do WhatsApp não respondeu, e o rascunho pode ter ficado lá; confira antes de repetir";
/// As recusas que passam sozinhas: nada saiu, e aprovar de novo daqui a pouco funciona.
const PASSING: [&str; 5] = ["whatsapp_rate_limited", "whatsapp_too_many_drafts", "whatsapp_busy", "whatsapp_updating", "whatsapp_off"];

/// O pedido que o serviço recusou, com o código da rota (`whatsapp_…`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: String,
    pub msg: String,
}

/// Se dá para ler o WhatsApp do dono agora.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Sem instalação ou sem número pareado: não há o que ler.
    Absent,
    /// Há um número, e o serviço não está de pé.
    Down(String),
    On,
}

/// O fim da resposta que o dono aprovou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovedEnd {
    Sent,
    NotSent(String),
    /// Nada saiu e o motivo passa sozinho: dá para aprovar de novo.
    Retry(String),
    /// Pode ter saído: não se manda de novo sem conferir.
    Uncertain(String),
}

impl From<Refusal> for ApprovedEnd {
    fn from(refusal: Refusal) -> Self {
        if PASSING.contains(&refusal.code.as_str()) { Self::Retry(refusal.msg) } else { Self::NotSent(refusal.msg) }
    }
}

/// O pedido pode ter chegado, e a resposta dele não: ela não diz nada.
fn lost(reply: &Result<Reply, CallError>) -> bool {
    matches!(reply, Err(CallError::Transport(_) | CallError::Untrusted(_)))
}

fn answered(reply: Result<Reply, CallError>) -> Result<Value, Refusal> {
    let reply = reply.map_err(|error| {
        let (_, code, msg) = logged_failure(&error);
        Refusal { code: code.to_owned(), msg: msg.to_owned() }
    })?;
    if (200..300).contains(&reply.status) {
        return Ok(serde_json::from_slice(&reply.body).unwrap_or(Value::Null));
    }
    let (code, msg) = c2_refusal(&reply.body);
    Err(Refusal { code, msg })
}

impl WhatsApp {
    /// Se há um número pareado e o serviço dele está de pé.
    pub async fn reading(&self) -> Reading {
        if !self.is_installed() {
            return Reading::Absent;
        }
        match self.client.status_within(crate::client::OVERVIEW_STATUS_TIMEOUT).await {
            Ok(status) => match status["state"].as_str() {
                Some("connected") => Reading::On,
                Some("outdated") => Reading::Down(OUTDATED_MSG.to_owned()),
                _ => Reading::Absent,
            },
            Err(error) => Reading::Down(call_failure(&error).2.to_owned()),
        }
    }

    /// As mensagens mais novas de `chat`, em ordem crescente, com a conversa e o nome dela (`GET /v1/messages`); `before`
    /// é a mensagem de onde seguir para trás. Conversa que não existe com o número como veio é procurada sem o nono dígito,
    /// ou com ele.
    ///
    /// # Errors
    ///
    /// A recusa do serviço, ou a falta dele.
    pub async fn messages(&self, chat: &str, since: Option<&str>, before: Option<&str>, limit: u32) -> Result<Value, Refusal> {
        let known = |page: &Value| page["name"].as_str().is_some_and(|name| !name.is_empty()) || page["messages"].as_array().is_some_and(|m| !m.is_empty());
        let page = self.messages_of(chat, since, before, limit).await?;
        let Some(other) = hangar_core::phone::other_ninth_digit(chat).filter(|_| !known(&page)) else { return Ok(page) };
        let found = self.messages_of(&other, since, before, limit).await?;
        Ok(if known(&found) { found } else { page })
    }

    async fn messages_of(&self, chat: &str, since: Option<&str>, before: Option<&str>, limit: u32) -> Result<Value, Refusal> {
        let limit = limit.to_string();
        let mut query = vec![("chat", chat), ("limit", limit.as_str())];
        query.extend(since.map(|since| ("since", since)));
        query.extend(before.map(|before| ("before_id", before)));
        answered(self.client.call(Method::GET, "/v1/messages", &query, None).await)
    }

    /// Manda `text` a `chat`: só para o texto que o dono leu e aprovou no cartão do Assistente. Espera o desfecho.
    pub async fn send_approved(&self, chat: &str, text: &str, origin: &str) -> ApprovedEnd {
        self.send_approved_within(chat, text, origin, SEND_WITHIN).await
    }

    pub(super) async fn send_approved_within(&self, chat: &str, text: &str, origin: &str, within: Duration) -> ApprovedEnd {
        let until = Instant::now() + within;
        if api_at_least(self, outbox::SEND_API, SEND_UNSUPPORTED).is_err() {
            return ApprovedEnd::NotSent(SEND_UNSUPPORTED.1.to_owned());
        }
        // As duas vezes ficam até o desfecho: uma troca de versão antes dele cortaria a entrega.
        let Ok(_turn) = timeout_at(until, self.sending.lock()).await else { return ApprovedEnd::Retry(BUSY_SENDING.to_owned()) };
        let Ok(_guard) = self.installer.inline() else { return ApprovedEnd::Retry(busy_reason(self).1.to_owned()) };
        let body = json!({"chat": chat, "text": text, "origin": origin});
        let created = timeout_at(until, self.client.call(Method::POST, "/v1/outbox", &[], Some(&body))).await;
        // Sem o id não há como recusar o rascunho que talvez exista: aberto, o cartão mandaria outro igual.
        let Some(created) = created.ok().filter(|created| !lost(created)) else {
            self.outbox.poke();
            return ApprovedEnd::Uncertain(MAYBE_DRAFT.to_owned());
        };
        let draft = match answered(created) {
            Ok(draft) => draft,
            Err(refusal) => return refusal.into(),
        };
        let Some(id) = draft["id"].as_str().filter(|id| outbox::id_ok(id)) else {
            return ApprovedEnd::NotSent("o serviço do WhatsApp criou o rascunho sem id".to_owned());
        };
        let end = self.deliver(&format!("/v1/outbox/{id}"), until.saturating_duration_since(Instant::now())).await;
        self.outbox.poke();
        end
    }

    /// Manda o rascunho e espera o desfecho. Vencido `within`, o envio pode estar no meio.
    pub(super) async fn deliver(&self, path: &str, within: Duration) -> ApprovedEnd {
        timeout(within, async {
            let sent = self.client.call(Method::POST, &format!("{path}/send"), &[], Some(&json!({"via": APPROVED_VIA}))).await;
            let lost = lost(&sent);
            let Err(refusal) = answered(sent) else { return self.approved_end(path).await };
            // A recusa só vale com o rascunho fora da fila; no resto, quem diz o fim é ele.
            if !lost && self.decline(path).await {
                return ApprovedEnd::from(refusal);
            }
            self.approved_end(path).await
        })
        .await
        .unwrap_or_else(|_| ApprovedEnd::Uncertain(MAYBE_SENT.to_owned()))
    }

    async fn decline(&self, path: &str) -> bool {
        self.client.call(Method::POST, &format!("{path}/decline"), &[], None).await.is_ok_and(|reply| (200..300).contains(&reply.status))
    }

    /// Lê o rascunho até ele terminar; quem chama tem o prazo.
    async fn approved_end(&self, path: &str) -> ApprovedEnd {
        loop {
            if let Ok(reply) = self.client.call(Method::GET, path, &[], None).await {
                let missing = c2_code(&reply.body).as_deref() == Some("not_found");
                let draft: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
                match draft["state"].as_str().unwrap_or_default() {
                    "sent" => return ApprovedEnd::Sent,
                    "failed" => {
                        let why = draft["error"].as_str().filter(|why| !why.is_empty()).unwrap_or("sem motivo");
                        return if outbox::may_have_left(why) { ApprovedEnd::Uncertain(MAYBE_SENT.to_owned()) }
                            else { ApprovedEnd::NotSent(format!("o WhatsApp não mandou a mensagem ({why})")) };
                    }
                    // O pedido de envio não chegou: recusado aqui, ele também não vale mais se chegar depois.
                    "pending" if self.decline(path).await => return ApprovedEnd::Retry(NO_ANSWER.to_owned()),
                    "declined" | "expired" => return ApprovedEnd::NotSent("o rascunho foi recusado antes de sair".to_owned()),
                    // Os dados foram apagados: o rascunho não volta para dizer o fim.
                    _ if missing => return ApprovedEnd::Uncertain(MAYBE_SENT.to_owned()),
                    _ => {}
                }
            }
            tokio::time::sleep(END_POLL).await;
        }
    }
}
