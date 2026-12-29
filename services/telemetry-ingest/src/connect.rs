//! Retrato do Hangar Connect para a seção própria do painel, lido do serviço do Connect a cada pedido pelo
//! servidor, e o limite de máquinas de cada conta, gravado lá. Não passa pelo Postgres nem se junta aos dados anônimos da telemetria.
use std::num::NonZeroU32;
use std::time::Duration;

use serde_json::Value;

/// Curto: o painel espera esta leitura para desenhar a seção.
const TIMEOUT: Duration = Duration::from_secs(4);

pub struct Source {
    base: String,
    key: String,
    agent: ureq::Agent,
}

#[derive(Debug, PartialEq)]
pub enum Fault {
    /// O Connect recusou a chave ou não tem uma.
    Key,
    /// Fora do ar, lento demais ou resposta que não é o retrato.
    Unreachable,
    /// A conta não existe mais no Connect.
    Missing,
}

impl Source {
    /// `CONNECT_ADMIN_URL` (o IP do `docker0` na VPS, `http://10.0.0.1:9101`) e `CONNECT_ADMIN_KEY`; sem os dois, a
    /// seção diz que não está configurada.
    pub fn from_env() -> Option<Source> {
        let get = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        Some(Source::new(&get("CONNECT_ADMIN_URL")?, &get("CONNECT_ADMIN_KEY")?))
    }

    pub fn new(url: &str, key: &str) -> Source {
        let config = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).user_agent("hangar-telemetry-ingest").proxy(None).build();
        Source { base: format!("{}/admin/v1", url.trim_end_matches('/')), key: key.to_owned(), agent: ureq::Agent::new_with_config(config) }
    }

    pub async fn overview(&self) -> Result<Value, Fault> {
        let (agent, url, key) = (self.agent.clone(), format!("{}/overview", self.base), self.key.clone());
        let read = tokio::task::spawn_blocking(move || {
            let mut response = match agent.get(&url).header("authorization", format!("Bearer {key}")).call() {
                Ok(response) => response,
                // 404: o Connect está sem `HC_ADMIN_KEY`, e a rota nem existe.
                Err(ureq::Error::StatusCode(401 | 404)) => return Err(Fault::Key),
                Err(error) => return Err(unreachable(&error)),
            };
            let body = response.body_mut().read_to_string().map_err(|e| unreachable(&e))?;
            serde_json::from_str(&body).map_err(|e| unreachable(&e))
        });
        read.await.unwrap_or_else(|e| Err(unreachable(&e)))
    }

    /// `limit` nulo é sem limite.
    pub async fn set_machine_limit(&self, account: &str, limit: Option<NonZeroU32>) -> Result<(), Fault> {
        // O nome entra no endereço: barra ou ponto ali alcançaria outra rota com a chave de administração.
        if account.is_empty() || !account.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(Fault::Missing);
        }
        let (agent, url, key) = (self.agent.clone(), format!("{}/accounts/{account}/machine-limit", self.base), self.key.clone());
        let body = serde_json::json!({"machine_limit": limit}).to_string();
        let write = tokio::task::spawn_blocking(move || {
            match agent.put(&url).header("authorization", format!("Bearer {key}")).content_type("application/json").send(body) {
                Ok(_) => Ok(()),
                Err(ureq::Error::StatusCode(401)) => Err(Fault::Key),
                Err(ureq::Error::StatusCode(404)) => Err(Fault::Missing),
                Err(error) => Err(unreachable(&error)),
            }
        });
        write.await.unwrap_or_else(|e| Err(unreachable(&e)))
    }
}

fn unreachable(error: &dyn std::fmt::Display) -> Fault {
    eprintln!("telemetry-ingest: connect: {error}");
    Fault::Unreachable
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    /// Responde uma vez com `reply` e devolve o pedido que chegou.
    async fn once(reply: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let served = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            socket.write_all(reply.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        (url, served)
    }

    #[tokio::test]
    async fn sends_the_machine_limit_and_tells_a_missing_account() {
        let (url, served) = once("HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n").await;
        assert_eq!(Source::new(&url, "chave").set_machine_limit("ana", NonZeroU32::new(5)).await, Ok(()));
        let request = served.await.unwrap();
        assert!(request.starts_with("PUT /admin/v1/accounts/ana/machine-limit "), "{request}");
        assert!(request.to_ascii_lowercase().contains("authorization: bearer chave\r\n"), "{request}");

        let (url, served) = once("HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
        assert_eq!(Source::new(&url, "chave").set_machine_limit("ana", None).await, Err(Fault::Missing));
        served.await.unwrap();

        // Nem sai da máquina: o endereço não tem quem responda.
        for name in ["", "../overview", "a/b"] {
            assert_eq!(Source::new("http://connect.invalid", "chave").set_machine_limit(name, None).await, Err(Fault::Missing), "{name:?}");
        }
    }

    #[tokio::test]
    async fn reads_the_overview_with_the_key_and_tells_a_refused_key_from_a_service_that_is_down() {
        let body = r#"{"accounts":[],"events":[],"events_total":0}"#;
        let ok: &'static str = Box::leak(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).into_boxed_str());
        let (url, served) = once(ok).await;
        assert_eq!(Source::new(&url, "chave").overview().await, Ok(serde_json::json!({"accounts": [], "events": [], "events_total": 0})));
        let request = served.await.unwrap();
        assert!(request.starts_with("GET /admin/v1/overview "), "{request}");
        assert!(request.to_ascii_lowercase().contains("authorization: bearer chave\r\n"), "{request}");

        let (url, served) = once("HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
        assert_eq!(Source::new(&url, "errada").overview().await, Err(Fault::Key));
        served.await.unwrap();

        let (url, served) = once("HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
        assert_eq!(Source::new(&url, "chave").overview().await, Err(Fault::Key));
        served.await.unwrap();

        let (url, served) = once("HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nno").await;
        assert_eq!(Source::new(&url, "chave").overview().await, Err(Fault::Unreachable));
        served.await.unwrap();

        // Porta fechada: o listener sai de cena antes do pedido.
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
        assert_eq!(Source::new(&format!("http://{closed}"), "chave").overview().await, Err(Fault::Unreachable));
    }
}
