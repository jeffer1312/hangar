//! Os padrões e as opções da abertura são da máquina de destino.
use super::{Api, Failure};
use serde::{Deserialize, Serialize};
use serde_json::json;

type Choice = (String, String, String);

#[derive(Serialize, Deserialize)]
struct Defaults { model: String, effort: String, permission: String }

#[derive(Deserialize)]
struct Selection {
    defaults: Option<Defaults>,
    #[serde(default)] account_permission: Option<String>, #[serde(default)] account_permission_headless: Option<String>,
}

/// O modo que a abertura sem escolha vai usar no Antigravity e no OpenCode: com terminal e sem.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountMode { pub terminal: Option<String>, pub headless: Option<String> }

fn parse(value: serde_json::Value) -> Result<Selection, Failure> {
    serde_json::from_value(value).map_err(|_| Failure::local("invalid_response"))
}

/// As opções da tela Beta que valem para toda abertura no servidor (`/api/session-options`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionOptions { pub conversation_beta: bool, pub code_mode: bool }

#[derive(Deserialize)]
struct OptionsSelection { configured: bool, options: SessionOptions }

impl Api {
    /// A escolha da tela Beta guardada neste computador vai ao servidor uma vez, sem pisar na de lá. A cópia que
    /// ninguém mexeu não é escolha: gravá-la faria o primeiro computador a conectar decidir por todos.
    pub async fn import_session_options(&self) -> Result<(), Failure> {
        let look = crate::appearance::get();
        let local = SessionOptions { conversation_beta: look.conversation_beta, code_mode: look.claude_code_mode };
        if local == SessionOptions::default() { return Ok(()); }
        self.save_session_options(local, true).await.map(drop)
    }

    /// Sem nada gravado no servidor, a cópia deste computador vai para lá, sem pisar numa gravação que chegue antes.
    pub async fn read_session_options(&self, local: SessionOptions) -> Result<SessionOptions, Failure> {
        let selection: OptionsSelection = serde_json::from_value(self.server_read(&["session-options"], &[], 10).await?)
            .map_err(|_| Failure::local("invalid_response"))?;
        if !selection.configured && local != SessionOptions::default() { return self.save_session_options(local, true).await; }
        Ok(selection.options)
    }

    pub async fn save_session_options(&self, options: SessionOptions, if_absent: bool) -> Result<SessionOptions, Failure> {
        let selection: OptionsSelection = serde_json::from_value(self.server_send_query(reqwest::Method::PUT, &["session-options"], &[],
            Some(json!({"options": options, "if_absent": if_absent})), 10).await?).map_err(|_| Failure::local("invalid_response"))?;
        Ok(selection.options)
    }

    /// Lê a flag Beta "Nova coordenação" do servidor (`/api/coordination/beta`); 404 em servidor antigo = desligado.
    pub async fn read_coordination_beta(&self) -> Result<bool, Failure> {
        match self.server_read(&["coordination", "beta"], &[], 10).await {
            Ok(value) => value["enabled"].as_bool().ok_or_else(|| Failure::local("invalid_response")),
            Err(failure) if failure.status == Some(404) => Ok(false),
            Err(failure) => Err(failure),
        }
    }

    /// Grava a flag Beta "Nova coordenação" no servidor (`PUT /api/coordination/beta`).
    pub async fn save_coordination_beta(&self, enabled: bool) -> Result<bool, Failure> {
        let value = self.server_send_query(
            reqwest::Method::PUT,
            &["coordination", "beta"],
            &[],
            Some(json!({"enabled": enabled})),
            10,
        ).await?;
        value["enabled"].as_bool().ok_or_else(|| Failure::local("invalid_response"))
    }

    /// O padrão marcado e o modo que a abertura sem escolha vai usar (`account_permission`, só no Antigravity e no OpenCode).
    pub async fn read_session_default_and_mode(&self, query: &[(&str, &str)])
        -> Result<(Option<Choice>, AccountMode), Failure> {
        let selection = parse(self.server_read(&["session-defaults"], query, 10).await?)?;
        let mode = AccountMode {
            terminal: selection.account_permission.filter(|mode| !mode.is_empty()),
            headless: selection.account_permission_headless.filter(|mode| !mode.is_empty()),
        };
        Ok((selection.defaults.map(|d| (d.model, d.effort, d.permission)), mode))
    }

    pub async fn save_session_default(&self, query: &[(&str, &str)], choice: Option<Choice>) -> Result<Option<Choice>, Failure> {
        let defaults = choice.map(|(model, effort, permission)| Defaults { model, effort, permission });
        let selection = parse(self.server_send_query(reqwest::Method::PUT, &["session-defaults"], query,
            Some(json!({"defaults": defaults, "if_absent": false})), 10).await?)?;
        Ok(selection.defaults.map(|d| (d.model, d.effort, d.permission)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    #[tokio::test]
    async fn the_default_is_read_and_removed_in_the_scope_of_the_engine_account() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in [
                json!({"configured":true, "defaults":{"model":"sonnet", "effort":"low", "permission":"manual"}}),
                json!({"configured":true, "defaults":null}),
                json!({"configured":true, "defaults":null}),
            ] {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    head.push_str(&line);
                    if line == "\r\n" { break; }
                }
                assert!(head.to_ascii_lowercase().contains("authorization: bearer fixture-owner\r\n"));
                let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:")
                    .map(|n| n.trim().parse::<usize>().unwrap())).unwrap_or(0);
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.unwrap();
                requests.push((head.lines().next().unwrap().to_owned(), (!body.is_empty())
                    .then(|| serde_json::from_slice::<serde_json::Value>(&body).unwrap())));
                let reply = reply.to_string();
                stream.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).as_bytes()).await.unwrap();
            }
            requests
        });
        let api = Api::new(&format!("http://{address}"), "fixture-owner").unwrap();
        let query = [("provider", "claude"), ("engine", "proxy"), ("engine_account", "one")];
        assert_eq!(api.read_session_default_and_mode(&query).await.unwrap().0, Some(("sonnet".into(), "low".into(), "manual".into())));
        assert_eq!(api.save_session_default(&query, None).await.unwrap(), None);
        assert_eq!(api.read_session_default_and_mode(&query).await.unwrap().0, None);
        let requests = server.await.unwrap();
        assert_eq!(requests.iter().map(|(head, _)| head.split_whitespace().next().unwrap()).collect::<Vec<_>>(), ["GET", "PUT", "GET"]);
        assert_eq!(requests[1].1, Some(json!({"defaults":null, "if_absent":false})));
        for (head, _) in requests {
            let uri = url::Url::parse(&format!("http://fixture{}", head.split_whitespace().nth(1).unwrap())).unwrap();
            assert_eq!(uri.path(), "/api/session-defaults");
            assert_eq!(uri.query_pairs().collect::<std::collections::BTreeMap<_, _>>(),
                [("provider".into(), "claude".into()), ("engine".into(), "proxy".into()), ("engine_account".into(), "one".into())].into());
        }
    }

    /// Servidor que nunca gravou as opções não responde "desligado" por cima da escolha deste computador.
    #[tokio::test]
    async fn reading_unset_options_imports_this_computer_copy() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in [
                json!({"configured":false, "options":{"conversation_beta":false, "code_mode":false}}),
                json!({"configured":false, "options":{"conversation_beta":false, "code_mode":false}}),
                json!({"configured":true, "options":{"conversation_beta":true, "code_mode":true}}),
            ] {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    head.push_str(&line);
                    if line == "\r\n" { break; }
                }
                let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:")
                    .map(|n| n.trim().parse::<usize>().unwrap())).unwrap_or(0);
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.unwrap();
                requests.push((head.lines().next().unwrap().to_owned(), (!body.is_empty())
                    .then(|| serde_json::from_slice::<serde_json::Value>(&body).unwrap())));
                let reply = reply.to_string();
                stream.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).as_bytes()).await.unwrap();
            }
            requests
        });
        let api = Api::new(&format!("http://{address}"), "fixture-owner").unwrap();
        // Cópia que ninguém mexeu não é escolha: não marca o servidor como configurado.
        assert_eq!(api.read_session_options(SessionOptions::default()).await.unwrap(), SessionOptions::default());
        let local = SessionOptions { conversation_beta: true, code_mode: true };
        assert_eq!(api.read_session_options(local).await.unwrap(), local);
        let requests = server.await.unwrap();
        assert_eq!(requests.iter().map(|(head, _)| head.split_whitespace().next().unwrap()).collect::<Vec<_>>(), ["GET", "GET", "PUT"]);
        assert_eq!(requests[2].1, Some(json!({"options":{"conversation_beta":true, "code_mode":true}, "if_absent":true})));
    }
}
