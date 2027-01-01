//! A abertura no servidor: o `POST /api/sessions` do dono e do convidado com login, o bastão do dono
//! e o `OpenHost` com os serviços do Rust.
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::claude::PluginBridge;
use super::open::{Born, OpenHost};
use super::terminal::{Mux, MuxOutput, ProcessMux, TerminalEnv};
use super::{OpenCaller, OpenError, SessionOpenRequest};
use crate::accounts::environment::AccountEnvironment;
use crate::routes::AppState;
pub use crate::runtime::close_name::forget_queue;
use crate::session_write::message_source::MessageContext;

/// Marca do bastão que o Rust repassa ao Python (`rust`): a sucessora com terminal (Claude, Pi, omp, Kimi, Antigravity) volta como
/// pedido de abertura, com a mesma marca, e o Rust a abre. Vinda de fora, sai antes.
pub const DECLINED: &str = "x-hangar-open";

pub struct ServerHost {
    st: Arc<AppState>,
    env: AccountEnvironment,
    terminal: TerminalEnv,
    mux: ProcessMux,
}

/// O ambiente do servidor para a abertura: o do processo e as opções `CP_*` do `.env` do servidor
/// (`user_data::env_file`), que o pydantic do Python lê sem exportar.
/// Como lá, a variável do processo vence a do arquivo.
pub fn server_env(mut process: BTreeMap<String, String>, dotenv: &Path) -> BTreeMap<String, String> {
    let file = std::fs::read_to_string(dotenv).map(|text| super::local::dotenv(&text)).unwrap_or_default();
    for (key, value) in file.into_iter().filter(|(key, _)| key.starts_with("CP_")) {
        process.entry(key).or_insert(value);
    }
    process
}

/// Pela trava das outras gravações do `runtime-config.json`: por fora dela, a abertura desfazia o ajuste gravado no
/// meio. Ilegível não é sobrescrito.
pub fn remember_provider(claude_base: &Path, provider: &str) -> std::io::Result<()> {
    crate::config_sync::runtime::set_last_session_provider(&claude_base.join("runtime-config.json"), provider)
        .map_err(|error| std::io::Error::other(error.message))
}

/// O convidado com login (`guests.json`: o Python grava os convidados, os dois gravam o dono das sessões).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginGuest { pub id: String, pub name: String, pub root: PathBuf, pub asks_approval: bool }

/// `guest_users.lookup_token`, só lendo: o hash do token contra o `token_hash` de cada um. Ausente,
/// ilegível ou com um convidado torto é "nenhum convidado", como no `_load` de lá.
pub fn login_guest(claude_base: &Path, token: &[u8]) -> Option<LoginGuest> {
    crate::login_guests::store::Store::shared(claude_base.join("guests.json")).lookup(token)
        .map(|g| LoginGuest { id:g.id, name:g.name, root:g.root, asks_approval:g.asks_approval })
}

/// Grava o dono da sessão sob a trava do cadastro; arquivo ilegível não é sobrescrito.
pub fn claim_guest(claude_base: &Path, session: &str, guest: &str, life: Option<&str>) -> std::io::Result<()> {
    crate::login_guests::store::Store::shared(claude_base.join("guests.json")).claim(session, guest, life)
        .map_err(|_| std::io::Error::other("registro de convidados indisponível"))
}

fn guest_in(raw: &Value, id: &str) -> Option<LoginGuest> {
    let guest = raw["guests"].as_array()?.iter().find(|g| g["id"] == id)?;
    Some(LoginGuest { id: id.into(), name: guest["name"].as_str()?.into(), root: guest["root"].as_str()?.into(),
        asks_approval: crate::login_guests::store::truth(guest.get("asks_approval"), false) })
}

/// O `guests.json`, `None` sem arquivo; ilegível é erro, nunca "sem convidados".
pub(crate) fn read_guests(claude_base: &Path) -> Result<Option<Value>, OpenError> {
    let unreadable = |cause: &dyn std::fmt::Display| {
        tracing::warn!(code = "guests_unreadable", output = %cause, "guests.json ilegível: abertura recusada");
        OpenError::new(503, "erro_convidados_ilegivel", "o arquivo de convidados está ilegível")
    };
    match crate::runtime::queue::read_replaced(&claude_base.join("guests.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| unreadable(&error)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(unreadable(&error)),
    }
}

/// O id do convidado dono de `session` no `guests.json`. Só outra vida desfaz o dono, como no `owner_of`.
pub(crate) fn session_guest(raw: &Value, session: &str, life: Option<&str>) -> Option<String> {
    let entry = &raw["sessions"][session];
    let stored = entry["life"].as_str();
    if stored.is_some() && life.is_some() && stored != life { return None; }
    entry["guest"].as_str().map(str::to_owned)
}

/// Prazo do cache de `TerminalEnv::local`: evita rodar `systemctl --user` a cada abertura de sessão.
const TERMINAL_ENV_TTL: Duration = Duration::from_secs(60);

struct CachedTerminalEnv {
    at: Instant,
    dotenv_path: Option<PathBuf>,
    dotenv_mtime: Option<std::time::SystemTime>,
    env: AccountEnvironment,
    terminal: TerminalEnv,
}

impl CachedTerminalEnv {
    fn still_valid(&self, elapsed: Duration) -> bool {
        if elapsed >= TERMINAL_ENV_TTL {
            return false;
        }
        let current_mtime = self.dotenv_path.as_deref()
            .and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
        if current_mtime != self.dotenv_mtime {
            return false;
        }
        // Confere se os sockets de tela cacheados ainda existem (compositor reiniciado invalida já).
        if let Some(run) = self.terminal.display.iter().find(|(k, _)| k == "XDG_RUNTIME_DIR").map(|(_, v)| Path::new(v)) {
            for (k, v) in &self.terminal.display {
                match k.as_str() {
                    "WAYLAND_DISPLAY" if !run.join(v).exists() => return false,
                    "HYPRLAND_INSTANCE_SIGNATURE" if !run.join("hypr").join(v).exists() => return false,
                    _ => {}
                }
            }
        }
        true
    }
}

pub struct TerminalEnvCache {
    slot: std::sync::Mutex<Option<CachedTerminalEnv>>,
    pinned: Option<(AccountEnvironment, TerminalEnv)>,
    scope_probe: fn() -> Vec<String>,
}

impl Default for TerminalEnvCache {
    fn default() -> Self { Self { slot: Default::default(), pinned: None, scope_probe: super::terminal::systemd_scope } }
}

impl TerminalEnvCache {
    /// Ambiente fixo, sem ler o do processo nem pôr o pane num escopo do systemd: a abertura fica na
    /// pasta e no multiplexador dados (as provas não podem abrir sessão na máquina de quem as roda).
    pub fn pinned(env: AccountEnvironment, terminal: TerminalEnv) -> Self {
        Self { pinned: Some((env, terminal)), scope_probe: Vec::new, ..Self::default() }
    }

    pub async fn get(&self) -> (AccountEnvironment, TerminalEnv) {
        if let Some((env, terminal)) = &self.pinned { return (env.clone(), terminal.clone()); }
        {
            let guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.as_ref().filter(|c| c.still_valid(c.at.elapsed())) {
                return (cached.env.clone(), cached.terminal.clone());
            }
        }
        // `TerminalEnv::local` pode esperar o `systemctl --user` (até 3 s): fora das threads do runtime.
        let (dotenv_path, dotenv_mtime, env, terminal) = tokio::task::spawn_blocking(|| {
            let dotenv_path = crate::user_data::env_file(super::cli::server_backend().as_deref())
                .inspect_err(|e| tracing::warn!(code = "user_data_env_unreadable", "abertura: .env dos dados do usuário ilegível, segue sem ele: {e}"))
                .ok().flatten();
            let dotenv_mtime = dotenv_path.as_deref().and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
            let dotenv = dotenv_path.clone().unwrap_or_default();
            let env = AccountEnvironment::from_map(server_env(std::env::vars().collect(), &dotenv));
            let terminal = TerminalEnv::local(&env.home, &env.base);
            (dotenv_path, dotenv_mtime, env, terminal)
        }).await.unwrap_or_else(|error| std::panic::resume_unwind(error.into_panic()));
        let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(CachedTerminalEnv {
            at: Instant::now(),
            dotenv_path,
            dotenv_mtime,
            env: env.clone(),
            terminal: terminal.clone(),
        });
        (env, terminal)
    }
}

impl ServerHost {
    pub async fn new(st: Arc<AppState>) -> Self {
        let (env, terminal) = st.terminal_env.get().await;
        let mux = ProcessMux { diary: crate::diag::diary_dir_in(&env), probe: st.terminal_env.scope_probe, ..ProcessMux::default() };
        Self { st, env, terminal, mux }
    }

    fn opencode_hub(&self) -> Result<Arc<hangar_opencode::events::Hub>, OpenError> {
        self.st.state.runtime.get().map(|runtime| runtime.opencode_hub())
            .ok_or_else(|| OpenError::new(503, "opencode_service_failed", "o servidor ainda está subindo; tente de novo em instantes"))
    }

    fn lives(&self) -> crate::share::life::Lives {
        crate::share::life::Lives::new(Arc::new(crate::share::life::MuxProbe::new(self.terminal.program.clone(), self.env.home.clone())), Arc::default())
    }

    /// A sessão de convidado abre pelo token do dono (`hangar-send`, MCP): sem isto, a filha nasce do dono.
    /// Na dúvida recusa: abrir sem saber quem é o criador daria à filha os poderes do dono.
    async fn creator_guest(&self, creator: &str) -> Result<Option<LoginGuest>, OpenError> {
        let Some(raw) = read_guests(&self.env.claude_base)? else { return Ok(None) };
        if raw["sessions"].get(creator).is_none() { return Ok(None); }
        let life = self.lives().life(creator, true).await;
        let Some(id) = session_guest(&raw, creator, life.as_deref()) else { return Ok(None) };
        guest_in(&raw, &id).map(Some)
            .ok_or_else(|| OpenError::new(403, "erro_convidado_inexistente", "o convidado desta sessão não existe mais"))
    }

    /// O dono da sessão que o convidado com login abriu vai ao `guests.json`. Falhou: a sessão sai
    /// com a worktree que ela criou, como no `_kill_unclaimed`.
    pub(crate) async fn claim(&self, mut opened: super::open::Opened, guest: &LoginGuest) -> Result<super::open::Opened, OpenError> {
        let name = opened.body["name"].as_str().unwrap_or_default().to_owned();
        let lives = self.lives();
        // Logo após criar, o multiplexador pode ainda não responder a vida (`claim` do Python).
        let mut life = None;
        for _ in 0..3 {
            life = lives.life(&name, true).await;
            if life.is_some() { break; }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let (base, session, id) = (self.env.claude_base.clone(), name.clone(), guest.id.clone());
        let written = tokio::task::spawn_blocking(move || claim_guest(&base, &session, &id, life.as_deref())).await;
        let cause = match written {
            Ok(Ok(())) => {
                opened.body["owner"] = json!(guest.name);
                return Ok(opened);
            }
            Ok(Err(error)) => error.to_string(),
            Err(_) => "a gravação não terminou".to_owned(),
        };
        tracing::warn!(cause, "o dono da sessão do convidado não foi registrado; a sessão sai");
        crate::accounts::refresh_guard::settle().await;
        // No psmux o `=` não vale no `kill-session` e o nome cru já é exato.
        let killed = self.mux.run(vec![self.terminal.program.clone(), "kill-session".into(), "-t".into(), super::terminal::target(self.terminal.windows, &name)]).await;
        let closed = killed.code == Some(0);
        if !closed {
            tracing::warn!(code = "guest_unclaimed_session_alive", "a sessão do convidado sem dono não foi encerrada");
        }
        if let Err(error) = super::remove_record(&self.env.home, &opened.key) {
            tracing::warn!(kind = ?error.kind(), "registro da sessão do convidado ficou para trás");
        }
        // Sem o spec ela não reabre: não fica na lista como caída.
        super::restore::forget(&self.env.home, &name);
        self.st.side.hubs.forget_pages(&name);
        crate::visual::forget(&self.st, &name);
        self.st.list.forget(&name);
        self.st.list.invalidate();
        // A causa que vale é o dono não gravado; a worktree que ficou só vai ao log.
        if let Some(undo) = opened.undo && let Err(error) = undo.undo().await {
            tracing::warn!(code = "guest_unclaimed_worktree_left", msg = %error.msg, "a worktree da sessão do convidado sem dono ficou");
        }
        Err(OpenError::new(500, "erro_criacao_sessao", format!("o dono da sessão não foi registrado: {cause}"))
            .with_params(json!({"session": name, "cleanup": closed})).because("owner_unregistered"))
    }
}

impl ServerHost {
    /// O terminal Codex que acabou de nascer usa a conta antes de o lançador gravar o sidecar: a
    /// exclusão dela o vê pelo nascimento publicado (ainda sob a guarda compartilhada da abertura).
    async fn publish_codex_birth(&self, name: &str, codex_home: &str) {
        let instances = crate::accounts::usage::terminal_instances().await;
        let Some(instance) = instances.as_ref().ok().and_then(|live| live.get(name)).cloned() else {
            tracing::warn!(code = "codex_birth_unpublished", "terminal Codex sem identidade no multiplexador; a exclusão da conta não o vê até o sidecar");
            return;
        };
        let (home, name, codex_home, live) = (self.env.home.clone(), name.to_owned(), codex_home.to_owned(), instances.unwrap_or_default());
        let written = tokio::task::spawn_blocking(move || {
            let key = crate::accounts::AccountKey::new(crate::accounts::Provider::Codex, Path::new(&codex_home))?;
            crate::accounts::usage::publish_birth(&home, &name, &key, &instance, &live)
        }).await;
        if !matches!(written, Ok(Ok(()))) {
            tracing::warn!(code = "codex_birth_unpublished", "nascimento do terminal Codex não gravado; a exclusão da conta não o vê até o sidecar");
        }
    }
}

pub use hangar_terminal_launch::run_program;

impl OpenHost for ServerHost {
    fn home(&self) -> &Path { &self.env.home }
    fn env(&self) -> &BTreeMap<String, String> { &self.env.base }
    fn terminal(&self) -> &TerminalEnv { &self.terminal }
    fn mux(&self) -> &dyn Mux { &self.mux }
    fn bridge(&self) -> Option<PluginBridge> { Some(PluginBridge { port: self.st.cfg.listen.port(), secret: self.st.cfg.auth_token.clone() }) }
    fn server_projects(&self) -> PathBuf { self.env.claude_base.join("projects") }
    fn agent_prep(&self) -> std::sync::Arc<dyn super::prep::AgentPrep> { crate::runtime_host::agent_prep() }
    /// A `backend/` da cópia onde o servidor roda (a raiz da versão; lançamento antigo, a própria).
    fn backend_dir(&self) -> Option<PathBuf> { super::cli::server_backend() }

    fn run(&self, argv: Vec<String>, timeout: Duration) -> BoxFuture<'_, MuxOutput> {
        Box::pin(run_program(&self.env.base, argv, timeout))
    }

    fn customizations(&self, args: Value) -> BoxFuture<'_, Result<Value, OpenError>> {
        Box::pin(async move {
            crate::claude_customizations::prepare_for_open(&self.st, args).await
                .map_err(|(status, code, detail)| OpenError::new(status, code, detail))
        })
    }

    fn leave_old_group<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Vec<String>, OpenError>> {
        Box::pin(async move {
            let Some(groups) = &self.st.groups else { return Ok(Vec::new()) };
            match crate::groups::exit::leave_and_notify(&self.st, groups, name, "open_reused_name").await {
                Ok((_, failures)) => Ok(exit_warnings(&failures)),
                Err(_) if groups.has_sidecar(name) => Err(OpenError::new(409, "erro_grupo_limpeza_falhou",
                    format!("o grupo da sessão antiga '{name}' não foi desfeito; tente de novo"))),
                Err(_) => { tracing::warn!("criação: grupos falharam sem grupo a desfazer"); Ok(Vec::new()) }
            }
        })
    }

    fn release_name<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), OpenError>> {
        Box::pin(async move {
            // Nome reaproveitado: os cartões da vida que acabou não reaparecem na nova.
            self.st.side.hubs.forget_pages(name);
            crate::visual::forget(&self.st, name);
            self.st.list.forget(name);
            crate::machine_move::outgoing::forget_failure(&self.st, name);
            // A marca de filha sem pai era da vida que acabou; a falha fica no diário e não impede abrir.
            crate::groups::link_orphans::reused(&self.st, name).await;
            self.st.list.invalidate();
            let (base, owned) = (self.env.claude_base.clone(), name.to_owned());
            if let Err(error) = tokio::task::spawn_blocking(move || forget_queue(&base, &owned)).await
                .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string()))) {
                return Err(OpenError::new(503, "erro_lista_indisponivel", format!("a fila da sessão antiga não foi apagada: {error}"))
                    .with_params(json!({"detalhe": "fila_antiga"})));
            }
            // O registro das sessões abertas é do Rust: a vida que acabou com este nome não prende a nova
            // (conversa, pane e fila dela). No Python não há registro em espera a soltar.
            if let Some(runtime) = self.st.state.runtime.get().cloned() && let Err(error) = runtime.release_name(name).await {
                return Err(OpenError::new(503, "erro_sessao_antiga_presa", format!("a sessão antiga com este nome não saiu do registro: {}", error.code)));
            }
            Ok(())
        })
    }

    fn born<'a>(&'a self, born: &'a Born) -> BoxFuture<'a, Vec<String>> {
        Box::pin(async move {
            if let Some(share) = self.st.share.as_ref().filter(|_| !born.restored) {
                crate::share::pair_routes::session_died(self.st.clone(), share.clone(), Arc::new(crate::share::pair_routes::Direct), &born.name).await;
            }
            if !born.restored { crate::groups::child_hold::reused(&self.st, &born.name, born.conversation.clone()).await; }
            if let Some(jsonl) = &born.jsonl { self.st.list.seed(&born.name, jsonl); }
            self.st.list.invalidate();
            if let Some(home) = &born.codex_terminal { self.publish_codex_birth(&born.name, home).await; }
            if born.first_message {
                match self.st.state.runtime.get().cloned() {
                    Some(runtime) => {
                        let name = born.name.clone();
                        tokio::spawn(async move { crate::runtime::claude_terminal::deliver_first_message(&runtime, &name).await });
                    }
                    None => self.st.diag.report("runtime.first_message_failed", &born.name, "runtime_unavailable",
                        "servidor sem runtime: o prompt inicial do Claude com terminal ficou na fila"),
                }
            }
            if !born.remember_provider { return Vec::new(); }
            let (base, provider) = (self.env.claude_base.clone(), born.provider.name());
            match tokio::task::spawn_blocking(move || remember_provider(&base, provider)).await {
                Ok(Ok(())) => Vec::new(),
                Ok(Err(error)) => vec![format!("A sessão foi criada, mas não consegui lembrar o provedor: {error}")],
                Err(error) => vec![format!("A sessão foi criada, mas não consegui lembrar o provedor: {error}")],
            }
        })
    }

    fn warm_codex(&self, name: &str) {
        let Some(runtime) = self.st.state.runtime.get().cloned() else {
            tracing::warn!(session = %name, "Codex sem terminal criado sem runtime para subir agora; o próximo envio abre");
            return;
        };
        let name = name.to_owned();
        // Sobe em segundo plano como o `wake`: a criação responde após o sidecar, e o ator drena a fila durável.
        tokio::spawn(async move {
            match runtime.open_codex_headless(&name).await {
                Some(Ok(())) => {}
                Some(Err(error)) => tracing::warn!(session = %name, code = %error.code, "Codex sem terminal criado não subiu agora; o próximo envio abre"),
                None => tracing::warn!(session = %name, "Codex sem terminal criado sumiu antes de subir"),
            }
        });
    }

    fn diary(&self, events: Vec<Value>) { crate::diag::record(crate::diag::diary_dir(), events, "criação"); }
    fn account_diary(&self, events: Vec<Value>) { crate::diag::record(crate::diag::diary_dir(), events, "conta"); }

    fn new_session_id(&self) -> String { super::open::uuid4(&crate::mods::state::random_hex(16)) }
    fn new_bridge_key(&self) -> String { crate::mods::state::random_hex(16) }

    fn session_life<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<String>> {
        let share = self.st.share.clone();
        let name = name.to_owned();
        Box::pin(async move {
            match share {
                Some(share) => share.lives.life(&name, true).await,
                None => None,
            }
        })
    }

    fn live_sessions(&self) -> BoxFuture<'_, Result<Vec<(String, String)>, OpenError>> {
        Box::pin(async move {
            let produced = self.st.list.snapshot().await.map_err(|e| OpenError::new(503, "erro_lista_indisponivel",
                "a lista de sessões está indisponível").with_params(json!({"detalhe": e.code})))?;
            Ok(produced.rows.iter().filter_map(|row| Some((row.name.clone(), row.jsonl.clone()?))).collect())
        })
    }

    fn wake(&self, spec: &super::SessionSpec) {
        let Some(runtime) = self.st.state.runtime.get().cloned() else {
            tracing::warn!(session = %spec.name, "sem o registro do runtime: a sessão sem terminal sobe no primeiro envio");
            return;
        };
        let (name, key, cwd, config_dir, provider) = (
            spec.name.clone(),
            spec.key.clone(),
            PathBuf::from(&spec.cwd),
            spec.account.config_dir().map(str::to_owned),
            spec.provider,
        );
        // A falha fica no canal da sessão (`open_inner`); a fila espera a próxima subida.
        // A abertura acabou de reconciliar esta conta nesta pasta: `open_claude_headless_reconciled` pula o segundo `reconcile_account`.
        tokio::spawn(async move {
            let opened = match provider {
                super::AgentProvider::Antigravity => runtime.open_antigravity_headless(&name).await,
                super::AgentProvider::OpenCode => runtime.open_opencode(&name, true).await,
                _ => runtime.open_claude_headless_reconciled(&name, key, cwd, config_dir).await,
            };
            match opened {
                Some(Ok(())) => {}
                Some(Err(error)) => tracing::warn!(session = %name, code = %error.code, "a sessão sem terminal criada não subiu"),
                None => tracing::warn!(session = %name, "a sessão sem terminal criada sumiu antes de subir"),
            }
        });
    }

    fn opencode_check(&self) -> BoxFuture<'_, Result<(), OpenError>> {
        Box::pin(async move {
            self.opencode_hub()?.check().await.map_err(|failure| OpenError::new(409, failure.code, failure.detail))
        })
    }

    fn opencode_conversation<'a>(&'a self, spec: &'a super::SessionSpec) -> BoxFuture<'a, Result<String, OpenError>> {
        Box::pin(async move {
            let client = self.opencode_hub()?.client(true).await.map_err(|failure| OpenError::new(409, failure.code, failure.detail))?
                .ok_or_else(|| OpenError::new(409, "opencode_service_failed", "o serviço do OpenCode não respondeu"))?;
            crate::runtime::opencode_launch::create_conversation(&client, &super::opencode::sidecar(spec)).await
                .map_err(|error| OpenError::new(409, "opencode_conversation_failed", error.message))
        })
    }

    fn opencode_terminal<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let Some(runtime) = self.st.state.runtime.get() else { return Err("o servidor ainda está subindo".into()) };
            super::opencode_terminal::open_terminal(&self.st, runtime, name).await.map_err(|error| error.message)
        })
    }

    fn prewarm(&self) -> Option<&crate::prewarm::Store> { Some(&self.st.prewarm) }
    fn telemetry(&self) -> Option<&hangar_telemetry::Telemetry> { self.st.counting() }
}

pub enum Decision { Opened(super::open::Opened), Refused(OpenError), NotOurs }

fn initial_message(message: MessageContext, caller: &OpenCaller, prompt: Option<&str>, cloned: bool) -> MessageContext {
    if !matches!(caller, OpenCaller::Owner) { return MessageContext::default(); }
    if prompt.is_some_and(|p| !p.trim().is_empty()) { return message; }
    // Sem pedido, a instrução de instalar as dependências do clone é a mensagem inteira.
    if cloned { message.with_source(hangar_telemetry::events::MessageSource::Hangar) } else { MessageContext::default() }
}

/// Abertura pedida pelo próprio servidor, como dono (a sessão de conserto de um aviso).
pub(crate) async fn open_owned(st: &Arc<AppState>, request: SessionOpenRequest) -> Decision {
    MessageContext::automation(st, true).scope(decide_detached(st, request, OpenCaller::Owner, None, None)).await
}

/// `decide` numa tarefa própria: cliente que desconecta no meio não interrompe a criação (a worktree
/// criada sem o pane ficaria para trás) nem o registro do convidado (`claim`), como o
/// `complete_on_cancel` do Python.
async fn decide_detached(st: &Arc<AppState>, request: SessionOpenRequest, caller: OpenCaller, claim: Option<LoginGuest>, ingress: Option<Arc<crate::runtime::ingress::IngressPass>>) -> Decision {
    let st = st.clone();
    tokio::spawn(MessageContext::current().scope(async move {
        let _ingress = ingress;
        let host = ServerHost::new(st.clone()).await;
        let claim = match (claim, request.creator.as_deref()) {
            (None, Some(creator)) => match host.creator_guest(creator).await {
                Ok(guest) => guest,
                Err(error) => return Decision::Refused(error),
            },
            (claim, _) => claim,
        };
        // A filha de sessão de convidado segue as regras dele, mesmo aberta com o token do dono.
        let caller = claim.as_ref().map_or(caller, |g| OpenCaller::Guest { root: g.root.clone(), asks_approval: g.asks_approval });
        let link = match super::link_plan(&request, &caller) {
            Ok(link) => link,
            Err(error) => return Decision::Refused(error),
        };
        let (link, line_parent) = settle_link(&st, link).await;
        let subagent = request.subagent;
        let opening = claim.as_ref().map(|g| g.id.clone());
        let decision = match (decide(&st, &host, request, caller, line_parent.as_deref(), opening.as_deref()).await, claim) {
            (Decision::Opened(opened), Some(guest)) => {
                let name = opened.body["name"].as_str().unwrap_or_default().to_owned();
                let claimed = host.claim(opened, &guest).await;
                st.login_guests.release_opening(&name);
                match claimed { Ok(opened) => Decision::Opened(opened), Err(error) => Decision::Refused(error) }
            }
            (decision, _) => decision,
        };
        match decision {
            Decision::Opened(mut opened) => {
                let child = opened.body["name"].as_str().unwrap_or_default().to_owned();
                // Antes da ligação: marcada depois, a filha apareceria na lista por um instante.
                if subagent { crate::groups::link_orphans::mark_subagent(&st, &child).await; }
                if let Some(failure) = link_child(&st, link, &child).await {
                    if subagent && !failure.uncertain { crate::groups::link_orphans::clear_subagent(&st, &child).await; }
                    // A filha que leu que a resposta volta sozinha recebe o recado de mandá-la à mão; a que não leu a
                    // linha (sem prompt, Pi/omp/Kimi) não espera retorno nenhum.
                    if let Some(parent) = line_parent.as_deref().filter(|_| opened.child_line) {
                        crate::groups::link_return::line_unlinked(&st, &child, &failure.detail);
                        correct_child_line(&st, &child, parent, failure.uncertain);
                    }
                    failure.record(&mut opened.body);
                }
                Decision::Opened(opened)
            }
            decision => decision,
        }
    })).await.unwrap_or_else(|_| Decision::Refused(OpenError::unfinished("a abertura não terminou")))
}

/// O vínculo depois de ler o grupo da criadora agora (`LinkPlan::settled`) e o pai cuja linha a filha recebe
/// (`LinkPlan::line_parent`).
async fn settle_link(st: &AppState, link: super::LinkPlan) -> (super::LinkPlan, Option<String>) {
    let super::LinkPlan::Join { parent, asked } = &link else { return (link, None) };
    let (parent, asked) = (parent.clone(), *asked);
    let parent_orq = match &st.groups {
        Some(groups) => groups.link(&parent).await.ok().map(|sidecar| sidecar.is_some_and(|s| s.orq)),
        None => None,
    };
    // Só o padrão consulta: a ligação pedida recebe a recusa do grupo como `link_error`.
    let open = !asked && parent_orq == Some(false);
    let orchestrates = open && crate::placement::suggest::orchestrates(st, &parent).await != Ok(false);
    let outsiders = open && !orchestrates && crate::mcp::shared_guard::seen_from_outside(st, &parent).await;
    let link = link.settled(parent_orq, orchestrates, outsiders);
    let line = link.line_parent(parent_orq).map(str::to_owned);
    (link, line)
}

/// A ligação que não se fez, como vai na resposta da abertura: o `link_error` do `link: true`, ou o aviso da ligação
/// padrão (`notice`), para o agente que abriu saber que a resposta final não volta sozinha nem há `child_status`.
/// `uncertain`: a ligação pode ter ficado feita (resposta perdida, registro do retorno não gravado).
pub(super) struct LinkFailure { error: Option<Value>, notice: Option<String>, detail: String, uncertain: bool }

impl LinkFailure {
    /// A falha da rota de grupo ao ligar `child` a `parent`: `code` é o motivo; `asked`, o `link: true`.
    pub(super) fn group(child: &str, parent: &str, code: String, uncertain: bool, asked: bool) -> LinkFailure {
        if asked {
            tracing::warn!(code = "erro_link_grupo", session = %child, parent = %parent, detail = %code, "a sessão abriu sem ligação");
            // `uncertain`: a ligação pode ter ficado feita, sem o retorno; quem pediu diz isso em vez de "sem a ligação".
            let mut error = json!({"code": "erro_link_grupo", "detail": code});
            if uncertain { error["uncertain"] = json!(true); }
            return LinkFailure { error: Some(error), notice: None, detail: code, uncertain };
        }
        let notice = if uncertain {
            tracing::warn!(code = "link_default_unconfirmed", session = %child, parent = %parent, detail = %code, "a ligação padrão não se confirmou: a sessão pode ter ficado ligada");
            format!("a ligação de {child} com '{parent}' não se confirmou ({code}): a resposta final pode não voltar sozinha; peça a ela por `send` que mande o resultado")
        } else {
            tracing::warn!(code = "link_default_refused", session = %child, parent = %parent, detail = %code, "a sessão abriu solta: o grupo recusou a ligação padrão");
            format!("{child} abriu solta, sem ligação a '{parent}' ({code}): a resposta final não volta sozinha; peça a ela por `send` que mande o resultado")
        };
        LinkFailure { error: None, notice: Some(notice), detail: code, uncertain }
    }

    pub(super) fn record(self, body: &mut Value) {
        if let Some(notice) = self.notice { crate::placement::forward::add_avisos(body, vec![notice]); }
        if let (Some(error), Some(fields)) = (self.error, body.as_object_mut()) { fields.insert("link_error".into(), error); }
    }
}

/// A resposta da rota se perdeu depois de ela agir: a filha pode ter ficado ligada.
pub(super) fn link_uncertain(code: &str) -> bool {
    matches!(code, "groups_bridge_reply" | "erro_grupo_dono_indisponivel")
}

/// A resposta da rota `pair` da ligação: `None` ligou; senão o motivo e se a ligação pode ter ficado feita. O 200 com
/// `erro_link_registro` ligou sem gravar o registro do retorno: a resposta final pode não voltar sozinha.
pub(super) fn pair_failure(reply: &Value) -> Option<(String, bool)> {
    if reply["status"] == 200 {
        let code = reply["body"]["warning"]["code"].as_str()?;
        return (code == "erro_link_registro").then(|| (code.to_owned(), true));
    }
    let detail = &reply["body"]["detail"];
    let code = detail["code"].as_str().or(detail.as_str()).map_or_else(|| format!("http_{}", reply["status"]), str::to_owned);
    let uncertain = link_uncertain(&code);
    Some((code, uncertain))
}

/// A filha que leu que a resposta volta sozinha recebe, pela fila dela, o recado de mandá-la à mão.
fn correct_child_line(st: &Arc<AppState>, child: &str, parent: &str, uncertain: bool) {
    let message = MessageContext::automation(st, true);
    let (st, child, text) = (st.clone(), child.to_owned(), hangar_delegation::guidance::unlinked_notice(parent, uncertain));
    tokio::spawn(message.scope(async move {
        if let Err(error) = crate::session_write::input::deliver_text(&st, &child, &text).await {
            tracing::warn!(code = "link_line_correction_failed", session = %child, error = %error, "a filha não recebeu o recado de mandar a resposta à mão");
        }
    }));
}

/// Põe a sessão aberta (`child`, `srv::nome` quando abriu noutra máquina) no grupo da criadora pela rota
/// de grupo. Falhar não fecha a sessão.
async fn link_child(st: &Arc<AppState>, link: super::LinkPlan, child: &str) -> Option<LinkFailure> {
    let (parent, asked) = match link {
        super::LinkPlan::No => return None,
        super::LinkPlan::Unlinked(code, detail) => {
            return Some(LinkFailure { error: Some(json!({"code": code, "detail": detail})), notice: None, detail: detail.to_owned(), uncertain: false });
        }
        super::LinkPlan::Join { parent, asked } => (parent, asked),
    };
    let (code, uncertain) = match crate::groups::bridge::route(st.clone(), &parent, json!({"peer": child, "link": true})).await {
        Ok(reply) => {
            let warning = &reply["body"]["warning"];
            if reply["status"] == 200 && !warning.is_null() {
                tracing::warn!(code = "link_pair_warning", session = %child, parent = %parent, warning = %warning["code"], "a filha ficou ligada, com aviso do grupo");
            }
            pair_failure(&reply)?
        }
        Err(failed) => {
            tracing::warn!(code = %failed.code, detail = %failed.detail, session = %child, "a ligação ao grupo falhou");
            let uncertain = link_uncertain(&failed.code);
            (failed.code, uncertain)
        }
    };
    Some(LinkFailure::group(child, &parent, code, uncertain, asked))
}

/// Resolve e abre o que é do Rust: com terminal de todo provedor, e o Claude e o Codex sem terminal.
/// Recusa da resolução é do Rust: as dele são as do Python mais os consertos.
/// `child_of`: o pai cuja linha vai no começo do primeiro prompt da filha ligada. `guest`: o id do convidado que vai
/// ser o dono, que quem chama grava depois e então solta com `release_opening`.
pub async fn decide(st: &Arc<AppState>, host: &ServerHost, mut request: SessionOpenRequest, caller: OpenCaller, child_of: Option<&str>,
                    guest: Option<&str>) -> Decision {
    // A reserva pré-aquecida é só do dono: o nome derivado que só ela segura fica para esta abertura.
    let owner = matches!(caller, OpenCaller::Owner);
    request.take_reserved_name = owner;
    let mut adopting = match request.prewarm.take() {
        Some(id) if owner => Some(super::adopt::Adopting::take(st.prewarm.clone(), &id, &mut request).await),
        _ => None,
    };
    let decision = decide_adopting(st, host, &request, &caller, child_of, guest, adopting.as_mut()).await;
    if let Some(adopting) = adopting {
        let error = match &decision { Decision::Refused(error) => Some(error), _ => None };
        let name = match &decision { Decision::Opened(opened) => opened.body["name"].as_str().unwrap_or_default(), _ => request.name.as_deref().unwrap_or_default() };
        host.diary(vec![adopting.finish(name, error).await]);
    }
    decision
}

async fn decide_adopting(st: &Arc<AppState>, host: &ServerHost, request: &SessionOpenRequest, caller: &OpenCaller, child_of: Option<&str>,
                         guest: Option<&str>, mut adopting: Option<&mut super::adopt::Adopting>) -> Decision {
    let facts_env = host.env.clone();
    let runtime = tokio::runtime::Handle::current();
    let (request_for_facts, caller_for_facts, accounts) = (request.clone(), caller.clone(), st.accounts.clone());
    let resolved = tokio::task::spawn_blocking(move || {
        let facts = super::facts::LocalFacts::shared(facts_env, &accounts, runtime);
        super::resolve_open(&request_for_facts, &caller_for_facts, &facts)
    }).await;
    let mut resolved = match resolved.unwrap_or_else(|_| Err(OpenError::unfinished("a resolução da abertura não terminou"))) {
        Ok(resolved) => resolved,
        Err(error) => {
            if let Some(events) = super::open::refusal_diary(crate::mods::state::random_hex(8), request.name.as_deref().unwrap_or(""), super::open::requested_provider(request), &error) {
                host.diary(events);
                super::open::count_open_failed(host.telemetry(), caller, super::open::requested_provider(request), &error, request.name.as_deref().unwrap_or(""), Vec::new());
            }
            return Decision::Refused(error);
        }
    };
    // O spec desta resolução contra o guardado na reserva: nada resolvido nem montado de novo para ela.
    if let Some(adopting) = adopting.as_deref_mut() { adopting.compare(&resolved).await; }
    if !super::open::opens_here(&resolved.spec) { return Decision::NotOurs; }
    let message = initial_message(MessageContext::current(), caller, resolved.initial_prompt.as_deref(), false);
    let (provider, terminal) = (resolved.spec.provider.name(), resolved.spec.surface == super::Surface::Terminal);
    let verified_coord = crate::coordination_beta::enabled(st);
    let child_line = child_of.is_some_and(|parent| super::prefix_child_line_for(&mut resolved, parent, verified_coord));
    if let super::Account::Codex { account_id } = &resolved.spec.account {
        match codex_preparation(st,account_id,resolved.spec.bench_isolation.is_some()).await {
            Ok(warning) => resolved.warnings.extend(warning),
            Err(error) => return Decision::Refused(error),
        }
    }
    // Antes de o agente nascer: o MCP dele já age como o convidado até o dono ser gravado.
    let name = resolved.spec.name.clone();
    if let Some(id) = guest { st.login_guests.hold_opening(&name, id); }
    match super::open::open_adopting(host, resolved, caller, adopting).await {
        Ok(mut opened) => {
            // Antes do sucesso, a abertura ainda pode desfazer a fila do primeiro pedido.
            message.accepted(st, provider, terminal, false);
            opened.child_line = child_line;
            Decision::Opened(opened)
        }
        Err(error) => { st.login_guests.release_opening(&name); Decision::Refused(error) }
    }
}

/// Pede o preparo da conta Codex ao fundo; o que falta nela volta como aviso, nunca como recusa. Só a sessão isolada
/// da bancada (`isolated`) recusa a conta sem o primeiro preparo, e aqui: recusada na subida, a bancada só veria o prazo.
async fn codex_preparation(st: &AppState, account_id: &str, isolated: bool) -> Result<Option<String>,OpenError> {
    let refused = |error: crate::accounts::catalog::AccountError| OpenError::new(error.status,error.code,error.message);
    let account = st.accounts.resolve(crate::accounts::Provider::Codex,account_id).map_err(refused)?;
    let prepared = crate::accounts::AccountService::prepared(&account);
    let status = st.accounts.prepare_for_session(&account,crate::accounts::http::bridge(st).ok()).await.map_err(refused)?;
    if isolated && !prepared { return Err(isolated_refusal(&status)); }
    Ok(preparation_warning(&status, prepared))
}

/// 409: a bancada devolve a execução à fila com o motivo. O 503 ela lê como "não sei se abriu" e registra falha do agente.
fn isolated_refusal(status: &Value) -> OpenError {
    let reason = if status["status"] == "error" { format!("o primeiro preparo da conta Codex falhou{}", issue_codes(status)) }
        else { "a conta Codex ainda não terminou o primeiro preparo".to_owned() };
    OpenError::new(409,"codex_account_preparing",format!("{reason}; a bancada isolada mediria sem os plugins e as skills"))
}

/// Os códigos das pendências sem repetição, entre parênteses; sem nenhum, vazio.
fn issue_codes(status: &Value) -> String {
    let mut codes: Vec<&str> = Vec::new();
    for code in status["issues"].as_array().into_iter().flatten().filter_map(|issue| issue["code"].as_str()) {
        if !codes.contains(&code) { codes.push(code); }
    }
    if codes.is_empty() { String::new() } else { format!(" ({})", codes.join(", ")) }
}

/// `prepared` = algum preparo desta conta já terminou; antes disso ela pode abrir sem os plugins e as skills.
fn preparation_warning(status: &Value, prepared: bool) -> Option<String> {
    match (status["status"].as_str(), prepared) {
        (Some("partial"), _) => Some(format!("a sincronização da conta Codex terminou com pendências{}; a sessão abriu assim mesmo. \
            Confira a sincronização da conta", issue_codes(status))),
        (Some("error"), prepared) => {
            tracing::warn!(code = "codex_account_opened_after_error", "a conta Codex abriu com o preparo anterior em erro");
            (!prepared).then(|| format!("a última sincronização da conta Codex falhou{}; a sessão abriu assim mesmo e pode estar sem plugins e skills", issue_codes(status)))
        }
        (Some("ready"), _) | (_, true) => None,
        _ => Some("os plugins e as skills da conta Codex ainda estão sincronizando ao fundo; a sessão abriu assim mesmo e pode estar sem eles".to_owned()),
    }
}

/// A linha `api.servidor` do middleware de acesso do Python, para o pedido que o Rust atendeu
/// (o que segue ao Python ele mesmo registra).
pub(crate) fn access_line(route: &str, status: u16, ms: u64, req: &str) -> Value {
    let level = if status >= 500 { "erro" } else if status >= 400 { "aviso" } else { "ok" };
    json!({"evento": "api.servidor", "nivel": level, "detalhe": route, "codigo": status.to_string(), "ms": ms, "etapa": "cabecalhos", "req": req})
}

fn access_diary(route: &str, response: &Response, started: Instant, req: &str) {
    let mut line = access_line(route, response.status().as_u16(), started.elapsed().as_millis() as u64, req);
    if let Some(failure) = response.extensions().get::<crate::diag::FailureCode>() { line["motivo"] = json!(failure.0); }
    crate::diag::record(crate::diag::diary_dir(), vec![line], "acesso");
}

/// Os avisos de saída que não chegaram ao grupo antigo, na frase que a criação devolve em `avisos`.
pub(crate) fn exit_warnings(errs: &[Value]) -> Vec<String> {
    if errs.is_empty() { return Vec::new(); }
    vec![format!("A sessão antiga saiu do grupo, mas o aviso de saída falhou: {}", crate::groups::routes::failures_text(errs))]
}

pub(crate) fn reply(error: &OpenError) -> Response {
    crate::diag::coded_json(error.status, error.code, error.body())
}

/// A criadora como ela é lida aqui (`None`: não achada), para a abertura noutra máquina, onde ela não existe.
pub(crate) async fn creator_here(st: &Arc<AppState>, name: &str) -> Result<Option<super::resolve::CreatorFacts>, OpenError> {
    let (name, accounts, runtime) = (name.to_owned(), st.accounts.clone(), tokio::runtime::Handle::current());
    tokio::task::spawn_blocking(move || {
        use super::OpenFacts;
        super::facts::LocalFacts::shared(accounts.env.clone(), &accounts, runtime).creator(&name)
    }).await.unwrap_or_else(|_| Err(OpenError::unfinished("a leitura da sessão criadora não terminou")))
}

/// A abertura que a escolha mandou a outra máquina: a resposta é a de lá, com `target`, `placement` e o
/// vínculo, feito daqui (a criadora é daqui; lá a filha nasce sem ela). A pasta só fica reservada para
/// lá (`reserve`) quando lá confirmou: abertura recusada ou incerta não prende a próxima.
async fn forwarded(st: &Arc<AppState>, server: &str, body: &Value, placement: Option<Value>, cloned: bool, reserve: Option<(String, String)>,
    mut warnings: Vec<String>, link: super::LinkPlan) -> Response {
    use crate::groups::peers::PeerError;
    let peers = st.peers.with_message_source(MessageContext::current().wire_source());
    let opened = crate::placement::forward::open(&peers, server, body, true).await
        .and_then(|info| if info["name"].is_string() { Ok(info) } else { Err(PeerError::Transport(format!("{server}: resposta da abertura sem o nome"))) });
    match opened {
        Ok(mut info) => {
            if let Some((root, id)) = reserve { st.placement_reservations.reserve(&root, &id); }
            let target = format!("{server}::{}", info["name"].as_str().unwrap_or_default());
            if let Some(failure) = link_child(st, link, &target).await { failure.record(&mut info); }
            if let Some(fields) = info.as_object_mut() {
                fields.insert("target".into(), json!(target));
                if let Some(placement) = placement { fields.insert("placement".into(), placement); }
            }
            if cloned { warnings.push(super::baton::FRESH_CLONE_NOTE.to_owned()); }
            crate::placement::forward::add_avisos(&mut info, warnings);
            crate::session_write::json_response(StatusCode::OK, info)
        }
        Err(error) => {
            let (status, body) = crate::placement::forward::failure(server, &error);
            let code = match error {
                PeerError::Refused { .. } => "placement_forward_refused",
                PeerError::Unknown => "placement_machine_unknown",
                _ => "placement_uncertain",
            };
            crate::diag::coded(crate::session_write::json_response(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), body), code)
        }
    }
}

/// `POST /api/sessions`: o dono e o convidado com login abrem Claude com terminal no Rust (o do
/// convidado na pasta dele, com o dono registrado no `guests.json`). Corpo que não é pedido válido é o 422
/// do Rust, e o que não abre aqui recebe a recusa que o Python dava; quem não é dono nem convidado segue
/// ao `pass`, que o recusa.
pub async fn create(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (started, diag) = (Instant::now(), crate::routes::diag_req(&req));
    let (fwd, owner) = match crate::routes::gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let message = MessageContext::request(&st, &req, owner);
    let (mut parts, body) = req.into_parts();
    // Só o Rust diz ao Python que já olhou.
    parts.headers.remove(DECLINED);
    let Ok(bytes) = to_bytes(body, crate::session_write::BODY_LIMIT).await else {
        return crate::session_write::too_large(&parts.headers);
    };
    // O porteiro já disse quem é; o MCP da sessão do convidado chega assim, sem o token dele.
    let admitted = parts.extensions.get::<crate::login_guests::gate::Login>()
        .map(|login| LoginGuest { id: login.guest.id.clone(), name: login.guest.name.clone(), root: login.guest.root.clone(), asks_approval: login.guest.asks_approval });
    let guest = if owner { None } else {
        admitted.or_else(|| crate::auth::presented_token(&parts.headers, parts.uri.query(), &parts.method, fwd.https)
            .and_then(|token| login_guest(&AccountEnvironment::capture().claude_base, &token)))
    };
    let pass = |parts: axum::http::request::Parts, bytes: axum::body::Bytes| {
        let st = st.clone();
        async move { crate::routes::pass(&st, Request::from_parts(parts, Body::from(bytes)), &fwd).await }
    };
    if !owner && guest.is_none() { return pass(parts, bytes).await; }
    let Ok(mut request) = SessionOpenRequest::parse(&bytes) else { return crate::session_write::invalid_body(&parts.headers) };
    request.from_bench = owner && parts.headers.get(hangar_bench::OPEN_KEY_HEADER)
        .is_some_and(|key| key.as_bytes() == hangar_bench::open_key(&st.cfg.auth_token).as_bytes());
    let _progress = super::open::Progress::track(request.name.as_deref().unwrap_or(""));
    let caller = guest.as_ref().map_or(OpenCaller::Owner, |g| OpenCaller::Guest { root: g.root.clone(), asks_approval: g.asks_approval });
    let done = |mut response: Response| {
        crate::routes::cors(&parts.headers, response.headers_mut());
        access_diary("POST /api/sessions", &response, started, &diag);
        response
    };
    use crate::placement::suggest::Step;
    // Antes da escolha de máquina: lá o pedido chegaria sem dizer de quem veio.
    if let Some(error) = request.bench_refusal() { return done(reply(&error)); }
    // A sessão de convidado abre filha pelo token do dono: vale a mesma recusa, antes de a pasta nascer.
    let by_guest = || guest.is_some() || request.creator.as_deref().is_some_and(|creator| match read_guests(&st.accounts.env.claude_base) {
        Ok(raw) => raw.is_some_and(|raw| raw["sessions"].get(creator).is_some()),
        Err(_) => true,
    });
    if request.assistant_folder && by_guest() {
        return done(reply(&OpenError::new(403, "erro_fora_da_pasta", "o convidado só abre sessão dentro da pasta dele")));
    }
    // Ligação recusada não chega a escolher máquina nem a clonar; a abertura aqui confere de novo.
    let link = match super::link_plan(&request, &caller) {
        Ok(link) => link,
        Err(error) => return done(reply(&error)),
    };
    let placement = match crate::placement::suggest::step(&st, &request, &caller).await {
        Step::Here(placement) => {
            if guest.is_none() && let Err(error) = crate::placement::suggest::name_account_here(&st, &mut request).await { return done(reply(&error)); }
            placement
        }
        Step::Refused(error) => return done(reply(&error)),
        Step::There { server, body, placement, cloned, reserve, warnings } => {
            let message = initial_message(message, &caller, request.initial_prompt.as_deref(), cloned);
            // Lá a filha nasce sem a linha de filha: o corpo vai sem criadora.
            let (link, _) = settle_link(&st, link).await;
            return done(message.scope(forwarded(&st, &server, &body, placement, cloned, reserve, warnings, link)).await);
        }
    };
    if std::mem::take(&mut request.assistant_folder) {
        request.cwd = match crate::own_assistant::session_folder(&st, request.name.as_deref().unwrap_or("")).await {
            Ok(folder) => folder,
            Err(error) => return done(reply(&error)),
        };
    }
    match message.scope(decide_detached(&st, request, caller, guest, None)).await {
        Decision::Opened(mut opened) => {
            // O nome que vale em recado e fechamento: aqui, o próprio.
            if let Some(placement) = placement && let Some(fields) = opened.body.as_object_mut() {
                let target = fields.get("name").cloned().unwrap_or(Value::Null);
                fields.insert("placement".into(), placement);
                fields.insert("target".into(), target);
            }
            done(crate::session_write::json_response(StatusCode::OK, opened.body))
        }
        Decision::Refused(error) => done(reply(&error)),
        // Só Pi, omp e Kimi sem terminal chegam aqui (`opens_here`): a combinação não existe, o servidor está de pé.
        Decision::NotOurs => done(reply(&OpenError::new(400, "erro_orq_headless_provider", "sem terminal só vale para claude ou codex"))),
    }
}

/// Valida um pedido de abertura local sem criar a sessão (recusa `machine` remota ou `"auto"`,
/// usando `st.current_server_id()` para máquinas identificadas pelo Connect).
pub(crate) fn parse_local_open_request(st: &AppState, raw: &[u8]) -> Result<SessionOpenRequest, Response> {
    let normalized = match serde_json::from_slice::<serde_json::Value>(raw) {
        Ok(serde_json::Value::Object(mut obj)) => {
            let needs_cwd = obj.get("cwd").and_then(serde_json::Value::as_str).is_none_or(|s| s.trim().is_empty());
            if needs_cwd {
                obj.insert("cwd".into(), serde_json::Value::String(st.accounts.env.home.to_string_lossy().into_owned()));
            }
            serde_json::to_vec(&obj).unwrap_or_else(|_| raw.to_vec())
        }
        _ => raw.to_vec(),
    };
    let Ok(request) = SessionOpenRequest::parse(&normalized) else {
        return Err(crate::session_write::json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({"detail": {"code": "erro_corpo_invalido", "params": {}, "msg": "corpo inválido"}}),
        ));
    };
    let my_id = st.current_server_id();
    if let Some(m) = request.machine.as_deref().map(str::trim).filter(|m| !m.is_empty())
        && (m.eq_ignore_ascii_case("auto") || m != my_id.as_str())
    {
        return Err(crate::session_write::json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({"detail": {"code": "erro_org_accept_maquina_remota", "params": {}, "msg": "para abrir nova sessão no aceite de par, envie o pedido à máquina de destino sem machine remota/auto"}}),
        ));
    }
    Ok(request)
}

/// Abre uma sessão **localmente** a partir de um pedido já validado por [`parse_local_open_request`],
/// devolvendo `(nome, life)` capturado antes de liberar o `NameClaim`.
pub(crate) async fn open_parsed_local_for_owner(st: &Arc<AppState>, request: SessionOpenRequest) -> Result<(String, Option<String>), Response> {
    let _progress = super::open::Progress::track(request.name.as_deref().unwrap_or(""));
    match decide_detached(st, request, OpenCaller::Owner, None, None).await {
        Decision::Opened(opened) => {
            let name = opened
                .body
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| reply(&OpenError::new(500, "erro_criacao_sessao", "sessão aberta sem nome")))?;
            Ok((name, opened.life))
        }
        Decision::Refused(error) => Err(reply(&error)),
        Decision::NotOurs => Err(reply(&OpenError::new(400, "erro_orq_headless_provider", "sem terminal só vale para claude ou codex"))),
    }
}

#[cfg(test)]
pub(crate) async fn open_local_for_owner(st: &Arc<AppState>, raw: &[u8]) -> Result<String, Response> {
    let request = parse_local_open_request(st, raw)?;
    open_parsed_local_for_owner(st, request).await.map(|(name, _)| name)
}

/// `GET /api/sessions/creation-progress?name=`: o passo da criação em curso, do dono e do convidado com
/// login (as duas pontas que criam). O resto segue ao Python, que recusa.
pub async fn creation_progress(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (fwd, owner) = match crate::routes::gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let guest = !owner && (req.extensions().get::<crate::login_guests::gate::Login>().is_some()
        || crate::auth::presented_token(req.headers(), req.uri().query(), req.method(), fwd.https)
            .and_then(|token| login_guest(&AccountEnvironment::capture().claude_base, &token)).is_some());
    if !owner && !guest { return crate::routes::pass(&st, req, &fwd).await; }
    let name = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "name").map(|(_, v)| v.into_owned());
    let mut response = crate::session_write::json_response(StatusCode::OK, super::open::progress(name.as_deref().unwrap_or("")));
    crate::routes::cors(req.headers(), response.headers_mut());
    response
}

/// O passo do preparo do bastão: a reescrita pelo modelo (até 180 s) tem passo próprio.
pub(super) fn baton_step(asked: &Value) -> &'static str {
    if asked["resumo_por_modelo"] == true { "resumo_modelo" } else { "resumo" }
}

async fn prepare_baton_engine(st:&AppState,asked:&mut Value)->Result<(),OpenError>{
    if asked.get("provider").is_none(){
        let provider=if !asked["config_dir"].is_null()||asked["engine"].as_str().is_some_and(|v|!v.is_empty()){"claude".to_owned()}
        else if !asked["codex_account"].is_null(){"codex".to_owned()}
        else if asked["omp_profile"].as_str().is_some_and(|v|!v.is_empty()){"omp".to_owned()}
        else{crate::session_open::resolve::choose_provider(&crate::engines::providers::read(&st.accounts).await?.selection).name().to_owned()};
        asked["provider"]=json!(provider);
    }
    let account=asked["engine_account"].as_str().map(str::to_owned);
    let expected=asked["engine_binding"].as_str().map(str::to_owned);
    if account.is_none() && expected.is_none() { return Ok(()); }
    let engine=asked["engine"].as_str().unwrap_or("");
    if asked["provider"]!="claude"||engine.is_empty(){return Err(OpenError::new(400,"erro_cliproxy_conta","conta ChatGPT exige Claude com motor CLIProxyAPI local"));}
    let (engine,model)=(engine.to_owned(),asked["model"].as_str().map(str::to_owned));
    let accounts=st.accounts.clone();let runtime=tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move||{
        use super::OpenFacts;
        let facts=super::facts::LocalFacts::shared(accounts.env.clone(),&accounts,runtime);
        let (account, binding) = facts.engine_account(&engine, account.as_deref())?;
        if expected.is_some() && binding != expected {
            return Err(OpenError::new(409, "erro_cliproxy_conta", "A conta vinculada ao motor mudou. Reabra a tela de nova sessão."));
        }
        if let Some(account) = account { facts.fixed_engine_model(&engine, &account, model.as_deref())?; }
        Ok(())
    }).await.map_err(|_|OpenError::new(500,"erro_cliproxy_conta","a validação da conta do motor foi interrompida"))?
}

pub async fn bastao(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (_, owner) = match crate::routes::gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let (mut parts, body) = req.into_parts();
    parts.headers.remove(DECLINED);
    let Ok(bytes) = to_bytes(body, crate::session_write::BODY_LIMIT).await else {
        return crate::session_write::too_large(&parts.headers);
    };
    let headers = parts.headers.clone();
    let mut asked = crate::orchestration::codec::ValueGuard(serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null));
    if owner && asked.is_object() {
        if let Err(error)=prepare_baton_engine(&st,&mut asked).await {return reply(&error);}
    }
    let bytes=if owner && asked.is_object(){serde_json::to_vec(&asked.0).expect("Pedido JSON já lido").into()}else{bytes};
    let successor = asked["name"].as_str().unwrap_or_default().to_owned();
    let _progress = super::open::Progress::track(&successor);
    super::open::progress_step(&successor, baton_step(&asked), json!({}));
    let framed = match super::baton::frame(&headers,&bytes) {
        Ok(value) => value,
        Err(mut response) => { crate::http_cors::apply(&headers,&mut response); return response; }
    };
    let auth_request = Request::from_parts(parts,Body::empty());
    if let Err(mut response) = crate::routes::owner_gate(&st,peer,&auth_request).await {
        crate::http_cors::apply(&headers,&mut response); return response;
    }
    let message = MessageContext::request(&st, &auth_request, true).with_source(hangar_telemetry::events::MessageSource::Hangar);
    let name = crate::workspace_http::name_tail(auth_request.uri().path()).0.unwrap_or_default();
    let prepared = match super::baton::prepare(&st,&name,&framed).await {
        Ok(prepared) => prepared,
        Err(mut response) => { crate::http_cors::apply(&headers,&mut response); return response; }
    };
    let mut response = match SessionOpenRequest::parse(prepared.body["open"].to_string().as_bytes()) {
        Err(_) => reply(&OpenError::new(502, "erro_criacao_sessao", "o preparo do bastão não devolveu um pedido de abertura").because("baton_invalid")),
        Ok(request) => match message.scope(decide_detached(&st, request, OpenCaller::Owner, None, Some(prepared._ingress.clone()))).await {
            Decision::Opened(opened) => crate::session_write::json_response(StatusCode::OK, json!({"name": opened.body["name"],
                "dossie": prepared.body["dossie"], "texto": prepared.body["texto"], "kickoff": prepared.body["kickoff"], "aviso": prepared.body["aviso"],
                "avisos": opened.body["avisos"]})),
            Decision::Refused(error) => reply(&error),
            Decision::NotOurs => reply(&OpenError::new(500, "erro_criacao_sessao", "a sucessora do bastão não abre com terminal no Rust").because("baton_invalid")),
        },
    };
    crate::routes::cors(&headers, response.headers_mut());
    response
}

/// `POST /api/archive/{project}/{session_id}/resume`: a conversa do Arquivo volta numa sessão nova, pela
/// resolução da criação. Dono pela porta pública ou pelo repasse do Python (Connect).
pub async fn serve_archive_resume(st: &Arc<AppState>, project: &str, sid: &str, bytes: &[u8], guest: Option<LoginGuest>) -> Response {
    let body = match super::archive::ArchiveBody::parse(bytes) {
        Ok(body) => body,
        Err(error) => return reply(&error),
    };
    match resume_archived_as(st, project, sid, body, guest).await {
        Ok(body) => crate::session_write::json_response(StatusCode::OK, body),
        Err(error) => reply(&error),
    }
}

/// A retomada do Arquivo; `-` no lugar do projeto procura a conversa pelo id.
pub async fn resume_archived(st: &Arc<AppState>, project: &str, sid: &str, body: super::archive::ArchiveBody) -> Result<Value, OpenError> {
    resume_archived_as(st, project, sid, body, None).await
}

/// A retomada pedida pelo convidado com login: só conversa do Arquivo dele, sem escolher conta, aberta
/// como ele e registrada no nome dele.
async fn resume_archived_as(st: &Arc<AppState>, project: &str, sid: &str, mut body: super::archive::ArchiveBody, guest: Option<LoginGuest>)
    -> Result<Value, OpenError> {
    if guest.is_some() { (body.config_dir, body.codex_account) = (None, None); }
    let caller = guest.as_ref().map_or(OpenCaller::Owner, |g| OpenCaller::Guest { root: g.root.clone(), asks_approval: g.asks_approval });
    let copy = if let OpenCaller::Guest { root, .. } = &caller {
        let (machine, root, p, s) = (st.archive_machine(), hangar_workspace::real(root), project.to_owned(), sid.to_owned());
        let provider = super::AgentProvider::parse(&body.provider)
            .ok_or_else(|| OpenError::new(400, "erro_provider_invalido", "provider invalido"))?;
        let copy = tokio::task::spawn_blocking(move || crate::archive_list::guest_copy(&machine, &root, &p, &s, provider)).await
            .unwrap_or_else(|_| Err(OpenError::unfinished("a conferência da conversa não terminou")))?;
        if copy.is_none() { return Err(OpenError::new(404, "erro_transcript_nao_encontrado", "transcript not found")); }
        copy
    } else { None };
    let st = st.clone();
    let (project, sid) = (project.to_owned(), sid.to_owned());
    let start_hidden = super::open::START_HIDDEN.try_with(|()| true).unwrap_or(false);
    // Tarefa própria: cliente que desconecta não deixa a conversa movida de conta sem a sessão.
    let task = async move {
        let host = ServerHost::new(st.clone()).await;
        let live = host.live_sessions().await?;
        let (env, runtime, server_projects) = (host.env.clone(), tokio::runtime::Handle::current(), host.server_projects());
        let (p, s, accounts, open_caller) = (project.clone(), sid.clone(), st.accounts.clone(), caller.clone());
        let planned = tokio::task::spawn_blocking(move || {
            let facts = super::facts::LocalFacts::shared(env.clone(), &accounts, runtime);
            let config_dirs = super::OpenFacts::config_dirs(&facts)?;
            let w = super::archive::Where { home: &env.home, env: &env.base, server_projects: &server_projects, config_dirs: &config_dirs, live: &live };
            let plan = super::archive::plan(&w, &facts, &p, &s, body)?;
            // A retomada abre o transcript que o plano achou: o do convidado tem de ser a cópia autorizada.
            if copy.as_ref().is_some_and(|c| !c.opens(&plan.found.transcript)) {
                return Err(OpenError::new(404, "erro_transcript_nao_encontrado", "transcript not found"));
            }
            let resolved = super::resolve_open(&plan.request, &open_caller, &facts)?;
            Ok::<_, OpenError>((plan, resolved))
        }).await.unwrap_or_else(|_| Err(OpenError::unfinished("a resolução da retomada não terminou")));
        let (plan, resolved) = planned?;
        let _progress = super::open::Progress::track(&resolved.spec.name);
        let project = plan.project.clone();
        // Antes de o agente nascer: o MCP dele já age como o convidado até o dono ser gravado; a marca sai
        // ao fim do bloco, também em pânico ou cancelamento.
        let _opening = guest.as_ref().map(|guest| crate::login_guests::gate::Opening::hold(st.login_guests.clone(), &resolved.spec.name, &guest.id));
        let opened = super::archive::open_as(&host, plan, resolved, &project, &sid, &caller).await?;
        match &guest {
            Some(guest) => host.claim(opened, guest).await.map(|opened| opened.body),
            None => Ok(opened.body),
        }
    };
    let handle = if start_hidden {
        tokio::spawn(super::open::START_HIDDEN.scope((), task))
    } else {
        tokio::spawn(task)
    };
    handle.await.unwrap_or_else(|_| Err(OpenError::unfinished("a retomada não terminou")))
}

/// A rota pública do Arquivo: o dono e o convidado com login; o resto recebe a recusa do `pass`.
pub async fn archive_resume(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>,
                            axum::extract::Path((project, sid)): axum::extract::Path<(String, String)>, req: Request) -> Response {
    let (started, diag) = (Instant::now(), crate::routes::diag_req(&req));
    let (fwd, owner) = match crate::routes::gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let guest = if owner { None } else {
        req.extensions().get::<crate::login_guests::gate::Login>()
            .map(|login| LoginGuest { id: login.guest.id.clone(), name: login.guest.name.clone(), root: login.guest.root.clone(), asks_approval: login.guest.asks_approval })
    };
    if !owner && guest.is_none() { return crate::routes::pass(&st, req, &fwd).await; }
    let headers = req.headers().clone();
    let Ok(bytes) = to_bytes(req.into_body(), crate::session_write::BODY_LIMIT).await else {
        return crate::session_write::too_large(&headers);
    };
    let mut response = serve_archive_resume(&st, &project, &sid, &bytes, guest).await;
    crate::routes::cors(&headers, response.headers_mut());
    access_diary("POST /api/archive/{project}/{session_id}/resume", &response, started, &diag);
    response
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn message_source_automation_same_text_and_guest_exclusion() {
        use super::{MessageContext, OpenCaller, initial_message};
        use hangar_telemetry::events::{Event, MessageSource};
        let home = tempfile::tempdir().unwrap();
        let st = crate::telemetry_hooks::test_state(home.path(), true);
        let text = Some("[de: filha] terminei");
        let guest = OpenCaller::Guest { root: "/g".into(), asks_approval: false };
        let owner = OpenCaller::Owner;
        let scheduled = MessageContext::automation(&st, true);
        let agent = MessageContext::authorized(&st, MessageSource::Agent);
        initial_message(scheduled, &owner, text, false).accepted(&st, "claude", false, false);
        initial_message(scheduled, &guest, text, false).accepted(&st, "claude", false, false);
        initial_message(agent, &owner, None, false).accepted(&st, "claude", false, false);
        for source in [scheduled, agent, MessageContext::automation(&st, false)] {
            source.scope(async { MessageContext::current().accepted(&st, "claude", false, false) }).await;
        }
        let mut sent = crate::telemetry_hooks::counted(st.counting().unwrap(), Event::MessageSent, "sent_by");
        sent.sort();
        assert_eq!(sent, [("agent".into(), 1), ("hangar".into(), 2)]);
        MessageContext::default().scope(async {
            assert_eq!(MessageContext::automation(&st, true).wire_source(), "excluded");
        }).await;
    }

    #[test]
    fn message_source_automation_forwarding_and_fresh_clone() {
        use super::{Body, MessageContext, OpenCaller, Request, initial_message};
        let home = tempfile::tempdir().unwrap();
        let st = crate::telemetry_hooks::test_state(home.path(), true);
        let owner = OpenCaller::Owner;
        let remote = |source: &str| {
            let request = Request::builder().header("x-hangar-message-source", source).body(Body::empty()).unwrap();
            MessageContext::request(&st, &request, true)
        };
        for source in ["agent", "person", "unknown", "excluded"] {
            let forwarded = initial_message(remote(source), &owner, Some("tarefa"), true);
            let dest = remote(forwarded.wire_source());
            initial_message(dest, &owner, Some("clone e tarefa"), false).accepted(&st, "codex", true, false);
        }
        let old = MessageContext::request(&st, &Request::new(Body::empty()), true);
        assert_eq!(initial_message(old, &owner, Some("tarefa"), false).wire_source(), "unknown");
        assert_eq!(initial_message(old, &owner, Some("  "), true).wire_source(), "hangar");
        assert_eq!(initial_message(remote("excluded"), &owner, None, true).wire_source(), "excluded");
        let mut sent = st.counting().unwrap().counters().into_iter().map(|c| {
            assert_eq!(c.dims["surface"], "terminal");
            (c.dims["sent_by"].clone(), c.count)
        }).collect::<Vec<_>>();
        sent.sort();
        assert_eq!(sent, [("agent".into(), 1), ("person".into(), 1), ("unknown".into(), 1)]);
    }

    /// O dono não foi gravado e o terminal não saiu: a recusa leva o nome da sessão que pode ter ficado de pé.
    #[tokio::test]
    async fn a_failed_claim_whose_session_did_not_close_says_which_one() {
        use std::sync::Arc;
        let home = tempfile::tempdir().unwrap();
        let claude = home.path().join(".claude");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::write(claude.join("guests.json"), "ilegível").unwrap();
        let cfg = crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(), auth_token: "dono".into(),
            log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") };
        let env = super::AccountEnvironment::from_map([("HOME".into(), home.path().to_string_lossy().into_owned())].into());
        let terminal = super::TerminalEnv { windows: false, program: home.path().join("sem-tmux").to_string_lossy().into_owned(),
            display: vec![], server_config_dir: None, default_config_dir: claude.clone(), birth: std::time::Duration::ZERO };
        let host = super::ServerHost { st: Arc::new(crate::routes::AppState::new(cfg)), env, terminal, mux: super::ProcessMux::default() };
        let opened = crate::session_open::open::Opened { body: serde_json::json!({"name": "dela"}), undo: None, key: "k-dela".into(), life: None, child_line: false };
        let guest = super::LoginGuest { id: "ana".into(), name: "Ana".into(), root: home.path().into(), asks_approval: false };
        let Err(error) = host.claim(opened, &guest).await else { panic!("o dono ilegível não pode virar registro") };
        assert_eq!((error.status, error.cause), (500, Some("owner_unregistered")), "{error:?}");
        assert_eq!(error.params, serde_json::json!({"session": "dela", "cleanup": false}));
    }

    #[test]
    fn a_session_guest_is_undone_only_by_another_life() {
        let raw = serde_json::json!({"sessions": {"dela": {"guest": "g1", "life": "k:1"}, "nova": {"guest": "g1", "life": null}}});
        let guest = |name, life| super::session_guest(&raw, name, life);
        assert_eq!(guest("dela", Some("k:1")).as_deref(), Some("g1"));
        assert_eq!(guest("dela", None).as_deref(), Some("g1"), "vida desconhecida mantém o dono");
        assert_eq!(guest("nova", Some("k:2")).as_deref(), Some("g1"), "vida ainda não gravada mantém o dono");
        assert_eq!(guest("dela", Some("k:2")), None, "o mesmo nome em outra vida é do dono");
        assert_eq!(guest("do-dono", Some("k:1")), None);
    }

    /// SF7: o aviso de saída que não chegou ao grupo antigo vira aviso da criação, com quem e por quê.
    #[test]
    fn a_group_exit_that_did_not_reach_everyone_is_a_creation_warning() {
        assert!(super::exit_warnings(&[]).is_empty());
        let errs = [serde_json::json!({"sessao": "par", "erro": {"code": "erro_peer_nao_avisado", "msg": "fora do ar"}})];
        let warnings = super::exit_warnings(&errs);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("par"), "{warnings:?}");
    }

    /// A bancada só devolve a execução à fila com 409; a mensagem diz se o preparo falhou.
    #[test]
    fn an_isolated_bench_session_is_refused_with_the_reason() {
        let failed = super::isolated_refusal(&serde_json::json!({"status": "error", "issues": [{"code": "x_failed"}]}));
        let running = super::isolated_refusal(&serde_json::json!({"status": "running", "issues": []}));
        for error in [&failed, &running] { assert_eq!((error.status, error.code), (409, Some("codex_account_preparing"))); }
        assert!(failed.msg.contains("x_failed") && !running.msg.contains("falhou"));
    }

    /// O preparo com pendência vira aviso com o código de cada uma; o pronto não avisa, e o erro só avisa
    /// na conta que nunca terminou um preparo.
    #[test]
    fn an_unfinished_preparation_warns_with_its_issue_codes() {
        let partial = serde_json::json!({"status": "partial", "issues": [{"code": "codex_account_source_sync_incomplete", "params": {}}]});
        let warning = super::preparation_warning(&partial, true).unwrap();
        assert!(warning.contains("codex_account_source_sync_incomplete"), "{warning}");
        assert_eq!(super::preparation_warning(&serde_json::json!({"status": "ready", "issues": []}), true), None);
        let error = serde_json::json!({"status": "error", "issues": [{"code": "x_failed"}]});
        assert_eq!(super::preparation_warning(&error, true), None);
        let warning = super::preparation_warning(&error, false).unwrap();
        assert!(warning.contains("x_failed"), "{warning}");
        assert!(super::preparation_warning(&serde_json::json!({"status": "idle", "issues": []}), false).is_some());
        let bare = super::preparation_warning(&serde_json::json!({"status": "partial", "issues": []}), true).unwrap();
        assert!(!bare.contains("()"), "{bare}");
    }

    #[tokio::test(start_paused = true)]
    async fn terminal_env_cache_respects_ttl_dotenv_mtime_and_live_display_socket() {
        let dir = tempfile::tempdir().unwrap();
        let dotenv = dir.path().join(".env");
        std::fs::write(&dotenv, "CP_PORT=8765\n").unwrap();
        let mtime = std::fs::metadata(&dotenv).unwrap().modified().unwrap();
        let run = dir.path().join("run");
        std::fs::create_dir_all(&run).unwrap();
        let socket = run.join("wayland-1");
        std::fs::write(&socket, "").unwrap();
        let env = crate::accounts::environment::AccountEnvironment::from_map(std::collections::BTreeMap::from([
            ("HOME".into(), dir.path().to_string_lossy().into_owned()),
        ]));
        let terminal = super::TerminalEnv {
            windows: false,
            program: "tmux".into(),
            display: vec![
                ("XDG_RUNTIME_DIR".into(), run.to_string_lossy().into_owned()),
                ("WAYLAND_DISPLAY".into(), "wayland-1".into()),
            ],
            server_config_dir: None,
            default_config_dir: dir.path().join(".claude"),
            birth: std::time::Duration::from_millis(500),
        };
        let entry = super::CachedTerminalEnv {
            at: tokio::time::Instant::now().into_std(),
            dotenv_path: Some(dotenv.clone()),
            dotenv_mtime: Some(mtime),
            env,
            terminal,
        };
        assert!(entry.still_valid(std::time::Duration::from_secs(59)));
        assert!(!entry.still_valid(super::TERMINAL_ENV_TTL), "expira no TTL");
        std::fs::remove_file(&socket).unwrap();
        assert!(!entry.still_valid(std::time::Duration::ZERO), "socket de tela removido invalida o cache");
        std::fs::write(&socket, "").unwrap();
        assert!(entry.still_valid(std::time::Duration::ZERO));
        std::fs::File::options().write(true).open(&dotenv).unwrap()
            .set_modified(mtime + std::time::Duration::from_secs(5)).unwrap();
        assert!(!entry.still_valid(std::time::Duration::ZERO), ".env alterado invalida o cache");
    }
}
