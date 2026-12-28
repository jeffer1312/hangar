//! O preparo da conta pela API do servidor: o lançador só o pede e diz o que falta. Ele roda ao fundo, e a
//! abertura segue com o que a conta já tem, também com o servidor fora.
use std::path::Path;
use std::time::Duration;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

use super::Screen;
use crate::accounts::preparation::PREPARED_MARKER;

/// As únicas recusas: abrir subiria sobre uma conta que está sendo apagada ou trocando de login, ou que não existe mais.
const BUSY: &str = "a conta está em login, saída ou exclusão; tente quando terminar";
const GONE: &str = "a conta não existe mais";
/// Prazo de cada pedido.
const REQUEST: Duration = Duration::from_secs(5);
/// O `quote(..., safe='')`: só letras, números e `-._~` ficam.
pub(crate) const QUOTE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

/// Onde o servidor atende e com que token. O token não chega ao pane (é segredo do servidor): sem ele
/// no ambiente, vem do `.env`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Server { pub token: Option<String>, pub port: String }

pub(crate) struct Target<'a> {
    pub account: &'a str,
    pub cwd: &'a str,
    pub codex_home: &'a Path,
    pub server: Server,
}

/// `CP_AUTH_TOKEN`/`CP_PORT` do ambiente vencem o `.env` dos dados do usuário; porta padrão 8765.
pub(crate) fn server_of(env: &[(String, String)], home: &Path) -> Server {
    let backend = crate::session_open::cli::backend_dir_for_home(home);
    let pick = |key: &str| super::value_of(env, key).filter(|value| !value.is_empty()).map(str::to_owned)
        .or_else(|| hangar_core::user_data::env_value(home, backend.as_deref(), key).ok().flatten().filter(|value| !value.is_empty()));
    Server { token: pick("CP_AUTH_TOKEN"), port: pick("CP_PORT").unwrap_or_else(|| "8765".into()) }
}

fn path(account: &str, cwd: &str) -> String {
    format!("/api/codex-contas/{}/prepare?cwd={}", utf8_percent_encode(account, QUOTE), utf8_percent_encode(cwd, QUOTE))
}

async fn ask(server: &Server, method: reqwest::Method, path: &str) -> Result<serde_json::Map<String, Value>, String> {
    let token = server.token.as_deref().ok_or("CP_AUTH_TOKEN ausente")?;
    let port: u16 = server.port.trim().parse().map_err(|_| format!("CP_PORT inválida: {:?}", server.port))?;
    let client = crate::http_client().timeout(REQUEST).build().map_err(|error| error.to_string())?;
    let url = format!("http://127.0.0.1:{port}{path}");
    let response = match client.request(method, &url).bearer_auth(token).send().await {
        Ok(response) => response,
        Err(error) if error.is_connect() => return Err(format!("sem conexão com 127.0.0.1:{port}")),
        Err(error) if error.is_timeout() => return Err(format!("127.0.0.1:{port} não respondeu em 5 s")),
        Err(_) => return Err(format!("pedido a 127.0.0.1:{port} falhou")),
    };
    let status = response.status();
    let body = response.bytes().await.map_err(|_| "resposta do preparo interrompida")?;
    if !status.is_success() {
        // Pelo código, não pelo número: outro programa na porta também responde 404, e a conta existe.
        let answer: Value = serde_json::from_slice(&body).unwrap_or_default();
        return Err(match answer["detail"]["code"].as_str() {
            Some("account_busy") => BUSY.into(),
            Some("codex_account_not_found") => GONE.into(),
            _ => format!("HTTP {}", status.as_u16()),
        });
    }
    match serde_json::from_slice::<Value>(&body) {
        Ok(Value::Object(result)) => Ok(result),
        _ => Err("resposta do preparo não é o estado da conta".into()),
    }
}

/// Os códigos de pendência que vão à tela: só `[a-z0-9_]+`, nunca os parâmetros.
fn issues(result: &serde_json::Map<String, Value>) -> Vec<String> {
    let valid = |code: &str| !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    result.get("issues").and_then(Value::as_array).into_iter().flatten()
        .filter_map(|issue| issue.get("code").and_then(Value::as_str).filter(|code| valid(code)).map(str::to_owned)).collect()
}

fn refused(reason: &str) -> bool { reason == BUSY || reason == GONE }

/// Pede o preparo que falta e diz as pendências, sem segurar a abertura; `Err` é o motivo de não abrir.
pub(crate) async fn run(target: &Target<'_>, screen: &dyn Screen) -> Result<(), String> {
    let path = path(target.account, target.cwd);
    let first = match ask(&target.server, reqwest::Method::GET, &path).await {
        Ok(result) => result,
        Err(reason) if refused(&reason) => return Err(reason),
        Err(reason) => {
            // Sem o servidor, quem confia a pasta é o lançador.
            crate::session_open::codex::pretrust(target.codex_home, target.cwd);
            not_requested(target, &reason, screen);
            return Ok(());
        }
    };
    let marked = target.codex_home.join(PREPARED_MARKER).is_file();
    let state = first.get("status").and_then(Value::as_str);
    match state {
        Some("ready") => return Ok(()),
        Some("partial") => report(&first, screen),
        Some("error") if !marked => report(&first, screen),
        _ => {}
    }
    // Sem a marca pede sempre: o servidor junta com a rodada em curso, e "running" pode ser resto de uma que caiu.
    if (state != Some("running") || !marked)
        && let Err(reason) = ask(&target.server, reqwest::Method::POST, &path).await {
        if refused(&reason) { return Err(reason); }
        not_requested(target, &reason, screen);
        return Ok(());
    }
    if !marked {
        screen.say("os plugins e as skills da conta ainda estão sincronizando ao fundo; a sessão abre com o que ela já tem");
    }
    Ok(())
}

/// As pendências gravadas, sem segurar a abertura.
fn report(result: &serde_json::Map<String, Value>, screen: &dyn Screen) {
    for code in issues(result) {
        screen.say(&format!("pendência do preparo: {code}"));
    }
    screen.say("a sessão abre com pendências; confira a sincronização da conta");
}

/// O preparo não foi pedido: a conta abre como está.
fn not_requested(target: &Target<'_>, reason: &str, screen: &dyn Screen) {
    screen.say(&format!("o preparo da conta não foi pedido ({reason}); a sessão abre com o que ela já tem"));
    let partial = std::fs::read(target.codex_home.join(PREPARED_MARKER)).ok().and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .is_some_and(|marker| marker.get("status").and_then(Value::as_str) == Some("partial"));
    if partial {
        screen.say("a conta foi preparada com pendências; confira a sincronização da conta");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct Lines(Mutex<Vec<String>>);
    impl Screen for Lines {
        fn say(&self, line: &str) { self.0.lock().unwrap().push(line.to_owned()); }
    }
    impl Lines {
        fn new() -> Self { Self(Mutex::default()) }
        fn all(&self) -> Vec<String> { self.0.lock().unwrap().clone() }
    }

    /// Um servidor falso: responde cada pedido com o próximo da fila e grava método, caminho e token.
    async fn fake_server(replies: Vec<(u16, Value)>) -> (Server, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            let mut replies = replies.into_iter();
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).await.unwrap_or(0) == 1 { head.push(byte[0]); }
                let head = String::from_utf8_lossy(&head).into_owned();
                let first = head.lines().next().unwrap_or("").to_owned();
                let auth = head.lines().find_map(|line| line.strip_prefix("authorization: ").or_else(|| line.strip_prefix("Authorization: ")))
                    .unwrap_or("").to_owned();
                log.lock().unwrap().push(format!("{} {}", first.rsplit_once(' ').map_or(first.as_str(), |(request, _)| request), auth));
                let (status, body) = replies.next().unwrap_or((500, json!({})));
                let body = body.to_string();
                let reply = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        (Server { token: Some("fake-owner-token".into()), port }, seen)
    }

    fn target<'a>(home: &'a Path, server: Server) -> Target<'a> {
        Target { account: "x", cwd: "/repo com espaço é #%", codex_home: home, server }
    }

    const PATH: &str = "/api/codex-contas/x/prepare?cwd=%2Frepo%20com%20espa%C3%A7o%20%C3%A9%20%23%25";

    const SYNCING: &str = "os plugins e as skills da conta ainda estão sincronizando ao fundo; a sessão abre com o que ela já tem";

    /// Conta que nunca terminou um preparo: em andamento, parado ou com erro, a sessão abre sem esperar.
    #[tokio::test]
    async fn a_first_preparation_is_only_requested_and_never_holds_the_open() {
        let home = tempfile::tempdir().unwrap();
        let failed = vec!["pendência do preparo: x", "a sessão abre com pendências; confira a sincronização da conta", SYNCING];
        for (status, said) in [("running", vec![SYNCING]), ("idle", vec![SYNCING]), ("error", failed)] {
            let issues = if status == "error" { json!([{"code": "x"}]) } else { json!([]) };
            let (server, seen) = fake_server(vec![(200, json!({"status": status, "issues": issues})), (202, json!({"status": "running"}))]).await;
            let lines = Lines::new();
            run(&target(home.path(), server), &lines).await.unwrap();
            assert_eq!(lines.all(), said, "{status}");
            assert_eq!(*seen.lock().unwrap(), ["GET", "POST"].map(|method| format!("{method} {PATH} Bearer fake-owner-token")), "{status}");
        }
        let (server, _) = fake_server(vec![(200, json!({"status": "idle"})), (500, json!({}))]).await;
        let lines = Lines::new();
        run(&target(home.path(), server), &lines).await.unwrap();
        assert_eq!(lines.all(), ["o preparo da conta não foi pedido (HTTP 500); a sessão abre com o que ela já tem"]);
        let (server, _) = fake_server(vec![(200, json!({"status": "idle"})), (409, json!({"detail": {"code": "account_busy"}}))]).await;
        assert_eq!(run(&target(home.path(), server), &Lines::new()).await, Err(BUSY.to_owned()));
        for (status, code, reason) in [(409, "account_busy", BUSY), (404, "codex_account_not_found", GONE)] {
            let (server, _) = fake_server(vec![(status, json!({"detail": {"code": code}}))]).await;
            assert_eq!(run(&target(home.path(), server), &Lines::new()).await, Err(reason.to_owned()));
        }
        assert!(!home.path().join("config.toml").exists(), "a recusa não recria a pasta da conta");
        // Outro programa na porta: 404 sem o código da conta não recusa.
        let (server, _) = fake_server(vec![(404, json!({}))]).await;
        run(&target(home.path(), server), &Lines::new()).await.unwrap();
    }

    /// Já preparada: abre com as pendências gravadas, e o preparo é só pedido.
    #[tokio::test]
    async fn a_prepared_account_opens_with_the_recorded_issues() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join(PREPARED_MARKER), "{}").unwrap();
        for (status, asked) in [("running", 1), ("ready", 1), ("error", 2)] {
            let (server, seen) = fake_server(vec![(200, json!({"status": status, "issues": [{"code": "x"}]})), (202, json!({"status": "running"}))]).await;
            let lines = Lines::new();
            run(&target(home.path(), server), &lines).await.unwrap();
            assert_eq!((seen.lock().unwrap().len(), lines.all().len()), (asked, 0), "{status}");
        }
        let (server, seen) = fake_server(vec![(200, json!({"status": "partial", "issues": [
            {"code": "plugin_fora_do_marketplace", "params": {"segredo": "x"}}, {"code": "skill_x"}, {"code": "Inválido!"}, "texto", {"code": 3}]})),
            (202, json!({"status": "running"}))]).await;
        let lines = Lines::new();
        run(&target(home.path(), server), &lines).await.unwrap();
        assert_eq!(lines.all(), ["pendência do preparo: plugin_fora_do_marketplace", "pendência do preparo: skill_x",
            "a sessão abre com pendências; confira a sincronização da conta"]);
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    /// Servidor fora, sem token ou com erro: abre com a pasta pré-confiada, com ou sem a marca do preparo.
    #[tokio::test]
    async fn any_account_opens_without_the_server() {
        let down = Server { token: Some("t".into()), port: free_port() };
        let (failing, _) = fake_server(vec![(500, json!({}))]).await;
        let cases = [(down.clone(), format!("sem conexão com 127.0.0.1:{}", down.port)),
            (Server { token: None, port: "1".into() }, "CP_AUTH_TOKEN ausente".into()), (failing, "HTTP 500".into())];
        for (server, reason) in cases {
            let home = tempfile::tempdir().unwrap();
            let lines = Lines::new();
            run(&target(home.path(), server), &lines).await.unwrap();
            assert_eq!(lines.all(), [format!("o preparo da conta não foi pedido ({reason}); a sessão abre com o que ela já tem")]);
            assert_eq!(std::fs::read_to_string(home.path().join("config.toml")).unwrap(),
                "\n[projects.\"/repo com espaço é #%\"]\ntrust_level = \"trusted\"\n\n");
        }
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join(PREPARED_MARKER), json!({"version": 1, "status": "partial"}).to_string()).unwrap();
        let lines = Lines::new();
        run(&target(home.path(), down), &lines).await.unwrap();
        assert_eq!(lines.all().last().unwrap(), "a conta foi preparada com pendências; confira a sincronização da conta");
    }

    fn free_port() -> String { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string() }

    proptest::proptest! {
        /// Seja qual for a resposta do servidor, a tela só leva código no formato da regra.
        #[test]
        fn only_clean_codes_reach_the_screen(body in proptest_json()) {
            let Value::Object(result) = body else { return Ok(()) };
            let lines = Lines::new();
            report(&result, &lines);
            for line in lines.all() {
                if let Some(code) = line.strip_prefix("pendência do preparo: ") {
                    proptest::prop_assert!(code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'), "{line}");
                }
            }
        }
    }

    fn proptest_json() -> impl proptest::strategy::Strategy<Value = Value> {
        use proptest::prelude::*;
        let leaf = prop_oneof![Just(Value::Null), any::<bool>().prop_map(Value::from), any::<i64>().prop_map(Value::from),
            "[a-zA-Z0-9_ !é]{0,8}".prop_map(Value::from),
            prop_oneof![Just("ready"), Just("running"), Just("partial"), Just("error"), Just("ok"), Just("executando")].prop_map(Value::from)];
        leaf.prop_recursive(3, 24, 4, |inner| prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
            proptest::collection::btree_map(prop_oneof![Just("status".to_owned()), Just("estado".to_owned()), Just("issues".to_owned()),
                Just("code".to_owned()), Just("etapa".to_owned()), Just("texto".to_owned()), "[a-z]{1,4}".prop_map(String::from)], inner, 0..4)
                .prop_map(|map| Value::Object(map.into_iter().collect())),
        ])
    }
}
