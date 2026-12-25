//! Claude com terminal adotado pelo Rust: o pane da sessão vira entrada no runtime na primeira escrita
//! (ou na subida, quando já tinha fila), sem o Python registrar antes (`resolve_binding`/`prepare_session`
//! de lá). A chave da fila é a `CP_SESSION_KEY` do pane, a do spec; pane sem ela (aberto antes do
//! registro) fica com a chave da fila que o Python já tinha dado a esta vida, ou ganha uma agora, gravada
//! no ambiente da sessão do multiplexador para a próxima adoção achar a mesma.
use super::codex_terminal::Watcher;
use super::gateway::RuntimeRegistry;
use super::protocol::RuntimeError;
use super::terminal::TerminalTarget;
use crate::list::mux::Pane;
use crate::list::procs::{ProcessView, SystemProcs};
use crate::terminal_facts::TerminalMetadata;
use crate::terminal_input::TerminalBinding;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn refused(code: &str, message: &str) -> RuntimeError { RuntimeError::new(code, message) }

/// Opções que o wrapper do Hangar põe antes dos argumentos de quem chamou (`_WRAPPER_OPTIONS`).
const WRAPPER_OPTIONS: [&str; 2] = ["--session-id", "--plugin-dir"];

/// `_claude_login`: `claude auth`, `login` ou `setup-token` não são conversa.
pub(crate) fn login(argv: &[String]) -> bool {
    let mut rest = argv.get(1..).unwrap_or_default();
    while let Some(first) = rest.first().filter(|a| WRAPPER_OPTIONS.iter().any(|o| a.starts_with(o))) {
        rest = rest.get(if first.contains('=') { 1 } else { 2 }..).unwrap_or_default();
    }
    rest.first().is_some_and(|a| matches!(a.as_str(), "auth" | "login" | "setup-token"))
}

/// O alvo da sessão no multiplexador: `=nome` casa exato; o psmux não aceita o `=` nesses comandos.
pub(super) fn session_target(name: &str) -> String { if cfg!(windows) { name.to_owned() } else { format!("={name}") } }

/// A chave lida do ambiente da sessão (`show-environment`); ausente = `None`.
pub(super) fn session_key(output: &str) -> Option<String> {
    let value = output.lines().find_map(|line| line.trim().strip_prefix("CP_SESSION_KEY="))?;
    super::codex_terminal::valid_key(value).then(|| value.to_owned())
}

/// A chave que o Python deu a esta vida do pane (o `_binding` gravado na fila), para a fila dela não
/// ficar órfã na primeira adoção pelo Rust. Propaga erro de banco/E/S para nunca fabricar chave nova
/// enquanto a busca estiver indisponível.
fn legacy_key(queue_dir: &Path, name: &str, pane: &str, created: u64) -> std::io::Result<Option<String>> {
    let matches_binding = |runtime_state: &Value| {
        let binding = &runtime_state["_binding"];
        let terminal = &binding["meta"]["terminal"];
        (binding["name"] == name && binding["headless"] == false && terminal["pane"] == pane && terminal["created"] == created)
            .then(|| binding["key"].as_str().filter(|k| super::codex_terminal::valid_key(k)).map(str::to_owned))
            .flatten()
    };
    let runtime_dir = queue_dir.join("runtime");
    let states = super::queue::list_runtime_states(&runtime_dir)?;
    if let Some(key) = states.into_iter().find_map(|(_, state)| matches_binding(&state.runtime_state)) {
        return Ok(Some(key));
    }
    let entries = match std::fs::read_dir(&runtime_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") { continue; }
        // Slot já migrado para o SQLite WAL tem precedência; nunca ressuscitar `_binding` de JSON residual.
        if super::queue::load_state_sqlite(&path)?.is_some() { continue; }
        let Ok(raw) = super::queue::read_replaced(&path) else { continue };
        let Ok(state) = serde_json::from_slice::<Value>(&raw) else { continue };
        if let Some(key) = matches_binding(&state["runtime_state"]) {
            return Ok(Some(key));
        }
    }
    Ok(None)
}

/// Geração gravada na fila da chave; sem fila, a primeira.
fn generation(state_path: &Path) -> Result<u64, RuntimeError> {
    match super::queue::state_generation(state_path) {
        Ok(None) => Ok(1),
        Ok(Some(generation)) => Ok(generation),
        Err(error) => Err(refused("queue_io", &format!("fila da sessão inacessível: {:?}", error.kind()))),
    }
}

/// Prompt inicial do Claude com terminal no Windows: entra na fila da chave antes de o pane nascer, porque o
/// comando do psmux não leva texto livre (o PowerShell corta na primeira aspa dupla). Bloqueante.
pub(crate) fn queue_first_message(queue_dir: &Path, key: &str, name: &str, text: &str) -> Result<(), RuntimeError> {
    super::codex_terminal::queue_before_adoption(queue_dir, key, name, text)
}

/// O pane que não nasceu leva junto a fila com o prompt inicial. Bloqueante.
pub(crate) fn forget_first_message(queue_dir: &Path, key: &str) -> std::io::Result<()> {
    let (state, lease) = super::codex_terminal::queue_files(queue_dir, key);
    let _lease = super::codex_terminal::lease_blocking(&lease)?;
    super::queue::discard(&state, queue_dir, true)
}

/// Quanto o Claude recém-aberto tem para subir antes de o prompt inicial desistir de esperar por ele.
const FIRST_MESSAGE_WAIT: Duration = Duration::from_secs(300);

/// Adota o Claude que acabou de nascer assim que ele abre: sem isto a fila só entrega o prompt inicial na
/// primeira escrita ou com a lista aberta. Esgotado o prazo, o texto fica na fila e a falha vai ao diário.
pub async fn deliver_first_message(registry: &RuntimeRegistry, name: &str) {
    let deadline = tokio::time::Instant::now() + FIRST_MESSAGE_WAIT;
    loop {
        match registry.drain(name).await {
            Ok(_) => return,
            Err(error) if tokio::time::Instant::now() >= deadline => {
                tracing::warn!(session = %name, code = %error.code, "prompt inicial do Claude com terminal ficou na fila");
                registry.report("runtime.first_message_failed", name, &error.code, "o Claude com terminal não abriu a tempo de receber o prompt inicial");
                return;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    }
}

/// O Claude de um pane sem conversa provada.
pub struct BareClaude { pub pane_pid: i64, pub agent: i64, pub cwd: String, pub key: String, pub created: f64 }

/// O que o pane prova: o agente, a conta e a conversa dele.
struct Proven { agent: u32, config_dir: PathBuf, conversation: String, transcript: PathBuf, plugin_key: Option<String>, pane_birth: Option<f64>, by_plugin: bool }

/// A conversa que o `/pull` do plugin informou, com a chave do token que o assina.
pub struct PluginClaim { pub key: String, pub conversation: String }

/// A chave do token amarra o pedido ao processo do pane; o `--session-id` do argv é só a conversa com que ele
/// nasceu, e depois de um `/clear` ou `/resume` é outra. Vale a do `/pull` com o transcript dela no projeto.
fn claim_holds(claim: &PluginClaim, plugin_key: Option<&str>, transcript_exists: &dyn Fn(&str) -> bool) -> bool {
    let sid = claim.conversation.as_str();
    plugin_key == Some(claim.key.as_str()) && !sid.is_empty() && sid.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        && transcript_exists(sid)
}

/// O agente Claude do pane e a conversa que ele roda. `Ok(None)`: o pane não é de uma conversa Claude
/// (shell, outro agente, `claude login`), e a escrita segue o caminho de sempre.
fn prove(panes: &[Pane], name: &str, claude_base: &Path, claim: Option<&PluginClaim>) -> Result<Option<Proven>, RuntimeError> {
    let procs = SystemProcs::default();
    let children = procs.children(Duration::ZERO).map_err(|_| refused("claude_terminal_process_unavailable", "os processos da máquina não puderam ser lidos"))?;
    let mut resolver = crate::list::discover::Resolver::default();
    let mine: Vec<Pane> = panes.iter().filter(|p| p.session == name).cloned().collect();
    // Primeiro sem a conta: o agente diz qual é a dele.
    let rows = crate::list::discover::discover_panes(&mine, &procs, &children, &claude_base.join("projects"), &mut resolver, &|_| false);
    let Some(row) = rows.into_iter().next() else { return Ok(None) };
    let Some(agent) = row.agent_pid.and_then(|pid| u32::try_from(pid).ok()).filter(|pid| *pid > 0) else {
        // Só shell no pane: aberto pelo Hangar (CP_PROVIDER=claude) é o Claude ainda nascendo.
        if mine.iter().any(|p| p.provider.as_deref() == Some("claude")) {
            return Err(refused("claude_terminal_not_ready", "o Claude ainda não abriu no terminal desta sessão"));
        }
        return Ok(None);
    };
    if row.provider != "claude" { return Ok(None); }
    let argv = procs.argv_checked(i64::from(agent)).map_err(|_| refused("claude_terminal_process_unavailable", "o processo do Claude não pôde ser lido"))?;
    if login(&argv) { return Ok(None); }
    let env = |var: &str| procs.env_var(i64::from(agent), var).ok().flatten().map(|v| v.to_string_lossy().into_owned()).filter(|v| !v.is_empty());
    let config_dir = env("CLAUDE_CONFIG_DIR").map_or_else(|| claude_base.to_owned(), PathBuf::from);
    let owner = crate::list::discover::native_owner(&procs, &config_dir, i64::from(agent));
    let record = config_dir.join("sessions").join(format!("{owner}.json"));
    let native = match crate::terminal_facts::read_native_record(&record) {
        Ok(Some(native)) => {
            if native["pid"].as_i64() != Some(owner) { return Err(refused("terminal_native_record_changed", "o registro do Claude no terminal é de outro processo")); }
            native["sessionId"].as_str().filter(|s| !s.is_empty()).map(str::to_owned)
        }
        Ok(None) => None,
        Err(_) => return Err(refused("terminal_native_record_unavailable", "o registro do Claude no terminal não pôde ser lido")),
    };
    let plugin_key = env("HANGAR_PLUGIN_TOKEN").and_then(|token| token.split_once('.').map(|(key, _)| key.to_owned())).filter(|k| !k.is_empty());
    let transcript_of = |sid: &str| super::moved_transcript::transcript_in(&config_dir.join("projects"), &row.cwd, sid);
    // Sem o registro nativo (o Claude não o recria), o `/pull` do plugin deste processo diz a conversa: a chave
    // do token é a do ambiente do agente e o transcript dela existe; o argumento do processo não entra (`claim_holds`).
    let claimed = claim.filter(|claim| native.is_none()
        && claim_holds(claim, plugin_key.as_deref(), &|sid| transcript_of(sid).is_file()));
    let by_plugin = claimed.is_some();
    let (conversation, transcript) = match native.or_else(|| claimed.map(|claim| claim.conversation.clone())) {
        Some(sid) => {
            let transcript = transcript_of(&sid);
            (sid, transcript)
        }
        None => {
            // Sem o registro nativo: o transcript que a lista prova para o pane, na conta do agente.
            let mut resolver = crate::list::discover::Resolver::default();
            let source = crate::list::discover::resolve_one(&mine, &procs, &children, &config_dir.join("projects"), &mut resolver, name, &row.cwd, row.pane_pid);
            let Some(jsonl) = source.jsonl.filter(|_| source.tracked) else {
                return Err(refused("claude_terminal_conversation_unproved", "não há prova de qual conversa o Claude deste terminal roda"));
            };
            let path = PathBuf::from(jsonl);
            let sid = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned).unwrap_or_default();
            if sid.is_empty() || row.repl_sid.as_deref().is_some_and(|repl| repl != sid) {
                return Err(refused("claude_terminal_conversation_unproved", "não há prova de qual conversa o Claude deste terminal roda"));
            }
            (sid, path)
        }
    };
    let pane_birth = row.pane_pid.and_then(|pid| procs.start_time(pid));
    Ok(Some(Proven { agent, config_dir, conversation, transcript, plugin_key, pane_birth, by_plugin }))
}

impl Watcher {
    /// Escrita para um Claude com terminal sem ator aqui: o Rust o adota. `None` = não há conversa Claude
    /// no pane com esse nome.
    pub async fn adopt_claude(&self, registry: &RuntimeRegistry, name: &str) -> Option<Result<(), RuntimeError>> {
        self.adopt_claude_claimed(registry, name, None).await
    }

    /// `claim`: a conversa que o `/pull` do plugin informou, que vale quando falta o registro nativo.
    pub async fn adopt_claude_claimed(&self, registry: &RuntimeRegistry, name: &str, claim: Option<PluginClaim>) -> Option<Result<(), RuntimeError>> {
        let _round = self.misses.lock().await;
        if let Err(error) = self.retire_other_life(registry, name).await { return Some(Err(error)); }
        if let Some(provider) = registry.entry_provider(name).await {
            return (provider == "claude").then_some(Ok(()));
        }
        let panes = match self.cfg.mux.list_panes().await {
            Ok(panes) => panes,
            Err(_) => return None,
        };
        let pane = panes.iter().filter(|p| p.session == name).max_by_key(|p| p.active)?.clone();
        let mut panes = panes;
        // `#{CP_PROVIDER}` cai no ambiente global quando a sessão não tem o dela: o tmux que nasceu de dentro
        // de um pane do Hangar o herda, e todo shell pareceria um Claude nascendo. Só vale o da sessão.
        if panes.iter().any(|p| p.session == name && p.provider.is_some()) && !self.session_provider(name).await {
            for p in panes.iter_mut().filter(|p| p.session == name) { p.provider = None; }
        }
        let claude_base = registry.codex_environment().claude_base;
        let found = {
            let (panes, name, base) = (panes.clone(), name.to_owned(), claude_base.clone());
            tokio::task::spawn_blocking(move || prove(&panes, &name, &base, claim.as_ref())).await
                .unwrap_or_else(|_| Err(refused("claude_terminal_process_unavailable", "a leitura dos processos parou no meio")))
        };
        let proven = match found {
            Ok(Some(proven)) => proven,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        Some(self.open_claude(registry, name, &pane, proven).await)
    }

    /// O nome não é a identidade, a `CP_SESSION_KEY` é: a entrada com terminal guardada para `name` é de
    /// outra sessão quando o pane de agora com esse nome leva outra chave (a reabertura herda a chave, e fica).
    /// Pane sem chave (o CLI cru no tmux): decide o instante em que a sessão do multiplexador nasceu. Sem
    /// sessão no nome, decide a morte do agente dela (o `dead` só roda com alguém assinando). Sai sem matar
    /// nada, e o nome fica livre para qualquer agente. Multiplexador sem responder não decide nada.
    pub async fn retire_other_life(&self, registry: &RuntimeRegistry, name: &str) -> Result<(), RuntimeError> {
        let Some((key, created, agent, birth)) = registry.terminal_life(name).await else { return Ok(()) };
        let panes = match self.cfg.mux.list_panes().await {
            Ok(panes) => panes,
            Err(error) => {
                if crate::warn_limit::allow(Some(name), error.code) {
                    tracing::warn!(session = %name, code = error.code, "multiplexador sem resposta: a vida guardada segue sem conferência");
                }
                return Ok(());
            }
        };
        let other = match panes.iter().filter(|p| p.session == name).find_map(|p| p.session_created) {
            Some(now) => {
                let shown = self.mux_text(&["show-environment", "-t", &session_target(name), "CP_SESSION_KEY"]).await.unwrap_or_default();
                match session_key(&shown) { Some(current) => current != key, None => now != created }
            },
            None => super::lifecycle::agent_gone(name, agent, birth),
        };
        if other { registry.retire_terminal(name, &key, created).await } else { Ok(()) }
    }

    /// Na subida: adota cada Claude com terminal que já tinha fila aqui (a chave do pane com estado
    /// gravado, ou o vínculo que o Python deu à vida dele); o resto espera a primeira escrita. Falha de
    /// uma não impede as outras e vai ao diário.
    pub async fn register_claude_terminals(&self, registry: &RuntimeRegistry) {
        let Ok(panes) = self.cfg.mux.list_panes().await else { return };
        let mut names: Vec<(String, Pane)> = Vec::new();
        for pane in panes.iter().filter(|p| !p.hidden && p.provider.as_deref().is_none_or(|p| p == "claude")) {
            if !names.iter().any(|(n, _)| *n == pane.session) { names.push((pane.session.clone(), pane.clone())); }
        }
        for (name, pane) in names {
            if registry.has_entry(None, &name).await { continue; }
            let shown = self.mux_text(&["show-environment", "-t", &session_target(&name), "CP_SESSION_KEY"]).await.unwrap_or_default();
            let target = pane.target().unwrap_or_else(|| format!("={name}:"));
            let (queue, owned, created) = (self.cfg.queue_dir.clone(), name.clone(), pane.session_created.unwrap_or(0));
            let durable = match session_key(&shown) {
                Some(key) => {
                    let path = super::codex_terminal::queue_files(&queue, &key).0;
                    tokio::task::spawn_blocking(move || super::queue::try_state_exists(&path))
                        .await
                        .map_err(|_| std::io::Error::other("worker de leitura da fila caiu"))
                        .and_then(|res| res)
                }
                None => tokio::task::spawn_blocking(move || legacy_key(&queue, &owned, &target, created).map(|k| k.is_some()))
                    .await
                    .map_err(|_| std::io::Error::other("worker de leitura da fila caiu"))
                    .and_then(|res| res),
            };
            match durable {
                Ok(false) => continue,
                Ok(true) => {}
                Err(error) => {
                    tracing::warn!(session = %name, kind = ?error.kind(), "fila do Claude com terminal ilegível na subida");
                    registry.report("runtime.registration_failed", &name, "queue_io", "a fila do Claude com terminal estava ilegível na subida do Rust");
                    continue;
                }
            }
            if let Some(Err(error)) = self.adopt_claude(registry, &name).await {
                tracing::warn!(session = %name, code = %error.code, "Claude com terminal não adotado na subida");
                registry.report("runtime.registration_failed", &name, &error.code, "o Claude com terminal não foi adotado na subida do Rust");
            }
        }
    }

    /// A chave da fila da sessão: a `CP_SESSION_KEY` do pane, a que o Python deu a esta vida, ou uma nova,
    /// gravada na sessão do multiplexador para a próxima adoção (outro processo do Rust) achar a mesma fila.
    async fn pane_key(&self, name: &str, target_pane: &str, created: u64) -> Result<String, RuntimeError> {
        let shown = self.mux_text(&["show-environment", "-t", &session_target(name), "CP_SESSION_KEY"]).await.unwrap_or_default();
        if let Some(key) = session_key(&shown) { return Ok(key); }
        let (queue, owned, pane_id) = (self.cfg.queue_dir.clone(), name.to_owned(), target_pane.to_owned());
        let legacy = tokio::task::spawn_blocking(move || legacy_key(&queue, &owned, &pane_id, created))
            .await
            .map_err(|_| refused("queue_job", "a fila da sessão não respondeu"))?
            .map_err(|error| refused("queue_io", &format!("fila da sessão inacessível: {:?}", error.kind())))?;
        let key = legacy.unwrap_or_else(|| crate::mods::state::random_hex(16));
        if self.mux_text(&["set-environment", "-t", &session_target(name), "CP_SESSION_KEY", &key]).await.is_none() {
            return Err(refused("claude_terminal_key", "a chave da sessão não foi gravada no terminal"));
        }
        Ok(key)
    }

    /// O Claude de um pane sem conversa provada (aberto sem id, sem o registro nativo): o pane, o agente,
    /// a pasta dele (não a do pane, que um `cd` no shell muda) e a chave da fila. `Ok(None)`: o pane
    /// não roda um Claude.
    pub async fn bare_claude(&self, name: &str) -> Result<Option<BareClaude>, RuntimeError> {
        let panes = self.cfg.mux.list_panes().await.map_err(|e| refused("mux_unavailable", e.code))?;
        let Some(pane) = panes.iter().filter(|p| p.session == name).max_by_key(|p| p.active).cloned() else { return Ok(None) };
        let mine: Vec<Pane> = panes.into_iter().filter(|p| p.session == name).collect();
        let base = self.cfg.home.join(".claude");
        let found = tokio::task::spawn_blocking(move || {
            let procs = SystemProcs::default();
            let children = procs.children(Duration::ZERO).map_err(|_| refused("claude_terminal_process_unavailable", "os processos da máquina não puderam ser lidos"))?;
            let mut resolver = crate::list::discover::Resolver::default();
            let rows = crate::list::discover::discover_panes(&mine, &procs, &children, &base.join("projects"), &mut resolver, &|_| false);
            let Some(row) = rows.into_iter().next().filter(|r| r.provider == "claude") else { return Ok(None) };
            let (Some(agent), Some(pane_pid)) = (row.agent_pid.filter(|p| *p > 0), row.pane_pid) else { return Ok(None) };
            if procs.argv_checked(agent).is_ok_and(|argv| login(&argv)) { return Ok(None); }
            let cwd = procs.cwd(agent).map(|p| p.to_string_lossy().into_owned()).unwrap_or(row.cwd);
            Ok(Some((agent, pane_pid, cwd)))
        }).await.unwrap_or_else(|_| Err(refused("claude_terminal_process_unavailable", "a leitura dos processos parou no meio")))?;
        let Some((agent, pane_pid, cwd)) = found else { return Ok(None) };
        let created = pane.session_created.ok_or_else(|| refused("claude_terminal_pane", "o multiplexador não informou quando a sessão nasceu"))?;
        let key = self.pane_key(name, &pane.target().unwrap_or_else(|| format!("={name}:")), created).await?;
        Ok(Some(BareClaude { pane_pid, agent, cwd, key, created: created as f64 }))
    }

    async fn open_claude(&self, registry: &RuntimeRegistry, name: &str, pane: &Pane, proven: Proven) -> Result<(), RuntimeError> {
        let created = pane.session_created.ok_or_else(|| refused("claude_terminal_pane", "o multiplexador não informou quando a sessão nasceu"))?;
        let target_pane = pane.target().unwrap_or_else(|| format!("={name}:"));
        let program = self.cfg.mux_program.to_string_lossy().into_owned();
        let key = self.pane_key(name, &target_pane, created).await?;
        self.record_raw_spec(registry, name, &key, &proven, created).await;
        let (state_path, lease_path) = super::codex_terminal::queue_files(&self.cfg.queue_dir, &key);
        let generation = { let path = state_path.clone(); tokio::task::spawn_blocking(move || generation(&path)).await.map_err(|_| refused("queue_io", "fila da sessão inacessível"))?? };
        let binding = TerminalBinding { name: name.to_owned(), pane: target_pane, conversation: proven.conversation.clone(), generation, created,
            mux_argv: vec![program], windows: cfg!(windows), clipboard_lock_path: Some(self.cfg.queue_dir.join("runtime").join("clipboard.lock")) };
        let meta = json!({"key": key, "config_dir": proven.config_dir, "agent_pid": proven.agent, "legacy_import_after": proven.pane_birth});
        let metadata = TerminalMetadata::resolve(&meta, &binding, &proven.transcript, proven.by_plugin.then_some(proven.agent)).await.map_err(|error| refused(error.0, "o Claude do terminal não provou a vida dele"))?;
        let target = TerminalTarget { key, generation, name: name.to_owned(), binding, lease_path, state_path, projection_dir: self.cfg.queue_dir.clone(),
            transcript: proven.transcript, created: proven.pane_birth.unwrap_or(created as f64).max(created as f64), plugin_key: proven.plugin_key, metadata };
        registry.open_terminal(target).await.map(|_| ())
    }

    /// O Claude que nasceu fora do Hangar (o CLI cru digitado no tmux) ganha o spec lido do processo: sem ele
    /// o restore depois do reboot não teria como reabri-lo. O spec que já existe fica. Falha só avisa.
    async fn record_raw_spec(&self, registry: &RuntimeRegistry, name: &str, key: &str, proven: &Proven, created: u64) {
        let home = registry.codex_environment().home;
        let (owned, key, agent, conversation) = (name.to_owned(), key.to_owned(), i64::from(proven.agent), proven.conversation.clone());
        let written = tokio::task::spawn_blocking(move || -> Result<(), String> {
            match crate::session_open::record::read(&home, &key) {
                Ok(None) => {}
                Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => return Ok(()),
                other => return other.map(|_| ()).map_err(|e| e.to_string()),
            }
            let cwd = SystemProcs::default().cwd(agent).map(|p| p.to_string_lossy().into_owned()).ok_or("pasta do Claude ilegível")?;
            let (mut spec, _) = super::claude_reopen::process_spec(agent, &key, &owned, cwd, created as f64).map_err(|e| e.code)?;
            spec.conversation = Some(conversation);
            crate::session_open::record::write(&home, &spec).map_err(|e| e.to_string())
        }).await.unwrap_or_else(|e| Err(e.to_string()));
        if let Err(error) = written { tracing::warn!(session = %name, %error, "spec do Claude adotado não gravado; o restore não o reabre"); }
    }

    /// Saída de um comando do multiplexador que deu certo.
    /// A sessão tem `CP_PROVIDER` próprio? `false` só com a resposta "variável desconhecida"; sem resposta do
    /// multiplexador fica a marca lida da lista.
    async fn session_provider(&self, name: &str) -> bool {
        let mut command = crate::terminal_input::child_command(&self.cfg.mux_program);
        command.args(["show-environment", "-t", &session_target(name), "CP_PROVIDER"]).stdin(std::process::Stdio::null()).kill_on_drop(true);
        let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(5), command.output()).await else { return true };
        out.status.success() || !String::from_utf8_lossy(&out.stderr).contains("unknown variable")
    }

    pub(super) async fn mux_text(&self, args: &[&str]) -> Option<String> {
        let mut command = crate::terminal_input::child_command(&self.cfg.mux_program);
        command.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(5), command.output()).await.ok()?.ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plugin_claim_needs_the_agent_key_and_its_transcript() {
        let claim = PluginClaim { key: "k".into(), conversation: "sid-1".into() };
        let exists = |sid: &str| sid == "sid-1";
        assert!(claim_holds(&claim, Some("k"), &exists));
        // Nasceu com --session-id sid-0 e fez /clear: a conversa do /pull é a nova, com o transcript dela.
        let cleared = PluginClaim { key: "k".into(), conversation: "sid-depois-do-clear".into() };
        assert!(claim_holds(&cleared, Some("k"), &|sid| sid == "sid-depois-do-clear"));
        assert!(!claim_holds(&claim, Some("outra"), &exists), "token de outro processo");
        assert!(!claim_holds(&claim, None, &exists), "Claude aberto sem a chave do Hangar");
        assert!(!claim_holds(&claim, Some("k"), &|_| false), "sem o transcript dela");
        assert!(!claim_holds(&PluginClaim { key: "k".into(), conversation: "../x".into() }, Some("k"), &|_| true));
    }

    /// O prompt inicial do Windows chega à fila da chave inteiro (aspas, contrabarras, apóstrofo, quebra de
    /// linha), esperando a adoção; o pane que não nasceu apaga a fila.
    #[test]
    fn the_first_message_waits_whole_in_the_key_queue() {
        let dir = tempfile::tempdir().unwrap();
        let text = "a folha \"Mais ações\" em C:\\x\\\\y; do 'Expo' (`mobile/`)\nsegunda linha";
        queue_first_message(dir.path(), "chave-1", "s1", text).unwrap();
        let (state, _) = super::super::codex_terminal::queue_files(dir.path(), "chave-1");
        let saved = super::super::queue::load_state(&state).unwrap().unwrap();
        assert_eq!((saved.name.as_str(), saved.rows.len()), ("s1", 1));
        let row = &saved.rows[0];
        assert_eq!((row["text"].as_str(), row["pre_transcript"].as_bool(), row["delivered"].as_bool()), (Some(text), Some(true), Some(false)));
        forget_first_message(dir.path(), "chave-1").unwrap();
        assert!(!super::super::queue::try_state_exists(&state).unwrap());
    }

    #[test]
    fn login_skips_the_wrapper_options() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(login(&v(&["claude", "--session-id", "x", "auth", "status"])));
        assert!(login(&v(&["claude", "--plugin-dir=/p", "login"])));
        assert!(!login(&v(&["claude", "--session-id", "x"])));
        assert!(!login(&v(&["claude", "--model", "login"])), "valor de outra opção não é subcomando");
    }

    #[test]
    fn session_key_reads_only_a_valid_value() {
        assert_eq!(session_key("CP_SESSION_KEY=abc_1\n").as_deref(), Some("abc_1"));
        assert_eq!(session_key("-CP_SESSION_KEY\n"), None);
        assert_eq!(session_key("CP_SESSION_KEY=a/b\n"), None);
    }

    #[test]
    fn legacy_key_is_the_python_binding_of_the_same_pane_life() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("runtime")).unwrap();
        let state = |key: &str, created: u64| json!({"runtime_state": {"_binding": {"name": "s1", "key": key, "headless": false,
            "meta": {"terminal": {"pane": "%3", "created": created}}}}});
        std::fs::write(dir.path().join("runtime/terminal_old.json"), state("terminal_old", 10).to_string()).unwrap();
        std::fs::write(dir.path().join("runtime/terminal_now.json"), state("terminal_now", 20).to_string()).unwrap();
        assert_eq!(legacy_key(dir.path(), "s1", "%3", 20).unwrap().as_deref(), Some("terminal_now"));
        assert_eq!(legacy_key(dir.path(), "s1", "%4", 20).unwrap(), None, "outro pane é outra vida");
    }
}
