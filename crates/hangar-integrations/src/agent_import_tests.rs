use super::*;
use crate::model::{AuthConfig, PermissionPolicy};
use std::io::Write;

fn stdio(command: &[&str], env: Vec<ImportValue>) -> Option<ImportDraft> {
    Some(ImportDraft::LocalStdio { command: command.iter().map(|s| (*s).to_owned()).collect(), cwd: None, env })
}

fn value(name: &str, value: &str) -> ImportValue {
    ImportValue { name: name.into(), value: value.into(), to_enter: false }
}

fn to_enter(name: &str) -> ImportValue {
    ImportValue { name: name.into(), value: String::new(), to_enter: true }
}

#[test]
fn claude_json_lists_user_and_project_servers_and_keeps_written_values_behind() {
    let text = r#"{
        "mcpServers": {
            "rea": {"command": "node", "args": ["server.js"], "env": {"REA_TOKEN": "sk-1", "HOME_DIR": "${HOME}"}},
            "figma": {"type": "http", "url": "https://mcp.figma.com/mcp", "headersHelper": "/bin/h", "timeout": 5}
        },
        "projects": {"/w/site": {"mcpServers": {"tavily": {"type": "http", "url": "https://mcp.tavily.com/mcp/"}}}}
    }"#;
    let servers = parse(ConfigFormat::ClaudeJson, text).unwrap();
    assert_eq!(servers.len(), 3);
    let rea = &servers.iter().find(|s| s.name == "rea").unwrap();
    let mut rea_transport = rea.transport.clone();
    // A ordem das chaves segue o leitor JSON; o contrato é o conjunto.
    if let Some(ImportDraft::LocalStdio { env, .. }) = rea_transport.as_mut() {
        env.sort_by(|a, b| a.name.cmp(&b.name));
    }
    assert_eq!(rea_transport, stdio(&["node", "server.js"], vec![value("HOME_DIR", "${HOME}"), to_enter("REA_TOKEN")]));
    let figma = servers.iter().find(|s| s.name == "figma").unwrap();
    assert_eq!(figma.dropped, vec!["headersHelper".to_owned(), "timeout".to_owned()]);
    let tavily = servers.iter().find(|s| s.name == "tavily").unwrap();
    assert_eq!(tavily.project.as_deref(), Some("/w/site"));
}

#[test]
fn an_authorization_header_becomes_the_bearer_without_the_scheme() {
    let text = r#"{"mcpServers": {
        "gh": {"url": "https://api.example.com/mcp", "headers": {"Authorization": "Bearer ${GITHUB_TOKEN}", "X-Team": "t1"}},
        "raw": {"url": "https://raw.example.com/mcp", "headers": {"authorization": "Bearer sk-live"}}
    }}"#;
    let servers = parse(ConfigFormat::McpServersJson, text).unwrap();
    let gh = servers.iter().find(|s| s.name == "gh").unwrap();
    let Some(ImportDraft::RemoteHttp { bearer, headers, .. }) = &gh.transport else { panic!("http") };
    assert_eq!(bearer.as_ref(), Some(&value("Authorization", "${GITHUB_TOKEN}")));
    assert_eq!(headers, &vec![to_enter("X-Team")]);
    let raw = servers.iter().find(|s| s.name == "raw").unwrap();
    let Some(ImportDraft::RemoteHttp { bearer, .. }) = &raw.transport else { panic!("http") };
    assert_eq!(bearer.as_ref(), Some(&to_enter("authorization")));
}

#[test]
fn reserved_headers_and_non_bearer_authorization_are_left_out_by_name() {
    let text = r#"{"mcpServers": {"x": {"url": "https://x.example.com/mcp", "headers": {"Accept": "application/json", "Authorization": "Basic ${CREDS}", "X-Team": "${TEAM}"}}}}"#;
    let servers = parse(ConfigFormat::McpServersJson, text).unwrap();
    let Some(ImportDraft::RemoteHttp { bearer, headers, .. }) = &servers[0].transport else { panic!("http") };
    assert_eq!(bearer, &None);
    assert_eq!(headers, &vec![value("X-Team", "${TEAM}")]);
    assert!(servers[0].dropped.contains(&"Accept".to_owned()));
    assert!(servers[0].dropped.contains(&"Authorization".to_owned()));
}

#[test]
fn only_a_written_bearer_becomes_the_token_and_whole_header_references_are_left_out() {
    let text = r#"{"mcpServers": {
        "basic": {"url": "https://b.example.com/mcp", "headers": {"Authorization": "Basic dXNlcjpwYXNz"}},
        "whole": {"url": "https://w.example.com/mcp", "headers": {"Authorization": "${AUTH}"}}
    }}"#;
    for server in parse(ConfigFormat::McpServersJson, text).unwrap() {
        let Some(ImportDraft::RemoteHttp { bearer, headers, .. }) = &server.transport else { panic!("http") };
        assert_eq!((bearer, headers.is_empty()), (&None, true), "{}", server.name);
        assert!(server.dropped.contains(&"Authorization".to_owned()), "{}", server.name);
    }
    let codex = parse(ConfigFormat::CodexToml, "[mcp_servers.gh]\nurl = \"https://g.example.com/mcp\"\nenv_http_headers = { Authorization = \"GH_AUTH\" }\n").unwrap();
    let Some(ImportDraft::RemoteHttp { bearer, .. }) = &codex[0].transport else { panic!("http") };
    assert_eq!(bearer, &None);
    assert!(codex[0].dropped.contains(&"Authorization".to_owned()));
}

#[test]
fn config_files_cover_every_agent_account_once() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    for sub in [".claude-work", ".claude-old.lock", ".codex-team"] {
        std::fs::create_dir_all(home.join(sub)).unwrap();
    }
    let homes = AgentHomes {
        home: home.to_path_buf(),
        claude_default_json: home.join(".claude.json"),
        codex_default: home.join(".codex"),
        antigravity: vec![("default".into(), home.join(".gemini/config/mcp_config.json"))],
        pi_dir: home.join(".pi/agent"),
        omp_agent_dir: None,
        kimi_dir: home.join(".kimi-code"),
    };
    let files = config_files(&homes);
    let seen: Vec<(Agent, &str, &str)> = files.iter().map(|f| (f.agent, f.account.as_str(), f.display.as_str())).collect();
    assert_eq!(seen, vec![
        (Agent::Claude, "default", "~/.claude.json"),
        (Agent::Codex, "default", "~/.codex/config.toml"),
        (Agent::Claude, "work", "~/.claude-work/.claude.json"),
        (Agent::Codex, "team", "~/.codex-team/config.toml"),
        (Agent::Antigravity, "default", "~/.gemini/config/mcp_config.json"),
        (Agent::Pi, "default", "~/.pi/agent/mcp.json"),
        (Agent::Kimi, "default", "~/.kimi-code/config.toml"),
    ]);
}

#[test]
fn codex_passed_through_variables_come_as_references_with_an_empty_default() {
    let text = r#"
[mcp_servers.tardis]
command = "ssh"
args = ["tardis", "mcp"]
env = { KEY = "secret" }
env_vars = ["PATH_EXTRA"]
startup_timeout_sec = 20

[mcp_servers.gh]
url = "https://api.githubcopilot.com/mcp/"
bearer_token_env_var = "GITHUB_TOKEN"
env_http_headers = { "X-Org" = "ORG_ID" }
enabled = false
"#;
    let servers = parse(ConfigFormat::CodexToml, text).unwrap();
    let tardis = servers.iter().find(|s| s.name == "tardis").unwrap();
    assert_eq!(tardis.transport, stdio(&["ssh", "tardis", "mcp"], vec![to_enter("KEY"), value("PATH_EXTRA", "${PATH_EXTRA:-}")]));
    assert_eq!(tardis.dropped, vec!["startup_timeout_sec".to_owned()]);
    let gh = servers.iter().find(|s| s.name == "gh").unwrap();
    assert!(gh.disabled);
    let Some(ImportDraft::RemoteHttp { bearer, headers, .. }) = &gh.transport else { panic!("http") };
    assert_eq!(bearer.as_ref(), Some(&value("Authorization", "${GITHUB_TOKEN}")));
    assert_eq!(headers, &vec![value("X-Org", "${ORG_ID:-}")]);
}

#[test]
fn antigravity_server_url_and_sse_and_claude_oauth_client() {
    let text = r#"{"mcpServers": {
        "a": {"serverUrl": "https://a.example.com/mcp"},
        "old": {"type": "sse", "url": "https://old.example.com/sse"},
        "hf": {"type": "http", "url": "https://mcp.higgsfield.ai/mcp", "oauth": {"clientId": "cid", "callbackPort": 1234}}
    }}"#;
    let servers = parse(ConfigFormat::McpServersJson, text).unwrap();
    let a = servers.iter().find(|s| s.name == "a").unwrap();
    assert!(matches!(&a.transport, Some(ImportDraft::RemoteHttp { url, oauth: false, .. }) if url == "https://a.example.com/mcp"));
    let old = servers.iter().find(|s| s.name == "old").unwrap();
    assert_eq!((old.transport.as_ref(), old.unsupported), (None, Some("sse")));
    let hf = servers.iter().find(|s| s.name == "hf").unwrap();
    assert!(matches!(&hf.transport, Some(ImportDraft::RemoteHttp { oauth_client_id: Some(id), oauth: true, .. }) if id == "cid"));
}

#[test]
fn kimi_reads_mcp_or_mcp_servers_and_an_empty_json_file_names_none() {
    let kimi = parse(ConfigFormat::KimiToml, "[mcp_servers.c7]\ncommand = \"npx\"\n").unwrap();
    assert_eq!(kimi[0].name, "c7");
    let kimi = parse(ConfigFormat::KimiToml, "[mcp.c8]\ncommand = \"npx\"\n").unwrap();
    assert_eq!(kimi[0].name, "c8");
    assert_eq!(parse(ConfigFormat::McpServersJson, ""), Some(Vec::new()));
    assert_eq!(parse(ConfigFormat::ClaudeJson, "{not json"), None);
}

#[test]
fn suggested_ids_are_valid_slugs_free_of_taken_and_reserved_names() {
    assert_eq!(suggest_id("node_repl", &[]), "node-repl");
    assert_eq!(suggest_id("Rea", &["rea".into()]), "rea-2");
    assert_eq!(suggest_id("catalog", &[]), "catalog-2");
    assert_eq!(suggest_id("42", &[]), "mcp");
}

fn file(dir: &std::path::Path, name: &str, agent: Agent, account: &str, format: ConfigFormat, text: &str) -> AgentConfigFile {
    let path = dir.join(name);
    std::fs::File::create(&path).unwrap().write_all(text.as_bytes()).unwrap();
    AgentConfigFile { agent, account: account.into(), display: format!("~/{name}"), path, format }
}

fn existing(id: &str, url: &str) -> IntegrationConfig {
    IntegrationConfig {
        id: id.into(),
        name: id.into(),
        preset: None,
        enabled: true,
        transport: Transport::RemoteHttp { url: url.into(), header_names: vec![] },
        auth: AuthConfig::None,
        policy: PermissionPolicy::default(),
        pinned: false,
        projects: vec![],
        allowed_tools: Default::default(),
        account_label: None,
        created_at: 0.0,
        updated_at: 0.0,
        share: Default::default(),
        login_group: None,
        login_members: Vec::new(),
    }
}

#[test]
fn scan_merges_the_same_server_skips_hangar_owned_and_reports_unreadable_files() {
    let dir = tempfile::tempdir().unwrap();
    let rea = r#"{"mcpServers": {"rea": {"command": "node", "args": ["s.js"]}, "hangar": {"type": "http", "url": "http://127.0.0.1:8765/mcp/"}}}"#;
    let files = vec![
        file(dir.path(), "a.json", Agent::Claude, "principal", ConfigFormat::ClaudeJson, rea),
        file(dir.path(), "b.toml", Agent::Codex, "default", ConfigFormat::CodexToml, "[mcp_servers.rea]\ncommand = \"node\"\nargs = [\"s.js\"]\n[mcp_servers.hangar-computer-control]\ncommand = \"hcu\"\n"),
        file(dir.path(), "c.json", Agent::Antigravity, "default", ConfigFormat::McpServersJson, r#"{"mcpServers": {"cf": {"serverUrl": "https://DOCS.mcp.cloudflare.com:443/mcp"}}}"#),
        file(dir.path(), "d.json", Agent::Pi, "default", ConfigFormat::McpServersJson, "{broken"),
        AgentConfigFile { agent: Agent::Omp, account: "default".into(), path: dir.path().join("missing.json"), display: "~/missing.json".into(), format: ConfigFormat::McpServersJson },
    ];
    let scan = scan(&files, &[existing("cloudflare", "https://docs.mcp.cloudflare.com/mcp")]);
    let names: Vec<&str> = scan.servers.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["rea", "cf"]);
    assert_eq!(scan.servers[0].sources.iter().map(|s| s.agent).collect::<Vec<_>>(), vec![Agent::Claude, Agent::Codex]);
    assert_eq!(scan.servers[1].added_as.as_deref(), Some("cloudflare"));
    assert_eq!(scan.unreadable, vec![UnreadableFile { agent: Agent::Pi, account: "default".into(), file: "~/d.json".into(), reason: "invalid" }]);
}
