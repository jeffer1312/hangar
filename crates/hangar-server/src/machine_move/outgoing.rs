//! Lado que manda a sessão (A), no servidor: `Source` e `Target` de verdade (sessões, peers, git e arquivos
//! daqui), as rotas de A e a recuperação na subida. A condução mora em `hangar_machine_move::outgoing`.
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use futures_util::future::BoxFuture;
use hangar_archive_resume::portable;
use hangar_machine_move::record::OutgoingPhase;
pub use hangar_machine_move::outgoing::*;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{now, record_error, reply};
use crate::routes::{AppState, owner_gate};
use crate::runtime::gateway::RuntimeRegistry;
use crate::session_open::{OpenError, SessionSpec, Surface};
use crate::session_write::{detail_body, json_response};

/// Quanto a falha fica na linha antes de sair.
const FAILED_SHOWN: Duration = Duration::from_secs(30);

fn phase_name(phase: OutgoingPhase) -> String {
    serde_json::to_value(phase).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// A linha da sessão: o campo `handoff` com a máquina e a fase `phase` (a gravada, ou a que vem a seguir).
pub fn handoff_view(rec: &Outgoing, phase: OutgoingPhase) -> hangar_api::session::Handoff {
    use hangar_api::session::HandoffState;
    use OutgoingPhase::*;
    let state = match phase {
        Checking | WaitingIdle => HandoffState::Waiting,
        RolledBack | Failed => HandoffState::Failed,
        _ => HandoffState::Running,
    };
    hangar_api::session::Handoff {
        state, provider: rec.origin.provider.name().to_owned(), account: String::new(),
        code: rec.record.error.as_ref().map(|e| e.code.clone()), machine: Some(rec.record.target.clone()),
        move_id: Some(rec.record.id.clone()), move_phase: Some(phase_name(phase)),
        not_undone: rec.record.error.as_ref().map(|e| e.not_undone.clone()).unwrap_or_default(), uncertain: rec.uncertain,
        ..Default::default()
    }
}

pub(crate) struct PeerTarget(pub Arc<AppState>);

fn remote(machine: &str, error: crate::groups::peers::PeerError) -> Remote {
    match error {
        crate::groups::peers::PeerError::Refused { status, detail } => Remote::Refused {
            status, code: detail.get("code").and_then(Value::as_str).map(str::to_owned),
            detail: detail.get("msg").and_then(Value::as_str).map_or_else(|| detail.to_string(), str::to_owned),
        },
        other => Remote::Unreachable(other.text(machine)),
    }
}

impl Target for PeerTarget {
    fn call<'a>(&'a self, machine: &'a str, method: &'a str, path: String, body: Option<Value>) -> BoxFuture<'a, Result<Value, Remote>> {
        Box::pin(async move {
            let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
            self.0.peers.call_status(machine, method, &path, body.as_ref()).await
                .map(|(_, value)| value.unwrap_or(Value::Null)).map_err(|error| remote(machine, error))
        })
    }

    fn upload<'a>(&'a self, machine: &'a str, id: &'a str, tar: &'a Path, sha256: &'a str) -> BoxFuture<'a, Result<(), Remote>> {
        Box::pin(async move {
            let headers = [(super::incoming::SHA_HEADER, sha256.to_owned())];
            self.0.peers.upload(machine, &incoming(id, "package"), tar, &headers).await.map(drop).map_err(|error| remote(machine, error))
        })
    }
}

pub(crate) struct ServerSource { pub st: Arc<AppState>, pub runtime: Arc<RuntimeRegistry> }

fn step_failed(code: &str, msg: impl Into<String>) -> StepFailed { StepFailed { code: code.into(), msg: msg.into() } }

fn parked_spec(rec: &Outgoing) -> Option<&SessionSpec> { rec.parked.as_ref().map(|p| &p.spec) }

/// As linhas da fila que esperam entrega, na ordem gravada.
fn waiting_rows(env: &crate::accounts::environment::AccountEnvironment, key: &str) -> Result<Vec<Value>, StepFailed> {
    let (state, _) = crate::runtime::codex_terminal::queue_files(&env.claude_base.join(".hangar-queue"), key);
    match crate::runtime::queue::load_state_sqlite(&state) {
        Ok(Some(loaded)) => Ok(loaded.rows.into_iter().filter(|row| row["delivered"] != true).collect()),
        Ok(None) => Ok(Vec::new()),
        Err(_) => Err(step_failed("machine_move_queue_unreadable", "a fila da sessão não foi lida")),
    }
}

fn row_key(row: &Value) -> String { row["id"].as_str().map_or_else(|| row.to_string(), str::to_owned) }

/// Só o texto de usuário e assistente, como na troca de agente.
fn summary(spec: &SessionSpec, transcript: &Path, sid: &str) -> Result<String, StepFailed> {
    use crate::session_open::AgentProvider as A;
    use hangar_conversation_transfer::SourceProvider as S;
    let failed = |e: hangar_conversation_transfer::TransferError| step_failed("machine_move_summary_failed", format!("o resumo da conversa não saiu: {}", e.code));
    let raw = std::fs::read(transcript).map_err(|_| step_failed("machine_move_conversation_io", "a conversa não foi lida"))?;
    let source = match spec.provider { A::Claude => None, A::Codex => Some(S::Codex), A::Kimi => Some(S::Kimi),
        A::Antigravity => Some(S::Antigravity), A::Pi => Some(S::Pi), A::Omp => Some(S::Omp) };
    let normalized = match source { None => raw, Some(p) => hangar_conversation_transfer::normalize_source(p, &raw, sid, &spec.cwd).map_err(failed)? };
    let header = crate::session_open::baton::collect_dossier_header(&spec.cwd, spec.provider.name(), &transcript.to_string_lossy());
    let context = hangar_conversation_transfer::portable_dossier(&normalized, &header, hangar_conversation_transfer::DEFAULT_HISTORY_BUDGET).map_err(failed)?;
    Ok(hangar_conversation_transfer::dossier_text(&context))
}

pub(super) fn check_privacy(hangar: &Path, spec: &SessionSpec, sid: Option<&str>) -> Result<(), OpenError> {
    let identity = hangar_memory::privacy::Identity {
        name: &spec.name, life: "", key: Some(&spec.key), sid: sid.or(spec.conversation.as_deref()),
    };
    hangar_memory::privacy::check_transfer(hangar, identity).map_err(|error| match error {
        hangar_memory::Error::Conflict => OpenError::new(409, "memory_private_history",
            "Esta conversa já recebeu memória privada. Abra uma conversa nova para continuar em outra máquina."),
        _ => OpenError::new(409, "machine_move_session_unreadable", "não foi possível conferir a privacidade da conversa"),
    })
}

/// O `tar` em disco: manifesto, bundle do git, conversa (ou resumo) e a fila que espera.
fn pack_package(env: &crate::accounts::environment::AccountEnvironment, hangar: &Path, me: &str, rec: &Outgoing, dir: &Path) -> Result<Package, StepFailed> {
    use hangar_machine_move::{archive, git, manifest::*, mode};
    let parked = rec.parked.as_ref().ok_or_else(|| step_failed("machine_move_not_parked", "a sessão não foi parada"))?;
    let spec = &parked.spec;
    // A prévia pode ter acontecido um turno antes. Em Parked a origem já barra novas entregas.
    let verify = || check_privacy(hangar, spec, parked.conversation.as_deref())
        .map_err(|error| step_failed(error.code.unwrap_or("machine_move_session_unreadable"), error.msg));
    verify()?;
    let transcript = PathBuf::from(parked.transcript.clone().unwrap_or_default());
    let sid = parked.conversation.clone().unwrap_or_default();
    let io = |what: &str| step_failed("machine_move_package_io", format!("{what} não foi gravado"));
    // Sobra de uma tentativa que caiu: o export exige pasta limpa.
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|_| io("o pacote"))?;
    // Com o `check` de novo: desde o `checking` o agente trabalhou o turno inteiro nesta pasta.
    let export = git::export(Path::new(&rec.origin.git_cwd), &rec.record.id, dir, git::MAX_PACKAGE_BYTES)
        .map_err(|e| step_failed(e.code, e.detail))?;
    let mut files: Vec<(String, PathBuf)> = vec![(super::PACKAGE_BUNDLE.into(), export.bundle.clone())];
    let (conversation, kind) = match mode::mode(rec.origin.provider, Path::new(&spec.cwd), Path::new(&rec.cwd_there)) {
        mode::ConversationMode::Native => {
            let pieces = portable::collect(spec.provider, &transcript, &dir.join("staging"))
                .map_err(|e| step_failed(e.code.unwrap_or("machine_move_conversation_io"), e.msg))?;
            let mut listed = Vec::new();
            for (name, file) in pieces {
                let path = format!("{}/{name}", super::PACKAGE_CONVERSATION);
                let sha256 = archive::sha256_file(&file).map_err(|_| step_failed("machine_move_conversation_io", "a conversa não foi lida"))?;
                let bytes = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
                listed.push(ConversationFile { path: path.clone(), sha256, bytes });
                files.push((path, file));
            }
            (Conversation::Native { session_id: sid, files: listed }, "native")
        }
        mode::ConversationMode::Summary(_) => (Conversation::Summary { text: summary(spec, &transcript, &sid)? }, "summary"),
    };
    let queue = waiting_rows(env, &spec.key)?;
    let ids = queue.iter().map(row_key).collect();
    let engine = match &spec.account { crate::session_open::Account::Engine { name, .. } => Some(name.clone()), _ => None };
    let manifest = Manifest {
        format: FORMAT, id: rec.record.id.clone(),
        session: SessionManifest { name: rec.record.session.clone(), provider: rec.origin.provider, surface: rec.origin.surface,
            model: spec.model.clone(), effort: spec.effort.clone(), permission: spec.permission_mode.map(|m| m.name().to_owned()), engine },
        git: export.manifest, conversation, queue,
        source: SourceManifest { machine: me.into(), os: std::env::consts::OS.into(), cwd: spec.cwd.clone() },
    };
    let manifest_path = dir.join(super::PACKAGE_MANIFEST);
    std::fs::write(&manifest_path, manifest.to_json()).map_err(|_| io("o manifesto"))?;
    files.insert(0, (super::PACKAGE_MANIFEST.into(), manifest_path));
    let tar = dir.join("package.tar");
    let entries: Vec<(&str, &Path)> = files.iter().map(|(name, path)| (name.as_str(), path.as_path())).collect();
    let packed = archive::pack(&tar, &entries).map_err(|e| step_failed(e.code(), e.to_string()))?;
    if packed.bytes > git::MAX_PACKAGE_BYTES {
        return Err(step_failed("machine_move_package_too_big", "o pacote passa de 100 MiB"));
    }
    verify()?;
    Ok(Package { tar, sha256: packed.sha256, bytes: packed.bytes, queue: ids, mode: kind.into() })
}

impl ServerSource {
    fn home(&self) -> PathBuf { self.st.accounts.env.home.clone() }

    async fn reopen_here(&self, rec: &Outgoing) -> Result<(), StepFailed> {
        let name = rec.record.session.clone();
        // A parada não chegou a tirar a sessão: ela segue aqui.
        if self.runtime.has_entry(None, &name).await { return Ok(()); }
        let spec = match parked_spec(rec) {
            Some(spec) => spec.clone(),
            None => {
                let (home, n) = (self.home(), name.clone());
                tokio::task::spawn_blocking(move || crate::session_open::record::live(&home, &n)).await.ok().and_then(Result::ok).flatten()
                    .ok_or_else(|| step_failed("machine_move_spec_missing", "o spec da sessão não foi achado"))?
            }
        };
        let resume = rec.parked.as_ref().and_then(|p| p.conversation.clone()).or_else(|| spec.conversation.clone());
        let resolved = crate::session_open::Resolved { spec, warnings: Vec::new(), provider_source: None, initial_prompt: None,
            remember_provider: false, previous_non_plan: None, resume, fork: None, restore: true };
        let host = crate::session_open::server::ServerHost::new(self.st.clone()).await;
        crate::session_open::open::open_session(&host, resolved, &crate::session_open::OpenCaller::Owner).await.map(drop)
            .map_err(|e| step_failed(e.code.unwrap_or("machine_move_reopen_failed"), e.msg))
    }

    async fn close_here(&self, rec: &Outgoing) -> Vec<String> {
        let (st, name, machine) = (&self.st, rec.record.session.as_str(), rec.record.target.as_str());
        let mut left = Vec::new();
        // Antes de qualquer fechamento: a saída do grupo apagaria os vínculos que o `Move` leva.
        if let Some(groups) = st.groups.clone() && let Some(Err(error)) = crate::groups::fed_exit::move_member(st, &groups, name, machine).await {
            left.push(format!("o grupo não acompanhou a sessão: {error}"));
        }
        match crate::session_write::bridge::close_session(st, name, true, None).await {
            Err(error) => left.push(format!("a sessão não fechou aqui: {}", error.code)),
            Ok(closed) if !closed.body["warning"].is_null() => left.push(format!("o fechamento deixou avisos: {}", closed.body["warning"])),
            Ok(_) => {}
        }
        if let Some(transcript) = rec.parked.as_ref().and_then(|p| p.transcript.clone()) {
            let trash = st.accounts.env.home.join(".hangar").join("trash").join("machine-moves").join(&rec.record.id);
            let provider = rec.origin.provider;
            match tokio::task::spawn_blocking(move || portable::retire(provider, Path::new(&transcript), &trash)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => left.push(format!("a conversa ficou no Arquivo daqui: {}", error.msg)),
                Err(_) => left.push("a conversa ficou no Arquivo daqui".into()),
            }
        }
        // Só a worktree do Hangar: a pasta principal nunca. Os arquivos ignorados saem junto: a prévia já avisou dos que não voltam.
        if rec.origin.managed_worktree && let Some(repo) = rec.origin.repo.clone() {
            match crate::worktree_routes::fresh_context(st).await {
                Err(error) => left.push(format!("a worktree ficou: {error:?}")),
                Ok(ctx) => {
                    let (path, home) = (rec.origin.git_cwd.clone(), st.origins_home.clone());
                    let removed = tokio::task::spawn_blocking(move || hangar_workspace::worktree_cleanup::remove_with_guard(&repo, &path, &ctx.sessions,
                        &ctx.project_bases, &home, hangar_workspace::worktree_cleanup::RemoveOptions { confirm: true, keep_branch: true, ..Default::default() },
                        &|_| Ok(()))).await;
                    match removed {
                        Ok(Ok(_)) => {}
                        Ok(Err(error)) => left.push(format!("a worktree ficou: {error:?}")),
                        Err(_) => left.push("a worktree ficou".into()),
                    }
                }
            }
        }
        st.list.invalidate();
        if !left.is_empty() { st.diag.report("rust.machine_move_left", name, "machine_move_not_closed", "parte da sessão não fechou aqui depois da mudança"); }
        left
    }
}

impl ServerSource {
    /// Parada aqui e não reaberta: a linha caída com Reabrir, como a que o systemd derruba. Sem terminal, o
    /// sidecar ficou e o próximo envio a sobe.
    fn fallen(&self, rec: &Outgoing) {
        let Some(parked) = rec.parked.as_ref() else { return };
        let spec = &parked.spec;
        if spec.surface != Surface::Terminal { return; }
        let fallen = crate::session_open::fallen::Fallen { key: spec.key.clone(), provider: spec.provider, conversation: parked.conversation.clone(),
            permission_mode: spec.permission_mode.map(|m| m.name().to_owned()), cwd: Some(spec.cwd.clone()), died_at: now(),
            cause: "machine_move".into(), orphan_pid: None, orphan_birth: None, orphan_descendants: Vec::new(), orphan_transcript: parked.transcript.clone(), guest: None };
        if !crate::session_open::fallen::remember_provider_switch(&self.home(), &rec.record.session, fallen) {
            tracing::warn!(session = %rec.record.session, "a sessão que não voltou depois da mudança não virou linha caída");
        }
    }
}

impl Source for ServerSource {
    fn wait_turn<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move {
            let Some(generation) = self.runtime.move_hold(&rec.record.session, &rec.record.id) else { return Err("machine_move_hold_lost".into()) };
            let mut wait = crate::session_write::handoff::TurnWait::new(&self.runtime, &rec.record.session).await;
            wait.ready(&self.runtime, &rec.record.session, generation, true).await
        })
    }

    fn begin(&self, rec: &Outgoing) -> bool {
        let Some(generation) = self.runtime.move_hold(&rec.record.session, &rec.record.id) else { return false };
        self.runtime.handoff_mark(&rec.record.session, generation, hangar_api::session::HandoffState::Running, None)
    }

    fn park<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Result<Parked, ParkFailed>> {
        Box::pin(async move {
            use crate::runtime::claude_reopen::Stop;
            let failed = |stopped, error: crate::runtime::protocol::RuntimeError| ParkFailed { stopped, code: error.code, msg: error.message };
            match self.runtime.stop_for_machine_move(&rec.record.session).await {
                Ok(moved) => {
                    // Parada de propósito: o restore depois do reboot não a traz de volta.
                    crate::session_open::restore::forget(&self.home(), &rec.record.session);
                    Ok(Parked { spec: moved.spec, conversation: Some(moved.conversation),
                        transcript: Some(moved.transcript.to_string_lossy().into_owned()) })
                }
                Err(Stop::Before(error)) => Err(failed(Stopped::No, error)),
                Err(Stop::Alive(error)) => Err(failed(Stopped::Unsure, error)),
                Err(Stop::After(error)) => Err(failed(Stopped::Yes, error)),
            }
        })
    }

    fn pack<'a>(&'a self, rec: &'a Outgoing, dir: &'a Path) -> BoxFuture<'a, Result<Package, StepFailed>> {
        Box::pin(async move {
            let (env, me, rec, dir) = (self.st.accounts.env.clone(), self.st.current_server_id(), rec.clone(), dir.to_owned());
            let hangar = self.st.hangar_dir.clone();
            tokio::task::spawn_blocking(move || pack_package(&env, &hangar, &me, &rec, &dir)).await
                .unwrap_or_else(|_| Err(step_failed("machine_move_task_failed", "o pacote não terminou")))
        })
    }

    fn reopen<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Result<(), StepFailed>> { Box::pin(self.reopen_here(rec)) }

    fn late_lines<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Vec<String>> {
        Box::pin(async move {
            let Some(key) = parked_spec(rec).map(|spec| spec.key.clone()) else { return Vec::new() };
            let sent: BTreeSet<String> = rec.package.as_ref().map(|p| p.queue.iter().cloned().collect()).unwrap_or_default();
            let env = self.st.accounts.env.clone();
            let rows = tokio::task::spawn_blocking(move || waiting_rows(&env, &key)).await;
            match rows {
                Ok(Ok(rows)) => rows.iter().filter(|row| !sent.contains(&row_key(row))).filter_map(|row| row["text"].as_str().map(str::to_owned)).collect(),
                _ => {
                    self.st.diag.report("rust.machine_move_left", &rec.record.session, "machine_move_queue_unreadable", "a fila que chegou depois do pacote não foi lida");
                    Vec::new()
                }
            }
        })
    }

    fn close<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Vec<String>> { Box::pin(self.close_here(rec)) }

    fn show(&self, rec: &Outgoing) {
        crate::telemetry_hooks::machine_move_ended(self.st.counting(), rec);
        use OutgoingPhase::*;
        let name = rec.record.session.clone();
        let view = handoff_view(rec, rec.record.phase);
        let done = rec.record.phase.is_final();
        let generation = match self.runtime.move_hold(&name, &rec.record.id) {
            Some(generation) => generation,
            // Depois da subida a linha segurada não existe mais: volta para a tela mostrar a fase e a fila esperar.
            None if !done => match self.runtime.hold_handoff(&name, view.clone()) {
                Some(generation) => generation,
                None => return,
            },
            None => return,
        };
        self.runtime.handoff_update(&name, generation, view);
        if rec.record.phase == Failed { self.fallen(rec); }
        if done {
            let code = rec.record.error.as_ref().map(|e| e.code.clone());
            match (rec.record.phase, code) {
                (Complete, _) => self.runtime.release_handoff(&name, generation, false),
                (_, Some(code)) if code != "machine_move_cancelled" => {
                    // A fila volta na hora a quem ficou com a sessão; a linha ainda mostra o motivo.
                    self.runtime.fail_handoff(&name, generation, &code);
                    let runtime = self.runtime.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(FAILED_SHOWN).await;
                        runtime.release_handoff(&name, generation, false);
                    });
                }
                _ => self.runtime.release_handoff(&name, generation, true),
            }
        }
        self.st.list.invalidate();
    }
}

pub(crate) fn runtime_of(st: &AppState) -> Result<Arc<RuntimeRegistry>, OpenError> {
    st.state.runtime.get().cloned().ok_or_else(|| OpenError::new(503, "machine_move_runtime_unavailable", "o servidor ainda não abriu as sessões"))
}


/// `once`: só a pergunta de agora a B, sem o reteste em segundo plano (que já corre na tarefa da mudança).
fn spawn_drive(st: &Arc<AppState>, runtime: &Arc<RuntimeRegistry>, id: String, once: bool) {
    let (st, runtime) = (st.clone(), runtime.clone());
    tokio::spawn(async move {
        let home = st.accounts.env.home.clone();
        let (src, dst) = (ServerSource { st: st.clone(), runtime }, PeerTarget(st));
        if once { drive_once(&home, &id, &src, &dst, &TIMING).await } else { drive(&home, &id, &src, &dst, &TIMING).await }
    });
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveBody { machine: String }

/// `POST /api/sessions/{name}/move`: confere, reserva em B e responde 202; a mudança corre em tarefa própria.
pub async fn start_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(name): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let agent = super::from_agent(request.headers());
    let parsed = axum::body::to_bytes(request.into_body(), 16 * 1024).await.ok().and_then(|raw| serde_json::from_slice::<MoveBody>(&raw).ok());
    let Some(body) = parsed else {
        return json_response(StatusCode::UNPROCESSABLE_ENTITY, detail_body("erro_corpo_invalido", "pedido de mudança inválido", json!({})));
    };
    let result = start(&st, &name, &body.machine, agent).await;
    crate::telemetry_hooks::machine_move_started(st.counting(), &result);
    reply(result)
}

/// `agent`: quem pede é uma sessão (tool ou `hangar-send`), não a tela do dono.
async fn start(st: &Arc<AppState>, name: &str, machine: &str, agent: bool) -> Result<(StatusCode, Value), OpenError> {
    if agent { crate::mcp::shared_guard::ensure_movable(st, name).await?; }
    let runtime = runtime_of(st)?;
    let checked = super::preview::check(st, &runtime, name, machine).await?;
    let home = st.accounts.env.home.clone();
    let id = hangar_core::ids::random_hex(16);
    let mut rec = Outgoing::new(&id, name, machine, checked.origin.clone(), "", now());
    rec.offer = Some(checked.offer(&id, name, &st.current_server_id(), false, 0));
    let dst = PeerTarget(st.clone());
    let answer = reserve(&home, &mut rec, &dst).await?;
    rec.cwd_there = answer["cwd"].as_str().unwrap_or_default().to_owned();
    let Some(generation) = runtime.hold_handoff(name, handoff_view(&rec, OutgoingPhase::WaitingIdle)) else {
        fail(&mut rec, "checking", "session_transfer_busy", "outra troca já segura esta sessão");
        step(&home, &mut rec, OutgoingPhase::Failed);
        abort_quietly(&dst, &rec).await;
        return Err(OpenError::new(409, "session_transfer_busy", "outra troca já segura esta sessão"));
    };
    if !step(&home, &mut rec, OutgoingPhase::WaitingIdle) {
        runtime.release_handoff(name, generation, true);
        abort_quietly(&dst, &rec).await;
        return Err(OpenError::new(500, "machine_move_record_io", "o registro da mudança não foi gravado"));
    }
    st.list.invalidate();
    spawn_drive(st, &runtime, id.clone(), false);
    Ok((StatusCode::ACCEPTED, json!({"id": id})))
}


/// `DELETE /api/sessions/{name}/move`: só enquanto espera o turno.
pub async fn cancel_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(name): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let runtime = match runtime_of(&st) { Ok(runtime) => runtime, Err(error) => return reply(Err(error)) };
    let moving = runtime.handoff_view(&name).is_some_and(|view| view.machine.is_some());
    if !moving || !runtime.cancel_handoff(&name) {
        return reply(Err(OpenError::new(409, "machine_move_not_waiting", "não há mudança de máquina esperando o turno nesta sessão")));
    }
    st.list.invalidate();
    json_response(StatusCode::OK, json!({"ok": true}))
}

/// `GET /api/machine-moves/{id}`. Parada sem resposta de B: pergunta de novo a ele.
pub async fn state_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let home = st.accounts.env.home.clone();
    let rec = match load(&home, &id) {
        Ok(Some(rec)) => rec,
        Ok(None) => return reply(Err(OpenError::new(404, "machine_move_unknown", format!("mudança {id} desconhecida aqui")))),
        Err(error) => return reply(Err(record_error(error))),
    };
    if rec.uncertain && rec.record.phase == OutgoingPhase::Opening && !running(&home, &id) && let Ok(runtime) = runtime_of(&st) {
        spawn_drive(&st, &runtime, id, true);
    }
    json_response(StatusCode::OK, view(&rec))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct BackBody { #[serde(default)] force: bool }

/// `POST /api/machine-moves/{id}/back`.
pub async fn back_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let raw = axum::body::to_bytes(request.into_body(), 16 * 1024).await.unwrap_or_default();
    let body = if raw.is_empty() { Some(BackBody::default()) } else { serde_json::from_slice::<BackBody>(&raw).ok() };
    let Some(body) = body else {
        return json_response(StatusCode::UNPROCESSABLE_ENTITY, detail_body("erro_corpo_invalido", "pedido inválido", json!({})));
    };
    let runtime = match runtime_of(&st) { Ok(runtime) => runtime, Err(error) => return reply(Err(error)) };
    let home = st.accounts.env.home.clone();
    let src = ServerSource { st: st.clone(), runtime };
    reply(back(&home, &id, body.force, &src, &PeerTarget(st.clone())).await.map(|body| (StatusCode::OK, body)))
}

/// Na subida, antes do restore: a recuperação de cada mudança no meio; a consulta longa a B segue à parte.
pub async fn recover_at_start(st: &Arc<AppState>) {
    let home = st.accounts.env.home.clone();
    let records = match store(&home).list::<Outgoing>() {
        Ok(records) => records,
        Err(error) => return tracing::error!(kind = error.code(), "registros das mudanças de máquina ilegíveis: a trava lê de novo a cada consulta"),
    };
    // A trava passa a ler da memória antes do restore, que a consulta.
    for id in super::guard::load(&home, &records) {
        tracing::error!(id = %id, "registro de mudança de máquina ilegível e sem sessão: não trava nenhuma");
        st.diag.report("rust.machine_move_record_unreadable", "", "machine_move_record_unreadable", "registro de mudança de máquina ilegível, sem sessão");
    }
    if records.is_empty() { return; }
    let Ok(runtime) = runtime_of(st) else { return tracing::error!("a recuperação das mudanças de máquina ficou sem o registro das sessões") };
    let src = ServerSource { st: st.clone(), runtime: runtime.clone() };
    let later = recover_here(&home, &src, records).await;
    if later.is_empty() { return; }
    let st = st.clone();
    tokio::spawn(async move {
        for id in recover_there(&home, &src, &PeerTarget(st.clone()), later).await { spawn_drive(&st, &runtime, id, false); }
    });
}

#[cfg(test)]
#[test]
fn machine_move_private_history_is_rechecked_for_native_and_summary_after_preview() {
    use crate::accounts::environment::AccountEnvironment;
    use crate::session_open::{AgentProvider, record};
    use hangar_memory::{privacy, settings};

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let hangar = home.join(".hangar");
    let env = AccountEnvironment::from_pairs([("HOME", home.display().to_string())]);
    let sid = "10000000-0000-4000-a000-000000000001";
    let key = "a".repeat(32);
    let identity = privacy::Identity { name: "chat", life: "t:1", key: Some(&key), sid: Some(sid) };
    let enabled = settings::set(&hangar, true).unwrap();
    assert!(!privacy::disclosed(&hangar, identity));
    settings::with_enabled(&hangar, enabled.generation, |_| privacy::disclose(&hangar, identity)).unwrap();
    settings::set(&hangar, false).unwrap();
    for provider in [AgentProvider::Claude, AgentProvider::Antigravity] {
        let mut spec = record::claude_from_meta(&json!({"key":"b".repeat(32),"cwd":home,"session_id":sid}), "again", 1.0).unwrap();
        spec.provider = provider;
        let origin = Origin { provider, surface: spec.surface, key: spec.key.clone(), cwd: spec.cwd.clone(), git_cwd: spec.cwd.clone(), repo: None, managed_worktree: false };
        let mut rec = Outgoing::new("move", "again", "target", origin, "/other", 1.0);
        rec.parked = Some(Parked { spec, conversation: Some(sid.into()), transcript: Some(home.join(format!("{sid}.jsonl")).display().to_string()) });
        let package = home.join("package");
        let error = pack_package(&env, &hangar, "local", &rec, &package).unwrap_err();
        assert_eq!(error.code, "memory_private_history");
        assert!(!package.exists());
    }
}
