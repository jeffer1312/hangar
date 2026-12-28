//! O preparo conserva a guarda até as operações nativas terminarem, mesmo sem o chamador.
use super::{
    AccountKey, AccountService, GuardMode, Provider,
    bridge::AccountsBridge,
    catalog::{Account, AccountError, idle_sync},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

/// As etapas compartilham a integração nativa e a mesma identidade de conta.
pub trait CodexSetup: Send + Sync {
    fn update(self: Arc<Self>, force: bool) -> futures_util::future::BoxFuture<'static, Result<Value, String>>;
    fn repair(self: Arc<Self>, account: Account) -> futures_util::future::BoxFuture<'static, Result<Option<bool>, String>>;
    fn project(self: Arc<Self>, account: Account, cwd: String) -> futures_util::future::BoxFuture<'static, Result<(), String>>;
    fn inherit(self: Arc<Self>, account: Account, force: bool) -> futures_util::future::BoxFuture<'static, Result<Value, String>>;
    /// Uma abertura passou: a manutenção ao fundo confere se a fonte mudou.
    fn wake(&self) {}
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareRequest {
    pub operation: String,
    pub instance: String,
    pub key: AccountKey,
    pub account_id: String,
    pub seed: bool,
    pub force: bool,
    /// Só lido: registro interrompido de versão anterior ainda o traz.
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Clone)]
pub struct PreparationState {
    pub running: bool,
    /// Manutenção: o resultado anterior segue publicado enquanto ela roda.
    pub background: bool,
    pub force_pending: bool,
    pub result: Value,
}
pub type Preparations = Arc<Mutex<HashMap<AccountKey, PreparationState>>>;
pub type PreparationGates = super::locks::KeyedGates;
pub const PREPARED_MARKER: &str = ".hangar-prepared-v1";
/// O mesmo `_RETENTATIVA` de `codex_integracao.py`.
const PARTIAL_RETRY: Duration = Duration::from_secs(300);
/// Abaixo dos 5 s que o lançador dá a cada pedido.
const PROJECT_WAIT: Duration = Duration::from_secs(2);
const BACKGROUND_WAIT: Duration = Duration::from_secs(20);

pub fn running() -> Value {
    json!({"status":"running","trust_pending":false,"issues":[],"etapa":null})
}
pub fn failed(code: &str) -> Value {
    json!({"status":"error","trust_pending":false,"issues":[{"code":code,"params":{}}]})
}
fn failed_because(code: &str, error: &str) -> Value {
    json!({"status":"error","trust_pending":false,"issues":[{"code":code,"params":{"error":error}}]})
}

impl AccountService {
    fn codex_preparation_service(&self) -> Result<Arc<dyn CodexSetup>, AccountError> {
        self.codex_setup.lock().unwrap_or_else(|error| error.into_inner()).as_ref().and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| AccountError::new(503, "codex_setup_unavailable", "o serviço de integração Codex não está disponível", json!({})))
    }

    async fn finish_codex_preparation(&self, account: &Account, source: &Value, mut result: Value) -> Value {
        // Por atalho, os hooks da conta valem já: a pendência da padrão não segura a aprovação deles.
        let linked = result["status"] == "ready" && hangar_codex_account_sync::links::active(&account.home);
        merge_source_status(source, &mut result);
        if linked || result["status"] == "ready" {
            let pending = match self.codex_preparation_service() {
                Ok(service) => service.repair(account.clone()).await,
                Err(_) => return failed("codex_setup_unavailable"),
            };
            match pending {
                Ok(Some(pending)) => result["trust_pending"] = json!(pending),
                Ok(None) => return failed("codex_cli_missing"),
                Err(error) => return failed_because("codex_account_prepare_failed", &error),
            }
        }
        result
    }

    /// Pede o preparo ao fundo e devolve o último estado gravado: preparo lento ou com falha nunca
    /// segura nem recusa a abertura, nem na primeira vez da conta. Só recusa a conta em login, saída ou
    /// exclusão, que ficaria sem dono debaixo da sessão, e a que já não existe.
    pub async fn prepare_for_session(&self, account: &Account, bridge: Option<AccountsBridge>) -> Result<Value, AccountError> {
        let prepared = Self::prepared(account);
        let asked = match bridge {
            Some(bridge) => self.prepare(account, bridge, false).await,
            None => self.admit(account).and_then(|_| Err(AccountError::new(503, "account_prepare_bridge_unavailable", "o preparo não pode ser pedido", json!({})))),
        };
        let status = match asked {
            Ok(status) => status,
            // 4xx é da conta (ocupada ou apagada); 5xx é do serviço, e a conta abre como está.
            Err(error) if error.status < 500 => return Err(error),
            Err(error) => {
                tracing::warn!(code="codex_prepare_request_failed", reason=error.code, account=%account.id, "o preparo não foi pedido; a conta abre como está");
                return Ok(failed(error.code));
            }
        };
        if prepared && let Ok(setup) = self.codex_preparation_service() { setup.wake(); }
        Ok(match AccountKey::new(Provider::Codex, &account.home) {
            Ok(key) if status["status"] == "running" => self.stored_status(account, &key),
            _ => status,
        })
    }

    /// Algum preparo desta conta já terminou; falha e rodada em andamento não desfazem isso.
    pub fn prepared(account: &Account) -> bool {
        account.home.join(PREPARED_MARKER).is_file()
    }

    fn preparation_gate(&self, key: &AccountKey) -> Arc<tokio::sync::Mutex<()>> {
        self.preparation_gates.gate(key)
    }
    pub(crate) fn sidecar(
        &self,
        key: &AccountKey,
        extension: &str,
    ) -> Result<PathBuf, AccountError> {
        self.locks
            .sidecar(key, extension)
            .map_err(|_| AccountError::io())
    }
    pub fn preparation_path(&self, key: &AccountKey) -> Result<PathBuf, AccountError> {
        self.sidecar(key, "prepare.json")
    }
    pub(crate) fn result_path(&self, key: &AccountKey) -> Result<PathBuf, AccountError> {
        self.sidecar(key, "prepare-result.json")
    }
    pub(crate) fn force_path(&self, key: &AccountKey) -> Result<PathBuf, AccountError> {
        self.sidecar(key, "prepare-force.json")
    }
    /// Parcial gravado há menos de `PARTIAL_RETRY`: aberturas próximas o reaproveitam, e a primeira
    /// depois dele tenta de novo (a fonte pode ter voltado), como a integração nativa faz.
    fn recent(marker: &Path) -> bool {
        std::fs::metadata(marker)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age < PARTIAL_RETRY))
    }
    pub(crate) fn persist(path: &Path, value: &Value) -> Result<(), AccountError> {
        // A publicação atômica usa o mesmo volume e não remove o lock de existência.
        hangar_core::fs::atomic_write(path, value.to_string().as_bytes())
            .map_err(|_| AccountError::io())
    }
    fn clear_force(&self, key: &AccountKey) -> Result<(), AccountError> {
        match std::fs::remove_file(self.force_path(key)?) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(AccountError::io()),
        }
    }
    pub fn stored_status(&self, account: &Account, key: &AccountKey) -> Value {
        let Ok(state) = hangar_codex_account_sync::state_file(&self.env.home, &account.home) else {
            return failed("codex_account_state_invalid");
        };
        let paths = [self.result_path(key).ok(), state];
        let mut available = Vec::new();
        for path in paths.into_iter().flatten() {
            match std::fs::metadata(&path).and_then(|metadata| metadata.modified()) {
                Ok(modified) => available.push((modified, path)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return failed("codex_account_state_invalid"),
            }
        }
        // Uma passagem pelo fallback pode publicar estado posterior ao último filho Rust.
        available.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
        for (_, path) in available {
            match std::fs::read(&path) {
                Ok(bytes) => {
                    return serde_json::from_slice::<Value>(&bytes)
                        .ok()
                        .map(|value| value.get("public").cloned().unwrap_or(value))
                        .filter(|value| {
                            matches!(
                                value["status"].as_str(),
                                Some("idle" | "running" | "ready" | "partial" | "error")
                            )
                        })
                        .unwrap_or_else(|| failed("codex_account_state_invalid"));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return failed("codex_account_state_invalid"),
            }
        }
        let marker = account.home.join(PREPARED_MARKER);
        if account.is_default && marker.is_file() {
            // A marca parcial continua parcial: lida como pronta, nunca mais tentaria de novo.
            let partial = std::fs::read(&marker).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|value| value["status"] == "partial");
            json!({"status":if partial {"partial"} else {"ready"},"trust_pending":false,"issues":[],"etapa":null,"herdado":null})
        } else {
            idle_sync()
        }
    }
    pub async fn preparation_status(&self, account: &Account, bridge: &AccountsBridge) -> Value {
        let Ok(key) = AccountKey::new(Provider::Codex, &account.home) else {
            return failed("account_prepare_invalid");
        };
        if let Some(state) = self.preparations.lock().unwrap().get(&key) {
            let mut result = state.result.clone();
            if state.running && !state.background && result["etapa"] != "principal" {
                let current = self.stored_status(account, &key);
                if current["status"] == "running" { result["etapa"] = current["etapa"].clone(); }
            }
            return result;
        }
        let Ok(path) = self.preparation_path(&key) else {
            return failed("account_prepare_invalid");
        };
        match std::fs::read(path) {
            Ok(bytes) => {
                let Ok(previous) = serde_json::from_slice::<PrepareRequest>(&bytes) else {
                    return failed("account_prepare_invalid");
                };
                if previous.key != key || previous.account_id != account.id {
                    return failed("account_prepare_invalid");
                }
                if self.preparation_gate(&key).try_lock().is_err() {
                    return running();
                }
                let Ok(guard) = self.locks.try_acquire(&key, GuardMode::Shared) else {
                    return failed("account_prepare_busy");
                };
                let mut states = self.preparations.lock().unwrap();
                if let Some(state) = states.get(&key) {
                    return state.result.clone();
                }
                states.insert(
                    key.clone(),
                    PreparationState {
                        running: true,
                        background: false,
                        force_pending: self.force_path(&key).is_ok_and(|path| path.exists()),
                        result: running(),
                    },
                );
                let (service, bridge, account) = (self.clone(), bridge.clone(), account.clone());
                tokio::spawn(async move {
                    let _guard = guard;
                    let gate = service.preparation_gate(&key);
                    let serial = gate.lock().await;
                    // A ausência da tarefa após reinício não confirma efeitos da operação anterior.
                    let integration = super::integration_lock::exclusive(&account.home.join(".hangar-integracao.lock")).await;
                    let result = if integration.is_ok() { failed("account_prepare_interrupted") }
                        else { failed("account_prepare_state_failed") };
                    let result =
                        if std::fs::remove_file(service.preparation_path(&key).unwrap()).is_err() {
                            failed("account_prepare_state_failed")
                        } else {
                            result
                        };
                    drop(integration);
                    drop(serial);
                    service
                        .complete_preparation(&key, &account, &bridge, result, false)
                        .await;
                });
                running()
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let stored = self.stored_status(account, &key);
                if stored["status"] != "running" { return stored; }
                // Gravado sem rodada em memória é de um servidor que caiu; a que começou agora já está no mapa.
                self.preparations.lock().unwrap().get(&key).map_or_else(|| failed("account_prepare_interrupted"), |state| state.result.clone())
            }
            Err(_) => failed("account_prepare_invalid"),
        }
    }
    pub async fn prepare(
        &self,
        account: &Account,
        bridge: AccountsBridge,
        force: bool,
    ) -> Result<Value, AccountError> {
        self.begin(account, bridge, force, false).await
    }
    /// Refaz a conta pronta sem forçar a rodada da padrão, e volta quando terminar.
    pub async fn refresh(&self, account: &Account, bridge: AccountsBridge) -> Result<Value, AccountError> {
        let key = AccountKey::new(Provider::Codex, &account.home).map_err(|_| AccountError::io())?;
        self.begin(account, bridge.clone(), false, true).await?;
        while self.preparations.lock().unwrap().get(&key).is_some_and(|state| state.running) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        Ok(self.preparation_status(account, &bridge).await)
    }
    /// Até quando esperar a guarda exclusiva: a manutenção ao fundo não é motivo de recusa.
    pub fn background_deadline(&self, key: &AccountKey) -> std::time::Instant {
        let background = self.preparations.lock().unwrap().get(key).is_some_and(|state| state.running && state.background);
        std::time::Instant::now() + if background { BACKGROUND_WAIT } else { Duration::ZERO }
    }
    /// A guarda compartilhada da conta, relida já com ela: em login, saída ou exclusão é 409; apagada, 404.
    fn admit(&self, account: &Account) -> Result<(AccountKey, super::AccountGuard), AccountError> {
        let key =
            AccountKey::new(Provider::Codex, &account.home).map_err(|_| AccountError::io())?;
        let guard = self.locks.try_acquire(&key, GuardMode::Shared).map_err(|error| match error {
            super::LockError::Busy => AccountError::new(409, "account_busy", "a conta está em login, saída ou exclusão; tente quando terminar", json!({})),
            super::LockError::Io(_) => AccountError::io(),
        })?;
        self.resolve(Provider::Codex, &account.id)?;
        Ok((key, guard))
    }
    async fn begin(
        &self,
        account: &Account,
        bridge: AccountsBridge,
        force: bool,
        refresh: bool,
    ) -> Result<Value, AccountError> {
        let (key, guard) = self.admit(account)?;
        let force_pending = self.force_path(&key)?.try_exists().map_err(|_| AccountError::io())?;
        let marker = account.home.join(PREPARED_MARKER);
        let prepared = if !force && !refresh && !force_pending && marker.is_file() {
            self.preparation_status(account, &bridge).await
        } else {
            Value::Null
        };
        let stored = refresh.then(|| self.stored_status(account, &key));
        {
            let mut states = self.preparations.lock().unwrap();
            if let Some(state) = states.get_mut(&key).filter(|state| state.running) {
                state.force_pending |= force;
                if force {
                    Self::persist(&self.force_path(&key)?, &json!(true))?;
                    if std::mem::take(&mut state.background) {
                        state.result = running();
                    }
                }
                return Ok(state.result.clone());
            }
            if prepared["status"] == "ready" || (prepared["status"] == "partial" && Self::recent(&marker)) {
                return Ok(prepared);
            }
            // Arquivo parado em "running" é de uma rodada que caiu, não um resultado a manter.
            let previous = stored
                .map(|stored| states.get(&key).map_or(stored, |state| state.result.clone()))
                .filter(|value| value["status"] != "running");
            // Sem isto, uma queda antes do primeiro resultado leria "idle", e a manutenção não refaria a conta.
            if self.stored_status(account, &key)["status"] == "idle" {
                Self::persist(&self.result_path(&key)?, &running())?;
            }
            states.insert(
                key.clone(),
                PreparationState {
                    running: true,
                    background: previous.is_some(),
                    force_pending: self.force_path(&key).is_ok_and(|path| path.exists()),
                    result: previous.unwrap_or_else(running),
                },
            );
        }
        let service = self.clone();
        let account = account.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let result = service
                .run_preparation(Provider::Codex, &account, &bridge, false, force)
                .await
                .unwrap_or_else(|error| failed_because("account_prepare_failed", error.code));
            service
                .complete_preparation(&key, &account, &bridge, result, force)
                .await;
        });
        Ok(running())
    }
    async fn complete_preparation(
        &self,
        key: &AccountKey,
        account: &Account,
        bridge: &AccountsBridge,
        mut result: Value,
        mut forced: bool,
    ) {
        loop {
            {
                let mut states = self.preparations.lock().unwrap();
                let state = states.get_mut(key).unwrap();
                if state.force_pending && !forced {
                    state.force_pending = false;
                } else {
                    if forced && self.clear_force(key).is_err() {
                        result = failed("account_prepare_state_failed");
                    }
                    let marker = match result["status"].as_str() {
                        Some("ready")=>Some(json!({"version":1})),
                        Some("partial")=>Some(json!({"version":1,"status":"partial"})),
                        _=>None,
                    };
                    if marker.is_some_and(|marker| Self::persist(&account.home.join(PREPARED_MARKER),&marker).is_err()) {
                        result = failed("account_prepare_state_failed");
                    }
                    if self
                        .result_path(key)
                        .and_then(|path| Self::persist(&path, &result))
                        .is_err()
                    {
                        result = failed("account_prepare_state_failed");
                    }
                    if result["status"] == "error" {
                        tracing::warn!(code="codex_account_prepare_failed", account=%account.id, issues=%result["issues"], "o preparo da conta Codex falhou");
                    }
                    state.running = false;
                    state.background = false;
                    state.force_pending = false;
                    state.result = result;
                    return;
                }
            }
            forced = true;
            result = self
                .run_preparation(Provider::Codex, account, bridge, false, true)
                .await
                .unwrap_or_else(|error| failed_because("account_prepare_failed", error.code));
        }
    }
    pub async fn pretrust(
        &self,
        account: &Account,
        bridge: AccountsBridge,
        cwd: String,
    ) -> Result<Value, AccountError> {
        if !Path::new(&cwd).is_absolute() || !Path::new(&cwd).is_dir() {
            return Err(AccountError::new(
                400,
                "account_prepare_cwd_invalid",
                "pasta de trabalho inválida",
                json!({}),
            ));
        }
        let (_, guard) = self.admit(account)?;
        // Sem o portão nem a trava da integração: uma rodada ao fundo não segura a abertura.
        let (account_home, home, directory) = (account.clone(), account.home.clone(), cwd.clone());
        // A guarda vai com cada escrita, mesmo com o pedido cancelado: excluir a conta espera a última.
        let guard = tokio::task::spawn_blocking(move || {
            super::codex_trust::pretrust(&home, &directory);
            guard
        })
        .await
        .map_err(|_| AccountError::io())?;
        let setup = self.codex_preparation_service()?;
        let project = tokio::spawn(async move {
            let _guard = guard;
            if setup.project(account_home, cwd).await.is_err() {
                tracing::warn!(code="codex_project_instructions_failed", "instruções do projeto não foram preparadas");
            }
        });
        // Quem espera é a abertura: instruções lentas terminam ao fundo.
        match tokio::time::timeout(PROJECT_WAIT, project).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(code="codex_project_instructions_failed", %error, "a tarefa das instruções do projeto caiu"),
            Err(_) => tracing::info!(code="codex_project_instructions_late", "instruções do projeto seguem ao fundo"),
        }
        Ok(self.preparation_status(account, &bridge).await)
    }
    /// O preparo da pasta pendente de uma conta Claude, aqui mesmo: os eventos vão ao diário do
    /// servidor, e a resposta e o log levam o motivo de uma falha, o mesmo que o comando mostra. Bloqueante.
    pub fn seed_claude(&self, path: &Path) -> Result<(), AccountError> {
        let outcome = super::claude_config::seed(&self.env.home, Some(self.env.default_claude_json().as_path()), path);
        hangar_core::diag::record_blocking(hangar_core::diag::diary_dir_in(&self.env).as_deref(), &outcome.diary, "conta");
        outcome.result.map(drop).map_err(|error| {
            tracing::warn!(%error, "o preparo da conta Claude falhou");
            AccountError::new(500, "account_prepare_failed", format!("não foi possível preparar a conta: {}", error.cause()), json!({}))
        })
    }
    async fn run_preparation(
        &self,
        provider: Provider,
        account: &Account,
        bridge: &AccountsBridge,
        seed: bool,
        force: bool,
    ) -> Result<Value, AccountError> {
        let key = AccountKey::new(provider, &account.home).map_err(|_| AccountError::io())?;
        let gate = self.preparation_gate(&key);
        let _serial = gate.lock().await;
        let path = self.preparation_path(&key)?;
        // A trava de arquivo aguarda qualquer escritor da geração anterior antes da nova rodada.
        match std::fs::read(&path) {
            Ok(bytes) => {
                let previous: PrepareRequest =
                    serde_json::from_slice(&bytes).map_err(|_| AccountError::io())?;
                if previous.key != key || previous.account_id != account.id {
                    return Err(AccountError::io());
                }
                let _integration = super::integration_lock::exclusive(&account.home.join(".hangar-integracao.lock"))
                    .await.map_err(|_| AccountError::io())?;
                std::fs::remove_file(&path).map_err(|_| AccountError::io())?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(AccountError::io()),
        }
        // Obtido antes de gravar `prepare.json`: sem o serviço, nenhuma operação fica registrada.
        let setup = self.codex_preparation_service()?;
        if let Some(state) = self.preparations.lock().unwrap().get_mut(&key).filter(|state| !state.background) {
            state.result["etapa"] = json!("principal");
        }
        let source = match setup.clone().update(force).await {
            Ok(source) => source,
            Err(error) => return Ok(failed_because("codex_account_prepare_failed", &error)),
        };
        let request = PrepareRequest {
            operation: super::claude_login::nonce().map_err(|_| AccountError::io())?,
            instance: bridge.instance().into(),
            key,
            account_id: account.id.clone(),
            seed,
            force,
            cwd: None,
        };
        Self::persist(
            &path,
            &serde_json::to_value(&request).map_err(|_| AccountError::io())?,
        )?;
        if force {
            self.clear_force(&request.key)?;
        }
        if let Some(state) = self.preparations.lock().unwrap().get_mut(&request.key).filter(|state| !state.background) {
            state.result["etapa"] = Value::Null;
        }
        let result = setup.inherit(account.clone(), force).await
            .unwrap_or_else(|error| failed_because("codex_account_prepare_failed", &error));
        let result = self.finish_codex_preparation(account, &source, result).await;
        // Só publica o término depois que o executor nativo encerrou seus processos.
        std::fs::remove_file(&path).map_err(|_| AccountError::io())?;
        Ok(result)
    }
}

fn merge_source_status(source: &Value, result: &mut Value) {
    let optional = source["estado"] == "indisponivel" && source["etapa"]["codigo"] == "etapa_sem_claude";
    if source.is_object() && !optional && !matches!(source["estado"].as_str(), None | Some("ok" | "ocioso")) {
        if result["status"] == "ready" { result["status"] = json!("partial"); }
        if result.get("issues").is_none() { result["issues"] = json!([]); }
        if let Some(issues) = result["issues"].as_array_mut() {
            issues.insert(0, json!({"code":"codex_account_source_sync_incomplete","params":{"status":source["estado"]}}));
        }
    }
}

#[cfg(test)]
mod source_tests {
    use super::*;
    #[test]
    fn incomplete_source_preserves_account_issues_and_blocks_ready() {
        let mut result = json!({"status":"ready","issues":[{"code":"existing"}]});
        merge_source_status(&json!({"estado":"erro"}), &mut result);
        assert_eq!(result["status"], "partial");
        assert_eq!(result["issues"][0], json!({"code":"codex_account_source_sync_incomplete","params":{"status":"erro"}}));
        assert_eq!(result["issues"][1]["code"], "existing");
    }
    #[test]
    fn absent_claude_is_optional_but_other_unavailability_is_not() {
        let ready = json!({"status":"ready","issues":[]});
        let mut result = ready.clone();
        merge_source_status(&json!({"estado":"indisponivel","etapa":{"codigo":"etapa_sem_claude"}}), &mut result);
        assert_eq!(result, ready);
        merge_source_status(&json!({"estado":"indisponivel","etapa":{"codigo":"other"}}), &mut result);
        assert_eq!(result["status"], "partial");
    }
}
