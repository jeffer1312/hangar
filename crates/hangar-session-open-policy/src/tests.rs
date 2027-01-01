use serde_json::json;

use crate::{
    AgentProvider, BenchEnv, CodexCatalogError, CodexLogin, CreatorFacts, Defaults, OpenCaller, OpenError,
    OpenFacts, PermissionMode, ProviderCatalog, ServerDefaults, ServiceTier, SessionOpenRequest,
    SessionOptions, SpentAccounts, resolve_open,
};

struct StubFacts {
    creator: CreatorFacts,
    saved_permission: Option<String>,
    config_dirs: Vec<String>,
    headless_default: bool,
}

impl StubFacts {
    fn kimi() -> Self {
        Self {
            creator: CreatorFacts {
                provider: AgentProvider::Kimi,
                headless: false,
                config_dir: Ok(None),
                permission_mode: None,
                codex_account: None,
            },
            saved_permission: Some("auto".into()),
            config_dirs: vec![],
            headless_default: false,
        }
    }
}

impl OpenFacts for StubFacts {
    fn providers(&self) -> Result<ProviderCatalog, OpenError> {
        Ok(ProviderCatalog {
            available: vec![AgentProvider::Kimi, AgentProvider::Claude, AgentProvider::Antigravity, AgentProvider::Pi, AgentProvider::Omp],
            connected: vec![AgentProvider::Kimi, AgentProvider::Claude, AgentProvider::Antigravity, AgentProvider::Pi, AgentProvider::Omp],
            ..Default::default()
        })
    }
    fn creator(&self, _: &str) -> Result<Option<CreatorFacts>, OpenError> {
        Ok(Some(self.creator.clone()))
    }
    fn defaults(&self) -> ServerDefaults {
        ServerDefaults {
            headless: self.headless_default,
            jev: false,
        }
    }
    fn saved_defaults(
        &self,
        _: AgentProvider,
        _: &str,
        _: &str,
    ) -> Result<Option<Defaults>, String> {
        Ok(self.saved_permission.as_ref().map(|permission| Defaults {
            model: String::new(),
            effort: String::new(),
            permission: permission.clone(),
        }))
    }
    fn session_options(&self) -> Result<Option<SessionOptions>, String> {
        Ok(None)
    }
    fn codex_logins(&self) -> Result<Vec<CodexLogin>, OpenError> {
        Ok(vec![])
    }
    fn quotas(&self, _: bool) -> Vec<serde_json::Value> {
        vec![]
    }
    fn spent_accounts(&self) -> SpentAccounts {
        Default::default()
    }
    fn limit_switch_off(&self) -> Option<Vec<String>> {
        Some(vec![])
    }
    fn quota_unknown(&self, _: &str, _: &str) {}
    fn existing_dir(&self, path: &str) -> Option<String> {
        Some(path.into())
    }
    fn config_dirs(&self) -> Result<Vec<String>, OpenError> {
        Ok(self.config_dirs.clone())
    }
    fn engines(&self) -> Vec<String> {
        vec![]
    }
    fn engine_account(
        &self,
        _: &str,
        _: Option<&str>,
    ) -> Result<(Option<String>, Option<String>), OpenError> {
        Ok((None, None))
    }
    fn supports_fast(&self, _: Option<&str>, _: Option<&str>) -> bool {
        false
    }
    fn supports_ultrafast(&self, _: Option<&str>, _: Option<&str>, _: Option<&str>) -> bool {
        false
    }
    fn fixed_engine_model(
        &self,
        _: &str,
        _: &str,
        model: Option<&str>,
    ) -> Result<String, OpenError> {
        Ok(model.unwrap_or_default().into())
    }
    fn engine_window(&self, _: &str, _: &str, _: Option<&str>) -> Result<Option<u64>, OpenError> {
        Ok(None)
    }
    fn codex_home(&self, _: &str) -> Result<String, OpenError> {
        Ok("/codex".into())
    }
    fn codex_choice(
        &self,
        _: Option<&str>,
        _: Option<&str>,
        _: Option<&str>,
        _: Option<ServiceTier>,
    ) -> Result<(), CodexCatalogError> {
        Ok(())
    }
    fn account_mode(&self, _: Option<&str>) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn name_in_use(&self, _: &str) -> Result<bool, OpenError> {
        Ok(false)
    }
    fn name_claimed(&self, _: &str, _: bool) -> bool {
        false
    }
    fn name_has_leftovers(&self, _: &str) -> Result<bool, OpenError> {
        Ok(false)
    }
    fn transfer_busy(&self, _: &str) -> Result<bool, OpenError> {
        Ok(false)
    }
    fn real_path(&self, path: &str) -> std::path::PathBuf {
        path.into()
    }
    fn new_key(&self) -> String {
        "a".repeat(32)
    }
    fn now(&self) -> f64 {
        1.0
    }
}

#[test]
fn kimi_permissions_saved_default_applies_when_inheritance_has_no_mode() {
    let facts = StubFacts::kimi();
    for explicit in [None, Some("yolo")] {
        let body = json!({"name":"fixture","cwd":"/fixture","provider":"kimi","inherit":true,"creator":"parent","permission_mode":explicit});
        let request = SessionOpenRequest::parse(&serde_json::to_vec(&body).unwrap()).unwrap();
        let resolved = resolve_open(&request, &OpenCaller::Owner, &facts).unwrap();
        assert_eq!(
            resolved.spec.permission_mode,
            Some(if explicit.is_some() {
                PermissionMode::Yolo
            } else {
                PermissionMode::Auto
            })
        );
    }
}

#[test]
fn antigravity_default_follows_the_claude_default_mode() {
    use crate::{PermissionMode, antigravity_default};
    let mode = |raw: &str| antigravity_default(&Ok(Some(raw.to_owned())));
    assert_eq!(mode("bypassPermissions"), Some(PermissionMode::BypassPermissions));
    assert_eq!(mode("acceptEdits"), Some(PermissionMode::AcceptEdits));
    assert_eq!(mode("plan"), Some(PermissionMode::Plan));
    assert_eq!(mode("default"), None, "o manual do Claude fica no padrão do agy");
    assert_eq!(mode("auto"), None);
    assert_eq!(mode("dontAsk"), None);
    assert_eq!(mode("desconhecido"), None);
    assert_eq!(antigravity_default(&Ok(None)), Some(PermissionMode::BypassPermissions), "sem defaultMode, como a sessão Claude");
    assert_eq!(antigravity_default(&Err("JSON inválido".into())), None);
}

#[test]
fn non_claude_creator_does_not_inherit_config_dir_into_claude_family() {
    let agy_facts = StubFacts {
        creator: CreatorFacts {
            provider: AgentProvider::Antigravity,
            headless: true,
            config_dir: Ok(Some("/home/fixture/.antigravity-conta-2".into())),
            permission_mode: None,
            codex_account: None,
        },
        saved_permission: None,
        config_dirs: vec!["/home/fixture/.claude".into()],
        headless_default: true,
    };
    for target in ["claude", "pi", "omp"] {
        let body = json!({"name": "filha", "cwd": "/fixture", "provider": target, "creator": "coord-agy"});
        let request = SessionOpenRequest::parse(&serde_json::to_vec(&body).unwrap()).unwrap();
        let resolved = resolve_open(&request, &OpenCaller::Owner, &agy_facts).unwrap();
        assert_eq!(resolved.spec.account.config_dir(), None, "{target} não deve herdar gemini_home");
        assert_eq!(resolved.spec.account_source, crate::AccountSource::Default);
    }

    // Criadora Antigravity em conta adicional pedindo `config_dir: "default"` abre a padrão, sem herdar a adicional.
    let explicit_default = json!({"name": "filha-padrao", "cwd": "/fixture", "provider": "antigravity", "config_dir": "default", "creator": "coord-agy"});
    let request = SessionOpenRequest::parse(&serde_json::to_vec(&explicit_default).unwrap()).unwrap();
    let resolved = resolve_open(&request, &OpenCaller::Owner, &agy_facts).unwrap();
    assert_eq!(resolved.spec.account, crate::Account::Antigravity { gemini_home: None });
    assert_eq!(resolved.spec.account.gemini_home(), None);
    assert_eq!(resolved.spec.account_source, crate::AccountSource::Explicit);
    assert_eq!(resolved.spec.surface, crate::Surface::Headless, "herda a superfície da criadora");

    // Criadora Kimi com erro ao ler config_dir não deve barrar abertura Claude com erro_conta_criadora.
    let kimi_err_facts = StubFacts {
        creator: CreatorFacts {
            provider: AgentProvider::Kimi,
            headless: false,
            config_dir: Err(()),
            permission_mode: None,
            codex_account: None,
        },
        saved_permission: None,
        config_dirs: vec!["/home/fixture/.claude".into()],
        headless_default: false,
    };
    let body = json!({"name": "filha", "cwd": "/fixture", "provider": "claude", "creator": "coord-kimi"});
    let request = SessionOpenRequest::parse(&serde_json::to_vec(&body).unwrap()).unwrap();
    let resolved = resolve_open(&request, &OpenCaller::Owner, &kimi_err_facts).unwrap();
    assert_eq!(resolved.spec.provider, AgentProvider::Claude);
    assert_eq!(resolved.spec.account.config_dir(), None);
    assert_eq!(resolved.spec.account_source, crate::AccountSource::Default);
}

fn guest_open_as(facts: &StubFacts, body: serde_json::Value, asks_approval: bool) -> Result<crate::Resolved, OpenError> {
    let mut body = body;
    body["cwd"] = json!("/convidado/projeto");
    let request = SessionOpenRequest::parse(&serde_json::to_vec(&body).unwrap()).unwrap();
    resolve_open(&request, &OpenCaller::Guest { root: "/convidado".into(), asks_approval }, facts)
}

fn guest_open(facts: &StubFacts, body: serde_json::Value) -> Result<crate::Resolved, OpenError> {
    guest_open_as(facts, body, true)
}

#[test]
fn an_unmarked_guest_opens_in_the_account_mode_and_may_pick_bypass() {
    let facts = no_saved_choice();
    let mode = |body| guest_open_as(&facts, body, false).unwrap().spec.permission_mode;
    assert_eq!(mode(json!({"name": "c1", "provider": "claude"})), Some(PermissionMode::BypassPermissions));
    assert_eq!(mode(json!({"name": "x1", "provider": "codex", "headless": true})), Some(PermissionMode::FullAccess));
    assert_eq!(mode(json!({"name": "c2", "provider": "claude", "permission_mode": "bypassPermissions", "headless": true})),
        Some(PermissionMode::BypassPermissions));
    assert_eq!(mode(json!({"name": "x2", "provider": "codex", "permission_mode": "Full Access", "headless": true})),
        Some(PermissionMode::FullAccess));
}

fn no_saved_choice() -> StubFacts {
    StubFacts { saved_permission: Some("bypassPermissions".into()), ..StubFacts::kimi() }
}

#[test]
fn guest_session_without_a_mode_asks_before_acting() {
    let facts = no_saved_choice();
    let mode = |body| guest_open(&facts, body).unwrap().spec.permission_mode;
    // A conta do dono abre em bypass (`account_mode` sem `defaultMode`); o convidado não herda isso.
    assert_eq!(mode(json!({"name": "c1", "provider": "claude"})), Some(PermissionMode::Manual));
    assert_eq!(mode(json!({"name": "c2", "provider": "claude", "headless": true})), Some(PermissionMode::Manual));
    assert_eq!(mode(json!({"name": "x1", "provider": "codex"})), Some(PermissionMode::AskForApproval));
    assert_eq!(mode(json!({"name": "x2", "provider": "codex", "headless": true})), Some(PermissionMode::AskForApproval));
    assert_eq!(mode(json!({"name": "a1", "provider": "antigravity", "headless": true})), Some(PermissionMode::Manual));
    // O `agy` com terminal não tem o modo que pergunta: nasce no plano, que não age.
    assert_eq!(mode(json!({"name": "a2", "provider": "antigravity", "headless": false})), Some(PermissionMode::Plan));
    // O dono, com os mesmos fatos, segue no padrão da conta.
    let request = SessionOpenRequest::parse(br#"{"name":"d","cwd":"/convidado/projeto","provider":"claude"}"#).unwrap();
    let owner = StubFacts { saved_permission: None, ..StubFacts::kimi() };
    assert_eq!(resolve_open(&request, &OpenCaller::Owner, &owner).unwrap().spec.permission_mode, Some(PermissionMode::BypassPermissions));
}

#[test]
fn guest_asking_for_a_mode_that_acts_alone_is_refused() {
    let facts = no_saved_choice();
    for (provider, mode, headless) in [("claude", "bypassPermissions", false), ("claude", "auto", true), ("codex", "Full Access", true),
        ("codex", "full access", false), ("antigravity", "bypassPermissions", true), ("antigravity", "auto", false),
        ("kimi", "yolo", false), ("kimi", "auto", false)] {
        let error = guest_open(&facts, json!({"name": "g", "provider": provider, "permission_mode": mode, "headless": headless})).unwrap_err();
        assert_eq!((error.status, error.code), (403, Some("erro_convidado_modo_permissao")), "{provider} {mode}");
    }
    for (provider, mode, expected) in [("claude", "acceptEdits", PermissionMode::AcceptEdits), ("claude", "plan", PermissionMode::Plan),
        ("claude", "dontAsk", PermissionMode::DontAsk), ("claude", "default", PermissionMode::Manual),
        ("codex", "Approve for me", PermissionMode::ApproveForMe), ("antigravity", "acceptEdits", PermissionMode::AcceptEdits)] {
        let resolved = guest_open(&facts, json!({"name": "g", "provider": provider, "permission_mode": mode, "headless": true})).unwrap();
        assert_eq!(resolved.spec.permission_mode, Some(expected), "{provider} {mode}");
    }
}

#[test]
fn guest_plan_returns_to_the_mode_that_asks() {
    let facts = no_saved_choice();
    let resolved = guest_open(&facts, json!({"name": "p", "provider": "claude", "permission_mode": "plan", "headless": true})).unwrap();
    assert_eq!(resolved.previous_non_plan, Some(PermissionMode::Manual), "implementar o plano não pode cair no bypass da conta");
}

#[test]
fn guest_spec_reused_from_disk_never_keeps_a_mode_that_acts_alone() {
    let facts = StubFacts { saved_permission: None, ..StubFacts::kimi() };
    let open = |provider: &str, headless: bool| {
        let body = json!({"name": "r", "cwd": "/w", "provider": provider, "headless": headless});
        resolve_open(&SessionOpenRequest::parse(&serde_json::to_vec(&body).unwrap()).unwrap(), &OpenCaller::Owner, &facts).unwrap().spec
    };
    for (provider, headless, stored, expected) in [
        ("claude", true, Some(PermissionMode::BypassPermissions), Some(PermissionMode::Manual)),
        ("claude", false, Some(PermissionMode::Auto), Some(PermissionMode::Manual)),
        ("claude", true, Some(PermissionMode::AcceptEdits), Some(PermissionMode::AcceptEdits)),
        // Sem modo gravado, o lançador cairia no padrão dele, que age sozinho.
        ("claude", false, None, Some(PermissionMode::Manual)),
        ("codex", true, Some(PermissionMode::FullAccess), Some(PermissionMode::AskForApproval)),
        ("codex", true, None, Some(PermissionMode::AskForApproval)),
        ("codex", false, Some(PermissionMode::ApproveForMe), Some(PermissionMode::ApproveForMe)),
        ("antigravity", true, Some(PermissionMode::BypassPermissions), Some(PermissionMode::Manual)),
        ("antigravity", true, Some(PermissionMode::Manual), Some(PermissionMode::Manual)),
        ("antigravity", false, Some(PermissionMode::Auto), Some(PermissionMode::Plan)),
        // O `agy` com terminal sem flag (ausente ou `manual`) abre em `auto`.
        ("antigravity", false, None, Some(PermissionMode::Plan)),
        ("antigravity", false, Some(PermissionMode::Manual), Some(PermissionMode::Plan)),
        ("kimi", false, Some(PermissionMode::Yolo), None),
        ("kimi", false, None, None),
    ] {
        let mut spec = open(provider, headless);
        spec.permission_mode = stored;
        spec.keep_guest_mode();
        assert_eq!(spec.permission_mode, expected, "{provider} {stored:?}");
    }
}

fn bench_open(mut body: serde_json::Value) -> Result<crate::Resolved, OpenError> {
    let facts = StubFacts { saved_permission: None, ..StubFacts::kimi() };
    body["cwd"] = json!("/w");
    let request = SessionOpenRequest { from_bench: true, ..SessionOpenRequest::parse(&serde_json::to_vec(&body).unwrap()).unwrap() };
    resolve_open(&request, &OpenCaller::Owner, &facts)
}

/// Sem a marca da bancada, que não vem no corpo, o pedido é recusado mesmo com a senha do dono.
#[test]
fn a_bench_session_only_opens_from_the_bench() {
    let facts = StubFacts { saved_permission: None, ..StubFacts::kimi() };
    for env in ["clean", "user", "user_no_memory"] {
        let body = json!({"name": "b", "cwd": "/w", "provider": "claude", "headless": true, "bench_env": env});
        let request = SessionOpenRequest::parse(&serde_json::to_vec(&body).unwrap()).unwrap();
        let refused = resolve_open(&request, &OpenCaller::Owner, &facts).unwrap_err();
        assert_eq!((refused.status, refused.code), (403, Some(crate::BENCH_OPEN_REFUSED)), "{env}");
        let opened = resolve_open(&SessionOpenRequest { from_bench: true, ..request }, &OpenCaller::Owner, &facts).unwrap();
        assert_eq!(opened.spec.bench_env.map(BenchEnv::name), Some(env));
    }
    assert!(SessionOpenRequest::parse(br#"{"cwd": "/w", "bench_env": "user", "from_bench": true}"#).is_err(), "a marca não vem de fora");
}

/// Os dois ambientes da bancada gravam a marca no spec, desligam o continuar sozinho e não mudam o provedor lembrado.
#[test]
fn a_bench_session_does_not_continue_alone_nor_keep_a_preference() {
    for env in ["clean", "user", "user_no_memory"] {
        for provider in ["claude", "codex"] {
            let resolved = bench_open(json!({"name": "b", "provider": provider, "headless": true, "bench_env": env,
                "remember_provider": true})).unwrap();
            assert_eq!(resolved.spec.bench_env.map(BenchEnv::name), Some(env), "{provider}");
            assert!(resolved.spec.auto_continue_off, "{provider} {env}: a bancada não continua sozinha");
            assert!(!resolved.remember_provider, "{provider} {env}: a bancada não grava preferência");
        }
    }
    let clean = bench_open(json!({"name": "b", "provider": "claude", "headless": true, "bench_env": "clean"})).unwrap();
    assert!(!clean.spec.jev && !clean.spec.code_mode, "o limpo não leva Jev nem Code Mode do padrão salvo");
    let normal = bench_open(json!({"name": "n", "provider": "claude", "headless": true, "remember_provider": true})).unwrap();
    assert!(normal.spec.bench_env.is_none() && !normal.spec.auto_continue_off && normal.remember_provider, "omitido = sessão normal");
}

/// O envelope de leitura só existe na sessão da bancada, e o pedido vai inteiro para o spec.
#[test]
fn bench_isolation_needs_bench_env_and_goes_to_the_spec() {
    let isolation = json!({"copy": "/w/agent", "scratch": "/w/scratch", "history": "/b/harness", "hide": ["/s"]});
    let refused = bench_open(json!({"name": "b", "provider": "claude", "headless": true, "bench_isolation": isolation})).unwrap_err();
    assert_eq!((refused.status, refused.code), (400, Some("bench_isolation_without_bench_env")));
    let resolved = bench_open(json!({"name": "b", "provider": "codex", "headless": true, "bench_env": "user", "bench_isolation": isolation})).unwrap();
    assert_eq!(serde_json::to_value(resolved.spec.bench_isolation).unwrap(), isolation);
    let unknown = SessionOpenRequest::parse(br#"{"cwd": "/w", "bench_env": "user", "bench_isolation": {"copy": "/a", "scratch": "/b", "history": "/c", "x": 1}}"#);
    assert!(unknown.is_err(), "campo desconhecido no envelope é recusado");
}

/// A marca lida do sidecar: só os dois nomes valem; ausente, nula, desconhecida ou de outro tipo = sessão normal.
#[test]
fn the_bench_mark_is_read_from_the_sidecar_by_name() {
    assert_eq!(BenchEnv::of_meta(&json!({"bench_env": "clean"})), Some(BenchEnv::Clean));
    assert_eq!(BenchEnv::of_meta(&json!({"bench_env": "user"})), Some(BenchEnv::User));
    assert_eq!(BenchEnv::of_meta(&json!({"bench_env": "user_no_memory"})), Some(BenchEnv::UserNoMemory));
    assert_eq!(BenchEnv::UserNoMemory.name(), "user_no_memory");
    assert_eq!(json!(BenchEnv::UserNoMemory), json!("user_no_memory"), "o nome no fio é o mesmo do name()");
    for meta in [json!({}), json!({"bench_env": null}), json!({"bench_env": "sujo"}), json!({"bench_env": true}), json!(null)] {
        assert_eq!(BenchEnv::of_meta(&meta), None, "{meta}");
    }
}

#[test]
fn the_clean_bench_refuses_what_brings_back_someones_environment() {
    let open = |extra: serde_json::Value, env: &str| {
        let mut body = json!({"name": "b", "provider": "claude", "headless": true, "bench_env": env});
        for (key, value) in extra.as_object().unwrap() { body[key] = value.clone(); }
        bench_open(body).err().map(|error| (error.status, error.code.unwrap_or("-")))
    };
    for extra in [json!({"read_only": true}), json!({"claude_customizations": {}}), json!({"code_mode": true}), json!({"jev": true}),
        json!({"link": true}), json!({"headless": false})] {
        assert_eq!(open(extra.clone(), "clean"), Some((400, "bench_env_conflict")), "{extra}");
    }
    // Só a ligação pedida conflita: omitida, a bancada abre solta (`link_plan`); `false` nunca liga.
    assert_eq!(open(json!({"link": false}), "clean"), None);
    assert_eq!(open(json!({}), "clean"), None);
    assert_eq!(open(json!({"jev": true, "code_mode": true}), "user"), None, "o ambiente do usuário aceita as escolhas dele");
    assert_eq!(open(json!({"headless": false}), "user"), Some((400, "bench_env_conflict")), "a bancada só abre sem terminal");
    assert_eq!(open(json!({"provider": "antigravity"}), "clean"), Some((400, "bench_clean_unsupported")));
    assert_eq!(open(json!({"provider": "antigravity"}), "user"), None);
    assert_eq!(open(json!({"provider": "pi", "headless": false}), "clean"), Some((400, "bench_clean_unsupported")));
    let unknown = SessionOpenRequest::parse(br#"{"cwd": "/w", "bench_env": "sujo"}"#).unwrap_err();
    assert_eq!((unknown.status, unknown.code), (422, Some("erro_corpo_invalido")));
}

/// O ambiente do usuário sem memória segue as regras do `user` (só sem terminal, aceita as escolhas dele) e só
/// existe onde o lançador sabe desligar a memória: Claude e Codex.
#[test]
fn the_user_bench_without_memory_follows_user_and_needs_a_harness_that_turns_memory_off() {
    let open = |extra: serde_json::Value| {
        let mut body = json!({"name": "b", "provider": "claude", "headless": true, "bench_env": "user_no_memory"});
        for (key, value) in extra.as_object().unwrap() { body[key] = value.clone(); }
        bench_open(body).err().map(|error| (error.status, error.code.unwrap_or("-"), error.msg))
    };
    assert_eq!(open(json!({"jev": true, "code_mode": true})), None, "aceita as escolhas do usuário, como o user");
    assert_eq!(open(json!({"provider": "codex"})), None);
    assert_eq!(open(json!({"headless": false})).map(|(s, c, _)| (s, c)), Some((400, "bench_env_conflict")), "só sem terminal");
    let (status, code, message) = open(json!({"provider": "antigravity"})).expect("antigravity recusado");
    assert_eq!((status, code), (400, "bench_no_memory_unsupported"));
    assert!(message.contains("antigravity") && message.contains("memória"), "{message}");
    assert_eq!(open(json!({"provider": "pi", "headless": false})).map(|(s, c, _)| (s, c)), Some((400, "bench_no_memory_unsupported")));
}
