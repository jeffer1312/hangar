use super::{
    AccountKey, GuardMode, Provider,
    catalog::{Account, AccountService},
    claude_login::WindowClient,
    quotas::now,
};
use serde_json::Value;
use std::{fs, path::Path, sync::Arc, time::Duration};

#[derive(Clone, Default)]
pub struct PendingCleanup(
    Arc<tokio::sync::Mutex<std::collections::HashMap<AccountKey, (String, Option<super::AccountGuard>)>>>,
);

/// Renovações em curso, por conta. A sessão que vai abrir numa delas manda parar
/// (`yield_to_session`): a sessão renova o token sozinha, e abrir sessão nunca espera a renovação.
/// O CLI que já estava renovando não morre no meio: o término dele espera a trava (`refresh_guard`).
static RENEWALS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<AccountKey, Arc<tokio::sync::Notify>>>> =
    std::sync::LazyLock::new(Default::default);

struct Renewal {
    key: AccountKey,
    stop: Arc<tokio::sync::Notify>,
}
impl Renewal {
    fn start(key: &AccountKey) -> Self {
        let stop = Arc::new(tokio::sync::Notify::new());
        RENEWALS.lock().unwrap_or_else(|p| p.into_inner()).insert(key.clone(), stop.clone());
        Self { key: key.clone(), stop }
    }
}
impl Drop for Renewal {
    fn drop(&mut self) {
        let mut map = RENEWALS.lock().unwrap_or_else(|p| p.into_inner());
        if map.get(&self.key).is_some_and(|stop| Arc::ptr_eq(stop, &self.stop)) {
            map.remove(&self.key);
        }
    }
}

/// Manda a renovação desta conta, se houver, soltar a trava agora.
pub fn yield_to_session(key: &AccountKey) {
    if let Some(stop) = RENEWALS.lock().unwrap_or_else(|p| p.into_inner()).get(key) {
        stop.notify_one();
    }
}

/// A guarda compartilhada de quem vai subir uma sessão na conta: a renovação cede a cada tentativa.
pub async fn acquire_for_session(
    locks: &super::AccountLocks,
    key: &AccountKey,
    deadline: std::time::Instant,
) -> Result<super::AccountGuard, super::LockError> {
    loop {
        yield_to_session(key);
        match locks.try_acquire(key, GuardMode::Shared) {
            Err(super::LockError::Busy) if std::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            result => return result,
        }
    }
}

/// Renovação rápida cujo CLI rodou e não renovou espera antes de rodar de novo: ele sobe o
/// Claude com todos os MCPs (segundos no Windows) e a lista de credenciais esperava por ele.
/// Credencial trocada (login novo) ou renovação completa libera na hora.
#[derive(Clone, Default)]
pub struct QuickRenewalBackoff(
    Arc<std::sync::Mutex<std::collections::HashMap<AccountKey, (Value, f64, u32)>>>,
);

impl QuickRenewalBackoff {
    const WAITS: [f64; 4] = [1800.0, 3600.0, 7200.0, 21600.0];

    pub fn pending(&self, key: &AccountKey, credential: &Value, at: f64) -> bool {
        self.remaining(key, credential, at).is_some()
    }

    pub fn remaining(&self, key: &AccountKey, credential: &Value, at: f64) -> Option<f64> {
        let map = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.get(key)
            .filter(|(seen, until, _)| seen == credential && at < *until)
            .map(|(_, until, _)| *until - at)
    }

    /// Devolve a espera aplicada, em segundos.
    pub fn failed(&self, key: &AccountKey, credential: Value, at: f64) -> f64 {
        let mut map = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let attempts = map
            .get(key)
            .filter(|entry| entry.0 == credential)
            .map_or(0, |entry| entry.2);
        let wait = Self::WAITS[(attempts as usize).min(Self::WAITS.len() - 1)];
        map.insert(key.clone(), (credential, at + wait, attempts + 1));
        wait
    }

    /// Espera sem contar como falha: o degrau da credencial fica onde estava.
    fn hold(&self, key: &AccountKey, credential: Value, at: f64, wait: f64) -> f64 {
        let mut map = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let attempts = map
            .get(key)
            .filter(|entry| entry.0 == credential)
            .map_or(0, |entry| entry.2);
        map.insert(key.clone(), (credential, at + wait, attempts));
        wait
    }

    pub fn clear(&self, key: &AccountKey) {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }
}

/// Recusas por falta ou vencimento do `refreshToken` já avisadas: só evita repetir o aviso e a
/// telemetria da mesma credencial. Quem segura novas tentativas é o laço e o cache de cotas.
#[derive(Clone, Default)]
pub struct LoginNeededRefusals(
    Arc<std::sync::Mutex<std::collections::HashMap<AccountKey, Value>>>,
);

impl LoginNeededRefusals {
    /// Registra a recusa para esta credencial; devolve `true` só na primeira vez em que ela é vista.
    pub fn record(&self, key: &AccountKey, credential: Value) -> bool {
        let mut map = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if map.get(key).is_some_and(|seen| seen == &credential) {
            return false;
        }
        map.insert(key.clone(), credential);
        true
    }

    pub fn clear(&self, key: &AccountKey) {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }
}

/// Menor que a margem em que o CLI aceita renovar: chamado antes dela, ele sai sem trocar o token.
const CLI_REFRESH_MARGIN_SECS: f64 = 240.0;
const LOOP_INITIAL_DELAY_SECS: u64 = 120;
const LOOP_MIN_INTERVAL_SECS: f64 = 60.0;
const LOOP_MAX_INTERVAL_SECS: f64 = 6.0 * 3600.0;
const LOOP_WAKE_BUFFER_SECS: f64 = 5.0;
const LOOP_BUSY_RETRY_SECS: f64 = 1800.0;

fn filled(auth: &Value, field: &str) -> bool {
    auth[field].as_str().is_some_and(|s| !s.is_empty())
}

fn positive_seconds(auth: &Value, field: &str) -> Option<f64> {
    auth[field].as_f64().filter(|ms| *ms > 0.0).map(|ms| ms / 1000.0)
}

fn token_outside_cli_margin(auth: &Value, at: f64) -> bool {
    filled(auth, "accessToken")
        && positive_seconds(auth, "expiresAt").is_some_and(|exp| exp - at > CLI_REFRESH_MARGIN_SECS)
}

#[derive(Debug, PartialEq)]
enum LoopAction {
    Skip,
    RefreshNow,
    Wait(f64),
}

fn loop_action(auth: &Value, at: f64) -> LoopAction {
    if !filled(auth, "refreshToken")
        || positive_seconds(auth, "refreshTokenExpiresAt").is_some_and(|exp| exp <= at)
    {
        return LoopAction::Skip;
    }
    if !filled(auth, "accessToken") {
        return LoopAction::RefreshNow;
    }
    match positive_seconds(auth, "expiresAt") {
        Some(exp) => {
            let left = exp - at;
            if left <= CLI_REFRESH_MARGIN_SECS {
                LoopAction::RefreshNow
            } else {
                LoopAction::Wait(left - CLI_REFRESH_MARGIN_SECS)
            }
        }
        None => LoopAction::Skip,
    }
}

/// Folga de quem sobe o Claude só para perguntar algo e o encerra logo: maior que a do CLI para renovar
/// ao subir, para que ele nunca seja quem renova.
const HELPER_REFRESH_MARGIN_SECS: f64 = 2.5 * CLI_REFRESH_MARGIN_SECS;

/// O token de acesso aguenta um Claude auxiliar sem que ele renove. Sem o arquivo (chaveiro do macOS,
/// conta sem login) não há token a perder.
pub fn token_clear_for_helper(home: &Path, at: f64) -> bool {
    if cfg!(target_os = "macos") {
        return true;
    }
    let auth = oauth(home);
    auth.is_null()
        || (filled(&auth, "accessToken")
            && positive_seconds(&auth, "expiresAt").is_none_or(|exp| exp - at > HELPER_REFRESH_MARGIN_SECS))
}

fn next_loop_wait(until_window: f64) -> f64 {
    (until_window + LOOP_WAKE_BUFFER_SECS).clamp(LOOP_MIN_INTERVAL_SECS, LOOP_MAX_INTERVAL_SECS)
}

fn earliest_wake(
    current: tokio::time::Instant,
    evaluated_at: tokio::time::Instant,
    wait_secs: f64,
) -> tokio::time::Instant {
    current.min(evaluated_at + Duration::from_secs_f64(wait_secs))
}

/// Conta em uso não é falha de renovação: sem subir degrau, senão a conta já livre esperaria horas.
fn loop_failure_wait(
    retries: &QuickRenewalBackoff,
    key: &AccountKey,
    credential: Value,
    reason: &str,
    at: f64,
) -> f64 {
    if matches!(reason, "sessao-viva" | "cedeu-sessao") {
        return retries.hold(key, credential, at, LOOP_BUSY_RETRY_SECS);
    }
    retries.failed(key, credential, at)
}

pub(super) fn oauth(path: &Path) -> Value {
    fs::read(path.join(".credentials.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .map(|v| v["claudeAiOauth"].clone())
        .unwrap_or(Value::Null)
}
/// A conta tem com o que subir o Claude: token de acesso no prazo, ou de renovação ainda válido. No
/// macOS a credencial mora no Keychain, fora do arquivo: lá não dá para afirmar a falta.
pub fn has_login(home: &Path) -> bool {
    if cfg!(target_os = "macos") {
        return true;
    }
    let auth = oauth(home);
    let live = |field: &str| auth[field].as_f64().is_none_or(|ms| ms / 1000.0 > now());
    let present = |field: &str| auth[field].as_str().is_some_and(|s| !s.is_empty());
    (present("accessToken") && live("expiresAt"))
        || (present("refreshToken") && live("refreshTokenExpiresAt"))
}

pub fn renewed(before: &Value, after: &Value) -> bool {
    let Some(expiry) = after["expiresAt"].as_f64() else {
        return false;
    };
    before != after && before["expiresAt"].as_f64().is_none_or(|old| expiry > old)
}

/// O login como o CLI o deixou, sem nenhum token. Quando o servidor recusa a renovação, o CLI apaga
/// `refreshToken`, `accessToken` e `expiresAt` do arquivo: a hora da gravação é a hora da recusa.
#[derive(Clone, Debug, PartialEq)]
pub struct LoginFacts {
    pub stored: &'static str,
    pub has_access: bool,
    pub has_refresh: bool,
    pub cleared: bool,
    pub expires_at: Option<f64>,
    pub refresh_expires_at: Option<f64>,
    pub ended: Option<String>,
    pub written_at: Option<f64>,
}

pub fn login_facts(home: &Path) -> LoginFacts {
    let path = home.join(".credentials.json");
    let written_at = fs::metadata(&path).and_then(|meta| meta.modified()).ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map(|at| at.as_secs_f64());
    let raw = fs::read(&path);
    let parsed = raw.as_ref().ok().and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
    let stored = match (&raw, &parsed) {
        (Err(error), _) if error.kind() == std::io::ErrorKind::NotFound => if cfg!(target_os = "macos") { "chaveiro" } else { "sem_arquivo" },
        (Ok(_), Some(_)) => "arquivo",
        _ => "ilegivel",
    };
    let auth = parsed.map_or(Value::Null, |value| value["claudeAiOauth"].clone());
    let filled = |field: &str| auth[field].as_str().is_some_and(|text| !text.is_empty());
    let seconds = |field: &str| auth[field].as_f64().filter(|ms| *ms > 0.0).map(|ms| ms / 1000.0);
    LoginFacts {
        stored,
        has_access: filled("accessToken"),
        has_refresh: filled("refreshToken"),
        cleared: auth["refreshToken"].as_str() == Some(""),
        expires_at: seconds("expiresAt"),
        refresh_expires_at: seconds("refreshTokenExpiresAt"),
        ended: auth["loginEnded"].as_str().filter(|end| end.len() <= 40 && end.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).map(str::to_owned),
        written_at,
    }
}

/// Quando a credencial da conta foi gravada, se ela tem com o que subir o Claude.
pub fn relogin_at(dir: &str) -> Option<f64> {
    let home = Path::new(dir);
    if !has_login(home) { return None; }
    login_facts(home).written_at
}

fn local_time(at: f64) -> String {
    chrono::DateTime::from_timestamp(at as i64, 0)
        .map_or("?".to_owned(), |time| time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
}

impl LoginFacts {
    pub fn dead(&self) -> bool { self.cleared || (self.stored == "arquivo" && !self.has_access && !self.has_refresh) }

    /// O disco prova que o login acabou: o CLI o apagou, ou nem o acesso nem a renovação valem mais. Sem o
    /// arquivo legível, e no macOS (chaveiro), nada se prova.
    pub fn needs_login(&self, now: f64) -> bool {
        if cfg!(target_os = "macos") || self.stored != "arquivo" { return false; }
        if self.cleared { return true; }
        // Sem token nenhum o arquivo não é de login OAuth (chave de API, Bedrock): nada a provar.
        let live = |has: bool, until: Option<f64>| has && until.is_none_or(|at| at > now);
        (self.has_access || self.has_refresh) && !(live(self.has_access, self.expires_at) || live(self.has_refresh, self.refresh_expires_at))
    }

    /// Só texto e número: o diário descarta booleano e texto vazio.
    pub fn fields(&self) -> Value {
        let yes = |value: bool| if value { "sim" } else { "nao" };
        let when = |at: Option<f64>| at.map_or(String::new(), local_time);
        serde_json::json!({"credencial": self.stored, "tem_acesso": yes(self.has_access), "tem_renovacao": yes(self.has_refresh),
            "apagada_pelo_cli": if self.cleared { "sim" } else { "" }, "acesso_vence": when(self.expires_at),
            "login_vence": when(self.refresh_expires_at), "gravada_em": when(self.written_at),
            "login_fim": self.ended.clone().unwrap_or_default()})
    }

    pub fn summary(&self) -> String {
        let when = |at: Option<f64>| at.map_or("?".to_owned(), local_time);
        let mut out = if self.dead() { "morto, o CLI apagou o token".to_owned() }
            else if self.stored == "arquivo" {
                format!("acesso vence {} · renovação {}", when(self.expires_at), if self.has_refresh { "presente" } else { "ausente" })
            } else { format!("credencial {}", self.stored) };
        if let Some(end) = &self.ended { out += &format!(" · fim {end}"); }
        if self.written_at.is_some() { out += &format!(" · gravado {}", when(self.written_at)); }
        out
    }
}

impl LoginFacts {
    /// O login nos nomes fechados da telemetria: onde ele mora e quanto falta para o acesso e a renovação vencerem.
    pub fn telemetry(&self, now: f64) -> Vec<(&'static str, String)> {
        use hangar_telemetry::events::validity_band;
        let credential = if self.dead() { "cleared" } else {
            match self.stored { "arquivo" => "file", "sem_arquivo" => "no_file", "chaveiro" => "keychain", _ => "unreadable" }
        };
        vec![("credential", credential.to_owned()),
            ("access_left", validity_band(self.expires_at.filter(|_| self.has_access), now).as_str().to_owned()),
            ("login_left", validity_band(self.refresh_expires_at.filter(|_| self.has_refresh), now).as_str().to_owned())]
    }
}

/// O login da conta recusado (na sessão) ou apagado (pelo CLI da renovação). Sem isto a perda só existia no
/// diário da máquina. O limite é por conta: várias sessões na mesma conta morta contam um login perdido.
pub(crate) fn report_login_lost(home: &Path, facts: &LoginFacts, cause: &str, session: Option<&str>) {
    if !hangar_core::warn_limit::allow(home.to_str(), "health:claude_login_lost") { return; }
    hangar_telemetry_marks::report_health("claude_login_lost", cause, hangar_usage_diary::Severity::Error, session, facts.telemetry(now()), None);
}

/// A falha da renovação como registro de saúde, sem a conta: a etapa e o estado do login em faixas. O
/// limite é por conta: sem ela, engoliria a recusa da segunda, que não se repete.
fn report_refresh(home: &Path, stage: &'static str) {
    if !hangar_core::warn_limit::allow(home.to_str(), &format!("health:claude_refresh_failed:{stage}")) { return; }
    let facts = login_facts(home).telemetry(now());
    hangar_telemetry_marks::report_health("claude_refresh_failed", stage, hangar_usage_diary::Severity::Warn, None, facts, None);
}

impl AccountService {
    /// A linha do diário de uma etapa da renovação, com o login como ficou depois dela.
    fn renewal_event(&self, account: &Account, step: &str, level: &str, code: &str, extra: Value) {
        let mut line = login_facts(&account.home).fields();
        line["evento"] = "conta.renovacao".into();
        line["nivel"] = level.into();
        line["provider"] = "claude".into();
        line["conta_id"] = super::claude_config::account_id(&account.home).into();
        line["etapa"] = step.into();
        line["codigo"] = code.into();
        if let (Some(line), Value::Object(extra)) = (line.as_object_mut(), extra) {
            line.extend(extra);
        }
        hangar_core::diag::record(hangar_core::diag::diary_dir_in(&self.env), vec![line], "renovacao");
    }

    /// A falha com a conta e a etapa no log e no diário: `renovacao-falhou` sozinho não diz o que caiu
    /// nem em qual conta. A espera da renovação rápida se repete a cada leitura da lista e não é tentativa; a
    /// renovação rápida que não trocou o token é, e vai à telemetria.
    fn failed(&self, account: &Account, stage: &'static str, cause: impl std::fmt::Display) -> &'static str {
        tracing::warn!(code = "claude_refresh_failed", account = %account.id, stage, reason = %cause, "renovação do login do Claude falhou");
        if !matches!(stage, "quick_backoff" | "quick_cli") {
            self.renewal_event(account, stage, "erro", "renovacao-falhou", serde_json::json!({"detalhe": cause.to_string()}));
        }
        if stage != "quick_backoff" { report_refresh(&account.home, stage); }
        "renovacao-falhou"
    }

    pub async fn refresh_claude(
        &self,
        account: &Account,
        windows: WindowClient,
        runtime: Option<Arc<crate::runtime::gateway::RuntimeRegistry>>,
        quick: bool,
    ) -> Result<(), &'static str> {
        let service = self.clone();
        let account = account.clone();
        tokio::spawn(async move {
            service
                .refresh_claude_owned(account, windows, runtime, quick)
                .await
        })
        .await
        .unwrap_or(Err("renovacao-falhou"))
    }

    async fn refresh_claude_owned(
        &self,
        account: Account,
        client: WindowClient,
        runtime: Option<Arc<crate::runtime::gateway::RuntimeRegistry>>,
        quick: bool,
    ) -> Result<(), &'static str> {
        let key =
            AccountKey::new(Provider::Claude, &account.home).map_err(|e| self.failed(&account,"account_key", format!("{e:?}")))?;
        let before = oauth(&account.home);
        let missing = !filled(&before, "refreshToken");
        let expired = positive_seconds(&before, "refreshTokenExpiresAt").filter(|at| *at <= now());
        if missing || expired.is_some() {
            if self.login_needed.record(&key, before) {
                let reason = if missing { "sem refreshToken em .credentials.json".to_owned() }
                    else { format!("refreshToken venceu em {}", expired.and_then(|at| chrono::DateTime::from_timestamp(at as i64, 0))
                        .map_or("?".into(), |at| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())) };
                tracing::warn!(code = "claude_login_needed", account = %account.id, reason, "renovação do Claude precisa de login");
                report_refresh(&account.home, if missing { "login_needed_missing" } else { "login_needed_expired" });
            }
            return Err("login-necessario");
        }
        self.login_needed.clear(&key);
        if quick && account.is_default {
            return Err("sessao-viva");
        }
        if quick && self.quick_renewals.pending(&key, &before, now()) {
            return Err(self.failed(&account,"quick_backoff", "renovação rápida ainda na espera da falha anterior"));
        }
        // Limpeza incerta conserva a guarda; a próxima tentativa só prossegue após o ACK.
        {
            let mut pending = self.refresh_cleanup.0.lock().await;
            if let Some((operation, _)) = pending.get(&key) {
                client
                    .call(&key, operation, "close", None)
                    .await
                    .map_err(|e| self.failed(&account,"previous_window_close", format!("{e:?}")))?;
                pending.remove(&key);
                if let Ok(record) = self.login_record(&key) {
                    let _ = fs::remove_file(record);
                }
            }
        }
        let guard = self
            .locks
            .try_acquire(&key, GuardMode::Exclusive)
            .map_err(|_| "sessao-viva")?;
        // Só quem segura a conta se registra: a perdedora de uma disputa apagaria o registro da vencedora.
        let renewal = Renewal::start(&key);
        let window = Arc::new(std::sync::Mutex::new(None::<String>));
        let work = self.renew_locked(account, key.clone(), guard, client.clone(), quick, runtime, window.clone());
        tokio::select! { biased;
            result = work => result,
            _ = renewal.stop.notified() => {
                tracing::info!(code = "refresh_yielded", "renovação cedeu a conta para uma sessão; a sessão renova o token");
                let operation = window.lock().unwrap_or_else(|p| p.into_inner()).take();
                if let Some(operation) = operation {
                    self.close_yielded(client, key, operation);
                }
                Err("cedeu-sessao")
            }
        }
    }

    /// Fecha a janela de uma renovação interrompida sem segurar a conta; falhando, segue tentando
    /// como a limpeza estacionada, ainda sem a trava.
    fn close_yielded(&self, client: WindowClient, key: AccountKey, operation: String) {
        let service = self.clone();
        tokio::spawn(async move {
            let Ok(record) = service.login_record(&key) else { return };
            if client.call(&key, &operation, "close", None).await.is_ok() {
                let _ = fs::remove_file(record);
            } else {
                service.park_cleanup(client, key, operation, None, record).await;
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    async fn renew_locked(
        &self,
        account: Account,
        key: AccountKey,
        _guard: super::AccountGuard,
        client: WindowClient,
        quick: bool,
        runtime: Option<Arc<crate::runtime::gateway::RuntimeRegistry>>,
        window: Arc<std::sync::Mutex<Option<String>>>,
    ) -> Result<(), &'static str> {
        self.validate_claude(&account, &key)
            .map_err(|e| self.failed(&account,"validate", format!("{e:?}")))?;
        self.usage(runtime.as_deref(), &key)
            .await
            .ensure_unused()
            .map_err(|_| "sessao-viva")?;
        let before = oauth(&account.home);
        // Fora da janela de renovação do CLI (ex.: outra sessão já renovou ou chamada precoce),
        // nem a CLI nem a janela de login trocariam o token.
        if !quick && token_outside_cli_margin(&before, now()) {
            self.quick_renewals.clear(&key);
            return Ok(());
        }
        let started = std::time::Instant::now();
        let cli = self.claude_cli(&account, &["mcp", "list"]).await;
        let cli_renewed = renewed(&before, &oauth(&account.home));
        // Quem chega aqui tinha o token de renovação: credencial morta agora foi apagada por este CLI.
        if !cli_renewed {
            let facts = login_facts(&account.home);
            if facts.dead() { report_login_lost(&account.home, &facts, "hangar_renewal", None); }
        }
        let cli_code = match &cli { Ok((true, _)) => "saiu_ok", Ok((false, _)) => "saiu_erro", Err(code) => *code };
        self.renewal_event(&account, "cli", if cli_renewed { "ok" } else { "aviso" }, cli_code,
            serde_json::json!({"ms": started.elapsed().as_millis() as u64, "renovou": if cli_renewed { "sim" } else { "nao" }}));
        if cli_renewed {
            self.quick_renewals.clear(&key);
            self.claude_auth.invalidate(&key);
            return Ok(());
        }
        if quick {
            // CLI que nem subiu (ausente, processo recusado) não custou nada: a espera fica para o que rodou.
            if let Err(code @ ("cli_missing" | "cli_not_started")) = &cli {
                tracing::warn!(code, "renovação rápida sem o CLI do Claude; nada de espera");
            } else {
                let wait = self.quick_renewals.failed(&key, before, now());
                tracing::warn!(
                    code = "quick_renewal_backoff",
                    wait_s = wait,
                    "renovação rápida não renovou; próxima tentativa automática após a espera"
                );
            }
            let ran = match &cli { Ok((ok, out)) => format!("CLI saiu com sucesso={ok}, {} bytes", out.len()), Err(code) => (*code).to_owned() };
            return Err(self.failed(&account,"quick_cli", format!("o token não mudou: {ran}")));
        }
        let operation = super::claude_login::nonce().map_err(|e| self.failed(&account,"nonce", format!("{e:?}")))?;
        let record = self.login_record(&key).map_err(|e| self.failed(&account,"login_record", format!("{e:?}")))?;
        hangar_core::fs::atomic_write(
            &record,
            serde_json::json!({"key":key,"operation":operation})
                .to_string()
                .as_bytes(),
        )
        .map_err(|e| self.failed(&account,"login_record_write", e))?;
        *window.lock().unwrap_or_else(|p| p.into_inner()) = Some(operation.clone());
        if let Err(error) = client.call(&key, &operation, "refresh", None).await {
            let cause = format!("{error:?}");
            if client.call(&key, &operation, "close", None).await.is_err() {
                self.park_cleanup(client, key, operation, Some(_guard), record)
                    .await;
            } else {
                let _ = fs::remove_file(record);
            }
            return Err(self.failed(&account,"window_refresh", cause));
        }
        let mut timer = tokio::time::interval(Duration::from_millis(250));
        let waited = std::time::Instant::now();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
        let success = loop {
            if renewed(&before, &oauth(&account.home)) {
                break true;
            }
            if tokio::time::Instant::now() >= deadline {
                break false;
            }
            timer.tick().await;
        };
        self.renewal_event(&account, "janela", if success { "ok" } else { "erro" }, if success { "renovada" } else { "timeout" },
            serde_json::json!({"ms": waited.elapsed().as_millis() as u64}));
        if let Err(error) = client.call(&key, &operation, "close", None).await {
            self.park_cleanup(client, key, operation, Some(_guard), record)
                .await;
            return Err(self.failed(&account,"window_close", format!("{error:?}; token renovado: {success}")));
        }
        let _ = fs::remove_file(record);
        self.claude_auth.invalidate(&key);
        if success {
            self.quick_renewals.clear(&key);
        } else {
            tracing::warn!(code = "claude_refresh_timeout", account = %account.id, wait_s = 45, "a janela de login não renovou o token no prazo");
            report_refresh(&account.home, "timeout");
        }
        if success { Ok(()) } else { Err("timeout") }
    }

    /// A guarda segue presa até o ACK do fechamento, mas o fechamento é retentado em segundos:
    /// esperar a próxima rodada deixava a conta recusando sessão nova por horas.
    async fn park_cleanup(
        &self,
        client: WindowClient,
        key: AccountKey,
        operation: String,
        guard: Option<super::AccountGuard>,
        record: std::path::PathBuf,
    ) {
        tracing::warn!(
            code = "refresh_cleanup_pending",
            locked = guard.is_some(),
            "janela da renovação não fechou; o fechamento segue sendo tentado"
        );
        let pending = self.refresh_cleanup.0.clone();
        pending
            .lock()
            .await
            .insert(key.clone(), (operation.clone(), guard));
        let service = self.clone();
        tokio::spawn(async move {
            let renewal = Renewal::start(&key);
            for (attempt, wait) in [5, 15, 30, 60].into_iter().chain(std::iter::repeat(300)).enumerate() {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(wait)) => {},
                    _ = renewal.stop.notified() => {
                        if let Some(entry) = pending.lock().await.get_mut(&key).filter(|entry| entry.0 == operation) {
                            entry.1 = None;
                            tracing::info!(code = "refresh_cleanup_yielded", "conta liberada para uma sessão; a janela segue sendo fechada sem a trava");
                        }
                        tokio::time::sleep(Duration::from_secs(wait)).await;
                    }
                }
                let still_parked = |map: &std::collections::HashMap<AccountKey, (String, Option<super::AccountGuard>)>| {
                    map.get(&key).is_some_and(|(op, _)| *op == operation)
                };
                if !still_parked(&*pending.lock().await) {
                    return;
                }
                if let Err(error) = client.call(&key, &operation, "close", None).await {
                    tracing::warn!(
                        code = "refresh_cleanup_retry_failed",
                        reason = error.code,
                        attempt = attempt + 1,
                        "janela da renovação ainda não fechou; conta segue travada"
                    );
                    continue;
                }
                let mut map = pending.lock().await;
                if still_parked(&map) {
                    map.remove(&key);
                    let _ = fs::remove_file(&record);
                    service.claude_auth.invalidate(&key);
                    tracing::info!(code = "refresh_cleanup_done", "janela da renovação fechada; conta liberada");
                }
                return;
            }
        });
    }
}

pub fn start(
    service: AccountService,
    runtime: Arc<crate::runtime::gateway::RuntimeRegistry>,
) -> (
    tokio::sync::watch::Sender<bool>,
    tokio::task::JoinHandle<()>,
) {
    let (stop, mut stopped) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(async move {
        let mut wake_at = tokio::time::Instant::now() + Duration::from_secs(LOOP_INITIAL_DELAY_SECS);
        let loop_retries = QuickRenewalBackoff::default();
        loop {
            tokio::select! { biased;
                _ = stopped.changed() => break,
                _ = tokio::time::sleep_until(wake_at) => {},
            }
            let mut next_wake =
                tokio::time::Instant::now() + Duration::from_secs_f64(LOOP_MAX_INTERVAL_SECS);
            let Ok(accounts) = service.claude_accounts() else {
                wake_at = next_wake;
                continue;
            };
            for (_, account) in accounts {
                if *stopped.borrow() {
                    break;
                }
                if !account.is_default
                    && !super::storage::real_file(&account.home.join(super::storage::CLAUDE_MARKER))
                {
                    continue;
                }
                let evaluated_at = tokio::time::Instant::now();
                let current_at = now();
                let before = oauth(&account.home);
                let key = AccountKey::new(Provider::Claude, &account.home).ok();
                match loop_action(&before, current_at) {
                    LoopAction::Skip => continue,
                    LoopAction::Wait(until_window) => {
                        next_wake =
                            earliest_wake(next_wake, evaluated_at, next_loop_wait(until_window));
                        continue;
                    }
                    LoopAction::RefreshNow => {}
                }
                if let Some(key) = &key
                    && let Some(left) = loop_retries.remaining(key, &before, current_at)
                {
                    next_wake = earliest_wake(next_wake, evaluated_at, left);
                    continue;
                }
                let result = service
                    .refresh_claude(&account, service.claude_windows.clone(), Some(runtime.clone()), false)
                    .await;
                let done_at = tokio::time::Instant::now();
                let done_now = now();
                service.renewal_event(&account, "laco", if result.is_ok() { "ok" } else { "aviso" },
                    result.err().unwrap_or("renovada"), Value::Null);
                match result {
                    Ok(()) => {
                        if let Some(key) = &key {
                            loop_retries.clear(key);
                        }
                        if let LoopAction::Wait(until_window) = loop_action(&oauth(&account.home), done_now) {
                            next_wake = earliest_wake(next_wake, done_at, next_loop_wait(until_window));
                        }
                    }
                    Err("login-necessario") => {
                        if let Some(key) = &key {
                            loop_retries.clear(key);
                        }
                        tracing::info!(code = "login-necessario", "renovação de conta não concluída");
                    }
                    Err(reason) => {
                        if let Some(key) = &key {
                            let wait = loop_failure_wait(&loop_retries, key, before.clone(), reason, done_now);
                            // Credencial trocada durante a tentativa não herda a espera da anterior.
                            let wait = if oauth(&account.home) == before { wait } else { LOOP_MIN_INTERVAL_SECS };
                            next_wake = earliest_wake(next_wake, done_at, wait);
                        }
                        tracing::info!(code = reason, "renovação de conta não concluída");
                    }
                }
            }
            wake_at = next_wake;
        }
    });
    (stop, task)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn the_login_left_by_a_refused_renewal_reads_as_dead_without_any_token() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(login_facts(dir.path()).stored, if cfg!(target_os = "macos") { "chaveiro" } else { "sem_arquivo" });
        let write = |auth: Value| fs::write(dir.path().join(".credentials.json"), json!({"claudeAiOauth": auth}).to_string()).unwrap();
        write(json!({"accessToken": "SEGREDO_A", "refreshToken": "SEGREDO_R", "expiresAt": 1_900_000_000_000.0_f64}));
        let live = login_facts(dir.path());
        assert!(!live.dead() && live.has_refresh && live.expires_at == Some(1_900_000_000.0));
        write(json!({"accessToken": "", "refreshToken": "", "expiresAt": 0, "loginEnded": "time_limit"}));
        let dead = login_facts(dir.path());
        assert!(dead.dead() && dead.cleared && dead.expires_at.is_none() && dead.written_at.is_some());
        assert_eq!(dead.ended.as_deref(), Some("time_limit"));
        assert_eq!(dead.fields()["apagada_pelo_cli"], "sim");
        for shown in [live.fields().to_string(), live.summary()] {
            assert!(!shown.contains("SEGREDO"), "{shown}");
        }
        let now = 1_899_999_000.0;
        assert_eq!(live.telemetry(now), [("credential", "file".to_owned()), ("access_left", "lt1h".to_owned()), ("login_left", "none".to_owned())]);
        assert_eq!(dead.telemetry(now)[..2], [("credential", "cleared".to_owned()), ("access_left", "none".to_owned())]);
        for (key, value) in live.telemetry(now).into_iter().chain(dead.telemetry(now)) {
            assert_eq!(hangar_telemetry::events::closed(hangar_telemetry::events::CONTEXT, key, &value).as_deref(), Some(value.as_str()), "{key}");
        }
    }

    /// Só o arquivo legível prova o login acabado: apagado pelo CLI, ou acesso e renovação vencidos.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn only_a_login_the_disk_shows_over_needs_a_new_login() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_800_000_000.0;
        let ms = |at: f64| at * 1000.0;
        assert!(!login_facts(dir.path()).needs_login(now), "sem arquivo: o disco não prova nada");
        let cases = [
            (json!({"accessToken": "", "refreshToken": "", "expiresAt": 0, "refreshTokenExpiresAt": ms(now + 86400.0)}), true, "apagado pelo CLI"),
            (json!({"accessToken": "a", "refreshToken": "r", "expiresAt": ms(now - 60.0), "refreshTokenExpiresAt": ms(now + 86400.0)}), false, "acesso vencido, renovação valendo"),
            (json!({"accessToken": "a", "refreshToken": "r", "expiresAt": ms(now - 60.0)}), false, "renovação sem prazo"),
            (json!({"accessToken": "a", "refreshToken": "r", "expiresAt": ms(now - 60.0), "refreshTokenExpiresAt": ms(now - 1.0)}), true, "renovação vencida"),
            (json!({"accessToken": "a", "expiresAt": ms(now + 600.0)}), false, "acesso no prazo, sem renovação"),
            (json!({"accessToken": "a", "expiresAt": ms(now - 600.0)}), true, "acesso vencido, sem renovação"),
        ];
        for (auth, needs, what) in cases {
            fs::write(dir.path().join(".credentials.json"), json!({"claudeAiOauth": auth}).to_string()).unwrap();
            assert_eq!(login_facts(dir.path()).needs_login(now), needs, "{what}");
        }
        for other in [json!({"mcpOAuth": {}}), json!({"claudeAiOauth": {}})] {
            fs::write(dir.path().join(".credentials.json"), other.to_string()).unwrap();
            assert!(!login_facts(dir.path()).needs_login(now), "sem login OAuth no arquivo: {other}");
        }
        fs::write(dir.path().join(".credentials.json"), "{").unwrap();
        assert!(!login_facts(dir.path()).needs_login(now), "ilegível não prova nada");
    }

    #[test]
    fn changing_file_without_extending_expiry_is_not_renewal() {
        let old = json!({"accessToken":"old","expiresAt":1000});
        assert!(!renewed(
            &old,
            &json!({"accessToken":"other","expiresAt":1000})
        ));
        assert!(!renewed(&old, &json!({"accessToken":"other"})));
        assert!(renewed(
            &old,
            &json!({"accessToken":"new","expiresAt":2000})
        ));
    }

    #[test]
    fn failed_quick_renewal_waits_until_the_credential_changes_or_the_wait_ends() {
        let temp = tempfile::tempdir().unwrap();
        let key = AccountKey::new(Provider::Claude, temp.path()).unwrap();
        let backoff = QuickRenewalBackoff::default();
        let old = json!({"refreshToken":"a"});
        assert!(!backoff.pending(&key, &old, 1000.0));
        assert_eq!(backoff.failed(&key, old.clone(), 1000.0), 1800.0);
        assert!(backoff.pending(&key, &old, 1300.0));
        assert!(!backoff.pending(&key, &json!({"refreshToken":"b"}), 1300.0));
        assert!(!backoff.pending(&key, &old, 2800.0));
        assert_eq!(backoff.failed(&key, old.clone(), 3000.0), 3600.0);
        assert!(backoff.pending(&key, &old, 6599.0));
        assert!(!backoff.pending(&key, &old, 6600.0));
        backoff.clear(&key);
        assert!(!backoff.pending(&key, &old, 3000.0));
        assert_eq!(backoff.failed(&key, old, 3000.0), 1800.0);
    }

    /// A sessão que pede a conta faz a renovação soltar a trava na hora; sem renovação, outra
    /// trava exclusiva (exclusão, login) continua valendo.
    #[tokio::test]
    async fn a_session_takes_the_account_from_a_renewal_at_once() {
        let temp = tempfile::tempdir().unwrap();
        let locks = super::super::AccountLocks::new(temp.path().join("locks"));
        let key = AccountKey::new(Provider::Claude, temp.path()).unwrap();
        let renewal = Renewal::start(&key);
        let guard = locks.try_acquire(&key, GuardMode::Exclusive).unwrap();
        let task = tokio::spawn(async move {
            renewal.stop.notified().await;
            drop(guard);
        });
        let started = std::time::Instant::now();
        acquire_for_session(&locks, &key, started + Duration::from_secs(5)).await.unwrap();
        task.await.unwrap();
        assert!(!RENEWALS.lock().unwrap().contains_key(&key), "a renovação encerrada sai do registro");

        let other = locks.try_acquire(&key, GuardMode::Exclusive);
        let other = other.unwrap();
        assert!(matches!(
            acquire_for_session(&locks, &key, std::time::Instant::now() + Duration::from_millis(100)).await,
            Err(super::super::LockError::Busy)
        ));
        drop(other);
    }

    /// Renovação de verdade, presa no CLI: a sessão leva a conta e a renovação responde que cedeu.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_running_renewal_yields_to_a_session() {
        let temp = tempfile::tempdir().unwrap();
        let account_home = temp.path().join(".claude-test");
        let bin = temp.path().join("bin");
        fs::create_dir(&account_home).unwrap();
        fs::create_dir(&bin).unwrap();
        fs::write(account_home.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"before","refreshToken":"refresh","expiresAt":1000}}).to_string()).unwrap();
        // Caminho absoluto: o `PATH` da CLI é só esta pasta, e sem o `sleep` ela sairia antes de a sessão pedir a conta.
        hangar_core::terminal_process::write_test_executable(&bin.join("claude"), b"#!/bin/sh\nexec /bin/sleep 30\n");
        let mut env = super::super::environment::AccountEnvironment::from_map(Default::default());
        env.home = temp.path().into();
        env.claude_base = temp.path().join(".claude");
        env.codex_default = temp.path().join(".codex");
        env.claude_fixed = format!("test:{}", account_home.display());
        env.base.insert("PATH".into(), bin.to_string_lossy().into_owned());
        // Sem o tmux da máquina: o resultado não pode depender do que roda nela.
        env.terminal_fixture = Some(Arc::new(|| Ok(String::new())));
        let service = AccountService::new(env);
        let account = service.claude_by_label("test").unwrap();
        let windows = WindowClient::with(Arc::new(super::super::claude_window::Refused));
        let runtime = Arc::new(crate::runtime::gateway::RuntimeRegistry::new("synthetic".into()));
        let key = AccountKey::new(Provider::Claude, &account_home).unwrap();
        let locks = service.locks.clone();
        let renewing = {
            let service = service.clone();
            tokio::spawn(async move { service.refresh_claude(&account, windows, Some(runtime), true).await })
        };
        while !RENEWALS.lock().unwrap().contains_key(&key) {
            assert!(!renewing.is_finished(), "a renovação acabou sem segurar a conta");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let started = std::time::Instant::now();
        acquire_for_session(&locks, &key, started + Duration::from_secs(5)).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
        assert_eq!(renewing.await.unwrap(), Err("cedeu-sessao"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn native_cli_renews_only_when_account_is_unused() {
        let temp = tempfile::tempdir().unwrap();
        let account_home = temp.path().join(".claude-test");
        let bin = temp.path().join("bin");
        fs::create_dir(&account_home).unwrap();
        fs::create_dir(&bin).unwrap();
        let old = json!({"claudeAiOauth":{"accessToken":"before","refreshToken":"refresh","expiresAt":1000}});
        fs::write(account_home.join(".credentials.json"), old.to_string()).unwrap();
        let cli = bin.join("claude");
        hangar_core::terminal_process::write_test_executable(&cli, b"#!/bin/sh\nprintf '%s' '{\"claudeAiOauth\":{\"accessToken\":\"after\",\"refreshToken\":\"refresh\",\"expiresAt\":20000000000000}}' > \"$CLAUDE_CONFIG_DIR/.credentials.json\"\n");
        // Uso de verdade: sidecar de sessão sem terminal na conta.
        let sidecars = temp.path().join(".hangar/claude-headless");
        fs::create_dir_all(&sidecars).unwrap();
        fs::write(sidecars.join("busy.json"), json!({"name":"busy","config_dir":account_home}).to_string()).unwrap();
        let mut env = super::super::environment::AccountEnvironment::from_map(Default::default());
        env.home = temp.path().into();
        env.claude_base = temp.path().join(".claude");
        env.codex_default = temp.path().join(".codex");
        env.claude_fixed = format!("test:{}", account_home.display());
        env.base
            .insert("PATH".into(), bin.to_string_lossy().into_owned());
        // Sem o tmux da máquina: o resultado não pode depender do que roda nela.
        env.terminal_fixture = Some(Arc::new(|| Ok(String::new())));
        let service = AccountService::new(env);
        let account = service.claude_by_label("test").unwrap();
        let windows = WindowClient::with(Arc::new(super::super::claude_window::Refused));
        let runtime = Arc::new(crate::runtime::gateway::RuntimeRegistry::new("synthetic".into()));
        assert_eq!(
            service
                .refresh_claude(&account, windows.clone(), Some(runtime.clone()), true)
                .await,
            Err("sessao-viva")
        );
        assert_eq!(
            serde_json::from_slice::<Value>(
                &fs::read(account_home.join(".credentials.json")).unwrap()
            )
            .unwrap(),
            old
        );
        fs::remove_file(sidecars.join("busy.json")).unwrap();
        assert_eq!(
            service
                .refresh_claude(&account, windows, Some(runtime), true)
                .await,
            Ok(())
        );
        assert_eq!(oauth(&account_home)["accessToken"], "after");
        let key = AccountKey::new(Provider::Claude, &account_home).unwrap();
        assert!(
            service
                .locks
                .try_acquire(&key, GuardMode::Exclusive)
                .is_ok()
        );
    }

    struct SpyWindows {
        actions: Arc<std::sync::Mutex<Vec<String>>>,
        on_refresh: Option<Arc<dyn Fn(&AccountKey) -> Result<(), &'static str> + Send + Sync>>,
    }

    impl super::super::claude_window::WindowBackend for SpyWindows {
        fn call<'a>(
            &'a self,
            key: &'a AccountKey,
            _: &'a str,
            action: &'a str,
            _: Option<&'a str>,
        ) -> futures_util::future::BoxFuture<'a, Result<Value, &'static str>> {
            let actions = self.actions.clone();
            let on_refresh = self.on_refresh.clone();
            let key = key.clone();
            let action = action.to_owned();
            Box::pin(async move {
                actions.lock().unwrap().push(action.clone());
                if action == "refresh"
                    && let Some(callback) = on_refresh
                {
                    callback(&key)?;
                }
                Ok(json!({"ok": true}))
            })
        }

        fn sweep(&self) -> futures_util::future::BoxFuture<'_, ()> {
            Box::pin(async {})
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn full_refresh_skips_cli_and_window_when_access_token_is_outside_cli_margin() {
        let temp = tempfile::tempdir().unwrap();
        let account_home = temp.path().join(".claude-test");
        let bin = temp.path().join("bin");
        let cli_ran = temp.path().join("cli-ran");
        fs::create_dir(&account_home).unwrap();
        fs::create_dir(&bin).unwrap();
        let now_ms = now() * 1000.0;
        // Token ainda fora da margem em que o CLI renova.
        let fresh = json!({"claudeAiOauth":{
            "accessToken":"valid-access",
            "refreshToken":"valid-refresh",
            "expiresAt": now_ms + 30.0 * 60.0 * 1000.0,
            "refreshTokenExpiresAt": now_ms + 7.0 * 86_400.0 * 1000.0
        }});
        fs::write(account_home.join(".credentials.json"), fresh.to_string()).unwrap();
        let script = format!("#!/bin/sh\necho ran >> '{}'\nexit 0\n", cli_ran.display());
        hangar_core::terminal_process::write_test_executable(&bin.join("claude"), script.as_bytes());
        let mut env = super::super::environment::AccountEnvironment::from_map(Default::default());
        env.home = temp.path().into();
        env.claude_base = temp.path().join(".claude");
        env.codex_default = temp.path().join(".codex");
        env.claude_fixed = format!("test:{}", account_home.display());
        env.base.insert("PATH".into(), bin.to_string_lossy().into_owned());
        env.terminal_fixture = Some(Arc::new(|| Ok(String::new())));
        let service = AccountService::new(env);
        let account = service.claude_by_label("test").unwrap();
        let actions = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let windows = WindowClient::with(Arc::new(SpyWindows {
            actions: actions.clone(),
            on_refresh: Some(Arc::new(|_| Err("unexpected_window_refresh"))),
        }));
        let runtime = Arc::new(crate::runtime::gateway::RuntimeRegistry::new("synthetic".into()));

        assert_eq!(
            service
                .refresh_claude(&account, windows, Some(runtime.clone()), false)
                .await,
            Ok(())
        );
        assert!(actions.lock().unwrap().is_empty(), "não pode abrir janela fora da margem do CLI: {:?}", actions.lock().unwrap());
        assert!(!cli_ran.exists(), "não precisa subir o CLI fora da margem de renovação");

        // Dentro da margem do CLI: quando a CLI não renova, a janela assume.
        let near_expiry = json!({"claudeAiOauth":{
            "accessToken":"expiring-access",
            "refreshToken":"valid-refresh",
            "expiresAt": now_ms + 120.0 * 1000.0,
            "refreshTokenExpiresAt": now_ms + 7.0 * 86_400.0 * 1000.0
        }});
        fs::write(account_home.join(".credentials.json"), near_expiry.to_string()).unwrap();
        let renewed_at = now_ms + 8.0 * 3600.0 * 1000.0;
        let home_for_window = account_home.clone();
        let actions_near = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let windows_near = WindowClient::with(Arc::new(SpyWindows {
            actions: actions_near.clone(),
            on_refresh: Some(Arc::new(move |_| {
                fs::write(
                    home_for_window.join(".credentials.json"),
                    json!({"claudeAiOauth":{
                        "accessToken":"renewed-access",
                        "refreshToken":"valid-refresh-2",
                        "expiresAt": renewed_at,
                        "refreshTokenExpiresAt": now_ms + 7.0 * 86_400.0 * 1000.0
                    }})
                    .to_string(),
                )
                .unwrap();
                Ok(())
            })),
        }));
        assert_eq!(
            service
                .refresh_claude(&account, windows_near, Some(runtime), false)
                .await,
            Ok(())
        );
        assert_eq!(*actions_near.lock().unwrap(), vec!["refresh", "close"]);
        assert_eq!(oauth(&account_home)["accessToken"], "renewed-access");
    }

    #[test]
    fn loop_action_matches_cli_margin_and_skips_unrenewable_credentials() {
        let at = 1_800_000_000.0;
        let ms = |secs: f64| secs * 1000.0;
        let future_refresh = ms(at + 7.0 * 86_400.0);

        // Credencial apagada pelo CLI (`expiresAt: 0`) ou ausente nunca dispara renovação no laço.
        assert_eq!(loop_action(&Value::Null, at), LoopAction::Skip);
        assert_eq!(
            loop_action(&json!({"accessToken":"","refreshToken":"","expiresAt":0}), at),
            LoopAction::Skip
        );
        // refreshToken ausente ou vencido também é pulado no laço.
        assert_eq!(
            loop_action(&json!({"accessToken":"a","expiresAt":ms(at - 60.0)}), at),
            LoopAction::Skip
        );
        assert_eq!(
            loop_action(
                &json!({"accessToken":"a","refreshToken":"r","expiresAt":ms(at - 60.0),"refreshTokenExpiresAt":ms(at - 10.0)}),
                at
            ),
            LoopAction::Skip
        );

        // Token válido fora da margem do CLI espera o instante de entrada na janela.
        assert_eq!(
            loop_action(
                &json!({"accessToken":"a","refreshToken":"r","expiresAt":ms(at + 2400.0),"refreshTokenExpiresAt":future_refresh}),
                at
            ),
            LoopAction::Wait(2400.0 - CLI_REFRESH_MARGIN_SECS)
        );
        assert_eq!(
            loop_action(
                &json!({"accessToken":"a","refreshToken":"r","expiresAt":ms(at + 360.0),"refreshTokenExpiresAt":future_refresh}),
                at
            ),
            LoopAction::Wait(360.0 - CLI_REFRESH_MARGIN_SECS)
        );
        // Dentro da margem ou já expirado com refreshToken válido: renova agora.
        assert_eq!(
            loop_action(
                &json!({"accessToken":"a","refreshToken":"r","expiresAt":ms(at + 240.0),"refreshTokenExpiresAt":future_refresh}),
                at
            ),
            LoopAction::RefreshNow
        );
        assert_eq!(
            loop_action(
                &json!({"accessToken":"a","refreshToken":"r","expiresAt":ms(at - 60.0),"refreshTokenExpiresAt":future_refresh}),
                at
            ),
            LoopAction::RefreshNow
        );
        // Sem accessToken (mesmo com expiresAt futuro) mas com refreshToken válido: renova agora.
        assert_eq!(
            loop_action(
                &json!({"accessToken":"","refreshToken":"r","expiresAt":0,"refreshTokenExpiresAt":future_refresh}),
                at
            ),
            LoopAction::RefreshNow
        );
        assert_eq!(
            loop_action(
                &json!({"accessToken":"","refreshToken":"r","expiresAt":ms(at + 1800.0),"refreshTokenExpiresAt":future_refresh}),
                at
            ),
            LoopAction::RefreshNow
        );

        assert_eq!(next_loop_wait(2160.0), 2165.0);
        assert_eq!(next_loop_wait(10.0), LOOP_MIN_INTERVAL_SECS);
        assert_eq!(next_loop_wait(40_000.0), LOOP_MAX_INTERVAL_SECS);

        // O despertar conta a partir da avaliação de cada conta, descontando renovações posteriores.
        let t0 = tokio::time::Instant::now();
        let cap = t0 + Duration::from_secs(LOOP_MAX_INTERVAL_SECS as u64);
        let wake_a = earliest_wake(cap, t0, 65.0);
        let wake_b = earliest_wake(wake_a, t0 + Duration::from_secs(120), 1800.0);
        assert_eq!(wake_b, t0 + Duration::from_secs(65));

        // Falhas recuperáveis no laço recuam por conta/credencial e liberam na troca do arquivo.
        let temp = tempfile::tempdir().unwrap();
        let key = AccountKey::new(Provider::Claude, temp.path()).unwrap();
        let retries = QuickRenewalBackoff::default();
        let cred = json!({"refreshToken":"r"});
        assert_eq!(retries.failed(&key, cred.clone(), 1000.0), 1800.0);
        assert_eq!(retries.remaining(&key, &cred, 1600.0), Some(1200.0));
        assert_eq!(retries.remaining(&key, &json!({"refreshToken":"r2"}), 1600.0), None);
        assert_eq!(retries.failed(&key, cred.clone(), 2800.0), 3600.0);

        // Conta em uso espera sempre o mesmo tempo, mesmo com outra conta acordando o laço antes.
        let busy = QuickRenewalBackoff::default();
        for reason in ["sessao-viva", "cedeu-sessao", "sessao-viva"] {
            assert_eq!(loop_failure_wait(&busy, &key, cred.clone(), reason, 1000.0), 1800.0);
        }
        assert_eq!(busy.remaining(&key, &cred, 1060.0), Some(1740.0));
        assert_eq!(loop_failure_wait(&busy, &key, cred.clone(), "timeout", 2800.0), 1800.0);
        assert_eq!(loop_failure_wait(&busy, &key, cred.clone(), "sessao-viva", 4600.0), 1800.0);
        assert_eq!(loop_failure_wait(&busy, &key, cred.clone(), "timeout", 6400.0), 3600.0);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn login_needed_refusal_records_once_per_credential_and_clears_on_new_login() {
        let temp = tempfile::tempdir().unwrap();
        let account_home = temp.path().join(".claude-test");
        let bin = temp.path().join("bin");
        fs::create_dir(&account_home).unwrap();
        fs::create_dir(&bin).unwrap();
        let cli = bin.join("claude");
        hangar_core::terminal_process::write_test_executable(
            &cli,
            b"#!/bin/sh\nprintf '%s' '{\"claudeAiOauth\":{\"accessToken\":\"after\",\"refreshToken\":\"refresh-new\",\"expiresAt\":20000000000000}}' > \"$CLAUDE_CONFIG_DIR/.credentials.json\"\n",
        );
        let mut env = super::super::environment::AccountEnvironment::from_map(Default::default());
        env.home = temp.path().into();
        env.claude_base = temp.path().join(".claude");
        env.codex_default = temp.path().join(".codex");
        env.claude_fixed = format!("test:{}", account_home.display());
        env.base.insert("PATH".into(), bin.to_string_lossy().into_owned());
        env.terminal_fixture = Some(Arc::new(|| Ok(String::new())));
        let service = AccountService::new(env);
        let account = service.claude_by_label("test").unwrap();
        let key = AccountKey::new(Provider::Claude, &account_home).unwrap();
        let windows = WindowClient::with(Arc::new(super::super::claude_window::Refused));
        let runtime = Arc::new(crate::runtime::gateway::RuntimeRegistry::new("synthetic".into()));

        // Credencial apagada sem refreshToken.
        let cleared = json!({"accessToken":"","refreshToken":"","expiresAt":0});
        fs::write(account_home.join(".credentials.json"), json!({"claudeAiOauth": cleared}).to_string()).unwrap();
        assert_eq!(service.refresh_claude(&account, windows.clone(), Some(runtime.clone()), true).await, Err("login-necessario"));
        assert!(!service.login_needed.record(&key, cleared.clone()), "mesma credencial não registra novo aviso/telemetria");
        assert_eq!(service.refresh_claude(&account, windows.clone(), Some(runtime.clone()), true).await, Err("login-necessario"));

        // Caso 2: credencial muda para `login_needed_expired` -> registra a nova recusa uma vez.
        let now_ms = now() * 1000.0;
        let expired = json!({
            "accessToken":"old",
            "refreshToken":"old-r",
            "expiresAt": now_ms - 3600.0 * 1000.0,
            "refreshTokenExpiresAt": now_ms - 600.0 * 1000.0
        });
        fs::write(account_home.join(".credentials.json"), json!({"claudeAiOauth": expired}).to_string()).unwrap();
        assert_eq!(service.refresh_claude(&account, windows.clone(), Some(runtime.clone()), true).await, Err("login-necessario"));
        assert!(!service.login_needed.record(&key, expired.clone()));

        // Caso 3: novo login em disco (refreshToken válido) libera e renova na hora.
        let relogged = json!({
            "accessToken":"expired-new-login",
            "refreshToken":"valid-r",
            "expiresAt": now_ms - 60.0 * 1000.0,
            "refreshTokenExpiresAt": now_ms + 7.0 * 86_400.0 * 1000.0
        });
        fs::write(account_home.join(".credentials.json"), json!({"claudeAiOauth": relogged}).to_string()).unwrap();
        assert_eq!(service.refresh_claude(&account, windows, Some(runtime), true).await, Ok(()));
        assert!(service.login_needed.record(&key, expired), "novo login esquece a recusa anterior");
        assert_eq!(oauth(&account_home)["accessToken"], "after");
    }

    /// Toda recusa que chega ao vigia da troca de conta tem causa própria: fora do catálogo, a projeção a lê `other`.
    #[test]
    fn every_login_refusal_has_its_own_login_lost_cause() {
        let causes = hangar_telemetry::events::HEALTH.iter().find(|h| h.code == "claude_login_lost").unwrap().causes;
        let refusals = crate::session_write::limit_switch::LOGIN_REFUSALS.into_iter().chain(hangar_claude_engine::AUTH_ERRORS);
        for code in refusals.chain(["hangar_renewal"]) {
            assert!(causes.contains(&code), "{code}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn renewal_whose_cli_clears_the_login_reports_it_as_lost() {
        let temp = tempfile::tempdir().unwrap();
        let account_home = temp.path().join(".claude-test");
        let bin = temp.path().join("bin");
        fs::create_dir(&account_home).unwrap();
        fs::create_dir(&bin).unwrap();
        fs::write(account_home.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"before","refreshToken":"refresh","expiresAt":1000}}).to_string()).unwrap();
        hangar_core::terminal_process::write_test_executable(
            &bin.join("claude"),
            b"#!/bin/sh\nprintf '%s' '{\"claudeAiOauth\":{\"accessToken\":\"\",\"refreshToken\":\"\",\"expiresAt\":0}}' > \"$CLAUDE_CONFIG_DIR/.credentials.json\"\n",
        );
        let mut env = super::super::environment::AccountEnvironment::from_map(Default::default());
        env.home = temp.path().into();
        env.claude_base = temp.path().join(".claude");
        env.codex_default = temp.path().join(".codex");
        env.claude_fixed = format!("test:{}", account_home.display());
        env.base.insert("PATH".into(), bin.to_string_lossy().into_owned());
        env.terminal_fixture = Some(Arc::new(|| Ok(String::new())));
        let service = AccountService::new(env);
        let account = service.claude_by_label("test").unwrap();
        let windows = WindowClient::with(Arc::new(super::super::claude_window::Refused));
        let runtime = Arc::new(crate::runtime::gateway::RuntimeRegistry::new("synthetic".into()));
        assert_eq!(service.refresh_claude(&account, windows, Some(runtime), true).await, Err("renovacao-falhou"));
        assert!(login_facts(&account.home).dead());
        assert!(!hangar_core::warn_limit::allow(account.home.to_str(), "health:claude_login_lost"), "a perda do login não foi reportada");
    }
}
