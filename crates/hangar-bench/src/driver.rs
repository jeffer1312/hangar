//! Conversa com o servidor do Hangar: abrir a sessão da execução, ler a lista, o histórico e fechar.
//! A rodada fala com o servidor só por [`Driver`]; o teste troca a implementação HTTP por uma falsa.
use std::future::Future;
use std::time::Duration;

use serde_json::{Value, json};

pub(crate) use hangar_session_open_policy::BenchEnv;

use crate::suite::{Competitor, Harness};

/// `clean`, `user` ou `user_no_memory`, pelo mesmo nome que o servidor lê.
pub(crate) fn parse_env(value: &str) -> Option<BenchEnv> {
    serde_json::from_value(json!(value)).ok()
}

/// A recusa do servidor ao ambiente que o harness não tem, dada antes de montar cópia e rodar `setup`.
pub(crate) fn env_unsupported(env: BenchEnv, competitor: &Competitor) -> Option<String> {
    let (code, text) = env.unsupported_by(competitor.harness.provider())?;
    Some(format!("{code}: {text} (competidor {:?}; use --env user)", competitor.id))
}

/// O que a abertura devolveu e a rodada grava.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Opened {
    /// O nome que vale em lista, histórico e fechamento (o servidor pode saneá-lo).
    pub name: String,
    pub jsonl: Option<String>,
    /// O que o ambiente limpo não desligou e o que saiu além do pedido.
    pub env_left_on: Vec<String>,
    pub env_removed: Vec<String>,
    /// A conta que a sessão usou, pelo id da lista de cotas (`claude:<config_dir>`, `codex:<CODEX_HOME>`); nula
    /// quando a abertura não diz (Claude na conta padrão).
    pub account: Option<String>,
    /// O envelope de leitura em que a sessão sobe (`bwrap`, `sandbox-exec`); nulo = sem envelope.
    pub isolation: Option<String>,
}

/// Os campos da linha de `GET /api/sessions` que a espera lê.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Row {
    pub name: String,
    pub state: String,
    pub jsonl: Option<String>,
    pub last_reply_at: Option<f64>,
    pub problema: Option<String>,
    pub limited: bool,
    pub limit_reset: Option<String>,
}

/// Fim do `DELETE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Closed {
    /// O servidor confirmou o fechamento.
    Confirmed,
    /// O servidor não conhecia o nome: já estava fechada.
    Gone,
    /// 500 `session_kill_unconfirmed`: o processo pode seguir vivo; a cópia fica.
    KillUnconfirmed,
    Failed(String),
}

/// Falha de uma chamada. `Unknown` (503, servidor fora do ar, prazo) é "não sei": quem espera tenta de novo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DriverError {
    Unknown(String),
    Refused { status: u16, code: Option<String>, message: String },
}

impl std::fmt::Display for DriverError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(detail) => write!(formatter, "servidor sem resposta: {detail}"),
            Self::Refused { status, code: Some(code), message } => write!(formatter, "HTTP {status} {code}: {message}"),
            Self::Refused { status, code: None, message } => write!(formatter, "HTTP {status}: {message}"),
        }
    }
}

/// O servidor visto pela rodada. Os futuros são `Send` para cada execução rodar na sua tarefa.
pub(crate) trait Driver: Send + Sync + 'static {
    fn open(&self, body: Value) -> impl Future<Output = Result<Opened, DriverError>> + Send;
    fn list(&self) -> impl Future<Output = Result<Vec<Row>, DriverError>> + Send;
    /// Eventos do chat (`ChatEvent`) da conversa inteira, sem reabrir a sessão.
    fn history(&self, name: &str) -> impl Future<Output = Result<Vec<Value>, DriverError>> + Send;
    fn close(&self, name: &str) -> impl Future<Output = Closed> + Send;
    /// As linhas de `GET /api/cotas`, a lista que as telas usam para sugerir conta.
    fn quotas(&self) -> impl Future<Output = Result<Value, DriverError>> + Send;
}

/// Tudo que o pedido de abertura precisa além do competidor.
pub(crate) struct OpenSpec<'a> {
    pub name: &'a str,
    pub cwd: &'a str,
    pub competitor: &'a Competitor,
    pub env: BenchEnv,
    pub prompt: &'a str,
    /// O envelope de leitura pedido; `None` quando a máquina não isola.
    pub isolation: Option<&'a hangar_bench_isolation::Request>,
}

/// O corpo do `POST /api/sessions` pelo contrato da bancada: permissão total do harness, sem terminal,
/// conta só quando o competidor dá uma (e então forçada), enunciado no corpo (nunca em argv) e, no
/// limpo, sem Code Mode e sem Jev (os padrões salvos do usuário não entram).
pub(crate) fn open_body(spec: &OpenSpec<'_>) -> Value {
    let competitor = spec.competitor;
    let permission = match competitor.harness {
        Harness::Claude | Harness::Antigravity => "bypassPermissions",
        Harness::Codex => "Full Access",
    };
    let mut body = json!({
        "name": spec.name,
        "cwd": spec.cwd,
        "provider": competitor.harness.as_str(),
        "model": competitor.model,
        "permission_mode": permission,
        "headless": true,
        "bench_env": spec.env.name(),
        "initial_prompt": spec.prompt,
        // Sempre explícita: sem ela o Codex herda a do `config.toml` de quem roda, também no ambiente limpo.
        "service_tier": competitor.service_tier.name(),
    });
    if let Some(effort) = &competitor.effort {
        body["effort"] = json!(effort);
    }
    if let Some(account) = &competitor.account {
        let key = if competitor.harness == Harness::Codex { "codex_account" } else { "config_dir" };
        body[key] = json!(expand_home(account));
        body["force_account"] = json!(true);
    }
    if let Some(engine) = &competitor.engine {
        body["engine"] = json!(engine);
    }
    if let Some(account) = &competitor.engine_account {
        body["engine_account"] = json!(account);
    }
    if spec.env == BenchEnv::Clean {
        body["code_mode"] = json!(false);
        body["jev"] = json!(false);
    }
    if let Some(isolation) = spec.isolation {
        body["bench_isolation"] = json!(isolation);
    }
    body
}

/// `~/x` com a pasta do usuário: o servidor recebe caminho absoluto.
pub(crate) fn expand_home(path: &str) -> String {
    match std::env::home_dir() {
        Some(home) => hangar_core::account_env::expand(path, &home).to_string_lossy().into_owned(),
        None => path.to_owned(),
    }
}

/// Lê a resposta da abertura.
pub(crate) fn parse_opened(body: &Value) -> Result<Opened, String> {
    let name = body["name"].as_str().filter(|name| !name.is_empty()).ok_or("a resposta da abertura não traz o nome")?;
    let list = |key: &str| -> Vec<String> {
        body[key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
    };
    Ok(Opened {
        name: name.to_owned(),
        jsonl: body["jsonl"].as_str().filter(|path| !path.is_empty()).map(str::to_owned),
        env_left_on: list("env_left_on"),
        env_removed: list("env_removed"),
        account: opened_account(body),
        isolation: body["isolation"].as_str().filter(|name| !name.is_empty()).map(str::to_owned),
    })
}

/// O id da conta na lista de cotas: `conta` já vem nele (Codex, motor); o Claude, pelo `config_dir`.
fn opened_account(body: &Value) -> Option<String> {
    let text = |key: &str| body[key].as_str().filter(|value| !value.is_empty());
    text("conta").map(str::to_owned).or_else(|| text("config_dir").map(|dir| format!("claude:{dir}")))
}

/// Lê as linhas da lista; linha sem nome é ignorada.
pub(crate) fn parse_rows(body: &Value) -> Result<Vec<Row>, String> {
    let rows = body.as_array().ok_or("a lista de sessões não é um array")?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let name = row["name"].as_str()?.to_owned();
            Some(Row {
                name,
                state: row["state"].as_str().unwrap_or("idle").to_owned(),
                jsonl: row["jsonl"].as_str().filter(|path| !path.is_empty()).map(str::to_owned),
                last_reply_at: row["last_reply_at"].as_f64(),
                problema: row["problema"].as_str().filter(|code| !code.is_empty()).map(str::to_owned),
                limited: row["limited"].as_bool().unwrap_or(false),
                limit_reset: row["limit_reset"].as_str().map(str::to_owned),
            })
        })
        .collect())
}

/// O `code` de uma recusa (`{"detail": {"code": …}}` ou `{"detail": "…"}`) e a mensagem para o humano.
fn refusal(status: u16, bytes: &[u8]) -> DriverError {
    let text = String::from_utf8_lossy(bytes).trim().to_owned();
    let parsed: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
    let detail = &parsed["detail"];
    let code = detail["code"].as_str().map(str::to_owned);
    let message = detail["msg"]
        .as_str()
        .or_else(|| detail["message"].as_str())
        .or_else(|| detail.as_str())
        .map_or_else(|| text.chars().take(500).collect(), str::to_owned);
    DriverError::Refused { status, code, message }
}

/// Fechamento: 404 é sessão que já não existe; 500 `session_kill_unconfirmed` fica à parte.
fn closed_from(result: Result<Value, DriverError>) -> Closed {
    match result {
        Ok(_) => Closed::Confirmed,
        Err(DriverError::Refused { status: 404, .. }) => Closed::Gone,
        Err(DriverError::Refused { code: Some(code), .. }) if code == "session_kill_unconfirmed" => Closed::KillUnconfirmed,
        Err(error) => Closed::Failed(error.to_string()),
    }
}

/// Com que a bancada se identifica no `POST /api/sessions`: sem ela o servidor recusa o `bench_env`.
pub const OPEN_KEY_HEADER: &str = "x-hangar-bench-key";

/// A chave da bancada, derivada da senha do dono para o servidor e o `hangar-bench` do terminal chegarem à mesma.
#[must_use]
pub fn open_key(token: &str) -> String {
    hangar_core::ids::sha256_hex(format!("hangar-bench-open\n{token}").as_bytes())
}

/// O servidor desta máquina por HTTP, com a senha do dono.
pub(crate) struct HttpDriver {
    client: reqwest::Client,
    base: reqwest::Url,
    token: String,
}

/// A abertura sobe o harness (o Codex abre um app-server): prazo maior que o das leituras.
const OPEN_TIMEOUT: Duration = Duration::from_secs(180);
const READ_TIMEOUT: Duration = Duration::from_secs(120);

impl HttpDriver {
    /// # Errors
    ///
    /// Endereço inválido ou cliente HTTP que não sobe.
    pub(crate) fn new(base: &str, token: String) -> Result<Self, String> {
        let base = reqwest::Url::parse(base).map_err(|error| format!("endereço do servidor {base:?}: {error}"))?;
        let client = hangar_core::net::http_client()
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|error| format!("cliente HTTP: {error}"))?;
        Ok(Self { client, base, token })
    }

    fn url(&self, segments: &[&str]) -> Result<reqwest::Url, DriverError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|()| DriverError::Refused { status: 0, code: None, message: "endereço do servidor sem caminho".to_owned() })?
            .pop_if_empty()
            .extend(segments);
        Ok(url)
    }

    fn open_request(&self, body: &Value) -> Result<reqwest::RequestBuilder, DriverError> {
        let url = self.url(&["api", "sessions"])?;
        let bytes = serde_json::to_vec(body).unwrap_or_default();
        Ok(self.client.post(url).header(reqwest::header::CONTENT_TYPE, "application/json").header(OPEN_KEY_HEADER, open_key(&self.token)).body(bytes))
    }

    async fn call(&self, request: reqwest::RequestBuilder, timeout: Duration) -> Result<Value, DriverError> {
        let unknown = |detail: String| DriverError::Unknown(detail);
        let exchange = async {
            let response = request.bearer_auth(&self.token).send().await.map_err(|error| unknown(error.without_url().to_string()))?;
            let status = response.status().as_u16();
            let bytes = response.bytes().await.map_err(|error| unknown(error.without_url().to_string()))?;
            Ok::<_, DriverError>((status, bytes))
        };
        let (status, bytes) = tokio::time::timeout(timeout, exchange)
            .await
            .map_err(|_| unknown(format!("sem resposta em {} s", timeout.as_secs())))??;
        match status {
            200..=299 if bytes.is_empty() => Ok(Value::Null),
            200..=299 => serde_json::from_slice(&bytes).map_err(|error| DriverError::Refused {
                status,
                code: None,
                message: format!("resposta ilegível: {error}"),
            }),
            503 => Err(match refusal(status, &bytes) {
                DriverError::Refused { message, .. } => unknown(format!("HTTP 503: {message}")),
                other => other,
            }),
            _ => Err(refusal(status, &bytes)),
        }
    }
}

impl Driver for HttpDriver {
    async fn open(&self, body: Value) -> Result<Opened, DriverError> {
        let answer = self.call(self.open_request(&body)?, OPEN_TIMEOUT).await?;
        parse_opened(&answer).map_err(|message| DriverError::Refused { status: 200, code: None, message })
    }

    async fn list(&self) -> Result<Vec<Row>, DriverError> {
        let url = self.url(&["api", "sessions"])?;
        let answer = self.call(self.client.get(url), READ_TIMEOUT).await?;
        parse_rows(&answer).map_err(|message| DriverError::Refused { status: 200, code: None, message })
    }

    async fn history(&self, name: &str) -> Result<Vec<Value>, DriverError> {
        let mut url = self.url(&["api", "sessions", name, "history"])?;
        // Sem `no_reopen`, ler o histórico de uma sessão parada a reabriria.
        url.query_pairs_mut().append_pair("no_reopen", "1");
        match self.call(self.client.get(url), READ_TIMEOUT).await? {
            Value::Array(events) => Ok(events),
            _ => Err(DriverError::Refused { status: 200, code: None, message: "o histórico não é um array".to_owned() }),
        }
    }

    async fn close(&self, name: &str) -> Closed {
        let result = match self.url(&["api", "sessions", name]) {
            Ok(url) => self.call(self.client.delete(url), READ_TIMEOUT).await,
            Err(error) => Err(error),
        };
        closed_from(result)
    }

    async fn quotas(&self) -> Result<Value, DriverError> {
        let mut url = self.url(&["api", "cotas"])?;
        // A leitura nova, como o Atualizar das telas: o cache pode ser de antes da rodada.
        url.query_pairs_mut().append_pair("forcar", "1");
        self.call(self.client.get(url), READ_TIMEOUT).await
    }
}

/// O texto da última resposta do agente na conversa; sem resposta, vazio.
pub(crate) fn last_reply(events: &[Value]) -> String {
    events
        .iter()
        .rev()
        .find(|event| event["kind"] == "assistant_msg" && event["text"].as_str().is_some_and(|text| !text.trim().is_empty()))
        .and_then(|event| event["text"].as_str())
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn competitor(harness: Harness) -> Competitor {
        Competitor {
            id: "c".into(),
            name: "C".into(),
            harness,
            model: "m".into(),
            effort: Some("high".into()),
            account: None,
            engine: None,
            engine_account: None,
            service_tier: hangar_session_open_policy::ServiceTier::Default,
        }
    }

    #[test]
    fn the_bench_identifies_itself_when_it_opens_a_session() {
        let driver = HttpDriver::new("http://127.0.0.1:8765", "senha".into()).unwrap();
        let competitor = competitor(Harness::Claude);
        let body = open_body(&OpenSpec { name: "b", cwd: "/w", competitor: &competitor, env: BenchEnv::User, prompt: "p", isolation: None });
        let request = driver.open_request(&body).unwrap().build().unwrap();
        assert_eq!(request.url().path(), "/api/sessions");
        assert_eq!(request.headers().get(OPEN_KEY_HEADER).unwrap().to_str().unwrap(), open_key("senha"));
        assert_ne!(open_key("senha"), open_key("outra"));
    }

    #[test]
    fn clean_claude_body_follows_the_contract() {
        let competitor = competitor(Harness::Claude);
        let body = open_body(&OpenSpec { name: "bench-x", cwd: "/w", competitor: &competitor, env: BenchEnv::Clean, prompt: "faça", isolation: None });
        assert_eq!(body, json!({
            "name": "bench-x", "cwd": "/w", "provider": "claude", "model": "m", "permission_mode": "bypassPermissions",
            "headless": true, "bench_env": "clean", "initial_prompt": "faça", "effort": "high", "code_mode": false, "jev": false,
            "service_tier": "default",
        }));
    }

    #[test]
    fn codex_always_gets_the_service_tier_in_every_environment() {
        let mut competitor = competitor(Harness::Codex);
        for env in [BenchEnv::Clean, BenchEnv::User, BenchEnv::UserNoMemory] {
            let body = open_body(&OpenSpec { name: "b", cwd: "/w", competitor: &competitor, env, prompt: "p", isolation: None });
            assert_eq!(body["service_tier"], "default", "{env:?}");
        }
        competitor.service_tier = hangar_session_open_policy::ServiceTier::Ultrafast;
        let body = open_body(&OpenSpec { name: "b", cwd: "/w", competitor: &competitor, env: BenchEnv::User, prompt: "p", isolation: None });
        assert_eq!(body["service_tier"], "ultrafast");
    }

    #[test]
    fn codex_gets_full_access_and_its_account_forced() {
        let mut competitor = competitor(Harness::Codex);
        competitor.account = Some("outra".into());
        let body = open_body(&OpenSpec { name: "b", cwd: "/w", competitor: &competitor, env: BenchEnv::User, prompt: "p", isolation: None });
        assert_eq!(body["permission_mode"], "Full Access");
        assert_eq!((body["codex_account"].as_str(), body["force_account"].as_bool()), (Some("outra"), Some(true)));
        assert!(body.get("config_dir").is_none());
        // No ambiente do usuário, Code Mode e Jev ficam com os padrões dele.
        assert!(body.get("code_mode").is_none() && body.get("jev").is_none());
    }

    #[test]
    fn without_account_there_is_no_force() {
        let body = open_body(&OpenSpec { name: "b", cwd: "/w", competitor: &competitor(Harness::Antigravity), env: BenchEnv::User, prompt: "p", isolation: None });
        assert!(body.get("force_account").is_none() && body.get("config_dir").is_none());
        assert_eq!(body["permission_mode"], "bypassPermissions");
    }

    #[test]
    fn engine_fields_pass_through() {
        let mut competitor = competitor(Harness::Claude);
        competitor.engine = Some("motor".into());
        competitor.engine_account = Some("conta".into());
        let body = open_body(&OpenSpec { name: "b", cwd: "/w", competitor: &competitor, env: BenchEnv::Clean, prompt: "p", isolation: None });
        assert_eq!((body["engine"].as_str(), body["engine_account"].as_str()), (Some("motor"), Some("conta")));
    }

    #[test]
    fn env_names_are_the_server_ones_and_clean_refuses_antigravity() {
        assert_eq!((parse_env("clean"), parse_env("user"), parse_env("sujo")), (Some(BenchEnv::Clean), Some(BenchEnv::User), None));
        assert_eq!(parse_env("user_no_memory"), Some(BenchEnv::UserNoMemory));
        let refusal = env_unsupported(BenchEnv::Clean, &competitor(Harness::Antigravity)).unwrap();
        assert!(refusal.starts_with("bench_clean_unsupported: o ambiente limpo da bancada não existe no antigravity"), "{refusal}");
        assert_eq!(env_unsupported(BenchEnv::Clean, &competitor(Harness::Codex)), None);
    }

    /// Sem memória: só Claude e Codex sabem desligar a memória; o ambiente do usuário existe em todos.
    #[test]
    fn the_user_env_without_memory_refuses_antigravity_and_keeps_the_user_choices() {
        let refusal = env_unsupported(BenchEnv::UserNoMemory, &competitor(Harness::Antigravity)).unwrap();
        assert!(refusal.starts_with("bench_no_memory_unsupported: o ambiente do usuário sem memória da bancada não existe no antigravity"), "{refusal}");
        assert!(refusal.contains("--env user"), "{refusal}");
        for harness in [Harness::Claude, Harness::Codex] {
            assert_eq!(env_unsupported(BenchEnv::UserNoMemory, &competitor(harness)), None);
        }
        assert_eq!(env_unsupported(BenchEnv::User, &competitor(Harness::Antigravity)), None);
        let body = open_body(&OpenSpec { name: "b", cwd: "/w", competitor: &competitor(Harness::Claude), env: BenchEnv::UserNoMemory, prompt: "p", isolation: None });
        assert_eq!(body["bench_env"], "user_no_memory");
        assert!(body.get("code_mode").is_none() && body.get("jev").is_none(), "Code Mode e Jev ficam com os padrões do usuário");
    }

    #[test]
    fn opened_reads_the_name_and_the_env_gaps() {
        let opened = parse_opened(&json!({"name": "b", "jsonl": null, "bench_env": "clean",
            "env_left_on": ["codex_global_instructions"], "env_removed": ["codex_project_hooks"], "isolation": "bwrap"})).unwrap();
        assert_eq!(opened, Opened {
            name: "b".into(), jsonl: None,
            env_left_on: vec!["codex_global_instructions".into()], env_removed: vec!["codex_project_hooks".into()], account: None,
            isolation: Some("bwrap".into()),
        });
        assert!(parse_opened(&json!({"ok": true})).is_err());
    }

    /// A conta usada sai no formato do id da lista de cotas: a do Codex (e a do motor) vem pronta em `conta`, a do
    /// Claude pelo `config_dir`.
    #[test]
    fn opened_names_the_account_by_its_quota_id() {
        let account = |body: Value| parse_opened(&body).unwrap().account;
        assert_eq!(account(json!({"name": "b", "conta": "codex:/h/.codex", "config_dir": null})).as_deref(), Some("codex:/h/.codex"));
        assert_eq!(account(json!({"name": "b", "conta": null, "config_dir": "/h/.claude-x"})).as_deref(), Some("claude:/h/.claude-x"));
        assert_eq!(account(json!({"name": "b", "conta": "", "config_dir": null})), None);
    }

    #[test]
    fn rows_keep_the_fields_the_wait_reads() {
        let rows = parse_rows(&json!([{"name": "b", "state": "working", "jsonl": "/t.jsonl", "last_reply_at": 12.5,
            "problema": null, "limited": true, "limit_reset": "18h"}, {"state": "idle"}])).unwrap();
        assert_eq!(rows, vec![Row {
            name: "b".into(), state: "working".into(), jsonl: Some("/t.jsonl".into()), last_reply_at: Some(12.5),
            problema: None, limited: true, limit_reset: Some("18h".into()),
        }]);
    }

    #[test]
    fn close_tells_kill_unconfirmed_and_gone_apart() {
        let refused = |status, code: Option<&str>| Err(DriverError::Refused { status, code: code.map(str::to_owned), message: String::new() });
        assert_eq!(closed_from(refused(500, Some("session_kill_unconfirmed"))), Closed::KillUnconfirmed);
        assert_eq!(closed_from(refused(404, Some("erro_sessao_inexistente"))), Closed::Gone);
        assert!(matches!(closed_from(refused(500, Some("outro"))), Closed::Failed(_)));
        assert_eq!(closed_from(Ok(json!({"ok": true}))), Closed::Confirmed);
    }

    #[test]
    fn refusal_reads_the_code_and_the_message() {
        let error = refusal(409, br#"{"detail": {"code": "erro_nome_em_uso", "msg": "ja existe"}}"#);
        assert_eq!(error, DriverError::Refused { status: 409, code: Some("erro_nome_em_uso".into()), message: "ja existe".into() });
        let plain = refusal(422, r#"{"detail": "corpo inválido"}"#.as_bytes());
        assert_eq!(plain, DriverError::Refused { status: 422, code: None, message: "corpo inválido".into() });
    }

    #[test]
    fn last_reply_is_the_last_assistant_text() {
        let events = [json!({"kind": "assistant_msg", "text": "primeira"}), json!({"kind": "tool_use", "text": null}),
            json!({"kind": "assistant_msg", "text": "final"}), json!({"kind": "assistant_msg", "text": "  "})];
        assert_eq!(last_reply(&events), "final");
        assert_eq!(last_reply(&[]), "");
    }
}
