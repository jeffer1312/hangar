//! O esperado está escrito nos cenários de `cases.rs`, nunca vem da saída do Rust; as diferenças dos
//! consertos estão nomeadas onde aparecem.
use super::*;
use regex::Regex;
use serde_json::{Value, json};
use std::path::PathBuf;

/// `(nome, fixture)` de cada cenário de criação, em ordem.
fn create_fixtures() -> Vec<(String, Value)> {
    let out: Vec<(String, Value)> = cases::all().into_iter().filter(|(name, _)| name.starts_with("create_")).collect();
    assert_eq!(out.len(), 81);
    out
}

fn request_body(fixture: &Value) -> Vec<u8> { serde_json::to_vec(&fixture["scenario"]["steps"][0]["json"]).unwrap() }

fn expected_status(fixture: &Value) -> u64 { fixture["result"]["steps"][0]["status"].as_u64().unwrap() }

#[test]
fn the_bodies_refused_as_shape_are_refused_with_a_code() {
    for (name, fixture) in create_fixtures() {
        let parsed = SessionOpenRequest::parse(&request_body(&fixture));
        // A lista de erros no cenário marca a forma recusada; o Rust a recusa com `erro_corpo_invalido`.
        let refused_shape = expected_status(&fixture) == 422 && fixture["result"]["steps"][0]["body"]["detail"].is_array();
        match parsed {
            Err(error) => {
                assert!(refused_shape, "{name}: o cenário aceita o corpo e o Rust recusou: {error}");
                assert_eq!((error.status, error.code), (422, Some("erro_corpo_invalido")), "{name}");
            }
            Ok(_) => assert!(!refused_shape, "{name}: o cenário recusa o corpo e o Rust aceitou"),
        }
    }
}

#[test]
fn omitted_and_null_are_different_cases() {
    let parse = |body: &str| SessionOpenRequest::parse(body.as_bytes());
    let request = parse(r#"{"name":"s","cwd":"/x"}"#).unwrap();
    assert_eq!((request.provider, request.headless, request.jev, request.new_branch), (None, None, None, false));
    // `provider: str = "claude"`: `null` não é ausência.
    assert!(parse(r#"{"name":"s","cwd":"/x","provider":null}"#).is_err());
    assert!(parse(r#"{"name":"s","cwd":"/x","new_branch":null}"#).is_err());
    assert!(parse(r#"{"name":"s","cwd":"/x","read_only":null}"#).is_err());
    let request = parse(r#"{"name":"s","cwd":"/x","jev":null,"headless":null,"config_dir":null,"inherit":false}"#).unwrap();
    assert_eq!((request.jev, request.headless, request.config_dir, request.inherit), (None, None, None, Some(false)));
    // StrictBool: nem 1 nem "true".
    assert!(parse(r#"{"name":"s","cwd":"/x","jev":1}"#).is_err());
    assert!(parse(r#"{"name":"s","cwd":"/x","name":1}"#).is_err());
    // `min_length=1`: vazio cai, espaço passa.
    assert!(parse(r#"{"name":"s","cwd":"/x","creator":""}"#).is_err());
    assert!(parse(r#"{"name":" ","cwd":"/x"}"#).is_ok());
    assert!(parse(r#"{"name":"s"}"#).is_err());
    // Chave repetida: vale a última, como o `json.loads`.
    assert_eq!(parse(r#"{"name":"a","cwd":"/x","name":"b"}"#).unwrap().name.as_deref(), Some("b"));
}

#[test]
fn customizations_only_take_plugins_skills_and_blocked_skills() {
    let parse = |c: &str| SessionOpenRequest::parse(format!(r#"{{"name":"s","cwd":"/x","claude_customizations":{c}}}"#).as_bytes());
    let request = parse(r#"{"plugins":{"b@l":false,"a@l":true}}"#).unwrap();
    let selection = request.claude_customizations.unwrap();
    assert_eq!(selection.plugins.keys().collect::<Vec<_>>(), ["b@l", "a@l"], "ordem do pedido");
    assert!(selection.skills.is_empty() && selection.blocked_skills.is_empty());
    assert!(parse(r#"{"env":{"X":"1"}}"#).is_err());
    assert!(parse(r#"{"plugins":{"a":"true"}}"#).is_err());
    assert!(parse(r#"{"plugins":null}"#).is_err());
}

#[test]
fn the_request_serializes_back_without_the_defaults() {
    let body = r#"{"name":"s","cwd":"/x","provider":"pi","jev":false,"inherit":false}"#;
    let request = SessionOpenRequest::parse(body.as_bytes()).unwrap();
    assert_eq!(serde_json::to_value(&request).unwrap(), serde_json::from_str::<Value>(body).unwrap());
}

#[test]
fn link_is_decided_before_opening() {
    let parse = |body: &str| SessionOpenRequest::parse(body.as_bytes()).unwrap();
    let owner = resolve::OpenCaller::Owner;
    let guest = resolve::OpenCaller::Guest { root: "/x".into(), asks_approval: false };
    let join = |asked| LinkPlan::Join { parent: "pai".into(), asked };
    // Omitido, a sessão aberta por outra nasce filha dela; o pedido segue igual no fio.
    let plain = parse(r#"{"name":"f","cwd":"/x","creator":"pai"}"#);
    assert_eq!(plain.link, None);
    assert_eq!(link_plan(&plain, &owner).unwrap(), join(false));
    assert!(serde_json::to_value(&plain).unwrap().get("link").is_none(), "sem link, o pedido segue igual");
    assert!(SessionOpenRequest::parse(br#"{"name":"f","cwd":"/x","link":1}"#).is_err());
    let linked = parse(r#"{"name":"f","cwd":"/x","creator":"pai","link":true}"#);
    assert_eq!(link_plan(&linked, &owner).unwrap(), join(true));
    // `false` nunca liga, nem com criadora.
    let loose = parse(r#"{"name":"f","cwd":"/x","creator":"pai","link":false}"#);
    assert_eq!(link_plan(&loose, &owner).unwrap(), LinkPlan::No);
    assert_eq!(serde_json::to_value(&loose).unwrap()["link"], Value::Bool(false), "o `false` explícito segue no fio");
    // A filha que abre noutra máquina continua ligada à criadora daqui.
    let elsewhere = parse(r#"{"name":"f","cwd":"/x","creator":"pai","link":true,"machine":"lab"}"#);
    assert_eq!(link_plan(&elsewhere, &owner).unwrap(), join(true));
    let by_default = parse(r#"{"name":"f","cwd":"/x","creator":"pai","machine":"lab"}"#);
    assert_eq!(link_plan(&by_default, &owner).unwrap(), join(false));
    let refused = link_plan(&linked, &guest).unwrap_err();
    assert_eq!((refused.status, refused.code), (403, Some("erro_link_convidado")));
    for body in [r#"{"name":"srv::f","cwd":"/x","creator":"pai","link":true}"#, r#"{"name":"f","cwd":"/x","creator":"srv::pai","link":true}"#] {
        let refused = link_plan(&parse(body), &owner).unwrap_err();
        assert_eq!((refused.status, refused.code), (400, Some("erro_link_remoto")), "{body}");
    }
    let orphan = link_plan(&parse(r#"{"name":"f","cwd":"/x","link":true}"#), &owner).unwrap();
    assert_eq!(orphan, LinkPlan::Unlinked("erro_link_sem_criador", "sem sessão criadora, a sessão abriu sem ligação"));
    // O padrão que não cabe abre solto, sem recusa nem `link_error`.
    for (body, caller) in [
        (r#"{"name":"f","cwd":"/x"}"#, &owner),
        (r#"{"name":"f","cwd":"/x","creator":"pai"}"#, &guest),
        (r#"{"name":"f","cwd":"/x","creator":"pai","bench_env":"clean"}"#, &owner),
        (r#"{"name":"srv::f","cwd":"/x","creator":"pai"}"#, &owner),
        (r#"{"name":"f","cwd":"/x","creator":"srv::pai"}"#, &owner),
    ] {
        assert_eq!(link_plan(&parse(body), caller).unwrap(), LinkPlan::No, "{body}");
    }
}

#[test]
fn the_default_link_opens_loose_when_the_parent_group_refuses_it() {
    let default = LinkPlan::Join { parent: "pai".into(), asked: false };
    assert_eq!(default.clone().settled(Some(false), false, false), default, "pai fora de grupo `orq`: liga");
    // Grupo `orq`, grupos fora ou ilegíveis, quem conduz uma orquestração viva e grupo visto de fora: solta, sem erro.
    for (parent_orq, orchestrates, outsiders) in [(Some(true), false, false), (None, false, false), (Some(false), true, false), (Some(false), false, true)] {
        assert_eq!(default.clone().settled(parent_orq, orchestrates, outsiders), LinkPlan::No, "{parent_orq:?} {orchestrates} {outsiders}");
    }
    // A ligação pedida segue e falha com `link_error`; o que já não liga fica como está.
    let asked = LinkPlan::Join { parent: "pai".into(), asked: true };
    assert_eq!(asked.clone().settled(Some(true), true, true), asked);
    assert_eq!(LinkPlan::No.settled(Some(false), false, false), LinkPlan::No);
    let orphan = LinkPlan::Unlinked("erro_link_sem_criador", "x");
    assert_eq!(orphan.clone().settled(None, false, false), orphan);
}

#[test]
fn only_a_lost_reply_leaves_the_link_uncertain() {
    use super::server::link_uncertain;
    // A rota agiu e a resposta se perdeu: a filha pode ter ficado ligada.
    assert!(link_uncertain("groups_bridge_reply") && link_uncertain("erro_grupo_dono_indisponivel"));
    // Recusa recebida: abriu solta.
    for code in ["erro_link_orq", "erro_link_ja_tem_pai", "groups_bridge_invalid_request", "http_500"] {
        assert!(!link_uncertain(code), "{code}");
    }
}

#[test]
fn a_link_registered_without_its_return_is_uncertain() {
    use super::server::pair_failure;
    let reply = |status: u16, body: Value| json!({"status": status, "body": body});
    assert_eq!(pair_failure(&reply(200, json!({"ok": true, "warning": null}))), None);
    // Ligou com outro aviso do grupo: a ligação vale.
    assert_eq!(pair_failure(&reply(200, json!({"warning": {"code": "erro_link_tarefa_nao_entregue"}}))), None);
    // Ligou sem gravar o registro do retorno: a resposta final pode não voltar sozinha.
    let unrecorded = json!({"warning": {"code": "erro_link_registro", "params": {"anterior": null}, "msg": "x"}});
    assert_eq!(pair_failure(&reply(200, unrecorded)), Some(("erro_link_registro".into(), true)));
    assert_eq!(pair_failure(&reply(409, json!({"detail": {"code": "erro_link_orq"}}))), Some(("erro_link_orq".into(), false)));
    assert_eq!(pair_failure(&reply(500, json!({}))), Some(("http_500".into(), false)));
}

#[test]
fn the_default_link_failure_tells_the_creator_and_the_asked_one_is_an_error() {
    use super::server::LinkFailure;
    let recorded = |failure: LinkFailure| { let mut body = json!({"name": "f"}); failure.record(&mut body); body };
    // O padrão volta em `avisos`, ao agente que abriu, distinguindo a recusa da ligação incerta; nunca `link_error`.
    let refused = recorded(LinkFailure::group("f", "pai", "erro_link_orq".into(), false, false));
    assert!(refused.get("link_error").is_none(), "{refused}");
    assert_eq!(refused["avisos"], json!(["f abriu solta, sem ligação a 'pai' (erro_link_orq): a resposta final não volta sozinha; peça a ela por `send` que mande o resultado"]));
    let unsure = recorded(LinkFailure::group("f", "pai", "erro_link_registro".into(), true, false));
    assert!(unsure.get("link_error").is_none(), "{unsure}");
    assert_eq!(unsure["avisos"], json!(["a ligação de f com 'pai' não se confirmou (erro_link_registro): a resposta final pode não voltar sozinha; peça a ela por `send` que mande o resultado"]));
    // O `link: true` acusa a falha, inclusive a incerta.
    let asked = recorded(LinkFailure::group("f", "pai", "erro_link_registro".into(), true, true));
    assert_eq!(asked["link_error"], json!({"code": "erro_link_grupo", "detail": "erro_link_registro", "uncertain": true}));
    assert!(asked.get("avisos").is_none(), "{asked}");
}

#[test]
fn a_linked_child_gets_the_child_line_in_the_first_prompt() {
    use hangar_delegation::guidance::child_prefix;
    let owner = resolve::OpenCaller::Owner;
    let link = |body: &str| link_plan(&SessionOpenRequest::parse(body.as_bytes()).unwrap(), &owner).unwrap();
    let joined = link(r#"{"name":"f","cwd":"/x","creator":"pai","link":true}"#);
    // A linha só vai quando a ligação deve dar certo: pai fora de grupo `orq` e grupos legíveis.
    assert_eq!(joined.line_parent(Some(false)), Some("pai"));
    assert_eq!(joined.line_parent(Some(true)), None, "grupo orq recusa filha ligada");
    assert_eq!(joined.line_parent(None), None, "sem grupos a ligação falha");
    assert_eq!(link(r#"{"name":"f","cwd":"/x","creator":"pai"}"#).line_parent(Some(false)), Some("pai"), "o padrão liga");
    assert_eq!(link(r#"{"name":"f","cwd":"/x","creator":"pai","link":false}"#).line_parent(Some(false)), None, "sem ligação");
    assert_eq!(link(r#"{"name":"f","cwd":"/x","link":true}"#).line_parent(Some(false)), None, "sem criadora não há pai a nomear");

    // O provedor que vale é o resolvido (o omitido vem da criadora), por isso a linha entra no `Resolved`.
    let (_, fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_headless_initial_prompt").unwrap();
    let resolved = resolve_fixture(&fixture).unwrap();
    let first_prompt = |provider: AgentProvider, prompt: Option<&str>| {
        let mut resolved = resolved.clone();
        resolved.spec.provider = provider;
        resolved.initial_prompt = prompt.map(str::to_owned);
        let lined = prefix_child_line_for(&mut resolved, "pai", false);
        // Só a filha que leu a linha recebe o recado quando a ligação não se faz.
        assert_eq!(lined, resolved.initial_prompt.as_deref().is_some_and(|p| p.starts_with(&child_prefix("pai"))), "{provider:?} {prompt:?}");
        resolved.initial_prompt
    };
    for provider in [AgentProvider::Claude, AgentProvider::Codex, AgentProvider::Antigravity] {
        let linked = first_prompt(provider, Some("faz a busca")).unwrap_or_else(|| panic!("{provider:?}: o prompt sumiu"));
        assert!(linked.starts_with(&child_prefix("pai")), "{provider:?}: {linked}");
        assert!(linked.ends_with("faz a busca"), "{provider:?}: o pedido continua inteiro: {linked}");
        assert_eq!(linked.matches(&child_prefix("pai")).count(), 1, "{provider:?}: a linha vai uma vez");
        assert_eq!(first_prompt(provider, None), None, "{provider:?}: sem initial_prompt a filha não ganha um prompt");
        assert_eq!(first_prompt(provider, Some("")).as_deref(), Some(""), "{provider:?}: prompt vazio não leva a linha");
    }
    // Pi, omp e Kimi não devolvem a resposta: a linha mandaria não responder, e nada voltaria.
    for provider in [AgentProvider::Pi, AgentProvider::Omp, AgentProvider::Kimi] {
        assert_eq!(first_prompt(provider, Some("faz a busca")).as_deref(), Some("faz a busca"), "{provider:?}");
    }
}

#[test]
fn modes_and_providers_round_trip_by_name() {
    for provider in AgentProvider::ALL { assert_eq!(AgentProvider::parse(provider.name()), Some(provider)); }
    assert_eq!(AgentProvider::parse("gemini"), None);
    for mode in PermissionMode::CLAUDE { assert_eq!(PermissionMode::claude(mode.name()), Some(mode)); }
    assert_eq!(PermissionMode::claude("default"), None);
    assert_eq!(PermissionMode::codex(" ask FOR approval "), Some(PermissionMode::AskForApproval));
    assert_eq!(PermissionMode::codex("Tudo"), None);
    assert_eq!(serde_json::to_value(PermissionMode::FullAccess).unwrap(), "Full Access");
}

#[test]
fn reopen_keeps_what_the_change_does_not_name() {
    let spec = SessionSpec {
        version: SPEC_VERSION, key: "k".into(), name: "s".into(), cwd: "/x".into(), provider: AgentProvider::Claude,
        surface: Surface::Terminal, account: Account::Default, account_source: AccountSource::Default,
        model: Some("opus".into()), effort: Some("high".into()), service_tier: None,
        permission_mode: Some(PermissionMode::Manual), subagent_model: None, customizations: None, jev: true, code_mode: false,
        read_only: false, worktree: None, creator: None, created_at: 1.0, conversation: None,
        name_auto: None, rename_suggestion: None, rename_weak_at: None, rename_dismissed: false, cwd_origin: None, description: None, description_suggestion: None, description_auto_done: false, hooks_off: false,
        auto_continue_off: false,
        scheduled_task: None,
        bench_env: None,
        bench_isolation: None,
    };
    let change = SessionChange { reason: ChangeReason::Bypass, surface: None, account: None,
        permission_mode: Some(PermissionMode::BypassPermissions), model: None, effort: None, service_tier: None };
    let next = spec.with(&change);
    assert_eq!(next.permission_mode, Some(PermissionMode::BypassPermissions));
    assert_eq!((next.model.as_deref(), next.effort.as_deref(), next.jev), (Some("opus"), Some("high"), true));

    // Sessão sem hooks: o registro antigo lê "com hooks", e a reabertura mantém o que o spec gravou.
    let mut recorded = serde_json::to_value(&spec).unwrap();
    assert!(recorded.get("hooks_off").is_none(), "com hooks o campo nem vai ao disco");
    let old: SessionSpec = serde_json::from_value(recorded.clone()).unwrap();
    assert!(!old.hooks_off);
    recorded["hooks_off"] = serde_json::json!(true);
    let off: SessionSpec = serde_json::from_value(recorded).unwrap();
    assert!(off.with(&change).hooks_off);
}

#[test]
fn hooks_off_is_only_for_the_server() {
    let refused = serde_json::from_value::<SessionOpenRequest>(serde_json::json!({"cwd": "/x", "disable_hooks": true}));
    assert!(refused.is_err(), "cliente HTTP não desliga os hooks (nem a trava do cofre)");
    let chosen = Some(serde_json::json!({"enabledPlugins": {"p@m": true}}));
    assert_eq!(open::with_hooks_off(chosen.clone(), false), chosen);
    assert_eq!(open::with_hooks_off(chosen, true), Some(serde_json::json!({"enabledPlugins": {"p@m": true}, "disableAllHooks": true})));
    assert_eq!(open::with_hooks_off(None, true), Some(serde_json::json!({"disableAllHooks": true})));
}

#[test]
fn hooks_off_reaches_the_claude_command_line() {
    let settings = open::with_hooks_off(Some(serde_json::json!({"enabledPlugins": {"p@m": true}})), true).unwrap();
    let passed: serde_json::Value = serde_json::from_str(&super::claude::settings_json(&settings)).unwrap();
    assert_eq!(passed["disableAllHooks"], serde_json::json!(true), "o `--settings` do processo leva o desligar dos hooks");
}

// ── resolve_open ─────────────────────────────────────────────────────────────────────────────

/// Os fatos do cenário: o estado inicial (`state`) e as respostas das bordas (`fakes`).
struct FixtureFacts {
    files: serde_json::Map<String, Value>, dirs: Vec<String>, tmux: Vec<Value>, fakes: Value,
    /// Desvios que o teste pede e o cenário não tem: settings ilegível, contas Codex conectadas,
    /// troca de agente em curso e o catálogo do motor (o harness recusa a rede: `Err`).
    broken_mode: bool, connected: Vec<resolve::CodexLogin>, busy: bool, window: Result<Option<u64>, ()>,
    /// Regra de cota: as linhas depois da leitura de rede (`None` = as mesmas do cache), o
    /// `limit-spent.json`, quantas leituras de rede houve e as contas registradas como desconhecidas.
    fresh_quotas: Option<Vec<Value>>, spent: crate::session_write::limit_switch::SpentAccounts,
    network_reads: std::sync::Mutex<u32>, unknown_quota: std::sync::Mutex<Vec<String>>,
    now: f64,
    /// `disabled_accounts` da troca automática; `None` = configuração ilegível.
    off: Option<Vec<String>>,
    /// Pasta de conta Codex cujo catálogo recusa a escolha do pedido.
    refused_codex_home: Option<String>,
    /// Pasta de conta Antigravity que perdeu o login.
    signed_out: Option<String>,
}

/// A ponte do ditado com o Rust fora.
const HARNESS_BRIDGE_DOWN: &str = "O servidor Rust de organização está indisponível.";
const HOME: &str = "<ROOT>/home";
const OWNER: resolve::OpenCaller = resolve::OpenCaller::Owner;

impl FixtureFacts {
    fn of(fixture: &Value) -> Self {
        let state = &fixture["scenario"]["state"];
        Self {
            files: state["files"].as_object().cloned().unwrap_or_default(),
            dirs: state["dirs"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
            tmux: state["tmux_sessions"].as_array().cloned().unwrap_or_default(),
            fakes: fixture["scenario"]["fakes"].clone(),
            broken_mode: false,
            connected: Vec::new(),
            busy: false,
            window: Err(()),
            fresh_quotas: None,
            spent: Default::default(),
            network_reads: Default::default(),
            unknown_quota: Default::default(),
            now: 0.0,
            off: Some(Vec::new()),
            refused_codex_home: None,
            signed_out: None,
        }
    }

    fn file(&self, path: &str) -> Option<&Value> { self.files.get(path) }

    fn sidecar(&self, kind: &str, name: &str) -> Option<&Value> { self.file(&format!("{HOME}/.hangar/{kind}/{name}.json")) }

    fn runtime(&self) -> Value { self.file(&format!("{HOME}/.claude/runtime-config.json")).cloned().unwrap_or(Value::Null) }

    /// Último modo fora de `plan` gravado no transcript da sessão `sid`.
    fn transcript_mode(&self, sid: &str) -> Option<String> {
        let (_, text) = self.files.iter().find(|(path, _)| path.ends_with(&format!("/{sid}.jsonl")))?;
        text.as_str()?.lines().rev().filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find_map(|event| event["permissionMode"].as_str().filter(|m| *m != "plan").map(str::to_owned))
    }

    fn bridge(&self, op: &str) -> Option<&Value> { self.fakes["rust_bridge"].get(format!("dictation.{op}")) }

    fn find_creator(&self, name: &str) -> Option<resolve::CreatorFacts> {
        if let Some(meta) = self.sidecar("claude-headless", name) {
            let mut mode = meta["permission_mode"].as_str().map(str::to_owned);
            if mode.as_deref() == Some("plan") { mode = meta["previous_non_plan"].as_str().map(str::to_owned); }
            let mode = mode.or_else(|| self.transcript_mode(meta["session_id"].as_str()?));
            return Some(resolve::CreatorFacts { provider: AgentProvider::Claude, headless: true,
                config_dir: Ok(meta["config_dir"].as_str().map(str::to_owned)), permission_mode: mode, codex_account: None });
        }
        if let Some(meta) = self.sidecar("codex-sessions", name) {
            return Some(resolve::CreatorFacts { provider: AgentProvider::Codex, headless: meta["headless"] == true,
                config_dir: Ok(None), permission_mode: meta["permission_mode"].as_str().map(str::to_owned),
                codex_account: meta["codex_account"].as_str().map(str::to_owned) });
        }
        let pane = self.tmux.iter().find(|s| s["name"] == name)?;
        let env = &pane["env"];
        let sid = pane["command"].as_str()?.split("--session-id ").nth(1)?.split_whitespace().next()?;
        Some(resolve::CreatorFacts {
            provider: env["CP_PROVIDER"].as_str().and_then(AgentProvider::parse).unwrap_or(AgentProvider::Claude),
            headless: false,
            config_dir: if pane["environ_unreadable"] == true { Err(()) } else { Ok(env["CLAUDE_CONFIG_DIR"].as_str().map(str::to_owned)) },
            permission_mode: self.transcript_mode(sid), codex_account: None,
        })
    }
}

impl resolve::OpenFacts for FixtureFacts {
    /// O harness põe os cinco binários no PATH; sem o Rust o login Claude é ilegível e sem o serviço
    /// de contas não há estado do Codex.
    fn providers(&self) -> Result<resolve::ProviderCatalog, OpenError> {
        let logins = vec![None; self.config_dirs()?.len()];
        Ok(hangar_session_open_policy::provider_catalog(AgentProvider::ALL.to_vec(), &logins, !self.engines().is_empty(), &[],
            self.runtime()["last_session_provider"].as_str().map(str::to_owned)))
    }

    fn creator(&self, name: &str) -> Result<Option<resolve::CreatorFacts>, OpenError> { Ok(self.find_creator(name)) }

    fn defaults(&self) -> resolve::ServerDefaults {
        let runtime = self.runtime();
        resolve::ServerDefaults { headless: runtime["headless_default"].as_bool().unwrap_or(true), jev: runtime["jev_padrao"].as_bool().unwrap_or(false) }
    }

    fn saved_defaults(&self, provider: AgentProvider, engine: &str, engine_account: &str) -> Result<Option<crate::session_defaults::Defaults>, String> {
        let Some(file) = self.file(&format!("{HOME}/.hangar/session-defaults.json")) else { return Ok(None) };
        if file.is_string() { return Err("session-defaults.json: JSON inválido".into()); }
        let key = crate::session_defaults::scope_key(provider.name(), engine, engine_account).unwrap_or_default();
        Ok(file.get(&key).cloned().and_then(|value| serde_json::from_value(value).ok()))
    }

    fn session_options(&self) -> Result<Option<crate::session_defaults::SessionOptions>, String> {
        let Some(file) = self.file(&format!("{HOME}/.hangar/session-options.json")) else { return Ok(None) };
        serde_json::from_value(file.clone()).map(Some).map_err(|error| error.to_string())
    }

    // Sem serviço de contas Codex no harness: nenhuma conta conectada.
    fn codex_logins(&self) -> Result<Vec<resolve::CodexLogin>, OpenError> { Ok(self.connected.clone()) }

    fn quotas(&self, network: bool) -> Vec<Value> {
        let cached = || self.fakes["quotas"].as_array().cloned().unwrap_or_default();
        if !network { return cached(); }
        *self.network_reads.lock().unwrap() += 1;
        self.fresh_quotas.clone().unwrap_or_else(cached)
    }

    fn spent_accounts(&self) -> crate::session_write::limit_switch::SpentAccounts { self.spent.clone() }

    fn limit_switch_off(&self) -> Option<Vec<String>> { self.off.clone() }

    fn antigravity_signed_out(&self, dir: &str) -> bool { self.signed_out.as_deref() == Some(dir) }

    fn quota_unknown(&self, _name: &str, account: &str) { self.unknown_quota.lock().unwrap().push(account.to_owned()); }

    fn existing_dir(&self, cwd: &str) -> Option<String> {
        let prefix = format!("{cwd}/");
        let repos = self.files.keys().chain(self.dirs.iter()).any(|p| p == cwd || p.starts_with(&prefix));
        let git = cwd == "<ROOT>/home/pessoal/repo";
        (repos || git).then(|| cwd.to_owned())
    }

    /// `list_config_dirs`: `~/.claude*` com login ou marca do Hangar e `projects/`, mais a base.
    fn config_dirs(&self) -> Result<Vec<String>, OpenError> {
        let mut out = vec![format!("{HOME}/.claude")];
        for dir in &self.dirs {
            let Some(account) = dir.strip_suffix("/projects").filter(|d| d.starts_with(&format!("{HOME}/.claude"))) else { continue };
            let login = self.file(&format!("{account}/.credentials.json")).is_some() || self.file(&format!("{account}/.hangar-conta")).is_some();
            if login && !out.iter().any(|known| known == account) { out.push(account.to_owned()); }
        }
        Ok(out)
    }

    fn engines(&self) -> Vec<String> {
        self.file(&format!("{HOME}/.claude/engines.json")).and_then(Value::as_object).map(|e| e.keys().cloned().collect()).unwrap_or_default()
    }

    fn engine_account(&self, _engine: &str, requested: Option<&str>) -> Result<(Option<String>, Option<String>), OpenError> { Ok((requested.map(str::to_owned), None)) }

    fn supports_fast(&self, _engine: Option<&str>, _model: Option<&str>) -> bool { false }
    fn supports_ultrafast(&self, _engine: Option<&str>, _model: Option<&str>, _account: Option<&str>) -> bool { false }

    // Nenhum cenário fixa conta ChatGPT; o gerador do proptest pode pedir.
    fn fixed_engine_model(&self, _engine: &str, _account: &str, _model: Option<&str>) -> Result<String, OpenError> {
        Err(OpenError::new(503, "session_open_fact_unavailable", "sem conta ChatGPT no cenário"))
    }

    fn engine_window(&self, engine: &str, _model: &str, _account: Option<&str>) -> Result<Option<u64>, OpenError> {
        self.window.map_err(|()| OpenError::new(503, "session_open_fact_unavailable", format!("o catálogo do motor '{engine}' não respondeu: rede recusada")))
    }

    fn codex_home(&self, account_id: &str) -> Result<String, OpenError> {
        if account_id == "default" { return Ok(format!("{HOME}/.codex")); }
        if self.connected.iter().any(|login| login.id == account_id) { return Ok(format!("{HOME}/.codex-{account_id}")); }
        Err(OpenError::new(404, "codex_account_not_found", "conta Codex inválida").with_params(json!({"account_id": account_id})))
    }

    fn codex_choice(&self, home: Option<&str>, model: Option<&str>, _effort: Option<&str>, _tier: Option<ServiceTier>)
        -> Result<(), resolve::CodexCatalogError> {
        if home.is_some() && home == self.refused_codex_home.as_deref() {
            return Err(resolve::CodexCatalogError::Invalid("modelo fora do catálogo desta conta".into()));
        }
        let reply = |op: &str| match self.bridge(op) {
            None => Err(resolve::CodexCatalogError::Unavailable(HARNESS_BRIDGE_DOWN.into())),
            Some(reply) if reply["error"]["status"] == 400 => Err(resolve::CodexCatalogError::Invalid(reply["error"]["detail"].as_str().unwrap().into())),
            Some(reply) if reply.get("error").is_some() => Err(resolve::CodexCatalogError::Unavailable(reply["error"]["detail"].as_str().unwrap().into())),
            Some(_) => Ok(()),
        };
        if model.is_some() { reply("catalog_models")?; }
        reply("validate_model")
    }

    fn account_mode(&self, config_dir: Option<&str>) -> Result<Option<String>, String> {
        if self.broken_mode { return Err("settings.json: JSON inválido".into()); }
        let settings = self.file(&format!("{}/settings.json", config_dir.unwrap_or(&format!("{HOME}/.claude"))));
        Ok(settings.and_then(|s| s["permissions"]["defaultMode"].as_str()).map(str::to_owned))
    }

    fn name_in_use(&self, name: &str) -> Result<bool, OpenError> {
        Ok(self.tmux.iter().any(|s| s["name"] == name) || self.sidecar("claude-headless", name).is_some() || self.sidecar("codex-sessions", name).is_some())
    }

    fn name_claimed(&self, name: &str, take_reserved: bool) -> bool {
        facts::is_name_claimed(name, take_reserved)
    }

    fn name_has_leftovers(&self, _name: &str) -> Result<bool, OpenError> { Ok(false) }

    fn transfer_busy(&self, _name: &str) -> Result<bool, OpenError> { Ok(self.busy) }

    fn real_path(&self, path: &str) -> std::path::PathBuf { path.into() }

    fn new_key(&self) -> String { "k".repeat(32) }
    fn now(&self) -> f64 { self.now }
}

/// O que o cenário lança: argv e `-e` do `new-session`, ou o sidecar da sessão sem terminal.
#[derive(Debug, Default, PartialEq)]
struct Launched {
    permission: Option<String>, model: Option<String>, effort: Option<String>, jev: bool, subagent: Option<String>,
    engine: Option<String>, codex_account: Option<String>, tier: Option<String>, read_only: bool,
}

fn launched(fixture: &Value) -> Option<Launched> {
    let result = &fixture["result"];
    let name = result["steps"][0]["body"]["name"].as_str()?;
    let tmux = result["subprocesses"].as_array()?.iter()
        .find(|p| p["prog"] == "tmux" && p["argv"][0] == "new-session" && p["rc"] == 0);
    if let Some(tmux) = tmux {
        let argv: Vec<&str> = tmux["argv"].as_array()?.iter().filter_map(Value::as_str).collect();
        let command = argv.last()?.replace('\'', "");
        let env = |key: &str| argv.iter().find_map(|a| a.strip_prefix(&format!("{key}="))).map(str::to_owned);
        let flag = |name: &str| command.split(&format!("{name} ")).nth(1).and_then(|rest| rest.split_whitespace().next()).map(str::to_owned);
        return Some(Launched {
            permission: flag("--permission-mode"), model: flag("--model"), effort: flag("--effort").or_else(|| flag("--thinking")),
            jev: env("HANGAR_JEV").as_deref() == Some("on"), subagent: env("CLAUDE_CODE_SUBAGENT_MODEL"),
            engine: flag("hangar-engine --exec"), codex_account: flag("--codex-account"), tier: flag("--service-tier"),
            read_only: command.contains("bwrap"),
        });
    }
    let records = result["records"].as_object()?;
    let meta = records.iter().find(|(path, _)| path.ends_with(&format!("/{name}.json")) && !path.contains("account-locks"))?.1;
    let meta = &meta["created"]["json"];
    let text = |key: &str| meta[key].as_str().map(str::to_owned);
    Some(Launched { permission: text("permission_mode"), model: text("model"), effort: text("effort"), jev: meta["jev"] == true,
        subagent: text("subagent_model"), engine: text("engine"), codex_account: text("codex_account"),
        tier: text("service_tier"), read_only: meta["read_only"] == true })
}

/// Recusas depois de decidir a sessão (tmux, worktree): pertencem ao lançamento, e o `resolve_open()`
/// as deixa passar.
const LAUNCH_REFUSALS: [&str; 3] = ["create_claude_terminal_tmux_fails", "create_worktree_outside_roots", "create_worktree_rollback_on_tmux_failure"];

fn resolve_fixture(fixture: &Value) -> Result<resolve::Resolved, OpenError> {
    let request = SessionOpenRequest::parse(&request_body(fixture)).unwrap();
    resolve::resolve_open(&request, &OWNER, &FixtureFacts::of(fixture))
}

/// O que o `resolve_open()` precisa dar para o cenário.
enum Expected { Created, Resolves, Refused { status: u64, code: Option<String>, msg: Option<String>, params: Option<Value> }, Skip }

fn expected(name: &str, fixture: &Value, local: bool) -> Expected {
    let refused = |status: u64, code: &str| Expected::Refused { status, code: Some(code.into()), msg: None, params: None };
    let status = expected_status(fixture);
    let detail = &fixture["result"]["steps"][0]["body"]["detail"];
    match name {
        // A forma do corpo é do `SessionOpenRequest::parse` (teste próprio).
        _ if detail.is_array() => Expected::Skip,
        _ if LAUNCH_REFUSALS.contains(&name) || fixture["result"]["resolves_only"] == true => Expected::Resolves,
        // O catálogo do Codex vem do app-server falso do cenário: a frase da recusa é a do Rust, não
        // a escrita para a ponte.
        "create_codex_catalog_refuses_choice" if local => refused(422, "erro_codex_escolha_invalida"),
        // Fast sem modelo: com a ponte fora a recusa escrita é 502; o `LocalFacts` valida aqui mesmo e
        // recusa porque o Fast exige modelo explícito.
        "create_codex_priority_catalog_unavailable" if local => refused(422, "erro_codex_escolha_invalida"),
        _ if status == 200 => Expected::Created,
        _ => Expected::Refused {
            status, code: detail["code"].as_str().map(str::to_owned),
            msg: Some(detail["msg"].as_str().or(detail.as_str()).unwrap().to_owned()),
            params: Some(if detail.is_object() { detail["params"].clone() } else { json!({}) }),
        },
    }
}

/// Compara com o que o cenário diz; devolve o que comparou (criadas, lançamentos, recusas).
fn check(name: &str, fixture: &Value, result: Result<resolve::Resolved, OpenError>, local: bool) -> (u32, u32, u32) {
    match (expected(name, fixture, local), result) {
        (Expected::Skip, _) => (0, 0, 0),
        (Expected::Resolves, result) => {
            let resolved = result.unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(resolved.warnings.is_empty(), "{name}: {:?}", resolved.warnings);
            (0, 0, 0)
        }
        (Expected::Refused { status, code, msg, params }, result) => {
            let error = result.err().unwrap_or_else(|| panic!("{name}: era para recusar com {status}"));
            assert_eq!((error.status as u64, error.code.map(str::to_owned)), (status, code), "{name}: {}", error.msg);
            if let Some(msg) = msg { assert_eq!(error.msg, msg, "{name}"); }
            if let Some(params) = params { assert_eq!(error.params, params, "{name}"); }
            (0, 0, 1)
        }
        (Expected::Created, result) => check_created(name, fixture, result),
    }
}

fn check_created(name: &str, fixture: &Value, result: Result<resolve::Resolved, OpenError>) -> (u32, u32, u32) {
    {
        let body = &fixture["result"]["steps"][0]["body"];
        let resolved = result.unwrap_or_else(|e| panic!("{name}: o cenário cria e o Rust recusou: {e}"));
        let spec = &resolved.spec;
        assert_eq!(spec.name, body["name"].as_str().unwrap(), "{name}");
        assert_eq!(spec.provider.name(), body["provider"].as_str().unwrap(), "{name}");
        assert_eq!(spec.surface == Surface::Headless, body["headless"] == true, "{name}");
        assert_eq!(spec.account.config_dir(), body["config_dir"].as_str(), "{name}");
        assert_eq!(spec.account_source.wire(), body["account_source"].as_str(), "{name}");
        assert_eq!(resolved.warnings, serde_json::from_value::<Vec<String>>(body["avisos"].clone()).unwrap(), "{name}");
        let Some(launched) = launched(fixture) else { return (1, 0, 0) };
        let mode = spec.permission_mode.map(|m| m.name().to_owned());
        match spec.provider {
            AgentProvider::Claude => assert_eq!(mode, launched.permission, "{name}"),
            // O Codex sem modo abre em Full Access: o spec diz isso por extenso.
            AgentProvider::Codex => assert_eq!(mode.as_deref(), Some(launched.permission.as_deref().unwrap_or("Full Access")), "{name}"),
            _ => assert_eq!(mode, None, "{name}"),
        }
        assert_eq!(spec.model, launched.model, "{name}: modelo");
        assert_eq!(spec.effort, launched.effort, "{name}: esforço");
        assert_eq!(spec.jev, launched.jev, "{name}: Jev");
        assert_eq!(spec.subagent_model, launched.subagent, "{name}: subagente");
        assert_eq!(spec.service_tier.map(|t| t.name().to_owned()), launched.tier, "{name}: Fast");
        assert_eq!(spec.read_only, launched.read_only, "{name}: só leitura");
        match &spec.account {
            Account::Engine { name: engine, .. } => assert_eq!(Some(engine.clone()), launched.engine, "{name}"),
            Account::Codex { account_id } => assert_eq!(account_id, launched.codex_account.as_deref().unwrap_or("default"), "{name}"),
            _ => assert_eq!(launched.engine, None, "{name}"),
        }
    }
    (1, 1, 0)
}

fn sum(a: (u32, u32, u32), b: (u32, u32, u32)) -> (u32, u32, u32) { (a.0 + b.0, a.1 + b.1, a.2 + b.2) }

/// As 81 criações com os fatos montados do cenário.
#[test]
fn every_creation_case_resolves() {
    let total = create_fixtures().iter()
        .filter(|(name, fixture)| !matches!(expected(name, fixture, false), Expected::Skip))
        .map(|(name, fixture)| check(name, fixture, resolve_fixture(fixture), false)).fold((0, 0, 0), sum);
    // Todo 200 tem o que foi lançado (argv do pane ou o sidecar); recusas antes do lançamento.
    assert_eq!(total, (43, 43, 29));
}

/// As mesmas 81 pelo `LocalFacts` de produção, lendo um cenário montado em disco.
#[cfg(target_os = "linux")]
#[test]
fn every_creation_case_resolves_with_the_real_facts() {
    let runtime = test_runtime();
    let mut total = (0, 0, 0);
    for (name, fixture) in create_fixtures() {
        if matches!(expected(&name, &fixture, true), Expected::Skip) { continue; }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        materialize(&fixture, &root);
        let body = String::from_utf8(request_body(&fixture)).unwrap().replace("<ROOT>", &root.to_string_lossy());
        let request = SessionOpenRequest::parse(body.as_bytes()).unwrap();
        let env = [("HOME", root.join("home")), ("PATH", root.join("bin"))].map(|(k, v)| (k.to_owned(), v.to_string_lossy().into_owned()));
        let facts = facts::LocalFacts::new(crate::accounts::environment::AccountEnvironment::from_map(env.into_iter().collect()), runtime.handle().clone())
            .with_terminal(crate::list::mux::Mux::with_program(root.join("bin/tmux"), std::time::Duration::from_secs(2)),
                std::sync::Arc::new(crate::list::procs::ProcFs::with_root(root.join("proc"))));
        total = sum(total, check(&name, &fixture, unroot(resolve::resolve_open(&request, &OWNER, &facts), &root), true));
    }
    // As mesmas contas da `FixtureFacts`: o Fast sem modelo recusa com outro status, mas recusa.
    assert_eq!(total, (43, 43, 29));
}

/// O POST que o Rust atende deixa a linha do middleware de acesso do Python.
#[test]
fn a_post_answered_in_rust_leaves_the_access_line() {
    assert_eq!(server::access_line("POST /api/sessions", 409, 209, "r-1"),
        json!({"evento": "api.servidor", "nivel": "aviso", "detalhe": "POST /api/sessions", "codigo": "409", "ms": 209,
            "etapa": "cabecalhos", "req": "r-1"}));
    assert_eq!(server::access_line("POST /api/sessions", 200, 3, "")["nivel"], "ok");
    assert_eq!(server::access_line("POST /api/archive/{project}/{session_id}/resume", 503, 3, "")["nivel"], "erro");
}

/// Criadora com terminal que ainda não falou (sem modo no transcript) passa o modo com que
/// nasceu, o do registro gravado na abertura dela, e não o padrão da conta.
#[cfg(target_os = "linux")]
#[test]
fn a_terminal_creator_without_transcript_passes_its_launch_mode() {
    let runtime = test_runtime();
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_inherit_from_terminal_creator").unwrap();
    let files = fixture["scenario"]["state"]["files"].as_object_mut().unwrap();
    files.retain(|path, _| !path.ends_with(".jsonl"));
    files.insert("<ROOT>/home/.hangar/session-specs/0123456789abcdef0123456789abcdef.json".into(),
        json!({"version": 1, "key": "0123456789abcdef0123456789abcdef", "name": "criadora", "cwd": "<ROOT>/work/proj", "provider": "claude", "surface": "terminal",
            "account": {"kind": "default"}, "account_source": "default", "jev": false, "read_only": false, "created_at": 1.0,
            "conversation": "22222222-2222-4222-8222-222222222222", "permission_mode": "auto"}));
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    materialize(&fixture, &root);
    let body = String::from_utf8(request_body(&fixture)).unwrap().replace("<ROOT>", &root.to_string_lossy());
    let env = [("HOME", root.join("home")), ("PATH", root.join("bin"))].map(|(k, v)| (k.to_owned(), v.to_string_lossy().into_owned()));
    let facts = facts::LocalFacts::new(crate::accounts::environment::AccountEnvironment::from_map(env.into_iter().collect()), runtime.handle().clone())
        .with_terminal(crate::list::mux::Mux::with_program(root.join("bin/tmux"), std::time::Duration::from_secs(2)),
            std::sync::Arc::new(crate::list::procs::ProcFs::with_root(root.join("proc"))));
    let resolved = resolve::resolve_open(&SessionOpenRequest::parse(body.as_bytes()).unwrap(), &OWNER, &facts).unwrap();
    assert_eq!(resolved.spec.permission_mode, Some(PermissionMode::Auto));
}

/// O caminho da raiz de teste volta a ser `<ROOT>`, como nas fixtures.
fn unroot(result: Result<resolve::Resolved, OpenError>, root: &std::path::Path) -> Result<resolve::Resolved, OpenError> {
    let root = root.to_string_lossy();
    let place = |value: Value| serde_json::from_str::<Value>(&value.to_string().replace(&*root, "<ROOT>")).unwrap();
    match result {
        Ok(mut resolved) => {
            resolved.spec = serde_json::from_value(place(serde_json::to_value(&resolved.spec).unwrap())).unwrap();
            resolved.warnings = serde_json::from_value(place(json!(resolved.warnings))).unwrap();
            Ok(resolved)
        }
        Err(mut error) => {
            error.msg = error.msg.replace(&*root, "<ROOT>");
            error.params = place(error.params);
            Err(error)
        }
    }
}

/// O cenário numa raiz de verdade, para o `LocalFacts` ler como lê a máquina: arquivos e pastas, os
/// programas do harness no PATH (todos saem com erro), um tmux de mentira com os panes do cenário e
/// o `/proc` deles, as cotas no cache do Rust e o motor numa porta fechada (o harness recusa a rede).
#[cfg(target_os = "linux")]
fn materialize(fixture: &Value, root: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let root_text = root.to_string_lossy().into_owned();
    let sanitized = hangar_workspace::worktrees::sanitize_cwd(&root_text);
    let place = |raw: &str| raw.replace("<ROOT_SANITIZED>", &sanitized).replace("<ROOT>", &root_text);
    let write = |path: &std::path::Path, bytes: &[u8]| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    let state = &fixture["scenario"]["state"];
    for dir in state["dirs"].as_array().into_iter().flatten() {
        std::fs::create_dir_all(place(dir.as_str().unwrap())).unwrap();
    }
    for repo in state["git_repos"].as_array().into_iter().flatten() {
        std::fs::create_dir_all(place(repo["path"].as_str().unwrap())).unwrap();
    }
    for (path, content) in state["files"].as_object().into_iter().flatten() {
        let mut content = content.clone();
        if path.ends_with("/engines.json") {
            for engine in content.as_object_mut().unwrap().values_mut() { engine["base_url"] = json!("http://127.0.0.1:9"); }
        }
        let text = match content { Value::String(text) => text, json => json.to_string() };
        write(std::path::Path::new(&place(path)), place(&text).as_bytes());
    }
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for program in ["claude", "codex", "pi", "omp", "kimi", "hangar-server", "hangar-engine", "bwrap"] {
        crate::write_test_executable(&bin.join(program), b"#!/bin/sh\nexit 1\n");
    }
    // O catálogo do Codex que o harness deu à ponte vira o `model/list` de um app-server falso; sem
    // ele no cenário o `codex` segue saindo com erro (catálogo fora do ar).
    let catalog = &fixture["scenario"]["fakes"]["rust_bridge"]["dictation.catalog_models"]["result"]["models"];
    if let Some(models) = catalog.as_array() {
        let efforts: Vec<Value> = ["low", "medium", "high"].iter().map(|e| json!({"reasoningEffort": e})).collect();
        let rows: Vec<Value> = models.iter().map(|m| json!({"model": m["model"], "serviceTiers": [{"id": "priority"}],
            "supportedReasoningEfforts": efforts})).collect();
        let script = format!(concat!("#!/usr/bin/python3\nimport json, sys\n",
            "if '--version' in sys.argv: print('codex-cli 0.162.1'); sys.exit(0)\n",
            "if 'app-server' not in sys.argv: sys.exit(1)\n",
            "for line in sys.stdin:\n",
            "    msg = json.loads(line)\n",
            "    if 'id' not in msg: continue\n",
            "    result = {{'data': {}, 'nextCursor': None}} if msg.get('method') == 'model/list' else {{}}\n",
            "    print(json.dumps({{'id': msg['id'], 'result': result}}), flush=True)\n"), Value::from(rows));
        write(&bin.join("codex"), script.as_bytes());
        std::fs::create_dir_all(root.join("home/.codex")).unwrap();
    }
    let mut panes = String::new();
    for (index, session) in state["tmux_sessions"].as_array().into_iter().flatten().enumerate() {
        let pid = 9_000_001 + index;
        let name = session["name"].as_str().unwrap();
        let env = session["env"].as_object().unwrap();
        let provider = env.get("CP_PROVIDER").and_then(Value::as_str).unwrap_or("");
        panes += &format!("{name}\t1\t{pid}\t{}\t%{index}\t\t{provider}\t\t0\t0\n", place(session["cwd"].as_str().unwrap()));
        let argv: Vec<String> = session["command"].as_str().unwrap().trim_start_matches("exec ").split_whitespace().map(str::to_owned).collect();
        let proc = root.join("proc").join(pid.to_string());
        write(&proc.join("stat"), format!("{pid} ({}) S 1 {}", argv[0], "0 ".repeat(20)).as_bytes());
        write(&proc.join("cmdline"), (argv.join("\0") + "\0").as_bytes());
        let environ: String = env.iter().map(|(k, v)| format!("{k}={}\0", place(v.as_str().unwrap()))).collect();
        write(&proc.join("environ"), environ.as_bytes());
        if session["environ_unreadable"] == true {
            std::fs::set_permissions(proc.join("environ"), std::fs::Permissions::from_mode(0o000)).unwrap();
        }
    }
    write(&bin.join("panes.txt"), panes.as_bytes());
    crate::write_test_executable(&bin.join("tmux"), b"#!/bin/sh\n[ \"$1\" = list-panes ] || exit 1\ncat \"$(dirname \"$0\")/panes.txt\"\n");
    // As cotas que o harness deu ao Python vinham do Rust: o cache dele em disco. Conta fora da
    // padrão só é fonte de cota com a marca do Hangar.
    let now = crate::accounts::quotas::now();
    let mut cache = serde_json::Map::new();
    for row in fixture["scenario"]["fakes"]["quotas"].as_array().into_iter().flatten() {
        let id = place(row["id"].as_str().unwrap());
        let home = std::path::PathBuf::from(id.strip_prefix("claude:").unwrap());
        if row["ativa"] != true { write(&home.join(crate::accounts::storage::CLAUDE_MARKER), b"{}"); }
        let signature = std::fs::read(home.join(".credentials.json")).ok()
            .map(|bytes| json!(ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref())).unwrap_or(Value::Null);
        cache.insert(id, json!({"gravado_em": now, "credential_signature": signature,
            "cota": {"estado": row["estado"], "janelas": row["janelas"], "ts": now, "motivo": null}}));
    }
    if !cache.is_empty() { write(&root.join("home/.hangar/cotas-cache.json"), Value::Object(cache).to_string().as_bytes()); }
}

#[test]
fn launch_refusals_and_resolve_only_cases_resolve() {
    let cases: Vec<_> = create_fixtures().into_iter()
        .filter(|(name, fixture)| LAUNCH_REFUSALS.contains(&name.as_str()) || fixture["result"]["resolves_only"] == true).collect();
    assert_eq!(cases.len(), 5);
    for (name, fixture) in cases {
        let resolved = resolve_fixture(&fixture).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(resolved.warnings.is_empty(), "{name}");
    }
    // O prompt inicial viaja até o lançamento em todo provedor, também sem terminal.
    let (_, fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_headless_initial_prompt").unwrap();
    assert_eq!(resolve_fixture(&fixture).unwrap().initial_prompt.as_deref(), Some("olá"));
}

/// Provedor omitido: a sessão criada por outra herda o agente dela, mesmo com o app lembrando outro; sem
/// criadora vale o lembrado, e o pedido explícito vence. A resposta diz de onde o agente veio.
#[test]
fn an_omitted_provider_comes_from_the_creator_before_the_remembered_one() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_inherit_from_headless_creator").unwrap();
    fixture["scenario"]["state"]["files"]["<ROOT>/home/.claude/runtime-config.json"] = json!({"last_session_provider": "codex"});
    let body = &mut fixture["scenario"]["steps"][0]["json"];
    body.as_object_mut().unwrap().remove("provider");
    let inherited = resolve_fixture(&fixture).unwrap();
    assert_eq!((inherited.spec.provider, inherited.provider_source), (AgentProvider::Claude, Some("inherited")));
    let mut alone = fixture.clone();
    alone["scenario"]["steps"][0]["json"].as_object_mut().unwrap().retain(|k, _| k != "creator");
    let remembered = resolve_fixture(&alone).unwrap();
    assert_eq!((remembered.spec.provider, remembered.provider_source), (AgentProvider::Codex, Some("remembered")));
    let mut explicit = fixture.clone();
    explicit["scenario"]["steps"][0]["json"]["provider"] = json!("claude");
    assert_eq!(resolve_fixture(&explicit).unwrap().provider_source, None, "pedido explícito não tem origem a dizer");
}

/// `CLAUDE_CONFIG_DIR` com barra no fim é a mesma conta do catálogo, não um 400.
#[test]
fn a_config_dir_with_a_trailing_slash_is_the_same_account() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_inherit_from_headless_creator").unwrap();
    let known = resolve::OpenFacts::config_dirs(&FixtureFacts::of(&fixture)).unwrap().into_iter().find(|d| d.contains(".claude-")).expect("conta não padrão no catálogo");
    let body = fixture["scenario"]["steps"][0]["json"].as_object_mut().unwrap();
    body.retain(|k, _| k != "creator");
    body.insert("config_dir".into(), json!(format!("{known}/")));
    assert_eq!(resolve_fixture(&fixture).map(|_| ()).map_err(|e| e.code), Ok(()));
}

/// `claude --permission-mode default` (o nome que o Claude Code dá ao modo manual) abre no manual, como o
/// CLI abria, em vez de recusar.
#[test]
fn claude_permission_mode_default_opens_in_manual() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_inherit_from_headless_creator").unwrap();
    let body = fixture["scenario"]["steps"][0]["json"].as_object_mut().unwrap();
    body.retain(|k, _| k != "creator");
    body.insert("provider".into(), json!("claude"));
    body.insert("permission_mode".into(), json!("default"));
    assert_eq!(resolve_fixture(&fixture).map(|r| r.spec.permission_mode).map_err(|e| e.code), Ok(Some(PermissionMode::Manual)));
}

/// Herança `inherit: false`: o mesmo que pedir sem criadora (fixture irmã com o corpo sem `creator`).
#[test]
fn inherit_false_resolves_like_no_creator() {
    let fixtures = create_fixtures();
    let get = |name: &str| fixtures.iter().find(|(n, _)| n == name).unwrap().1.clone();
    let opted_out = resolve_fixture(&get("create_inherit_false_accepted")).unwrap().spec;
    let mut alone = get("create_inherit_false_accepted");
    alone["scenario"]["steps"][0]["json"].as_object_mut().unwrap().retain(|k, _| k != "creator" && k != "inherit");
    let alone = resolve_fixture(&alone).unwrap().spec;
    assert_eq!(SessionSpec { creator: None, ..opted_out.clone() }, alone);
    // O mesmo pedido herdando teria a conta e o modo da criadora (`create_inherit_from_headless_creator`).
    let inherited = resolve_fixture(&get("create_inherit_from_headless_creator")).unwrap().spec;
    assert_ne!(inherited.account, opted_out.account);
    assert_eq!(opted_out.account, Account::Default);
    assert_eq!(opted_out.permission_mode, Some(PermissionMode::BypassPermissions));
}

/// Para o Codex: o modo da criadora vale também numa sessão Codex, com e sem terminal, e a
/// nova nunca é mais permissiva que ela.
#[test]
fn a_codex_session_inherits_the_creator_mode_never_more_permissive() {
    let (_, base) = create_fixtures().into_iter().find(|(n, _)| n == "create_inherit_from_headless_creator").unwrap();
    let sidecar = "<ROOT>/home/.hangar/claude-headless/mae.json";
    let table = [("acceptEdits", "Approve for me"), ("auto", "Ask for approval"), ("bypassPermissions", "Full Access"),
        ("manual", "Ask for approval"), ("dontAsk", "Ask for approval"), ("plan", "Ask for approval"), ("default", "Ask for approval")];
    for (claude, codex) in table {
        for headless in [false, true] {
            let mut fixture = base.clone();
            fixture["scenario"]["state"]["files"][sidecar]["permission_mode"] = json!(claude);
            // `plan` no sidecar volta ao modo de antes dele; aqui, ele também é `plan`.
            fixture["scenario"]["state"]["files"][sidecar]["previous_non_plan"] = json!(claude);
            fixture["scenario"]["steps"][0]["json"]["provider"] = json!("codex");
            fixture["scenario"]["steps"][0]["json"]["headless"] = json!(headless);
            let resolved = resolve_fixture(&fixture).unwrap_or_else(|e| panic!("{claude}: {e}"));
            assert_eq!(resolved.spec.permission_mode.map(PermissionMode::name), Some(codex), "{claude} headless={headless}");
            assert!(resolved.warnings.is_empty(), "{claude}: {:?}", resolved.warnings);
        }
    }
    // Codex para Codex, pelo nome.
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_inherit_from_codex_creator").unwrap();
    fixture["scenario"]["steps"][0]["json"]["provider"] = json!("codex");
    fixture["scenario"]["steps"][0]["json"]["headless"] = json!(false);
    assert_eq!(resolve_fixture(&fixture).unwrap().spec.permission_mode, Some(PermissionMode::ApproveForMe));
}

/// A filha da `mae` (Claude sem terminal em `acceptEdits`, conta `.claude-b`) com o padrão salvo de um provedor.
fn with_saved_default(provider: &str, defaults: Value) -> Value {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_inherit_from_headless_creator").unwrap();
    let key = crate::session_defaults::scope_key(provider, "", "").unwrap();
    fixture["scenario"]["state"]["files"]["<ROOT>/home/.hangar/session-defaults.json"] = json!({ key: defaults });
    fixture
}

fn choice(spec: &SessionSpec) -> (Option<&str>, Option<&str>, Option<PermissionMode>) {
    (spec.model.as_deref(), spec.effort.as_deref(), spec.permission_mode)
}

/// O padrão salvo vale em toda abertura que não disse modelo, esforço ou permissão, inclusive na
/// filha de outra sessão; a conta continua vindo da criadora.
#[test]
fn the_saved_default_beats_the_creator_and_fills_model_and_effort() {
    let saved = with_saved_default("claude", json!({"model": "opus", "effort": "high", "permission": "bypassPermissions"}));
    let spec = resolve_fixture(&saved).unwrap().spec;
    assert_eq!(choice(&spec), (Some("opus"), Some("high"), Some(PermissionMode::BypassPermissions)));
    let unsaved = resolve_fixture(&with_saved_default("claude", Value::Null)).unwrap().spec;
    assert_eq!(choice(&unsaved), (None, None, Some(PermissionMode::AcceptEdits)), "sem padrão, a criadora como antes");
    assert_eq!(spec.account, unsaved.account);
}

/// O `agy` com terminal não abre no modo que pergunta: o `manual` salvo cai no padrão do Claude, o pedido explícito é recusado.
#[test]
fn antigravity_with_a_terminal_drops_a_saved_manual_and_refuses_an_explicit_one() {
    let mut fixture = with_saved_default("antigravity", json!({"model": "", "effort": "", "permission": "manual"}));
    fixture["scenario"]["steps"][0]["json"]["provider"] = json!("antigravity");
    fixture["scenario"]["steps"][0]["json"]["headless"] = json!(false);
    fixture["scenario"]["state"]["files"]["<ROOT>/home/.claude/settings.json"] = json!({"permissions": {"defaultMode": "plan"}});
    assert_eq!(resolve_fixture(&fixture).unwrap().spec.permission_mode, Some(PermissionMode::Plan),
        "o manual salvo cai no padrão do Claude, o mesmo que a tela mostra");
    fixture["scenario"]["steps"][0]["json"]["permission_mode"] = json!("manual");
    let error = resolve_fixture(&fixture).unwrap_err();
    assert_eq!((error.status, error.code), (409, Some("erro_permissao_manual_sem_terminal")));
}

/// Sem escolha nem padrão salvo, o `agy` abre no "padrão" do Claude principal da máquina, com e sem terminal; o
/// pedido e o padrão salvo do Antigravity vencem, e settings ilegível abre no padrão do `agy`.
#[test]
fn antigravity_without_a_choice_follows_the_claude_default_mode() {
    let settings = "<ROOT>/home/.claude/settings.json";
    for headless in [true, false] {
        for (mode, expected) in [(Some("bypassPermissions"), Some(PermissionMode::BypassPermissions)),
            (Some("acceptEdits"), Some(PermissionMode::AcceptEdits)), (Some("plan"), Some(PermissionMode::Plan)),
            (Some("default"), None), (Some("auto"), None), (None, Some(PermissionMode::BypassPermissions))] {
            let mut fixture = with_saved_default("antigravity", Value::Null);
            fixture["scenario"]["steps"][0]["json"]["provider"] = json!("antigravity");
            fixture["scenario"]["steps"][0]["json"]["headless"] = json!(headless);
            match mode {
                Some(mode) => fixture["scenario"]["state"]["files"][settings] = json!({"permissions": {"defaultMode": mode}}),
                None => { fixture["scenario"]["state"]["files"].as_object_mut().unwrap().remove(settings); }
            }
            assert_eq!(resolve_fixture(&fixture).unwrap().spec.permission_mode, expected, "{mode:?} headless={headless}");
        }
    }
    let mut fixture = with_saved_default("antigravity", json!({"model": "", "effort": "", "permission": "plan"}));
    fixture["scenario"]["steps"][0]["json"]["provider"] = json!("antigravity");
    fixture["scenario"]["steps"][0]["json"]["headless"] = json!(true);
    fixture["scenario"]["state"]["files"][settings] = json!({"permissions": {"defaultMode": "bypassPermissions"}});
    assert_eq!(resolve_fixture(&fixture).unwrap().spec.permission_mode, Some(PermissionMode::Plan), "o padrão salvo vence");
    fixture["scenario"]["steps"][0]["json"]["permission_mode"] = json!("acceptEdits");
    assert_eq!(resolve_fixture(&fixture).unwrap().spec.permission_mode, Some(PermissionMode::AcceptEdits), "o pedido vence");
    let mut fixture = with_saved_default("antigravity", Value::Null);
    fixture["scenario"]["steps"][0]["json"]["provider"] = json!("antigravity");
    fixture["scenario"]["steps"][0]["json"]["headless"] = json!(true);
    let facts = FixtureFacts { broken_mode: true, ..FixtureFacts::of(&fixture) };
    let request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    let resolved = resolve::resolve_open(&request, &OWNER, &facts).expect("settings ilegível não impede abrir");
    assert_eq!(resolved.spec.permission_mode, None);
    assert!(resolved.warnings.iter().any(|w| w.contains("modo padrão do Claude")));
}

/// Sem escolha, o OpenCode abre como o Claude da máquina, também para o convidado; o marcado abre no modo que pergunta e só no chat.
#[test]
fn opencode_opens_in_the_machine_default_and_the_marked_guest_with_the_mode_that_asks() {
    let open = |caller: &resolve::OpenCaller, extra: Value| resolve_as("create_claude_terminal_default", caller, |body| {
        body["provider"] = json!("opencode");
        for (key, value) in extra.as_object().unwrap() { body[key] = value.clone(); }
    }, |f| f);
    let spec = open(&OWNER, json!({"model": "openai/gpt-x", "effort": "high", "headless": false})).unwrap().spec;
    assert_eq!((spec.provider, spec.surface, spec.account.clone()), (AgentProvider::OpenCode, Surface::Terminal, Account::Default));
    assert_eq!(choice(&spec), (Some("openai/gpt-x"), Some("high"), Some(PermissionMode::BypassPermissions)));
    assert_eq!(open(&OWNER, json!({"permission_mode": "plan"})).unwrap().spec.permission_mode, Some(PermissionMode::Plan));
    assert!(open(&OWNER, json!({"permission_mode": "dontAsk"})).is_err(), "modo que o OpenCode não tem");
    // Sem o provedor, ou só com o esforço, a conversa abriria no modelo padrão sem avisar.
    for choice in [json!({"model": "sonnet"}), json!({"model": "fake/"}), json!({"effort": "high"})] {
        assert_eq!(open(&OWNER, choice.clone()).err().map(|e| e.code), Some(Some("opencode_model_invalid")), "{choice}");
    }
    // Nome que o provedor ou a pessoa deu, fora do que a linha de comando dos outros agentes aceita.
    for (model, effort) in [("fake/x", "high"), ("vertex/claude-x@20250514", "high-fast"), ("fake/x", "16k")] {
        assert!(open(&OWNER, json!({"model": model, "effort": effort})).is_ok(), "{model} {effort}");
    }
    let guest = |asks_approval| resolve::OpenCaller::Guest { root: "<ROOT>/work".into(), asks_approval };
    assert_eq!(open(&guest(false), json!({})).unwrap().spec.permission_mode, Some(PermissionMode::BypassPermissions));
    let marked = open(&guest(true), json!({"headless": false})).unwrap().spec;
    assert_eq!((marked.permission_mode, marked.surface), (Some(PermissionMode::Manual), Surface::Headless));
}

/// O padrão do Claude da máquina vale só na conversa nova; o pedido e o padrão salvo do OpenCode vencem, e a retomada sem
/// escolha continua nas regras do próprio OpenCode.
#[test]
fn opencode_without_a_choice_follows_the_claude_default_mode_only_in_a_new_conversation() {
    let settings = "<ROOT>/home/.claude/settings.json";
    let scene = |claude: Option<&str>, saved: Value| {
        let mut fixture = with_saved_default("opencode", saved);
        let body = fixture["scenario"]["steps"][0]["json"].as_object_mut().unwrap();
        body.remove("creator");
        body.insert("provider".into(), json!("opencode"));
        let files = fixture["scenario"]["state"]["files"].as_object_mut().unwrap();
        files.remove(settings);
        if let Some(mode) = claude { files.insert(settings.into(), json!({"permissions": {"defaultMode": mode}})); }
        fixture
    };
    for (claude, expected) in [(None, Some(PermissionMode::BypassPermissions)), (Some("acceptEdits"), Some(PermissionMode::AcceptEdits)),
        (Some("plan"), Some(PermissionMode::Plan)), (Some("default"), None), (Some("auto"), None)] {
        assert_eq!(resolve_fixture(&scene(claude, Value::Null)).unwrap().spec.permission_mode, expected, "{claude:?}");
    }
    let mut saved = scene(None, json!({"model": "", "effort": "", "permission": "manual"}));
    for inherit in [json!(null), json!(true)] {
        saved["scenario"]["steps"][0]["json"]["inherit"] = inherit.clone();
        assert_eq!(resolve_fixture(&saved).unwrap().spec.permission_mode, Some(PermissionMode::Manual), "o padrão salvo vence (inherit={inherit})");
    }
    saved["scenario"]["steps"][0]["json"]["permission_mode"] = json!("acceptEdits");
    assert_eq!(resolve_fixture(&saved).unwrap().spec.permission_mode, Some(PermissionMode::AcceptEdits), "o pedido vence");

    let fixture = scene(None, Value::Null);
    let mut request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    let broken = FixtureFacts { broken_mode: true, ..FixtureFacts::of(&fixture) };
    let resolved = resolve::resolve_open(&request, &OWNER, &broken).expect("settings ilegível não impede abrir");
    assert_eq!(resolved.spec.permission_mode, None);
    assert!(resolved.warnings.iter().any(|w| w.contains("o OpenCode abre no padrão dele")), "{:?}", resolved.warnings);
    request.resume_existing = true;
    assert_eq!(resolve::resolve_open(&request, &OWNER, &FixtureFacts::of(&fixture)).unwrap().spec.permission_mode, None, "a retomada fica como estava");
}

/// A filha OpenCode nunca nasce mais solta que a criadora, e o convidado não abre mais solto que o padrão salvo do dono.
#[test]
fn opencode_never_opens_looser_than_the_creator_or_the_owner_default() {
    let sidecar = "<ROOT>/home/.hangar/claude-headless/mae.json";
    for (creator, expected) in [("bypassPermissions", PermissionMode::BypassPermissions), ("acceptEdits", PermissionMode::AcceptEdits),
        ("manual", PermissionMode::Manual), ("auto", PermissionMode::Manual), ("dontAsk", PermissionMode::Manual)] {
        let mut fixture = with_saved_default("opencode", Value::Null);
        fixture["scenario"]["steps"][0]["json"]["provider"] = json!("opencode");
        fixture["scenario"]["state"]["files"][sidecar]["permission_mode"] = json!(creator);
        fixture["scenario"]["state"]["files"]["<ROOT>/home/.claude/settings.json"] = json!({"permissions": {"defaultMode": "bypassPermissions"}});
        assert_eq!(resolve_fixture(&fixture).unwrap().spec.permission_mode, Some(expected), "{creator}");
    }
    let mut fixture = with_saved_default("opencode", json!({"model": "", "effort": "", "permission": "manual"}));
    let body = fixture["scenario"]["steps"][0]["json"].as_object_mut().unwrap();
    body.remove("creator");
    body.insert("provider".into(), json!("opencode"));
    let guest = resolve::OpenCaller::Guest { root: "<ROOT>/work".into(), asks_approval: false };
    let request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    assert_eq!(resolve::resolve_open(&request, &guest, &FixtureFacts::of(&fixture)).unwrap().spec.permission_mode, Some(PermissionMode::Manual));
}

/// O `agy` com terminal só lê `~/.gemini`: a conta adicional abre só sem terminal, e escolhê-la sem dizer a
/// superfície já abre sem terminal. A padrão (sem pasta) abre nas duas.
#[test]
fn antigravity_opens_an_additional_account_only_without_a_terminal() {
    let mut fixture = with_saved_default("antigravity", Value::Null);
    fixture["scenario"]["steps"][0]["json"]["provider"] = json!("antigravity");
    for headless in [false, true] {
        fixture["scenario"]["steps"][0]["json"]["headless"] = json!(headless);
        assert!(resolve_fixture(&fixture).is_ok(), "a conta padrão abre (headless={headless})");
    }
    let home = tempfile::tempdir().unwrap();
    let account = home.path().join(".antigravity-trabalho");
    std::fs::create_dir_all(&account).unwrap();
    std::fs::write(account.join(hangar_antigravity::paths::MARKER), "").unwrap();
    fixture["scenario"]["steps"][0]["json"]["config_dir"] = json!(account);
    fixture["scenario"]["steps"][0]["json"]["headless"] = json!(false);
    let error = resolve_fixture(&fixture).unwrap_err();
    assert_eq!((error.status, error.code), (409, Some("erro_conta_antigravity_adicional")));
    for headless in [json!(true), Value::Null] {
        fixture["scenario"]["steps"][0]["json"]["headless"] = headless.clone();
        let resolved = resolve_fixture(&fixture).unwrap_or_else(|e| panic!("headless={headless}: {e:?}"));
        assert_eq!(resolved.spec.surface, Surface::Headless, "headless={headless}");
    }
}

/// `inherit: true` é a sessão pedindo para a filha nascer no modo dela.
#[test]
fn inherit_true_takes_the_creator_permission_over_the_saved_default() {
    let mut fixture = with_saved_default("claude", json!({"model": "opus", "effort": "high", "permission": "bypassPermissions"}));
    fixture["scenario"]["steps"][0]["json"]["inherit"] = json!(true);
    assert_eq!(choice(&resolve_fixture(&fixture).unwrap().spec), (Some("opus"), Some("high"), Some(PermissionMode::AcceptEdits)));
}

/// `inherit: true` sem modo da criadora (fora de uma sessão) cai no salvo, não no da conta.
#[test]
fn inherit_true_without_a_creator_mode_falls_back_to_the_saved_one() {
    let mut fixture = with_saved_default("claude", json!({"model": "", "effort": "", "permission": "bypassPermissions"}));
    let body = fixture["scenario"]["steps"][0]["json"].as_object_mut().unwrap();
    body.remove("creator");
    body.insert("inherit".into(), json!(true));
    fixture["scenario"]["state"]["files"]["<ROOT>/home/.claude/settings.json"] = json!({"permissions": {"defaultMode": "default"}});
    assert_eq!(resolve_fixture(&fixture).unwrap().spec.permission_mode, Some(PermissionMode::BypassPermissions));
}

/// Modelo ou esforço salvos que o provedor não aceita mais não travam a abertura: ela segue sem eles e avisa.
#[test]
fn a_stale_saved_choice_opens_without_it_and_warns() {
    let fixture = with_saved_default("claude", json!({"model": "opus", "effort": "ultra", "permission": "bypassPermissions"}));
    let resolved = resolve_fixture(&fixture).unwrap();
    assert_eq!(choice(&resolved.spec), (None, None, Some(PermissionMode::BypassPermissions)));
    assert!(resolved.warnings.iter().any(|w| w.contains("padrão salvo")), "{:?}", resolved.warnings);
}

/// O que o pedido diz vence o padrão salvo; campo vazio no padrão não preenche nada.
#[test]
fn the_request_and_empty_saved_fields_keep_their_meaning() {
    let mut fixture = with_saved_default("claude", json!({"model": "opus", "effort": "high", "permission": "bypassPermissions"}));
    let body = &mut fixture["scenario"]["steps"][0]["json"];
    body["model"] = json!("sonnet");
    body["permission_mode"] = json!("manual");
    assert_eq!(choice(&resolve_fixture(&fixture).unwrap().spec), (Some("sonnet"), Some("high"), Some(PermissionMode::Manual)));
    let empty = with_saved_default("claude", json!({"model": "", "effort": "", "permission": ""}));
    assert_eq!(choice(&resolve_fixture(&empty).unwrap().spec), (None, None, Some(PermissionMode::AcceptEdits)));
}

/// Codex com terminal recusa modo pedido, mas o salvo é padrão, não pedido: vale sem erro.
#[test]
fn a_codex_terminal_session_takes_the_saved_mode() {
    for headless in [false, true] {
        let mut fixture = with_saved_default("codex", json!({"model": "", "effort": "", "permission": "Ask for approval"}));
        fixture["scenario"]["steps"][0]["json"]["provider"] = json!("codex");
        fixture["scenario"]["steps"][0]["json"]["headless"] = json!(headless);
        let resolved = resolve_fixture(&fixture).unwrap_or_else(|e| panic!("headless={headless}: {e}"));
        assert_eq!(resolved.spec.permission_mode, Some(PermissionMode::AskForApproval), "headless={headless}");
    }
}

/// O padrão salvo é do dono: o convidado abre no modo da conta.
#[test]
fn a_guest_never_takes_the_owner_saved_default() {
    let fixture = with_saved_default("claude", json!({"model": "opus", "effort": "high", "permission": "bypassPermissions"}));
    let mut facts = FixtureFacts::of(&fixture);
    facts.files.insert("<ROOT>/home/.claude/settings.json".into(), json!({"permissions": {"defaultMode": "default"}}));
    let request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    let spec = resolve::resolve_open(&request, &resolve::OpenCaller::Guest { root: "<ROOT>/work".into(), asks_approval: false }, &facts).unwrap().spec;
    assert_eq!(choice(&spec), (None, None, Some(PermissionMode::Manual)));
}

/// Padrão ilegível não some calado: a abertura avisa e segue como sem padrão.
#[test]
fn an_unreadable_saved_default_warns_and_falls_back() {
    let mut fixture = with_saved_default("claude", Value::Null);
    fixture["scenario"]["state"]["files"]["<ROOT>/home/.hangar/session-defaults.json"] = json!("{quebrado");
    let resolved = resolve_fixture(&fixture).unwrap();
    assert_eq!(choice(&resolved.spec), (None, None, Some(PermissionMode::AcceptEdits)));
    assert!(resolved.warnings.iter().any(|w| w.contains("padrão salvo")), "{:?}", resolved.warnings);
}

fn resolve_as(name: &str, caller: &resolve::OpenCaller, patch: impl FnOnce(&mut Value), facts: impl FnOnce(FixtureFacts) -> FixtureFacts)
    -> Result<resolve::Resolved, OpenError> {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == name).unwrap();
    patch(&mut fixture["scenario"]["steps"][0]["json"]);
    let request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    resolve::resolve_open(&request, caller, &facts(FixtureFacts::of(&fixture)))
}

/// O convidado só abre dentro da pasta dele, não herda de sessão do dono, não usa
/// plugins do dono, fica na conta Codex padrão e não muda o provedor lembrado.
#[test]
fn a_guest_opens_only_inside_its_folder_and_without_the_owner_choices() {
    let guest = resolve::OpenCaller::Guest { root: "<ROOT>/work".into(), asks_approval: false };
    let code = |r: Result<resolve::Resolved, OpenError>| r.err().map(|e| (e.status, e.code, e.msg));
    let outside = resolve::OpenCaller::Guest { root: "<ROOT>/outra".into(), asks_approval: false };
    assert_eq!(code(resolve_as("create_claude_terminal_default", &outside, |_| {}, |f| f)),
        Some((403, Some("erro_fora_da_pasta"), "o convidado só abre sessão dentro da pasta dele".into())));
    assert_eq!(code(resolve_as("create_claude_customizations", &guest, |_| {}, |f| f)),
        Some((403, Some("claude_customizations_owner_only"), "a seleção de plugins pertence ao dono".into())));
    let alone = resolve_as("create_inherit_from_headless_creator", &guest, |_| {}, |f| f).unwrap();
    assert_eq!((alone.spec.account, alone.spec.account_source, alone.warnings.len()), (Account::Default, AccountSource::Default, 0));
    assert_eq!(alone.spec.permission_mode, Some(PermissionMode::BypassPermissions), "modo da conta, não o da criadora");
    let marked = resolve::OpenCaller::Guest { root: "<ROOT>/work".into(), asks_approval: true };
    let asks = resolve_as("create_inherit_from_headless_creator", &marked, |_| {}, |f| f).unwrap();
    assert_eq!(asks.spec.permission_mode, Some(PermissionMode::Manual), "o marcado fica no modo que pergunta");
    let connected = |mut f: FixtureFacts| { f.connected = vec![resolve::CodexLogin { id: "trabalho".into(), is_default: false }]; f };
    let codex = resolve_as("create_codex_terminal_default", &guest, |_| {}, connected).unwrap();
    assert_eq!((codex.spec.account, codex.warnings.len()), (Account::Codex { account_id: "default".into() }, 0));
    assert!(!resolve_as("create_remember_provider", &guest, |_| {}, |f| f).unwrap().remember_provider);
    assert!(resolve_as("create_remember_provider", &OWNER, |_| {}, |f| f).unwrap().remember_provider);
}

/// Troca de agente em curso no nome: recusa com o código dela (S-35c), não `erro_criacao_sessao`.
#[test]
fn a_transfer_in_progress_refuses_with_its_own_code() {
    let busy = resolve_as("create_claude_terminal_default", &OWNER, |_| {}, |mut f| { f.busy = true; f });
    assert_eq!(busy.err().map(|e| (e.status, e.code)), Some((409, Some("session_transfer_busy"))));
}

/// Os fatos de verdade: índice de transferências do Python e caminho real (link para fora da pasta).
#[cfg(unix)]
#[test]
fn local_facts_read_transfers_and_real_paths() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("work/proj")).unwrap();
    let body = |cwd: &std::path::Path| json!({"name": "s1", "cwd": cwd, "provider": "claude", "headless": false}).to_string();
    let open = |cwd: &std::path::Path, caller: &resolve::OpenCaller| {
        let request = SessionOpenRequest::parse(body(cwd).as_bytes()).unwrap();
        resolve::resolve_open(&request, caller, &local_facts(&home, &runtime)).err().map(|e| (e.status, e.code))
    };
    let base = home.join(".hangar/conversation-transfers");
    std::fs::create_dir_all(base.join("indexes")).unwrap();
    let digest: String = ring::digest::digest(&ring::digest::SHA256, b"s1").as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let id = "4b7c4a1e-0000-4000-8000-000000000001";
    std::fs::write(base.join(format!("indexes/session-{digest}.json")), json!([id]).to_string()).unwrap();
    std::fs::write(base.join(format!("{id}.json")), json!({"id": id, "name": "s1", "phase": "imported"}).to_string()).unwrap();
    assert_eq!(open(&home.join("work/proj"), &OWNER), Some((409, Some("session_transfer_busy"))));
    std::fs::write(base.join(format!("{id}.json")), json!({"id": id, "name": "s1", "phase": "complete"}).to_string()).unwrap();
    assert_eq!(open(&home.join("work/proj"), &OWNER), None);
    // O link dentro da pasta do convidado aponta para fora dela: o caminho real decide.
    std::fs::create_dir_all(home.join("guest")).unwrap();
    std::os::unix::fs::symlink(home.join("work"), home.join("guest/fora")).unwrap();
    let guest = resolve::OpenCaller::Guest { root: home.join("guest"), asks_approval: false };
    assert_eq!(open(&home.join("guest/fora/proj"), &guest), Some((403, Some("erro_fora_da_pasta"))));
}

#[test]
fn fast_recognizes_cliproxy_client_keys_in_both_config_formats() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    for dir in ["work", ".claude", ".cli-proxy-api"] { std::fs::create_dir_all(home.join(dir)).unwrap(); }
    std::fs::write(home.join(".claude/engines.json"),
        json!({"gpt": {"base_url": "http://127.0.0.1:8317/v1", "api_key": "k", "model": "gpt-6.1-sol"}}).to_string()).unwrap();
    let body = json!({"name": "s1", "cwd": home.join("work"), "provider": "claude", "headless": false,
        "engine": "gpt", "model": "gpt-6.1-sol", "service_tier": "priority"});
    let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
    let facts = local_facts(&home, &runtime);
    for (config, accepted) in [
        ("access:\n  api-keys:\n    - k\n", true),
        ("access:\n  api-keys:\n    - k\napi-keys:\n  codex: []\n", true),
        ("api-keys:\n  - k\n", true),
        // O campo v8 presente vence o legado mesmo vazio (regra do proxy): sem chave de cliente, sem Fast.
        ("access:\n  api-keys: []\napi-keys:\n  - k\n", false),
        ("access:\n  api-keys:\n    - ' '\n", false),
    ] {
        std::fs::write(home.join(".cli-proxy-api/config.yaml"), config).unwrap();
        let resolved = resolve::resolve_open(&request, &OWNER, &facts);
        if accepted {
            let spec = resolved.unwrap_or_else(|e| panic!("{config}: {e}")).spec;
            assert_eq!(spec.service_tier, Some(ServiceTier::Priority), "{config}");
        } else {
            assert_eq!(resolved.err().map(|e| (e.status, e.code)), Some((400, Some("erro_criacao_sessao"))), "{config}");
        }
    }
    // Fast aceito, Ultra Fast não: sem conta fixa Pro e sem a regra no config, o pedido iria a qualquer conta.
    std::fs::write(home.join(".cli-proxy-api/config.yaml"), "access:\n  api-keys:\n    - k\n").unwrap();
    let ultra = SessionOpenRequest::parse(json!({"name": "s2", "cwd": home.join("work"), "provider": "claude", "headless": false,
        "engine": "gpt", "model": "gpt-6.1-sol", "service_tier": "ultrafast"}).to_string().as_bytes()).unwrap();
    assert_eq!(resolve::resolve_open(&ultra, &OWNER, &facts).err().map(|e| (e.status, e.code)), Some((400, Some("erro_criacao_sessao"))));
    // `fast: false` no motor tira o Fast também na criação, como no seletor.
    std::fs::write(home.join(".claude/engines.json"),
        json!({"gpt": {"base_url": "http://127.0.0.1:8317/v1", "api_key": "k", "model": "gpt-6.1-sol", "fast": false}}).to_string()).unwrap();
    assert_eq!(resolve::resolve_open(&request, &OWNER, &facts).err().map(|e| (e.status, e.code)), Some((400, Some("erro_criacao_sessao"))));
    // Velocidade normal não depende do Fast: o motor sem Fast continua abrindo nela.
    let normal = SessionOpenRequest::parse(json!({"name": "s3", "cwd": home.join("work"), "provider": "claude", "headless": false,
        "engine": "gpt", "model": "gpt-6.1-sol", "service_tier": "default"}).to_string().as_bytes()).unwrap();
    let spec = resolve::resolve_open(&normal, &OWNER, &facts).unwrap().spec;
    assert_eq!(spec.service_tier, None, "Normal num motor sem Fast não vira `service_tier` no provedor");
}

/// Só o corpo encaminhado por outra máquina nasce do remoto: o pedido direto com o id daqui (`machine`) é uma abertura comum.
#[test]
fn only_the_forwarded_body_opens_a_fresh_worktree() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    for dir in ["work", ".claude"] { std::fs::create_dir_all(home.join(dir)).unwrap(); }
    let facts = local_facts(&home, &runtime);
    let fresh = |extra: Value| {
        let mut body = json!({"name": "s1", "cwd": home.join("work"), "provider": "claude", "headless": false, "branch": "feat"});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
        resolve::resolve_open(&request, &OWNER, &facts).unwrap().spec.worktree.unwrap().fresh
    };
    assert!(!fresh(json!({})));
    assert!(!fresh(json!({"machine": "pc"})), "id desta máquina: Step::Here, sem o 409 placement_branch_busy");
    assert!(fresh(json!({"machine": "pc", "placed": true})));
}

/// Sessão que já existe e perdeu o suporte volta mais devagar em vez de não voltar: Ultra Fast em Fast, Fast na normal.
#[test]
fn a_saved_speed_without_support_falls_back_on_relaunch() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    for dir in ["work", ".claude", ".cli-proxy-api"] { std::fs::create_dir_all(home.join(dir)).unwrap(); }
    std::fs::write(home.join(".cli-proxy-api/config.yaml"), "access:\n  api-keys:\n    - k\n").unwrap();
    let engines = |fast: bool| std::fs::write(home.join(".claude/engines.json"),
        json!({"gpt": {"base_url": "http://127.0.0.1:8317/v1", "api_key": "k", "model": "gpt-6.1-sol", "fast": fast}}).to_string()).unwrap();
    engines(true);
    let request = SessionOpenRequest::parse(json!({"name": "s1", "cwd": home.join("work"), "provider": "claude", "headless": false,
        "engine": "gpt", "model": "gpt-6.1-sol", "service_tier": "priority"}).to_string().as_bytes()).unwrap();
    let facts = local_facts(&home, &runtime);
    let mut spec = resolve::resolve_open(&request, &OWNER, &facts).unwrap().spec;
    assert_eq!(claude::relaunch_tier(&spec, &facts), Some(ServiceTier::Priority));
    spec.service_tier = Some(ServiceTier::Ultrafast);
    assert_eq!(claude::relaunch_tier(&spec, &facts), Some(ServiceTier::Priority), "sem conta Pro fixa o Ultra Fast cai em Fast");
    engines(false);
    assert_eq!(claude::relaunch_tier(&spec, &facts), None, "motor sem Fast: a sessão volta na velocidade normal");

    // A velocidade que caiu fica gravada no registro da mesma vida da sessão.
    let sidecars = home.join("sidecars");
    std::fs::create_dir_all(&sidecars).unwrap();
    std::fs::write(crate::runtime::codex_sidecar::path(&sidecars, "s1"),
        json!({"name": "s1", "key": spec.key, "service_tier": "ultrafast"}).to_string()).unwrap();
    crate::runtime::claude_launch::persist_relaunch_tier(&mut spec, &facts, &sidecars, "s1");
    assert_eq!(spec.service_tier, None);
    let stored: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        crate::runtime::codex_sidecar::path(&sidecars, "s1")).unwrap()).unwrap();
    assert!(stored["service_tier"].is_null());
}

/// `model: ""` com Fast cai no modelo do motor como o `or` do Python: o Fast passa, e quem recusa é
/// a regra do modelo, com o código e o texto de lá.
#[test]
fn an_empty_model_with_fast_falls_back_to_the_engine_model() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("work")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".cli-proxy-api")).unwrap();
    std::fs::write(home.join(".cli-proxy-api/config.yaml"), "port: 8317\napi-keys:\n  - k\n").unwrap();
    std::fs::write(home.join(".claude/engines.json"),
        json!({"gpt": {"base_url": "http://127.0.0.1:8317/v1", "api_key": "k", "model": "gpt-5.5"}}).to_string()).unwrap();
    let body = json!({"name": "s1", "cwd": home.join("work"), "provider": "claude", "headless": false, "engine": "gpt",
        "model": "", "service_tier": "priority"});
    let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
    let error = resolve::resolve_open(&request, &OWNER, &local_facts(&home, &runtime)).err();
    assert_eq!(error.map(|e| (e.status, e.code, e.msg)),
        Some((400, None, "model: use letras, números e . _ : / - ~ [ ] (até 128 caracteres, sem começar com -)".into())));
}

/// `_session_provider_catalog` + `choose_provider` (api.py, session_defaults.py): desconectado só
/// quando todo login lido diz que não; ilegível não conta para nenhum lado.
#[test]
fn the_provider_catalog_marks_disconnected_like_python() {
    use AgentProvider::{Claude, Codex, Pi};
    let all = AgentProvider::ALL.to_vec();
    let states = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let c = hangar_session_open_policy::provider_catalog(all.clone(), &[Some(false), Some(false)], false, &states(&["disconnected"]), None);
    assert_eq!((c.connected, c.disconnected), (vec![], vec![Claude, Codex]));
    let c = hangar_session_open_policy::provider_catalog(all.clone(), &[Some(false), None], false, &states(&["disconnected", "unavailable"]), None);
    assert_eq!((c.connected, c.disconnected), (vec![], vec![]));
    let c = hangar_session_open_policy::provider_catalog(all.clone(), &[Some(false)], true, &[], None);
    assert_eq!((c.connected, c.disconnected), (vec![Claude], vec![]), "motor configurado conta como Claude conectado");
    let c = hangar_session_open_policy::provider_catalog(vec![Pi], &[Some(false)], false, &states(&["disconnected"]), None);
    assert_eq!((c.connected, c.disconnected), (vec![], vec![]), "só o disponível é lido");
    // O lembrado desconectado perde para o conectado.
    let c = hangar_session_open_policy::provider_catalog(all, &[Some(false)], false, &states(&["connected"]), Some("claude".into()));
    assert_eq!(resolve::choose_provider(&c), Codex);
}

/// O agente da tarefa sem escolha: nunca um que cobre por chave.
#[test]
fn the_task_agent_never_charges_by_key() {
    use AgentProvider::{Claude, Codex, Kimi, OpenCode, Pi};
    use hangar_session_open_policy::{Login::{ApiKey, SignedOut, Subscription, Unknown}, charged_by_key, task_provider};
    let all = AgentProvider::ALL;
    assert_eq!(task_provider(&all, &[Subscription], &[Subscription]), Some(Claude));
    assert_eq!(task_provider(&all, &[Unknown], &[Subscription]), Some(Claude), "login ilegível não troca o agente");
    assert_eq!(task_provider(&all, &[Subscription, ApiKey], &[]), Some(Claude));
    assert_eq!(task_provider(&all, &[ApiKey, Subscription], &[]), None, "a abertura parte da conta padrão, que é por chave");
    assert_eq!(task_provider(&all, &[SignedOut], &[SignedOut, Subscription, ApiKey]), Some(Codex));
    assert_eq!(task_provider(&all, &[SignedOut], &[ApiKey, Subscription]), None);
    assert_eq!(task_provider(&all, &[ApiKey], &[Subscription]), Some(Codex));
    assert_eq!(task_provider(&all, &[SignedOut], &[ApiKey]), None);
    assert_eq!(task_provider(&[Pi, OpenCode], &[], &[]), None);
    assert_eq!(task_provider(&[], &[], &[]), None);
    assert_eq!(task_provider(&[Pi, Kimi], &[], &[]), Some(Kimi), "máquina sem Claude nem Codex");
    assert_eq!(task_provider(&[Claude, Kimi], &[SignedOut], &[]), None);
    assert!(charged_by_key(&[Unknown]) && charged_by_key(&[SignedOut, ApiKey, Subscription]), "na dúvida, pergunta");
    assert!(!charged_by_key(&[Subscription, ApiKey]) && !charged_by_key(&[SignedOut]));
}

/// Criadora sem terminal sem modo no sidecar: vale o do transcript dela (api.py `_creator_permission_mode`).
#[test]
fn a_headless_creator_without_a_mode_falls_back_to_its_transcript() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let work = home.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let sid = "11111111-1111-4111-8111-111111111111";
    let sidecar = json!({"name": "mae", "provider": "claude", "headless": true, "key": "a".repeat(32), "cwd": work,
        "session_id": sid, "config_dir": null, "permission_mode": null, "previous_non_plan": null});
    std::fs::create_dir_all(home.join(".hangar/claude-headless")).unwrap();
    std::fs::write(home.join(".hangar/claude-headless/mae.json"), sidecar.to_string()).unwrap();
    let projects = home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(&work.to_string_lossy()));
    std::fs::create_dir_all(&projects).unwrap();
    std::fs::write(projects.join(format!("{sid}.jsonl")), "{\"permissionMode\":\"acceptEdits\"}\n{\"permissionMode\":\"plan\"}\n").unwrap();
    let body = json!({"name": "filha", "cwd": work, "provider": "claude", "creator": "mae", "headless": false});
    let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
    let resolved = resolve::resolve_open(&request, &OWNER, &local_facts(&home, &runtime)).unwrap();
    assert_eq!((resolved.spec.permission_mode, resolved.warnings.len()), (Some(PermissionMode::AcceptEdits), 0), "{:?}", resolved.warnings);
}

/// Sem o servidor, o nome automático pula o nome da pasta que ainda tem grupo, `then` ou fila da sessão
/// antiga (ninguém os limparia); com o servidor, o nome segue o da pasta e a abertura limpa.
#[test]
fn the_folder_name_skips_leftovers_only_without_the_server() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("work/sobra-antiga")).unwrap();
    std::fs::create_dir_all(home.join(".claude/.hangar-pair")).unwrap();
    std::fs::write(home.join(".claude/.hangar-pair/sobra-antiga.json"), "{}").unwrap();
    let body = json!({"cwd": home.join("work/sobra-antiga"), "provider": "claude", "headless": false});
    let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
    let name = |facts: &facts::LocalFacts| resolve::resolve_open(&request, &OWNER, facts).unwrap().spec.name;
    assert_eq!(name(&local_facts(&home, &runtime).without_server()), "sobra-antiga-2");
    assert_eq!(name(&local_facts(&home, &runtime)), "sobra-antiga");
}

/// Pasta de estado que não se lê não prende o nome automático num laço: a abertura recusa com o código.
#[test]
fn an_unreadable_leftover_refuses_instead_of_looping() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("work/sobra-ilegivel")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/.hangar-pair"), "não é pasta").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = test_runtime();
        let body = json!({"cwd": home.join("work/sobra-ilegivel"), "provider": "claude", "headless": false});
        let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
        let result = resolve::resolve_open(&request, &OWNER, &local_facts(&home, &runtime).without_server());
        let _ = tx.send(result.err().map(|e| (e.status, e.code)));
    });
    let answer = rx.recv_timeout(std::time::Duration::from_secs(20)).expect("o nome automático ficou em laço");
    assert_eq!(answer, Some((409, Some("session_open_name_needs_server"))));
}

/// Não dar para listar as contas Codex é erro visível, não "nenhuma conta".
#[test]
fn unlisted_codex_accounts_refuse_instead_of_counting_as_none() {
    let runtime = test_runtime();
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let body = json!({"name": "cx", "cwd": dir.path().join("work"), "provider": "codex", "headless": false});
    let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
    let result = resolve::resolve_open(&request, &OWNER, &local_facts(&dir.path().join("sem-casa"), &runtime));
    assert_eq!(result.err().map(|e| (e.status, e.code)), Some((503, Some("account_storage_unavailable"))));
}

/// Janela do motor como o Python: `context_length` (ou `context_window`) do catálogo do provedor,
/// 1M para `gpt-…[1m]`; catálogo fora do ar abre sem a janela, marcada desconhecida.
#[test]
fn the_engine_window_comes_from_the_provider_catalog() {
    let runtime = test_runtime();
    let catalog = json!({"data": [{"id": "gpt-5.5", "context_length": 400000}, {"id": "k3", "context_window": 262144}, {"id": "sem"}]});
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = axum::Router::new().route("/v1/models", axum::routing::get(move || async move {
        ([(axum::http::header::CONTENT_TYPE, "application/json")], catalog.to_string())
    }));
    runtime.spawn(async move { axum::serve(listener, app).await.unwrap() });
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("work")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/engines.json"), json!({
        "e": {"base_url": format!("http://127.0.0.1:{port}/v1"), "api_key": "chave", "model": "k3"},
        "fora": {"base_url": "http://127.0.0.1:9", "api_key": "chave", "model": "k3"}}).to_string()).unwrap();
    let open = |engine: &str, model: &str| {
        let body = json!({"name": "s1", "cwd": home.join("work"), "provider": "claude", "headless": false, "engine": engine, "model": model});
        let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
        resolve::resolve_open(&request, &OWNER, &local_facts(&home, &runtime))
            .map(|r| match r.spec.account {
                Account::Engine { context_window, context_window_unknown, .. } => (context_window, context_window_unknown),
                other => panic!("{other:?}"),
            })
            .map_err(|e| (e.status, e.code))
    };
    assert_eq!(open("e", "k3"), Ok((Some(262144), false)));
    assert_eq!(open("e", "gpt-5.5[1m]"), Ok((Some(1_000_000), false)));
    assert_eq!(open("e", "gpt-5.5"), Ok((Some(400000), false)));
    assert_eq!(open("e", "sem"), Ok((None, false)), "o catálogo não traz o número");
    assert_eq!(open("e", "nao-existe"), Ok((None, false)), "o catálogo não traz o modelo");
    assert_eq!(open("fora", "k3"), Ok((None, true)), "provedor fora: abre, janela desconhecida");
}

/// A janela desconhecida é lida de novo a cada reabertura e só sai de desconhecida quando o
/// catálogo responde.
#[test]
fn an_unknown_engine_window_is_read_again_on_reopen() {
    let (_, fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_default").unwrap();
    for (window, expected) in [(Err(()), (None, true)), (Ok(Some(262144)), (Some(262144), false)), (Ok(None), (None, false))] {
        let facts = FixtureFacts { window, ..FixtureFacts::of(&fixture) };
        let mut spec = SessionSpec { model: Some("k3".into()), account: Account::Engine { name: "e".into(), account: None,
            config_dir: None, context_window: None, binding: None, context_window_unknown: true }, ..fixture_spec("create_claude_terminal_default") };
        spec.refresh_engine_window(&facts);
        let Account::Engine { context_window, context_window_unknown, .. } = spec.account else { unreachable!() };
        assert_eq!((context_window, context_window_unknown), expected);
    }
}

/// No Claude sem terminal: a subida relê a janela que ficou desconhecida na criação e a grava no
/// sidecar, para a sessão de motor não subir sem `--context` para sempre.
#[test]
fn a_headless_launch_reads_the_unknown_engine_window_and_records_it() {
    let (_, fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_default").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let key = "d".repeat(32);
    std::fs::write(dir.path().join("s1.json"), json!({"name": "s1", "key": key, "context_window": null}).to_string()).unwrap();
    let mut spec = SessionSpec { key: key.clone(), name: "s1".into(), model: Some("k3".into()), account: Account::Engine { name: "e".into(),
        account: None, config_dir: None, context_window: None, binding: None, context_window_unknown: true }, ..fixture_spec("create_claude_terminal_default") };
    let facts = FixtureFacts { window: Ok(Some(262144)), ..FixtureFacts::of(&fixture) };
    crate::runtime::claude_launch::refresh_window(&mut spec, &facts, dir.path(), "s1");
    assert!(matches!(spec.account, Account::Engine { context_window: Some(262144), context_window_unknown: false, .. }));
    let meta: Value = serde_json::from_slice(&std::fs::read(dir.path().join("s1.json")).unwrap()).unwrap();
    assert_eq!(meta["context_window"], 262144);
}

/// Herdar a conta Codex padrão desconectada é como não pedir conta: a conectada entra no lugar.
#[test]
fn an_inherited_default_codex_account_still_moves_to_the_connected_one() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_inherit_from_codex_creator").unwrap();
    fixture["scenario"]["steps"][0]["json"]["provider"] = json!("codex");
    let request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    let facts = FixtureFacts { connected: vec![resolve::CodexLogin { id: "trabalho".into(), is_default: false }], ..FixtureFacts::of(&fixture) };
    let resolved = resolve::resolve_open(&request, &OWNER, &facts).unwrap();
    assert_eq!(resolved.spec.account, Account::Codex { account_id: "trabalho".into() });
    assert_eq!(resolved.warnings, ["A conta Codex padrão não está conectada; a sessão usa a conta trabalho."]);
}

/// Para o Codex: a criadora Codex passa a conta Codex dela.
#[test]
fn a_codex_creator_passes_its_codex_account_to_a_codex_session() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_inherit_from_codex_creator").unwrap();
    fixture["scenario"]["state"]["files"]["<ROOT>/home/.hangar/codex-sessions/mae-codex.json"]["codex_account"] = json!("trabalho");
    fixture["scenario"]["steps"][0]["json"]["provider"] = json!("codex");
    let error = resolve_fixture(&fixture).unwrap_err();
    // A conta herdada é resolvida como a pedida: a do cenário não existe.
    assert_eq!((error.status, error.code, error.params), (404, Some("codex_account_not_found"), json!({"account_id": "trabalho"})));
}

/// `names.sanitize_session_name`, executado (`python3 -c 'from app.names import …'`): NFKD e o que
/// sobra fora do ASCII some.
#[test]
fn session_names_fold_like_python() {
    let python = [("Łódź-ńś ž", "odz-ns-z"), ("Área de trabalho", "Area-de-trabalho"), ("São Paulo/ação", "Sao-Paulo-acao"),
        ("会话", ""), ("ﬁle①", "file1"), ("  -x- ", "x"), ("Ǆemal", "DZemal"), ("a\u{301}b", "ab")];
    for (raw, expected) in python {
        assert_eq!(crate::list::discover_other::sanitize_session_name(raw), expected, "{raw:?}");
    }
}

/// Nome omitido sai da pasta pela regra do `uniqueSessionName` (`packages/core/src/api.ts`):
/// sanitizada, `sessao` se vazia, `-2`/`-3` contra as sessões que existem.
#[test]
fn an_omitted_name_comes_from_the_folder_like_the_screens() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_default").unwrap();
    let cases = [("<ROOT>/work/Área de trabalho", json!([]), "Area-de-trabalho"),
        ("<ROOT>/work/proj", json!([{"name": "proj"}, {"name": "proj-2"}]), "proj-3"),
        ("<ROOT>/work/会话", json!([]), "sessao")];
    for (cwd, taken, expected) in cases {
        let step = fixture["scenario"]["steps"][0]["json"].as_object_mut().unwrap();
        step.remove("name");
        step.insert("cwd".into(), json!(cwd));
        fixture["scenario"]["state"]["dirs"] = json!([cwd]);
        fixture["scenario"]["state"]["tmux_sessions"] = taken;
        assert_eq!(resolve_fixture(&fixture).map(|r| r.spec.name).ok().as_deref(), Some(expected), "{cwd}");
    }
}

/// Pasta de nome comprido abre: a base é cortada para caber o sufixo no teto do nome.
#[test]
fn a_long_folder_name_is_cut_to_fit_with_its_suffix() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_default").unwrap();
    let cwd = format!("<ROOT>/work/{}", "a".repeat(80));
    let step = fixture["scenario"]["steps"][0]["json"].as_object_mut().unwrap();
    step.remove("name");
    step.insert("cwd".into(), json!(cwd));
    fixture["scenario"]["state"]["dirs"] = json!([cwd]);
    fixture["scenario"]["state"]["tmux_sessions"] = json!([{"name": "a".repeat(64)}]);
    let expected = format!("{}-2", "a".repeat(62));
    assert_eq!(resolve_fixture(&fixture).map(|r| r.spec.name).ok(), Some(expected));
}

/// Duas aberturas na mesma pasta ao mesmo tempo: a segunda leva `-2`, não `erro_nome_em_uso`.
#[test]
fn a_name_being_opened_counts_as_taken() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_default").unwrap();
    let cwd = "<ROOT>/work/abrindo-agora";
    let step = fixture["scenario"]["steps"][0]["json"].as_object_mut().unwrap();
    step.remove("name");
    step.insert("cwd".into(), json!(cwd));
    fixture["scenario"]["state"]["dirs"] = json!([cwd]);
    let _claim = super::open::NameClaim::take(std::path::Path::new("/outra-casa"), "abrindo-agora").unwrap();
    assert_eq!(resolve_fixture(&fixture).map(|r| r.spec.name).ok().as_deref(), Some("abrindo-agora-2"));
}

/// O nome tem teto (o tmux e a reabertura do Rust recusam acima disso).
#[test]
fn names_longer_than_the_terminal_accepts_are_refused() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_default").unwrap();
    fixture["scenario"]["steps"][0]["json"]["name"] = json!("a".repeat(65));
    let error = resolve_fixture(&fixture).unwrap_err();
    assert_eq!((error.status, error.code), (409, Some("erro_criacao_sessao")));
    fixture["scenario"]["steps"][0]["json"]["name"] = json!("a".repeat(64));
    assert!(resolve_fixture(&fixture).is_ok());
}

/// Toda recusa de criação da resolução leva a causa fechada da telemetria (`events::HEALTH`).
#[test]
fn telemetry_every_creation_refusal_of_the_resolution_has_its_cause() {
    let causes = hangar_telemetry::events::HEALTH.iter().find(|h| h.code == "erro_criacao_sessao").unwrap().causes;
    let mut seen = std::collections::BTreeSet::new();
    for (name, fixture) in create_fixtures() {
        let Ok(request) = SessionOpenRequest::parse(&request_body(&fixture)) else { continue };
        let Err(error) = resolve::resolve_open(&request, &OWNER, &FixtureFacts::of(&fixture)) else { continue };
        if error.code != Some("erro_criacao_sessao") { continue; }
        let cause = error.cause.unwrap_or_else(|| panic!("{name}: {} sem causa", error.msg));
        assert!(causes.contains(&cause), "{name}: {cause}");
        seen.insert(cause);
    }
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_default").unwrap();
    fixture["scenario"]["steps"][0]["json"]["name"] = json!("a".repeat(65));
    assert_eq!(resolve_fixture(&fixture).unwrap_err().cause, Some("name_invalid"));
    assert!(seen.len() >= 3, "{seen:?}");
}

/// Settings da conta ilegível sem modo pedido: recusa com código, nunca o modo mais permissivo
/// calado. Com o modo pedido, abre.
#[test]
fn an_unreadable_account_mode_refuses_unless_a_mode_was_asked() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_default").unwrap();
    let facts = FixtureFacts { broken_mode: true, ..FixtureFacts::of(&fixture) };
    let request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    let result = resolve::resolve_open(&request, &OWNER, &facts);
    assert_eq!(result.err().map(|e| (e.status, e.code)), Some((409, Some("erro_modo_padrao_ilegivel"))));
    fixture["scenario"]["steps"][0]["json"]["permission_mode"] = json!("manual");
    let request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    let resolved = resolve::resolve_open(&request, &OWNER, &facts).unwrap();
    assert_eq!((resolved.spec.permission_mode, resolved.warnings.len()), (Some(PermissionMode::Manual), 0));
}

// ── plano do Claude com terminal ─────────────────────────────────────────────────────────────

/// Palavras de uma linha de comando POSIX (aspas simples e duplas, como o `shlex.split`).
fn shell_words(line: &str) -> Vec<String> {
    let (mut words, mut word, mut quote, mut started) = (Vec::new(), String::new(), None, false);
    for c in line.chars() {
        match (quote, c) {
            (None, ' ') => { if started { words.push(std::mem::take(&mut word)); started = false; } }
            (None, '\'' | '"') => { quote = Some(c); started = true; }
            (Some(q), c) if c == q => quote = None,
            (_, c) => { word.push(c); started = true; }
        }
    }
    if started { words.push(word); }
    words
}

/// O argv do `new-session`: o `-e` (sem os de todo provedor) e as palavras do comando.
fn launched_pane(argv: &[String]) -> (Vec<(String, String)>, Vec<String>) {
    let token = Regex::new(r"\A[0-9a-f]{32}\.[0-9a-f]{32}\z").unwrap();
    let env = argv.windows(2).filter(|w| w[0] == "-e").filter_map(|w| w[1].split_once('='))
        .filter(|(k, _)| *k != "CP_SESSION_KEY")
        .map(|(k, v)| (k.to_owned(), if token.is_match(v) { "<hex:1>.<hex:2>".to_owned() } else { v.to_owned() })).collect();
    (env, shell_words(argv.last().unwrap()))
}

/// Os Claude com terminal dos cenários: o pane do `claude::pane` sobre o spec do `resolve_open()` dá o mesmo `-e` e o mesmo comando, menos as variáveis não herdadas que ele tira e a chave da sessão
/// (matriz, item 2). O `-c` vem do `new-session` (a worktree troca a pasta na abertura).
#[test]
fn the_claude_pane_is_the_expected_one() {
    let mut compared = 0;
    for (name, fixture) in create_fixtures() {
        let Some(tmux) = fixture["result"]["subprocesses"].as_array().into_iter().flatten()
            .find(|p| p["prog"] == "tmux" && p["argv"][0] == "new-session") else { continue };
        let python: Vec<String> = tmux["argv"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_owned()).collect();
        if !python.iter().any(|a| a == "CP_PROVIDER=claude") { continue; }
        let mut spec = resolve_fixture(&fixture).unwrap_or_else(|e| panic!("{name}: {e}")).spec;
        spec.cwd = python[python.iter().position(|a| a == "-c").unwrap() + 1].clone();
        let state = &fixture["scenario"]["state"]["files"];
        let runtime = state["<ROOT>/home/.claude/runtime-config.json"].clone();
        let settings = fixture["scenario"]["fakes"]["rust_bridge"]["claude_customizations.prepare"]["result"]["settings"].clone();
        let probe = fixture["result"]["probes"].as_array().into_iter().flatten().find(|p| p["prog"] == "bwrap");
        let read_only: Option<Vec<String>> = probe.map(|p| std::iter::once("<ROOT>/bin/bwrap".to_owned())
            .chain(p["argv"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_owned()).filter(|a| a != "/bin/true")).collect());
        let roots = ["<REPO>/plugins/hangar".to_owned(), "<REPO>/plugins/github-actions".to_owned()];
        let bridge = claude::PluginBridge { port: 8765, secret: "segredo".into() };
        let ctx = claude::ClaudeContext { memory_beta: false, plugin_roots: &roots, bridge: Some(&bridge), bridge_key: &"a".repeat(32),
            runtime_config: &runtime, server_env: &Default::default(), settings: Some(&settings).filter(|s| !s.is_null()),
            settings_file: None, read_only: read_only.as_deref(), windows: false, initial_prompt: None, engine_route: None, resume: false, allow_bypass: false };
        let ours = terminal::new_session_argv(&hangar_terminal_launch::test_support::machine_at("<ROOT>/home/.claude"), &claude::pane(&spec, "<uuid:1>", &ctx));
        // O comando de dentro do `sh -c` do só leitura também é comparado por palavra. Diferença aceita: o
        // Rust abre com `exec` (no dash o shell ficava de pai do agente).
        let inner = |words: Vec<String>| words.iter().enumerate()
            .flat_map(|(i, w)| if i > 0 && words[i - 1] == "-c" {
                let mut inner = shell_words(w);
                if inner.first().is_some_and(|word| word == "exec") { inner.remove(0); }
                inner
            } else { vec![w.clone()] }).collect::<Vec<_>>();
        let (env, words) = launched_pane(&python);
        let words = inner(words);
        let (our_env, _) = launched_pane(&ours);
        let our_words = inner(shell_words(&hangar_terminal_launch::test_support::undo_not_inherited(ours.last().unwrap())));
        assert_eq!(our_env, env, "{name}: -e");
        assert_eq!(our_words, words, "{name}: comando");
        compared += 1;
    }
    assert_eq!(compared, 26);
}

/// Pi, omp e Kimi dos cenários: o pane do `agents::pane` sobre o spec dá o mesmo `-e` e o
/// mesmo comando, menos as variáveis não herdadas e a chave. O `env CP_PI_SESSION=… OMP_PROFILE=…` do
/// comando do omp vira `-e`, e o Pi ganha o `CP_PI_SESSION` que não tinha.
#[test]
fn the_pi_omp_and_kimi_panes_are_the_expected_ones() {
    let stamp = Regex::new(r"\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}-\d{3}Z_").unwrap();
    let mut compared = 0;
    for (name, fixture) in create_fixtures() {
        let Some(tmux) = fixture["result"]["subprocesses"].as_array().into_iter().flatten()
            .find(|p| p["prog"] == "tmux" && p["argv"][0] == "new-session") else { continue };
        let python: Vec<String> = tmux["argv"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_owned()).collect();
        let Some(agent) = ["pi", "omp", "kimi"].into_iter().find(|p| python.contains(&format!("CP_PROVIDER={p}"))) else { continue };
        let mut spec = resolve_fixture(&fixture).unwrap_or_else(|e| panic!("{name}: {e}")).spec;
        // A pasta do Pi é a do caminho absoluto: a raiz do cenário vira `/r`.
        spec.cwd = spec.cwd.replace("<ROOT>", "/r");
        let runtime = fixture["scenario"]["state"]["files"]["<ROOT>/home/.claude/runtime-config.json"].clone();
        let ctx = agents::AgentContext { home: std::path::Path::new("/r/home"), server_env: &Default::default(), runtime_config: &runtime,
            read_only: None, windows: false };
        let pane = agents::pane(&spec, agents::Conversation::New("<uuid:1>"), &ctx).unwrap_or_else(|e| panic!("{name}: {e}"));
        let ours = terminal::new_session_argv(&hangar_terminal_launch::test_support::machine_at("<ROOT>/home/.claude"), &pane);
        let (mut env, mut words) = launched_pane(&python);
        let at = words.iter().position(|w| w == agent).unwrap();
        let first = (0..at).rev().take_while(|&i| words[i].contains('=')).last().unwrap_or(at);
        let moved: Vec<String> = words.drain(first..at).collect();
        if !moved.is_empty() { assert_eq!(words.remove(first - 1), "env", "{name}"); }
        env.extend(moved.iter().filter_map(|w| w.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned())));
        if agent == "pi" { env.push(("CP_PI_SESSION".into(), "<uuid:1>".into())); }
        let (our_env, _) = launched_pane(&ours);
        // A pasta do omp pelo mesmo cálculo do código: `Path::join` e o slug do `abspath` (no Windows
        // ganha a unidade). A parte da raiz no slug vira o marcador da fixture.
        let slug = crate::list::discover_other::pi_cwd_slug;
        let root = slug("/r");
        let tail = slug(&spec.cwd).strip_prefix(&format!("{}-", &root[..root.len() - 2])).map(str::to_owned);
        let profile = match &spec.account { Account::Omp { profile, .. } => Some(profile.as_str()), _ => None };
        let home = std::path::Path::new("/r/home");
        let sessions = agents::omp_agent_dir(home, &Default::default(), profile).join("sessions");
        let omp_dir = format!("{}{}", sessions.join(slug(&spec.cwd)).display(), std::path::MAIN_SEPARATOR);
        let relative: Vec<String> = sessions.strip_prefix(home).unwrap().iter().map(|c| c.to_string_lossy().into_owned()).collect();
        let our_words: Vec<String> = shell_words(&hangar_terminal_launch::test_support::undo_not_inherited(ours.last().unwrap())).into_iter()
            .map(|w| match &tail {
                Some(tail) => w.replace(&omp_dir, &format!("<ROOT>/home/{}/-<ROOT_SANITIZED>-{tail}/", relative.join("/"))),
                None => w,
            })
            .map(|w| stamp.replace(&w.replace("/r/", "<ROOT>/"), "<iso-file>_").into_owned()).collect();
        assert_eq!(our_env, env, "{name}: -e");
        assert_eq!(our_words, words, "{name}: comando");
        compared += 1;
    }
    assert_eq!(compared, 6);
}

/// Retomar com o verbo de cada agente (test_omp_adapter, test_pi_registry, `registry.create`): Pi pelo
/// mesmo `--session-id`, omp pelo caminho (`-r`), Kimi por `--session <session_…>`; id torto recusado.
#[test]
fn pi_omp_and_kimi_resume_with_their_own_verb() {
    const ID: &str = "11111111-1111-4111-8111-111111111111";
    let home = tempfile::tempdir().unwrap();
    let base = resolve_fixture(&create_fixtures().into_iter().find(|(n, _)| n == "create_pi_terminal").unwrap().1).unwrap().spec;
    let runtime = json!({});
    let ctx = agents::AgentContext { home: home.path(), server_env: &Default::default(), runtime_config: &runtime, read_only: None, windows: false };
    let command = |spec: &SessionSpec, conversation| agents::pane(spec, conversation, &ctx).map(|p| (p.command, p.env));
    let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();

    let (pi, env) = command(&base, agents::Conversation::Resume(ID)).unwrap();
    assert_eq!(pi, words(&["pi", "--session-id", ID, "--model", "anthropic/claude-sonnet-4", "--thinking", "low"]));
    assert!(env.contains(&("CP_PI_SESSION".into(), ID.into())));
    assert_eq!(command(&base, agents::Conversation::Resume("x; rm -rf /")).unwrap_err().msg, "session_id invalido");
    // Pi vindo de outra pasta (mudança de máquina): fork do arquivo posto, com o id novo escolhido pelo Hangar.
    let placed = home.path().join("2026-12-06T10-00-00-000Z_old.jsonl").to_string_lossy().into_owned();
    let (fork, env) = command(&base, agents::Conversation::Fork { from: &placed, id: ID }).unwrap();
    assert_eq!(fork, words(&["pi", "--fork", &placed, "--session-id", ID, "--model", "anthropic/claude-sonnet-4", "--thinking", "low"]));
    assert!(env.contains(&("CP_PI_SESSION".into(), ID.into())), "a sessão segue o id novo");
    assert_eq!(command(&base, agents::Conversation::Fork { from: "relativo.jsonl", id: ID }).unwrap_err().cause, Some("resume_transcript_missing"));
    assert_eq!(command(&base, agents::Conversation::Fork { from: &placed, id: "x" }).unwrap_err().msg, "session_id invalido");

    let omp = SessionSpec { provider: AgentProvider::Omp, cwd: "/w".into(), model: None, effort: None,
        account: Account::Omp { profile: "trabalho".into(), config_dir: None }, ..base.clone() };
    // Pelo mesmo cálculo do código (`omp_agent_dir` + slug do `abspath`): no Windows o `/w` ganha a unidade.
    let dir = agents::omp_agent_dir(home.path(), &Default::default(), Some("trabalho")).join("sessions")
        .join(crate::list::discover_other::pi_cwd_slug("/w"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("2026-09-06T15-51-00-640Z_{ID}.jsonl"));
    std::fs::write(&file, "").unwrap();
    let (resumed, env) = command(&omp, agents::Conversation::Resume(ID)).unwrap();
    assert_eq!(resumed, words(&["omp", "-r", &file.to_string_lossy()]));
    assert!(env.contains(&("CP_PI_SESSION".into(), ID.into())) && env.contains(&("OMP_PROFILE".into(), "trabalho".into())));
    let bare = SessionSpec { account: Account::Default, ..omp.clone() };
    assert_eq!(command(&omp, agents::Conversation::Fork { from: &placed, id: ID }).unwrap_err().cause, Some("provider_not_here"), "só o Pi faz fork");
    assert_eq!(command(&bare, agents::Conversation::Resume(ID)).unwrap_err().msg, "transcript do omp nao encontrado para retomar");
    // O omp grava o principal em `sessions/-/`: o mesmo nome em outra pasta da raiz também vale.
    let elsewhere = agents::omp_agent_dir(home.path(), &Default::default(), None).join("sessions").join("-");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join(format!("2026-09-07T10-00-00-000Z_{ID}.jsonl")), "").unwrap();
    assert_eq!(command(&bare, agents::Conversation::Resume(ID)).unwrap().0[2], elsewhere.join(format!("2026-09-07T10-00-00-000Z_{ID}.jsonl")).to_string_lossy());

    let kimi = SessionSpec { provider: AgentProvider::Kimi, model: Some("kimi-k3".into()), effort: None, ..base };
    let (new, env) = command(&kimi, agents::Conversation::New(ID)).unwrap();
    assert_eq!(new, words(&["kimi", "--model", "kimi-k3"]));
    assert!(!env.iter().any(|(k, _)| k == "CP_PI_SESSION"), "o Kimi não aceita id escolhido");
    let sid = format!("session_{ID}");
    assert_eq!(command(&kimi, agents::Conversation::Resume(&sid)).unwrap().0, words(&["kimi", "--session", &sid, "--model", "kimi-k3"]));
    assert_eq!(command(&kimi, agents::Conversation::Resume(ID)).unwrap_err().msg, "session_id invalido");
}

/// `kimi_sessions.pretrust_cwd` (test_kimi_sessions::test_pretrust_writes_workspace_trust_once): grava
/// `{root, trustedAt}` na chave do CLI uma vez; já confiada não reescreve.
#[test]
fn the_kimi_folder_is_pretrusted_once() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("workspace-trust").join(crate::list::discover_other::kimi_workdir_key("/w/proj"));
    agents::kimi_pretrust(home.path(), "/w/proj", 1000);
    agents::kimi_pretrust(home.path(), "/w/proj", 2000);
    let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(written, json!({"root": "/w/proj", "trustedAt": 1000}));
}

/// A confiança espera a trava do Claude Code (`<arquivo>.lock`): quem a segura regrava o arquivo
/// inteiro, e a confiança gravada no meio sumiria.
#[test]
fn pretrust_waits_for_the_claude_code_config_lock() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".claude.json");
    std::fs::write(&file, r#"{"projects": {}}"#).unwrap();
    let lock = home.path().join(".claude.json.lock");
    std::fs::create_dir(&lock).unwrap();
    // Uma sessão viva que leu o arquivo antes regrava a cópia dela e só então solta a trava. A
    // confiança roda ao lado e só grava depois de pegar a trava, em qualquer ordem que as duas andem.
    let trust = { let file = file.clone(); std::thread::spawn(move || claude::pretrust(&file, "/x", false)) };
    std::fs::write(&file, r#"{"projects": {"/outra": {"lastCost": 1}}}"#).unwrap();
    std::fs::remove_dir(&lock).unwrap();
    trust.join().unwrap().unwrap();
    let data: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(data["projects"]["/x"]["hasTrustDialogAccepted"], true, "a confiança sobrevive à regravação da sessão viva");
    assert_eq!(data["projects"]["/outra"]["lastCost"], 1, "e não apaga o que a sessão viva gravou");
    assert!(!lock.exists(), "a trava da confiança sai com ela");
}

/// Trava que não solta (sessão travada no meio da gravação): a confiança grava sem ela, como o
/// próprio Claude Code faz, e não mexe na trava alheia.
#[test]
fn pretrust_writes_without_a_lock_that_never_frees() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".claude.json");
    std::fs::write(&file, r#"{"projects": {}}"#).unwrap();
    let lock = home.path().join(".claude.json.lock");
    std::fs::create_dir(&lock).unwrap();
    claude::pretrust(&file, "/x", false).unwrap();
    let data: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(data["projects"]["/x"]["hasTrustDialogAccepted"], true);
    assert!(lock.is_dir(), "a trava de outro processo fica onde estava");
}

/// Trava vencida (processo morto): a confiança a recupera, grava com ela e a solta.
#[cfg(unix)]
#[test]
fn pretrust_recovers_a_stale_lock() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".claude.json");
    std::fs::write(&file, r#"{"projects": {}}"#).unwrap();
    let lock = home.path().join(".claude.json.lock");
    std::fs::create_dir(&lock).unwrap();
    // Instante fixo bem além dos 10 s de `STALE`: a trava vale como largada sem ler o relógio.
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    std::fs::File::open(&lock).unwrap().set_modified(old).unwrap();
    claude::pretrust(&file, "/x", false).unwrap();
    let data: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(data["projects"]["/x"]["hasTrustDialogAccepted"], true);
    assert!(!lock.exists(), "a trava vencida saiu e a da confiança saiu com ela");
}

/// `_pretrust_cwd` e `default_model.drop_foreign` (test_registry, test_default_model): a pasta
/// confiada no arquivo, já confiada sem reescrever; modelo de motor fora dos dois `settings.json`.
#[test]
fn the_folder_is_pretrusted_and_a_foreign_default_model_is_dropped() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".claude.json");
    std::fs::write(&file, r#"{"numStartups": 3, "projects": {"/x": {"allowedTools": []}}}"#).unwrap();
    claude::pretrust(&file, "/x", false).unwrap();
    let data: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(data, json!({"numStartups": 3, "projects": {"/x": {"allowedTools": [], "hasTrustDialogAccepted": true}}}));
    // mtime fixo no passado: qualquer regravação (tmp+rename) o troca pelo de agora.
    let before = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    std::fs::OpenOptions::new().write(true).open(&file).unwrap().set_modified(before).unwrap();
    claude::pretrust(&file, "/x", false).unwrap();
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), before, "já confiada não reescreve");
    claude::pretrust(&file, "C:\\x\\y", true).unwrap();
    let data: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(data["projects"]["C:/x/y"]["hasTrustDialogAccepted"], true, "barra normal no Windows");

    let account = home.path().join(".claude-b");
    std::fs::create_dir_all(&account).unwrap();
    std::fs::create_dir_all(home.path().join(".claude")).unwrap();
    std::fs::write(account.join("settings.json"), r#"{"model": "claude-200-2/gpt-6.1-sol", "theme": "dark"}"#).unwrap();
    std::fs::write(home.path().join(".claude/settings.json"), r#"{"model": "opus[1m]"}"#).unwrap();
    let warnings = claude::drop_foreign_model(home.path(), Some(&account.to_string_lossy()));
    assert_eq!(warnings, ["O modelo padrão 'claude-200-2/gpt-6.1-sol' do settings.json não é da Anthropic (provavelmente veio de um /model numa sessão de motor) e foi removido."]);
    assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(account.join("settings.json")).unwrap()).unwrap(), json!({"theme": "dark"}));
    assert_eq!(std::fs::read_to_string(home.path().join(".claude/settings.json")).unwrap(), r#"{"model": "opus[1m]"}"#);
}

/// O que a criação mudou sozinha fica também no log do servidor, como no Python: a conta
/// trocada pela cota, o modelo estrangeiro tirado do `settings.json` e o aviso da reconciliação.
#[test]
fn what_the_creation_changed_by_itself_is_in_the_log() {
    #[derive(Clone)] struct Capture(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> { self.0.lock().unwrap().extend_from_slice(data); Ok(data.len()) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let output = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let capture = Capture(output.clone());
    let subscriber = tracing_subscriber::fmt().without_time().with_ansi(false).with_writer(move || capture.clone()).finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    // O tracing guarda num cache global se cada callsite interessa. Com um só dispatcher vivo no processo,
    // ele pergunta só ao da thread que passa primeiro pelo callsite: outro teste, sem subscriber, passando
    // pelo warn do `resolve_open` grava "nunca" e o aviso desta thread some. Com um segundo dispatcher vivo,
    // o tracing pergunta a todos os registrados, este incluído.
    let _ask_every_dispatcher = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());

    let (_, fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_quota_switch").unwrap();
    let request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    // Outra thread, sem subscriber, passa antes pelo mesmo warn, como fazem os testes vizinhos.
    std::thread::scope(|s| { s.spawn(|| { resolve::resolve_open(&request, &OWNER, &FixtureFacts::of(&fixture)).unwrap(); }); });
    let warning = resolve::resolve_open(&request, &OWNER, &FixtureFacts::of(&fixture)).unwrap().warnings.remove(0);
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".claude")).unwrap();
    std::fs::write(home.path().join(".claude/settings.json"), r#"{"model": "gpt-6"}"#).unwrap();
    claude::drop_foreign_model(home.path(), None);
    claude::account_result("b", Ok(vec!["plugin x atualizado".into()])).unwrap();
    let text = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    for expected in [format!("create_session s1: {warning}"), "modelo padrão 'gpt-6' não é da Anthropic; removido do settings.json".into(),
                     "conta b: plugin x atualizado".into()] {
        assert!(text.contains(&expected), "falta {expected:?} em {text}");
    }
}

fn aux_proxy() -> hangar_jev_aux_usage::ProxyAccess {
    hangar_jev_aux_usage::ProxyAccess::new(8765, "token-do-servidor").unwrap()
}

/// O auxiliar do Jev de antes da configuração única (`jev_texto_*`) também vai pelo proxy: a sessão
/// recebe o endereço e a senha dele, nunca o endereço nem a chave do provedor.
#[test]
fn the_jev_auxiliary_model_falls_back_to_the_browser_one() {
    let runtime = json!({"jev_api_key": "sk-or-x", "jev_aux_mode": "api", "jev_texto_base_url": "https://h/v1/chat/completions?api-version=2",
        "jev_texto_api_key": "chave-do-provedor", "jev_texto_modelo": "m", "jev_texto_cmd": "texto"});
    let proxy = aux_proxy();
    let pairs = claude::jev_pairs(true, &runtime, Some(&proxy));
    let keys: Vec<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["HANGAR_JEV", "TYPESAFE_API_KEY", "JEV_ENDPOINT", "JEV_MODEL", "JEV_AUX_BASE_URL", "JEV_AUX_API_KEY", "JEV_AUX_MODELO", "JEV_TEXTO_CMD"]);
    assert_eq!(pairs[4].1, "http://127.0.0.1:8765/api/jev/aux/proxy");
    assert_eq!(pairs[5].1, proxy.token);
    assert!(pairs.iter().all(|(_, v)| !v.contains("https://h") && !v.contains("chave-do-provedor")), "{pairs:?}");
    assert_eq!(claude::jev_pairs(false, &runtime, Some(&proxy)), [("HANGAR_JEV".to_owned(), "off".to_owned())]);
}

/// Ajuda pela sessão: o auxiliar gravado não chega ao pane, e o marcador diz ao hangar-preview que a dúvida volta.
#[test]
fn the_session_itself_helps_instead_of_the_auxiliary_model() {
    let runtime = json!({"jev_api_key": "sk-or-x", "jev_aux_mode": "session", "jev_aux_base_url": "https://api.anthropic.com/v1",
        "jev_aux_api_key": "sk-ant-x", "jev_aux_modelo": "claude-sonnet-5-5"});
    let proxy = aux_proxy();
    let keys: Vec<String> = claude::jev_pairs(true, &runtime, Some(&proxy)).into_iter().map(|(k, _)| k).collect();
    assert_eq!(keys, ["HANGAR_JEV", "TYPESAFE_API_KEY", "JEV_ENDPOINT", "JEV_MODEL", "JEV_AUX_MODE"]);
    let unchosen = json!({"jev_api_key": "sk-or-x", "jev_aux_base_url": "https://h/v1", "jev_aux_api_key": "k", "jev_aux_modelo": "m"});
    let pairs = claude::jev_pairs(true, &unchosen, Some(&proxy));
    assert!(pairs.iter().any(|(k, v)| k == "JEV_AUX_API_KEY" && *v == proxy.token) && !pairs.iter().any(|(k, _)| k == "JEV_AUX_MODE"),
        "sem escolha, o auxiliar gravado vem primeiro, pelo proxy: {pairs:?}");
    let keys: Vec<String> = claude::jev_pairs(true, &json!({"jev_api_key": "sk-or-x"}), Some(&proxy)).into_iter().map(|(k, _)| k).collect();
    assert_eq!(keys, ["HANGAR_JEV", "TYPESAFE_API_KEY", "JEV_ENDPOINT", "JEV_MODEL", "JEV_AUX_MODE"], "sem auxiliar gravado, a sessão ajuda");
    let api = json!({"jev_api_key": "sk-or-x", "jev_aux_mode": "api", "jev_aux_base_url": "https://h/v1", "jev_aux_api_key": "k", "jev_aux_modelo": "m"});
    let keys: Vec<String> = claude::jev_pairs(true, &api, Some(&proxy)).into_iter().map(|(k, _)| k).collect();
    assert!(keys.iter().any(|k| k == "JEV_AUX_API_KEY") && !keys.iter().any(|k| k == "JEV_AUX_MODE"), "{keys:?}");
    let keys: Vec<String> = claude::jev_pairs(true, &api, None).into_iter().map(|(k, _)| k).collect();
    assert_eq!(keys, ["HANGAR_JEV", "TYPESAFE_API_KEY", "JEV_ENDPOINT", "JEV_MODEL", "JEV_AUX_MODE"], "sem o proxy a chave não vai à sessão: a dúvida volta");
}

/// O prompt inicial do Claude com terminal é entregue (o Python o perdia calado): vai como o
/// prompt posicional do `claude`, depois das opções, e com `--` quando começa com `-`.
#[test]
fn the_initial_prompt_is_the_first_message_of_the_claude_terminal() {
    let (_, fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_initial_prompt_ignored").unwrap();
    let resolved = resolve_fixture(&fixture).unwrap();
    assert_eq!(resolved.initial_prompt.as_deref(), Some("olá"));
    let roots = ["<REPO>/plugins/hangar".to_owned()];
    for (prompt, tail) in [("olá", vec!["--permission-mode", "bypassPermissions", "olá"]),
                           ("-v e depois", vec!["--permission-mode", "bypassPermissions", "--", "-v e depois"])] {
        let ctx = claude::ClaudeContext { memory_beta: false, plugin_roots: &roots, bridge: None, bridge_key: "k", runtime_config: &Value::Null,
            server_env: &Default::default(), settings: None, settings_file: None, read_only: None, windows: false, initial_prompt: Some(prompt), engine_route: None, resume: false, allow_bypass: false };
        let command = claude::pane(&resolved.spec, "sid", &ctx).command;
        assert_eq!(command[command.len() - tail.len()..], tail.iter().map(|s| s.to_string()).collect::<Vec<_>>()[..]);
    }
}

/// No Windows o prompt inicial fica fora do comando do pane (vai pela fila da chave): o psmux roda o
/// comando pelo PowerShell, que cortava o argumento na primeira aspa dupla.
#[test]
fn on_windows_the_claude_initial_prompt_stays_out_of_the_pane_command() {
    let (_, fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_initial_prompt_ignored").unwrap();
    let spec = resolve_fixture(&fixture).unwrap().spec;
    let prompt = r#"a folha "Mais ações" em C:\x\\y, do 'Expo' (`mobile/`)"#;
    let ctx = claude::ClaudeContext { memory_beta: false, plugin_roots: &[], bridge: None, bridge_key: "k", runtime_config: &Value::Null,
        server_env: &Default::default(), settings: None, settings_file: None, read_only: None, windows: true, initial_prompt: Some(prompt), engine_route: None, resume: false, allow_bypass: false };
    let command = claude::pane(&spec, "sid", &ctx).command;
    assert!(!command.iter().any(|arg| arg.contains("Mais")), "o prompt foi para o comando do pane: {command:?}");
    assert_eq!(command[command.len() - 2..], ["--permission-mode".to_owned(), "bypassPermissions".to_owned()]);
}

/// No Windows as escolhas da conversa vão ao `--settings` por arquivo: o comando do psmux perde as
/// aspas do JSON e o Claude recusa abrir ("Invalid JSON provided to --settings").
#[test]
fn on_windows_the_claude_settings_reach_the_pane_command_as_a_file() {
    let (_, fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_initial_prompt_ignored").unwrap();
    let spec = resolve_fixture(&fixture).unwrap().spec;
    let settings = json!({"enabledPlugins": {"x@y": true}, "permissions": {"deny": ["Bash(rm:*)"]}});
    let home = tempfile::tempdir().unwrap();
    let file = claude::settings_file(home.path(), &settings).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap(), settings);
    assert_eq!(claude::settings_file(home.path(), &settings).unwrap(), file, "as mesmas escolhas, o mesmo arquivo");
    let server_env = std::collections::BTreeMap::new();
    let command_of = |windows: bool, settings_file: Option<&str>| claude::pane(&spec, "sid", &claude::ClaudeContext { memory_beta: false, plugin_roots: &[],
        bridge: None, bridge_key: "k", runtime_config: &Value::Null, server_env: &server_env, settings: Some(&settings), settings_file,
        read_only: None, windows, initial_prompt: None, engine_route: None, resume: false, allow_bypass: false }).command;
    let command = command_of(true, Some(&file));
    assert!(!command.iter().any(|arg| arg.contains('"')), "JSON cru no comando do pane: {command:?}");
    let at = command.iter().position(|arg| arg == "--settings").expect("--settings");
    assert_eq!(command[at + 1], file);
    let linux = command_of(false, None);
    let at = linux.iter().position(|arg| arg == "--settings").expect("--settings");
    assert_eq!(serde_json::from_str::<Value>(&linux[at + 1]).unwrap(), settings);
}

/// Pasta pedida com `~` é normalizada na entrada; o pane, a pré-confiança e o transcript usam o
/// caminho absoluto (o Python registrava o texto cru: chave da confiança e pasta do transcript com `~`).
#[test]
fn a_tilde_folder_is_absolute_everywhere_in_the_launch() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("work/proj")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    let body = json!({"name": "s1", "cwd": "~/work/proj", "provider": "claude", "headless": false, "permission_mode": "manual"});
    let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
    let spec = resolve::resolve_open(&request, &OWNER, &local_facts(&home, &runtime)).unwrap().spec;
    let absolute = home.join("work/proj").to_string_lossy().into_owned();
    assert_eq!(spec.cwd, absolute);
    let ctx = claude::ClaudeContext { memory_beta: false, plugin_roots: &[], bridge: None, bridge_key: "k", runtime_config: &Value::Null,
        server_env: &Default::default(), settings: None, settings_file: None, read_only: None, windows: false, initial_prompt: None, engine_route: None, resume: false, allow_bypass: false };
    let argv = terminal::new_session_argv(&hangar_terminal_launch::test_support::machine_at(&home.join(".claude").to_string_lossy()), &claude::pane(&spec, "sid", &ctx));
    assert_eq!(argv[argv.iter().position(|a| a == "-c").unwrap() + 1], absolute);
    let transcript = claude::transcript(&spec, "sid", &home.join(".claude/projects"));
    assert_eq!(transcript.parent().unwrap().file_name().unwrap().to_string_lossy(), hangar_workspace::worktrees::sanitize_cwd(&absolute));
    claude::pretrust(&home.join(".claude.json"), &spec.cwd, false).unwrap();
    let trusted: Value = serde_json::from_slice(&std::fs::read(home.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(trusted["projects"][&absolute]["hasTrustDialogAccepted"], true);
}

/// O argv do `new-session` de uma abertura Claude com terminal, com os campos extras do pedido.
fn claude_terminal_argv(extra: Value, resume: bool) -> (SessionSpec, Vec<String>) {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("work/proj")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    let mut body = json!({"name": "s1", "cwd": "~/work/proj", "provider": "claude", "headless": false, "permission_mode": "manual"});
    body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
    let spec = resolve::resolve_open(&request, &OWNER, &local_facts(&home, &runtime)).unwrap().spec;
    let ctx = claude::ClaudeContext { memory_beta: false, plugin_roots: &[], bridge: None, bridge_key: "k", runtime_config: &Value::Null,
        server_env: &Default::default(), settings: None, settings_file: None, read_only: None, windows: false, initial_prompt: None, engine_route: None, resume, allow_bypass: false };
    let argv = terminal::new_session_argv(&hangar_terminal_launch::test_support::machine_at(&home.join(".claude").to_string_lossy()), &claude::pane(&spec, "sid", &ctx));
    (spec, argv)
}

/// O Code Mode pedido na abertura chega ao pane do Claude como `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1`;
/// sem o pedido, ou em outro harness, a variável não aparece.
#[test]
fn code_mode_reaches_the_claude_pane_only_when_asked() {
    let launch = |extra: Value| {
        let (spec, argv) = claude_terminal_argv(extra, false);
        (spec.code_mode, argv.iter().any(|a| *a == format!("{}=1", claude::CODE_MODE_ENV)))
    };
    assert_eq!(launch(json!({"code_mode": true})), (true, true));
    assert_eq!(launch(json!({})), (false, false));
}

/// Toda abertura do Claude com terminal leva `CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG=1`, conversa nova e retomada:
/// sem ela, retomar a conversa de outra conta para na tela "belongs to another account".
#[test]
fn the_account_dialog_is_off_in_every_claude_pane() {
    let expected = format!("{}=1", claude::ACCOUNT_DIALOG_ENV);
    for resume in [false, true] {
        let (_, argv) = claude_terminal_argv(json!({}), resume);
        assert!(argv.windows(2).any(|w| w[0] == "-e" && w[1] == expected), "resume={resume}: {argv:?}");
    }
}

/// O Code Mode marcado na tela Beta é padrão do servidor: toda abertura do Claude que não diz nada nasce
/// com ele, venha de onde vier, e só com a conversa nova ligada também. Pedido explícito vence.
#[test]
fn code_mode_default_of_the_server_fills_an_omitted_request() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("work/proj")).unwrap();
    std::fs::create_dir_all(home.join(".hangar")).unwrap();
    let open = |options: Value, extra: Value| {
        std::fs::write(home.join(".hangar/session-options.json"), options.to_string()).unwrap();
        let mut body = json!({"name": "s1", "cwd": "~/work/proj", "provider": "claude", "headless": false, "permission_mode": "manual"});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
        resolve::resolve_open(&request, &OWNER, &local_facts(&home, &runtime)).unwrap().spec.code_mode
    };
    let both = json!({"conversation_beta": true, "code_mode": true});
    assert!(open(both.clone(), json!({})), "omitido: vale o padrão do servidor");
    assert!(!open(both.clone(), json!({"code_mode": false})), "pedido explícito vence o padrão");
    assert!(!open(json!({"conversation_beta": false, "code_mode": true}), json!({})), "sem a conversa nova, o Code Mode não vale");
    assert!(open(json!({"conversation_beta": false, "code_mode": false}), json!({"code_mode": true})), "pedido explícito liga sem padrão");
}

/// Code Mode pedido fora do Claude é recusado: sumir calado faria quem pediu achar que ele está ligado.
#[test]
fn an_explicit_code_mode_outside_claude_is_refused() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("work/proj")).unwrap();
    let body = json!({"name": "s1", "cwd": "~/work/proj", "provider": "pi", "headless": false, "code_mode": true});
    let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
    let error = resolve::resolve_open(&request, &OWNER, &local_facts(&home, &runtime)).err().expect("Code Mode fora do Claude");
    assert_eq!((error.status, error.code), (400, Some("erro_code_mode_so_claude")));
}

/// Os campos do pedido no fio, na ordem do struct, tirados da recusa do serde ao campo desconhecido.
fn wire_fields() -> Vec<String> {
    let error = SessionOpenRequest::parse(br#"{"cwd": "/x", "campo_que_nao_existe": 1}"#).unwrap_err();
    let text = format!("{error:?}");
    let list = text.split("expected one of ").nth(1).expect("o serde lista os campos esperados");
    list.split(", ").map_while(|item| item.strip_prefix('`').and_then(|rest| rest.split('`').next())).map(str::to_owned).collect()
}

/// Trava da abertura única: todo campo do pedido de abertura está na tabela de
/// `hangar_session_open_fields` (que o `--new` e o `new_session` conferem nos testes deles) ou é
/// só do servidor com o motivo dito. Campo novo no `SessionOpenRequest` sem entrar lá falha aqui.
#[test]
fn every_open_field_is_said_by_the_cli_and_the_mcp_or_is_only_of_the_server() {
    use hangar_session_open_fields::{FIELDS, SERVER_ONLY};
    let wire = wire_fields();
    assert!(wire.len() > 20, "a lista do serde mudou de formato: {wire:?}");
    let known: Vec<&str> = FIELDS.iter().map(|f| f.body).chain(SERVER_ONLY.iter().map(|(name, _)| *name)).collect();
    let missing: Vec<&String> = wire.iter().filter(|name| !known.contains(&name.as_str())).collect();
    assert!(missing.is_empty(), "campos do pedido fora da tabela hangar_session_open_fields: {missing:?}");
    let stale: Vec<&&str> = known.iter().filter(|name| !wire.iter().any(|w| w == *name)).collect();
    assert!(stale.is_empty(), "campos da tabela que o pedido não tem mais: {stale:?}");
}

/// Trava do padrão do servidor: campo cujo omitido o servidor decide guarda o valor explícito, até o
/// `false`. Um `bool` puro não separa "a pessoa desligou" de "ninguém disse", e o padrão do servidor
/// nunca chega a quem não preencheu.
#[test]
fn a_field_with_a_server_default_keeps_the_explicit_value() {
    for field in hangar_session_open_fields::FIELDS.iter().filter(|f| f.server_default) {
        let parsed = [json!(false), json!("priority"), json!("x")].into_iter().find_map(|sample| {
            let body = json!({"cwd": "/x", field.body: sample.clone()});
            SessionOpenRequest::parse(body.to_string().as_bytes()).ok().map(|request| (sample, request))
        });
        let (sample, request) = parsed.unwrap_or_else(|| panic!("{}: nenhum valor de exemplo serve", field.body));
        assert_eq!(serde_json::to_value(&request).unwrap()[field.body], sample, "{}: o valor explícito se perdeu", field.body);
        let omitted = SessionOpenRequest::parse(br#"{"cwd": "/x"}"#).unwrap();
        assert!(serde_json::to_value(&omitted).unwrap().get(field.body).is_none(), "{}: o omitido virou valor", field.body);
    }
}

/// Conta ChatGPT fixa do motor (`_fixed_engine_account`, `cliproxy.engine_env`): a credencial do
/// CLIProxyAPI local da conta Codex, o modelo sem o prefixo dela, a janela do catálogo dela e a rota
/// no `hangar-engine` (`--account`, `--account-home`, `--account-base-url`).
#[test]
fn a_fixed_chatgpt_account_resolves_and_routes_the_engine() {
    let runtime = test_runtime();
    let catalog = json!({"data": [{"id": "work/gpt-5.5", "context_length": 400000}, {"id": "other/gpt-5.5", "context_length": 1}]});
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = axum::Router::new().route("/v1/models", axum::routing::get(move || async move {
        ([(axum::http::header::CONTENT_TYPE, "application/json")], catalog.to_string())
    }));
    runtime.spawn(async move { axum::serve(listener, app).await.unwrap() });
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    for dir in ["work", ".claude", ".cli-proxy-api", ".codex", ".codex-work"] { std::fs::create_dir_all(home.join(dir)).unwrap(); }
    std::fs::write(home.join(".cli-proxy-api/config.yaml"), format!("port: {port}\napi-keys:\n  - k\n")).unwrap();
    std::fs::write(home.join(".cli-proxy-api/codex-work.json"), json!({"type": "codex", "account_id": "acc1", "prefix": "work"}).to_string()).unwrap();
    std::fs::write(home.join(".codex-work/.hangar-codex-conta"), json!({"version": 1, "id": "work"}).to_string()).unwrap();
    std::fs::write(home.join(".codex-work/auth.json"), json!({"tokens": {"account_id": "acc1"}}).to_string()).unwrap();
    // Credencial solta duplicada: fica de fora sem derrubar a conta boa.
    for file in ["codex-copia-1.json", "codex-copia-2.json"] {
        std::fs::write(home.join(".cli-proxy-api").join(file), json!({"type": "codex", "account_id": "acc9", "email": "x@y.z", "prefix": "dup"}).to_string()).unwrap();
    }
    std::fs::write(home.join(".claude/engines.json"),
        json!({"gpt": {"base_url": format!("http://127.0.0.1:{port}/v1"), "api_key": "k", "model": "gpt-5.5"}}).to_string()).unwrap();
    let open = |account: &str| {
        let body = json!({"name": "s1", "cwd": home.join("work"), "provider": "claude", "headless": false, "engine": "gpt",
            "engine_account": account, "model": "work/gpt-5.5", "permission_mode": "manual"});
        resolve::resolve_open(&SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap(), &OWNER, &local_facts(&home, &runtime))
    };
    let spec = open("work").unwrap().spec;
    assert_eq!(spec.model.as_deref(), Some("gpt-5.5"), "sem o prefixo da conta");
    assert_eq!(spec.account, Account::Engine { name: "gpt".into(), account: Some("work".into()), config_dir: None,
        context_window: Some(400000), binding: None, context_window_unknown: false });
    let refused = open("outra").unwrap_err();
    assert_eq!((refused.status, refused.code), (400, Some("erro_cliproxy_conta")), "{}", refused.msg);
    let route = facts::fixed_account(&crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
        [("HOME".to_owned(), home.to_string_lossy().into_owned())].into())), "gpt", "work").unwrap();
    let ctx = claude::ClaudeContext { memory_beta: false, plugin_roots: &[], bridge: None, bridge_key: "k", runtime_config: &Value::Null,
        server_env: &Default::default(), settings: None, settings_file: None, read_only: None, windows: false, initial_prompt: None, engine_route: None, resume: false, allow_bypass: false };
    let command = claude::pane(&spec, "sid", &claude::ClaudeContext { engine_route: Some(&route), ..ctx }).command;
    let home_text = home.join(".codex-work").to_string_lossy().into_owned();
    // No Windows o `canonicalize` do teste dá `\\?\C:\…`; a conta vai ao `hangar-engine` no caminho comum.
    let home_text = home_text.strip_prefix(r"\\?\").unwrap_or(&home_text).to_owned();
    assert_eq!(command[..12], ["hangar-engine", "--exec", "gpt", "--account", "work", "--account-home", &home_text,
        "--account-base-url", &format!("http://127.0.0.1:{port}"), "--model", "gpt-5.5", "--context"]);
    assert!(!command.contains(&"--service-tier".to_owned()));
    let normal = SessionSpec { service_tier: Some(ServiceTier::Default), ..spec.clone() };
    assert!(claude::pane(&normal, "sid", &ctx).command.windows(2).any(|w| w == ["--service-tier", "default"]));
    let fast = SessionSpec { service_tier: Some(ServiceTier::Priority), ..spec.clone() };
    assert!(claude::pane(&fast, "sid", &ctx).command.windows(2).any(|w| w == ["--service-tier", "priority"]));
    assert_eq!(route.credential_id, format!("codex:{}", crate::accounts::catalog::resolved(&home.join(".codex-work")).to_string_lossy()));
    // A `conta` da linha do motor é este id: o evento `tags` tem de nomear a mesma conta.
    let accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
        [("HOME".to_owned(), home.to_string_lossy().into_owned())].into()));
    let tags = crate::tags::event(&accounts, "").unwrap();
    assert!(tags["accounts"].get(&route.credential_id).is_some(), "{} fora de {}", route.credential_id, tags["accounts"]);
}

/// Conta ChatGPT conectada só no proxy: abre sem raiz Codex e continua a mesma depois que a conta
/// Codex dela é cadastrada no Hangar.
#[test]
fn a_proxy_only_chatgpt_account_resolves_without_a_codex_home() {
    let runtime = test_runtime();
    let catalog = json!({"data": [{"id": "solo/gpt-5.5", "context_length": 400000}]});
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = axum::Router::new().route("/v1/models", axum::routing::get(move || async move {
        ([(axum::http::header::CONTENT_TYPE, "application/json")], catalog.to_string())
    }));
    runtime.spawn(async move { axum::serve(listener, app).await.unwrap() });
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    for dir in ["work", ".claude", ".cli-proxy-api", ".codex"] { std::fs::create_dir_all(home.join(dir)).unwrap(); }
    std::fs::write(home.join(".cli-proxy-api/config.yaml"), format!("config-version: 8\nserver:\n  port: {port}\naccess:\n  api-keys:\n    - k\n")).unwrap();
    std::fs::write(home.join(".cli-proxy-api/codex-a@b.c-plus.json"),
        json!({"type": "codex", "account_id": "acc2", "email": "a@b.c", "prefix": "solo"}).to_string()).unwrap();
    std::fs::write(home.join(".claude/engines.json"),
        json!({"gpt": {"base_url": format!("http://127.0.0.1:{port}/v1"), "api_key": "k", "model": "gpt-5.5"}}).to_string()).unwrap();
    let accounts = || crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
        [("HOME".to_owned(), home.to_string_lossy().into_owned())].into()));
    let id = "cpa-a-cceab3d142e2";
    let listed = crate::engines::proxy::list_accounts_with_problems(&accounts()).unwrap().0;
    assert_eq!(listed[0]["credential_id"], format!("cliproxy:{id}"));
    assert_eq!(listed[0]["prefix"], "solo");
    let open = || {
        let body = json!({"name": "s1", "cwd": home.join("work"), "provider": "claude", "headless": false, "engine": "gpt",
            "engine_account": id, "model": "solo/gpt-5.5", "permission_mode": "manual"});
        resolve::resolve_open(&SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap(), &OWNER, &local_facts(&home, &runtime))
    };
    assert_eq!(open().unwrap().spec.model.as_deref(), Some("gpt-5.5"));
    let route = facts::fixed_account(&accounts(), "gpt", id).unwrap();
    assert_eq!((route.home.as_deref(), route.credential_id.as_str(), route.prefix.as_str()), (None, format!("cliproxy:{id}").as_str(), "solo"));
    let ctx = claude::ClaudeContext { memory_beta: false, plugin_roots: &[], bridge: None, bridge_key: "k", runtime_config: &Value::Null,
        server_env: &Default::default(), settings: None, settings_file: None, read_only: None, windows: false, initial_prompt: None, engine_route: Some(&route), resume: false, allow_bypass: false };
    let command = claude::pane(&open().unwrap().spec, "sid", &ctx).command;
    assert_eq!(command[..8], ["hangar-engine", "--exec", "gpt", "--account", id, "--account-base-url", &format!("http://127.0.0.1:{port}"), "--model"]);
    // Cadastrar depois a conta Codex da mesma credencial não tira a sessão da conta que ela já usa.
    std::fs::create_dir_all(home.join(".codex-a")).unwrap();
    std::fs::write(home.join(".codex-a/.hangar-codex-conta"), json!({"version": 1, "id": "a"}).to_string()).unwrap();
    std::fs::write(home.join(".codex-a/auth.json"), json!({"tokens": {"account_id": "acc2"}}).to_string()).unwrap();
    assert_eq!(facts::fixed_account(&accounts(), "gpt", id).unwrap().prefix, "solo");
    let env = crate::engines::environment::derive(&accounts(), "gpt", crate::engines::environment::Selection {
        account: Some(id), account_base: Some(&format!("http://127.0.0.1:{port}")), ..Default::default() }).unwrap();
    assert_eq!((env["CP_ENGINE_ACCOUNT"].as_str(), env["ANTHROPIC_MODEL"].as_str()), (id, "solo/gpt-5.5"));
}

/// A abertura inteira: nasceu, a ordem do diário é a esperada e o spec fica gravado; o pane recusado
/// não chega ao "criada" nem grava o spec.
#[cfg(target_os = "linux")]
#[test]
fn the_claude_terminal_open_runs_in_order() {
    for (name, status, last) in [("create_claude_terminal_default", 200, "sessao.criada"), ("create_claude_terminal_tmux_fails", 409, "sessao.criar_recusada")] {
        let (raw, _dir, root) = run_contract(name, |_| {});
        assert_eq!(raw["steps"][0]["status"], status, "{name}: {}", raw["steps"][0]["body"]);
        // O stderr do tmux é saída crua: não vai ao diário exportável.
        assert!(!raw["diary"].to_string().contains("server exited"), "{name}: {}", raw["diary"]);
        let events: Vec<String> = raw["diary"].as_array().unwrap().iter().map(|e| format!("{}:{}", e["evento"].as_str().unwrap(), e["etapa"].as_str().unwrap_or(""))).collect();
        let at = |e: &str| events.iter().position(|x| x == e).unwrap_or_else(|| panic!("{name}: {e} em {events:?}"));
        assert!(at("sessao.criar.inicio:") < at("sessao.criar_etapa:validar") && at("sessao.criar_etapa:confiar_pasta") < at("sessao.criar_etapa:criar_terminal"));
        assert_eq!(events[events.len() - 2].split(':').next().unwrap(), last, "{name}: {events:?}");
        let specs = root.join("home/.hangar/session-specs");
        assert_eq!(std::fs::read_dir(&specs).map(|d| d.count()).unwrap_or(0), usize::from(status == 200), "{name}: spec gravado só ao nascer");
    }
}

/// A abertura do Codex contra os cenários: com terminal, o pane é o lançador do comando escrito neles
/// (mais a política explícita e a chave do spec) e a pasta é confiada; sem terminal, o sidecar leva a
/// chave do spec, a sessão é aquecida na criação e a primeira mensagem vai pela escrita.
#[cfg(target_os = "linux")]
#[test]
fn the_codex_open_follows_the_cases() {
    let run = |name: &str, extra: Value| {
        let (raw, dir, root) = run_contract(name, |s| {
            for (key, value) in extra.as_object().unwrap() { s["steps"][0]["json"][key] = value.clone(); }
        });
        let specs: Vec<Value> = std::fs::read_dir(root.join("home/.hangar/session-specs")).unwrap().flatten()
            .map(|e| serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap()).collect();
        (cases::named(name), raw, specs, root, dir)
    };
    let placed = |root: &std::path::Path, text: &str| text.replace("<ROOT>", &root.to_string_lossy());
    let events = |raw: &Value| -> Vec<String> { raw["diary"].as_array().unwrap().iter()
        .map(|e| format!("{}:{}", e["evento"].as_str().unwrap(), e["etapa"].as_str().unwrap_or(""))).collect() };

    for name in ["create_codex_terminal_default", "create_codex_terminal_initial_prompt"] {
        let (fixture, raw, specs, root, _dir) = run(name, json!({}));
        let place = |text: &str| placed(&root, text);
        let expected = &fixture["result"];
        assert_eq!(raw["steps"][0]["status"], 200, "{name}: {}", raw["steps"][0]["body"]);
        let [spec] = specs.as_slice() else { panic!("{name}: um spec gravado") };
        let created = raw["subprocesses"].as_array().unwrap().iter().find(|p| p["argv"][0] == "new-session").unwrap();
        let argv: Vec<&str> = created["argv"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
        assert!(argv.windows(2).any(|w| w == ["-e", &format!("CP_SESSION_KEY={}", spec["key"].as_str().unwrap())]), "{name}: {argv:?}");
        // O comando do cenário com a política do modo padrão (Full Access) explícita.
        let python = place(expected["subprocesses"][0]["argv"].as_array().unwrap().last().unwrap().as_str().unwrap());
        let (launcher, prompt) = python.split_once(" --prompt ").map_or((python.as_str(), None), |(l, p)| (l, Some(p)));
        let launcher = launcher.rsplit_once("hangar-codex-tui").unwrap().1;
        let command = argv.last().unwrap();
        // O config.toml da fixture não fixa a janela: o pane pede o 1M padrão do Hangar.
        let wanted = format!("hangar-server codex-tui{launcher} --approval-policy never --sandbox danger-full-access{} \
            --config model_context_window=1000000 --config model_auto_compact_token_limit=900000 --config features.tool_suggest=false",
            prompt.map(|p| format!(" --prompt {p}")).unwrap_or_default());
        assert!(command.ends_with(&wanted), "{name}: {command}\nesperado no fim: {wanted}");
        let body = &raw["steps"][0]["body"];
        for field in ["provider", "headless", "tracked", "conta", "jsonl"] {
            assert_eq!(body[field], expected["steps"][0]["body"][field], "{name}: {field}");
        }
        assert_eq!(body["codex_home"].as_str().map(&place), expected["steps"][0]["body"]["codex_home"].as_str().map(&place));
        assert_eq!(std::fs::read_to_string(root.join("home/.codex/config.toml")).unwrap(),
            place(expected["files"]["<ROOT>/home/.codex/config.toml"]["created"]["text"].as_str().unwrap()), "{name}: pasta confiada");
        let order = events(&raw);
        let at = |e: &str| order.iter().position(|x| x == e).unwrap_or_else(|| panic!("{name}: {e} em {order:?}"));
        assert!(at("sessao.criar_etapa:preparar_comando") < at("sessao.criar_etapa:confiar_pasta")
            && at("sessao.criar_etapa:criar_terminal") < at("sessao.criada:terminal_criado"), "{name}: {order:?}");
    }

    // A primeira mensagem entra na fila durável com passo próprio (`recado`) antes do sidecar; o aquecimento sobe em segundo plano.
    let progress = open::Progress::track("cx");
    let (fixture, raw, specs, root, _dir) = run("create_codex_headless_default", json!({"initial_prompt": "comece"}));
    drop(progress);
    assert_eq!(raw["progress_seen"], json!(["recado"]), "o passo quando a abertura enfileira a primeira mensagem");
    let place = |text: &str| placed(&root, text);
    let expected = &fixture["result"];
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    let [spec] = specs.as_slice() else { panic!("um spec gravado") };
    let sidecar: Value = serde_json::from_slice(&std::fs::read(root.join("home/.hangar/codex-sessions/cx.json")).unwrap()).unwrap();
    let python = &expected["records"]["<ROOT>/home/.hangar/codex-sessions/cx.json"]["created"]["json"];
    assert_eq!(sidecar["key"], spec["key"], "a chave do sidecar é a do spec");
    for field in ["permission_mode", "headless", "thread_id", "jev", "cano"] { assert_eq!(sidecar[field], python[field], "{field}"); }
    assert_eq!(sidecar["codex_home"].as_str().map(&place), python["codex_home"].as_str().map(&place));
    let key = spec["key"].as_str().unwrap();
    let queue_dir = root.join("home/.claude/.hangar-queue");
    let (state_path, _) = crate::runtime::codex_terminal::queue_files(&queue_dir, key);
    let store = crate::runtime::queue::Store::open(&state_path, &queue_dir, crate::runtime::queue::State::new(key, 1, "cx", Vec::new())).unwrap();
    let rows = &store.state().rows;
    assert_eq!(rows.len(), 1, "a primeira mensagem fica na fila durável antes da subida em segundo plano");
    assert_eq!((&rows[0]["text"], &rows[0]["delivered"], &rows[0]["pre_transcript"]), (&json!("comece"), &json!(false), &json!(true)));
    let warmed = raw["runtime_requests"].as_array().unwrap();
    assert_eq!(warmed.len(), 1);
    assert_eq!((warmed[0]["op"].as_str(), warmed[0]["name"].as_str()), (Some("codex.aquecer_sem_terminal"), Some("cx")));
    let body = &raw["steps"][0]["body"];
    for field in ["provider", "headless", "tracked"] { assert_eq!(body[field], expected["steps"][0]["body"][field], "{field}"); }
    assert_eq!(body["conta"].as_str().map(&place), expected["steps"][0]["body"]["conta"].as_str().map(&place));
    let order = events(&raw);
    let at = |e: &str| order.iter().position(|x| x == e).unwrap_or_else(|| panic!("{e} em {order:?}"));
    assert!(at("sessao.criar_etapa:confiar_pasta") < at("sessao.criar_etapa:gravar_sidecar")
        && at("sessao.criar_etapa:gravar_sidecar") < at("sessao.criada:sidecar_gravado"),
        "confiar_pasta deve encerrar antes de gravar sidecar e anunciar: {order:?}");
}

/// Com o servidor fora, `hangar-server open` não tem como limpar o que o nome reusado deixou (grupo, `then`,
/// fila): recusa, em vez de a sessão nova nascer com o grupo e a fila da antiga.
#[test]
fn the_terminal_command_refuses_a_name_with_leftovers() {
    use open::OpenHost;
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    let host = local::LocalHost::new([("HOME".to_owned(), home.path().to_string_lossy().into_owned())].into(), None, crate::runtime_host::agent_prep());
    runtime.block_on(host.leave_old_group("par externo")).expect("nada ficou: abre");
    for left in [".hangar-pair/par-externo.json", ".hangar-chain/par-externo.json", ".hangar-queue/par-externo.jsonl"] {
        let path = home.path().join(".claude").join(left);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{}").unwrap();
        let error = runtime.block_on(host.leave_old_group("par externo")).err().unwrap_or_else(|| panic!("{left} ficou e abriu"));
        assert_eq!((error.status, error.code), (409, Some("session_open_name_needs_server")), "{left}");
        std::fs::remove_file(&path).unwrap();
    }
}

/// O passo da criação, pelo nome sanitizado da sessão nova: só quem abriu o registro o apaga (o
/// bastão acompanha a criação por dentro dele), e sem criação em curso não há passo.
#[test]
fn the_creation_progress_belongs_to_whoever_opened_it() {
    let name = "progresso teste";
    {
        let _outer = open::Progress::track(name);
        assert_eq!(open::progress("progresso-teste"), json!({"step": "preparando", "params": {}}));
        {
            let _inner = open::Progress::track(name);
            open::progress_step(name, "conta", json!({"conta": "b"}));
        }
        assert_eq!(open::progress(name), json!({"step": "conta", "params": {"conta": "b"}}), "o de dentro não apaga");
    }
    assert_eq!(open::progress(name), json!({"step": null, "params": {}}));
    open::progress_step(name, "criando", json!({}));
    assert_eq!(open::progress(name)["step"], Value::Null, "passo sem criação em curso não fica");
}

/// O bastão com resumo pelo modelo mostra esse passo (o mais longo, até 180 s), como o Python mostrava.
#[test]
fn the_baton_step_says_when_the_model_writes_the_summary() {
    assert_eq!(server::baton_step(&json!({"name": "b", "resumo_por_modelo": true})), "resumo_modelo");
    assert_eq!(server::baton_step(&json!({"name": "b"})), "resumo");
}

/// Duas aberturas do mesmo nome não correm juntas: a segunda é "nome em uso" até a primeira acabar.
#[test]
fn a_name_being_opened_is_in_use_until_the_open_ends() {
    let home = std::path::Path::new("/casa/de/teste/reserva");
    let first = open::NameClaim::take(home, "s1").unwrap();
    let error = open::NameClaim::take(home, "s1").err().expect("o mesmo nome em curso");
    assert_eq!((error.status, error.code), (409, Some("erro_nome_em_uso")));
    let _other_home = open::NameClaim::take(std::path::Path::new("/outra/casa"), "s1").expect("outra casa é outro nome");
    drop(first);
    open::NameClaim::take(home, "s1").expect("livre de novo depois");
}

/// Multiplexador que não responde não é "nome livre": a resolução recusa com o código do tmux fora.
#[cfg(target_os = "linux")]
#[test]
fn a_silent_multiplexer_does_not_free_the_name() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join("bin")).unwrap();
    crate::write_test_executable(&home.path().join("bin/tmux"), "#!/bin/sh\necho 'lost server' >&2\nexit 2\n");
    let error = local_facts(home.path(), &runtime).name_in_use("s1").unwrap_err();
    assert_eq!((error.status, error.code), (503, Some("erro_mux_indisponivel")));
}

/// O nome é conferido de novo no tmux logo antes de sair do grupo antigo: a sessão que nasceu
/// depois da resolução recusa sem efeito, e o tmux calado é 503, nunca "livre".
#[cfg(target_os = "linux")]
#[test]
fn the_name_is_checked_again_in_tmux_before_any_effect() {
    let (raw, _dir, _root) = run_contract("create_claude_terminal_default", |s| s["fakes"]["tmux_late_sessions"] = json!(["s1"]));
    assert_eq!(raw["steps"][0]["body"]["detail"]["code"], "erro_nome_em_uso", "{}", raw["steps"][0]["body"]);
    assert_eq!(raw["steps"][0]["status"], 409);
    let (raw, _dir, _root) = run_contract("create_claude_terminal_default", |s| s["fakes"]["tmux_new_session"] = json!({"silent": "all"}));
    assert_eq!((raw["steps"][0]["status"].clone(), raw["steps"][0]["body"]["detail"]["code"].clone()),
        (json!(503), json!("erro_mux_indisponivel")), "{}", raw["steps"][0]["body"]);
    let spawned = raw["subprocesses"].as_array().unwrap().iter().any(|p| p["argv"][0] == "new-session");
    assert!(!spawned, "nenhum new-session sem a conferência");
}

/// O convidado com login é achado pelo hash do token no `guests.json` (que é do Python), como no
/// `lookup_token`; arquivo ausente, ilegível ou com um convidado torto não deixa ninguém entrar.
#[test]
fn a_login_guest_is_found_by_the_token_hash() {
    let base = tempfile::tempdir().unwrap();
    let hash = |t: &str| ring::digest::digest(&ring::digest::SHA256, t.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(server::login_guest(base.path(), b"tok"), None);
    let guests = json!({"guests": [{"id": "g1", "name": "Ana", "token_hash": hash("tok"), "root": "/casa/ana", "sees_owner": false,
        "owner_sees": true}], "sessions": {}});
    std::fs::write(base.path().join("guests.json"), guests.to_string()).unwrap();
    assert_eq!(server::login_guest(base.path(), b"tok"), Some(server::LoginGuest { id: "g1".into(), name: "Ana".into(), root: "/casa/ana".into(), asks_approval: false }));
    assert_eq!(server::login_guest(base.path(), b"outro"), None);
    let mut broken = guests.clone();
    broken["guests"].as_array_mut().unwrap().push(json!({"id": "g2"}));
    std::fs::write(base.path().join("guests.json"), broken.to_string()).unwrap();
    assert_eq!(server::login_guest(base.path(), b"tok"), None, "um torto deixa o arquivo ilegível, como no Python");
}

/// Sem arquivo não há convidados; ilegível recusa, para a filha de convidado não nascer do dono.
#[test]
fn unreadable_guests_refuse_instead_of_reading_as_no_guests() {
    let base = tempfile::tempdir().unwrap();
    assert_eq!(server::read_guests(base.path()).unwrap(), None);
    std::fs::write(base.path().join("guests.json"), "{\"guests\": [").unwrap();
    let refused = server::read_guests(base.path()).unwrap_err();
    assert_eq!((refused.status, refused.code), (503, Some("erro_convidados_ilegivel")));
}

/// O dono da sessão do convidado vai ao `guests.json` como o `claim` do Python grava: entrada
/// `{"guest", "life"}`, o resto do arquivo intacto, 0600; ilegível não é sobrescrito; e espera a
/// `guests.lock` que o Python segura.
#[test]
fn the_guest_claim_writes_guests_json_under_the_shared_lock() {
    let base = tempfile::tempdir().unwrap();
    let file = base.path().join("guests.json");
    server::claim_guest(base.path(), "s1", "g1", None).unwrap();
    let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(written, json!({"guests": [], "sessions": {"s1": {"guest": "g1", "life": null}}}));
    let ana = json!({"id": "g1", "name": "Ana", "token_hash": "h", "root": "/casa/ana", "sees_owner": false, "owner_sees": true});
    std::fs::write(&file, json!({"guests": [ana], "sessions": {"velho": {"guest": "g1", "life": "t:1"}}}).to_string()).unwrap();
    server::claim_guest(base.path(), "s2", "g1", Some("t:5")).unwrap();
    let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(written, json!({"guests": [ana], "sessions": {"velho": {"guest": "g1", "life": "t:1"}, "s2": {"guest": "g1", "life": "t:5"}}}));
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    std::fs::write(&file, b"{torto").unwrap();
    assert!(server::claim_guest(base.path(), "s3", "g1", None).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"{torto", "ilegível fica como está");

    std::fs::write(&file, b"{}").unwrap();
    let lock = std::fs::OpenOptions::new().read(true).append(true).create(true).open(base.path().join("guests.lock")).unwrap();
    lock.lock().unwrap();
    let (done, wait) = std::sync::mpsc::channel();
    let dir = base.path().to_path_buf();
    let writer = std::thread::spawn(move || done.send(server::claim_guest(&dir, "s4", "g1", None).is_ok()).unwrap());
    assert!(wait.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "gravou com a trava do Python presa");
    drop(lock);
    assert_eq!(wait.recv_timeout(std::time::Duration::from_secs(30)), Ok(true));
    writer.join().unwrap();
    let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(written["sessions"]["s4"], json!({"guest": "g1", "life": null}));
}

/// A fila que a sessão morta deixou no nome sai antes do pane novo (o histórico do Rust a mostraria
/// como mensagens dela); a de outro nome fica.
#[test]
fn a_reused_name_does_not_inherit_the_dead_session_queue() {
    let base = tempfile::tempdir().unwrap();
    let queue = base.path().join(".hangar-queue");
    std::fs::create_dir_all(&queue).unwrap();
    for file in ["par-externo.jsonl", "par-externo.jsonl.tmp", "outra.jsonl"] { std::fs::write(queue.join(file), "{}\n").unwrap(); }
    server::forget_queue(base.path(), "par externo").unwrap();
    let left: Vec<String> = std::fs::read_dir(&queue).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["outra.jsonl"]);
    server::forget_queue(base.path(), "nenhuma").expect("sem fila é nada a apagar");
}

/// O vínculo `then` (`ThenLink`, `.hangar-chain/<nome>.json`) da sessão morta sai com o nome reusado,
/// como `ThenLink(name).clear()`; o de outro nome fica.
#[test]
fn a_reused_name_does_not_inherit_the_dead_session_then_link() {
    let base = tempfile::tempdir().unwrap();
    let chain = base.path().join(".hangar-chain");
    std::fs::create_dir_all(&chain).unwrap();
    for file in ["par-externo.json", "par-externo.json.tmp", "outra.json"] { std::fs::write(chain.join(file), "{}").unwrap(); }
    server::forget_queue(base.path(), "par externo").unwrap();
    let left: Vec<String> = std::fs::read_dir(&chain).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["outra.json"]);
}

/// B2: o loop da sessão morta sai com o nome reusado; a nova não acorda com a volta da antiga.
#[test]
fn a_reused_name_does_not_inherit_the_dead_session_loop() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join(".hangar-loop");
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["par-externo.json", "par-externo.tmp", "outra.json"] { std::fs::write(dir.join(file), "{}").unwrap(); }
    server::forget_queue(base.path(), "par externo").unwrap();
    let left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["outra.json"]);
}

/// O provedor lembrado vai ao `runtime-config.json` sem mexer no resto dele; o mesmo valor não regrava
/// e o arquivo ilegível fica como está, com a falha devolvida.
#[test]
fn the_remembered_provider_keeps_the_rest_of_the_runtime_config() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("runtime-config.json");
    server::remember_provider(home.path(), "claude").unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap(), json!({"last_session_provider": "claude"}));
    std::fs::write(&file, json!({"scan_roots": "~/a", "last_session_provider": "codex", "nested": {"x": [1]}}).to_string()).unwrap();
    server::remember_provider(home.path(), "claude").unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap(),
        json!({"scan_roots": "~/a", "last_session_provider": "claude", "nested": {"x": [1]}}));
    std::fs::write(&file, "{quebrado").unwrap();
    assert!(server::remember_provider(home.path(), "claude").is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{quebrado");
}

/// O `backend/.env` que o pydantic do Python lê (sem exportar) vale para a abertura do Rust: a
/// variável do processo vence a do arquivo, e só as `CP_*` entram.
#[test]
fn the_server_env_reads_the_backend_dotenv_like_python() {
    use std::collections::BTreeMap;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".env");
    std::fs::write(&file, "CP_SCAN_ROOTS=~/a,~/b\nexport CP_CLAUDE_FUNCTION_HOOKS=\"on\"\nCP_AUTH_TOKEN=velho\nOUTRA=x\n# CP_X=y\n").unwrap();
    let process: BTreeMap<String, String> = [("CP_AUTH_TOKEN", "novo"), ("HOME", "/h")].map(|(k, v)| (k.to_owned(), v.to_owned())).into();
    let env = server::server_env(process, &file);
    assert_eq!(env.get("CP_SCAN_ROOTS").map(String::as_str), Some("~/a,~/b"));
    assert_eq!(env.get("CP_CLAUDE_FUNCTION_HOOKS").map(String::as_str), Some("on"));
    assert_eq!(env.get("CP_AUTH_TOKEN").map(String::as_str), Some("novo"), "o processo vence o arquivo");
    assert!(!env.contains_key("OUTRA") && !env.contains_key("CP_X"), "{env:?}");
    assert_eq!(server::server_env(BTreeMap::new(), &dir.path().join("ausente")), BTreeMap::new());
}

/// Um cenário de `cases.rs` pelo lado Rust do harness, com `patch` no cenário e os repositórios Git dele
/// inicializados. Devolve o resultado e a raiz (viva enquanto o `TempDir` viver).
#[cfg(target_os = "linux")]
fn run_contract(name: &str, patch: impl FnOnce(&mut Value)) -> (Value, tempfile::TempDir, PathBuf) {
    run_contract_with(name, patch, |_| {})
}

/// `run_contract` com `before` mexendo na raiz pronta, logo antes da abertura.
#[cfg(target_os = "linux")]
fn run_contract_with(name: &str, patch: impl FnOnce(&mut Value), before: impl FnOnce(&std::path::Path)) -> (Value, tempfile::TempDir, PathBuf) {
    let (scenario, dir, root, env) = contract_setup(name, patch);
    before(&root);
    let raw = test_runtime().block_on(contract::run(&scenario, &root, env));
    (raw, dir, root)
}

/// A raiz pronta de um cenário (arquivos, repositórios e o que o harness monta) e o ambiente da abertura.
#[cfg(target_os = "linux")]
fn contract_setup(name: &str, patch: impl FnOnce(&mut Value)) -> (Value, tempfile::TempDir, PathBuf, std::collections::BTreeMap<String, String>) {
    let mut fixture = cases::named(name);
    patch(&mut fixture["scenario"]);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    materialize(&fixture, &root);
    for repo in fixture["scenario"]["state"]["git_repos"].as_array().into_iter().flatten() {
        let path = contract::place(repo["path"].as_str().unwrap(), &root);
        for (file, text) in repo["files"].as_object().into_iter().flatten() {
            std::fs::write(std::path::Path::new(&path).join(file), text.as_str().unwrap()).unwrap();
        }
        for args in [&["init", "-q", "-b", "main"][..], &["add", "-A"], &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]] {
            assert!(std::process::Command::new("git").arg("-C").arg(&path).args(args).status().unwrap().success());
        }
    }
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    contract::prepare(&fixture["scenario"], &root, &repo).unwrap();
    let env = [("HOME", root.join("home")), ("PATH", root.join("bin")), ("CP_AUTH_TOKEN", "t".into())]
        .map(|(k, v)| (k.to_owned(), v.to_string_lossy().into_owned())).into_iter().collect();
    (fixture["scenario"].clone(), dir, root, env)
}

// ── reserva pré-aquecida: adoção no POST ──────────────────────────────────────────────────────────

/// O lançador da reserva nos testes da adoção: o plano monta o spec na pasta pedida com o nome `name`, e
/// o `spawn` sobe um processo que se apresenta como o cano da chave (`--escuta` e o log dela), sem `claude`.
#[cfg(target_os = "linux")]
struct ReserveLauncher { home: PathBuf, name: String, children: std::sync::Mutex<Vec<std::process::Child>>,
    /// O cenário e o ambiente com que o plano resolve o pedido da reserva, como a abertura resolveria.
    scenario: Value, root: PathBuf, env: std::collections::BTreeMap<String, String>, plans: std::sync::atomic::AtomicUsize }

#[cfg(target_os = "linux")]
impl crate::prewarm::Launcher for ReserveLauncher {
    fn new_session_id(&self) -> String { open::uuid4(&crate::mods::state::random_hex(16)) }

    fn plan<'a>(&'a self, request: &'a SessionOpenRequest, sid: &'a str)
        -> futures_util::future::BoxFuture<'a, Result<crate::prewarm::Planned, OpenError>> {
        Box::pin(async move {
            self.plans.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let config_dir = self.home.join(".claude");
            let resolved = contract::resolve_request(&self.scenario, &self.root, self.env.clone(), request.clone()).await?;
            let mut spec = resolved.spec;
            spec.name = self.name.clone();
            spec.conversation = Some(sid.into());
            let launch = crate::runtime::claude_launch::Launch { program: vec!["claude".into(), "--model".into(), spec.model.clone().unwrap_or_default()],
                env: std::collections::BTreeMap::new() };
            Ok(crate::prewarm::Planned { fingerprint: crate::prewarm::fingerprint(&launch, &request.cwd), session_id: sid.into(),
                home: self.home.clone(), account: crate::accounts::AccountKey::new(crate::accounts::Provider::Claude, &config_dir).unwrap(),
                config_dir, launch, spec, previous_non_plan: resolved.previous_non_plan, settings: None })
        })
    }

    fn spawn<'a>(&'a self, planned: &'a crate::prewarm::Planned, sidecar_dir: &'a std::path::Path)
        -> futures_util::future::BoxFuture<'a, Result<crate::prewarm::Spawned, OpenError>> {
        Box::pin(async move {
            let log = sidecar_dir.join(format!("cano-{}.log", &planned.spec.key[..16]));
            let child = std::process::Command::new("sh").args(["-c", "sleep 60; :", "cano", "--escuta", "x", "--log"]).arg(&log)
                .spawn().unwrap();
            let mut extra = serde_json::Map::new();
            // A marca que a abertura relê: a mesma função, a mesma conta (a padrão).
            if let Some(stamp) = crate::runtime::gateway::claude_config_stamp(None) { extra.insert("config_marca".into(), json!(stamp)); }
            let cano = crate::runtime::process::Cano { pid: child.id(), escuta: "unix:/nao-existe.sock".into(), token: "segredo-do-cano".into(),
                ts: 0.0, versao: 2, extra };
            self.children.lock().unwrap().push(child);
            Ok(crate::prewarm::Spawned { cano, guard: None })
        })
    }
}

#[cfg(target_os = "linux")]
impl Drop for ReserveLauncher {
    fn drop(&mut self) {
        for child in self.children.get_mut().unwrap().iter_mut() { let _ = child.kill(); let _ = child.wait(); }
    }
}

/// Os processos da reserva vistos pelo `Store`: vivos até o `kill`, que só anota.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct ReserveProcs { killed: std::sync::Mutex<Vec<u32>> }

#[cfg(target_os = "linux")]
impl crate::prewarm::Processes for ReserveProcs {
    fn alive<'a>(&'a self, cano: &'a crate::runtime::process::Cano, _key: &'a str) -> futures_util::future::BoxFuture<'a, bool> {
        Box::pin(async move { !self.killed.lock().unwrap().contains(&cano.pid) })
    }
    fn kill<'a>(&'a self, cano: &'a crate::runtime::process::Cano, _key: &'a str, _dir: &'a std::path::Path)
        -> futures_util::future::BoxFuture<'a, Result<(), &'static str>> {
        Box::pin(async move { self.killed.lock().unwrap().push(cano.pid); Ok(()) })
    }
}

/// O `Store` do servidor sobre a casa do cenário, com uma reserva de nome `name` na pasta `cwd`.
#[cfg(target_os = "linux")]
struct ReserveWorld { store: std::sync::Arc<crate::prewarm::Store>, procs: std::sync::Arc<ReserveProcs>,
    diary: std::sync::Arc<std::sync::Mutex<Vec<Value>>>, launcher: ReserveLauncher, reserve: crate::prewarm::Ticket,
    key: String, session_id: String, pid: u32 }

#[cfg(target_os = "linux")]
impl ReserveWorld {
    fn new(runtime: &tokio::runtime::Runtime, root: &std::path::Path, name: &str, cwd: &str, scenario: &Value,
           env: &std::collections::BTreeMap<String, String>) -> Self {
        let home = root.join("home");
        let (procs, diary) = (std::sync::Arc::new(ReserveProcs::default()), std::sync::Arc::new(std::sync::Mutex::new(Vec::new())));
        let sink = diary.clone();
        let store = std::sync::Arc::new(crate::prewarm::Store::new(home.join(".hangar/prewarm"), home.join(".hangar/claude-headless"),
            procs.clone(), std::sync::Arc::new(move |event| sink.lock().unwrap().push(event))));
        let launcher = ReserveLauncher { home: home.clone(), name: name.into(), children: Default::default(), scenario: scenario.clone(),
            root: root.to_owned(), env: env.clone(), plans: Default::default() };
        let request = SessionOpenRequest { cwd: cwd.into(), provider: Some("claude".into()), headless: Some(true), ..Default::default() };
        let reserve = runtime.block_on(store.reserve(&launcher, &request, "tela-1")).unwrap();
        let key = reserve.id.clone();
        let pid = launcher.children.lock().unwrap()[0].id();
        let receipt: Value = serde_json::from_slice(&std::fs::read(home.join(format!(".hangar/prewarm/{key}.json"))).unwrap()).unwrap();
        let session_id = receipt["session_id"].as_str().unwrap().to_owned();
        Self { store, procs, diary, launcher, reserve, key, session_id, pid }
    }
    fn killed(&self) -> Vec<u32> { self.procs.killed.lock().unwrap().clone() }
    fn events(&self, etapa: &str) -> Vec<Value> { self.diary.lock().unwrap().iter().filter(|e| e["etapa"] == etapa).cloned().collect() }
}

/// O resultado da adoção que o `POST` deixou no diário da criação.
#[cfg(target_os = "linux")]
fn prewarm_outcome(raw: &Value) -> Value {
    raw["diary"].as_array().unwrap().iter().find(|e| e["evento"] == "sessao.criar_prewarm").map_or(Value::Null, |e| e["resultado"].clone())
}

/// Um `POST` do cenário com o `Store` da reserva; `prewarm` no passo quando `adopt`.
#[cfg(target_os = "linux")]
fn run_with_reserve(fixture: &str, patch: impl FnOnce(&mut Value), name: &str, adopt: bool) -> (Value, ReserveWorld, tempfile::TempDir, PathBuf) {
    let (mut scenario, dir, root, env) = contract_setup(fixture, patch);
    let runtime = test_runtime();
    let cwd = contract::place(scenario["steps"][0]["json"]["cwd"].as_str().unwrap(), &root);
    let world = ReserveWorld::new(&runtime, &root, name, &cwd, &scenario, &env);
    if adopt { scenario["steps"][0]["json"]["prewarm"] = json!(world.reserve.id); }
    let raw = runtime.block_on(contract::run_with(&scenario, &root, env, Some(world.store.clone())));
    (raw, world, dir, root)
}

/// Reserva da mesma impressão: a sessão nasce com a chave, a conversa e o processo da reserva (o sidecar
/// aponta o cano vivo, então a subida conecta sem subir outro), e o recibo sai.
#[cfg(target_os = "linux")]
#[test]
fn a_matching_reserve_is_adopted_with_its_key_conversation_and_process() {
    let (raw, world, _dir, root) = run_with_reserve("create_claude_headless_default",
        |s| { s["steps"][0]["json"].as_object_mut().unwrap().remove("name"); }, "proj", true);
    let step = &raw["steps"][0];
    assert_eq!((step["status"].clone(), step["body"]["name"].clone()), (json!(200), json!("proj")), "{}", step["body"]);
    assert!(step["body"]["jsonl"].as_str().unwrap().ends_with(&format!("{}.jsonl", world.session_id)), "{}", step["body"]["jsonl"]);
    let home = root.join("home");
    let sidecar: Value = serde_json::from_slice(&std::fs::read(home.join(".hangar/claude-headless/proj.json")).unwrap()).unwrap();
    assert_eq!((sidecar["key"].as_str(), sidecar["session_id"].as_str()), (Some(world.key.as_str()), Some(world.session_id.as_str())));
    assert_eq!((sidecar["cano"]["pid"].as_u64(), sidecar["cano"]["token"].as_str()), (Some(u64::from(world.pid)), Some("segredo-do-cano")));
    assert_eq!(crate::runtime::process::liveness(world.pid, &world.key), crate::runtime::process::Liveness::Ours,
        "o cano gravado é o vivo da reserva: a subida conecta em vez de subir outro");
    assert_eq!(world.launcher.children.lock().unwrap().len(), 1, "nenhum processo além do da reserva");
    assert_eq!(world.launcher.plans.load(std::sync::atomic::Ordering::SeqCst), 1, "a adoção compara o spec guardado, sem planejar de novo");
    assert!(home.join(format!(".hangar/session-specs/{}.json", world.key)).exists(), "o registro tem a chave da reserva");
    assert!(world.store.is_empty() && !home.join(format!(".hangar/prewarm/{}.json", world.key)).exists(), "adotada, o recibo sai");
    assert!(world.killed().is_empty(), "a adoção não mata o processo");
    assert_eq!(world.events("adotada").len(), 1);
    assert_eq!(prewarm_outcome(&raw), "adotada");
    assert_eq!(raw["runtime_requests"], json!([{"op": "claude_headless.acordar", "name": "proj"}]));
}

/// Spec resolvido diferente do da reserva (outro modelo): a reserva sai e a abertura é a de sempre, com
/// chave e conversa novas e sem `cano` no sidecar; o nome que a reserva segurava fica para ela.
#[cfg(target_os = "linux")]
#[test]
fn a_reserve_with_another_model_is_discarded_and_the_open_is_cold() {
    let (raw, world, _dir, root) = run_with_reserve("create_claude_headless_default", |s| {
        s["steps"][0]["json"].as_object_mut().unwrap().remove("name");
        s["steps"][0]["json"]["model"] = json!("opus");
    }, "proj", true);
    let step = &raw["steps"][0];
    assert_eq!((step["status"].clone(), step["body"]["name"].clone()), (json!(200), json!("proj")), "{}", step["body"]);
    let sidecar: Value = serde_json::from_slice(&std::fs::read(root.join("home/.hangar/claude-headless/proj.json")).unwrap()).unwrap();
    assert_ne!(sidecar["key"].as_str(), Some(world.key.as_str()));
    assert_ne!(sidecar["session_id"].as_str(), Some(world.session_id.as_str()));
    assert!(sidecar.get("cano").is_none(), "sem cano: a subida sobe o processo pelo spec");
    assert_eq!(world.killed(), vec![world.pid]);
    assert!(world.store.is_empty());
    assert_eq!(prewarm_outcome(&raw), "descartada:impressao");
}

/// Dois `POST` com a mesma reserva ao mesmo tempo: só um a tira; o outro abre frio.
#[cfg(target_os = "linux")]
#[test]
fn two_opens_with_the_same_reserve_only_one_takes_it() {
    let (scenario, _dir, root, env) = contract_setup("create_claude_headless_default", |_| {});
    let runtime = test_runtime();
    let cwd = contract::place(scenario["steps"][0]["json"]["cwd"].as_str().unwrap(), &root);
    let world = ReserveWorld::new(&runtime, &root, "proj", &cwd, &scenario, &env);
    let ask = || SessionOpenRequest { cwd: cwd.clone(), ..Default::default() };
    let (mut first, mut second) = (ask(), ask());
    let (a, b) = runtime.block_on(async {
        tokio::join!(adopt::Adopting::take(world.store.clone(), &world.reserve.id, &mut first),
            adopt::Adopting::take(world.store.clone(), &world.reserve.id, &mut second))
    });
    assert_eq!([a.reserve().is_some(), b.reserve().is_some()].iter().filter(|took| **took).count(), 1);
    let (taker, other) = if a.reserve().is_some() { (a, b) } else { (b, a) };
    assert_eq!(runtime.block_on(other.finish("proj", None))["resultado"], "descartada:ausente");
    assert_eq!(runtime.block_on(taker.finish("proj", None))["resultado"], "descartada:nao_adotada", "tirada e não adotada, sai");
    assert_eq!(world.killed(), vec![world.pid]);
}

/// `POST` com `prewarm: "client:<id>"` enquanto a reserva ainda está subindo ou recém-pronta adota a
/// reserva desse cliente sem exigir o id dela antes; pedido fora do escopo falha rápido sem esperar.
#[cfg(target_os = "linux")]
#[test]
fn adopting_client_prefix_takes_matching_reserve_and_rejects_out_of_scope_fast() {
    let (scenario, _dir, root, env) = contract_setup("create_claude_headless_default", |_| {});
    let runtime = test_runtime();
    let cwd = contract::place(scenario["steps"][0]["json"]["cwd"].as_str().unwrap(), &root);
    let world = ReserveWorld::new(&runtime, &root, "proj", &cwd, &scenario, &env);
    // Fora do escopo (worktree) falha imediatamente sem consumir a reserva.
    let mut out_of_scope = SessionOpenRequest { cwd: cwd.clone(), branch: Some("feat".into()), ..Default::default() };
    let rejected = runtime.block_on(adopt::Adopting::take(world.store.clone(), "client:tela-1", &mut out_of_scope));
    assert!(rejected.reserve().is_none());
    assert_eq!(runtime.block_on(rejected.finish("proj", None))["resultado"], "descartada:fora_do_escopo");
    assert!(!world.store.is_empty(), "reserva não foi tocada pelo pedido fora do escopo");
    // Dentro do escopo sem nome: adota pela identificação do cliente e herda o nome da reserva.
    let mut matching = SessionOpenRequest { cwd: cwd.clone(), ..Default::default() };
    let adopting = runtime.block_on(adopt::Adopting::take(world.store.clone(), "client:tela-1", &mut matching));
    assert!(adopting.reserve().is_some());
    assert_eq!(matching.name.as_deref(), Some("proj"));
    assert_eq!(runtime.block_on(adopting.finish("proj", None))["resultado"], "descartada:nao_adotada");
    assert_eq!(world.killed(), vec![world.pid]);
}

/// `POST` com `prewarm: "client:<id>"` para outra pasta descarta a reserva sem herdar o nome da pasta anterior.
#[cfg(target_os = "linux")]
#[test]
fn adopting_client_prefix_with_other_cwd_discards_without_stealing_name() {
    let (scenario, _dir, root, env) = contract_setup("create_claude_headless_default", |_| {});
    let runtime = test_runtime();
    let cwd = contract::place(scenario["steps"][0]["json"]["cwd"].as_str().unwrap(), &root);
    let world = ReserveWorld::new(&runtime, &root, "proj", &cwd, &scenario, &env);
    let mut other_folder = SessionOpenRequest { cwd: root.join("outro-repo").to_string_lossy().into_owned(), ..Default::default() };
    let adopting = runtime.block_on(adopt::Adopting::take(world.store.clone(), "client:tela-1", &mut other_folder));
    assert!(adopting.reserve().is_none());
    assert!(other_folder.name.is_none(), "abertura fria em outra pasta não pode herdar o nome da reserva antiga");
    assert_eq!(runtime.block_on(adopting.finish("outro-repo", None))["resultado"], "descartada:pasta_diferente");
    assert_eq!(world.killed(), vec![world.pid]);
}

/// `POST` com `prewarm` e worktree: a impressão é da pasta de origem, mas o processo rodaria nela enquanto o
/// sidecar aponta a worktree. A reserva sai na tirada e a abertura é a fria, sem o `cano` dela.
#[cfg(target_os = "linux")]
#[test]
fn an_open_with_a_worktree_discards_the_reserve_and_opens_cold() {
    let (raw, world, _dir, root) = run_with_reserve("create_worktree_new_branch",
        |s| { s["steps"][0]["json"]["headless"] = json!(true); }, "proj", true);
    let step = &raw["steps"][0];
    assert_eq!(step["status"], json!(200), "{}", step["body"]);
    assert_eq!(prewarm_outcome(&raw), "descartada:fora_do_escopo");
    assert_eq!(world.killed(), vec![world.pid]);
    assert!(world.store.is_empty());
    let name = step["body"]["name"].as_str().unwrap();
    let sidecar: Value = serde_json::from_slice(&std::fs::read(root.join(format!("home/.hangar/claude-headless/{name}.json"))).unwrap()).unwrap();
    assert_ne!(sidecar["key"].as_str(), Some(world.key.as_str()));
    assert!(sidecar.get("cano").is_none(), "sem cano: a subida sobe o processo na worktree");
}

/// A conferência antes de gravar recusa a reserva quando a abertura tem worktree ou outra pasta.
#[cfg(target_os = "linux")]
#[test]
fn confirm_refuses_a_reserve_when_the_open_has_a_worktree() {
    let (scenario, _dir, root, env) = contract_setup("create_claude_headless_default", |_| {});
    let runtime = test_runtime();
    let cwd = contract::place(scenario["steps"][0]["json"]["cwd"].as_str().unwrap(), &root);
    let world = ReserveWorld::new(&runtime, &root, "proj", &cwd, &scenario, &env);
    let mut request = SessionOpenRequest { cwd: cwd.clone(), ..Default::default() };
    let mut adopting = runtime.block_on(adopt::Adopting::take(world.store.clone(), &world.reserve.id, &mut request));
    assert!(adopting.reserve().is_some());
    assert!(!adopting.was_adopted(), "tirada não é adotada");
    let meta = json!({"cwd": cwd, "key": world.key, "name": "proj", "session_id": world.session_id});
    let mut spec = record::claude_from_meta(&meta, "proj", 0.0).unwrap();
    spec.worktree = Some(WorktreeSpec { branch: "feat".into(), new_branch: true, base: None, path: Some(cwd.clone()), fresh: false, origin: None });
    assert!(!runtime.block_on(adopting.confirm(&spec)));
    assert!(!adopting.was_adopted(), "a abertura que descartou a reserva não conta como pré-aquecida");
    assert_eq!(runtime.block_on(adopting.finish("proj", None))["resultado"], "descartada:pasta_diferente");
    assert_eq!(world.killed(), vec![world.pid]);
}

/// Nome digitado igual ao de uma reserva viva (de outra tela, outra impressão): abre sem 409 e a reserva sai.
#[cfg(target_os = "linux")]
#[test]
fn an_open_named_like_a_live_reserve_opens_and_the_reserve_goes() {
    let (raw, world, _dir, _root) = run_with_reserve("create_claude_headless_default", |_| {}, "s1", false);
    let step = &raw["steps"][0];
    assert_eq!((step["status"].clone(), step["body"]["name"].clone()), (json!(200), json!("s1")), "{}", step["body"]);
    assert!(world.store.is_empty());
    assert_eq!(world.killed(), vec![world.pid]);
    assert!(world.events("descartada").iter().any(|e| e["motivo"] == "nome_pedido"), "{:?}", world.events("descartada"));
}

/// O nome derivado da pasta que só uma reserva segura é o da abertura do dono (a reserva sai depois);
/// a resolução da própria reserva desvia dele, e a reserva já adotada conta como abertura comum.
#[test]
fn a_derived_name_held_only_by_a_reserve_belongs_to_the_owner_open() {
    let (_, mut fixture) = create_fixtures().into_iter().find(|(n, _)| n == "create_claude_terminal_default").unwrap();
    let cwd = "<ROOT>/work/so-na-reserva";
    let step = fixture["scenario"]["steps"][0]["json"].as_object_mut().unwrap();
    step.remove("name");
    step.insert("cwd".into(), json!(cwd));
    fixture["scenario"]["state"]["dirs"] = json!([cwd]);
    let claim = open::NameClaim::reserve(std::path::Path::new("/outra-casa"), "so-na-reserva").unwrap();
    let mut request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    let name = |request: &SessionOpenRequest| resolve::resolve_open(request, &OWNER, &FixtureFacts::of(&fixture)).unwrap().spec.name;
    assert_eq!(name(&request), "so-na-reserva-2", "a resolução da reserva desvia de outra reserva");
    request.take_reserved_name = true;
    assert_eq!(name(&request), "so-na-reserva");
    claim.promote();
    assert_eq!(name(&request), "so-na-reserva-2", "adotada, é uma abertura em curso");
}

/// Em Pi, omp e Kimi: o prompt inicial entra na fila durável da sessão (a do `PromptQueue`, que
/// entrega quando o agente fica pronto), carimbado antes da conversa existir, como o bastão fazia.
/// Pane que não nasce não deixa a entrada para trás.
#[cfg(target_os = "linux")]
#[test]
fn the_initial_prompt_of_pi_omp_and_kimi_waits_in_the_durable_queue() {
    for name in ["create_pi_terminal", "create_omp_terminal", "create_kimi_terminal"] {
        let (raw, _dir, root) = run_contract(name, |s| s["steps"][0]["json"]["initial_prompt"] = json!("-leia o plano"));
        assert_eq!(raw["steps"][0]["status"], 200, "{name}: {}", raw["steps"][0]["body"]);
        let session = raw["steps"][0]["body"]["name"].as_str().unwrap();
        let text = std::fs::read_to_string(root.join(format!("home/.claude/.hangar-queue/{session}.jsonl"))).unwrap_or_default();
        let rows: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(rows.len(), 1, "{name}: {text}");
        assert_eq!((&rows[0]["text"], &rows[0]["delivered"], &rows[0]["pre_transcript"]), (&json!("-leia o plano"), &json!(false), &json!(true)), "{name}");
        assert!(rows[0]["id"].as_str().is_some_and(|id| id.len() == 32) && rows[0]["ts"].as_f64().is_some(), "{name}: {}", rows[0]);
        assert!(raw["steps"][0]["body"]["avisos"].as_array().unwrap().is_empty(), "{name}: entregue não avisa");
    }
    let (raw, _dir, root) = run_contract("create_pi_terminal", |s| {
        s["steps"][0]["json"]["initial_prompt"] = json!("oi");
        s["fakes"]["tmux_new_session"] = json!({"rc": 1, "stderr": "boom"});
    });
    assert_ne!(raw["steps"][0]["status"], 200);
    assert!(!root.join("home/.claude/.hangar-queue/p1.jsonl").exists(), "pane que não nasceu deixou a fila");
}

/// A abertura refaz os links antes de Pi/Kimi sem precisar de Python instalado.
#[cfg(target_os = "linux")]
#[test]
fn skills_are_ready_without_python_for_pi_and_kimi_only() {
    for (name, runs) in [("create_pi_terminal", true), ("create_kimi_terminal", true), ("create_omp_terminal", false)] {
        let (raw, _dir, root) = run_contract_with(name, |_| {}, |root| {
            for path in ["home/.claude/skills/fixture", "home/.pi/agent", "home/.kimi-code"] {
                std::fs::create_dir_all(root.join(path)).unwrap();
            }
            std::fs::write(root.join("home/.claude/skills/fixture/SKILL.md"), "fixture").unwrap();
            std::fs::remove_dir_all(root.join(".harness/backend/.venv")).unwrap();
        });
        assert_eq!(raw["steps"][0]["status"], 200, "{name}: {}", raw["steps"][0]["body"]);
        assert_eq!(root.join("home/.pi/agent/skills-bridge/fixture/SKILL.md").is_file(), runs, "{name}");
        assert_eq!(root.join("home/.kimi-code/skills-bridge/fixture/SKILL.md").is_file(), runs, "{name}");
    }
}

/// Sem o registro a sessão não tem como ser reaberta nem reconhecida pela chave: falhar ao gravá-lo é
/// falha da abertura, antes do pane, e a worktree que ela criou é desfeita.
#[cfg(target_os = "linux")]
#[test]
fn an_unwritten_record_fails_the_open_before_the_pane() {
    let block = |root: &std::path::Path| {
        std::fs::create_dir_all(root.join("home/.hangar")).unwrap();
        std::fs::write(root.join("home/.hangar/session-specs"), "não é pasta").unwrap();
    };
    let (raw, _dir, _root) = run_contract_with("create_claude_terminal_default", |_| {}, block);
    assert_eq!((raw["steps"][0]["status"].clone(), raw["steps"][0]["body"]["detail"]["code"].clone()),
        (json!(500), json!("erro_criacao_sessao")), "{}", raw["steps"][0]["body"]);
    assert!(!raw["subprocesses"].as_array().unwrap().iter().any(|p| p["argv"][0] == "new-session"), "nenhum pane sem registro");
    let (raw, _dir, root) = run_contract_with("create_worktree_new_branch", |_| {}, block);
    assert_eq!(raw["steps"][0]["status"], 500, "{}", raw["steps"][0]["body"]);
    let repo = contract::place("<ROOT>/home/pessoal/repo", &root);
    let branches = std::process::Command::new("git").args(["-C", &repo, "branch", "--list"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&branches.stdout).trim(), "* main", "a branch criada sai junto");
}

/// A worktree criada guarda a pasta de onde saiu: a subida volta para ela se a worktree for apagada.
#[cfg(target_os = "linux")]
#[test]
fn the_new_worktree_records_where_it_came_from() {
    let (raw, _dir, root) = run_contract_with("create_worktree_new_branch", |_| {}, |_| {});
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    let spec = std::fs::read_dir(root.join("home/.hangar/session-specs")).unwrap()
        .map(|entry| serde_json::from_slice::<Value>(&std::fs::read(entry.unwrap().path()).unwrap()).unwrap())
        .find(|spec| spec["name"] == "s1").expect("o registro da sessão");
    let repo = contract::place("<ROOT>/home/pessoal/repo", &root);
    assert_eq!(spec["worktree"]["origin"], json!(repo));
    assert_ne!(spec["cwd"], json!(repo), "a sessão nasce na worktree, não na origem");
}

/// A conta do Hangar fica sob a guarda compartilhada desde a reconciliação até o pane: a exclusão da
/// conta (exclusiva) não passa no meio. Com a trava das contas presa por fora, a reconciliação espera
/// dentro da abertura; quem segura a trava confere a guarda nesse instante e só então solta.
#[cfg(target_os = "linux")]
#[test]
fn the_account_guard_covers_the_preparation() {
    let mut holder = None;
    let (raw, _dir, root) = run_contract_with("create_claude_terminal_hangar_account", |_| {}, |root| {
        let home = root.join("home");
        let script = format!(concat!("exec 9>>'{h}/.hangar-contas.lock'; flock -x 9; echo segurando; i=0\n",
            "while [ $i -lt 600 ]; do for f in '{h}'/.hangar/account-locks/*.lock; do\n",
            "  [ -e \"$f\" ] && ! flock -n -x \"$f\" true && {{ echo presa > '{h}/guarda'; exit 0; }}\n",
            "done; i=$((i+1)); sleep 0.05; done; echo livre > '{h}/guarda'\n"), h = home.display());
        let mut child = std::process::Command::new("sh").arg("-c").arg(script).stdout(std::process::Stdio::piped()).spawn().unwrap();
        // A linha só sai com a trava já presa: é o sinal de que a abertura pode começar.
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut line).unwrap();
        assert_eq!(line, "segurando\n");
        holder = Some(child);
    });
    holder.unwrap().wait().unwrap();
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    assert_eq!(std::fs::read_to_string(root.join("home/guarda")).unwrap(), "presa\n", "a guarda da conta estava livre na reconciliação");
}

/// U9(c): a abertura reconcilia a pasta que conferiu sob a guarda (o `config_dir`), também fora do HOME,
/// como as que o `CP_CLAUDE_CONFIG_DIRS` lista; nada nasce em `~/.claude-<nome>`.
#[cfg(target_os = "linux")]
#[test]
fn the_opening_reconciles_the_config_dir_it_checked() {
    let (mut scenario, _dir, root, mut env) = contract_setup("create_claude_terminal_hangar_account", |_| {});
    let outside = root.join("fora/.claude-conta2");
    std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
    std::fs::rename(root.join("home/.claude-conta2"), &outside).unwrap();
    env.insert("CP_CLAUDE_CONFIG_DIRS".into(), format!("conta2:{}", outside.display()));
    scenario["steps"][0]["json"]["config_dir"] = json!(outside.display().to_string());
    let raw = test_runtime().block_on(contract::run(&scenario, &root, env));
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    let project = hangar_workspace::worktrees::sanitize_cwd(&root.join("work/proj").to_string_lossy());
    assert_eq!(std::fs::read_link(outside.join(format!("projects/{project}/memory"))).unwrap(),
        root.join(format!("home/.claude/projects/{project}/memory")), "a pasta conferida foi reconciliada");
    assert!(std::fs::symlink_metadata(root.join("home/.claude-conta2")).is_err(), "nada nasce no HOME");
}

/// H35/K02: a guarda da conta segue presa quando o pane nasce, não só durante a reconciliação.
#[cfg(target_os = "linux")]
#[test]
fn the_account_guard_is_still_held_when_the_pane_is_born() {
    let (raw, _dir, _root) = run_contract_with("create_claude_terminal_hangar_account",
        |s| s["fakes"]["guard_probe"] = json!("<ROOT>/home/.claude-conta2"), |_| {});
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    assert_eq!(raw["guard_at_new_session"], json!(true), "a guarda da conta estava livre quando o pane nasceu");
}

/// K01: os avisos da reconciliação vêm antes dos da abertura.
#[cfg(target_os = "linux")]
#[test]
fn the_reconciliation_warnings_come_before_the_opening_ones() {
    let (raw, _dir, _root) = run_contract_with("create_claude_terminal_hangar_account", |_| {}, |root| {
        std::fs::write(root.join("home/.claude/CLAUDE.md"), "# regras").unwrap();
        std::fs::write(root.join("home/.claude-conta2/CLAUDE.md"), "# editado na conta").unwrap();
        std::fs::write(root.join("home/.claude-conta2/settings.json"), r#"{"model": "gpt-6"}"#).unwrap();
    });
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    let avisos: Vec<&str> = raw["steps"][0]["body"]["avisos"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    let position = |needle: &str| avisos.iter().position(|a| a.contains(needle)).unwrap_or_else(|| panic!("falta {needle:?} em {avisos:?}"));
    assert!(position("'CLAUDE.md' foi alterado dentro desta conta") < position("não é da Anthropic"), "{avisos:?}");
}

/// A reconciliação roda dentro do processo da abertura, sem `hangar-conta` no PATH: o link da memória do
/// projeto nasce, os avisos chegam à resposta e os eventos dela vão ao diário de quem abre, antes da criação.
#[cfg(target_os = "linux")]
#[test]
fn the_hangar_account_reconciles_in_process() {
    let (raw, _dir, root) = run_contract_with("create_claude_terminal_hangar_account", |_| {}, |root| {
        assert!(!root.join("bin/hangar-conta").exists(), "o PATH da abertura não tem hangar-conta");
        std::fs::write(root.join("home/.claude/settings.json"), r#"{"enabledPlugins": {"sumido@x": true}}"#).unwrap();
    });
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    assert_eq!(raw["steps"][0]["body"]["avisos"], json!(["plugin sumido@x está ligado no settings.json mas não consta em \
        installed_plugins.json — reinstalar: claude plugin install sumido@x"]));
    let project = hangar_workspace::worktrees::sanitize_cwd(&root.join("work/proj").to_string_lossy());
    let memory = root.join(format!("home/.claude-conta2/projects/{project}/memory"));
    assert_eq!(std::fs::read_link(&memory).unwrap(), root.join(format!("home/.claude/projects/{project}/memory")));
    let events: Vec<String> = raw["diary"].as_array().unwrap().iter()
        .map(|e| format!("{}:{}", e["evento"].as_str().unwrap(), e["etapa"].as_str().unwrap_or(""))).collect();
    let reconcile = ["conta.reconciliar.inicio:", "conta.reconciliar.etapa:ligar_arquivos", "conta.reconciliar.etapa:espelhar_settings",
        "conta.reconciliar.etapa:conferir_plugins", "conta.reconciliar.etapa:espelhar_config", "conta.reconciliar.etapa:ligar_memoria",
        "conta.reconciliar.concluiu:", "conta.reconciliar.fim:", "sessao.criar.inicio:"];
    assert_eq!(&events[..reconcile.len().min(events.len())], reconcile, "{events:?}");
    let account = root.join("home/.claude-conta2");
    let digest: String = ring::digest::digest(&ring::digest::SHA256, account.to_string_lossy().as_bytes()).as_ref().iter()
        .map(|b| format!("{b:02x}")).collect();
    assert_eq!(raw["diary"][1]["conta_id"].as_str(), Some(&digest[..16]), "conta_id = sha256 do caminho, como o Python");
}

/// A trava das contas presa por outro dono até o teste mandar soltar (`released` marcado logo antes de
/// soltar); a thread devolve se as guardas de conta estavam livres nesse momento.
#[cfg(target_os = "linux")]
fn hold_accounts_lock(root: &std::path::Path, released: std::sync::Arc<std::sync::atomic::AtomicBool>)
    -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<bool>) {
    let (release, wait) = std::sync::mpsc::channel();
    let lock = std::fs::OpenOptions::new().read(true).append(true).create(true).open(root.join("home/.hangar-contas.lock")).unwrap();
    lock.lock().unwrap();
    let guards = root.join("home/.hangar/account-locks");
    let holder = std::thread::spawn(move || {
        // O teste solta depois da recusa; o teto só estoura se a abertura esperar a trava, e aí `released` acusa.
        let _ = wait.recv_timeout(std::time::Duration::from_secs(10));
        let free = std::fs::read_dir(&guards).into_iter().flatten().flatten()
            .all(|e| std::fs::File::open(e.path()).unwrap().try_lock().is_ok());
        released.store(true, std::sync::atomic::Ordering::SeqCst);
        lock.unlock().unwrap();
        free
    });
    (release, holder)
}

/// Nada da reconciliação na conta nem no `~/.claude`: nem a memória do projeto ligada.
#[cfg(target_os = "linux")]
fn assert_not_reconciled(root: &std::path::Path) {
    for projects in ["home/.claude-conta2/projects", "home/.claude/projects"] {
        let left: Vec<_> = std::fs::read_dir(root.join(projects)).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(left.is_empty(), "a reconciliação rodou depois do prazo: {projects} {left:?}");
    }
}

/// A reconciliação presa (aqui, a trava das contas segura por outro dono) recusa a abertura no limite, sem
/// pane, e para no mesmo prazo: o runtime da abertura termina antes de a trava soltar, a guarda da conta
/// já está livre, e soltar a trava depois não reconcilia nada.
#[cfg(target_os = "linux")]
#[test]
fn a_stuck_reconciliation_refuses_the_open_at_the_limit() {
    let released = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut holder = None;
    let (raw, _dir, root) = run_contract_with("create_claude_terminal_hangar_account",
        |s| s["fakes"]["reconcile_limit_ms"] = json!(300), |root| holder = Some(hold_accounts_lock(root, released.clone())));
    // `run_contract_with` derruba o runtime, que espera as tarefas de bloqueio dele.
    assert!(!released.load(std::sync::atomic::Ordering::SeqCst), "a tarefa da reconciliação seguiu esperando a trava depois do prazo");
    let body = &raw["steps"][0]["body"]["detail"];
    assert_eq!((raw["steps"][0]["status"].clone(), body["code"].clone(), body["params"].clone()),
        (json!(500), json!("erro_conta_reconciliacao_falhou"),
         json!({"nome_conta": "conta2", "erro": "a reconciliação da conta passou do limite de 0.3 s"})), "{body}");
    assert!(!raw["subprocesses"].as_array().unwrap().iter().any(|p| p["argv"][0] == "new-session"), "nenhum pane");
    let (release, holder) = holder.unwrap();
    release.send(()).unwrap();
    assert!(holder.join().unwrap(), "a guarda da conta seguiu presa depois da recusa");
    assert_not_reconciled(&root);
    // D23: a reconciliação que passou do limite deixa o fim dela no diário da abertura.
    let ends: Vec<&Value> = raw["diary"].as_array().unwrap().iter().filter(|e| e["evento"] == "conta.reconciliar.fim").collect();
    assert_eq!(ends.iter().map(|e| (e["nivel"].clone(), e["codigo"].clone())).collect::<Vec<_>>(), vec![(json!("erro"), json!("limite"))],
        "{}", raw["diary"]);
}

/// `hangar-server open` com o servidor fora: a mesma recusa no limite, e o comando termina sem esperar a
/// trava presa (o runtime dele espera as tarefas de bloqueio ao sair).
#[cfg(target_os = "linux")]
#[test]
fn the_terminal_command_stops_a_stuck_reconciliation_at_the_limit() {
    let (scenario, _dir, root, env) = contract_setup("create_claude_terminal_hangar_account", |_| {});
    let released = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (release, holder) = hold_accounts_lock(&root, released.clone());
    let host = local::LocalHost::new(env.clone(), None, crate::runtime_host::agent_prep()).with_reconcile_limit(std::time::Duration::from_millis(300));
    let step: Value = serde_json::from_str(&contract::place(&scenario["steps"][0]["json"].to_string(), &root)).unwrap();
    let request = SessionOpenRequest::parse(step.to_string().as_bytes()).unwrap();
    let opened = {
        let runtime = test_runtime();
        let resolved = runtime.block_on(contract::resolve_request(&scenario, &root, env, request)).unwrap();
        runtime.block_on(open::open_session(&host, resolved, &OpenCaller::Owner))
    };
    // O comando sai depois do host, como no `cli::run`.
    drop(host);
    assert!(!released.load(std::sync::atomic::Ordering::SeqCst), "o comando esperou a trava presa para terminar");
    let error = opened.err().expect("a reconciliação presa devia recusar");
    assert_eq!((error.status, error.code), (500, Some("erro_conta_reconciliacao_falhou")), "{:?}", error.body());
    release.send(()).unwrap();
    assert!(holder.join().unwrap(), "a guarda da conta seguiu presa depois da recusa");
    assert_not_reconciled(&root);
    // D23: o fim no limite vai ao diário do comando sem esperar a trava das contas, que é a presa.
    let diary = root.join("home/.hangar/logs/diario/hangar-conta");
    let lines: Vec<Value> = std::fs::read_dir(&diary).unwrap().flatten().flat_map(|e| std::fs::read_to_string(e.path()).unwrap()
        .lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect::<Vec<_>>()).collect();
    assert!(lines.iter().any(|e| e["evento"] == "conta.reconciliar.fim" && e["codigo"] == "limite"), "{lines:?}");
}

/// O que não deu para sincronizar na conta não impede abrir: a sessão nasce com o motivo nos avisos.
#[cfg(target_os = "linux")]
#[test]
fn an_account_that_could_not_sync_everything_still_opens_and_says_why() {
    let (raw, _dir, _root) = run_contract_with("create_claude_terminal_hangar_account", |_| {}, |root| {
        std::fs::write(root.join("home/.claude/settings.json"), "{}").unwrap();
        std::fs::write(root.join("home/.claude-conta2/settings.json"), "[1]").unwrap();
    });
    let body = &raw["steps"][0]["body"];
    assert_eq!(raw["steps"][0]["status"], 200, "{body}");
    assert!(body["avisos"].as_array().unwrap().iter().any(|a| a.as_str().unwrap().contains("settings.json")), "{body}");
    assert!(raw["subprocesses"].as_array().unwrap().iter().any(|p| p["argv"][0] == "new-session"), "o pane nasceu");
}

/// Conta do Hangar sem login: o Claude subiria mudo. A abertura recusa antes de qualquer pane.
#[cfg(target_os = "linux")]
#[test]
fn an_account_without_login_is_refused_before_the_pane() {
    let (raw, _dir, _root) = run_contract_with("create_claude_terminal_hangar_account", |_| {}, |root| {
        std::fs::remove_file(root.join("home/.claude-conta2/.credentials.json")).unwrap();
    });
    assert_eq!((raw["steps"][0]["status"].clone(), raw["steps"][0]["body"]["detail"]["code"].clone()),
        (json!(409), json!("erro_conta_sem_login")), "{}", raw["steps"][0]["body"]);
    assert_eq!(raw["steps"][0]["body"]["detail"]["params"], json!({"conta": "conta2"}), "a tela diz qual conta logar");
    assert!(!raw["subprocesses"].as_array().unwrap().iter().any(|p| p["argv"][0] == "new-session"), "nenhum pane");
}

/// Sem resposta do tmux a sessão pode ter nascido: a abertura responde incerta e não desfaz a
/// worktree (desfazer apagaria a pasta e a branch debaixo de um pane vivo).
#[cfg(target_os = "linux")]
#[test]
fn an_uncertain_terminal_keeps_the_worktree() {
    let (raw, _dir, root) = run_contract("create_worktree_rollback_on_tmux_failure",
        |s| s["fakes"]["tmux_new_session"] = json!({"silent": true}));
    assert_eq!((raw["steps"][0]["status"].clone(), raw["steps"][0]["body"]["detail"]["code"].clone()),
        (json!(504), json!("session_open_uncertain")), "{}", raw["steps"][0]["body"]);
    let branches = std::process::Command::new("git").arg("-C").arg(root.join("home/pessoal/repo")).args(["branch", "--list", "feat/y"]).output().unwrap();
    assert!(String::from_utf8_lossy(&branches.stdout).contains("feat/y"), "a branch criada fica");
}

/// O só leitura é conferido antes de qualquer efeito; recusado, a worktree nem chega a nascer.
#[cfg(target_os = "linux")]
#[test]
fn read_only_is_refused_before_the_worktree() {
    let (raw, _dir, root) = run_contract_with("create_worktree_new_branch", |s| s["steps"][0]["json"]["read_only"] = json!(true), |root| {
        let hook = root.join("home/pessoal/repo/.git/hooks/post-checkout");
        // O modelo de repositório do git da máquina pode não trazer a pasta.
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        crate::write_test_executable(&hook, format!("#!/bin/sh\ntouch {}\n", root.join("checked-out").display()));
    });
    assert_eq!((raw["steps"][0]["status"].clone(), raw["steps"][0]["body"]["detail"]["code"].clone()),
        (json!(400), json!("erro_criacao_sessao")), "{}", raw["steps"][0]["body"]);
    assert!(!root.join("checked-out").exists(), "a worktree foi criada antes da recusa do só leitura");
}

// ── registro ─────────────────────────────────────────────────────────────────────────────────

fn fixture_spec(name: &str) -> SessionSpec {
    let (_, fixture) = create_fixtures().into_iter().find(|(n, _)| n == name).unwrap();
    SessionSpec { key: "0123456789abcdef0123456789abcdef".into(), ..resolve_fixture(&fixture).unwrap().spec }
}

#[test]
fn the_record_round_trips_by_key_and_refuses_what_it_cannot_read() {
    let home = tempfile::tempdir().unwrap();
    let spec = fixture_spec("create_claude_headless_then_launch");
    record::write(home.path(), &spec).unwrap();
    assert_eq!(record::read(home.path(), &spec.key).unwrap(), Some(spec.clone()));
    // Troca atômica: nada de temporário sobrando ao lado.
    let files: Vec<_> = std::fs::read_dir(record::dir(home.path())).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(files, [std::ffi::OsString::from(format!("{}.json", spec.key))]);
    assert_eq!(record::read(home.path(), &"f".repeat(32)).unwrap(), None);
    assert_eq!(record::read(home.path(), "../x").unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
    let path = record::dir(home.path()).join(format!("{}.json", spec.key));
    let mut newer = serde_json::to_value(&spec).unwrap();
    newer["version"] = json!(2);
    std::fs::write(&path, newer.to_string()).unwrap();
    assert_eq!(record::read(home.path(), &spec.key).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    std::fs::write(&path, "{").unwrap();
    assert_eq!(record::read(home.path(), &spec.key).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
}

/// O sidecar do `state` do cenário vira spec para a sessão viva sem registro.
fn sidecar_home(fixture: &str, kind: &str, name: &str, patch: impl FnOnce(&mut Value)) -> tempfile::TempDir {
    let (_, fixture) = create_fixtures().into_iter().find(|(n, _)| n == fixture).unwrap();
    let mut meta = fixture["scenario"]["state"]["files"][format!("<ROOT>/home/.hangar/{kind}/{name}.json")].clone();
    patch(&mut meta);
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".hangar").join(kind);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{name}.json")), meta.to_string()).unwrap();
    home
}

#[test]
fn live_sessions_without_a_record_get_their_spec_from_the_sidecar() {
    let home = sidecar_home("create_inherit_from_headless_creator", "claude-headless", "mae", |_| {});
    let spec = record::from_sidecars(home.path(), "mae").unwrap().unwrap();
    assert_eq!((spec.provider, spec.surface, spec.key.as_str()), (AgentProvider::Claude, Surface::Headless, "a".repeat(32).as_str()));
    assert_eq!(spec.account, Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() });
    assert_eq!((spec.account_source, spec.permission_mode, spec.jev), (AccountSource::Explicit, Some(PermissionMode::AcceptEdits), false));

    let home = sidecar_home("create_inherit_from_codex_creator", "codex-sessions", "mae-codex", |_| {});
    let spec = record::from_sidecars(home.path(), "mae-codex").unwrap().unwrap();
    assert_eq!((spec.provider, spec.surface), (AgentProvider::Codex, Surface::Headless));
    assert_eq!(spec.account, Account::Codex { account_id: "default".into() });
    assert_eq!(spec.permission_mode, Some(PermissionMode::ApproveForMe));
    // Modo que o Hangar não conhece fica ausente; quem reabre recusa em vez de abrir em Full Access.
    let home = sidecar_home("create_inherit_from_codex_creator", "codex-sessions", "mae-codex", |m| m["permission_mode"] = json!("Tudo"));
    assert_eq!(record::from_sidecars(home.path(), "mae-codex").unwrap().unwrap().permission_mode, None);
    // CDX-9: sidecar Codex sem `key` não dá spec.
    let home = sidecar_home("create_inherit_from_codex_creator", "codex-sessions", "mae-codex", |m| { m.as_object_mut().unwrap().remove("key"); });
    assert_eq!(record::from_sidecars(home.path(), "mae-codex").unwrap(), None);
    assert_eq!(record::from_sidecars(home.path(), "pi-sem-sidecar").unwrap(), None);
}

/// Codex vivo: o modo que o `hangar-codex-tui` gravou por último no sidecar vence o da criação
/// (valor válido só); o resto vem do registro, e sem registro, do sidecar.
#[test]
fn a_live_codex_session_keeps_the_mode_its_terminal_last_wrote() {
    let key = "b".repeat(32);
    let written = |mode: &str| sidecar_home("create_inherit_from_codex_creator", "codex-sessions", "mae-codex", |m| m["permission_mode"] = json!(mode));
    let born = SessionSpec { key: key.clone(), name: "mae-codex".into(), model: Some("gpt-5.5".into()),
        permission_mode: Some(PermissionMode::AskForApproval), ..fixture_spec("create_codex_headless_default") };
    let home = written("Full Access");
    assert_eq!(record::live(home.path(), "mae-codex").unwrap().unwrap().permission_mode, Some(PermissionMode::FullAccess), "sem registro, o sidecar");
    record::write(home.path(), &born).unwrap();
    let spec = record::live(home.path(), "mae-codex").unwrap().unwrap();
    assert_eq!((spec.permission_mode, spec.model.as_deref()), (Some(PermissionMode::FullAccess), Some("gpt-5.5")));
    let home = written("Tudo");
    record::write(home.path(), &born).unwrap();
    assert_eq!(record::live(home.path(), "mae-codex").unwrap().unwrap().permission_mode, Some(PermissionMode::AskForApproval), "valor inválido não vence");
}

/// A sessão nasceu em plano e a CLI saiu dele sozinha; o Rust gravou o modo novo no sidecar. Quem
/// relança usa o observado, nunca o da criação; o que só o registro tem (as escolhas de plugins) fica.
#[test]
fn a_live_claude_headless_relaunches_in_the_mode_the_cli_moved_to() {
    let home = tempfile::tempdir().unwrap();
    let born = SessionSpec { key: "c".repeat(32), name: "s1".into(), permission_mode: Some(PermissionMode::Plan),
        customizations: Some(ClaudeCustomizations { plugins: [("a@l".to_owned(), false)].into_iter().collect(), ..Default::default() }),
        ..fixture_spec("create_claude_headless_then_launch") };
    record::write(home.path(), &born).unwrap();
    let meta = json!({"name": "s1", "key": "c".repeat(32), "cwd": born.cwd, "session_id": "0c657c79-1745-406b-a97f-bbbf5402ff19",
        "config_dir": born.account.config_dir(), "permission_mode": "acceptEdits", "model": "sonnet", "effort": "low"});
    let spec = record::claude_live(home.path(), &meta, "s1").unwrap();
    assert_eq!((spec.permission_mode, spec.model.as_deref(), spec.effort.as_deref()), (Some(PermissionMode::AcceptEdits), Some("sonnet"), Some("low")));
    assert_eq!(spec.customizations, born.customizations);
    // Modo fora da lista no sidecar fica ausente: o lançamento recusa em vez de inventar um.
    let spec = record::claude_live(home.path(), &json!({"key": "c".repeat(32), "cwd": "/x", "session_id": "s", "permission_mode": "Tudo"}), "s1").unwrap();
    assert_eq!(spec.permission_mode, None);
}

/// Sidecar quebrado não é "sessão sem sidecar": quem reabre ou herda precisa saber que não leu.
#[test]
fn unreadable_sidecars_are_errors_not_absent() {
    let cases = [("claude-headless", "{"), ("codex-sessions", "[]"), ("claude-headless", r#"{"key":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#)];
    for (kind, content) in cases {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".hangar").join(kind);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("s.json"), content).unwrap();
        let read = record::from_sidecars(home.path(), "s");
        assert_eq!(read.as_ref().map_err(std::io::Error::kind).err(), Some(std::io::ErrorKind::InvalidData), "{kind} {content}: {read:?}");
    }
}

/// Os fatos de verdade numa casa de teste, sem tmux de quem roda o teste: o da casa responde "sem
/// servidor" (nenhum pane e nenhum `/proc` é lido), a não ser que o teste já tenha posto outro. Casa
/// que não existe fica sem existir.
fn local_facts(home: &std::path::Path, runtime: &tokio::runtime::Runtime) -> facts::LocalFacts {
    #[cfg(unix)]
    if home.is_dir() && !home.join("bin/tmux").exists() {
        std::fs::create_dir_all(home.join("bin")).unwrap();
        crate::write_test_executable(&home.join("bin/tmux"), "#!/bin/sh\necho 'no server running on /tmp/tmux-teste/default' >&2\nexit 1\n");
    }
    let env = [("HOME", home), ("PATH", &home.join("bin"))].map(|(k, v)| (k.to_owned(), v.to_string_lossy().into_owned()));
    facts::LocalFacts::new(crate::accounts::environment::AccountEnvironment::from_map(env.into_iter().collect()), runtime.handle().clone())
        .with_terminal(crate::list::mux::Mux::with_program(home.join("bin/tmux"), std::time::Duration::from_secs(2)),
            std::sync::Arc::new(crate::list::procs::SystemProcs::default()))
}

fn test_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
}

#[test]
fn an_unreadable_creator_record_refuses_instead_of_inheriting_nothing() {
    let runtime = test_runtime();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join("work")).unwrap();
    std::fs::create_dir_all(home.path().join(".hangar/codex-sessions")).unwrap();
    std::fs::write(home.path().join(".hangar/codex-sessions/mae.json"), "{quebrado").unwrap();
    let body = json!({"name": "filha", "cwd": home.path().join("work"), "provider": "claude", "creator": "mae"});
    let request = SessionOpenRequest::parse(body.to_string().as_bytes()).unwrap();
    let result = resolve::resolve_open(&request, &OWNER, &local_facts(home.path(), &runtime));
    assert_eq!(result.err().map(|e| (e.status, e.code)), Some((409, Some("erro_criadora_ilegivel"))));
}

// ── retomar ──────────────────────────────────────────────────────────────────────────────────

/// Retomar do Arquivo abre pela criação do Rust com a conversa que já existe: o status, o nome (o da
/// pasta, com `-2` se ocupado), o transcript e o `claude --resume` com os plugins são os do cenário; a
/// conversa aberta noutra sessão e os pedidos inválidos são recusados com o código dele. Diferenças
/// nomeadas: o modo de permissão vai explícito também no `--resume` (matriz, item 17), e com terminal
/// só quando o padrão do servidor é com terminal (matriz, itens 21 e 24).
#[cfg(target_os = "linux")]
#[test]
fn an_archived_conversation_resumes_as_expected() {
    const SID: &str = "11111111-1111-4111-8111-111111111111";
    let terminal_default = |root: &std::path::Path| std::fs::write(root.join("home/.claude/runtime-config.json"), r#"{"headless_default": false}"#).unwrap();
    for name in ["archive_resume_claude", "archive_resume_name_collision", "archive_resume_named_with_model",
                 "archive_resume_conversation_open", "archive_resume_codex_bad_id", "archive_resume_invalid_config_dir",
                 "archive_resume_missing_transcript"] {
        let fixture = cases::named(name);
        let (raw, _dir, root) = run_contract_with(name, |_| {}, terminal_default);
        assert_ne!(raw["not_ours"], true, "{name}: a rota é do Rust");
        let place = |v: &Value| serde_json::from_str::<Value>(&contract::place(&v.to_string(), &root)).unwrap();
        let (want, got) = (place(&fixture["result"]["steps"][0]), &raw["steps"][0]);
        assert_eq!(got["status"], want["status"], "{name}: {}", got["body"]);
        if want["status"] != 200 {
            assert_eq!(got["body"]["detail"]["code"], want["body"]["detail"]["code"], "{name}");
            assert_eq!(got["body"]["detail"]["params"], want["body"]["detail"]["params"], "{name}");
            assert!(!raw["subprocesses"].as_array().unwrap().iter().any(|p| p["argv"][0] == "new-session"), "{name}: nenhum pane");
            continue;
        }
        for field in ["name", "cwd", "jsonl", "provider", "headless", "tracked", "engine", "conta"] {
            assert_eq!(got["body"][field], want["body"][field], "{name}: {field}");
        }
        assert!(got["body"].get("config_dir").is_none() && got["body"].get("account_source").is_none(), "{name}: a resposta é a SessionInfo");
        let python = fixture["result"]["subprocesses"].as_array().unwrap().iter().find(|p| p["argv"][0] == "new-session").unwrap();
        let python = contract::place(python["argv"].as_array().unwrap().last().unwrap().as_str().unwrap(), &root)
            .replace("<REPO>", &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").to_string_lossy());
        let created = raw["subprocesses"].as_array().unwrap().iter().find(|p| p["argv"][0] == "new-session").unwrap();
        let command = created["argv"].as_array().unwrap().last().unwrap().as_str().unwrap();
        let mode = Regex::new(r" --permission-mode \S+").unwrap();
        assert!(mode.is_match(command), "{name}: o modo explícito no --resume: {command}");
        let without_mode = mode.replace(command, "");
        let tail = python.split_once("claude ").unwrap().1;
        assert!(without_mode.ends_with(tail), "{name}: {without_mode}\nesperado no fim: {tail}");
        let specs: Vec<Value> = std::fs::read_dir(root.join("home/.hangar/session-specs")).unwrap().flatten()
            .map(|e| serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap()).collect();
        assert_eq!(specs.len(), 1, "{name}");
        assert_eq!(specs[0]["conversation"], SID, "{name}: o spec guarda a conversa retomada");
    }
}

/// Retomar pelo id (o `hangar-send --resume` e a tool `new_session`): `-` no lugar do projeto acha a pasta
/// da conversa, e `headless` no corpo escolhe com ou sem terminal acima do padrão do servidor.
#[cfg(target_os = "linux")]
#[test]
fn a_conversation_resumes_by_id_alone_with_the_surface_asked() {
    const SID: &str = "11111111-1111-4111-8111-111111111111";
    let (raw, _dir, _root) = run_contract_with("archive_resume_claude", |s| {
        s["steps"][0]["path"] = json!(format!("/api/archive/-/{SID}/resume"));
        s["steps"][0]["json"] = json!({"name": "retomada", "headless": false});
    }, |_| {});
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    assert_eq!((&raw["steps"][0]["body"]["name"], &raw["steps"][0]["body"]["headless"]), (&json!("retomada"), &json!(false)));
    let created = raw["subprocesses"].as_array().unwrap().iter().find(|p| p["argv"][0] == "new-session").expect("com terminal");
    assert!(created["argv"].as_array().unwrap().last().unwrap().as_str().unwrap().contains(&format!("--resume {SID}")), "{created}");
}

/// A pasta escolhida vence a gravada; a que também não existe é recusada com o código que abre o seletor.
#[cfg(target_os = "linux")]
#[test]
fn a_chosen_folder_replaces_the_recorded_one() {
    let chosen = |s: &mut Value| s["steps"][0]["json"] = json!({"cwd": "<ROOT>/escolhida"});
    let (raw, _dir, root) = run_contract_with("archive_resume_claude", chosen, |root| std::fs::create_dir(root.join("escolhida")).unwrap());
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    assert_eq!(raw["steps"][0]["body"]["cwd"], json!(root.join("escolhida")));
    let jsonl = raw["steps"][0]["body"]["jsonl"].as_str().unwrap();
    assert!(jsonl.contains(&hangar_workspace::worktrees::sanitize_cwd(&root.join("escolhida").to_string_lossy())) && std::path::Path::new(jsonl).is_file(),
        "a conversa foi junto para a pasta nova: {jsonl}");
    let (raw, _dir, _root) = run_contract_with("archive_resume_claude", chosen, |_| {});
    assert_eq!((&raw["steps"][0]["status"], &raw["steps"][0]["body"]["detail"]["code"]), (&json!(400), &json!("erro_cwd_inexistente")));
}

/// O convidado retoma a conversa onde ela está; pedir outra pasta, que a levaria junto, é recusado
/// sem mexer no transcript do dono.
#[cfg(target_os = "linux")]
#[test]
fn a_guest_resumes_in_place_and_never_moves_the_conversation() {
    let as_guest = |s: &mut Value| s["steps"][0]["guest_root"] = json!("<ROOT>");
    let (raw, _dir, _root) = run_contract_with("archive_resume_claude", as_guest, |_| {});
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    let body = &raw["steps"][0]["body"];
    for field in ["config_dir", "account_source", "codex_home", "conta"] {
        assert!(body.get(field).is_none(), "a resposta ao convidado não leva {field} do dono: {body}");
    }
    let elsewhere = |s: &mut Value| {
        s["steps"][0]["guest_root"] = json!("<ROOT>");
        s["steps"][0]["json"] = json!({"cwd": "<ROOT>/escolhida"});
    };
    let (raw, _dir, root) = run_contract_with("archive_resume_claude", elsewhere, |root| std::fs::create_dir(root.join("escolhida")).unwrap());
    assert_eq!((&raw["steps"][0]["status"], &raw["steps"][0]["body"]["detail"]["code"]), (&json!(409), &json!("erro_retomada_convidado_mover")),
        "{}", raw["steps"][0]["body"]);
    let moved = hangar_workspace::worktrees::sanitize_cwd(&root.join("escolhida").to_string_lossy());
    assert!(!walk_has(&root.join("home"), &moved), "a conversa ficou onde estava");
}

#[cfg(target_os = "linux")]
fn walk_has(dir: &std::path::Path, name: &str) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| e.file_name() == name || (e.path().is_dir() && !e.path().is_symlink() && walk_has(&e.path(), name)))
}

/// Com o padrão do servidor sem terminal, a conversa do Arquivo volta sem terminal (matriz, item 21): o
/// sidecar leva a conversa retomada, nenhum pane nasce e a sessão é acordada.
#[cfg(target_os = "linux")]
#[test]
fn an_archived_conversation_follows_the_headless_default() {
    let (raw, _dir, root) = run_contract("archive_resume_claude", |_| {});
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    assert_eq!(raw["steps"][0]["body"]["headless"], true);
    assert!(!raw["subprocesses"].as_array().unwrap().iter().any(|p| p["argv"][0] == "new-session"), "sem pane");
    let sidecar: Value = serde_json::from_slice(&std::fs::read(root.join("home/.hangar/claude-headless/proj.json")).unwrap()).unwrap();
    assert_eq!(sidecar["session_id"], "11111111-1111-4111-8111-111111111111", "a subida retoma a conversa do Arquivo");
    assert!(raw["runtime_requests"].as_array().unwrap().iter().any(|r| r["op"] == "claude_headless.acordar"));
}

/// Pi, omp, Kimi e Codex retomam do Arquivo com o verbo de cada um: a conversa vem
/// do armazenamento do agente e a pasta do cabeçalho dela. O rollout que veio de uma transferência
/// Claude→Codex é recusado (a transferência fica no Python).
#[cfg(target_os = "linux")]
#[test]
fn pi_omp_kimi_and_codex_resume_from_the_archive_with_their_own_verb() {
    const ID: &str = "33333333-3333-4333-8333-333333333333";
    let kimi = format!("session_{ID}");
    let files = json!({
        format!("<ROOT>/home/.pi/agent/sessions/--w--/2026-10-01T00-00-00-000Z_{ID}.jsonl"):
            format!("{{\"type\":\"session\",\"id\":\"{ID}\",\"cwd\":\"<ROOT>/work/proj\"}}\n"),
        format!("<ROOT>/home/.omp/agent/sessions/-/2026-10-01T00-00-00-000Z_{ID}.jsonl"):
            format!("{{\"type\":\"session\",\"id\":\"{ID}\",\"cwd\":\"<ROOT>/work/proj\"}}\n"),
        "<ROOT>/home/.kimi-code/session_index.jsonl":
            format!("{{\"sessionId\":\"{kimi}\",\"sessionDir\":\"<ROOT>/home/.kimi-code/sessions/w/{kimi}\",\"workDir\":\"<ROOT>/work/proj\"}}\n"),
        format!("<ROOT>/home/.kimi-code/sessions/w/{kimi}/agents/main/wire.jsonl"): "{}\n",
        format!("<ROOT>/home/.codex/sessions/2026/10/01/rollout-2026-10-01T00-00-00-{ID}.jsonl"):
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{ID}\",\"cwd\":\"<ROOT>/work/proj\"}}}}\n"),
    });
    let run = |provider: &str, sid: &str, before: &dyn Fn(&std::path::Path)| run_contract_with("archive_resume_claude", |s| {
        for (k, v) in files.as_object().unwrap() { s["state"]["files"][k] = v.clone(); }
        s["steps"][0]["path"] = json!(format!("/api/archive/x/{sid}/resume"));
        s["steps"][0]["json"] = json!({"provider": provider});
    }, before);
    let terminal = |root: &std::path::Path| std::fs::write(root.join("home/.claude/runtime-config.json"), r#"{"headless_default": false}"#).unwrap();
    for (provider, sid, verb) in [("pi", ID.to_owned(), format!("pi --session-id {ID}")), ("omp", ID.to_owned(), "omp -r ".to_owned()),
                                  ("kimi", kimi.clone(), format!("kimi --session {kimi}"))] {
        let (raw, _dir, root) = run(provider, &sid, &|_| {});
        assert_eq!(raw["steps"][0]["status"], 200, "{provider}: {}", raw["steps"][0]["body"]);
        assert_eq!(raw["steps"][0]["body"]["cwd"], json!(root.join("work/proj")), "{provider}: a pasta do cabeçalho");
        let created = raw["subprocesses"].as_array().unwrap().iter().find(|p| p["argv"][0] == "new-session").expect("com terminal");
        let command = created["argv"].as_array().unwrap().last().unwrap().as_str().unwrap();
        assert!(command.contains(&verb), "{provider}: {command}");
        if provider == "omp" { assert!(command.contains(&format!("_{ID}.jsonl")), "o omp retoma pelo caminho: {command}"); }
    }
    let (raw, _dir, _root) = run("codex", ID, &terminal);
    assert_eq!(raw["steps"][0]["status"], 200, "codex: {}", raw["steps"][0]["body"]);
    let created = raw["subprocesses"].as_array().unwrap().iter().find(|p| p["argv"][0] == "new-session").expect("com terminal");
    assert!(created["argv"].as_array().unwrap().last().unwrap().as_str().unwrap().contains(&format!("--resume {ID}")), "{created}");
    let (raw, _dir, root2) = run("codex", ID, &|_| {});
    assert_eq!(raw["steps"][0]["status"], 200, "codex sem terminal: {}", raw["steps"][0]["body"]);
    let sidecar: Value = serde_json::from_slice(&std::fs::read(root2.join("home/.hangar/codex-sessions/proj.json")).unwrap()).unwrap();
    assert_eq!(sidecar["thread_id"], ID, "a subida retoma a thread do Arquivo");
    // A transferência: o índice da thread na conta dona.
    let transferred = |root: &std::path::Path| {
        let home = root.join("home/.codex").canonicalize().unwrap().to_string_lossy().into_owned();
        let key = format!("[{}, {}]", serde_json::to_string(&home).unwrap(), serde_json::to_string(ID).unwrap());
        let digest: String = ring::digest::digest(&ring::digest::SHA256, key.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let index = root.join(format!("home/.hangar/conversation-transfers/indexes/thread-{digest}.json"));
        std::fs::create_dir_all(index.parent().unwrap()).unwrap();
        std::fs::write(index, r#"["44444444-4444-4444-8444-444444444444"]"#).unwrap();
    };
    let (raw, _dir, _root) = run("codex", ID, &transferred);
    assert_eq!((raw["steps"][0]["status"].clone(), raw["steps"][0]["body"]["detail"]["code"].clone()),
        (json!(409), json!("session_transfer_resume_unsupported")));
}

/// O Arquivo com outra conta: a conversa muda para ela e a sessão nasce lá; a abertura recusada a devolve
/// para a conta de antes; a incerta (o tmux calou, a sessão pode estar de pé) não a devolve, senão o
/// transcript se partiria entre as duas contas.
#[cfg(target_os = "linux")]
#[test]
fn the_archive_moves_the_conversation_to_the_asked_account_and_back_only_on_a_clear_failure() {
    const SID: &str = "11111111-1111-4111-8111-111111111111";
    let terminal = |root: &std::path::Path| std::fs::write(root.join("home/.claude/runtime-config.json"), r#"{"headless_default": false}"#).unwrap();
    let run = |fake: Value| run_contract_with("archive_resume_claude", |s| {
        s["steps"][0]["json"] = json!({"config_dir": "<ROOT>/home/.claude-b"});
        s["fakes"]["tmux_new_session"] = fake;
    }, terminal);
    let at = |root: &std::path::Path, account: &str| {
        let project = hangar_workspace::worktrees::sanitize_cwd(&root.join("work/proj").to_string_lossy());
        root.join(format!("home/{account}/projects/{project}/{SID}.jsonl")).is_file()
    };
    let (raw, _dir, root) = run(Value::Null);
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    assert!(at(&root, ".claude-b") && !at(&root, ".claude"), "a conversa foi para a conta pedida");
    let (raw, _dir, root) = run(json!({"rc": 1, "stderr": "boom"}));
    assert_ne!(raw["steps"][0]["status"], 200);
    assert!(at(&root, ".claude") && !at(&root, ".claude-b"), "recusada: a conversa voltou");
    let (raw, _dir, root) = run(json!({"silent": true}));
    assert_eq!(raw["steps"][0]["body"]["detail"]["code"], "session_open_uncertain", "{}", raw["steps"][0]["body"]);
    assert!(at(&root, ".claude-b") && !at(&root, ".claude"), "incerta: a conversa fica com a sessão que pode ter nascido");
}

/// SO1: a sessão da fotografia cujo terminal não nasce guarda o spec dela (plugins, worktree, criadora): é a
/// mesma sessão, que volta na próxima passada ou pela mão.
#[cfg(target_os = "linux")]
#[test]
fn a_snapshot_entry_whose_terminal_fails_keeps_its_spec() {
    const SID: &str = "11111111-1111-4111-8111-111111111111";
    let key = "ab".repeat(16);
    let spec = json!({"version": 1, "key": key, "name": "velho", "cwd": "<ROOT>/work/proj", "provider": "claude", "surface": "terminal",
        "account": {"kind": "default"}, "account_source": "default", "model": "opus", "effort": "high", "service_tier": null,
        "permission_mode": "bypassPermissions", "subagent_model": null, "customizations": null, "jev": true, "read_only": false,
        "worktree": null, "creator": "mae", "created_at": 1.0, "conversation": SID});
    let (raw, _dir, root) = run_contract_with("archive_resume_claude", |s| {
        s["state"]["files"][format!("<ROOT>/home/.hangar/session-specs/{key}.json")] = spec.clone();
        s["fakes"]["tmux_new_session"] = json!({"rc": 1, "stderr": "boom"});
        s["steps"] = json!([{"call": "restore", "key": key,
            "entry": {"name": "proj", "provider": "claude", "conversation": SID, "permission_mode": "acceptEdits"}}]);
    }, |_| {});
    assert_ne!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    let kept: Value = serde_json::from_slice(&std::fs::read(root.join(format!("home/.hangar/session-specs/{key}.json"))).expect("o spec ficou")).unwrap();
    assert_eq!((kept["model"].as_str(), kept["creator"].as_str()), (Some("opus"), Some("mae")));
}

/// A sessão da fotografia volta pelo spec inteiro (modelo, modo da hora em que caiu, Jev, chave), na conversa
/// em que estava e com o comando direto no `new-session`; o grupo e a fila do nome, que são dela, ficam.
#[cfg(target_os = "linux")]
#[test]
fn a_snapshot_entry_comes_back_with_its_whole_spec_keeping_its_group_and_queue() {
    const SID: &str = "11111111-1111-4111-8111-111111111111";
    let key = "ab".repeat(16);
    let spec = json!({"version": 1, "key": key, "name": "velho", "cwd": "<ROOT>/work/proj", "provider": "claude", "surface": "terminal",
        "account": {"kind": "default"}, "account_source": "default", "model": "opus", "effort": "high", "service_tier": null,
        "permission_mode": "bypassPermissions", "subagent_model": null, "customizations": null, "jev": true, "read_only": false,
        "worktree": null, "creator": null, "created_at": 1.0, "conversation": SID});
    let (raw, _dir, root) = run_contract_with("archive_resume_claude", |s| {
        s["state"]["files"][format!("<ROOT>/home/.hangar/session-specs/{key}.json")] = spec.clone();
        s["state"]["files"]["<ROOT>/home/.claude/.hangar-pair/proj.json"] = json!({"gid": "g1", "peers": ["outra"]});
        s["state"]["files"]["<ROOT>/home/.claude/.hangar-queue/proj.jsonl"] = json!({"id": "q1", "text": "depois", "delivered": false});
        s["steps"] = json!([{"call": "restore", "key": key,
            "entry": {"name": "proj", "provider": "claude", "conversation": SID, "permission_mode": "acceptEdits"}}]);
    }, |_| {});
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    let created = raw["subprocesses"].as_array().unwrap().iter().find(|p| p["argv"][0] == "new-session").expect("com terminal");
    let argv: Vec<&str> = created["argv"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
    let command = argv.last().unwrap();
    for part in [format!("claude --resume {SID}"), "--model opus".into(), "--effort high".into(), "--permission-mode acceptEdits".into()] {
        assert!(command.contains(&part), "{part} em {command}");
    }
    for env in [format!("CP_SESSION_KEY={key}"), "CP_SESSION_NAME=proj".into(), "HANGAR_JEV=on".into()] {
        assert!(argv.windows(2).any(|w| w == ["-e", env.as_str()]), "{env} em {argv:?}");
    }
    assert_eq!(raw["cleaned"], json!([]), "a mesma sessão voltando não limpa grupo, fila nem `then` do nome");
    assert!(root.join("home/.claude/.hangar-pair/proj.json").is_file() && root.join("home/.claude/.hangar-queue/proj.jsonl").is_file());
}

#[cfg(target_os = "linux")]
#[test]
fn t4_remaining_restore_reuses_the_recorded_worktree_without_creating_it_again() {
    const SID: &str = "11111111-1111-4111-8111-111111111111";
    let key = "ab".repeat(16);
    let worktree = json!({"branch": "feature", "new_branch": true, "base": "main", "path": "<ROOT>/work/repo-feature"});
    let spec = json!({"version": 1, "key": key, "name": "proj", "cwd": "<ROOT>/work/repo-feature", "provider": "claude", "surface": "terminal",
        "account": {"kind": "default"}, "account_source": "default", "model": "opus", "effort": "high", "service_tier": null,
        "permission_mode": "bypassPermissions", "subagent_model": null, "customizations": null, "jev": true, "read_only": false,
        "worktree": worktree, "creator": null, "created_at": 1.0, "conversation": SID});
    let git = |dir: &std::path::Path, args: &[&str]| {
        let output = std::process::Command::new("git").arg("-C").arg(dir)
            .args(["-c", "core.hooksPath=", "-c", "commit.gpgSign=false", "-c", "user.name=Teste", "-c", "user.email=teste@example.invalid"])
            .args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").env_remove("GIT_INDEX_FILE").output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };
    let (raw, _dir, root) = run_contract_with("archive_resume_claude", |s| {
        s["state"]["files"][format!("<ROOT>/home/.hangar/session-specs/{key}.json")] = spec.clone();
        s["steps"] = json!([{"call": "restore", "key": key,
            "entry": {"name": "proj", "provider": "claude", "conversation": SID, "permission_mode": "acceptEdits"}}]);
    }, |root| {
        let repo = root.join("work/repo");
        let wt = root.join("work/repo-feature");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["commit", "--allow-empty", "-m", "Inicial"]);
        git(&repo, &["worktree", "add", "-b", "feature", wt.to_str().unwrap()]);
        std::fs::write(wt.join("local.txt"), "trabalho preservado\n").unwrap();
        let projects = root.join("home/.claude/projects");
        let from = projects.join(hangar_workspace::worktrees::sanitize_cwd(&root.join("work/proj").to_string_lossy())).join(format!("{SID}.jsonl"));
        let to = projects.join(hangar_workspace::worktrees::sanitize_cwd(&wt.to_string_lossy())).join(format!("{SID}.jsonl"));
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::rename(from, to).unwrap();
        std::fs::write(root.join("home/.claude/runtime-config.json"), json!({"scan_roots": root.join("work")}).to_string()).unwrap();
        assert_eq!(git(&repo, &["worktree", "list", "--porcelain"]).matches("branch refs/heads/feature").count(), 1);
    });
    let wt = root.join("work/repo-feature");
    assert_eq!(std::fs::read_to_string(wt.join("local.txt")).unwrap(), "trabalho preservado\n");
    assert_eq!(hangar_workspace::worktrees::worktree_paths(root.join("work/repo").to_str().unwrap()), [wt.to_string_lossy().into_owned()]);
    let kept: Value = serde_json::from_slice(&std::fs::read(root.join(format!("home/.hangar/session-specs/{key}.json"))).unwrap()).unwrap();
    let expected_worktree: Value = serde_json::from_str(&contract::place(&worktree.to_string(), &root)).unwrap();
    assert_eq!(kept["worktree"], expected_worktree);
    assert_eq!(raw["steps"][0]["status"], 200, "{}", raw["steps"][0]["body"]);
    assert_eq!(kept["key"], key);
    assert_eq!(kept["conversation"], SID);
    assert_eq!(kept["cwd"], json!(wt));
    let created = raw["subprocesses"].as_array().unwrap().iter().find(|p| p["argv"][0] == "new-session").expect("o terminal foi restaurado");
    let argv: Vec<&str> = created["argv"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(argv.windows(2).any(|w| w == ["-c", wt.to_str().unwrap()]), "{argv:?}");
    assert!(argv.windows(2).any(|w| w == ["-e", format!("CP_SESSION_KEY={key}").as_str()]), "{argv:?}");
    assert!(argv.last().unwrap().contains(&format!("claude --resume {SID}")), "{argv:?}");
    assert!(raw["cleaned"].as_array().unwrap().is_empty());
}

/// A conversa nova da tarefa agendada leva o nome dela (`-2` quando em uso), a branch nova segue o nome
/// decidido e o spec guarda a tarefa.
#[test]
fn a_scheduled_open_is_named_after_the_task() {
    let fixture = fixture_named("create_worktree_new_branch");
    let mut request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    (request.name, request.branch, request.branch_from_name) = (None, None, true);
    request.name_base = Some(hangar_session_open_policy::scheduled_base("Revisão diária"));
    request.scheduled_task = Some("t1".into());
    let mut facts = FixtureFacts::of(&fixture);
    facts.tmux.push(json!({"name": "revisao-diaria"}));
    let resolved = resolve::resolve_open(&request, &OWNER, &facts).unwrap();
    assert_eq!(resolved.spec.name, "revisao-diaria-2");
    let worktree = resolved.spec.worktree.unwrap();
    assert_eq!((worktree.branch.as_str(), worktree.new_branch), ("revisao-diaria-2", true));
    assert_eq!((resolved.spec.scheduled_task.as_deref(), resolved.spec.name_auto), (Some("t1"), Some(false)));
}

/// Só o nome com a forma do da pasta é marcado como genérico, venha do servidor ou da tela (que manda
/// o nome da pasta que ela calculou); chave de PM e nome dado por alguém não são.
#[test]
fn only_the_folder_name_is_marked_generic() {
    assert!(resolve::folder_pattern("hangar-2", "/w/hangar") && resolve::folder_pattern("sessao-3", "/w/x"));
    assert!(!resolve::folder_pattern("ABC-123-Coordenadora", "/w/hangar") && !resolve::folder_pattern("hangar-x", "/w/hangar"));
    let (mut server, mut sent, mut named) = (0, 0, 0);
    for (name, fixture) in create_fixtures() {
        // Fixtures de corpo inválido de propósito ficam de fora (o `resolve_fixture` desembrulha o parse).
        let Ok(request) = SessionOpenRequest::parse(&request_body(&fixture)) else { continue };
        let Ok(resolved) = resolve::resolve_open(&request, &OWNER, &FixtureFacts::of(&fixture)) else { continue };
        assert_eq!(resolved.spec.name_auto, Some(resolve::folder_pattern(&resolved.spec.name, &request.cwd)), "{name}");
        let facts = FixtureFacts::of(&fixture);
        let open = |asked: Option<String>| resolve::resolve_open(&SessionOpenRequest { name: asked, ..request.clone() }, &OWNER, &facts);
        if let Ok(folder) = open(None) {
            assert_eq!(folder.spec.name_auto, Some(true), "{name}: sem nome");
            server += 1;
        }
        if let Ok(folder) = open(Some(resolve::fit_name(&hangar_session_open_policy::folder_base(&request.cwd), "-2"))) {
            assert_eq!(folder.spec.name_auto, Some(true), "{name}: a tela mandou o nome da pasta");
            sent += 1;
        }
        if let Ok(pm) = open(Some("ABC-123-Coordenadora".into())) {
            assert_eq!(pm.spec.name_auto, Some(false), "{name}: nome dado");
            named += 1;
        }
    }
    assert!(server > 0 && sent > 0 && named > 0, "os três casos foram exercidos ({server}, {sent}, {named})");
}

// ---------- regra de cota na abertura (parte 3) ----------

fn fixture_named(name: &str) -> Value { create_fixtures().into_iter().find(|(n, _)| n == name).unwrap().1 }

/// Linha de cota Claude do cenário (`<ROOT>/home/.claude*`).
fn claude_row(dir: &str, label: &str, active: bool, state: &str, pct: f64) -> Value {
    json!({"id": format!("claude:<ROOT>/home/{dir}"), "label": label, "provedor": "claude", "ativa": active, "estado": state,
        "janelas": [{"rotulo": "7d", "pct": pct}]})
}

fn open_with(fixture: &Value, facts: &FixtureFacts) -> Result<resolve::Resolved, OpenError> {
    resolve::resolve_open(&SessionOpenRequest::parse(&request_body(fixture)).unwrap(), &OWNER, facts)
}

/// Sem a cota da conta no cache, a abertura lê a rede uma vez antes de decidir; sem leitura nem
/// assim, segue na conta e registra a conta desconhecida (nunca um aviso na tela).
#[test]
fn an_unknown_quota_gets_a_short_read_before_the_open_decides() {
    let mut fixture = fixture_named("create_quota_switch");
    let rows = fixture["scenario"]["fakes"]["quotas"].take();
    let facts = FixtureFacts { fresh_quotas: Some(serde_json::from_value(rows).unwrap()), ..FixtureFacts::of(&fixture) };
    let resolved = open_with(&fixture, &facts).unwrap();
    assert_eq!(*facts.network_reads.lock().unwrap(), 1);
    assert_eq!(resolved.spec.account, Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() });
    assert_eq!(resolved.spec.account_source, AccountSource::Quota);
    assert!(facts.unknown_quota.lock().unwrap().is_empty());

    let facts = FixtureFacts::of(&fixture);
    let resolved = open_with(&fixture, &facts).unwrap();
    assert_eq!(*facts.network_reads.lock().unwrap(), 1);
    assert_eq!(resolved.spec.account, Account::Default);
    assert!(resolved.warnings.is_empty(), "cota desconhecida não vai à tela: {:?}", resolved.warnings);
    assert_eq!(*facts.unknown_quota.lock().unwrap(), ["claude:padrão"]);
}

/// Conta que ninguém escolheu (padrão ou herdada) com cota ilegível nasce na de cota lida e mais
/// folga, com aviso; a escolhida fica; nenhuma lida, fica na padrão.
#[test]
fn an_unknown_quota_on_an_unchosen_account_is_born_on_a_known_one() {
    let unread = claude_row(".claude", "default", true, "expirada", 0.0);
    let rows = json!([unread, claude_row(".claude-b", "b", false, "lida", 60.0)]);
    for name in ["create_quota_switch", "create_quota_inherited_switch"] {
        let mut fixture = fixture_named(name);
        fixture["scenario"]["fakes"]["quotas"] = rows.clone();
        let facts = FixtureFacts::of(&fixture);
        let resolved = open_with(&fixture, &facts).unwrap();
        assert_eq!(*facts.network_reads.lock().unwrap(), 1, "{name}: lê a rede antes de trocar");
        assert_eq!((resolved.spec.account, resolved.spec.account_source),
            (Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() }, AccountSource::Quota), "{name}");
        assert_eq!(resolved.warnings, ["cota da conta default não pôde ser lida; a sessão nasceu em b"], "{name}");
        assert!(facts.unknown_quota.lock().unwrap().is_empty(), "{name}");
    }

    let mut fixture = fixture_named("create_quota_explicit_account_moves");
    fixture["scenario"]["fakes"]["quotas"] = rows.clone();
    let facts = FixtureFacts::of(&fixture);
    let resolved = open_with(&fixture, &facts).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source),
        (Account::Claude { config_dir: "<ROOT>/home/.claude".into() }, AccountSource::Explicit));
    assert!(resolved.warnings.is_empty());
    assert_eq!(*facts.unknown_quota.lock().unwrap(), ["claude:<ROOT>/home/.claude"]);

    let mut fixture = fixture_named("create_quota_switch");
    fixture["scenario"]["fakes"]["quotas"] = json!([unread, claude_row(".claude-b", "b", false, "expirada", 0.0)]);
    let facts = FixtureFacts::of(&fixture);
    let resolved = open_with(&fixture, &facts).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source), (Account::Default, AccountSource::Default));
    assert!(resolved.warnings.is_empty());
    assert_eq!(*facts.unknown_quota.lock().unwrap(), ["claude:<ROOT>/home/.claude"]);
}

/// Todas a 95% ou mais: nasce na de mais folga mesmo acima dos 95%; nenhuma com mais folga, fica.
#[test]
fn all_exhausted_accounts_pick_the_one_with_most_room() {
    let mut fixture = fixture_named("create_quota_switch");
    fixture["scenario"]["state"]["dirs"].as_array_mut().unwrap().push(json!("<ROOT>/home/.claude-c/projects"));
    fixture["scenario"]["state"]["files"]["<ROOT>/home/.claude-c/.credentials.json"] = json!({});
    fixture["scenario"]["fakes"]["quotas"] = json!([claude_row(".claude", "default", true, "lida", 99.0),
        claude_row(".claude-b", "b", false, "lida", 98.0), claude_row(".claude-c", "c", false, "lida", 96.0)]);
    let resolved = resolve_fixture(&fixture).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source),
        (Account::Claude { config_dir: "<ROOT>/home/.claude-c".into() }, AccountSource::Quota));
    assert_eq!(resolved.warnings, ["conta default com 99% de uso; a sessão nasceu em c"]);

    fixture["scenario"]["fakes"]["quotas"][2]["janelas"] = json!([{"rotulo": "7d", "pct": 99.5}]);
    fixture["scenario"]["fakes"]["quotas"][1]["janelas"] = json!([{"rotulo": "7d", "pct": 99.0}]);
    let resolved = resolve_fixture(&fixture).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source), (Account::Default, AccountSource::Default));
    assert!(resolved.warnings.is_empty());
}

/// Conta que bateu o limite (`limit-spent.json` com reset no futuro) conta como 100%, mesmo com o
/// cache ainda mostrando folga; reset passado não pesa. O token vencido guarda o uso da última leitura.
#[test]
fn a_spent_or_expired_default_account_is_switched() {
    let mut fixture = fixture_named("create_quota_switch");
    fixture["scenario"]["fakes"]["quotas"] = json!([claude_row(".claude", "default", true, "lida", 10.0), claude_row(".claude-b", "b", false, "lida", 20.0)]);
    let spent = |until: f64| FixtureFacts { spent: [("<ROOT>/home/.claude".to_owned(), crate::session_write::limit_switch::SpentMark::Legacy(until))].into(), ..FixtureFacts::of(&fixture) };
    let resolved = open_with(&fixture, &spent(5000.0)).unwrap();
    assert_eq!(resolved.spec.account, Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() });
    assert_eq!(resolved.warnings, ["conta default com 100% de uso; a sessão nasceu em b"]);
    let facts = spent(-1.0);
    assert_eq!(open_with(&fixture, &facts).unwrap().spec.account, Account::Default, "o limite já voltou");
    assert_eq!(*facts.network_reads.lock().unwrap(), 0, "cota conhecida não lê a rede");

    let mut expired = claude_row(".claude", "default", true, "expirada", 100.0);
    expired["ts"] = json!(1000.0);
    fixture["scenario"]["fakes"]["quotas"][0] = expired;
    let resolved = open_with(&fixture, &FixtureFacts::of(&fixture)).unwrap();
    assert_eq!(resolved.spec.account, Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() });
}

/// A janela de um modelo cheia não tira a conta: a regra dos 95% vale pelas janelas gerais.
#[test]
fn a_full_model_window_does_not_switch_the_account() {
    let mut fixture = fixture_named("create_quota_switch");
    let mut model_full = claude_row(".claude", "default", true, "lida", 50.0);
    model_full["janelas"].as_array_mut().unwrap().push(json!({"rotulo": "Fable", "pct": 97.0, "por_modelo": true}));
    fixture["scenario"]["fakes"]["quotas"] = json!([model_full, claude_row(".claude-b", "b", false, "lida", 70.0)]);
    let resolved = open_with(&fixture, &FixtureFacts::of(&fixture)).unwrap();
    assert_eq!(resolved.spec.account, Account::Default);
    assert!(resolved.warnings.is_empty());
}

/// Conta que ninguém escolheu (padrão ou herdada) abaixo dos 95% vai para a de folga semanal que vira
/// antes, sem aviso de tela; a escolhida, a retomada, a outra a 95% ou mais, a desligada da troca automática e a
/// configuração da troca ilegível não mudam nada.
#[test]
fn an_unchosen_account_goes_to_the_week_that_resets_first() {
    let row = |dir: &str, label: &str, active: bool, week: f64, reset_h: f64| json!({"id": format!("claude:<ROOT>/home/{dir}"),
        "label": label, "provedor": "claude", "ativa": active, "estado": "lida",
        "janelas": [{"rotulo": "5h", "pct": 10.0}, {"rotulo": "7d", "pct": week, "reset_ts": reset_h * 3600.0}]});
    let rows = json!([row(".claude", "default", true, 40.0, 72.0), row(".claude-b", "b", false, 70.0, 9.0)]);
    let b = Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() };
    for name in ["create_quota_switch", "create_quota_inherited_switch"] {
        let mut fixture = fixture_named(name);
        fixture["scenario"]["fakes"]["quotas"] = rows.clone();
        let resolved = open_with(&fixture, &FixtureFacts { now: 0.0, ..FixtureFacts::of(&fixture) }).unwrap();
        assert_eq!((resolved.spec.account, resolved.spec.account_source), (b.clone(), AccountSource::Quota), "{name}");
        assert!(resolved.warnings.is_empty(), "rotação não é aviso de tela: {name} {:?}", resolved.warnings);
    }

    let mut fixture = fixture_named("create_quota_switch");
    fixture["scenario"]["fakes"]["quotas"] = rows.clone();
    let facts = FixtureFacts { now: 0.0, ..FixtureFacts::of(&fixture) };
    let mut resume = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    resume.resume_existing = true;
    assert_eq!(resolve::resolve_open(&resume, &OWNER, &facts).unwrap().spec.account, Account::Default, "retomar fica na dona da conversa");

    fixture["scenario"]["fakes"]["quotas"][1] = row(".claude-b", "b", false, 96.0, 1.0);
    let resolved = open_with(&fixture, &FixtureFacts { now: 0.0, ..FixtureFacts::of(&fixture) }).unwrap();
    assert_eq!((resolved.spec.account, resolved.warnings), (Account::Default, vec![]), "a 95% ou mais não recebe");

    fixture["scenario"]["fakes"]["quotas"] = rows.clone();
    let facts = FixtureFacts { now: 0.0, off: Some(vec!["claude:<ROOT>/home/.claude-b".into()]), ..FixtureFacts::of(&fixture) };
    let resolved = open_with(&fixture, &facts).unwrap();
    assert_eq!((resolved.spec.account, resolved.warnings), (Account::Default, vec![]), "a desligada da troca automática não recebe");
    let facts = FixtureFacts { now: 0.0, off: None, ..FixtureFacts::of(&fixture) };
    assert_eq!(open_with(&fixture, &facts).unwrap().spec.account, Account::Default, "configuração da troca ilegível: não gira");

    let mut chosen = fixture_named("create_quota_explicit_account_moves");
    chosen["scenario"]["fakes"]["quotas"] = rows;
    let resolved = open_with(&chosen, &FixtureFacts { now: 0.0, ..FixtureFacts::of(&chosen) }).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source),
        (Account::Claude { config_dir: "<ROOT>/home/.claude".into() }, AccountSource::Explicit), "a escolhida fica");
    assert!(resolved.warnings.is_empty());
}

/// A Pro que ninguém escolheu cede a vez a uma maior abaixo dos 95%, mesmo com mais folga por hora; escolhida, fica.
#[test]
fn an_unchosen_pro_account_goes_to_a_larger_plan() {
    let row = |dir: &str, label: &str, active: bool, plan: &str, week: f64, reset_h: f64| json!({"id": format!("claude:<ROOT>/home/{dir}"),
        "label": label, "provedor": "claude", "ativa": active, "estado": "lida", "plano": plan,
        "janelas": [{"rotulo": "5h", "pct": 10.0}, {"rotulo": "7d", "pct": week, "reset_ts": reset_h * 3600.0}]});
    let rows = json!([row(".claude", "default", true, "pro", 50.0, 6.0), row(".claude-b", "b", false, "max", 90.0, 150.0)]);
    let mut fixture = fixture_named("create_quota_switch");
    fixture["scenario"]["fakes"]["quotas"] = rows.clone();
    let resolved = open_with(&fixture, &FixtureFacts { now: 0.0, ..FixtureFacts::of(&fixture) }).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source),
        (Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() }, AccountSource::Quota));

    let mut chosen = fixture_named("create_quota_explicit_account_moves");
    chosen["scenario"]["fakes"]["quotas"] = rows;
    let resolved = open_with(&chosen, &FixtureFacts { now: 0.0, ..FixtureFacts::of(&chosen) }).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source),
        (Account::Claude { config_dir: "<ROOT>/home/.claude".into() }, AccountSource::Explicit), "a Pro escolhida fica");
}

/// A conta que o dono pôs em ordem recebe a sessão que ninguém mandou para outra, mesmo com a semana virando depois; a
/// 95% ou mais ela cede a vez à próxima da ordem, e a conta pedida pelo nome fica.
#[test]
fn an_unchosen_account_follows_the_owner_order() {
    let row = |dir: &str, active: bool, week: f64, reset_h: f64, pin: Option<u32>| json!({"id": format!("claude:<ROOT>/home/{dir}"),
        "label": dir, "provedor": "claude", "ativa": active, "estado": "lida", "pin": pin,
        "janelas": [{"rotulo": "5h", "pct": 10.0}, {"rotulo": "7d", "pct": week, "reset_ts": reset_h * 3600.0}]});
    let at = |dir: &str| Account::Claude { config_dir: format!("<ROOT>/home/{dir}") };
    let open = |name: &str, rows: Value, off: Vec<String>| {
        let mut fixture = fixture_named(name);
        fixture["scenario"]["fakes"]["quotas"] = rows;
        fixture["scenario"]["state"]["dirs"].as_array_mut().unwrap().push(json!("<ROOT>/home/.claude-c/projects"));
        fixture["scenario"]["state"]["files"]["<ROOT>/home/.claude-c/.hangar-conta"] = json!("");
        open_with(&fixture, &FixtureFacts { now: 0.0, off: Some(off), ..FixtureFacts::of(&fixture) }).unwrap()
    };
    let rows = |first: f64| json!([row(".claude", true, 40.0, 9.0, None), row(".claude-b", false, first, 160.0, Some(1)),
        row(".claude-c", false, 80.0, 160.0, Some(2))]);
    for name in ["create_quota_switch", "create_quota_inherited_switch"] {
        let resolved = open(name, rows(50.0), Vec::new());
        assert_eq!((resolved.spec.account, resolved.spec.account_source), (at(".claude-b"), AccountSource::Quota), "{name}");
        assert!(resolved.warnings.is_empty(), "{name}: {:?}", resolved.warnings);
    }
    assert_eq!(open("create_quota_switch", rows(96.0), Vec::new()).spec.account, at(".claude-c"), "a cheia cede a vez à próxima");
    let off = vec!["claude:<ROOT>/home/.claude-b".to_owned()];
    assert_eq!(open("create_quota_switch", rows(50.0), off).spec.account, at(".claude-c"), "a desligada da troca não recebe");
    let current_off = json!([row(".claude", true, 40.0, 9.0, Some(1)), row(".claude-b", false, 50.0, 160.0, Some(2))]);
    assert_eq!(open("create_quota_switch", current_off, vec!["claude:<ROOT>/home/.claude".into()]).spec.account, at(".claude-b"),
        "desligada, nem a atual no topo da ordem segura a sessão");
    let chosen = open("create_quota_explicit_account_moves", rows(50.0), Vec::new());
    assert_eq!((chosen.spec.account, chosen.spec.account_source), (at(".claude"), AccountSource::Explicit));
}

/// No Codex, abaixo do limite, só a ordem do dono tira a sessão da conta padrão.
#[test]
fn an_unchosen_codex_account_moves_only_to_one_in_the_owner_order() {
    let mut fixture = fixture_named("create_codex_terminal_default");
    let codex = |home: &str, pct: f64, pin: Option<u32>| json!({"id": format!("codex:<ROOT>/home/{home}"), "label": home,
        "provedor": "codex", "ativa": false, "estado": "lida", "pin": pin, "janelas": [{"rotulo": "7d", "pct": pct}]});
    let connected = vec![resolve::CodexLogin { id: "default".into(), is_default: true }, resolve::CodexLogin { id: "trabalho".into(), is_default: false }];
    let open = |fixture: &Value| open_with(fixture, &FixtureFacts { connected: connected.clone(), ..FixtureFacts::of(fixture) }).unwrap();

    fixture["scenario"]["fakes"]["quotas"] = json!([codex(".codex", 60.0, None), codex(".codex-trabalho", 10.0, None)]);
    assert_ne!(open(&fixture).spec.account_source, AccountSource::Quota, "sem ordem, a de menos uso não puxa a sessão");

    fixture["scenario"]["fakes"]["quotas"] = json!([codex(".codex", 10.0, None), codex(".codex-trabalho", 60.0, Some(1))]);
    let resolved = open(&fixture);
    assert_eq!((resolved.spec.account, resolved.spec.account_source), (Account::Codex { account_id: "trabalho".into() }, AccountSource::Quota));
    assert!(resolved.warnings.is_empty(), "{:?}", resolved.warnings);

    fixture["scenario"]["steps"][0]["json"]["codex_account"] = json!("default");
    assert_eq!(open(&fixture).spec.account, Account::Codex { account_id: "default".into() }, "a pedida pelo nome fica");
}

/// No Antigravity a ordem do dono vale só sem terminal: com ele, o `agy` abre apenas a conta padrão.
#[test]
fn an_unchosen_antigravity_account_follows_the_owner_order_without_a_terminal() {
    let home = tempfile::tempdir().unwrap();
    let extra = home.path().join(".antigravity-trabalho");
    std::fs::create_dir_all(&extra).unwrap();
    std::fs::write(extra.join(hangar_antigravity::paths::MARKER), "").unwrap();
    let extra = extra.to_string_lossy().into_owned();
    let row = |dir: &str, pct: f64, pin: Option<u32>| json!({"id": format!("antigravity:{dir}"), "label": dir, "provedor": "antigravity",
        "ativa": false, "estado": "lida", "pin": pin, "janelas": [{"rotulo": "5h", "pct": pct}]});
    let open = |headless: bool, pct: f64, pin: Option<u32>| {
        let mut fixture = with_saved_default("antigravity", Value::Null);
        fixture["scenario"]["steps"][0]["json"]["provider"] = json!("antigravity");
        fixture["scenario"]["steps"][0]["json"]["headless"] = json!(headless);
        fixture["scenario"]["fakes"]["quotas"] = json!([row("/h/.gemini", 10.0, None), row(&extra, pct, pin)]);
        open_with(&fixture, &FixtureFacts::of(&fixture)).unwrap().spec
    };
    let moved = open(true, 50.0, Some(1));
    assert_eq!((moved.account, moved.account_source, moved.surface),
        (Account::Antigravity { gemini_home: Some(extra.clone()) }, AccountSource::Quota, Surface::Headless));
    for (headless, pct, pin) in [(false, 50.0, Some(1)), (true, 96.0, Some(1)), (true, 50.0, None)] {
        assert_ne!(open(headless, pct, pin).account_source, AccountSource::Quota, "headless={headless} pct={pct} pin={pin:?}");
    }
    let mut fixture = with_saved_default("antigravity", Value::Null);
    fixture["scenario"]["steps"][0]["json"]["provider"] = json!("antigravity");
    fixture["scenario"]["steps"][0]["json"]["headless"] = json!(true);
    fixture["scenario"]["fakes"]["quotas"] = json!([row(&extra, 50.0, Some(1))]);
    let facts = FixtureFacts { signed_out: Some(extra.clone()), ..FixtureFacts::of(&fixture) };
    assert_ne!(open_with(&fixture, &facts).unwrap().spec.account_source, AccountSource::Quota, "a cota gravada não prova o login");
}

#[test]
fn an_account_with_quota_after_its_limit_opens_without_switching() {
    use crate::session_write::limit_switch::SpentMark;
    for (name,expected) in [("create_quota_switch",Account::Default),
        ("create_quota_explicit_account_moves",Account::Claude {config_dir:"<ROOT>/home/.claude".into()})] {
        let mut fixture = fixture_named(name);
        let mut row = claude_row(".claude","default",true,"lida",60.0);
        row["ts"] = json!(1500.0);
        fixture["scenario"]["fakes"]["quotas"] = json!([row,claude_row(".claude-b","b",false,"lida",70.0)]);
        let facts = FixtureFacts { now:2000.0,
            spent:[("<ROOT>/home/.claude".into(),SpentMark::Recorded {until:5000.0,at:Some(1000.0),login:None})].into(),
            ..FixtureFacts::of(&fixture) };
        let resolved = open_with(&fixture,&facts).unwrap();
        assert_eq!(resolved.spec.account,expected,"{name}");
        assert_ne!(resolved.spec.account_source,AccountSource::Quota);
        assert!(resolved.warnings.is_empty(),"{name}");
        assert_eq!(*facts.network_reads.lock().unwrap(),0,"{name}");
    }
}

/// Codex padrão a 95% ou mais nasce na conta Codex conectada de mais folga.
#[test]
fn an_exhausted_default_codex_account_is_switched_to_the_one_with_room() {
    let mut fixture = fixture_named("create_codex_terminal_default");
    let codex = |home: &str, label: &str, pct: f64| json!({"id": format!("codex:<ROOT>/home/{home}"), "label": label,
        "provedor": "codex", "ativa": false, "estado": "lida", "janelas": [{"rotulo": "7d", "pct": pct}]});
    fixture["scenario"]["fakes"]["quotas"] = json!([codex(".codex", "Codex", 99.0), codex(".codex-trabalho", "trabalho", 30.0), codex(".codex-casa", "casa", 60.0)]);
    let connected = ["trabalho", "casa"].map(|id| resolve::CodexLogin { id: id.into(), is_default: false });
    let connected = [vec![resolve::CodexLogin { id: "default".into(), is_default: true }], connected.to_vec()].concat();
    let facts = FixtureFacts { connected: connected.clone(), ..FixtureFacts::of(&fixture) };
    let resolved = open_with(&fixture, &facts).unwrap();
    assert_eq!(resolved.spec.account, Account::Codex { account_id: "trabalho".into() });
    assert_eq!((resolved.spec.account_source, resolved.warnings), (AccountSource::Quota, vec!["conta Codex com 99% de uso; a sessão nasceu em trabalho".to_owned()]));

    // A mesma conta pedida pela tela também sai da escolha: nasce na de mais folga, com o mesmo aviso.
    fixture["scenario"]["steps"][0]["json"]["codex_account"] = json!("default");
    let resolved = open_with(&fixture, &FixtureFacts { connected: connected.clone(), ..FixtureFacts::of(&fixture) }).unwrap();
    assert_eq!(resolved.spec.account, Account::Codex { account_id: "trabalho".into() });
    assert_eq!((resolved.spec.account_source, resolved.warnings), (AccountSource::Quota, vec!["conta Codex com 99% de uso; a sessão nasceu em trabalho".to_owned()]));

    // Retomada do Arquivo: a conversa Codex mora na pasta da conta e não muda com ela, então fica.
    let mut request = SessionOpenRequest::parse(&request_body(&fixture)).unwrap();
    request.account_bound = true;
    let resolved = resolve::resolve_open(&request, &OWNER, &FixtureFacts { connected, ..FixtureFacts::of(&fixture) }).unwrap();
    assert_eq!(resolved.spec.account, Account::Codex { account_id: "default".into() });
    assert!(resolved.warnings.is_empty());
}

/// A conta mandada pela tela a 95% ou mais nasce na de mais folga, sem perguntar, com o aviso; com
/// folga, abre nela; sem outra abaixo dos 95%, segue nela.
#[test]
fn an_explicit_exhausted_account_is_born_on_the_one_with_room() {
    let fixture = fixture_named("create_quota_explicit_account_moves");
    let resolved = resolve_fixture(&fixture).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source), (Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() }, AccountSource::Quota));
    assert_eq!(resolved.warnings, ["conta default com 97% de uso; a sessão nasceu em b"]);

    let mut roomy = fixture.clone();
    roomy["scenario"]["steps"][0]["json"]["config_dir"] = json!("<ROOT>/home/.claude-b");
    let resolved = resolve_fixture(&roomy).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source), (Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() }, AccountSource::Explicit));
    assert!(resolved.warnings.is_empty());

    // Acima dos 95% também troca, desde que a outra tenha mais folga (a regra de antes, agora também para a escolhida).
    let mut tight = fixture.clone();
    tight["scenario"]["fakes"]["quotas"][1]["janelas"] = json!([{"rotulo": "7d", "pct": 96.0}]);
    let resolved = resolve_fixture(&tight).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source), (Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() }, AccountSource::Quota));
    assert_eq!(resolved.warnings, ["conta default com 97% de uso; a sessão nasceu em b"]);

    // Nenhuma com mais folga: fica na pedida, sem aviso na tela.
    let mut full = fixture.clone();
    full["scenario"]["fakes"]["quotas"][1]["janelas"] = json!([{"rotulo": "7d", "pct": 99.0}]);
    let resolved = resolve_fixture(&full).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source), (Account::Claude { config_dir: "<ROOT>/home/.claude".into() }, AccountSource::Explicit));
    assert!(resolved.warnings.is_empty());
}

/// `force_account` mantém a conta pedida mesmo a 95% ou mais, com o aviso do uso; sem conta pedida, é recusado.
#[test]
fn a_forced_account_stays_even_when_exhausted() {
    let mut fixture = fixture_named("create_quota_explicit_account_moves");
    fixture["scenario"]["steps"][0]["json"]["force_account"] = json!(true);
    let resolved = resolve_fixture(&fixture).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source), (Account::Claude { config_dir: "<ROOT>/home/.claude".into() }, AccountSource::Explicit));
    assert_eq!(resolved.warnings, ["conta default com 97% de uso; aberta nela a pedido"]);

    // Com folga, nada a avisar.
    fixture["scenario"]["steps"][0]["json"]["config_dir"] = json!("<ROOT>/home/.claude-b");
    let resolved = resolve_fixture(&fixture).unwrap();
    assert_eq!((resolved.spec.account, resolved.spec.account_source), (Account::Claude { config_dir: "<ROOT>/home/.claude-b".into() }, AccountSource::Explicit));
    assert!(resolved.warnings.is_empty());

    let mut codex = fixture_named("create_codex_terminal_default");
    let row = |home: &str, label: &str, pct: f64| json!({"id": format!("codex:<ROOT>/home/{home}"), "label": label,
        "provedor": "codex", "ativa": false, "estado": "lida", "janelas": [{"rotulo": "7d", "pct": pct}]});
    codex["scenario"]["fakes"]["quotas"] = json!([row(".codex", "Codex", 99.0), row(".codex-trabalho", "trabalho", 30.0)]);
    codex["scenario"]["steps"][0]["json"]["codex_account"] = json!("default");
    codex["scenario"]["steps"][0]["json"]["force_account"] = json!(true);
    let connected = vec![resolve::CodexLogin { id: "default".into(), is_default: true }, resolve::CodexLogin { id: "trabalho".into(), is_default: false }];
    let resolved = open_with(&codex, &FixtureFacts { connected, ..FixtureFacts::of(&codex) }).unwrap();
    assert_eq!(resolved.spec.account, Account::Codex { account_id: "default".into() });
    // No Codex a origem continua `default` mesmo com a conta pedida (só `config_dir` marca `explicit`).
    assert_eq!((resolved.spec.account_source, resolved.warnings), (AccountSource::Default, vec!["conta Codex com 99% de uso; aberta nela a pedido".to_owned()]));

    let mut unchosen = fixture_named("create_quota_switch");
    unchosen["scenario"]["steps"][0]["json"]["force_account"] = json!(true);
    let error = resolve_fixture(&unchosen).err().expect("sem conta pedida não há o que manter");
    assert_eq!((error.status, error.code), (422, Some("erro_forcar_conta_sem_conta")));
}

/// Com a cota atual desconhecida, destino só abaixo dos 95%; a que bateu o limite (`limit-spent`)
/// nunca é destino, em nenhum dos dois casos.
#[test]
fn a_full_or_spent_account_is_never_a_destination() {
    let unread = claude_row(".claude", "default", true, "expirada", 0.0);
    let b = "<ROOT>/home/.claude-b".to_owned();
    let mut fixture = fixture_named("create_quota_switch");
    fixture["scenario"]["fakes"]["quotas"] = json!([unread, claude_row(".claude-b", "b", false, "lida", 99.0)]);
    let facts = FixtureFacts::of(&fixture);
    let resolved = open_with(&fixture, &facts).unwrap();
    assert_eq!((resolved.spec.account, resolved.warnings), (Account::Default, vec![]), "99% não recebe no lugar da desconhecida");
    assert_eq!(*facts.unknown_quota.lock().unwrap(), ["claude:<ROOT>/home/.claude"]);

    fixture["scenario"]["fakes"]["quotas"] = json!([unread, claude_row(".claude-b", "b", false, "lida", 10.0)]);
    let facts = FixtureFacts { spent: [(b.clone(), crate::session_write::limit_switch::SpentMark::Legacy(5000.0))].into(), ..FixtureFacts::of(&fixture) };
    assert_eq!(open_with(&fixture, &facts).unwrap().spec.account, Account::Default, "desconhecida: a esgotada não é destino");

    fixture["scenario"]["fakes"]["quotas"] = json!([claude_row(".claude", "default", true, "lida", 101.0), claude_row(".claude-b", "b", false, "lida", 10.0)]);
    let facts = FixtureFacts { spent: [(b, crate::session_write::limit_switch::SpentMark::Legacy(5000.0))].into(), ..FixtureFacts::of(&fixture) };
    assert_eq!(open_with(&fixture, &facts).unwrap().spec.account, Account::Default, "esgotada: a do limite também não");
}

/// A conta Codex de mais folga que não aceita o modelo pedido não troca a abertura: fica na pedida,
/// nunca uma abertura recusada por causa da troca.
#[test]
fn a_codex_switch_never_fails_the_open_over_the_request_choices() {
    let mut fixture = fixture_named("create_codex_terminal_default");
    let codex = |home: &str, label: &str, pct: f64| json!({"id": format!("codex:<ROOT>/home/{home}"), "label": label,
        "provedor": "codex", "ativa": false, "estado": "lida", "janelas": [{"rotulo": "7d", "pct": pct}]});
    fixture["scenario"]["fakes"]["quotas"] = json!([codex(".codex", "Codex", 99.0), codex(".codex-trabalho", "trabalho", 30.0)]);
    fixture["scenario"]["steps"][0]["json"]["model"] = json!("gpt-5.5");
    let connected = vec![resolve::CodexLogin { id: "default".into(), is_default: true }, resolve::CodexLogin { id: "trabalho".into(), is_default: false }];
    let facts = FixtureFacts { connected, refused_codex_home: Some("<ROOT>/home/.codex-trabalho".into()), ..FixtureFacts::of(&fixture) };
    let resolved = open_with(&fixture, &facts).unwrap();
    assert_eq!(resolved.spec.account, Account::Codex { account_id: "default".into() });
    assert!(resolved.warnings.is_empty(), "{:?}", resolved.warnings);
}

/// A segunda passada sem o padrão salvo reaproveita a leitura de rede da primeira e não registra
/// a conta desconhecida de novo.
#[test]
fn the_saved_choice_retry_reads_the_quota_once() {
    let mut fixture = fixture_named("create_quota_switch");
    fixture["scenario"]["fakes"]["quotas"] = json!([]);
    let key = crate::session_defaults::scope_key("claude", "", "").unwrap();
    fixture["scenario"]["state"]["files"]["<ROOT>/home/.hangar/session-defaults.json"] = json!({ key: {"model": "opus", "effort": "ultra", "permission": ""} });
    let facts = FixtureFacts::of(&fixture);
    let resolved = open_with(&fixture, &facts).unwrap();
    assert!(resolved.warnings.iter().any(|w| w.contains("padrão salvo")), "{:?}", resolved.warnings);
    assert_eq!(*facts.network_reads.lock().unwrap(), 1);
    assert_eq!(facts.unknown_quota.lock().unwrap().len(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn memory_beta_terminal_uses_the_server_home_and_preserves_the_user_setting() {
    let runtime = test_runtime();
    for (enabled, previous, expected) in [(true, None, "1"), (true, Some("0"), "1"), (false, Some("1"), "1")] {
        let (scenario, _dir, root, mut env) = contract_setup("create_claude_terminal_default", |_| {});
        let name = "CLAUDE_CODE_DISABLE_AUTO_MEMORY";
        if let Some(value) = previous { env.insert(name.into(), value.into()); }
        hangar_memory::settings::set(&root.join("home/.hangar"), enabled).unwrap();
        let raw = runtime.block_on(contract::run(&scenario, &root, env));
        assert_eq!(raw["steps"][0]["status"], 200);
        let tmux = raw["subprocesses"].as_array().unwrap().iter().find(|p| p["argv"][0] == "new-session").unwrap();
        let argv: Vec<String> = serde_json::from_value(tmux["argv"].clone()).unwrap();
        assert!(argv.contains(&format!("{name}={expected}")), "beta={enabled}, anterior={previous:?}");
        assert_eq!(argv.iter().any(|entry| entry == "HANGAR_MEMORY_BETA=1"), enabled);
    }
}
