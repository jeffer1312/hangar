//! Adaptação da transferência ao ciclo de vida e aos processos já possuídos pelo servidor.
use super::*;
use crate::accounts::AccountService;
use hangar_codex::client::{Client, Incoming};
use hangar_codex_transfer::{ImportOptions, NativeImport};
use hangar_conversation_transfer::{
    ImportBoundary, Store, TransferError, TransferPhase, TransferRecord,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

/// Recusa que passa sozinha quando o turno acaba: a troca pedida com `when_idle` espera em vez de falhar.
pub(crate) fn waits(code: &str) -> bool {
    matches!(code, "session_transfer_source_busy" | "session_transfer_queue_pending" | "session_transfer_busy" | "session_transfer_gate_unavailable")
}

/// A linha da fila que impede a transferência agora.
fn blocks_transfer(row: &Value, held: bool) -> bool {
    if held { row["delivered"] == true && row["confirmed"] != true } else { row["delivered"] != true || row["confirmed"] != true }
}

fn error(code: &str) -> TransferError {
    TransferError::new(code)
}
fn transfer_error(e: RuntimeError) -> TransferError {
    error(match e.code.as_str() {
        // O painel de terminal emprestado e a entrega ainda sem confirmação também passam sozinhos.
        "erro_sessao_iniciando" | "erro_sessao_esperando_resposta" | "erro_sessao_trabalhando"
        | "lifecycle_busy" | "lifecycle_uncertain" | "terminal_panel_active" => "session_transfer_source_busy",
        "erro_fila_pendente" => "session_transfer_queue_pending",
        _ => "session_transfer_source_changed",
    })
}
fn destination_error(failure:RuntimeError) -> TransferError {
    error("session_transfer_destination_failed").with_status(502).with_params(json!({"runtime_code":failure.code,"stage":"destination"}))
}

pub(crate) fn store(home: &Path) -> Store {
    Store::new(home.join(".hangar/conversation-transfers"))
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub credential_id: String,
    pub source_life: String,
    pub source_jsonl: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Com a sessão trabalhando, a troca espera ela ficar livre em vez de recusar; o que chegar à fila no meio
    /// vai ao Codex.
    #[serde(default)]
    pub when_idle: bool,
}
impl Request {
    pub(crate) fn valid(&self) -> bool {
        (self.credential_id.starts_with("codex:") || self.credential_id.starts_with("claude:"))
            && !self.source_life.is_empty()
            && !self.source_jsonl.is_empty()
            && self.model.as_ref().is_none_or(|m| !m.trim().is_empty())
            && self.effort.as_deref().is_none_or(|e| {
                ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"].contains(&e)
            })
    }
}

fn current_source(current:&Current,env:&crate::accounts::environment::AccountEnvironment) -> PathBuf {
    match &current.life {
        Life::Terminal {target} => PathBuf::from(&target.transcript),
        Life::Antigravity {transcript,..} => transcript.clone(),
        _ => super::super::claude_launch::transcript(env,&current.spec,&current.sid),
    }
}

fn unchanged_source(current:&Current,fresh:&Current,env:&crate::accounts::environment::AccountEnvironment) -> bool {
    current.spec.key == fresh.spec.key && current.sid == fresh.sid && current.generation == fresh.generation
        && current.spec.account == fresh.spec.account && current.spec.cwd == fresh.spec.cwd
        && current.spec.permission_mode == fresh.spec.permission_mode && current.previous_non_plan == fresh.previous_non_plan
        && current.spec.model == fresh.spec.model && current.spec.effort == fresh.spec.effort
        && current.spec.surface == fresh.spec.surface && current.spec.read_only == fresh.spec.read_only
        && crate::accounts::catalog::resolved(&current_source(current,env)) == crate::accounts::catalog::resolved(&current_source(fresh,env))
}

fn permission(current: &Current) -> Result<(&'static str, &'static str), TransferError> {
    let mode = current
        .spec
        .permission_mode
        .map(PermissionMode::name)
        .unwrap_or("");
    let base = if mode == "plan" {
        current.previous_non_plan.as_deref().unwrap_or("")
    } else {
        mode
    };
    let permission = match base {
        "bypassPermissions" => "Full Access",
        "manual" | "default" => "Ask for approval",
        "acceptEdits" => "Approve for me",
        "auto" if current.spec.provider == crate::session_open::AgentProvider::Antigravity => "Ask for approval",
        _ => return Err(error("session_transfer_invalid_permission_mode")),
    };
    Ok((permission, if mode == "plan" { "plan" } else { "default" }))
}

fn verify_restored_antigravity_conversation(info:&crate::transcript::InternalInfo,sid:&str,expected:&Path) -> Result<(),TransferError> {
    if info.provider == "antigravity" && info.session_key == sid && info.jsonl.as_deref().and_then(|path|path.canonicalize().ok())
        .zip(expected.canonicalize().ok()).is_some_and(|(actual,expected)|actual == expected) {Ok(())}
    else {Err(error("session_transfer_restore_failed"))}
}

// Uma segunda recuperação não pode disputar os processos da primeira.
fn operation(home: &Path, name: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<(PathBuf, String), Arc<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry((home.to_owned(), name.into()))
        .or_default()
        .clone()
}

fn processes(root: i64) -> Result<Value, TransferError> {
    let lives = tree(root).map_err(|_| error("session_transfer_process_identity_unknown"))?;
    let mut result = serde_json::Map::new();
    for (pid, birth) in lives {
        result.insert(
            pid.to_string(),
            json!({"started":birth,"command":command_digest(pid)?}),
        );
    }
    if !result.contains_key(&root.to_string()) {
        return Err(error("session_transfer_process_identity_unknown"));
    }
    Ok(Value::Object(result))
}

fn command_digest(pid: i64) -> Result<String, TransferError> {
    #[cfg(target_os = "linux")]
    let command = {
        let bytes = std::fs::read(format!("/proc/{pid}/cmdline"))
            .map_err(|_| error("session_transfer_process_identity_unknown"))?;
        String::from_utf8_lossy(&bytes).replace('\0', " ")
    };
    #[cfg(not(target_os = "linux"))]
    let command = SystemProcs::default()
        .argv_checked(pid)
        .map_err(|_| error("session_transfer_process_identity_unknown"))?
        .join(" ");
    if command.is_empty() {
        return Err(error("session_transfer_process_identity_unknown"));
    }
    Ok(digest(command.as_bytes()))
}

/// O processo `pid` gravado em `value` ainda é o mesmo: mesmo nascimento e mesmo comando.
fn recorded_alive(value: &Value, pid: i64) -> Result<bool, TransferError> {
    let identity = &value[pid.to_string()];
    let birth = identity["started"]
        .as_f64()
        .ok_or_else(|| error("session_transfer_invalid_record"))?;
    if super::super::lifecycle::process_absent(&SystemProcs::default(), pid, birth)
        .map_err(|_| error("session_transfer_process_identity_unknown"))?
    {
        return Ok(false);
    }
    Ok(command_digest(pid).ok().as_deref() == identity["command"].as_str())
}

async fn stop_recorded(value: &Value) -> Result<(), TransferError> {
    let values = value
        .as_object()
        .ok_or_else(|| error("session_transfer_invalid_record"))?;
    let mut lives = Vec::new();
    for (pid, identity) in values {
        let pid = pid
            .parse::<i64>()
            .map_err(|_| error("session_transfer_invalid_record"))?;
        let birth = identity["started"]
            .as_f64()
            .ok_or_else(|| error("session_transfer_invalid_record"))?;
        if !super::super::lifecycle::process_absent(&SystemProcs::default(), pid, birth)
            .map_err(|_| error("session_transfer_process_identity_unknown"))?
        {
            if identity["command"].as_str() != Some(command_digest(pid)?.as_str()) {
                return Err(error("session_transfer_process_identity_changed"));
            }
            lives.push((pid, birth));
        }
    }
    if lives.is_empty() {
        return Ok(());
    }
    force_kill(&lives);
    wait_gone(lives, Duration::from_secs(5))
        .await
        .map_err(|_| error("session_transfer_import_cleanup_unconfirmed"))
}

/// O cliente não executa ferramenta nem inferência durante a preparação.
struct ImportClient {
    client: Client,
    child: tokio::process::Child,
    tree: crate::terminal_process::CommandTree,
    drain: tokio::task::JoinHandle<()>,
    store: Store,
    record: TransferRecord,
    service: AccountService,
    models: Arc<crate::dictation::catalog::Models>,
    account_home: PathBuf,
    // O catálogo de modelos muda com a versão do cliente; vale a do Codex que importa.
    codex_version: String,
    /// Modo de colaboração anunciado por thread, e o aviso para quem espera por ele.
    modes: Arc<(Mutex<HashMap<String, String>>, tokio::sync::Notify)>,
}
impl NativeImport for ImportClient {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, TransferError> {
        self.client
            .request_method(method, params, Duration::from_secs(60))
            .await
            .map_err(|_| error("session_transfer_native_import_failed"))
    }
    async fn raw_model(&mut self, config: &Value, model: &str) -> Result<Value, TransferError> {
        self.models
            .raw_model(
                &self.service,
                &self.account_home,
                config,
                model,
                &self.codex_version,
            )
            .await
            .map_err(error)
    }
    async fn save_destination(
        &mut self,
        destination: Value,
        boundary: Option<ImportBoundary>,
    ) -> Result<(), TransferError> {
        self.record.destination_meta = Some(destination);
        self.record.boundary = boundary;
        self.store.save(&self.record)
    }
    async fn mode_applied(&mut self, thread: &str, wanted: &str) -> bool {
        let (modes, changed) = &*self.modes;
        let current = || modes.lock().unwrap_or_else(|e| e.into_inner()).get(thread).cloned();
        let wait = async {
            loop {
                // Inscrito antes de olhar o mapa: um anúncio entre a leitura e a espera não se perde.
                let notified = changed.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if current().as_deref() == Some(wanted) {
                    return;
                }
                notified.await;
            }
        };
        if tokio::time::timeout(Duration::from_secs(10), wait).await.is_ok() {
            return true;
        }
        tracing::warn!(transfer=%self.record.id,wanted,announced=?current(),"o Codex não anunciou o modo pedido na importação");
        false
    }
}
impl ImportClient {
    async fn open(
        service: AccountService,
        models: Arc<crate::dictation::catalog::Models>,
        account: &crate::accounts::catalog::Account,
        record: &TransferRecord,
        limit: usize,
        codex_version: String,
    ) -> Result<Self, TransferError> {
        let store = store(&service.env.home);
        let mut private = store.runtime(&record.id)?;
        let mut command = service
            .codex_command()
            .ok_or_else(|| error("session_transfer_native_unavailable"))?;
        command
            .args([
                "app-server",
                "--stdio",
                "-c",
                &format!("tool_output_token_limit={limit}"),
            ])
            .env_clear()
            .envs(service.env.codex(account))
            .env("CP_SESSION_NAME", &record.name)
            .env(
                "CP_SESSION_KEY",
                record.origin_meta["key"].as_str().unwrap_or(""),
            )
            .current_dir(record.origin_meta["cwd"].as_str().unwrap_or(""))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        for key in crate::terminal_process::PRIVATE_ENV_KEYS {
            command.env_remove(key);
        }
        command.env_remove("TMUX").env_remove("TMUX_PANE");
        let mut tree = crate::terminal_process::CommandTree::configure(&mut command)
            .map_err(|_| error("session_transfer_native_unavailable"))?;
        // Gravado só aqui: daqui em diante um processo pode existir sem identidade registrada.
        private["import_launching"] = json!(true);
        store.write_runtime(&record.id, &private)?;
        let (client, mut incoming, mut child) = match Client::spawn_stdio(command) {
            Ok(started) => started,
            Err(_) => {
                private["import_launching"] = json!(false);
                private["import_stopped"] = json!(true);
                store.write_runtime(&record.id, &private)?;
                return Err(error("session_transfer_native_unavailable"));
            }
        };
        if tree.attach(&child).is_err() {
            let _ = child.start_kill();
            if child.wait().await.is_ok() {
                private["import_launching"] = json!(false);
                private["import_stopped"] = json!(true);
                store.write_runtime(&record.id, &private)?;
            }
            return Err(error("session_transfer_native_unavailable"));
        }
        let saved = match child.id() {
            Some(pid) => (|| {
                private["import_processes"] = processes(i64::from(pid))?;
                private["import_pid"] = json!(pid);
                private["import_launching"] = json!(false);
                store.write_runtime(&record.id, &private)
            })(),
            None => Err(error("session_transfer_process_identity_unknown")),
        };
        if let Err(e) = saved {
            crate::terminal_process::finish(&mut tree).await;
            // Só a espera confirmada prova que nada ficou vivo; sem ela a limpeza segue em aberto.
            if child.wait().await.is_ok() {
                private["import_launching"] = json!(false);
                private["import_stopped"] = json!(true);
                if let Err(write) = store.write_runtime(&record.id, &private) {
                    tracing::warn!(transfer=%record.id,code=%write.code,"importador parado sem registro gravado");
                }
            }
            return Err(e);
        }
        let responder = client.clone();
        let modes: Arc<(Mutex<HashMap<String, String>>, tokio::sync::Notify)> = Arc::default();
        let announced = modes.clone();
        let drain = tokio::spawn(async move {
            while let Some(event) = incoming.recv().await {
                match event {
                    Incoming::Request { id, .. } => {
                        let _ = responder
                            .respond(
                                id,
                                Err((-32601, "a importação não executa ferramentas".into())),
                            )
                            .await;
                    }
                    Incoming::Notification { method, params } if method == "thread/settings/updated" => {
                        let mode = params["threadSettings"]["collaborationMode"]["mode"].as_str();
                        if let (Some(thread), Some(mode)) = (params["threadId"].as_str(), mode) {
                            let (map, changed) = &*announced;
                            map.lock().unwrap_or_else(|e| e.into_inner()).insert(thread.to_owned(), mode.to_owned());
                            changed.notify_waiters();
                        } else {
                            tracing::warn!("thread/settings/updated sem threadId ou modo de colaboração na importação");
                        }
                    }
                    Incoming::Notification { .. } => {}
                }
            }
        });
        Ok(Self {
            client,
            child,
            tree,
            drain,
            store,
            record: record.clone(),
            service,
            models,
            account_home: account.home.clone(),
            codex_version,
            modes,
        })
    }
    async fn close(&mut self) -> Result<(), TransferError> {
        let saved = (|| {
            let mut private = self.store.runtime(&self.record.id)?;
            if let Some(pid) = self.child.id()
                && let Ok(lives) = processes(i64::from(pid))
            {
                private["import_processes"] = lives;
                private["import_tree_final"] = json!(true);
                self.store.write_runtime(&self.record.id, &private)?;
            }
            Ok::<_, TransferError>(private)
        })();
        self.drain.abort();
        crate::terminal_process::finish(&mut self.tree).await;
        self.child
            .wait()
            .await
            .map_err(|_| error("session_transfer_import_cleanup_unconfirmed"))?;
        let mut private = saved?;
        private["import_stopped"] = json!(true);
        self.store.write_runtime(&self.record.id, &private)?;
        Ok(())
    }
}

/// A conta de destino e a versão do Codex que vai importar. A versão não é comparada com nenhuma:
/// a importação confere cada resposta que usa, e o workflow `codex-schema` confere o Codex novo.
async fn check_target(
    service: &AccountService,
    id: &str,
) -> Result<(crate::accounts::catalog::Account, String), TransferError> {
    let accounts = service
        .visible_codex_accounts()
        .map_err(|_| error("session_transfer_unknown_account").with_status(400))?;
    let account = accounts
        .into_iter()
        .find(|a| {
            format!(
                "codex:{}",
                crate::accounts::catalog::resolved(&a.home).display()
            ) == id
        })
        .ok_or_else(|| error("session_transfer_unknown_account").with_status(400))?;
    let auth = service.read_codex_auth(&account).await;
    if auth["status"] != "connected" {
        return Err(error("session_transfer_login_required"));
    }
    let quota = service
        .quotas(None, false, false)
        .await
        .map_err(|_| error("session_transfer_account_unavailable"))?;
    if quota
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["id"] == id && row["estado"] == "lida")
        .any(|row| {
            row["janelas"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|w| w["pct"].as_f64().is_some_and(|p| p >= 99.0))
        })
    {
        return Err(error("session_transfer_account_full"));
    }
    let mut command = service
        .codex_command()
        .ok_or_else(|| error("session_transfer_native_unavailable"))?;
    command
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(10), command.output())
        .await
        .ok()
        .and_then(Result::ok)
        .filter(|o| o.status.success())
        .ok_or_else(|| error("session_transfer_native_unavailable"))?;
    // O mesmo leitor do catálogo: os dois pedem a lista de modelos com a mesma versão.
    let version = crate::codex_tui::update::cli_version(&String::from_utf8_lossy(&output.stdout))
        .ok_or_else(|| error("session_transfer_native_unavailable"))?;
    Ok((account, version))
}

impl RuntimeRegistry {
    pub(crate) async fn transfer_key(&self, name: &str) -> Result<Option<String>, TransferError> {
        if let Some(spec) =
            crate::session_open::record::from_sidecars(&self.codex_environment().home, name)
                .map_err(|_| error("session_transfer_source_changed"))?
        {
            return Ok(Some(spec.key));
        }
        if let Some((key, _, _, _)) = self.terminal_life(name).await {
            return Ok(Some(key));
        }
        if let Some(watcher) = self.watcher_ref() {
            let target = crate::session_open::terminal::target(cfg!(windows), name);
            if let Some(shown) = watcher
                .mux_text(&["show-environment", "-t", &target, "CP_SESSION_KEY"])
                .await
            {
                return Ok(shown
                    .trim()
                    .strip_prefix("CP_SESSION_KEY=")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned));
            }
        }
        crate::session_open::record::live(&self.codex_environment().home, name)
            .map(|spec| spec.map(|spec| spec.key))
            .map_err(|_| error("session_transfer_source_changed"))
    }
    pub(crate) async fn transfer_blocked(&self, name: &str) -> bool {
        let records = match store(&self.codex_environment().home).incomplete_for_session(name) {
            Ok(records) => records,
            Err(failure) => {
                tracing::warn!(session=%name,code=%failure.code,"registros desta transferência não puderam ser lidos");
                return true;
            }
        };
        if records.is_empty() {
            return false;
        }
        let key = match self.transfer_key(name).await {
            Ok(key) => key,
            Err(_) => return true,
        };
        records
            .iter()
            .any(|r| key.as_ref().is_none_or(|key| r.origin_meta["key"] == *key))
    }
    pub(crate) async fn pending_transfer_lives(
        &self,
    ) -> Result<HashMap<String, String>, TransferError> {
        let mut lives = HashMap::new();
        let scan = store(&self.codex_environment().home).scan_incomplete()?;
        for id in scan.invalid_ids {
            tracing::warn!(transfer=%id,code="session_transfer_invalid_record","registro inválido excluído dos fatos de outras sessões");
        }
        for record in scan.records {
            match self.transfer_key(&record.name).await {
                Ok(key)
                    if key
                        .as_ref()
                        .is_none_or(|key| record.origin_meta["key"] == *key) =>
                {
                    lives.insert(record.name, record.source_life);
                }
                Ok(_) => {}
                Err(failure) => {
                    tracing::warn!(transfer=%record.id,session=%record.name,code=%failure.code,"identidade da transferência não pôde ser conferida")
                }
            }
        }
        Ok(lives)
    }
    pub(crate) async fn pending_transfer_snapshot(
        &self,names:std::collections::HashSet<String>,
    )->Result<(HashMap<String,String>,std::collections::HashSet<String>),TransferError> {
        let lives=self.pending_transfer_lives().await?;
        let store=store(&self.codex_environment().home);
        let mut uncertain=std::collections::HashSet::new();
        for name in names {
            let unreadable=match store.incomplete_for_session(&name) {
                Ok(records)=>!records.is_empty() && self.transfer_key(&name).await.is_err(),
                Err(failure)=>{tracing::warn!(session=%name,code=%failure.code,"convite conservado até conferir a transferência desta sessão");true},
            };
            if unreadable {uncertain.insert(name);}
        }
        Ok((lives,uncertain))
    }
    /// Vida de origem da transferência pendente só desta sessão, e se o registro dela ficou sem conferir.
    /// Sem registro incompleto não consulta o multiplexador.
    pub(crate) async fn pending_transfer_life(&self,name:&str)->(Option<String>,bool) {
        let records=match store(&self.codex_environment().home).incomplete_for_session(name) {
            Ok(records)=>records,
            Err(failure)=>{tracing::warn!(session=%name,code=%failure.code,"convite conservado até conferir a transferência desta sessão");return (None,true)},
        };
        if records.is_empty() {return (None,false);}
        match self.transfer_key(name).await {
            Ok(key)=>(records.into_iter().filter(|r|key.as_ref().is_none_or(|key|r.origin_meta["key"]==*key)).last().map(|r|r.source_life),false),
            Err(failure)=>{tracing::warn!(session=%name,code=%failure.code,"identidade da transferência não pôde ser conferida");(None,true)},
        }
    }
    /// A origem já aceitaria a transferência agora (livre, sem pergunta aberta); só confere, não para nada.
    pub(crate) async fn transfer_ready(&self, name: &str) -> Result<(), TransferError> {
        self.transfer_current(name)
            .await
            .map(|_| ())
            .map_err(transfer_error)
    }
    pub(crate) async fn transfer_to_codex(
        &self,
        name: &str,
        request: Request,
        service: AccountService,
        models: Arc<crate::dictation::catalog::Models>,
    ) -> Result<Value, TransferError> {
        let env = self.codex_environment();
        let store = store(&env.home);
        let op = operation(&env.home, name);
        let _op = op.try_lock().map_err(|_| error("session_transfer_busy"))?;
        if self.transfer_blocked(name).await {
            return Err(error("session_transfer_busy"));
        }
        // A troca do seletor à espera só deixa passar a transferência dela: a direta levaria a fila segurada a outro destino.
        if !request.when_idle && self.handoff_held(name) {
            return Err(error("session_transfer_busy"));
        }
        self.ingress()
            .hold_transfer(name, Duration::from_secs(60))
            .await
            .map_err(|_| error("session_transfer_gate_unavailable").with_status(503))?;
        let result = self
            .transfer_locked(name, request, service, models, &store)
            .await;
        if !self.transfer_blocked(name).await {
            self.ingress().release_transfer(name);
        }
        result
    }

    async fn transfer_locked(
        &self,
        name: &str,
        request: Request,
        service: AccountService,
        models: Arc<crate::dictation::catalog::Models>,
        store: &Store,
    ) -> Result<Value, TransferError> {
        let current = self
            .transfer_current(name)
            .await
            .map_err(transfer_error)?;
        if current.spec.read_only {
            return Err(error("session_transfer_read_only"));
        }
        if matches!(current.spec.account, Account::Engine { .. }) {
            return Err(error("session_transfer_source_changed"));
        }
        let env = self.codex_environment();
        let source = current_source(&current,&env);
        let source_life_matches = (!matches!(&current.life,Life::Antigravity{meta:None,..}) && request.source_life == format!("k:{}", current.spec.key))
            || matches!(&current.life,Life::Terminal{target} if request.source_life==format!("t:{}",target.binding.created))
            || matches!(&current.life,Life::Antigravity{meta:None,..} if request.source_life == super::super::other_terminal::lifecycle_id(&current.spec.key,current.generation));
        if !source_life_matches
            || crate::accounts::catalog::resolved(&source)
                != crate::accounts::catalog::resolved(Path::new(&request.source_jsonl))
        {
            return Err(error("session_transfer_source_changed"));
        }
        let (permission, collaboration) = permission(&current)?;
        if request.credential_id.starts_with("claude:") {
            return self.transfer_to_claude(name,request,service,models,store,current,source).await;
        }
        let (account, codex_version) = check_target(&service, &request.credential_id).await?;
        let (catalog, _) = models
            .get(
                &service,
                &tokio::sync::Semaphore::new(1),
                "codex",
                &account.home,
                false,
            )
            .await
            .map_err(|_| error("session_transfer_native_unavailable"))?;
        crate::dictation::catalog::validate(
            &catalog,
            request.model.as_deref(),
            request.effort.as_deref(),
            None,
        )
        .map_err(|_| error("session_transfer_invalid_model_choice"))?;
        let handoff = request.when_idle && self.handoff_held(name);
        self.transfer_queue_empty(name, &current.spec.key, handoff).await?;
        // Reconfere sob a mesma porta depois das consultas à conta.
        let fresh = self
            .transfer_current(name)
            .await
            .map_err(transfer_error)?;
        if !unchanged_source(&current,&fresh,&self.codex_environment()) {
            return Err(error("session_transfer_source_changed"));
        }
        let origin = json!({"name":name,"provider":current.spec.provider.name(),"cwd":current.spec.cwd,"jsonl":source,"session_id":current.sid,"key":current.spec.key,
            "config_dir":if current.spec.provider == crate::session_open::AgentProvider::Antigravity {
                crate::session_open::agents::agy_account(&current.spec.account).gemini_dir(&env.home).to_string_lossy().into_owned()
            } else {current.spec.account.config_dir().map_or_else(||env.claude_base.to_string_lossy().into_owned(),str::to_owned)},
            "headless":current.spec.surface==Surface::Headless,"model":current.spec.model,"effort":current.spec.effort,
            "permission_mode":current.spec.permission_mode.map(PermissionMode::name),"previous_non_plan":current.previous_non_plan,
            "subagent_model":current.spec.subagent_model,"jev":current.spec.jev});
        let id = crate::session_open::open::uuid4(&crate::mods::state::random_hex(16));
        let mut record = TransferRecord {
            id,
            name: name.into(),
            source_life: request.source_life,
            phase: TransferPhase::Preparing,
            source: None,
            origin_meta: origin,
            destination_meta: None,
            boundary: None,
            error_code: None,
        };
        let root = match &current.life {
            Life::Terminal { target } => i64::from(target.metadata.agent_pid),
            Life::Headless { meta, .. } => meta["cano"]["pid"].as_i64().unwrap_or(0),
            Life::Bare { pane_pid } => *pane_pid,
            Life::Antigravity { root, .. } => *root,
        };
        let lives = if root > 0 {
            processes(root)?
        } else {
            json!({})
        };
        let original = match &current.life {
            Life::Headless { meta, .. } => meta.clone(),
            Life::Antigravity { meta:Some(meta), .. } => meta.clone(),
            _ => record.origin_meta.clone(),
        };
        store.prepare_runtime(&record.id, original, lives)?;
        let mut private = store.runtime(&record.id)?;
        private["spec"] = serde_json::to_value(&current.spec)
            .map_err(|_| error("session_transfer_invalid_record"))?;
        private["settings"] = current.settings.clone().unwrap_or(Value::Null);
        private["source_provider"] = json!(current.spec.provider.name());
        private["source_path"] = json!(source);
        if root > 0 {
            private["root_pid"] = json!(root);
        }
        store.write_runtime(&record.id, &private)?;
        store.save(&record)?;
        let outcome=async {
            self.stop_claude(name,&current,Surface::Terminal).await.map_err(|_|error("session_transfer_source_not_stopped"))?;
            private["source_stopped"]=json!(true);store.write_runtime(&record.id,&private)?;
            record.phase=TransferPhase::SourceStopped;store.save(&record)?;
            // O que chegou à fila na espera é mais velho que o terminal do Codex, que só entrega o que nasceu depois dele.
            // A vida sem terminal já podou o que era de antes dela; a com terminal, não: o corte é o da folga dela.
            if handoff {
                let since=match &current.life {Life::Terminal{target}=>target.created-900.0,_=>0.0};
                self.restamp_asleep(&current.spec.key,since,true).await.map_err(|_|error("session_transfer_queue_unavailable"))?;
            }
            self.capture_transfer_source(store,&mut record,&source,&current).await?;
            let context=hangar_conversation_transfer::portable_snapshot(Path::new(&record.source.as_ref().ok_or_else(||error("session_transfer_invalid_record"))?.path),hangar_conversation_transfer::DEFAULT_HISTORY_BUDGET)?;
            if record.source.as_ref().is_none_or(|source|source.digest!=context.source_digest) {return Err(error("session_transfer_source_changed"));}
            hangar_conversation_transfer::verify_source(record.source.as_ref().unwrap())?;
            record.source.as_mut().unwrap().selected_uuids=context.selected_uuids.iter().cloned().collect();store.save(&record)?;
            let options=ImportOptions{cwd:current.spec.cwd.clone(),account_home:account.home.to_string_lossy().into_owned(),account_id:account.id.clone(),transfer_id:record.id.clone(),model:request.model,effort:request.effort,permission_mode:permission.into(),collaboration_mode:collaboration.into()};
            let mut client=ImportClient::open(service,models,&account,&record,hangar_codex_transfer::import_output_limit(&context),codex_version).await?;
            let imported=async {
                client.request("initialize",json!({"clientInfo":{"name":"hangar","title":null,"version":"0.1.0"},"capabilities":{"experimentalApi":true}})).await?;
                client.client.notify("initialized",json!({})).await.map_err(|_|error("session_transfer_native_unavailable"))?;
                hangar_codex_transfer::prepare_import(&mut client,&options,&context).await
            }.await;
            let cleanup=client.close().await;
            let prepared=imported?;cleanup?;
            record=store.load(&record.id)?.ok_or_else(||error("session_transfer_invalid_record"))?;
            let mut meta=record.destination_meta.clone().ok_or_else(||error("session_transfer_invalid_record"))?;
            for (key,value) in [("name",json!(name)),("provider",json!("codex")),("key",json!(current.spec.key)),("headless",json!(current.spec.surface==Surface::Headless)),("jev",json!(current.spec.jev)),("lifecycle_id",json!(format!("k:{}",current.spec.key))),("previous_non_plan",if collaboration=="plan" {json!(permission)} else {Value::Null})] {meta[key]=value;}
            if context.omitted_images > 0 {meta["images_omitted"]=json!(true);}
            record.destination_meta=Some(meta.clone());record.phase=TransferPhase::Imported;store.save(&record)?;
            meta["collaboration_mode"]=json!(collaboration);
            let watcher=self.watcher_ref().ok_or_else(||error("session_transfer_native_unavailable"))?;
            let _round=watcher.misses.lock().await;
            watcher.adopt_transfer(self,name,meta.as_object().ok_or_else(||error("session_transfer_invalid_record"))?).await.map_err(|_|error("session_transfer_native_import_failed"))?;
            record.phase=TransferPhase::Publishing;store.save(&record)?;
            if let Some(snapshot)=&record.source {
                hangar_conversation_transfer::verify_source(snapshot)?;
                let private = store.runtime(&record.id)?;
                // O bruto e o snapshot normalizado têm digests diferentes.
                let expected = private["source_digest"].as_str().unwrap_or(&snapshot.digest);
                if digest(&std::fs::read(&source).map_err(|_|error("session_transfer_source_changed"))?) != expected {return Err(error("session_transfer_source_changed"));}
            }
            let mut next=current.spec.clone();next.provider=crate::session_open::AgentProvider::Codex;next.account=Account::Codex{account_id:account.id.clone()};next.account_source=crate::session_open::AccountSource::Explicit;next.model=Some(prepared.model.clone());next.effort=prepared.effort.clone();next.conversation=Some(prepared.thread_id.clone());next.permission_mode=PermissionMode::codex(permission);next.subagent_model=None;next.customizations=None;
            crate::session_open::record::write(&env.home,&next).map_err(|_|error("session_transfer_publish_failed"))?;
            self.remove_claude_sidecar(name).await.map_err(|_|error("session_transfer_publish_failed"))?;
            if current.spec.provider == crate::session_open::AgentProvider::Antigravity { self.finish_leave_headless(name,&current.spec.key).await; }
            let mut complete=record.clone();complete.phase=TransferPhase::Complete;
            crate::speech::history::transfer_history::verify_boundary(&serde_json::to_value(&complete).map_err(|_|error("session_transfer_invalid_record"))?,Path::new(&prepared.rollout_path),&account.home).map_err(|_|error("session_transfer_import_persistence_mismatch"))?;
            record.phase=TransferPhase::Complete;store.save(&record)?;
            Ok(json!({"ok":true,"provider":"codex","conta":request.credential_id,"model":prepared.model,"effort":prepared.effort,"transfer_id":record.id,"images_omitted":context.omitted_images > 0}))
        }.await;
        if let Err(cause) = outcome {
            record = match store.load(&record.id) {
                Ok(saved) => saved.unwrap_or(record),
                Err(failure) => {
                    tracing::warn!(transfer=%record.id,code=%failure.code,"registro não pôde ser relido; restauração usa a etapa confirmada em memória");
                    record
                }
            };
            record.error_code = Some(cause.code.clone());
            self.restore_transfer_record(store, &mut record).await?;
            return Err(cause);
        }
        outcome
    }

    /// Com a fila segurada para a troca, só a linha entregue e ainda não confirmada segura: a que espera
    /// entrega vai ao Codex.
    async fn transfer_queue_empty(&self, name: &str, key: &str, held: bool) -> Result<(), TransferError> {
        let queue = self.codex_environment().claude_base.join(".hangar-queue");
        let (state, _) = super::super::codex_terminal::queue_files(&queue, key);
        let rows = match super::super::queue::read_replaced(&state) {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
                .map_err(|_| error("session_transfer_queue_pending"))?["rows"]
                .clone(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let path = queue.join(format!("{name}.jsonl"));
                match std::fs::read_to_string(path) {
                    Ok(raw) => Value::Array(
                        raw.lines()
                            .map(serde_json::from_str)
                            .collect::<Result<Vec<Value>, _>>()
                            .map_err(|_| error("session_transfer_queue_pending"))?,
                    ),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!([]),
                    Err(_) => return Err(error("session_transfer_queue_pending")),
                }
            }
            Err(_) => return Err(error("session_transfer_queue_pending")),
        };
        if rows
            .as_array()
            .ok_or_else(|| error("session_transfer_queue_pending"))?
            .iter()
            .any(|r| blocks_transfer(r, held))
        {
            return Err(error("session_transfer_queue_pending"));
        }
        Ok(())
    }

    pub(crate) async fn recover_transfers(&self) {
        let store = store(&self.codex_environment().home);
        match store.scan_incomplete() {
            Ok(scan) => {
                for id in scan.invalid_ids {
                    tracing::warn!(transfer=%id,code="session_transfer_invalid_record","registro inválido não pôde ser recuperado");
                }
                for record in scan.records {
                    if let Err(e) = self.recover_transfer(record).await {
                        tracing::warn!(code=%e.code,"transferência interrompida não pôde ser recuperada");
                    }
                }
            }
            Err(e) => tracing::warn!(code=%e.code,"registros de transferência ilegíveis"),
        }
    }
    pub(crate) async fn recover_transfer(
        &self,
        mut record: TransferRecord,
    ) -> Result<Value, TransferError> {
        let env = self.codex_environment();
        let store = store(&env.home);
        let op = operation(&env.home, &record.name);
        let _op = op.try_lock().map_err(|_| error("session_transfer_busy"))?;
        if self
            .transfer_key(&record.name)
            .await?
            .as_ref()
            .is_some_and(|key| record.origin_meta["key"] != *key)
        {
            record.phase = TransferPhase::RestoreFailed;
            record.error_code = Some("session_transfer_source_changed".into());
            store.save(&record)?;
            return Err(error("session_transfer_source_changed"));
        }
        // Uma recuperação anterior pode ter conservado a retenção na mesma instância.
        if !self.ingress().held(&record.name) {
            self.ingress()
                .hold_transfer(&record.name, Duration::from_secs(60))
                .await
                .map_err(|_| error("session_transfer_gate_unavailable"))?;
        }
        let provider=self.restore_transfer_record(&store, &mut record).await?;
        self.ingress().release_transfer(&record.name);
        Ok(json!({"ok":true,"provider":provider.name(),"transfer_id":record.id}))
    }

    async fn restore_transfer_record(
        &self,
        store: &Store,
        record: &mut TransferRecord,
    ) -> Result<crate::session_open::AgentProvider, TransferError> {
        if let Some(failure) = store.begin_restore(record)? {
            tracing::warn!(transfer=%record.id,code=%failure.code,cause=?record.error_code,"etapa de restauração não gravada; origem ainda será recuperada");
        }
        let restored = self.restore_transfer_inner(store, record).await;
        let provider=restored.as_ref().ok().copied();
        store.finish_restore(record,restored.map(|_|()))?;
        provider.ok_or_else(||error("session_transfer_restore_failed"))
    }

    async fn restore_transfer_inner(
        &self,
        store: &Store,
        record: &TransferRecord,
    ) -> Result<crate::session_open::AgentProvider, TransferError> {
        let mut private = store.runtime(&record.id)?;
        if private["import_launching"] == true {
            return Err(error("session_transfer_import_cleanup_unconfirmed"));
        }
        if private["import_stopped"] != true
            && let Some(pid) = private["import_pid"].as_i64()
        {
            let recorded = private["import_processes"][pid.to_string()]["started"]
                .as_f64()
                .ok_or_else(|| error("session_transfer_process_identity_unknown"))?;
            let absent =
                super::super::lifecycle::process_absent(&SystemProcs::default(), pid, recorded)
                    .map_err(|_| error("session_transfer_process_identity_unknown"))?;
            if !absent {
                if private["import_processes"][pid.to_string()]["command"].as_str()
                    != Some(command_digest(pid)?.as_str())
                {
                    return Err(error("session_transfer_process_identity_changed"));
                }
                let live = processes(pid)?;
                let saved = private["import_processes"]
                    .as_object_mut()
                    .ok_or_else(|| error("session_transfer_invalid_record"))?;
                saved.extend(live.as_object().cloned().unwrap_or_default());
                private["import_tree_final"] = json!(true);
                store.write_runtime(&record.id, &private)?;
            } else if private["import_tree_final"] != true {
                return Err(error("session_transfer_import_cleanup_unconfirmed"));
            }
            stop_recorded(&private["import_processes"]).await?;
            private["import_stopped"] = json!(true);
            store.write_runtime(&record.id, &private)?;
        }
        let name = &record.name;
        let env = self.codex_environment();
        let spec: SessionSpec = if private.get("spec").is_some() {
            serde_json::from_value(private["spec"].clone())
                .map_err(|_| error("session_transfer_invalid_record"))?
        } else {
            let mut spec =
                crate::session_open::record::claude_from_meta(&record.origin_meta, name, 0.0)
                    .map_err(|_| error("session_transfer_invalid_record"))?;
            if record.origin_meta["headless"] == false {
                spec.surface = Surface::Terminal;
            }
            spec
        };
        // A vida nova com o mesmo nome pertence a outra sessão e não é encerrada.
        if let Some(current) = crate::session_open::record::live(&env.home, name)
            .map_err(|_| error("session_transfer_source_changed"))?
            && current.key != spec.key
        {
            return Err(error("session_transfer_source_changed"));
        }
        if let Some(meta) = super::super::codex_sidecar::read(&super::super::codex_sidecar::path(
            &super::super::codex_sidecar::dir(&env.home),
            name,
        )).map_err(|_| error("session_transfer_import_cleanup_unconfirmed"))? {
            if meta.get("transfer_id").and_then(Value::as_str) != Some(&record.id) {
                return Err(error("session_transfer_source_changed"));
            }
            self.watcher_ref()
                .ok_or_else(|| error("session_transfer_native_unavailable"))?
                .abort_transfer(self, name, &record.id)
                .await
                .map_err(|_| error("session_transfer_import_cleanup_unconfirmed"))?;
        }
        if let Some(source) = &record.source {
            hangar_conversation_transfer::verify_source(source)?;
            let raw = std::fs::read(
                record.origin_meta["jsonl"]
                    .as_str()
                    .ok_or_else(|| error("session_transfer_invalid_record"))?,
            )
            .map_err(|_| error("session_transfer_source_changed"))?;
            if digest(&raw) != private["source_digest"].as_str().unwrap_or(&source.digest) {
                return Err(error("session_transfer_source_changed"));
            }
        }
        if spec.provider == crate::session_open::AgentProvider::Antigravity {
            self.restore_antigravity_transfer(store,record,&private,&spec).await?;
            return Ok(spec.provider);
        }
        let sid = record.origin_meta["session_id"]
            .as_str()
            .ok_or_else(|| error("session_transfer_invalid_record"))?
            .to_owned();
        // Uma parada recusada conserva a origem viva: não abre outra por cima dela.
        if let Ok(current) = self.claude_current(name, BusyCheck::Skip, false).await {
            if current.spec.key != spec.key || current.sid != sid {
                return Err(error("session_transfer_source_changed"));
            }
            let alive = match &current.life {
                Life::Terminal { .. } => true,
                Life::Headless { .. } => self
                    .claude_headless_view(name)
                    .await
                    .is_some_and(|(_, view)| view["alive"] == true),
                _ => false,
            };
            if alive {
                return Ok(spec.provider);
            }
        }
        // Na subida a origem ainda não foi adotada; sem parada confirmada, a raiz viva prova que ela segue.
        if private["source_stopped"] != true
            && let Some(root) = private["root_pid"].as_i64()
            && recorded_alive(&private["processes"], root)?
        {
            return Ok(spec.provider);
        }
        stop_recorded(&private["processes"]).await?;
        let generation = self
            .queue_generation(&spec.key)
            .await
            .map_err(transfer_error)?;
        let original = private["original"].clone();
        let current = Current {
            spec: spec.clone(),
            sid: sid.clone(),
            generation,
            life: Life::Headless {
                meta: original,
                open: false,
            },
            previous_non_plan: record.origin_meta["previous_non_plan"]
                .as_str()
                .map(str::to_owned),
            settings: private.get("settings").filter(|v| !v.is_null()).cloned(),
        };
        let start = self
            .prepare_start(name, &spec, &current, &sid, None)
            .await
            .map_err(|_| error("session_transfer_restore_failed"))?;
        self.start_claude(name, &spec, start, &sid)
            .await
            .map_err(|_| error("session_transfer_restore_failed"))?;
        crate::session_open::record::write(&env.home, &spec)
            .map_err(|_| error("session_transfer_restore_failed"))?;
        Ok(spec.provider)
    }
}

impl RuntimeRegistry {
    async fn transfer_current(&self, name:&str) -> Result<Current,RuntimeError> {
        use super::super::gateway::EntryHandle;
        let Some(open) = self.writable(name).await.filter(|open| open.provider == "antigravity") else {
            return self.claude_current(name,BusyCheck::Refuse,false).await;
        };
        if !open.healthy || open.busy { return Err(busy("erro_sessao_iniciando")); }
        let env = self.codex_environment();
        let mut spec = crate::session_open::record::read(&env.home,&open.key)
            .map_err(|_|refused("session_spec_read","o registro da sessão não foi lido"))?
            .filter(|s|s.provider == crate::session_open::AgentProvider::Antigravity && s.name == name)
            .ok_or_else(||refused("runtime_binding","a origem mudou"))?;
        let (transcript,sid,meta,root) = match open.handle {
            EntryHandle::OtherTerminal { target,handle } => {
                let snapshot = handle.snapshot().await?;
                let state = &snapshot["view"]["public_state"];
                if state["state"] != "idle" || !state["question"].is_null() { return Err(busy("erro_sessao_trabalhando")); }
                let left = self.antigravity_terminal_left(name,Some(spec.permission_mode.unwrap_or(PermissionMode::Manual))).await
                    .ok_or_else(||refused("runtime_binding","a origem mudou"))??;
                spec.permission_mode = Some(left.mode);
                if let Some(model) = snapshot.pointer("/view/public_state/footer_model/name").and_then(Value::as_str).filter(|model|!model.is_empty()) {
                    let footer = crate::terminal_state::AgyFooter {mode:None,model:model.into(),effort:snapshot.pointer("/view/public_state/footer_model/effort").and_then(Value::as_str).map(str::to_owned)};
                    spec.model = Some(footer.model_id());
                }
                (target.transcript.clone(),left.conversation,None,target.agent_pid)
            },
            EntryHandle::Headless(handle) => {
                let view = handle.view().await?;
                if view["ready"] != true || view["alive"] != true { return Err(busy("erro_sessao_iniciando")); }
                if view["in_progress"] == true { return Err(busy("erro_sessao_trabalhando")); }
                if view["pending"].as_array().is_some_and(|rows|!rows.is_empty()) || !view["question"].is_null() {
                    return Err(busy("erro_sessao_esperando_resposta"));
                }
                let meta = self.antigravity_headless_meta(name).await.ok_or_else(||refused("runtime_binding","a origem mudou"))?;
                let sid = meta["conversation_id"].as_str().filter(|s|hangar_antigravity::paths::valid_conversation_id(s))
                    .ok_or_else(||refused("lifecycle_conversation","a conversa ainda não foi identificada"))?.to_owned();
                let transcript = Path::new(meta["brain_dir"].as_str().ok_or_else(||refused("launch_meta","a pasta da conversa não foi identificada"))?)
                    .join(&sid).join(".system_generated/logs/transcript_full.jsonl");
                spec.permission_mode = Some(super::super::antigravity_launch::stored_mode(&meta)?);
                if let Some(model) = meta["model"].as_str().filter(|model|!model.is_empty()) { spec.model = Some(model.into()); }
                let root = meta["cano"]["pid"].as_i64().unwrap_or(0);
                (transcript,sid,Some(meta),root)
            },
            _ => return Err(refused("runtime_binding","a origem mudou")),
        };
        if spec.read_only { return Err(refused("session_transfer_read_only","a sessão é somente leitura")); }
        self.transfer_queue_empty(name,&spec.key,false).await.map_err(|_|busy("erro_fila_pendente"))?;
        let previous_non_plan = if spec.permission_mode == Some(PermissionMode::Plan) { Some("manual".into()) } else { None };
        Ok(Current { spec,sid,generation:open.generation,life:Life::Antigravity {transcript,meta,root},previous_non_plan,settings:None })
    }

    async fn capture_transfer_source(&self, store:&Store, record:&mut TransferRecord, source:&Path, current:&Current) -> Result<(),TransferError> {
        let path = if current.spec.provider == crate::session_open::AgentProvider::Antigravity {
            let raw = std::fs::read(source).map_err(|_|error("session_transfer_source_unreadable"))?;
            let raw_path = store.base().join(format!("{}.antigravity.jsonl",record.id));
            super::super::queue::atomic_write(&raw_path,&raw).map_err(|_|error("session_transfer_source_unreadable"))?;
            let normalized = hangar_conversation_transfer::normalize_source(hangar_conversation_transfer::SourceProvider::Antigravity,&raw,&current.sid,&current.spec.cwd)?;
            let mut private = store.runtime(&record.id)?;
            private["source_digest"] = json!(digest(&raw));
            store.write_runtime(&record.id,&private)?;
            let path = store.base().join(format!("{}.origin.jsonl",record.id));
            super::super::queue::atomic_write(&path,&normalized).map_err(|_|error("session_transfer_source_unreadable"))?;
            path
        } else if let Some(previous) = store.for_conversation("claude",&current.sid)? {
            let row:hangar_api::session::SessionRow = serde_json::from_value(json!({"name":record.name,"provider":"claude","jsonl":source,
                "conta":format!("claude:{}",current.spec.account.config_dir().map(str::to_owned).unwrap_or_else(||self.codex_environment().claude_base.to_string_lossy().into_owned())),"transfer_id":previous.id}))?;
            let rows = crate::speech::history::transfer_history::portable_source_rows(&row,&self.codex_environment().home)
                .map_err(|_|error("session_transfer_history_invalid"))?.ok_or_else(||error("session_transfer_history_invalid"))?;
            let normalized = hangar_conversation_transfer::compose_snapshot(&rows)?;
            let raw = std::fs::read(source).map_err(|_|error("session_transfer_source_unreadable"))?;
            let mut private = store.runtime(&record.id)?; private["source_digest"] = json!(digest(&raw)); store.write_runtime(&record.id,&private)?;
            let path = store.base().join(format!("{}.origin.jsonl",record.id));
            super::super::queue::atomic_write(&path,&normalized).map_err(|_|error("session_transfer_source_unreadable"))?;
            path
        } else { source.to_owned() };
        *record = store.capture_snapshot(record,&path,Vec::new())?;
        Ok(())
    }

    async fn restore_antigravity_transfer(&self,store:&Store,record:&TransferRecord,private:&Value,spec:&SessionSpec) -> Result<(),TransferError> {
        let env = self.codex_environment();
        if private["source_stopped"] != true {
            if let Some(root) = private["root_pid"].as_i64() && recorded_alive(&private["processes"],root)? { return Ok(()); }
            if self.antigravity_headless(&record.name).await.is_some() || self.other_info(&record.name).await.is_some() { return Ok(()); }
        }
        if let (Some(path),Some(expected)) = (private["source_path"].as_str(),private["source_digest"].as_str()) {
            let raw = std::fs::read(path).map_err(|_|error("session_transfer_source_unreadable"))?;
            if digest(&raw) != expected { return Err(error("session_transfer_source_changed")); }
        }
        stop_recorded(&private["processes"]).await?;
        if record.destination_meta.as_ref().is_some_and(|meta|meta["provider"] == "claude") {
            self.drop_failed_headless(&record.name,&spec.key).await.map_err(transfer_error)?;
            self.drop_failed_terminal(&record.name,&spec.key).await.map_err(transfer_error)?;
            self.remove_claude_sidecar(&record.name).await.map_err(transfer_error)?;
            // A tentativa que não passou do contexto importado sai: sem isso o Arquivo, a busca e o /resume veem uma conversa órfã.
            let destination = record.destination_meta.as_ref().and_then(|meta|meta["jsonl"].as_str());
            let prefix = record.boundary.as_ref().and_then(|boundary|boundary.prefix_digest.as_deref());
            if let (Some(path),Some(prefix)) = (destination,prefix) && std::fs::read(path).is_ok_and(|raw|digest(&raw) == prefix) {
                std::fs::remove_file(path).map_err(|_|error("session_transfer_restore_failed"))?;
            }
        }
        crate::session_open::record::write(&env.home,spec).map_err(|_|error("session_transfer_restore_failed"))?;
        if spec.surface == Surface::Headless {
            let mut meta = private["original"].clone();
            meta.as_object_mut().ok_or_else(||error("session_transfer_invalid_record"))?.remove("cano");
            super::super::codex_sidecar::put(&super::super::antigravity_sidecar::dir(&env.home),&record.name,meta.as_object().unwrap())
                .map_err(|_|error("session_transfer_restore_failed"))?;
            self.open_antigravity_headless(&record.name).await.ok_or_else(||error("session_transfer_restore_failed"))?.map_err(transfer_error)?;
            self.antigravity_wait_ready(&record.name).await.map_err(transfer_error)?;
        } else {
            let watcher = self.watcher_ref().ok_or_else(||error("session_transfer_restore_failed"))?;
            let mut terminal = TerminalEnv::local(&env.home,&env.base);
            terminal.program = watcher.mux_program();
            let runtime = super::super::codex_launch::runtime_config(&env);
            let ctx = crate::session_open::agents::AgentContext {home:&env.home,server_env:&env.base,runtime_config:&runtime,read_only:None,windows:terminal.windows};
            let sid = record.origin_meta["session_id"].as_str().ok_or_else(||error("session_transfer_invalid_record"))?;
            // O CLI não tem flag para Manual: subir em Plano evita uma janela em Automático.
            let mut launch_spec = spec.clone();
            if spec.permission_mode == Some(PermissionMode::Manual) {launch_spec.permission_mode = Some(PermissionMode::Plan);}
            let pane = crate::session_open::agents::pane(&launch_spec,crate::session_open::agents::Conversation::Resume(sid),&ctx)
                .map_err(|_|error("session_transfer_restore_failed"))?;
            crate::session_open::terminal::spawn(&watcher.spawn_mux(),&terminal,&pane).await.map_err(|_|error("session_transfer_restore_failed"))?;
            let expected=Path::new(private["source_path"].as_str().or_else(||record.origin_meta["jsonl"].as_str()).ok_or_else(||error("session_transfer_invalid_record"))?);
            let deadline = tokio::time::Instant::now() + STARTUP_WAIT;
            loop {
                let adopted=self.adopt_other_entered(&record.name).await;
                if matches!(adopted,Some(Ok(()))) && let Some(target) = self.writable(&record.name).await {
                    if target.key != spec.key || target.provider != "antigravity" {return Err(error("session_transfer_restore_failed"));}
                    let info=self.other_info(&record.name).await.ok_or_else(||error("session_transfer_restore_failed"))?;
                    verify_restored_antigravity_conversation(&info,sid,expected)?;
                    // O bypass só entra pela flag da abertura: o pane vivo recusa trocar para ele.
                    if spec.permission_mode == Some(PermissionMode::BypassPermissions) {break;}
                    let confirmed = target.handle.command(super::super::protocol::RuntimeCommand {
                        operation_id:format!("restore-mode:{}",crate::mods::state::random_hex(8)),
                        kind:super::super::protocol::OperationKind::SetPermissionMode,
                        payload:json!({"mode":spec.permission_mode.unwrap_or(PermissionMode::Manual).name()}),
                    }).await;
                    if confirmed.is_ok_and(|reply|reply.disposition == super::super::protocol::Disposition::Accepted
                        && reply.payload["current"] == spec.permission_mode.unwrap_or(PermissionMode::Manual).name())
                        && matches!(self.adopt_other_entered(&record.name).await,Some(Ok(()))) {
                        let info=self.other_info(&record.name).await.ok_or_else(||error("session_transfer_restore_failed"))?;
                        verify_restored_antigravity_conversation(&info,sid,expected)?;
                        break;
                    }
                }
                if tokio::time::Instant::now() >= deadline {return Err(error("session_transfer_restore_failed"));}
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        let _ = store;
        Ok(())
    }
}

impl RuntimeRegistry {
    async fn transfer_to_claude(&self,name:&str,request:Request,service:AccountService,models:Arc<crate::dictation::catalog::Models>,store:&Store,
        current:Current,source:PathBuf) -> Result<Value,TransferError> {
        if current.spec.provider != crate::session_open::AgentProvider::Antigravity || request.when_idle { return Err(error("session_transfer_source_changed")); }
        let catalog = service.claude_catalog().map_err(|_|error("session_transfer_account_unavailable"))?;
        let path = catalog.as_array().into_iter().flatten().filter_map(|row|row["path"].as_str())
            .find(|p|format!("claude:{}",crate::accounts::catalog::resolved(Path::new(p)).display()) == request.credential_id)
            .ok_or_else(||error("session_transfer_unknown_account"))?.to_owned();
        if !crate::accounts::claude_refresh::has_login(Path::new(&path)) { return Err(error("session_transfer_login_required")); }
        let key = crate::accounts::AccountKey::new(crate::accounts::Provider::Claude,Path::new(&path)).map_err(|_|error("session_transfer_unknown_account"))?;
        let _account_guard = service.locks.try_acquire(&key,crate::accounts::GuardMode::Shared).map_err(|_|error("session_transfer_account_unavailable"))?;
        let quotas = service.quotas(None,false,false).await.map_err(|_|error("session_transfer_account_unavailable"))?;
        if quotas.as_array().into_iter().flatten().filter(|row|row["id"] == request.credential_id && row["estado"] == "lida")
            .any(|row|row["janelas"].as_array().into_iter().flatten().any(|w|w["por_modelo"] != true && w["pct"].as_f64().is_some_and(|pct|pct >= 99.))) {
            return Err(error("session_transfer_account_full"));
        }
        let (catalog,_) = models.get(&service,&tokio::sync::Semaphore::new(1),"claude",Path::new(&path),false).await
            .map_err(|_|error("session_transfer_native_unavailable"))?;
        crate::dictation::catalog::validate(&catalog,request.model.as_deref(),request.effort.as_deref(),None)
            .map_err(|_|error("session_transfer_invalid_model_choice"))?;
        if request.model.is_none() { return Err(error("session_transfer_invalid_model_choice")); }
        self.transfer_queue_empty(name,&current.spec.key,false).await?;
        let env = self.codex_environment();
        let id = crate::session_open::open::new_session_id();
        let mut next = current.spec.clone();
        next.provider = crate::session_open::AgentProvider::Claude;
        next.account = Account::Claude {config_dir:path.clone()};
        next.account_source = crate::session_open::AccountSource::Explicit;
        next.model = request.model.clone(); next.effort = request.effort.clone(); next.service_tier = None;
        next.conversation = Some(id.clone()); next.subagent_model = None; next.customizations = None; next.code_mode = false;
        let (checked_env,mut checked,handle) = (env.clone(),next,tokio::runtime::Handle::current());
        let (next,mut warnings) = tokio::task::spawn_blocking(move || preflight(&checked_env,&mut checked,None,handle,false).map(|warnings|(checked,warnings)))
            .await.map_err(|_|error("session_transfer_native_unavailable"))?.map_err(destination_error)?;
        if next.model != request.model {return Err(error("session_transfer_invalid_model_choice"));}
        warnings.extend(reconcile_account(&env,next.account.config_dir(),&next.cwd).await.map_err(destination_error)?);
        let fresh = self.transfer_current(name).await.map_err(transfer_error)?;
        if !unchanged_source(&current,&fresh,&env) {return Err(error("session_transfer_source_changed"));}
        let destination = super::super::claude_launch::transcript(&env,&next,&id);
        if destination.exists() { return Err(error("session_transfer_source_changed")); }
        let mut record = TransferRecord {id:id.clone(),name:name.into(),source_life:request.source_life.clone(),phase:TransferPhase::Preparing,source:None,
            origin_meta:json!({"name":name,"provider":"antigravity","cwd":current.spec.cwd,"jsonl":source,"session_id":current.sid,"key":current.spec.key,
                "config_dir":crate::session_open::agents::agy_account(&current.spec.account).gemini_dir(&env.home),
                "headless":current.spec.surface == Surface::Headless,"model":current.spec.model,"permission_mode":current.spec.permission_mode.map(PermissionMode::name)}),
            destination_meta:Some(json!({"name":name,"provider":"claude","cwd":next.cwd,"key":next.key,"jsonl":destination,"session_id":id,
                "config_dir":path,"headless":next.surface == Surface::Headless,"model":next.model,"effort":next.effort,"lifecycle_id":format!("k:{}",next.key),"transfer_id":id})),
            boundary:None,error_code:None};
        let (root,original) = match &current.life {
            Life::Antigravity {root,meta,..} => (*root,meta.clone().unwrap_or_else(||record.origin_meta.clone())),
            _ => return Err(error("session_transfer_source_changed")),
        };
        store.prepare_runtime(&id,original,if root > 0 {processes(root)?} else {json!({})})?;
        let mut private = store.runtime(&id)?;
        private["spec"] = serde_json::to_value(&current.spec)?; private["source_provider"] = json!("antigravity");
        private["source_path"] = json!(source); if root > 0 {private["root_pid"] = json!(root);}
        store.write_runtime(&id,&private)?; store.save(&record)?;
        let outcome = async {
            self.stop_claude(name,&current,Surface::Terminal).await.map_err(|_|error("session_transfer_source_not_stopped"))?;
            private["source_stopped"] = json!(true); store.write_runtime(&id,&private)?;
            record.phase = TransferPhase::SourceStopped; store.save(&record)?;
            self.capture_transfer_source(store,&mut record,&source,&current).await?;
            let context = hangar_conversation_transfer::portable_snapshot(Path::new(&record.source.as_ref().ok_or_else(||error("session_transfer_invalid_record"))?.path),hangar_conversation_transfer::DEFAULT_HISTORY_BUDGET)?;
            record.source.as_mut().unwrap().selected_uuids = context.selected_uuids.iter().cloned().collect();
            if context.omitted_images > 0 && let Some(meta) = record.destination_meta.as_mut() {meta["images_omitted"] = json!(true);}
            let raw = hangar_conversation_transfer::claude_history(&context,&id,&next.cwd,next.model.as_deref().unwrap_or_default(),&chrono::Utc::now().to_rfc3339())?;
            record.boundary = Some(ImportBoundary {thread_id:id.clone(),rollout_path:destination.to_string_lossy().into_owned(),min_offset:raw.len() as u64,
                imported_item_ids:Vec::new(),prefix_digest:Some(digest(&raw))});
            record.phase = TransferPhase::Imported; store.save(&record)?;
            super::super::queue::atomic_write(&destination,&raw).map_err(|_|error("session_transfer_import_persistence_unconfirmed"))?;
            if std::fs::read(&destination).ok().as_deref() != Some(raw.as_slice()) { return Err(error("session_transfer_import_persistence_mismatch")); }
            let start = self.prepare_start(name,&next,&current,&id,None).await.map_err(destination_error)?;
            record.phase = TransferPhase::Publishing; store.save(&record)?;
            crate::session_open::record::write(&env.home,&next).map_err(|_|error("session_transfer_publish_failed"))?;
            self.start_claude(name,&next,start,&id).await.map_err(destination_error)?;
            self.finish_leave_headless(name,&current.spec.key).await;
            record.phase = TransferPhase::Complete; store.save(&record)?;
            Ok(json!({"ok":true,"provider":"claude","conta":request.credential_id,"model":next.model,"effort":next.effort,"transfer_id":id,"warnings":warnings,"images_omitted":context.omitted_images > 0}))
        }.await;
        if let Err(cause) = outcome {
            record.error_code = Some(cause.code.clone());
            self.restore_transfer_record(store,&mut record).await?;
            return Err(cause);
        }
        outcome
    }
}

fn digest(raw: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, raw)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    struct TestProcessGuard(std::process::Child);
    #[cfg(unix)]
    impl Drop for TestProcessGuard {
        fn drop(&mut self) {let _=self.0.kill();let _=self.0.wait();}
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn recovery_never_kills_an_unowned_terminal_that_reused_the_name() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Stdio;
        use crate::runtime::codex_terminal::{WatchConfig,Watcher};
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let mux = home.join("mux-fixture");
        std::fs::write(&mux,r#"#!/bin/sh
root=$(dirname "$0")
case "$1" in
 show-environment) echo "unknown variable: CP_SESSION_KEY" >&2; exit 1 ;;
 display-message) cat "$root/foreign.pid" ;;
 has-session) test ! -f "$root/killed" ;;
 kill-session) : > "$root/killed"; kill -TERM "$(cat "$root/foreign.pid")" ;;
 *) exit 1 ;;
esac
"#).unwrap();
        std::fs::set_permissions(&mux,std::fs::Permissions::from_mode(0o700)).unwrap();
        let env = crate::accounts::environment::AccountEnvironment::from_map([("HOME".into(),home.to_string_lossy().into_owned())].into());
        let runtime = RuntimeRegistry::new("fixture".into()).with_codex_environment(env);
        runtime.bind_watcher(Arc::new(Watcher::new(WatchConfig {home:home.into(),queue_dir:home.join(".claude/.hangar-queue"),
            mux:crate::list::mux::Mux::with_program(&mux,Duration::from_secs(5)),mux_program:mux.into_os_string()}).with_scope_probe(Vec::new)));
        let key = "11111111111111111111111111111111";
        let sid = "12345678-1234-4234-8234-123456789abc";
        let mut origin = json!({"name":"session","provider":"claude","key":key,"cwd":home,"config_dir":home.join(".claude"),"session_id":sid,"jsonl":home.join("original.jsonl"),"headless":false,"permission_mode":"auto"});
        let mut spec = crate::session_open::record::claude_from_meta(&origin,"session",1.0).unwrap();
        spec.provider = crate::session_open::AgentProvider::Antigravity;spec.surface = Surface::Terminal;spec.account = Account::Antigravity {gemini_home:None};
        origin["provider"] = json!("antigravity");
        let record = TransferRecord {id:"01234567-89ab-4cde-8fab-0123456789ab".into(),name:"session".into(),source_life:format!("k:{key}"),
            phase:TransferPhase::SourceStopped,source:None,origin_meta:origin.clone(),destination_meta:Some(json!({"provider":"claude","key":key,"session_id":"22345678-1234-4234-8234-123456789abc"})),boundary:None,error_code:None};
        let store = store(home);store.save(&record).unwrap();store.prepare_runtime(&record.id,origin,json!({})).unwrap();
        let mut private = store.runtime(&record.id).unwrap();private["spec"] = serde_json::to_value(spec).unwrap();private["source_stopped"] = json!(true);store.write_runtime(&record.id,&private).unwrap();
        let mut command = tokio::process::Command::new("/usr/bin/cat");
        command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        let mut foreign = command.spawn().unwrap();
        let _foreign_input = foreign.stdin.take().unwrap();
        std::fs::write(home.join("foreign.pid"),foreign.id().unwrap().to_string()).unwrap();
        let recovery = runtime.recover_transfer(record);
        tokio::pin!(recovery);
        let (outcome,killed) = tokio::select! {
            result = &mut recovery => (result,foreign.try_wait().unwrap().is_some()),
            status = foreign.wait() => {status.unwrap();(recovery.await,true)},
        };
        if foreign.try_wait().unwrap().is_none() {foreign.kill().await.unwrap();}
        foreign.wait().await.unwrap();
        assert!(outcome.is_err(),"não se restaura a origem sobre um terminal alheio");
        assert!(!killed,"a recuperação não pode encerrar o processo que reutilizou o nome");
        assert!(!home.join("killed").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn manual_antigravity_rollback_never_launches_in_automatic_mode() {
        use std::os::unix::fs::PermissionsExt;
        use crate::runtime::codex_terminal::{WatchConfig,Watcher};
        let dir = tempfile::tempdir().unwrap(); let home = dir.path();
        let mux = home.join("mux-fixture");
        std::fs::write(&mux,r#"#!/bin/sh
root=$(dirname "$0")
case "$1" in
 new-session) printf '%s\n' "$@" > "$root/launch.argv"; echo 'fixture: abertura recusada' >&2; exit 1 ;;
 *) echo "can't find session: session" >&2; exit 1 ;;
esac
"#).unwrap();
        std::fs::set_permissions(&mux,std::fs::Permissions::from_mode(0o700)).unwrap();
        let env = crate::accounts::environment::AccountEnvironment::from_map([("HOME".into(),home.to_string_lossy().into_owned())].into());
        let runtime = RuntimeRegistry::new("fixture".into()).with_codex_environment(env);
        runtime.bind_watcher(Arc::new(Watcher::new(WatchConfig {home:home.into(),queue_dir:home.join(".claude/.hangar-queue"),
            mux:crate::list::mux::Mux::with_program(&mux,Duration::from_secs(5)),mux_program:mux.into_os_string()}).with_scope_probe(Vec::new)));
        let key = "11111111111111111111111111111111";
        let sid = "12345678-1234-4234-8234-123456789abc";
        let mut origin = json!({"name":"session","provider":"claude","key":key,"cwd":home,"config_dir":home.join(".claude"),"session_id":sid,"jsonl":home.join("original.jsonl"),"headless":false,"permission_mode":"default"});
        let mut spec = crate::session_open::record::claude_from_meta(&origin,"session",1.0).unwrap();
        spec.provider = crate::session_open::AgentProvider::Antigravity;spec.surface = Surface::Terminal;
        spec.account = Account::Antigravity {gemini_home:None};spec.permission_mode = Some(PermissionMode::Manual);
        origin["provider"] = json!("antigravity");origin["permission_mode"] = json!("manual");
        let record = TransferRecord {id:"01234567-89ab-4cde-8fab-0123456789ab".into(),name:"session".into(),source_life:format!("k:{key}"),
            phase:TransferPhase::SourceStopped,source:None,origin_meta:origin.clone(),destination_meta:None,boundary:None,error_code:None};
        let store = store(home);store.save(&record).unwrap();store.prepare_runtime(&record.id,origin,json!({})).unwrap();
        let mut private = store.runtime(&record.id).unwrap();private["spec"] = serde_json::to_value(spec).unwrap();private["source_stopped"] = json!(true);store.write_runtime(&record.id,&private).unwrap();
        assert!(runtime.recover_transfer(record).await.is_err(),"abertura recusada não confirma a restauração");
        let launched = std::fs::read_to_string(home.join("launch.argv")).expect("a recuperação tentou reabrir a origem");
        assert!(launched.contains("--mode plan"),"Manual deve nascer em Plano até confirmar o rodapé: {launched}");
        assert!(!launched.contains("--mode auto"));
    }

    #[test]
    fn restored_antigravity_requires_both_the_saved_conversation_and_its_transcript() {
        let dir=tempfile::tempdir().unwrap();let expected=dir.path().join("saved.jsonl");let other=dir.path().join("other.jsonl");std::fs::write(&expected,b"").unwrap();std::fs::write(&other,b"").unwrap();
        let mut info:crate::transcript::InternalInfo=serde_json::from_value(json!({"provider":"antigravity","session_key":"saved","jsonl":expected})).unwrap();
        verify_restored_antigravity_conversation(&info,"saved",&expected).unwrap();
        info.session_key="other".into();assert_eq!(verify_restored_antigravity_conversation(&info,"saved",&expected).unwrap_err().code,"session_transfer_restore_failed");
        info.session_key="saved".into();info.jsonl=Some(other);assert!(verify_restored_antigravity_conversation(&info,"saved",&expected).is_err());
    }

    #[test]
    fn destination_failure_keeps_process_output_out_of_the_public_payload() {
        let failure=destination_error(RuntimeError::new("reopen_terminal_spawn","conteúdo-privado-do-cli"));
        assert_eq!(failure.params["runtime_code"],"reopen_terminal_spawn");
        assert!(!failure.public().to_string().contains("conteúdo-privado-do-cli"));
    }

    #[test]
    fn a_source_held_by_the_terminal_or_an_unconfirmed_delivery_is_busy_not_changed() {
        for code in ["lifecycle_busy", "lifecycle_uncertain", "terminal_panel_active"] {
            let mapped = transfer_error(RuntimeError { code: code.into(), message: String::new() }).code;
            assert!(waits(&mapped), "{code} -> {mapped}");
        }
        assert_eq!(transfer_error(RuntimeError { code: "erro_sessao_inexistente".into(), message: String::new() }).code,
            "session_transfer_source_changed");
    }

    #[tokio::test]
    async fn recovery_never_reopens_or_blocks_an_old_life_over_a_new_session() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let env = crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned())].into(),
        );
        let runtime = RuntimeRegistry::new("fixture".into())
        .with_codex_environment(env);
        let origin = json!({"name":"session","provider":"claude","key":"11111111111111111111111111111111","cwd":home,"config_dir":home.join(".claude"),"session_id":"original","jsonl":home.join("original.jsonl"),"headless":true,"permission_mode":"default"});
        let original =
            crate::session_open::record::claude_from_meta(&origin, "session", 1.0).unwrap();
        let mut newer = original.clone();
        newer.key = "22222222222222222222222222222222".into();
        crate::session_open::record::write(home, &newer).unwrap();
        let mut newer_meta = origin.clone();
        newer_meta["key"] = json!(newer.key);
        super::super::super::codex_sidecar::put(
            &home.join(".hangar/claude-headless"),
            "session",
            newer_meta.as_object().unwrap(),
        )
        .unwrap();
        let record = TransferRecord {
            id: "01234567-89ab-4cde-8fab-0123456789ab".into(),
            name: "session".into(),
            source_life: format!("k:{}", original.key),
            phase: TransferPhase::SourceStopped,
            source: None,
            origin_meta: origin.clone(),
            destination_meta: None,
            boundary: None,
            error_code: None,
        };
        let store = store(home);
        store.save(&record).unwrap();
        store
            .prepare_runtime(&record.id, origin, json!({}))
            .unwrap();
        let mut private = store.runtime(&record.id).unwrap();
        private["spec"] = serde_json::to_value(original).unwrap();
        store.write_runtime(&record.id, &private).unwrap();
        let error = runtime.recover_transfer(record.clone()).await.unwrap_err();
        assert_eq!(error.code, "session_transfer_source_changed");
        assert_eq!(
            store.load(&record.id).unwrap().unwrap().phase,
            TransferPhase::RestoreFailed
        );
        assert!(
            runtime
                .ingress()
                .enter("session", Duration::ZERO)
                .await
                .is_ok()
        );
        assert!(!runtime.transfer_blocked("session").await);
        assert_eq!(
            crate::session_open::record::live(home, "session")
                .unwrap()
                .unwrap()
                .key,
            newer.key
        );
    }

    #[tokio::test]
    async fn recovery_does_not_restore_while_an_untracked_import_may_still_be_alive() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let env = crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned())].into(),
        );
        let runtime = RuntimeRegistry::new("fixture".into())
        .with_codex_environment(env);
        let record = TransferRecord {
            id: "11234567-89ab-4cde-8fab-0123456789ab".into(),
            name: "session".into(),
            source_life: "k:key".into(),
            phase: TransferPhase::SourceStopped,
            source: None,
            origin_meta: json!({"key":"key"}),
            destination_meta: None,
            boundary: None,
            error_code: None,
        };
        let store = store(home);
        store.save(&record).unwrap();
        store
            .write_runtime(&record.id, &json!({"import_launching":true}))
            .unwrap();
        let error = runtime.recover_transfer(record.clone()).await.unwrap_err();
        assert_eq!(
            error.params["phase"],
            "session_transfer_import_cleanup_unconfirmed"
        );
        assert!(runtime.ingress().held("session"));
        assert_eq!(
            store.load(&record.id).unwrap().unwrap().phase,
            TransferPhase::RestoreFailed
        );
        assert!(runtime.list_snapshots_readonly().await.is_empty());
    }

    #[tokio::test]
    async fn import_that_never_spawned_does_not_block_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        // Sem PATH no ambiente não há `codex`: a importação desiste antes de lançar processo.
        let service = AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned())].into(),
        ));
        let record = TransferRecord {
            id: "41234567-89ab-4cde-8fab-0123456789ab".into(),
            name: "session".into(),
            source_life: "k:key".into(),
            phase: TransferPhase::SourceStopped,
            source: None,
            origin_meta: json!({"key":"key"}),
            destination_meta: None,
            boundary: None,
            error_code: None,
        };
        let store = store(home);
        store.save(&record).unwrap();
        store.prepare_runtime(&record.id, json!({}), json!({})).unwrap();
        let account = crate::accounts::catalog::Account {
            id: "default".into(),
            home: home.join(".codex"),
            is_default: true,
        };
        let failure = ImportClient::open(service, Default::default(), &account, &record, 1, "0.0.0".into())
            .await
            .err()
            .unwrap();
        assert_eq!(failure.code, "session_transfer_native_unavailable");
        assert!(store.runtime(&record.id).unwrap().get("import_launching").is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn startup_recovery_keeps_a_source_that_was_never_stopped() {
        for provider in ["claude","antigravity"] {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path();
            let env = crate::accounts::environment::AccountEnvironment::from_map(
                [("HOME".into(), home.to_string_lossy().into_owned())].into(),
            );
            let runtime = RuntimeRegistry::new("fixture".into())
            .with_codex_environment(env);
            let mut source=TestProcessGuard(std::process::Command::new("/usr/bin/cat").stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap());
            let _input=source.0.stdin.take().unwrap();
            let root=i64::from(source.0.id());
            let mut origin = json!({"name":"session","provider":"claude","key":"11111111111111111111111111111111","cwd":home,"config_dir":home.join(".claude"),"session_id":"original","jsonl":home.join("original.jsonl"),"headless":true,"permission_mode":"default"});
            let mut spec = crate::session_open::record::claude_from_meta(&origin, "session", 1.0).unwrap();
            if provider == "antigravity" {spec.provider=crate::session_open::AgentProvider::Antigravity;spec.account=Account::Antigravity {gemini_home:None};origin["provider"]=json!(provider);}
            let record = TransferRecord {
                id: "51234567-89ab-4cde-8fab-0123456789ab".into(),
                name: "session".into(),
                source_life: format!("k:{}", spec.key),
                phase: TransferPhase::Preparing,
                source: None,
                origin_meta: origin.clone(),
                destination_meta: None,
                boundary: None,
                error_code: None,
            };
            let store = store(home);
            store.save(&record).unwrap();
            store
                .prepare_runtime(&record.id, origin, processes(root).unwrap())
                .unwrap();
            let mut private = store.runtime(&record.id).unwrap();
            private["spec"] = serde_json::to_value(spec).unwrap();
            private["root_pid"] = json!(root);
            store.write_runtime(&record.id, &private).unwrap();
            // A sessão ainda não foi adotada: só a identidade gravada da raiz diz que ela segue viva.
            let result=runtime.recover_transfer(record).await;
            let alive=source.0.try_wait().unwrap().is_none();
            if alive {source.0.kill().unwrap();}
            source.0.wait().unwrap();
            assert!(alive,"a origem viva não é encerrada");
            assert_eq!(result.unwrap()["provider"],provider);
        }
    }

    #[tokio::test]
    async fn corrupt_transfer_is_local_and_does_not_prevent_other_recoveries() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let env = crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home.to_string_lossy().into_owned())].into(),
        );
        let runtime = RuntimeRegistry::new("fixture".into())
        .with_codex_environment(env);
        let store = store(home);
        let record = |id: &str, name: &str| TransferRecord {
            id: id.into(),
            name: name.into(),
            source_life: "k:key".into(),
            phase: TransferPhase::SourceStopped,
            source: None,
            origin_meta: json!({"key":"key"}),
            destination_meta: None,
            boundary: None,
            error_code: None,
        };
        let broken = record("21234567-89ab-4cde-8fab-0123456789ab", "broken");
        let healthy = record("31234567-89ab-4cde-8fab-0123456789ab", "recoverable");
        store.save(&broken).unwrap();
        store.save(&healthy).unwrap();
        store
            .write_runtime(&healthy.id, &json!({"import_launching":true}))
            .unwrap();
        std::fs::write(
            home.join(format!(".hangar/conversation-transfers/{}.json", broken.id)),
            b"{",
        )
        .unwrap();
        assert!(runtime.transfer_blocked("broken").await);
        assert!(!runtime.transfer_blocked("unrelated").await);
        let lives = runtime.pending_transfer_lives().await.unwrap();
        assert_eq!(lives.get("recoverable").map(String::as_str), Some("k:key"));
        assert!(!lives.contains_key("broken"));
        let (_,uncertain)=runtime.pending_transfer_snapshot(["broken".into(),"recoverable".into(),"unrelated".into()].into()).await.unwrap();
        assert_eq!(uncertain,["broken".into()].into());
        runtime.recover_transfers().await;
        assert_eq!(
            store.load(&healthy.id).unwrap().unwrap().phase,
            TransferPhase::RestoreFailed
        );
        assert!(runtime.ingress().held("recoverable"));
        assert!(!runtime.transfer_blocked("unrelated").await);
    }

    #[test]
    fn a_held_queue_lets_waiting_rows_go_to_codex_but_never_one_in_flight() {
        let waiting = json!({"delivered":false});
        let in_flight = json!({"delivered":true,"confirmed":false});
        let done = json!({"delivered":true,"confirmed":true});
        assert!(!blocks_transfer(&waiting, true) && blocks_transfer(&in_flight, true) && !blocks_transfer(&done, true));
        assert!(blocks_transfer(&waiting, false) && blocks_transfer(&in_flight, false) && !blocks_transfer(&done, false));
        assert!(waits("session_transfer_source_busy") && waits("session_transfer_queue_pending"));
        assert!(!waits("session_transfer_login_required") && !waits("session_transfer_source_changed"));
    }

    #[test]
    fn transfer_body_accepts_registered_provider_names_without_losing_source_identity() {
        let request: Request = serde_json::from_value(json!({"credential_id":"claude:/account", "source_life":"k:key:g:1", "source_jsonl":"/source.jsonl", "model":"opus"})).unwrap();
        assert!(request.valid());
    }

    #[test]
    fn when_idle_is_optional_in_the_transfer_body() {
        let base = json!({"credential_id":"codex:/account","source_life":"k:key","source_jsonl":"/source.jsonl"});
        assert!(!serde_json::from_value::<Request>(base.clone()).unwrap().when_idle);
        let mut idle = base;
        idle["when_idle"] = json!(true);
        assert!(serde_json::from_value::<Request>(idle).unwrap().when_idle);
    }

    #[test]
    fn transfer_body_accepts_every_codex_effort_and_refuses_unknown_ones() {
        let base = json!({"credential_id":"codex:/account","source_life":"k:key","source_jsonl":"/source.jsonl"});
        let with = |effort: &str| {
            let mut body = base.clone();
            body["effort"] = json!(effort);
            serde_json::from_value::<Request>(body).unwrap().valid()
        };
        for effort in ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"] {
            assert!(with(effort), "{effort}");
        }
        assert!(!with("ultracode"));
        assert!(!with(""));
    }

    #[test]
    fn transfer_body_requires_both_source_identifiers_and_never_accepts_another_target() {
        let base = json!({"credential_id":"codex:/account","source_life":"k:key","source_jsonl":"/source.jsonl"});
        assert!(
            serde_json::from_value::<Request>(base.clone())
                .unwrap()
                .valid()
        );
        for key in ["source_life", "source_jsonl"] {
            let mut wrong = base.clone();
            wrong.as_object_mut().unwrap().remove(key);
            assert!(serde_json::from_value::<Request>(wrong).is_err());
        }
        let mut wrong = base.clone();
        wrong["config_dir"] = json!("/claude");
        assert!(serde_json::from_value::<Request>(wrong).is_err());
        let mut wrong = base;
        wrong["credential_id"] = json!("kimi:/account");
        assert!(!serde_json::from_value::<Request>(wrong).unwrap().valid());
    }
}
