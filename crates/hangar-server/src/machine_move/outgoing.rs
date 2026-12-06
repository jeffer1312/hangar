//! Lado que manda a sessão (A): registro, fases e recuperação. O efeito em A passa por `Source` e a
//! conversa com B por `Target`; a rota liga os dois ao servidor.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use hangar_machine_move::record::{Failure, OutgoingPhase, OutgoingRecord, RecordError, Recovery, Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use hangar_archive_resume::portable;

use super::{KEEP_SECS, now, record_error, reply};
use crate::routes::{AppState, owner_gate};
use crate::runtime::gateway::RuntimeRegistry;
use crate::session_open::{AgentProvider, OpenError, SessionSpec, Surface};
use crate::session_write::{detail_body, json_response};

/// O que A sabia da sessão no `checking`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub provider: AgentProvider,
    pub surface: Surface,
    pub key: String,
    pub cwd: String,
    pub git_cwd: String,
    /// O repositório principal da worktree, para o `remove_with_guard`.
    pub repo: Option<String>,
    /// A worktree é do Hangar (`~/.hangar/worktrees`) e sai depois do `commit`.
    pub managed_worktree: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Parked {
    /// O `SessionSpec` de antes de parar: o desfazer reabre por ele.
    pub spec: SessionSpec,
    pub conversation: Option<String>,
    pub transcript: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Package {
    pub tar: PathBuf,
    pub sha256: String,
    pub bytes: u64,
    /// Ids das linhas da fila que foram no pacote.
    pub queue: Vec<String>,
    /// `native` ou `summary`.
    pub mode: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Outgoing {
    pub record: OutgoingRecord,
    pub origin: Origin,
    pub cwd_there: String,
    #[serde(default)]
    pub parked: Option<Parked>,
    #[serde(default)]
    pub package: Option<Package>,
    #[serde(default)]
    pub target: Option<Value>,
    #[serde(default)]
    pub detail: Option<String>,
    /// B não respondeu no `opening`: a sessão fica parada aqui até B dizer ou a pessoa escolher.
    #[serde(default)]
    pub uncertain: bool,
    /// O que não fechou no `closing_source`.
    #[serde(default)]
    pub left: Vec<String>,
    /// O corpo da oferta a B: repetido antes de parar, renova a reserva do nome lá.
    #[serde(default)]
    pub offer: Option<Value>,
    /// O texto que chegou à fila depois do pacote, gravado antes do fechamento para sobreviver à subida.
    #[serde(default)]
    pub late: Option<Vec<String>>,
    /// Quantas linhas de `late` B já recebeu.
    #[serde(default)]
    pub forwarded: usize,
    /// A fila daqui já não recebe texto: o que chega é recusado com o destino. Gravado antes de a fila ser lida.
    #[serde(default)]
    pub queue_closed: bool,
    /// Outra sessão ocupou o nome aqui depois da mudança: o registro deixa de dizer que ela foi embora.
    #[serde(default)]
    pub name_reused: bool,
}

impl Outgoing {
    pub fn new(id: &str, session: &str, target: &str, origin: Origin, cwd_there: &str, now: f64) -> Self {
        Self { record: OutgoingRecord::new(id, session, target, now), origin, cwd_there: cwd_there.into(), parked: None,
            package: None, target: None, detail: None, uncertain: false, left: Vec::new(), offer: None, late: None, forwarded: 0,
            queue_closed: false, name_reused: false }
    }
}

/// Resposta de B: recusa com o código dele, ou nada se sabe (rede, prazo).
#[derive(Clone, Debug)]
pub enum Remote {
    Refused { status: u16, code: Option<String>, detail: String },
    Unreachable(String),
}

/// A outra máquina; `machine` é o id dela no `peers.json`.
pub trait Target: Send + Sync {
    fn call<'a>(&'a self, machine: &'a str, method: &'a str, path: String, body: Option<Value>) -> BoxFuture<'a, Result<Value, Remote>>;
    fn upload<'a>(&'a self, machine: &'a str, id: &'a str, tar: &'a Path, sha256: &'a str) -> BoxFuture<'a, Result<(), Remote>>;
}

/// Até onde a parada chegou quando falhou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped { No, Unsure, Yes }

#[derive(Clone, Debug)]
pub struct ParkFailed { pub stopped: Stopped, pub code: String, pub msg: String }

#[derive(Clone, Debug)]
pub struct StepFailed { pub code: String, pub msg: String }

/// Os efeitos em A.
pub trait Source: Send + Sync {
    /// `Ok(false)`: cancelada enquanto esperava.
    fn wait_turn<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Result<bool, String>>;
    /// Passa a mudança de "esperando" a "em curso": dali o cancelamento não vale. `false`: cancelada antes.
    fn begin(&self, rec: &Outgoing) -> bool;
    fn park<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Result<Parked, ParkFailed>>;
    fn pack<'a>(&'a self, rec: &'a Outgoing, dir: &'a Path) -> BoxFuture<'a, Result<Package, StepFailed>>;
    fn reopen<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Result<(), StepFailed>>;
    /// O texto que entrou na fila depois do pacote.
    fn late_lines<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Vec<String>>;
    /// Grupo, sessão, conversa e worktree; devolve o que não fechou.
    fn close<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Vec<String>>;
    /// A linha da lista acompanha a fase.
    fn show(&self, rec: &Outgoing);
}

/// `retry`: primeira espera do reteste de B mudo além do prazo, que dobra até `retry_cap` e para depois de `retry_for`.
pub struct Timing { pub poll: Duration, pub open_deadline: Duration, pub retry: Duration, pub retry_cap: Duration, pub retry_for: Duration }

/// Clone até 660 s e abertura até 150 s, como na criação noutra máquina.
pub const TIMING: Timing = Timing { poll: Duration::from_secs(2), open_deadline: Duration::from_secs(660 + 150),
    retry: Duration::from_secs(30), retry_cap: Duration::from_secs(600), retry_for: Duration::from_secs(24 * 3600) };

pub fn store(home: &Path) -> Store { Store::outgoing(&super::records_dir(home)) }

/// O único escritor dos registros de A: a trava em memória acompanha cada gravação.
pub fn save(home: &Path, rec: &Outgoing) -> Result<(), RecordError> {
    store(home).save(&rec.record.id, rec)?;
    super::guard::note(home, rec);
    Ok(())
}

pub fn load(home: &Path, id: &str) -> Result<Option<Outgoing>, RecordError> { store(home).load(id) }

/// Uma tarefa por mudança: o "Voltar aqui" e a consulta a B nunca correm juntos.
static RUNNING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

struct Running(String);

/// Pela pasta dos registros e o id: cada casa (e cada teste) tem as suas.
fn running_key(home: &Path, id: &str) -> String { format!("{}::{id}", home.display()) }

impl Running {
    fn claim(home: &Path, id: &str) -> Option<Self> {
        let key = running_key(home, id);
        RUNNING.lock().unwrap_or_else(PoisonError::into_inner).insert(key.clone()).then_some(Self(key))
    }
}

impl Drop for Running {
    fn drop(&mut self) { RUNNING.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.0); }
}

pub fn running(home: &Path, id: &str) -> bool { RUNNING.lock().unwrap_or_else(PoisonError::into_inner).contains(&running_key(home, id)) }

fn persist(home: &Path, rec: &Outgoing) -> bool {
    match save(home, rec) {
        Ok(()) => true,
        Err(error) => {
            tracing::error!(id = %rec.record.id, kind = error.code(), "registro da mudança de máquina não gravado");
            false
        }
    }
}

/// A fase seguinte vai ao disco antes do efeito dela; sem gravar, o efeito não acontece.
fn step(home: &Path, rec: &mut Outgoing, next: OutgoingPhase) -> bool {
    if let Err(error) = rec.record.advance(next, now()) {
        tracing::error!(id = %rec.record.id, kind = error.code(), "transição da mudança de máquina recusada");
        return false;
    }
    persist(home, rec)
}

fn fail(rec: &mut Outgoing, stage: &str, code: &str, detail: impl Into<String>) {
    rec.record.error = Some(Failure { stage: stage.into(), code: code.into(), not_undone: Vec::new() });
    rec.detail = Some(detail.into());
}

pub fn remote_code(error: &Remote) -> String {
    match error {
        Remote::Refused { code: Some(code), .. } => code.clone(),
        Remote::Refused { .. } => "machine_move_peer_refused".into(),
        Remote::Unreachable(_) => "machine_move_peer_unreachable".into(),
    }
}

fn remote_text(error: &Remote) -> String {
    match error { Remote::Refused { detail, .. } | Remote::Unreachable(detail) => detail.clone() }
}

fn incoming(id: &str, action: &str) -> String {
    if action.is_empty() { format!("/api/machine-moves/incoming/{id}") } else { format!("/api/machine-moves/incoming/{id}/{action}") }
}

/// B desfez ou nunca soube da mudança.
async fn abort(dst: &dyn Target, machine: &str, id: &str) -> Result<(), Remote> {
    match dst.call(machine, "POST", incoming(id, "abort"), None).await {
        Ok(_) | Err(Remote::Refused { status: 404, .. }) => Ok(()),
        Err(error) => Err(error),
    }
}

/// O que o `abort` disse: desfeito (ou B nunca soube), abrindo ou aberto lá, ou nada se sabe.
#[derive(PartialEq)]
enum Aborted { Undone, Busy, Unknown }

async fn abort_checked(dst: &dyn Target, rec: &Outgoing) -> Aborted {
    match abort(dst, &rec.record.target, &rec.record.id).await {
        Ok(()) => Aborted::Undone,
        Err(Remote::Refused { code: Some(code), .. }) if code == "machine_move_opening" || code == "machine_move_already_opened" => Aborted::Busy,
        Err(_) => Aborted::Unknown,
    }
}

/// A oferta vence em 1 h e a espera do turno vai a 2 h: repetida antes de parar, ela renova a reserva do nome.
async fn renew(dst: &dyn Target, rec: &mut Outgoing) -> Result<(), Remote> {
    let Some(offer) = rec.offer.clone() else { return Ok(()) };
    let view = dst.call(&rec.record.target, "POST", "/api/machine-moves/incoming".into(), Some(offer)).await?;
    if !matches!(view["phase"].as_str(), None | Some("offered" | "received")) {
        return Err(Remote::Refused { status: 409, code: Some("machine_move_offer_lost".into()), detail: "a outra máquina já não guarda a oferta".into() });
    }
    if let Some(cwd) = view["cwd"].as_str() { rec.cwd_there = cwd.to_owned(); }
    Ok(())
}

/// Antes de `opening` B não abre nada sem o `open` de A: a reserva do nome lá vence sozinha se o `abort` não chegar.
async fn abort_quietly(dst: &dyn Target, rec: &Outgoing) {
    let id = rec.record.id.as_str();
    if let Err(error) = abort(dst, &rec.record.target, id).await {
        tracing::warn!(id, code = %remote_code(&error), "a outra máquina não confirmou o desfazer da oferta; a reserva vence em 1 h");
    }
}

fn finish(home: &Path, rec: &Outgoing, src: &dyn Source) {
    if rec.record.phase.is_final() {
        let _ = std::fs::remove_dir_all(super::cache_dir(home).join(&rec.record.id));
    }
    src.show(rec);
}

/// Reabre aqui pelo spec; quem chama já gravou a causa em `error`.
async fn restore(home: &Path, rec: &mut Outgoing, src: &dyn Source) {
    if rec.record.phase != OutgoingPhase::Restoring && !step(home, rec, OutgoingPhase::Restoring) { return src.show(rec); }
    rec.uncertain = false;
    let next = match src.reopen(rec).await {
        Ok(()) => OutgoingPhase::RolledBack,
        Err(error) => {
            let failure = rec.record.error.get_or_insert_with(|| Failure { stage: "restoring".into(), code: error.code.clone(), not_undone: Vec::new() });
            failure.not_undone.push(format!("a sessão não reabriu aqui ({}): {}", error.code, error.msg));
            OutgoingPhase::Failed
        }
    };
    step(home, rec, next);
    finish(home, rec, src);
}

/// O que B disse da falha dele, com a etapa e o que não voltou lá.
fn failure_of_b(view: &Value) -> Failure {
    serde_json::from_value(view["error"].clone()).unwrap_or_else(|_| Failure { stage: "target".into(), code: "machine_move_undone".into(), not_undone: Vec::new() })
}

enum Seen { Opened(Value), Undone(Value), NotOpening, Opening, Unknown }

async fn ask(dst: &dyn Target, rec: &Outgoing) -> Seen {
    match dst.call(&rec.record.target, "GET", incoming(&rec.record.id, ""), None).await {
        Ok(view) => match view["phase"].as_str() {
            Some("opened" | "committed") => Seen::Opened(view),
            Some("undone") => Seen::Undone(view),
            Some("offered" | "received") => Seen::NotOpening,
            // A abertura lá pode ter subido a sessão: tão desconhecido quanto B mudo.
            Some("opening") if view["uncertain"] == true => Seen::Unknown,
            Some("opening") => Seen::Opening,
            _ => Seen::Unknown,
        },
        Err(_) => Seen::Unknown,
    }
}

/// Um passo sobre o que B respondeu; `false`: ainda abrindo ou sem resposta.
async fn settle(home: &Path, rec: &mut Outgoing, src: &dyn Source, dst: &dyn Target, seen: Seen) -> bool {
    match seen {
        Seen::Opened(view) => {
            rec.target = view.get("target").cloned();
            rec.uncertain = false;
            closing(home, rec, src, dst).await;
        }
        Seen::Undone(view) => {
            rec.record.error = Some(failure_of_b(&view));
            rec.detail = view["detail"].as_str().map(str::to_owned).or_else(|| rec.detail.take());
            restore(home, rec, src).await;
        }
        // O `open` não pegou lá: nada abre sem ele, e o `abort` tira a reserva.
        Seen::NotOpening => {
            // Só volta aqui com o desfazer confirmado lá; abrindo, aberto ou mudo, a próxima consulta decide.
            if abort_checked(dst, rec).await != Aborted::Undone { return false; }
            if rec.record.error.is_none() { fail(rec, "opening", "machine_move_not_opened", "a outra máquina não começou a abrir a sessão"); }
            restore(home, rec, src).await;
        }
        Seen::Opening | Seen::Unknown => return false,
    }
    true
}

/// Consulta B até ele dizer. B que segue abrindo é esperado; mudo além do prazo deixa a sessão parada aqui.
/// Já incerta, pergunta uma vez: o reteste de `drive` espera a vez dele.
async fn opening(home: &Path, rec: &mut Outgoing, src: &dyn Source, dst: &dyn Target, timing: &Timing) {
    let mut heard = tokio::time::Instant::now();
    loop {
        let seen = ask(dst, rec).await;
        let answering = matches!(seen, Seen::Opening);
        if answering { heard = tokio::time::Instant::now(); }
        if settle(home, rec, src, dst, seen).await { return; }
        if (rec.uncertain && !answering) || heard.elapsed() >= timing.open_deadline {
            // "Desconhecido" em B nunca vale como desfeito.
            rec.uncertain = true;
            persist(home, rec);
            return src.show(rec);
        }
        if rec.uncertain {
            // B voltou a dizer que abre: a espera normal recomeça.
            rec.uncertain = false;
            persist(home, rec);
            src.show(rec);
        }
        tokio::time::sleep(timing.poll).await;
    }
}

/// B abriu: daqui só se anda para frente.
async fn closing(home: &Path, rec: &mut Outgoing, src: &dyn Source, dst: &dyn Target) {
    if rec.record.phase != OutgoingPhase::ClosingSource && !step(home, rec, OutgoingPhase::ClosingSource) { return src.show(rec); }
    src.show(rec);
    // Lidas e gravadas antes do fechamento, que apaga a fila daqui: a subida no meio as reenvia do registro.
    if rec.late.is_none() {
        // A recusa com o destino vale antes da leitura: o texto que chegar depois dela não cai numa fila que some.
        rec.queue_closed = true;
        persist(home, rec);
        rec.late = Some(src.late_lines(rec).await);
        persist(home, rec);
        // A escrita que passou pela trava antes da marca pode ter chegado à fila depois da leitura.
        let again = src.late_lines(rec).await;
        if again.len() > rec.late.as_ref().map_or(0, Vec::len) {
            rec.late = Some(again);
            persist(home, rec);
        }
    }
    let mut left = src.close(rec).await;
    let input = format!("/api/sessions/{}/input", rec.record.session);
    let late = rec.late.clone().unwrap_or_default();
    for text in late.iter().skip(rec.forwarded) {
        if let Err(error) = dst.call(&rec.record.target, "POST", input.clone(), Some(json!({"text": text}))).await {
            left.push(format!("{} mensagem(ns) que chegaram depois não foram repassadas ({}): {}", late.len() - rec.forwarded, remote_code(&error), remote_text(&error)));
            break;
        }
        rec.forwarded += 1;
        persist(home, rec);
    }
    if let Err(error) = dst.call(&rec.record.target, "POST", incoming(&rec.record.id, "commit"), None).await {
        left.push(format!("a outra máquina não confirmou o fim ({}); a sessão segue valendo lá", remote_code(&error)));
    }
    if !left.is_empty() { tracing::warn!(id = %rec.record.id, count = left.len(), "mudança de máquina concluída com o que não fechou aqui"); }
    rec.left = left;
    step(home, rec, OutgoingPhase::Complete);
    finish(home, rec, src);
}

/// Anda a mudança da fase gravada até o fim. B mudo além do prazo no `opening` é perguntado de novo em segundo
/// plano, com espera crescente até `retry_cap` e por `retry_for`; entre as perguntas a mudança fica solta, e o
/// "Voltar aqui" pode correr.
pub async fn drive(home: &Path, id: &str, src: &dyn Source, dst: &dyn Target, timing: &Timing) {
    drive_once(home, id, src, dst, timing).await;
    let unsure = || load(home, id).ok().flatten().is_some_and(|rec| rec.uncertain && rec.record.phase == OutgoingPhase::Opening);
    let (started, mut wait) = (tokio::time::Instant::now(), timing.retry);
    while started.elapsed() < timing.retry_for && unsure() {
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(timing.retry_cap);
        drive_once(home, id, src, dst, timing).await;
    }
}

/// Anda a mudança da fase gravada até o fim, ou até B ficar mudo no `opening`.
async fn drive_once(home: &Path, id: &str, src: &dyn Source, dst: &dyn Target, timing: &Timing) {
    let Some(_running) = Running::claim(home, id) else { return };
    let mut rec = match load(home, id) {
        Ok(Some(rec)) => rec,
        Ok(None) => return,
        Err(error) => return tracing::error!(id, kind = error.code(), "registro da mudança de máquina ilegível"),
    };
    use OutgoingPhase::*;
    if rec.record.phase == WaitingIdle {
        let waited = match src.wait_turn(&rec).await {
            // O cancelamento que chegou depois do fim do turno ainda vale; depois de `begin`, não.
            Ok(true) if !src.begin(&rec) => Ok(false),
            other => other,
        };
        if !matches!(waited, Ok(true)) {
            let (next, code) = match waited { Ok(_) => (RolledBack, "machine_move_cancelled".to_owned()), Err(code) => (Failed, code) };
            fail(&mut rec, "waiting_idle", &code, "a mudança não saiu da espera do turno");
            step(home, &mut rec, next);
            abort_quietly(dst, &rec).await;
            return finish(home, &rec, src);
        }
        if let Err(error) = renew(dst, &mut rec).await {
            fail(&mut rec, "waiting_idle", &remote_code(&error), remote_text(&error));
            step(home, &mut rec, Failed);
            abort_quietly(dst, &rec).await;
            return finish(home, &rec, src);
        }
        if !step(home, &mut rec, Parked) { return src.show(&rec); }
        src.show(&rec);
    }
    if rec.record.phase == Parked && rec.parked.is_none() {
        match src.park(&rec).await {
            Ok(parked) => { rec.parked = Some(parked); persist(home, &rec); }
            Err(failed) => {
                fail(&mut rec, "parked", &failed.code, failed.msg);
                abort_quietly(dst, &rec).await;
                if failed.stopped == Stopped::Yes { return restore(home, &mut rec, src).await; }
                if failed.stopped == Stopped::Unsure && let Some(error) = rec.record.error.as_mut() {
                    error.not_undone.push("o agente pode seguir rodando aqui: nada foi reaberto por cima dele".into());
                }
                let end = if failed.stopped == Stopped::No { RolledBack } else { Failed };
                if step(home, &mut rec, Restoring) { step(home, &mut rec, end); }
                return finish(home, &rec, src);
            }
        }
    }
    if rec.record.phase == Parked {
        match src.pack(&rec, &super::cache_dir(home).join(id)).await {
            Ok(package) => { rec.package = Some(package); if !step(home, &mut rec, Packed) { return src.show(&rec); } }
            Err(error) => {
                fail(&mut rec, "packed", &error.code, error.msg);
                abort_quietly(dst, &rec).await;
                return restore(home, &mut rec, src).await;
            }
        }
        src.show(&rec);
    }
    if rec.record.phase == Packed {
        if !step(home, &mut rec, Sent) { return src.show(&rec); }
        src.show(&rec);
        let Some(package) = rec.package.clone() else { return };
        if let Err(error) = dst.upload(&rec.record.target, id, &package.tar, &package.sha256).await {
            fail(&mut rec, "sent", &remote_code(&error), remote_text(&error));
            abort_quietly(dst, &rec).await;
            return restore(home, &mut rec, src).await;
        }
        if !step(home, &mut rec, Opening) { return src.show(&rec); }
        src.show(&rec);
        if let Err(error @ Remote::Refused { .. }) = dst.call(&rec.record.target, "POST", incoming(id, "open"), None).await {
            fail(&mut rec, "opening", &remote_code(&error), remote_text(&error));
        }
    }
    match rec.record.phase {
        Opening => opening(home, &mut rec, src, dst, timing).await,
        ClosingSource => closing(home, &mut rec, src, dst).await,
        _ => {}
    }
}

/// O que a recuperação deixa para depois: falar com B não segura a subida.
pub enum Later { Abort(Outgoing), Ask(String), Close(String) }

/// Subida do servidor, antes do restore: a parte daqui da tabela da spec. A sessão que nunca chegou a B
/// (o `open` só sai com `opening` gravado) reabre já, e o `abort` a B vai para depois; `opening` e
/// `closing_source` seguem presas pela trava até B responder.
/// `records` é a pasta lida uma vez pela subida (`store(home).list`).
pub async fn recover_here(home: &Path, src: &dyn Source, records: Vec<Result<Outgoing, RecordError>>) -> Vec<Later> {
    let mut later = Vec::new();
    for rec in records {
        let mut rec = match rec {
            Ok(rec) => rec,
            Err(error) => { tracing::error!(kind = error.code(), "registro de mudança de máquina ilegível: a trava segura a sessão"); continue; }
        };
        let Some(_running) = Running::claim(home, &rec.record.id) else { continue };
        let id = rec.record.id.clone();
        if rec.record.error.is_none() && !matches!(rec.record.phase, OutgoingPhase::Opening | OutgoingPhase::ClosingSource) {
            fail(&mut rec, "recovery", "machine_move_interrupted", "o servidor reiniciou no meio da mudança");
        }
        match rec.record.phase.recovery_action() {
            Recovery::Nothing => {
                let old = now() - rec.record.phase_at >= KEEP_SECS;
                if old {
                    match store(home).remove(&id) {
                        Ok(()) => super::guard::forget(home, &id),
                        Err(error) => tracing::warn!(id, kind = error.code(), "registro antigo de mudança não saiu"),
                    }
                }
            }
            Recovery::Cancel => {
                let end = if rec.record.phase == OutgoingPhase::Checking { OutgoingPhase::Failed } else { OutgoingPhase::RolledBack };
                step(home, &mut rec, end);
                finish(home, &rec, src);
                later.push(Later::Abort(rec));
            }
            Recovery::ReopenHere | Recovery::AbortThenReopen => {
                restore(home, &mut rec, src).await;
                later.push(Later::Abort(rec));
            }
            Recovery::AskTarget => later.push(Later::Ask(id)),
            Recovery::FinishClosing => later.push(Later::Close(id)),
        }
    }
    later
}

/// A parte com B, uma consulta por mudança ao mesmo tempo. Devolve as mudanças que B ainda abre, para seguir
/// consultando.
pub async fn recover_there(home: &Path, src: &dyn Source, dst: &dyn Target, later: Vec<Later>) -> Vec<String> {
    futures_util::future::join_all(later.into_iter().map(|item| recover_one(home, src, dst, item))).await.into_iter().flatten().collect()
}

async fn recover_one(home: &Path, src: &dyn Source, dst: &dyn Target, item: Later) -> Option<String> {
    let id = match &item { Later::Abort(rec) => rec.record.id.clone(), Later::Ask(id) | Later::Close(id) => id.clone() };
    let _running = Running::claim(home, &id)?;
    let mut rec = match item {
        Later::Abort(rec) => {
            // Sem `open` enviado, B não abre: só a reserva do nome lá fica até vencer.
            if abort_checked(dst, &rec).await == Aborted::Busy {
                tracing::error!(id, "a outra máquina diz abrir uma mudança que nunca recebeu o open");
            }
            return None;
        }
        Later::Ask(id) | Later::Close(id) => load(home, &id).ok().flatten()?,
    };
    match rec.record.phase {
        OutgoingPhase::Opening => {
            let seen = ask(dst, &rec).await;
            let mute = matches!(seen, Seen::Unknown);
            if !settle(home, &mut rec, src, dst, seen).await && rec.record.phase == OutgoingPhase::Opening {
                rec.uncertain = mute;
                persist(home, &rec);
                src.show(&rec);
                if !mute { return Some(id); }
            }
        }
        OutgoingPhase::ClosingSource => closing(home, &mut rec, src, dst).await,
        _ => {}
    }
    None
}

/// "Voltar aqui" com B fora do ar no `opening`: só com o `abort` de B, ou com `force` (podem ficar duas cópias).
pub async fn back(home: &Path, id: &str, force: bool, src: &dyn Source, dst: &dyn Target) -> Result<Value, OpenError> {
    let Some(_running) = Running::claim(home, id) else {
        return Err(OpenError::new(409, "machine_move_running", "a mudança ainda está consultando a outra máquina"));
    };
    let mut rec = load(home, id).map_err(record_error)?
        .ok_or_else(|| OpenError::new(404, "machine_move_unknown", format!("mudança {id} desconhecida aqui")))?;
    if rec.record.phase != OutgoingPhase::Opening {
        return Err(OpenError::new(409, "machine_move_not_back", "só dá para voltar enquanto a outra máquina abre a sessão"));
    }
    let mut failure = Failure { stage: "opening".into(), code: "machine_move_back".into(), not_undone: Vec::new() };
    match abort(dst, &rec.record.target, id).await {
        Ok(()) => {}
        Err(Remote::Unreachable(_)) if force => {
            failure.code = "machine_move_back_forced".into();
            failure.not_undone.push("a outra máquina não confirmou o desfazer: pode ter ficado uma cópia da sessão lá".into());
        }
        Err(Remote::Unreachable(detail)) => {
            return Err(OpenError::new(409, "machine_move_peer_unreachable", detail)
                .with_params(json!({"force": true})));
        }
        // Abertura incerta lá: só com a escolha explícita, como B mudo.
        Err(Remote::Refused { code: Some(code), .. }) if force && code == "machine_move_opening" => {
            failure.code = "machine_move_back_forced".into();
            failure.not_undone.push("a outra máquina ainda não sabe se abriu a sessão: pode ter ficado uma cópia lá".into());
        }
        Err(error @ Remote::Refused { .. }) => {
            let code = remote_code(&error);
            if code == "machine_move_already_opened" {
                // B abriu enquanto A o tinha por mudo: a mudança termina aqui, e a sessão segue lá.
                if let seen @ Seen::Opened(_) = ask(dst, &rec).await { settle(home, &mut rec, src, dst, seen).await; }
                return Err(OpenError::new(409, "machine_move_already_opened", remote_text(&error)));
            }
            let refused = OpenError::new(409, "machine_move_back_refused", remote_text(&error));
            // Abertura incerta lá: o `force` a aceitaria, e o cliente só oferece a volta forçada com `params.force`.
            return Err(if code == "machine_move_opening" { refused.with_params(json!({"force": true})) } else { refused });
        }
    }
    rec.record.error = Some(failure);
    rec.detail = Some("a sessão voltou para esta máquina".into());
    restore(home, &mut rec, src).await;
    Ok(view(&rec))
}

/// O que o cliente lê em `GET /api/machine-moves/{id}`.
pub fn view(rec: &Outgoing) -> Value {
    json!({
        "id": rec.record.id, "session": rec.record.session, "machine": rec.record.target,
        "phase": rec.record.phase, "phase_at": rec.record.phase_at, "error": rec.record.error, "detail": rec.detail,
        "uncertain": rec.uncertain, "not_closed": rec.left, "target": rec.target,
        "conversation": rec.package.as_ref().map(|p| p.mode.clone()),
    })
}

// ---- O servidor: `Source` e `Target` de verdade, as rotas de A e a recuperação na subida. ----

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

/// O `tar` em disco: manifesto, bundle do git, conversa (ou resumo) e a fila que espera.
fn pack_package(env: &crate::accounts::environment::AccountEnvironment, me: &str, rec: &Outgoing, dir: &Path) -> Result<Package, StepFailed> {
    use hangar_machine_move::{archive, git, manifest::*, mode};
    let parked = rec.parked.as_ref().ok_or_else(|| step_failed("machine_move_not_parked", "a sessão não foi parada"))?;
    let spec = &parked.spec;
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
        // Só a worktree do Hangar: a pasta principal nunca. Arquivos ignorados saem junto (decisão 4A).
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

/// A recusa de B na voz de A: 404 sem código é versão sem o recurso.
pub(crate) fn peer_refusal(error: &Remote) -> OpenError {
    match error {
        Remote::Refused { status: 404, code: None, .. } => OpenError::new(409, "machine_move_peer_outdated", "a outra máquina não tem este recurso; atualize-a"),
        Remote::Refused { status, code: Some(_), detail } => OpenError::new(*status, "machine_move_peer_refused", detail.clone())
            .with_params(json!({"code": remote_code(error)})),
        Remote::Refused { detail, .. } => OpenError::new(502, "machine_move_peer_refused", detail.clone()),
        Remote::Unreachable(detail) => OpenError::new(502, "machine_move_peer_unreachable", detail.clone()),
    }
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
    let agent = crate::mcp::identity::presented(request.headers());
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
    let runtime = runtime_of(st)?;
    let checked = super::preview::check(st, &runtime, name, machine, agent).await?;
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

/// Grava o registro e manda a oferta a B, que reserva o nome lá. Recusa ou falta de resposta grava a falha.
pub async fn reserve(home: &Path, rec: &mut Outgoing, dst: &dyn Target) -> Result<Value, OpenError> {
    save(home, rec).map_err(record_error)?;
    let offer = rec.offer.clone().unwrap_or(Value::Null);
    match dst.call(&rec.record.target, "POST", "/api/machine-moves/incoming".into(), Some(offer)).await {
        Ok(answer) => Ok(answer),
        Err(error) => {
            fail(rec, "checking", &remote_code(&error), remote_text(&error));
            step(home, rec, OutgoingPhase::Failed);
            // Sem resposta, B pode ter gravado a oferta: sem o `abort`, o nome lá fica reservado por uma hora.
            if matches!(error, Remote::Unreachable(_)) { abort_quietly(dst, rec).await; }
            Err(peer_refusal(&error))
        }
    }
}

/// Outra sessão ocupou o nome aqui: a mudança concluída dele deixa de recusar a escrita com o destino antigo.
pub fn release_name(home: &Path, name: &str) {
    for id in super::guard::moved_ids(home, name) {
        match load(home, &id) {
            Ok(Some(mut rec)) => { rec.name_reused = true; persist(home, &rec); }
            Ok(None) => {}
            Err(error) => tracing::warn!(id = %id, kind = error.code(), "registro da mudança concluída não lido ao ocupar o nome"),
        }
    }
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
