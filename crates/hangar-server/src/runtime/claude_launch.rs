//! Comando e ambiente do `claude -p` que o Rust sobe no cano, a partir do spec da sessão e do sidecar
//! dela: port de `_argv` e `_launch_account_cano_owned` (`adapters/claude_headless/adapter.py`).
//! Montado a cada subida (abrir, religar, reabrir) com a configuração de agora: plugins, Jev, portão de
//! function hooks e a ponte do plugin nunca são copiados do processo que morre.
//! O ambiente é segredo: sai daqui só para o `process::spawn`, nunca para log nem disco.
use super::protocol::RuntimeError;
use crate::accounts::environment::AccountEnvironment;
use crate::session_open::claude::{EngineRoute, PluginBridge};
use crate::session_open::{Account, PermissionMode, SessionSpec};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// O comando e o ambiente da subida do Claude sem terminal.
#[derive(Debug)]
pub struct Launch { pub program: Vec<String>, pub env: BTreeMap<String, String> }

/// O que vem da máquina, além do spec e do sidecar.
pub struct Context<'a> {
    pub env: &'a AccountEnvironment,
    /// `runtime-config.json` da conta do servidor.
    pub runtime_config: &'a Value,
    /// `~/.hangar/plugin-dir`, o do Hangar primeiro; vazio = mods desligados.
    pub plugin_roots: &'a [String],
    pub bridge: Option<&'a PluginBridge>,
    /// A conta ChatGPT fixa do motor, resolvida agora.
    pub engine_route: Option<&'a EngineRoute>,
    /// O motor e o modelo aceitam Fast (`cliproxy.supports_fast`).
    pub fast: bool,
    /// As variáveis de tela (`display_env::for_launch`), as mesmas do pane com terminal.
    pub display: &'a [(String, String)],
}

/// `ad._SO_TERMINAL_PROTEGIDO`.
pub const READ_ONLY_MSG: &str = "sessão read-only só roda no terminal protegido; volte-a para o terminal";

pub(crate) const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// Do backend subido de dentro de um pane: dariam a esta o pane de outra. O resto que não passa é o
/// mesmo do terminal (`NOT_INHERITED` e `SERVER_SECRETS`).
const DROPPED: [&str; 2] = ["TMUX", "TMUX_PANE"];

fn refused(code: &str, message: &str) -> RuntimeError { RuntimeError::new(code, message) }

/// Falha que nenhuma nova tentativa resolve (motor, conta fixa, modo, Fast, só leitura, cano ausente):
/// a religação para na hora e mostra o motivo, sem gastar as esperas.
pub fn permanent(code: &str) -> bool { code.starts_with("launch_") || matches!(code, "headless_read_only" | "cano_ausente") }

fn text<'a>(meta: &'a Value, key: &str) -> Option<&'a str> { meta[key].as_str().filter(|v| !v.is_empty()) }

/// `transcript_path_de`: o `.jsonl` da conversa na conta da sessão, ou onde o `EnterWorktree` o pôs.
pub fn transcript(env: &AccountEnvironment, spec: &SessionSpec, sid: &str) -> PathBuf {
    let base = projects_base(env, spec);
    transcript_in(&base, &spec.cwd, sid)
}

/// Como `transcript`, mas sem consultar o cache negativo de `moved_transcript` (usado após
/// movimentação de conversa entre contas para não ler um miss gravado antes da cópia).
pub(crate) fn transcript_fresh(env: &AccountEnvironment, spec: &SessionSpec, sid: &str) -> PathBuf {
    let base = projects_base(env, spec);
    let file = format!("{sid}.jsonl");
    MOVED_MISS_CACHE.invalidate(&base, &file);
    let expected = base.join(hangar_workspace::worktrees::sanitize_cwd(&spec.cwd)).join(&file);
    if expected.exists() { return expected; }
    scan_moved_transcript(&base, &file).ok().flatten().unwrap_or(expected)
}

/// Remove eventual miss negativo cacheado para `(conta, sid)` — chamado após mover ou desfazer a
/// movimentação de um transcript entre contas.
pub(crate) fn invalidate_moved_miss_for(env: &AccountEnvironment, spec: &SessionSpec, sid: &str) {
    MOVED_MISS_CACHE.invalidate(&projects_base(env, spec), &format!("{sid}.jsonl"));
}

fn projects_base(env: &AccountEnvironment, spec: &SessionSpec) -> PathBuf {
    spec.account.config_dir().map_or_else(|| env.claude_base.join("projects"), |dir| Path::new(dir).join("projects"))
}

/// O `.jsonl` do sid na pasta do cwd ou, se lá não existe, em outra pasta de `projects`: o `--resume`
/// aberto noutro cwd (pasta da sessão apagada) segue gravando no arquivo onde achou a conversa. Fora da
/// pasta do cwd, com o sid em mais de uma pasta, vale a cópia gravada por último (a outra parou de receber
/// a conversa); no empate, o caminho decide, para toda chamada escolher o mesmo arquivo.
pub(crate) fn transcript_in(base: &Path, cwd: &str, sid: &str) -> PathBuf {
    let expected = base.join(hangar_workspace::worktrees::sanitize_cwd(cwd)).join(format!("{sid}.jsonl"));
    if expected.exists() { return expected; }
    moved_transcript(base, &format!("{sid}.jsonl")).ok().flatten().unwrap_or(expected)
}

/// Prazo curto de cache negativo para `moved_transcript`: evita varrer todos os diretórios de
/// `~/.claude/projects/` em chamadas repetidas durante criação, pré-aquecimento ou abertura de
/// sessão cujo `.jsonl` ainda não nasceu. Trocas de conta invalidam explicitamente a chave.
const MOVED_MISS_TTL: Duration = Duration::from_secs(5);
const MOVED_MISS_CAP: usize = 512;

#[derive(Clone, Copy)]
struct MissedScan {
    at: Duration,
    base_mtime: Option<SystemTime>,
}

struct MovedMissCache {
    entries: Mutex<HashMap<(PathBuf, String), MissedScan>>,
    cap: usize,
}

impl MovedMissCache {
    fn new(cap: usize) -> Self {
        Self { entries: Mutex::new(HashMap::new()), cap }
    }

    fn invalidate(&self, base: &Path, file: &str) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(base.to_path_buf(), file.to_owned()));
    }

    fn get_or_scan(
        &self,
        base: &Path,
        file: &str,
        now: Duration,
        ttl: Duration,
        base_mtime: Option<SystemTime>,
        scan: impl FnOnce() -> std::io::Result<Option<PathBuf>>,
    ) -> std::io::Result<Option<PathBuf>> {
        let key = (base.to_path_buf(), file.to_owned());
        {
            let map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(miss) = map.get(&key)
                && now.saturating_sub(miss.at) < ttl
                && miss.base_mtime == base_mtime
            {
                return Ok(None);
            }
        }
        let result = scan();
        match &result {
            Ok(None) => {
                let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
                if map.len() >= self.cap && !map.contains_key(&key) {
                    map.retain(|_, v| now.saturating_sub(v.at) < ttl);
                    if map.len() >= self.cap
                        && let Some(oldest) = map.iter().min_by_key(|(_, v)| v.at).map(|(k, _)| k.clone())
                    {
                        map.remove(&oldest);
                    }
                }
                map.insert(key, MissedScan { at: now, base_mtime });
            }
            // Achou arquivo ou houve erro de varredura parcial: nunca guarda como miss negativo.
            Ok(Some(_)) | Err(_) => {
                self.entries.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
            }
        }
        result
    }
}

static MOVED_MISS_EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
static MOVED_MISS_CACHE: LazyLock<MovedMissCache> = LazyLock::new(|| MovedMissCache::new(MOVED_MISS_CAP));

pub(crate) fn moved_transcript(base: &Path, file: &str) -> std::io::Result<Option<PathBuf>> {
    let base_mtime = std::fs::metadata(base).ok().and_then(|m| m.modified().ok());
    MOVED_MISS_CACHE.get_or_scan(base, file, MOVED_MISS_EPOCH.elapsed(), MOVED_MISS_TTL, base_mtime, || {
        scan_moved_transcript(base, file)
    })
}

fn scan_moved_transcript(base: &Path, file: &str) -> std::io::Result<Option<PathBuf>> {
    let mut newest = None;
    let mut incomplete = None;
    for entry in std::fs::read_dir(base)? {
        let candidate = (|| -> std::io::Result<_> {
            let path = entry?.path().join(file);
            let meta = path.metadata()?;
            if meta.is_file() { Ok(Some((meta.modified()?, path))) } else { Ok(None) }
        })();
        match candidate {
            Ok(found) => newest = newest.max(found),
            Err(error) if matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {},
            Err(error) => { incomplete.get_or_insert(error); },
        }
    }
    if let Some(error) = incomplete {
        if newest.is_none() { return Err(error); }
        if crate::warn_limit::allow(None, "claude_projects_partial") {
            tracing::warn!(kind=?error.kind(), "a busca de histórico foi parcial; usando a cópia legível mais recente");
        }
    }
    Ok(newest.map(|(_, path)| path))
}

/// `permissions.defaultMode` do `settings.json` da conta (a do servidor sem pasta própria), como a
/// abertura decide: ausente ou fora da lista é bypass, `default` é manual; ilegível recusa.
pub(crate) fn account_mode(env: &AccountEnvironment, config_dir: Option<&str>) -> Result<PermissionMode, RuntimeError> {
    let dir = config_dir.map_or_else(|| env.claude_base.clone(), PathBuf::from);
    let mode = match std::fs::read(dir.join("settings.json")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(refused("launch_permission_mode", "o settings.json da conta não pôde ser lido; o modo da sessão não foi decidido")),
        Ok(raw) => serde_json::from_slice::<Value>(&raw)
            .map_err(|_| refused("launch_permission_mode", "o settings.json da conta é ilegível; o modo da sessão não foi decidido"))?
            ["permissions"]["defaultMode"].as_str().map(str::to_owned),
    };
    Ok(match mode.as_deref() {
        Some("default") => PermissionMode::Manual,
        Some(mode) => PermissionMode::claude(mode).unwrap_or(PermissionMode::BypassPermissions),
        None => PermissionMode::BypassPermissions,
    })
}

/// `pensamento.ler()`: `showThinkingSummaries` do `settings.json` compartilhado (o `~/.claude` real).
fn thinking_summaries(home: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(home.join(".claude").join("settings.json")) else { return false };
    serde_json::from_str::<Value>(raw.trim()).ok().is_some_and(|data| crate::list::discover_other::truthy(&data["showThinkingSummaries"]))
}

/// O comando e o ambiente do `claude -p` desta subida. `meta` é o sidecar (conversa, escolhas de plugins
/// e skills preparadas, base fora do plano); o resto vem do spec.
pub fn plan(spec: &SessionSpec, meta: &Value, ctx: &Context) -> Result<Launch, RuntimeError> {
    // Sem terminal não há bwrap: o Claude subiria com o código gravável.
    if spec.read_only || meta["read_only"] == true { return Err(refused("headless_read_only", READ_ONLY_MSG)); }
    let sid = text(meta, "session_id").ok_or_else(|| refused("launch_meta", "sidecar sem `session_id`"))?;
    // Matriz, item 17: modo ausente é o `defaultMode` da conta; gravado e desconhecido não vira um
    // modo inventado.
    let mode = match spec.permission_mode.filter(|m| PermissionMode::CLAUDE.contains(m)) {
        Some(mode) => mode,
        None if meta["permission_mode"].is_null() => account_mode(ctx.env, spec.account.config_dir())?,
        None => return Err(refused("launch_permission_mode", "modo de permissão da sessão desconhecido; a sessão não foi aberta")),
    };
    let engine = match &spec.account { Account::Engine { name, context_window, .. } => Some((name, context_window)), _ => None };
    // A criação e a troca de velocidade já recusam Fast sem suporte. Aqui é acordar, restaurar ou reabrir uma sessão
    // que já existe: se o Fast saiu do motor depois, ela volta na velocidade normal em vez de não voltar.
    let tier = match spec.service_tier {
        Some(tier) if tier.is_fast() && !ctx.fast => {
            tracing::warn!(session = %spec.name, tier = tier.name(), "Fast indisponível agora; a sessão volta na velocidade normal");
            None
        }
        Some(tier) if ctx.fast || (tier == crate::session_open::ServiceTier::Default && matches!(spec.account, Account::Engine { binding: Some(_), .. })) => Some(tier),
        _ => None,
    };
    let resume = transcript(ctx.env, spec, sid).exists();
    // Bancada limpa: sem o `settings.json` do usuário (hooks dele e do Hangar), sem plugins, sem MCP e sem memória
    // automática; o `settings.json`, os hooks e as skills do projeto ficam. Sem memória: tudo do usuário menos a memória.
    let clean = spec.bench_env == Some(crate::session_open::BenchEnv::Clean);
    let memory_off = spec.bench_env.is_some_and(crate::session_open::BenchEnv::memory_off);
    let mut claude: Vec<String> = ["claude", "-p", "--output-format", "stream-json", "--input-format", "stream-json", "--verbose",
        "--include-partial-messages", "--permission-prompt-tool", "stdio", "--setting-sources", if clean { "project,local" } else { "user,project,local" },
        // O eco com o mesmo `uuid` é a prova de entrega (o prompt barrado por hook não ecoa).
        "--replay-user-messages",
        // Sem a flag só SessionStart e Setup chegam: hook lento ou com falha ficaria calado.
        "--include-hook-events"].map(str::to_owned).into();
    claude.extend([(if resume { "--resume" } else { "--session-id" }).to_owned(), sid.to_owned()]);
    let plugin_roots: &[String] = if clean { &[] } else { ctx.plugin_roots };
    for root in plugin_roots { claude.extend(["--plugin-dir".into(), root.clone()]); }
    if clean { claude.extend(["--strict-mcp-config".into(), "--mcp-config".into(), r#"{"mcpServers":{}}"#.into()]); }
    // Com `-p` a CLI ignora `showThinkingSummaries`; só a flag traz o texto do pensamento.
    if thinking_summaries(&ctx.env.home) { claude.extend(["--thinking-display".into(), "summarized".into()]); }
    // Base bypass rodando noutro modo (o plano): sem a flag a CLI recusa voltar ao bypass.
    if meta["previous_non_plan"] == "bypassPermissions" && mode != PermissionMode::BypassPermissions {
        claude.push("--allow-dangerously-skip-permissions".into());
    }
    if let Some(model) = spec.model.as_deref().filter(|m| !m.is_empty()) { claude.extend(["--model".into(), model.into()]); }
    // `ultracode` só existe no `/effort` em voo: a flag não o aceita.
    if let Some(effort) = spec.effort.as_deref().filter(|e| EFFORTS.contains(e)) { claude.extend(["--effort".into(), effort.into()]); }
    // O modo também no `--resume`: sem a flag a CLI volta ao `defaultMode` da conta.
    claude.extend(["--permission-mode".into(), mode.name().into()]);
    let settings = meta.get("claude_settings").filter(|s| !clean && s.as_object().is_some_and(|o| !o.is_empty()));
    // Com `-p` o Code Mode só vale vindo do `env` do `--settings`: no ambiente do processo a CLI o recusa.
    let mut flag = settings.map(crate::session_open::claude::settings_value);
    if spec.code_mode {
        let flag = flag.get_or_insert_with(|| Value::Object(Default::default()));
        flag["env"] = serde_json::json!({ crate::session_open::claude::CODE_MODE_ENV: "1" });
    }
    if let Some(flag) = flag { claude.extend(["--settings".into(), flag.to_string()]); }
    let mut program = Vec::new();
    if let Some((name, context_window)) = engine {
        program.extend(["hangar-engine".into(), "--exec".into(), name.clone()]);
        if let Some(route) = ctx.engine_route { route.append_args(&mut program); }
        if let Some(model) = spec.model.as_deref().filter(|m| !m.is_empty()) {
            program.extend(["--model".into(), model.into()]);
            if let Some(window) = context_window { program.extend(["--context".into(), window.to_string()]); }
        }
        if let Some(tier) = tier { program.extend(["--service-tier".into(), tier.name().into()]); }
        program.push("--".into());
    }
    program.extend(claude);

    let mut env = ctx.env.base.clone();
    // As do terminal também: servidor subido de dentro de uma sessão de motor daria o proxy dela a esta.
    use crate::session_open::terminal::{NOT_INHERITED, SERVER_SECRETS};
    for name in DROPPED.iter().chain(&SERVER_SECRETS).chain(&NOT_INHERITED) { env.remove(*name); }
    env.extend(ctx.display.iter().cloned());
    // A memória do Hangar injeta notas de conversas antigas pelos hooks (resumo na partida e lembrança a cada turno).
    // Ela recusa toda sessão da bancada: os hooks ligados só colheriam `memory_disabled`.
    let bench = spec.bench_env.is_some();
    let memory_beta = !bench && hangar_memory::settings::enabled(&ctx.env.home.join(".hangar"));
    env.extend(crate::session_open::claude::memory_pairs(memory_beta, |name| ctx.env.base.get(name).map(String::as_str)));
    if bench {
        use hangar_terminal_launch::{MEMORY_BETA_ENV, PREVIOUS_AUTO_MEMORY_ENV};
        env.remove(MEMORY_BETA_ENV);
        env.remove(PREVIOUS_AUTO_MEMORY_ENV);
    }
    // A memória do próprio Claude só sai no limpo e no sem memória.
    if memory_off {
        env.insert(hangar_terminal_launch::AUTO_MEMORY_ENV.into(), "1".into());
    }
    let key = &spec.key;
    env.insert("CP_SESSION_NAME".into(), spec.name.clone());
    env.insert("CP_PROVIDER".into(), "claude".into());
    env.insert("HANGAR_CLAUDE_SETTINGS".into(), settings.map(Value::to_string).unwrap_or_default());
    let hooks = crate::session_open::claude::function_hooks(ctx.runtime_config, &ctx.env.base);
    // A chave da sessão vai no token: é por ela que a ponte acha a sessão, também depois de renomear.
    if let Some(bridge) = ctx.bridge.filter(|_| hooks && !plugin_roots.is_empty()) {
        env.insert("HANGAR_PLUGIN_URL".into(), format!("http://127.0.0.1:{}/api/plugin", bridge.port));
        env.insert("HANGAR_PLUGIN_TOKEN".into(), crate::mods::bridge::mint_keyed(&bridge.secret, &spec.name, key));
    }
    env.insert("CP_SESSION_KEY".into(), key.clone());
    env.insert("HANGAR_CANO_KEY".into(), key.clone());
    env.insert("HANGAR_CANO_OWNER".into(), ctx.env.home.to_string_lossy().into_owned());
    // A conta padrão vai sem a variável, como no terminal: com ela o CLI lê `~/.claude/.claude.json`, sem o MCP `hangar`.
    let server = ctx.env.base.get("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()).map(String::as_str);
    env.remove("CLAUDE_CONFIG_DIR");
    if let Some(dir) = crate::session_open::terminal::config_dir_to_export(server, &ctx.env.home.join(".claude"), cfg!(windows), spec.account.config_dir()) {
        env.insert("CLAUDE_CONFIG_DIR".into(), dir);
    }
    if let Some(model) = &spec.subagent_model { env.insert("CLAUDE_CODE_SUBAGENT_MODEL".into(), model.clone()); }
    let proxy = ctx.bridge.and_then(|bridge| hangar_jev_aux_usage::ProxyAccess::new(bridge.port, &bridge.secret));
    env.extend(crate::session_open::claude::jev_pairs(spec.jev, ctx.runtime_config, proxy.as_ref()));
    if hooks { env.insert("CLAUDE_CODE_ENABLE_FUNCTION_HOOKS".into(), "1".into()); }
    // Ativa `system/session_state_changed` (idle/running) para fechamento autoritativo de turno no motor.
    env.insert("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS".into(), "1".into());
    Ok(Launch { program, env })
}

/// O sidecar da vida nova de um relançamento: a mesma conversa, o modo pedido e o modelo e o esforço
/// que a vida viva usava (o `/model` e o `/effort` dela); o resto é o que o sidecar guarda.
pub fn relaunch_meta(mut sidecar: Value, conversation: &str, mode: &str, model: &Value, effort: &Value) -> Value {
    sidecar["session_id"] = Value::from(conversation);
    sidecar["permission_mode"] = Value::from(mode);
    for (field, value) in [("model", model), ("effort", effort)] {
        if value.as_str().is_some_and(|v| !v.is_empty()) { sidecar[field] = value.clone(); }
    }
    sidecar
}

/// A janela do motor que a abertura não leu é relida a cada subida; lida, vai ao sidecar.
pub(crate) fn refresh_window(spec: &mut SessionSpec, facts: &dyn crate::session_open::OpenFacts, sidecar_dir: &Path, name: &str) {
    if !matches!(spec.account, Account::Engine { context_window_unknown: true, .. }) { return; }
    spec.refresh_engine_window(facts);
    let Account::Engine { context_window: Some(window), context_window_unknown: false, .. } = spec.account else { return };
    let patch = [("context_window".to_owned(), Value::from(window))].into_iter().collect();
    match super::codex_sidecar::update_if(sidecar_dir, name, &[("key", Value::from(spec.key.clone()))], &patch) {
        Ok(Some(_)) => {}
        Ok(None) => tracing::warn!(session = %name, "sidecar mudou de vida; a janela do motor não foi gravada"),
        Err(error) => tracing::warn!(session = %name, kind = ?error.kind(), "a janela do motor não foi gravada no sidecar"),
    }
}

/// A subida de agora da sessão `name` (o sidecar é `meta`): o spec vivo, a configuração do servidor, a
/// conta ChatGPT fixa do motor e o Fast, relidos aqui. Bloqueante: chamar fora do runtime.
pub fn prepare(env: &AccountEnvironment, bridge: Option<&PluginBridge>, meta: &Value, name: &str,
               runtime: tokio::runtime::Handle) -> Result<Launch, RuntimeError> {
    let mut spec = crate::session_open::record::claude_live(&env.home, meta, name)
        .map_err(|error| refused("launch_meta", &format!("registro da sessão ilegível: {error}")))?;
    let facts = crate::session_open::facts::LocalFacts::new(env.clone(), runtime);
    let sidecar_dir = env.home.join(".hangar").join("claude-headless");
    refresh_window(&mut spec, &facts, &sidecar_dir, name);
    persist_relaunch_tier(&mut spec, &facts, &sidecar_dir, name);
    plan_for(env, bridge, &spec, meta, &facts)
}

/// Variante de `prepare` usada em `claude_reopen::prepare_start_with`, antes de gravar o novo sidecar
/// no disco: aplica eventual `context_window` resolvido e `service_tier` degradado diretamente em
/// `meta` (que `start_claude` persiste em `codex_sidecar::put`), evitando `update_if` espúrio contra
/// um arquivo antigo ou inexistente.
pub(crate) fn prepare_for_reopen(
    env: &AccountEnvironment,
    bridge: Option<&PluginBridge>,
    meta: &mut Value,
    name: &str,
    runtime: tokio::runtime::Handle,
) -> Result<Launch, RuntimeError> {
    let mut spec = crate::session_open::record::claude_live(&env.home, meta, name)
        .map_err(|error| refused("launch_meta", &format!("registro da sessão ilegível: {error}")))?;
    let facts = crate::session_open::facts::LocalFacts::new(env.clone(), runtime);
    if matches!(spec.account, Account::Engine { context_window_unknown: true, .. }) {
        spec.refresh_engine_window(&facts);
        if let Account::Engine { context_window: Some(window), context_window_unknown: false, .. } = spec.account {
            meta["context_window"] = Value::from(window);
        }
    }
    let tier = crate::session_open::claude::relaunch_tier(&spec, &facts);
    if tier != spec.service_tier {
        spec.service_tier = tier;
        meta["service_tier"] = tier.map_or(Value::Null, |t| Value::from(t.name()));
    }
    plan_for(env, bridge, &spec, meta, &facts)
}

/// A velocidade que caiu na volta fica gravada: a tela e a próxima subida leem a de verdade, não a antiga.
pub(crate) fn persist_relaunch_tier(spec: &mut SessionSpec, facts: &dyn crate::session_open::OpenFacts, sidecar_dir: &Path, name: &str) {
    let tier = crate::session_open::claude::relaunch_tier(spec, facts);
    if tier == spec.service_tier { return; }
    spec.service_tier = tier;
    let value = tier.map_or(Value::Null, |tier| Value::from(tier.name()));
    let patch = [("service_tier".to_owned(), value)].into_iter().collect();
    match super::codex_sidecar::update_if(sidecar_dir, name, &[("key", Value::from(spec.key.clone()))], &patch) {
        Ok(Some(_)) => {}
        Ok(None) => tracing::warn!(session = %name, "sidecar mudou de vida; a velocidade efetiva não foi gravada"),
        Err(error) => tracing::warn!(session = %name, kind = ?error.kind(), "a velocidade efetiva não foi gravada no sidecar"),
    }
}

/// O comando de agora para um spec já decidido, sem sessão registrada: a subida da sessão (`prepare`) e
/// a reserva pré-aquecida, que ainda não tem sidecar nem registro. Bloqueante: chamar fora do runtime.
pub fn plan_for(env: &AccountEnvironment, bridge: Option<&PluginBridge>, spec: &SessionSpec, meta: &Value,
                facts: &dyn crate::session_open::OpenFacts) -> Result<Launch, RuntimeError> {
    let config = super::codex_launch::runtime_config(env);
    let roots = crate::session_open::claude::plugin_roots(&env.home);
    let route = match &spec.account {
        Account::Engine { name, account, binding, .. } => crate::session_open::facts::session_engine_route(
            &crate::accounts::AccountService::new(env.clone()), name, account.as_deref(), binding.as_deref())
            .map_err(|error| refused("launch_engine_account", &error.msg))?,
        _ => None,
    };
    let tier = crate::session_open::claude::relaunch_tier(spec, facts);
    let fast = tier.is_some();
    let degraded;
    let spec = if tier != spec.service_tier {
        let mut copy = spec.clone();
        copy.service_tier = tier;
        degraded = copy;
        &degraded
    } else { spec };
    let display = crate::display_env::for_launch(|name| env.base.get(name).filter(|v| !v.is_empty()).cloned());
    plan(spec, meta, &Context { env, runtime_config: &config, plugin_roots: &roots, bridge, engine_route: route.as_ref(), fast, display: &display })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// O cenário com os marcadores trocados pela raiz desta árvore.
    struct Case { root: PathBuf, repo: PathBuf, fixture: Value, sid: String, key: String }

    fn case(name: &str) -> Case {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
        let raw = crate::session_open::cases::named(name).to_string();
        let root = tempfile::tempdir().unwrap().keep();
        let (sid, key) = ("0c657c79-1745-406b-a97f-bbbf5402ff19".to_owned(), "ab".repeat(16));
        // A troca acontece dentro de strings JSON: a barra invertida do caminho no Windows vai escapada.
        let quoted = |path: &Path| path.to_string_lossy().replace('\\', "\\\\");
        let text = raw.replace("<ROOT>", &quoted(&root)).replace("<REPO>", &quoted(&repo))
            .replace("<uuid:1>", &sid).replace("<hex:2>", &key);
        Case { root, repo, fixture: serde_json::from_str(&text).unwrap(), sid, key }
    }

    impl Case {
        /// O ambiente do servidor.
        fn server_env(&self) -> BTreeMap<String, String> {
            let root = self.root.to_string_lossy();
            [("HOME", format!("{root}/home")), ("PATH", format!("{root}/bin:/usr/bin:/bin")), ("LANG", "C.UTF-8".into()),
             ("CP_AUTH_TOKEN", "hso-token".into()), ("XDG_RUNTIME_DIR", format!("{root}/run"))]
                .into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
        }
        fn launched(&self) -> &Value {
            self.fixture["result"]["subprocesses"].as_array().unwrap().iter().find(|s| !s["launch"].is_null()).unwrap()
        }
        /// O argv do `claude` (ou do `hangar-engine`) depois do `--` do cano, com o executável sem a pasta.
        fn expected_program(&self) -> Vec<String> {
            let argv: Vec<String> = serde_json::from_value(self.launched()["argv"].clone()).unwrap();
            let mut program: Vec<String> = argv.into_iter().skip_while(|a| a != "--").skip(1).collect();
            program[0] = Path::new(&program[0]).file_name().unwrap().to_string_lossy().into_owned();
            program
        }
        fn spec(&self) -> SessionSpec {
            let request = crate::session_open::SessionOpenRequest::parse(self.fixture["scenario"]["steps"][0]["json"].to_string().as_bytes()).unwrap();
            let sidecar = &self.fixture["result"]["records"][format!("{}/home/.hangar/claude-headless/s1.json", self.root.display())]["created"]["json"];
            let mut spec = crate::session_open::record::claude_from_meta(sidecar, "s1", 0.0).unwrap();
            spec.key = self.key.clone();
            spec.jev = request.jev.unwrap_or(false);
            spec
        }
        fn meta(&self) -> Value {
            self.fixture["result"]["records"][format!("{}/home/.hangar/claude-headless/s1.json", self.root.display())]["created"]["json"].clone()
        }
    }

    fn launch_of(case: &Case, runtime: &Value) -> Launch {
        let env = AccountEnvironment::from_map(case.server_env());
        // Na forma do cenário (`<REPO>/plugins/...`), com `/`.
        let roots = ["hangar", "github-actions"].map(|p| format!("{}/plugins/{p}", case.repo.display()));
        let bridge = PluginBridge { port: 8765, secret: "hso-token".into() };
        let ctx = Context { env: &env, runtime_config: runtime, plugin_roots: &roots, bridge: Some(&bridge), engine_route: None, fast: false, display: &[] };
        plan(&case.spec(), &case.meta(), &ctx).unwrap()
    }

    /// O ambiente esperado do processo: o do servidor mais o `set` do cenário.
    fn expected_env(case: &Case, launch: &Launch) -> BTreeMap<String, String> {
        let mut env = case.server_env();
        for (k, v) in case.launched()["env"]["set"].as_object().unwrap() { env.insert(k.clone(), v.as_str().unwrap().to_owned()); }
        // O token é um HMAC: o cenário só guarda a forma. A chave da sessão vem antes do ponto.
        let token = env.get_mut("HANGAR_PLUGIN_TOKEN").unwrap();
        let minted = &launch.env["HANGAR_PLUGIN_TOKEN"];
        assert!(minted.starts_with(&format!("{}.", case.key)) && minted.len() == 32 + 1 + 32, "token da ponte pela chave: {minted}");
        *token = minted.clone();
        // O bearer do dono nunca chega ao `claude`.
        env.remove("CP_AUTH_TOKEN");
        // Matriz, item 1: `CP_PROVIDER` em toda sessão.
        env.insert("CP_PROVIDER".into(), "claude".into());
        env.insert("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS".into(), "1".into());
        env
    }

    #[test]
    fn memory_beta_headless_preserves_the_user_setting_on_resume() {
        let case = case("create_claude_headless_then_launch");
        let mut server = case.server_env();
        let name = "CLAUDE_CODE_DISABLE_AUTO_MEMORY";
        server.insert(name.into(), "0".into());
        let env = AccountEnvironment::from_map(server);
        let ctx = Context { env: &env, runtime_config: &Value::Null, plugin_roots: &[], bridge: None, engine_route: None, fast: false, display: &[] };
        let spec = case.spec();
        let launch = || plan(&spec, &case.meta(), &ctx).unwrap();
        let hangar = env.home.join(".hangar");
        assert_eq!(launch().env.get(name).map(String::as_str), Some("0"));
        hangar_memory::settings::set(&hangar, true).unwrap();
        let first = launch();
        assert!(first.program.iter().any(|arg| arg == "--session-id"));
        assert_eq!(first.env[name], "1");
        assert_eq!(first.env["HANGAR_MEMORY_BETA"], "1");
        let path = transcript(&env, &spec, &case.sid);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{}").unwrap();
        let resumed = launch();
        assert!(resumed.program.iter().any(|arg| arg == "--resume"));
        assert_eq!(resumed.env[name], "1");
        hangar_memory::settings::set(&hangar, false).unwrap();
        let off = launch();
        assert_eq!(off.env[name], "0");
        assert!(!off.env.contains_key("HANGAR_MEMORY_BETA"));
    }

    /// A memória do Hangar recusa toda sessão da bancada: nenhuma sobe com os hooks dela. A memória do próprio
    /// Claude só sai no limpo e no sem memória.
    #[test]
    fn bench_sessions_launch_without_the_hangar_memory_hooks() {
        let case = case("create_claude_headless_then_launch");
        let mut server = case.server_env();
        let name = "CLAUDE_CODE_DISABLE_AUTO_MEMORY";
        server.insert(name.into(), "0".into());
        let env = AccountEnvironment::from_map(server);
        hangar_memory::settings::set(&env.home.join(".hangar"), true).unwrap();
        let ctx = Context { env: &env, runtime_config: &Value::Null, plugin_roots: &[], bridge: None, engine_route: None, fast: false, display: &[] };
        let launch = |bench| {
            let mut spec = case.spec();
            spec.bench_env = Some(bench);
            plan(&spec, &case.meta(), &ctx).unwrap()
        };
        let user = launch(crate::session_open::BenchEnv::User);
        assert!(!user.env.contains_key("HANGAR_MEMORY_BETA"));
        assert_eq!(user.env[name], "0", "a memória do Claude segue a escolha do usuário");
        let off = launch(crate::session_open::BenchEnv::UserNoMemory);
        assert!(!off.env.contains_key("HANGAR_MEMORY_BETA"));
        assert_eq!(off.env[name], "1");
    }

    #[test]
    fn plan_matches_the_launch_of_a_new_conversation() {
        let case = case("create_claude_headless_then_launch");
        let launch = launch_of(&case, &json!({"jev_api_key": "tsk-fake"}));
        assert_eq!(launch.program, case.expected_program());
        assert_eq!(launch.env, expected_env(&case, &launch));
    }

    #[test]
    fn plan_matches_the_launch_with_engine_and_with_customizations() {
        for name in ["create_claude_headless_engine_then_launch", "create_claude_headless_customizations_then_launch"] {
            let case = case(name);
            let launch = launch_of(&case, &json!({}));
            assert_eq!(launch.program, case.expected_program(), "{name}");
            assert_eq!(launch.env, expected_env(&case, &launch), "{name}");
        }
    }

    /// A conta padrão (`~/.claude`) sobe sem `CLAUDE_CONFIG_DIR`: com a variável o CLI lê
    /// `~/.claude/.claude.json`, que não tem o MCP `hangar`. A variável do servidor continua valendo.
    #[test]
    fn default_account_launches_without_config_dir_like_the_terminal() {
        let case = case("create_claude_headless_then_launch");
        let roots: [String; 0] = [];
        let launch = |server: &BTreeMap<String, String>, config_dir: &str| {
            let env = AccountEnvironment::from_map(server.clone());
            let ctx = Context { env: &env, runtime_config: &json!({}), plugin_roots: &roots, bridge: None, engine_route: None, fast: false, display: &[] };
            let mut spec = case.spec();
            spec.account = Account::Claude { config_dir: config_dir.to_owned() };
            plan(&spec, &case.meta(), &ctx).unwrap().env.get("CLAUDE_CONFIG_DIR").cloned()
        };
        let home = format!("{}/home", case.root.display());
        let mut server = case.server_env();
        assert_eq!(launch(&server, &format!("{home}/.claude")), None);
        assert_eq!(launch(&server, &format!("{home}/.claude/")), None, "a mesma pasta com barra no fim");
        server.insert("CLAUDE_CONFIG_DIR".into(), String::new());
        assert_eq!(launch(&server, &format!("{home}/.claude")), None, "vazia no servidor não chega ao CLI");
        server.remove("CLAUDE_CONFIG_DIR");
        assert_eq!(launch(&server, &format!("{home}/.claude-b")).as_deref(), Some(format!("{home}/.claude-b").as_str()));
        server.insert("CLAUDE_CONFIG_DIR".into(), format!("{home}/outra"));
        assert_eq!(launch(&server, &format!("{home}/.claude")).as_deref(), Some(format!("{home}/.claude").as_str()),
            "servidor com a variável: omitir herdaria a dele");
    }

    /// O ambiente segue o do pane com terminal: nada do motor do servidor chega à sessão, e as variáveis
    /// de tela achadas entram.
    #[test]
    fn launch_drops_what_the_terminal_drops_and_takes_the_display() {
        let case = case("create_claude_headless_then_launch");
        let mut server = case.server_env();
        for (key, value) in [("ANTHROPIC_BASE_URL", "http://proxy"), ("ANTHROPIC_AUTH_TOKEN", "segredo"), ("CP_ENGINE", "kimi")] {
            server.insert(key.into(), value.into());
        }
        let env = AccountEnvironment::from_map(server);
        let display = [("WAYLAND_DISPLAY".to_owned(), "wayland-1".to_owned())];
        let ctx = Context { env: &env, runtime_config: &json!({}), plugin_roots: &[], bridge: None, engine_route: None, fast: false, display: &display };
        let launch = plan(&case.spec(), &case.meta(), &ctx).unwrap();
        for key in ["ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN", "CP_ENGINE"] { assert!(!launch.env.contains_key(key), "{key}"); }
        assert_eq!(launch.env.get("WAYLAND_DISPLAY").map(String::as_str), Some("wayland-1"));
    }

    /// Com `-p` o Claude Code só liga o Code Mode pela variável dentro do `env` do `--settings`; no ambiente
    /// do processo ela é recusada (`not_passed`). Os ajustes que a sessão já leva continuam no mesmo `--settings`.
    #[test]
    fn code_mode_goes_in_the_settings_env_of_the_headless_launch() {
        let case = case("create_claude_headless_then_launch");
        let roots: [String; 0] = [];
        let env = AccountEnvironment::from_map(case.server_env());
        let ctx = Context { env: &env, runtime_config: &json!({}), plugin_roots: &roots, bridge: None, engine_route: None, fast: false, display: &[] };
        let settings_of = |code_mode: bool, meta: &Value| {
            let mut spec = case.spec();
            spec.code_mode = code_mode;
            let program = plan(&spec, meta, &ctx).unwrap().program;
            program.iter().position(|a| a == "--settings").map(|at| serde_json::from_str::<Value>(&program[at + 1]).unwrap())
        };
        let mut bare = case.meta();
        bare.as_object_mut().unwrap().remove("claude_settings");
        assert_eq!(settings_of(true, &bare), Some(json!({"env": {"CLAUDE_CODE_EXPERIMENTAL_CODE_MODE": "1"}})));
        assert_eq!(settings_of(false, &bare), None, "sem Code Mode, nada de --settings");
        let mut with_settings = case.meta();
        with_settings["claude_settings"] = json!({"enabledPlugins": {"x@local": false}});
        assert_eq!(settings_of(true, &with_settings),
            Some(json!({"enabledPlugins": {"x@local": false}, "env": {"CLAUDE_CODE_EXPERIMENTAL_CODE_MODE": "1"}})));
        assert_eq!(settings_of(false, &with_settings), Some(json!({"enabledPlugins": {"x@local": false}})));
    }

    #[test]
    fn existing_transcript_resumes_and_keeps_the_mode() {
        let case = case("create_claude_headless_then_launch");
        let projects = case.root.join("home/.claude-b/projects").join(hangar_workspace::worktrees::sanitize_cwd(&format!("{}/work/proj", case.root.display())));
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::write(projects.join(format!("{}.jsonl", case.sid)), "{}\n").unwrap();
        let program = launch_of(&case, &json!({})).program;
        let at = program.iter().position(|a| a == "--resume").expect("--resume com o transcript no disco");
        assert_eq!(program[at + 1], case.sid);
        assert!(!program.contains(&"--session-id".to_owned()));
        assert!(program.windows(2).any(|w| w == ["--permission-mode", "plan"]), "o modo também no --resume");
    }

    /// Relançar (queda, bypass, cura) parte do spec com a configuração de agora: o plugin e o portão de
    /// hooks entram mesmo que a vida que morre não os tivesse, e o modo pedido vai explícito.
    #[test]
    fn relaunch_uses_the_spec_with_the_requested_mode_and_the_live_choices() {
        let case = case("create_claude_headless_then_launch");
        let meta = relaunch_meta(case.meta(), &case.sid, "bypassPermissions", &json!("sonnet"), &json!(null));
        assert_eq!((meta["permission_mode"].as_str(), meta["model"].as_str(), meta["effort"].as_str()),
            (Some("bypassPermissions"), Some("sonnet"), Some("xhigh")), "o esforço sem valor vivo fica o do sidecar");
        let env = AccountEnvironment::from_map(case.server_env());
        let roots = [case.repo.join("plugins/hangar").to_string_lossy().into_owned()];
        let bridge = PluginBridge { port: 8765, secret: "hso-token".into() };
        let ctx = Context { env: &env, runtime_config: &json!({}), plugin_roots: &roots, bridge: Some(&bridge), engine_route: None, fast: false, display: &[] };
        let spec = crate::session_open::record::claude_live(&case.root.join("home"), &meta, "s1").unwrap();
        let launch = plan(&spec, &meta, &ctx).unwrap();
        assert!(launch.program.windows(2).any(|w| w == ["--permission-mode", "bypassPermissions"]));
        assert!(launch.program.windows(2).any(|w| w == ["--model", "sonnet"]));
        assert!(launch.program.contains(&"--plugin-dir".to_owned()) && launch.env.contains_key("HANGAR_PLUGIN_TOKEN"));
        assert!(!launch.program.contains(&"--allow-dangerously-skip-permissions".to_owned()), "em bypass a flag de volta não entra");
    }

    /// A vida nova nunca sai de uma ficha montada às pressas; do spec gravado vêm a janela do
    /// motor, a base fora do plano e o só leitura (que segue recusado sem terminal).
    #[test]
    fn relaunch_from_the_spec_keeps_engine_window_base_mode_and_read_only() {
        let case = case("create_claude_headless_engine_then_launch");
        let mut meta = case.meta();
        meta["context_window"] = json!(262144);
        meta["previous_non_plan"] = json!("bypassPermissions");
        let meta = relaunch_meta(meta, &case.sid, "plan", &json!(null), &json!(null));
        let env = AccountEnvironment::from_map(case.server_env());
        let ctx = Context { env: &env, runtime_config: &json!({}), plugin_roots: &[], bridge: None, engine_route: None, fast: false, display: &[] };
        let spec = crate::session_open::record::claude_live(&case.root.join("home"), &meta, "s1").unwrap();
        let program = plan(&spec, &meta, &ctx).unwrap().program;
        let engine: Vec<&str> = program.iter().take_while(|a| *a != "--").map(String::as_str).collect();
        assert_eq!(engine, ["hangar-engine", "--exec", "kimi", "--model", "k3-256k", "--context", "262144"]);
        assert!(program.contains(&"--allow-dangerously-skip-permissions".to_owned()), "base bypass no plano volta ao bypass");
        let mut read_only = meta.clone();
        read_only["read_only"] = json!(true);
        let spec = crate::session_open::record::claude_live(&case.root.join("home"), &read_only, "s1").unwrap();
        assert_eq!(plan(&spec, &read_only, &ctx).unwrap_err().code, "headless_read_only");
    }

    #[test]
    fn permanent_launch_failures_are_told_apart_from_passing_ones() {
        let case = case("create_claude_headless_then_launch");
        let env = AccountEnvironment::from_map(case.server_env());
        let ctx = Context { env: &env, runtime_config: &json!({}), plugin_roots: &[], bridge: None, engine_route: None, fast: false, display: &[] };
        let mut spec = case.spec();
        spec.permission_mode = None;
        assert!(permanent(&plan(&spec, &case.meta(), &ctx).unwrap_err().code));
        for passing in ["cano_nao_escutou", "cano_nao_subiu", "relaunch_initialize", "lifecycle_busy"] { assert!(!permanent(passing), "{passing}"); }
    }

    /// Matriz, item 17: sidecar sem modo (o do Python antigo) sobe no `defaultMode` da conta, explícito;
    /// modo gravado que o Hangar não conhece é recusado.
    #[test]
    fn absent_mode_uses_the_account_default_and_unknown_is_refused() {
        let case = case("create_claude_headless_then_launch");
        let env = AccountEnvironment::from_map(case.server_env());
        let ctx = Context { env: &env, runtime_config: &json!({}), plugin_roots: &[], bridge: None, engine_route: None, fast: false, display: &[] };
        let mut meta = case.meta();
        meta.as_object_mut().unwrap().remove("permission_mode");
        let mode_of = |meta: &Value| {
            let spec = crate::session_open::record::claude_live(&case.root.join("home"), meta, "s1").unwrap();
            plan(&spec, meta, &ctx).map(|l| l.program.windows(2).find(|w| w[0] == "--permission-mode").map(|w| w[1].clone()))
        };
        assert_eq!(mode_of(&meta).unwrap().as_deref(), Some("bypassPermissions"), "conta sem defaultMode");
        let settings = case.root.join("home/.claude-b/settings.json");
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(&settings, r#"{"permissions":{"defaultMode":"acceptEdits"}}"#).unwrap();
        assert_eq!(mode_of(&meta).unwrap().as_deref(), Some("acceptEdits"));
        meta["permission_mode"] = json!("Tudo");
        assert_eq!(mode_of(&meta).unwrap_err().code, "launch_permission_mode");
    }

    #[test]
    fn unknown_mode_and_read_only_are_refused_and_fast_without_support_falls_back() {
        let case = case("create_claude_headless_then_launch");
        let env = AccountEnvironment::from_map(case.server_env());
        let ctx = Context { env: &env, runtime_config: &json!({}), plugin_roots: &[], bridge: None, engine_route: None, fast: false, display: &[] };
        let mut spec = case.spec();
        spec.permission_mode = None;
        assert_eq!(plan(&spec, &case.meta(), &ctx).unwrap_err().code, "launch_permission_mode");
        let mut spec = case.spec();
        spec.read_only = true;
        assert_eq!(plan(&spec, &case.meta(), &ctx).unwrap_err().code, "headless_read_only");
        let mut spec = case.spec();
        // Sessão que já existe e perdeu o Fast volta na velocidade normal, sem `--service-tier`.
        spec.service_tier = Some(crate::session_open::ServiceTier::Priority);
        assert!(!plan(&spec, &case.meta(), &ctx).unwrap().program.contains(&"--service-tier".to_owned()), "Fast sem suporte cai no normal");
        spec.service_tier = Some(crate::session_open::ServiceTier::Default);
        assert!(!plan(&spec, &case.meta(), &ctx).unwrap().program.contains(&"--service-tier".to_owned()), "default sem Fast é ignorado");
    }

    #[test]
    fn resume_from_another_cwd_finds_the_conversation_in_its_original_folder() {
        let dir = tempfile::tempdir().unwrap();
        let sid = "ef455c07-c342-40ca-8308-76d368f0db04";
        let original = dir.path().join("-old-worktree").join(format!("{sid}.jsonl"));
        std::fs::create_dir_all(original.parent().unwrap()).unwrap();
        std::fs::write(&original, "").unwrap();
        assert_eq!(transcript_in(dir.path(), "/home/user", sid), original);
        let stale = dir.path().join("-older-worktree").join(format!("{sid}.jsonl"));
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::fs::write(&stale, "").unwrap();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_086_400);
        let day_ago = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        std::fs::File::options().write(true).open(&original).unwrap().set_modified(at).unwrap();
        std::fs::File::options().write(true).open(&stale).unwrap().set_modified(day_ago).unwrap();
        assert_eq!(transcript_in(dir.path(), "/home/user", sid), original, "a cópia parada perde para a gravada por último");
        let tied = dir.path().join("-p-worktree").join(format!("{sid}.jsonl"));
        std::fs::create_dir_all(tied.parent().unwrap()).unwrap();
        std::fs::write(&tied, "").unwrap();
        for path in [&original, &tied] { std::fs::File::options().write(true).open(path).unwrap().set_modified(at).unwrap(); }
        assert_eq!(transcript_in(dir.path(), "/home/user", sid), tied, "no empate o caminho decide");
        let fresh = "00000000-0000-0000-0000-000000000000";
        assert_eq!(transcript_in(dir.path(), "/home/user", fresh), dir.path().join("-home-user").join(format!("{fresh}.jsonl")));
    }

    #[test]
    fn moved_transcript_miss_cache_skips_repeated_scans_and_invalidates_on_change() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache = MovedMissCache::new(2);
        let base = Path::new("/tmp/fake-projects");
        let t0 = Duration::from_secs(100);
        let ttl = Duration::from_secs(15);
        let m1 = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(100));
        let m2 = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(200));
        let scans = AtomicUsize::new(0);

        // 1) Miss limpo fica em cache dentro do TTL com mesmo mtime da pasta base.
        assert_eq!(cache.get_or_scan(base, "a.jsonl", t0, ttl, m1, || { scans.fetch_add(1, Ordering::Relaxed); Ok(None) }).unwrap(), None);
        assert_eq!(cache.get_or_scan(base, "a.jsonl", t0 + Duration::from_secs(5), ttl, m1, || { scans.fetch_add(1, Ordering::Relaxed); Ok(None) }).unwrap(), None);
        assert_eq!(scans.load(Ordering::Relaxed), 1, "segundo miss dentro do TTL não varre o disco");

        // 2) Mudança de mtime em base (nova pasta de projeto criada) invalida o cache na hora.
        assert_eq!(cache.get_or_scan(base, "a.jsonl", t0 + Duration::from_secs(6), ttl, m2, || { scans.fetch_add(1, Ordering::Relaxed); Ok(None) }).unwrap(), None);
        assert_eq!(scans.load(Ordering::Relaxed), 2);

        // 3) Expiração do TTL força nova varredura.
        assert_eq!(cache.get_or_scan(base, "a.jsonl", t0 + Duration::from_secs(6) + ttl, ttl, m2, || { scans.fetch_add(1, Ordering::Relaxed); Ok(None) }).unwrap(), None);
        assert_eq!(scans.load(Ordering::Relaxed), 3);

        // 4) Invalidação explícita (ex.: após mover conversa entre contas) limpa o miss imediatamente.
        cache.invalidate(base, "a.jsonl");
        assert_eq!(cache.get_or_scan(base, "a.jsonl", t0 + Duration::from_secs(7) + ttl, ttl, m2, || { scans.fetch_add(1, Ordering::Relaxed); Ok(None) }).unwrap(), None);
        assert_eq!(scans.load(Ordering::Relaxed), 4);

        // 5) Erro de varredura parcial nunca entra como miss negativo.
        assert!(cache.get_or_scan(base, "err.jsonl", t0, ttl, m1, || {
            scans.fetch_add(1, Ordering::Relaxed);
            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "negado"))
        }).is_err());
        assert_eq!(cache.get_or_scan(base, "err.jsonl", t0 + Duration::from_secs(1), ttl, m1, || {
            scans.fetch_add(1, Ordering::Relaxed);
            Ok(Some(PathBuf::from("/tmp/fake-projects/p/err.jsonl")))
        }).unwrap(), Some(PathBuf::from("/tmp/fake-projects/p/err.jsonl")));
        assert_eq!(scans.load(Ordering::Relaxed), 6);
    }

    #[test]
    fn headless_launch_enables_session_state_events_and_keeps_other_env() {
        let case = case("create_claude_headless_then_launch");
        let launch = launch_of(&case, &json!({}));
        assert_eq!(launch.env.get("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS").map(String::as_str), Some("1"));
        assert_eq!(launch.env.get("CP_PROVIDER").map(String::as_str), Some("claude"));
        assert_eq!(launch.env.get("CP_SESSION_KEY").map(String::as_str), Some(case.key.as_str()));
        assert!(!launch.env.contains_key("CP_AUTH_TOKEN"));
    }
}
