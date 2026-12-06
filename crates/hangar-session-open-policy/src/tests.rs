use serde_json::json;

use crate::{
    AgentProvider, CodexCatalogError, CodexLogin, CreatorFacts, Defaults, OpenCaller, OpenError,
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
