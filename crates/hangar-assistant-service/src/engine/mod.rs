//! Os motores em que a rodada do Assistente roda: a lista do dono (ou a ordem automática), as linhas que cada um
//! escreve e como cada desfecho se lê.
pub mod antigravity;
pub mod claude;
pub mod codex;

use hangar_api::assistant::{EngineProvider, RoundCall, Settings};
use hangar_claude_p::Output;
use serde_json::Value;

use super::Host;

/// O motor de uma tentativa. `account` `None` é a conta padrão; `model` `None` é o padrão do motor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    pub provider: EngineProvider,
    pub account: Option<String>,
    pub model: Option<String>,
}

impl Engine {
    /// Como a rodada grava a conta e a mensagem a mostra: a do Claude como sempre (a pasta ou "padrão"), a dos
    /// outros com o motor na frente.
    pub fn label(&self) -> String {
        let account = self.account.as_deref().unwrap_or("padrão");
        match self.provider {
            EngineProvider::Claude => account.to_owned(),
            other => format!("{}:{account}", other.as_str()),
        }
    }
}

/// Por que a tentativa não chegou a ter saída.
pub enum Failure {
    Start(String),
    Timeout,
    Stopped,
}

/// O desfecho de uma tentativa que terminou com saída.
#[derive(Debug, PartialEq, Eq)]
pub enum Classified {
    Done,
    Limited,
    NotLoggedIn,
    /// Passou do freio de gasto da rodada (só o Claude informa gasto).
    Budget,
    /// O motor não chegou ao turno (o modelo pedido foi recusado, por exemplo): a rodada tenta o próximo.
    Unavailable(String),
    Failed(String),
}

/// Um motor da lista que a rodada pulou, com o motivo.
#[derive(Debug, PartialEq, Eq)]
pub struct Skipped {
    pub label: String,
    pub why: Skip,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Skip {
    /// O programa do motor não está nesta máquina.
    NotInstalled,
    /// A leitura de cota diz que a conta está sem login (só Codex e Antigravity: a do Claude no macOS fica no
    /// Keychain e a leitura erraria).
    NoLogin,
    /// O uso da conta passou de `Settings::quota_ceiling_pct`.
    OverCeiling,
}

/// Os motores na ordem em que a rodada tenta e os que ela pula. `installed` são os agentes desta máquina
/// (`placement::facts::AGENTS`); `None` = a leitura falhou, e nenhum é pulado por isso.
pub fn candidates(settings: &Settings, rows: &[Value], installed: Option<&[String]>, now: f64) -> (Vec<Engine>, Vec<Skipped>) {
    let listed: Vec<Engine> = if settings.engines.is_empty() {
        automatic(settings, rows)
    } else {
        settings.engines.iter().map(|slot| Engine { provider: slot.provider, account: slot.account.clone(), model: (!slot.model.is_empty()).then(|| slot.model.clone()) }).collect()
    };
    let (mut kept, mut skipped) = (Vec::new(), Vec::new());
    for engine in listed {
        let row = row_of(rows, &engine);
        let why = if installed.is_some_and(|agents| !agents.iter().any(|a| a == engine.provider.as_str())) {
            Some(Skip::NotInstalled)
        } else if engine.provider != EngineProvider::Claude && row.is_some_and(|r| r["estado"] == "sem_credencial") {
            Some(Skip::NoLogin)
        } else if row
            .and_then(|r| hangar_quota_priority::general_usage(r["janelas"].as_array()?, now))
            .is_some_and(|usage| usage >= f64::from(settings.quota_ceiling_pct))
        {
            Some(Skip::OverCeiling)
        } else {
            None
        };
        match why {
            Some(why) => skipped.push(Skipped { label: engine.label(), why }),
            None => kept.push(engine),
        }
    }
    (kept, skipped)
}

/// Sem lista do dono: as contas Claude na ordem de `claude_p::order` com o modelo de `Settings::model`, depois as
/// Codex e as Antigravity que a leitura de cota conhece, no modelo padrão de cada uma.
fn automatic(settings: &Settings, rows: &[Value]) -> Vec<Engine> {
    let mut out: Vec<Engine> = hangar_claude_p::order(rows)
        .into_iter()
        .map(|account| Engine { provider: EngineProvider::Claude, account, model: Some(settings.model.clone()) })
        .collect();
    for provider in [EngineProvider::Codex, EngineProvider::Antigravity] {
        out.extend(rows.iter().filter(|r| r["provedor"] == provider.as_str()).map(|r| Engine {
            provider,
            account: r["conta"].as_str().map(str::to_owned),
            model: None,
        }));
    }
    out
}

/// A linha de cota do motor: a do Claude pela pasta (a padrão é a `ativa`), as outras pelo campo `conta`.
fn row_of<'a>(rows: &'a [Value], engine: &Engine) -> Option<&'a Value> {
    rows.iter().filter(|r| r["provedor"] == engine.provider.as_str()).find(|r| match (engine.provider, engine.account.as_deref()) {
        (EngineProvider::Claude, None) => r["ativa"] == true,
        (EngineProvider::Claude, Some(dir)) => r["id"].as_str().map(|v| v.strip_prefix("claude:").unwrap_or(v)) == Some(dir),
        (_, account) => r["conta"].as_str() == account,
    })
}

/// O motor leva ao modelo o que é do dono sem o servidor ver e sem jeito suportado de tirar: a rodada nasce como tendo
/// lido dado do dono, e a resposta do número de agente a quem não é o dono vira cartão.
pub fn carries_owner_data(provider: EngineProvider) -> bool {
    match provider {
        // `--setting-sources ""`: nada do perfil da conta, nem o `CLAUDE.md` global.
        EngineProvider::Claude => false,
        // O `codex exec` lê o `AGENTS.md`/`AGENTS.override.md` do `CODEX_HOME`, e nenhuma flag pula esse nível.
        EngineProvider::Codex => true,
        // O `agy` lê a pasta interna (conversas, memória, histórico) e as personalizações do `~/.gemini`.
        EngineProvider::Antigravity => true,
    }
}

/// A chamada que o modelo pediu. Nasce `failed`: a que fica sem resultado (rodada interrompida) não foi feita.
fn started_call(tool: &str, arguments: Value) -> RoundCall {
    RoundCall { tool: tool.to_owned(), arguments, failed: true, unread: false, file: None }
}

/// As chamadas que a linha traz, com o `id` que o resultado cita; nascem `failed` até o resultado chegar.
pub fn tool_calls(provider: EngineProvider, line: &str) -> Vec<(String, RoundCall)> {
    match provider {
        EngineProvider::Claude => claude::tool_calls(line),
        EngineProvider::Codex => codex::tool_calls(line),
        EngineProvider::Antigravity => antigravity::tool_calls(line),
    }
}

/// O `id` de cada resultado e, no que voltou com erro, o código que abre o texto dele.
pub fn tool_results(provider: EngineProvider, line: &str) -> Vec<(String, Option<String>)> {
    match provider {
        EngineProvider::Claude => claude::tool_results(line),
        EngineProvider::Codex => codex::tool_results(line),
        EngineProvider::Antigravity => antigravity::tool_results(line),
    }
}

/// O gasto que a linha informa; só o Claude informa.
pub fn cost(provider: EngineProvider, line: &str) -> Option<f64> {
    match provider {
        EngineProvider::Claude => claude::result_cost(line),
        EngineProvider::Codex | EngineProvider::Antigravity => None,
    }
}

pub fn classify(st: &dyn Host, provider: EngineProvider, out: &Output) -> Classified {
    match provider {
        EngineProvider::Claude => st.claude_outcome(out),
        EngineProvider::Codex => codex::classify(out),
        EngineProvider::Antigravity => antigravity::classify(out),
    }
}

/// O código antes do primeiro `:` do texto do erro (`código: frase`, como o MCP do Assistente responde); vazio quando
/// o texto não abre com um.
pub(super) fn error_code(text: &str) -> String {
    let code = text.split_once(':').map_or("", |(code, _)| code);
    let is_code = code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if is_code { code.to_owned() } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_api::assistant::EngineSlot;
    use serde_json::json;

    fn claude(active: bool, dir: &str, estado: &str) -> Value {
        json!({"provedor": "claude", "ativa": active, "estado": estado, "id": format!("claude:{dir}"), "janelas": [{"rotulo": "7d", "pct": 10}]})
    }

    fn other(provider: &str, conta: Option<&str>, estado: &str, five: u32) -> Value {
        json!({"provedor": provider, "ativa": false, "estado": estado, "conta": conta, "janelas": [{"rotulo": "5h", "pct": five}]})
    }

    fn slot(provider: EngineProvider, account: Option<&str>, model: &str) -> EngineSlot {
        EngineSlot { provider, account: account.map(str::to_owned), model: model.into() }
    }

    fn agents(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn automatic_order_is_claude_then_codex_then_antigravity() {
        let rows = [claude(true, "/padrao", "lida"), other("codex", None, "lida", 10), other("antigravity", Some("extra"), "lida", 10)];
        let settings = Settings { model: "opus".into(), ..Settings::default() };
        let (kept, skipped) = candidates(&settings, &rows, None, 0.0);
        assert!(skipped.is_empty());
        assert_eq!(kept, [
            Engine { provider: EngineProvider::Claude, account: None, model: Some("opus".into()) },
            Engine { provider: EngineProvider::Codex, account: None, model: None },
            Engine { provider: EngineProvider::Antigravity, account: Some("extra".into()), model: None },
        ]);
    }

    #[test]
    fn owner_list_keeps_its_order_and_says_why_it_skips() {
        let rows = [
            claude(true, "/padrao", "sem_credencial"),
            other("codex", Some("trabalho"), "sem_credencial", 10),
            other("codex", None, "lida", 95),
        ];
        let settings = Settings {
            engines: vec![
                slot(EngineProvider::Codex, Some("trabalho"), "gpt-6"),
                slot(EngineProvider::Codex, None, "gpt-6"),
                slot(EngineProvider::Antigravity, None, "gemini"),
                slot(EngineProvider::Claude, None, "sonnet"),
            ],
            ..Settings::default()
        };
        let (kept, skipped) = candidates(&settings, &rows, Some(&agents(&["claude", "codex"])), 0.0);
        // A Claude sem credencial lida segue: no macOS a leitura não acha o login do Keychain.
        assert_eq!(kept, [Engine { provider: EngineProvider::Claude, account: None, model: Some("sonnet".into()) }]);
        assert_eq!(skipped, [
            Skipped { label: "codex:trabalho".into(), why: Skip::NoLogin },
            Skipped { label: "codex:padrão".into(), why: Skip::OverCeiling },
            Skipped { label: "antigravity:padrão".into(), why: Skip::NotInstalled },
        ]);
    }

    #[test]
    fn only_the_claude_round_runs_without_the_owner_instructions() {
        let carried: Vec<bool> = [EngineProvider::Claude, EngineProvider::Codex, EngineProvider::Antigravity].map(carries_owner_data).into();
        assert_eq!(carried, [false, true, true]);
    }

    #[test]
    fn the_claude_label_stays_as_before() {
        assert_eq!(Engine { provider: EngineProvider::Claude, account: None, model: None }.label(), "padrão");
        assert_eq!(Engine { provider: EngineProvider::Claude, account: Some("/c".into()), model: None }.label(), "/c");
    }
}
