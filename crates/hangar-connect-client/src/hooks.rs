//! Caixa de avisos de webhook no serviço: a máquina cadastra os endereços e busca o que chegou, já cifrado para ela.
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::account::{AccountSession, bearer};
use crate::client::{ConnectClient, segment};
use crate::error::{Code, Error, fail};
use crate::transport::{Method, Transport};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct InboxHook {
    pub id: String,
    pub token_hash: String,
    pub public_key: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct InboxDelivery {
    pub id: i64,
    pub hook_id: String,
    /// Segundos UTC.
    pub received_at: f64,
    /// Base64.
    pub sealed: String,
}

/// O que o serviço recusou ou deixou vencer desde que o endereço existe, por motivo.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct InboxDropped {
    pub hook_id: String,
    pub expired: u64,
    pub inbox_full: u64,
    pub rate_limited: u64,
    pub too_large: u64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct InboxPage {
    pub deliveries: Vec<InboxDelivery>,
    #[serde(default)]
    pub dropped: Vec<InboxDropped>,
}

fn parsed<R: DeserializeOwned>(answer: Value) -> Result<R, Error> {
    serde_json::from_value(answer).map_err(|_| fail(Code::ConnectResponseInvalid))
}

/// `session`: a chave da máquina, não a da conta.
impl<T: Transport> ConnectClient<T> {
    /// Cria ou troca o endereço; repetir com o mesmo conteúdo não muda nada.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido e [`Code::ConnectHookQuota`] no limite de endereços da máquina.
    pub async fn put_inbox_hook(&self, session: &AccountSession, id: &str, token_hash: &str, public_key: &str) -> Result<(), Error> {
        let body = json!({"token_hash": token_hash, "public_key": public_key});
        let path = format!("/v1/inbox/hooks/{}", segment(id));
        self.call(&session.service_url, &path, Method::Put, Some(body), bearer(session)).await.map(drop)
    }

    /// Apaga o endereço e o que ele guardava.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido.
    pub async fn delete_inbox_hook(&self, session: &AccountSession, id: &str) -> Result<(), Error> {
        self.call(&session.service_url, &format!("/v1/inbox/hooks/{}", segment(id)), Method::Delete, None, bearer(session)).await.map(drop)
    }

    /// # Errors
    ///
    /// Os de qualquer pedido e [`Code::ConnectResponseInvalid`] com resposta fora da forma.
    pub async fn inbox_hooks(&self, session: &AccountSession) -> Result<Vec<InboxHook>, Error> {
        #[derive(Deserialize)]
        struct Answer {
            hooks: Vec<InboxHook>,
        }
        let answer = self.call(&session.service_url, "/v1/inbox/hooks", Method::Get, None, bearer(session)).await?;
        parsed::<Answer>(answer).map(|answer| answer.hooks)
    }

    /// Sem nada guardado, o serviço segura a resposta até `wait` segundos: o prazo do cliente tem de ser maior.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido e [`Code::ConnectResponseInvalid`] com resposta fora da forma.
    pub async fn inbox_deliveries(&self, session: &AccountSession, wait: u8) -> Result<InboxPage, Error> {
        let path = format!("/v1/inbox/deliveries?wait={wait}");
        parsed(self.call(&session.service_url, &path, Method::Get, None, bearer(session)).await?)
    }

    /// Só depois de gravadas aqui: a confirmada some do serviço.
    ///
    /// # Errors
    ///
    /// Os de qualquer pedido.
    pub async fn ack_inbox_deliveries(&self, session: &AccountSession, ids: &[i64]) -> Result<(), Error> {
        self.call(&session.service_url, "/v1/inbox/deliveries/ack", Method::Post, Some(json!({"ids": ids})), bearer(session)).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Fake, body, header, json, route};
    use crate::{Request, Response};

    fn session() -> AccountSession {
        AccountSession { service_url: "https://connect.hangar.dev.br".into(), token: "chave".into(), name: None, device: None }
    }

    fn client(answer: impl Fn(&Request) -> Result<Response, Error> + Send + Sync + 'static) -> ConnectClient<Fake> {
        ConnectClient::new(Fake::new(answer))
    }

    #[tokio::test]
    async fn the_inbox_speaks_with_the_machine_key() {
        let client = client(|request| match route(request).as_str() {
            "GET connect.hangar.dev.br/v1/inbox/deliveries" => json(200, json!({
                "deliveries": [{"id": 7, "hook_id": "t1", "received_at": 1798282800.5, "sealed": "AAAA"}], "more": false,
                "dropped": [{"hook_id": "t1", "expired": 2, "inbox_full": 0, "rate_limited": 0, "too_large": 1}],
            })),
            _ => Ok(Response { status: 204, ..Response::default() }),
        });
        client.put_inbox_hook(&session(), "t1", "ab", "cd").await.unwrap();
        let page = client.inbox_deliveries(&session(), 25).await.unwrap();
        assert_eq!((page.deliveries[0].id, page.deliveries[0].hook_id.as_str()), (7, "t1"));
        assert_eq!((page.dropped[0].expired, page.dropped[0].too_large), (2, 1));
        client.ack_inbox_deliveries(&session(), &[7]).await.unwrap();
        client.delete_inbox_hook(&session(), "t1").await.unwrap();
        let calls = client.transport.calls();
        assert!(calls.iter().all(|call| header(call, "authorization") == Some("Bearer chave")));
        assert_eq!(body(&calls[0]), json!({"token_hash": "ab", "public_key": "cd"}));
        assert!(calls[1].url.ends_with("?wait=25"));
        assert_eq!(body(&calls[2]), json!({"ids": [7]}));
        assert_eq!(route(&calls[3]), "DELETE connect.hangar.dev.br/v1/inbox/hooks/t1");
    }

    /// O 404 do serviço antigo não traz o corpo dele: é "sem suporte", não "não existe".
    #[tokio::test]
    async fn an_old_service_is_told_apart_from_a_refusal() {
        let old = client(|_| Ok(Response { status: 404, ..Response::default() }));
        let error = old.put_inbox_hook(&session(), "t1", "ab", "cd").await.unwrap_err();
        assert_eq!((error.status(), error.from_service()), (Some(404), false));
        let full = client(|_| json(429, json!({"error": "limite", "reason": "hook_quota"})));
        assert_eq!(full.put_inbox_hook(&session(), "t1", "ab", "cd").await.unwrap_err().code(), Code::ConnectHookQuota);
    }
}
