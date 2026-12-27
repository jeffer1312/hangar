//! Abrir uma sessão Claude com terminal pelo spec: o que o `create_session` e o ramo Claude do
//! `registry.create` do Python faziam em volta do pane, na mesma ordem, com os consertos da Task 4.
//! Os efeitos de fora (processos, pontes, diário) passam pelo `OpenHost`: o servidor, o comando de
//! terminal com o servidor fora e o harness do contrato implementam cada um o seu.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::agents::{self, Conversation};
use super::claude::{self, PluginBridge};
use super::terminal::{self, Mux, MuxOutput, PaneSpec, TerminalEnv};
use super::{Account, AgentProvider, OpenCaller, OpenError, PermissionMode, Resolved, SessionSpec, Surface};
use hangar_telemetry::events::OpenStep;


/// O que a sessão que acabou de nascer avisa a quem guarda estado do nome.
#[derive(Clone, Debug)]
/// `codex_terminal`: a pasta da conta do terminal Codex que nasceu (o nascimento conta como uso dela).
/// `restored`: a mesma sessão voltando depois do reboot; o par e o grupo do nome são dela.
/// `conversation`: a retomada, ou a nova quando o id já é conhecido.
/// `first_message`: o prompt inicial do Claude com terminal espera na fila da chave (Windows).
pub struct Born { pub name: String, pub provider: AgentProvider, pub jsonl: Option<String>, pub conversation: Option<String>, pub remember_provider: bool, pub codex_terminal: Option<String>,
    pub restored: bool, pub first_message: bool }

pub fn sidecar_exists(home: &Path, name: &str) -> bool {
    let file = format!("{}.json", crate::list::discover_other::sanitize_session_name(name));
    ["claude-headless", "codex-sessions", "antigravity-sessions", "opencode-sessions"].iter().any(|dir| home.join(".hangar").join(dir).join(&file).exists())
}

/// Apaga o registro e, com ele fora, a descrição e a sugestão de nome guardadas em memória.
pub fn remove_record(home: &Path, key: &str) -> std::io::Result<()> {
    super::record::remove(home, key)?;
    crate::session_description::index::forget(home, key);
    crate::dictation::rename_suggestion::index::forget(home, key);
    Ok(())
}

pub trait OpenHost: Send + Sync {
    /// A pasta pessoal do dono (registros, `~/.claude.json`, `~/.hangar`).
    fn home(&self) -> &Path;
    /// O ambiente do servidor (PATH, `CP_*`, `CLAUDE_CONFIG_DIR`).
    fn env(&self) -> &BTreeMap<String, String>;
    fn terminal(&self) -> &TerminalEnv;
    fn mux(&self) -> &dyn Mux;
    fn bridge(&self) -> Option<PluginBridge>;
    /// `projects` da conta do servidor.
    fn server_projects(&self) -> PathBuf;
    /// Os hooks, as regras globais e as skills dos agentes, que só o servidor sabe gravar.
    fn agent_prep(&self) -> std::sync::Arc<dyn super::prep::AgentPrep>;
    /// A pasta `backend/` do Hangar (a venv).
    fn backend_dir(&self) -> Option<PathBuf>;
    fn run(&self, argv: Vec<String>, timeout: Duration) -> BoxFuture<'_, MuxOutput>;
    /// A operação `prepare` das escolhas de plugins e skills; devolve o `{"settings": …}`.
    fn customizations(&self, args: Value) -> BoxFuture<'_, Result<Value, OpenError>>;
    /// O grupo da sessão antiga de mesmo nome sai antes de qualquer efeito.
    /// Os avisos de saída que não chegaram ao grupo antigo vão aos `avisos` da criação.
    fn leave_old_group<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Vec<String>, OpenError>>;
    /// O nome reusado não herda nada da morta (fila, `then`, caches); antes do pane, porque depois
    /// dele o runtime já adota a sessão.
    fn release_name<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), OpenError>>;
    /// Depois do pane: grupo e par externo do nome antigo, transcript semeado, lista. Devolve avisos.
    fn born<'a>(&'a self, born: &'a Born) -> BoxFuture<'a, Vec<String>>;
    /// O Codex sem terminal que acabou de ganhar sidecar sobe em segundo plano e drena a fila durável
    /// (falha fica no canal ao vivo da sessão e o próximo envio tenta de novo). Não espera.
    fn warm_codex(&self, name: &str);
    fn diary(&self, events: Vec<Value>);
    /// Os eventos `conta.reconciliar.*`: o servidor grava no diário dele; o comando de terminal, que não
    /// grava os da criação, no arquivo dos comandos de conta.
    fn account_diary(&self, events: Vec<Value>);
    /// Quanto a abertura espera a reconciliação da conta; os testes encurtam.
    fn reconcile_limit(&self) -> Duration { RECONCILE_LIMIT }
    /// O `.claude.json` cujos MCP a reconciliação espelha na conta: o que a conta padrão lê.
    fn mcp_principal(&self) -> Option<PathBuf> {
        Some(hangar_core::account_env::default_claude_json(self.home(), self.env().get("CLAUDE_CONFIG_DIR").map(String::as_str)))
    }
    /// Id da conversa (`--session-id`) e chave da ponte do plugin, novos a cada vida.
    fn new_session_id(&self) -> String;
    fn new_bridge_key(&self) -> String;
    /// As sessões vivas e o transcript de cada uma (nome, caminho): retomar uma conversa que já roda
    /// poria dois processos no mesmo arquivo. Lista indisponível é erro, nunca "nenhuma".
    fn live_sessions(&self) -> BoxFuture<'_, Result<Vec<(String, String)>, OpenError>>;
    /// A sessão sem terminal recém-criada sobe em segundo plano (os hooks de SessionStart rodam enquanto
    /// a pessoa digita) e entrega o que está na fila. Não espera.
    fn wake(&self, spec: &SessionSpec);
    /// O OpenCode instalado atende o Hangar. Só o servidor fala com o serviço dele.
    fn opencode_check(&self) -> BoxFuture<'_, Result<(), OpenError>> { Box::pin(async { Err(opencode_needs_server()) }) }
    /// O id da conversa nova desta sessão, já criada no OpenCode.
    fn opencode_conversation<'a>(&'a self, _spec: &'a SessionSpec) -> BoxFuture<'a, Result<String, OpenError>> { Box::pin(async { Err(opencode_needs_server()) }) }
    /// O terminal da sessão do OpenCode recém-criada; o erro é a frase para os avisos da criação.
    fn opencode_terminal<'a>(&'a self, _name: &'a str) -> BoxFuture<'a, Result<(), String>> { Box::pin(async { Ok(()) }) }
    /// As reservas pré-aquecidas deste servidor; `None` onde não há (comando de terminal, harness).
    fn prewarm(&self) -> Option<&crate::prewarm::store::Store>;
    /// A telemetria do servidor, só quando conta; `None` no comando de terminal e no harness.
    fn telemetry(&self) -> Option<&hangar_telemetry::Telemetry>;
    /// Vida da sessão recém-aberta capturada antes de soltar o `NameClaim`.
    fn session_life<'a>(&'a self, _name: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }
}

/// Leitura presa (FIFO, montagem travada) ou trava que não solta recusa a abertura em vez de segurá-la
/// para sempre.
pub const RECONCILE_LIMIT: Duration = Duration::from_secs(120);

pub use hangar_core::ids::uuid4;

/// Um id de conversa novo.
pub fn new_session_id() -> String { uuid4(&crate::mods::state::random_hex(16)) }

/// Os eventos do diário de uma criação, na ordem do `registry.create` (`@diag.rastrear`).
/// `marks`: quando cada etapa começou; cada uma dura até a seguinte (a última, até o fim do lançamento).
struct Diary { events: Vec<Value>, op: String, started: Instant, name: String, provider: &'static str, marks: Vec<(OpenStep, Instant)> }

impl Diary {
    fn new(op: String, name: &str, provider: &'static str) -> Self {
        Self { events: vec![json!({"evento": "sessao.criar.inicio", "nivel": "ok", "operacao": op})], op, started: Instant::now(), name: name.into(), provider,
            marks: Vec::new() }
    }
    fn steps(&self) -> Vec<(OpenStep, Duration)> {
        let now = Instant::now();
        self.marks.iter().enumerate().map(|(i, (step, at))| {
            let until = self.marks.get(i + 1).map_or(now, |(_, next)| *next);
            (*step, until.saturating_duration_since(*at))
        }).collect()
    }
    fn session(&self) -> Value { if self.name.is_empty() { Value::Null } else { Value::from(self.name.clone()) } }
    fn step(&mut self, etapa: &str) {
        self.marks.push((OpenStep::from_diary(etapa), Instant::now()));
        let mut e = json!({"evento": "sessao.criar_etapa", "nivel": "ok", "sessao": self.session(), "provider": self.provider, "etapa": etapa, "operacao": self.op});
        if e["sessao"].is_null() { e.as_object_mut().unwrap().remove("sessao"); }
        self.events.push(e);
    }
    fn refused(&mut self, level: &str, code: &str, etapa: Option<&str>, detail: Option<&str>) {
        let mut e = json!({"evento": "sessao.criar_recusada", "nivel": level, "sessao": self.session(), "provider": self.provider, "operacao": self.op});
        match (etapa, detail) {
            // Falha de lançamento leva a etapa, o código e o tipo do erro; nunca saída crua.
            (Some(etapa), detail) => { e["etapa"] = etapa.into(); e["codigo"] = code.into(); e["detalhe"] = detail.unwrap_or("").into(); }
            (None, _) => e["detalhe"] = code.into(),
        }
        self.events.push(e);
    }
    /// A pasta não confiada deixa a sessão presa no "trust this folder?": a criação segue, e o diário conta.
    fn trust_failed(&mut self, detail: &str) {
        self.events.push(json!({"evento": "sessao.confiar_pasta_falhou", "nivel": "aviso", "sessao": self.session(), "provider": self.provider,
            "etapa": "confiar_pasta", "detalhe": detail, "operacao": self.op}));
    }
    fn end(mut self, error: Option<&OpenError>) -> Vec<Value> {
        let ms = self.started.elapsed().as_millis() as u64;
        self.events.push(match error {
            None => json!({"evento": "sessao.criar.fim", "nivel": "ok", "codigo": "retornou", "ms": ms, "operacao": self.op}),
            Some(e) => json!({"evento": "sessao.criar.fim", "nivel": "erro", "codigo": "excecao", "ms": ms,
                "erro_tipo": e.code.unwrap_or("recusa"), "operacao": self.op}),
        });
        self.events
    }
}

/// Recusas que o Python dava dentro do `registry.create` (depois do `sessao.criar.inicio`): o
/// diário as registra igual. As de antes (validação da API) não deixam evento de criação.
pub fn refusal_diary(op: String, name: &str, provider: &'static str, error: &OpenError) -> Option<Vec<Value>> {
    let in_use = error.code == Some("erro_nome_em_uso");
    let invalid = error.code == Some("erro_criacao_sessao") && error.msg.starts_with("nome invalido");
    let agent = error.code == Some("erro_criacao_sessao")
        && ["sessao sem terminal so vale para provider claude, codex, antigravity ou opencode", "Nome de perfil OMP inválido", "sessao sem terminal nao aceita read_only",
            "permission_mode: use um de Ask for approval, Approve for me, Full Access"].contains(&error.msg.as_str());
    if !(in_use || invalid || agent) { return None; }
    let mut diary = Diary::new(op, if invalid { "" } else { name }, provider);
    diary.step("validar");
    if in_use { diary.refused("aviso", "nome_ja_em_uso", None, None); }
    Some(diary.end(Some(error)))
}

/// `resolve_scan_roots`: o `scan_roots` do `runtime-config.json`, senão `CP_SCAN_ROOTS`, senão o
/// padrão do sistema; cada um com `~` expandido e o caminho real, só as pastas que existem.
pub fn scan_roots(home: &Path, env: &BTreeMap<String, String>, runtime: &Value) -> Vec<PathBuf> {
    let raw = runtime["scan_roots"].as_str().filter(|r| !r.trim().is_empty()).map(str::to_owned)
        .or_else(|| env.get("CP_SCAN_ROOTS").cloned())
        .unwrap_or_else(|| (if cfg!(windows) { "~,~/Documents,~/Desktop" } else { "~/pessoal,~/sistemas" }).into());
    let mut out: Vec<PathBuf> = Vec::new();
    for entry in raw.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let path = match entry.strip_prefix('~') {
            Some("") => home.to_owned(),
            Some(rest) if rest.starts_with(['/', '\\']) => home.join(&rest[1..]),
            _ => PathBuf::from(entry),
        };
        let Ok(real) = path.canonicalize() else { continue };
        if real.is_dir() && !out.contains(&real) { out.push(real); }
    }
    out
}

/// `_allowed_scan_root`: a pasta da worktree mora numa raiz liberada (a do convidado, para ele).
fn allowed_root(host: &dyn OpenHost, caller: &OpenCaller, cwd: &str, runtime: &Value) -> Result<PathBuf, OpenError> {
    let roots = match caller {
        OpenCaller::Guest { root, .. } => vec![root.clone()],
        OpenCaller::Owner => scan_roots(host.home(), host.env(), runtime),
    };
    let target = Path::new(cwd).canonicalize().unwrap_or_else(|_| PathBuf::from(cwd));
    roots.into_iter().find(|root| target.starts_with(root))
        .ok_or_else(|| OpenError::new(403, "erro_criacao_sessao", "root not allowed").because("root_not_allowed"))
}

fn creation(msg: impl Into<String>) -> OpenError { OpenError::new(409, "erro_criacao_sessao", msg) }

fn opencode_needs_server() -> OpenError { creation("sessão do OpenCode só abre com o servidor do Hangar no ar").because("opencode_needs_server") }

fn terminal_refused(error: &hangar_terminal_launch::SpawnError) -> OpenError {
    match error.code {
        "terminal_morreu_ao_nascer" => creation(format!("o terminal fechou logo depois de abrir: {}", error.stderr)).because("terminal_died_at_birth"),
        _ => creation(error.runtime_dir_full().unwrap_or("falha ao criar sessao no tmux")).because("tmux_new_session_failed"),
    }
}

fn name_in_use() -> OpenError { OpenError::new(409, "erro_nome_em_uso", "ja existe uma sessao com esse nome") }

/// O tmux que não respondeu: não dá para saber se o nome está livre.
pub fn mux_unavailable(detail: &str) -> OpenError {
    OpenError::new(503, "erro_mux_indisponivel", "o tmux não respondeu — a lista de sessões está indisponível")
        .with_params(json!({"detalhe": detail}))
}

/// O pane pode ter nascido sem o multiplexador confirmar: nada em volta dele é desfeito.
pub const UNCERTAIN: &str = "session_open_uncertain";

/// O passo de cada criação em curso, pelo nome sanitizado da sessão nova (`GET
/// /api/sessions/creation-progress`): a tela de criar consulta enquanto espera e sabe que não travou.
static PROGRESS: std::sync::Mutex<BTreeMap<String, Value>> = std::sync::Mutex::new(BTreeMap::new());

fn progress_map() -> std::sync::MutexGuard<'static, BTreeMap<String, Value>> {
    PROGRESS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// O registro do passo de uma criação: só quem o abriu o apaga (o bastão acompanha a criação por dentro dele).
pub struct Progress(Option<String>);

impl Progress {
    pub fn track(name: &str) -> Self {
        let key = crate::list::discover_other::sanitize_session_name(name);
        let mut map = progress_map();
        if key.is_empty() || map.contains_key(&key) { return Self(None); }
        map.insert(key.clone(), json!({"step": "preparando", "params": {}}));
        Self(Some(key))
    }
}

impl Drop for Progress {
    fn drop(&mut self) { if let Some(key) = &self.0 { progress_map().remove(key); } }
}

/// O passo de agora, se há criação em curso com esse nome.
pub fn progress_step(name: &str, step: &str, params: Value) {
    if let Some(entry) = progress_map().get_mut(&crate::list::discover_other::sanitize_session_name(name)) {
        *entry = json!({"step": step, "params": params});
    }
}

pub fn progress(name: &str) -> Value {
    progress_map().get(&crate::list::discover_other::sanitize_session_name(name)).cloned().unwrap_or_else(|| json!({"step": null, "params": {}}))
}

/// Nomes com abertura em curso neste processo, por casa (`home`); `true` = quem segura é uma reserva
/// pré-aquecida.
static OPENING: std::sync::Mutex<BTreeMap<(PathBuf, String), bool>> = std::sync::Mutex::new(BTreeMap::new());

fn opening_names() -> std::sync::MutexGuard<'static, BTreeMap<(PathBuf, String), bool>> {
    OPENING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A reserva do nome enquanto a abertura corre: a segunda abertura do mesmo nome é recusada. A vazia
/// (`Default`) não segura nada.
#[derive(Default)]
pub struct NameClaim(Option<(PathBuf, String)>);

impl NameClaim {
    pub fn take(home: &Path, name: &str) -> Result<Self, OpenError> { Self::hold(home, name, false) }

    /// O nome da reserva pré-aquecida: a derivação do dono o trata como livre e a abertura descarta a reserva.
    pub fn reserve(home: &Path, name: &str) -> Result<Self, OpenError> { Self::hold(home, name, true) }

    fn hold(home: &Path, name: &str, reserve: bool) -> Result<Self, OpenError> {
        let key = (home.to_owned(), name.to_owned());
        let mut names = opening_names();
        if names.contains_key(&key) { return Err(name_in_use()); }
        names.insert(key.clone(), reserve);
        Ok(Self(Some(key)))
    }

    /// O nome da reserva adotada (ou descartada no meio da abertura) passa a ser de uma abertura comum.
    pub fn promote(&self) {
        if let Some(key) = &self.0 && let Some(reserve) = opening_names().get_mut(key) { *reserve = false; }
    }

    /// O nome segurado, se há.
    pub fn name(&self) -> Option<&str> { self.0.as_ref().map(|(_, name)| name.as_str()) }

    /// Há abertura (ou reserva) em curso com esse nome, em qualquer casa deste processo.
    pub fn opening(name: &str) -> bool { opening_names().keys().any(|(_, n)| n == name) }

    /// Como `opening`, sem contar as reservas pré-aquecidas.
    pub(crate) fn opening_without_reserves(name: &str) -> bool {
        opening_names().iter().any(|((_, n), reserve)| n == name && !reserve)
    }
}

impl Drop for NameClaim {
    fn drop(&mut self) { if let Some(key) = self.0.take() { opening_names().remove(&key); } }
}

/// `orq_readonly.prepare`: o envelope `bwrap` que deixa o código só leitura, provado com `/bin/true`.
async fn read_only_prefix(host: &dyn OpenHost, cwd: &str, config_dir: Option<&str>) -> Result<Vec<String>, OpenError> {
    read_only_envelope(host.env(), host.home(), cwd, config_dir, &|argv, timeout| host.run(argv, timeout)).await
}

/// O envelope do só leitura com o ambiente, a casa e quem roda programas: a abertura e o relançamento do
/// Codex (que o reaplica) usam o mesmo.
pub async fn read_only_envelope<'a>(env: &BTreeMap<String, String>, home: &Path, cwd: &str, config_dir: Option<&str>,
    run: &'a (dyn Fn(Vec<String>, Duration) -> BoxFuture<'a, MuxOutput> + Sync)) -> Result<Vec<String>, OpenError> {
    let refuse = |msg: String| OpenError::new(400, "erro_criacao_sessao", msg).because("read_only_unavailable");
    let refused = |msg: String| OpenError::new(400, "erro_criacao_sessao", msg).because("read_only_refused");
    if !cfg!(target_os = "linux") { return Err(refuse("read-only exige Linux com bubblewrap (bwrap)".into())); }
    let bwrap = crate::runtime::process::resolve_program("bwrap", env)
        .ok_or_else(|| refuse("read-only exige bubblewrap: instale bwrap antes de criar a sessão".into()))?;
    let root = crate::accounts::environment::expand(cwd, home).canonicalize()
        .map_err(|e| refuse(format!("read-only não pôde preparar a proteção: {e}")))?;
    if !root.is_dir() { return Err(refuse("read-only exige um diretório de trabalho existente".into())); }
    let mut paths = vec![root.clone()];
    let git = run(["git", "-C", &root.to_string_lossy(), "rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir",
        "--show-toplevel"].map(str::to_owned).into(), Duration::from_secs(5)).await;
    if git.code == Some(0) {
        for line in git.stdout.lines().filter(|l| !l.is_empty()) {
            let real = Path::new(line).canonicalize().map_err(|e| refuse(format!("read-only não pôde preparar a proteção: {e}")))?;
            if !paths.contains(&real) { paths.push(real); }
        }
    } else if root.ancestors().any(|p| p.join(".git").exists()) {
        return Err(refuse("read-only não conseguiu localizar os metadados Git".into()));
    }
    let home_real = home.canonicalize().unwrap_or_else(|_| home.to_owned());
    if paths.iter().any(|p| home_real.starts_with(p)) {
        return Err(refused("read-only não pode proteger a HOME inteira ou um diretório acima dela".into()));
    }
    let mut runtimes: Vec<PathBuf> = [".claude", ".codex", ".pi", ".omp", ".kimi-code", ".hangar"].iter().map(|n| home.join(n)).collect();
    runtimes.extend(config_dir.map(PathBuf::from));
    runtimes.extend(["CLAUDE_CONFIG_DIR", "CODEX_HOME", "PI_CODING_AGENT_DIR", "PI_CODING_AGENT_SESSION_DIR", "PI_CONFIG_DIR", "KIMI_CODE_HOME"]
        .iter().filter_map(|k| env.get(*k).filter(|v| !v.is_empty())).map(PathBuf::from));
    let resolved = |p: &PathBuf| {
        let expanded = crate::accounts::environment::expand(&p.to_string_lossy(), home);
        let absolute = std::path::absolute(expanded)?;
        crate::accounts::types::resolve_missing(&absolute)
    };
    let runtimes = runtimes.iter().map(resolved).collect::<Result<Vec<_>, _>>()
        .map_err(|e| refuse(format!("read-only não pôde preparar a proteção: {e}")))?;
    if runtimes.iter().any(|r| paths.iter().any(|p| r.starts_with(p))) {
        return Err(refused("read-only recusado: o código protegido contém o runtime de um agente".into()));
    }
    paths.sort_by_key(|p| (p.components().count(), p.to_string_lossy().into_owned()));
    let mut argv: Vec<String> = [bwrap.to_string_lossy().as_ref(), "--bind", "/", "/", "--dev-bind", "/dev", "/dev", "--setenv", "HANGAR_ORQ_READ_ONLY", "1"]
        .map(str::to_owned).into();
    for p in &paths { argv.extend(["--ro-bind".into(), p.to_string_lossy().into_owned(), p.to_string_lossy().into_owned()]); }
    argv.push("--".into());
    let mut probe = argv.clone();
    probe.push("/bin/true".into());
    let out = run(probe, Duration::from_secs(5)).await;
    match out.code {
        Some(0) => Ok(argv),
        None => Err(refuse(format!("read-only não pôde preparar a proteção: {}", out.stderr.trim()))),
        Some(_) => Err(refused(format!("read-only recusado pelo bubblewrap: {}", out.stderr.trim()))),
    }
}

/// O corpo de `CreatedSessionInfo` da sessão que acabou de nascer.
fn created_body(spec: &SessionSpec, jsonl: Option<&str>, warnings: Vec<String>, route: Option<&claude::EngineRoute>, codex_home: Option<&str>, provider_source: Option<&str>) -> Value {
    let engine = match &spec.account { Account::Engine { name, .. } => Value::from(name.clone()), _ => Value::Null };
    // O que abriu de fato, também o escolhido sozinho (conta de mais folga, modelo e esforço do padrão salvo).
    let codex_account = match &spec.account { Account::Codex { account_id } => Some(account_id.as_str()), _ => None };
    let headless = spec.surface == super::Surface::Headless;
    // O Codex sem terminal é rastreado desde o sidecar; o com terminal só depois de a TUI abrir a thread.
    let conta = match (route, codex_home) {
        (Some(route), _) => Some(route.credential_id.clone()),
        (None, Some(home)) if headless => Some(format!("codex:{home}")),
        _ => None,
    };
    // Worktree ligada: o `.git` dela é arquivo. A branch que já era a da pasta fica na pasta.
    let linked = spec.worktree.is_some() && Path::new(&spec.cwd).join(".git").is_file();
    let head = json!({
        "name": spec.name, "lifecycle_id": null, "transfer_id": null, "transfer_phase": null, "cwd": spec.cwd,
        "jsonl": jsonl, "provider": spec.provider.name(), "headless": headless, "engine": engine, "engine_account": route.map(|r| r.account.clone()),
        "codex_home": codex_home, "codex_service_tier": null, "conta": conta, "state": "idle", "last_activity": null,
        "last_reply": null, "last_reply_at": null, "tracked": jsonl.is_some() || (headless && codex_home.is_some()),
        "branch": spec.worktree.as_ref().map(|w| w.branch.clone()),
        "worktree": linked,
        "worktree_path": linked.then(|| spec.cwd.clone()),
        "worktree_gone": false, "git_cwd": null, "git_dirty": null, "git_ahead": null, "git_behind": null,
    });
    let rest = json!({
        "git_added": null, "git_removed": null, "avisos": warnings, "label": null, "startup_steps": [], "question": null,
        "pending_questions": 0, "options": null, "stalled": false, "problema": null, "limited": false, "limit_reset": null,
        "shared": false, "guest_kind": null, "owner": null, "then_target": null, "status_line": null, "context": null,
        "model": spec.model, "effort": spec.effort, "codex_account": codex_account, "pair_peers": null, "pair_external": null, "pair_gid": null, "pair_task": null, "orq_arbiter": null,
        "loop_status": null, "loop_iter": null, "loop_max": null, "plan_name": null, "plan_task": null,
        "plan_task_total": null, "plan_done": null, "plan_total": null, "plan_complete": null, "plan_tasks": null,
        "plan_hidden": null, "config_dir": spec.account.config_dir().or_else(|| spec.account.gemini_home()), "account_source": spec.account_source.wire(),
        "provider_source": provider_source,
    });
    let mut body = head;
    body.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
    // A bancada grava no registro o que o ambiente limpo não conseguiu desligar (e o que saiu além do pedido).
    // Conferido antes do lançamento: a sessão sobe dentro dele.
    if spec.bench_isolation.is_some() && let Ok(mechanism) = crate::runtime::bench_isolation::mechanism() {
        body["isolation"] = json!(mechanism.name());
    }
    if let Some(env) = spec.bench_env {
        body["bench_env"] = json!(env);
        if env == super::BenchEnv::Clean {
            let (left_on, removed) = match codex_home.filter(|_| spec.provider == AgentProvider::Codex) {
                Some(home) => crate::runtime::codex_launch::clean_gaps(Path::new(home)),
                None => (Vec::new(), Vec::new()),
            };
            body["env_left_on"] = json!(left_on);
            body["env_removed"] = json!(removed);
        }
    }
    body
}

/// A worktree que esta abertura criou, para desfazer se ela falhar (ou se o registro do convidado falhar).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WorktreeUndo { pub source: String, pub path: String, pub branch: String, pub branch_created: bool }

impl WorktreeUndo {
    /// O `git` roda fora do runtime.
    pub async fn undo(self) -> Result<(), OpenError> {
        let failed = |detail: String| OpenError::new(500, "erro_criacao_sessao", format!("falha ao desfazer a worktree: {detail}")).because("worktree_undo_failed");
        tokio::task::spawn_blocking(move || {
            let made = hangar_workspace::git::Worktree { path: self.path.clone(), branch: self.branch.clone(), created: true, branch_created: self.branch_created };
            hangar_workspace::git::undo_worktree(Path::new(&self.source), &made, &self.branch)
                .map_err(|e| e.detail.as_str().map_or_else(|| e.detail.to_string(), str::to_owned))
        }).await.map_err(|e| failed(e.to_string()))?.map_err(failed)
    }
}

/// O que a abertura devolve: o corpo da resposta e a worktree criada (quem registra o convidado a
/// desfaz se o registro falhar).
/// `child_line`: o primeiro prompt levou a linha de filha (`prefix_child_line_for`).
pub struct Opened { pub body: Value, pub undo: Option<WorktreeUndo>, pub key: String, pub life: Option<String>, pub child_line: bool }

/// O provedor pedido, para o diário das recusas de antes da resolução.
pub fn requested_provider(request: &super::SessionOpenRequest) -> &'static str {
    request.provider.as_deref().and_then(AgentProvider::parse).map_or("claude", AgentProvider::name)
}

/// O que esta abertura atende: sessão com terminal de todo provedor, e o Claude, o Codex, o Antigravity e o OpenCode sem terminal.
pub fn opens_here(spec: &SessionSpec) -> bool {
    spec.surface == Surface::Terminal || matches!(spec.provider, AgentProvider::Claude | AgentProvider::Codex | AgentProvider::Antigravity | AgentProvider::OpenCode)
}

/// Abre a sessão do spec resolvido: com terminal de todo provedor, ou o Claude e o Codex sem terminal.
pub async fn open_session(host: &dyn OpenHost, resolved: Resolved, caller: &OpenCaller) -> Result<Opened, OpenError> {
    open_adopting(host, resolved, caller, None).await
}

/// A reserva pré-aquecida que segura o nome sai antes: a pessoa não a vê, e ela nunca vira "nome em uso".
async fn claim_name(host: &dyn OpenHost, name: &str) -> Result<NameClaim, OpenError> {
    if let Some(store) = host.prewarm() { store.discard_name(name, "nome_pedido").await; }
    NameClaim::take(host.home(), name)
}

/// `open_session` com a reserva pré-aquecida tirada para este pedido: o Claude sem terminal a adota se
/// ela ainda cabe; senão ela sai e a abertura segue como sempre. Quem chama fecha com `Adopting::finish`.
pub async fn open_adopting(host: &dyn OpenHost, resolved: Resolved, caller: &OpenCaller, adopting: Option<&mut super::adopt::Adopting>)
    -> Result<Opened, OpenError> {
    // Toda recusa daqui em diante, antes ou dentro do `launch`, conta aqui.
    let (provider, name, ctx) = (resolved.spec.provider.name(), resolved.spec.name.clone(), failure_ctx(&resolved.spec));
    let opened = open_resolved(host, resolved, caller, adopting, None).await;
    if let Err(error) = &opened { count_open_failed(host.telemetry(), caller, provider, error, &name, ctx); }
    opened
}

pub async fn reopen_orphan(host: &dyn OpenHost, resolved: Resolved, caller: &OpenCaller, fallen: &super::fallen_store::Fallen) -> Result<Opened, OpenError> {
    let (provider, name, ctx) = (resolved.spec.provider.name(), resolved.spec.name.clone(), failure_ctx(&resolved.spec));
    let opened = open_resolved(host, resolved, caller, None, Some(fallen)).await;
    if let Err(error) = &opened { count_open_failed(host.telemetry(), caller, provider, error, &name, ctx); }
    opened
}

async fn open_resolved(host: &dyn OpenHost, resolved: Resolved, caller: &OpenCaller, mut adopting: Option<&mut super::adopt::Adopting>,
    orphan: Option<&super::fallen_store::Fallen>)
    -> Result<Opened, OpenError> {
    let Resolved { mut spec, mut warnings, provider_source, initial_prompt, remember_provider, previous_non_plan, resume, fork, restore } = resolved;
    // A do convidado marcado nunca volta num modo que age sozinho, nem pelo spec gravado.
    if matches!(caller, OpenCaller::Guest { asks_approval: true, .. }) && spec.keep_guest_mode() {
        warnings.push("o modo gravado agia sem pedir aprovação; a sessão do convidado voltou ao que pergunta".into());
    }
    // A primeira chamada do agente pode anteceder o registro do convidado.
    if matches!(caller, OpenCaller::Guest { .. }) {
        let identity = hangar_memory::privacy::Identity {
            name: &spec.name, life: "", key: Some(&spec.key), sid: resume.as_deref().or(spec.conversation.as_deref()),
        };
        hangar_memory::privacy::exclude_guest_session(&host.home().join(".hangar"), identity).map_err(|err| match err {
            hangar_memory::Error::Conflict => OpenError::new(404, "erro_transcript_nao_encontrado", "conversa não encontrada"),
            _ => creation("não foi possível conferir a privacidade da conversa"),
        })?;
    }
    let _claim = match adopting.as_deref_mut().and_then(|a| a.claim_for(&spec.name)) {
        Some(claim) => claim,
        None => claim_name(host, &spec.name).await?,
    };
    if let Some(isolation) = &spec.bench_isolation {
        isolation.check(host.home()).map_err(|detail| OpenError::new(400, "bench_isolation_invalid", detail))?;
        tokio::task::spawn_blocking(crate::runtime::bench_isolation::mechanism).await
            .map_err(|_| creation("a conferência do envelope da bancada não terminou").because("task_panic"))?
            .map_err(|why| OpenError::new(409, "bench_isolation_unavailable", why))?;
    }
    let runtime =hangar_core::account_env::runtime_config(&crate::accounts::environment::AccountEnvironment::from_map(host.env().clone()));
    let codex_home = match &spec.account {
        Account::Codex { account_id } => Some(super::codex::home(host.env(), account_id)?),
        _ => None,
    };
    // Antes de qualquer efeito; a worktree troca a pasta e o envelope é refeito sobre ela.
    let read_only_home = spec.account.config_dir().map(str::to_owned).or_else(|| codex_home.clone());
    let mut read_only = match spec.read_only {
        true => Some(read_only_prefix(host, &spec.cwd, read_only_home.as_deref()).await?),
        false => None,
    };
    let engine = matches!(spec.account, Account::Engine { .. });
    // Modelo de motor deixado no `settings.json` faria a sessão Anthropic nascer nele.
    if !engine && spec.provider == AgentProvider::Claude { warnings.extend(claude::drop_foreign_model(host.home(), spec.account.config_dir())); }
    let mut undo = None;
    let worktree_started = Instant::now();
    let mut worktree_took = None;
    if let Some(wt) = spec.worktree.clone().filter(|_| !restore) {
        let root = allowed_root(host, caller, &spec.cwd, &runtime)?;
        let stem = crate::list::discover_other::sanitize_session_name(&wt.branch);
        let stem = if stem.is_empty() { "worktree".to_owned() } else { stem };
        let source = spec.cwd.clone();
        let home = host.home().to_owned();
        let fresh = wt.fresh;
        // A pasta das worktrees é a configurada neste servidor, como na rota de worktrees.
        let made = tokio::task::spawn_blocking(move || {
            let location = hangar_workspace::worktree_settings::WorktreeSettings::load_at(&home.join(".hangar/worktree-settings.json"))?
                .location_path(&home)?;
            let base = if wt.fresh && wt.new_branch { remote_base(Path::new(&source), wt.base.as_deref()) } else { wt.base.clone() };
            hangar_workspace::git::create_branch_worktree(Path::new(&source), &wt.branch, &stem, &root, wt.new_branch, base.as_deref(), &location)
        }).await.map_err(|_| creation("a criação da worktree não terminou").because("task_panic"))?
            .map_err(|e| OpenError::new(e.status, "erro_criacao_sessao", e.detail.as_str().map_or_else(|| e.detail.to_string(), str::to_owned)).because("worktree_failed"))?;
        if made.created {
            undo = Some(WorktreeUndo { source: spec.cwd.clone(), path: made.path.clone(), branch: made.branch.clone(),
                branch_created: made.branch_created });
        }
        if fresh {
            let (path, branch, created) = (made.path.clone(), made.branch.clone(), made.created);
            let updated = tokio::task::spawn_blocking(move || fresh_update(Path::new(&path), &branch, created)).await
                .unwrap_or_else(|_| Err(creation("a atualização da worktree não terminou").because("task_panic")));
            match updated {
                Ok(warning) => warnings.extend(warning),
                Err(error) => { if let Some(undo) = undo { undo.undo().await?; } return Err(error); }
            }
        }
        let origin = std::mem::replace(&mut spec.cwd, made.path.clone());
        if let Some(w) = spec.worktree.as_mut() { w.path = Some(made.path); w.branch = made.branch; w.origin = Some(origin); }
        worktree_took = Some(worktree_started.elapsed());
        if read_only.is_some() {
            match read_only_prefix(host, &spec.cwd, read_only_home.as_deref()).await {
                Ok(prefix) => read_only = Some(prefix),
                Err(error) => { if let Some(undo) = undo { undo.undo().await?; } return Err(error); }
            }
        }
    }
    let started = Instant::now();
    let opened_by = opened_by(restore || orphan.is_some(), spec.creator.is_some());
    let first_send = opened_by == hangar_telemetry::events::OpenedBy::Agent && initial_prompt.is_none();
    // Antes do lançamento: o agente sem terminal pode ficar pronto dentro dele.
    let timed = matches!(caller, OpenCaller::Owner) && host.telemetry().is_some();
    if timed {
        let (provider, surface) = wire_session(&spec);
        crate::telemetry_hooks::speed_opened(&spec.name, provider, surface, telemetry_profile(&spec), worktree_took, opened_by, first_send, started);
    }
    match launch(host, &mut spec, read_only, warnings, initial_prompt.as_deref(), remember_provider, previous_non_plan, &runtime, codex_home.as_deref(),
                 resume.as_deref(), fork.as_ref(), restore, adopting.as_deref_mut(), orphan).await {
        Ok((jsonl, warnings, route)) => {
            // A reserva que não coube abriu frio: não é aberta pré-aquecida.
            let prewarm = adopting.as_deref().is_some_and(super::adopt::Adopting::was_adopted);
            count_opened(host.telemetry(), caller, &spec, Opening { restore, prewarm, opened_by, took: started.elapsed() });
            if timed { crate::telemetry_hooks::speed_launched(&spec.name, prewarm); }
            // A reserva pré-aquecida adotada já estava pronta.
            if timed && prewarm { crate::telemetry_hooks::speed_ready(&spec.name); }
            if spec.surface == Surface::Headless {
                match spec.provider {
                    AgentProvider::Claude | AgentProvider::Antigravity | AgentProvider::OpenCode => host.wake(&spec),
                    AgentProvider::Codex => host.warm_codex(&spec.name),
                    _ => {}
                }
            }
            // A sessão nova com o nome desliga a recusa "foi para outra máquina" de uma mudança antiga dele.
            crate::machine_move::outgoing::release_name(host.home(), &spec.name);
            let life = host.session_life(&spec.name).await;
            Ok(Opened { body: created_body(&spec, jsonl.as_deref(), warnings, route.as_ref(), codex_home.as_deref(), provider_source), undo, key: spec.key.clone(), life, child_line: false })
        }
        // Incerta, a sessão pode estar de pé na worktree: desfazer apagaria a pasta debaixo dela.
        Err(error) => {
            if timed { crate::telemetry_hooks::speed_forget(&spec.name); }
            if let Some(undo) = undo && error.code != Some(UNCERTAIN) { undo.undo().await?; }
            Err(error)
        }
    }
}

/// A branch nova da abertura vinda de outra máquina parte do remoto da base, nunca da cópia local dela,
/// que pode estar velha aqui.
fn remote_base(source: &Path, base: Option<&str>) -> Option<String> {
    let base = base.filter(|b| !b.is_empty())?;
    upstream(source, base).or_else(|| Some(base.to_owned()))
}

/// `origin/x` da branch `x`; `None` sem upstream.
fn upstream(dir: &Path, branch: &str) -> Option<String> {
    let out = hangar_workspace::git::command(dir, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", &format!("{branch}@{{u}}")]).ok()?;
    Some(out.stdout.trim().to_owned()).filter(|up| out.code == 0 && !up.is_empty())
}

/// A worktree da abertura vinda de outra máquina avança até o remoto recém-buscado. A pasta que já estava
/// na branch (`created` falso) só serve sem mudança: o trabalho de lá não recebe a sessão por cima.
fn fresh_update(dir: &Path, branch: &str, created: bool) -> Result<Option<String>, OpenError> {
    let git = |args: &[&str]| hangar_workspace::process::run(dir, args, Duration::from_secs(120));
    if !created {
        let status = git(&["status", "--porcelain", "--untracked-files=no"]).map_err(|_| creation("não consegui ler o estado da pasta").because("git_status_failed"))?;
        if status.code != 0 || !status.stdout.trim().is_empty() {
            return Err(OpenError::new(409, "placement_branch_busy", format!("a branch {branch} está aberta em {} com mudança não \
                commitada: a sessão vinda de outra máquina não abre por cima dela", dir.display()))
                .with_params(json!({"branch": branch, "path": dir.to_string_lossy()})));
        }
    }
    let Some(up) = upstream(dir, branch) else { return Ok(None) };
    match git(&["merge", "--ff-only", "--quiet", &up]) {
        Ok(out) if out.code == 0 => Ok(None),
        _ => Ok(Some(format!("a branch {branch} em {} não avançou até {up}: ficou como estava, sem o que veio do remoto", dir.display()))),
    }
}

fn permission_name(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::AcceptEdits => "accept_edits", PermissionMode::Auto => "auto", PermissionMode::Yolo => "yolo",
        PermissionMode::BypassPermissions => "bypass_permissions", PermissionMode::Manual => "manual",
        PermissionMode::DontAsk => "dont_ask", PermissionMode::Plan => "plan", PermissionMode::AskForApproval => "ask_for_approval",
        PermissionMode::ApproveForMe => "approve_for_me", PermissionMode::FullAccess => "full_access",
    }
}

fn wire_provider(provider: &str) -> hangar_telemetry::events::Provider {
    hangar_telemetry::events::Provider::parse(provider).unwrap_or(hangar_telemetry::events::Provider::Other)
}

tokio::task_local! {
    /// A abertura que uma tarefa agendada pediu (`scheduled_tasks`): `opened_by` sai `scheduled`.
    pub static SCHEDULED_OPEN: ();
    /// Sessão nasce oculta da lista (marca gravada logo após o registro, antes de aparecer na lista).
    pub static START_HIDDEN: ();
}

fn opened_by(restore: bool, creator: bool) -> hangar_telemetry::events::OpenedBy {
    use hangar_telemetry::events::OpenedBy;
    if restore { OpenedBy::Restore }
    else if SCHEDULED_OPEN.try_with(|_| ()).is_ok() { OpenedBy::Scheduled }
    else if creator { OpenedBy::Agent }
    else { OpenedBy::Person }
}

/// O que a telemetria da abertura precisa além do spec.
struct Opening { restore: bool, prewarm: bool, opened_by: hangar_telemetry::events::OpenedBy, took: Duration }

fn wire_session(spec: &SessionSpec) -> (hangar_telemetry::events::Provider, hangar_telemetry::events::Surface) {
    use hangar_telemetry::events::Surface as WireSurface;
    (wire_provider(spec.provider.name()), match spec.surface { Surface::Terminal => WireSurface::Terminal, Surface::Headless => WireSurface::Headless })
}

/// Modelo e esforço do spec nas listas fechadas; motor sai `engine`, nunca o nome dele.
pub fn telemetry_profile(spec: &SessionSpec) -> hangar_telemetry::speed::Profile {
    use hangar_telemetry::events::{Code, EFFORTS, model};
    let engine = matches!(spec.account, Account::Engine { .. });
    hangar_telemetry::speed::Profile { model: model(spec.model.as_deref().unwrap_or("default"), engine),
        effort: Code::known(spec.effort.as_deref().unwrap_or("default"), EFFORTS) }
}

/// `session_opened` do spec resolvido, só do dono: só valores das listas, e motor sai `engine`, nunca o nome dele.
fn count_opened(telemetry: Option<&hangar_telemetry::Telemetry>, caller: &OpenCaller, spec: &SessionSpec, opening: Opening) {
    use hangar_telemetry::events::{Code, Dims, Event};
    let Some(telemetry) = telemetry.filter(|_| matches!(caller, OpenCaller::Owner)) else { return };
    let Opening { restore, prewarm, opened_by, took } = opening;
    let (provider, surface) = wire_session(spec);
    let profile = telemetry_profile(spec);
    let dims = Dims::new().with("provider", provider).with("surface", surface)
        .with("model", profile.model).with("effort", profile.effort)
        .with("permission", Code::fixed(spec.permission_mode.map_or("default", permission_name)))
        .with("restore", restore).with("jev", spec.jev).with("prewarm", prewarm).with("worktree", spec.worktree.is_some())
        .with("opened_by", opened_by);
    telemetry.duration(Event::SessionOpened, crate::telemetry_ctx::pressure::with_pressure(dims), took);
}

/// `session_open_failed` da abertura e da recusa da resolução (`refusal_diary`), só do dono. A recusa de criação
/// também vai ao registro de saúde da sessão `name`, com `ctx` (de `failure_ctx`, quando o spec foi resolvido).
pub fn count_open_failed(telemetry: Option<&hangar_telemetry::Telemetry>, caller: &OpenCaller, provider: &str, error: &OpenError,
                                name: &str, ctx: Vec<(&'static str, String)>) {
    use hangar_telemetry::events::{Code, Dims, Event};
    let Some(telemetry) = telemetry.filter(|_| matches!(caller, OpenCaller::Owner)) else { return };
    let creation = error.code == Some("erro_criacao_sessao");
    let cause = error.cause.filter(|_| creation);
    let dims = Dims::new().with("provider", wire_provider(provider)).with("code", Code::fixed(error.code.unwrap_or("none")))
        .with("cause", Code::fixed(cause.unwrap_or("none")));
    telemetry.count(Event::SessionOpenFailed, dims, 1);
    let cause = cause.unwrap_or("other");
    if creation && crate::warn_limit::allow(Some(name), &format!("health:erro_criacao_sessao:{cause}")) {
        crate::telemetry_hooks::report_health("erro_criacao_sessao", cause, hangar_usage_diary::Severity::Error, Some(name), ctx, None);
    }
}

/// Provedor, superfície e modelo do spec, para o registro da abertura que falhou: a sessão não existe para o retrato.
pub(crate) fn failure_ctx(spec: &SessionSpec) -> Vec<(&'static str, String)> {
    let (provider, surface) = wire_session(spec);
    let model = telemetry_profile(spec).model;
    vec![("provider", provider.as_str().to_owned()), ("surface", surface.as_str().to_owned()), ("model", model.as_str().to_owned())]
}

#[allow(clippy::too_many_arguments)]
async fn launch(host: &dyn OpenHost, spec: &mut SessionSpec, read_only: Option<Vec<String>>, warnings: Vec<String>, initial_prompt: Option<&str>,
                remember_provider: bool, previous_non_plan: Option<PermissionMode>, runtime: &Value, codex_home: Option<&str>,
                resume: Option<&str>, fork: Option<&(String, String)>, restore: bool, adopting: Option<&mut super::adopt::Adopting>,
                orphan: Option<&super::fallen_store::Fallen>) -> Result<(Option<String>, Vec<String>, Option<claude::EngineRoute>), OpenError> {
    // `ciclo_conta`: a guarda compartilhada da conta vale da reconciliação ao pane, e a exclusão dela
    // (exclusiva) espera a sessão que está subindo. Também na adoção: o `--prep` pode mudar a
    // configuração que a reserva leu, e a guarda segura a conta até o sidecar existir.
    let account_started = Instant::now();
    let (_guard, mut avisos) = prepare_account(host, spec, codex_home).await?;
    let account = account_started.elapsed();
    avisos.extend(warnings);
    progress_step(&spec.name, "criando", json!({}));
    let mut diary = Diary::new(crate::mods::state::random_hex(8), &spec.name, spec.provider.name());
    let result = match (spec.surface, codex_home) {
        _ if spec.provider == AgentProvider::OpenCode =>
            opencode_life(host, spec, initial_prompt, &mut diary, remember_provider, resume, restore).await.map(|(jsonl, w)| (Some(jsonl), w, None)),
        (Surface::Terminal, _) => terminal_life(host, spec, read_only.as_deref(), initial_prompt, &mut diary, remember_provider, runtime, codex_home, resume, fork, restore, orphan).await,
        (Surface::Headless, Some(home)) =>
            codex_headless_life(host, spec, home, initial_prompt, &mut diary, remember_provider, resume).await.map(|w| (None, w, None)),
        (Surface::Headless, None) if spec.provider == AgentProvider::Antigravity =>
            antigravity_headless_life(host, spec, initial_prompt, &mut diary, remember_provider, resume).await.map(|(jsonl, w)| (jsonl, w, None)),
        (Surface::Headless, None) => headless_life(host, spec, previous_non_plan, initial_prompt, &mut diary, remember_provider, resume, adopting).await,
    };
    let steps = diary.steps();
    let events = diary.end(result.as_ref().err());
    host.diary(events);
    let (jsonl, mut born_warnings, route) = result?;
    crate::telemetry_hooks::speed_steps(&spec.name, std::iter::once((OpenStep::Account, account)).chain(steps));
    avisos.append(&mut born_warnings);
    Ok((jsonl, avisos, route))
}

/// A conta que a sessão lê, como a trava das contas a identifica.
pub fn account_key(host: &dyn OpenHost, spec: &SessionSpec, codex_home: Option<&str>) -> Result<crate::accounts::AccountKey, OpenError> {
    let account_home = spec.account.config_dir().map(PathBuf::from)
        .or_else(|| host.env().get("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()).map(PathBuf::from))
        .unwrap_or_else(|| host.home().join(".claude"));
    match codex_home {
        Some(home) => crate::accounts::AccountKey::new(crate::accounts::Provider::Codex, Path::new(home)),
        None => crate::accounts::AccountKey::new(crate::accounts::Provider::Claude, &account_home),
    }.map_err(|e| creation(format!("conta inválida: {e}")).because("account_invalid"))
}

/// O começo de toda abertura e da reserva pré-aquecida: login da conta do Hangar, guarda compartilhada
/// da conta (vale até quem chamou soltá-la) e a reconciliação da conta, aqui mesmo. Devolve a guarda
/// e os avisos da reconciliação.
pub async fn prepare_account(host: &dyn OpenHost, spec: &SessionSpec, codex_home: Option<&str>)
    -> Result<(Option<crate::accounts::AccountGuard>, Vec<String>), OpenError> {
    let config_dir = spec.account.config_dir().map(str::to_owned);
    let locks = crate::accounts::AccountLocks::new(host.home().join(".hangar").join("account-locks"));
    let key = account_key(host, spec, codex_home)?;
    let hangar_account = config_dir.as_deref().filter(|dir| claude::hangar_account(Path::new(dir)).is_some());
    // O Kimi, o Antigravity e o OpenCode não leem a conta Claude: nem trava nem reconciliação.
    let reads_account = !matches!(spec.provider, AgentProvider::Kimi | AgentProvider::Antigravity | AgentProvider::OpenCode);
    let hangar_account = hangar_account.filter(|_| reads_account);
    // Sem login o Claude sobe e fica mudo: recusa antes de subir qualquer coisa.
    if spec.provider == AgentProvider::Claude && let Some(dir) = hangar_account
        && !crate::accounts::claude_refresh::has_login(Path::new(dir)) {
        let label = claude::hangar_account(Path::new(dir)).unwrap_or_default();
        return Err(OpenError { params: json!({"conta": label}),
            ..OpenError::new(409, "erro_conta_sem_login", format!("a conta {label} não está logada; faça login nela antes de abrir uma sessão")) });
    }
    let mut guard = match reads_account {
        true => Some(crate::accounts::claude_refresh::acquire_for_session(&locks, &key, Instant::now() + Duration::from_secs(5)).await
            .map_err(|e| match e {
                crate::accounts::LockError::Busy => OpenError::new(409, "account_busy", "a conta está ocupada por outra operação"),
                crate::accounts::LockError::Io(e) => creation(format!("trava da conta: {e}")).because("account_lock_io"),
            })?),
        false => None,
    };
    // A conta do Hangar se reconcilia antes de abrir; os avisos dela vêm antes dos da abertura.
    let mut avisos = Vec::new();
    if let Some(dir) = hangar_account {
        // Conferida de novo sob a guarda: a exclusão pode ter passado antes dela.
        let account = claude::hangar_account(Path::new(dir))
            .ok_or_else(|| OpenError::plain(404, format!("{dir} não é uma conta criada pelo hangar")))?;
        progress_step(&spec.name, "conta", json!({"conta": account}));
        let (held, result) = reconcile_hangar_dir(host.home().to_owned(), host.mcp_principal(), dir, &account, &spec.cwd, host.reconcile_limit(), guard.take(),
            |events| host.account_diary(events)).await;
        guard = held;
        avisos = result?;
    }
    Ok((guard, avisos))
}

/// A reconciliação da conta do Hangar `dir` (pasta já conferida) dentro do prazo, com a guarda `held` na
/// mesma tarefa, devolvida quando ela termina. A abertura e a reabertura do Claude passam por aqui.
/// `principal`: o `.claude.json` que a conta padrão lê, a fonte do espelho dos MCP (`None` não espelha).
pub(crate) async fn reconcile_hangar_dir(home: PathBuf, principal: Option<PathBuf>, dir: &str, account: &str, cwd: &str, limit: Duration,
    held: Option<crate::accounts::AccountGuard>, diary: impl FnOnce(Vec<Value>))
    -> (Option<crate::accounts::AccountGuard>, Result<Vec<String>, OpenError>) {
    use crate::accounts::claude_config::{Outcome, Wait, late_outcome, reconcile_dir, refused};
    // A pasta conferida, não `~/.claude-<nome>`: a conta pode morar fora do HOME.
    let (dir, project) = (PathBuf::from(dir), hangar_workspace::worktrees::sanitize_cwd(cwd));
    let wait = Wait::within(limit);
    // As travas esperam só até o prazo, e a guarda vai com a tarefa: a recusa no limite não deixa
    // reconciliação rodando sem ela (a exclusão da conta esperaria) nem segurando o runtime.
    let task = tokio::task::spawn_blocking(move || (held, reconcile_dir(&home, principal.as_deref(), &dir, Some(&project), wait)));
    let (guard, outcome) = match tokio::time::timeout(limit, task).await {
        Ok(Ok((held, outcome))) => (held, outcome),
        Ok(Err(e)) => (None, Outcome::failed(refused(format!("a reconciliação parou no meio: {e}")))),
        Err(_) => (None, late_outcome(limit)),
    };
    diary(outcome.diary);
    (guard, claude::account_result(account, outcome.result))
}

/// Com motor: o `hangar-engine` no PATH (sem ele a sessão nasce e morre calada) e a conta ChatGPT fixa,
/// a mesma rota que a abertura conferiu, relida agora.
fn engine_route(host: &dyn OpenHost, spec: &SessionSpec) -> Result<Option<claude::EngineRoute>, OpenError> {
    if let Account::Engine { .. } = spec.account {
        if crate::runtime::process::resolve_program("hangar-engine", host.env()).is_none() {
            return Err(creation("hangar-engine nao esta no PATH deste servidor — sem ele a sessao com motor nasce e morre na \
                hora, sem erro. Instale o lancador: no Linux, scripts/install-claude-wrapper.sh; no Windows, install.ps1.").because("engine_missing"));
        }
    }
    let Account::Engine { name, account, binding, .. } = &spec.account else { return Ok(None) };
    let accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(host.env().clone()));
    super::facts::session_engine_route(&accounts, name, account.as_deref(), binding.as_deref())
}

/// O pane do Claude, o transcript da conversa nova e a rota da conta ChatGPT fixa do motor.
/// As escolhas de plugins e skills da conversa: as pedidas e, na retomada, as que ela já tinha guardado.
pub async fn conversation_settings(host: &dyn OpenHost, spec: &SessionSpec, sid: &str, resume: bool) -> Result<Option<Value>, OpenError> {
    let settings = chosen_settings(host, spec, sid, resume).await?;
    Ok(with_hooks_off(settings, spec.hooks_off))
}

/// Por cima do que a conversa escolheu: o ajuste vale em toda subida, também na retomada.
pub fn with_hooks_off(settings: Option<Value>, hooks_off: bool) -> Option<Value> {
    if !hooks_off { return settings; }
    let mut settings = settings.filter(Value::is_object).unwrap_or_else(|| json!({}));
    settings["disableAllHooks"] = json!(true);
    Some(settings)
}

async fn chosen_settings(host: &dyn OpenHost, spec: &SessionSpec, sid: &str, resume: bool) -> Result<Option<Value>, OpenError> {
    if spec.customizations.is_none() && !resume { return Ok(None); }
    let effective_dir = spec.account.config_dir().map(str::to_owned).or_else(|| host.env().get("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()).cloned())
        .unwrap_or_else(|| host.home().join(".claude").to_string_lossy().into_owned());
    let settings = host.customizations(json!({"session_id": sid, "cwd": spec.cwd, "config_dir": effective_dir,
        "selection": spec.customizations, "resume": resume})).await?["settings"].clone();
    Ok(Some(settings).filter(|s| s.as_object().is_some_and(|o| !o.is_empty()) || spec.customizations.is_some()))
}

async fn claude_plan(host: &dyn OpenHost, spec: &SessionSpec, sid: &str, read_only: Option<&[String]>, initial_prompt: Option<&str>,
                     runtime: &Value, resume: bool) -> Result<(PaneSpec, String, Option<claude::EngineRoute>), OpenError> {
    let settings = conversation_settings(host, spec, sid, resume).await?;
    let route = engine_route(host, spec)?;
    let roots = claude::plugin_roots(host.home());
    let bridge = host.bridge();
    let key = host.new_bridge_key();
    let windows = host.terminal().windows;
    let settings_file = match settings.as_ref().filter(|s| windows && s.as_object().is_some_and(|o| !o.is_empty())) {
        Some(settings) => Some(claude::settings_file(host.home(), settings)
            .map_err(|e| OpenError::new(500, "erro_criacao_sessao", format!("as escolhas da conversa não foram gravadas: {e}")).because("choices_unwritten"))?),
        None => None,
    };
    let ctx = claude::ClaudeContext { plugin_roots: &roots, bridge: bridge.as_ref(), bridge_key: &key, runtime_config: runtime,
        memory_beta: hangar_memory::settings::enabled(&host.home().join(".hangar")),
        server_env: host.env(), settings: settings.as_ref(), settings_file: settings_file.as_deref(), read_only, windows, initial_prompt, engine_route: route.as_ref(),
        resume, allow_bypass: false };
    let pane = claude::pane(spec, sid, &ctx);
    let jsonl = claude::transcript(spec, sid, &host.server_projects()).to_string_lossy().into_owned();
    Ok((pane, jsonl, route))
}

/// A abertura usa o mesmo espelhamento da instalação, sem depender de outro processo.
async fn sync_skills(host: &dyn OpenHost) {
    let Some(repo) = host.backend_dir().and_then(|dir| dir.parent().map(Path::to_path_buf)) else {
        tracing::warn!("raiz da instalação ausente; skills não conferidas antes da abertura");
        return;
    };
    let mut env = crate::accounts::environment::AccountEnvironment::from_map(host.env().clone());
    env.home = host.home().to_path_buf();
    let prep = host.agent_prep();
    match tokio::task::spawn_blocking(move || prep.mirror_skills(&env, &repo)).await {
        Ok(errors) => for (source,error) in errors { tracing::warn!(%source,%error,"skills não conferidas antes da abertura"); },
        Err(error) => tracing::warn!(%error, "skills não conferidas antes da abertura"),
    }
}

/// A pasta de onde a worktree da sessão saiu, que a subida usa se a worktree for apagada
/// (`runtime::launch_cwd`).
pub(crate) fn worktree_origin(spec: &SessionSpec, meta: &mut Value) {
    if let Some(origin) = spec.worktree.as_ref().and_then(|w| w.origin.as_deref()) { meta["worktree_origin"] = json!(origin); }
}

/// A marca e o envelope da bancada no sidecar: toda subida sem terminal os lê de lá (`runtime::bench_isolation`).
pub(crate) fn bench_meta(spec: &SessionSpec, meta: &mut Value) {
    if let Some(env) = spec.bench_env { meta["bench_env"] = json!(env); }
    bench_isolation_meta(spec, meta);
}

pub(crate) fn bench_isolation_meta(spec: &SessionSpec, meta: &mut Value) {
    if let Some(isolation) = &spec.bench_isolation { meta["bench_isolation"] = json!(isolation); }
}

/// O sidecar do Claude sem terminal com os campos que o Python grava (`sessions.save`): os dois lados
/// ainda o leem, e um revert não pode reabrir a sessão em modo errado.
pub fn headless_sidecar(spec: &SessionSpec, sid: &str, previous_non_plan: Option<PermissionMode>, settings: Option<&Value>,
                    route: Option<&claude::EngineRoute>) -> Value {
    let (engine, context_window) = match &spec.account {
        Account::Engine { name, context_window, .. } => (Some(name.clone()), *context_window),
        _ => (None, None),
    };
    let mut meta = json!({
        "name": spec.name, "provider": "claude", "headless": true, "key": spec.key, "cwd": spec.cwd, "session_id": sid,
        "config_dir": spec.account.config_dir(), "engine": engine, "model": spec.model, "effort": spec.effort,
        "context_window": context_window, "permission_mode": spec.permission_mode.map(PermissionMode::name),
        "previous_non_plan": previous_non_plan.map(PermissionMode::name), "subagent_model": spec.subagent_model, "code_mode": spec.code_mode, "jev": spec.jev,
    });
    if let Some(tier) = spec.service_tier { meta["service_tier"] = json!(tier.name()); }
    worktree_origin(spec, &mut meta);
    if let Some(settings) = settings { meta["claude_settings"] = settings.clone(); }
    if let Account::Engine { binding: Some(binding), .. } = &spec.account { meta["engine_binding"] = json!(binding); }
    bench_meta(spec, &mut meta);
    if let Some(route) = route {
        meta["engine_account"] = json!(route.account);
        meta["engine_credential_id"] = json!(route.credential_id);
        meta["engine_account_base_url"] = json!(route.base_url);
    }
    meta
}

/// A linha da primeira mensagem na fila da sessão nova (`runtime/<key>.json`), carimbada antes da
/// conversa existir (`pre_transcript`, como o kick-off do bastão). Bloqueante.
fn enqueue_first(queue_dir: &Path, key: &str, name: &str, text: &str) -> std::io::Result<()> {
    use crate::runtime::queue::{Action, State, acquire_lease_within, open_observed_store};
    let runtime = queue_dir.join("runtime");
    let _lease = acquire_lease_within(&runtime.join(format!("{key}.lock")), Duration::from_secs(3))?;
    let mut store = open_observed_store(&runtime.join(format!("{key}.json")), queue_dir, State::new(key, 1, name, Vec::new()))?;
    let epoch_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let id = crate::mods::state::random_hex(16);
    store.exec(1, &format!("append:{id}"), crate::runtime::protocol::ClockSample { monotonic_s: 0.0, epoch_s },
        Action::Append { text: text.into(), delivered: false, ts: Some(epoch_s), pre_transcript: true, entry_id: Some(id) })?;
    Ok(())
}

fn first_queue_dir(host: &dyn OpenHost) -> PathBuf {
    crate::accounts::environment::AccountEnvironment::from_map(host.env().clone()).claude_base.join(".hangar-queue")
}

/// A tentativa que não gravou o sidecar não deixa a primeira mensagem na fila da chave dela, que ninguém mais abre.
async fn forget_first_prompt(host: &dyn OpenHost, spec: &SessionSpec, initial_prompt: Option<&str>) {
    if initial_prompt.is_none_or(str::is_empty) { return; }
    let (runtime, key) = (first_queue_dir(host).join("runtime"), spec.key.clone());
    let forgotten = tokio::task::spawn_blocking(move || {
        use crate::runtime::queue::{acquire_lease_within, discard};
        let _lease = acquire_lease_within(&runtime.join(format!("{key}.lock")), Duration::from_secs(3))?;
        discard(&runtime.join(format!("{key}.json")), &runtime, false)
    }).await.unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
    if let Err(error) = forgotten { tracing::warn!(kind = ?error.kind(), "a primeira mensagem ficou na fila da criação que falhou"); }
}

/// Coloca a primeira mensagem na fila durável antes do sidecar existir: quem sobe a sessão
/// (`wake`/`warm_codex`, subida do servidor ou próxima escrita) a entrega sem perda nem corrida.
async fn enqueue_first_prompt(host: &dyn OpenHost, spec: &SessionSpec, initial_prompt: Option<&str>, diary: &mut Diary) -> Result<(), OpenError> {
    let Some(text) = initial_prompt.filter(|p| !p.is_empty()) else { return Ok(()) };
    progress_step(&spec.name, "recado", json!({}));
    let queue_dir = first_queue_dir(host);
    let (key, name, text) = (spec.key.clone(), spec.name.clone(), text.to_owned());
    let queued = tokio::task::spawn_blocking(move || enqueue_first(&queue_dir, &key, &name, &text)).await
        .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
    if let Err(error) = queued {
        diary.refused("erro", "fila_nao_gravada", Some("sidecar_gravado"), Some(&error.kind().to_string()));
        return Err(OpenError::new(500, "erro_criacao_sessao", format!("a primeira mensagem não entrou na fila: {error}")).because("first_message_unqueued"));
    }
    Ok(())
}

/// Do `validar` ao `sessao.criada` do Claude sem terminal: grava a primeira mensagem, o registro e o
/// sidecar. O processo sobe depois (`OpenHost::wake`), pelo spec; com a reserva adotada, o sidecar já
/// aponta o cano vivo dela e a subida só conecta.
#[allow(clippy::too_many_arguments)]
async fn headless_life(host: &dyn OpenHost, spec: &mut SessionSpec, previous_non_plan: Option<PermissionMode>, initial_prompt: Option<&str>,
                       diary: &mut Diary, remember_provider: bool, resume: Option<&str>, adopting: Option<&mut super::adopt::Adopting>)
                       -> Result<(Option<String>, Vec<String>, Option<claude::EngineRoute>), OpenError> {
    diary.step("validar");
    // A resolução conferiu o nome antes de conta e worktree: outra sessão pode ter nascido desde então.
    // Sem pane, o multiplexador que não responde (ou não existe) não impede, como no `_create_headless`.
    let pane = terminal::presence(host.mux(), host.terminal(), &spec.name).await.0 == terminal::Presence::Present;
    if pane || sidecar_exists(host.home(), &spec.name) {
        diary.refused("aviso", "nome_ja_em_uso", None, None);
        return Err(name_in_use());
    }
    let left = host.leave_old_group(&spec.name).await?;
    // Depois do `--prep`: a configuração que ele mexeu entra na comparação com a da reserva.
    let mut adopting = match adopting {
        Some(adopting) if resume.is_none() => adopting.confirm(spec).await.then_some(adopting),
        _ => None,
    };
    // A reserva já roda com a chave e a conversa dela (estão no ambiente do processo): a sessão nasce nelas.
    // Retomada: o processo sobe com `--resume`, porque o transcript dessa conversa já existe.
    // Adotada, as escolhas da conversa são as que a reserva gravou ao nascer (o processo subiu com elas);
    // a comparação do spec garantiu a mesma seleção pedida.
    let (sid, settings) = match adopting.as_deref().and_then(super::adopt::Adopting::reserve) {
        Some(reserve) => { spec.key = reserve.key.clone(); (reserve.session_id.clone(), reserve.settings.clone()) }
        None => {
            let sid = resume.map_or_else(|| host.new_session_id(), str::to_owned);
            let settings = conversation_settings(host, spec, &sid, resume.is_some()).await?;
            (sid, settings)
        }
    };
    let route = engine_route(host, spec)?;
    spec.conversation = Some(sid.clone());
    diary.step("confiar_pasta");
    if let Err(error) = claude::pretrust_async(claude::claude_json(host.terminal(), host.home(), spec.account.config_dir()), spec.cwd.clone(), host.terminal().windows).await {
        diary.trust_failed(&error);
    }
    // Delimita `confiar_pasta` ao pretrust (como `criar_terminal` faz no caminho com terminal).
    diary.step("gravar_sidecar");
    // Antes do sidecar: depois dele o runtime pode adotar a sessão nova no meio da limpeza.
    host.release_name(&spec.name).await?;
    let mut meta = headless_sidecar(spec, &sid, previous_non_plan, settings.as_ref(), route.as_ref()).as_object().cloned().unwrap_or_default();
    if let Some(reserve) = adopting.as_deref().and_then(super::adopt::Adopting::reserve) {
        // O `cano` inteiro, como a subida grava: o `wake` acha o processo vivo e conecta sem subir outro.
        let cano = serde_json::to_value(&reserve.cano).map_err(|e| OpenError::new(500, "erro_criacao_sessao", format!("o processo da reserva não foi gravado: {e}")).because("prewarm_unwritten"))?;
        meta.insert("cano".into(), cano);
    }
    enqueue_first_prompt(host, spec, initial_prompt, diary).await?;
    if let Err(error) = persist(host, spec, diary, "sidecar_gravado", &host.home().join(".hangar/claude-headless"), &meta) {
        forget_first_prompt(host, spec, initial_prompt).await;
        return Err(error);
    }
    if let Some(adopting) = adopting.as_deref_mut() { adopting.adopted().await; }
    let jsonl = claude::transcript(spec, &sid, &host.server_projects()).to_string_lossy().into_owned();
    let born = Born { name: spec.name.clone(), provider: spec.provider, jsonl: Some(jsonl.clone()), conversation: spec.conversation.clone(), remember_provider, codex_terminal: None, restored: false, first_message: false };
    let mut warnings = left;
    warnings.extend(announce(host, spec, diary, &born, "sidecar_gravado").await);
    Ok((Some(jsonl), warnings, route))
}

/// O registro antes do que faz a sessão existir: sem ele ela não é reaberta nem reconhecida pela chave.
fn write_record(host: &dyn OpenHost, spec: &SessionSpec, diary: &mut Diary, stage: &'static str) -> Result<(), OpenError> {
    super::record::write(host.home(), spec).map_err(|error| {
        diary.refused("erro", "registro_nao_gravado", Some(stage), Some(&error.kind().to_string()));
        OpenError::new(500, "erro_criacao_sessao", format!("o registro da sessão não foi gravado: {error}")).because("record_unwritten")
    })?;
    if START_HIDDEN.try_with(|_| ()).is_ok() {
        let now = crate::state::monitor::wall_now();
        if let Err(error) = crate::session_visibility::store::set_hidden(host.home(), &spec.key, true, now) {
            tracing::warn!(code = "scheduled_hidden_mark_failed", key = %spec.key, %error, "marca de oculta na abertura agendada não gravada");
            diary.refused("erro", "marca_oculta_nao_gravada", Some(stage), Some(&error.kind().to_string()));
            forget_record(host, &spec.key);
            return Err(OpenError::new(
                500,
                "scheduled_hidden_mark_failed",
                format!("a marca de sessão oculta não foi gravada: {error}"),
            )
            .because("hidden_mark_unwritten"));
        }
    }
    Ok(())
}

fn forget_record(host: &dyn OpenHost, key: &str) {
    if let Err(error) = remove_record(host.home(), key) {
        tracing::warn!(kind = ?error.kind(), "registro da abertura que não nasceu ficou para trás");
    }
}

/// Registro e sidecar da sessão sem terminal; o sidecar que não grava leva o registro junto.
fn persist(host: &dyn OpenHost, spec: &SessionSpec, diary: &mut Diary, stage: &'static str, dir: &Path,
           meta: &crate::runtime::codex_sidecar::Meta) -> Result<(), OpenError> {
    // A sessão que volta já tem registro: sem ele, o Reabrir não teria o que ler.
    let previous = super::record::read(host.home(), &spec.key).ok().flatten();
    write_record(host, spec, diary, stage)?;
    crate::runtime::codex_sidecar::put(dir, &spec.name, meta).map_err(|error| {
        diary.refused("erro", "sidecar_nao_gravado", Some(stage), Some(&error.kind().to_string()));
        match previous {
            Some(previous) => if let Err(error) = super::record::write(host.home(), &previous) {
                tracing::warn!(session = %spec.name, kind = ?error.kind(), "o registro anterior da sessão não voltou");
            },
            None => forget_record(host, &spec.key),
        }
        OpenError::new(500, "erro_criacao_sessao", format!("o arquivo da sessão não foi gravado: {error}")).because("sidecar_unwritten")
    })
}

async fn announce(host: &dyn OpenHost, spec: &SessionSpec, diary: &mut Diary, born: &Born, stage: &str) -> Vec<String> {
    let mut warnings = host.born(born).await;
    if let Err(error) = super::record::confirm_binding(host.home(), spec) {
        tracing::warn!(kind = ?error.kind(), "vínculo da conversa não gravado no Arquivo");
        warnings.push("A sessão abriu, mas o vínculo da conversa não foi gravado no Arquivo.".into());
    }
    diary.events.push(json!({"evento": "sessao.criada", "nivel": "ok", "sessao": spec.name, "provider": spec.provider.name(),
        "etapa": stage, "operacao": diary.op}));
    warnings
}

/// O nome que a resolução conferiu pode ter ganhado um pane desde então.
async fn name_still_free(host: &dyn OpenHost, spec: &SessionSpec, diary: &mut Diary) -> Result<(), OpenError> {
    match terminal::presence(host.mux(), host.terminal(), &spec.name).await {
        (terminal::Presence::Absent, _) => Ok(()),
        (terminal::Presence::Present, _) => {
            diary.refused("aviso", "nome_ja_em_uso", None, None);
            Err(name_in_use())
        }
        (terminal::Presence::Unknown, stderr) => Err(mux_unavailable(&stderr)),
    }
}

/// O Antigravity sem terminal: o sidecar (`antigravity-sessions/`) e o registro; a primeira mensagem vai à fila
/// durável e o processo sobe pelo `wake` logo depois, como o Claude sem terminal. O `agy acp` só sabe a conversa
/// depois do `session/new`; a retomada já nasce nela.
async fn antigravity_headless_life(host: &dyn OpenHost, spec: &mut SessionSpec, initial_prompt: Option<&str>, diary: &mut Diary,
                                   remember_provider: bool, resume: Option<&str>) -> Result<(Option<String>, Vec<String>), OpenError> {
    diary.step("validar");
    if sidecar_exists(host.home(), &spec.name) {
        diary.refused("aviso", "nome_ja_em_uso", None, None);
        return Err(name_in_use());
    }
    name_still_free(host, spec, diary).await?;
    let mut warnings = host.leave_old_group(&spec.name).await?;
    spec.conversation = resume.map(str::to_owned);
    diary.step("confiar_pasta");
    agents::agy_pretrust_async(host.agent_prep(), host.home(), host.env(), &spec.account, &spec.cwd).await;
    diary.step("gravar_sidecar");
    host.release_name(&spec.name).await?;
    enqueue_first_prompt(host, spec, initial_prompt, diary).await?;
    let account = agents::agy_account(&spec.account);
    let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let mut meta = json!({"name": spec.name, "provider": "antigravity", "headless": true, "key": spec.key, "cwd": spec.cwd,
        "gemini_home": account.gemini_home, "brain_dir": account.brain_dir(host.home()), "conversation_id": resume,
        "model": spec.model, "permission_mode": spec.permission_mode.unwrap_or(PermissionMode::Manual).name(), "jev": spec.jev, "created": created});
    worktree_origin(spec, &mut meta);
    bench_isolation_meta(spec, &mut meta);
    let meta = meta.as_object().cloned().unwrap_or_default();
    if let Err(error) = persist(host, spec, diary, "sidecar_gravado", &crate::runtime::antigravity_sidecar::dir(host.home()), &meta) {
        forget_first_prompt(host, spec, initial_prompt).await;
        return Err(error);
    }
    let jsonl = resume.and_then(|id| account.transcript_path(host.home(), id)).map(|p| p.to_string_lossy().into_owned());
    let born = Born { name: spec.name.clone(), provider: spec.provider, jsonl: jsonl.clone(), conversation: spec.conversation.clone(), remember_provider, codex_terminal: None, restored: false, first_message: false };
    warnings.extend(announce(host, spec, diary, &born, "sidecar_gravado").await);
    Ok((jsonl, warnings))
}

/// O OpenCode, com ou sem terminal: o sidecar (`opencode-sessions/`), o registro e a primeira mensagem na fila durável.
/// A conversa nova nasce antes de tudo, porque o id é do OpenCode e nomeia o espelho; o terminal abre depois dela.
async fn opencode_life(host: &dyn OpenHost, spec: &mut SessionSpec, initial_prompt: Option<&str>, diary: &mut Diary,
                       remember_provider: bool, resume: Option<&str>, restore: bool) -> Result<(String, Vec<String>), OpenError> {
    diary.step("validar");
    if sidecar_exists(host.home(), &spec.name) {
        diary.refused("aviso", "nome_ja_em_uso", None, None);
        return Err(name_in_use());
    }
    if resume.is_some_and(|id| !hangar_opencode::client::valid_id("ses_", id)) {
        return Err(creation("session_id invalido").because("session_id_invalid"));
    }
    name_still_free(host, spec, diary).await?;
    let conversation = match resume {
        Some(id) => {
            host.opencode_check().await?;
            id.to_owned()
        }
        None => {
            diary.step("criar_conversa");
            let created = host.opencode_conversation(spec).await?;
            // O serviço pode ter demorado a subir, e um terminal com este nome nascido no meio não é desta sessão.
            name_still_free(host, spec, diary).await?;
            created
        }
    };
    let mut warnings = if restore { Vec::new() } else { host.leave_old_group(&spec.name).await? };
    spec.conversation = Some(conversation.clone());
    diary.step("gravar_sidecar");
    if !restore { host.release_name(&spec.name).await?; }
    enqueue_first_prompt(host, spec, initial_prompt, diary).await?;
    let mut meta = super::opencode::sidecar(spec);
    // A fila só entrega o que chegou depois de `created`: a sessão que volta mantém o dela, com o que já esperava.
    if restore { meta["created"] = json!(spec.created_at); }
    // A conversa que já existe tem modelo e agente dela: o escolhido agora precisa ser trocado nela.
    if resume.is_some() && (spec.model.is_some() || spec.permission_mode.is_some()) { meta["apply_choices"] = json!(true); }
    let meta = meta.as_object().cloned().unwrap_or_default();
    if let Err(error) = persist(host, spec, diary, "sidecar_gravado", &crate::runtime::opencode_sidecar::dir(host.home()), &meta) {
        forget_first_prompt(host, spec, initial_prompt).await;
        return Err(error);
    }
    let jsonl = crate::runtime::opencode_launch::mirror_path(host.home(), &conversation).to_string_lossy().into_owned();
    let born = Born { name: spec.name.clone(), provider: spec.provider, jsonl: Some(jsonl.clone()), conversation: Some(conversation), remember_provider, codex_terminal: None, restored: restore, first_message: false };
    warnings.extend(announce(host, spec, diary, &born, "sidecar_gravado").await);
    if spec.surface == Surface::Terminal {
        diary.step("criar_terminal");
        if let Err(reason) = host.opencode_terminal(&spec.name).await { warnings.push(format!("o terminal não abriu, e a conversa segue no chat: {reason}")); }
    }
    Ok((jsonl, warnings))
}

/// O Codex sem terminal: grava a primeira mensagem na fila durável, o registro e o sidecar; o processo
/// sobe em segundo plano logo depois (`OpenHost::warm_codex`), como o `wake` do Claude sem terminal.
async fn codex_headless_life(host: &dyn OpenHost, spec: &mut SessionSpec, codex_home: &str, initial_prompt: Option<&str>, diary: &mut Diary,
                             remember_provider: bool, resume: Option<&str>) -> Result<Vec<String>, OpenError> {
    spec.conversation = resume.map(str::to_owned);
    diary.step("validar");
    name_still_free(host, spec, diary).await?;
    let mut warnings = host.leave_old_group(&spec.name).await?;
    diary.step("confiar_pasta");
    super::codex::pretrust(Path::new(codex_home), &spec.cwd);
    // Delimita `confiar_pasta` ao pretrust (como `criar_terminal` faz no caminho com terminal).
    diary.step("gravar_sidecar");
    host.release_name(&spec.name).await?;
    enqueue_first_prompt(host, spec, initial_prompt, diary).await?;
    let mut meta = super::codex::headless_sidecar(spec, codex_home);
    // A thread que já existe: a subida a retoma (`thread/resume`) em vez de abrir outra.
    if let Some(thread) = resume { meta.insert("thread_id".into(), json!(thread)); }
    if let Err(error) = persist(host, spec, diary, "sidecar_gravado", &crate::runtime::codex_sidecar::dir(host.home()), &meta) {
        forget_first_prompt(host, spec, initial_prompt).await;
        return Err(error);
    }
    let born = Born { name: spec.name.clone(), provider: spec.provider, jsonl: None, conversation: spec.conversation.clone(), remember_provider, codex_terminal: None, restored: false, first_message: false };
    warnings.extend(announce(host, spec, diary, &born, "sidecar_gravado").await);
    Ok(warnings)
}

/// Do `validar` ao `sessao.criada`: o pane e o que muda em volta dele.
#[allow(clippy::too_many_arguments)]
async fn terminal_life(host: &dyn OpenHost, spec: &mut SessionSpec, read_only: Option<&[String]>, initial_prompt: Option<&str>, diary: &mut Diary,
                       remember_provider: bool, runtime: &Value, codex_home: Option<&str>, resume: Option<&str>,
                       fork: Option<&(String, String)>, restore: bool, orphan: Option<&super::fallen_store::Fallen>) -> Result<(Option<String>, Vec<String>, Option<claude::EngineRoute>), OpenError> {
    diary.step("validar");
    let claude = spec.provider == AgentProvider::Claude;
    if matches!(spec.provider, AgentProvider::Pi | AgentProvider::Kimi | AgentProvider::Antigravity) { sync_skills(host).await; }
    // A resolução conferiu o nome antes de conta e worktree: outro pane pode ter nascido desde então.
    name_still_free(host, spec, diary).await?;
    let mut warnings = if restore { Vec::new() } else { host.leave_old_group(&spec.name).await? };
    diary.step("preparar_comando");
    // A mudança de máquina pede o fork do Pi só para a conversa nova: retomada e restauração seguem o id gravado.
    let fork = fork.filter(|_| spec.provider == AgentProvider::Pi && resume.is_none());
    let sid = match (resume, fork) {
        (Some(id), _) => id.to_owned(),
        (None, Some((_, id))) => id.clone(),
        (None, None) => host.new_session_id(),
    };
    if claude && restore && spec.service_tier.is_some() {
        // A restauração não passa pela resolução: a velocidade salva que perdeu o suporte cai aqui.
        let (env, saved, handle) = (host.env().clone(), spec.clone(), tokio::runtime::Handle::current());
        spec.service_tier = tokio::task::spawn_blocking(move || {
            let facts = super::facts::LocalFacts::new(crate::accounts::environment::AccountEnvironment::from_map(env), handle);
            claude::relaunch_tier(&saved, &facts)
        }).await.map_err(|_| creation("a velocidade da sessão não pôde ser conferida").because("service_tier_unchecked"))?;
    }
    let (pane, jsonl, route) = if claude {
        let (pane, jsonl, route) = claude_plan(host, spec, &sid, read_only, initial_prompt, runtime, resume.is_some()).await?;
        (pane, Some(jsonl), route)
    } else if let Some(home) = codex_home {
        let launcher = super::codex::launcher_program(host.home(), host.terminal().windows);
        super::codex::require_launcher(host.env(), launcher.as_deref())?;
        // A TUI abre a thread: o prompt inicial vai no comando do pane.
        let mut launch = super::codex::creation(spec, home, initial_prompt);
        launch.resume = resume.map(str::to_owned);
        launch.launcher = launcher;
        // O rollout só nasce com a TUI, num caminho que não se deriva do cwd: nada a semear.
        (super::codex::pane(&spec.name, &spec.key, &launch, spec.jev, runtime, read_only, host.terminal().windows, host.env())?, None, None)
    } else {
        let ctx = agents::AgentContext { home: host.home(), server_env: host.env(), runtime_config: runtime, read_only,
            windows: host.terminal().windows };
        let conversation = match (resume, fork) {
            (Some(id), _) => Conversation::Resume(id),
            (None, Some((from, _))) => Conversation::Fork { from, id: &sid },
            (None, None) => Conversation::New(&sid),
        };
        // O transcript nasce no 1º turno, num layout próprio: nada a semear.
        (agents::pane(spec, conversation, &ctx)?, None, None)
    };
    if let Some(fallen) = orphan {
        super::orphans::end(host.home(), &spec.name, fallen).await
            .map_err(|code| OpenError::new(409, code, "a sessão anterior não pôde ser encerrada"))?;
    }
    // O Kimi e o Antigravity novos e o Codex só sabem a conversa depois da TUI (bilhete, sidecar).
    spec.conversation = match spec.provider {
        AgentProvider::Kimi | AgentProvider::Antigravity | AgentProvider::Codex => resume.map(str::to_owned),
        _ => Some(sid.clone()),
    };
    diary.step("confiar_pasta");
    match spec.provider {
        AgentProvider::Claude => if let Err(error) = claude::pretrust_async(claude::claude_json(host.terminal(), host.home(), spec.account.config_dir()),
            spec.cwd.clone(), host.terminal().windows).await { diary.trust_failed(&error); },
        AgentProvider::Kimi => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
            let kimi = agents::kimi_home(host.home(), host.env());
            agents::kimi_pretrust(&kimi, &spec.cwd, now);
            host.agent_prep().kimi_rules(host.home(), &kimi);
        }
        AgentProvider::Antigravity => agents::agy_pretrust_async(host.agent_prep(), host.home(), host.env(), &spec.account, &spec.cwd).await,
        AgentProvider::Codex => {
            super::codex::pretrust(Path::new(codex_home.unwrap_or_default()), &spec.cwd);
        }
        _ => {}
    }
    diary.step("criar_terminal");
    if !restore { host.release_name(&spec.name).await?; }
    // A sessão que volta já tem registro (plugins, worktree, criadora): a falha do pane o devolve como estava.
    let previous = restore.then(|| super::record::read(host.home(), &spec.key).ok().flatten()).flatten();
    write_record(host, spec, diary, "criar_terminal")?;
    // O Claude e o Codex levam o prompt no comando; os outros, na fila.
    let queued = match initial_prompt.filter(|p| !claude && codex_home.is_none() && !p.is_empty()) {
        None => None,
        Some(text) => {
            progress_step(&spec.name, "recado", json!({}));
            let base = host.server_projects().parent().map(Path::to_path_buf).unwrap_or_default();
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
            match agents::queue_initial_prompt(&base, &spec.name, text, now) {
                Ok(path) => Some(path),
                Err(error) => {
                    diary.refused("erro", "prompt_inicial_nao_gravado", Some("criar_terminal"), Some(&error.kind().to_string()));
                    forget_record(host, &spec.key);
                    return Err(OpenError::new(500, "erro_criacao_sessao", format!("o prompt inicial não entrou na fila: {error}")).because("first_message_unqueued"));
                }
            }
        }
    };
    // No Windows o do Claude vai na fila da chave, que a adoção abre (`claude::pane` não o põe no comando).
    let queue_dir = host.server_projects().parent().map(|base| base.join(".hangar-queue")).unwrap_or_default();
    let first_message = initial_prompt.filter(|p| claude && host.terminal().windows && !p.is_empty());
    if let Some(text) = first_message {
        progress_step(&spec.name, "recado", json!({}));
        if let Err(error) = crate::runtime::claude_terminal::queue_first_message(&queue_dir, &spec.key, &spec.name, text) {
            diary.refused("erro", "prompt_inicial_nao_gravado", Some("criar_terminal"), Some(error.code.as_str()));
            forget_record(host, &spec.key);
            return Err(OpenError::new(500, "erro_criacao_sessao", format!("o prompt inicial não entrou na fila: {}", error.message)).because("first_message_unqueued"));
        }
    }
    // O prompt passado no comando pode aparecer no transcript antes da confirmação do pane.
    let in_command = (claude && !host.terminal().windows) || codex_home.is_some();
    let initial = if spec.provider == AgentProvider::Antigravity && !restore && resume.is_none() && queued.is_none() {
        Some(crate::telemetry_hooks::terminal::new_antigravity(&spec.name, &spec.key))
    } else {
        initial_prompt.filter(|p| in_command && !p.is_empty())
            .map(|text| crate::telemetry_hooks::terminal::initial(&spec.name, text))
    };
    if let Err(error) = terminal::spawn(host.mux(), host.terminal(), &pane).await {
        // O stderr é saída crua: fica no log privado, num campo que o relatório não leva.
        tracing::warn!(code = error.code, stderr = %error.stderr, "terminal da sessão não criado");
        diary.refused("erro", error.code, Some("criar_terminal"), None);
        if error.code == terminal::UNCERTAIN {
            return Err(OpenError::new(504, UNCERTAIN, "o tmux não respondeu e a sessão pode ter nascido; confira a lista antes de tentar de novo"));
        }
        let undone = match &previous {
            Some(previous) => super::record::write(host.home(), previous),
            None => remove_record(host.home(), &spec.key),
        };
        if let Err(error) = undone {
            tracing::warn!(kind = ?error.kind(), "registro da abertura que não nasceu não voltou ao de antes");
        }
        if let Some(path) = &queued && let Err(error) = std::fs::remove_file(path) {
            tracing::warn!(kind = ?error.kind(), "prompt inicial da abertura que não nasceu ficou na fila");
        }
        if first_message.is_some() && let Err(error) = crate::runtime::claude_terminal::forget_first_message(&queue_dir, &spec.key) {
            tracing::warn!(kind = ?error.kind(), "prompt inicial da abertura que não nasceu ficou na fila");
        }
        return Err(terminal_refused(&error));
    }
    if let Some(initial) = initial { initial.commit(); }
    diary.step("limpar_estado_anterior");
    let born = Born { name: spec.name.clone(), provider: spec.provider, jsonl: jsonl.clone(), conversation: spec.conversation.clone(), remember_provider, codex_terminal: codex_home.map(str::to_owned), restored: restore,
        first_message: first_message.is_some() };
    warnings.extend(announce(host, spec, diary, &born, "terminal_criado").await);
    Ok((jsonl, warnings, route))
}

#[cfg(test)]
mod telemetry_tests {
    use super::*;

    fn spec() -> SessionSpec {
        SessionSpec {
            version: super::super::SPEC_VERSION, key: "k".into(), name: "minha-sessao".into(), cwd: "/x".into(), provider: AgentProvider::Claude,
            surface: Surface::Terminal, account: Account::Engine { name: "meu-motor".into(), account: None, config_dir: None, context_window: None,
                binding: None, context_window_unknown: false },
            account_source: super::super::AccountSource::Default, model: Some("opus".into()), effort: Some("high".into()), service_tier: None,
            permission_mode: Some(PermissionMode::BypassPermissions), subagent_model: None, customizations: None, jev: false, code_mode: false,
            read_only: false, worktree: None, creator: None, created_at: 1.0, conversation: None,
            name_auto: None, rename_suggestion: None, rename_weak_at: None, rename_dismissed: false, description: None, description_suggestion: None, description_auto_done: false, hooks_off: false,
            auto_continue_off: false,
            scheduled_task: None,
            bench_env: None,
            bench_isolation: None,
        }
    }

    /// A resposta da abertura da bancada diz o ambiente pedido e, no Codex limpo, o que ficou ligado e o que saiu além.
    #[test]
    fn the_bench_open_answer_says_what_the_clean_environment_left_on() {
        let codex_home = tempfile::tempdir().unwrap();
        std::fs::write(codex_home.path().join("AGENTS.override.md"), "global").unwrap();
        let home = codex_home.path().to_str().unwrap();
        let codex = |bench_env| SessionSpec { provider: AgentProvider::Codex, account: Account::Codex { account_id: "default".into() },
            surface: Surface::Headless, bench_env, ..spec() };
        let body = created_body(&codex(Some(super::super::BenchEnv::Clean)), None, Vec::new(), None, Some(home), None);
        assert_eq!((&body["bench_env"], &body["env_left_on"], &body["env_removed"]),
            (&json!("clean"), &json!(["codex_global_instructions"]), &json!(["codex_project_hooks"])));
        let claude = SessionSpec { bench_env: Some(super::super::BenchEnv::Clean), surface: Surface::Headless, account: Account::Default, ..spec() };
        let body = created_body(&claude, None, Vec::new(), None, None, None);
        assert_eq!((&body["env_left_on"], &body["env_removed"]), (&json!([]), &json!([])), "o Claude limpo desliga tudo o que é do usuário");
        let user = created_body(&codex(Some(super::super::BenchEnv::User)), None, Vec::new(), None, Some(home), None);
        assert_eq!(user["bench_env"], json!("user"));
        assert!(user.get("env_left_on").is_none());
        assert!(created_body(&codex(None), None, Vec::new(), None, Some(home), None).get("bench_env").is_none());
    }

    /// A resposta da criação diz a conta, o modelo e o esforço com que a sessão abriu, para quem registra o que abriu.
    #[test]
    fn the_open_answer_says_the_account_model_and_effort_that_opened() {
        let codex = SessionSpec { provider: AgentProvider::Codex, account: Account::Codex { account_id: "work".into() }, ..spec() };
        let body = created_body(&codex, None, Vec::new(), None, None, None);
        assert_eq!((&body["codex_account"], &body["model"], &body["effort"]), (&json!("work"), &json!("opus"), &json!("high")));
        let claude = SessionSpec { account: Account::Claude { config_dir: "/h/.claude-b".into() }, model: None, effort: None, ..spec() };
        let body = created_body(&claude, None, Vec::new(), None, None, None);
        assert_eq!((&body["config_dir"], &body["codex_account"], &body["model"]), (&json!("/h/.claude-b"), &Value::Null, &Value::Null));
        let agy_extra = SessionSpec { provider: AgentProvider::Antigravity, account: Account::Antigravity { gemini_home: Some("/h/.antigravity-sec".into()) }, ..spec() };
        let body = created_body(&agy_extra, None, Vec::new(), None, None, None);
        assert_eq!(body["config_dir"], json!("/h/.antigravity-sec"));
        let agy_default = SessionSpec { provider: AgentProvider::Antigravity, account: Account::Antigravity { gemini_home: None }, ..spec() };
        let body = created_body(&agy_default, None, Vec::new(), None, None, None);
        assert_eq!(body["config_dir"], Value::Null);
    }

    #[test]
    fn telemetry_session_opened_counts_the_owner_only() {
        use hangar_telemetry::events::Event;
        let home = tempfile::tempdir().unwrap();
        let telemetry = crate::telemetry_hooks::test_telemetry(home.path(), true);
        let guest = OpenCaller::Guest { root: "/x".into(), asks_approval: false };
        let opening = || Opening { restore: false, prewarm: false, opened_by: opened_by(false, true), took: Duration::from_millis(50) };
        count_opened(Some(&*telemetry), &guest, &spec(), opening());
        assert!(telemetry.counters().is_empty(), "abertura de convidado não conta");
        count_opened(Some(&*telemetry), &OpenCaller::Owner, &spec(), opening());
        let counters = telemetry.counters();
        assert_eq!(counters.len(), 1);
        assert_eq!(counters[0].event, Event::SessionOpened.as_str());
        assert_eq!((counters[0].dims["model"].as_str(), counters[0].dims["permission"].as_str()), ("engine", "bypass_permissions"));
        assert_eq!(counters[0].dims["opened_by"].as_str(), "agent", "criadora na abertura é agente");
        assert!(counters[0].dims.values().all(|v| !v.contains("motor") && !v.contains("minha-sessao")));
    }

    #[test]
    fn telemetry_session_open_failed_counts_the_owner_only() {
        let home = tempfile::tempdir().unwrap();
        let telemetry = crate::telemetry_hooks::test_telemetry(home.path(), true);
        let in_use = OpenError::new(409, "erro_nome_em_uso", "x");
        count_open_failed(Some(&*telemetry), &OpenCaller::Guest { root: "/x".into(), asks_approval: false }, "claude", &in_use, "s", Vec::new());
        assert!(telemetry.counters().is_empty(), "falha de convidado não conta");
        count_open_failed(Some(&*telemetry), &OpenCaller::Owner, "claude", &in_use, "s", Vec::new());
        assert_eq!(telemetry.counters().len(), 1);
    }

    #[test]
    fn a_refused_terminal_never_shows_the_raw_output() {
        for code in [hangar_terminal_launch::SCOPE_UNIT_MISSING, "terminal_nao_criado"] {
            let refused = terminal_refused(&hangar_terminal_launch::SpawnError { code, stderr: "Unit run-p1-i1.scope not found.".into() });
            assert_eq!((refused.status, refused.code), (409, Some("erro_criacao_sessao")));
            assert!(!refused.msg.contains("run-p1-i1"), "{code}: {}", refused.msg);
        }
    }

    #[test]
    fn telemetry_session_open_failed_carries_the_creation_cause() {
        let home = tempfile::tempdir().unwrap();
        let telemetry = crate::telemetry_hooks::test_telemetry(home.path(), true);
        let tmux = creation("falha ao criar sessao no tmux").because("tmux_new_session_failed");
        count_open_failed(Some(&*telemetry), &OpenCaller::Owner, "claude", &tmux, "s", failure_ctx(&spec()));
        // Causa só vale com o código de criação.
        count_open_failed(Some(&*telemetry), &OpenCaller::Owner, "claude", &name_in_use().because("tmux_new_session_failed"), "s", Vec::new());
        let mut causes = crate::telemetry_hooks::counted(&telemetry, hangar_telemetry::events::Event::SessionOpenFailed, "cause");
        causes.sort();
        assert_eq!(causes, [("none".to_owned(), 1), ("tmux_new_session_failed".to_owned(), 1)]);
        for (key, value) in failure_ctx(&spec()) {
            assert_eq!(hangar_telemetry::events::closed(hangar_telemetry::events::CONTEXT, key, &value).as_deref(), Some(value.as_str()), "{key}");
        }
        assert_eq!(failure_ctx(&spec())[2].1, "engine", "motor nunca sai pelo nome");
    }
}

#[cfg(test)]
mod fresh_tests {
    use std::{path::Path, process::Command};

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// `remote.git` com dois commits em `main` e `here`, o clone que ficou no primeiro e já buscou o segundo.
    fn behind() -> (tempfile::TempDir, std::path::PathBuf, String) {
        let base = tempfile::tempdir().unwrap();
        let (remote, there, here) = (base.path().join("remote.git"), base.path().join("there"), base.path().join("here"));
        git(base.path(), &["init", "--bare", "-b", "main", &remote.to_string_lossy()]);
        git(base.path(), &["clone", &remote.to_string_lossy(), &there.to_string_lossy()]);
        std::fs::write(there.join("a.txt"), "1").unwrap();
        git(&there, &["add", "a.txt"]);
        git(&there, &["commit", "-m", "um"]);
        git(&there, &["push", "origin", "HEAD:main"]);
        git(base.path(), &["clone", &remote.to_string_lossy(), &here.to_string_lossy()]);
        std::fs::write(there.join("a.txt"), "2").unwrap();
        git(&there, &["commit", "-am", "dois"]);
        git(&there, &["push", "origin", "HEAD:main"]);
        git(&here, &["fetch"]);
        let tip = git(&there, &["rev-parse", "HEAD"]);
        (base, here, tip)
    }

    #[test]
    fn a_clean_folder_on_the_branch_moves_to_what_the_remote_has() {
        let (_base, here, tip) = behind();
        assert_eq!(super::fresh_update(&here, "main", false).unwrap(), None);
        assert_eq!(git(&here, &["rev-parse", "HEAD"]), tip);
    }

    #[test]
    fn a_folder_with_work_from_there_refuses_the_session_and_keeps_the_work() {
        let (_base, here, tip) = behind();
        std::fs::write(here.join("a.txt"), "trabalho de lá").unwrap();
        let error = super::fresh_update(&here, "main", false).unwrap_err();
        assert_eq!((error.status, error.code), (409, Some("placement_branch_busy")));
        assert_ne!(git(&here, &["rev-parse", "HEAD"]), tip);
        assert_eq!(std::fs::read_to_string(here.join("a.txt")).unwrap(), "trabalho de lá");
    }

    #[test]
    fn a_branch_with_its_own_commits_stays_with_a_warning() {
        let (_base, here, tip) = behind();
        std::fs::write(here.join("b.txt"), "só aqui").unwrap();
        git(&here, &["add", "b.txt"]);
        git(&here, &["commit", "-m", "só aqui"]);
        let own = git(&here, &["rev-parse", "HEAD"]);
        let warning = super::fresh_update(&here, "main", true).unwrap().expect("aviso");
        assert!(warning.contains("origin/main"), "{warning}");
        assert_eq!(git(&here, &["rev-parse", "HEAD"]), own);
        assert_ne!(own, tip);
    }

    #[test]
    fn the_new_branch_starts_from_the_remote_of_the_base() {
        let (_base, here, _) = behind();
        assert_eq!(super::remote_base(&here, Some("main")).as_deref(), Some("origin/main"));
        assert_eq!(super::remote_base(&here, Some("origin/main")).as_deref(), Some("origin/main"));
        assert_eq!(super::remote_base(&here, None), None);
    }
}
