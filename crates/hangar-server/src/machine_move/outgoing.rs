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

/// Quanto o "Voltar aqui", que a própria pessoa pediu, fica na linha.
const BACK_SHOWN: Duration = Duration::from_secs(30);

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
        package_bytes: rec.package.as_ref().map(|p| p.bytes),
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

    fn upload<'a>(&'a self, machine: &'a str, id: &'a str, package: &'a Package) -> BoxFuture<'a, Result<(), Remote>> {
        Box::pin(async move {
            if let Some(part_bytes) = package.part_bytes { return self.upload_parts(machine, id, package, part_bytes).await; }
            let headers = [(super::incoming::SHA_HEADER, package.sha256.clone())];
            self.0.peers.upload(machine, &incoming(id, "package"), &package.tar, &headers).await.map(drop).map_err(|error| remote(machine, error))
        })
    }
}

/// Esperas antes de repetir a parte que a rede derrubou.
const PART_RETRIES: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(10), Duration::from_secs(30)];

impl PeerTarget {
    async fn upload_parts(&self, machine: &str, id: &str, package: &Package, part_bytes: u64) -> Result<(), Remote> {
        let peers = super::ssh::sender(&self.0, machine).await;
        let packed = hangar_machine_move::archive::Packed { sha256: package.sha256.clone(), bytes: package.bytes };
        send_parts(&peers, machine, &incoming(id, "package"), &package.tar, &packed, part_bytes, |sent| self.show_sent(id, sent)).await
    }

    /// O andamento do envio na linha da sessão.
    fn show_sent(&self, id: &str, sent: u64) {
        let Ok(runtime) = runtime_of(&self.0) else { return };
        let Ok(Some(rec)) = load(&self.0.accounts.env.home, id) else { return };
        let Some(generation) = runtime.move_hold(&rec.record.session, id) else { return };
        let view = hangar_api::session::Handoff { sent_bytes: Some(sent), ..handoff_view(&rec, rec.record.phase) };
        runtime.handoff_update(&rec.record.session, generation, view);
        self.0.list.invalidate();
    }
}

/// O pacote compactado em pedaços, um por vez na memória, para `path/{n}`, e o fecho em `path`. `sent`: quantos bytes já foram.
pub(crate) async fn send_parts(peers: &crate::groups::peers::PeerClient, machine: &str, path: &str, tar: &Path, packed: &hangar_machine_move::archive::Packed, part_bytes: u64, sent: impl Fn(u64)) -> Result<(), Remote> {
    use tokio::io::AsyncReadExt;
    let unread = |error: std::io::Error| Remote::Unreachable(format!("o pacote não foi lido aqui: {error}"));
    let mut file = tokio::fs::File::open(tar).await.map_err(unread)?;
    let mut parts = 0u32;
    loop {
        let mut chunk = Vec::new();
        (&mut file).take(part_bytes).read_to_end(&mut chunk).await.map_err(unread)?;
        if chunk.is_empty() { break; }
        let part = format!("{path}/{parts}?sha256={}", hangar_core::ids::sha256_hex(&chunk));
        send_again(peers, machine, reqwest::Method::PUT, &part, &chunk, "application/octet-stream").await?;
        parts += 1;
        sent((u64::from(parts) * part_bytes).min(packed.bytes));
    }
    let end = json!({"sha256": packed.sha256, "bytes": packed.bytes, "parts": parts}).to_string();
    send_again(peers, machine, reqwest::Method::POST, path, end.as_bytes(), "application/json").await
}

/// B aceita repetição: a rede que cai no meio repete só este pedido.
pub(crate) async fn send_again(peers: &crate::groups::peers::PeerClient, machine: &str, method: reqwest::Method, path: &str, body: &[u8], kind: &'static str) -> Result<(), Remote> {
    let mut waits = PART_RETRIES.iter();
    loop {
        let sent = peers.send_heavy(machine, method.clone(), path, Some((body.to_vec(), kind)), PART_ANSWER).await.map_err(|error| remote(machine, error));
        match (sent, waits.next()) {
            // 502 a 504 sem código vem do caminho até lá, não do Hangar de lá.
            (Err(Remote::Unreachable(_) | Remote::Refused { status: 502..=504, code: None, .. }), Some(wait)) => tokio::time::sleep(*wait).await,
            (sent, _) => return sent.map(drop),
        }
    }
}

/// Teto da resposta de B a uma parte: o estado da mudança.
const PART_ANSWER: usize = 1024 * 1024;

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
    let raw = std::fs::File::open(transcript).map_err(|_| step_failed("machine_move_conversation_io", "a conversa não foi lida"))?;
    let source = match spec.provider { A::Claude => S::Claude, A::Codex => S::Codex, A::Kimi => S::Kimi,
        A::Antigravity => S::Antigravity, A::Pi => S::Pi, A::Omp => S::Omp, A::OpenCode => S::OpenCode };
    let normalized = hangar_conversation_transfer::text_history(source, std::io::BufReader::new(raw), sid, &spec.cwd).map_err(failed)?;
    let header = crate::runtime::claude_reopen::dossier::collect_dossier_header(&spec.cwd, spec.provider.name(), &transcript.to_string_lossy());
    let context = hangar_conversation_transfer::portable_dossier(&normalized, &header, hangar_conversation_transfer::DEFAULT_HISTORY_BUDGET).map_err(failed)?;
    Ok(hangar_conversation_transfer::dossier_text(&context))
}

/// Quantas vezes o pacote recomeça quando um arquivo escolhido some durante a cópia.
const GONE_RETRIES: usize = 3;

/// O `tar` em disco: manifesto, bundle do git, conversa (ou resumo) e a fila que espera.
fn pack_package(env: &crate::accounts::environment::AccountEnvironment, me: &str, rec: &Outgoing, dir: &Path) -> Result<Package, StepFailed> {
    use hangar_machine_move::{archive, extra, git, intake, manifest::*, mode};
    let parked = rec.parked.as_ref().ok_or_else(|| step_failed("machine_move_not_parked", "a sessão não foi parada"))?;
    let spec = &parked.spec;
    let transcript = PathBuf::from(parked.transcript.clone().unwrap_or_default());
    let sid = parked.conversation.clone().unwrap_or_default();
    let io = |what: &str| step_failed("machine_move_package_io", format!("{what} não foi gravado"));
    hangar_machine_move::private_cache(&env.home).map_err(|_| io("o pacote"))?;
    // Sobra de uma tentativa que caiu: o export exige pasta limpa.
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|_| io("o pacote"))?;
    // Com o `check` de novo: desde o `checking` o agente trabalhou o turno inteiro nesta pasta.
    let export = git::export(Path::new(&rec.origin.git_cwd), &rec.record.id, dir, intake::git_ceiling(rec.intake.as_ref()), &rec.leave)
        .map_err(|e| step_failed(e.code, e.detail))?;
    let mut files: Vec<(String, PathBuf)> = vec![(super::PACKAGE_BUNDLE.into(), export.bundle.clone())];
    let collect = || -> Result<_, StepFailed> {
        let found = extra::collect(Path::new(&rec.origin.git_cwd), &rec.files).map_err(|e| step_failed(e.code.unwrap_or("machine_move_file_unreadable"), e.msg))?;
        let items = extra::items(&rec.files, &found);
        let (there, changed) = files_there(&env.home, rec, &items);
        Ok((extra::without(found, &there), items, there, changed))
    };
    let (mut extra, mut items, mut there, mut changed) = collect()?;
    // A pasta e a conversa cresceram até o fim do turno: o tamanho decide de novo aqui.
    let files_bytes = extra::weight(&extra);
    if let Some((code, msg)) = intake::git_refusal(rec.intake.as_ref(), export.manifest.bytes, files_bytes) { return Err(step_failed(code, msg)); }
    let base = mode::mode(rec.origin.provider, Path::new(&spec.cwd), Path::new(&rec.cwd_there));
    let pieces = if base == mode::ConversationMode::Native {
        let pieces = portable::collect(spec.provider, &transcript, &dir.join("staging"))
            .map_err(|e| step_failed(e.code.unwrap_or("machine_move_conversation_io"), e.msg))?;
        let sizes = pieces.iter().map(|(_, file)| std::fs::metadata(file).map_or(0, |meta| meta.len()));
        let whole = intake::fitted(base, rec.intake.as_ref(), export.manifest.bytes, intake::pieces_bytes(sizes), files_bytes) == base;
        whole.then_some(pieces)
    } else { None };
    let (conversation, kind) = match pieces {
        Some(pieces) => {
            let mut listed = Vec::new();
            for (name, file) in pieces {
                let path = format!("{}/{name}", super::PACKAGE_CONVERSATION);
                let bytes = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
                listed.push(ConversationFile { path: path.clone(), sha256: String::new(), bytes });
                files.push((path, file));
            }
            (Conversation::Native { session_id: sid, files: listed }, "native")
        }
        None => (Conversation::Summary { text: summary(spec, &transcript, &sid)? }, "summary"),
    };
    let queue = waiting_rows(env, &spec.key)?;
    let ids = queue.iter().map(row_key).collect();
    let engine = match &spec.account { crate::session_open::Account::Engine { name, .. } => Some(name.clone()), _ => None };
    let mut manifest = Manifest {
        format: FORMAT, id: rec.record.id.clone(),
        session: SessionManifest { name: rec.record.session.clone(), provider: rec.origin.provider, surface: rec.origin.surface,
            model: spec.model.clone(), effort: spec.effort.clone(), permission: spec.permission_mode.map(|m| m.name().to_owned()), engine },
        git: export.manifest, conversation, queue, files: Vec::new(), items: rec.files.clone(), there: Vec::new(),
        source: SourceManifest { machine: me.into(), os: std::env::consts::OS.into(), cwd: spec.cwd.clone() },
    };
    let manifest_path = dir.join(super::PACKAGE_MANIFEST);
    files.insert(0, (super::PACKAGE_MANIFEST.into(), manifest_path.clone()));
    let tar = dir.join("package.tar");
    let part_bytes = rec.intake.as_ref().map(|intake| intake.part_bytes);
    let mut again = GONE_RETRIES;
    let packed = loop {
        let outside: Vec<(String, PathBuf)> = extra.iter().filter(|(file, _)| file.link.is_none()).map(|(file, here)| (file.packed(), here.clone())).collect();
        manifest.files = extra.into_iter().map(|(file, _)| file).collect();
        manifest.there = there.iter().cloned().collect();
        std::fs::write(&manifest_path, manifest.to_json()).map_err(|_| io("o manifesto"))?;
        let entries: Vec<(&str, &Path)> = files.iter().chain(&outside).map(|(name, path)| (name.as_str(), path.as_path())).collect();
        match if part_bytes.is_some() { archive::pack_compressed(&tar, &entries) } else { archive::pack(&tar, &entries) } {
            Ok(packed) => break packed,
            // Arquivo apagado ou encurtado entre a lista e a cópia: a lista é refeita.
            Err(archive::ArchiveError::Io(error)) if matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::UnexpectedEof) && again > 0 && !outside.is_empty() => {
                again -= 1;
                (extra, items, there, changed) = collect()?;
            }
            Err(error) => return Err(step_failed(error.code(), error.to_string())),
        }
    };
    // O cabeçalho do `tar` cru soma pouco por arquivo, mas a versão antiga recusa um byte acima.
    if part_bytes.is_none() && packed.bytes > git::MAX_PACKAGE_BYTES {
        return Err(step_failed("machine_move_package_too_big", "o pacote passa do que a outra máquina recebe"));
    }
    Ok(Package { tar, sha256: packed.sha256, bytes: packed.bytes, queue: ids, mode: kind.into(), part_bytes, items, changed })
}

impl ServerSource {
    fn home(&self) -> PathBuf { self.st.accounts.env.home.clone() }

    async fn reopen_here(&self, rec: &Outgoing) -> Result<(), StepFailed> {
        let name = rec.record.session.clone();
        // A parada não chegou a tirar a sessão: ela segue aqui.
        if self.runtime.has_entry(None, &name).await { return Ok(()); }
        // Sem terminal, a parada deixa o arquivo da sessão: ela volta por ele, e uma abertura nova recusaria o próprio nome.
        if rec.origin.provider == crate::session_open::AgentProvider::Claude && rec.origin.surface == Surface::Headless
            && let Some(opened) = self.runtime.open_claude_headless(&name, true).await {
            return opened.map_err(|error| step_failed(&error.code, error.message));
        }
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
        // A conversa do OpenCode mora nele, e o espelho daqui é só leitura: não há arquivo a recolher.
        // Com o resumo, a conversa inteira só existe aqui: fica no Arquivo.
        let summary = rec.package.as_ref().is_some_and(|package| package.mode == "summary");
        if rec.origin.provider != crate::session_open::AgentProvider::OpenCode && !summary
            && let Some(transcript) = rec.parked.as_ref().and_then(|p| p.transcript.clone()) {
            let trash = st.accounts.env.home.join(".hangar").join("trash").join("machine-moves").join(&rec.record.id);
            let provider = rec.origin.provider;
            match tokio::task::spawn_blocking(move || portable::retire(provider, Path::new(&transcript), &trash)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => left.push(format!("a conversa ficou no Arquivo daqui: {}", error.msg)),
                Err(_) => left.push("a conversa ficou no Arquivo daqui".into()),
            }
        }
        // Outra sessão ainda usa a pasta, ou uma dentro dela: a última a sair a apaga.
        let folder = hangar_workspace::real(Path::new(&rec.origin.git_cwd));
        let shared = st.list.discover(None).await.is_ok_and(|rows| rows.iter()
            .any(|row| row.name != name && row.git_cwd.as_ref().or(row.cwd.as_ref()).is_some_and(|cwd| hangar_workspace::real(Path::new(cwd)).starts_with(&folder))));
        // Só a worktree do Hangar: a pasta principal nunca. Os arquivos ignorados saem junto: a prévia já avisou dos que não voltam.
        let ends = rec.origin.managed_worktree && !shared;
        let changed = rec.package.as_ref().is_some_and(|package| package.changed);
        if ends && changed { left.push("a pasta daqui ficou: arquivos fora do git mudaram depois que outra sessão os levou".into()); }
        // O que a pessoa deixou aqui, ou mudou depois da cópia, só existe nesta pasta: ela fica, sem segurar a branch.
        if ends && (changed || !rec.leave.is_empty()) {
            let path = folder.clone();
            let loose = tokio::task::spawn_blocking(move || hangar_machine_move::git::detach(&path)).await;
            if !matches!(loose, Ok(Ok(()))) { left.push("a pasta que ficou ainda segura a branch".into()); }
        } else if ends && let Some(repo) = rec.origin.repo.clone() {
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

/// A pessoa escreveu na sessão, ou outra ocupou o nome: a falha sai da linha e não volta na próxima subida.
pub(crate) fn forget_failure(st: &Arc<AppState>, name: &str) -> bool {
    let Some(runtime) = st.state.runtime.get() else { return false };
    let id = runtime.handoff_view(name).and_then(|view| view.move_id);
    if !runtime.forget_failed_move(name) { return false; }
    let home = st.accounts.env.home.clone();
    if let Some(id) = id { tokio::task::spawn_blocking(move || note_failure_seen(&home, &id)); }
    true
}

impl ServerSource {
    /// A linha com o fim da mudança sai depois de `wait`, se ainda for a mesma.
    fn release_after(&self, name: String, generation: u64, wait: Duration) {
        let (st, runtime) = (self.st.clone(), self.runtime.clone());
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            runtime.release_handoff(&name, generation, false);
            st.list.invalidate();
        });
    }

    /// O 202 já respondeu ao pedido: a falha vai ao diário e ao celular.
    fn tell_failure(&self, rec: &Outgoing, code: &str) {
        let name = rec.record.session.as_str();
        // A falha antes da parada também acaba em `Failed`, com a sessão aberta o tempo todo.
        let stopped = rec.parked.is_some() || rec.record.error.as_ref().is_some_and(|e| e.stage == "parked");
        let here = rec.record.phase == OutgoingPhase::RolledBack || !stopped;
        self.st.diag.report("rust.machine_move_failed", name, code, "a mudança de máquina falhou");
        match crate::push::send::Sender::from_state(self.st.clone()) {
            Ok(sender) => sender.notify(name, crate::push::send::Notice::MoveFailed { here }),
            Err(code) => self.st.diag.report("rust.push_config_failed", name, code, "configuração inválida impediu o aviso da mudança de máquina"),
        }
    }

    /// Parada aqui e não reaberta: a linha caída com Reabrir, como a que o systemd derruba. Sem terminal, o
    /// sidecar ficou e o próximo envio a sobe; o do OpenCode sai na parada.
    fn fallen(&self, rec: &Outgoing) {
        let Some(parked) = rec.parked.as_ref() else { return };
        let spec = &parked.spec;
        if spec.surface != Surface::Terminal && spec.provider != crate::session_open::AgentProvider::OpenCode { return; }
        let fallen = crate::session_open::fallen::Fallen { key: spec.key.clone(), provider: spec.provider, conversation: parked.conversation.clone(),
            permission_mode: spec.permission_mode.map(|m| m.name().to_owned()), cwd: Some(spec.cwd.clone()), died_at: now(),
            cause: "machine_move".into(), orphan_pid: None, orphan_birth: None, orphan_descendants: Vec::new(), orphan_transcript: parked.transcript.clone(), guest: None };
        // O Reabrir lê o registro, e modo e modelo trocados na conversa do OpenCode só estavam no arquivo que saiu na parada.
        if let Err(error) = crate::session_open::record::write(&self.home(), spec) {
            tracing::warn!(session = %rec.record.session, kind = ?error.kind(), "o registro da sessão parada não foi atualizado");
        }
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

    fn measure<'a>(&'a self, rec: &'a Outgoing, dir: &'a Path) -> BoxFuture<'a, Result<Measured, StepFailed>> {
        use hangar_machine_move::{extra, git, intake};
        Box::pin(async move {
            let (cwd, id, dir, ceiling) = (PathBuf::from(&rec.origin.git_cwd), rec.record.id.clone(), dir.to_owned(), intake::git_ceiling(rec.intake.as_ref()));
            let (chosen, leave, home) = (rec.files.clone(), rec.leave.clone(), self.home());
            tokio::task::spawn_blocking(move || {
                hangar_machine_move::private_cache(&home).map_err(|_| step_failed("machine_move_package_io", "a pasta do pacote não foi criada"))?;
                let export = git::export(&cwd, &id, &dir, ceiling, &leave);
                let _ = std::fs::remove_dir_all(&dir);
                let manifest = export.map_err(|e| step_failed(e.code, e.detail))?.manifest;
                let files = extra::collect(&cwd, &chosen).map_err(|e| step_failed(e.code.unwrap_or("machine_move_file_unreadable"), e.msg))?;
                Ok(Measured { git: manifest.bytes, items: extra::items(&chosen, &files), state: manifest.state })
            }).await.map_err(|_| step_failed("machine_move_task_failed", "as mudanças não foram medidas"))?
        })
    }

    fn pack<'a>(&'a self, rec: &'a Outgoing, dir: &'a Path) -> BoxFuture<'a, Result<Package, StepFailed>> {
        Box::pin(async move {
            let (env, me, rec, dir) = (self.st.accounts.env.clone(), self.st.current_server_id(), rec.clone(), dir.to_owned());
            tokio::task::spawn_blocking(move || pack_package(&env, &me, &rec, &dir)).await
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
        let code = rec.record.error.as_ref().map(|e| e.code.as_str());
        let failure = code.filter(|code| matches!(rec.record.phase, RolledBack | Failed) && *code != "machine_move_cancelled");
        // Antes da linha segurada, que não existe mais depois de o servidor reiniciar.
        if rec.record.phase == Failed { self.fallen(rec); }
        let generation = match self.runtime.move_hold(&name, &rec.record.id) {
            Some(generation) => generation,
            // Depois da subida a linha segurada não existe mais: volta para a tela mostrar a fase ou a falha, e a fila esperar.
            None if !done || failure.is_some() => match self.runtime.hold_handoff(&name, view.clone()) {
                Some(generation) => generation,
                None => return,
            },
            None => return,
        };
        self.runtime.handoff_update(&name, generation, view);
        if done {
            match failure {
                Some(code) => {
                    // A fila volta na hora a quem ficou com a sessão; a linha ainda mostra o motivo.
                    self.runtime.fail_handoff(&name, generation, code);
                    let asked = rec.brought_back();
                    if !asked { self.tell_failure(rec, code); }
                    self.release_after(name, generation, rec.failure_left(now()).filter(|_| !asked).unwrap_or(BACK_SHOWN));
                }
                None => self.runtime.release_handoff(&name, generation, rec.record.phase != Complete),
            }
        }
        self.st.list.invalidate();
    }

    fn show_failure(&self, rec: &Outgoing, left: Duration) {
        let name = rec.record.session.clone();
        if let Some(generation) = self.runtime.show_failed_move(&name, handoff_view(rec, rec.record.phase)) {
            self.release_after(name, generation, left);
            self.st.list.invalidate();
        }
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
struct MoveBody {
    machine: String,
    /// Itens de `ignored` da prévia que vão junto.
    #[serde(default)]
    files: Vec<String>,
    /// Itens de `fresh` da prévia que ficam aqui.
    #[serde(default)]
    leave: Vec<String>,
    /// As outras sessões do grupo que vão no mesmo pedido.
    #[serde(default)]
    also: Vec<AlsoBody>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AlsoBody { name: String, #[serde(default)] files: Vec<String>, #[serde(default)] leave: Vec<String> }

/// Repositório que compila ao lado do código tem milhares de ignorados soltos, e cada um vai pelo caminho.
const MOVE_BODY: usize = 8 * 1024 * 1024;

/// `POST /api/sessions/{name}/move`: confere, reserva em B e responde 202; a mudança corre em tarefa própria. A recusa
/// de uma sessão de `also` vem em `others` e não segura as demais.
pub async fn start_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(name): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let agent = super::from_agent(request.headers());
    let parsed = axum::body::to_bytes(request.into_body(), MOVE_BODY).await.ok().and_then(|raw| serde_json::from_slice::<MoveBody>(&raw).ok());
    let Some(body) = parsed else {
        return json_response(StatusCode::UNPROCESSABLE_ENTITY, detail_body("erro_corpo_invalido", "pedido de mudança inválido", json!({})));
    };
    // Tarefa própria: o app que fecha no meio do pedido não deixa sessão reservada sem ninguém que a leve.
    reply(tokio::spawn(async move { start(&st, &name, body, agent).await }).await
        .unwrap_or_else(|_| Err(OpenError::new(500, "machine_move_task_failed", "o pedido de mudança não terminou"))))
}

/// `agent`: quem pede é uma sessão (tool ou `hangar-send`), não a tela do dono.
async fn start(st: &Arc<AppState>, name: &str, body: MoveBody, agent: bool) -> Result<(StatusCode, Value), OpenError> {
    let counted = |result: Result<String, OpenError>| {
        crate::telemetry_hooks::machine_move_started(st.counting(), &result);
        result
    };
    let machine = body.machine.as_str();
    let own = AlsoBody { name: name.to_owned(), files: body.files, leave: body.leave };
    let id = counted(hold(st, own, machine, agent).await)?;
    let mut seen = BTreeSet::from([name.to_owned()]);
    let also: Vec<AlsoBody> = body.also.into_iter().filter(|other| seen.insert(other.name.clone())).collect();
    let others = futures_util::future::join_all(also.into_iter().map(|other| async move {
        let name = other.name.clone();
        (name, hold(st, other, machine, agent).await)
    })).await;
    // Só depois de todas reservadas: as que dividem a pasta se enxergam antes de a primeira parar.
    let runtime = runtime_of(st)?;
    spawn_drive(st, &runtime, id.clone(), false);
    let others: Vec<Value> = others.into_iter().map(|(session, held)| match counted(held) {
        Ok(id) => {
            spawn_drive(st, &runtime, id.clone(), false);
            json!({"session": session, "id": id})
        }
        Err(error) => json!({"session": session, "refusal": {"code": error.code.unwrap_or("machine_move_failed"), "detail": error.msg, "params": error.params}}),
    }).collect();
    Ok((StatusCode::ACCEPTED, json!({"id": id, "others": others})))
}

/// A mudança reservada em B depois de a sessão já estar na fila daqui: grava a falha, solta B e devolve a recusa.
async fn give_up(st: &Arc<AppState>, runtime: &Arc<RuntimeRegistry>, rec: &mut Outgoing, status: u16, code: &'static str, msg: &str) -> OpenError {
    let home = st.accounts.env.home.clone();
    fail(rec, "checking", code, msg);
    rec.failure_seen = true;
    step(&home, rec, OutgoingPhase::Failed);
    withdraw(&home, &PeerTarget(st.clone()), rec).await;
    if rec.abort_pending { spawn_drive(st, runtime, rec.record.id.clone(), false); }
    OpenError::new(status, code, msg)
}

/// Confere, reserva o nome em B e segura a linha daqui; quem chama põe a mudança para andar.
async fn hold(st: &Arc<AppState>, AlsoBody { name, files, leave }: AlsoBody, machine: &str, agent: bool) -> Result<String, OpenError> {
    let name = name.as_str();
    if let Some(path) = leave.iter().find(|path| !hangar_machine_move::extra::inside(path)) {
        return Err(OpenError::new(422, "machine_move_file_name", format!("{path} não é um caminho da pasta")));
    }
    if agent { crate::mcp::shared_guard::ensure_movable(st, name).await?; }
    let runtime = runtime_of(st)?;
    let checked = super::preview::check(st, &runtime, name, machine).await?;
    if !files.is_empty() {
        let (dir, chosen) = (PathBuf::from(&checked.origin.git_cwd), files.clone());
        let known = tokio::task::spawn_blocking(move || {
            let ignored: BTreeSet<String> = hangar_machine_move::extra::ignored(&dir).into_iter().collect();
            chosen.iter().all(|path| ignored.contains(path))
        }).await.unwrap_or(false);
        if !known { return Err(OpenError::new(409, "machine_move_files_unlisted", "um dos arquivos escolhidos não está mais entre os que o git ignora; abra a mudança de novo")); }
    }
    let home = st.accounts.env.home.clone();
    let id = hangar_core::ids::random_hex(16);
    let mut rec = Outgoing::new(&id, name, machine, checked.origin.clone(), "", now());
    (rec.files, rec.leave) = (files, leave);
    rec.offer = Some(checked.offer(&id, name, &st.current_server_id(), false, 0));
    let dst = PeerTarget(st.clone());
    let answer = match reserve(&home, &mut rec, &dst).await {
        Ok(answer) => answer,
        Err(error) => {
            if rec.abort_pending { spawn_drive(st, &runtime, rec.record.id.clone(), false); }
            return Err(error);
        }
    };
    if let Some((code, msg)) = hangar_machine_move::intake::files_refusal(rec.intake.as_ref(), !rec.files.is_empty()) {
        return Err(give_up(st, &runtime, &mut rec, 409, code, msg).await);
    }
    rec.cwd_there = answer["cwd"].as_str().unwrap_or_default().to_owned();
    // A falha anterior sai com o pedido novo, que toma a linha dela.
    forget_failure(st, name);
    let Some(generation) = runtime.hold_handoff(name, handoff_view(&rec, OutgoingPhase::WaitingIdle)) else {
        return Err(give_up(st, &runtime, &mut rec, 409, "session_transfer_busy", "outra troca já segura esta sessão").await);
    };
    if !step(&home, &mut rec, OutgoingPhase::WaitingIdle) {
        runtime.release_handoff(name, generation, true);
        return Err(give_up(st, &runtime, &mut rec, 500, "machine_move_record_io", "o registro da mudança não foi gravado").await);
    }
    st.list.invalidate();
    Ok(id)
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
