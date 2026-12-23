pub mod cache;
pub mod claude;
pub mod codex;
pub mod other;
pub mod reset;

use super::http::Json;
use crate::accounts::{
    AccountKey, GuardMode, Provider,
    bridge::AccountsBridge,
    catalog::{Account, AccountError, AccountService},
};
use axum::{
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

fn response(result: Result<Value, AccountError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => super::http::error(error),
    }
}

/// O cliente desiste em 8 s; aos 6 s a resposta sai do cache, e a leitura de rede segue.
pub const CLIENT_DEADLINE: Duration = Duration::from_secs(6);

pub async fn public(state: Arc<crate::routes::AppState>, request: Request) -> Response {
    let suggestion_only = request.uri().path().ends_with("/sugestao");
    let query: std::collections::HashMap<String, String> =
        form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
            .into_owned()
            .collect();
    let force = match crate::query::bool_param(&query, "forcar") {
        Ok(force) => force,
        Err(response) => return *response,
    };
    let bridge = match super::http::bridge(&state) {
        Ok(bridge) => bridge,
        Err(error) => return response(Err(error)),
    };
    let start = std::time::Instant::now();
    // Só o Atualizar roda o agy: a pílula do nativo relê esta lista sozinha.
    if force { state.accounts.refresh_agy_on_request(true).await; }
    let deadline = CLIENT_DEADLINE.saturating_sub(start.elapsed());
    let (result, late) = state.accounts.quotas_within(Some(bridge), force, deadline, None).await;
    if late {
        state.diag.report_with("rust.quota_sources_partial", "cotas", "quota_deadline",
            "cotas passaram do prazo; a resposta sai com o cache e a leitura segue", state.accounts.quotas_late_fields(CLIENT_DEADLINE));
    }
    // Contas desligadas da troca automática: a sugestão as pula e a lista as marca (`limit_switch_off`), para as
    // telas não as escolherem no lugar de uma conta cheia. Configuração ilegível: sem sugestão e nada marcado.
    let off = state.accounts.switched_off_accounts().await;
    let is_off = |row: &Value, off: &[String]| row["id"].as_str().is_some_and(|id| off.contains(&crate::session_write::limit_switch::spent_key(id)));
    if suggestion_only {
        let Some(off) = off else {
            return (StatusCode::NOT_FOUND, Json(json!({"detail":"troca-automatica-ilegivel"}))).into_response();
        };
        return match result {
            Ok(rows) => match rows.as_array().and_then(|rows| {
                let rows: Vec<Value> = rows.iter().filter(|row| !is_off(row, &off)).cloned().collect();
                suggestion(&rows, now())
            }) {
                Some(value) => Json(value).into_response(),
                None => (
                    StatusCode::NOT_FOUND,
                    Json(json!({"detail":"sem-conta-legivel"})),
                )
                    .into_response(),
            },
            Err(error) => response(Err(error)),
        };
    }
    let result = result.map(|mut rows| {
        if let (Some(off), Some(list)) = (&off, rows.as_array_mut()) {
            for row in list.iter_mut().filter(|row| is_off(row, off)) { row["limit_switch_off"] = json!(true); }
        }
        rows
    });
    response(result)
}

#[derive(Clone, Default)]
pub struct Quotas {
    pub cache: Arc<Mutex<Option<cache::QuotaCache>>>,
    /// Um refresh de rede por vez; quem só lê o cache não entra nesta fila.
    pub refresh: Arc<Mutex<()>>,
    proxy_reads: Arc<Mutex<()>>,
    pub runtime: Arc<std::sync::OnceLock<Arc<crate::runtime::gateway::RuntimeRegistry>>>,
    pub diag: Arc<std::sync::OnceLock<crate::diag::DiagClient>>,
    pub endpoints: other::Endpoints,
    /// Problemas de config já levados ao diário: a lista é lida a cada poll e só a mudança conta.
    pub reported: Arc<std::sync::Mutex<Vec<&'static str>>>,
    /// Fontes lendo agora (id → início): no prazo estourado, dizem quem atrasou e quanto.
    pub in_flight: Arc<std::sync::Mutex<std::collections::BTreeMap<String, std::time::Instant>>>,
}

/// De onde sai a leitura de uma fonte.
#[derive(Clone)]
enum Origin {
    Account(Provider, Account),
    Other(other::Reader),
    CliProxy(String),
    /// Uma conta do `agy`, pelo arquivo que a statusline e o `/usage` gravam nela; fora da leitura de rede.
    Antigravity(hangar_antigravity::Account),
}


/// A leitura curta de cota da abertura sai pela rede; os testes de integração a desligam, porque as
/// contas deles têm token falso e ela iria à Anthropic. Do processo inteiro, como o `use_cano_binary`.
static OPEN_READ_OFFLINE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[doc(hidden)]
pub fn disable_open_network_read() { OPEN_READ_OFFLINE.store(true, std::sync::atomic::Ordering::Relaxed) }

pub fn open_network_read() -> bool { !OPEN_READ_OFFLINE.load(std::sync::atomic::Ordering::Relaxed) }

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub fn timestamp(value: &Value) -> Option<f64> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|dt| dt.timestamp() as f64 + dt.timestamp_subsec_nanos() as f64 / 1_000_000_000.0)
}

pub fn window(
    value: &Value,
    label: &str,
    percent: &str,
    reset: &str,
    scoped: bool,
) -> Option<Value> {
    Some(json!({"rotulo":label,"pct":value[percent].as_f64()?,
        "reset_ts":timestamp(&value[reset]),"por_modelo":scoped}))
}

/// Quanto um pedido de tela espera o `/usage` antes de responder com o arquivo como está; o resto segue sozinho.
const AGY_WAIT: Duration = Duration::from_secs(3);

/// Roda o `/usage` do `agy` da conta e grava a cota no arquivo que a lista lê; `None` sem o `agy` instalado.
/// Só pedido de gente chama: as rotas das telas e o fim de turno do `agy acp`, nunca a leitura interna de cotas.
pub(crate) async fn refresh_agy_quota(
    env: &crate::accounts::environment::AccountEnvironment,
    account: hangar_antigravity::Account,
    force: bool,
    diag: Option<&crate::diag::DiagClient>,
) -> Option<hangar_antigravity::usage::Outcome> {
    use hangar_antigravity::usage::Outcome;
    // Diário só quando a falha da conta muda: a mesma falha volta a cada minuto enquanto a tela pede.
    static LAST: ProblemLog = std::sync::LazyLock::new(Default::default);
    let program = crate::cli_probe::resolve_program("agy", env)?;
    let home = env.home.clone();
    let path = account.quota_path(&home);
    let process = match hangar_antigravity::env::cli_env(&account, &home, env.base.keys().cloned()) {
        Ok(process) => process,
        Err(error) => return Some(Outcome::Failed("agy_cli_home_failed", error.to_string())),
    };
    let outcome = tokio::task::spawn_blocking(move || hangar_antigravity::usage::refresh(&program, &account, &home, &process, force, now))
        .await
        .unwrap_or_else(|error| Outcome::Failed("agy_usage_task_failed", error.to_string()));
    let code = match &outcome { Outcome::Failed(code, _) => Some(*code), Outcome::Fresh => return Some(outcome), _ => None };
    let changed = problem_changed(&LAST, &path, code);
    if let (Outcome::Failed(code, detail), true) = (&outcome, changed) {
        tracing::warn!(code, %detail, "cota do Antigravity não lida pelo /usage");
        if let Some(diag) = diag {
            diag.report("rust.quota_sources_partial", "cotas:antigravity", code, "cota do Antigravity não lida pelo /usage");
        }
    }
    Some(outcome)
}

type ProblemLog = std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, &'static str>>>;

/// Guarda o último problema de cada arquivo de cota; `true` quando ele mudou.
fn problem_changed(log: &ProblemLog, path: &std::path::Path, code: Option<&'static str>) -> bool {
    let mut last = log.lock().unwrap_or_else(|p| p.into_inner());
    let before = match code { Some(code) => last.insert(path.to_owned(), code), None => last.remove(path) };
    before != code
}

pub fn reading(state: &str, windows: Vec<Value>, reason: Option<&str>) -> Value {
    json!({"estado":state,"janelas":windows,"motivo":reason,"ts":if state == "lida" {Some(now())} else {None},
        "idade_s":null,"reset_credits":null,"refresh_expires_at":null})
}

/// A conta Claude lida de maior `claude_row_priority` (a ativa no empate): mais folga por hora até o reset
/// semanal, e a Pro só sem outra abaixo do limite.
pub fn suggestion(rows: &[Value], now: f64) -> Option<Value> {
    rows.iter()
        .filter(|row| row["provedor"] == "claude" && row["estado"] == "lida")
        .filter_map(|row| {
            let windows = row["janelas"].as_array()?;
            let usage = hangar_quota_priority::general_usage(windows, now)?;
            let priority = hangar_quota_priority::claude_row_priority(row, now)?;
            Some((priority, row["ativa"] == true, 100.0 - usage, row))
        })
        .reduce(|best, next| {
            if (next.0, next.1) > (best.0, best.1) {
                next
            } else {
                best
            }
        })
        .map(|(_, active, headroom, row)| {
            json!({"id":row["id"],"label":row["label"],
            "path":row["id"].as_str().unwrap_or("").strip_prefix("claude:").unwrap_or(""),
            "ativa":active,"folga":headroom})
        })
}

/// O arquivo do cache de cota, também lido pela barra do Kimi.
pub fn cache_path(home: &std::path::Path, local_app_data: Option<&str>) -> PathBuf {
    if cfg!(windows) {
        local_app_data
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Local"))
            .join("hangar/cotas-cache.json")
    } else {
        home.join(".hangar/cotas-cache.json")
    }
}

/// Só o token vencido em disco estaciona a conta: 401/403 com ele no prazo pode ser passageiro e a
/// próxima leitura volta ao normal sozinha.
fn parks_until_login(reading: &Value, reason: &str, signature: &Value) -> bool {
    reason == "login-necessario" && reading["motivo"] == "token-expirado" && !signature.is_null()
}

impl AccountService {
    pub async fn invalidate_quota(&self, id: &str) -> std::io::Result<()> {
        let path = self.quota_path();
        let mut cache = self.quotas.cache.lock().await;
        let cache = cache.get_or_insert_with(|| cache::QuotaCache::load(&path));
        cache.remove(id);
        cache.save(&path)
    }

    pub fn quota_path(&self) -> PathBuf {
        cache_path(&self.env.home, self.env.base.get("LOCALAPPDATA").map(String::as_str))
    }

    /// A ponte só serve à renovação do token Claude: sem ela as outras fontes são lidas igual.
    pub async fn quotas(
        &self,
        bridge: Option<AccountsBridge>,
        force: bool,
        cached_only: bool,
    ) -> Result<Value, AccountError> {
        self.quotas_with(bridge, force, cached_only, None).await
    }

    /// `config` já lido por quem chama (a lista de credenciais lê os mesmos arquivos).
    pub async fn quotas_with(
        &self,
        bridge: Option<AccountsBridge>,
        force: bool,
        cached_only: bool,
        config: Option<Arc<other::Config>>,
    ) -> Result<Value, AccountError> {
        let service = self.clone();
        // O worker conserva as guardas e termina a publicação se o cliente desconectar.
        tokio::spawn(async move { service.quotas_owned(bridge, force, cached_only, config).await })
            .await
            .map_err(|_| AccountError::io())?
    }

    /// Cota com prazo: estourado, devolve o que o cache já tem (`true` no segundo campo) e a leitura
    /// de rede segue no worker, gravando o cache para a próxima. Leitura de outro pedido já em voo
    /// também responde do cache, mas não é atraso (`false`).
    pub async fn quotas_within(
        &self,
        bridge: Option<AccountsBridge>,
        force: bool,
        deadline: Duration,
        config: Option<Arc<other::Config>>,
    ) -> (Result<Value, AccountError>, bool) {
        // ponytail: leitura de rede já em voo e o pedido não é forçado → responde do cache em vez de
        // enfileirar outra (corrida curta entre o try_lock e o lock do worker: no pior caso uma leitura a mais).
        if !force && self.quotas.refresh.try_lock().is_err() {
            return (self.quotas_with(bridge, false, true, config).await, false);
        }
        match tokio::time::timeout(deadline, self.quotas_with(bridge.clone(), force, false, config.clone())).await {
            Ok(result) => (result, false),
            Err(_) => (self.quotas_with(bridge, false, true, config).await, true),
        }
    }

    /// Campos do diário do prazo estourado: as fontes ainda lendo, com quanto tempo cada uma, e o prazo.
    pub fn quotas_late_fields(&self, deadline: Duration) -> Value {
        let pending = self.quotas.in_flight.lock().unwrap_or_else(|p| p.into_inner()).iter()
            .map(|(id, at)| format!("{id} {} ms", at.elapsed().as_millis())).collect::<Vec<_>>();
        json!({"pendentes": if pending.is_empty() { "nenhuma fonte lendo (o atraso foi antes da rede)".to_owned() } else { pending.join(", ") },
            "prazo_ms": deadline.as_millis() as u64})
    }

    /// Conta ocupada (login, renovação, redefinição) é `sessao-viva`, que as telas calam; trava que
    /// não abre é leitura que falhou e vai ao diário.
    fn lock_refused(&self, error: crate::accounts::locks::LockError) -> Value {
        match error {
            crate::accounts::locks::LockError::Busy => reading("indisponivel", vec![], Some("sessao-viva")),
            crate::accounts::locks::LockError::Io(error) => {
                tracing::warn!(code = "quota_account_lock_failed", io_kind = ?error.kind(), "trava da conta não abriu; cota sem leitura");
                if let Some(diag) = self.quotas.diag.get() {
                    diag.report("rust.quota_sources_partial", "cotas", "quota_account_lock_failed",
                        "trava da conta não abriu; cota sem leitura");
                }
                reading("indisponivel", vec![], Some("erro-trava"))
            }
        }
    }

    /// Diário e log só quando o conjunto de problemas muda: a lista é relida a cada poll.
    fn report_config_problems(&self, problems: &[&'static str]) {
        let mut sorted = problems.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        {
            let mut last = self.quotas.reported.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if *last == sorted {
                return;
            }
            *last = sorted.clone();
        }
        for code in sorted {
            tracing::warn!(code, "configuração de fonte de cota fora do formato; as outras seguem");
            if let Some(diag) = self.quotas.diag.get() {
                diag.report("rust.quota_sources_partial", "cotas", code, "configuração de fonte de cota fora do formato; as outras seguem");
            }
        }
    }

    /// A cota do `agy` pela última leitura gravada, da statusline ou do `/usage` (`hangar_antigravity::quota`). Arquivo
    /// local, lido a cada pedido e fora do cache das cotas; sem leitura ainda, a conta fica sem cota.
    fn agy_quota(&self, account: &hangar_antigravity::Account) -> Option<Value> {
        // Diário só quando o problema da conta muda: a lista relê a cota a cada pedido.
        static LAST: ProblemLog = std::sync::LazyLock::new(Default::default);
        let path = account.quota_path(&self.env.home);
        let problem = |code: Option<&'static str>| {
            if !problem_changed(&LAST, &path, code) { return false; }
            if let (Some(code), Some(diag)) = (code, self.quotas.diag.get()) {
                diag.report("rust.quota_sources_partial", "cotas:antigravity", code, "cota do Antigravity gravada não lida");
            }
            code.is_some()
        };
        let saved = match hangar_antigravity::quota::read(&path) {
            Ok(saved) => saved?,
            Err(error) => {
                if problem(Some("agy_quota_unreadable")) {
                    tracing::warn!(code = "agy_quota_unreadable", file = %path.display(), ?error, "cota do Antigravity gravada não lida");
                }
                let reason = if matches!(error, hangar_antigravity::quota::ReadError::Format) { "formato-desconhecido" } else { "leitura-falhou" };
                return Some(reading("indisponivel", vec![], Some(reason)));
            }
        };
        let windows = hangar_antigravity::quota::windows(&saved, now());
        // Cota gravada sem nenhuma janela legível: o agy mudou o formato, não é cota cheia.
        if windows.is_empty() {
            if problem(Some("agy_quota_unparsed")) {
                tracing::warn!(code = "agy_quota_unparsed", file = %path.display(), "cota do Antigravity gravada sem janela legível");
            }
            return Some(reading("indisponivel", vec![], Some("formato-desconhecido")));
        }
        problem(None);
        let mut value = reading("lida", windows, None);
        value["ts"] = saved["seen"].clone();
        Some(value)
    }

    /// O `/usage` de cada conta do `agy` já usada, antes da leitura do Atualizar das telas (`force`); espera no
    /// máximo `AGY_WAIT`, e o que passar disso aparece no pedido seguinte.
    pub async fn refresh_agy_on_request(&self, force: bool) {
        self.refresh_agy_accounts(force, hangar_antigravity::paths::used_accounts(&self.env.home)).await;
    }

    pub async fn refresh_agy_accounts(&self, force: bool, accounts: Vec<hangar_antigravity::Account>) {
        let mut tasks = Vec::with_capacity(accounts.len());
        for account in accounts {
            let (env, diag) = (self.env.clone(), self.quotas.diag.get().cloned());
            tasks.push(tokio::spawn(async move { refresh_agy_quota(&env, account, force, diag.as_ref()).await; }));
        }
        let _ = tokio::time::timeout(AGY_WAIT, futures_util::future::join_all(tasks)).await;
    }

    async fn read_cliproxy_quota(&self, binding: &str) -> Value {
        const MANAGEMENT: &str = "cliproxy-management";
        const LIMITED: &str = "cliproxy-gerenciamento-http-429";
        let _guard = self.quotas.proxy_reads.lock().await;
        let blocked = {
            let cache = self.quotas.cache.lock().await;
            cache.as_ref().is_some_and(|c| !c.needs_refresh(MANAGEMENT, now(), true))
        };
        if blocked { return reading("indisponivel", vec![], Some("cliproxy-gerenciamento-espera")); }
        let value = codex::read_via_proxy(&self.env, binding).await;
        if value["motivo"] == LIMITED && let Some(cache) = self.quotas.cache.lock().await.as_mut() {
            cache.update(MANAGEMENT, value.clone(), now());
        }
        value
    }

    async fn quotas_owned(
        &self,
        bridge: Option<AccountsBridge>,
        force: bool,
        cached_only: bool,
        config: Option<Arc<other::Config>>,
    ) -> Result<Value, AccountError> {
        let _refresh = if cached_only {
            None
        } else {
            Some(self.quotas.refresh.lock().await)
        };
        let config = match config {
            Some(config) => config,
            None => {
                let env = self.env.clone();
                Arc::new(tokio::task::spawn_blocking(move || other::load(&env)).await.map_err(|_| AccountError::io())?)
            }
        };
        self.report_config_problems(&config.problems);
        let aliases = &config.aliases;
        let mut sources = vec![];
        // Catálogo que falha tira só a origem dele: as outras fontes seguem com cota.
        let catalog_failed = |code: &'static str, origin: &str| {
            tracing::warn!(code, origin, "catálogo de contas ilegível; a cota das outras fontes segue");
            if let Some(diag) = self.quotas.diag.get() {
                diag.report("rust.quota_sources_partial", &format!("cotas:{origin}"), code,
                    "catálogo de contas ilegível; a cota das outras fontes segue");
            }
        };
        let claude = self.claude_accounts().unwrap_or_else(|error| {
            catalog_failed(error.code, "claude");
            vec![]
        });
        let codex = self.visible_codex_accounts().unwrap_or_else(|error| {
            catalog_failed(error.code, "codex");
            vec![]
        });
        for (row, account) in claude {
            let path = row["path"].as_str().ok_or_else(AccountError::io)?;
            if !account.is_default
                && !crate::accounts::storage::real_file(
                    &account.home.join(crate::accounts::storage::CLAUDE_MARKER),
                )
            {
                continue;
            }
            sources.push((json!({"id":format!("claude:{path}"),"label":row["label"],"provedor":"claude","ativa":row["active"]}),Origin::Account(Provider::Claude, account)));
        }
        for account in codex {
            let path = crate::accounts::catalog::resolved(&account.home);
            sources.push((json!({"id":format!("codex:{}",path.to_string_lossy()),
                "label":if account.is_default {"Codex"} else {&account.id},"provedor":"codex","ativa":false}),Origin::Account(Provider::Codex,account)));
        }
        // Cada conta do `agy` tem o arquivo de cota dela; conta ainda não usada não tem o que ler.
        for agy in hangar_antigravity::paths::used_accounts(&self.env.home) {
            let dir = crate::accounts::catalog::resolved(&agy.gemini_dir(&self.env.home));
            sources.push((json!({"id":format!("antigravity:{}", dir.to_string_lossy()),"label":crate::accounts::antigravity::label(&agy),
                "provedor":"antigravity","ativa":false}), Origin::Antigravity(agy)));
        }
        match crate::engines::proxy::quota_bindings(&self.env) {
            Ok(bindings) => sources.extend(bindings.into_iter().map(|(binding, label)| (
                json!({"id":crate::engines::proxy::quota_id(&binding),"label":label,"provedor":"cliproxy","ativa":false}),
                Origin::CliProxy(binding),
            ))),
            Err(_) => catalog_failed("cliproxy_quota_accounts_unavailable", "cliproxy"),
        }
        let mut endpoints = vec![];
        for source in &config.sources {
            endpoints.push((source.id.clone(), source.reader.fingerprint(&self.quotas.endpoints)));
            sources.push((source.row(), Origin::Other(source.reader.clone())));
        }
        let signatures: std::collections::HashMap<String, Value> = sources
            .iter()
            .filter_map(|(row, origin)| {
                let Origin::Account(provider, account) = origin else { return None };
                let file = if *provider == Provider::Claude {
                    ".credentials.json"
                } else {
                    "auth.json"
                };
                let signature = std::fs::read(account.home.join(file)).ok().map(|bytes| {
                    json!(ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref())
                });
                Some((
                    row["id"].as_str()?.to_owned(),
                    signature.unwrap_or(Value::Null),
                ))
            })
            .collect();
        let selected: Vec<_> = {
            let mut held = self.quotas.cache.lock().await;
            let cache = held.get_or_insert_with(|| cache::QuotaCache::load(&self.quota_path()));
            for (id, signature) in &signatures {
                // Um logout ou troca de token não pode conservar a cota da identidade anterior.
                if cache.credential_changed(id, signature) {
                    cache.remove(id);
                }
                cache.set_credential(id, signature.clone());
            }
            for (id, endpoint) in &endpoints {
                cache.set_endpoint(id, endpoint);
            }
            let at = now();
            sources
                .iter()
                .filter(|(row, origin)| {
                    !cached_only
                        && !matches!(origin, Origin::Antigravity(_))
                        && row["id"]
                            .as_str()
                            .is_some_and(|id| cache.needs_refresh(id, at, force))
                })
                .cloned()
                .collect()
        };
        // A rede roda sem o cache trancado: a leitura só do cache não espera as outras fontes.
        let mut readings = vec![];
        // Clientes só quando há rede: a leitura só do cache roda a cada poll; montado a cada
        // leitura de rede (barato com `shared_tls`), vê o proxy atual do sistema (registro no Windows).
        if !selected.is_empty() {
            let client = external_client(Duration::from_secs(8))?;
            let other_client = other::client()?;
            let mut jobs = futures_util::stream::iter(selected)
                .map(|(source, origin)| {
                    let (client, other_client) = (client.clone(), other_client.clone());
                    let bridge = bridge.clone();
                    let service = self.clone();
                    async move {
                        let id = source["id"].as_str().unwrap_or("");
                        let flight = || service.quotas.in_flight.lock().unwrap_or_else(|p| p.into_inner());
                        flight().insert(id.to_owned(), std::time::Instant::now());
                        let (mut value, signature, login_needed, contact) = match origin {
                            Origin::Account(provider, account) => {
                                let (value, signature, login_needed) = service
                                    .read_quota(provider, &account, &client, bridge.as_ref())
                                    .await;
                                (value, signature, login_needed, None)
                            }
                            Origin::CliProxy(binding) => (service.read_cliproxy_quota(&binding).await, None, false, None),
                            // Fica fora da leitura de rede (filtro acima): a cota sai do arquivo, na saída.
                            Origin::Antigravity(_) => (reading("indisponivel", vec![], None), None, false, None),
                            Origin::Other(reader) => {
                                let (outcome, endpoint) = other::read_source(
                                    &other_client,
                                    &reader,
                                    &service.quotas.endpoints,
                                    &service.env,
                                    id,
                                    now(),
                                )
                                .await;
                                (outcome.value, None, false, Some((outcome.contact, outcome.code, reader.kind(), endpoint)))
                            }
                        };
                        for field in ["id", "label", "provedor", "ativa"] {
                            value[field] = source[field].clone();
                        }
                        flight().remove(id);
                        (id.to_owned(), value, signature, login_needed, contact)
                    }
                })
                .buffer_unordered(8);
            use futures_util::StreamExt;
            while let Some(reading) = jobs.next().await {
                readings.push((reading, now()));
            }
        }
        // Antes da trava: lê o disco, e as outras leituras esperariam.
        let pins = self.account_pins();
        let mut held = self.quotas.cache.lock().await;
        let cache = held.get_or_insert_with(|| cache::QuotaCache::load(&self.quota_path()));
        for ((id, value, signature, login_needed, contact), at) in readings {
            if value["motivo"] == "cliproxy-gerenciamento-espera" { continue; }
            if value["motivo"] == "credencial-alterada" {
                cache.remove(&id);
            }
            let renewed_endpoint = contact.as_ref().and_then(|(_, _, _, endpoint)| endpoint.as_deref());
            if let Some(endpoint) = renewed_endpoint {
                cache.set_endpoint(&id, endpoint);
            }
            cache.update(&id, value, at);
            if let Some(signature) = signature {
                cache.set_credential(&id, signature);
            }
            if login_needed {
                cache.mark_login_needed(&id);
            }
            let endpoint = renewed_endpoint.or_else(|| {
                endpoints.iter().find(|(other, _)| *other == id).map(|(_, endpoint)| endpoint.as_str())
            });
            if let Some(endpoint) = endpoint {
                cache.set_endpoint(&id, endpoint);
            }
            // Tipo de leitor e degrau da espera vão no campo de sessão: id e nome do motor ficam fora.
            let Some((contact, code, kind, _)) = contact else { continue };
            match contact {
                other::Contact::Answered => cache.clear_unreachable(&id),
                other::Contact::Refused => {
                    let attempt = cache.mark_unreachable(&id, at, force);
                    tracing::warn!(code = "quota_source_unreachable", kind, attempt, "fonte de cota recusou a conexão");
                    if let Some(diag) = self.quotas.diag.get() {
                        diag.report("rust.quota_source_unreachable", &format!("cotas:{kind}:tentativa-{attempt}"),
                            "quota_source_unreachable", "fonte de cota recusou a conexão; nova tentativa com espera crescente");
                    }
                    continue;
                }
                other::Contact::Silent => {}
            }
            if let Some(code) = code {
                tracing::warn!(code, kind, "leitura de cota sem número; a fonte segue na lista");
                if let Some(diag) = self.quotas.diag.get() {
                    diag.report("rust.quota_source_problem", &format!("cotas:{kind}"), code,
                        "leitura de cota sem número; a fonte segue na lista");
                }
            }
        }
        if !cached_only && cache.dirty() && cache.save(&self.quota_path()).is_err() {
            tracing::warn!(
                code = "quota_cache_write_failed",
                "cache de cotas não gravado"
            );
        }
        let mut output = vec![];
        let management_paused = !cache.needs_refresh("cliproxy-management", now(), true);
        for (source, origin) in sources {
            let id = source["id"].as_str().ok_or_else(AccountError::io)?;
            let cached = cache.get(id);
            let mut value = if management_paused && matches!(origin, Origin::CliProxy(_)) {
                let mut value = cached.unwrap_or_else(|| reading("indisponivel", vec![], None));
                value["motivo"] = json!("cliproxy-gerenciamento-http-429");
                value
            } else if let Origin::Antigravity(account) = &origin {
                let Some(value) = self.agy_quota(account) else { continue };
                value
            } else if let Some(value) = cached { value } else { continue };
            for field in ["id", "label", "provedor", "ativa"] {
                value[field] = source[field].clone();
            }
            if let Some(alias) = aliases.get(id).and_then(Value::as_str) {
                value["label"] = json!(alias);
            }
            value["idade_s"] = value["ts"]
                .as_f64()
                .map(|at| json!(now() - at))
                .unwrap_or(Value::Null);
            let oauth = match &origin {
                Origin::Account(Provider::Claude, account) => super::claude_refresh::oauth(&account.home),
                _ => Value::Null,
            };
            value["refresh_expires_at"] = oauth["refreshTokenExpiresAt"].as_f64().map_or(Value::Null, |ms| json!(ms / 1000.0));
            // Da credencial, fora do cache: o plano acompanha o login, e a escolha automática deixa a Pro por último.
            // No macOS a credencial mora no Keychain; o perfil gravado pelo Claude Code diz o plano.
            let plan = match &origin {
                Origin::Account(Provider::Claude, account) => oauth["subscriptionType"].as_str().map(str::to_owned)
                    .or_else(|| profile_plan(&account.home, account.is_default)),
                _ => None,
            };
            if let Some(plan) = plan {
                value["plano"] = json!(plan);
            }
            if !pins.is_empty() && let Some(pin) = pins.get(&crate::session_write::limit_switch::spent_key(id)) {
                value["pin"] = json!(pin);
            }
            output.push(value);
        }
        Ok(json!(output))
    }

    /// A posição de cada conta na ordem do dono (1 = primeira), pela chave de `spent_key`. Ordem ilegível não
    /// derruba a lista de contas: vale a escolha automática.
    pub(crate) fn account_pins(&self) -> std::collections::HashMap<String, u32> {
        static LAST: ProblemLog = std::sync::LazyLock::new(Default::default);
        let store = hangar_limit_switch::AccountOrderStore::for_home(&self.env.home);
        let loaded = store.load();
        // A lista é relida a cada poucos segundos: só a mudança do problema vai ao diário.
        let changed = problem_changed(&LAST, store.path(), loaded.is_err().then_some("account_order_unreadable"));
        match loaded {
            Ok(order) => order.positions().map(|(id, position)| (crate::session_write::limit_switch::spent_key(id), position)).collect(),
            Err(error) => {
                if changed {
                    tracing::warn!(code = "account_order_unreadable", error = &error as &dyn std::error::Error,
                        "ordem das contas ilegível; vale a escolha automática");
                    if let Some(diag) = self.quotas.diag.get() {
                        diag.report("rust.account_order", "contas", "account_order_unreadable", "ordem das contas ilegível; vale a escolha automática");
                    }
                }
                Default::default()
            }
        }
    }

    /// As contas desligadas da troca automática, pela chave de `spent_key`; `None` com a configuração ilegível.
    async fn switched_off_accounts(&self) -> Option<Vec<String>> {
        let home = self.env.home.clone();
        match tokio::task::spawn_blocking(move || hangar_limit_switch::Store::for_home(&home).load()).await {
            Ok(Ok(config)) => Some(config.disabled_accounts.iter().map(|id| crate::session_write::limit_switch::spent_key(id)).collect()),
            Ok(Err(error)) => {
                tracing::warn!(code = "suggestion_limit_switch_config_unreadable", error = &error as &dyn std::error::Error,
                    "configuração da troca automática ilegível; sem sugestão de conta");
                None
            }
            Err(error) => {
                tracing::warn!(code = "suggestion_limit_switch_config_unreadable", error = &error as &dyn std::error::Error,
                    "leitura da configuração da troca automática interrompida; sem sugestão de conta");
                None
            }
        }
    }

    /// Marca com `suggested` a linha (id em `id_field`) da conta que a abertura escolheria pela ordem do dono, para a
    /// tela de criar já mostrá-la. Só o cache de cota; sem conta posicionada nada muda.
    pub(crate) async fn mark_suggested(&self, provider: &str, id_field: &str, rows: &mut [Value]) {
        use crate::session_write::limit_switch::spent_key;
        let prefix = format!("{provider}:");
        if !self.account_pins().keys().any(|id| id.starts_with(&prefix)) { return; }
        let Some(off) = self.switched_off_accounts().await else { return };
        let quotas = match self.quotas(None, false, true).await {
            Ok(quotas) => quotas,
            Err(error) => {
                tracing::warn!(code = "suggestion_quota_read_failed", cause = error.code, "cota não lida; sem sugestão de conta");
                return;
            }
        };
        let quotas = quotas.as_array().map(Vec::as_slice).unwrap_or_default();
        // A cota gravada sobrevive ao login: a conta que a própria lista diz estar fora não é sugerida.
        let signed_out: Vec<String> = rows.iter().filter(|row| row["logado"] == false || (row["auth"].is_object() && row["auth"]["status"] != "connected"))
            .filter_map(|row| row[id_field].as_str().map(spent_key)).collect();
        let Some(first) = hangar_quota_priority::first_pinned(quotas, provider, now(), |id| {
            let id = spent_key(id);
            off.contains(&id) || signed_out.contains(&id)
        }).map(spent_key) else { return };
        for row in rows.iter_mut().filter(|row| row[id_field].as_str().is_some_and(|id| spent_key(id) == first)) {
            row["suggested"] = json!(true);
        }
    }

    /// Janelas da conta Claude de `config_dir` (vazio = a padrão) para a linha de status, sem as por
    /// modelo. Só o cache em disco e a API da Anthropic: nenhuma chamada ao Python. Token vencido sai
    /// sem janelas até o ciclo de renovação de fundo trocá-lo.
    pub async fn claude_windows(&self, config_dir: &str) -> Result<Vec<Value>, &'static str> {
        let wanted = if config_dir.is_empty() {
            None
        } else {
            Some(AccountKey::new(Provider::Claude, std::path::Path::new(config_dir)).map_err(|_| "quota_account")?)
        };
        let (path, account) = self
            .claude_accounts()
            .map_err(|_| "quota_catalog")?
            .into_iter()
            .filter(|(_, account)| {
                account.is_default
                    || crate::accounts::storage::real_file(
                        &account.home.join(crate::accounts::storage::CLAUDE_MARKER),
                    )
            })
            .find(|(_, account)| match &wanted {
                None => account.is_default,
                Some(key) => AccountKey::new(Provider::Claude, &account.home).ok().as_ref() == Some(key),
            })
            .and_then(|(row, account)| Some((row["path"].as_str()?.to_owned(), account)))
            .ok_or("quota_account")?;
        let id = format!("claude:{path}");
        let signature = std::fs::read(account.home.join(".credentials.json"))
            .ok()
            .map(|bytes| json!(ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref()))
            .unwrap_or(Value::Null);
        let stale = {
            let mut held = self.quotas.cache.lock().await;
            let cache = held.get_or_insert_with(|| cache::QuotaCache::load(&self.quota_path()));
            if cache.credential_changed(&id, &signature) {
                cache.remove(&id);
            }
            cache.set_credential(&id, signature);
            cache.needs_refresh(&id, now(), false)
        };
        // Com a listagem já lendo a rede, ela grava o cache: a linha usa o que já houver.
        if stale && let Ok(_refresh) = self.quotas.refresh.try_lock() {
            let client = external_client(Duration::from_secs(8)).map_err(|_| "quota_client")?;
            let (value, signature, _) = self.read_quota(Provider::Claude, &account, &client, None).await;
            let mut held = self.quotas.cache.lock().await;
            let cache = held.get_or_insert_with(|| cache::QuotaCache::load(&self.quota_path()));
            if value["motivo"] == "credencial-alterada" {
                cache.remove(&id);
            }
            cache.update(&id, value, now());
            if let Some(signature) = signature {
                cache.set_credential(&id, signature);
            }
            if cache.save(&self.quota_path()).is_err() {
                tracing::warn!(code = "quota_cache_write_failed", "cache de cotas não gravado");
            }
        }
        let held = self.quotas.cache.lock().await;
        let quota = held.as_ref().and_then(|cache| cache.get(&id)).unwrap_or(Value::Null);
        // Leitura que falhou vira código no log do ator, não linha calada sem janelas.
        match quota["estado"].as_str() {
            None | Some("lida") => {}
            Some("expirada") => return Err("quota_expired"),
            Some("sem_credencial") => return Err("quota_no_credential"),
            Some(_) => return Err("quota_unavailable"),
        }
        Ok(quota["janelas"]
            .as_array()
            .map(|windows| windows.iter().filter(|w| w["por_modelo"] != true).cloned().collect())
            .unwrap_or_default())
    }

    async fn read_quota(
        &self,
        provider: Provider,
        account: &Account,
        client: &reqwest::Client,
        bridge: Option<&AccountsBridge>,
    ) -> (Value, Option<Value>, bool) {
        let Ok(key) = AccountKey::new(provider, &account.home) else {
            return (
                reading("indisponivel", vec![], Some("credencial-ilegivel")),
                None,
                false,
            );
        };
        let mut guard = match self.locks.try_acquire(&key, GuardMode::Shared) {
            Ok(guard) => guard,
            Err(error) => return (self.lock_refused(error), None, false),
        };
        let valid = match provider {
            Provider::Claude => self.validate_claude(account, &key).is_ok(),
            Provider::Codex => {
                self.resolve(provider, &account.id)
                    .ok()
                    .and_then(|row| AccountKey::new(provider, &row.home).ok())
                    .as_ref()
                    == Some(&key)
            }
        };
        if !valid {
            return (
                reading("indisponivel", vec![], Some("credencial-ilegivel")),
                None,
                false,
            );
        }
        let signature = || {
            let filename = if provider == Provider::Claude {
                ".credentials.json"
            } else {
                "auth.json"
            };
            std::fs::read(account.home.join(filename))
                .ok()
                .map(|bytes| json!(ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref()))
                .unwrap_or(Value::Null)
        };
        let mut before = signature();
        let value = match provider {
            Provider::Claude => {
                let value = claude::read(client, &account.home, now()).await;
                // Só quem lê com a ponte renova a conta expirada.
                if value["estado"] == "expirada" && bridge.is_some() {
                    drop(guard);
                    if let Err(reason) = self
                        .refresh_claude(
                            account,
                            self.claude_windows.clone(),
                            self.quotas.runtime.get().cloned(),
                            true,
                        )
                        .await
                    {
                        let after = signature();
                        if before != after {
                            return (
                                reading("indisponivel", vec![], Some("credencial-alterada")),
                                None,
                                false,
                            );
                        }
                        let login_needed = parks_until_login(&value, reason, &after);
                        return (reading("expirada", vec![], Some(reason)), Some(after), login_needed);
                    }
                    guard = match self.locks.try_acquire(&key, GuardMode::Shared) {
                        Ok(guard) => guard,
                        Err(error) => return (self.lock_refused(error), None, false),
                    };
                    if self.validate_claude(account, &key).is_err() {
                        return (
                            reading("indisponivel", vec![], Some("credencial-ilegivel")),
                            None,
                            false,
                        );
                    }
                    before = signature();
                    claude::read(client, &account.home, now()).await
                } else {
                    value
                }
            }
            Provider::Codex => codex::read(self, client, account, now()).await,
        };
        let after = signature();
        drop(guard);
        if before != after {
            return (
                reading("indisponivel", vec![], Some("credencial-alterada")),
                None,
                false,
            );
        }
        (value, Some(after), false)
    }
}

/// Cliente para os serviços de fora (cotas, OAuth): respeita o proxy do ambiente, como o
/// `urllib` do Python fazia; quem só sai por proxy não pode perder cota nem login.
/// Montado por leitura de rede (com TLS compartilhado em `hangar_core::net`) para enxergar
/// mudanças de proxy do sistema no Windows/macOS sem reiniciar o servidor.
pub(crate) fn external_client(timeout: Duration) -> Result<reqwest::Client, AccountError> {
    crate::http_client()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|error| {
            tracing::warn!(code = "quota_client_build_failed", error = &error as &dyn std::error::Error, "cliente HTTP das cotas não montou");
            AccountError::io()
        })
}

/// O plano pelo `organizationRateLimitTier` do `.claude.json` da conta; a padrão sem
/// `CLAUDE_CONFIG_DIR` guarda o dela ao lado da pasta, em `~/.claude.json`. Só a pasta `~/.claude` lê esse
/// vizinho: numa padrão em outra pasta (`~/.claude-work`) ele pode ser de outra conta.
fn profile_plan(home: &std::path::Path, is_default: bool) -> Option<String> {
    let conventional = is_default && home.file_name().is_some_and(|name| name == ".claude");
    let beside = conventional.then(|| home.parent().map(|parent| parent.join(".claude.json"))).flatten();
    let tier = [Some(home.join(".claude.json")), beside].into_iter().flatten().find_map(|path| {
        let profile: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        profile["oauthAccount"]["organizationRateLimitTier"].as_str().map(str::to_owned)
    })?;
    match tier.as_str() {
        "default_claude_ai" => Some("pro".into()),
        tier if tier.contains("max") => Some("max".into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn external_reads_go_through_the_environment_proxy() {
        if std::env::var_os("QUOTA_PROXY_PROBE").is_none() {
            // Processo filho: o proxy vem só do ambiente dele, sem tocar no deste teste.
            let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = proxy.local_addr().unwrap();
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "accounts::quotas::tests::external_reads_go_through_the_environment_proxy"])
                .env("QUOTA_PROXY_PROBE", "1")
                .env("HTTPS_PROXY", format!("http://{address}"))
                .env_remove("NO_PROXY")
                .env_remove("no_proxy")
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            proxy.set_nonblocking(true).unwrap();
            let mut child = child;
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let stream = loop {
                match proxy.accept() {
                    Ok((stream, _)) => break Some(stream),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if child.try_wait().unwrap().is_some() || std::time::Instant::now() > deadline {
                            break None;
                        }
                        std::thread::yield_now();
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            let mut stream = stream.expect("a leitura externa não passou pelo proxy do ambiente");
            stream.set_nonblocking(false).unwrap();
            let mut first = [0u8; 64];
            let read = std::io::Read::read(&mut stream, &mut first).unwrap();
            drop(stream);
            let _ = child.kill();
            let _ = child.wait();
            assert!(
                String::from_utf8_lossy(&first[..read]).starts_with("CONNECT quota.invalid:443"),
                "{}",
                String::from_utf8_lossy(&first[..read])
            );
            return;
        }
        let client = external_client(Duration::from_secs(3)).unwrap();
        let _ = client.get("https://quota.invalid/").send().await;
    }
    /// Conta temporária com um motor de chave apontando para `base`, apelido incluído.
    fn service_with_engine(base: &str) -> (tempfile::TempDir, AccountService) {
        let temp = tempfile::tempdir().unwrap();
        let claude = temp.path().join(".claude");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::write(claude.join("engines.json"),
            json!({"test":{"base_url":base,"api_key":"k","model":"m"}}).to_string()).unwrap();
        std::fs::write(claude.join(".hangar-apelidos.json"), json!({"chave:test":"Chave"}).to_string()).unwrap();
        let mut env =
            crate::accounts::environment::AccountEnvironment::from_map(Default::default());
        env.home = temp.path().to_owned();
        env.claude_base = claude;
        env.codex_default = temp.path().join(".codex");
        (temp, AccountService::new(env))
    }

    fn bridge() -> AccountsBridge {
        AccountsBridge::new("synthetic".into())
    }

    fn row<'a>(rows: &'a Value, id: &str) -> Option<&'a Value> {
        rows.as_array().unwrap().iter().find(|v| v["id"] == id)
    }

    #[tokio::test]
    async fn concurrent_requests_share_one_writer_and_keep_other_provider() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let reads = Arc::new(AtomicUsize::new(0));
        let counter = reads.clone();
        let handler = move || {
            let counter = counter.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Json(json!({"limits":[{"window":{"duration":300},"detail":{"limit":"100","remaining":"75"}}]}))
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route("/v1/usages", axum::routing::get(handler));
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let (_temp, service) = service_with_engine(&format!("http://{address}/v1"));
        let (first, second) = tokio::join!(
            service.quotas(Some(bridge()), false, false),
            service.quotas(Some(bridge()), false, false)
        );
        for rows in [&first.unwrap(), &second.unwrap()] {
            let row = row(rows, "chave:test").unwrap();
            assert_eq!(row["label"], "Chave");
            assert_eq!(row["provedor"], "kimi");
            assert_eq!(row["janelas"][0]["pct"], 25.0);
            assert!(row["idade_s"].as_f64().is_some_and(|age| age >= 0.0));
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        let stored: Value = serde_json::from_slice(&std::fs::read(service.quota_path()).unwrap()).unwrap();
        assert_eq!(stored["chave:test"]["cota"]["id"], "chave:test");
        let restarted = AccountService::new(service.env.clone());
        let rows = restarted.quotas(Some(bridge()), false, false).await.unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(row(&rows, "chave:test").unwrap()["label"], "Chave");
        server.abort();
    }

    /// A cota do `agy` sai do arquivo que a statusline dele gravou, sem rodar o `agy`; a idade é a da última statusline.
    #[tokio::test]
    async fn agy_quota_comes_from_the_statusline_file() {
        let (temp, service) = service_with_engine("http://127.0.0.1:9/v1");
        let data = temp.path().join(".gemini/antigravity-cli");
        std::fs::create_dir_all(&data).unwrap();
        let id = format!("antigravity:{}", crate::accounts::catalog::resolved(&temp.path().join(".gemini")).to_string_lossy());
        let rows = service.quotas(None, false, true).await.unwrap();
        assert!(row(&rows, &id).is_none(), "sem statusline ainda, a conta fica sem cota");
        let seen = now() - 600.0;
        std::fs::write(data.join(hangar_antigravity::quota::FILE), json!({"seen": seen, "buckets": {
            "gemini-5h": {"remaining_fraction": 0.25, "reset_time": "2999-01-01T00:00:00Z"}}}).to_string()).unwrap();
        let rows = service.quotas(None, false, true).await.unwrap();
        let agy = row(&rows, &id).expect("cota da statusline");
        assert_eq!(agy["estado"], "lida");
        assert_eq!(agy["provedor"], "antigravity");
        assert_eq!(agy["janelas"][0]["rotulo"], "5h");
        assert_eq!(agy["janelas"][0]["pct"], 75.0);
        assert!(agy["idade_s"].as_f64().is_some_and(|age| (590.0..660.0).contains(&age)), "{agy}");
        // Arquivo corrompido não some da lista: sai indisponível.
        std::fs::write(data.join(hangar_antigravity::quota::FILE), "{ quebrado").unwrap();
        let rows = service.quotas(None, false, true).await.unwrap();
        assert_eq!(row(&rows, &id).unwrap()["motivo"], "formato-desconhecido");
        // Formato que o Hangar não entende não vira cota lida e vazia.
        std::fs::write(data.join(hangar_antigravity::quota::FILE), json!({"seen": now(), "buckets": {
            "gemini-5h": {"remaining_amount": 3}}}).to_string()).unwrap();
        let rows = service.quotas(None, false, true).await.unwrap();
        let agy = row(&rows, &id).unwrap();
        assert_eq!((agy["estado"].as_str(), agy["motivo"].as_str()), (Some("indisponivel"), Some("formato-desconhecido")));
    }

    #[tokio::test]
    async fn a_quota_row_carries_the_place_in_the_owner_order() {
        let (temp, service) = service_with_engine("http://127.0.0.1:9/v1");
        let data = temp.path().join(".gemini/antigravity-cli");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join(hangar_antigravity::quota::FILE), json!({"seen": now(), "buckets": {
            "gemini-5h": {"remaining_fraction": 0.25, "reset_time": "2999-01-01T00:00:00Z"}}}).to_string()).unwrap();
        let id = format!("antigravity:{}", crate::accounts::catalog::resolved(&temp.path().join(".gemini")).to_string_lossy());
        let store = hangar_limit_switch::AccountOrderStore::for_home(temp.path());
        store.set(hangar_limit_switch::Harness::Antigravity, vec!["antigravity:/outra".into(), id.clone()]).unwrap();
        let rows = service.quotas(None, false, true).await.unwrap();
        assert_eq!(row(&rows, &id).unwrap()["pin"], 2);
        let mut accounts = [json!({"credencial": id}), json!({"credencial": "antigravity:/outra"})];
        service.mark_suggested("antigravity", "credencial", &mut accounts).await;
        assert_eq!((&accounts[0]["suggested"], &accounts[1]["suggested"]), (&json!(true), &Value::Null));
        let mut signed_out = [json!({"credencial": id, "logado": false})];
        service.mark_suggested("antigravity", "credencial", &mut signed_out).await;
        assert_eq!(signed_out[0]["suggested"], Value::Null, "conta sem login não é sugerida");
        let mut unread = [json!({"credencial": id, "auth": {"status": "unavailable"}})];
        service.mark_suggested("antigravity", "credencial", &mut unread).await;
        assert_eq!(unread[0]["suggested"], Value::Null, "as telas só aceitam a sugerida com login confirmado");
        // Ordem ilegível não derruba a lista.
        std::fs::write(store.path(), "{ quebrado").unwrap();
        let rows = service.quotas(None, false, true).await.unwrap();
        assert_eq!(row(&rows, &id).unwrap()["pin"], Value::Null);
    }

    /// Catálogo de contas ilegível derruba só aquela origem: as chaves de API seguem com cota.
    #[tokio::test]
    async fn unreadable_account_catalog_keeps_the_other_sources() {
        let handler = || async { Json(json!({"usage":{"limit":"10","remaining":"5"}})) };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route("/v1/usages", axum::routing::get(handler));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (temp, service) = service_with_engine(&format!("http://{address}/v1"));
        let mut env = service.env.clone();
        // HOME que é arquivo: listar as pastas das contas falha com erro de E/S.
        env.home = temp.path().join("home-arquivo");
        std::fs::write(&env.home, "x").unwrap();
        env.codex_default = env.home.join(".codex");
        env.base.insert("CP_ENGINES_FILE".into(), temp.path().join(".claude/engines.json").to_string_lossy().into_owned());
        let service = AccountService::new(env);
        assert!(service.claude_accounts().is_err() || service.visible_codex_accounts().is_err(), "o caso precisa de um catálogo que falha");
        let rows = service.quotas(None, false, false).await.expect("a cota das outras fontes sai");
        assert_eq!(row(&rows, "chave:test").unwrap()["estado"], "lida");
        server.abort();
    }

    /// Pasta das travas que não abre não é conta ocupada: `sessao-viva` as telas calam de propósito.
    #[tokio::test]
    async fn unreadable_lock_folder_is_a_failed_read_not_a_busy_account() {
        let (temp, service) = service_with_engine("http://127.0.0.1:9/v1");
        let locks = temp.path().join(".hangar/account-locks");
        std::fs::create_dir_all(locks.parent().unwrap()).unwrap();
        std::fs::write(&locks, "não é pasta").unwrap();
        let rows = service.quotas(None, false, false).await.unwrap();
        let claude = rows.as_array().unwrap().iter().find(|row| row["provedor"] == "claude").expect("conta padrão");
        assert_eq!(claude["estado"], "indisponivel");
        assert_ne!(claude["motivo"], "sessao-viva", "{claude}");
    }

    /// Leitura em voo não é prazo estourado; a forçada espera a vez e só ela pode estourar.
    #[tokio::test]
    async fn in_flight_read_is_not_late_and_a_forced_one_still_waits() {
        let (_temp, service) = service_with_engine("http://127.0.0.1:9/v1");
        let config = Arc::new(other::Config::default());
        let held = service.quotas.refresh.lock().await;
        let started = std::time::Instant::now();
        let (rows, late) = service.quotas_within(None, false, Duration::from_secs(5), Some(config.clone())).await;
        assert!(rows.is_ok());
        assert!(!late, "em voo não conta como prazo");
        assert!(started.elapsed() < Duration::from_secs(1));
        let (_, late) = service.quotas_within(None, true, Duration::from_millis(100), Some(config)).await;
        assert!(late, "forçada espera o lock e estoura o prazo");
        drop(held);
    }

    #[tokio::test]
    async fn cached_read_does_not_wait_for_refresh_in_flight() {
        let (entered, mut in_flight) = tokio::sync::mpsc::unbounded_channel::<()>();
        let release = Arc::new(tokio::sync::Notify::new());
        let gate = release.clone();
        let handler = move || {
            let (entered, gate) = (entered.clone(), gate.clone());
            async move {
                entered.send(()).unwrap();
                gate.notified().await;
                Json(json!({"usage":{"limit":"10","remaining":"5"}}))
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route("/v1/usages", axum::routing::get(handler));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (_temp, service) = service_with_engine(&format!("http://{address}/v1"));
        let refreshing = tokio::spawn({
            let service = service.clone();
            async move { service.quotas(Some(bridge()), false, false).await }
        });
        in_flight.recv().await.unwrap();
        // Quem escolhe conta ao abrir sessão lê só o cache; a rede das outras fontes não é dele.
        let cached = tokio::time::timeout(Duration::from_secs(2), service.quotas(Some(bridge()), false, true))
            .await
            .expect("a leitura do cache esperou o refresh em voo");
        assert!(row(&cached.unwrap(), "chave:test").is_none(), "o cache ainda não tinha a leitura em voo");
        release.notify_one();
        assert!(row(&refreshing.await.unwrap().unwrap(), "chave:test").is_some());
        server.abort();
    }

    /// Fonte lenta não segura quem tem prazo: sai o cache, e a leitura em voo grava para a próxima.
    #[tokio::test]
    async fn slow_source_past_the_deadline_returns_the_cache_and_keeps_reading() {
        let release = Arc::new(tokio::sync::Notify::new());
        let gate = release.clone();
        let handler = move || {
            let gate = gate.clone();
            async move {
                gate.notified().await;
                Json(json!({"usage":{"limit":"10","remaining":"5"}}))
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route("/v1/usages", axum::routing::get(handler));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (_temp, service) = service_with_engine(&format!("http://{address}/v1"));
        let config = Arc::new(other::load(&service.env));
        let started = std::time::Instant::now();
        let (rows, late) = service.quotas_within(None, false, Duration::from_millis(300), Some(config)).await;
        assert!(late && started.elapsed() < Duration::from_secs(3));
        assert!(row(&rows.unwrap(), "chave:test").is_none(), "o cache ainda não tinha a leitura");
        release.notify_one();
        let mut stored = Value::Null;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if let Ok(bytes) = std::fs::read(service.quota_path()) {
                stored = serde_json::from_slice(&bytes).unwrap();
                break;
            }
        }
        assert_eq!(stored["chave:test"]["cota"]["estado"], "lida", "a leitura em voo terminou e gravou");
        server.abort();
    }

    #[tokio::test]
    async fn refused_source_waits_before_paying_the_connection_again() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let (_temp, service) = service_with_engine(&format!("http://{closed}"));
        let rows = service.quotas(Some(bridge()), false, false).await.unwrap();
        let first = row(&rows, "chave:test").unwrap();
        assert_eq!((&first["estado"], &first["motivo"]), (&json!("indisponivel"), &json!("sem-resposta")));
        let stored: Value = serde_json::from_slice(&std::fs::read(service.quota_path()).unwrap()).unwrap();
        let entry = &stored["chave:test"];
        assert_eq!(entry["unreachable_count"], 1);
        let wait = entry["unreachable_until"].as_f64().unwrap() - entry["gravado_em"].as_f64().unwrap();
        assert!((wait - 600.0).abs() < 1.0, "{wait}");
        assert!(entry.get("endpoint").is_none() && entry["endpoint_sha"].is_string(), "endereço só como hash");
        // Forçar fura a espera, mas não sobe degrau: a próxima automática segue em 10 min.
        service.quotas(Some(bridge()), true, false).await.unwrap();
        let stored: Value = serde_json::from_slice(&std::fs::read(service.quota_path()).unwrap()).unwrap();
        assert_eq!(stored["chave:test"]["unreachable_count"], 1);
    }
    #[test]
    fn suggestion_uses_tightest_window_and_prefers_active_on_tie() {
        let rows = vec![
            json!({"id":"claude:first","label":"first","provedor":"claude","estado":"lida","ativa":false,"janelas":[{"pct":10},{"pct":90}]}),
            json!({"id":"claude:second","label":"second","provedor":"claude","estado":"lida","ativa":true,"janelas":[{"pct":90}]}),
            json!({"id":"claude:unavailable","provedor":"claude","estado":"expirada","janelas":[{"pct":0}]}),
        ];
        let result = suggestion(&rows, 0.0).unwrap();
        assert_eq!(result["id"], "claude:second");
        assert_eq!(result["folga"], 10.0);
    }
    #[test]
    fn suggestion_ignores_a_model_window() {
        let rows = vec![
            json!({"id":"claude:general","provedor":"claude","estado":"lida","ativa":true,"janelas":[{"pct":60}]}),
            json!({"id":"claude:model","provedor":"claude","estado":"lida","ativa":false,"janelas":[{"pct":30},{"pct":99,"por_modelo":true}]}),
        ];
        let result = suggestion(&rows, 0.0).unwrap();
        assert_eq!(result["id"], "claude:model");
        assert_eq!(result["folga"], 70.0);
    }
    #[test]
    fn suggestion_prefers_the_week_that_resets_first() {
        let rows = vec![
            json!({"id":"claude:later","provedor":"claude","estado":"lida","ativa":true,
                "janelas":[{"rotulo":"5h","pct":5},{"rotulo":"7d","pct":40,"reset_ts":72.0 * 3600.0}]}),
            json!({"id":"claude:soon","provedor":"claude","estado":"lida","ativa":false,
                "janelas":[{"rotulo":"5h","pct":5},{"rotulo":"7d","pct":70,"reset_ts":9.0 * 3600.0}]}),
        ];
        let result = suggestion(&rows, 0.0).unwrap();
        assert_eq!(result["id"], "claude:soon");
        assert_eq!(result["folga"], 30.0);
    }
    #[test]
    fn suggestion_takes_the_pro_only_without_another_account_below_the_limit() {
        let pro = json!({"id":"claude:pro","provedor":"claude","estado":"lida","ativa":true,"plano":"pro",
            "janelas":[{"rotulo":"5h","pct":0},{"rotulo":"7d","pct":10,"reset_ts":2.0 * 3600.0}]});
        let max = |pct: u32| json!({"id":"claude:max","provedor":"claude","estado":"lida","ativa":false,"plano":"max",
            "janelas":[{"rotulo":"5h","pct":pct},{"rotulo":"7d","pct":80,"reset_ts":160.0 * 3600.0}]});
        assert_eq!(suggestion(&[pro.clone(), max(50)], 0.0).unwrap()["id"], "claude:max");
        assert_eq!(suggestion(&[pro.clone(), max(96)], 0.0).unwrap()["id"], "claude:pro");
        assert_eq!(suggestion(&[pro], 0.0).unwrap()["id"], "claude:pro");
    }
    #[test]
    fn suggestion_counts_a_renewed_window_as_empty_in_the_room_too() {
        let rows = vec![json!({"id":"claude:renewed","provedor":"claude","estado":"lida","ativa":true,
            "janelas":[{"rotulo":"5h","pct":100,"reset_ts":10.0},{"rotulo":"7d","pct":20}]})];
        assert_eq!(suggestion(&rows, 20.0).unwrap()["folga"], 80.0);
    }

    #[test]
    fn only_a_token_expired_on_disk_parks_the_account_until_login() {
        let signature = json!([1, 2, 3]);
        let expired = reading("expirada", vec![], Some("token-expirado"));
        let refused = reading("expirada", vec![], Some("login-necessario"));
        assert!(parks_until_login(&expired, "login-necessario", &signature));
        assert!(!parks_until_login(&refused, "login-necessario", &signature), "401/403 com token no prazo tenta de novo");
        assert!(!parks_until_login(&expired, "sessao-viva", &signature));
        assert!(!parks_until_login(&expired, "login-necessario", &Value::Null), "sem arquivo não há credencial para mudar");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn expired_claude_refresh_token_parks_until_credential_changes_or_forced() {
        let temp = tempfile::tempdir().unwrap();
        let account_home = temp.path().join(".claude-test");
        let bin = temp.path().join("bin");
        let cli_ran = temp.path().join("cli-ran");
        std::fs::create_dir_all(&account_home).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(account_home.join(crate::accounts::storage::CLAUDE_MARKER), "1").unwrap();
        let now_ms = now() * 1000.0;
        // Conta com token de acesso e refreshToken já vencidos em disco.
        std::fs::write(
            account_home.join(".credentials.json"),
            json!({"claudeAiOauth":{
                "accessToken":"expired-access",
                "refreshToken":"expired-refresh",
                "expiresAt": now_ms - 3600.0 * 1000.0,
                "refreshTokenExpiresAt": now_ms - 600.0 * 1000.0
            }})
            .to_string(),
        )
        .unwrap();
        let script = format!(
            "#!/bin/sh\necho ran >> '{}'\nprintf '%s' '{{\"claudeAiOauth\":{{\"accessToken\":\"\",\"refreshToken\":\"fresh-r\",\"expiresAt\":20000000000000}}}}' > \"$CLAUDE_CONFIG_DIR/.credentials.json\"\n",
            cli_ran.display()
        );
        crate::write_test_executable(&bin.join("claude"), script.as_bytes());
        let mut env = crate::accounts::environment::AccountEnvironment::from_map(Default::default());
        env.home = temp.path().to_owned();
        env.claude_base = temp.path().join(".claude");
        env.codex_default = temp.path().join(".codex");
        env.claude_fixed = format!("test:{}", account_home.display());
        env.base.insert("PATH".into(), bin.to_string_lossy().into_owned());
        env.terminal_fixture = Some(Arc::new(|| Ok(String::new())));
        let service = AccountService::new(env);
        let _ = service.quotas.runtime.set(Arc::new(
            crate::runtime::gateway::RuntimeRegistry::new("synthetic".into()),
        ));
        let id = format!(
            "claude:{}",
            crate::accounts::catalog::resolved(&account_home).to_string_lossy()
        );

        let rows = service.quotas(Some(bridge()), false, false).await.unwrap();
        let entry = row(&rows, &id).expect("conta Claude na resposta de cotas");
        assert_eq!((&entry["estado"], &entry["motivo"]), (&json!("expirada"), &json!("login-necessario")));
        assert!(!cli_ran.exists(), "refreshToken vencido nunca pode subir a CLI");

        // Mesmo muito depois do TTL e após restart (recarregando do disco), o poll automático
        // não volta a tentar renovar enquanto `.credentials.json` não mudar.
        let reloaded = cache::QuotaCache::load(&service.quota_path());
        assert!(
            !reloaded.needs_refresh(&id, now() + 3600.0, false),
            "conta com refreshToken vencido não pode voltar a disparar a cada TTL"
        );
        assert!(
            reloaded.needs_refresh(&id, now() + 10.0, true),
            "tentativa manual (force) continua funcionando na hora"
        );

        // Novo login em disco (refreshToken válido) libera imediatamente sem precisar de `force`.
        std::fs::write(
            account_home.join(".credentials.json"),
            json!({"claudeAiOauth":{
                "accessToken":"expired-after-relogin",
                "refreshToken":"valid-refresh",
                "expiresAt": now_ms - 60.0 * 1000.0,
                "refreshTokenExpiresAt": now_ms + 7.0 * 86_400.0 * 1000.0
            }})
            .to_string(),
        )
        .unwrap();
        let new_sig = json!(
            ring::digest::digest(
                &ring::digest::SHA256,
                &std::fs::read(account_home.join(".credentials.json")).unwrap()
            )
            .as_ref()
        );
        assert!(
            reloaded.credential_changed(&id, &new_sig),
            "mudança em .credentials.json precisa invalidar a entrada estacionada"
        );
        let _ = service.quotas(Some(bridge()), false, false).await.unwrap();
        assert!(
            cli_ran.exists(),
            "após novo login em disco, a renovação volta a rodar na hora"
        );
    }

    #[test]
    fn the_plan_comes_from_the_profile_when_the_credential_has_none() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join(".claude-pro");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(".claude.json"), r#"{"oauthAccount":{"organizationRateLimitTier":"default_claude_ai"}}"#).unwrap();
        assert_eq!(profile_plan(&home, false).as_deref(), Some("pro"));
        let default = temp.path().join(".claude");
        std::fs::create_dir_all(&default).unwrap();
        std::fs::write(temp.path().join(".claude.json"), r#"{"oauthAccount":{"organizationRateLimitTier":"default_claude_max_20x"}}"#).unwrap();
        assert_eq!(profile_plan(&default, true).as_deref(), Some("max"));
        assert_eq!(profile_plan(&default, false), None, "só a padrão lê o perfil ao lado da pasta");
        let work = temp.path().join(".claude-work");
        std::fs::create_dir_all(&work).unwrap();
        assert_eq!(profile_plan(&work, true), None, "a padrão fora de ~/.claude não herda o perfil vizinho");
    }

}
