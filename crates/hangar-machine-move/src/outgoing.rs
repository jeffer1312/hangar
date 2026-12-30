//! Lado que manda a sessão (A): registro, fases, recuperação e o "Voltar aqui". O efeito em A passa por
//! `Source` e a conversa com B por `Target`; o servidor implementa os dois e liga as rotas.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use hangar_session_open_policy::{AgentProvider, OpenError, SessionSpec, Surface};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::extra::Items;
use crate::intake::Intake;
use crate::record::{Failure, OutgoingPhase, OutgoingRecord, RecordError, Recovery, Store};
use crate::{KEEP_SECS, now, record_error};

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
    /// Compactado, vai em pedaços deste tamanho; `None` = o `tar` cru num pedido só.
    #[serde(default)]
    pub part_bytes: Option<u64>,
    /// Os itens escolhidos, como estavam aqui no pacote.
    #[serde(default)]
    pub items: Items,
    /// Um item mudou aqui depois que outra sessão da pasta o levou: o que já está lá não é trocado, e a pasta daqui fica.
    #[serde(default)]
    pub changed: bool,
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
    /// O que B aceita receber, da última resposta à oferta; `None` = versão que só recebe o `tar` cru.
    #[serde(default)]
    pub intake: Option<Intake>,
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
    /// A origem já fechou no `closing_source`: o repasse e o `commit` repetidos não a fecham de novo.
    #[serde(default)]
    pub source_closed: bool,
    /// B não respondeu ao desfazer: sem ele, o nome e o pacote ficam presos lá até a reserva vencer.
    #[serde(default)]
    pub abort_pending: bool,
    /// A pessoa já escreveu na sessão depois da falha: ela não volta à linha na próxima subida.
    #[serde(default)]
    pub failure_seen: bool,
    /// Os itens ignorados pelo git que a pessoa escolheu mandar.
    #[serde(default)]
    pub files: Vec<String>,
    /// Os arquivos novos, sem commit, que ela deixou aqui: a pasta daqui fica com eles.
    #[serde(default)]
    pub leave: Vec<String>,
    /// B confirmou que esta entra na pasta que outra sessão já levou.
    #[serde(default)]
    pub joined: bool,
}

/// Quanto a falha fica na linha se ninguém escrever na sessão: quem pediu pode estar longe da tela.
const FAILURE_SHOWN_SECS: f64 = 24.0 * 3600.0;

impl Outgoing {
    /// Quanto a falha ainda fica na linha; `None`: não é falha, já foi vista ou venceu.
    pub fn failure_left(&self, now: f64) -> Option<Duration> {
        let failed = matches!(self.record.phase, OutgoingPhase::RolledBack | OutgoingPhase::Failed)
            && self.record.error.as_ref().is_some_and(|e| e.code != "machine_move_cancelled");
        let left = FAILURE_SHOWN_SECS - (now - self.record.phase_at).max(0.0);
        (failed && !self.brought_back() && !self.failure_seen && left > 0.0).then(|| Duration::from_secs_f64(left))
    }

    /// A própria pessoa trouxe a sessão de volta: não é falha. A volta que não reabriu troca o código.
    pub fn brought_back(&self) -> bool {
        self.record.error.as_ref().is_some_and(|e| matches!(e.code.as_str(), "machine_move_back" | "machine_move_back_forced"))
    }

    pub fn new(id: &str, session: &str, target: &str, origin: Origin, cwd_there: &str, now: f64) -> Self {
        Self { record: OutgoingRecord::new(id, session, target, now), origin, cwd_there: cwd_there.into(), parked: None,
            package: None, target: None, detail: None, uncertain: false, left: Vec::new(), offer: None, intake: None, late: None, forwarded: 0,
            queue_closed: false, name_reused: false, source_closed: false, abort_pending: false, failure_seen: false, files: Vec::new(), leave: Vec::new(), joined: false }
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
    fn upload<'a>(&'a self, machine: &'a str, id: &'a str, package: &'a Package) -> BoxFuture<'a, Result<(), Remote>>;
}

/// Até onde a parada chegou quando falhou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped { No, Unsure, Yes }

#[derive(Clone, Debug)]
pub struct ParkFailed { pub stopped: Stopped, pub code: String, pub msg: String }

#[derive(Clone, Debug)]
pub struct StepFailed { pub code: String, pub msg: String }

/// O que vai no pacote além da conversa, medido antes de parar a sessão.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Measured {
    pub git: u64,
    pub items: Items,
    /// `GitManifest::state` de agora.
    pub state: Option<String>,
}

/// Os efeitos em A.
pub trait Source: Send + Sync {
    /// `Ok(false)`: cancelada enquanto esperava.
    fn wait_turn<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Result<bool, String>>;
    /// Passa a mudança de "esperando" a "em curso": dali o cancelamento não vale. `false`: cancelada antes.
    fn begin(&self, rec: &Outgoing) -> bool;
    /// O pacote do git de agora, montado em `dir` e apagado, e os arquivos escolhidos.
    fn measure<'a>(&'a self, rec: &'a Outgoing, dir: &'a Path) -> BoxFuture<'a, Result<Measured, StepFailed>>;
    fn park<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Result<Parked, ParkFailed>>;
    fn pack<'a>(&'a self, rec: &'a Outgoing, dir: &'a Path) -> BoxFuture<'a, Result<Package, StepFailed>>;
    fn reopen<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Result<(), StepFailed>>;
    /// O texto que entrou na fila depois do pacote.
    fn late_lines<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Vec<String>>;
    /// Grupo, sessão, conversa e worktree; devolve o que não fechou.
    fn close<'a>(&'a self, rec: &'a Outgoing) -> BoxFuture<'a, Vec<String>>;
    /// A linha da lista acompanha a fase.
    fn show(&self, rec: &Outgoing);
    /// A falha de antes da subida volta à linha, sem novo aviso.
    fn show_failure(&self, rec: &Outgoing, left: Duration);
}

/// `retry`: primeira espera do reteste de B mudo além do prazo, que dobra até `retry_cap`; `retry_for` o encerra
/// (`None`: só quando B responde).
pub struct Timing { pub poll: Duration, pub open_deadline: Duration, pub retry: Duration, pub retry_cap: Duration, pub retry_for: Option<Duration> }

/// Clone até 660 s e abertura até 150 s, como na criação noutra máquina.
pub const TIMING: Timing = Timing { poll: Duration::from_secs(2), open_deadline: Duration::from_secs(660 + 150),
    retry: Duration::from_secs(30), retry_cap: Duration::from_secs(30 * 60), retry_for: None };

pub fn store(home: &Path) -> Store { Store::outgoing(&crate::records_dir(home)) }

/// O único escritor dos registros de A: a trava em memória acompanha cada gravação.
pub fn save(home: &Path, rec: &Outgoing) -> Result<(), RecordError> {
    store(home).save(&rec.record.id, rec)?;
    crate::guard::note(home, rec);
    Ok(())
}

pub fn load(home: &Path, id: &str) -> Result<Option<Outgoing>, RecordError> { store(home).load(id) }

type Ids = Mutex<BTreeSet<String>>;

/// Uma tarefa por mudança: o "Voltar aqui" e a consulta a B nunca correm juntos.
static RUNNING: Ids = Mutex::new(BTreeSet::new());

/// Pela pasta dos registros e o id: cada casa (e cada teste) tem as suas.
fn running_key(home: &Path, id: &str) -> String { format!("{}::{id}", home.display()) }

/// O id fica no conjunto enquanto isto vive.
struct Listed { set: &'static Ids, key: String }

impl Listed {
    /// `None`: já estava lá.
    fn enter(set: &'static Ids, home: &Path, id: &str) -> Option<Self> {
        let key = running_key(home, id);
        set.lock().unwrap_or_else(PoisonError::into_inner).insert(key.clone()).then_some(Self { set, key })
    }
}

impl Drop for Listed {
    fn drop(&mut self) { self.set.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.key); }
}

pub fn running(home: &Path, id: &str) -> bool { RUNNING.lock().unwrap_or_else(PoisonError::into_inner).contains(&running_key(home, id)) }

pub fn persist(home: &Path, rec: &Outgoing) -> bool {
    match save(home, rec) {
        Ok(()) => true,
        Err(error) => {
            tracing::error!(id = %rec.record.id, kind = error.code(), "registro da mudança de máquina não gravado");
            false
        }
    }
}

/// A fase seguinte vai ao disco antes do efeito dela; sem gravar, o efeito não acontece.
pub fn step(home: &Path, rec: &mut Outgoing, next: OutgoingPhase) -> bool {
    if let Err(error) = rec.record.advance(next, now()) {
        tracing::error!(id = %rec.record.id, kind = error.code(), "transição da mudança de máquina recusada");
        return false;
    }
    persist(home, rec)
}

pub fn fail(rec: &mut Outgoing, stage: &str, code: &str, detail: impl Into<String>) {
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

pub fn remote_text(error: &Remote) -> String {
    match error { Remote::Refused { detail, .. } | Remote::Unreachable(detail) => detail.clone() }
}

/// O caminho das rotas de B para a mudança `id`.
pub fn incoming(id: &str, action: &str) -> String {
    if action.is_empty() { format!("/api/machine-moves/incoming/{id}") } else { format!("/api/machine-moves/incoming/{id}/{action}") }
}

/// A rota da oferta. O estado da pasta vai na consulta, que a versão anterior ignora; o corpo dela recusa campo novo.
pub fn offer_path(state: Option<&str>) -> String {
    state.map_or_else(|| "/api/machine-moves/incoming".into(), |state| format!("/api/machine-moves/incoming?state={state}"))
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
/// `state`: o da pasta de agora, para B dizer se a outra sessão dela já chegou lá.
async fn renew(dst: &dyn Target, rec: &mut Outgoing, state: Option<&str>) -> Result<(), Remote> {
    let Some(offer) = rec.offer.clone() else { return Ok(()) };
    let view = dst.call(&rec.record.target, "POST", offer_path(state), Some(offer)).await?;
    if !matches!(view["phase"].as_str(), None | Some("offered" | "received")) {
        return Err(Remote::Refused { status: 409, code: Some("machine_move_offer_lost".into()), detail: "a outra máquina já não guarda a oferta".into() });
    }
    rec.intake = Intake::of(&view);
    rec.joined = view["joined"] == true;
    if let Some(cwd) = view["cwd"].as_str() {
        // omp e Kimi só levam a conversa inteira para a mesma pasta: a de lá que mudou recusa antes de parar.
        let native = |there: &str| crate::mode::mode(rec.origin.provider, Path::new(&rec.origin.cwd), Path::new(there)) == crate::mode::ConversationMode::Native;
        if native(&rec.cwd_there) && !native(cwd) {
            return Err(Remote::Refused { status: 409, code: Some("machine_move_folder_taken".into()),
                detail: format!("a pasta {} da outra máquina foi ocupada; a conversa não iria inteira", rec.cwd_there) });
        }
        rec.cwd_there = cwd.to_owned();
    }
    Ok(())
}

/// Antes de `opening` B não abre nada sem o `open` de A: a reserva do nome lá vence sozinha se o `abort` não chegar.
/// B mudo fica marcado, e `drive` repete.
pub async fn abort_quietly(dst: &dyn Target, rec: &mut Outgoing) {
    let result = abort(dst, &rec.record.target, &rec.record.id).await;
    rec.abort_pending = matches!(result, Err(Remote::Unreachable(_)));
    if let Err(error) = result {
        tracing::warn!(id = %rec.record.id, code = %remote_code(&error), "a outra máquina não confirmou o desfazer da oferta; a reserva vence em 1 h");
    }
}

/// O `abort_quietly` de quem já gravou o fim: a pendência também vai ao disco, e `drive` a repete.
pub async fn withdraw(home: &Path, dst: &dyn Target, rec: &mut Outgoing) {
    abort_quietly(dst, rec).await;
    if rec.abort_pending { persist(home, rec); }
}

/// Falta repetir o desfazer, e a reserva em B ainda não venceu.
fn abort_due(rec: &Outgoing) -> bool { rec.abort_pending && now() - rec.record.phase_at < RESERVED_SECS }

/// O desfazer que B não ouviu, de novo; `false`: já não há o que repetir.
async fn abort_again(home: &Path, id: &str, dst: &dyn Target) -> bool {
    let Some(mut rec) = load(home, id).ok().flatten().filter(abort_due) else { return false };
    abort_quietly(dst, &mut rec).await;
    let pending = rec.abort_pending;
    // Relido: a pessoa pode ter escrito na sessão enquanto B respondia.
    if let Ok(Some(mut rec)) = load(home, id) {
        rec.abort_pending = pending;
        persist(home, &rec);
    }
    pending
}

/// A pessoa viu a falha, ou outra sessão ocupou o nome.
pub fn note_failure_seen(home: &Path, id: &str) {
    match load(home, id) {
        Ok(Some(mut rec)) => { rec.failure_seen = true; persist(home, &rec); }
        Ok(None) => {}
        Err(error) => tracing::warn!(id, kind = error.code(), "registro da mudança que falhou não lido"),
    }
}

/// Depois disto a reserva em B já venceu.
const RESERVED_SECS: f64 = 3600.0;

fn finish(home: &Path, rec: &Outgoing, src: &dyn Source) {
    if rec.record.phase.is_final() {
        let _ = std::fs::remove_dir_all(crate::cache_dir(home).join(&rec.record.id));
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
            let back = rec.brought_back();
            let failure = rec.record.error.get_or_insert_with(|| Failure { stage: "restoring".into(), code: error.code.clone(), not_undone: Vec::new() });
            if back { (failure.stage, failure.code) = ("restoring".into(), error.code.clone()); }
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
    if !rec.source_closed {
        rec.left = src.close(rec).await;
        rec.source_closed = true;
        persist(home, rec);
    }
    // O que não chega a B fica em `closing_source`: `drive` repete o repasse e o `commit` em segundo plano.
    let retry_later = |rec: &mut Outgoing, what: String| {
        tracing::warn!(id = %rec.record.id, "{what}; a mudança segue fechando e tenta de novo");
        rec.detail = Some(what);
        persist(home, rec);
    };
    let input = format!("/api/sessions/{}/input", rec.record.session);
    let late = rec.late.clone().unwrap_or_default();
    for text in late.iter().skip(rec.forwarded) {
        if let Err(error) = dst.call(&rec.record.target, "POST", input.clone(), Some(json!({"text": text}))).await {
            retry_later(rec, format!("{} mensagem(ns) que chegaram depois ainda não foram repassadas ({}): {}", late.len() - rec.forwarded, remote_code(&error), remote_text(&error)));
            return src.show(rec);
        }
        rec.forwarded += 1;
        persist(home, rec);
    }
    // Sem o `commit`, B fica aberto com o pacote e o desfazer.
    if let Err(error) = dst.call(&rec.record.target, "POST", incoming(&rec.record.id, "commit"), None).await {
        retry_later(rec, format!("a outra máquina ainda não confirmou o fim ({})", remote_code(&error)));
        return src.show(rec);
    }
    rec.detail = None;
    if !rec.left.is_empty() { tracing::warn!(id = %rec.record.id, count = rec.left.len(), "mudança de máquina concluída com o que não fechou aqui"); }
    step(home, rec, OutgoingPhase::Complete);
    finish(home, rec, src);
}

/// Anda a mudança da fase gravada até o fim. B mudo além do prazo no `opening`, e o repasse ou o `commit` que não
/// chegou no `closing_source`, são repetidos em segundo plano, com espera crescente até `retry_cap` e por
/// `retry_for`; entre as tentativas a mudança fica solta, e o "Voltar aqui" pode correr.
pub async fn drive(home: &Path, id: &str, src: &dyn Source, dst: &dyn Target, timing: &Timing) {
    drive_once(home, id, src, dst, timing).await;
    let unsure = || load(home, id).ok().flatten().is_some_and(|rec| pending(&rec));
    let (started, mut wait) = (tokio::time::Instant::now(), timing.retry);
    while timing.retry_for.is_none_or(|limit| started.elapsed() < limit) && unsure() {
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(timing.retry_cap);
        drive_once(home, id, src, dst, timing).await;
    }
    wait = timing.retry;
    loop {
        // Solto entre as tentativas: a sessão já voltou para cá, e outra mudança dela pode começar.
        let again = load(home, id).ok().flatten().is_some_and(|rec| rec.abort_pending) && timing.retry_for.is_none_or(|limit| started.elapsed() < limit);
        if !again { return; }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(timing.retry_cap);
        if !abort_again(home, id, dst).await { return; }
    }
}

/// Falta B responder: a abertura incerta ou o fim que não chegou lá.
fn pending(rec: &Outgoing) -> bool {
    (rec.uncertain && rec.record.phase == OutgoingPhase::Opening) || rec.record.phase == OutgoingPhase::ClosingSource
}

/// As mudanças que já passaram pelo fim do turno e esperam a vez.
static RESTING: Ids = Mutex::new(BTreeSet::new());

/// Outra sessão da mesma pasta, também de mudança para lá, segue no turno e pode mexer nos arquivos: a primeira só sai
/// quando as duas pararam, para a pasta chegar igual nas duas idas.
fn folder_busy(home: &Path, rec: &Outgoing) -> bool {
    let waiting: Vec<String> = store(home).list::<Outgoing>().unwrap_or_default().into_iter().flatten()
        .filter(|other| other.record.phase == OutgoingPhase::WaitingIdle && other.record.id != rec.record.id
            && other.record.target == rec.record.target && other.origin.git_cwd == rec.origin.git_cwd)
        .map(|other| running_key(home, &other.record.id)).collect();
    let resting = RESTING.lock().unwrap_or_else(PoisonError::into_inner);
    waiting.iter().any(|key| !resting.contains(key))
}

/// Dos `items`, os que outra sessão da pasta já pôs na de lá, iguais aos de agora: não viajam de novo. `true`: algum mudou aqui depois.
pub fn files_there(home: &Path, rec: &Outgoing, items: &Items) -> (BTreeSet<String>, bool) {
    let (mut there, mut changed) = (BTreeSet::new(), false);
    // Só com a palavra de B: a pasta de uma ida antiga pode ter saído de lá.
    if !rec.joined || items.is_empty() { return (there, changed); }
    let took: Vec<Package> = siblings(home, &rec.record.target, &rec.origin.git_cwd).into_iter().filter(|other| {
        other.target.as_ref().and_then(|target| target["cwd"].as_str()).unwrap_or(&other.cwd_there) == rec.cwd_there
    }).filter_map(|other| other.package).collect();
    for (item, now) in items {
        let mut before = took.iter().filter_map(|package| package.items.get(item)).peekable();
        if before.peek().is_none() { continue; }
        if before.any(|before| before == now) { there.insert(item.clone()); } else { changed = true; }
    }
    (there, changed || took.iter().any(|package| package.changed))
}

/// Os arquivos novos que ficaram aqui quando outra sessão da pasta foi para lá: a cópia de lá é sem eles.
pub fn left_before(home: &Path, target: &str, git_cwd: &str) -> BTreeSet<String> {
    siblings(home, target, git_cwd).into_iter().flat_map(|other| other.leave).collect()
}

/// As sessões da pasta que já abriram na outra máquina.
fn siblings(home: &Path, target: &str, git_cwd: &str) -> Vec<Outgoing> {
    store(home).list::<Outgoing>().unwrap_or_default().into_iter().flatten()
        .filter(|other| matches!(other.record.phase, OutgoingPhase::ClosingSource | OutgoingPhase::Complete)
            && other.record.target == target && other.origin.git_cwd == git_cwd).collect()
}

type Lane = std::sync::Arc<tokio::sync::Mutex<()>>;

/// Uma ida por vez para cada máquina: o grupo inteiro não disputa a rede nem o disco, e quem espera segue aberto.
fn lane(home: &Path, target: &str) -> Lane {
    static LANES: Mutex<std::collections::BTreeMap<String, Lane>> = Mutex::new(std::collections::BTreeMap::new());
    LANES.lock().unwrap_or_else(PoisonError::into_inner).entry(running_key(home, target)).or_default().clone()
}

/// Espera o fim do turno e a vez; o cancelamento vale o tempo todo. A vaga volta quando a ida termina.
async fn wait_lane(home: &Path, rec: &Outgoing, src: &dyn Source, timing: &Timing) -> (Result<bool, String>, Option<tokio::sync::OwnedMutexGuard<()>>) {
    let lane = lane(home, &rec.record.target);
    loop {
        // Fora do descanso enquanto confere: a que voltou a trabalhar não conta como parada para a outra da pasta.
        let waited = src.wait_turn(rec).await;
        if !matches!(waited, Ok(true)) { return (waited, None); }
        let _resting = Listed::enter(&RESTING, home, &rec.record.id);
        if !folder_busy(home, rec) && let Ok(held) = lane.clone().try_lock_owned() { return (waited, Some(held)); }
        tokio::time::sleep(timing.poll).await;
    }
}

/// A vez, com a pasta medida e a sessão ainda parada. O agente que voltou a trabalhar durante a medida devolve a vez às outras.
async fn wait_measured(home: &Path, rec: &Outgoing, src: &dyn Source, timing: &Timing) -> (Result<bool, String>, Result<Measured, StepFailed>, Option<tokio::sync::OwnedMutexGuard<()>>) {
    loop {
        let (waited, held) = wait_lane(home, rec, src, timing).await;
        if !matches!(waited, Ok(true)) { return (waited, Ok(Measured::default()), held); }
        // Medir demora: ainda dá para cancelar.
        let measured = src.measure(rec, &crate::cache_dir(home).join(&rec.record.id)).await;
        if let Ok(waited) = tokio::time::timeout(timing.poll * 5, src.wait_turn(rec)).await { return (waited, measured, held); }
    }
}

/// Anda a mudança da fase gravada até o fim, ou até B ficar mudo no `opening`.
pub async fn drive_once(home: &Path, id: &str, src: &dyn Source, dst: &dyn Target, timing: &Timing) {
    let Some(_running) = Listed::enter(&RUNNING, home, id) else { return };
    let mut rec = match load(home, id) {
        Ok(Some(rec)) => rec,
        Ok(None) => return,
        Err(error) => return tracing::error!(id, kind = error.code(), "registro da mudança de máquina ilegível"),
    };
    use OutgoingPhase::*;
    // Segurada até o fim desta ida, com falha ou sem.
    let _lane;
    if rec.record.phase == WaitingIdle {
        let (waited, measured, held) = wait_measured(home, &rec, src, timing).await;
        _lane = held;
        let waited = match waited {
            // O cancelamento que chegou depois do fim do turno ainda vale; depois de `begin`, não.
            Ok(true) if !src.begin(&rec) => Ok(false),
            other => other,
        };
        if !matches!(waited, Ok(true)) {
            let (next, code) = match waited { Ok(_) => (RolledBack, "machine_move_cancelled".to_owned()), Err(code) => (Failed, code) };
            fail(&mut rec, "waiting_idle", &code, "a mudança não saiu da espera do turno");
            abort_quietly(dst, &mut rec).await;
            step(home, &mut rec, next);
            return finish(home, &rec, src);
        }
        if let Err(error) = renew(dst, &mut rec, measured.as_ref().ok().and_then(|now| now.state.as_deref())).await {
            fail(&mut rec, "waiting_idle", &remote_code(&error), remote_text(&error));
            abort_quietly(dst, &mut rec).await;
            step(home, &mut rec, Failed);
            return finish(home, &rec, src);
        }
        // O que não cabe lá recusa com a sessão ainda aberta.
        let fits = measured.and_then(|now| crate::intake::git_refusal(rec.intake.as_ref(), now.git, {
            let (there, _) = files_there(home, &rec, &now.items);
            now.items.iter().filter(|(item, _)| !there.contains(*item)).map(|(_, item)| item.bytes).sum()
        }).map_or(Ok(()), |(code, msg)| Err(StepFailed { code: code.into(), msg: msg.into() })));
        if let Err(error) = fits {
            fail(&mut rec, "waiting_idle", &error.code, error.msg);
            abort_quietly(dst, &mut rec).await;
            step(home, &mut rec, Failed);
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
                abort_quietly(dst, &mut rec).await;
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
        match src.pack(&rec, &crate::cache_dir(home).join(id)).await {
            Ok(package) => { rec.package = Some(package); if !step(home, &mut rec, Packed) { return src.show(&rec); } }
            Err(error) => {
                fail(&mut rec, "packed", &error.code, error.msg);
                abort_quietly(dst, &mut rec).await;
                return restore(home, &mut rec, src).await;
            }
        }
        src.show(&rec);
    }
    if rec.record.phase == Packed {
        if !step(home, &mut rec, Sent) { return src.show(&rec); }
        src.show(&rec);
        let Some(package) = rec.package.clone() else { return };
        if let Err(error) = dst.upload(&rec.record.target, id, &package).await {
            fail(&mut rec, "sent", &remote_code(&error), remote_text(&error));
            abort_quietly(dst, &mut rec).await;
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

/// O servidor que caiu montando o pacote deixa no repositório uma ref sem os objetos dela, e o `git gc` falha.
fn forget_export(rec: &Outgoing) {
    if let Err(error) = crate::git::forget_export(Path::new(&rec.origin.git_cwd), &rec.record.id) {
        tracing::warn!(id = %rec.record.id, code = error.code, "a ref do pacote interrompido não saiu do repositório");
    }
}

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
        let Some(_running) = Listed::enter(&RUNNING, home, &rec.record.id) else { continue };
        let id = rec.record.id.clone();
        if rec.record.error.is_none() && !matches!(rec.record.phase, OutgoingPhase::Opening | OutgoingPhase::ClosingSource) {
            fail(&mut rec, "recovery", "machine_move_interrupted", "o servidor reiniciou no meio da mudança");
        }
        match rec.record.phase.recovery_action() {
            Recovery::Nothing => {
                let old = now() - rec.record.phase_at >= KEEP_SECS;
                if old {
                    match store(home).remove(&id) {
                        Ok(()) => crate::guard::forget(home, &id),
                        Err(error) => tracing::warn!(id, kind = error.code(), "registro antigo de mudança não saiu"),
                    }
                } else {
                    if let Some(left) = rec.failure_left(now()) { src.show_failure(&rec, left); }
                    if abort_due(&rec) { later.push(Later::Abort(rec)); }
                }
            }
            Recovery::Cancel => {
                forget_export(&rec);
                let end = if rec.record.phase == OutgoingPhase::Checking { OutgoingPhase::Failed } else { OutgoingPhase::RolledBack };
                step(home, &mut rec, end);
                finish(home, &rec, src);
                later.push(Later::Abort(rec));
            }
            Recovery::ReopenHere | Recovery::AbortThenReopen => {
                forget_export(&rec);
                restore(home, &mut rec, src).await;
                later.push(Later::Abort(rec));
            }
            Recovery::AskTarget => later.push(Later::Ask(id)),
            Recovery::FinishClosing => later.push(Later::Close(id)),
        }
    }
    later
}

/// A parte com B, uma consulta por mudança ao mesmo tempo. Devolve as que ainda dependem de B (abrindo lá, ou com
/// o desfazer sem resposta), para seguir consultando.
pub async fn recover_there(home: &Path, src: &dyn Source, dst: &dyn Target, later: Vec<Later>) -> Vec<String> {
    futures_util::future::join_all(later.into_iter().map(|item| recover_one(home, src, dst, item))).await.into_iter().flatten().collect()
}

async fn recover_one(home: &Path, src: &dyn Source, dst: &dyn Target, item: Later) -> Option<String> {
    let id = match &item { Later::Abort(rec) => rec.record.id.clone(), Later::Ask(id) | Later::Close(id) => id.clone() };
    let _running = Listed::enter(&RUNNING, home, &id)?;
    let mut rec = match item {
        Later::Abort(mut rec) => {
            // Sem `open` enviado, B não abre: só a reserva do nome lá fica até vencer.
            let aborted = abort_checked(dst, &rec).await;
            // Relido: a pessoa pode ter escrito na sessão enquanto B respondia.
            if let Ok(Some(now)) = load(home, &id) { rec = now; }
            if aborted == Aborted::Busy { tracing::error!(id, "a outra máquina diz abrir uma mudança que nunca recebeu o open"); }
            let pending = aborted == Aborted::Unknown;
            if rec.abort_pending != pending {
                rec.abort_pending = pending;
                persist(home, &rec);
            }
            return pending.then_some(id);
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
                // Abrindo lá ou muda, segue sendo perguntada em segundo plano: nada mais pergunta por ela.
                return Some(id);
            }
        }
        OutgoingPhase::ClosingSource => {
            closing(home, &mut rec, src, dst).await;
            // O fim que ainda não chegou a B segue sendo tentado em segundo plano.
            if rec.record.phase == OutgoingPhase::ClosingSource { return Some(id); }
        }
        _ => {}
    }
    None
}

/// "Voltar aqui" com B fora do ar no `opening`: só com o `abort` de B, ou com `force` (podem ficar duas cópias).
pub async fn back(home: &Path, id: &str, force: bool, src: &dyn Source, dst: &dyn Target) -> Result<Value, OpenError> {
    let Some(_running) = Listed::enter(&RUNNING, home, id) else {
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
            // B solta o nome sem apagar a pasta nem a conversa; sem resposta, a reserva lá segue.
            let note = match dst.call(&rec.record.target, "POST", incoming(id, "abort"), Some(json!({"force": true}))).await {
                Ok(_) => "a outra máquina soltou o nome e deixou a pasta e a conversa como estavam: pode ter ficado uma cópia lá",
                Err(_) => "a outra máquina ainda não sabe se abriu a sessão: pode ter ficado uma cópia lá",
            };
            failure.not_undone.push(note.into());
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

/// A recusa de B na voz de A: 404 sem código é versão sem o recurso.
pub fn peer_refusal(error: &Remote) -> OpenError {
    match error {
        Remote::Refused { status: 404, code: None, .. } => OpenError::new(409, "machine_move_peer_outdated", "a outra máquina não tem este recurso; atualize-a"),
        Remote::Refused { status, code: Some(_), detail } => OpenError::new(*status, "machine_move_peer_refused", detail.clone())
            .with_params(json!({"code": remote_code(error)})),
        Remote::Refused { detail, .. } => OpenError::new(502, "machine_move_peer_refused", detail.clone()),
        Remote::Unreachable(detail) => OpenError::new(502, "machine_move_peer_unreachable", detail.clone()),
    }
}

/// Grava o registro e manda a oferta a B, que reserva o nome lá. Recusa ou falta de resposta grava a falha.
pub async fn reserve(home: &Path, rec: &mut Outgoing, dst: &dyn Target) -> Result<Value, OpenError> {
    save(home, rec).map_err(record_error)?;
    let offer = rec.offer.clone().unwrap_or(Value::Null);
    match dst.call(&rec.record.target, "POST", offer_path(None), Some(offer)).await {
        Ok(answer) => { rec.intake = Intake::of(&answer); Ok(answer) }
        Err(error) => {
            fail(rec, "checking", &remote_code(&error), remote_text(&error));
            // Quem pediu recebe a recusa na resposta.
            rec.failure_seen = true;
            step(home, rec, OutgoingPhase::Failed);
            // Sem resposta, B pode ter gravado a oferta: sem o `abort`, o nome lá fica reservado por uma hora.
            if matches!(error, Remote::Unreachable(_)) { withdraw(home, dst, rec).await; }
            Err(peer_refusal(&error))
        }
    }
}

/// Outra sessão ocupou o nome aqui: a mudança concluída dele deixa de recusar a escrita com o destino antigo.
pub fn release_name(home: &Path, name: &str) {
    for id in crate::guard::moved_ids(home, name) {
        match load(home, &id) {
            Ok(Some(mut rec)) => { rec.name_reused = true; persist(home, &rec); }
            Ok(None) => {}
            Err(error) => tracing::warn!(id = %id, kind = error.code(), "registro da mudança concluída não lido ao ocupar o nome"),
        }
    }
}
