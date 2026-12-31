//! O que o Assistente usa do número pessoal, em processo: ler uma conversa e mandar a resposta que o dono aprovou no cartão
//! dele. O envio passa pelo mesmo rascunho do binário, com os tetos e a recusa a contato novo dele.
use std::time::Duration;

use super::*;

/// O binário marca `sent` ou `failed` em até 75 s depois do "digitando".
const END_POLLS: u32 = 90;
const END_POLL: Duration = Duration::from_secs(1);
/// O binário só registra `desktop` ou `mobile`, e o Aprovar do Assistente não diz de qual veio.
const APPROVED_VIA: &str = "desktop";
const MAYBE_SENT: &str = "a mensagem pode ter saído; confira no WhatsApp antes de repetir";

/// O pedido que o serviço recusou, com o código da rota (`whatsapp_…`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: String,
    pub msg: String,
}

/// O fim da resposta que o dono aprovou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovedEnd {
    Sent,
    NotSent(String),
    /// Pode ter saído: não se manda de novo sem conferir.
    Uncertain(String),
}

fn refusal(error: &CallError) -> Refusal {
    let (_, code, msg) = call_failure(error);
    Refusal { code: code.to_owned(), msg: msg.to_owned() }
}

fn answered(reply: Result<Reply, CallError>) -> Result<Value, Refusal> {
    let reply = reply.map_err(|error| refusal(&error))?;
    let parsed: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    if (200..300).contains(&reply.status) {
        return Ok(parsed);
    }
    let code = c2_code(&reply.body).map_or_else(|| "whatsapp_error".to_owned(), |code| format!("whatsapp_{code}"));
    let msg = if code == "whatsapp_outdated" { OUTDATED_MSG } else { parsed["detail"]["msg"].as_str().unwrap_or("o serviço do WhatsApp recusou o pedido") };
    Err(Refusal { msg: msg.to_owned(), code })
}

impl WhatsApp {
    /// Instalado, de pé e com um número pareado.
    pub async fn connected(&self) -> bool {
        self.is_installed()
            && self.client.status_within(crate::client::OVERVIEW_STATUS_TIMEOUT).await.is_ok_and(|status| status["state"] == "connected")
    }

    /// As mensagens mais novas de `chat`, em ordem crescente, com a conversa e o nome dela (`GET /v1/messages`).
    ///
    /// # Errors
    ///
    /// A recusa do serviço, ou a falta dele.
    pub async fn messages(&self, chat: &str, since: Option<&str>, limit: u32) -> Result<Value, Refusal> {
        let limit = limit.to_string();
        let mut query = vec![("chat", chat), ("limit", limit.as_str())];
        query.extend(since.map(|since| ("since", since)));
        answered(self.client.call(Method::GET, "/v1/messages", &query, None).await)
    }

    /// Manda `text` a `chat`: só para o texto que o dono leu e aprovou no cartão do Assistente. Espera o desfecho.
    pub async fn send_approved(&self, chat: &str, text: &str, origin: &str) -> ApprovedEnd {
        if api_at_least(self, outbox::SEND_API, SEND_UNSUPPORTED).is_err() {
            return ApprovedEnd::NotSent(SEND_UNSUPPORTED.1.to_owned());
        }
        // Como o "Enviar" do rascunho: uma troca de versão no meio cortaria o envio.
        let turn = self.sending.lock().await;
        let Ok(guard) = self.installer.inline() else { return ApprovedEnd::NotSent(UPDATING_MSG.to_owned()) };
        let body = json!({"chat": chat, "text": text, "origin": origin});
        let draft = match answered(self.client.call(Method::POST, "/v1/outbox", &[], Some(&body)).await) {
            Ok(draft) => draft,
            Err(refusal) => return ApprovedEnd::NotSent(refusal.msg),
        };
        let Some(id) = draft["id"].as_str().filter(|id| outbox::id_ok(id)) else {
            return ApprovedEnd::NotSent("o serviço do WhatsApp criou o rascunho sem id".to_owned());
        };
        let path = format!("/v1/outbox/{id}");
        let sent = self.client.call(Method::POST, &format!("{path}/send"), &[], Some(&json!({"via": APPROVED_VIA}))).await;
        drop((guard, turn));
        // A resposta que se perdeu no caminho não diz nada: quem diz é o rascunho.
        let lost = matches!(sent, Err(CallError::Transport(_) | CallError::Untrusted(_)));
        let end = match answered(sent) {
            Err(refusal) if !lost => {
                self.decline(&path).await;
                ApprovedEnd::NotSent(refusal.msg)
            }
            _ => self.approved_end(&path).await,
        };
        self.outbox.poke();
        end
    }

    async fn decline(&self, path: &str) -> bool {
        answered(self.client.call(Method::POST, &format!("{path}/decline"), &[], None).await).is_ok()
    }

    async fn approved_end(&self, path: &str) -> ApprovedEnd {
        for _ in 0..END_POLLS {
            if let Ok(draft) = answered(self.client.call(Method::GET, path, &[], None).await) {
                match draft["state"].as_str().unwrap_or_default() {
                    "sent" => return ApprovedEnd::Sent,
                    "failed" if draft["error"] == "unconfirmed" => return ApprovedEnd::Uncertain(MAYBE_SENT.to_owned()),
                    "failed" => {
                        let why = draft["error"].as_str().filter(|why| !why.is_empty()).unwrap_or("sem motivo");
                        return ApprovedEnd::NotSent(format!("o WhatsApp não mandou a mensagem ({why})"));
                    }
                    // O pedido de envio não chegou: recusado aqui, ele também não vale mais se chegar depois.
                    "pending" if self.decline(path).await => return ApprovedEnd::NotSent("o serviço do WhatsApp não respondeu ao envio".to_owned()),
                    "declined" | "expired" => return ApprovedEnd::NotSent("o rascunho foi recusado antes de sair".to_owned()),
                    _ => {}
                }
            }
            tokio::time::sleep(END_POLL).await;
        }
        ApprovedEnd::Uncertain(MAYBE_SENT.to_owned())
    }
}
