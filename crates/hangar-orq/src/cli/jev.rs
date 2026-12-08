//! O Jev do `orq notify` (triagem) e do `orq advance` (integração vermelha): configuração, pedido e leitura.
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::{Value, json};

use hangar_core::pycompat::{py, pyjson, truthy};

const TYPESAFE_URL: &str = "https://api.typesafe.ai/v1/systemone";
const TYPESAFE_MODEL: &str = "jev-latest";
const OPENROUTER_URL: &str = "https://openrouter.ai/api/alpha/decisions";
const OPENROUTER_MODEL: &str = "~typesafe/jev-latest";
/// Prazo do pedido inteiro: Jev lento nunca segura a sessão que chamou o orq.
const TIMEOUT: Duration = Duration::from_secs(5);
/// O Jev lê só o fim de um recado longo.
const STATE_CHARS: usize = 20_000;

// Calibrados em recados reais de árbitro: trocar uma palavra ou um limite é medir de novo.
/// Probabilidade do "nothing" (a escolha vencedora) para descartar.
pub(crate) const DISCARD_P: f64 = 0.85;
/// Qualquer alerta acima disto mantém o árbitro acordado.
pub(crate) const VETO_P: f64 = 0.40;
pub(crate) const VETOES: [&str; 4] = ["context", "user", "problem", "deviation"];
pub(crate) static QUESTIONS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../fixtures/jev-questions.json")).expect("perguntas calibradas fixas")
});

/// Chave, endereço e modelo de um pedido.
#[derive(PartialEq)]
pub(crate) struct Config {
    pub(crate) key: String,
    pub(crate) url: String,
    pub(crate) model: String,
}

// A chave nunca sai num `{:?}` nem num `assert_eq!` que falha.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config").field("key", &"***").field("url", &self.url).field("model", &self.model).finish()
    }
}

/// O que o Jev respondeu sobre o recado.
#[derive(Debug, PartialEq)]
pub(crate) struct Answer {
    pub(crate) choice: Value,
    /// Probabilidade do "nothing" quando ele venceu; 0 em qualquer outra escolha.
    pub(crate) p: f64,
    pub(crate) veto: Vec<(&'static str, f64)>,
    /// As probabilidades finitas da escolha, para medir de novo depois.
    pub(crate) probs: Vec<(String, f64)>,
}

impl Answer {
    /// Só um "nothing" seguro e sem veto descarta; NaN nunca descarta.
    pub(crate) fn would_drop(&self) -> bool {
        self.choice.as_str() == Some("nothing")
            && self.p >= DISCARD_P
            && self.veto.iter().all(|(_, value)| *value <= VETO_P)
    }
}

/// A configuração do Jev. Execução comum lê só o ambiente (e a chave antiga do `settings.json`);
/// execução auto lê antes o `runtime-config.json` da conta, que a tela do Jev grava.
pub(crate) fn config(auto: bool) -> Config {
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|dir| !dir.is_empty()).map(PathBuf::from);
    config_in(&crate::common::home(), config_dir, auto, |name| std::env::var(name).ok())
}

/// O `config` com a casa, a pasta da conta e o ambiente dados.
pub(crate) fn config_in(home: &Path, config_dir: Option<PathBuf>, auto: bool, lookup: impl Fn(&str) -> Option<String>) -> Config {
    let runtime = if auto {
        let base = config_dir.unwrap_or_else(|| home.join(".claude"));
        json_object(&base.join("runtime-config.json"))
    } else {
        Value::Null
    };
    let settings = json_object(&home.join(".claude").join("settings.json"));
    resolve(&runtime, &settings["env"], lookup)
}

/// Runtime-config acima do ambiente; chave, endereço e modelo vêm juntos da fonte que deu a chave.
fn resolve(runtime: &Value, settings_env: &Value, lookup: impl Fn(&str) -> Option<String>) -> Config {
    let var = |name: &str| lookup(name).as_deref().and_then(nonblank);
    let (key, endpoint, model) = match text(&runtime["jev_api_key"]) {
        Some(key) => (key, text(&runtime["jev_endpoint"]), text(&runtime["jev_model"])),
        None => (
            var("TYPESAFE_API_KEY").or_else(|| text(&settings_env["TYPESAFE_API_KEY"])).unwrap_or_default(),
            var("JEV_ENDPOINT"),
            var("JEV_MODEL"),
        ),
    };
    // Só os testes apontam o pedido para um Jev falso.
    let endpoint = var("ORQ_JEV_URL").or(endpoint);
    let (url, model) = destination(&key, endpoint.as_deref(), model.as_deref());
    Config { key, url, model }
}

/// Regra do destino do Jev; muda junto com as outras cópias (lista em docs/decisoes/plataforma.md, "Uma configuração
/// do Jev…"). OpenRouter quando o endereço é dele ou, sem endereço, quando a chave é `sk-or-`; lá o
/// apelido `typesafe/…-latest` precisa do `~`.
fn destination(key: &str, endpoint: Option<&str>, model: Option<&str>) -> (String, String) {
    let openrouter = match endpoint {
        Some(endpoint) => endpoint.contains("openrouter.ai"),
        None => key.trim().starts_with("sk-or-"),
    };
    if openrouter {
        let mut model = model.unwrap_or(OPENROUTER_MODEL).to_owned();
        if model.starts_with("typesafe/") && model.ends_with("-latest") {
            model.insert(0, '~');
        }
        return (endpoint.unwrap_or(OPENROUTER_URL).to_owned(), model);
    }
    (endpoint.unwrap_or(TYPESAFE_URL).to_owned(), model.unwrap_or(TYPESAFE_MODEL).to_owned())
}

/// Pergunta ao Jev; o erro vem como `<Tipo>: <detalhe>` do Python, para o registro da sombra, e
/// nunca deixa o Jev descartar um recado.
pub(crate) fn ask(config: &Config, text: &str) -> Result<Answer, String> {
    if config.key.is_empty() {
        return Err("no key".into());
    }
    let body = json!({"model": config.model, "state": state(text), "questions": QUESTIONS.clone()});
    read(&post(config, pyjson::dumps(&body, false).into_bytes())?)
}

/// A vencedora da pergunta `choice` `name` quando o Jev tem certeza (`min_p`); `None` na dúvida,
/// em `none`, sem chave ou em qualquer falha: aí decide a regra de quem chamou.
pub(crate) fn pick(config: &Config, text: &str, name: &str, question: &Value, min_p: f64) -> Option<String> {
    if config.key.is_empty() {
        return None;
    }
    let mut questions = serde_json::Map::new();
    questions.insert(name.to_owned(), question.clone());
    let body = json!({"model": config.model, "state": state(text), "questions": Value::Object(questions)});
    let reply = post(config, pyjson::dumps(&body, false).into_bytes()).ok()?;
    let answer = reply.get("answers")?.get(name)?;
    let choice = answer.get("choice")?.as_str()?;
    let p = answer.get("probabilities").and_then(|ps| ps.get(choice)).map_or(Some(0.0), |p| float(p).ok())?;
    let known = question["criteria"].get(choice).is_some();
    (known && choice != "none" && p >= min_p).then(|| choice.to_owned())
}

/// O Jev lê só o fim de um texto longo.
fn state(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(STATE_CHARS)..].iter().collect()
}

fn post(config: &Config, body: Vec<u8>) -> Result<Value, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("OSError: {error}"))?;
    let result = runtime.block_on(async {
        let client = hangar_core::net::http_client()
            .timeout(TIMEOUT)
            .build()
            .map_err(|error| failure(false, "URLError", &error))?;
        let response = client
            .post(config.url.as_str())
            .header("authorization", format!("Bearer {}", config.key))
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .map_err(|error| failure(error.is_timeout(), "URLError", &error))?;
        let status = response.status();
        if !status.is_success() {
            let reason = status.canonical_reason().unwrap_or("");
            return Err(failure(false, "HTTPError", &format!("HTTP Error {}: {reason}", status.as_u16())));
        }
        // Corpo menor que o prometido (conexão caiu no meio) é o `IncompleteRead` do Python.
        let bytes = response
            .bytes()
            .await
            .map_err(|error| failure(error.is_timeout(), "IncompleteRead", &error))?;
        let reply = serde_json::from_slice::<Value>(&bytes).map_err(|error| failure(false, "JSONDecodeError", &error))?;
        Ok::<Value, String>(reply)
    });
    // Sem isto o drop do runtime espera o DNS travado e o prazo de 5 s deixa de ser total.
    runtime.shutdown_background();
    result
}

/// `f"{type(e).__name__}: {str(e)[:120]}"`.
fn failure(timed_out: bool, name: &str, error: &dyn std::fmt::Display) -> String {
    if timed_out {
        return "TimeoutError: timed out".into();
    }
    let detail: String = error.to_string().chars().take(120).collect();
    format!("{name}: {detail}")
}

/// A leitura do `jev_ask` do Python, na mesma ordem: a escolha, os vetos e as probabilidades.
fn read(reply: &Value) -> Result<Answer, String> {
    let answers = item(reply, "answers")?;
    let kind = item(answers, "kind")?;
    let kind = kind.as_object().ok_or_else(|| no_attribute(kind, "get"))?;
    let choice = kind.get("choice").cloned().unwrap_or(Value::Null);
    let probabilities = kind.get("probabilities").filter(|value| truthy(value));
    let p = if choice.as_str() == Some("nothing") {
        match probabilities {
            None => 0.0,
            Some(Value::Object(map)) => map.get("nothing").and_then(real).unwrap_or(0.0),
            Some(other) => return Err(no_attribute(other, "get")),
        }
    } else {
        0.0
    };
    let veto = VETOES
        .iter()
        .map(|key| Ok((*key, float(item(item(answers, key)?, "noul")?)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let probs = match probabilities {
        None => Vec::new(),
        Some(Value::Object(map)) => map
            .iter()
            .filter_map(|(key, value)| finite(value).map(|number| (key.clone(), number)))
            .collect(),
        Some(other) => return Err(no_attribute(other, "items")),
    };
    Ok(Answer { choice, p, veto, probs })
}

/// `valor[chave]` do Python.
fn item<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    match value {
        Value::Object(map) => map.get(key).ok_or_else(|| format!("KeyError: '{key}'")),
        other => Err(format!("TypeError: {} object is not subscriptable by '{key}'", type_name(other))),
    }
}

fn no_attribute(value: &Value, name: &str) -> String {
    format!("AttributeError: {} object has no attribute '{name}'", type_name(value))
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "'NoneType'",
        Value::Bool(_) => "'bool'",
        Value::Number(number) if number.is_f64() => "'float'",
        Value::Number(_) => "'int'",
        Value::String(_) => "'str'",
        Value::Array(_) => "'list'",
        Value::Object(_) => "'dict'",
    }
}

/// `float(x)` do Python: número, `bool` ou texto com número.
fn float(value: &Value) -> Result<f64, String> {
    match value {
        Value::Bool(flag) => Ok(f64::from(u8::from(*flag))),
        Value::Number(number) => number
            .as_f64()
            .ok_or_else(|| "OverflowError: int too large to convert to float".to_owned()),
        Value::String(raw) => py::strip(raw)
            .replace('_', "")
            .parse::<f64>()
            .map_err(|_| format!("ValueError: could not convert string to float: '{raw}'")),
        other => Err(format!(
            "TypeError: float() argument must be a string or a real number, not {}",
            type_name(other)
        )),
    }
}

/// `isinstance(p, (int, float))`, com `bool` dentro.
fn real(value: &Value) -> Option<f64> {
    match value {
        Value::Bool(flag) => Some(f64::from(u8::from(*flag))),
        Value::Number(number) => number.as_f64(),
        _ => None,
    }
}

/// Número de verdade (sem `bool`) e finito.
fn finite(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

/// Arquivo ilegível, quebrado ou que não é objeto vale ausente.
fn json_object(path: &Path) -> Value {
    std::fs::read(path)
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .filter(Value::is_object)
        .unwrap_or(Value::Null)
}

fn text(value: &Value) -> Option<String> {
    value.as_str().and_then(nonblank)
}

fn nonblank(raw: &str) -> Option<String> {
    Some(py::strip(raw)).filter(|value| !value.is_empty()).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        move |name: &str| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    #[test]
    fn calibrated_questions_and_thresholds_do_not_change() {
        // O hash de `json.dumps(JEV_QUESTIONS, sort_keys=True)` medido na calibração.
        assert_eq!(
            crate::common::sha256(&pyjson::dumps(&QUESTIONS, true)),
            "ca05f591a55f640dd759536f4f33976a01a375f632c68ac345f39c62d1d4c22f"
        );
        assert_eq!((DISCARD_P, VETO_P, VETOES), (0.85, 0.40, ["context", "user", "problem", "deviation"]));
        assert_eq!(VETO_P, hangar_core::orq_codec::conductor::JEV_VETO_P, "o painel do condutor e o orq vetam no mesmo limiar");
        let keys: Vec<&str> = QUESTIONS.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["kind", "context", "user", "problem", "deviation"]);
    }

    #[test]
    fn the_runtime_config_wins_over_the_environment_and_brings_its_destination() {
        let runtime = json!({"jev_api_key": "rc-key", "jev_endpoint": "https://rc/v1", "jev_model": "rc-model"});
        let environment = env(&[("TYPESAFE_API_KEY", "env-key"), ("JEV_ENDPOINT", "https://env/v1"), ("JEV_MODEL", "env-model")]);
        assert_eq!(
            resolve(&runtime, &Value::Null, &environment),
            Config { key: "rc-key".into(), url: "https://rc/v1".into(), model: "rc-model".into() }
        );
        assert_eq!(
            resolve(&Value::Null, &Value::Null, &environment),
            Config { key: "env-key".into(), url: "https://env/v1".into(), model: "env-model".into() }
        );
    }

    #[test]
    fn without_a_key_anywhere_it_is_the_typesafe_with_no_key() {
        assert_eq!(
            resolve(&json!({"jev_api_key": "  "}), &json!({"TYPESAFE_API_KEY": ""}), env(&[("TYPESAFE_API_KEY", " ")])),
            Config { key: String::new(), url: TYPESAFE_URL.into(), model: TYPESAFE_MODEL.into() }
        );
    }

    #[test]
    fn the_old_settings_key_counts_after_the_environment() {
        let settings = json!({"TYPESAFE_API_KEY": "s"});
        assert_eq!(resolve(&Value::Null, &settings, env(&[])).key, "s");
        assert_eq!(resolve(&Value::Null, &settings, env(&[("TYPESAFE_API_KEY", "k")])).key, "k");
    }

    #[test]
    fn an_openrouter_key_or_address_gets_the_openrouter_defaults() {
        let alone = resolve(&json!({"jev_api_key": "sk-or-v1-x"}), &Value::Null, env(&[]));
        assert_eq!((alone.url.as_str(), alone.model.as_str()), (OPENROUTER_URL, OPENROUTER_MODEL));
        let named = resolve(
            &json!({"jev_api_key": "sk-or-v1-x", "jev_endpoint": OPENROUTER_URL, "jev_model": "typesafe/jev-latest"}),
            &Value::Null,
            env(&[]),
        );
        assert_eq!(named.model, "~typesafe/jev-latest", "sem o til o OpenRouter recusa");
        let elsewhere = resolve(
            &Value::Null,
            &Value::Null,
            env(&[("TYPESAFE_API_KEY", "sk-or-x"), ("JEV_ENDPOINT", "http://127.0.0.1:9/v1"), ("JEV_MODEL", "typesafe/jev-1.13")]),
        );
        assert_eq!((elsewhere.url.as_str(), elsewhere.model.as_str()), ("http://127.0.0.1:9/v1", "typesafe/jev-1.13"));
        let bare = resolve(&json!({"jev_api_key": "k", "jev_endpoint": OPENROUTER_URL, "jev_model": ""}), &Value::Null, env(&[]));
        assert_eq!(bare.model, OPENROUTER_MODEL, "endereço do OpenRouter nunca leva o nome da Typesafe");
    }

    /// Casa com a pasta `conta` e o runtime-config dela.
    fn account(runtime: &str) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("conta")).unwrap();
        std::fs::write(home.path().join("conta/runtime-config.json"), runtime).unwrap();
        home
    }

    #[test]
    fn a_common_run_ignores_the_runtime_config() {
        let home = account(r#"{"jev_api_key": "sk-or-v1-x", "jev_endpoint": "https://rc/v1", "jev_model": "rc-model"}"#);
        let config = config_in(home.path(), Some(home.path().join("conta")), false, env(&[]));
        assert_eq!(config, Config { key: String::new(), url: TYPESAFE_URL.into(), model: TYPESAFE_MODEL.into() });
    }

    #[test]
    fn an_auto_run_reads_the_runtime_config_of_the_account() {
        let home = account(r#"{"jev_api_key": "tk", "jev_endpoint": "https://jev.local/v1", "jev_model": "m1"}"#);
        let config = config_in(home.path(), Some(home.path().join("conta")), true, env(&[]));
        assert_eq!(config, Config { key: "tk".into(), url: "https://jev.local/v1".into(), model: "m1".into() });
    }

    #[test]
    fn without_a_config_dir_the_runtime_config_comes_from_the_home() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join(".claude")).unwrap();
        std::fs::write(home.path().join(".claude/runtime-config.json"), r#"{"jev_api_key": "da-home"}"#).unwrap();
        assert_eq!(config_in(home.path(), None, true, env(&[])).key, "da-home");
    }

    #[test]
    fn crooked_account_files_count_as_absent_and_the_settings_key_counts() {
        for crooked in ["[]", "{torto"] {
            let home = account(crooked);
            assert_eq!(config_in(home.path(), Some(home.path().join("conta")), true, env(&[])).key, "", "{crooked}");
        }
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join(".claude")).unwrap();
        std::fs::write(home.path().join(".claude/settings.json"), "[]").unwrap();
        assert_eq!(config_in(home.path(), None, false, env(&[])).key, "");
        std::fs::write(home.path().join(".claude/settings.json"), r#"{"env": {"TYPESAFE_API_KEY": "s"}}"#).unwrap();
        assert_eq!(config_in(home.path(), None, false, env(&[])).key, "s");
    }

    #[test]
    fn the_test_address_replaces_any_endpoint() {
        let config = resolve(&json!({"jev_api_key": "k", "jev_endpoint": "https://rc/v1"}), &Value::Null, env(&[("ORQ_JEV_URL", "http://127.0.0.1:1/t")]));
        assert_eq!((config.url.as_str(), config.model.as_str()), ("http://127.0.0.1:1/t", TYPESAFE_MODEL));
    }

    fn answers(choice: &str, p: f64, veto: f64) -> Value {
        let mut answers = json!({"kind": {"choice": choice, "probabilities": {choice: p}}});
        for key in VETOES {
            answers[key] = json!({"noul": veto});
        }
        json!({"answers": answers})
    }

    #[test]
    fn a_sure_nothing_without_veto_drops_at_the_limits() {
        assert!(read(&answers("nothing", 0.85, 0.40)).unwrap().would_drop());
        assert!(!read(&answers("nothing", 0.84, 0.1)).unwrap().would_drop());
        assert!(!read(&answers("nothing", 0.9, 0.41)).unwrap().would_drop());
        let act = read(&answers("act", 0.99, 0.0)).unwrap();
        assert_eq!((act.p, act.would_drop()), (0.0, false));
    }

    #[test]
    fn a_nan_veto_never_drops() {
        let mut reply = answers("nothing", 0.97, 0.1);
        reply["answers"]["deviation"] = json!({"noul": "nan"});
        let answer = read(&reply).unwrap();
        assert!(answer.veto[3].1.is_nan());
        assert!(!answer.would_drop());
    }

    #[test]
    fn a_missing_or_crooked_answer_is_a_python_error() {
        let mut reply = answers("nothing", 0.9, 0.1);
        reply["answers"].as_object_mut().unwrap().remove("deviation");
        assert_eq!(read(&reply).unwrap_err(), "KeyError: 'deviation'");
        assert!(read(&json!({"answers": "torto"})).unwrap_err().starts_with("TypeError"));
        assert!(read(&json!({"answers": {"kind": {"choice": "nothing", "probabilities": [1]}}})).unwrap_err().starts_with("AttributeError"));
        let mut reply = answers("act", 0.9, 0.1);
        reply["answers"]["user"] = json!({"noul": null});
        assert!(read(&reply).unwrap_err().starts_with("TypeError"));
    }

    #[test]
    fn only_finite_numbers_are_kept_as_probabilities() {
        let mut reply = answers("act", 0.94, 0.1);
        reply["answers"]["kind"]["probabilities"] = json!({"act": 0.94, "nothing": 0.06, "flag": true, "texto": "0.5"});
        let answer = read(&reply).unwrap();
        assert_eq!(answer.probs, [("act".to_owned(), 0.94), ("nothing".to_owned(), 0.06)]);
        assert_eq!(answer.p, 0.0);
    }

    #[test]
    fn no_key_asks_nothing() {
        let config = Config { key: String::new(), url: "http://127.0.0.1:1/".into(), model: "m".into() };
        assert_eq!(ask(&config, "x").unwrap_err(), "no key");
        assert_eq!(pick(&config, "x", "red", &json!({"criteria": {"back": "b"}}), 0.85), None);
    }

    #[test]
    fn pick_takes_a_sure_known_choice_and_nothing_else() {
        use std::io::{Read, Write};
        let question = json!({"type": "choice", "criteria": {"back": "b", "retry": "r", "none": "n"}});
        let cases = [
            (json!({"choice": "retry", "probabilities": {"retry": 0.95}}), Some("retry")),
            (json!({"choice": "retry", "probabilities": {"retry": 0.5}}), None),
            (json!({"choice": "none", "probabilities": {"none": 0.99}}), None),
            (json!({"choice": "outra", "probabilities": {"outra": 0.99}}), None),
        ];
        for (reply, want) in cases {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
            let body = json!({"answers": {"red": reply}}).to_string();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut seen = Vec::new();
                let mut buf = [0u8; 4096];
                // O corpo do pedido termina no fecho do JSON: basta ler até ele.
                while !String::from_utf8_lossy(&seen).ends_with('}') {
                    let n = stream.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    seen.extend_from_slice(&buf[..n]);
                }
                let head = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(body.as_bytes()).unwrap();
                String::from_utf8_lossy(&seen).into_owned()
            });
            let config = Config { key: "k".into(), url, model: "m".into() };
            assert_eq!(pick(&config, "integração vermelha", "red", &question, 0.85).as_deref(), want);
            let request = server.join().unwrap();
            assert!(request.contains("\"criteria\": {\"back\""), "{request}");
        }
    }
}
