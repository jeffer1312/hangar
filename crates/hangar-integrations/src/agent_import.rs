//! Leitura dos MCPs que cada agente carrega da própria configuração, para a tela Integrações oferecer
//! copiá-los. Só lê: o Hangar nunca escreve na configuração de um agente por aqui.
//!
//! Referência `${NOME}` (sozinha ou depois de `Bearer `) vem junto; valor escrito no arquivo fica para a
//! pessoa digitar de novo, porque pode ser a própria chave.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::{Map, Value};

use hangar_core::ids::valid_slug;

use crate::model::{IntegrationConfig, Transport, canonicalize_url_for_fingerprint};

const MAX_ID_BYTES: usize = 64;
/// Entradas que o próprio Hangar registra nos agentes; importá-las criaria um laço.
const HANGAR_OWNED: [&str; 2] = ["hangar", "hangar-computer-control"];
const RESERVED_IDS: [&str; 3] = ["catalog", "oauth", "approvals"];
const SCHEMES: [&str; 3] = ["Bearer ", "Basic ", "Token "];
/// Cabeçalhos que o cliente MCP monta sozinho; a integração recusa salvá-los como extra.
const RESERVED_HEADERS: [&str; 4] = ["accept", "mcp-session-id", "mcp-protocol-version", "last-event-id"];

/// Agente que mantém o arquivo lido.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Agent {
    Claude,
    Codex,
    Antigravity,
    Pi,
    Omp,
    Kimi,
}

/// Formato do arquivo de configuração de um agente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFormat {
    /// `.claude.json`: `mcpServers` do usuário e de cada projeto.
    ClaudeJson,
    /// JSON com `mcpServers` no topo (Antigravity, Pi, omp).
    McpServersJson,
    /// `config.toml` do Codex, tabelas `[mcp_servers.<nome>]`.
    CodexToml,
    /// `config.toml` do Kimi, em `mcp` ou `mcp_servers`.
    KimiToml,
}

/// Um arquivo a ler: quem o usa, de qual conta e onde está.
#[derive(Clone, Debug)]
pub struct AgentConfigFile {
    pub agent: Agent,
    pub account: String,
    pub path: PathBuf,
    /// Caminho mostrado na tela, com a casa como `~`.
    pub display: String,
    pub format: ConfigFormat,
}

/// Uma variável de ambiente ou cabeçalho como a integração o guardaria.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ImportValue {
    pub name: String,
    /// Vazio quando `to_enter`: o valor escrito no arquivo não sai daqui.
    pub value: String,
    pub to_enter: bool,
}

/// O transporte como o formulário de Integrações o recebe preenchido.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ImportDraft {
    LocalStdio {
        command: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        env: Vec<ImportValue>,
    },
    RemoteHttp {
        url: String,
        headers: Vec<ImportValue>,
        #[serde(skip_serializing_if = "Option::is_none")]
        bearer: Option<ImportValue>,
        #[serde(skip_serializing_if = "Option::is_none")]
        oauth_client_id: Option<String>,
        /// O agente entra por OAuth (tem o bloco `oauth`), mesmo sem client ID próprio.
        oauth: bool,
    },
}

/// Onde o servidor apareceu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ImportSource {
    pub agent: Agent,
    pub account: String,
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
}

/// Um servidor achado, uma vez só mesmo repetido em vários arquivos.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FoundServer {
    pub name: String,
    pub suggested_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<ImportDraft>,
    /// `sse`: transporte que o cliente MCP do Hangar não fala.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported: Option<&'static str>,
    /// Ajustes do agente que a integração não guarda (prazo, `headersHelper`...).
    pub dropped: Vec<String>,
    pub sources: Vec<ImportSource>,
    /// Integração que já tem o mesmo destino.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_as: Option<String>,
}

/// Arquivo que existe mas não pôde ser lido; os outros seguem.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnreadableFile {
    pub agent: Agent,
    pub account: String,
    pub file: String,
    /// `unreadable` (erro de leitura) ou `invalid` (formato que o agente também recusaria).
    pub reason: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AgentScan {
    pub servers: Vec<FoundServer>,
    pub unreadable: Vec<UnreadableFile>,
}

/// Um servidor como um arquivo o declara.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedServer {
    pub name: String,
    pub transport: Option<ImportDraft>,
    pub unsupported: Option<&'static str>,
    pub dropped: Vec<String>,
    pub disabled: bool,
    pub project: Option<String>,
}

/// Onde cada agente desta máquina mora; o servidor resolve pelo catálogo de contas e pelo ambiente.
#[derive(Clone, Debug)]
pub struct AgentHomes {
    pub home: PathBuf,
    /// O `.claude.json` que a conta padrão lê (`CLAUDE_CONFIG_DIR` incluído).
    pub claude_default_json: PathBuf,
    pub codex_default: PathBuf,
    /// Conta e pasta do `mcp_config.json` de cada conta do Antigravity.
    pub antigravity: Vec<(String, PathBuf)>,
    pub pi_dir: PathBuf,
    pub omp_agent_dir: Option<PathBuf>,
    pub kimi_dir: PathBuf,
}

const DEFAULT_ACCOUNT: &str = "default";

/// Claude e Codex de todas as pastas `~/.claude-*`/`~/.codex-*` com configuração (com ou sem a marca do Hangar,
/// como o registro do MCP hangar), Antigravity de cada conta, e Pi, omp e Kimi.
pub fn config_files(homes: &AgentHomes) -> Vec<AgentConfigFile> {
    let home = homes.home.as_path();
    let mut files: Vec<AgentConfigFile> = Vec::new();
    let mut push = |agent, account: &str, path: PathBuf, format| {
        if files.iter().any(|file| file.path == path || hangar_core::fs::same_file(&file.path, &path)) {
            return;
        }
        files.push(AgentConfigFile { agent, account: account.to_owned(), display: tilde(home, &path), path, format });
    };
    push(Agent::Claude, DEFAULT_ACCOUNT, homes.claude_default_json.clone(), ConfigFormat::ClaudeJson);
    push(Agent::Claude, DEFAULT_ACCOUNT, home.join(".claude.json"), ConfigFormat::ClaudeJson);
    push(Agent::Codex, DEFAULT_ACCOUNT, homes.codex_default.join("config.toml"), ConfigFormat::CodexToml);
    for (prefix, agent, name, format) in [
        (".claude-", Agent::Claude, ".claude.json", ConfigFormat::ClaudeJson),
        (".codex-", Agent::Codex, "config.toml", ConfigFormat::CodexToml),
    ] {
        for (account, dir) in account_dirs(home, prefix) {
            push(agent, &account, dir.join(name), format);
        }
    }
    for (account, path) in &homes.antigravity {
        push(Agent::Antigravity, account, path.clone(), ConfigFormat::McpServersJson);
    }
    push(Agent::Pi, DEFAULT_ACCOUNT, homes.pi_dir.join("mcp.json"), ConfigFormat::McpServersJson);
    if let Some(dir) = &homes.omp_agent_dir {
        push(Agent::Omp, DEFAULT_ACCOUNT, dir.join("mcp.json"), ConfigFormat::McpServersJson);
    }
    push(Agent::Kimi, DEFAULT_ACCOUNT, homes.kimi_dir.join("config.toml"), ConfigFormat::KimiToml);
    files
}

fn account_dirs(home: &std::path::Path, prefix: &str) -> Vec<(String, PathBuf)> {
    let mut dirs: Vec<(String, PathBuf)> = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let account = name.strip_prefix(prefix).filter(|rest| !rest.is_empty() && !rest.ends_with(".lock"))?;
            Some((account.to_owned(), entry.path()))
        })
        .collect();
    dirs.sort();
    dirs
}

fn tilde(home: &std::path::Path, path: &std::path::Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if cfg!(windows) => format!("~/{}", rest.display().to_string().replace('\\', "/")),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Lê cada arquivo e junta os servidores iguais. Arquivo ausente não conta; ilegível vai a `unreadable`.
pub fn scan(files: &[AgentConfigFile], existing: &[IntegrationConfig]) -> AgentScan {
    let mut out = AgentScan::default();
    let mut merged: Vec<(String, FoundServer)> = Vec::new();
    for file in files {
        let text = match std::fs::read(&file.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                out.unreadable.push(unreadable(file, "unreadable"));
                continue;
            }
        };
        let Some(parsed) = std::str::from_utf8(&text).ok().and_then(|text| parse(file.format, text)) else {
            out.unreadable.push(unreadable(file, "invalid"));
            continue;
        };
        for server in parsed {
            if HANGAR_OWNED.contains(&server.name.as_str()) {
                continue;
            }
            let source = ImportSource {
                agent: file.agent,
                account: file.account.clone(),
                file: file.display.clone(),
                project: server.project.clone(),
                disabled: server.disabled,
            };
            let key = same_server_key(&server);
            if let Some((_, found)) = merged.iter_mut().find(|(k, _)| *k == key) {
                found.sources.push(source);
                for setting in server.dropped {
                    if !found.dropped.contains(&setting) {
                        found.dropped.push(setting);
                    }
                }
                continue;
            }
            merged.push((
                key,
                FoundServer {
                    name: server.name,
                    suggested_id: String::new(),
                    transport: server.transport,
                    unsupported: server.unsupported,
                    dropped: server.dropped,
                    sources: vec![source],
                    added_as: None,
                },
            ));
        }
    }
    let mut taken: Vec<String> = existing.iter().map(|config| config.id.clone()).collect();
    for (_, mut found) in merged {
        found.added_as = found
            .transport
            .as_ref()
            .and_then(|draft| existing.iter().find(|config| same_destination(draft, &config.transport)))
            .map(|config| config.id.clone());
        found.suggested_id = suggest_id(&found.name, &taken);
        taken.push(found.suggested_id.clone());
        out.servers.push(found);
    }
    out
}

fn unreadable(file: &AgentConfigFile, reason: &'static str) -> UnreadableFile {
    UnreadableFile { agent: file.agent, account: file.account.clone(), file: file.display.clone(), reason }
}

/// Os servidores de um arquivo; `None` quando o texto não tem o formato que o agente lê.
pub fn parse(format: ConfigFormat, text: &str) -> Option<Vec<ParsedServer>> {
    let doc: Value = match format {
        ConfigFormat::ClaudeJson | ConfigFormat::McpServersJson => {
            let text = text.trim_start_matches('\u{feff}');
            // O agy cria o arquivo vazio.
            if text.trim().is_empty() {
                return Some(Vec::new());
            }
            serde_json::from_str(text).ok()?
        }
        ConfigFormat::CodexToml | ConfigFormat::KimiToml => {
            serde_json::to_value(toml::from_str::<toml::Table>(text).ok()?).ok()?
        }
    };
    let doc = doc.as_object()?;
    let servers = match format {
        ConfigFormat::ClaudeJson => {
            let mut all = servers_of(doc.get("mcpServers"), None);
            if let Some(Value::Object(projects)) = doc.get("projects") {
                for (folder, project) in projects {
                    all.extend(servers_of(project.get("mcpServers"), Some(folder)));
                }
            }
            all
        }
        ConfigFormat::McpServersJson => servers_of(doc.get("mcpServers"), None),
        ConfigFormat::CodexToml => servers_of(doc.get("mcp_servers"), None),
        ConfigFormat::KimiToml => {
            let field = doc.get("mcp").filter(|value| value.as_object().is_some_and(|m| !m.is_empty()));
            servers_of(field.or_else(|| doc.get("mcp_servers")), None)
        }
    };
    Some(servers)
}

fn servers_of(field: Option<&Value>, project: Option<&String>) -> Vec<ParsedServer> {
    let Some(Value::Object(servers)) = field else { return Vec::new() };
    servers.iter().filter_map(|(name, entry)| entry_of(name, entry.as_object()?, project)).collect()
}

/// As chaves dos formatos `mcpServers` (Claude, Antigravity, Pi, omp) e `mcp_servers` (Codex, Kimi).
const KNOWN_KEYS: [&str; 17] = [
    "type", "command", "args", "env", "cwd", "url", "serverUrl", "httpUrl", "headers", "disabled", "enabled",
    "oauth", "env_vars", "bearer_token_env_var", "http_headers", "env_http_headers", "transport",
];

fn entry_of(name: &str, entry: &Map<String, Value>, project: Option<&String>) -> Option<ParsedServer> {
    let dropped = entry.keys().filter(|key| !KNOWN_KEYS.contains(&key.as_str())).cloned().collect();
    let disabled = entry.get("disabled") == Some(&Value::Bool(true)) || entry.get("enabled") == Some(&Value::Bool(false));
    let kind = entry.get("type").or_else(|| entry.get("transport")).and_then(Value::as_str);
    let mut parsed = ParsedServer {
        name: name.to_owned(),
        transport: None,
        unsupported: None,
        dropped,
        disabled,
        project: project.cloned(),
    };
    if let Some(command) = entry.get("command").and_then(Value::as_str).filter(|c| !c.trim().is_empty()) {
        let args = entry.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        let mut env = variables(entry.get("env"));
        // Codex repassa esses nomes do próprio ambiente; vazio quando não há, para não travar o servidor.
        for variable in strings(entry.get("env_vars")) {
            if !env.iter().any(|value| value.name == variable) {
                env.push(ImportValue { name: variable.to_owned(), value: format!("${{{variable}:-}}"), to_enter: false });
            }
        }
        parsed.transport = Some(ImportDraft::LocalStdio {
            command: std::iter::once(command).chain(args).map(str::to_owned).collect(),
            cwd: entry.get("cwd").and_then(Value::as_str).filter(|c| !c.is_empty()).map(str::to_owned),
            env,
        });
        return Some(parsed);
    }
    let url = ["url", "serverUrl", "httpUrl"].iter().find_map(|key| entry.get(*key).and_then(Value::as_str))?;
    if kind == Some("sse") {
        parsed.unsupported = Some("sse");
        return Some(parsed);
    }
    let mut headers = variables(entry.get("headers"));
    headers.extend(variables(entry.get("http_headers")));
    if let Some(Value::Object(env_headers)) = entry.get("env_http_headers") {
        for (header, variable) in env_headers {
            if let Some(variable) = variable.as_str() {
                headers.push(ImportValue { name: header.clone(), value: format!("${{{variable}:-}}"), to_enter: false });
            }
        }
    }
    let mut seen = Vec::new();
    headers.retain(|value| {
        let lower = value.name.to_ascii_lowercase();
        let first = !seen.contains(&lower);
        seen.push(lower.clone());
        if first && RESERVED_HEADERS.contains(&lower.as_str()) {
            parsed.dropped.push(value.name.clone());
            return false;
        }
        first
    });
    let mut bearer = entry
        .get("bearer_token_env_var")
        .and_then(Value::as_str)
        .map(|variable| ImportValue { name: "Authorization".into(), value: format!("${{{variable}}}"), to_enter: false });
    // Só `Authorization: Bearer …` vira o token da integração. `Basic`/`Token` e a referência que já traz o
    // cabeçalho inteiro a integração não guarda (Authorization é reservado): ficam de fora pelo nome.
    let bearer_written = ["headers", "http_headers"].iter().any(|key| {
        entry.get(*key).and_then(Value::as_object).is_some_and(|map| {
            map.iter().any(|(name, value)| {
                name.eq_ignore_ascii_case("authorization") && value.as_str().is_some_and(|v| v.starts_with("Bearer "))
            })
        })
    });
    if let Some(at) = headers.iter().position(|value| value.name.eq_ignore_ascii_case("authorization")) {
        let header = headers.remove(at);
        if bearer.is_none() && bearer_written {
            bearer = Some(bearer_of(header));
        } else if bearer.is_none() {
            parsed.dropped.push(header.name);
        }
    }
    let oauth = entry.get("oauth").and_then(Value::as_object);
    parsed.transport = Some(ImportDraft::RemoteHttp {
        url: url.to_owned(),
        headers,
        bearer,
        oauth_client_id: oauth
            .and_then(|o| o.get("clientId").or_else(|| o.get("client_id")))
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .map(str::to_owned),
        oauth: oauth.is_some(),
    });
    Some(parsed)
}

/// `Authorization: Bearer X` vira o token da integração, sem o esquema.
fn bearer_of(header: ImportValue) -> ImportValue {
    let value = if header.to_enter {
        String::new()
    } else {
        header.value.strip_prefix("Bearer ").unwrap_or(&header.value).to_owned()
    };
    ImportValue { name: header.name, value, to_enter: header.to_enter }
}

fn strings(value: Option<&Value>) -> impl Iterator<Item = &str> {
    value.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str)
}

fn variables(record: Option<&Value>) -> Vec<ImportValue> {
    let Some(Value::Object(record)) = record else { return Vec::new() };
    record
        .iter()
        .filter_map(|(name, value)| {
            let value = value.as_str()?;
            Some(if is_reference(value) {
                ImportValue { name: name.clone(), value: value.to_owned(), to_enter: false }
            } else {
                ImportValue { name: name.clone(), value: String::new(), to_enter: true }
            })
        })
        .collect()
}

/// Só a referência sozinha (ou depois de um esquema): com padrão ou texto ao lado, pode conter a chave.
pub fn is_reference(value: &str) -> bool {
    let rest = SCHEMES.iter().find_map(|scheme| value.strip_prefix(scheme)).unwrap_or(value);
    let Some(inner) = rest.strip_prefix("${").and_then(|r| r.strip_suffix('}')) else { return false };
    let name = inner.strip_prefix("env:").unwrap_or(inner);
    valid_var_name(name)
}

pub(crate) fn valid_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Dois arquivos falam do mesmo servidor quando tudo que a integração guardaria é igual.
fn same_server_key(server: &ParsedServer) -> String {
    let transport = serde_json::to_string(&server.transport).unwrap_or_default();
    format!("{}\n{transport}\n{}", server.name, server.unsupported.unwrap_or(""))
}

fn same_destination(draft: &ImportDraft, transport: &Transport) -> bool {
    match (draft, transport) {
        (ImportDraft::LocalStdio { command, cwd, .. }, Transport::LocalStdio { command: other, cwd: other_cwd, .. }) => {
            command == other && cwd.as_deref().map(std::path::Path::new) == other_cwd.as_deref()
        }
        (ImportDraft::RemoteHttp { url, .. }, Transport::RemoteHttp { url: other, .. }) => {
            canonicalize_url_for_fingerprint(url) == canonicalize_url_for_fingerprint(other)
        }
        _ => false,
    }
}

/// Um identificador de integração válido e livre para o nome que o agente usa.
pub fn suggest_id(name: &str, taken: &[String]) -> String {
    let mut base = String::new();
    for ch in name.to_ascii_lowercase().chars() {
        let ch = if ch.is_ascii_lowercase() || ch.is_ascii_digit() { ch } else { '-' };
        if ch == '-' && (base.is_empty() || base.ends_with('-')) {
            continue;
        }
        base.push(ch);
    }
    let base = base.trim_start_matches(|c: char| !c.is_ascii_lowercase()).trim_end_matches('-');
    let base: String = base.chars().take(MAX_ID_BYTES).collect::<String>().trim_end_matches('-').to_owned();
    let base = if base.is_empty() { "mcp".to_owned() } else { base };
    let free = |candidate: &str| {
        valid_slug(candidate, MAX_ID_BYTES) && !RESERVED_IDS.contains(&candidate) && !crate::model::ROUTE_WORDS.contains(&candidate) && !taken.iter().any(|t| t == candidate)
    };
    if free(&base) {
        return base;
    }
    (2..)
        .map(|n| {
            let suffix = format!("-{n}");
            let keep = MAX_ID_BYTES - suffix.len();
            format!("{}{suffix}", base.chars().take(keep).collect::<String>().trim_end_matches('-'))
        })
        .find(|candidate| free(candidate))
        .unwrap_or(base)
}

/// Para a resposta: servidores em ordem de nome, os que dá para adicionar primeiro.
pub fn sorted(mut scan: AgentScan) -> AgentScan {
    scan.servers.sort_by(|a, b| {
        let rank = |s: &FoundServer| u8::from(s.added_as.is_some() || s.transport.is_none());
        rank(a).cmp(&rank(b)).then_with(|| a.name.cmp(&b.name))
    });
    let mut by_file = BTreeMap::new();
    for file in scan.unreadable.drain(..) {
        by_file.entry(file.file.clone()).or_insert(file);
    }
    scan.unreadable = by_file.into_values().collect();
    scan
}

#[cfg(test)]
#[path = "agent_import_tests.rs"]
mod tests;
