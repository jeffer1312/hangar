//! Descoberta local das fontes de custos, sem consultar o backend Python.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::account_info;
use super::collect::{
    AntigravityScope, ClaudeScope, CodexScope, CollectError, KimiScope, PiScope, ScopeSource, Scopes,
};
use crate::accounts::{
    Provider,
    catalog::{Account, AccountService, resolved},
    environment::AccountEnvironment,
};
use crate::list::discover_other::Dirs;

pub struct NativeScopes {
    accounts: AccountService,
    dirs: Dirs,
    repo: PathBuf,
}

impl NativeScopes {
    pub fn new(mut env: AccountEnvironment, dirs: Dirs, repo: PathBuf) -> Self {
        env.claude_base = dirs.claude.clone();
        env.codex_default = dirs.codex_home.clone();
        Self {
            accounts: AccountService::new(env),
            dirs,
            repo,
        }
    }
}

impl ScopeSource for NativeScopes {
    fn fetch(&self) -> Result<Scopes, CollectError> {
        let catalog = self.accounts.claude_catalog().map_err(|error| {
            tracing::warn!(code = error.code, "custos: catálogo Claude indisponível");
            CollectError::NoScopes
        })?;
        let mut claude = Vec::new();
        for entry in catalog.as_array().ok_or(CollectError::NoScopes)? {
            let path = entry["path"].as_str().ok_or(CollectError::NoScopes)?;
            let label = entry["label"].as_str().ok_or(CollectError::NoScopes)?;
            let (uuid, label) = account_info(Path::new(path), &self.accounts.env.home, label)?;
            claude.push(ClaudeScope {
                root: Path::new(path).join("projects"),
                account: format!("anthropic:{uuid}"),
                label,
            });
        }
        // O rótulo é da identidade da conta, compartilhado pelas pastas que guardam o mesmo UUID.
        let labels: BTreeMap<_, _> = claude
            .iter()
            .map(|scope| (scope.account.clone(), scope.label.clone()))
            .collect();
        for scope in &mut claude {
            if let Some(label) = labels.get(&scope.account) {
                scope.label.clone_from(label);
            }
        }
        let accounts = match self.accounts.snapshot(Provider::Codex) {
            Ok(accounts) => accounts,
            Err(error) if error.code == "account_storage_unavailable" => {
                // A leitura anterior conserva a conta padrão quando não consegue enumerar as adicionais.
                tracing::warn!(
                    code = error.code,
                    "custos: contas Codex indisponíveis; conserva a padrão"
                );
                vec![Account {
                    id: "default".into(),
                    home: self.dirs.codex_home.clone(),
                    is_default: true,
                }]
            }
            Err(error) => {
                tracing::warn!(code = error.code, "custos: catálogo Codex recusado");
                return Err(CollectError::NoScopes);
            }
        };
        let codex = accounts
            .into_iter()
            .map(|account| {
                let home = resolved(&account.home);
                CodexScope {
                    account: format!("codex:{}", home.display()),
                    label: format!("Codex · {}", account.id),
                    home,
                }
            })
            .collect();
        let omp = self.dirs.omp_agent.join("sessions");
        let mut pi = Vec::new();
        for (root, source) in [(&self.dirs.pi_sessions, "pi"), (&omp, "omp")] {
            if source == "omp" && root == &self.dirs.pi_sessions {
                if crate::warn_limit::allow(None, "costs_shared_pi_omp_root") {
                    tracing::warn!(
                        code = "costs_shared_pi_omp_root",
                        "custos: Pi e omp compartilham raiz; contabiliza somente Pi"
                    );
                }
                continue;
            }
            if root.is_dir() {
                pi.push(PiScope {
                    root: root.clone(),
                    source: source.into(),
                });
            }
        }
        let kimi_root = self.dirs.kimi_home.join("sessions");
        let kimi = kimi_root.is_dir().then(|| KimiScope {
            root: kimi_root,
            index: self.dirs.kimi_home.join("session_index.jsonl"),
        });
        // As contas Google, como em `/api/credenciais`: o mesmo id identifica a conta nos custos.
        let home = &self.accounts.env.home;
        let antigravity = hangar_antigravity::paths::known_accounts(home)
            .into_iter()
            .filter(|account| account.brain_dir(home).is_dir())
            .map(|account| AntigravityScope {
                root: account.brain_dir(home),
                history: account.data_dir(home).join("history.jsonl"),
                account: format!(
                    "antigravity:{}",
                    resolved(&account.gemini_dir(home)).to_string_lossy()
                ),
                label: format!("Antigravity · {}", crate::accounts::antigravity::label(&account)),
            })
            .collect();
        let opencode = Some(hangar_opencode::mirror::dir(home)).filter(|root| root.is_dir());
        Ok(Scopes {
            claude,
            codex,
            pi,
            kimi,
            repo: self.repo.clone(),
            antigravity,
            opencode,
        })
    }
}
