use super::{actor::{LaunchConfig,PolicyClient,RuntimeActor,RuntimeEngine,RuntimeHandle},cano,process,protocol::*,queue::{Action,QueueActor,State as QueueState,Status,Store,acquire_lease_within,open_observed_store}};
use super::codex_terminal::{Adoption,AdoptionCell,CodexTerminalTarget};
use axum::{Router,body::to_bytes,extract::{ConnectInfo,State,Request},http::StatusCode,
    middleware::{self,Next},response::{IntoResponse,Response,sse::{Event,KeepAlive,Sse}},routing::{get,post}};
use serde::Deserialize;
use serde_json::{Value,json};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration,SystemTime,UNIX_EPOCH};
use subtle::ConstantTimeEq;
use tokio::sync::{broadcast,Mutex};

mod rename;
mod other;
mod antigravity;
mod opencode;
pub use rename::Detached;

/// `Headless`: ator sem terminal (cano). `Terminal`: entrada terminal do Claude. `CodexTerminal`: o mesmo
/// ator do Codex, sobre o WebSocket do app-server adotado, com a TUI no pane.
#[derive(Clone)]
pub(crate) enum EntryHandle {
    Headless(RuntimeHandle),
    OtherTerminal {target:Box<super::other_terminal::OtherTarget>,handle:super::other_terminal::OtherHandle},
    Terminal {target:super::terminal::TerminalTarget,handle:super::terminal::TerminalHandle},
    CodexTerminal {target:Box<CodexTerminalTarget>,handle:RuntimeHandle,cell:AdoptionCell},
}
impl EntryHandle {
    pub(crate) async fn snapshot(&self)->Result<Value,RuntimeError> {match self {Self::Headless(h) | Self::CodexTerminal {handle:h,..}=>h.snapshot().await,Self::Terminal {handle,..}=>handle.snapshot().await,Self::OtherTerminal {handle,..}=>handle.snapshot().await}}
    /// Só o ator do Codex/sem terminal tem motor próprio; o de terminal do Claude não é sessão Codex.
    pub(crate) async fn view(&self)->Result<Value,RuntimeError> {match self {Self::Headless(h) | Self::CodexTerminal {handle:h,..}=>h.view().await,Self::Terminal {..}=>Err(failure("runtime_terminal")),Self::OtherTerminal {handle,..}=>handle.snapshot().await.map(|snapshot|snapshot["view"].clone())}}
    pub(crate) async fn stop(&self)->Result<(),RuntimeError> {match self {Self::Headless(h) | Self::CodexTerminal {handle:h,..}=>h.stop().await,Self::Terminal {handle,..}=>handle.stop().await,Self::OtherTerminal {handle,..}=>handle.stop().await}}
    pub(crate) async fn command(&self,command:RuntimeCommand)->Result<RuntimeReply,RuntimeError> {match self {Self::Headless(h) | Self::CodexTerminal {handle:h,..}=>h.command(command).await,Self::Terminal {handle,..}=>handle.command(command).await,Self::OtherTerminal {handle,..}=>handle.command(command).await}}
    pub(crate) async fn queue(&self,id:String,action:Action)->Result<Value,RuntimeError> {match self {Self::Headless(h) | Self::CodexTerminal {handle:h,..}=>h.queue(id,action).await,Self::Terminal {handle,..}=>handle.queue(id,action).await,Self::OtherTerminal {handle,..}=>handle.queue(id,action).await}}
    pub(crate) async fn drain(&self)->Result<Value,RuntimeError> {match self {Self::Headless(h) | Self::CodexTerminal {handle:h,..}=>h.drain().await,Self::Terminal {handle,..}=>handle.drain().await,Self::OtherTerminal {handle,..}=>handle.drain().await}}
    pub(crate) async fn confirm(&self)->Result<Value,RuntimeError> {match self {Self::Headless(h) | Self::CodexTerminal {handle:h,..}=>h.confirm().await,Self::Terminal {handle,..}=>handle.confirm().await,Self::OtherTerminal {handle,..}=>handle.confirm().await}}
    pub(crate) async fn ensure_projection(&self)->Result<Value,RuntimeError> {match self {Self::Headless(h) | Self::CodexTerminal {handle:h,..}=>h.ensure_projection().await,Self::Terminal {handle,..}=>handle.ensure_projection().await,Self::OtherTerminal {handle,..}=>handle.ensure_projection().await}}
    /// Pane presente: entrada terminal do Claude ou Codex com TUI.
    pub(crate) fn has_terminal(&self) -> bool { !matches!(self,Self::Headless(_)) }
}
struct Entry { generation:u64,handle:EntryHandle,lease_path:std::path::PathBuf,name:String,mods_life:u64,provider:String,account_key:Option<crate::accounts::AccountKey>,relaunch:Option<Arc<super::claude_relaunch::Recipe>>,settings_owner:Option<Arc<super::claude_relaunch::Recipe>>,mode_source:crate::terminal_facts::ModeSource,live:LiveSender,runtime_target:Option<RuntimeTarget>,cano_birth:Option<f64>,auto_respawn:Option<Duration>,respawn_inflight:bool }

async fn runtime_account_guard(provider: &str, metadata: &Value) -> Result<crate::accounts::AccountGuard, RuntimeError> {
    use crate::accounts::{AccountKey, AccountLocks, Provider};
    let provider = if provider == "codex" { Provider::Codex } else { Provider::Claude };
    let field = if provider == Provider::Codex { "codex_home" } else { "config_dir" };
    let home = metadata[field].as_str().map(std::path::PathBuf::from).or_else(|| {
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(|home| std::path::PathBuf::from(home).join(if provider == Provider::Codex { ".codex" } else { ".claude" }))
    }).ok_or_else(|| failure("account_home_unknown"))?;
    let key = tokio::task::spawn_blocking(move || AccountKey::new(provider, &home)).await
        .map_err(|_| failure("account_lock_worker"))?.map_err(|_| failure("account_key_invalid"))?;
    let locks = AccountLocks::system().map_err(|_| failure("account_locks_unavailable"))?;
    crate::accounts::claude_refresh::acquire_for_session(&locks, &key, std::time::Instant::now() + Duration::from_secs(5)).await
        .map_err(|_| failure("account_busy"))
}

/// O campo do sidecar com a conversa de cada provedor sem terminal.
fn conversation_field(provider:&str) -> &'static str { match provider { "claude" => "session_id", "antigravity" | "opencode" => "conversation_id", _ => "thread_id" } }

/// Até aqui o ator ocupado entregando (leitura de tela lenta no psmux) só faz a escrita esperar; depois conta como
/// travado. Igual ao prazo do fechamento da porta e abaixo do transporte do Python.
const WRITE_BUSY_LIMIT:Duration = Duration::from_secs(60);

/// Retrato do ator em até 1 s: `None` no prazo esgotado, `Some(false)` doente ou fora.
async fn probe(handle:&EntryHandle) -> Option<bool> { probe_within(handle,Duration::from_secs(1)).await }

async fn probe_within(handle:&EntryHandle,limit:Duration) -> Option<bool> {
    match tokio::time::timeout(limit,handle.snapshot()).await {
        Ok(Ok(view))=>Some(healthy(handle.has_terminal(),&view)),
        Ok(Err(_))=>Some(false),
        Err(_)=>None,
    }
}
/// Entrada aberta de uma sessão, achada por nome, para as rotas de escrita do Rust.
#[allow(dead_code)] // o `handle` é lido pelas rotas de escrita que entram depois
/// `busy`: o ator não respondeu em 1 s; quem escreve decide se espera por ele (`settle_busy`).
pub struct WriteTarget { pub key:String,pub generation:u64,pub provider:String,pub terminal:bool,pub healthy:bool,pub busy:bool,pub(crate) handle:EntryHandle }

/// Prazo do fechamento da porta.
const INGRESS_CLOSE_WAIT:Duration = Duration::from_secs(60);
/// Teto da espera pela vigia do Codex na janela da subida (`wait_watcher`).
const WATCHER_WAIT:Duration = Duration::from_secs(10);
pub struct RuntimeRegistry {
    startup: hangar_core::startup::Readiness,
    other:std::sync::OnceLock<other::OtherConfiguration>,
    interactions:Option<Arc<crate::interactions::InteractionStore>>,
    entries:Arc<Mutex<BTreeMap<String,Entry>>>,
    terminal_states:Option<Arc<crate::state::published::Published>>,
    terms:Option<Arc<dyn crate::runtime::terminal::OpenPanels>>,
    agent_prep:Option<Arc<dyn crate::session_open::prep::AgentPrep>>,
    terminal_pool:Option<crate::terminal_control::TerminalPool>,
    events:broadcast::Sender<RuntimeEvent>,
    policy:PolicyClient,
    instance:String,
    lifecycle:Mutex<BTreeMap<String,Arc<super::lifecycle::Barrier>>>,
    revisions:Mutex<BTreeMap<String,Arc<AtomicU64>>>,
    mods:Option<crate::mods::state::Mods>,
    plugin:Option<Arc<crate::plugin::Store>>,
    ingress:super::ingress::IngressGates,
    /// Primeira espera da religação do processo que cai (dobra a cada subida seguida).
    respawn_base:Duration,
    /// Esperas da religação ao mesmo cano que os atores do Claude sem terminal recebem.
    reconnect_waits:super::cano_reconnect::ReconnectWaits,
    permissions:Option<Arc<std::sync::Mutex<crate::state::permission::PermissionMemory>>>,
    processes:Arc<dyn crate::list::procs::ProcessView>,
    /// Último valor da sessão sem terminal por nome, para o feed do hub (`live`).
    live:std::sync::Mutex<BTreeMap<String,LiveSender>>,
    /// Nome → (chave, geração) do ator do Codex com terminal aberto aqui: o estado deles é do Rust.
    codex_owned:std::sync::Mutex<BTreeMap<String,(String,u64)>>,
    /// Hubs do chat, avisados quando essa posse muda.
    hubs:std::sync::OnceLock<crate::side::WeakHubs>,
    self_ref:std::sync::OnceLock<std::sync::Weak<RuntimeRegistry>>,
    /// Vigia do Codex com terminal; só existe quando a tabela entrega essas sessões ao Rust.
    watcher:std::sync::OnceLock<Arc<super::codex_terminal::Watcher>>,
    /// `true` da subida até a vigia ser ligada (ou dispensada): a escrita nessa janela espera por ela.
    watcher_pending:tokio::sync::watch::Sender<bool>,
    /// Acorda a vigia quando um ator adotado perde o app-server.
    codex_wake:Arc<tokio::sync::Notify>,
    pub(super) diag:crate::diag::DiagClient,
    /// Sessões com uma reabertura em erro em voo: o pedido seguinte da mesma sessão não abre outra.
    reopening:std::sync::Mutex<std::collections::BTreeSet<String>>,
    /// Problema do último retrato de cada ator com terminal (chave → geração, código), para a lista
    /// quando o `Monitor` não está vivo.
    terminal_problems:std::sync::Mutex<BTreeMap<String,(u64,String)>>,
    terminal_status:std::sync::Mutex<BTreeMap<String,super::terminal_status::StatusSender>>,
    /// Última reabertura por entrega sem prova, por chave: sobrevive à troca do ator que ela mesma faz.
    heal_attempts:std::sync::Mutex<BTreeMap<String,std::time::Instant>>,
    opencode:std::sync::OnceLock<Arc<hangar_opencode::events::Hub>>,
    /// Caixa de entrada dos recibos dos recados nativos que o Rust escreve, com e sem terminal.
    native:super::native_message::Inbox,
    /// Quem troca de conta quando a sessão para no limite de uso (`session_write::limit_switch`).
    limits:std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<LimitHit>>,
    /// O mesmo vigia, para a sessão cuja conta teve o login recusado.
    auth_refusals:std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<AuthHit>>,
    /// Quem continua sozinho depois da parada passageira (`auto_continue`).
    stops:std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<hangar_auto_continue::StopHit>>,
    /// Sessões Claude paradas no limite à espera da troca: a fila não entrega nada até ela terminar.
    limit_holds:std::sync::Mutex<std::collections::BTreeSet<String>>,
    /// Troca de agente pedida com a sessão trabalhando: a fila para até a troca terminar, e o que estiver
    /// nela vai ao agente novo. O valor é o que a lista mostra.
    handoffs:std::sync::Mutex<BTreeMap<String,PendingHandoff>>,
    /// Acordar em curso por nome, com a chave da fila: um por sessão, e o texto que chega no meio vai a ela.
    waking:std::sync::Mutex<BTreeMap<String,String>>,
    /// Sessões que receberam texto enquanto outra tinha a vaga: ao soltar, a vaga acorda de novo.
    rewake:std::sync::Mutex<std::collections::BTreeSet<String>>,
    /// A última linha da tela do Claude que não confirmou a subida, por nome, até o acordar levá-la ao diário.
    start_screens:std::sync::Mutex<BTreeMap<String,String>>,
    /// Pool compartilhado de `codex app-server --stdio` por conta Codex.
    codex_pool:Arc<super::codex_pool::CodexSharedPool>,
}

/// A vaga de acordar de uma sessão (nome e chave), solta ao sair (também em pânico).
pub(super) struct WakingSlot<'a>(&'a RuntimeRegistry,String,String);
impl Drop for WakingSlot<'_> {
    fn drop(&mut self) {
        let again = {
            let mut waking = self.0.waking.lock().unwrap_or_else(|e|e.into_inner());
            waking.remove(&self.1);
            self.0.rewake.lock().unwrap_or_else(|e|e.into_inner()).remove(&self.1)
        };
        // Texto guardado enquanto a vaga estava tomada: se quem a tinha devolveu a sessão ao sono, ele acorda
        // agora; acordada, o `wake` não acha a marca e não faz nada.
        if again { self.0.wake(&self.1,&self.2); }
    }
}

/// A escrita achou a sessão adormecida, acordando ou sendo reaberta: o texto vai à fila, o resto espera.
pub const ASLEEP_WAKING:&str = "session_asleep_waking";
pub(crate) fn asleep_waking() -> RuntimeError { RuntimeError::new(ASLEEP_WAKING,"a sessão adormecida está sendo reaberta; tente de novo em instantes") }

use hangar_api::session::HandoffState;

/// Troca de agente registrada: a geração separa um pedido do que o substituiu.
pub struct PendingHandoff { generation:u64, view:hangar_api::session::Handoff, cancelled:bool }

/// Sessão adormecida: o agente, a chave da fila e onde ela acorda.
#[derive(Clone,Debug,PartialEq)]
pub struct AsleepMark { pub provider:&'static str, pub key:String, pub wake_surface:crate::session_open::Surface }

/// A marca `asleep` do sidecar sem terminal: onde a sessão acorda. `None`: acordada (ou marca torta).
pub(crate) fn asleep_surface(meta:&serde_json::Map<String,Value>) -> Option<crate::session_open::Surface> {
    match meta.get("asleep")?.get("wake_surface")?.as_str()? {
        "terminal"=>Some(crate::session_open::Surface::Terminal),
        "headless"=>Some(crate::session_open::Surface::Headless),
        _=>None,
    }
}

/// O que o fim de turno achou: sem terminal quem vê o limite é o ator da sessão.
#[derive(Debug)]
pub enum TurnLimit { NotTerminal, Checked { transcript:std::path::PathBuf, limit:Option<super::protocol::UsageLimit>, sent:bool } }

/// Sessão que parou no limite de uso da conta.
#[derive(Debug)]
pub struct LimitHit {
    pub name:String, pub provider:String,
    /// A pasta de conta Claude da vida que bateu o limite (`None` = a padrão).
    pub account:Option<String>,
    pub limit:UsageLimit,
}

/// Sessão Claude cuja conta teve o login recusado pela API.
#[derive(Debug)]
pub struct AuthHit { pub name:String, pub account:Option<String>, pub code:String }
/// O acordar achou o login da conta da sessão acabado no disco e não abriu nada.
pub const WAKE_LOGIN_NEEDED:&str = "wake_login_needed";
/// Recusas do login da conta (refazer o login a resolve), não da conta suspensa ou fora da organização.
pub const LOGIN_REFUSALS:[&str;4] = ["authentication_failed","api_401",
    WAKE_LOGIN_NEEDED,super::claude_reopen::RELAUNCH_LOGIN_REFUSED];
pub fn login_refusal(code:&str) -> bool { LOGIN_REFUSALS.contains(&code) }

/// O código que vai ao vigia da troca de conta; `None` não é recusa de login. A política ilegível também é a rede
/// fora: só vale como recusa com o login acabado no disco, como na reabertura com terminal.
fn refusal_code<'a>(code:&'a str,facts:&crate::accounts::claude_refresh::LoginFacts,now:f64) -> Option<&'a str> {
    if code != hangar_claude_engine::POLICY_UNREAD { return Some(code); }
    facts.needs_login(now).then_some("authentication_failed")
}

/// Intervalo mínimo entre duas reaberturas por entrega sem prova da mesma sessão: a que não resolveu
/// não vira laço de processos mortos.
pub(super) const HEAL_BACKOFF:Duration=Duration::from_secs(15*60);
#[derive(Clone,Copy,PartialEq,Eq)]
enum Reopen {Bypass,Heal}

/// Espera até 3 s pela trava; outro erro (pasta sem permissão, disco cheio) responde na hora.
async fn wait_lease(path:&std::path::Path) -> Result<Arc<super::queue::Lease>,RuntimeError> {
    let path = path.to_owned();
    match tokio::task::spawn_blocking(move ||acquire_lease_within(&path,Duration::from_secs(3))).await.map_err(|_|failure("queue_job"))? {
        Ok(lease)=>Ok(lease),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock=>Err(RuntimeError::new("runtime_lease","trava da sessão presa por outro dono há 3 s")),
        Err(error)=>Err(RuntimeError::new("runtime_lease",&format!("trava inacessível: {:?}",error.kind()))),
    }
}

/// Abre a fila sob a trava e roda `Recover`: entrada que estava em despacho quando o dono anterior
/// parou vira incerta antes de o ator olhar para ela.
async fn open_store(state_path:&std::path::Path,projection_dir:&std::path::Path,key:&str,generation:u64,name:&str,
    lease:Arc<super::queue::Lease>) -> Result<Store,RuntimeError> {
    let (state_path,projection_dir) = (state_path.to_owned(),projection_dir.to_owned());
    let initial = QueueState::new(key,generation,name,Vec::new());
    static OPENS:AtomicU64 = AtomicU64::new(0);
    let epoch_s = SystemTime::now().duration_since(UNIX_EPOCH).map(|d|d.as_secs_f64()).unwrap_or(0.0);
    let call_id = format!("open-recover:{}:{}:{}",std::process::id(),epoch_s,OPENS.fetch_add(1,std::sync::atomic::Ordering::Relaxed));
    tokio::task::spawn_blocking(move || {
        let _lease = lease;
        let mut store = open_observed_store(&state_path,&projection_dir,initial)?;
        if store.state().generation != generation { return Ok(Err(failure("runtime_generation"))); }
        store.exec(generation,&call_id,ClockSample { monotonic_s:0.0,epoch_s },Action::Recover)?;
        store.ensure_projection()?;
        Ok(Ok(store))
    }).await
        .map_err(|_|failure("queue_job"))?.map_err(|error:std::io::Error|{
            // A frase da recusa da fila é fixa e diz por que a abertura falhou; o resto só pelo tipo.
            let reason = super::queue::refusal(&error).map_or_else(||format!("{:?}",error.kind()),str::to_owned);
            RuntimeError::new("queue_io",&format!("fila recusou: {reason}"))
        })?
}

/// Negação do `_rust_failed` do Python (erro vazio não é erro), exceto `terminal_facts`, que aqui é doente.
fn healthy(terminal:bool,view:&Value)->bool {
    let failed = match &view["error"] {Value::Null=>false,Value::String(code)=>!code.is_empty(),_=>true};
    if terminal { !failed || view["error"]=="receipt_scan" } else { !failed && view["view"]["alive"] != false }
}

fn failure(code:&str) -> RuntimeError { RuntimeError::new(code,"runtime indisponível para esta chave ou geração") }

/// O vínculo da entrada, ou a conferência que o recusou (causa de `events::HEALTH`).
fn checked_binding(key:&str,entry:&Entry)->Result<crate::interactions::InteractionBinding,&'static str> {
    if let EntryHandle::Terminal {target,..}=&entry.handle {
        if target.key!=key || target.generation!=entry.generation || target.binding.generation!=entry.generation || target.binding.name!=entry.name {return Err("unbound_terminal_stale");}
        if target.binding.conversation.is_empty() {return Err("unbound_conversation_empty");}
        return Ok(crate::terminal_facts::LocalTerminalFacts::binding(target));
    }
    let live=entry.live.borrow().clone().ok_or("unbound_live_missing")?;
    if live.error.is_some() {return Err("unbound_live_error");}
    let binding=live.binding.clone().ok_or("unbound_binding_missing")?;
    if binding.key!=key {return Err("unbound_binding_key");}
    if binding.generation!=entry.generation {return Err("unbound_binding_generation");}
    if binding.conversation.is_empty() {return Err("unbound_conversation_empty");}
    Ok(binding)
}

/// Encerrar recusado porque a vida guardada não se comprova; ocupação e transferência não estão aqui.
/// Código interno da religação automática que achou a sessão fechada pelo nome; nunca sai do Rust.
const SESSION_CLOSED:&str="lifecycle_session_closed";
const LIFE_UNPROVEN:[&str;6]=["lifecycle_binding","lifecycle_binding_unavailable","lifecycle_process_birth_missing","lifecycle_process_changed","lifecycle_process_read","lifecycle_target_unavailable"];

/// `list-sessions` (`nome\tcriação`) ainda tem a sessão `name` desta vida. Outra criação no mesmo nome é
/// outra vida; criação ilegível não prova que é outra.
fn session_of_life(list:&str,name:&str,created:u64) -> bool {
    list.lines().filter_map(|line|line.split_once('\t')).filter(|(session,_)|*session==name)
        .any(|(_,born)|born.trim().parse::<u64>().map_or(true,|born|born==created))
}

/// Fila com mensagem ainda não entregue. Ilegível conta como pendente: abrir é o que mostra a recusa dela.
pub(super) fn pending(state_path:&std::path::Path) -> bool {
    super::queue::has_pending_rows(state_path).unwrap_or(true)
}

/// O cano gravado é desta vida (ou já saiu): só esse o Rust pode matar.
fn cano_is_ours(procs:&dyn crate::list::procs::ProcessView,target:&RuntimeTarget,born:f64,key:&str) -> Result<bool,RuntimeError> {
    super::lifecycle::process_absent(procs,i64::from(target.binding.pid),born).map(|absent|absent
        || crate::terminal_facts::agent_birth(target.binding.pid).is_some_and(|now|crate::terminal_facts::same_birth(now,born))
            && process::liveness(target.binding.pid,key)==process::Liveness::Ours)
}

/// `_OCIOSA_S` do Python: acima da janela de 1 h do cache do prompt, religar não custa cota a mais.
const PARK_AFTER:Duration = Duration::from_secs(65 * 60);
const PARK_ROUND:Duration = Duration::from_secs(60);
/// Depois de quando o próprio Claude compactaria e antes de o cache de 1 h vencer, contado da última chamada à API.
const IDLE_COMPACT_AFTER:Duration = Duration::from_secs(56 * 60);
const IDLE_COMPACT_BEFORE:Duration = Duration::from_secs(59 * 60);
/// Compactada parada, a sessão não tem mais por que esperar a hora inteira para estacionar.
const PARK_AFTER_IDLE_COMPACT:Duration = Duration::from_secs(60);

/// Resultado da recarga de plugins ao vivo no Claude sem terminal (`control_request: reload_plugins`).
pub enum LivePluginReload {
    /// Plugins recarregados no processo vivo sem relançamento.
    Reloaded(Value),
    /// Sessão ocupada (turno/interação em curso): não faz fallback destrutivo.
    Busy(RuntimeError),
    /// Sem suporte na CLI, erro de transporte ou sessão fora de Claude sem terminal: seguir fallback.
    Fallback,
}

/// A conta e a pasta do Claude sem terminal que vai subir, como o sidecar as grava.
/// Aqui não há resposta que leve os avisos à tela, como na reabertura: ficam no log.
async fn reconcile_sidecar_account(policy:&PolicyClient,metadata:&Value,cwd:&std::path::Path) -> Result<(),RuntimeError> {
    let warnings=super::claude_reopen::reconcile_account(&policy.codex_environment(),metadata["config_dir"].as_str(),&cwd.to_string_lossy()).await?;
    for warning in warnings {tracing::warn!(code="account_reconcile_warning",%warning,"conta: a reconciliação antes de subir deixou aviso");}
    Ok(())
}

/// Receita de subida do Claude sem terminal já validada em `claude_reopen::prepare_start`, para
/// `launch_if_needed_with_prepared` reaproveitar sem repetir `reconcile_account` nem `claude_launch::prepare`.
pub(super) struct PreparedClaudeLaunch {
    pub(super) launch: super::claude_launch::Launch,
    pub(super) stamp: Option<String>,
    pub(super) cwd: std::path::PathBuf,
    pub(super) reconciled: bool,
}

/// Preparo já feito antes da subida do Claude sem terminal:
/// - `Prepared`: receita completa vinda do `claude_reopen::prepare_start` (pula `reconcile_account` e `claude_launch::prepare`).
/// - `Reconciled`: a abertura (`session_open::prepare_account`) acabou de reconciliar esta conta nesta pasta
///   para esta mesma chave; pula só o `reconcile_sidecar_account` duplicado, mantendo `claude_launch::prepare`.
pub(super) enum ClaudeLaunchPrep {
    Prepared(PreparedClaudeLaunch),
    Reconciled { key: String, cwd: std::path::PathBuf, config_dir: Option<String> },
}

/// Regra 1 do módulo de processo: cano gravado `Ours` conecta (mesmo sem `versao`); morto, de outro
/// programa (pid reaproveitado) ou ausente, sobe outro com o ambiente calculado agora (nunca
/// guardado): o Codex por `codex_launch`, o Claude pelo spec da sessão (`claude_launch`).
pub(super) async fn launch_if_needed(policy:&PolicyClient,target:&mut RuntimeTarget,sidecar_dir:&std::path::Path) -> Result<Option<(process::Cano, cano::CanoConnection)>,RuntimeError> {
    launch_if_needed_with_prep(policy,target,sidecar_dir,None).await
}

#[cfg(test)]
async fn launch_if_needed_with_prepared(policy:&PolicyClient,target:&mut RuntimeTarget,sidecar_dir:&std::path::Path,prepared:Option<PreparedClaudeLaunch>) -> Result<Option<(process::Cano, cano::CanoConnection)>,RuntimeError> {
    launch_if_needed_with_prep(policy,target,sidecar_dir,prepared.map(ClaudeLaunchPrep::Prepared)).await
}

async fn launch_if_needed_with_prep(policy:&PolicyClient,target:&mut RuntimeTarget,sidecar_dir:&std::path::Path,prep:Option<ClaudeLaunchPrep>) -> Result<Option<(process::Cano, cano::CanoConnection)>,RuntimeError> {
    let recorded = target.binding.pid;
    let (key,probe,home) = (target.key.clone(),target.metadata.clone(),policy.codex_environment().home);
    let (state,cwd) = tokio::task::spawn_blocking(move||((recorded != 0).then(||process::liveness(recorded,&key)),super::launch_cwd::resolve(&home,&probe)))
        .await.map_err(|_|failure("launch_job"))?;
    if state == Some(process::Liveness::Ours) {
        // Processo de antes de reiniciar o servidor: o ator manda a pasta em uso, não a da worktree apagada.
        if let Ok(cwd) = &cwd { use_cwd(target,cwd); }
        return Ok(None);
    }
    let cwd = cwd?;
    use_cwd(target,&cwd);
    let (reusable, already_reconciled) = match prep {
        // Só reaproveita a receita preparada quando a conta já foi reconciliada para este mesmo `cwd`:
        // se ainda precisar reconciliar (ex.: `restore_claude` ou worktree apagada redirecionada para
        // `origin`), reconcilia e recalcula `prepare` + `config_marca` depois.
        Some(ClaudeLaunchPrep::Prepared(p)) if target.provider == "claude" && p.reconciled && p.cwd == cwd => (Some(p), true),
        Some(ClaudeLaunchPrep::Reconciled { key: rec_key, cwd: rec_cwd, config_dir })
            if target.provider == "claude"
                && target.key == rec_key
                && cwd == rec_cwd
                && target.metadata["config_dir"].as_str().filter(|d| !d.is_empty()) == config_dir.as_deref().filter(|d| !d.is_empty()) =>
            (None, true),
        _ => (None, false),
    };
    if target.provider == "claude" && !already_reconciled {
        reconcile_sidecar_account(policy,&target.metadata,&cwd).await?;
    }
    let (program,env,stamp) = if let Some(prepared) = reusable {
        (prepared.launch.program, prepared.launch.env, prepared.stamp)
    } else {
        let (base,dir,mut meta) = (policy.codex_environment(),sidecar_dir.to_owned(),target.metadata.clone());
        if let Value::Object(fields) = &mut meta { fields.insert("name".into(),json!(target.name)); fields.insert("key".into(),json!(target.key)); }
        let (claude,bridge,name,runtime) = (target.provider == "claude",policy.plugin_bridge(),target.name.clone(),tokio::runtime::Handle::current());
        let agy = target.provider == "antigravity";
        tokio::task::spawn_blocking(move||if claude {
            let launch = super::claude_launch::prepare(&base,bridge.as_ref(),&meta,&name,runtime)?;
            Ok((launch.program,launch.env,claude_config_stamp(meta["config_dir"].as_str().filter(|d|!d.is_empty()))))
        } else if agy {
            super::antigravity_launch::launch_env(&base,&meta).map(|launch|(launch.program,launch.env,None))
        } else {
            super::codex_launch::launch_env(&base,&dir,&meta).map(|launch|(launch.program,launch.env,None))
        }).await.map_err(|_|failure("launch_job"))??
    };
    if target.provider == "codex" {
        policy.prepare_codex(env.get("CODEX_HOME").ok_or_else(||failure("codex_account_invalid"))?).await?;
    }
    // Também no comando reaproveitado (reabertura); no Codex, depois de preparar a conta, que o envelope liga por atalho.
    let program = {
        let (provider,meta,base,env) = (target.provider.clone(),target.metadata.clone(),policy.codex_environment(),env.clone());
        tokio::task::spawn_blocking(move||super::bench_isolation::wrap(&provider,&meta,&base.home,&base.claude_base.join("projects"),&env,program))
            .await.map_err(|_|failure("launch_job"))??
    };
    let spec = process::LaunchSpec { provider:process::Provider::from_str(&target.provider).ok_or_else(||failure("runtime_provider"))?,
        key:target.key.clone(),cwd,program,env:env.into_iter().collect(),sidecar_dir:sidecar_dir.to_owned() };
    let (cano, connection) = match spawn_unregistered_connected(&spec,stamp).await {
        Ok(started)=>started,
        Err(error)=>{
            // O gravado já não serve (morto ou de outro programa): o arquivo da sessão para de apontá-lo.
            if recorded != 0 && matches!(error,process::ProcessError::NotListening) { clear_cano(target,sidecar_dir,recorded).await; }
            let detail = match &error { process::ProcessError::Spawn(detail)=>detail.as_str(),_=>"o processo da sessão não subiu" };
            return Err(RuntimeError::new(error.code(),detail));
        }
    };
    let value = serde_json::to_value(&cano).map_err(|_|failure("cano_json"))?;
    if let Err(error) = cano_recorded(launch_sidecar(target,sidecar_dir,"session.patch_meta",json!({"cano":value})).await) {
        drop(connection);
        // Sem o arquivo da sessão apontando para ele, o processo ficaria sem dono.
        if let Err(stop) = process::kill(&cano,&target.key,sidecar_dir).await {
            tracing::warn!(key=%target.key,code=stop.code(),"cano não gravado não foi encerrado");
        }
        return Err(error);
    }
    target.binding = CanoBinding { pid:cano.pid,escuta:cano.escuta.clone(),token:cano.token.clone(),versao:cano.versao };
    target.metadata["cano"] = value;
    Ok(Some((cano, connection)))
}
/// O Codex e o Antigravity mandam a pasta nos pedidos ao agente, e a conta extra liga a memória pela
/// pasta: com a worktree apagada, vale a de origem em que o processo roda.
fn use_cwd(target:&mut RuntimeTarget,cwd:&std::path::Path) {
    let cwd = cwd.to_string_lossy();
    if target.metadata["cwd"] != &*cwd { target.metadata["cwd"] = json!(cwd); }
}
/// Marca da configuração que o `claude -p` leu ao nascer: o botão Recarregar e a adoção da reserva
/// pré-aquecida comparam com ela. Bloqueante.
pub(crate) fn claude_config_stamp(config_dir:Option<&str>) -> Option<String> {
    super::local_policy::config_stamp(config_dir)
        .inspect_err(|error|tracing::warn!(code=%error.code,"configuração da conta ilegível; sem marca de recarga")).ok()
}
/// Sobe o cano com o comando já montado, sem sessão registrada nem sidecar gravado: a subida da sessão
/// (`launch_if_needed`) e a reserva pré-aquecida. A marca vai no `cano` como `config_marca`.
pub(crate) async fn spawn_unregistered(spec:&process::LaunchSpec,stamp:Option<String>) -> Result<process::Cano,process::ProcessError> {
    spawn_unregistered_connected(spec,stamp).await.map(|(cano,_)|cano)
}

async fn spawn_unregistered_connected(spec:&process::LaunchSpec,stamp:Option<String>) -> Result<(process::Cano, cano::CanoConnection),process::ProcessError> {
    let (mut cano, connection) = process::spawn_with_connection(spec).await?;
    if let Some(stamp) = stamp { cano.extra.insert("config_marca".into(),json!(stamp)); }
    Ok((cano, connection))
}
/// A gravação do cano só vale confirmada: recusada como velha (`stale`), o processo novo ficaria sem o
/// arquivo da sessão apontar para ele.
fn cano_recorded(result:Result<Value,RuntimeError>) -> Result<(),RuntimeError> {
    if result?["updated"] == true { Ok(()) }
    else { Err(RuntimeError::new("session_patch_stale","o arquivo da sessão não aceitou o processo novo")) }
}
/// Arquivo da sessão na subida e na religação, gravado aqui (a vida é a chave, a vista vem do arquivo da
/// fila, como o Python lia).
pub(super) async fn launch_sidecar(target:&RuntimeTarget,sidecar_dir:&std::path::Path,kind:&str,payload:Value) -> Result<Value,RuntimeError> {
    let (dir,provider,name,key,state_path,kind) = (sidecar_dir.to_owned(),target.provider.clone(),target.name.clone(),target.key.clone(),target.state_path.clone(),kind.to_owned());
    tokio::task::spawn_blocking(move || {
        let saved = if kind == "session.clear_cano" { Value::Null } else { saved_view(&state_path)? };
        sidecar_service(&provider,&dir,&name,&key,&kind,&payload,&saved)
    }).await.map_err(|_|failure("sidecar_job"))?
}
/// `session.patch_meta`/`session.clear_cano` de uma sessão sem terminal, gravados no sidecar do provedor.
/// Bloqueante: chamar fora do runtime.
pub(super) fn sidecar_service(provider:&str,dir:&std::path::Path,name:&str,key:&str,kind:&str,payload:&Value,view:&Value) -> Result<Value,RuntimeError> {
    if provider == "antigravity" {
        return if kind == "session.clear_cano" { super::antigravity_sidecar::clear_cano(dir,name,key,payload) }
            else { super::antigravity_sidecar::patch(dir,name,key,payload,view) };
    }
    // Sem processo próprio não há cano a limpar: o motor nunca pede `session.clear_cano`.
    if provider == "opencode" { return super::opencode_sidecar::patch(dir,name,key,payload,view); }
    match (provider == "claude",kind == "session.clear_cano") {
        (true,true)=>super::claude_sidecar::clear_cano(dir,name,key,payload),
        (true,false)=>super::claude_sidecar::patch(dir,name,key,payload,view,crate::claude_customizations::saved::remember),
        (false,true)=>super::codex_sidecar::clear_cano(dir,name,key,payload),
        (false,false)=>super::codex_sidecar::patch_headless(dir,name,key,payload,view),
    }
}
/// `runtime_state.view` do estado da fila, lido como o `session.patch_meta` do Python lia.
fn saved_view(state_path:&std::path::Path) -> Result<Value,RuntimeError> {
    match super::queue::load_state_sqlite(state_path) {
        Ok(Some(state)) => return Ok(match &state.runtime_state["view"] { Value::Null=>json!({}), view=>view.clone() }),
        Err(_) => return Err(failure("queue_state_read")),
        Ok(None) => {}
    }
    let state:Value = super::queue::read_replaced(state_path).ok().and_then(|raw|serde_json::from_slice(&raw).ok()).ok_or_else(||failure("queue_state_read"))?;
    Ok(match &state["runtime_state"]["view"] { Value::Null=>json!({}), view=>view.clone() })
}
async fn clear_cano(target:&RuntimeTarget,sidecar_dir:&std::path::Path,pid:u32) {
    if let Err(error) = launch_sidecar(target,sidecar_dir,"session.clear_cano",json!({"pid":pid})).await {
        tracing::warn!(key=%target.key,code=%error.code,"cano não saiu do arquivo da sessão");
    }
}
/// O cano subido agora e que não deu conexão: morre e sai do arquivo da sessão.
pub(super) async fn discard(target:&RuntimeTarget,cano:&process::Cano,sidecar_dir:&std::path::Path) {
    if let Err(stop) = process::kill(cano,&target.key,sidecar_dir).await {
        tracing::warn!(key=%target.key,code=stop.code(),"cano sem conexão não foi encerrado");
        return;
    }
    clear_cano(target,sidecar_dir,cano.pid).await;
}

/// Prazo da devolução da janela esticada ao abrir a sessão com terminal (`unstretch`).
const UNSTRETCH_MAX:Duration = Duration::from_secs(2);

/// Interface dos mods da sessão com terminal (fase 3): o Rust é o dono do terminal aqui, então é dono do
/// clique e da faixa dela. Liga a sessão ao `Mods` na vida `life` com um elo novo; o processo é a chave
/// durável mais o pane e a criação dele, que o renomear mantém.
async fn attach_terminal_mods(mods:&crate::mods::state::Mods,target:&super::terminal::TerminalTarget,
    handle:&super::terminal::TerminalHandle,life:u64) {
    // Antes de ligar: nenhum pedido de app pode estar esticando a janela enquanto ela é lida.
    crate::mods::click::unstretch(handle,std::time::Instant::now()+UNSTRETCH_MAX).await;
    let link = crate::mods::terminal::TerminalLink::anchored(target.name.clone(),life,Arc::new(handle.clone()),mods.clone(),
        crate::mods::click::Limits::default(),handle.anchor());
    let process = format!("{}:{}:{}",target.key,target.binding.pane,target.binding.created);
    mods.attach_terminal_keyed(&target.name,&process,target.plugin_key.as_deref(),life,link.clone());
    // O vigia sobe depois de ligar: o `attach_terminal` para o vigia do elo que estava no nome, e se fosse
    // este mesmo elo o derrubaria. No psmux não há vigia (o `watch_notices` recusa no Windows): lá o mínimo
    // volta na operação seguinte, no `prepare` do clique. O mínimo vale já na abertura: a janela pode ter
    // ficado pequena com um terminal que se desligou.
    if !target.binding.windows { link.watch(&target.binding.mux_argv); }
    tokio::spawn(async move { link.floor().await; });
}

/// Adquire uma conexão multiplexada no pool compartilhado da conta Codex, grava `cano` no sidecar
/// quando muda e atualiza `target.binding`/`target.metadata`.
pub(super) async fn acquire_codex_pool(
    policy: &PolicyClient,
    codex_pool: &super::codex_pool::CodexSharedPool,
    target: &mut RuntimeTarget,
    sidecar_dir: &std::path::Path,
    known_threads: &std::collections::HashSet<String>,
    force_reload: bool,
    allow_surviving: bool,
) -> Result<super::codex_pool::AcquireOutcome, RuntimeError> {
    let (base, dir, mut meta) = (policy.codex_environment(), sidecar_dir.to_owned(), target.metadata.clone());
    let home = base.home.clone();
    if let Value::Object(fields) = &mut meta {
        fields.insert("name".into(), json!(target.name));
        fields.insert("key".into(), json!(target.key));
    }
    let (cwd, pool_key, launch) = tokio::task::spawn_blocking(move || {
        let cwd = super::launch_cwd::resolve(&home, &meta)?;
        let (pool_key, launch) = super::codex_launch::pool_launch_env(&base, &dir, &meta)?;
        Ok::<_, RuntimeError>((cwd, pool_key, launch))
    })
    .await
    .map_err(|_| failure("launch_job"))??;
    use_cwd(target, &cwd);
    policy
        .prepare_codex(launch.env.get("CODEX_HOME").ok_or_else(|| failure("codex_account_invalid"))?)
        .await?;
    let released = codex_pool.release_stale(&target.metadata["cano"], &pool_key, sidecar_dir, known_threads).await?;
    if force_reload && !released && !known_threads.is_empty() {
        codex_pool.unsubscribe_threads(&pool_key, known_threads).await?;
    }
    let recorded_pid = (allow_surviving && target.binding.pid != 0).then_some(target.binding.pid);
    let recorded_pool = allow_surviving
        .then(|| super::codex_pool::shared_pool_key(&target.metadata["cano"]).map(str::to_owned))
        .flatten();
    let outcome = codex_pool
        .acquire(pool_key, launch, sidecar_dir, known_threads, recorded_pid, recorded_pool.as_deref())
        .await?;
    let cano_value = serde_json::to_value(&outcome.cano).map_err(|_| failure("cano_json"))?;
    let needs_patch = target.binding.pid != outcome.cano.pid
        || target.binding.escuta != outcome.cano.escuta
        || !super::codex_pool::is_shared_cano(&target.metadata["cano"]);
    if needs_patch
        && let Err(error) = cano_recorded(launch_sidecar(target, sidecar_dir, "session.patch_meta", json!({"cano": cano_value})).await)
    {
        drop(outcome.connection);
        return Err(error);
    }
    target.binding = CanoBinding {
        pid: outcome.cano.pid,
        escuta: outcome.cano.escuta.clone(),
        token: outcome.cano.token.clone(),
        versao: outcome.cano.versao,
    };
    target.metadata["cano"] = cano_value;
    Ok(outcome)
}

/// Coalesce a reconexão de uma sessão Codex ao mesmo `hangar-cano` compartilhado após queda de socket.
pub(super) async fn reconnect_codex_pool(
    policy: &PolicyClient,
    codex_pool: &super::codex_pool::CodexSharedPool,
    target: RuntimeTarget,
    sidecar_dir: std::path::PathBuf,
    known_threads: std::collections::HashSet<String>,
    birth: Option<f64>,
) -> super::cano_reconnect::Attempt {
    // Prioriza a identidade persistida do pool (memória ou registro em disco) para não divergir se `runtime-config.json` mudar.
    let persisted_key = if let Some(ck) = super::codex_pool::shared_pool_key(&target.metadata["cano"]).map(str::to_owned) {
        if let Some(key) = codex_pool.pool_key_for_cano_key(&ck) {
            Some(key)
        } else {
            let dir = sidecar_dir.clone();
            tokio::task::spawn_blocking(move || super::codex_pool::load_record(&dir, &ck).map(|r| r.key))
                .await
                .ok()
                .flatten()
        }
    } else {
        None
    };
    let pool_key = if let Some(key) = persisted_key {
        key
    } else {
        let (base, dir, mut meta) = (policy.codex_environment(), sidecar_dir.clone(), target.metadata.clone());
        if let Value::Object(fields) = &mut meta {
            fields.insert("name".into(), json!(target.name));
            fields.insert("key".into(), json!(target.key));
        }
        match tokio::task::spawn_blocking(move || super::codex_launch::pool_launch_env(&base, &dir, &meta)).await {
            Ok(Ok((pool_key, _))) => pool_key,
            Ok(Err(error)) => return super::cano_reconnect::Attempt::Stopped(error),
            Err(_) => return super::cano_reconnect::Attempt::Retry(failure("launch_job")),
        }
    };
    codex_pool
        .reconnect_slot(pool_key, target.binding, birth, sidecar_dir, known_threads)
        .await
}

impl RuntimeRegistry {
    pub fn new(instance:String) -> Self {
        let preparation = Some(crate::accounts::bridge::AccountsBridge::new(instance.clone()));
        Self { startup: Default::default(), other:std::sync::OnceLock::new(), diag:crate::diag::DiagClient::new(),reopening:Default::default(),terminal_problems:Default::default(),terminal_status:Default::default(),heal_attempts:Default::default(),opencode:std::sync::OnceLock::new(),interactions:None,entries:Arc::new(Mutex::new(BTreeMap::new())),terminal_states:None,terms:None,agent_prep:None,terminal_pool:None,events:broadcast::channel(1024).0,
            policy:PolicyClient::new().with_preparation(preparation),instance,lifecycle:Mutex::new(BTreeMap::new()),revisions:Mutex::new(BTreeMap::new()),mods:None,plugin:None,ingress:Default::default(),
            respawn_base:Duration::from_secs(5),reconnect_waits:Default::default(),permissions:None,processes:Arc::new(crate::list::procs::SystemProcs::default()),live:Default::default(),codex_owned:Default::default(),hubs:std::sync::OnceLock::new(),self_ref:std::sync::OnceLock::new(),
            watcher:std::sync::OnceLock::new(),watcher_pending:tokio::sync::watch::channel(false).0,codex_wake:Arc::new(tokio::sync::Notify::new()),native:Default::default(),limits:std::sync::OnceLock::new(),auth_refusals:std::sync::OnceLock::new(),stops:std::sync::OnceLock::new(),limit_holds:Default::default(),handoffs:Default::default(),waking:Default::default(),rewake:Default::default(),start_screens:Default::default(),codex_pool:Arc::new(super::codex_pool::CodexSharedPool::new()) }
    }
    /// Encerra imediatamente slots aquecidos sem sessões ativas do pool compartilhado de uma conta Codex.
    pub async fn drain_codex_pool(&self, account_home: &std::path::Path) {
        let dir = super::codex_sidecar::dir(&self.policy.codex_environment().home);
        self.codex_pool.drain_account(account_home, Some(&dir)).await;
    }
    /// Descarrega as threads persistidas de um sidecar Codex compartilhado (sem ator vivo) sem encerrar o pool.
    pub(super) async fn unsubscribe_shared_codex_meta(&self, meta: &Value) -> Result<(), RuntimeError> {
        let threads = super::codex_pool::known_threads_from_meta(meta);
        if threads.is_empty() {
            return Ok(());
        }
        let dir = super::codex_sidecar::dir(&self.policy.codex_environment().home);
        self.codex_pool.unsubscribe_surviving_shared(&meta["cano"], &dir, &threads).await
    }
    /// Prova de vida para o watchdog do systemd: o mapa das entradas não está preso por ninguém.
    pub async fn responsive(&self) {
        drop(self.entries.lock().await);
    }
    pub fn with_diagnostics(mut self, diag: crate::diag::DiagClient) -> Self {
        self.diag = diag.clone();
        self.policy = self.policy.with_diagnostics(diag);
        self
    }
    /// Escrita para sessão doente, ou a conversa aberta: a sessão em erro é reaberta aqui, em segundo plano
    /// e uma por vez; a saudável só refaz a projeção da fila. Responde na hora; quem escreveu recebe o 503
    /// e tenta de novo. Falha vai ao diário.
    /// Liga a troca de conta no limite; sem ela o aviso de limite só fica no estado da sessão.
    pub fn set_limit_sink(&self,sink:tokio::sync::mpsc::UnboundedSender<LimitHit>) { let _ = self.limits.set(sink); }
    pub fn set_auth_sink(&self,sink:tokio::sync::mpsc::UnboundedSender<AuthHit>) { let _ = self.auth_refusals.set(sink); }
    /// Liga a continuação depois da parada passageira; sem ela o fim de turno só fica no estado da sessão.
    pub fn set_stop_sink(&self,sink:tokio::sync::mpsc::UnboundedSender<hangar_auto_continue::StopHit>) { let _ = self.stops.set(sink); }
    /// Todo fim de turno passa aqui; só a parada passageira perdida vai ao diário, o fim normal é a maioria.
    pub fn turn_stopped(&self,hit:hangar_auto_continue::StopHit) {
        let transient = hit.kind.is_transient();
        let name = hit.name.clone();
        let code = match self.stops.get() {
            None => "stop_sink_absent",
            Some(sink) => match sink.send(hit) { Ok(()) => return, Err(_) => "stop_sink_closed" },
        };
        if transient && crate::warn_limit::allow(Some(name.as_str()),code) {
            tracing::warn!(session=%name,code,"parada passageira sem a agenda de continuar; o turno fica parado");
            self.diag.report("runtime.stop_sink_closed",&name,code,"a agenda de continuar sozinho não recebeu a parada passageira");
        }
    }
    /// A fila do Claude para já, no mesmo passo do aviso: o que estiver nela iria para a conta esgotada.
    /// `true`: o vigia recebeu. Sem vigia vai ao diário.
    pub fn usage_limit(&self,hit:LimitHit) -> bool {
        let Some(sink) = self.limits.get() else {
            tracing::warn!(session=%hit.name,"aviso de limite sem o vigia da troca de conta");
            self.diag.report("runtime.limit_sink_closed",&hit.name,"limit_sink_absent","o vigia da troca de conta não existe; o aviso de limite se perdeu");
            return false;
        };
        let name = hit.name.clone();
        if matches!(hit.provider.as_str(), "claude" | "antigravity" | "codex" | "kimi") {
            self.limit_holds.lock().unwrap_or_else(|e|e.into_inner()).insert(name.clone());
        }
        // Segurada antes de enviar (a troca pode soltar antes de esta linha voltar); sem o vigia, ninguém soltaria.
        if sink.send(hit).is_err() {
            self.limit_holds.lock().unwrap_or_else(|e|e.into_inner()).remove(&name);
            tracing::warn!(session=%name,"aviso de limite sem o vigia da troca de conta; a fila segue entregando");
            self.diag.report("runtime.limit_sink_closed",&name,"limit_sink_closed","o vigia da troca de conta não recebeu o aviso de limite");
            return false;
        }
        true
    }
    pub fn limit_held(&self,name:&str) -> bool { self.limit_holds.lock().unwrap_or_else(|e|e.into_inner()).contains(name) }
    #[cfg(test)]
    pub(crate) fn hold_limit_for_test(&self, name: &str) {
        self.limit_holds.lock().unwrap_or_else(|e| e.into_inner()).insert(name.to_owned());
    }
    /// A fila parada para ir com a conversa a outro destino: troca de conta no limite ou troca de agente.
    pub fn queue_held(&self,name:&str) -> bool { self.limit_held(name) || self.handoff_held(name) }
    /// A fila segurada por uma troca de agente que ainda vale (nem cancelada nem falha).
    pub fn handoff_held(&self,name:&str) -> bool { self.handoffs.lock().unwrap_or_else(|e|e.into_inner()).get(name).is_some_and(|p|!p.cancelled) }
    /// Registra a troca de agente à espera; devolve a geração dela. Pedido novo no mesmo nome substitui o que
    /// ainda espera; a troca que já transfere segue, e o pedido novo recebe `None`.
    pub fn hold_handoff(&self,name:&str,view:hangar_api::session::Handoff) -> Option<u64> {
        static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);
        let generation = self.ingress.unless_provider_switch(name, || {
            let mut all=self.handoffs.lock().unwrap_or_else(|e|e.into_inner());
            if all.get(name).is_some_and(|p|p.view.state==HandoffState::Running) { return None; }
            let generation=NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
            all.insert(name.to_owned(),PendingHandoff { generation,view,cancelled:false });
            Some(generation)
        })?;
        // ponytail: a troca vive só na memória; servidor reiniciado no meio a perde, e o diário e o log mostram o
        // início sem o "encerrada". Gravar em disco se isso acontecer de fato.
        tracing::info!(session=%name,generation,"troca de agente à espera do turno");
        self.diag.report("runtime.handoff_waiting",name,"handoff_waiting","troca de agente à espera do turno; vive só na memória do servidor");
        Some(generation)
    }
    /// O estado da troca, se ainda é a da geração `generation`.
    pub fn handoff_mark(&self,name:&str,generation:u64,state:HandoffState,code:Option<&str>) -> bool {
        let mut all=self.handoffs.lock().unwrap_or_else(|e|e.into_inner());
        let Some(pending)=all.get_mut(name).filter(|p|p.generation==generation) else { return false };
        // Cancelada não volta a andar: o DELETE já respondeu que a troca não acontece.
        if pending.cancelled && state!=HandoffState::Failed { return false; }
        pending.view.state=state;
        pending.view.code=code.map(str::to_owned);
        // Falha devolve a fila na hora; a linha ainda mostra o motivo.
        if state==HandoffState::Failed { pending.cancelled=true; }
        true
    }
    /// Cancelada ou substituída, a espera desta geração para.
    pub fn handoff_live(&self,name:&str,generation:u64) -> bool {
        self.handoffs.lock().unwrap_or_else(|e|e.into_inner()).get(name).is_some_and(|p|p.generation==generation && !p.cancelled)
    }
    /// Pede o cancelamento; só a troca que ainda espera aceita. `false`: nada a cancelar ou já trocando.
    pub fn cancel_handoff(&self,name:&str) -> bool {
        let mut all=self.handoffs.lock().unwrap_or_else(|e|e.into_inner());
        let Some(pending)=all.get_mut(name).filter(|p|p.view.state==HandoffState::Waiting) else { return false };
        pending.cancelled=true;
        true
    }
    /// Fim da troca desta geração: a entrada sai e, com `drain`, a fila volta a entregar a quem ficou com a sessão.
    pub fn release_handoff(&self,name:&str,generation:u64,drain:bool) {
        {
            let mut all=self.handoffs.lock().unwrap_or_else(|e|e.into_inner());
            if all.get(name).is_none_or(|p|p.generation!=generation) { return; }
            all.remove(name);
        }
        tracing::info!(session=%name,generation,"troca de agente encerrada");
        if drain { self.drain_later(name,"fila solta depois da troca de agente não drenou agora"); }
    }
    /// A troca falhou: a linha mostra o motivo até sair, e a fila já volta a entregar ao Claude.
    pub fn fail_handoff(&self,name:&str,generation:u64,code:&str) {
        if self.handoff_mark(name,generation,HandoffState::Failed,Some(code)) { self.drain_later(name,"fila solta depois da troca falha não drenou agora"); }
    }
    /// As trocas que a lista mostra, por nome; quase sempre vazio.
    pub fn handoff_views(&self) -> BTreeMap<String,hangar_api::session::Handoff> {
        self.handoffs.lock().unwrap_or_else(|e|e.into_inner()).iter().map(|(name,p)|(name.clone(),p.view.clone())).collect()
    }
    /// A drenagem corre à parte: ela só responde quando a entrega termina, e quem solta a fila não espera o turno.
    fn drain_later(&self,name:&str,why:&'static str) {
        let Some(registry) = self.self_ref.get().and_then(std::sync::Weak::upgrade) else { return };
        let name = name.to_owned();
        tokio::spawn(async move {
            if let Err(error) = registry.drain(&name).await { tracing::warn!(session=%name,code=%error.code,"{why}"); }
        });
    }
    /// A troca que a lista mostra, por nome.
    pub fn handoff_view(&self,name:&str) -> Option<hangar_api::session::Handoff> {
        self.handoffs.lock().unwrap_or_else(|e|e.into_inner()).get(name).map(|p|p.view.clone())
    }
    /// A geração da linha que a mudança de máquina `move_id` segura nesta sessão.
    pub fn move_hold(&self,name:&str,move_id:&str) -> Option<u64> {
        self.handoffs.lock().unwrap_or_else(|e|e.into_inner()).get(name).filter(|p|p.view.move_id.as_deref()==Some(move_id)).map(|p|p.generation)
    }
    /// A vista inteira da linha desta geração: a mudança de máquina a reescreve a cada fase.
    pub fn handoff_update(&self,name:&str,generation:u64,view:hangar_api::session::Handoff) -> bool {
        let mut all=self.handoffs.lock().unwrap_or_else(|e|e.into_inner());
        let Some(pending)=all.get_mut(name).filter(|p|p.generation==generation) else { return false };
        pending.view=view;
        true
    }
    /// Fim da troca (feita ou não): a fila volta a entregar, a começar pelo recado de continuar.
    /// A drenagem corre à parte: ela só responde quando a entrega termina, e a troca não espera o turno.
    pub fn release_limit(&self,name:&str) {
        if !self.limit_holds.lock().unwrap_or_else(|e|e.into_inner()).remove(name) { return; }
        self.drain_later(name,"fila solta depois do limite não drenou agora");
    }
    pub fn request_reopen(&self,name:&str) {
        if self.moving_away(name).is_some() { return; }
        let Some(registry) = self.self_ref.get().and_then(std::sync::Weak::upgrade) else { return };
        if !self.reopening.lock().unwrap_or_else(|e|e.into_inner()).insert(name.to_owned()) { return; }
        let name = name.to_owned();
        tokio::spawn(async move {
            let result = registry.reopen_if_failed(&name).await;
            registry.reopening.lock().unwrap_or_else(|e|e.into_inner()).remove(&name);
            match result {
                Ok(true)=>{
                    tracing::warn!(session=%name,"sessão em erro reaberta");
                    registry.diag.report("runtime.reopened",&name,"reopened","sessão em erro reaberta no Rust");
                },
                Ok(false)=>{},
                Err(error)=>{
                    tracing::warn!(session=%name,code=%error.code,"sessão em erro não reabriu");
                    registry.diag.report("runtime.reopen_failed",&name,&error.code,"a sessão em erro não reabriu no Rust");
                },
            }
        });
    }
    /// `true` quando reabriu. Uma tentativa por pedido; a de outra operação no meio (fechar, trocar de
    /// modo) vence, pela barreira da chave.
    async fn reopen_if_failed(&self,name:&str) -> Result<bool,RuntimeError> {
        // Uma troca em curso (porta fechada) é quem decide a vida da sessão: nada a reabrir por cima dela.
        let Ok(_pass) = self.ingress.enter(name,Duration::ZERO).await else { return Ok(false) };
        let found = self.entries.lock().await.iter().find(|(_,entry)|entry.name == name)
            .map(|(key,entry)|(key.clone(),entry.generation,entry.handle.clone(),entry.provider.clone()));
        let Some((key,generation,handle,provider)) = found else {
            // A vida que fechou aqui (ou não abriu) com o processo de pé: o Claude sem terminal volta pelo sidecar.
            if self.runtime_lost(name).await.is_none() { return Ok(false); }
            return self.open_claude_headless(name,true).await.transpose().map(|opened|opened.is_some());
        };
        // Conversa aberta: a religação ao cano já marcada (Claude e Codex sem terminal) é antecipada, sem abrir outra.
        if let EntryHandle::Headless(actor) = &handle { actor.wake_reconnect(); }
        let terminal = matches!(handle,EntryHandle::Terminal {..});
        if handle.snapshot().await.is_ok_and(|snapshot|healthy(terminal,&snapshot)) {
            handle.ensure_projection().await?;
            return Ok(false);
        }
        {
            let barrier = self.barrier(&key).await;
            let _guard = barrier.lock().await;
            self.close_locked(&key,generation,false).await?;
        }
        let watcher = || self.watcher.get().cloned().ok_or_else(||failure("runtime_binding"));
        let reopened = match handle {
            // Agente desta vida morto: reabrir o mesmo alvo ressuscitaria pane, pid e conversa mortos; a vida
            // que estiver no nome agora é adotada.
            EntryHandle::Terminal {target,..} if super::lifecycle::agent_gone(name,
                i64::from(target.metadata.agent_pid),target.metadata.agent_birth)=>match watcher()?.adopt_claude(self,name).await {
                None=>return Ok(false),
                adopted=>adopted,
            },
            EntryHandle::Terminal {target,..}=>Some(self.open_terminal(target).await.map(|_|())),
            EntryHandle::CodexTerminal {..}=>watcher()?.adopt_now(self,name).await,
            EntryHandle::OtherTerminal {..}=>self.adopt_other(name).await,
            EntryHandle::Headless(_)=>self.reopen_headless(&provider,name,true).await?,
        };
        reopened.ok_or_else(||failure("runtime_binding"))??;
        Ok(true)
    }
    /// Reabre a sessão sem terminal pelo sidecar do agente dela: o `agy acp` e o Codex nunca voltam pelo do Claude.
    /// `launch` só vale para o Claude; os outros sobem o processo quando o cano gravado não responde.
    pub(super) async fn reopen_headless(&self,provider:&str,name:&str,launch:bool) -> Result<Option<Result<(),RuntimeError>>,RuntimeError> {
        Ok(match provider {
            "codex"=>self.watcher.get().cloned().ok_or_else(||failure("runtime_binding"))?.open_parked(self,name).await,
            "antigravity"=>self.open_antigravity_headless(name).await,
            "opencode"=>self.open_opencode(name,launch).await,
            _=>self.open_claude_headless(name,launch).await,
        })
    }
    /// Liga a vigia do Codex com terminal: escrita sem ator adota na hora e encerrar passa por ela.
    pub fn bind_watcher(&self,watcher:Arc<super::codex_terminal::Watcher>) { let _ = self.watcher.set(watcher); self.watcher_pending.send_replace(false); }
    /// A subida vai ligar a vigia: até lá, a escrita sem ator espera por ela (no máximo `WATCHER_WAIT`).
    pub fn expect_watcher(&self) { if self.watcher.get().is_none() { self.watcher_pending.send_replace(true); } }
    /// `Ok(None)`: a subida não liga vigia. `Err`: ela não ligou no teto; a escrita sai com o código, sem
    /// virar sessão sem dono.
    pub(crate) async fn wait_watcher(&self) -> Result<Option<Arc<super::codex_terminal::Watcher>>,RuntimeError> {
        let mut pending = self.watcher_pending.subscribe();
        // Teto: subida que parou no meio nunca segura a escrita para sempre.
        if tokio::time::timeout(WATCHER_WAIT, pending.wait_for(|pending| !pending)).await.is_err() {
            return Err(RuntimeError::new("runtime_watcher","a vigia do Codex com terminal não ligou a tempo; tente de novo em instantes"));
        }
        Ok(self.watcher.get().cloned())
    }
    pub fn codex_wake(&self) -> Arc<tokio::sync::Notify> { self.codex_wake.clone() }
    /// Escrita para uma sessão sem ator: o Claude sem terminal abre aqui (subindo o processo parado, como o
    /// `ensure_running` do Python antes de toda operação) e, com a vigia ligada, o Codex é adotado agora.
    /// `None` = não é sessão sem ator do Rust.
    pub async fn adopt_now(&self,name:&str) -> Option<Result<(),RuntimeError>> {
        // Parada para ir a outra máquina: abrir ou adotar aqui deixaria duas vivas.
        if self.moving_away(name).is_some() { return Some(Err(crate::machine_move::guard::busy())); }
        if let Some(opened)=self.adopt_other(name).await {return Some(opened);}
        if let Err(error) = self.retire_other_life(name).await { return Some(Err(error)); }
        // Antes da porta: o acordar a fecha, e quem chega no meio dele espera o mesmo acordar.
        if let Some(mark) = self.asleep(name).await { self.wake(name,&mark.key); return Some(Err(asleep_waking())); }
        // Pela porta, como as escritas: no meio de uma troca (porta fechada) abrir ou adotar subiria a vida
        // antiga por cima da que está nascendo.
        let _pass = match self.ingress.enter(name,Duration::ZERO).await {
            Ok(pass)=>pass,
            Err(_) if self.waking_key(name).is_some()=>return Some(Err(asleep_waking())),
            Err(_)=>return Some(Err(RuntimeError::new("session_transfer_busy","a sessão está trocando de agente"))),
        };
        if let Some(opened) = self.open_claude_headless(name,true).await { return Some(opened); }
        if let Some(opened) = self.open_antigravity_headless(name).await { return Some(opened); }
        if let Some(opened) = self.open_opencode(name,true).await { return Some(opened); }
        let watcher = match self.wait_watcher().await { Ok(found) => found?, Err(error) => return Some(Err(error)) };
        if let Some(adopted) = watcher.adopt_now(self,name).await { return Some(adopted); }
        watcher.adopt_claude(self,name).await
    }
    /// A marca de adormecida no sidecar sem terminal da sessão, Claude ou Codex. `None`: acordada, sem
    /// sidecar ou sidecar ilegível (quem abre mostra esse erro).
    pub async fn asleep(&self,name:&str) -> Option<AsleepMark> {
        let (home,name)=(self.policy.codex_environment().home,name.to_owned());
        tokio::task::spawn_blocking(move||{
            [("claude",home.join(".hangar").join("claude-headless")),("codex",super::codex_sidecar::dir(&home))].into_iter().find_map(|(provider,dir)|{
                let meta=super::codex_sidecar::read(&super::codex_sidecar::path(&dir,&name)).ok()??;
                let wake_surface=asleep_surface(&meta)?;
                let key=meta.get("key").and_then(Value::as_str).filter(|key|!key.is_empty())?.to_owned();
                Some(AsleepMark { provider,key,wake_surface })
            })
        }).await.ok().flatten()
    }
    /// Chave da fila do Claude sem terminal pelo sidecar dele: a estacionada não tem ator, e quem só deixa
    /// nota nela escreve na fila sem reabrir o processo.
    pub async fn claude_headless_key(&self,name:&str) -> Option<String> {
        let (dir,name)=(self.policy.codex_environment().home.join(".hangar").join("claude-headless"),name.to_owned());
        tokio::task::spawn_blocking(move||{
            let meta=super::codex_sidecar::read(&super::codex_sidecar::path(&dir,&name)).ok()??;
            meta.get("key").and_then(Value::as_str).filter(|key|!key.is_empty()).map(str::to_owned)
        }).await.ok().flatten()
    }
    /// Recarrega plugins do Claude sem terminal ao vivo via `control_request: reload_plugins` (~50 ms),
    /// sem matar o processo. Respeita as mesmas travas de transferência, movimentação e porta (`ClosedIngress`)
    /// que `reopen_checked`; devolve `Busy` quando há turno/interação/troca em curso e `Fallback` quando a CLI
    /// não anuncia suporte ou a sessão não está viva em modo sem terminal.
    pub async fn reload_claude_plugins(&self,name:&str) -> LivePluginReload {
        let transfer_busy = || {
            if self.handoff_held(name) || super::codex_relaunch::transfer_open(&self.codex_environment().home, name, None, None) {
                return Some(RuntimeError::new("session_transfer_busy", "a sessão está trocando de agente"));
            }
            if self.moving_away(name).is_some() {
                return Some(crate::machine_move::guard::busy());
            }
            None
        };
        if let Some(error) = transfer_busy() { return LivePluginReload::Busy(error); }
        let _ingress = match super::lifecycle::ClosedIngress::acquire_unless_transfer(self.ingress(), name).await {
            Ok(guard) => guard,
            Err(error) => return LivePluginReload::Busy(error),
        };
        if let Some(error) = transfer_busy() { return LivePluginReload::Busy(error); }
        let lookup = |entries: &BTreeMap<String, Entry>| -> Option<(String, u64, RuntimeHandle)> {
            let mut matched = entries.iter().filter(|(_, entry)| entry.name == name);
            let (key, entry) = matched.next()?;
            if matched.next().is_some() || entry.provider != "claude" { return None; }
            let EntryHandle::Headless(handle) = &entry.handle else { return None };
            Some((key.clone(), entry.generation, handle.clone()))
        };
        let Some((key, generation, _)) = lookup(&*self.entries.lock().await) else {
            return LivePluginReload::Fallback;
        };
        // Serializa com reaberturas na mesma chave: se outra reabertura já segura a barreira, recusa em vez de
        // cair no fallback e reiniciar a sessão uma segunda vez.
        let barrier = self.barrier(&key).await;
        let Ok(_barrier_guard) = barrier.try_lock() else {
            return LivePluginReload::Busy(RuntimeError::new("lifecycle_busy", "a sessão já está sendo reaberta"));
        };
        let Some((_, current_gen, handle)) = lookup(&*self.entries.lock().await) else {
            return LivePluginReload::Busy(RuntimeError::new("lifecycle_busy", "a sessão foi substituída durante a recarga"));
        };
        if current_gen != generation {
            return LivePluginReload::Busy(RuntimeError::new("lifecycle_busy", "a sessão já foi reaberta"));
        }
        let command = RuntimeCommand {
            operation_id: crate::mods::state::random_hex(16),
            kind: OperationKind::ReloadPlugins,
            payload: json!({}),
        };
        match handle.command(command).await {
            Ok(reply) if reply.disposition == Disposition::Accepted => LivePluginReload::Reloaded(reply.payload),
            Ok(reply) if reply.payload["code"] == "session_transfer_busy" => {
                LivePluginReload::Busy(RuntimeError::new("session_transfer_busy", "a sessão está trocando de agente"))
            }
            Ok(reply) if reply.disposition == Disposition::Deferred || reply.payload["code"] == "reload_plugins_busy" => {
                LivePluginReload::Busy(RuntimeError::new(
                    "erro_sessao_trabalhando",
                    "a sessão está trabalhando — espere ela terminar",
                ))
            }
            Ok(reply) if reply.payload["reason"] == "conversation_changed" => {
                LivePluginReload::Busy(RuntimeError::new("lifecycle_busy", "a sessão está trocando de conversa"))
            }
            Err(error) if error.code == super::actor::TURN_HOLD_BUSY => LivePluginReload::Busy(error),
            Err(error) if error.code == "runtime_sid_transition" => {
                LivePluginReload::Busy(RuntimeError::new("lifecycle_busy", "a sessão está trocando de conversa"))
            }
            Err(_) if self.entries.lock().await.get(&key).is_none_or(|entry| entry.generation != generation) => {
                LivePluginReload::Busy(RuntimeError::new("lifecycle_busy", "a sessão já foi reaberta"))
            }
            _ => LivePluginReload::Fallback,
        }
    }
    pub(super) fn put_start_screen(&self,name:&str,screen:Option<String>) {
        let mut screens=self.start_screens.lock().unwrap_or_else(|e|e.into_inner());
        match screen { Some(screen)=>{screens.insert(name.to_owned(),screen);}, None=>{screens.remove(name);} }
    }
    fn take_start_screen(&self,name:&str) -> Option<String> { self.start_screens.lock().unwrap_or_else(|e|e.into_inner()).remove(name) }
    /// Acordar em curso na sessão: a chave da fila dela.
    pub fn waking_key(&self,name:&str) -> Option<String> { self.waking.lock().unwrap_or_else(|e|e.into_inner()).get(name).cloned() }
    fn claim_waking(&self,name:&str,key:&str) -> bool {
        let mut waking = self.waking.lock().unwrap_or_else(|e|e.into_inner());
        if waking.contains_key(name) { return false; }
        waking.insert(name.to_owned(),key.to_owned());
        true
    }
    /// A vaga de acordar para outra reabertura da adormecida (`/conta`, modo, motor): `None` se o acordar
    /// ou outra reabertura já a tem. Duas juntas subiriam dois terminais no mesmo nome.
    pub(super) fn reserve_waking(&self,name:&str,key:&str) -> Option<WakingSlot<'_>> {
        self.claim_waking(name,key).then(||WakingSlot(self,name.to_owned(),key.to_owned()))
    }
    /// Para o texto que chega com a vaga tomada: a chave da fila, e a vaga acorda a sessão ao soltar, caso
    /// quem a tinha (outra reabertura que falhou) a devolva ao sono. Sob a trava da vaga, para não perder a soltura.
    pub fn waking_key_for_text(&self,name:&str) -> Option<String> {
        let waking = self.waking.lock().unwrap_or_else(|e|e.into_inner());
        let key = waking.get(name).cloned()?;
        self.rewake.lock().unwrap_or_else(|e|e.into_inner()).insert(name.to_owned());
        Some(key)
    }
    /// A sessão pode estar viva na outra máquina: nada a revive aqui. `Some` traz a chave da fila dela
    /// quando o registro a diz.
    pub(crate) fn moving_away(&self,name:&str) -> Option<Option<String>> {
        let moving = crate::machine_move::guard::blocking(&self.policy.codex_environment().home,name);
        if moving.is_some() { tracing::warn!(session=%name,code=crate::machine_move::guard::BUSY,"a sessão está mudando de máquina; não revive aqui"); }
        moving
    }
    /// Para onde a sessão foi, se ela saiu daqui para outra máquina.
    pub(crate) fn moved_to(&self,name:&str) -> Option<String> { crate::machine_move::guard::moved(&self.policy.codex_environment().home,name) }
    /// Acorda a sessão adormecida numa tarefa própria e volta na hora: quem escreveu pode desistir sem
    /// interromper. Um acordar por sessão; o segundo pedido no meio dele não faz nada.
    pub fn wake(&self,name:&str,key:&str) {
        let Some(registry) = self.self_ref.get().and_then(std::sync::Weak::upgrade) else {
            tracing::warn!(session=%name,code="runtime_unbound","a sessão adormecida não acorda sem o registro ligado");
            self.diag.report("runtime.wake_failed",name,"runtime_unbound","a sessão adormecida não pôde acordar");
            return;
        };
        // O texto fica na fila e vai junto para a outra máquina.
        if self.moving_away(name).is_some() { return; }
        if !self.claim_waking(name,key) { return; }
        let (name,key) = (name.to_owned(),key.to_owned());
        tokio::spawn(async move {
            // Solta a vaga mesmo se a tarefa cair no meio: senão a sessão nunca mais acordaria.
            let slot = WakingSlot(registry.as_ref(),name.clone(),key);
            registry.put_start_screen(&name,None);
            let (provider,result) = match registry.asleep(&name).await {
                None=>("",Ok(false)),
                Some(mark) if mark.provider=="claude"=>("claude",registry.wake_claude(&name,mark.wake_surface).await),
                Some(mark)=>(mark.provider,match registry.watcher.get().cloned() {
                    Some(watcher)=>watcher.wake(&registry,&name,mark.wake_surface).await,
                    None=>Err(RuntimeError::new("runtime_watcher","a vigia do Codex não está ligada; a sessão adormecida não acorda")),
                }),
            };
            drop(slot);
            let event = match &result {
                // A marca já tinha saído: outro acordar ou outra reabertura venceu.
                Ok(false)=>return,
                Ok(true)=>{
                    tracing::info!(session=%name,"sessão adormecida acordou");
                    json!({"evento":"sessao.acordada","nivel":"ok","sessao":name,"provider":provider})
                },
                Err(error)=>{
                    let screen=registry.take_start_screen(&name);
                    tracing::warn!(session=%name,code=%error.code,"a sessão adormecida não acordou");
                    // A pessoa mandou e o texto não foi entregue: a sessão mostra o erro, e a próxima mensagem tenta de novo.
                    super::actor::mark_live_error(&registry.live_sender(&name),&error.code,&error.message);
                    if provider=="claude" && login_refusal(&error.code) {
                        // Login acabado não volta com outra mensagem: o vigia troca para a conta logada de mais folga ou avisa.
                        let dir=match registry.claude_spec(&name).await { Some(Ok(spec))=>spec.account.config_dir().map(std::path::PathBuf::from), _=>None };
                        registry.auth_failed(&name,dir,&error.code);
                    }
                    let mut event=json!({"evento":"sessao.acordada","nivel":"erro","sessao":name,"provider":provider,"codigo":error.code});
                    if let Some(screen)=screen { event["screen"]=json!(screen); }
                    event
                },
            };
            crate::diag::record(crate::diag::diary_dir_in(&registry.policy.codex_environment()),vec![event],"acordar");
        });
    }
    /// Texto para a sessão adormecida: entra na fila da chave dela como `pre_transcript`, e a vida nova o
    /// entrega. `runtime_lease`: a vida nova já tem a fila, e o texto vai pela entrada dela.
    pub async fn queue_asleep(&self,name:&str,key:&str,text:&str,id:Option<&str>) -> Result<(),RuntimeError> {
        let epoch_s = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64());
        let id = id.map_or_else(||crate::mods::state::random_hex(16),str::to_owned);
        let row = Action::Append { text:text.to_owned(),delivered:false,ts:Some(epoch_s),pre_transcript:true,entry_id:Some(id.clone()) };
        self.asleep_queue_action(name,key,&format!("append:{id}"),row).await.map(|_|())
    }
    /// Ação na fila da adormecida direto no arquivo dela, sem processo: guardar texto e o painel da fila
    /// (tirar, editar, mover) não a acordam. `runtime_lease`: uma vida já tem a fila.
    pub async fn asleep_queue_action(&self,name:&str,key:&str,call_id:&str,action:Action) -> Result<Value,RuntimeError> {
        let queue_dir = self.claude_dirs().1;
        let (key,name,call_id) = (key.to_owned(),name.to_owned(),call_id.to_owned());
        tokio::task::spawn_blocking(move || -> Result<Value,RuntimeError> {
            let (state_path,lease_path) = super::codex_terminal::queue_files(&queue_dir,&key);
            if let Some(dir) = state_path.parent() { std::fs::create_dir_all(dir).map_err(|_|failure("queue_io"))?; }
            let _lease = acquire_lease_within(&lease_path,Duration::from_secs(3)).map_err(|_|RuntimeError::new("runtime_lease","a fila da sessão já tem dono"))?;
            let mut store = open_observed_store(&state_path,&queue_dir,QueueState::new(&key,1,&name,Vec::new())).map_err(|_|failure("queue_io"))?;
            let epoch_s = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64());
            let generation = store.state().generation;
            store.exec(generation,&call_id,ClockSample { monotonic_s:0.0,epoch_s },action).map_err(|_|failure("queue_io"))
        }).await.map_err(|_|failure("queue_job"))?
    }
    /// Antes da vida nova da adormecida: o texto guardado desde `since` que ainda espera volta à fila com a
    /// hora de agora, na mesma ordem. A vida nova só entrega o que tem até 15 min antes do nascimento dela, e
    /// um acordar que falhou deixaria o texto antigo de fora para sempre. `carried`: a fila vai a uma vida que
    /// nasce depois (a troca de agente), e as linhas ganham a folga de quem chegou antes do terminal novo.
    pub(super) async fn restamp_asleep(&self,key:&str,since:f64,carried:bool) -> Result<usize,RuntimeError> {
        let queue_dir = self.claude_dirs().1;
        let key = key.to_owned();
        tokio::task::spawn_blocking(move || -> Result<usize,RuntimeError> {
            let (state_path,lease_path) = super::codex_terminal::queue_files(&queue_dir,&key);
            if !super::queue::try_state_exists(&state_path).map_err(|_|failure("queue_io"))? { return Ok(0); }
            let _lease = acquire_lease_within(&lease_path,Duration::from_secs(3)).map_err(|_|RuntimeError::new("runtime_lease","a fila da sessão já tem dono"))?;
            let mut store = open_observed_store(&state_path,&queue_dir,QueueState::new(&key,1,"",Vec::new())).map_err(|_|failure("queue_io"))?;
            let generation = store.state().generation;
            let rows:Vec<Value> = store.state().rows.iter()
                .filter(|row|super::queue::row_waits(row) && row["ts"].as_f64().is_some_and(|ts|ts >= since)).cloned().collect();
            let clock = || ClockSample { monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64()) };
            let count = restamp_rows(&mut store,rows,carried,&mut |store:&mut Store,call:&str,action:Action|store.exec(generation,call,clock(),action))?;
            store.flush().map_err(|_|failure("queue_io"))?;
            Ok(count)
        }).await.map_err(|_|failure("queue_job"))?
    }

    /// Injeta o dossiê pendente (`inline_pending`) na primeira entrada não-comando esperando na fila durável
    /// (retida por `when_idle` ou `limit_held`) antes de soltar a fila ao destino Antigravity/Kimi.
    /// Se encontrar um `/clear` pendente antes de qualquer mensagem real, descarta o `inline_pending`.
    /// Retorna `Ok(true)` quando consumiu ou descartou o dossiê; `Ok(false)` quando nenhuma entrada esperava.
    pub(crate) async fn inject_inline_pending_into_queue(
        &self,
        name: &str,
        key: &str,
        transfer_id: &str,
    ) -> Result<bool, RuntimeError> {
        let env = self.codex_environment();
        let transfer_store = hangar_conversation_transfer::Store::new(
            env.home.join(".hangar/conversation-transfers"),
        );
        let Some(dossier) = transfer_store
            .load(transfer_id)
            .map_err(|_| transfer_unreadable())?
            .and_then(|record| record.inline_pending)
        else {
            return Ok(false);
        };
        // Se o ator do destino já está aberto e segura a lease da fila, operamos por ele.
        if let Some(target) = self.writable(name).await
            && target.key == key
        {
            let rows = target
                .handle
                .queue(format!("inline-load:{}", crate::mods::state::random_hex(8)), Action::Load)
                .await?;
            match pick_inline_queue_target(&rows) {
                InlineQueueTarget::None => return Ok(false),
                InlineQueueTarget::Clear => {
                    let _ = transfer_store.clear_inline_pending(transfer_id);
                    return Ok(true);
                }
                InlineQueueTarget::Inject { entry_id, text } => {
                    let combined = format!("{dossier}\n\n{text}");
                    target
                        .handle
                        .queue(
                            format!("inline-edit:{}", crate::mods::state::random_hex(8)),
                            Action::Edit { entry_id, text: combined },
                        )
                        .await?;
                    let _ = transfer_store.clear_inline_pending(transfer_id);
                    return Ok(true);
                }
            }
        }
        // Sem ator segurando a lease (ex.: pane em Opening ou antes de adotar): edita direto no Store da fila.
        let queue_dir = self.claude_dirs().1;
        let (key, transfer_id, home) = (key.to_owned(), transfer_id.to_owned(), env.home);
        let epoch_s = crate::accounts::quotas::now();
        tokio::task::spawn_blocking(move || {
            inject_inline_into_queue_file(&queue_dir, &home, &key, &transfer_id, epoch_s)
        })
        .await
        .map_err(|_| failure("queue_job"))?
    }
    /// Painel de terminal aberto na sessão (rodapé ou celular).
    pub(super) fn panel_open(&self,name:&str) -> bool { self.terms.as_ref().is_some_and(|terms|terms.is_active(name)) }
    /// A chave da fila do Codex com terminal que ainda abre a conversa (`Watcher::opening`).
    pub async fn codex_opening(&self,name:&str) -> Option<Result<String,RuntimeError>> { self.watcher.get()?.opening(name).await }
    /// Texto guardado para a conversa que ainda abre; a adoção o entrega.
    pub async fn queue_codex_opening(&self,name:&str,key:&str,text:&str) -> Result<(),RuntimeError> {
        match self.watcher.get() {
            Some(watcher) => watcher.queue_opening(name,key,text).await,
            None => Err(RuntimeError::new("runtime_watcher","a vigia do Codex com terminal não está ligada")),
        }
    }
    pub(super) fn report(&self,event:&'static str,name:&str,code:&str,reason:&'static str) { self.diag.report(event,name,code,reason); }
    pub(super) fn watcher_ref(&self) -> Option<Arc<super::codex_terminal::Watcher>> { self.watcher.get().cloned() }
    pub(super) fn policy_plugin_bridge(&self) -> Option<crate::session_open::claude::PluginBridge> { self.policy.plugin_bridge() }
    pub(super) fn live_channel(&self,name:&str) -> LiveSender { self.live_sender(name) }
    /// O retrato confirmado do modo da conversa (memória do Rust), sem leitura incerta.
    pub(super) fn permission_view(&self,conversation:&str) -> Option<crate::state::permission::PermissionView> {
        self.permissions.as_ref()?.lock().ok()?.get(conversation)
    }
    /// Geração e vista do Claude sem terminal aberto aqui com esse nome.
    pub(super) async fn claude_headless_view(&self,name:&str) -> Option<(u64,Value)> {
        let found=self.entries.lock().await.values().find_map(|entry|match &entry.handle {
            EntryHandle::Headless(handle) if entry.name==name && entry.provider=="claude"=>Some((entry.generation,handle.clone())),
            _=>None,
        });
        let (generation,handle)=found?;
        handle.view().await.ok().map(|view|(generation,view))
    }
    /// Alvo e ator do Claude com terminal aberto aqui com esse nome.
    pub(super) async fn claude_terminal_entry(&self,name:&str) -> Option<(super::terminal::TerminalTarget,super::terminal::TerminalHandle)> {
        self.entries.lock().await.values().find_map(|entry|match &entry.handle {
            EntryHandle::Terminal {target,handle} if entry.name==name && target.generation==entry.generation=>Some((target.clone(),handle.clone())),
            _=>None,
        })
    }
    /// Fecha a entrada de `key` só se o ator dela ainda estiver morto, conferido dentro da barreira: outra
    /// abertura concorrente pode já ter posto um ator vivo com a mesma geração. `true`: há ator vivo.
    async fn close_if_dead(&self,key:&str) -> Result<bool,RuntimeError> {
        let barrier=self.barrier(key).await;let _guard=barrier.lock().await;
        let Some((generation,handle))=self.entries.lock().await.get(key).map(|entry|(entry.generation,entry.handle.clone())) else {return Ok(false)};
        if handle.snapshot().await.is_ok() {return Ok(true)}
        self.close_locked(key,generation,false).await.map(|_|false)
    }
    /// Fecha a entrada sob a barreira da chave; o processo segue vivo.
    pub(super) async fn close_claude_entry(&self,key:&str,generation:u64) -> Result<Value,RuntimeError> {
        let barrier=self.barrier(key).await;let _guard=barrier.lock().await;
        self.close_locked(key,generation,false).await
    }
    /// Chave, instante em que nasceu a sessão do multiplexador e agente (pid, nascimento) da entrada com
    /// terminal de `name`.
    pub(super) async fn terminal_life(&self,name:&str) -> Option<(String,u64,i64,f64)> {
        self.entries.lock().await.iter().find_map(|(key,entry)|match &entry.handle {
            EntryHandle::Terminal {target,..} if entry.name==name=>Some((key.clone(),target.binding.created,
                i64::from(target.metadata.agent_pid),target.metadata.agent_birth)),
            _=>None,
        })
    }
    /// A entrada com terminal `key` de `name`, nascida em `created`, é de outra vida do nome: sai daqui sem
    /// matar nada. O instante também é conferido: a reabertura (conta, `/recarregar`) herda a chave, e a
    /// entrada da vida nova com ela nunca sai por aqui.
    pub(super) async fn retire_terminal(&self,name:&str,key:&str,created:u64) -> Result<(),RuntimeError> {
        let found=self.entries.lock().await.get(key).filter(|entry|entry.name==name
            && matches!(&entry.handle,EntryHandle::Terminal {target,..} if target.binding.created==created)).map(|entry|entry.generation);
        let Some(generation)=found else { return Ok(()) };
        tracing::warn!(session=%name,key,code="runtime_stale_life","entrada de outra vida da sessão saiu do registro");
        self.diag.report("runtime.stale_life",name,"runtime_stale_life","a entrada guardada era de uma vida anterior da sessão");
        self.close_claude_entry(key,generation).await.map(|_|())
    }
    /// Criação de sessão com `name`, já conferido livre (sem pane nem sidecar): toda entrada guardada com
    /// ele é de uma vida que acabou e sai daqui sem matar nada, antes de a vida nova nascer.
    pub async fn release_name(&self,name:&str) -> Result<(),RuntimeError> {
        let stale:Vec<(String,u64)>=self.entries.lock().await.iter().filter(|(_,entry)|entry.name==name)
            .map(|(key,entry)|(key.clone(),entry.generation)).collect();
        for (key,generation) in stale {
            tracing::warn!(session=%name,key,code="runtime_stale_life","entrada de uma vida que acabou saiu do registro na criação");
            self.diag.report("runtime.stale_life",name,"runtime_stale_life","a entrada guardada era de uma vida anterior da sessão");
            self.close_claude_entry(&key,generation).await?;
        }
        Ok(())
    }
    /// Antes de pegar a porta: a entrada com terminal guardada para `name` que é de outra vida sai daqui
    /// (`Watcher::retire_other_life`). Depois da porta, ela disputaria a barreira com o `dead` da vida velha.
    pub async fn retire_other_life(&self,name:&str) -> Result<(),RuntimeError> {
        match self.watcher.get().cloned() { Some(watcher)=>watcher.retire_other_life(self,name).await, None=>Ok(()) }
    }
    /// `DELETE` do Claude aberto aqui, com ou sem terminal: o Rust encerra a vida que guarda. O `Ok` leva o
    /// `transcript`. `None` = não há Claude com esse nome aqui, ou a vida guardada já não era a do nome (a
    /// entrada sai e o fechamento segue pelo nome, `close_by_name`).
    pub async fn kill_claude(&self,name:&str) -> Option<Result<Value,RuntimeError>> {
        if let Err(error)=self.retire_other_life(name).await { return Some(Err(error)); }
        let found=self.entries.lock().await.iter().find_map(|(key,entry)|match &entry.handle {
            EntryHandle::Terminal {target,..} if entry.name==name=>Some((key.clone(),entry.generation,target.transcript.clone(),
                Some((target.binding.mux_argv.clone(),i64::from(target.metadata.agent_pid),target.metadata.agent_birth)))),
            EntryHandle::Headless(_) if entry.name==name && entry.provider=="claude"=> {
                // A conversa viva (depois de um `/clear` no processo), como em `context_transcript`.
                let conversation=entry.live.borrow().as_ref().and_then(|live|live.binding.as_ref().map(|binding|binding.conversation.clone())).filter(|c|!c.is_empty());
                let transcript=match conversation { Some(c)=>entry.mode_source.transcript.with_file_name(format!("{c}.jsonl")), None=>entry.mode_source.transcript.clone() };
                Some((key.clone(),entry.generation,transcript,None))
            },
            _=>None,
        });
        let (key,generation,transcript,terminal)=found?;
        // Agente desta vida já morto: nada a matar aqui; a entrada sai e o Python fecha pelo nome.
        if let Some((_,pid,birth))=&terminal && super::lifecycle::agent_gone(name,*pid,*birth) {
            return self.release_unproven(name,&key,generation,"lifecycle_agent_gone").await;
        }
        let mux_argv=terminal.map(|(argv,_,_)|argv);
        let result=self.close_with_kill_as(&key,generation,true).await;
        let gone=!self.entries.lock().await.contains_key(&key);
        match result {
            Ok(mut value) if value["killed"]==json!(true)=>{
                if let Some(program)=mux_argv.as_ref().and_then(|argv|argv.first()) {
                    // O shell do painel (`term-<nome>`) morre junto, só com a marca de que é nosso.
                    let mux=crate::state::capture::MuxProcess::new(program,crate::state::capture::TIMEOUT);
                    let hidden=format!("term-{name}");
                    if mux.is_hidden(&hidden).await && mux.kill_session(&hidden).await!=Some(true) {
                        tracing::warn!(session=%name,"shell escondido do Claude com terminal não fechou");
                    }
                }
                if !transcript.as_os_str().is_empty() { value["transcript"]=json!(transcript.to_string_lossy()); }
                Some(Ok(value))
            },
            // O ator saiu, mas o processo não é comprovadamente desta vida: nada foi morto aqui.
            Ok(_) if gone=>{
                tracing::warn!(session=%name,key=%key,code="close_killed_false","processo do Claude não comprovado desta vida; o fechamento segue pelo nome");
                None
            },
            Err(error) if gone && LIFE_UNPROVEN.contains(&error.code.as_str())=>{
                tracing::warn!(session=%name,key=%key,code=%error.code,"vida guardada do Claude não se comprovou; o fechamento segue pelo nome");
                None
            },
            // O processo desta vida não saiu (o agente sobreviveu ao cano): nada segue pelo nome, e sidecar e
            // fila ficam para a próxima tentativa.
            Err(error) if gone=>{
                tracing::warn!(session=%name,key=%key,code=%error.code,"processo do Claude não saiu ao fechar");
                Some(Err(super::close_name::unconfirmed(&format!("o processo da sessão não saiu ({}); sidecar e fila conservados",error.code))))
            },
            // A vida guardada não se comprova (pane, nascimento ou vínculo): a entrada sai sem matar nada e o
            // Python fecha pelo nome, como antes.
            Err(error) if LIFE_UNPROVEN.contains(&error.code.as_str())=>self.release_unproven(name,&key,generation,&error.code).await,
            other=>Some(other),
        }
    }
    /// A entrada de uma vida que não se comprova sai do registro sem matar nada e vai ao diário; `None`
    /// devolve o fechamento a quem chamou, pelo nome. Se nem sair ela consegue, o erro volta a quem pediu.
    async fn release_unproven(&self,name:&str,key:&str,generation:u64,code:&str) -> Option<Result<Value,RuntimeError>> {
        tracing::warn!(session=%name,key,code,"vida guardada do Claude não se comprova; sai do registro e o fechamento segue pelo nome");
        self.diag.report("runtime.stale_life",name,"runtime_stale_life","a vida guardada não se comprovou no fechamento");
        match self.close_claude_entry(key,generation).await {
            Ok(_)=>None,
            Err(_) if !self.entries.lock().await.contains_key(key)=>None,
            Err(error)=>Some(Err(error)),
        }
    }
    /// `DELETE` que entra pelo Python: `None` = não é Codex com terminal do Rust.
    pub async fn kill_codex_terminal(&self,name:&str) -> Option<Result<Value,RuntimeError>> {
        let watcher = self.watcher.get()?.clone();
        watcher.kill_by_name(self,name).await
    }
    /// Troca terminal ↔ sem terminal do Codex do Rust, pela vigia. `None` = não é do Rust (o Python troca).
    pub async fn relaunch_codex(&self,name:&str,terminal:bool,panels:Option<Arc<dyn crate::runtime::terminal::OpenPanels>>) -> Option<Result<Value,RuntimeError>> {
        let watcher = self.watcher.get()?.clone();
        watcher.switch_mode(self,name,terminal,super::codex_relaunch::PermissionRead::Pane(panels)).await
    }
    /// Sobe o Codex sem terminal que acabou de ganhar sidecar. `None` = vigia desligada ou sidecar que
    /// não é sem terminal do Rust.
    pub async fn open_codex_headless(&self,name:&str) -> Option<Result<(),RuntimeError>> {
        let watcher = self.watcher.get()?.clone();
        watcher.open_parked(self,name).await
    }
    /// Reiniciar o Codex do Rust. `None` = não é do Rust ou há transferência a recuperar (o Python atende).
    pub async fn restart_codex(&self,name:&str) -> Option<Result<Value,RuntimeError>> {
        let watcher = self.watcher.get()?.clone();
        watcher.restart(self,name).await
    }
    /// Entrada sem terminal do Codex aberta aqui para `name`: chave, geração e ator.
    pub(crate) async fn codex_headless(&self,name:&str) -> Option<(String,u64,RuntimeHandle)> {
        self.entries.lock().await.iter().find_map(|(key,entry)|match &entry.handle {
            EntryHandle::Headless(handle) if entry.name == name && entry.provider == "codex"=>Some((key.clone(),entry.generation,handle.clone())),
            _=>None,
        })
    }
    /// Entrada sem terminal aberta aqui para `name` (Codex, Antigravity ou Claude): chave, geração e ator.
    pub(crate) async fn headless_actor(&self,name:&str) -> Option<(String,u64,RuntimeHandle)> {
        self.entries.lock().await.iter().find_map(|(key,entry)|match &entry.handle {
            EntryHandle::Headless(handle) if entry.name == name => Some((key.clone(),entry.generation,handle.clone())),
            _=>None,
        })
    }
    /// A ponte do Codex atende também o sem terminal do Rust: escrita do convidado não passa pelo slot Python.
    pub async fn owns_codex_headless(&self,name:&str) -> bool { self.codex_headless(name).await.is_some() }
    /// Pasta dos sidecars do Claude sem terminal e da fila, pelo ambiente-base (o de teste, se injetado).
    fn claude_dirs(&self) -> (std::path::PathBuf,std::path::PathBuf) {
        let env = self.policy.codex_environment();
        (env.home.join(".hangar").join("claude-headless"),env.claude_base.join(".hangar-queue"))
    }
    /// Na subida: abre aqui cada Claude sem terminal com cano vivo da chave (adota) ou com mensagem
    /// ainda não entregue na fila (sobe o processo); a parada sem pendência fica fechada e o próximo envio
    /// a sobe. Falha de uma não impede as outras e vai ao diário.
    pub async fn register_claude_headless(self:Arc<Self>) {
        self.startup.wait().await;
        let (dir,queue_dir) = self.claude_dirs();
        let listed = tokio::task::spawn_blocking(move || -> std::io::Result<(Vec<(String,bool,bool)>,Vec<String>)> {
            let (mut out,mut unreadable) = (Vec::new(),Vec::new());
            let entries = match std::fs::read_dir(&dir) { Ok(entries)=>entries,Err(error) if error.kind()==std::io::ErrorKind::NotFound=>return Ok((out,unreadable)),Err(error)=>return Err(error) };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|ext|ext != "json") { continue; }
                let meta = match super::codex_sidecar::read(&path) {
                    Ok(Some(meta))=>meta,
                    Ok(None)=>continue,
                    Err(_)=>{ unreadable.push(path.file_stem().map(|stem|stem.to_string_lossy().into_owned()).unwrap_or_default()); continue; },
                };
                let (Some(name),Some(key)) = (meta.get("name").and_then(Value::as_str),meta.get("key").and_then(Value::as_str).filter(|k|!k.is_empty())) else { continue };
                let alive = meta.get("cano").and_then(|cano|cano["pid"].as_u64()).and_then(|pid|u32::try_from(pid).ok())
                    .is_some_and(|pid|process::liveness(pid,key)==process::Liveness::Ours);
                out.push((name.to_owned(),alive,pending(&super::codex_terminal::queue_files(&queue_dir,key).0)));
            }
            Ok((out,unreadable))
        }).await;
        let listed = match listed {
            Ok(Ok((listed,unreadable)))=>{
                for name in unreadable {
                    tracing::warn!(session=%name,"sidecar do Claude sem terminal ilegível na subida");
                    self.diag.report("runtime.registration_failed",&name,"claude_sidecar_read","o sidecar da sessão sem terminal existe e não foi lido na subida");
                }
                listed
            },
            Ok(Err(error))=>{
                tracing::warn!(kind=?error.kind(),"sidecars do Claude sem terminal ilegíveis na subida");
                self.diag.report("runtime.registration_failed","*","sidecar_dir","a pasta dos sidecars do Claude sem terminal não foi lida");
                return;
            },
            Err(_)=>return,
        };
        // A que muda de máquina fica parada: a fila dela vai no pacote ou no repasse do fechamento.
        let opens = listed.into_iter().filter(|(name,alive,pending)|(*alive || *pending) && self.moving_away(name).is_none()).map(|(name,_,pending)| {
            let registry = self.clone();
            async move {
                // A adormecida com fila esperando acorda com terminal, à parte: não é falha da subida.
                if let Some(Err(error)) = registry.open_claude_headless(&name,pending).await && error.code != ASLEEP_WAKING {
                    tracing::warn!(session=%name,code=%error.code,"sessão sem terminal não abriu na subida");
                    registry.diag.report("runtime.registration_failed",&name,&error.code,"a sessão sem terminal não abriu na subida do Rust");
                }
            }
        });
        futures_util::future::join_all(opens).await;
    }
    /// Estaciona cada Claude sem terminal parado há `after` sem nada em aberto: o processo morre, o sidecar e a
    /// fila ficam, e o próximo envio sobe outro pelo spec (`adopt_now`).
    pub async fn park_idle_claude(&self,after:Duration) {
        let candidates:Vec<(String,u64,String)> = self.entries.lock().await.iter()
            .filter(|(_,entry)|entry.provider=="claude" && matches!(entry.handle,EntryHandle::Headless(_)) && entry.auto_respawn.is_some())
            .map(|(key,entry)|(key.clone(),entry.generation,entry.name.clone())).collect();
        for (key,generation,name) in candidates {
            match self.park_claude(&key,generation,&name,after).await {
                Ok(None)=>{},
                Ok(Some(idle))=>{
                    tracing::info!(session=%name,idle_s=idle as u64,"sessão sem terminal parada estacionada");
                    let event=json!({"evento":"sessao.estacionada","nivel":"ok","sessao":name,"provider":"claude","parada_s":idle as u64});
                    crate::diag::record(crate::diag::diary_dir_in(&self.policy.codex_environment()),vec![event],"estacionamento");
                },
                Err(error)=>{
                    tracing::warn!(session=%name,code=%error.code,"sessão parada não foi estacionada");
                    self.diag.report("runtime.park_failed",&name,&error.code,"a sessão sem terminal parada não foi estacionada");
                },
            }
        }
    }
    /// A compactação da sessão parada do Claude Code não dispara no modo sem terminal: o Hangar manda o `/compact`
    /// com o mesmo ajuste e o mesmo mínimo, enquanto o cache de 1 h ainda vale. Não espera o resumo terminar.
    pub async fn compact_idle_claude(self:&Arc<Self>,after:Duration) {
        let candidates:Vec<(String,u64,String)> = self.entries.lock().await.iter()
            .filter(|(_,entry)|entry.provider=="claude" && matches!(entry.handle,EntryHandle::Headless(_)) && !entry.respawn_inflight)
            .map(|(key,entry)|(key.clone(),entry.generation,entry.name.clone())).collect();
        if candidates.is_empty() {return;}
        let home=self.policy.codex_environment().home;
        static SETTINGS_UNREADABLE:std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Ok(Some(settings))=tokio::task::spawn_blocking(move||crate::config_sync::runtime::main_claude_settings(&home)).await else {
            if !SETTINGS_UNREADABLE.swap(true,std::sync::atomic::Ordering::Relaxed) {
                tracing::warn!("~/.claude/settings.json ilegível: a compactação da sessão parada espera ele voltar");
            }
            return;
        };
        SETTINGS_UNREADABLE.store(false,std::sync::atomic::Ordering::Relaxed);
        let Some(min_tokens)=hangar_core::claude_compaction::idle_compaction(&settings) else {return};
        // Uma tarefa por sessão: o ator lento de uma não atrasa as outras nem o estacionamento. A porta e a barreira
        // dela ficam presas até o ator responder, como no estacionamento.
        // Ator travado não acumula tarefas: a sessão com uma em curso fica de fora da rodada.
        static RUNNING:std::sync::LazyLock<std::sync::Mutex<std::collections::BTreeSet<String>>> = std::sync::LazyLock::new(Default::default);
        for (key,generation,name) in candidates {
            if !RUNNING.lock().unwrap_or_else(|e|e.into_inner()).insert(key.clone()) {continue;}
            let registry=self.clone();
            tokio::spawn(async move {
                let asked=std::time::Instant::now();
                let result=registry.compact_claude(&key,generation,&name,after,min_tokens).await;
                RUNNING.lock().unwrap_or_else(|e|e.into_inner()).remove(&key);
                let waited=asked.elapsed().as_secs();
                let diary=crate::diag::diary_dir_in(&registry.policy.codex_environment());
                match result {
                    Ok(None)=>{},
                    Ok(Some((tokens,age)))=>{
                        tracing::info!(session=%name,tokens,age_s=age as u64,waited_s=waited,"/compact enviado à sessão sem terminal parada antes do cache vencer");
                        // Resposta demorada: o resumo pode ter começado com o cache já vencido.
                        let level=if age+waited as f64>=IDLE_COMPACT_BEFORE.as_secs_f64() {"aviso"} else {"ok"};
                        let event=json!({"evento":"sessao.compactada_parada","nivel":level,"sessao":name,"provider":"claude","tokens":tokens,"cache_s":age as u64,"espera_s":waited});
                        crate::diag::record(diary,vec![event],"compactacao_parada");
                    },
                    // A pessoa voltou à conversa entre a vista e o comando: não há o que compactar.
                    Err(error) if error.code=="idle_compact_stale"=>tracing::debug!(session=%name,"a sessão saiu da parada antes do /compact"),
                    Err(error)=>{
                        tracing::warn!(session=%name,code=%error.code,waited_s=waited,"a sessão parada não foi compactada");
                        registry.diag.report("runtime.idle_compact_failed",&name,&error.code,"a sessão sem terminal parada não foi compactada antes do cache vencer");
                    },
                }
            });
        }
    }
    /// Como `park_claude`: a porta da sessão fechada, nenhuma operação de ciclo e a fila toda entregue enquanto o
    /// `/compact` é escrito; o motor reconfere a parada. `Some((tokens, segundos desde a última chamada))` = enviado.
    async fn compact_claude(&self,key:&str,generation:u64,name:&str,after:Duration,min_tokens:u64) -> Result<Option<(u64,f64)>,RuntimeError> {
        let due=|view:&Value| -> Option<(u64,f64)> {
            let age=view["idle_compact_age_s"].as_f64()?;
            let tokens=view["idle_compact_tokens"].as_u64()?;
            (age>=after.as_secs_f64() && age<IDLE_COMPACT_BEFORE.as_secs_f64() && tokens>=min_tokens
                && view["deliverable"]==true && view["lifecycle_pending"]!=true).then_some((tokens,age))
        };
        let Some(handle)=self.entries.lock().await.get(key).filter(|entry|entry.generation==generation).map(|entry|entry.handle.clone()) else {return Ok(None)};
        if due(&handle.view().await?).is_none() {return Ok(None);}
        let Ok(_ingress)=super::lifecycle::ClosedIngress::acquire_within(&self.ingress,name,Duration::from_secs(1)).await else {return Ok(None)};
        let barrier=self.barrier(key).await;
        if barrier.operation.lock().map_err(|_|failure("lifecycle_operation"))?.is_some() {return Ok(None);}
        let Ok(_guard)=barrier.try_lock() else {return Ok(None)};
        let target=self.entries.lock().await.get(key).filter(|entry|entry.generation==generation && !entry.respawn_inflight)
            .and_then(|entry|entry.runtime_target.clone());
        let Some(target)=target else {return Ok(None)};
        let Some(found)=due(&handle.view().await?) else {return Ok(None)};
        let state_path=target.state_path.clone();
        if tokio::task::spawn_blocking(move||pending(&state_path)).await.map_err(|_|failure("queue_job"))? {return Ok(None);}
        let command=RuntimeCommand { operation_id:format!("idle-compact:{}",crate::mods::state::random_hex(16)),
            kind:OperationKind::Compact,payload:json!({"idle_after_s":after.as_secs_f64()}) };
        match handle.command(command).await?.disposition {
            Disposition::Accepted=>Ok(Some(found)),
            // Não escrito: a sessão segue parada e a próxima rodada tenta de novo.
            Disposition::Deferred=>Ok(None),
            _=>Err(RuntimeError::new("idle_compact_rejected","o Claude recusou o /compact")),
        }
    }
    /// `_pode_estacionar`: o motor sem nada em aberto há `after`, nenhuma escrita nem operação de ciclo em curso e
    /// a fila toda entregue, conferido de novo com a porta fechada. `Some(segundos parada)` = estacionou.
    async fn park_claude(&self,key:&str,generation:u64,name:&str,after:Duration) -> Result<Option<f64>,RuntimeError> {
        let idle=|view:&Value|{
            let after=if view["idle_compacted"]==true {after.min(PARK_AFTER_IDLE_COMPACT)} else {after};
            view["park_idle_s"].as_f64().filter(|idle|*idle>=after.as_secs_f64() && view["lifecycle_pending"]!=true)
        };
        let Some(handle)=self.entries.lock().await.get(key).filter(|entry|entry.generation==generation).map(|entry|entry.handle.clone()) else {return Ok(None)};
        if idle(&handle.view().await?).is_none() {return Ok(None);}
        let Ok(_ingress)=super::lifecycle::ClosedIngress::acquire_within(&self.ingress,name,Duration::from_secs(1)).await else {return Ok(None)};
        let barrier=self.barrier(key).await;
        if barrier.operation.lock().map_err(|_|failure("lifecycle_operation"))?.is_some() {return Ok(None);}
        let Ok(_guard)=barrier.try_lock() else {return Ok(None)};
        let Ok(_parking)=barrier.park.try_write() else {return Ok(None)};
        let found=self.entries.lock().await.get(key).filter(|entry|entry.generation==generation && !entry.respawn_inflight)
            .and_then(|entry|Some((entry.runtime_target.clone()?,entry.cano_birth?)));
        let Some((target,born))=found else {return Ok(None)};
        let Some(idle)=idle(&handle.view().await?) else {return Ok(None)};
        let state_path=target.state_path.clone();
        if tokio::task::spawn_blocking(move||pending(&state_path)).await.map_err(|_|failure("queue_job"))? {return Ok(None);}
        let procs=self.processes.clone();
        if !cano_is_ours(procs.as_ref(),&target,born,key)? {return Err(failure("lifecycle_process_changed"));}
        self.close_locked_as(key,generation,true,true).await?;
        *barrier.parked.lock().map_err(|_|failure("lifecycle_parked"))?=Some(name.to_owned());
        Ok(Some(idle))
    }
    /// Nada em aberto na sessão sem terminal `name`: nem turno, nem pergunta, nem tarefa em segundo plano. Sem entrada, ela está
    /// estacionada e não tem processo. `None` = o motor não disse.
    pub(crate) async fn headless_quiet(&self,name:&str) -> Option<bool> {
        let handle=self.entries.lock().await.values().find(|entry|entry.name==name).map(|entry|entry.handle.clone());
        let Some(handle)=handle else {return Some(true)};
        let view=tokio::time::timeout(Duration::from_secs(1),handle.view()).await.ok()?.ok()?;
        Some(view["park_idle_s"].is_number())
    }
    /// A vigia de adormecer pede: o Codex `name`, com ou sem terminal, parado há `after` e sem nada em aberto,
    /// tem os processos fechados e fica no sidecar sem terminal marcado `asleep`. Tudo é conferido de novo
    /// com a porta fechada. `Ok(false)`: desistiu.
    pub async fn sleep_codex(&self,name:&str,after:Duration) -> Result<bool,RuntimeError> {
        let Some(watcher) = self.watcher.get().cloned() else { return Ok(false) };
        watcher.sleep(self,name,after).await
    }
    /// O Codex sem terminal aberto aqui adormece como o Claude estaciona: porta fechada, conferência de novo,
    /// o cano morre e o sidecar fica, sem `cano` e com a marca. `Some(segundos parada)` = adormeceu.
    pub(super) async fn park_codex(&self,name:&str,after:Duration) -> Result<Option<f64>,RuntimeError> {
        let idle=|view:&Value|view["park_idle_s"].as_f64().filter(|idle|*idle>=after.as_secs_f64());
        let Some((key,generation,handle))=self.codex_headless(name).await else {return Ok(None)};
        if idle(&handle.view().await?).is_none() {return Ok(None);}
        let Ok(_ingress)=super::lifecycle::ClosedIngress::acquire_within(&self.ingress,name,Duration::from_secs(1)).await else {return Ok(None)};
        let home=self.policy.codex_environment().home;
        let dir=super::codex_sidecar::dir(&home);
        // A porta fechada não exclui a troca de agente nem o acordar: os dois são conferidos aqui.
        if super::codex_relaunch::transfer_open(&home,name,None,Some(key.as_str())) || self.waking_key(name).is_some() {return Ok(None);}
        let barrier=self.barrier(&key).await;
        if barrier.operation.lock().map_err(|_|failure("lifecycle_operation"))?.is_some() {return Ok(None);}
        let Ok(_guard)=barrier.try_lock() else {return Ok(None)};
        let Ok(_parking)=barrier.park.try_write() else {return Ok(None)};
        if !self.entries.lock().await.get(&key).is_some_and(|entry|entry.generation==generation) {return Ok(None);}
        let Some(idle)=idle(&handle.view().await?) else {return Ok(None)};
        let state_path=super::codex_terminal::queue_files(&self.claude_dirs().1,&key).0;
        if tokio::task::spawn_blocking(move||pending(&state_path)).await.map_err(|_|failure("queue_job"))? {return Ok(None);}
        let closed=self.close_locked_as(&key,generation,true,true).await?;
        // O cano que não morreu continua no sidecar: a próxima escrita o reaproveita, sem marca.
        if closed["killed"]!=true {return Err(failure("codex_sleep_kill"));}
        let since=SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64());
        let (owned,key2)=(name.to_owned(),key.clone());
        let marked=tokio::task::spawn_blocking(move||super::codex_sidecar::locked(&dir,&owned,|path| {
            let Some(mut meta)=super::codex_sidecar::load(path) else {return Ok(false)};
            if meta.get("key").and_then(Value::as_str)!=Some(key2.as_str()) {return Ok(false);}
            meta.remove("cano");
            meta.insert("asleep".into(),json!({"wake_surface":"headless","since":since}));
            super::codex_sidecar::write(path,&meta).map(|()|true)
        })).await.map_err(|_|failure("queue_job"))?;
        if !matches!(marked,Ok(true)) {return Err(failure("codex_sleep_sidecar"));}
        Ok(Some(idle))
    }
    /// `_vigiar_ociosas`: uma rodada por minuto enquanto o registro existir.
    pub async fn watch_idle_claude(self:Arc<Self>) {
        let registry=Arc::downgrade(&self);
        drop(self);
        loop {
            tokio::time::sleep(PARK_ROUND).await;
            let Some(registry)=registry.upgrade() else {break};
            registry.compact_idle_claude(IDLE_COMPACT_AFTER).await;
            registry.park_idle_claude(PARK_AFTER).await;
        }
    }
    /// Claude sem terminal sem ator aqui: o Rust o abre pelo sidecar dele, adotando o cano vivo da chave
    /// ou, com `launch`, subindo um pelo spec. `None`: não há sessão Claude sem terminal com esse nome.
    pub async fn open_claude_headless(&self,name:&str,launch:bool) -> Option<Result<(),RuntimeError>> {
        self.open_claude_headless_inner(name,launch,None).await
    }
    /// Variante usada pela reabertura (`claude_reopen`): reaproveita a receita já preparada em
    /// `prepare_start` sem duplicar `reconcile_account` nem `claude_launch::prepare`.
    pub(super) async fn open_claude_headless_prepared(&self,name:&str,prepared:PreparedClaudeLaunch) -> Option<Result<(),RuntimeError>> {
        self.open_claude_headless_inner(name,true,Some(ClaudeLaunchPrep::Prepared(prepared))).await
    }
    /// Variante usada logo após a abertura (`session_open`): a conta acabou de ser reconciliada para
    /// esta chave e pasta, evitando `reconcile_sidecar_account` duplicado no boot frio.
    pub async fn open_claude_headless_reconciled(&self,name:&str,key:String,cwd:std::path::PathBuf,config_dir:Option<String>) -> Option<Result<(),RuntimeError>> {
        self.open_claude_headless_inner(name,true,Some(ClaudeLaunchPrep::Reconciled { key, cwd, config_dir })).await
    }
    async fn open_claude_headless_inner(&self,name:&str,launch:bool,prepared:Option<ClaudeLaunchPrep>) -> Option<Result<(),RuntimeError>> {
        if self.moving_away(name).is_some() { return Some(Err(crate::machine_move::guard::busy())); }
        let (dir,queue_dir) = self.claude_dirs();
        let path = super::codex_sidecar::path(&dir,name);
        let meta = match tokio::task::spawn_blocking(move||super::codex_sidecar::read(&path)).await {
            Ok(Ok(meta))=>meta?,
            failed=>{
                if let Ok(Err(error)) = &failed { tracing::warn!(session=%name,kind=?error.kind(),"sidecar do Claude sem terminal ilegível"); }
                self.diag.report("runtime.open_failed",name,"claude_sidecar_read","o sidecar da sessão sem terminal existe e não foi lido");
                return Some(Err(RuntimeError::new("claude_sidecar_read","o arquivo da sessão sem terminal não pôde ser lido")));
            },
        };
        let key = meta.get("key").and_then(Value::as_str).filter(|key|!key.is_empty())?.to_owned();
        // A adormecida que era com terminal nunca sobe sem ele: acorda no terminal, pelo spec.
        if asleep_surface(&meta) == Some(crate::session_open::Surface::Terminal) {
            self.wake(name,&key);
            return Some(Err(asleep_waking()));
        }
        let open = self.entries.lock().await.get(&key).filter(|entry|entry.name == name).map(|entry|entry.handle.clone());
        if let Some(handle) = open {
            if handle.snapshot().await.is_ok() { return Some(Ok(())); }
            // Ator morto não é sessão aberta: a entrada sai sem matar nada e a sessão abre de verdade.
            match self.close_if_dead(&key).await { Ok(true)=>return Some(Ok(())),Ok(false)=>{},Err(error)=>return Some(Err(error)) }
        }
        // Entrada com terminal de outra vida (o Claude que saiu deste nome) não barra a sem terminal.
        if let Err(error) = self.retire_other_life(name).await { return Some(Err(error)); }
        if self.has_entry(Some(&key),name).await {
            return Some(Err(RuntimeError::new("claude_headless_entry_conflict","já há outra sessão aberta aqui com este nome ou chave")));
        }
        let (state_path,lease_path) = super::codex_terminal::queue_files(&queue_dir,&key);
        // Sem a trava da fila: outra abertura desta sessão pode estar em curso (e o ator a segura a vida
        // toda); quem decide entre as duas é a barreira do `open_attempt`, que acha a sessão já aberta.
        let generation = {
            let state_path = state_path.clone();
            let read = tokio::task::spawn_blocking(move || super::queue::state_generation(&state_path)).await;
            match read {
                Ok(Ok(generation))=>generation.unwrap_or(1),
                failed=>{
                    let error = match failed { Ok(Err(error))=>RuntimeError::new("queue_io",&format!("fila da sessão inacessível: {:?}",error.kind())),_=>failure("queue_job") };
                    super::actor::mark_live_error(&self.live_sender(name),&error.code,&error.message);
                    return Some(Err(error));
                },
            }
        };
        let mut metadata = Value::Object(meta.clone());
        metadata["key"] = json!(key);
        let env = self.policy.codex_environment();
        let transcript = crate::session_open::record::claude_from_meta(&metadata,name,0.0).ok()
            .zip(metadata["session_id"].as_str()).map(|(spec,sid)|super::claude_launch::transcript(&env,&spec,sid)).unwrap_or_default();
        let cano = meta.get("cano").filter(|cano|cano.is_object());
        let field = |name:&str|cano.and_then(|cano|cano[name].as_str()).unwrap_or_default().to_owned();
        // Cano vivo da sessão sem `versao` gravada já fala a 2.
        let binding = CanoBinding { pid:cano.and_then(|cano|cano["pid"].as_u64()).and_then(|pid|u32::try_from(pid).ok()).unwrap_or(0),
            escuta:field("escuta"),token:field("token"),versao:cano.and_then(|cano|cano["versao"].as_u64()).and_then(|v|u32::try_from(v).ok()).unwrap_or(2) };
        let target = RuntimeTarget { key,generation,name:name.into(),provider:"claude".into(),binding,transcript,
            created:meta.get("created").and_then(Value::as_f64).unwrap_or(0.0),metadata,lease_path,state_path,projection_dir:queue_dir };
        // A vida fechada aqui com outro processo de pé (o Claude que sobreviveu ao cano): subir outro seriam dois
        // na mesma conversa. O cano gravado no sidecar é o que a abertura adota, não conta.
        let closed=self.barrier(&target.key).await.closed.lock().ok().and_then(|closed|closed.clone());
        if let Some(closed)=closed && closed.pid!=i64::from(target.binding.pid)
            && !super::lifecycle::process_absent(&crate::list::procs::SystemProcs::default(),closed.pid,closed.birth).unwrap_or(false) {
            return Some(Err(RuntimeError::new("lifecycle_agent_still_alive","o Claude anterior desta sessão ainda está vivo; nada novo sobe por cima dele")));
        }
        Some(if launch { self.open_inner_with_prepared(target,Some(dir),true,prepared).await } else { self.open_managed(target,dir).await }.map(|_|()))
    }
    /// Ambiente-base do Codex (o de teste, se injetado), para a troca de modo montar lançador e conta.
    pub(crate) fn codex_environment(&self) -> crate::accounts::environment::AccountEnvironment { self.policy.codex_environment() }
    /// Alvos dos atores do Codex com terminal abertos aqui, para a vigia.
    pub async fn codex_terminals(&self) -> Vec<CodexTerminalTarget> {
        self.entries.lock().await.values().filter_map(|entry|match &entry.handle {
            EntryHandle::CodexTerminal { target,.. } if target.generation == entry.generation=>Some((**target).clone()),
            _=>None,
        }).collect()
    }
    /// Alguma entrada aberta com esta chave ou este nome, de qualquer provedor.
    pub async fn has_entry(&self,key:Option<&str>,name:&str) -> bool {
        self.entries.lock().await.iter().any(|(k,entry)|Some(k.as_str()) == key || entry.name == name)
    }
    /// Provedor da entrada mais nova aberta para `name`; `None` quando não há entrada.
    pub async fn entry_provider(&self,name:&str) -> Option<String> {
        self.entries.lock().await.values().filter(|entry|entry.name == name).max_by_key(|entry|entry.generation).map(|entry|entry.provider.clone())
    }
    /// Sessão sem entrada aqui que nunca foi do Rust (o `claude` aberto à mão, que só entra no primeiro envio
    /// pelo app). A que o Rust não abriu (erro no canal da sessão) ou fechou com o processo ainda vivo não é:
    /// essa segue com o código (`runtime_lost`).
    pub async fn hand_opened(&self,name:&str) -> bool {
        !self.has_entry(None,name).await && self.runtime_lost(name).await.is_none()
    }
    /// Código da sessão do Rust que ficou sem entrada: a abertura que falhou, ou a vida fechada aqui cujo
    /// processo continua de pé.
    pub async fn runtime_lost(&self,name:&str) -> Option<String> {
        let failed=self.live.lock().unwrap_or_else(|e|e.into_inner()).get(name)
            .and_then(|sender|sender.borrow().as_ref().and_then(|state|state.error.as_ref().map(|error|error.0.clone())));
        if failed.is_some() {return failed;}
        let barriers:Vec<_>=self.lifecycle.lock().await.values().cloned().collect();
        let procs=crate::list::procs::SystemProcs::default();
        barriers.iter().filter_map(|barrier|barrier.closed.lock().ok().and_then(|closed|closed.clone()))
            .find(|closed|closed.name==name && !super::lifecycle::process_absent(&procs,closed.pid,closed.birth).unwrap_or(false))
            .map(|_|"runtime_binding".to_owned())
    }
    /// Liga os hubs do chat: abrir e fechar o ator do Codex com terminal troca o dono do estado neles.
    pub fn bind_hubs(self:&Arc<Self>,hubs:crate::side::WeakHubs) {
        if self.hubs.set(hubs).is_err() {return;}
        let weak=Arc::downgrade(self);let mut events=self.events.subscribe();
        tokio::spawn(async move {
            loop {
                let event=match events.recv().await {Ok(event)=>event,Err(broadcast::error::RecvError::Lagged(_))=>{tracing::warn!(code="lifecycle_event_lagged","ligação de conversa perdeu eventos");continue;},Err(_)=>break};
                let Some(registry)=weak.upgrade() else {break};
                if event.channel=="snapshot" && event.data["view"]["terminal"]==true {registry.note_terminal_problem(&event);continue;}
                // `claude_wake`: mensagem nova para um processo morto; depois do teto, abre outra rodada.
                if event.channel=="claude_exit" || event.channel=="claude_wake" {
                    registry.schedule_claude_respawn(&event.key,event.generation).await;
                    continue;
                }
                if event.channel!="reset" {continue;}
                let name=registry.entries.lock().await.get(&event.key).filter(|e|e.generation==event.generation && e.provider=="claude" && matches!(e.handle,EntryHandle::Headless(_))).map(|e|e.name.clone());
                let Some(name)=name else {continue;};
                let current=match registry.interaction_binding_readonly(&name).await {Ok(current)=>current,Err(error)=>{
                    // Sem o vínculo a conversa nova não é religada: o chat fica na antiga e isso tem de aparecer.
                    tracing::warn!(session=%name,code=%error.code,reason=%error.message,"vínculo ilegível no reset; conversa não religada");
                    // Erro já na tela (o próprio motivo da leitura falhar) fica: não troca pela consequência.
                    let live=registry.live_sender(&name);
                    if live.borrow().as_ref().is_none_or(|state|state.error.is_none()) {super::actor::mark_live_error(&live,&error.code,&error.message);}
                    continue;
                }};
                if current.key!=event.key || current.generation!=event.generation || event.data["conversation"]!=current.conversation {continue;}
                if let (Some(hubs),Some(info))=(registry.hubs.get().and_then(crate::side::WeakHubs::upgrade),registry.claude_info(&name).await) {
                    if let Err(error)=hubs.rebind_claude_info(&name,info) {super::actor::mark_live_error(&registry.live_sender(&name),&error.code,&error.message);}
                }
            }
        });
    }
    /// Os mesmos códigos do `runtime_problem` do Python: erro do ator, ou a entrada parada e o motivo.
    fn note_terminal_problem(&self,event:&RuntimeEvent) {
        let stalled=|code:&str| match code {
            "composer_busy"=>"terminal_input_composer_busy","composer_unreadable"=>"terminal_input_composer_unreadable",
            "capture_failed"|"capture_utf8"=>"terminal_input_capture_failed","clear_not_applied"=>"terminal_clear_not_applied",
            "no_safe_delivery"=>"terminal_input_no_safe_delivery",
            "delivery_unproved"=>"terminal_input_delivery_unproved","delivery_composer_busy"=>"terminal_input_delivery_composer_busy",
            _=>"terminal_input_stalled",
        };
        let input=event.data["view"]["input_stalled"].as_str().filter(|code|!code.is_empty());
        // A lista mostra a causa, não o erro que ela mesma causa na fila.
        let explained=event.data["error"].as_str().is_some_and(|error|crate::state::edges::explained(input,error));
        let problem=if event.data["error"].is_string() && !explained {Some("runtime_falhou")} else {input.map(stalled)};
        let mut map=self.terminal_problems.lock().unwrap_or_else(|e|e.into_inner());
        match problem {
            Some(code)=>{map.insert(event.key.clone(),(event.generation,code.into()));},
            None=>{map.remove(&event.key);},
        }
    }
    /// Nome → problema dos atores com terminal abertos aqui, do último retrato publicado.
    pub async fn terminal_problems(&self)->BTreeMap<String,String> {
        let problems=self.terminal_problems.lock().unwrap_or_else(|e|e.into_inner()).clone();
        self.entries.lock().await.iter().filter(|(_,entry)|matches!(entry.handle,EntryHandle::Terminal {..}))
            .filter_map(|(key,entry)|problems.get(key).filter(|(generation,_)|*generation==entry.generation).map(|(_,code)|(entry.name.clone(),code.clone())))
            .collect()
    }
    pub fn bind_lifecycle(self:&Arc<Self>) {let _=self.self_ref.set(Arc::downgrade(self));}
    /// O recado nativo da operação `operation` da sessão `key`: seu id, já à espera de recibo, e o
    /// `from`, a caixa do Rust (ligada no primeiro recado). Cada recibo volta a essa operação.
    pub(crate) fn native_route(&self,key:&str,operation:&str) -> (String,String) {
        let message_id=crate::terminal_facts::message_id(key,operation);
        self.native.expect(&message_id,key,operation);
        let registry=self.self_ref.get().cloned();
        let origin=self.native.origin(move |receipt| {
            match registry.as_ref().and_then(std::sync::Weak::upgrade) {
                Some(registry)=>{tokio::spawn(async move {registry.native_receipt(receipt).await;});},
                None=>tracing::warn!(key=%receipt.key,code="native_receipt_unbound","recibo de recado nativo sem o registro do servidor"),
            }
        });
        (message_id,origin)
    }
    /// O `native_receipt` do coordenador do Python: retido ou recusado encerra a operação do recado com
    /// esse estado; entregue ou liberado a confirma.
    async fn native_receipt(&self,receipt:super::native_message::Receipt) {
        let super::native_message::Receipt {key,operation,state}=receipt;
        let (status,disposition)=match state.as_str() {
            "delivered"|"released"|""=>(Status::Accepted,"accepted"),"rejected"|"refused"=>(Status::Rejected,"rejected"),_=>(Status::Unknown,"unknown"),
        };
        let Some(handle)=self.entries.lock().await.get(&key).map(|entry|entry.handle.clone()) else {
            tracing::warn!(key=%key,state=%state,code="native_receipt_session_gone","recibo de recado nativo de sessão que já não está aberta");
            return;
        };
        let result=json!({"operation_id":operation,"disposition":disposition,"payload":{"native_status":state}});
        let applied=handle.queue(format!("native-receipt:{key}:{operation}:{state}"),Action::Finish {id:operation.clone(),status,result}).await;
        let applied=match applied {Ok(_) if status==Status::Accepted=>handle.confirm().await.map(|_|()),other=>other.map(|_|())};
        if let Err(error)=applied {
            tracing::warn!(key=%key,state=%state,code=%error.code,"recibo de recado nativo não aplicado");
        } else if status!=Status::Accepted {
            tracing::warn!(key=%key,state=%state,code="native_message_not_delivered","recado nativo retido ou recusado pelo receptor");
        }
    }
    async fn cancel_lifecycle_name(&self,name:&str) {
        for barrier in self.lifecycle.lock().await.values() {
            if let Ok(operation)=barrier.operation.lock() && let Some((owner,cancel))=operation.as_ref() && owner==name {cancel.store(true,std::sync::atomic::Ordering::Release);}
        }
    }
    /// Sem o sidecar a sessão foi fechada pelo nome: a entrada sai sem matar nada, em vez de religar e pôr
    /// erro numa sessão que não existe mais. Chamar com a barreira da chave; `absent`: ausência já lida nesta volta.
    async fn release_closed_by_name(&self,key:&str,generation:u64,name:&str,absent:bool) -> bool {
        if !absent && !super::lifecycle::claude_sidecar_absent(name).await {return false;}
        if let Err(error)=self.close_locked(key,generation,false).await {
            tracing::warn!(key,session=name,code=%error.code,"entrada da sessão fechada pelo nome não saiu do Rust");
        }
        true
    }
    async fn schedule_claude_respawn(self:&Arc<Self>,key:&str,generation:u64) {
        let handle=self.entries.lock().await.get(key).filter(|entry|entry.generation==generation && entry.provider=="claude").map(|entry|entry.handle.clone());
        let Some(handle)=handle else {return};
        let view=match handle.view().await {Ok(view)=>view,Err(error)=>{tracing::warn!(key,code=%error.code,"contexto da reabertura automática indisponível");return;}};
        let admitted={
            let mut entries=self.entries.lock().await;
            let Some(entry)=entries.get_mut(key).filter(|e|e.generation==generation && e.provider=="claude") else {return};
            if entry.respawn_inflight {return;}
            let Some(base)=entry.auto_respawn else {return};
            let (Some(target),Some(recipe),Some(birth))=(entry.runtime_target.clone(),entry.relaunch.clone(),entry.cano_birth) else {return};
            let Some(live)=entry.live.borrow().clone() else {return};
            let Some(binding)=live.binding.clone().filter(|b|b.key==key && b.generation==generation) else {return};
            entry.respawn_inflight=true;
            let cancelled=Arc::new(std::sync::atomic::AtomicBool::new(false));
            Some((entry.name.clone(),base,Arc::new(super::lifecycle::HeadlessOperation {target,binding,recipe,view,birth,auto:Some(base),cancelled})))
        };
        let Some((name,base,context))=admitted else {return};
        let barrier=self.barrier(key).await;
        if let Ok(mut op)=barrier.operation.lock() {*op=Some((name.clone(),context.cancelled.clone()));}
        let (registry,key)=(self.clone(),key.to_owned());
        tokio::spawn(async move {
            let id=format!("auto-restart:{key}:{generation}");
            let (mut gave_up,mut released)=(false,false);
            for attempt in 0..3 {
                // Já fechada pelo nome: a primeira volta a solta sem esperar.
                let absent=attempt==0 && super::lifecycle::claude_sidecar_absent(&name).await;
                if !absent {tokio::time::sleep(base * (1u32<<attempt)).await;}
                if context.cancelled.load(std::sync::atomic::Ordering::Acquire) {break;}
                let result=async {
                    let _ingress=super::lifecycle::ClosedIngress::acquire(&registry.ingress,&name).await?;
                    let _guard=barrier.lock().await;
                    // Sem a entrada desta vida, só segue quem a tirou numa volta anterior: outro a fechou depois
                    // de a religação ser aceita (o cancelamento do `close` pode ter vindo antes dela).
                    if !released && !registry.entries.lock().await.get(&key).is_some_and(|entry|entry.generation==generation) {return Err(failure("lifecycle_cancelled"));}
                    if registry.release_closed_by_name(&key,generation,&name,absent).await {return Err(failure(SESSION_CLOSED));}
                    let result=registry.reopen_headless_locked(&name,&key,generation,&id,None,true,Some(context.clone()),attempt).await;
                    released=!registry.entries.lock().await.contains_key(&key);
                    result
                }.await;
                match result {
                    Ok(_)=>break,
                    Err(error) if matches!(error.code.as_str(),"lifecycle_cancelled"|SESSION_CLOSED)=> {
                        tracing::info!(key,session=name,code=%error.code,"sessão fechada; reabertura automática cancelada");
                        break;
                    },
                    Err(error)=> {
                        super::actor::mark_live_error(&registry.live_sender(&name),&error.code,&error.message);
                        tracing::warn!(key,session=name,attempt,code=%error.code,"reabertura automática não confirmada");
                        if matches!(error.code.as_str(),"runtime_generation"|"runtime_binding"|"lifecycle_conversation") {break;}
                        gave_up=attempt==2 || super::claude_launch::permanent(&error.code);
                        if gave_up {break;}
                    },
                }
            }
            // Teto de subidas: o que esperava na fila vira "não chegou" em vez de sair horas depois, calado.
            if gave_up && !context.cancelled.load(std::sync::atomic::Ordering::Acquire) {
                let handle=registry.entries.lock().await.get(&key).filter(|e|e.generation==generation).and_then(|e|match &e.handle {EntryHandle::Headless(h)=>Some(h.clone()),_=>None});
                if let Some(handle)=handle && let Err(error)=super::actor::abandon_queued(&handle).await {
                    tracing::warn!(key,session=name,code=%error.code,"fila não marcada como não chegou depois do teto de subidas");
                }
            }
            if let Ok(mut operation)=barrier.operation.lock() && operation.as_ref().is_some_and(|(_,current)|Arc::ptr_eq(current,&context.cancelled)) {*operation=None;}
            if let Some(entry)=registry.entries.lock().await.get_mut(&key).filter(|e|e.generation==generation) {entry.respawn_inflight=false;}
        });
    }
    /// O ator do Codex com terminal desta sessão está aberto aqui: o Rust publica o estado dela.
    pub fn owns_codex_terminal(&self,name:&str) -> bool { self.codex_owned.lock().unwrap_or_else(|e|e.into_inner()).contains_key(name) }
    /// Posse pela entrada (chave e geração), não só pelo nome: fechar uma vida antiga não desmarca a viva de mesmo nome.
    fn mark_codex_owner(&self,name:&str,key:&str,generation:u64,owned:bool) {
        let changed = {
            let mut map = self.codex_owned.lock().unwrap_or_else(|e|e.into_inner());
            let life = (key.to_owned(),generation);
            if owned { map.insert(name.to_owned(),life); true }
            else if map.get(name) == Some(&life) { map.remove(name); true }
            else { false }
        };
        if !changed { return; }
        if let Some(hubs) = self.hubs.get().and_then(crate::side::WeakHubs::upgrade) { hubs.set_runtime_owned(name,owned); }
    }
    pub fn with_interactions(mut self,store:Arc<crate::interactions::InteractionStore>) -> Self { self.interactions = Some(store); self }

    pub async fn interaction_binding(&self,name:&str) -> Result<crate::interactions::InteractionBinding,RuntimeError> {
        use crate::interactions::{InteractionBinding,InteractionError,runtime_error};
        let unavailable = ||runtime_error(InteractionError::Unavailable);
        let (key,generation,handle) = {
            let entries = self.entries.lock().await;
            let mut matches = entries.iter().filter(|(_,entry)|entry.name == name);
            let (key,entry) = matches.next().ok_or_else(unavailable)?;
            if matches.next().is_some() { return Err(unavailable()); }
            if let EntryHandle::Terminal { target,.. } = &entry.handle {
                if target.key != *key || target.generation != entry.generation || target.binding.conversation.is_empty() { return Err(unavailable()); }
                return Ok(InteractionBinding { key:key.clone(),conversation:target.binding.conversation.clone(),generation:entry.generation });
            }
            (key.clone(),entry.generation,entry.handle.clone())
        };
        let snapshot = handle.snapshot().await.map_err(|_|unavailable())?;
        let entries = self.entries.lock().await;
        if entries.iter().any(|(other,entry)|other != &key && entry.name == name) { return Err(unavailable()); }
        let entry = entries.get(&key).filter(|entry|entry.name == name && entry.generation == generation).ok_or_else(unavailable)?;
        if matches!(entry.handle,EntryHandle::Terminal {..}) || snapshot["key"] != key || snapshot["generation"] != generation || !snapshot["error"].is_null() { return Err(unavailable()); }
        // Logo depois de abrir a vista durável ainda não tem a conversa; o canal ao vivo, semeado pelo ator
        // antes da primeira resposta, tem o vínculo da mesma vida.
        let conversation = match snapshot["view"]["conversation"].as_str().filter(|s|!s.is_empty()) {
            Some(conversation) => conversation.to_owned(),
            None => entry.live.borrow().clone().and_then(|live|live.binding.clone())
                .filter(|binding|binding.key == key && binding.generation == generation && !binding.conversation.is_empty())
                .map(|binding|binding.conversation).ok_or_else(unavailable)?,
        };
        Ok(InteractionBinding { key,conversation,generation })
    }

    #[doc(hidden)]
    pub fn with_processes(mut self,processes:Arc<dyn crate::list::procs::ProcessView>)->Self {self.processes=processes;self}
    pub fn with_permissions(mut self,store:Arc<std::sync::Mutex<crate::state::permission::PermissionMemory>>)->Self {self.permissions=Some(store);self}
    pub fn with_terminal_pool(mut self,pool:crate::terminal_control::TerminalPool)->Self {self.terminal_pool=Some(pool);self}
    pub fn with_respawn_base(mut self,base:Duration) -> Self { self.respawn_base = base; self }
    pub fn with_reconnect_waits(mut self,normal:Vec<Duration>,pending:Vec<Duration>,stall:Duration) -> Self {
        self.reconnect_waits = super::cano_reconnect::ReconnectWaits { normal,pending,stall,..self.reconnect_waits }; self
    }
    /// Só testes: o silêncio do cano que dá a saída dele como perdida (`OUTPUT_LOST`).
    #[doc(hidden)]
    pub fn with_output_lost(mut self,after:Duration) -> Self { self.reconnect_waits.output_lost = after; self }
    /// Só testes: a caixa dos recados nativos numa pasta própria, fora do `cc-socks` da máquina.
    #[doc(hidden)]
    pub fn with_native_inbox_dir(mut self,dir:std::path::PathBuf) -> Self { self.native=super::native_message::Inbox::in_dir(dir); self }
    /// Só testes: o `codex` falso de cada um vem do PATH deste ambiente, não do processo.
    #[doc(hidden)]
    pub fn with_codex_environment(mut self,env:crate::accounts::environment::AccountEnvironment) -> Self { self.policy = self.policy.with_codex_environment(env); self }
    /// Só testes: prazo ocioso do pool compartilhado Codex antes de encerrar o `hangar-cano`.
    #[doc(hidden)]
    pub fn with_codex_pool_idle_ttl(mut self,idle_ttl:Duration) -> Self {
        self.codex_pool = Arc::new(super::codex_pool::CodexSharedPool::with_backend(idle_ttl,Arc::new(super::codex_pool::RealPoolBackend)));
        self
    }
    /// Interface dos mods: sessão Claude sem terminal aberta aqui vira superfície remota e publica no `Mods`.
    pub fn with_mods(mut self,mods:crate::mods::state::Mods) -> Self { self.mods = Some(mods); self }
    /// A linha de status do ator lê a cota direto do módulo de contas.
    pub fn with_startup(mut self, startup: hangar_core::startup::Readiness) -> Self { self.startup = startup; self }
    pub fn with_accounts(mut self,accounts:crate::accounts::AccountService) -> Self { self.policy = self.policy.with_accounts(accounts); self }
    /// A ponte do plugin que o Claude sem terminal subido aqui recebe no ambiente.
    pub fn with_plugin_bridge(mut self,bridge:crate::session_open::claude::PluginBridge) -> Self { self.policy = self.policy.with_plugin_bridge(bridge); self }
    pub fn with_plugin(mut self, plugin:Arc<crate::plugin::Store>) -> Self { self.plugin = Some(plugin); self }
    pub fn with_terminal_states(mut self, states:Arc<crate::state::published::Published>) -> Self { self.terminal_states=Some(states);self }
    pub fn with_terms(mut self, terms:Arc<dyn crate::runtime::terminal::OpenPanels>) -> Self {self.terms=Some(terms);self}
    /// A troca de agente para o Antigravity prepara a conta como a abertura; sem ele, o preparo é pulado com aviso.
    pub fn with_agent_prep(mut self, prep:Arc<dyn crate::session_open::prep::AgentPrep>) -> Self {self.agent_prep=Some(prep);self}
    pub(super) fn agent_prep(&self) -> Option<Arc<dyn crate::session_open::prep::AgentPrep>> {self.agent_prep.clone()}
    fn terminal_mode_reader(&self) -> crate::terminal_facts::ModeReader {
        let (entries,published,permissions)=(Arc::downgrade(&self.entries),self.terminal_states.clone(),self.permissions.clone());
        Arc::new(move |name| {
            let (entries,published,permissions)=(entries.clone(),published.clone(),permissions.clone());
            Box::pin(async move {
                let entries=entries.upgrade().ok_or(crate::terminal_input::ServiceError("terminal_mode_unavailable"))?;
                let (mut source,terminal,live)={
                    let entries=entries.lock().await;
                    let mut matches=entries.iter().filter(|(_,entry)|entry.name==name && entry.provider=="claude");
                    let Some((key,entry))=matches.next() else {return Ok(None)};
                    if matches.next().is_some() {return Err(crate::terminal_input::ServiceError("terminal_mode_ambiguous"));}
                    if entry.mode_source.binding.key!=*key || entry.mode_source.binding.generation!=entry.generation || entry.mode_source.binding.conversation.is_empty() {
                        return Err(crate::terminal_input::ServiceError("terminal_mode_binding_changed"));
                    }
                    (entry.mode_source.clone(),matches!(&entry.handle,EntryHandle::Terminal {..}),entry.live.clone())
                };
                let declared=source.clone();
                if !terminal {
                    let current=live.borrow().clone().filter(|state|state.error.is_none()).ok_or(crate::terminal_input::ServiceError("terminal_mode_unavailable"))?;
                    let binding=current.binding.clone().filter(|binding|binding.key==source.binding.key && binding.generation==source.binding.generation && !binding.conversation.is_empty()).ok_or(crate::terminal_input::ServiceError("terminal_mode_binding_changed"))?;
                    source.transcript=source.transcript.with_file_name(format!("{}.jsonl",binding.conversation));
                    source.binding=binding;
                }
                let confirmed=match &permissions {
                    Some(memory)=>memory.lock().map_err(|_|crate::terminal_input::ServiceError("terminal_mode_unavailable"))?
                        .confirmed(&source.binding.conversation).map_err(crate::terminal_input::ServiceError)?,
                    None=>return Err(crate::terminal_input::ServiceError("terminal_mode_unavailable")),
                };
                // Base suposta (primeira leitura já em `plan`) não decide: vale o transcript ou o modo de abertura,
                // como o `session_non_plan_mode` do Python.
                let known=match &permissions {Some(memory)=>memory.lock().map_err(|_|crate::terminal_input::ServiceError("terminal_mode_unavailable"))?.base_known(&source.binding.conversation),None=>true};
                match confirmed.clone() {
                    Some(mode) if mode.current=="plan" && !known=>{},
                    Some(mode)=>source.confirmed=Some(if mode.current=="plan" {mode.previous_non_plan} else {mode.current}),
                    None if terminal=>if let Some(state)=published.as_ref().and_then(|published|published.get(&name,Some(&source.binding.conversation))) {
                        if state.problema.is_some() {return Err(crate::terminal_input::ServiceError("terminal_mode_unavailable"));}
                        source.confirmed=state.claude_permission_mode.clone().filter(|mode|!mode.is_empty() && mode!="plan")
                            .or_else(||state.claude_previous_non_plan.clone().filter(|mode|!mode.is_empty() && mode!="plan"));
                    },
                    None=>{
                        let current=live.borrow().clone().filter(|state|state.error.is_none()).ok_or(crate::terminal_input::ServiceError("terminal_mode_unavailable"))?;
                        let binding=current.binding.as_ref().filter(|binding|binding.key==source.binding.key && binding.generation==source.binding.generation && !binding.conversation.is_empty()).ok_or(crate::terminal_input::ServiceError("terminal_mode_binding_changed"))?;
                        if binding.conversation!=source.binding.conversation {return Err(crate::terminal_input::ServiceError("terminal_mode_binding_changed"));}
                        source.confirmed=current.public_state["claude_permission_mode"].as_str().filter(|mode|!mode.is_empty() && *mode!="plan")
                            .or_else(||current.public_state["claude_previous_non_plan"].as_str().filter(|mode|!mode.is_empty() && *mode!="plan"))
                            .map(str::to_owned).or(source.confirmed);
                    },
                }
                let entries=entries.lock().await;
                if !entries.get(&source.binding.key).is_some_and(|entry|entry.name==name && entry.generation==source.binding.generation && entry.mode_source.binding==declared.binding && entry.mode_source.transcript==declared.transcript) {
                    return Err(crate::terminal_input::ServiceError("terminal_mode_binding_changed"));
                }
                if !terminal && live.borrow().as_ref().and_then(|state|state.binding.as_ref())!=Some(&source.binding) {return Err(crate::terminal_input::ServiceError("terminal_mode_binding_changed"));}
                let fresh=permissions.as_ref().ok_or(crate::terminal_input::ServiceError("terminal_mode_unavailable"))?
                    .lock().map_err(|_|crate::terminal_input::ServiceError("terminal_mode_unavailable"))?
                    .confirmed(&source.binding.conversation).map_err(crate::terminal_input::ServiceError)?;
                if fresh!=confirmed {return Err(crate::terminal_input::ServiceError("terminal_mode_binding_changed"));}
                Ok(Some(source))
            })
        })
    }
    /// Classe do recado (`bypass`/`prompting`) para o Python, que não guarda mais a memória de modo: a do
    /// remetente quando é sessão aberta aqui, senão a do alvo. `None`: nenhum modo confirmado; o Python cai
    /// no transcript e na conta, como antes.
    pub(crate) async fn message_class(&self,sender:Option<&str>,target:&str) -> Result<&'static str,RuntimeError> {
        let read=self.terminal_mode_reader();
        let class=|mode:&str| if mode.to_ascii_lowercase().contains("bypass") {"bypass"} else {"prompting"};
        // Leitura que falha é erro com código, nunca o Python recalculando com o Rust de pé.
        if let Some(sender)=sender && let Some(source)=read(sender.to_owned()).await.map_err(|e|failure(e.0))?
            && let Some(mode)=source.confirmed {return Ok(class(&mode));}
        let source=read(target.to_owned()).await.map_err(|e|failure(e.0))?.ok_or_else(||failure("runtime_binding"))?;
        if let Some(mode)=source.confirmed {return Ok(class(&mode));}
        let (agent,config)=self.launch_facts_of(target).await.ok_or_else(||failure("terminal_account_mode_unavailable"))?;
        let transcript=source.transcript.clone();
        let mode=tokio::task::spawn_blocking(move||crate::terminal_facts::unconfirmed_mode(&transcript,agent,&config)).await
            .map_err(|_|failure("terminal_mode_unavailable"))?.map_err(|e|failure(e.0))?;
        Ok(class(&mode))
    }
    /// Agente com terminal (o argv dele traz o modo de abertura) e pasta da conta da sessão aberta aqui (sem
    /// a gravada, a padrão do Claude). Sem terminal o modo de abertura já vem confirmado do sidecar.
    async fn launch_facts_of(&self,name:&str) -> Option<(Option<u32>,std::path::PathBuf)> {
        let entries=self.entries.lock().await;
        let entry=entries.values().find(|entry|entry.name==name)?;
        match &entry.handle {
            EntryHandle::Terminal {target,..}=>Some((Some(target.metadata.agent_pid),target.metadata.config_dir.clone())),
            EntryHandle::Headless(_)=>entry.runtime_target.as_ref().and_then(|target|target.metadata["config_dir"].as_str().map(std::path::PathBuf::from))
                .or_else(||std::env::home_dir().map(|home|home.join(".claude"))).map(|config|(None,config)),
            EntryHandle::CodexTerminal {..}|EntryHandle::OtherTerminal {..}=>None,
        }
    }
    /// Vínculo e metadados do terminal, sem enviar um pedido ao ator ocupado.
    pub async fn terminal_target(&self,name:&str)->Result<Option<super::terminal::TerminalTarget>,RuntimeError> {
        let entries=self.entries.lock().await;let mut matches=entries.iter().filter(|(_,entry)|entry.name==name);
        let Some((key,entry))=matches.next() else {return Ok(None)};
        if matches.next().is_some() {return Err(failure("runtime_binding"));}
        match &entry.handle {
            EntryHandle::Terminal {target,..} if target.key==*key && target.generation==entry.generation && target.binding.generation==entry.generation && target.binding.name==name=>Ok(Some(target.clone())),
            EntryHandle::Terminal {..}=>Err(failure("runtime_binding")),_=>Ok(None),
        }
    }
    pub async fn interaction_binding_readonly(&self,name:&str)->Result<crate::interactions::InteractionBinding,RuntimeError> {
        self.interaction_binding_checked(name).await.map_err(|_|failure("runtime_binding"))
    }
    /// O mesmo vínculo; o erro diz qual conferência recusou (causa fechada de `WARN_CAUSES`).
    pub async fn interaction_binding_checked(&self,name:&str)->Result<crate::interactions::InteractionBinding,&'static str> {
        let entries=self.entries.lock().await;let mut matches=entries.iter().filter(|(_,entry)|entry.name==name);
        let (key,entry)=matches.next().ok_or("no_runtime_entry")?;
        if matches.next().is_some() {return Err("unbound_duplicate_name");}
        checked_binding(key,entry)
    }
    /// O vínculo da entrada da chave, pelas conferências do `interaction_binding_readonly`; o erro diz qual falhou
    /// (causa de `events::HEALTH`). `None`: sem entrada.
    pub async fn entry_binding(&self,key:&str)->Option<Result<crate::interactions::InteractionBinding,&'static str>> {
        let entries=self.entries.lock().await;let entry=entries.get(key)?;
        if entry.provider!="claude" {return Some(Err("unbound_other_provider"));}
        if entries.values().filter(|other|other.name==entry.name).count()>1 {return Some(Err("unbound_duplicate_name"));}
        Some(checked_binding(key,entry))
    }
    /// Transcript da conversa vigente do Claude, conferido sob a mesma trava do vínculo: a medida de
    /// contexto do plugin nunca cai no arquivo de outra vida nem no metadado do boot.
    pub async fn context_transcript(&self,name:&str)->Result<(crate::interactions::InteractionBinding,std::path::PathBuf),RuntimeError> {
        let entries=self.entries.lock().await;let mut matches=entries.iter().filter(|(_,entry)|entry.name==name);
        let (key,entry)=matches.next().ok_or_else(||failure("runtime_binding"))?;
        if matches.next().is_some() {return Err(failure("runtime_binding"));}
        if entry.provider!="claude" {return Err(failure("runtime_provider"));}
        match &entry.handle {
            EntryHandle::Terminal {target,..}=> {
                if target.key!=*key || target.generation!=entry.generation || target.binding.generation!=entry.generation || target.binding.name!=name || target.binding.conversation.is_empty() {return Err(failure("runtime_binding"));}
                Ok((crate::terminal_facts::LocalTerminalFacts::binding(target),target.transcript.clone()))
            },
            EntryHandle::Headless(_)=> {
                let live=entry.live.borrow().clone().filter(|state|state.error.is_none()).ok_or_else(||failure("runtime_binding"))?;
                let binding=live.binding.clone().filter(|binding|binding.key==*key && binding.generation==entry.generation && !binding.conversation.is_empty() && entry.mode_source.binding.key==*key).ok_or_else(||failure("runtime_binding"))?;
                let transcript=entry.mode_source.transcript.with_file_name(format!("{}.jsonl",binding.conversation));
                Ok((binding,transcript))
            },
            EntryHandle::CodexTerminal {..}|EntryHandle::OtherTerminal {..}=>Err(failure("runtime_provider")),
        }
    }
    /// Por que a sessão ficou parada no limite, no estado ao vivo dela. Sem terminal e Codex com terminal o ator
    /// o leva até o próximo turno bom; com terminal (Claude, Antigravity, Kimi) ele fica no canal de estado até
    /// a próxima entrega ou `None`.
    pub async fn show_limit_problem(&self,name:&str,problem:Option<(String,String)>) {
        let handle={
            let entries=self.entries.lock().await;
            let mut matches=entries.values().filter(|entry|entry.name==name && matches!(entry.provider.as_str(),"claude" | "antigravity" | "codex" | "kimi"));
            match (matches.next(),matches.next()) {(Some(entry),None)=>entry.handle.clone(),_=>return}
        };
        match handle {
            EntryHandle::Headless(handle) | EntryHandle::CodexTerminal { handle, .. } => {
                if let Some((code,detail))=problem && let Err(error)=handle.show_problem(&code,Some(detail)).await {
                    tracing::warn!(session=%name,code=%error.code,"o problema do limite não chegou ao estado da sessão");
                }
            }
            EntryHandle::Terminal {..}=>super::terminal_status::publish_limit(&self.terminal_status_sender(name),problem),
            EntryHandle::OtherTerminal { handle, .. } => handle.show_limit_problem(problem).await,
        }
    }
    /// Uma ação na fila durável da sessão viva `name`, pelo ator dela.
    pub async fn queue_action(&self,name:&str,id:String,action:Action)->Result<Value,RuntimeError> {
        let handle={
            let entries=self.entries.lock().await;let mut matches=entries.values().filter(|entry|entry.name==name);
            let entry=matches.next().ok_or_else(||failure("runtime_binding"))?;
            if matches.next().is_some() {return Err(failure("runtime_binding"));}entry.handle.clone()
        };handle.queue(id,action).await
    }
    /// O Claude com terminal sem ator (restaurado depois da adoção da subida) é adotado como na escrita,
    /// pela porta. O sem terminal estacionado não sobe por isto.
    pub async fn adopt_claude_terminal(&self,name:&str)->Result<(),RuntimeError> {
        if self.has_entry(None,name).await {return Ok(());}
        if self.watcher.get().is_none() {return Ok(());}
        let pass=self.ingress.enter(name,Duration::ZERO).await
            .map_err(|_|RuntimeError::new("session_transfer_busy","a sessão está trocando de agente"))?;
        self.adopt_claude_terminal_entered(name,&pass).await
    }
    /// Quem já reteve a vida não readquire ingresso enquanto um fechamento espera esse passe.
    pub(crate) async fn adopt_claude_terminal_entered(&self,name:&str,pass:&super::ingress::IngressPass)->Result<(),RuntimeError> {
        if !pass.protects(&self.ingress,name) {return Err(failure("runtime_ingress_mismatch"));}
        if self.has_entry(None,name).await {return Ok(());}
        let Some(watcher)=self.watcher.get().cloned() else {return Ok(())};
        watcher.adopt_claude(self,name).await.unwrap_or(Ok(()))
    }
    /// O plugin do Claude com terminal sem ator pede (`/pull`) com a conversa dele: sem o registro nativo, é
    /// ela que prova a vida na adoção. Pela porta, como as escritas. `Ok(false)`: não há Claude no pane.
    pub async fn adopt_claude_by_plugin(&self,name:&str,claim:super::claude_terminal::PluginClaim)->Result<bool,RuntimeError> {
        if let Some(provider)=self.entry_provider(name).await {return Ok(provider=="claude");}
        let watcher=self.watcher.get().cloned().ok_or_else(||failure("runtime_binding"))?;
        let _pass=self.ingress.enter(name,Duration::ZERO).await
            .map_err(|_|RuntimeError::new("session_transfer_busy","a sessão está trocando de agente"))?;
        watcher.adopt_claude_claimed(self,name,Some(claim)).await.map_or(Ok(false),|adopted|adopted.map(|()|true))
    }
    /// O alvo do Claude com terminal para conferir o limite de uso no fim do turno; `None`: a sessão é sem
    /// terminal, e quem vê o limite é o ator dela.
    /// Sem alvo, o `limit_switch_no_target` aparece na linha (o canal do nome existe sem ator) até o alvo voltar.
    pub async fn limit_target(&self,name:&str)->Result<Option<super::terminal::TerminalTarget>,RuntimeError> {
        const NO_TARGET:&str="limit_switch_no_target";
        let found=match self.adopt_claude_terminal(name).await {
            Ok(())=>self.terminal_target(name).await,
            Err(error)=>Err(error),
        };
        let sender=self.terminal_status_sender(name);
        match found {
            Ok(Some(target))=>{
                if sender.borrow().limit.as_ref().is_some_and(|(code,_)|code==NO_TARGET) {super::terminal_status::publish_limit(&sender,None);}
                Ok(Some(target))
            }
            Ok(None) if self.has_entry(None,name).await=>Ok(None),
            other=>{
                let cause=other.err().map_or_else(||NO_TARGET.to_owned(),|error|error.code);
                super::terminal_status::publish_limit(&sender,Some((NO_TARGET.to_owned(),cause)));
                Err(failure(NO_TARGET))
            }
        }
    }
    /// O fim de turno do Claude: o aviso de limite no fim do transcript da conversa vigente vai ao vigia.
    pub async fn turn_limit(&self,name:&str,binding:&crate::interactions::InteractionBinding,now:f64)->Result<TurnLimit,RuntimeError> {
        let Some(target)=self.limit_target(name).await? else {return Ok(TurnLimit::NotTerminal)};
        let (live,transcript)=self.context_transcript(name).await?;
        if live!=*binding {return Err(failure("plugin_conversation_mismatch"));}
        let path=transcript.clone();
        let limit=tokio::task::spawn_blocking(move||hangar_limit_switch::file_limit(&path,now)).await
            .map_err(|_|failure("limit_transcript_read_job"))?;
        let sent=limit.clone().is_some_and(|limit|self.usage_limit(LimitHit { name:name.to_owned(),provider:"claude".into(),
            account:Some(target.metadata.config_dir.to_string_lossy().into_owned()),limit }));
        Ok(TurnLimit::Checked { transcript,limit,sent })
    }
    /// A API recusou a conta: a linha leva o login como ficou no disco naquela hora, e a sessão vai ao vigia
    /// com a fila parada, porque o que estiver nela seria recusado também.
    pub fn auth_failed(&self,name:&str,config_dir:Option<std::path::PathBuf>,code:&str) {
        let dir=config_dir.filter(|dir|!dir.as_os_str().is_empty()).unwrap_or_else(||self.codex_environment().claude_base.clone());
        let facts=crate::accounts::claude_refresh::login_facts(&dir);
        let Some(code)=refusal_code(code,&facts,crate::state::monitor::wall_now()) else {
            self.diag.report("rust.claude_policy_unread",name,code,"o Claude caiu sem ler a política da organização, sem prova de login acabado no disco");
            return;
        };
        let mut fields=facts.fields();
        fields["conta_id"]=crate::accounts::claude_config::account_id(&dir).into();
        self.diag.report_with("rust.claude_auth_failed",name,code,"a API recusou o login da conta",fields);
        crate::accounts::claude_refresh::report_login_lost(&dir,&facts,code,Some(name));
        let Some(sink)=self.auth_refusals.get() else {
            self.diag.report("runtime.limit_sink_closed",name,"auth_sink_absent","o vigia da troca de conta não existe; a recusa do login se perdeu");
            return;
        };
        self.limit_holds.lock().unwrap_or_else(|e|e.into_inner()).insert(name.to_owned());
        let hit=AuthHit { name:name.to_owned(),account:Some(dir.to_string_lossy().into_owned()),code:code.to_owned() };
        if sink.send(hit).is_err() {
            self.limit_holds.lock().unwrap_or_else(|e|e.into_inner()).remove(name);
            self.diag.report("runtime.limit_sink_closed",name,"auth_sink_closed","o vigia da troca de conta não recebeu a recusa do login");
        }
    }
    pub async fn drain(&self,name:&str)->Result<Value,RuntimeError> {
        self.adopt_claude_terminal(name).await?;
        self.drain_ready(name).await
    }
    pub(crate) async fn drain_entered(&self,name:&str,pass:&super::ingress::IngressPass)->Result<Value,RuntimeError> {
        self.adopt_claude_terminal_entered(name,pass).await?;
        self.drain_ready(name).await
    }
    async fn drain_ready(&self,name:&str)->Result<Value,RuntimeError> {
        let handle={
            let entries=self.entries.lock().await;let mut matches=entries.values().filter(|entry|entry.name==name);
            let entry=matches.next().ok_or_else(||failure("runtime_binding"))?;
            if matches.next().is_some() {return Err(failure("runtime_binding"));}entry.handle.clone()
        };handle.drain().await
    }
    pub fn plugin(&self) -> Result<&Arc<crate::plugin::Store>,RuntimeError> {
        self.plugin.as_ref().ok_or_else(||failure("plugin_store_unavailable"))
    }
    async fn bind_plugin(&self,name:&str) -> Result<(),RuntimeError> {
        if let Some(plugin) = &self.plugin {
            let binding = self.interaction_binding(name).await?;
            plugin.bind(&binding).map_err(|error|failure(error.0))?;
        }
        Ok(())
    }
    pub fn ingress(&self) -> &super::ingress::IngressGates { &self.ingress }
    pub fn subscribe(&self) -> broadcast::Receiver<RuntimeEvent> { self.events.subscribe() }
    /// Medida do stream do ator (canal `rate`), guardada pela vida para a faixa do hub. Medida malformada
    /// sai com registro no diário (`rate_report`/`first_response_report` do Python) e não toca o estado.
    pub(super) fn record_rate(&self,name:&str,key:&str,generation:u64,data:&Value) {
        let Some(hubs)=self.hubs.get().and_then(crate::side::WeakHubs::upgrade) else {return};
        let Some(measure)=crate::stats::Measure::parse(data) else {
            self.diag.report("runtime.rate_invalid",name,"rate_invalid","medida do stream malformada; descartada");
            return;
        };
        let life=|conversation:&str|crate::interactions::InteractionBinding{key:key.to_owned(),conversation:conversation.to_owned(),generation};
        let rates=hubs.plugin_rates();
        let recorded=match measure {
            crate::stats::Measure::FirstResponse {seconds,conversation}=>rates.record_first_response(&life(&conversation),seconds),
            crate::stats::Measure::Rate {tokens,seconds,conversation}=>rates.record(&life(&conversation),tokens,seconds,crate::state::monitor::wall_now()),
        };
        if let Err(error)=recorded {
            if crate::warn_limit::allow(Some(name),error.0) { tracing::warn!(session=%name,code=error.0,"taxa: medida do ator recusada"); }
        }
    }
    /// Último valor da sessão `name` para o feed do hub; `None` enquanto ela não está aberta aqui.
    pub fn live(&self,name:&str) -> LiveReceiver {
        let mut map = self.live.lock().unwrap_or_else(|e|e.into_inner());
        map.retain(|key,sender|key == name || sender.receiver_count() > 0 || sender.sender_count() > 1 || sender.borrow().is_some());
        map.entry(name.to_owned()).or_insert_with(||tokio::sync::watch::channel(None).0).subscribe()
    }
    /// Estado do envio terminal, sem receber eventos das outras sessões.
    pub fn terminal_status(&self,name:&str) -> super::terminal_status::StatusReceiver {
        // Assinar sob a trava evita que a limpeza confunda o leitor com um publicador novo.
        let mut map=self.terminal_status.lock().unwrap_or_else(|e|e.into_inner());
        map.retain(|key,sender|key==name || sender.receiver_count()>0 || sender.sender_count()>1 || sender.borrow().error.is_some());
        map.entry(name.to_owned()).or_insert_with(||tokio::sync::watch::channel(Default::default()).0).subscribe()
    }
    pub(crate) fn terminal_status_sender(&self,name:&str) -> super::terminal_status::StatusSender {
        let mut map=self.terminal_status.lock().unwrap_or_else(|e|e.into_inner());
        map.retain(|key,sender|key==name || sender.receiver_count()>0 || sender.sender_count()>1 || sender.borrow().error.is_some());
        map.entry(name.to_owned()).or_insert_with(||tokio::sync::watch::channel(Default::default()).0).clone()
    }
    /// Canal do nome, criado na primeira procura (feed ou ator, o que vier antes). Canal vazio e sem
    /// receptor sai do mapa aqui: sem isto o mapa guardaria todo nome que já teve chat aberto. Canal
    /// que um ator já segura (cópia fora do mapa) fica, mesmo vazio: o ator só escreve no primeiro passo.
    fn live_sender(&self,name:&str) -> LiveSender {
        let mut map = self.live.lock().unwrap_or_else(|e|e.into_inner());
        map.retain(|key,sender|key == name || sender.receiver_count() > 0 || sender.sender_count() > 1 || sender.borrow().is_some());
        map.entry(name.to_owned()).or_insert_with(||tokio::sync::watch::channel(None).0).clone()
    }
    pub async fn handle(&self,key:&str,generation:u64) -> Result<RuntimeHandle,RuntimeError> {
        match self.entry(key,generation).await? {EntryHandle::Headless(handle) | EntryHandle::CodexTerminal {handle,..}=>Ok(handle),_=>Err(failure("runtime_provider"))}
    }
    async fn entry(&self,key:&str,generation:u64)->Result<EntryHandle,RuntimeError> {
        self.entries.lock().await.get(key).filter(|entry|entry.generation==generation)
            .map(|entry|entry.handle.clone()).ok_or_else(||failure("runtime_binding"))
    }
    /// Abre a sessão no Rust: trava, fila com `Recover`, conexão ao cano e ator. Responde sem
    /// esperar o `initialize`; o ator o faz e drena a fila quando a sessão fica entregável.
    pub async fn open(&self,target:RuntimeTarget) -> Result<Value,RuntimeError> { self.open_inner(target,None,false).await }
    /// `open` que pode subir o processo: sobe só se o cano gravado não for `Ours` (vivo e da chave).
    pub async fn open_with_launch(&self,target:RuntimeTarget,sidecar_dir:std::path::PathBuf) -> Result<Value,RuntimeError> {
        self.open_inner(target,Some(sidecar_dir),true).await
    }
    /// `open` de sessão cujo processo o Rust administra (religar, reiniciar, encerrar) sem subir agora.
    pub async fn open_managed(&self,target:RuntimeTarget,sidecar_dir:std::path::PathBuf) -> Result<Value,RuntimeError> {
        self.open_inner(target,Some(sidecar_dir),false).await
    }
    /// Abertura que falha fica no canal do hub até a próxima abertura (a mesma regra do `close` com
    /// erro): sem isso o chat mostraria a sessão parada. Geração ou provedor errado é pedido torto,
    /// não a sessão falhando.
    async fn open_inner(&self,target:RuntimeTarget,managed:Option<std::path::PathBuf>,spawn:bool) -> Result<Value,RuntimeError> {
        self.open_inner_with_prepared(target,managed,spawn,None).await
    }
    async fn open_inner_with_prepared(&self,target:RuntimeTarget,managed:Option<std::path::PathBuf>,spawn:bool,prepared:Option<ClaudeLaunchPrep>) -> Result<Value,RuntimeError> {
        let (name,key,claude) = (target.name.clone(),target.key.clone(),target.provider == "claude");
        let sidecars = managed.clone();
        let result = self.open_attempt_with_prepared(target,managed,spawn,prepared).await;
        if let Err(error) = &result && !["runtime_generation","runtime_provider"].contains(&error.code.as_str()) {
            super::actor::mark_live_error(&self.live_sender(&name),&error.code,&error.message);
            // A queda vai ao arquivo da sessão (a próxima vida a mostra); trava ou conta ocupada é passageira.
            if let (true,Some(dir)) = (claude,sidecars) && !["runtime_lease","account_busy"].contains(&error.code.as_str()) {
                let detail:String = format!("{}: {}",error.code,error.message).chars().take(300).collect();
                let patch = [("problema".to_owned(),json!(["headless_nao_subiu",detail]))].into_iter().collect();
                let written = tokio::task::spawn_blocking({let name=name.clone();move||super::codex_sidecar::update_if(&dir,&name,&[("key",Value::from(key))],&patch)}).await;
                if !matches!(written,Ok(Ok(_))) { tracing::warn!(session=%name,code=%error.code,"a falha de subida não foi gravada no arquivo da sessão"); }
            }
        }
        result
    }
    async fn open_attempt_with_prepared(&self,target:RuntimeTarget,managed:Option<std::path::PathBuf>,spawn:bool,prepared:Option<ClaudeLaunchPrep>) -> Result<Value,RuntimeError> {
        self.cancel_lifecycle_name(&target.name).await;
        let barrier=self.barrier(&target.key).await;barrier.cancel();let _guard=barrier.lock().await;
        Box::pin(self.open_headless_locked_with_prepared(target,managed,spawn,true,prepared)).await
    }
    /// `adopt_unreachable`: o cano gravado é um vivo de antes, e se ele não atender o ator nasce religando. Quem
    /// acabou de subir o cano passa `false`: a falha volta para ele desfazer a subida.
    async fn open_headless_locked(&self,target:RuntimeTarget,managed:Option<std::path::PathBuf>,spawn:bool,adopt_unreachable:bool)->Result<Value,RuntimeError> {
        Box::pin(self.open_headless_locked_with_prepared(target,managed,spawn,adopt_unreachable,None)).await
    }
    async fn open_headless_locked_with_prepared(&self,mut target:RuntimeTarget,managed:Option<std::path::PathBuf>,spawn:bool,adopt_unreachable:bool,prepared:Option<ClaudeLaunchPrep>)->Result<Value,RuntimeError> {
        let launch=managed.as_ref().filter(|_|spawn);
        let existing = self.entries.lock().await.get(&target.key).map(|entry|(entry.generation,entry.handle.clone()));
        let handle = if let Some((generation,handle)) = existing {
            if generation != target.generation { return Err(failure("runtime_generation")); }
            match handle {EntryHandle::Headless(handle)=>handle,_=>return Err(failure("runtime_provider"))}
        } else {
        if !["claude","codex","antigravity"].contains(&target.provider.as_str()) || target.binding.versao != 2 { return Err(failure("runtime_provider")); }
        // O Antigravity não lê conta Claude nem Codex: a conta Google é a pasta do sidecar.
        let account_guard = match target.provider.as_str() { "antigravity" => None, provider => Some(runtime_account_guard(provider, &target.metadata).await?) };
        let lease = wait_lease(&target.lease_path).await?;
        let store = open_store(&target.state_path,&target.projection_dir,&target.key,target.generation,&target.name,lease.clone()).await?;
        let mut metadata = target.metadata.clone();
        if let Some(fields) = store.state().runtime_state["view"].as_object() {
            if fields.get("conversation").is_some_and(|conversation|conversation == &metadata[conversation_field(&target.provider)]) {
                // O modo do Antigravity é o do sidecar: a volta do terminal grava lá o do rodapé, e a vista salva é da vida anterior.
                let sidecar_owns = |key:&str|target.provider == "antigravity" && matches!(key,"permission_mode"|"mode");
                for (key,value) in fields { if key != "public_state" && !sidecar_owns(key) { metadata[key] = value.clone(); } }
            }
        }
        let queue = QueueActor::start(store,lease);
        let shared_recorded = super::codex_pool::is_shared_cano(&target.metadata["cano"]);
        // A bancada limpa leva `-c` próprias, que valem para o processo inteiro: app-server só dela.
        let use_codex_pool = launch.is_some()
            && super::codex_launch::shared_pool(&target.provider,&target.metadata,super::codex_pool::enabled())
            && !(target.binding.pid != 0
                && !shared_recorded
                && {
                    let (pid,key) = (target.binding.pid,target.key.clone());
                    tokio::task::spawn_blocking(move||process::liveness(pid,&key)==process::Liveness::Ours).await.unwrap_or(false)
                });
        let attach_managed_pool = target.provider == "codex" && launch.is_none() && shared_recorded;
        let (launched_cano, connection, fresh): (Result<Option<process::Cano>,RuntimeError>, Option<super::actor::RuntimeConnection>, bool) = if let Some(sidecar_dir) = launch.filter(|_| use_codex_pool) {
            let known_threads = super::codex_pool::known_threads_from_meta(&metadata);
            // Na heap: o pool, a subida do cano e a captura do Claude juntos estouram a pilha do worker no build de debug.
            match Box::pin(acquire_codex_pool(&self.policy,&self.codex_pool,&mut target,sidecar_dir,&known_threads,false,true)).await {
                Ok(outcome) => (Ok(None), Some(super::actor::RuntimeConnection::PooledCodex(outcome.connection)), outcome.fresh_thread),
                Err(error) => {
                    if let Err(stop) = queue.shutdown().await {
                        tracing::warn!(key=%target.key,code=%error.code,stop=?stop.kind(),"fila não fechou depois da falha ao adquirir pool Codex");
                    }
                    return Err(error);
                }
            }
        } else if attach_managed_pool {
            // `open_managed` (`launch: None`) sobre cano compartilhado existente precisa anexar pelo multiplexador
            // sem disparar spawn nem abrir conexão direta que derrubaria outras sessões do mesmo pool.
            let known_threads = super::codex_pool::known_threads_from_meta(&metadata);
            let dir = managed.clone().unwrap_or_else(|| super::codex_sidecar::dir(&self.policy.codex_environment().home));
            let fallback_key = {
                let (base, d, mut m) = (self.policy.codex_environment(), dir.clone(), target.metadata.clone());
                if let Value::Object(fields) = &mut m {
                    fields.insert("name".into(), json!(target.name));
                    fields.insert("key".into(), json!(target.key));
                }
                tokio::task::spawn_blocking(move || super::codex_launch::pool_launch_env(&base, &d, &m).ok().map(|(k, _)| k))
                    .await
                    .ok()
                    .flatten()
            };
            match Box::pin(self.codex_pool.attach_existing(&target.metadata["cano"], &target.binding, &dir, &known_threads, fallback_key)).await {
                Ok(outcome) => (Ok(None), Some(super::actor::RuntimeConnection::PooledCodex(outcome.connection)), outcome.fresh_thread),
                Err(error) => {
                    if let Err(stop) = queue.shutdown().await {
                        tracing::warn!(key=%target.key,code=%error.code,stop=?stop.kind(),"fila não fechou depois da falha ao anexar pool Codex");
                    }
                    return Err(error);
                }
            }
        } else {
            // Escape `HANGAR_CODEX_SHARED_POOL=0` sobre sessão com cano compartilhado sobrevivente:
            // descarrega com confirmação a thread no pool antigo antes de subir um processo dedicado.
            if target.provider == "codex" && let Some(sidecar_dir) = launch && !super::codex_pool::enabled() && shared_recorded {
                let known_threads = super::codex_pool::known_threads_from_meta(&metadata);
                if let Err(error) = self.codex_pool.unsubscribe_surviving_shared(&target.metadata["cano"], sidecar_dir, &known_threads).await {
                    if let Err(stop) = queue.shutdown().await {
                        tracing::warn!(key=%target.key,code=%error.code,stop=?stop.kind(),"fila não fechou depois da falha ao migrar do pool Codex");
                    }
                    return Err(error);
                }
                target.binding.pid = 0;
            }
            // Depois da fila: o `session.patch_meta` do Python lê o estado dela.
            let launched = match &launch {
                Some(sidecar_dir)=>Box::pin(launch_if_needed_with_prep(&self.policy,&mut target,sidecar_dir,prepared)).await,
                None=>Ok(None),
            };
            let (launched_cano, connection) = match launched {
                Err(error)=>(Err(error.clone()), Err(error)),
                Ok(Some((cano, connection)))=>(Ok(Some(cano)), Ok(connection)),
                Ok(None)=>(Ok(None), cano::connect(&target.binding).await),
            };
            // Cano vivo da chave (não o subido aqui) que não atendeu: o ator nasce religando a ele, nunca sem ator.
            let adopted_live = adopt_unreachable && connection.is_err() && target.provider == "claude" && matches!(launched_cano,Ok(None)) && {
                let (pid,key) = (target.binding.pid,target.key.clone());
                tokio::task::spawn_blocking(move||process::liveness(pid,&key)==process::Liveness::Ours).await.unwrap_or(false)
            };
            let connection = match connection {
                Ok(connection)=>Some(super::actor::RuntimeConnection::Cano(connection)),
                Err(error) if adopted_live=>{
                    tracing::info!(key=%target.key,session=%target.name,code=%error.code,"cano vivo não atendeu a abertura; o ator nasce religando");
                    None
                },
                Err(error)=>{
                    if let Err(stop) = queue.shutdown().await {
                        tracing::warn!(key=%target.key,code=%error.code,stop=?stop.kind(),"fila não fechou depois da falha ao conectar no cano");
                    }
                    // Só o cano subido nesta chamada morre: um vivo de antes pode estar no meio de um turno.
                    if let (Ok(Some(cano)),Some(sidecar_dir)) = (launched_cano,launch) { discard(&target,&cano,sidecar_dir).await; }
                    return Err(error);
                },
            };
            let fresh = matches!(launched_cano,Ok(Some(_)));
            (launched_cano, connection, fresh)
        };
        // A vista gravada é do processo anterior: com ela o novo nunca recebe o `initialize`.
        if fresh { metadata["initialized"] = json!(false); metadata["ready"] = json!(false); }
        metadata["cwd"] = target.metadata["cwd"].clone();
        metadata["cano"] = target.metadata["cano"].clone();
        let epoch_s = SystemTime::now().duration_since(UNIX_EPOCH).map(|d|d.as_secs_f64()).unwrap_or(0.0);
        let revision = self.revisions.lock().await.entry(target.key.clone()).or_insert_with(||Arc::new(AtomicU64::new(0))).clone();
        let mut engine = RuntimeEngine::new(&target.provider,metadata,target.generation,ClockSample { monotonic_s:0.0,epoch_s })?
            .with_policy(self.policy.clone()).with_publisher(self.events.clone()).with_revision(revision);
        if let Some(store) = &self.interactions { engine = engine.with_interactions(target.key.clone(),store.clone())?; }
        engine.set_fresh_process(fresh);
        let claude_recipe=if target.provider=="claude" {
            let procs=self.processes.clone();
            let sid=target.metadata["session_id"].as_str().ok_or_else(||failure("lifecycle_conversation"))?.to_owned();
            let root_pid=i64::from(target.binding.pid);
            let snapshot_pid=match &connection { Some(super::actor::RuntimeConnection::Cano(c))=>Some(i64::from(c.snapshot.pid)), _=>None }.filter(|pid|*pid>0);
            // Em motor o filho do cano é o `hangar-engine` até o exec virar o `claude`, e o cano já escuta antes.
            let deadline=tokio::time::Instant::now()+Duration::from_secs(15);
            let captured=loop {
                let (procs_run, sid_run)=(procs.clone(), sid.clone());
                let attempt=tokio::task::spawn_blocking(move || {
                    // Caminho rápido: o cano já devolveu o pid direto do filho no `CanoSnapshot`;
                    // lê só o cano e esse pid, sem varrer a tabela inteira de processos do SO.
                    if let Some(agent_pid)=snapshot_pid
                        && let Some(found)=super::claude_relaunch::Recipe::capture_direct(procs_run.as_ref(),root_pid,agent_pid,false) {
                        return Ok(found);
                    }
                    super::lifecycle::launched_agent_recipe(procs_run.as_ref(),root_pid,&sid_run)
                }).await.map_err(|_|failure("lifecycle_process_read"))?;
                match attempt {
                    Err(error) if error.code=="relaunch_agent_identity" && tokio::time::Instant::now()<deadline=>tokio::time::sleep(Duration::from_millis(50)).await,
                    found=>break found,
                }
            };
            let (mut recipe,argv_sid)=match captured {
                Ok(found)=>found,
                Err(error)=>{
                    let held=match &connection { Some(super::actor::RuntimeConnection::Cano(cano))=>Some((cano.snapshot.saiu.is_some(),cano.snapshot.stderr_tail.clone())), _=>None };
                    if let Err(stop) = queue.shutdown().await {
                        tracing::warn!(key=%target.key,code=%error.code,stop=?stop.kind(),"fila não fechou depois de não achar o claude do cano");
                    }
                    drop(connection);
                    // O Claude que morre logo na partida sai antes de ser achado: a recusa vem do stderr que o cano guardou,
                    // num retrato novo se a queda veio depois da conexão. Só com a saída registrada: o cano vivo adotado
                    // guarda linhas de logins antigos.
                    if let Some((exited,tail))=held {
                        let tail=if exited { Some(tail) } else {
                            match tokio::time::timeout(Duration::from_secs(2),cano::connect(&target.binding)).await {
                                Ok(Ok(fresh))=>fresh.snapshot.saiu.is_some().then(||fresh.snapshot.stderr_tail.clone()),
                                Ok(Err(fail))=>{ tracing::debug!(key=%target.key,code=%fail.code,"retrato novo do cano indisponível; a recusa de login não é lida"); None },
                                Err(_)=>{ tracing::debug!(key=%target.key,"retrato novo do cano sem resposta; a recusa de login não é lida"); None },
                            }
                        };
                        if let Some(refusal)=tail.as_deref().and_then(hangar_claude_engine::crash_refusal) {
                            self.auth_failed(&target.name,target.metadata["config_dir"].as_str().map(PathBuf::from),refusal);
                        }
                    }
                    if let (Ok(Some(cano)),Some(sidecar_dir)) = (launched_cano,launch) { discard(&target,&cano,sidecar_dir).await; }
                    return Err(error);
                },
            };
            // Sem conexão não há retrato para conferir; a conversa que ele trouxer ao religar passa pela troca de conversa do ator.
            if argv_sid!=sid && matches!(&connection, Some(super::actor::RuntimeConnection::Cano(connection)) if !connection.snapshot.init.as_ref().and_then(|raw|serde_json::from_str::<Value>(raw).ok()).is_some_and(|event|event["session_id"]==sid)) {
                drop(connection);
                if let Err(stop) = queue.shutdown().await {
                    tracing::warn!(key=%target.key,code="relaunch_conversation",stop=?stop.kind(),"fila não fechou depois de divergência de conversa do cano");
                }
                if let (Ok(Some(cano)),Some(sidecar_dir)) = (launched_cano,launch) { discard(&target,&cano,sidecar_dir).await; }
                return Err(failure("relaunch_conversation"));
            }
            recipe.preserve_settings(target.state_path.parent().ok_or_else(||failure("relaunch_settings_copy"))?)?;
            Some(Arc::new(recipe))
        } else {None};
        let adopted_birth=claude_recipe.as_ref().map(|recipe|recipe.root_identity().map(|(_,birth)|birth)).transpose()?;
        if matches!(target.provider.as_str(),"codex" | "antigravity") && let Some(sidecar_dir) = &managed { engine = engine.with_launch(LaunchConfig { sidecar_dir:sidecar_dir.clone(),backoff:self.respawn_base }); }
        if let Some(mods) = &self.mods { engine = engine.with_mods(mods.clone()); }
        engine = engine.with_live(self.live_sender(&target.name)).with_lifecycle(self.self_ref.get().cloned())
            .with_codex_pool(self.codex_pool.clone())
            .with_cano_birth(adopted_birth).with_reconnect_waits(self.reconnect_waits.normal.clone(),self.reconnect_waits.pending.clone(),self.reconnect_waits.stall)
            .with_cano_check(self.reconnect_waits.check).with_output_lost(self.reconnect_waits.output_lost);
        // Dono único dos pedidos dos apps até o `close` (S9). Só o Claude tem superfície. Registrado antes
        // de a tarefa do ator existir: a primeira faixa publicada já encontra a sessão no `Mods`.
        // A vida no `Mods` é única no servidor; o processo é a chave durável mais o cano, que o renomear mantém.
        let life = engine.mods_life();
        let attach = |handle:&RuntimeHandle| {
            if target.provider == "claude" && let Some(mods) = &self.mods {
                let process = format!("{}:{}:{}",target.key,target.binding.pid,target.binding.escuta);
                mods.attach_process(&target.name,&process,life,Arc::new(handle.clone()));
            }
        };
        let handle = match connection {
            Some(connection)=>RuntimeActor::spawn_with(target.clone(),queue,connection,engine,attach),
            None=>RuntimeActor::spawn_unconnected_with(target.clone(),queue,engine,attach),
        };
        if let Ok(mut parked)=self.barrier(&target.key).await.parked.lock() {*parked=None;}
        self.entries.lock().await.insert(target.key.clone(),Entry { generation:target.generation,handle:EntryHandle::Headless(handle.clone()),
            lease_path:target.lease_path.clone(),name:target.name.clone(),mods_life:life,provider:target.provider.clone(),account_key:account_guard.as_ref().map(|guard|guard.key.clone()),relaunch:claude_recipe,settings_owner:None,
            mode_source:crate::terminal_facts::ModeSource {binding:crate::interactions::InteractionBinding {key:target.key.clone(),generation:target.generation,conversation:target.metadata[conversation_field(&target.provider)].as_str().unwrap_or("").into()},transcript:target.transcript.clone(),confirmed:target.metadata["permission_mode"].as_str().filter(|mode|*mode!="plan").map(str::to_owned)},
            live:self.live_sender(&target.name),runtime_target:(target.provider=="claude").then(||target.clone()),
            cano_birth:adopted_birth,auto_respawn:managed.as_ref().filter(|_|target.provider=="claude").map(|_|self.respawn_base),respawn_inflight:false });
        handle
        };
        let snapshot = match handle.snapshot().await {
            Ok(snapshot) if snapshot["error"].is_null() && snapshot["view"]["alive"] != false=>snapshot,
            result=>{
                // Ator morto ou cano já saído: fecha agora, senão a entrada presa responderia ao próximo `open`.
                let error = match result {
                    Err(error)=>error,
                    Ok(snapshot)=>snapshot["error"].as_str().map_or_else(||failure("cano_exited"),|code|RuntimeError::new(code,"ator do runtime terminou ao abrir")),
                };
                if let Err(close) = self.close_locked(&target.key,target.generation,false).await {
                    tracing::warn!(key=%target.key,code=%close.code,"sessão não fechou depois de abrir com erro");
                }
                return Err(error);
            }
        };
        if target.provider == "claude" { self.bind_plugin(&target.name).await?; }
        Ok(json!({"opened":true,"instance":self.instance,"key":target.key,"generation":target.generation,"state":snapshot}))
    }
    /// Adota o app-server do Codex com terminal: confere endereço local, conversa e pid, abre a fila sob a
    /// trava e liga o ator ao WebSocket. Quem chama é a vigia (`codex_terminal::Watcher`); nada sobe aqui.
    pub async fn open_codex_terminal(&self,target:CodexTerminalTarget) -> Result<Value,RuntimeError> {
        let name = target.name.clone();
        let result = self.open_codex_terminal_attempt(target).await;
        if let Err(error) = &result && !["runtime_generation","runtime_provider"].contains(&error.code.as_str()) {
            super::actor::mark_live_error(&self.live_sender(&name),&error.code,&error.message);
        }
        result
    }
    async fn open_codex_terminal_attempt(&self,target:CodexTerminalTarget) -> Result<Value,RuntimeError> {
        let barrier = self.barrier(&target.key).await;
        let _guard = barrier.lock().await;
        let existing = self.entries.lock().await.get(&target.key).map(|entry|(entry.generation,entry.handle.clone()));
        let handle = match existing {
            Some((generation,EntryHandle::CodexTerminal { target:old,handle,.. })) if generation == target.generation && old.same_life(&target)=>{
                // Mesma vida, mas o app-server pode ter morrido: responder `opened` com um ator desconectado para
                // sempre esconderia isso. Quem fecha e adota a vida nova é a vigia.
                super::codex_terminal::verify(&target).await?;
                handle
            },
            Some(_)=>return Err(failure("runtime_generation")),
            None=>{
                super::codex_terminal::verify(&target).await?;
                let account_guard = runtime_account_guard("codex",&target.metadata).await?;
                let lease = wait_lease(&target.lease_path).await?;
                let store = open_store(&target.state_path,&target.projection_dir,&target.key,target.generation,&target.name,lease.clone()).await?;
                let runtime = target.runtime_target();
                let mut metadata = runtime.metadata.clone();
                if let Some(fields) = store.state().runtime_state["view"].as_object() {
                    if fields.get("conversation").is_some_and(|conversation|conversation == &metadata["thread_id"]) {
                        for (key,value) in fields { if key != "public_state" && key != "headless" { metadata[key] = value.clone(); } }
                    }
                }
                let queue = QueueActor::start(store,lease);
                let token = { let meta = target.metadata.clone(); tokio::task::spawn_blocking(move||super::codex_sidecar::ws_token(&meta)).await.ok().flatten() };
                let connection = match super::websocket::WebSocketConnection::connect_with(&target.endpoint,token.as_deref()).await {
                    Ok(connection)=>connection,
                    Err(error)=>{
                        if let Err(stop) = queue.shutdown().await {
                            tracing::warn!(key=%target.key,code=%error.code,stop=?stop.kind(),"fila não fechou depois da falha ao conectar no app-server");
                        }
                        return Err(error);
                    }
                };
                let epoch_s = SystemTime::now().duration_since(UNIX_EPOCH).map(|d|d.as_secs_f64()).unwrap_or(0.0);
                let revision = self.revisions.lock().await.entry(target.key.clone()).or_insert_with(||Arc::new(AtomicU64::new(0))).clone();
                let mut engine = RuntimeEngine::new("codex",metadata,target.generation,ClockSample { monotonic_s:0.0,epoch_s })?
                    .with_policy(self.policy.clone()).with_publisher(self.events.clone()).with_revision(revision);
                if let Some(store) = &self.interactions { engine = engine.with_interactions(target.key.clone(),store.clone())?; }
                engine = engine.with_live(self.live_sender(&target.name)).with_lifecycle(self.self_ref.get().cloned());
                let cell = AdoptionCell::new(&target.endpoint,target.app_pid).with_lifecycle(self.codex_wake.clone(),target.sidecar_life());
                let adoption = Adoption { endpoint:target.endpoint.clone(),token,app_pid:target.app_pid,cell:cell.clone() };
                let handle = RuntimeActor::spawn_adopted(runtime,queue,connection,engine,adoption);
                self.entries.lock().await.insert(target.key.clone(),Entry { generation:target.generation,
                    handle:EntryHandle::CodexTerminal { target:Box::new(target.clone()),handle:handle.clone(),cell },
                    lease_path:target.lease_path.clone(),name:target.name.clone(),mods_life:0,provider:"codex".into(),account_key:Some(account_guard.key.clone()),relaunch:None,settings_owner:None,
                    mode_source:crate::terminal_facts::ModeSource {binding:crate::interactions::InteractionBinding {key:target.key.clone(),generation:target.generation,conversation:target.thread_id.clone()},transcript:target.transcript.clone().unwrap_or_default(),confirmed:None},
                    live:self.live_sender(&target.name),runtime_target:None,cano_birth:None,auto_respawn:None,respawn_inflight:false });
                // O estado passa a sair do feed do runtime; o pane segue presente.
                self.mark_codex_owner(&target.name,&target.key,target.generation,true);
                handle
            }
        };
        let snapshot = match handle.snapshot().await {
            Ok(snapshot) if snapshot["error"].is_null()=>snapshot,
            result=>{
                let error = match result {
                    Err(error)=>error,
                    Ok(snapshot)=>snapshot["error"].as_str().map_or_else(||failure("runtime_closed"),|code|RuntimeError::new(code,"ator do runtime terminou ao abrir")),
                };
                if let Err(close) = self.close_locked(&target.key,target.generation,false).await {
                    tracing::warn!(key=%target.key,code=%close.code,"sessão não fechou depois de abrir com erro");
                }
                return Err(error);
            }
        };
        Ok(json!({"opened":true,"instance":self.instance,"key":target.key,"generation":target.generation,"state":snapshot}))
    }
    pub async fn open_terminal(&self,target:super::terminal::TerminalTarget)->Result<Value,RuntimeError> {
        // O mesmo pane com outra chave seriam dois atores escrevendo no mesmo terminal.
        let twin=self.entries.lock().await.values().any(|e|e.name==target.name && matches!(&e.handle,EntryHandle::Terminal {target:old,..}
            if old.key!=target.key && old.binding.pane==target.binding.pane && old.binding.created==target.binding.created));
        if twin {return Err(failure("runtime_binding"));}
        let barrier=self.barrier(&target.key).await; let _guard=barrier.lock().await;
        self.open_terminal_locked(target).await
    }
    async fn open_terminal_locked(&self,target:super::terminal::TerminalTarget)->Result<Value,RuntimeError> {
        let existing=self.entries.lock().await.get(&target.key).map(|e|(e.generation,e.handle.clone(),e.mods_life));
        let handle=match existing {
            // A mesma vida, descrita pelo Rust (adoção) ou pelo Python (texto que nasce lá): o pane, a
            // conversa, o agente e a fila são os mesmos; a impressão digital e o programa do multiplexador
            // podem ser escritos de outro jeito.
            Some((generation,EntryHandle::Terminal {target:old,handle},life)) if generation==target.generation && same_terminal_life(&old,&target)=>{
                // Reabertura da mesma vida: se o nome saiu do `Mods`, a sessão volta a ser ligada, na vida da
                // entrada, que é a que o `close` esquece. Nome com outra vida fica com ela: é uma sessão mais
                // nova e viva, e tomá-lo a deixaria sem dono e sem o nome de nascimento.
                if let Some(mods)=&self.mods && life!=0 && mods.life(&target.name).is_none() {
                    attach_terminal_mods(mods,&target,&handle,life).await;
                }
                handle
            },
            Some(_)=>return Err(failure("runtime_generation")),
            None=>{
                let lease=wait_lease(&target.lease_path).await?;
                let store=open_store(&target.state_path,&target.projection_dir,&target.key,target.generation,&target.name,lease.clone()).await?;
                let revision=self.revisions.lock().await.entry(target.key.clone()).or_insert_with(||Arc::new(AtomicU64::new(0))).clone();
                if let Some(interactions) = &self.interactions {
                    interactions.bind(&crate::interactions::InteractionBinding { key:target.key.clone(),conversation:target.binding.conversation.clone(),generation:target.generation })
                        .map_err(crate::interactions::runtime_error)?;
                }
                // A âncora nasce com o executor, que a lê, e passa ao elo pelo `handle`, também na reabertura.
                let options=super::terminal::TerminalOptions {lifecycle:self.self_ref.get().cloned(),permissions:self.permissions.clone(),interactions:self.interactions.clone(),plugin:self.plugin.clone(),mode_facts:Some(self.terminal_mode_reader()),terms:self.terms.clone(),pool:self.terminal_pool.clone(),anchor:super::terminal::ModsAnchor::default(),status:Some(self.terminal_status_sender(&target.name)),..Default::default()};
                let handle=super::terminal::TerminalActor::spawn(target.clone(),QueueActor::start(store,lease),self.policy.clone(),options,self.events.clone(),revision);
                // A vida no `Mods` é única no servidor (`new_life`).
                let life=match &self.mods {
                    Some(mods)=>{
                        let life=mods.new_life();
                        attach_terminal_mods(mods,&target,&handle,life).await;
                        life
                    },
                    None=>0,
                };
                self.entries.lock().await.insert(target.key.clone(),Entry {generation:target.generation,handle:EntryHandle::Terminal {target:target.clone(),handle:handle.clone()},lease_path:target.lease_path.clone(),name:target.name.clone(),mods_life:life,provider:"claude".into(),account_key:None,relaunch:None,settings_owner:None,
                    mode_source:crate::terminal_facts::ModeSource {binding:crate::terminal_facts::LocalTerminalFacts::binding(&target),transcript:target.transcript.clone(),confirmed:None},live:self.live_sender(&target.name),runtime_target:None,cano_birth:None,auto_respawn:None,respawn_inflight:false});handle
            }
        };
        let snapshot=handle.snapshot().await?;
        self.bind_plugin(&target.name).await?;
        Ok(json!({"opened":true,"instance":self.instance,"key":target.key,"generation":target.generation,"state":snapshot}))
    }
    /// Fecha a sessão no Rust: o ator para e solta a trava; o cano segue vivo.
    pub async fn close(&self,key:&str,generation:u64) -> Result<Value,RuntimeError> {
        let barrier = self.barrier(key).await;
        barrier.cancel();
        let _guard = barrier.lock().await;
        self.close_locked(key,generation,false).await
    }
    /// Encerrar a sessão: o ator para e o processo dela morre, com os arquivos do cano. Sem a sessão
    /// aberta aqui não há o que matar (`killed: false`): quem pediu decide.
    pub async fn close_with_kill(&self,key:&str,generation:u64) -> Result<Value,RuntimeError> {
        self.close_with_kill_as(key,generation,false).await
    }
    /// `refuse_transfer`: a porta retida pela troca de conversa recusa na hora (o `DELETE` do dono), em vez
    /// de esperar a troca terminar e encerrar a sessão que acabou de mudar.
    async fn close_with_kill_as(&self,key:&str,generation:u64,refuse_transfer:bool) -> Result<Value,RuntimeError> {
        let other=self.entries.lock().await.get(key).filter(|entry|entry.generation==generation).and_then(|entry|match &entry.handle {EntryHandle::OtherTerminal {target,..}=>Some((**target).clone()),_=>None});
        if let Some(target)=other{return self.close_other_life(super::other_terminal::OtherDiscoveryState::Ready(target)).await;}
        let codex = match self.entries.lock().await.get(key) {
            Some(Entry { generation:open,handle:EntryHandle::CodexTerminal { target,.. },.. }) if *open == generation=>Some((**target).clone()),
            _=>None,
        };
        if let Some(target) = codex {
            // Codex com terminal: pane, app-server, sidecar e fila desta vida, pela vigia. Sem ela, nada encerra.
            let watcher = self.watcher.get().cloned().ok_or_else(||failure("close_kill"))?;
            return watcher.kill(self,&target).await;
        }
        if !refuse_transfer {self.barrier(key).await.cancel();}
        let name=self.entries.lock().await.get(key).filter(|e|e.generation==generation).map(|e|e.name.clone());
        let _ingress=match &name {
            Some(name) if refuse_transfer=>Some(super::lifecycle::ClosedIngress::acquire_unless_transfer(&self.ingress,name).await?),
            Some(name)=>Some(super::lifecycle::ClosedIngress::acquire(&self.ingress,name).await?),
            None=>None,
        };
        if refuse_transfer {self.barrier(key).await.cancel();}
        let barrier = self.barrier(key).await;
        let _guard = barrier.lock().await;
        let result=self.close_locked(key,generation,true).await;
        if let (Err(error),Some(name))=(&result,&name) {super::actor::mark_live_error(&self.live_sender(name),&error.code,&error.message);}
        result
    }
    async fn close_locked(&self,key:&str,generation:u64,kill:bool) -> Result<Value,RuntimeError> {
        self.close_locked_as(key,generation,kill,false).await
    }
    /// `park`: mata como o encerrar, mas a fila e o arquivo da sessão ficam para a próxima vida.
    async fn close_locked_as(&self,key:&str,generation:u64,kill:bool,park:bool) -> Result<Value,RuntimeError> {
        let (handle,lease_path,name,life,runtime_target,cano_birth,recipe,_settings_owner) = match self.entries.lock().await.get(key) {
            None=>{
                // Fechar a estacionada é fechar: o próximo envio não a reabre.
                if let Ok(mut parked)=self.barrier(key).await.parked.lock() {*parked=None;}
                return Ok(if kill { json!({"closed":true,"killed":false}) } else { json!({"closed":true}) });
            },
            Some(entry) if entry.generation == generation=>(entry.handle.clone(),entry.lease_path.clone(),entry.name.clone(),entry.mods_life,entry.runtime_target.clone(),entry.cano_birth,entry.relaunch.clone(),entry.settings_owner.clone()),
            _=>return Err(failure("runtime_generation")),
        };
        let mut closed_life=match &handle {
            EntryHandle::Terminal {target,..}=>Some(super::lifecycle::ClosedLife {name:name.clone(),binding:crate::terminal_facts::LocalTerminalFacts::binding(target),pid:i64::from(target.metadata.agent_pid),birth:target.metadata.agent_birth,state_path:target.state_path.clone(),lease_path:target.lease_path.clone(),projection:target.projection_dir.clone()}),
            EntryHandle::Headless(_) if runtime_target.as_ref().is_some_and(|target|target.provider=="claude")=> {
                let target=runtime_target.as_ref().unwrap();
                let binding=self.entries.lock().await.get(key).and_then(|entry|entry.live.borrow().as_ref().and_then(|live|live.binding.clone()));
                match binding {
                    Some(binding)=>Some(super::lifecycle::ClosedLife {name:name.clone(),binding,pid:i64::from(target.binding.pid),birth:cano_birth.ok_or_else(||failure("lifecycle_process_birth_missing"))?,state_path:target.state_path.clone(),lease_path:target.lease_path.clone(),projection:target.projection_dir.clone()}),
                    // Só soltar o ator (o que morreu antes de publicar a conversa) não precisa do vínculo.
                    None if !kill=>None,
                    None=>return Err(failure("lifecycle_binding_unavailable")),
                }
            },
            _=>None,
        };
        // Recusa que deixa o ator vivo vem antes de soltar o plugin: a sessão segue aberta e atendida. Soltar antes
        // de parar o ator libera a publicação em voo, que senão seguraria a parada.
        match (&handle,kill) {
            (EntryHandle::Headless(_),true) if runtime_target.as_ref().is_some_and(|target|target.provider=="claude")=>{cano_birth.ok_or_else(||failure("lifecycle_process_birth_missing"))?;},
            (EntryHandle::Terminal {target,..},true)=> {
                use crate::list::procs::ProcessView;
                let before=super::lifecycle::pane(&crate::terminal_input::ProcessIo::default(),&target.binding).await?;
                if before.dead || !crate::terminal_facts::same_birth(crate::list::procs::SystemProcs::default().recipe(i64::from(target.metadata.agent_pid)).map_err(|_|failure("lifecycle_process_read"))?.birth,target.metadata.agent_birth) {return Err(failure("lifecycle_process_changed"));}
            },
            // Encerrar o Codex com terminal é da vigia (`close_with_kill`).
            (EntryHandle::CodexTerminal {..},true)=>return Err(failure("close_kill")),
            (EntryHandle::OtherTerminal {..},true)=>return Err(failure("other_terminal_close_unavailable")),
            _=>{},
        }
        if let Some(plugin) = &self.plugin { plugin.forget(key).map_err(|error|failure(error.0))?; }
        // Processo que o Rust não comprova ser desta vida: o ator para e a sessão sai daqui, mas nada é
        // morto (`killed: false`); quem pediu decide.
        let mut foreign = false;
        let stopped = match (&handle,kill) {
            (EntryHandle::Headless(handle),true) if runtime_target.as_ref().is_some_and(|target|target.provider=="claude")=> {
                let target=runtime_target.as_ref().unwrap();
                let born=cano_birth.ok_or_else(||failure("lifecycle_process_birth_missing"))?;
                let procs=self.processes.clone();
                let ours=cano_is_ours(procs.as_ref(),target,born,key);
                if !matches!(ours,Ok(true)) {
                    foreign = true;
                    if let Err(error) = handle.stop().await { tracing::warn!(key,code=%error.code,"ator parou com erro ao soltar processo alheio"); }
                    Err(ours.err().unwrap_or_else(||failure("lifecycle_process_changed")))
                } else {
                let stopped=handle.stop().await;
                if let Err(error)=&stopped && wait_lease(&target.lease_path).await.is_err() {return Err(error.clone());}
                let mut cano=process::Cano {pid:target.binding.pid,escuta:target.binding.escuta.clone(),token:target.binding.token.clone(),ts:0.0,versao:target.binding.versao,extra:Default::default()};
                cano.extra.insert("process_birth".into(),json!(born));
                // O ator já parou: erro daqui em diante é o valor de `stopped`, para a entrada sair abaixo em vez
                // de ficar com o ator morto.
                let killed:Result<(),RuntimeError>=async {
                    let dir=self.policy.claude_sidecar_dir()?;
                    process::kill(&cano,key,&dir).await.map_err(|e|RuntimeError::new(e.code(),"o cano da sessão não foi encerrado"))?;
                    if let Some(recipe)=&recipe {let (pid,birth)=recipe.agent_identity();super::lifecycle::wait_absent(procs.as_ref(),pid,birth,"lifecycle_agent_still_alive").await?;}
                    Ok(())
                }.await;
                // O cano morreu e o Claude não: a vida fechada é a dele, e nada sobe por cima enquanto ele viver.
                if let (Err(error),Some(closed),Some(recipe))=(&killed,closed_life.as_mut(),&recipe) && error.code=="lifecycle_agent_still_alive" {
                    (closed.pid,closed.birth)=recipe.agent_identity();
                }
                killed
                }
            },
            (EntryHandle::Headless(handle),true)=>handle.stop_killing().await,
            (EntryHandle::Terminal {target,handle},true)=> {
                let procs=crate::list::procs::SystemProcs::default();
                handle.stop().await?;
                // Como o Python, antes de matar: a pergunta aberta desta vida não reabre o stepper numa
                // sessão futura com a mesma conversa. Sem conseguir apagar, só o diário: o fechamento segue.
                if let Some(path)=crate::state::ask::sidecar_path(&target.transcript)
                    && let Err(error)=std::fs::remove_file(&path) && error.kind()!=std::io::ErrorKind::NotFound {
                    tracing::warn!(key,session=%name,kind=?error.kind(),"pergunta aberta não foi apagada ao fechar");
                }
                let killed=super::lifecycle::kill_terminal(&crate::terminal_input::ProcessIo::default(),&procs,&target.binding,
                    i64::from(target.metadata.agent_pid),target.metadata.agent_birth).await;
                if let Err(error)=&killed {super::actor::mark_live_error(&self.live_sender(&name),&error.code,&error.message);}
                killed
            },
            (EntryHandle::CodexTerminal {..}|EntryHandle::OtherTerminal {..},true)=>unreachable!("recusado acima"),
            (EntryHandle::CodexTerminal { cell,handle,.. },false)=>{
                // A reconexão em voo para antes de a posse sair daqui.
                cell.revoke();
                handle.stop().await
            },
            _=>handle.stop().await,
        };
        if let Err(error) = stopped {
            // `stop` sempre junta a tarefa do ator: se ele saiu por erro, a posse acaba com ele. Sem
            // isto a entrada morta ficava para sempre, a sessão não reabria e o retrato de eventos
            // de todas as sessões caía. Só solta depois de a trava estar livre de fato.
            if wait_lease(&lease_path).await.is_err() {
                tracing::warn!(key,code=%error.code,"ator terminou mas a trava não liberou em 3 s; sessão segue presa");
                return Err(error);
            }
            if kill && closed_life.is_some() && !foreign {
                if let Some(store)=&self.interactions {store.forget(key).map_err(crate::interactions::runtime_error)?;}
                self.entries.lock().await.remove(key);
                if let Some(mods)=&self.mods {mods.forget(&name,life);}
                if let Some(closed)=closed_life.clone() {*self.barrier(key).await.closed.lock().map_err(|_|failure("lifecycle_closed_record"))?=Some(closed);}
                super::actor::mark_live_error(&self.live_sender(&name),&error.code,&error.message);
                return Err(error);
            }
            if kill {
                // O ator parou e soltou a trava: a sessão saiu daqui, só o processo não morreu. Responder
                // erro deixava o Python achando que ela seguia aqui; `killed: false` e quem pediu decide.
                tracing::warn!(key,code=%error.code,"sessão fechada sem encerrar o processo");
                if let Some(store) = &self.interactions { store.forget(key).map_err(crate::interactions::runtime_error)?; }
                self.entries.lock().await.remove(key);
                self.clear_live(&name).await;
                if let Some(mods) = &self.mods { mods.forget(&name,life); }
                return Ok(json!({"closed":true,"killed":false}));
            }
            tracing::warn!(key,code=%error.code,"ator do runtime já tinha terminado; sessão liberada");
        }
        if let Some(closed)=&closed_life {
            if let Some(store)=&self.interactions {store.forget_binding(&closed.binding).map_err(crate::interactions::runtime_error)?;}
            self.forget_claude_rate(&closed.binding)?;
            *self.barrier(key).await.closed.lock().map_err(|_|failure("lifecycle_closed_record"))?=Some(closed.clone());
            if kill && !park {
                let lease=wait_lease(&closed.lease_path).await?;
                // Ator parado e processo morto: falha ao gravar o fechamento na fila não prende a sessão
                // em `runtime_stopping`; vai ao log e ao diário, e a entrada sai.
                let recorded:std::io::Result<Option<Store>>=(|| {
                    let mut store=open_observed_store(&closed.state_path,&closed.projection,QueueState::new(key,generation,&closed.name,vec![]))?;
                    if store.state().owner_key!=key || store.state().generation!=generation {return Ok(None);}
                    let clock=ClockSample {monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64())};
                    store.exec(generation,&format!("close-clear:{key}:{generation}"),clock,Action::Clear)?;
                    store.exec(generation,&format!("close-record:{key}:{generation}"),clock,Action::AdvanceLifecycle {generation,state:json!({"terminal_lifecycle":{"closed":true,"conversation":closed.binding.conversation},"view":{"alive":false,"conversation":closed.binding.conversation}})})?;
                    store.flush()?;
                    Ok(Some(store))
                })();
                // Recusa da própria fila (outro dono, outra geração) não é falha de disco: não se libera a entrada.
                // Arquivo ilegível é falha como as outras: segurar a sessão não o conserta.
                let refused=|error:&std::io::Error| error.get_ref().is_some_and(|inner|inner.is::<super::queue::QueueRefusal>());
                let store=match recorded {
                    Ok(None)=>return Err(failure("runtime_generation")),
                    Err(error) if refused(&error)=>{
                        tracing::warn!(key,session=%name,refusal=%error,"fechamento recusado pela fila");
                        self.diag.report("rust.close_queue_refused",&name,"runtime_generation","fila de outro dono recusou o fechamento");
                        return Err(failure("runtime_generation"));
                    },
                    Ok(Some(store))=>Some(store),
                    Err(error)=>{
                        tracing::warn!(key,session=%name,kind=?error.kind(),"fechamento não gravado na fila; sessão liberada mesmo assim");
                        self.diag.report("rust.close_queue_io",&name,"queue_io","fechamento não gravado na fila; sessão liberada mesmo assim");
                        None
                    },
                };
                if let Some(target)=&runtime_target {super::lifecycle::delete_sidecar(&self.policy.claude_sidecar_dir()?,target,&closed.binding.conversation)?;}
                drop(store);drop(lease);
            }
        } else if let Some(store) = &self.interactions { store.forget(key).map_err(crate::interactions::runtime_error)?; }
        self.entries.lock().await.remove(key);
        self.terminal_problems.lock().unwrap_or_else(|e|e.into_inner()).remove(key);
        // Codex com terminal fora do Rust: o hub devolve o estado à observação do Python.
        if matches!(handle,EntryHandle::CodexTerminal {..}) { self.mark_codex_owner(&name,key,generation,false); }
        self.clear_live(&name).await;
        // A sessão saiu do Rust: os apps perdem a faixa e os pedidos voltam a não ter dono (S9). Com ou sem
        // terminal, esquece só esta vida: outra sessão que tenha tomado o nome (outra vida) fica.
        if let Some(mods) = &self.mods { mods.forget(&name,life); }
        Ok(if kill { json!({"closed":true,"killed":true}) } else { json!({"closed":true}) })
    }
    /// Ciclo dos subagentes da sessão Claude sem terminal aberta aqui, por agentId:
    /// `{"<agentId>":{"state":"running|completed|failed|stopped","run_id":"…","end_time":<ms>|null}}`.
    /// `None` = não há sessão Claude sem terminal com esse nome neste servidor.
    pub async fn claude_subagents(&self,name:&str) -> Option<Result<Value,RuntimeError>> {
        let handle={
            let entries=self.entries.lock().await;
            let mut matches=entries.values().filter(|entry|entry.name==name && entry.provider=="claude");
            let entry=matches.next()?;if matches.next().is_some() {return None;}
            match &entry.handle {EntryHandle::Headless(handle)=>handle.clone(),_=>return None}
        };
        Some(handle.view().await.map(|view|view["subagents"].clone()))
    }

    /// Nascimento (epoch s) do processo atual do Claude sem terminal: subagentes cuja última escrita precede
    /// essa vida morreram com o processo anterior.
    pub async fn claude_process_birth(&self,name:&str) -> Option<f64> {
        let entries=self.entries.lock().await;
        let mut matches=entries.values().filter(|entry|entry.name==name && entry.provider=="claude");
        let entry=matches.next()?;
        if matches.next().is_some() || !matches!(entry.handle,EntryHandle::Headless(_)) { return None; }
        entry.cano_birth
    }

    async fn codex_agent_handle(&self,name:&str) -> Option<EntryHandle> {
        let entries=self.entries.lock().await;
        let mut matches=entries.values().filter(|entry|entry.name==name && entry.provider=="codex");
        let entry=matches.next()?;
        if matches.next().is_some() || matches!(&entry.handle,EntryHandle::Terminal {..}) { return None; }
        Some(entry.handle.clone())
    }

    /// O retrato e o pai são conferidos juntos: um `/clear` não empresta os estados da conversa nova à antiga.
    pub async fn codex_subagents(&self,name:&str,parent_thread_id:&str) -> Option<Result<Value,RuntimeError>> {
        let handle=self.codex_agent_handle(name).await?;
        Some(handle.view().await.and_then(|view| {
            if view["thread_id"] != parent_thread_id {
                return Err(RuntimeError::new("erro_subagente_mensagem_vinculo_desatualizado","a conversa principal mudou"));
            }
            Ok(view["subagents"].as_object().cloned().map(Value::Object).unwrap_or_else(||json!({})))
        }))
    }

    /// A primeira abertura do detalhe consulta a capacidade oficial; as seguintes usam o estado observado pelo ator.
    pub async fn codex_subagent_status(&self,name:&str,parent_thread_id:&str,agent_id:&str) -> Option<Result<Value,RuntimeError>> {
        let handle=self.codex_agent_handle(name).await?;
        Some(Self::codex_agent_command(&handle,OperationKind::ReadSubagent,parent_thread_id,agent_id,None).await)
    }

    pub async fn codex_subagent_message(&self,name:&str,parent_thread_id:&str,agent_id:&str,text:&str) -> Option<Result<Value,RuntimeError>> {
        let _pass=match self.ingress.enter(name,Duration::ZERO).await {
            Ok(pass)=>pass,
            Err(_)=>return Some(Err(RuntimeError::new("session_transfer_busy","a sessão está trocando de agente"))),
        };
        let handle=self.codex_agent_handle(name).await?;
        Some(Self::codex_agent_command(&handle,OperationKind::SubagentMessage,parent_thread_id,agent_id,Some(text)).await)
    }

    async fn codex_agent_command(handle:&EntryHandle,kind:OperationKind,parent:&str,agent:&str,text:Option<&str>) -> Result<Value,RuntimeError> {
        static CALLS:AtomicU64=AtomicU64::new(0);
        let stamp=SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_|failure("runtime_clock"))?.as_nanos();
        let command=RuntimeCommand {operation_id:format!("subagent:{}:{stamp}:{}",std::process::id(),CALLS.fetch_add(1,std::sync::atomic::Ordering::Relaxed)),kind,
            payload:json!({"parent_thread_id":parent,"agent_id":agent,"text":text})};
        let result=handle.command(command).await?;
        match result.disposition {
            Disposition::Accepted=>Ok(result.payload),
            Disposition::Unknown=>Err(RuntimeError::new("erro_subagente_mensagem_sem_resposta","o Codex não confirmou a operação do subagente")),
            _=>Err(RuntimeError::new(result.payload["code"].as_str().unwrap_or("erro_subagente_mensagem_codex_indisponivel"),
                result.payload["error"].as_str().unwrap_or("o Codex recusou a operação do subagente"))),
        }
    }

    /// Leitura do catálogo também com o processo estacionado; não passa pela porta de escrita.
    pub async fn claude_catalog_view(&self,name:&str) -> Option<Result<(Value,Value),RuntimeError>> {
        let found = {
            let entries = self.entries.lock().await;
            let entry = entries.values().filter(|e| e.name == name && e.provider == "claude").max_by_key(|e| e.generation)?;
            match &entry.handle {
                EntryHandle::Headless(handle) => Some((entry.runtime_target.as_ref()?.metadata.clone(), handle.clone())),
                _ => None,
            }
        };
        let (metadata,handle) = found?;
        Some(handle.view().await.map(|view| (metadata,view)))
    }

    /// Sessão já aberta no runtime fora de `OtherTerminal` (Claude/Codex/Antigravity headless ou terminal próprio):
    /// evita disparar `ensure_other` (descoberta completa de tmux + processos) a cada `/history` e `/events`.
    pub async fn has_non_other_entry(&self, name: &str) -> bool {
        let entries = self.entries.lock().await;
        let mut matches = entries.values().filter(|entry| entry.name == name);
        matches.next().is_some_and(|entry| {
            matches.next().is_none() && !matches!(entry.handle, EntryHandle::OtherTerminal { .. })
        })
    }

    /// `session_key` é a conversa, como na descoberta: o hub a compara com o `conversation` do vínculo.
    pub async fn claude_info(&self,name:&str)->Option<crate::transcript::InternalInfo> {
        let entries=self.entries.lock().await;
        let mut matches=entries.values().filter(|entry|entry.name==name && entry.provider=="claude");
        let entry=matches.next()?;if matches.next().is_some() {return None;}
        match &entry.handle {
            EntryHandle::Terminal {target,..}=>Some(crate::transcript::InternalInfo {provider:"claude".into(),jsonl:Some(target.transcript.clone()),session_key:target.binding.conversation.clone(),
                history:json!({"queue":target.projection_dir.join(format!("{}.jsonl",name))}),headless:false,lifecycle_id:None,cwd:None}),
            EntryHandle::Headless(_)=> {
                let live=entry.live.borrow().clone()?;
                let binding=live.binding.as_ref().filter(|binding|binding.key==entry.mode_source.binding.key && binding.generation==entry.generation && !binding.conversation.is_empty())?;
                let jsonl=entry.mode_source.transcript.with_file_name(format!("{}.jsonl",binding.conversation));
                Some(crate::transcript::InternalInfo {provider:crate::transcript::Provider::ClaudeHeadless.as_str().into(),jsonl:Some(jsonl),session_key:binding.conversation.clone(),history:json!({"queue":entry.lease_path.parent()?.parent()?.join(format!("{name}.jsonl"))}),headless:true,lifecycle_id:None,cwd:None})
            },
            _=>None,
        }
    }
    fn forget_claude_rate(&self,binding:&crate::interactions::InteractionBinding)->Result<(),RuntimeError> {
        let weak=self.hubs.get().ok_or_else(||failure("lifecycle_hubs_unbound"))?;
        // Hubs já derrubados (encerramento do servidor) levaram as taxas junto: nada a esquecer.
        if let Some(hubs)=weak.upgrade() {hubs.plugin_rates().forget_binding(binding);}
        Ok(())
    }
    fn rebind_claude_hub(&self,target:&super::terminal::TerminalTarget)->Result<(),RuntimeError> {
        let hubs=self.hubs.get().and_then(crate::side::WeakHubs::upgrade).ok_or_else(||failure("lifecycle_hubs_unbound"))?;
        hubs.rebind_claude(&target.name,&target.binding.conversation,target.transcript.clone(),target.projection_dir.join(format!("{}.jsonl",target.name)))
    }
    /// Chamado pelo ator serial: não para nem consulta o próprio ator e não espera reabridor HTTP.
    pub(super) async fn commit_claude_sid(&self,target:&RuntimeTarget,queue:&QueueActor,patch:&Value)->Result<RuntimeTarget,RuntimeError> {
        let barrier=self.barrier(&target.key).await;
        let _guard=barrier.try_lock().map_err(|_|failure("lifecycle_sid_in_transfer"))?;
        let mut entries=self.entries.lock().await;
        let entry=entries.get_mut(&target.key).filter(|entry|entry.generation==target.generation && entry.name==target.name && entry.provider=="claude").ok_or_else(||failure("runtime_binding"))?;
        let EntryHandle::Headless(handle)=&entry.handle else {return Err(failure("lifecycle_provider"));};
        if !entry.runtime_target.as_ref().is_some_and(|current|current.binding==target.binding && current.metadata["session_id"]==target.metadata["session_id"]) {return Err(failure("runtime_binding"));}
        let next_sid=patch["session_id"].as_str().filter(|sid|!sid.is_empty()).ok_or_else(||failure("lifecycle_conversation"))?;
        let previous=target.metadata["session_id"].as_str().ok_or_else(||failure("lifecycle_conversation"))?;
        let state=queue.snapshot().await.map_err(|_|failure("queue_io"))?;
        if state.owner_key!=target.key || state.generation!=target.generation {return Err(failure("runtime_generation"));}
        let mut captured=target.clone();
        if let Some(meta)=state.runtime_state.get("metadata").filter(|meta|meta["key"]==target.key && meta["cano"]["pid"]==target.binding.pid) {captured.metadata=meta.clone();}
        let lease=queue.lease();let values=patch.clone();let original=captured.clone();let dir=self.policy.claude_sidecar_dir()?;
        let home=self.codex_environment().home;
        let saved=tokio::task::spawn_blocking(move || {
            let _lease=lease;
            crate::session_open::record::remember_claude_binding(&home,&original.key,values["session_id"].as_str().unwrap_or_default())
                .map_err(|_| failure("lifecycle_engine_binding_write"))?;
            super::lifecycle::patch_sidecar_in(&dir,&original,&values)
        }).await.map_err(|_|failure("lifecycle_worker"))??;
        if saved["updated"]!=true {return Err(failure("lifecycle_sidecar_stale"));}
        let mut next=target.clone();next.generation=target.generation.checked_add(1).ok_or_else(||failure("runtime_generation"))?;
        next.metadata=saved["metadata"].clone();next.metadata["lifecycle_pending"]=json!(false);
        // Plugins e skills escolhidos seguem a conversa nova; sem isso, reabri-la viria com tudo ligado.
        let (sid,settings)=(next_sid.to_owned(),next.metadata["claude_settings"].clone());
        if let Err(code)=tokio::task::spawn_blocking(move||crate::claude_customizations::saved::remember(&sid,&settings).map_err(|(code,_)|code)).await.map_err(|_|"claude_customizations_failed").and_then(|r|r) {
            tracing::warn!(key=%target.key,session=%target.name,code,"escolhas da conversa não passaram à conversa nova do /clear");
        }
        next.transcript=target.transcript.with_file_name(format!("{next_sid}.jsonl"));
        let clock=ClockSample {monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64())};
        queue.exec(target.generation,&format!("sid-commit:{}:{}:{next_sid}",target.key,target.generation),clock,Action::AdvanceLifecycle {generation:next.generation,state:json!({"conversation_reset":{"previous":previous,"next":next_sid},"metadata":next.metadata})}).await.map_err(|_|failure("queue_io"))?;
        entry.handle=EntryHandle::Headless(handle.clone().with_generation(next.generation));
        entry.generation=next.generation;entry.runtime_target=Some(next.clone());
        entry.mode_source.binding=crate::interactions::InteractionBinding {key:next.key.clone(),conversation:next_sid.into(),generation:next.generation};entry.mode_source.transcript=next.transcript.clone();
        // A loja do plugin segue a conversa nova, como na abertura (`bind_plugin`): presa à antiga, todo fato
        // lido dava `erro_interacao_desatualizada` até a sessão reabrir.
        // A troca já está gravada: falha aqui vai ao log e ao diário, e o resto da troca segue.
        if let Some(plugin)=&self.plugin && let Err(error)=plugin.bind(&entry.mode_source.binding) {
            tracing::error!(key=%target.key,session=%target.name,code=error.0,"troca de conversa: a loja do plugin não seguiu a conversa nova");
            self.diag.report("rust.plugin_rebind_failed",&target.name,error.0,"a loja do plugin não seguiu a conversa nova do /clear");
        }
        self.forget_claude_rate(&crate::interactions::InteractionBinding {key:target.key.clone(),conversation:previous.into(),generation:target.generation})?;
        Ok(next)
    }
    /// A mesma conversa em outro arquivo: o ator segue vivo, porque fechá-lo apagaria subagentes e perguntas do plugin.
    async fn follow_transcript(&self,target:&super::terminal::TerminalTarget,moved:PathBuf)->Result<Value,RuntimeError> {
        let (key,generation)=(target.key.as_str(),target.generation);
        let barrier=self.barrier(key).await;let _guard=barrier.lock().await;
        // O alvo sai da entrada, sob a barreira: trocar o nome da sessão mantém a geração.
        let (mut next,handle)=match self.entries.lock().await.get(key).filter(|entry|entry.generation==generation).map(|entry|entry.handle.clone()) {
            Some(EntryHandle::Terminal {target:current,handle}) if current.binding.conversation==target.binding.conversation=>(current,handle),
            _=>return Ok(json!({"in_transfer":true})),
        };
        handle.follow_transcript(moved.clone()).await?;
        next.transcript=moved;
        if let Some(entry)=self.entries.lock().await.get_mut(key).filter(|entry|entry.generation==generation) {
            entry.mode_source.transcript=next.transcript.clone();
            entry.handle=EntryHandle::Terminal {target:next.clone(),handle};
        }
        self.rebind_claude_hub(&next)?;
        Ok(json!({"changed":true,"moved":true}))
    }
    /// Native SID novo, incluindo `/clear` digitado diretamente na TUI; sem tecla nem política Python.
    pub async fn reconcile_claude(&self,name:&str,key:&str,conversation:&str,generation:u64)->Result<Value,RuntimeError> {
        let target=match self.entries.lock().await.get(key).filter(|entry|entry.name==name && entry.generation==generation).map(|entry|entry.handle.clone()) {
            Some(EntryHandle::Terminal {target,..}) if target.binding.conversation==conversation=>target,
            _=>return Ok(json!({"in_transfer":true})),
        };
        let search=target.clone();
        let moved=tokio::task::spawn_blocking(move||moved_transcript(&search)).await.map_err(|_|failure("lifecycle_worker"))?;
        if let Some(moved)=moved {return self.follow_transcript(&target,moved).await;}
        // A troca vem do próprio Claude Code: o plugin passa a informar a conversa nova no `/pull` (o `/clear`
        // encerra a antiga com `session.end`). Sem ele, vale o registro nativo do processo.
        let binding=crate::terminal_facts::LocalTerminalFacts::binding(&target);
        let (reported,proved)=match &self.plugin {
            Some(plugin)=>match (plugin.reported_conversation(&binding),plugin.conversation_pulling(&binding)) {
                (Ok(reported),proved)=>(reported,proved.unwrap_or(false)),
                (Err(error),_)=>{
                    if crate::warn_limit::allow(Some(key),error.0) {tracing::warn!(key,session=name,code=error.0,"troca de conversa: sinal do plugin ilegível; vale o registro nativo");}
                    (None,false)
                },
            },
            None=>(None,false),
        };
        // O plugin prova a conversa atual (`/pull` aberto com ela, sem `session.end` depois): nada a reler.
        if reported.is_none() && proved {return Ok(json!({"changed":false}));}
        let sid=match &reported {
            Some(sid)=>sid.clone(),
            None=>match super::lifecycle::read_native_conversation(&target.metadata.config_dir,i64::from(target.metadata.agent_pid)) {
                Ok(sid)=>sid,
                // Registro que este Claude Code não grava, ou lido no meio da escrita: o próximo tique relê. Sem o
                // plugin, é o único sinal de `/clear`: a falha vai ao log, uma vez por sessão e código.
                Err(error) if error.code=="lifecycle_native_read"=> {
                    if crate::warn_limit::allow(Some(key),&error.code) {tracing::warn!(key,session=name,code=%error.code,"troca de conversa: registro nativo ilegível e sem prova do plugin");}
                    return Ok(json!({"changed":false}));
                },
                Err(error)=>return Err(error),
            },
        };
        if sid==conversation {return Ok(json!({"changed":false}));}
        let _ingress=super::lifecycle::ClosedIngress::acquire(&self.ingress,name).await?;
        let barrier=self.barrier(key).await;let _guard=barrier.lock().await;
        let current=self.interaction_binding_readonly(name).await?;
        if !super::lifecycle::matches_life(&current,key,conversation,generation) {return Ok(json!({"in_transfer":true}));}
        let procs=crate::list::procs::SystemProcs::default();
        if reported.is_some() {
            // O plugin é o do processo da sessão: basta ele seguir vivo, com o mesmo nascimento.
            use crate::list::procs::ProcessView;
            if !crate::terminal_facts::same_birth(procs.recipe(i64::from(target.metadata.agent_pid)).map_err(|_|failure("lifecycle_process_read"))?.birth,target.metadata.agent_birth) {return Err(failure("lifecycle_process_changed"));}
        } else {
            let confirmed=super::lifecycle::native_conversation(&target.metadata.config_dir,i64::from(target.metadata.agent_pid),target.metadata.agent_birth,&procs)?;
            if confirmed!=sid {return Err(failure("lifecycle_native_changed"));}
        }
        let pane=super::lifecycle::pane(&crate::terminal_input::ProcessIo::default(),&target.binding).await?;
        if pane.dead {return Err(failure("lifecycle_native_dead"));}
        let (home, owner, new_sid)=(self.codex_environment().home,key.to_owned(),sid.clone());
        tokio::task::spawn_blocking(move || crate::session_open::record::remember_claude_binding(&home,&owner,&new_sid))
            .await.map_err(|_|failure("lifecycle_worker"))?.map_err(|_|failure("lifecycle_engine_binding_write"))?;
        let retained=self.entries.lock().await.get(key).and_then(|entry|entry.relaunch.clone());
        self.close_locked(key,generation,false).await?;
        let lease=wait_lease(&target.lease_path).await?;
        let mut store=open_observed_store(&target.state_path,&target.projection_dir,QueueState::new(key,generation,name,vec![])).map_err(|_|failure("queue_io"))?;
        if store.state().owner_key!=key || store.state().generation!=generation {return Err(failure("runtime_generation"));}
        let mut next=target.clone();next.generation=generation.checked_add(1).ok_or_else(||failure("runtime_generation"))?;
        next.binding.generation=next.generation;next.binding.conversation=sid.clone();
        next.transcript=target.transcript.parent().ok_or_else(||failure("lifecycle_transcript"))?.join(format!("{sid}.jsonl"));
        let clock=ClockSample {monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64())};
        let phase=format!("claude-sid:{key}:{generation}:{sid}");
        store.exec(generation,&format!("{phase}:prepare"),clock,Action::Prepare {id:phase.clone(),payload:json!({"kind":"claude_sid","conversation":sid,"previous":conversation,"generation":generation}),entry_id:None}).map_err(|_|failure("queue_io"))?;
        store.exec(generation,&format!("{phase}:clear"),clock,Action::Clear).map_err(|_|failure("queue_io"))?;
        store.exec(generation,&format!("{phase}:advance"),clock,Action::AdvanceLifecycle {generation:next.generation,state:json!({"terminal_lifecycle":{"target":super::lifecycle::target_value(&next),"conversation":sid}})}).map_err(|_|failure("queue_io"))?;
        drop(store);drop(lease);
        self.open_terminal_locked(next.clone()).await?;
        if let Some(entry)=self.entries.lock().await.get_mut(key) {entry.relaunch=retained;}
        self.rebind_claude_hub(&next)?;
        let _=self.events.send(RuntimeEvent {key:key.into(),generation:next.generation,revision:0,channel:"reset".into(),data:json!({"conversation":sid,"generation":next.generation})});
        Ok(json!({"changed":true,"conversation":sid,"generation":next.generation}))
    }

    /// Admitida: a tarefa continua mesmo que o cliente HTTP deixe de esperar.
    pub async fn reopen_claude(self:Arc<Self>,name:String,key:String,generation:u64,operation_id:String)->Result<Value,RuntimeError> {
        tokio::spawn(async move {self.reopen_claude_inner(&name,&key,generation,&operation_id,Reopen::Bypass).await}).await.map_err(|_|failure("lifecycle_panic"))?
    }
    /// Claude com terminal sem prova da conversa (registro nativo do agente sumiu e o plugin não
    /// responde): reabre na mesma conversa e no mesmo modo, parado e com mensagem esperando, e a vida
    /// nova regrava o registro. No máximo uma por `HEAL_BACKOFF` por sessão; cada tentativa vai ao diário.
    pub async fn heal_claude(self:Arc<Self>,name:String,key:String,generation:u64)->Result<Value,RuntimeError> {
        {
            let mut attempts=self.heal_attempts.lock().unwrap_or_else(|e|e.into_inner());
            let now=std::time::Instant::now();
            if attempts.get(&key).is_some_and(|at|now.duration_since(*at)<HEAL_BACKOFF) {return Err(failure("heal_backoff"));}
            attempts.insert(key.clone(),now);
        }
        let diag=self.diag.clone();
        tracing::warn!(key,session=%name,code="terminal_heal_started","sessão sem entrega segura: o Claude é reaberto na mesma conversa e modo");
        diag.report("rust.terminal_heal",&name,"started","sessão sem entrega segura: reabertura na mesma conversa e modo");
        let id=format!("heal:{key}:{generation}:{}",crate::mods::state::random_hex(8));
        let (session,owner)=(name.clone(),key.clone());
        let result=tokio::spawn(async move {self.reopen_claude_inner(&session,&owner,generation,&id,Reopen::Heal).await}).await.map_err(|_|failure("lifecycle_panic")).and_then(|r|r);
        match &result {
            Ok(_)=>{
                tracing::info!(key,session=%name,code="terminal_heal_done","Claude reaberto na mesma conversa; a fila segue na vida nova");
                diag.report("rust.terminal_heal",&name,"relaunched","Claude reaberto na mesma conversa e modo");
            },
            Err(error)=>{
                tracing::warn!(key,session=%name,code=%error.code,reason=%error.message,"reabertura por entrega sem prova falhou");
                diag.report("rust.terminal_heal",&name,&error.code,"reabertura por entrega sem prova falhou");
            },
        }
        result
    }
    async fn reopen_claude_inner(&self,name:&str,key:&str,generation:u64,id:&str,reopen:Reopen)->Result<Value,RuntimeError> {
        use crate::list::procs::ProcessView;
        let _ingress=super::lifecycle::ClosedIngress::acquire(&self.ingress,name).await?;
        let barrier=self.barrier(key).await;let _guard=barrier.lock().await;
        let entry={
            let entries=self.entries.lock().await;
            entries.get(key).filter(|entry|entry.name==name).map(|entry|entry.handle.clone()).ok_or_else(||failure("runtime_binding"))?
        };
        let heal=reopen==Reopen::Heal;
        let (target,handle)=match entry {
            EntryHandle::Terminal {target,handle}=>(target,handle),
            EntryHandle::Headless(_) if !heal=>return self.reopen_headless_locked(name,key,generation,id,Some("bypassPermissions"),false,None,0).await,
            _=>return Err(failure("lifecycle_provider")),
        };
        if target.generation!=generation {
            if heal || generation.checked_add(1)!=Some(target.generation) {return Err(failure("runtime_generation"));}
            let previous=handle.control(id.into(),"set_permission_mode".into(),json!({"mode":"bypassPermissions"})).await?;
            if previous.disposition==Disposition::Accepted && previous.payload["reopened"]==true {return Ok(previous.payload);}
            return Err(failure("runtime_generation"));
        }
        let next_generation=generation.checked_add(1).ok_or_else(||failure("runtime_generation"))?;
        let (phase,kind,guard)=if heal {(format!("claude-heal:{id}"),"claude_heal","heal_guard")} else {(format!("claude-reopen:{id}"),"claude_reopen","lifecycle_guard")};
        let clock=ClockSample {monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64())};
        handle.lifecycle(format!("{phase}:prepare"),Action::Prepare {id:phase.clone(),payload:json!({"logical_id":id,"kind":kind,"conversation":target.binding.conversation,"generation":generation}),entry_id:None}).await?;
        handle.control(format!("guard:{id}"),guard.into(),json!({})).await?;
        let io=crate::terminal_input::ProcessIo::default();
        let procs=crate::list::procs::SystemProcs::default();
        let pane=super::lifecycle::pane(&io,&target.binding).await?;
        if pane.dead || pane.copy {return Err(failure("lifecycle_busy"));}
        // A cura conserva o modo que o rodapé mostra; rodapé ilegível não reabre num modo inventado.
        let mode=if heal {super::lifecycle::permission_mode(&io,&target.binding).await?} else {"bypassPermissions".to_owned()};
        let actual=procs.recipe(i64::from(target.metadata.agent_pid)).map_err(|_|failure("lifecycle_process_read"))?;
        let argv_sid=super::claude_relaunch::Recipe::argument_conversation(&actual)?;
        let mut recipe=super::claude_relaunch::Recipe::capture(&procs,pane.pid,i64::from(target.metadata.agent_pid),target.metadata.agent_birth,&argv_sid,false)?;
        let directory=target.state_path.parent().ok_or_else(||failure("relaunch_settings_copy"))?;
        if mode=="bypassPermissions" {recipe.policy_preflight(&target.metadata.config_dir)?;}
        recipe.preserve_settings(directory)?;
        let memory_beta=hangar_memory::settings::enabled(&self.codex_environment().home.join(".hangar"));
        let mut launch=recipe.launch(&target.binding.conversation,&mode,memory_beta)?;
        let chosen=|choices:crate::list::choices::SessionChoices|(choices.model,choices.effort.filter(|e|super::claude_launch::EFFORTS.contains(&e.as_str())),choices.effort_default);
        let choices=chosen(super::lifecycle::terminal_choices(&target,None).await?);
        if choices.2 {recipe.clear_effort(&mut launch)?;}
        if choices.0.is_some() || choices.1.is_some() {recipe.apply_choices(&mut launch,choices.0.as_deref(),choices.1.as_deref())?;}
        else if !choices.2 {tracing::warn!(key,session=name,code="relaunch_choices_unpublished","modelo/esforço sem fonte comprovada; conservada a receita viva sem padrão inventado");}
        let handoff=super::claude_relaunch::Handoff::prepare().map_err(|_|failure("relaunch_ipc"))?;
        let endpoint=handoff.endpoint().to_owned();
        let (staged,pid)=super::lifecycle::stage(&io,&target.binding,&endpoint).await?;
        let deadline=tokio::time::Instant::now()+Duration::from_secs(5);
        let helper=loop {
            match procs.recipe(pid) {
                Ok(recipe) if recipe.executable==std::env::current_exe().map_err(|_|failure("relaunch_binary"))? && recipe.argv.get(1).is_some_and(|a|a==super::claude_relaunch::RELAUNCH_FLAG)=>break recipe,
                _ if tokio::time::Instant::now()<deadline=>tokio::time::sleep(Duration::from_millis(20)).await,
                _=>return Err(failure("relaunch_helper_identity")),
            }
        };
        let recipe=Arc::new(recipe);
        if launch.cgroup.is_some() && helper.cgroup!=launch.cgroup {return Err(failure("relaunch_scope_changed"));}
        let consumed=handoff.consume(&helper,&procs,&super::claude_relaunch::LaunchRecipe::from(&launch)).await.map_err(|_|failure("relaunch_ipc_consumption"))?;
        // Ainda sem parar a origem: reconfere ociosidade e toda a receita após criar o destino.
        handle.control(format!("guard-final:{id}"),guard.into(),json!({})).await?;
        recipe.verify(&procs)?;
        if chosen(super::lifecycle::terminal_choices(&target,None).await?)!=choices {return Err(failure("lifecycle_choices_changed"));}
        handle.lifecycle(format!("{phase}:dispatch"),Action::BeginDispatch {id:phase.clone(),wire_id:phase.clone(),staged:false}).await?;
        let original=procs.recipe(i64::from(target.metadata.agent_pid)).map_err(|_|failure("lifecycle_process_read"))?;
        self.close_locked(key,generation,false).await?;
        let lease=wait_lease(&target.lease_path).await?;
        let mut store=open_observed_store(&target.state_path,&target.projection_dir,QueueState::new(key,generation,name,vec![])).map_err(|_|failure("queue_io"))?;
        if store.state().owner_key!=key || store.state().generation!=generation {return Err(failure("runtime_generation"));}
        // O Claude novo já subiu no destino: a origem morreu antes, então a limpeza não pode matá-lo.
        let started=std::sync::atomic::AtomicBool::new(false);
        let result=async {
            super::lifecycle::kill_pane(&io,&target.binding,&original,&procs).await?;
            consumed.start().await.map_err(|_|failure("relaunch_start_unknown"))?;
            let mut next=target.clone();next.generation=next_generation;
            next.binding.generation=next.generation;next.binding.pane=staged.clone();
            // `--resume` de conversa longa demora a mostrar o prompt.
            let deadline=tokio::time::Instant::now()+Duration::from_secs(60);
            let local=crate::terminal_facts::LocalTerminalFacts::new(Arc::new(io.clone()),self.plugin.clone(),Some(self.terminal_mode_reader()));
            let (agent,birth)=loop {
                if let Ok((agent,birth))=super::lifecycle::launched_agent(&procs,pid,&target.binding.conversation) {
                    started.store(true,std::sync::atomic::Ordering::Relaxed);
                    next.metadata.agent_pid=u32::try_from(agent).map_err(|_|failure("lifecycle_process_read"))?;
                    next.metadata.agent_birth=birth;
                    if local.check(&next,&next.binding).await.is_ok()
                        && super::lifecycle::permission_mode(&io,&next.binding).await.is_ok_and(|shown|shown==mode) {break (agent,birth);}
                }
                if tokio::time::Instant::now()>=deadline {return Err(failure("relaunch_confirmation"));}
                tokio::time::sleep(Duration::from_millis(50)).await;
            };
            next.metadata.agent_pid=u32::try_from(agent).map_err(|_|failure("lifecycle_process_read"))?;next.metadata.agent_birth=birth;
            recipe.pin_settings(agent,birth)?;
            next.metadata.legacy_import_after=Some(birth);
                store.exec(generation,&format!("{phase}:advance"),clock,Action::AdvanceLifecycle {generation:next.generation,state:json!({"terminal_lifecycle":{"target":super::lifecycle::target_value(&next),"conversation":next.binding.conversation,"permission_mode":mode}})}).map_err(|_|failure("queue_io"))?;
            let value=if heal {json!({"mode":mode,"reopened":true,"healed":true})}
                else {json!({"mode":"bypassPermissions","current":"bypassPermissions","previous_non_plan":"bypassPermissions","reopened":true})};
            let reply=RuntimeReply {operation_id:id.into(),disposition:Disposition::Accepted,payload:value.clone()};
            drop(store);drop(lease);
            self.open_terminal_locked(next.clone()).await?;
            self.rebind_claude_hub(&next)?;
            if let Some(entry)=self.entries.lock().await.get_mut(key) {entry.relaunch=Some(recipe.clone());}
            let EntryHandle::Terminal {handle,..}=self.entry(key,next.generation).await? else {return Err(failure("lifecycle_provider"));};
            // A cura não tem pedido do app para fechar: só a fase dela.
            if !heal {handle.lifecycle(format!("{phase}:finish-root"),Action::Finish {id:id.into(),status:super::queue::Status::Accepted,result:serde_json::to_value(reply).unwrap()}).await?;}
            handle.lifecycle(format!("{phase}:finish"),Action::Finish {id:phase.clone(),status:super::queue::Status::Accepted,result:value.clone()}).await?;
            if let Some(memory)=&self.permissions {memory.lock().map_err(|_|failure("permission_store_poisoned"))?.observe(&target.binding.conversation,&mode);}
            let _=self.events.send(RuntimeEvent {key:key.into(),generation:next.generation,revision:0,channel:"reset".into(),data:json!({"conversation":next.binding.conversation,"generation":next.generation})});
            Ok(value)
        }.await;
        if let Err(error)=&result {
            // A vida antiga já não está aberta aqui; a falha nunca confirma modo original nem bypass.
            // Destino com o Claude já de pé fica vivo: é a conversa do usuário e a origem já morreu.
            let alive=started.load(std::sync::atomic::Ordering::Relaxed);
            let message=if alive {format!("{} O Claude novo subiu no terminal e ficou aberto, sem dono aqui: confira a sessão.",error.message)} else {error.message.clone()};
            super::actor::mark_live_error(&self.live_sender(name),&error.code,&message);
            let mut staged_binding=target.binding.clone();staged_binding.pane=staged;
            let kept=if alive {
                tracing::warn!(key,session=name,code=%error.code,reason="destino iniciado mantido vivo; settings privados ficam até a saída do helper","ciclo de vida Claude");
                true
            } else if let Err(cleanup)=super::lifecycle::kill_pane(&io,&staged_binding,&helper,&procs).await {
                tracing::warn!(key,session=name,code=%cleanup.code,reason="destino não confirmado não foi encerrado; settings privados ficam até a saída do helper","ciclo de vida Claude");
                true
            } else {false};
            if kept {
                let retained=recipe.clone();let helper=helper.clone();
                tokio::spawn(async move {
                    let procs=crate::list::procs::SystemProcs::default();
                    loop {
                        match super::lifecycle::process_absent(&procs,helper.pid,helper.birth) {
                            Ok(true)=>break,
                            Ok(false)=>{},
                            Err(error)=>if crate::warn_limit::allow(None,&error.code) {tracing::warn!(code=%error.code,"não consegui conferir a saída do auxiliar da reabertura");},
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    drop(retained);
                });
            }
            tracing::warn!(key,session=name,code=%error.code,reason="reabertura não confirmada; nenhum rollback declarado","ciclo de vida Claude");
        }
        result
    }

    async fn reopen_headless_locked(&self,name:&str,key:&str,generation:u64,id:&str,requested:Option<&str>,from_exit:bool,context:Option<Arc<super::lifecycle::HeadlessOperation>>,attempt:u32)->Result<Value,RuntimeError> {
        use crate::list::procs::ProcessView;
        if context.as_ref().is_some_and(|ctx|ctx.cancelled.load(std::sync::atomic::Ordering::Acquire)) {return Err(failure("lifecycle_cancelled"));}
        let (mut target,handle,saved_recipe,recorded_birth,auto_respawn)= {
            let entries=self.entries.lock().await;
            if entries.iter().any(|(other,e)|other!=key && e.name==name) {return Err(failure("runtime_binding"));}
            match entries.get(key) {
                Some(entry) if entry.name==name && entry.provider=="claude"=> {
                    let EntryHandle::Headless(handle)=&entry.handle else {return Err(failure("lifecycle_provider"));};
                    if context.as_ref().is_some_and(|ctx|entry.generation!=ctx.binding.generation || entry.live.borrow().as_ref().and_then(|s|s.binding.as_ref())!=Some(&ctx.binding) || !entry.cano_birth.is_some_and(|birth|crate::terminal_facts::same_birth(birth,ctx.birth))) {return Err(failure("runtime_generation"));}
                    (entry.runtime_target.clone().ok_or_else(||failure("lifecycle_target_unavailable"))?,Some(handle.clone()),entry.relaunch.clone(),entry.cano_birth,entry.auto_respawn)
                },
                None=> {
                    let ctx=context.as_ref().ok_or_else(||failure("runtime_binding"))?;
                    (ctx.target.clone(),None,Some(ctx.recipe.clone()),Some(ctx.birth),ctx.auto)
                },
                _=>return Err(failure("runtime_binding")),
            }
        };
        // Como a abertura: quem troca de conta ou desloga não vê o processo subir no meio.
        let _account=runtime_account_guard("claude",&target.metadata).await?;
        if target.generation!=generation {
            if generation.checked_add(1)!=Some(target.generation) {return Err(failure("runtime_generation"));}
            let reply=handle.as_ref().ok_or_else(||failure("runtime_binding"))?.command(RuntimeCommand {operation_id:id.into(),kind:OperationKind::SetPermissionMode,payload:json!({"mode":"bypassPermissions"})}).await?;
            return if reply.disposition==Disposition::Accepted && reply.payload["reopened"]==true {Ok(reply.payload)} else {Err(failure("runtime_generation"))};
        }
        let view=match &context {Some(ctx)=>ctx.view.clone(),None=>handle.as_ref().ok_or_else(||failure("runtime_binding"))?.view().await?};
        let selected=requested.or_else(||view["permission_mode"].as_str()).ok_or_else(||failure("permission_mode_unknown"))?.to_owned();
        if (!from_exit && view["alive"]!=true) || view["in_progress"]==true || !view["question"].is_null() || view["pending"].as_array().is_none_or(|v|!v.is_empty()) {return Err(failure("lifecycle_busy"));}
        let binding=if let Some(ctx)=&context {ctx.binding.clone()} else {self.interaction_binding_readonly(name).await?};
        if binding.key!=key || binding.generation!=generation {return Err(failure("runtime_binding"));}
        let procs=crate::list::procs::SystemProcs::default();
        let original_birth=recorded_birth.ok_or_else(||failure("lifecycle_process_birth_missing"))?;
        let process=match procs.recipe(i64::from(target.binding.pid)) {
            Ok(process) if crate::terminal_facts::same_birth(process.birth,original_birth) && process::liveness(target.binding.pid,key)==process::Liveness::Ours=>Some(process),
            Err(error) if from_exit && error.kind()==std::io::ErrorKind::NotFound && super::lifecycle::process_absent(&procs,i64::from(target.binding.pid),original_birth)?=>None,
            _=>return Err(failure("lifecycle_process_binding")),
        };
        if from_exit && process.is_some() && saved_recipe.as_ref().is_some_and(|recipe| {
            let (pid,birth)=recipe.agent_identity();
            super::lifecycle::process_absent(&procs,pid,birth).is_ok_and(|gone|!gone)
        }) {
            // Caiu a conexão, não a CLI: religa ao mesmo cano em vez de matar o turno vivo.
            self.close_locked(key,generation,false).await?;
            target.metadata["session_id"]=json!(binding.conversation);
            self.open_headless_locked(target.clone(),None,false,true).await?;
            if let Some(entry)=self.entries.lock().await.get_mut(key) {
                entry.auto_respawn=auto_respawn;
                entry.settings_owner=context.as_ref().map(|ctx|ctx.recipe.clone());
            }
            return Ok(json!({"reconnected":true,"generation":generation}));
        }
        let original_sid=target.metadata["session_id"].as_str().ok_or_else(||failure("lifecycle_conversation"))?.to_owned();
        let recipe=if from_exit {saved_recipe.ok_or_else(||failure("relaunch_recipe_missing"))?} else {
            let (agent,birth)=super::lifecycle::launched_agent(&procs,i64::from(target.binding.pid),&original_sid)?;
            let mut recipe=super::claude_relaunch::Recipe::capture(&procs,i64::from(target.binding.pid),agent,birth,&original_sid,false)?;
            if requested==Some("bypassPermissions") && recipe.bypass_enabled()? {return Err(failure("relaunch_bypass_already_enabled"));}
            let config=recipe.config_dir()?;
            if target.metadata["config_dir"].as_str().is_some_and(|p|std::path::Path::new(p)!=config) {return Err(failure("lifecycle_config_changed"));}
            target.metadata["config_dir"]=json!(config);
            if requested==Some("bypassPermissions") {recipe.policy_preflight(&config)?;}
            recipe.preserve_settings(target.state_path.parent().ok_or_else(||failure("relaunch_settings_copy"))?)?;
            Arc::new(recipe)
        };
        let sidecar_dir=self.policy.claude_sidecar_dir()?;
        let (probe,home)=(target.metadata.clone(),self.policy.codex_environment().home);
        let cwd=tokio::task::spawn_blocking(move||super::launch_cwd::resolve(&home,&probe)).await.map_err(|_|failure("relaunch_recipe"))??;
        reconcile_sidecar_account(&self.policy,&target.metadata,&cwd).await?;
        // A vida nova sai do spec da sessão com a configuração de agora, nunca da receita do processo que
        // morre: a mesma conversa, o modo pedido e o modelo e o esforço que ela usava.
        let prepared={
            let (env,bridge,key,dir,name,runtime)=(self.policy.codex_environment(),self.policy.plugin_bridge(),key.to_owned(),sidecar_dir.clone(),name.to_owned(),tokio::runtime::Handle::current());
            let (sid,mode,model,effort)=(binding.conversation.clone(),selected.clone(),view["model"].clone(),view["effort"].clone());
            tokio::task::spawn_blocking(move||{
                let sidecar=Value::Object(super::codex_sidecar::load(&super::codex_sidecar::path(&dir,&name)).ok_or_else(||failure("lifecycle_sidecar_read"))?);
                let meta=super::claude_launch::relaunch_meta(sidecar,&sid,&mode,&model,&effort);
                let launch=super::claude_launch::prepare(&env,bridge.as_ref(),&meta,&name,runtime)?;
                let program=super::bench_isolation::wrap("claude",&meta,&env.home,&env.claude_base.join("projects"),&launch.env,launch.program)?;
                let mut extra=serde_json::Map::new();
                if let Ok(stamp)=super::local_policy::config_stamp(meta["config_dir"].as_str().filter(|dir|!dir.is_empty())) {extra.insert("config_marca".into(),json!(stamp));}
                let spec=process::LaunchSpec {provider:process::Provider::Claude,key,cwd,program,env:launch.env.into_iter().collect(),sidecar_dir:dir};
                process::prepare_launch(&spec,extra).map_err(|e|RuntimeError::new(e.code(),"não preparei o lançamento; origem conservada"))
            }).await.map_err(|_|failure("relaunch_recipe"))??
        };
        if !from_exit {recipe.verify(&procs)?;}
        let latest=match &context {Some(ctx)=>ctx.view.clone(),None=>handle.as_ref().ok_or_else(||failure("runtime_binding"))?.view().await?};
        if (!from_exit && latest["alive"]!=true) || latest["in_progress"]==true || !latest["question"].is_null() || latest["pending"].as_array().is_none_or(|v|!v.is_empty())
            || latest["conversation"]!=binding.conversation {return Err(failure("lifecycle_busy"));}
        let phase=format!("claude-reopen:{id}");
        if let Some(handle)=&handle {
            if from_exit {handle.queue(format!("restart-root:{id}"),Action::Prepare {id:id.into(),payload:json!({"operation_id":id,"kind":"restart","payload":{}}),entry_id:None}).await?;}
            handle.queue(format!("{phase}:prepare"),Action::Prepare {id:phase.clone(),payload:json!({"logical_id":id,"kind":"claude_reopen","conversation":binding.conversation,"generation":generation}),entry_id:None}).await?;
            self.close_locked(key,generation,false).await?;
        }
        let lease=wait_lease(&target.lease_path).await?;
        let mut store=open_observed_store(&target.state_path,&target.projection_dir,QueueState::new(key,generation,name,vec![])).map_err(|_|failure("queue_io"))?;
        let cancelled=context.as_ref().is_some_and(|ctx|ctx.cancelled.load(std::sync::atomic::Ordering::Acquire));
        let (current_generation,next_generation)=super::lifecycle::retry_fence(&binding,store.state(),id,attempt,cancelled,None)?;
        let intent=json!({"operation_id":id,"key":key,"conversation":binding.conversation,"from_generation":generation,"target_generation":next_generation});
        store.exec(current_generation,&format!("{phase}:intent:{attempt}"),ClockSample {monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64())},Action::AdvanceLifecycle {generation:current_generation,state:json!({"claude_lifecycle_intent":intent})}).map_err(|_|failure("queue_io"))?;
        if let Some(meta)=store.state().runtime_state.get("metadata").filter(|meta|meta["key"]==key) {target.metadata=meta.clone();}
        if target.metadata["session_id"]!=binding.conversation {return Err(failure("lifecycle_conversation"));}
        let sidecar=self.policy.claude_sidecar_dir()?.join(format!("{name}.json"));
        let persisted:Value=serde_json::from_slice(&super::queue::read_replaced(&sidecar).map_err(|_|failure("lifecycle_sidecar_read"))?).map_err(|_|failure("lifecycle_sidecar_read"))?;
        if persisted["key"]!=key || persisted["session_id"]!=binding.conversation {return Err(failure("lifecycle_conversation"));}
        let sidecar_expected_pid=if persisted["cano"].is_null() {0} else {persisted["cano"]["pid"].as_u64().and_then(|pid|u32::try_from(pid).ok()).ok_or_else(||failure("lifecycle_sidecar_read"))?};
        if attempt>0 && persisted["cano"]["pid"].as_u64().and_then(|p|u32::try_from(p).ok()).is_some_and(|pid|process::liveness(pid,key)==process::Liveness::Ours) {return Err(failure("relaunch_previous_still_alive"));}
        let step=format!("{phase}:attempt:{attempt}");
        let clock=ClockSample {monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64())};
        store.exec(current_generation,&format!("{step}:prepare"),clock,Action::Prepare {id:step.clone(),payload:json!({"logical_id":id,"kind":"claude_spawn_attempt","attempt":attempt}),entry_id:None}).map_err(|_|failure("queue_io"))?;
        store.exec(current_generation,&format!("{step}:dispatch"),clock,Action::BeginDispatch {id:step.clone(),wire_id:step.clone(),staged:false}).map_err(|_|failure("queue_io"))?;
        if let Some(process)=&process && !procs.recipe(process.pid).map_err(|_|failure("lifecycle_process_read"))?.same_process(process) {return Err(failure("lifecycle_process_changed"));}
        let original=process::Cano {pid:target.binding.pid,escuta:target.binding.escuta.clone(),token:target.binding.token.clone(),ts:original_birth,versao:target.binding.versao,extra:Default::default()};
        process::kill(&original,key,&sidecar_dir).await.map_err(|e|RuntimeError::new(e.code(),"o cano original não foi encerrado"))?;
        if context.as_ref().is_some_and(|ctx|ctx.cancelled.load(std::sync::atomic::Ordering::Acquire)) {return Err(failure("lifecycle_cancelled"));}
        let started=process::spawn_recipe(prepared).await;
        let cano=match started {
            Ok(cano)=>cano,
            Err(error)=> {
                let clock=ClockSample {monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64())};
                let mut failed_target=target.clone();failed_target.binding.pid=sidecar_expected_pid;
                if super::lifecycle::patch_sidecar_in(&self.policy.claude_sidecar_dir()?,&failed_target,&json!({"cano":null}))?["updated"]!=true {return Err(failure("lifecycle_sidecar_changed"));}
                store.exec(current_generation,&format!("{step}:failed"),clock,Action::Finish {id:step.clone(),status:super::queue::Status::Unknown,result:json!({"error_code":error.code(),"alive":false})}).map_err(|_|failure("queue_io"))?;
                let error=RuntimeError::new(error.code(),"a sessão não reabriu e ficou sem processo; nenhum modo foi confirmado");
                super::actor::mark_live_error(&self.live_sender(name),&error.code,&error.message);return Err(error);
            },
        };
        recipe.pin_settings(i64::from(cano.pid),cano.extra["process_birth"].as_f64().ok_or_else(||failure("lifecycle_process_birth_missing"))?)?;
        let mut launched_guard=process::RelaunchGuard::new(&cano,key,&sidecar_dir,recipe.clone());
        if context.as_ref().is_some_and(|ctx|ctx.cancelled.load(std::sync::atomic::Ordering::Acquire)) {return Err(failure("lifecycle_cancelled"));}
        if self.entries.lock().await.iter().any(|(other,entry)|entry.name==name && other!=key) {return Err(failure("runtime_binding"));}
        target.metadata["cano"]=serde_json::to_value(&cano).map_err(|_|failure("cano_json"))?;
        target.metadata["permission_mode"]=Value::Null;
        target.metadata["lifecycle_pending"]=json!(true);
        target.metadata["initialized"]=json!(false);
        target.metadata["runtime_counter"]=json!(view["runtime_counter"].as_u64().unwrap_or(0).max(store.state().runtime_state["view"]["runtime_counter"].as_u64().unwrap_or(0)));
        target.metadata["previous_non_plan"]=view["previous_non_plan"].clone();
        target.metadata["session_id"]=json!(binding.conversation);
        target.generation=next_generation;
        target.binding=CanoBinding {pid:cano.pid,escuta:cano.escuta.clone(),token:cano.token.clone(),versao:cano.versao};
        let clock=ClockSample {monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64())};
        store.exec(current_generation,&format!("{step}:advance"),clock,Action::AdvanceLifecycle {generation:target.generation,state:json!({"metadata":target.metadata})}).map_err(|_|failure("queue_io"))?;
        let mut original_target=target.clone();original_target.generation=generation;original_target.metadata["cano"]=serde_json::to_value(&original).unwrap();
        original_target.binding=CanoBinding {pid:sidecar_expected_pid,escuta:original.escuta.clone(),token:original.token.clone(),versao:original.versao};
        if super::lifecycle::patch_sidecar_in(&self.policy.claude_sidecar_dir()?,&original_target,&json!({"cano":serde_json::to_value(&cano).unwrap()}))?["updated"]!=true {return Err(failure("lifecycle_sidecar_changed"));}
        drop(store);drop(lease);
        let result=async {
            self.open_headless_locked(target.clone(),None,false,false).await?;
            if let Some(entry)=self.entries.lock().await.get_mut(key) {
                let fresh=entry.relaunch.as_ref().ok_or_else(||failure("relaunch_recipe_missing"))?;
                let (pid,birth)=fresh.agent_identity();recipe.pin_settings(pid,birth)?;
                entry.settings_owner=Some(recipe.clone());entry.auto_respawn=auto_respawn;
            }
            let handle=self.entry(key,target.generation).await?;
            let deadline=tokio::time::Instant::now()+super::claude_reopen::STARTUP_WAIT;
            loop {
                let snapshot=handle.snapshot().await?;
                if !snapshot["error"].is_null() || snapshot["view"]["alive"]==false {return Err(failure("relaunch_initialize"));}
                if snapshot["view"]["initialized"]==true && snapshot["view"]["conversation"]==binding.conversation {break;}
                if tokio::time::Instant::now()>=deadline {return Err(failure("relaunch_initialize_timeout"));}
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let confirmed=handle.command(RuntimeCommand {operation_id:format!("boot-confirm:{id}:{attempt}"),kind:OperationKind::SetPermissionMode,payload:json!({"mode":selected})}).await?;
            if confirmed.disposition!=Disposition::Accepted {return Err(failure("relaunch_permission_unconfirmed"));}
            let view=handle.view().await?;
            if view["permission_mode"]!=selected || view["conversation"]!=binding.conversation {return Err(failure("relaunch_permission_unconfirmed"));}
            let EntryHandle::Headless(actor)=&handle else {return Err(failure("lifecycle_provider"));};
            actor.lifecycle_ready(crate::interactions::InteractionBinding {key:key.into(),conversation:binding.conversation.clone(),generation:target.generation},format!("boot-confirm:{id}:{attempt}"),selected.clone()).await?;
            let payload=json!({"mode":selected,"current":selected,"previous_non_plan":view["previous_non_plan"],"reopened":true});
            handle.queue(format!("{phase}:root-finish"),Action::Finish {id:id.into(),status:super::queue::Status::Accepted,result:serde_json::to_value(RuntimeReply {operation_id:id.into(),disposition:Disposition::Accepted,payload:payload.clone()}).unwrap()}).await?;
            handle.queue(format!("{phase}:finish"),Action::Finish {id:phase.clone(),status:super::queue::Status::Accepted,result:payload.clone()}).await?;
            launched_guard.disarm();
            Ok(payload)
        }.await;
        if let Err(error)=&result {
            let stopped=self.close_locked(key,target.generation,false).await;
            if let Err(stop)=stopped {tracing::warn!(key,code=%stop.code,"ator do relançamento não foi encerrado");}
            if let Err(stop)=process::kill(&cano,key,&sidecar_dir).await {tracing::warn!(key,code=stop.code(),"cano não confirmado não foi encerrado");}
            super::actor::mark_live_error(&self.live_sender(name),&error.code,&error.message);
            // Como o Python: o bypass pedido que não pegou (a CLI recusa o `initialize`) volta a conversa ao
            // modo de antes num processo novo, em vez de deixá-la parada até alguém reabrir à mão.
            if requested==Some("bypassPermissions") && !from_exit && let Some(previous)=view["permission_mode"].as_str().filter(|mode|*mode!="bypassPermissions") {
                let context=Arc::new(super::lifecycle::HeadlessOperation {target:target.clone(),
                    binding:crate::interactions::InteractionBinding {key:key.into(),conversation:binding.conversation.clone(),generation:target.generation},
                    recipe:recipe.clone(),view:view.clone(),birth:cano.extra["process_birth"].as_f64().unwrap_or(0.0),auto:auto_respawn,
                    cancelled:Arc::new(std::sync::atomic::AtomicBool::new(false))});
                let restored=Box::pin(self.reopen_headless_locked(name,key,target.generation,&format!("{id}:restore"),Some(previous),true,Some(context),0)).await;
                return Err(match restored {
                    Ok(_)=>RuntimeError::new("erro_permissao_reabrir",&format!("a sessão não reabriu em bypass ({}) e voltou ao modo de antes",error.code)),
                    Err(restore)=>RuntimeError::new(&error.code,&format!("a sessão não reabriu em bypass e não voltou ao modo de antes ({}); ela ficou sem processo",restore.code)),
                });
            }
        }
        result
    }

    /// Callback do Monitor: a ausência só encerra o vínculo que ele estava observando.
    pub async fn dead(&self,name:&str,key:&str,conversation:&str,generation:u64)->Result<crate::state::facts::Dead,RuntimeError> {
        use crate::state::facts::Dead;
        let barrier=self.barrier(key).await;let _guard=barrier.lock().await;
        let (terminal,headless,closed)={
            let entries=self.entries.lock().await;
            if entries.iter().any(|(other,entry)|entry.name==name && (other!=key || entry.generation!=generation)) {return Ok(Dead::InTransfer);}
            match entries.get(key) {
                Some(entry) if entry.name==name && entry.generation==generation=>match &entry.handle {
                    EntryHandle::Terminal {target,..} if target.binding.conversation==conversation=>(Some(target.clone()),None,None),
                    EntryHandle::Headless(_) if entry.provider=="claude"=> {
                        let actual=entry.live.borrow().as_ref().and_then(|state|state.binding.clone()).ok_or_else(||failure("lifecycle_binding_unavailable"))?;
                        if !super::lifecycle::matches_life(&actual,key,conversation,generation) {return Ok(Dead::InTransfer);}
                        let target=entry.runtime_target.clone().ok_or_else(||failure("lifecycle_target_unavailable"))?;
                        let closed=super::lifecycle::ClosedLife {name:name.into(),binding:actual,pid:i64::from(target.binding.pid),birth:entry.cano_birth.ok_or_else(||failure("lifecycle_process_birth_missing"))?,state_path:target.state_path.clone(),lease_path:target.lease_path.clone(),projection:target.projection_dir.clone()};
                        (None,Some(target),Some(closed))
                    },
                    _=>return Ok(Dead::InTransfer),
                },
                None=>(None,None,barrier.closed.lock().map_err(|_|failure("lifecycle_closed_record"))?.clone()),
                _=>return Ok(Dead::InTransfer),
            }
        };
        let _ingress=super::lifecycle::ClosedIngress::acquire(&self.ingress,name).await?;
        let procs=crate::list::procs::SystemProcs::default();
        if terminal.is_none() {
            let closed=closed.ok_or_else(||failure("state_lifecycle_binding_missing"))?;
            if closed.name!=name || !super::lifecycle::matches_life(&closed.binding,key,conversation,generation) {return Ok(Dead::InTransfer);}
            if !super::lifecycle::process_absent(&procs,closed.pid,closed.birth)? {return Ok(Dead::InTransfer);}
            let sidecar=self.policy.claude_sidecar_dir()?.join(format!("{name}.json"));
            match super::queue::read_replaced(&sidecar) {
                Ok(bytes)=> {let _:Value=serde_json::from_slice(&bytes).map_err(|_|failure("lifecycle_sidecar_read"))?;return Ok(Dead::InTransfer);},
                Err(error) if error.kind()==std::io::ErrorKind::NotFound=>{},
                Err(_)=>return Err(failure("lifecycle_sidecar_read")),
            }
            if headless.is_some() {self.close_locked(key,generation,false).await?;}
            let lease=wait_lease(&closed.lease_path).await?;
            let mut store=open_observed_store(&closed.state_path,&closed.projection,QueueState::new(key,generation,name,vec![])).map_err(|_|failure("queue_io"))?;
            if store.state().owner_key!=key || store.state().generation!=generation {return Ok(Dead::InTransfer);}
            let clock=ClockSample {monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64())};
            store.exec(generation,&format!("dead-clear:{key}:{generation}"),clock,Action::Clear).map_err(|_|failure("queue_io"))?;
            if let Some(interactions)=&self.interactions {interactions.forget_binding(&closed.binding).map_err(crate::interactions::runtime_error)?;}
            self.forget_claude_rate(&closed.binding)?;
            if let Some(plugin)=&self.plugin {plugin.forget(key).map_err(|error|failure(error.0))?;}
            drop(store);drop(lease);
            return Ok(Dead::Ok);
        }
        let target=terminal.unwrap();
        // Tabela lida com sucesso e pid original ausente: erro de captura não equivale a morte.
        if !super::lifecycle::process_absent(&procs,i64::from(target.metadata.agent_pid),target.metadata.agent_birth)? {return Ok(Dead::InTransfer);}
        let io=crate::terminal_input::ProcessIo::default();
        // Pane morto com a sessão do multiplexador de pé (`remain-on-exit`): a fila fica para depois do
        // `/resume`, como no Python; só a sessão que sumiu leva a fila junto.
        let gone=match super::lifecycle::pane(&io,&target.binding).await {
            Ok(pane) if !pane.dead=>return Ok(Dead::InTransfer),
            Ok(_)=>false,
            Err(error)=> {
                // Se a sessão sumiu, a lista do multiplexador deve provar isso; silêncio não prova.
                use crate::terminal_input::{TerminalIo,CommandRequest};
                let (program,prefix)=target.binding.mux_argv.split_first().ok_or_else(||failure("lifecycle_mux"))?;
                let mut args=prefix.to_vec();args.extend(["list-sessions".into(),"-F".into(),"#{session_name}\t#{session_created}".into()]);
                let list=io.command(CommandRequest {program:program.clone(),args,stdin:vec![]}).await.map_err(|_|failure("lifecycle_mux"))?;
                if !list.success {return Err(error);}
                let text=std::str::from_utf8(&list.stdout).map_err(|_|failure("lifecycle_capture"))?;
                if session_of_life(text,name,target.binding.created) {return Err(error);}
                true
            },
        };
        // A chave/geração ficou presa pela barreira; callbacks de A nunca chegam ao Store de B.
        self.close_locked(key,generation,false).await?;
        let lease=wait_lease(&target.lease_path).await?;
        let target=target.clone();
        tokio::task::spawn_blocking(move || {
            let _lease=lease;
            let mut store=open_observed_store(&target.state_path,&target.projection_dir,QueueState::new(&target.key,target.generation,&target.name,vec![])).map_err(|_|failure("queue_io"))?;
            if store.state().owner_key!=target.key || store.state().generation!=generation {return Err(failure("runtime_generation"));}
            let clock=ClockSample {monotonic_s:0.0,epoch_s:SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0,|d|d.as_secs_f64())};
            if gone {store.exec(generation,&format!("dead-clear:{key}:{generation}",key=target.key),clock,Action::Clear).map_err(|_|failure("queue_io"))?;}
            store.exec(generation,&format!("dead-state:{key}:{generation}",key=target.key),clock,Action::AdvanceLifecycle {generation,state:json!({"terminal_lifecycle":{"closed":true,"conversation":target.binding.conversation}})}).map_err(|_|failure("queue_io"))?;
            store.flush().map_err(|_|failure("queue_io"))?;
            Ok::<_,RuntimeError>(())
        }).await.map_err(|_|failure("lifecycle_worker"))??;
        Ok(Dead::Ok)
    }

    /// Sessão fora do Rust: o feed mostra a parada (`None`), e o canal sem receptor sai do mapa.
    async fn clear_live(&self,name:&str) {
        // Outra vida com o mesmo nome (reaberta antes deste fechamento) segue dona do canal.
        if self.entries.lock().await.values().any(|entry|entry.name == name) { return; }
        {
            let mut map=self.terminal_status.lock().unwrap_or_else(|e|e.into_inner());
            // Cópia fora do mapa é o ator de outra vida com o mesmo nome, que nasce antes de entrar em
            // `entries`: zerar ou tirar o canal dele deixaria o monitor sem status.
            if let Some(sender)=map.get(name) && sender.sender_count()==1 {
                let failed=sender.borrow().error.is_some();
                if !failed {
                    sender.send_replace(Default::default());
                    if sender.receiver_count()==0 { map.remove(name); }
                }
            }
        }
        let mut map = self.live.lock().unwrap_or_else(|e|e.into_inner());
        if let Some(sender) = map.get(name) && sender.sender_count() == 1 {
            // Vida que acabou com erro: o problema fica até a próxima abertura, que escreve por cima.
            // ponytail: o canal com erro de sessão apagada fica no mapa; um por nome, sem crescer.
            if sender.borrow().as_ref().is_some_and(|state|state.error.is_some()) { return; }
            sender.send_replace(None);
            if sender.receiver_count() == 0 { map.remove(name); }
        }
    }
    async fn barrier(&self,key:&str) -> Arc<super::lifecycle::Barrier> {
        self.lifecycle.lock().await.entry(key.into()).or_default().clone()
    }
    /// Chave do ator de entrada terminal da sessão `name` e o retrato dele; `None` sem ator aberto.
    pub async fn terminal_view(&self,name:&str) -> Option<(String,Value)> {
        let found = self.entries.lock().await.iter().find_map(|(key,entry)| match &entry.handle {
            EntryHandle::Terminal {target,handle} if target.name==name=>Some((key.clone(),handle.clone())),
            _=>None,
        });
        let (key,handle) = found?;
        match handle.snapshot().await {
            Ok(view)=>Some((key,view)),
            Err(error)=>Some((key,json!({"error":error.code,"view":{}}))),
        }
    }
    /// Entrada aberta da sessão `name`, para escrever. Chamar depois do `ingress().enter`: a procurada
    /// antes de esperar a porta pode ser a que o relançamento parou.
    /// `healthy` é a negação do `_rust_failed` do Python; `terminal_facts` conta como doente aqui
    /// (vínculo trocado, só o `prepare_session` refaz), `receipt_scan` não.
    pub async fn writable(&self,name:&str) -> Option<WriteTarget> {
        // Nome repetido é defeito de quem abriu a entrada; a escrita vai para a geração mais nova.
        let (key,generation,provider,handle) = self.entries.lock().await.iter().filter(|(_,e)|e.name==name).max_by_key(|(_,e)|e.generation)
            .map(|(key,e)|(key.clone(),e.generation,e.provider.clone(),e.handle.clone()))?;
        let terminal = handle.has_terminal();
        let probed = probe(&handle).await;
        Some(WriteTarget { key,generation,provider,terminal,healthy:probed==Some(true),busy:probed.is_none(),handle })
    }
    /// Ocupado não é doente: a escrita que achou o ator ocupado espera a resposta dele até o teto; sem resposta, travado.
    /// A saúde depois de esperar o ator ocupado; `None`: não respondeu no teto da escrita (travado).
    pub async fn settle_busy(&self,name:&str,target:&WriteTarget) -> Option<bool> {
        self.diag.report("runtime.write_actor_busy",name,"actor_busy","o ator não respondeu em 1 s; a escrita espera a vez dele");
        let settled = probe_within(&target.handle,WRITE_BUSY_LIMIT).await;
        if settled.is_none() {
            self.diag.report("runtime.write_actor_stuck",name,"actor_stuck","o ator não respondeu no teto da escrita; tratado como travado");
        }
        settled
    }
    /// A saúde que o painel da fila mostra: `None` quando o ator não respondeu no prazo (ocupado entregando),
    /// para quem pergunta manter o último valor em vez de piscar os botões a cada entrega. A adormecida não tem
    /// ator e o painel age no arquivo da fila dela; acordando, os botões somem até a vida nova.
    pub async fn write_health(&self,name:&str) -> Option<bool> {
        let handle = self.entries.lock().await.values().filter(|e|e.name==name).max_by_key(|e|e.generation).map(|e|e.handle.clone());
        match handle {
            Some(handle)=>probe(&handle).await,
            None=>Some(self.waking_key(name).is_none() && self.asleep(name).await.is_some()),
        }
    }
    /// Os botões do painel da fila: `(tirar/editar/mover, orientar)`. Sem terminal, os três primeiros vão à fila do
    /// ator mesmo com o agente fora do ar (`route_write`), e orientar segue a saúde da escrita; ator encerrado não
    /// tem nenhum. `None`: o ator não respondeu no prazo, e o painel fica como estava.
    pub async fn queue_panel_caps(&self,name:&str) -> Option<(bool,bool)> {
        let handle = self.entries.lock().await.values().filter(|e|e.name==name).max_by_key(|e|e.generation).map(|e|e.handle.clone());
        match handle {
            Some(handle) if !handle.has_terminal() => match tokio::time::timeout(Duration::from_secs(1),handle.snapshot()).await {
                Ok(Ok(view)) => Some((true,healthy(false,&view))),
                Ok(Err(_)) => Some((false,false)),
                Err(_) => None,
            },
            _ => self.write_health(name).await.map(|health|(health,health)),
        }
    }
    /// A entrada mais nova do nome é de terminal? Sem retrato: serve a decisão que vem antes da porta.
    pub async fn is_terminal(&self,name:&str) -> bool {
        self.entries.lock().await.values().filter(|e|e.name==name).max_by_key(|e|e.generation)
            .is_some_and(|e|e.handle.has_terminal())
    }
    /// Leitura pura: quem exclui já pode segurar exclusividade.
    pub async fn account_usage(&self, key: &crate::accounts::AccountKey) -> crate::accounts::UsageFacts {
        let entries = self.entries.lock().await;
        let sessions = entries.values().filter(|entry| entry.account_key.as_ref().is_some_and(|account| account == key))
            .map(|entry| entry.name.clone()).collect();
        crate::accounts::UsageFacts { complete: true, sessions, ..Default::default() }
    }

    /// Alguma sessão Codex da conta com turno em andamento. Ator que não responde não segura a manutenção.
    pub(crate) async fn codex_working(&self,key:&crate::accounts::AccountKey) -> bool {
        let handles:Vec<_> = self.entries.lock().await.values()
            .filter(|entry|entry.provider == "codex" && entry.account_key.as_ref() == Some(key)).map(|entry|entry.handle.clone()).collect();
        for handle in handles {
            if tokio::time::timeout(Duration::from_secs(5),handle.view()).await.is_ok_and(|view|view.is_ok_and(|view|view["in_progress"] == true)) { return true; }
        }
        false
    }

    pub async fn refresh_hooks(&self,key:&crate::accounts::AccountKey) -> Value {
        static CALLS:AtomicU64 = AtomicU64::new(0);
        let sessions:Vec<_> = self.entries.lock().await.values()
            .filter(|entry|entry.provider == "codex" && entry.account_key.as_ref() == Some(key))
            .map(|entry|(entry.name.clone(),entry.handle.clone())).collect();
        let results = futures_util::future::join_all(sessions.into_iter().map(|(name,handle)|async move {
            let command = RuntimeCommand { operation_id:format!("refresh-hooks:{}:{}",std::process::id(),CALLS.fetch_add(1,std::sync::atomic::Ordering::Relaxed)),
                kind:OperationKind::RefreshHooks,payload:json!({}) };
            match tokio::time::timeout(Duration::from_secs(35),handle.command(command)).await {
                Ok(Ok(reply)) => json!({"session":name,"ok":reply.disposition == Disposition::Accepted,
                    "approval_required":reply.payload["approval_required"] == true}),
                Ok(Err(error)) => {
                    tracing::warn!(session=%name,code=%error.code,"não foi possível recarregar a aprovação dos hooks");
                    json!({"session":name,"ok":false,"approval_required":true,"error":error.code})
                }
                Err(_) => {
                    tracing::warn!(session=%name,"o Codex não confirmou a recarga dos hooks no prazo");
                    json!({"session":name,"ok":false,"approval_required":true,"error":"hook_trust_timeout"})
                }
            }
        })).await;
        json!({"ok":results.iter().all(|result|result["ok"] == true),
            "approval_required":results.iter().any(|result|result["approval_required"] == true),"sessions":results})
    }

    pub async fn snapshots(&self) -> Result<Vec<RuntimeEvent>,RuntimeError> {
        let entries:Vec<_> = self.entries.lock().await.iter().map(|(key,entry)|(key.clone(),entry.generation,entry.handle.clone())).collect();
        let mut output = Vec::new();
        for (key,generation,handle) in entries {
            // Uma sessão sem ator não tira o retrato das outras: ela fica de fora até ser liberada.
            match handle.snapshot().await {
                Ok(data)=>output.push(RuntimeEvent { key,generation,revision:data["revision"].as_u64().unwrap_or(0),channel:"snapshot".into(),data }),
                Err(error)=>if crate::warn_limit::allow(Some(&key),&error.code) { tracing::warn!(key,code=%error.code,"sessão fora do retrato inicial dos eventos") },
            }
        }
        Ok(output)
    }
    /// Retrato de todas as sessões, por chave, para a lista. Diferente de `snapshots`, a sessão cujo
    /// ator não respondeu fica com `{"error": código}`: fora do retrato ela pareceria parada.
    /// Chave → (nome, estado da fila, início da vida) das entradas abertas: o relatório de diagnóstico
    /// conta o que espera sem pedir ao ator. Sem início conhecido, 0 (conta também a vida anterior).
    pub async fn queue_files(&self) -> BTreeMap<String,(String,std::path::PathBuf,f64)> {
        self.entries.lock().await.iter().map(|(key,entry)| {
            let (path,created) = match (&entry.handle,&entry.runtime_target) {
                (EntryHandle::Terminal {target,..},_) => (target.state_path.clone(),target.created),
                (EntryHandle::OtherTerminal {target,..},_) => (target.state_path.clone(),target.created),
                (EntryHandle::CodexTerminal {target,..},_) => { let t = target.runtime_target(); (t.state_path,t.created) },
                (_,Some(target)) => (target.state_path.clone(),target.created),
                _ => (entry.lease_path.with_extension("json"),0.0),
            };
            (key.clone(),(entry.name.clone(),path,created))
        }).collect()
    }
    pub async fn list_snapshots(&self) -> BTreeMap<String,Value> {
        let entries:Vec<_> = self.entries.lock().await.iter().map(|(key,entry)|(key.clone(),entry.handle.clone())).collect();
        let asks = entries.into_iter().map(|(key,handle)| async move {
            let data = match tokio::time::timeout(Duration::from_secs(1),handle.snapshot()).await {
                Ok(Ok(data))=>data,
                Ok(Err(error))=>json!({"error":error.code}),
                Err(_)=>json!({"error":"runtime_snapshot_timeout"}),
            };
            (key,data)
        });
        futures_util::future::join_all(asks).await.into_iter().collect()
    }
    pub async fn list_snapshots_readonly(&self) -> BTreeMap<String,Value> {
        let entries=self.entries.lock().await;
        entries.iter().map(|(key,entry)| {
            let unavailable=||json!({"key":key,"generation":entry.generation,"error":"runtime_live_unavailable"});
            let data=match &entry.handle {
                EntryHandle::Terminal {target,..} if target.key==*key && target.generation==entry.generation=>{
                    match self.terminal_states.as_ref().and_then(|states|states.get(&entry.name,Some(&target.binding.conversation))) {
                        Some(state)=>json!({"key":key,"generation":entry.generation,"error":state.problema,"view":{"alive":state.state!="dead","conversation":target.binding.conversation,"headless":false,"public_state":&*state}}),
                        None=>unavailable(),
                    }
                },
                EntryHandle::Terminal {..}=>unavailable(),
                _=>match entry.live.borrow().clone() {
                    Some(live) if live.binding.as_ref().is_some_and(|binding|binding.key==*key && binding.generation==entry.generation && !binding.conversation.is_empty()) && live.public_state["state"].is_string()=>{
                        json!({"key":key,"generation":entry.generation,"error":live.error.as_ref().map(|error|&error.0),"view":{"alive":live.public_state["state"]!="dead","conversation":live.binding.as_ref().map(|binding|&binding.conversation),"headless":matches!(entry.handle,EntryHandle::Headless(_)),"public_state":live.public_state,
                            "current_model":live.usage["current_model"],"token_usage":live.usage["token_usage"],"cost":live.usage["cost"],"usage_windows":live.usage["usage_windows"],"subagent_states":live.subagent_states}})
                    },
                    _=>unavailable(),
                },
            };(key.clone(),data)
        }).collect()
    }
    pub async fn shutdown(&self) -> Result<(),RuntimeError> {
        self.stop_other_watch();
        let entries:Vec<_> = self.entries.lock().await.iter().map(|(key,entry)|(key.clone(),entry.generation)).collect();
        for (key,generation) in entries { self.close(&key,generation).await?; }
        Ok(())
    }
}

#[derive(Clone)]
struct Gateway { registry:Arc<RuntimeRegistry>,secret:String,instance:String,protocol:u32 }

pub fn startup_line(protocol:u32,instance:&str,port:u16) -> String {
    json!({"type":"runtime_ready","protocol":protocol,"instance":instance,"port":port}).to_string()
}

pub async fn serve(listener:tokio::net::TcpListener,registry:Arc<RuntimeRegistry>,secret:String,instance:String,protocol:u32) -> std::io::Result<()> {
    if !listener.local_addr()?.ip().is_loopback() { return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied,"IPC somente no loopback")); }
    let state = Gateway { registry,secret,instance,protocol };
    let router = Router::new().route("/runtime/op",post(operation)).route("/runtime/events",get(events))
        .layer(middleware::from_fn_with_state(state.clone(),authorize)).with_state(state);
    axum::serve(axum::serve::ListenerExt::tap_io(listener,crate::nodelay),router.into_make_service_with_connect_info::<SocketAddr>()).await
}

async fn authorize(State(state):State<Gateway>,request:Request,next:Next) -> Response {
    let local = request.extensions().get::<ConnectInfo<SocketAddr>>().is_some_and(|info|info.0.ip().is_loopback());
    let secret = request.headers().get("x-hangar-internal").map(|h|h.as_bytes()).unwrap_or(&[]);
    let instance = request.headers().get("x-hangar-runtime-instance").map(|h|h.as_bytes()).unwrap_or(&[]);
    if !local || secret.ct_eq(state.secret.as_bytes()).unwrap_u8() != 1 || instance.ct_eq(state.instance.as_bytes()).unwrap_u8() != 1 {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !state.registry.startup.is_ready() { return hangar_core::startup::unavailable(); }
    next.run(request).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    protocol:u32,instance:String,key:String,generation:u64,operation_id:String,clock:ClockSample,command:Value,
}

async fn operation(State(state):State<Gateway>,request:Request) -> Response {
    let body = match to_bytes(request.into_body(),MAX_ENVELOPE).await { Ok(body)=>body,Err(_)=>return refuse(StatusCode::PAYLOAD_TOO_LARGE,None,"body") };
    let envelope:Envelope = match serde_json::from_slice(&body) { Ok(envelope)=>envelope,Err(_)=>return refuse(StatusCode::BAD_REQUEST,None,"envelope") };
    let _ = envelope.clock;
    let mismatch = if envelope.protocol != state.protocol { Some("protocol") } else if envelope.instance != state.instance { Some("instance") }
        else if envelope.operation_id.is_empty() { Some("operation_id") } else { None };
    if let Some(check) = mismatch { return refuse(StatusCode::CONFLICT,Some(&envelope.key),check); }
    let result = dispatch(&state.registry,&envelope).await;
    match result {
        Ok(result)=>json_response(StatusCode::OK,json!({"ok":true,"result":result})),
        Err(error)=>{
            if crate::warn_limit::allow(Some(&envelope.key),&error.code) {
                // Só o nome vem do descritor: o resto dele é caminho e credencial do cano.
                let name = envelope.command["descriptor"]["name"].as_str().unwrap_or("");
                tracing::warn!(key=%envelope.key,session=%name,kind=%envelope.command["kind"].as_str().unwrap_or("?"),
                    code=%error.code,reason=%error.message,"runtime recusou operação");
            }
            json_response(StatusCode::SERVICE_UNAVAILABLE,json!({"ok":false,"error_code":error.code,"message":error.message}))
        }
    }
}

/// Recusa antes do despacho: diz qual conferência falhou, sem o corpo.
fn refuse(status:StatusCode,key:Option<&str>,check:&'static str) -> Response {
    if crate::warn_limit::allow(key,check) {
        tracing::warn!(status=status.as_u16(),key=%key.unwrap_or(""),check=%check,"runtime recusou envelope");
    }
    status.into_response()
}

/// `EnterWorktree` e `ExitWorktree` movem o transcript sem trocar a conversa. A pasta sai do registro nativo;
/// só sem ele a busca varre `projects/`, porque transcript ainda não nascido passa por aqui a cada tique.
fn moved_transcript(target:&super::terminal::TerminalTarget)->Option<PathBuf> {
    if target.transcript.exists() {return None;}
    let (config,sid,pid)=(&target.metadata.config_dir,&target.binding.conversation,i64::from(target.metadata.agent_pid));
    // Com `/clear` e mudança de pasta juntos, o `/clear` vai primeiro: seguir o arquivo antigo recarregaria o chat à toa.
    if super::lifecycle::read_native_conversation(config,pid).is_ok_and(|current|current!=sid.as_str()) {return None;}
    let (projects,file)=(config.join("projects"),format!("{sid}.jsonl"));
    match crate::list::discover::read_native_cwd(config,pid) {
        Some(cwd)=>Some(projects.join(hangar_workspace::worktrees::sanitize_cwd(&cwd)).join(file)).filter(|path|path.exists()),
        None=>std::fs::read_dir(projects).into_iter().flatten().flatten().map(|dir|dir.path().join(&file)).find(|path|path.is_file()),
    }
}
fn same_terminal_life(old:&super::terminal::TerminalTarget,new:&super::terminal::TerminalTarget) -> bool {
    old.key==new.key && old.name==new.name && old.binding.pane==new.binding.pane && old.binding.created==new.binding.created
        && old.binding.conversation==new.binding.conversation && old.binding.generation==new.binding.generation
        && old.metadata.agent_pid==new.metadata.agent_pid && crate::terminal_facts::same_birth(old.metadata.agent_birth,new.metadata.agent_birth)
        && old.state_path==new.state_path && old.projection_dir==new.projection_dir && old.lease_path==new.lease_path
}

fn json_response(status:StatusCode,value:Value) -> Response {
    (status,[("content-type","application/json")],value.to_string()).into_response()
}

async fn dispatch(registry:&RuntimeRegistry,envelope:&Envelope) -> Result<Value,RuntimeError> {
    let command = &envelope.command;
    let kind = command["kind"].as_str().ok_or_else(||failure("command_kind"))?;
    let fields:&[&str] = match kind {
        "open"=>&["kind","descriptor","launch"],
        "submit"=>&["kind","text","steer","pre_transcript"],
        "control"=>&["kind","control","payload"],
        "queue"=>&["kind","action"],
        "ingress"=>&["kind","name","closed","held"],
        "close"=>&["kind","kill"],
        "snapshot" | "drain" | "confirm" | "ensure_projection"=>&["kind"],
        _=>return Err(failure("command_kind")),
    };
    if !command.as_object().is_some_and(|object|object.keys().all(|key|fields.contains(&key.as_str()))) {
        return Err(failure("command_fields"));
    }
    if kind == "ingress" {
        let name = command["name"].as_str().filter(|n|!n.is_empty()).ok_or_else(||failure("ingress_payload"))?;
        let closed = command["closed"].as_bool().ok_or_else(||failure("ingress_payload"))?;
        // `held`: fechamento da troca de conversa; a reabertura correspondente leva o mesmo `held`.
        let held = match &command["held"] { Value::Null=>false, value=>value.as_bool().ok_or_else(||failure("ingress_payload"))? };
        let gates = registry.ingress();
        if closed {registry.cancel_lifecycle_name(name).await;}
        match (closed,held) {
            (true,false)=>gates.close(name,INGRESS_CLOSE_WAIT).await.map_err(|_|failure("ingress_busy"))?,
            (true,true)=>gates.hold(name,INGRESS_CLOSE_WAIT).await.map_err(|_|failure("ingress_busy"))?,
            (false,false)=>gates.open(name),
            (false,true)=>gates.release(name),
        }
        return Ok(json!({"closed":closed}));
    }
    if kind == "open" {
        // `launch`: quem abre pode subir o processo (só sem terminal, e só se o gravado não for nosso).
        let launch = match &command["launch"] { Value::Null=>false, value=>value.as_bool().ok_or_else(||failure("open_launch"))? };
        let mut value=command["descriptor"].clone();
        if value["provider"]=="claude" && value["headless"]==false {
            let parsed:Descriptor=serde_json::from_value(value.clone()).map_err(|_|failure("descriptor_shape"))?;
            let binding=terminal_binding(&parsed)?;
            let metadata=crate::terminal_facts::TerminalMetadata::resolve(&parsed.meta,&binding,std::path::Path::new(&parsed.jsonl),None).await.map_err(|error|failure(error.0))?;
            value["meta"]["config_dir"]=json!(metadata.config_dir);value["meta"]["agent_pid"]=json!(metadata.agent_pid);
            value["meta"]["agent_birth"]=json!(metadata.agent_birth);value["meta"]["fingerprint"]=json!(metadata.fingerprint);value["meta"]["message_origin"]=json!(metadata.origin);
        }
        return match descriptor(&value,launch)? {
            Target::Headless(target,sidecar_dir) if launch=>{
                if target.key!=envelope.key || target.generation!=envelope.generation{return Err(failure("runtime_binding"));}
                let sidecar_dir = sidecar_dir.filter(|dir|!dir.as_os_str().is_empty()).ok_or_else(||failure("launch_sidecar_dir"))?;
                registry.open_with_launch(target,sidecar_dir).await
            },
            // Sem terminal com a pasta do arquivo: o Rust administra o processo mesmo sem subir agora (o
            // Claude que cai é religado aqui).
            Target::Headless(target,Some(sidecar_dir)) if !sidecar_dir.as_os_str().is_empty()=>{
                if target.key!=envelope.key || target.generation!=envelope.generation{return Err(failure("runtime_binding"));}
                registry.open_managed(target,sidecar_dir).await
            },
            // Codex sem a pasta do sidecar gravaria o arquivo da sessão pelo Python: recusa.
            Target::Headless(target,_) if target.provider == "codex"=>Err(failure("launch_sidecar_dir")),
            Target::Headless(target,_)=>{
                if target.key!=envelope.key || target.generation!=envelope.generation{return Err(failure("runtime_binding"));}
                registry.open(target).await
            },
            Target::Terminal(_) if launch=>Err(failure("open_launch")),
            Target::Terminal(target)=>{
                if target.key!=envelope.key || target.generation!=envelope.generation{return Err(failure("runtime_binding"));}
                registry.open_terminal(target).await
            }
        };
    }
    if kind == "close" {
        let kill = match &command["kill"] { Value::Null=>false, value=>value.as_bool().ok_or_else(||failure("close_kill"))? };
        return if kill { registry.close_with_kill(&envelope.key,envelope.generation).await } else { registry.close(&envelope.key,envelope.generation).await };
    }
    // Envio, fila e controle seguram a leitura da trava de estacionar: o processo não morre no meio deles, e a
    // sessão estacionada é reaberta pelo arquivo dela antes de atender.
    let resumable = matches!(kind,"submit"|"queue"|"control");
    let barrier = registry.barrier(&envelope.key).await;
    let _parking = if resumable { Some(barrier.park.read().await) } else { None };
    let handle = match registry.entry(&envelope.key,envelope.generation).await {
        Err(missing) if resumable => {
            let parked = barrier.parked.lock().map_err(|_|failure("lifecycle_parked"))?.clone();
            match parked { Some(name) => match registry.open_claude_headless(&name,true).await {
                Some(opened) => { opened?; registry.entry(&envelope.key,envelope.generation).await? },
                None => return Err(missing),
            }, None => return Err(missing) }
        },
        found => found?,
    };
    match kind {
        "submit"=> {
            if matches!(&handle,EntryHandle::Terminal {..}) && (command.get("steer").is_some_and(|value|!value.is_boolean())
                || command.get("pre_transcript").is_some_and(|value|!value.is_boolean())) {return Err(failure("terminal_payload"));}
            // O `steer` do Kimi só aperta Ctrl+S e perderia o texto: lá ele é digitado.
            let typed = matches!(&handle,EntryHandle::Terminal {..})
                || matches!(&handle,EntryHandle::OtherTerminal {target,..} if target.provider == hangar_transcript::Provider::Kimi);
            let kind = if command["steer"] == true && !typed { OperationKind::Steer } else { OperationKind::Input };
            let reply = handle.command(RuntimeCommand { operation_id:envelope.operation_id.clone(),kind,
                payload:json!({"text":command["text"],"pre_transcript":command["pre_transcript"].as_bool().unwrap_or(false)}) }).await?;
            serde_json::to_value(reply).map_err(|_|failure("reply_json"))
        }
        "control"=> {
            if let EntryHandle::Terminal {handle,..}=&handle {
                let control=command["control"].as_str().ok_or_else(||failure("control_kind"))?;
                let reply=handle.control(envelope.operation_id.clone(),control.into(),command["payload"].clone()).await?;
                return serde_json::to_value(reply).map_err(|_|failure("reply_json"));
            }
            let control:OperationKind = serde_json::from_value(command["control"].clone()).map_err(|_|failure("control_kind"))?;
            let reply = handle.command(RuntimeCommand { operation_id:envelope.operation_id.clone(),kind:control,payload:command["payload"].clone() }).await?;
            serde_json::to_value(reply).map_err(|_|failure("reply_json"))
        }
        "queue"=>handle.queue(envelope.operation_id.clone(),serde_json::from_value::<Action>(command["action"].clone()).map_err(|_|failure("queue_action"))?).await,
        "snapshot"=>handle.snapshot().await,
        "drain"=>handle.drain().await,
        "confirm"=>handle.confirm().await,
        "ensure_projection"=>handle.ensure_projection().await,
        _=>Err(failure("command_kind")),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    name:String,key:String,provider:String,headless:bool,meta:Value,jsonl:String,
    projection_dir:std::path::PathBuf,state_path:std::path::PathBuf,lock_path:std::path::PathBuf,generation:u64,
    /// Pasta do arquivo da sessão, onde o cano subido pelo Rust põe socket e log; só no `open` com `launch`.
    #[serde(default)] sidecar_dir:Option<std::path::PathBuf>,
}

/// Sem terminal leva a pasta do arquivo da sessão (`sidecar_dir`), que só o `open` com `launch` usa. O
/// Codex com terminal não abre por aqui: quem o adota é a vigia do Rust.
enum Target {Headless(RuntimeTarget,Option<std::path::PathBuf>),Terminal(super::terminal::TerminalTarget)}

/// Vínculo do pane do Claude com terminal.
fn terminal_binding(descriptor:&Descriptor) -> Result<crate::terminal_input::TerminalBinding,RuntimeError> {
    let binding:crate::terminal_input::TerminalBinding=serde_json::from_value(descriptor.meta["terminal"].clone()).map_err(|_|failure("terminal_binding"))?;
    if binding.generation!=descriptor.generation || binding.name!=descriptor.name || binding.conversation.is_empty() || binding.mux_argv.is_empty()
        || binding.mux_argv.iter().any(|v|v.contains('\0'))
        || (!binding.windows && (!binding.pane.starts_with('%') || binding.pane[1..].parse::<u64>().is_err()))
        || (binding.windows && !binding.pane.starts_with(&format!("={}:",binding.name))) {return Err(failure("terminal_binding"));}
    Ok(binding)
}

fn descriptor(value:&Value,launch:bool) -> Result<Target,RuntimeError> {
    let descriptor:Descriptor = serde_json::from_value(value.clone()).map_err(|_|failure("descriptor_shape"))?;
    if descriptor.meta["key"] != descriptor.key || descriptor.key.is_empty() { return Err(failure("descriptor_binding")); }
    if !descriptor.headless {
        if descriptor.meta.get("cano").is_some(){return Err(failure("descriptor_provider"));}
        if descriptor.provider!="claude" {return Err(failure("descriptor_provider"));}
        let binding = terminal_binding(&descriptor)?;
        if descriptor.jsonl.is_empty() {return Err(failure("terminal_binding"));}
        let metadata=crate::terminal_facts::TerminalMetadata::from_descriptor(&descriptor.meta).map_err(|error|failure(error.0))?;
        return Ok(Target::Terminal(super::terminal::TerminalTarget {metadata,key:descriptor.key,generation:descriptor.generation,name:descriptor.name,
            created:descriptor.meta["created"].as_f64().unwrap_or(binding.created as f64),binding,
            plugin_key:descriptor.meta["plugin_key"].as_str().filter(|key|!key.is_empty()).map(str::to_owned),
            lease_path:descriptor.lock_path,state_path:descriptor.state_path,projection_dir:descriptor.projection_dir,transcript:descriptor.jsonl.into()}));
    }
    if descriptor.meta.get("terminal").is_some(){return Err(failure("descriptor_provider"));}
    let cano = &descriptor.meta["cano"];
    // Subida pedida sem cano gravado: pid 0 é "nenhum", e a subida grava o novo antes de conectar.
    let binding = if launch && cano["pid"].as_u64().is_none_or(|pid|pid == 0) { CanoBinding { pid:0,escuta:String::new(),token:String::new(),versao:2 } }
    else if launch { CanoBinding { pid:cano["pid"].as_u64().and_then(|pid|u32::try_from(pid).ok()).ok_or_else(||failure("cano_pid"))?,
        escuta:cano["escuta"].as_str().unwrap_or_default().into(),token:cano["token"].as_str().unwrap_or_default().into(),
        // Cano vivo da sessão sem `versao` gravada já fala a 2.
        versao:cano["versao"].as_u64().and_then(|version|u32::try_from(version).ok()).unwrap_or(2) } }
    else { CanoBinding { pid:cano["pid"].as_u64().and_then(|pid|u32::try_from(pid).ok()).ok_or_else(||failure("cano_pid"))?,
        escuta:cano["escuta"].as_str().ok_or_else(||failure("cano_address"))?.into(),
        token:cano["token"].as_str().ok_or_else(||failure("cano_token"))?.into(),
        // O Codex subido pelo Python grava o `cano` antes de conectar, sem `versao`, e já fala a 2.
        versao:match cano["versao"].as_u64().and_then(|version|u32::try_from(version).ok()) {
            Some(version)=>version, None if descriptor.provider == "codex"=>2, None=>return Err(failure("cano_version")) } } };
    Ok(Target::Headless(RuntimeTarget { key:descriptor.key,generation:descriptor.generation,name:descriptor.name,provider:descriptor.provider,
        created:descriptor.meta["created"].as_f64().unwrap_or(0.0),metadata:descriptor.meta,binding,
        lease_path:descriptor.lock_path,state_path:descriptor.state_path,projection_dir:descriptor.projection_dir,transcript:descriptor.jsonl.into() },
        descriptor.sidecar_dir))
}

async fn events(State(state):State<Gateway>) -> Response {
    let receiver = state.registry.subscribe();
    let initial = match state.registry.snapshots().await { Ok(events)=>std::collections::VecDeque::from(events),Err(error)=>{
        tracing::warn!(code=%error.code,reason=%error.message,"runtime sem retrato inicial dos eventos");
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    } };
    let stream = futures_util::stream::unfold((receiver,initial),| (mut receiver,mut initial) | async move {
        let event = if let Some(event) = initial.pop_front() { event } else {
            match receiver.recv().await { Ok(event)=>event,Err(_)=>return None }
        };
        Some((Ok::<_,Infallible>(Event::default().event("runtime").data(serde_json::to_string(&event).unwrap())),(receiver,initial)))
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10))).into_response()
}

/// Cada texto que ainda espera troca de linha pela cópia com a hora de agora.
fn restamp_rows(store:&mut Store,rows:Vec<Value>,carried:bool,exec:&mut dyn FnMut(&mut Store,&str,Action)->std::io::Result<Value>) -> Result<usize,RuntimeError> {
    let mut restamped = 0;
    for row in rows {
        let (old,text) = (row["id"].as_str().unwrap_or("").to_owned(),row["text"].as_str().unwrap_or("").to_owned());
        if old.is_empty() || text.is_empty() { continue; }
        // A antiga em voo fica onde está; falha de disco deixa a antiga ou a cópia, nunca as duas.
        let id = crate::mods::state::random_hex(16);
        let outcome = exec(store,&format!("restamp:{id}"),Action::Restamp { entry_id:old,new_id:id.clone(),pre_transcript:carried })
            .map_err(|_|failure("queue_io"))?;
        if outcome == json!("restamped") { restamped += 1; }
    }
    Ok(restamped)
}

/// Registro ilegível não é "sem dossiê": o chamador precisa saber que a injeção não aconteceu.
fn transfer_unreadable() -> RuntimeError {
    RuntimeError::new("transfer_record_unreadable", "o registro da transferência está ilegível")
}

#[derive(Debug, PartialEq, Eq)]
enum InlineQueueTarget {
    None,
    Clear,
    Inject { entry_id: String, text: String },
}

fn pick_inline_queue_target(rows: &Value) -> InlineQueueTarget {
    for row in rows.as_array().into_iter().flatten() {
        if !super::queue::row_waits(row) {
            continue;
        }
        let Some(entry_id) = row["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(text) = row["text"].as_str() else {
            continue;
        };
        let trimmed = text.trim_start();
        if trimmed.starts_with('/') {
            if trimmed.split_whitespace().next() == Some("/clear") {
                return InlineQueueTarget::Clear;
            }
            continue;
        }
        if !trimmed.is_empty() {
            return InlineQueueTarget::Inject {
                entry_id: entry_id.to_owned(),
                text: text.to_owned(),
            };
        }
    }
    InlineQueueTarget::None
}

pub(crate) fn inject_inline_into_queue_file(
    queue_dir: &std::path::Path,
    home: &std::path::Path,
    key: &str,
    transfer_id: &str,
    epoch_s: f64,
) -> Result<bool, RuntimeError> {
    let transfer_store = hangar_conversation_transfer::Store::new(
        home.join(".hangar/conversation-transfers"),
    );
    let Some(dossier) = transfer_store
        .load(transfer_id)
        .map_err(|_| transfer_unreadable())?
        .and_then(|record| record.inline_pending)
    else {
        return Ok(false);
    };
    let (state_path, lease_path) = super::codex_terminal::queue_files(queue_dir, key);
    if !super::queue::try_state_exists(&state_path).map_err(|_| failure("queue_io"))? {
        return Ok(false);
    }
    let _lease = acquire_lease_within(&lease_path, Duration::from_secs(3))
        .map_err(|_| RuntimeError::new("runtime_lease", "a fila da sessão já tem dono"))?;
    let mut store = open_observed_store(
        &state_path,
        queue_dir,
        QueueState::new(key, 1, "", Vec::new()),
    )
    .map_err(|_| failure("queue_io"))?;
    let generation = store.state().generation;
    let rows = Value::Array(store.state().rows.clone());
    match pick_inline_queue_target(&rows) {
        InlineQueueTarget::None => Ok(false),
        InlineQueueTarget::Clear => {
            let _ = transfer_store.clear_inline_pending(transfer_id);
            Ok(true)
        }
        InlineQueueTarget::Inject { entry_id, text } => {
            let combined = format!("{dossier}\n\n{text}");
            let clock = ClockSample { monotonic_s: 0.0, epoch_s };
            store
                .exec(
                    generation,
                    &format!("inline-edit:{}", crate::mods::state::random_hex(8)),
                    clock,
                    Action::Edit {
                        entry_id,
                        text: combined,
                    },
                )
                .map_err(|_| failure("queue_io"))?;
            let _ = transfer_store.clear_inline_pending(transfer_id);
            Ok(true)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::runtime::queue::acquire_lease;
    use hangar_api::session::HandoffState;

    /// A política ilegível com o login bom é a rede: não troca de conta. Com o login apagado pela CLI, é recusa.
    #[test]
    fn an_unread_policy_is_a_login_refusal_only_with_the_login_over_on_disk() {
        let home = tempfile::tempdir().unwrap();
        let facts = |auth:serde_json::Value| {
            std::fs::write(home.path().join(".credentials.json"),json!({"claudeAiOauth":auth}).to_string()).unwrap();
            crate::accounts::claude_refresh::login_facts(home.path())
        };
        let now = 1_800_000_000.0;
        let good = facts(json!({"accessToken":"a","refreshToken":"r","expiresAt":(now + 3600.0) * 1000.0}));
        let cleared = facts(json!({"accessToken":"","refreshToken":"","expiresAt":0}));
        let policy = hangar_claude_engine::POLICY_UNREAD;
        assert_eq!(refusal_code(policy,&good,now),None);
        // No macOS o login mora no chaveiro: o disco nunca prova que ele acabou.
        let over = if cfg!(target_os = "macos") { None } else { Some("authentication_failed") };
        assert_eq!(refusal_code(policy,&cleared,now),over);
        assert_eq!(refusal_code("api_401",&good,now),Some("api_401"),"recusa da API passa como veio");
    }

    fn handoff_view() -> hangar_api::session::Handoff {
        hangar_api::session::Handoff { state: HandoffState::Waiting, provider: "codex".into(), model: Some("gpt-6.2-sol".into()),
            effort: Some("low".into()), account: "codex:a".into(), code: None, ..Default::default() }
    }

    #[test]
    fn a_handoff_holds_the_queue_until_its_own_generation_ends() {
        let registry = RuntimeRegistry::new("instance".into());
        let first = registry.hold_handoff("s", handoff_view()).unwrap();
        assert!(registry.queue_held("s") && !registry.queue_held("t"));
        let second = registry.hold_handoff("s", handoff_view()).unwrap();
        assert!(!registry.handoff_live("s", first) && registry.handoff_live("s", second), "o pedido novo substitui o anterior");
        registry.release_handoff("s", first, true);
        assert!(registry.queue_held("s"), "a espera substituída não solta a fila da nova");
        registry.release_handoff("s", second, true);
        assert!(!registry.queue_held("s") && registry.handoff_view("s").is_none());
    }

    #[test]
    fn a_new_request_never_replaces_a_handoff_already_transferring() {
        let registry = RuntimeRegistry::new("instance".into());
        let first = registry.hold_handoff("s", handoff_view()).unwrap();
        assert!(registry.handoff_mark("s", first, HandoffState::Running, None));
        assert_eq!(registry.hold_handoff("s", handoff_view()), None);
        assert!(registry.handoff_live("s", first), "a troca em curso segue com a mesma geração");
    }

    #[test]
    fn only_a_waiting_handoff_cancels_and_a_failed_one_shows_its_code_without_holding_the_queue() {
        let registry = RuntimeRegistry::new("instance".into());
        assert!(!registry.cancel_handoff("s"), "nada a cancelar");
        let generation = registry.hold_handoff("s", handoff_view()).unwrap();
        assert!(registry.handoff_mark("s", generation, HandoffState::Running, None));
        assert!(!registry.cancel_handoff("s"), "a troca em curso segue até o fim");
        assert!(registry.handoff_mark("s", generation, HandoffState::Waiting, None));
        assert!(registry.cancel_handoff("s"));
        assert!(!registry.handoff_live("s", generation) && !registry.queue_held("s"));
        assert!(!registry.handoff_mark("s", generation, HandoffState::Running, None), "cancelada não volta a trocar");
        let generation = registry.hold_handoff("s", handoff_view()).unwrap();
        registry.fail_handoff("s", generation, "session_transfer_login_required");
        let shown = registry.handoff_view("s").unwrap();
        assert_eq!((shown.state, shown.code.as_deref()), (HandoffState::Failed, Some("session_transfer_login_required")));
        assert!(!registry.queue_held("s"), "a falha devolve a fila ao Claude");
        assert!(!registry.handoff_mark("s", generation + 1, HandoffState::Running, None), "outra geração não mexe na linha");
    }

    #[tokio::test]
    async fn a_subagent_message_checks_ingress_before_choosing_an_actor() {
        let registry = RuntimeRegistry::new("instance".into());
        registry.ingress.hold("session", Duration::from_secs(1)).await.unwrap();
        let _entries = registry.entries.lock().await;
        let error = tokio::time::timeout(Duration::from_secs(1), registry.codex_subagent_message("session", "parent", "child", "continue"))
            .await.expect("a porta fechada recusa antes de esperar a escolha do ator").unwrap().unwrap_err();
        assert_eq!(error.code, "session_transfer_busy");
        registry.ingress.release("session");
    }

    #[test]
    fn a_session_recreated_with_the_same_name_is_not_the_dead_life() {
        assert!(session_of_life("a\t10\njefferson-3\t500\n","jefferson-3",500));
        assert!(!session_of_life("a\t10\njefferson-3\t900\n","jefferson-3",500),"mesmo nome, outra criação: a vida morreu");
        assert!(!session_of_life("jefferson-30\t500\n","jefferson-3",500));
        assert!(session_of_life("jefferson-3\t\n","jefferson-3",500),"criação ilegível não prova outra vida");
    }

    /// Executor disputado, como no servidor carregado: cada volta da espera atrasa além dos 50 ms.
    #[tokio::test]
    async fn busy_lease_is_refused_after_three_seconds_of_clock_even_on_a_busy_executor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.lock");
        let _held = acquire_lease(&path).unwrap();
        let hog = tokio::spawn(async { loop { std::thread::sleep(Duration::from_millis(50)); tokio::task::yield_now().await; } });
        let started = std::time::Instant::now();
        let refused = wait_lease(&path).await;
        let elapsed = started.elapsed();
        hog.abort();
        assert_eq!(refused.unwrap_err().code,"runtime_lease");
        assert!(elapsed >= Duration::from_secs(3),"recusou antes dos 3 s: {elapsed:?}");
        assert!(elapsed < Duration::from_millis(4500),"a espera passou dos 3 s prometidos: {elapsed:?}");
    }

    struct SidRecipeProcesses {dir:std::path::PathBuf}
    impl crate::list::procs::ProcessView for SidRecipeProcesses {
        fn children(&self,_:Duration)->std::io::Result<Arc<crate::list::procs::ChildrenMap>> {Ok(Arc::new(std::collections::HashMap::from([(42,vec![43])]))) }
        fn argv(&self,_:i64)->Vec<String> {vec![]}
        fn cwd(&self,_:i64)->Option<std::path::PathBuf> {Some(self.dir.clone())}
        fn env_var(&self,_:i64,_:&str)->std::io::Result<Option<std::ffi::OsString>> {Ok(None)}
        fn start_time(&self,_:i64)->Option<f64> {Some(1000.0)}
        fn recipe(&self,pid:i64)->std::io::Result<crate::list::procs::ProcessRecipe> {
            let argv=match pid {42=>vec!["hangar-cano".into()],43=>vec!["claude".into(),"--session-id".into(),"a".into()],_=>return Err(std::io::ErrorKind::NotFound.into())};
            Ok(crate::list::procs::ProcessRecipe {pid,birth:1000.0,executable:if pid==42 {"/fixture/hangar-cano".into()} else {"/fixture/claude".into()},cwd:self.dir.clone(),argv,environ:vec![format!("CLAUDE_CONFIG_DIR={}",self.dir.display()).into()],cgroup:None})
        }
    }
    /// Cano Claude falso que responde o retrato e fica ouvindo.
    async fn fake_cano() -> (String,tokio::task::JoinHandle<()>) { fake_cano_gated(None).await }

    /// Com `gate`: avisa ao receber a conexão e só manda o retrato quando liberado.
    async fn fake_cano_gated(gate:Option<(Arc<tokio::sync::Notify>,Arc<tokio::sync::Notify>)>) -> (String,tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncBufReadExt,AsyncWriteExt,BufReader};
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();
        let server=tokio::spawn(async move {
            let (socket,_)=listener.accept().await.unwrap();let mut socket=BufReader::new(socket);let mut line=String::new();socket.read_line(&mut line).await.unwrap();
            if let Some((accepted,release))=&gate {accepted.notify_one();release.notified().await;}
            let snapshot=json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,"pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
            socket.get_mut().write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
            loop {line.clear();if socket.read_line(&mut line).await.unwrap_or(0)==0 {break;}}
        });
        (format!("tcp:{address}"),server)
    }

    /// Casa de teste com os sidecars dados em `.hangar/claude-headless/`; nada do HOME real é lido.
    fn claude_registry(home:&std::path::Path,sidecars:&[Value]) -> (Arc<RuntimeRegistry>,crate::side::Hubs) {
        let dir=home.join(".hangar/claude-headless");std::fs::create_dir_all(&dir).unwrap();
        for meta in sidecars { std::fs::write(dir.join(format!("{}.json",meta["name"].as_str().unwrap())),meta.to_string()).unwrap(); }
        let env=crate::accounts::environment::AccountEnvironment::from_map([("HOME".to_owned(),home.to_string_lossy().into_owned())].into());
        let registry=Arc::new(RuntimeRegistry::new("instance".into())
            .with_processes(Arc::new(SidRecipeProcesses {dir:home.into()})).with_codex_environment(env));
        registry.bind_lifecycle();
        let hubs=crate::side::Hubs::default();registry.bind_hubs(hubs.downgrade());
        (registry,hubs)
    }

    /// `/clear` sem terminal: a conversa nova do Claude passa à loja do plugin. Sem isso a loja ficava presa à
    /// antiga e todo fato lido dava `erro_interacao_desatualizada` ("estado talvez velho") até reabrir.
    #[tokio::test]
    async fn a_headless_clear_rebinds_the_plugin_store_to_the_new_conversation() {
        use tokio::io::{AsyncBufReadExt,AsyncWriteExt,BufReader};
        let home=tempfile::tempdir().unwrap();
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();
        let opened=Arc::new(tokio::sync::Notify::new());
        let opened_srv=opened.clone();
        let server=tokio::spawn(async move {
            let (socket,_)=listener.accept().await.unwrap();let mut socket=BufReader::new(socket);let mut line=String::new();socket.read_line(&mut line).await.unwrap();
            let snapshot=json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,"pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
            socket.get_mut().write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
            socket.get_mut().flush().await.unwrap();
            // Aguarda o ator concluir a escrita inicial de boot no cano e `open_claude_headless` terminar
            // antes de enviar o `init` do `/clear`.
            line.clear();
            let _ = socket.read_line(&mut line).await;
            opened_srv.notified().await;
            let init=json!({"type":"cano_output","frame":json!({"type":"system","subtype":"init","session_id":"b"}).to_string()});
            socket.get_mut().write_all(format!("{init}\n").as_bytes()).await.unwrap();
            socket.get_mut().flush().await.unwrap();
            loop {line.clear();if socket.read_line(&mut line).await.unwrap_or(0)==0 {break;}}
        });
        struct AbortGuard(tokio::task::JoinHandle<()>);
        impl Drop for AbortGuard { fn drop(&mut self) { self.0.abort(); } }
        let _server_guard = AbortGuard(server);
        let key="cd".repeat(16);
        let meta=json!({"name":"cl-rebind","key":key,"cwd":home.path(),"session_id":"a","headless":true,
            "permission_mode":"manual","cano":{"pid":42,"escuta":format!("tcp:{address}"),"token":"fixture","versao":2}}).to_string();
        let sidecar_dir = home.path().join(".hangar/claude-headless");
        std::fs::create_dir_all(&sidecar_dir).unwrap();
        std::fs::write(sidecar_dir.join("cl-rebind.json"), &meta).unwrap();
        let env=crate::accounts::environment::AccountEnvironment::from_map([("HOME".to_owned(),home.path().to_string_lossy().into_owned())].into());
        let plugin=Arc::new(crate::plugin::Store::new(Arc::new(crate::interactions::InteractionStore::default())));
        let registry=Arc::new(RuntimeRegistry::new("instance".into())
            .with_processes(Arc::new(SidRecipeProcesses {dir:home.path().into()})).with_codex_environment(env).with_plugin(plugin.clone()));
        registry.bind_lifecycle();
        let hubs=crate::side::Hubs::default();registry.bind_hubs(hubs.downgrade());
        registry.open_claude_headless("cl-rebind",false).await.expect("é dela").expect("abriu");
        opened.notify_one();
        // Teto só contra travamento: no Windows do CI, com a bateria em paralelo, a troca passou de 5 s.
        let waited=tokio::time::timeout(Duration::from_secs(60),async {
            loop {
                if let Ok(binding)=registry.interaction_binding_readonly("cl-rebind").await && binding.conversation=="b" {break binding;}
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await;
        let Ok(binding)=waited else {
            let live=registry.live_sender("cl-rebind").borrow().as_ref().map(|s|(s.error.clone(),s.binding.as_ref().map(|b|(b.conversation.clone(),b.generation))));
            let entry=registry.entries.lock().await.get(&key).map(|e|(e.generation,e.name.clone(),e.respawn_inflight));
            panic!("a conversa nova não chegou à entrada: entrada {entry:?}, live {live:?}");
        };
        assert!(plugin.facts(&binding,std::time::Instant::now()).is_ok(),"a loja do plugin segue a conversa nova");
        registry.close(&key,binding.generation).await.unwrap();
    }

    /// A escrita (ou a subida) acha a sessão parada pelo sidecar: o Rust a abre sozinho, administrada, sem
    /// o Python registrar antes; aberta, não abre de novo, e sem sidecar não é dela.
    #[tokio::test]
    async fn parked_claude_headless_opens_from_its_sidecar() {
        let home=tempfile::tempdir().unwrap();
        let (escuta,server)=fake_cano().await;
        let key="ab".repeat(16);
        let (registry,_hubs)=claude_registry(home.path(),&[json!({"name":"cl","key":key,"cwd":home.path(),"session_id":"a","headless":true,
            "permission_mode":"manual","cano":{"pid":42,"escuta":escuta,"token":"fixture","versao":2}})]);
        assert!(registry.open_claude_headless("outra",false).await.is_none(),"sem sidecar, não é sessão Claude sem terminal");
        registry.open_claude_headless("cl",false).await.expect("é dela").expect("abriu");
        assert!(registry.entries.lock().await.get(&key).unwrap().auto_respawn.is_some(),"o processo que cai é religado aqui");
        assert!(matches!(registry.open_claude_headless("cl",false).await,Some(Ok(()))),"aberta não abre de novo");
        registry.close(&key,1).await.unwrap();server.abort();
    }

    /// Entrada com o ator morto não conta como aberta: abrir fecha ela sem matar nada e sobe um ator de verdade,
    /// nunca responde `Ok` sem ator (a troca de conta no limite esperava a vista e caía em `relaunch_initialize`).
    #[tokio::test]
    async fn opening_over_a_dead_actor_really_opens() {
        let home=tempfile::tempdir().unwrap();
        let (escuta,server)=fake_cano().await;
        let key="ab".repeat(16);
        let meta=|escuta:&str|json!({"name":"cl","key":key,"cwd":home.path(),"session_id":"a","headless":true,
            "permission_mode":"manual","cano":{"pid":42,"escuta":escuta,"token":"fixture","versao":2}});
        let (registry,_hubs)=claude_registry(home.path(),&[meta(&escuta)]);
        registry.open_claude_headless("cl",false).await.expect("é dela").expect("abriu");
        let dead=registry.entries.lock().await.get(&key).unwrap().handle.clone();
        dead.stop().await.unwrap();
        // Ator que morreu antes de publicar a conversa: sem vínculo no canal.
        registry.live_sender("cl").send_replace(None);
        server.abort();
        let (escuta,server)=fake_cano().await;
        std::fs::write(home.path().join(".hangar/claude-headless/cl.json"),meta(&escuta).to_string()).unwrap();
        registry.open_claude_headless("cl",false).await.expect("é dela").expect("abriu");
        let handle=registry.entries.lock().await.get(&key).unwrap().handle.clone();
        assert!(handle.snapshot().await.is_ok(),"a entrada tem ator vivo");
        registry.close(&key,1).await.unwrap();server.abort();
    }

    /// Cada conferência do vínculo que falha tem a sua causa na telemetria do plugin.
    #[tokio::test]
    async fn telemetry_entry_binding_names_the_check_that_failed() {
        use crate::interactions::InteractionBinding;
        let home=tempfile::tempdir().unwrap();
        let (escuta,server)=fake_cano().await;
        let key="ab".repeat(16);
        let (registry,_hubs)=claude_registry(home.path(),&[json!({"name":"cl","key":key,"cwd":home.path(),"session_id":"a","headless":true,
            "permission_mode":"manual","cano":{"pid":42,"escuta":escuta,"token":"fixture","versao":2}})]);
        assert!(registry.entry_binding(&key).await.is_none(),"sem entrada não há o que conferir");
        registry.open_claude_headless("cl",false).await.expect("é dela").expect("abriu");
        // Ator parado: só este teste escreve no canal.
        registry.entries.lock().await.get(&key).unwrap().handle.clone().stop().await.unwrap();
        let good=InteractionBinding {key:key.clone(),conversation:"a".into(),generation:1};
        let state=|binding:Option<InteractionBinding>|LiveState {binding,..Default::default()};
        let cases=[
            (None,Err("unbound_live_missing")),
            (Some(LiveState {error:Some(("queue_io".into(),"x".into())),..state(Some(good.clone()))}),Err("unbound_live_error")),
            (Some(state(None)),Err("unbound_binding_missing")),
            (Some(state(Some(InteractionBinding {key:"outra".into(),..good.clone()}))),Err("unbound_binding_key")),
            (Some(state(Some(InteractionBinding {generation:2,..good.clone()}))),Err("unbound_binding_generation")),
            (Some(state(Some(InteractionBinding {conversation:String::new(),..good.clone()}))),Err("unbound_conversation_empty")),
            (Some(state(Some(good.clone()))),Ok(good.clone())),
        ];
        for (live,expected) in cases {
            registry.live_sender("cl").send_replace(live.map(Arc::new));
            assert_eq!(registry.entry_binding(&key).await,Some(expected.clone()));
            assert_eq!(registry.interaction_binding_readonly("cl").await.ok(),expected.ok(),"a mesma conferência decide a identidade");
        }
        registry.entries.lock().await.get_mut(&key).unwrap().provider="codex".into();
        assert_eq!(registry.entry_binding(&key).await,Some(Err("unbound_other_provider")));
        registry.close(&key,1).await.unwrap();server.abort();
    }

    /// Duas aberturas viram o mesmo ator morto: a que chega à barreira depois de a outra já ter reaberto
    /// (mesma geração, que vem do arquivo da fila) acha o ator vivo e não o fecha.
    #[tokio::test]
    async fn a_late_close_of_the_dead_actor_keeps_the_reopened_one() {
        let home=tempfile::tempdir().unwrap();
        let (escuta,server)=fake_cano().await;
        let key="ab".repeat(16);
        let meta=|escuta:&str|json!({"name":"cl","key":key,"cwd":home.path(),"session_id":"a","headless":true,
            "permission_mode":"manual","cano":{"pid":42,"escuta":escuta,"token":"fixture","versao":2}});
        let (registry,_hubs)=claude_registry(home.path(),&[meta(&escuta)]);
        registry.open_claude_headless("cl",false).await.expect("é dela").expect("abriu");
        registry.entries.lock().await.get(&key).unwrap().handle.clone().stop().await.unwrap();
        registry.live_sender("cl").send_replace(None);
        server.abort();
        let (escuta,server)=fake_cano().await;
        std::fs::write(home.path().join(".hangar/claude-headless/cl.json"),meta(&escuta).to_string()).unwrap();
        registry.open_claude_headless("cl",false).await.expect("é dela").expect("abriu");
        assert!(registry.close_if_dead(&key).await.unwrap(),"o ator reaberto está vivo");
        let handle=registry.entries.lock().await.get(&key).unwrap().handle.clone();
        assert!(handle.snapshot().await.is_ok(),"o fechamento atrasado não derrubou o ator reaberto");
        registry.close(&key,1).await.unwrap();server.abort();
    }

    /// Sidecar que existe e não se lê é erro visível, nunca "não é sessão Claude sem terminal".
    #[tokio::test]
    async fn an_unreadable_claude_sidecar_is_an_error_not_an_absent_session() {
        let home=tempfile::tempdir().unwrap();
        let (registry,_hubs)=claude_registry(home.path(),&[]);
        std::fs::write(home.path().join(".hangar/claude-headless/cl.json"),b"{torto").unwrap();
        let error=registry.open_claude_headless("cl",true).await.expect("o arquivo existe").expect_err("ilegível");
        assert_eq!(error.code,"claude_sidecar_read");
    }

    /// A 1ª mensagem chega enquanto a sessão recém-criada ainda sobe: a segunda abertura espera a primeira
    /// e acha a sessão aberta, sem disputar a trava da fila (que o ator segura a vida toda) nem marcar erro.
    #[tokio::test]
    async fn a_second_open_during_the_first_finds_the_session_open() {
        let home=tempfile::tempdir().unwrap();
        let (accepted,release)=(Arc::new(tokio::sync::Notify::new()),Arc::new(tokio::sync::Notify::new()));
        let (escuta,server)=fake_cano_gated(Some((accepted.clone(),release.clone()))).await;
        let key="ef".repeat(16);
        let (registry,_hubs)=claude_registry(home.path(),&[json!({"name":"cl","key":key,"cwd":home.path(),"session_id":"a","headless":true,
            "permission_mode":"manual","cano":{"pid":42,"escuta":escuta,"token":"fixture","versao":2}})]);
        let first={let registry=registry.clone();tokio::spawn(async move {registry.open_claude_headless("cl",false).await})};
        accepted.notified().await;
        let second={let registry=registry.clone();tokio::spawn(async move {registry.open_claude_headless("cl",false).await})};
        tokio::time::sleep(Duration::from_millis(100)).await;
        release.notify_one();
        assert!(matches!(first.await.unwrap(),Some(Ok(()))));
        let second=tokio::time::timeout(Duration::from_secs(10),second).await.unwrap().unwrap();
        assert!(matches!(second,Some(Ok(()))),"a segunda abertura achou a sessão aberta: {:?}",second.map(|r|r.err().map(|e|e.code)));
        assert!(registry.runtime_lost("cl").await.is_none(),"sessão saudável sem erro marcado");
        registry.close(&key,1).await.unwrap();server.abort();
    }

    /// `_has_pending`: só a linha não entregue conta; fila ilegível também (abrir mostra a recusa dela).
    #[test]
    fn pending_counts_undelivered_rows_and_unreadable_queues() {
        let dir=tempfile::tempdir().unwrap();let path=dir.path().join("k.json");
        assert!(!pending(&path),"sem fila");
        std::fs::write(&path,json!({"rows":[{"id":"1","delivered":true}]}).to_string()).unwrap();
        assert!(!pending(&path));
        std::fs::write(&path,json!({"rows":[{"id":"1","delivered":true},{"id":"2","delivered":false}]}).to_string()).unwrap();
        assert!(pending(&path));
        std::fs::write(&path,"{").unwrap();
        assert!(pending(&path));
    }

    /// Na subida, a sessão parada sem nada a entregar fica fechada; a que tem mensagem na fila é subida
    /// (aqui falha: a casa de teste não tem `claude`, e a falha fica no canal dela).
    #[tokio::test]
    async fn boot_opens_only_live_or_pending_claude_headless_sessions() {
        let home=tempfile::tempdir().unwrap();
        let (parked,waiting)=("ab".repeat(16),"cd".repeat(16));
        let queue=home.path().join(".claude/.hangar-queue");std::fs::create_dir_all(queue.join("runtime")).unwrap();
        let row=json!({"id":"1","text":"oi","ts":1.0,"delivered":false});
        Store::open(&queue.join(format!("runtime/{waiting}.json")),&queue,QueueState::new(&waiting,1,"pendente",vec![row])).unwrap();
        let sidecar=|name:&str,key:&str|json!({"name":name,"key":key,"cwd":home.path(),"session_id":"a","headless":true,"permission_mode":"manual",
            "cano":{"pid":u32::MAX-7,"escuta":"tcp:127.0.0.1:1","token":"t","versao":2}});
        let (registry,_hubs)=claude_registry(home.path(),&[sidecar("parada",&parked),sidecar("pendente",&waiting)]);
        registry.clone().register_claude_headless().await;
        assert!(registry.runtime_lost("pendente").await.is_some(),"a pendente foi subida (e a falha aparece)");
        assert!(registry.runtime_lost("parada").await.is_none() && !registry.has_entry(None,"parada").await,"a parada fica fechada");
    }
    struct OwnSidecar(std::path::PathBuf);
    impl Drop for OwnSidecar {fn drop(&mut self) {let _=std::fs::remove_file(&self.0);}}
    /// Parity A3: Claude sem terminal aberto pelo Python com a pasta do sidecar fica administrado: o processo
    /// que cai é religado pelo Rust (`auto_respawn`), como o adapter antigo fazia.
    #[tokio::test]
    async fn claude_headless_opened_with_sidecar_dir_is_managed() {
        use tokio::io::{AsyncBufReadExt,AsyncWriteExt,BufReader};
        let dir=tempfile::tempdir().unwrap();
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();
        let server=tokio::spawn(async move {
            let (socket,_)=listener.accept().await.unwrap();let mut socket=BufReader::new(socket);let mut line=String::new();socket.read_line(&mut line).await.unwrap();
            let snapshot=json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,"pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
            socket.get_mut().write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
            loop {line.clear();if socket.read_line(&mut line).await.unwrap_or(0)==0 {break;}}
        });
        let meta=json!({"key":"key","name":"cl","session_id":"a","headless":true,"initialized":true,"config_dir":dir.path(),"permission_mode":"manual",
            "cano":{"pid":42,"escuta":format!("tcp:{address}"),"token":"fixture","versao":2}});
        let descriptor=json!({"name":"cl","key":"key","provider":"claude","headless":true,"meta":meta,"jsonl":dir.path().join("a.jsonl"),
            "projection_dir":dir.path().join("projection"),"state_path":dir.path().join("state"),"lock_path":dir.path().join("lease"),"generation":1,"sidecar_dir":dir.path()});
        let registry=Arc::new(RuntimeRegistry::new("instance".into()).with_processes(Arc::new(SidRecipeProcesses {dir:dir.path().into()})));
        let hubs=crate::side::Hubs::default();registry.bind_hubs(hubs.downgrade());
        let envelope=Envelope {protocol:0,instance:"instance".into(),key:"key".into(),generation:1,operation_id:"op".into(),clock:ClockSample {monotonic_s:0.0,epoch_s:0.0},
            command:json!({"kind":"open","descriptor":descriptor})};
        dispatch(&registry,&envelope).await.unwrap();
        assert!(registry.entries.lock().await.get("key").unwrap().auto_respawn.is_some(),"processo que cai fica sem dono");
        registry.close("key",1).await.unwrap();server.abort();
    }
    #[tokio::test]
    async fn opening_barrier_busy_sid_commit_retries_after_snapshot_and_release() {
        use tokio::io::{AsyncBufReadExt,AsyncWriteExt,BufReader};
        use std::sync::atomic::AtomicUsize;
        let dir=tempfile::tempdir().unwrap();let name=format!("cx-sid-busy-{}",crate::mods::state::random_hex(8));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();let users=Arc::new(AtomicUsize::new(0));let counted=users.clone();
        let server=tokio::spawn(async move {
            let (socket,_)=listener.accept().await.unwrap();let mut socket=BufReader::new(socket);let mut line=String::new();socket.read_line(&mut line).await.unwrap();
            let snapshot=json!({"type":"cano_snapshot","versao":2,"pid":42,"init":json!({"type":"system","subtype":"init","session_id":"b"}).to_string(),"aberto":true,"pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
            socket.get_mut().write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
            loop {line.clear();if socket.read_line(&mut line).await.unwrap_or(0)==0 {break;}
                let envelope:Value=serde_json::from_str(&line).unwrap();let frame:Value=serde_json::from_str(envelope["frame"].as_str().unwrap()).unwrap();if frame["type"]=="user" {counted.fetch_add(1,std::sync::atomic::Ordering::Relaxed);}
                let ack=json!({"type":"cano_input_ack","operation_id":envelope["operation_id"],"outcome":"written"});socket.get_mut().write_all(format!("{ack}\n").as_bytes()).await.unwrap();}
        });
        let meta=json!({"key":"key","name":name,"session_id":"a","headless":true,"initialized":true,"config_dir":dir.path(),"permission_mode":"manual","previous_non_plan":"manual","cano":{"pid":42,"escuta":format!("tcp:{address}"),"token":"fixture","versao":2}});
        let sidecar_path=crate::runtime::lifecycle::claude_sidecar_dir().unwrap().join(format!("{name}.json"));std::fs::create_dir_all(sidecar_path.parent().unwrap()).unwrap();assert!(!sidecar_path.exists());std::fs::write(&sidecar_path,serde_json::to_vec(&meta).unwrap()).unwrap();let _sidecar=OwnSidecar(sidecar_path);
        let target=RuntimeTarget {key:"key".into(),generation:1,name:name.clone(),provider:"claude".into(),metadata:meta,binding:CanoBinding {pid:42,escuta:format!("tcp:{address}"),token:"fixture".into(),versao:2},lease_path:dir.path().join("lease"),state_path:dir.path().join("state"),projection_dir:dir.path().join("projection"),transcript:dir.path().join("a.jsonl"),created:0.0};std::fs::write(&target.transcript,b"").unwrap();
        let held_lease=acquire_lease(&target.lease_path).unwrap();let mut initial=QueueState::new("key",1,&name,vec![json!({"id":"a-row","text":"only-a","ts":1.0,"delivered":false})]);initial.runtime_state["view"]=json!({"conversation":"a","initialized":true});Store::open(&target.state_path,&target.projection_dir,initial).unwrap();drop(held_lease);
        let registry=Arc::new(RuntimeRegistry::new("instance".into()).with_processes(Arc::new(SidRecipeProcesses {dir:dir.path().into()})).with_interactions(Arc::default()));let hubs=crate::side::Hubs::default();registry.bind_lifecycle();registry.bind_hubs(hubs.downgrade());
        let barrier=registry.barrier("key").await;let open_guard=barrier.lock().await;
        let opened=registry.open_headless_locked(target.clone(),None,false,true).await.unwrap();assert_eq!(opened["opened"],true);
        tokio::time::sleep(Duration::from_millis(100)).await;let pending=registry.handle("key",1).await.unwrap().snapshot().await.unwrap();assert!(pending["error"].is_null());assert_eq!(pending["view"]["lifecycle_pending"],true);assert_eq!(users.load(std::sync::atomic::Ordering::Relaxed),0);
        drop(open_guard);
        tokio::time::timeout(Duration::from_secs(2),async {loop {if registry.interaction_binding_readonly(&name).await.is_ok_and(|binding|binding.generation==2 && binding.conversation=="b") {break;}tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();
        // Sem terminal, a medida segue o vínculo avançado (b, geração 2), não o metadado do boot (a).
        let (now,transcript)=registry.context_transcript(&name).await.unwrap();assert_eq!((now.generation,now.conversation.as_str()),(2,"b"));assert_eq!(transcript,dir.path().join("b.jsonl"));
        let measure=||crate::plugin::routes::MeasuredContext {used:7,window:200};
        let stale=crate::interactions::InteractionBinding {key:"key".into(),conversation:"a".into(),generation:1};
        assert_eq!(crate::plugin::sources::publish_context(&registry,&name,&stale,measure(),||panic!("vida antiga não invalida")).await.unwrap_err().0,"plugin_conversation_mismatch");
        crate::plugin::sources::publish_context(&registry,&name,&now,measure(),||{}).await.unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("b.context.json")).unwrap(),r#"{"used":7,"window":200}"#);assert!(!dir.path().join("a.context.json").exists());
        let current=registry.handle("key",2).await.unwrap();let snapshot=current.snapshot().await.unwrap();assert!(snapshot["error"].is_null());assert_eq!(current.queue("load-b".into(),Action::Load).await.unwrap(),json!([]));assert_eq!(users.load(std::sync::atomic::Ordering::Relaxed),0);
        registry.close("key",2).await.unwrap();server.abort();
    }

    struct NoExternalIo;
    impl crate::terminal_input::TerminalIo for NoExternalIo {
        fn command<'a>(&'a self,_:crate::terminal_input::CommandRequest)->crate::terminal_input::IoFuture<'a,crate::terminal_input::CommandOutput> {
            Box::pin(async {Err(crate::terminal_input::IoFailure {code:"fixture_no_external_io",may_have_written:false})})
        }
        fn socket<'a>(&'a self,_:&'a crate::terminal_input::NativeMessage,_:Vec<u8>)->crate::terminal_input::IoFuture<'a,crate::terminal_input::WriteOutcome> {
            Box::pin(async {panic!("callback antigo não escreve no processo")})
        }
    }
    #[tokio::test]
    async fn open_of_adopted_terminal_accepts_the_python_birth_of_the_same_agent() {
        use crate::terminal_input::TerminalBinding;
        let dir=tempfile::tempdir().unwrap();
        let registry=RuntimeRegistry::new("instance".into());
        // O mesmo agente: nascimento lido pelo Rust em f64 e pelo psutil do Python em inteiro.
        let target=|birth:f64|super::super::terminal::TerminalTarget {key:"K".into(),generation:1,name:"hangar".into(),
            binding:TerminalBinding {name:"hangar".into(),pane:"=hangar:0.0".into(),conversation:"sid".into(),generation:1,created:1,mux_argv:vec!["fixture-mux".into()],windows:true,clipboard_lock_path:None},
            metadata:crate::terminal_facts::TerminalMetadata {config_dir:dir.path().into(),agent_pid:9652,agent_birth:birth,legacy_import_after:None,fingerprint:"fixture".into(),origin:"uds:fixture".into()},
            state_path:dir.path().join("K.json"),lease_path:dir.path().join("K.lock"),projection_dir:dir.path().into(),transcript:dir.path().join("sid.jsonl"),created:1.0,plugin_key:None};
        let adopted=target(1792762169.8483868);
        let lease=acquire_lease(&adopted.lease_path).unwrap();
        let store=Store::open(&adopted.state_path,&adopted.projection_dir,QueueState::new("K",1,"hangar",vec![])).unwrap();
        let options=super::super::terminal::TerminalOptions {io:Arc::new(NoExternalIo),tick:Duration::from_secs(3600),..Default::default()};
        let handle=super::super::terminal::TerminalActor::spawn(adopted.clone(),QueueActor::start(store,lease),registry.policy.clone(),options,registry.events.clone(),Arc::new(AtomicU64::new(0)));
        registry.entries.lock().await.insert("K".into(),Entry {generation:1,handle:EntryHandle::Terminal {target:adopted.clone(),handle},lease_path:adopted.lease_path.clone(),name:"hangar".into(),mods_life:0,provider:"claude".into(),account_key:None,relaunch:None,settings_owner:None,
            mode_source:crate::terminal_facts::ModeSource {binding:crate::terminal_facts::LocalTerminalFacts::binding(&adopted),transcript:adopted.transcript.clone(),confirmed:None},live:registry.live_sender("hangar"),runtime_target:None,cano_birth:None,auto_respawn:None,respawn_inflight:false});
        assert_eq!(registry.open_terminal(target(1792762169.8483875)).await.unwrap()["opened"],true);
        assert_eq!(registry.open_terminal(target(1792762174.8483868)).await.unwrap_err().code,"runtime_generation","outro processo no mesmo pid");
    }
    #[tokio::test]
    async fn dead_callback_a_keeps_b_actor_queue_and_interactions() {
        use crate::interactions::{InteractionBinding,InteractionStore};
        use crate::terminal_input::TerminalBinding;
        let dir=tempfile::tempdir().unwrap();
        let interactions=Arc::new(InteractionStore::default());
        let registry=RuntimeRegistry::new("instance".into()).with_interactions(interactions.clone());
        let binding=InteractionBinding {key:"B".into(),conversation:"new-sid".into(),generation:7};interactions.bind(&binding).unwrap();
        let target=super::super::terminal::TerminalTarget {key:"B".into(),generation:7,name:"same".into(),
            binding:TerminalBinding {name:"same".into(),pane:"%77".into(),conversation:"new-sid".into(),generation:7,created:1,mux_argv:vec!["fixture-mux".into()],windows:false,clipboard_lock_path:None},
            metadata:crate::terminal_facts::TerminalMetadata {config_dir:dir.path().into(),agent_pid:77,agent_birth:1000.0,legacy_import_after:None,fingerprint:"fixture-b".into(),origin:"uds:fixture".into()},
            state_path:dir.path().join("B.json"),lease_path:dir.path().join("B.lock"),projection_dir:dir.path().into(),transcript:dir.path().join("new-sid.jsonl"),created:1.0,plugin_key:None};
        std::fs::write(&target.transcript,b"").unwrap();
        let lease=acquire_lease(&target.lease_path).unwrap();
        let row=json!({"id":"row-b","text":"only-b","ts":1000.0,"delivered":false,"confirmed":false});
        let store=Store::open(&target.state_path,&target.projection_dir,QueueState::new("B",7,"same",vec![row.clone()])).unwrap();
        let options=super::super::terminal::TerminalOptions {io:Arc::new(NoExternalIo),tick:Duration::from_secs(3600),..Default::default()};
        let handle=super::super::terminal::TerminalActor::spawn(target.clone(),QueueActor::start(store,lease),registry.policy.clone(),options,registry.events.clone(),Arc::new(AtomicU64::new(0)));
        registry.entries.lock().await.insert("B".into(),Entry {generation:7,handle:EntryHandle::Terminal {target:target.clone(),handle:handle.clone()},lease_path:target.lease_path.clone(),name:"same".into(),mods_life:0,provider:"claude".into(),account_key:None,relaunch:None,settings_owner:None,
            mode_source:crate::terminal_facts::ModeSource {binding:binding.clone(),transcript:target.transcript.clone(),confirmed:None},live:registry.live_sender("same"),runtime_target:None,cano_birth:None,auto_respawn:None,respawn_inflight:false});
        assert_eq!(registry.dead("same","A","old-sid",1).await.unwrap(),crate::state::facts::Dead::InTransfer);
        assert!(registry.entries.lock().await.contains_key("B"));
        assert_eq!(handle.queue("fixture-load".into(),Action::Load).await.unwrap(),json!([row]));
        assert_eq!(registry.interaction_binding_readonly("same").await.unwrap(),binding);
        assert_eq!(registry.entry_binding("B").await,Some(Ok(binding.clone())));
        // O alvo de outra geração na entrada: a causa é a do terminal, não a da sessão sem terminal.
        registry.entries.lock().await.get_mut("B").unwrap().generation=8;
        assert_eq!(registry.entry_binding("B").await,Some(Err("unbound_terminal_stale")));
        registry.entries.lock().await.get_mut("B").unwrap().generation=7;
        // Medida de contexto: a de A (SID e geração antigos) não toca B; falha de gravação aparece e não invalida a lista.
        let measure=||crate::plugin::routes::MeasuredContext {used:10,window:100};
        let invalidated=std::sync::atomic::AtomicUsize::new(0);let count=||{invalidated.fetch_add(1,std::sync::atomic::Ordering::Relaxed);};
        let old=InteractionBinding {key:"B".into(),conversation:"old-sid".into(),generation:1};
        assert_eq!(crate::plugin::sources::publish_context(&registry,"same",&old,measure(),count).await.unwrap_err().0,"plugin_conversation_mismatch");
        let blocked=dir.path().join("new-sid.context.json");std::fs::create_dir_all(blocked.join("keep")).unwrap();
        assert_eq!(crate::plugin::sources::publish_context(&registry,"same",&binding,measure(),count).await.unwrap_err().0,"plugin_context_write_failed");
        assert_eq!(invalidated.load(std::sync::atomic::Ordering::Relaxed),0);
        std::fs::remove_dir_all(&blocked).unwrap();
        crate::plugin::sources::publish_context(&registry,"same",&binding,measure(),count).await.unwrap();
        assert_eq!(std::fs::read_to_string(&blocked).unwrap(),r#"{"used":10,"window":100}"#);
        assert!(!dir.path().join("old-sid.context.json").exists());
        assert_eq!(invalidated.load(std::sync::atomic::Ordering::Relaxed),1);
        // Parity A5: o problema do ator chega à lista pelo último retrato, só o da vida aberta.
        let snapshot=|generation:u64,data:Value|RuntimeEvent {key:"B".into(),generation,revision:1,channel:"snapshot".into(),data};
        registry.note_terminal_problem(&snapshot(7,json!({"error":null,"view":{"terminal":true,"input_stalled":"composer_busy"}})));
        assert_eq!(registry.terminal_problems().await,BTreeMap::from([("same".to_owned(),"terminal_input_composer_busy".to_owned())]));
        registry.note_terminal_problem(&snapshot(7,json!({"error":"terminal_delivery_unknown","view":{"terminal":true}})));
        assert_eq!(registry.terminal_problems().await["same"],"runtime_falhou");
        registry.note_terminal_problem(&snapshot(7,json!({"error":"terminal_facts","view":{"terminal":true,"input_stalled":"no_safe_delivery"}})));
        assert_eq!(registry.terminal_problems().await["same"],"terminal_input_no_safe_delivery","a causa, não o erro que ela causa");
        registry.note_terminal_problem(&snapshot(6,json!({"error":"x","view":{"terminal":true}})));
        assert!(registry.terminal_problems().await.is_empty(),"retrato de outra vida não vale");
        registry.note_terminal_problem(&snapshot(7,json!({"error":null,"view":{"terminal":true}})));
        assert!(registry.terminal_problems().await.is_empty());
        handle.stop().await.unwrap();
    }

    /// Pane parado com o composer vazio; o pane e o agente são este processo. O multiplexador da
    /// reabertura (`ProcessIo` real com um programa que não existe) falha antes de qualquer efeito.
    struct IdlePane {working:Arc<std::sync::atomic::AtomicBool>}
    impl crate::terminal_input::TerminalIo for IdlePane {
        fn command<'a>(&'a self,r:crate::terminal_input::CommandRequest)->crate::terminal_input::IoFuture<'a,crate::terminal_input::CommandOutput> {
            Box::pin(async move {
                let spinner=if self.working.load(std::sync::atomic::Ordering::Acquire) {"✻ Sketching… (3s · esc to interrupt)\n"} else {""};
                let stdout=match r.args[0].as_str() {
                    "display-message" if r.args.last().is_some_and(|a|a.starts_with("#{pane_pid}"))=>format!("{}\theal\t%9\t1\n",std::process::id()).into_bytes(),
                    "display-message"=>b"heal\t%9\t1\n".to_vec(),
                    "capture-pane"=>format!("{spinner}────────────────────────────────\n❯ \n────────────────────────────────\n").into_bytes(),
                    _=>vec![],
                };
                Ok(crate::terminal_input::CommandOutput {success:true,stdout})
            })
        }
        fn socket<'a>(&'a self,_:&'a crate::terminal_input::NativeMessage,_:Vec<u8>)->crate::terminal_input::IoFuture<'a,crate::terminal_input::WriteOutcome> {
            Box::pin(async {panic!("a cura não escreve no socket")})
        }
    }
    /// Sem registro nativo e sem plugin, parada e com mensagem esperando: o ator pede a reabertura uma
    /// vez, e o registro recusa outra antes do intervalo, mesmo que a primeira tenha falhado.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn unproved_idle_session_with_queued_message_asks_one_heal() {
        use crate::interactions::InteractionBinding;
        use crate::terminal_input::TerminalBinding;
        let dir=tempfile::tempdir().unwrap();
        let registry=Arc::new(RuntimeRegistry::new("instance".into()));registry.bind_lifecycle();
        let pid=std::process::id();
        let target=super::super::terminal::TerminalTarget {key:"H".into(),generation:3,name:"heal".into(),
            binding:TerminalBinding {name:"heal".into(),pane:"%9".into(),conversation:"sid".into(),generation:3,created:1,mux_argv:vec!["hangar-fixture-no-such-mux".into()],windows:false,clipboard_lock_path:None},
            metadata:crate::terminal_facts::TerminalMetadata {config_dir:dir.path().into(),agent_pid:pid,agent_birth:crate::terminal_facts::agent_birth(pid).unwrap(),legacy_import_after:Some(1.0),fingerprint:"fixture-heal".into(),origin:"uds:fixture".into()},
            state_path:dir.path().join("H.json"),lease_path:dir.path().join("H.lock"),projection_dir:dir.path().into(),transcript:dir.path().join("projects/p/sid.jsonl"),created:1.0,plugin_key:None};
        std::fs::create_dir_all(target.transcript.parent().unwrap()).unwrap();std::fs::write(&target.transcript,b"").unwrap();
        let lease=acquire_lease(&target.lease_path).unwrap();
        let row=json!({"id":"row-h","text":"a","ts":1000.0,"delivered":false,"confirmed":false});
        let store=Store::open(&target.state_path,&target.projection_dir,QueueState::new("H",3,"heal",vec![row])).unwrap();
        let working=Arc::new(std::sync::atomic::AtomicBool::new(true));
        let options=super::super::terminal::TerminalOptions {io:Arc::new(IdlePane {working:working.clone()}),tick:Duration::from_millis(10),stall_notice:Duration::from_millis(20),
            lifecycle:Some(Arc::downgrade(&registry)),..Default::default()};
        let handle=super::super::terminal::TerminalActor::spawn(target.clone(),QueueActor::start(store,lease),registry.policy.clone(),options,registry.events.clone(),Arc::new(AtomicU64::new(0)));
        let binding=InteractionBinding {key:"H".into(),conversation:"sid".into(),generation:3};
        registry.entries.lock().await.insert("H".into(),Entry {generation:3,handle:EntryHandle::Terminal {target:target.clone(),handle:handle.clone()},lease_path:target.lease_path.clone(),name:"heal".into(),mods_life:0,provider:"claude".into(),account_key:None,relaunch:None,settings_owner:None,
            mode_source:crate::terminal_facts::ModeSource {binding,transcript:target.transcript.clone(),confirmed:None},live:registry.live_sender("heal"),runtime_target:None,cano_birth:None,auto_respawn:None,respawn_inflight:false});
        // Trabalhando: o aviso sai, a reabertura espera.
        tokio::time::timeout(Duration::from_secs(10),async {loop {
            if handle.snapshot().await.unwrap()["view"]["input_stalled"]=="no_safe_delivery" {break;}
            tokio::time::sleep(Duration::from_millis(10)).await;
        }}).await.expect("sem prova da conversa, o aviso aparece");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(registry.heal_attempts.lock().unwrap().is_empty(),"nunca com o Claude trabalhando");
        working.store(false,std::sync::atomic::Ordering::Release);
        tokio::time::timeout(Duration::from_secs(10),async {loop {
            if registry.heal_attempts.lock().unwrap().contains_key("H") {break;}
            tokio::time::sleep(Duration::from_millis(10)).await;
        }}).await.expect("a sessão parada e sem prova pede a reabertura");
        assert_eq!(handle.snapshot().await.unwrap()["view"]["input_stalled"],"no_safe_delivery");
        assert_eq!(registry.clone().heal_claude("heal".into(),"H".into(),3).await.unwrap_err().code,"heal_backoff");
        handle.stop().await.unwrap();
    }

    /// Sem entrada aqui, só o `claude` aberto à mão é tratado como "nunca foi do Rust": a abertura que falhou
    /// e a vida fechada com o processo vivo seguem com o código, sem parecer saudáveis.
    #[tokio::test]
    async fn failed_or_closed_rust_session_is_not_hand_opened() {
        let registry=RuntimeRegistry::new("instance".into());
        assert!(registry.hand_opened("solta").await);
        super::super::actor::mark_live_error(&registry.live_sender("falhou"),"cano_exited","o cano caiu ao abrir");
        assert!(!registry.hand_opened("falhou").await);
        assert_eq!(registry.runtime_lost("falhou").await.as_deref(),Some("cano_exited"));
        let dir=tempfile::tempdir().unwrap();
        let me=i64::from(std::process::id());
        let birth=crate::terminal_facts::agent_birth(std::process::id()).unwrap();
        let closed=super::super::lifecycle::ClosedLife {name:"fechada".into(),binding:crate::interactions::InteractionBinding {key:"K".into(),conversation:"c".into(),generation:1},
            pid:me,birth,state_path:dir.path().join("s"),lease_path:dir.path().join("l"),projection:dir.path().into()};
        *registry.barrier("K").await.closed.lock().unwrap()=Some(closed.clone());
        assert_eq!(registry.runtime_lost("fechada").await.as_deref(),Some("runtime_binding"),"processo ainda vivo");
        *registry.barrier("K").await.closed.lock().unwrap()=Some(super::super::lifecycle::ClosedLife {pid:i64::from(u32::MAX),..closed});
        assert!(registry.hand_opened("fechada").await,"vida antiga já acabou: o nome volta a ser de quem abrir");
    }

    /// Sessão Claude com terminal "same" registrada, sem tmux nem CLI de verdade.
    async fn claude_terminal_entry(registry:&RuntimeRegistry,dir:&std::path::Path,agent_pid:u32)->(super::super::terminal::TerminalTarget,super::super::terminal::TerminalHandle) {
        let target=super::super::terminal::TerminalTarget {key:"B".into(),generation:7,name:"same".into(),
            binding:crate::terminal_input::TerminalBinding {name:"same".into(),pane:"%77".into(),conversation:"new-sid".into(),generation:7,created:1,mux_argv:vec!["fixture-mux".into()],windows:false,clipboard_lock_path:None},
            metadata:crate::terminal_facts::TerminalMetadata {config_dir:dir.into(),agent_pid,agent_birth:1000.0,legacy_import_after:None,fingerprint:"fixture-b".into(),origin:"uds:fixture".into()},
            state_path:dir.join("B.json"),lease_path:dir.join("B.lock"),projection_dir:dir.into(),transcript:dir.join("new-sid.jsonl"),created:1.0,plugin_key:None};
        let lease=acquire_lease(&target.lease_path).unwrap();
        let store=Store::open(&target.state_path,&target.projection_dir,QueueState::new("B",7,"same",vec![])).unwrap();
        let options=super::super::terminal::TerminalOptions {io:Arc::new(NoExternalIo),tick:Duration::from_secs(3600),..Default::default()};
        let handle=super::super::terminal::TerminalActor::spawn(target.clone(),QueueActor::start(store,lease),registry.policy.clone(),options,registry.events.clone(),Arc::new(AtomicU64::new(0)));
        registry.entries.lock().await.insert("B".into(),Entry {generation:7,handle:EntryHandle::Terminal {target:target.clone(),handle:handle.clone()},lease_path:target.lease_path.clone(),name:"same".into(),mods_life:0,provider:"claude".into(),account_key:None,relaunch:None,settings_owner:None,
            mode_source:crate::terminal_facts::ModeSource {binding:crate::terminal_facts::LocalTerminalFacts::binding(&target),transcript:target.transcript.clone(),confirmed:None},live:registry.live_sender("same"),runtime_target:None,cano_birth:None,auto_respawn:None,respawn_inflight:false});
        (target,handle)
    }

    /// Fechar que recusa antes de parar o ator (pane ilegível) deixa a sessão viva aqui: o plugin dela segue atendido.
    #[tokio::test]
    async fn refused_close_keeps_the_plugin_of_the_live_session() {
        let dir=tempfile::tempdir().unwrap();
        let plugin=Arc::new(crate::plugin::Store::new(Arc::new(crate::interactions::InteractionStore::default())));
        let registry=Arc::new(RuntimeRegistry::new("instance".into()).with_plugin(plugin.clone()));
        let hubs=crate::side::Hubs::default();registry.bind_hubs(hubs.downgrade());
        let (target,handle)=claude_terminal_entry(&registry,dir.path(),std::process::id()).await;
        registry.bind_plugin("same").await.unwrap();
        let binding=crate::terminal_facts::LocalTerminalFacts::binding(&target);
        assert!(registry.close_with_kill("B",7).await.is_err(),"sem multiplexador o fechamento recusa");
        assert!(registry.has_entry(None,"same").await,"a sessão segue aberta aqui");
        assert!(plugin.waiting(&binding).is_ok(),"o plugin da sessão viva não fica sem vínculo");
        drop(handle);
        registry.close_locked("B",7,false).await.unwrap();
        assert!(plugin.waiting(&binding).is_err(),"fechada de fato, a vida sai da loja do plugin");
    }

    /// Disco falhando na primeira ou na segunda linha, a escrita que falha gravada ou não e as seguintes todas
    /// falhando: a troca devolve erro e o que fica no disco para a drenagem tem cada texto uma vez só.
    #[test]
    fn a_failing_disk_during_restamp_leaves_the_text_exactly_once() {
        // (escritas que passam, a primeira que falha grava antes de falhar)
        for (passing,first_failure_writes) in [(0,false),(0,true),(1,false),(1,true)] {
            let dir=tempfile::tempdir().unwrap();
            let rows=vec![json!({"id":"old-a","text":"a","ts":1000.0,"delivered":false,"confirmed":false}),
                json!({"id":"old-b","text":"b","ts":1001.0,"delivered":false,"confirmed":false})];
            let state_path=dir.path().join("K.json");
            let mut store=Store::open(&state_path,dir.path(),QueueState::new("K",1,"s",rows.clone())).unwrap();
            let (generation,clock)=(store.state().generation,ClockSample {monotonic_s:0.0,epoch_s:2000.0});
            let mut calls=0;
            let mut exec=|store:&mut Store,call:&str,action:Action| {
                calls+=1;
                if calls<=passing { return store.exec(generation,call,clock,action); }
                if calls==passing+1 && first_failure_writes { store.exec(generation,call,clock,action)?; }
                Err(std::io::Error::other("fixture"))
            };
            let case=format!("passam {passing}, a primeira falha grava: {first_failure_writes}");
            assert!(restamp_rows(&mut store,rows,false,&mut exec).is_err(),"{case}");
            let disk=Store::open(&state_path,dir.path(),QueueState::new("K",1,"s",Vec::new())).unwrap();
            let mut waiting:Vec<_>=disk.state().rows.iter().filter(|r|super::super::queue::row_waits(r)).map(|r|r["text"].as_str().unwrap_or_default().to_owned()).collect();
            waiting.sort();
            assert_eq!(waiting,["a","b"],"{case}");
        }
    }

    /// Troca de agente segurando a fila e nada esperando no Hangar: o Orientar não aperta tecla, porque a fila do
    /// Claude Code pode ter uma "Na conversa" já entregue.
    #[tokio::test]
    async fn steer_with_no_waiting_entry_is_refused_while_a_handoff_holds_the_queue() {
        let dir=tempfile::tempdir().unwrap();
        let registry=Arc::new(RuntimeRegistry::new("instance".into()));
        let target=super::super::terminal::TerminalTarget {key:"S".into(),generation:7,name:"held".into(),
            binding:crate::terminal_input::TerminalBinding {name:"held".into(),pane:"%78".into(),conversation:"sid".into(),generation:7,created:1,mux_argv:vec!["fixture-mux".into()],windows:false,clipboard_lock_path:None},
            metadata:crate::terminal_facts::TerminalMetadata {config_dir:dir.path().into(),agent_pid:78,agent_birth:1000.0,legacy_import_after:None,fingerprint:"fixture-s".into(),origin:"uds:fixture".into()},
            state_path:dir.path().join("S.json"),lease_path:dir.path().join("S.lock"),projection_dir:dir.path().into(),transcript:dir.path().join("sid.jsonl"),created:1.0,plugin_key:None};
        let lease=acquire_lease(&target.lease_path).unwrap();
        let store=Store::open(&target.state_path,&target.projection_dir,QueueState::new("S",7,"held",vec![])).unwrap();
        let options=super::super::terminal::TerminalOptions {io:Arc::new(NoExternalIo),tick:Duration::from_secs(3600),lifecycle:Some(Arc::downgrade(&registry)),..Default::default()};
        let handle=super::super::terminal::TerminalActor::spawn(target,QueueActor::start(store,lease),registry.policy.clone(),options,registry.events.clone(),Arc::new(AtomicU64::new(0)));
        registry.hold_handoff("held",handoff_view()).unwrap();
        let answer=handle.control("steer-held".into(),"steer_first".into(),json!({})).await.unwrap();
        assert_eq!((answer.disposition,answer.payload["code"].as_str()),(Disposition::Rejected,Some("session_transfer_busy")));
        handle.stop().await.unwrap();
    }

    /// Parity M7: o Claude Code que não grava `sessions/<pid>.json` (ou o arquivo lido no meio da escrita)
    /// não deixa a sessão em erro a cada tique: sem sinal de troca, a conversa segue a mesma.
    #[tokio::test]
    async fn missing_native_record_is_no_conversation_change() {
        let dir=tempfile::tempdir().unwrap();
        let registry=RuntimeRegistry::new("instance".into());
        let (_,handle)=claude_terminal_entry(&registry,dir.path(),77).await;
        assert_eq!(registry.reconcile_claude("same","B","new-sid",7).await.unwrap(),json!({"changed":false}));
        std::fs::create_dir_all(dir.path().join("sessions")).unwrap();
        std::fs::write(dir.path().join("sessions/77.json"),br#"{"pid":77,"sessio"#).unwrap();
        assert_eq!(registry.reconcile_claude("same","B","new-sid",7).await.unwrap(),json!({"changed":false}),"lido no meio da escrita");
        handle.stop().await.unwrap();
    }

    /// O `EnterWorktree` move o transcript sem trocar a conversa: a vida segue a mesma, no arquivo novo.
    #[tokio::test]
    async fn a_moved_transcript_is_followed_in_the_same_life() {
        let dir=tempfile::tempdir().unwrap();
        let registry=Arc::new(RuntimeRegistry::new("instance".into()));
        let ctx=crate::side::test_ctx();registry.bind_hubs(ctx.hubs.downgrade());
        let (start,handle)=claude_terminal_entry(&registry,dir.path(),77).await;
        let _lease=ctx.hubs.acquire("same",crate::side::Binding {provider:crate::transcript::Provider::Claude,jsonl:start.transcript.clone(),key:"new-sid".into(),headless:false,life:None},&ctx);
        let project=dir.path().join("projects/worktree");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("other-sid.jsonl"),b"").unwrap();
        assert_eq!(registry.reconcile_claude("same","B","new-sid",7).await.unwrap(),json!({"changed":false}),"arquivo de outra conversa");
        let moved=project.join("new-sid.jsonl");
        std::fs::write(&moved,b"").unwrap();
        assert_eq!(registry.reconcile_claude("same","B","new-sid",7).await.unwrap(),json!({"changed":true,"moved":true}));
        registry.open_terminal(start).await.expect("a vida descrita com o caminho antigo continua a mesma");
        let target=registry.terminal_target("same").await.unwrap().unwrap();
        assert_eq!(ctx.hubs.bound("same").unwrap().jsonl,moved,"o chat ao vivo segue o arquivo novo");
        assert_eq!((target.transcript,target.generation,target.binding.conversation.as_str()),(moved,7,"new-sid"));
        handle.snapshot().await.expect("o ator da vida segue de pé");
        registry.close("B",7).await.unwrap();
    }

    /// Com o registro nativo, a pasta sai dele: arquivo noutra pasta não conta.
    #[tokio::test]
    async fn the_native_record_names_the_folder_of_a_moved_transcript() {
        let dir=tempfile::tempdir().unwrap();
        let registry=Arc::new(RuntimeRegistry::new("instance".into()));
        let hubs=crate::side::Hubs::default();registry.bind_hubs(hubs.downgrade());
        claude_terminal_entry(&registry,dir.path(),77).await;
        let project=dir.path().join("projects").join(hangar_workspace::worktrees::sanitize_cwd("/worktree"));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(dir.path().join("sessions")).unwrap();
        std::fs::write(dir.path().join("sessions/77.json"),json!({"pid":77,"sessionId":"new-sid","cwd":"/worktree"}).to_string()).unwrap();
        assert_eq!(registry.reconcile_claude("same","B","new-sid",7).await.unwrap(),json!({"changed":false}),"o arquivo ainda não está na pasta nova");
        let moved=project.join("new-sid.jsonl");
        std::fs::write(&moved,b"").unwrap();
        assert_eq!(registry.reconcile_claude("same","B","new-sid",7).await.unwrap(),json!({"changed":true,"moved":true}));
        assert_eq!(registry.terminal_target("same").await.unwrap().unwrap().transcript,moved);
        registry.close("B",7).await.unwrap();
    }

    /// `/clear` logo depois da mudança de pasta: o arquivo antigo está lá, mas a conversa já é outra.
    #[tokio::test]
    async fn a_conversation_change_is_not_followed_as_a_move() {
        let dir=tempfile::tempdir().unwrap();
        let registry=RuntimeRegistry::new("instance".into());
        let (target,handle)=claude_terminal_entry(&registry,dir.path(),77).await;
        let project=dir.path().join("projects").join(hangar_workspace::worktrees::sanitize_cwd("/worktree"));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("new-sid.jsonl"),b"").unwrap();
        std::fs::create_dir_all(dir.path().join("sessions")).unwrap();
        let record=|sid:&str|std::fs::write(dir.path().join("sessions/77.json"),json!({"pid":77,"sessionId":sid,"cwd":"/worktree"}).to_string()).unwrap();
        record("later-sid");
        assert_eq!(super::moved_transcript(&target),None);
        record("new-sid");
        assert_eq!(super::moved_transcript(&target),Some(project.join("new-sid.jsonl")));
        handle.stop().await.unwrap();
    }

    /// Parity M5: a primeira leitura já em `plan` não inventa `manual` como base dos recados; sem a base
    /// lida, decide o transcript ou o modo de abertura (`session_non_plan_mode`).
    #[tokio::test]
    async fn guessed_plan_base_does_not_decide_the_message_class() {
        let dir=tempfile::tempdir().unwrap();
        let memory=Arc::new(std::sync::Mutex::new(crate::state::permission::PermissionMemory::default()));
        let registry=RuntimeRegistry::new("instance".into()).with_permissions(memory.clone());
        let (_,handle)=claude_terminal_entry(&registry,dir.path(),77).await;
        let read=registry.terminal_mode_reader();
        memory.lock().unwrap().observe("new-sid","plan");
        assert_eq!(read("same".into()).await.unwrap().unwrap().confirmed,None,"base suposta não vira `manual`");
        memory.lock().unwrap().observe("new-sid","bypassPermissions");
        memory.lock().unwrap().observe("new-sid","plan");
        assert_eq!(read("same".into()).await.unwrap().unwrap().confirmed.as_deref(),Some("bypassPermissions"));
        // Decisão M6: a classe do recado sai daqui para o Python; remetente desconhecido cai no alvo.
        assert_eq!(registry.message_class(Some("ninguem"),"same").await.unwrap(),"bypass");
        // Alvo sem entrada é erro com código (o Python não recalcula com o Rust de pé).
        assert_eq!(registry.message_class(None,"fora").await.unwrap_err().code,"runtime_binding");
        // Sem modo confirmado, o Rust mesmo cai no transcript e na conta, como o Python fazia.
        *memory.lock().unwrap()=crate::state::permission::PermissionMemory::default();
        std::fs::write(dir.path().join("settings.json"),r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#).unwrap();
        assert_eq!(registry.message_class(None,"same").await.unwrap(),"bypass");
        handle.stop().await.unwrap();
    }

    /// Aviso do painel para sessão recém-aberta: sem rodapé lido nem modo no transcript, vale o modo com que
    /// o CLI nasceu (argv), não o `defaultMode` da conta, que faria o Claude reter o recado.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn panel_notice_to_a_fresh_session_uses_the_launch_mode_before_the_account() {
        let dir=tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"),r#"{"permissions":{"defaultMode":"auto"}}"#).unwrap();
        let mut agent=std::process::Command::new("sh").args(["-c","sleep 30; :","claude","--permission-mode","bypassPermissions"]).spawn().unwrap();
        // Antes do exec o filho ainda tem o argv do teste.
        const FLAG:&[u8]=b"bypassPermissions";
        let deadline=std::time::Instant::now()+Duration::from_secs(10);
        while !std::fs::read(format!("/proc/{}/cmdline",agent.id())).unwrap_or_default().windows(FLAG.len()).any(|w|w==FLAG) {
            assert!(std::time::Instant::now()<deadline,"o filho não chegou ao exec");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let memory=Arc::new(std::sync::Mutex::new(crate::state::permission::PermissionMemory::default()));
        let registry=RuntimeRegistry::new("instance".into()).with_permissions(memory);
        let (target,handle)=claude_terminal_entry(&registry,dir.path(),agent.id()).await;
        let class=registry.message_class(None,"same").await;
        // O transcript, quando já traz o modo, é mais novo que o argv e vence.
        std::fs::write(&target.transcript,"{\"permissionMode\":\"acceptEdits\"}\n").unwrap();
        let from_transcript=registry.message_class(None,"same").await;
        agent.kill().unwrap();agent.wait().unwrap();
        handle.stop().await.unwrap();
        assert_eq!(class.unwrap(),"bypass");
        assert_eq!(from_transcript.unwrap(),"prompting");
    }

    /// No encerramento do servidor os hubs caem antes do registro: `shutdown` fecha TODAS as sessões
    /// Claude mesmo assim. Hubs nunca ligados continuam erro.
    #[tokio::test]
    async fn shutdown_after_hubs_dropped_closes_every_claude_entry() {
        use crate::interactions::InteractionBinding;
        use crate::terminal_input::TerminalBinding;
        let dir=tempfile::tempdir().unwrap();
        let registry=Arc::new(RuntimeRegistry::new("instance".into()));
        for (key,name) in [("A","a"),("B","b")] {
            let binding=InteractionBinding {key:key.into(),conversation:format!("{name}-sid"),generation:1};
            let target=super::super::terminal::TerminalTarget {key:key.into(),generation:1,name:name.into(),
                binding:TerminalBinding {name:name.into(),pane:"%1".into(),conversation:binding.conversation.clone(),generation:1,created:1,mux_argv:vec!["fixture-mux".into()],windows:false,clipboard_lock_path:None},
                metadata:crate::terminal_facts::TerminalMetadata {config_dir:dir.path().into(),agent_pid:77,agent_birth:1000.0,legacy_import_after:None,fingerprint:format!("fixture-{name}"),origin:"uds:fixture".into()},
                state_path:dir.path().join(format!("{key}.json")),lease_path:dir.path().join(format!("{key}.lock")),projection_dir:dir.path().into(),transcript:dir.path().join(format!("{name}.jsonl")),created:1.0,plugin_key:None};
            std::fs::write(&target.transcript,b"").unwrap();
            let lease=acquire_lease(&target.lease_path).unwrap();
            let store=Store::open(&target.state_path,&target.projection_dir,QueueState::new(key,1,name,vec![])).unwrap();
            let options=super::super::terminal::TerminalOptions {io:Arc::new(NoExternalIo),tick:Duration::from_secs(3600),..Default::default()};
            let handle=super::super::terminal::TerminalActor::spawn(target.clone(),QueueActor::start(store,lease),registry.policy.clone(),options,registry.events.clone(),Arc::new(AtomicU64::new(0)));
            registry.entries.lock().await.insert(key.into(),Entry {generation:1,handle:EntryHandle::Terminal {target:target.clone(),handle},lease_path:target.lease_path.clone(),name:name.into(),mods_life:0,provider:"claude".into(),account_key:None,relaunch:None,settings_owner:None,
                mode_source:crate::terminal_facts::ModeSource {binding,transcript:target.transcript.clone(),confirmed:None},live:registry.live_sender(name),runtime_target:None,cano_birth:None,auto_respawn:None,respawn_inflight:false});
        }
        let never=crate::interactions::InteractionBinding {key:"X".into(),conversation:"x".into(),generation:1};
        assert_eq!(registry.forget_claude_rate(&never).unwrap_err().code,"lifecycle_hubs_unbound");
        let hubs=crate::side::Hubs::default();registry.bind_hubs(hubs.downgrade());drop(hubs);
        registry.shutdown().await.unwrap();
        assert!(registry.entries.lock().await.is_empty(),"nenhuma sessão ficou sem fechar");
    }

    #[tokio::test]
    async fn terminal_status_is_independent_from_global_events_and_cleans_healthy_names() {
        let registry = RuntimeRegistry::new("instance".into());
        let sender = registry.terminal_status_sender("a");
        let _other = registry.terminal_status("b");
        let mut receiver = registry.terminal_status("a");
        let mut global = registry.subscribe();
        assert_eq!(registry.events.receiver_count(), 1, "o canal por sessão não assina o global");
        for i in 0..10 {
            assert!(registry.events.send(RuntimeEvent { key: format!("other-{i}"), generation:1, revision:1, channel:"snapshot".into(), data:json!({"view":{"text":"large unrelated state"}}) }).is_ok());
        }
        assert!(!receiver.has_changed().unwrap());
        assert_eq!(global.recv().await.unwrap().key, "other-0", "o consumidor Python continua recebendo os eventos");
        sender.send_replace(super::super::terminal_status::TerminalStatus { input_stalled:Some("composer_busy".into()), ..Default::default() });
        assert_eq!(receiver.borrow_and_update().input_stalled.as_deref(), Some("composer_busy"));
        drop(sender);
        registry.clear_live("a").await;
        assert_eq!(*receiver.borrow(), Default::default());
        drop(receiver);
        let _new = registry.terminal_status("c");
        assert!(!registry.terminal_status.lock().unwrap().contains_key("a"));
    }

    #[tokio::test]
    async fn terminal_status_failed_close_keeps_error_detail_for_reconnection() {
        let registry = RuntimeRegistry::new("instance".into());
        let sender = registry.terminal_status_sender("a");
        super::super::terminal_status::publish_problem(&sender, "queue_io", "fila indisponível");
        registry.clear_live("a").await;
        let receiver = registry.terminal_status("a");
        assert_eq!(receiver.borrow().error.as_deref(), Some("queue_io"));
        assert_eq!(receiver.borrow().message.as_deref(), Some("fila indisponível"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn terminal_status_concurrent_updates_stay_with_their_ten_sessions() {
        let registry = RuntimeRegistry::new("instance".into());
        let barrier = Arc::new(tokio::sync::Barrier::new(10));
        let mut receivers = Vec::new();
        let mut publishers = tokio::task::JoinSet::new();
        for i in 0..10 {
            let name = format!("session-{i}");
            let sender = registry.terminal_status_sender(&name);
            receivers.push((name.clone(), registry.terminal_status(&name)));
            let barrier = barrier.clone();
            publishers.spawn(async move {
                barrier.wait().await;
                sender.send_replace(super::super::terminal_status::TerminalStatus { input_stalled:Some(name), ..Default::default() });
            });
        }
        while let Some(result) = publishers.join_next().await { result.unwrap(); }
        for (name, mut receiver) in receivers {
            tokio::time::timeout(Duration::from_secs(1), receiver.changed()).await.unwrap().unwrap();
            assert_eq!(receiver.borrow().input_stalled.as_deref(), Some(name.as_str()));
        }
        assert_eq!(registry.events.receiver_count(), 0);
    }

    #[test]
    fn healthy_follows_python_rust_failed() {
        assert!(!healthy(true,&json!({"error":"terminal_facts","view":{}})));
        assert!(healthy(true,&json!({"error":"receipt_scan","view":{}})));
        assert!(!healthy(true,&json!({"error":"queue_io","view":{}})));
        assert!(healthy(true,&json!({"error":null,"view":{}})));
        assert!(!healthy(false,&json!({"error":null,"view":{"alive":false}})));
        assert!(!healthy(false,&json!({"error":"cano_exited","view":{"alive":true}})));
        assert!(healthy(false,&json!({"error":null,"view":{"alive":true}})));
        assert!(healthy(false,&json!({"error":"","view":{}})));
    }

    #[test]
    fn terminal_and_headless_sources_do_not_overlap() {
        let value = json!({"name":"session","key":"key","provider":"codex","headless":false,
            "meta":{"key":"key","cano":{"pid":42,"escuta":"tcp:127.0.0.1:1","token":"test","versao":2}},
            "jsonl":"chat.jsonl","projection_dir":"projection","state_path":"state","lock_path":"lock","generation":1});
        assert!(descriptor(&value,false).is_err());
        let mut headless = value;
        headless["headless"] = json!(true);
        assert!(descriptor(&headless,false).is_ok());
    }

    #[test]
    fn codex_terminal_never_opens_over_the_gateway() {
        // Quem adota o Codex com terminal é a vigia do Rust: o descritor do Python é recusado, com ou sem `cano`.
        let value = json!({"name":"cx-proof","key":"codex-key","provider":"codex","headless":false,
            "meta":{"key":"codex-key","thread_id":"thread-1","endpoint":"ws://127.0.0.1:43210","app_pid":12345,"cano":null,
                "terminal":{"name":"cx-proof","pane":"%7","conversation":"thread-1","generation":1,"created":1,"mux_argv":["tmux"],"windows":false,"clipboard_lock_path":null}},
            "jsonl":"","projection_dir":"projection","state_path":"state","lock_path":"lock","generation":1});
        for launch in [false,true] { assert_eq!(descriptor(&value,launch).err().map(|e|e.code).as_deref(),Some("descriptor_provider")); }
        let mut without = value;
        without["meta"].as_object_mut().unwrap().remove("cano");
        assert_eq!(descriptor(&without,false).err().map(|e|e.code).as_deref(),Some("descriptor_provider"));
    }

    #[test]
    fn closing_an_old_life_does_not_unmark_the_live_owner_of_the_same_name() {
        let registry = RuntimeRegistry::new("instance".into());
        registry.mark_codex_owner("cx","old-key",1,true);
        registry.mark_codex_owner("cx","new-key",1,true);
        registry.mark_codex_owner("cx","old-key",1,false);
        assert!(registry.owns_codex_terminal("cx"),"a vida nova segue dona do estado");
        registry.mark_codex_owner("cx","new-key",2,false);
        assert!(registry.owns_codex_terminal("cx"),"outra geração da mesma chave também não desmarca");
        registry.mark_codex_owner("cx","new-key",1,false);
        assert!(!registry.owns_codex_terminal("cx"));
    }

    #[test]
    fn launch_accepts_a_session_without_cano() {
        let value = json!({"name":"session","key":"key","provider":"codex","headless":true,"meta":{"key":"key","cano":null},
            "jsonl":"","projection_dir":"projection","state_path":"state","lock_path":"lock","generation":1,"sidecar_dir":"dir"});
        assert!(descriptor(&value,false).is_err(),"sem `launch`, sem cano não abre");
        let Ok(Target::Headless(target,sidecar_dir)) = descriptor(&value,true) else { panic!("subida sem cano gravado") };
        assert_eq!((target.binding.pid,target.binding.versao),(0,2));
        assert_eq!(sidecar_dir.as_deref(),Some(std::path::Path::new("dir")));
    }

    /// Nada da subida vai ao Python (porta fechada): o Codex grava o arquivo da sessão e monta o comando;
    /// o Claude grava o arquivo da sessão e nunca sobe por aqui.
    #[test]
    fn a_cano_the_session_file_did_not_take_is_a_failure() {
        assert!(cano_recorded(Ok(json!({"updated":true}))).is_ok());
        assert_eq!(cano_recorded(Ok(json!({"updated":false,"stale":true}))).unwrap_err().code,"session_patch_stale");
        assert_eq!(cano_recorded(Err(RuntimeError::new("claude_sidecar_io","x"))).unwrap_err().code,"claude_sidecar_io");
    }

    #[tokio::test]
    async fn sidecar_launch_policies_never_reach_python() {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyClient::new()
            .with_codex_environment(crate::accounts::environment::AccountEnvironment::from_map(
                [("HOME".to_owned(),dir.path().to_string_lossy().into_owned()),("PATH".to_owned(),dir.path().join("bin").to_string_lossy().into_owned())].into()));
        std::fs::write(super::super::codex_sidecar::path(dir.path(),"cx"),json!({"name":"cx","key":"k","headless":true,"cano":{"pid":7}}).to_string()).unwrap();
        std::fs::write(dir.path().join("q.json"),json!({"runtime_state":{"view":{"model":"m"}}}).to_string()).unwrap();
        let mut target = RuntimeTarget { key:"k".into(),generation:1,name:"cx".into(),provider:"codex".into(),
            metadata:json!({"name":"cx","key":"k","headless":true,"cwd":dir.path()}),
            binding:CanoBinding { pid:0,escuta:String::new(),token:String::new(),versao:2 },
            lease_path:dir.path().join("q.lock"),state_path:dir.path().join("q.json"),projection_dir:dir.path().join("projection"),
            transcript:dir.path().join("rollout.jsonl"),created:0.0 };
        assert_eq!(launch_sidecar(&target,dir.path(),"session.patch_meta",json!({"model":"m"})).await.unwrap(),json!({"updated":true}));
        assert_eq!(launch_sidecar(&target,dir.path(),"session.patch_meta",json!({"model":"x"})).await.unwrap()["stale"],true,"a vista do arquivo da fila vale");
        assert_eq!(launch_sidecar(&target,dir.path(),"session.clear_cano",json!({"pid":7})).await.unwrap(),json!({"cleared":true}));
        // Sem `codex` no PATH injetado a subida falha no processo, nunca numa política do Python.
        let failed = launch_if_needed(&policy,&mut target,dir.path()).await.err().expect("a subida sem codex precisa falhar");
        assert!(!failed.code.starts_with("policy_"),"{}",failed.code);
        let claude = RuntimeTarget { provider:"claude".into(),name:"cl".into(),..target };
        std::fs::write(super::super::codex_sidecar::path(dir.path(),"cl"),json!({"name":"cl","key":"k","headless":true,"cano":{"pid":7}}).to_string()).unwrap();
        assert_eq!(launch_sidecar(&claude,dir.path(),"session.patch_meta",json!({"cano":{"pid":8}})).await.unwrap(),json!({"updated":true}));
        assert_eq!(launch_sidecar(&claude,dir.path(),"session.patch_meta",json!({"model":"x"})).await.unwrap()["stale"],true,"a vista do arquivo da fila vale");
        assert_eq!(launch_sidecar(&claude,dir.path(),"session.clear_cano",json!({"pid":8})).await.unwrap(),json!({"cleared":true}));
        // O Claude sobe pelo spec da sessão: sem o cano no PATH injetado, falha no processo.
        let mut claude = RuntimeTarget { metadata:json!({"name":"cl","key":"k","headless":true,"cwd":dir.path(),
            "session_id":"0c657c79-1745-406b-a97f-bbbf5402ff19","permission_mode":"manual"}),..claude };
        let failed = launch_if_needed(&policy,&mut claude,dir.path()).await.err().expect("a subida sem cano precisa falhar");
        assert!(!failed.code.starts_with("policy_") && failed.code != "relaunch_recipe_missing","{}",failed.code);
        // Pid gravado vivo mas de outro programa (reaproveitado depois do boot) não é o cano da
        // sessão: sobe outro em vez de dar a sessão por de pé.
        claude.binding.pid = std::process::id();
        assert!(launch_if_needed(&policy,&mut claude,dir.path()).await.is_err(),"pid alheio não vale como cano vivo");
        // Sem terminal não há bwrap: só leitura nunca sobe aqui.
        claude.metadata["read_only"] = json!(true);
        assert_eq!(launch_if_needed(&policy,&mut claude,dir.path()).await.err().unwrap().code,"headless_read_only");
    }

    #[tokio::test]
    async fn prepared_claude_launch_reuses_recipe_without_repeating_reconcile_or_prepare() {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyClient::new()
            .with_codex_environment(crate::accounts::environment::AccountEnvironment::from_map(
                [("HOME".to_owned(),dir.path().to_string_lossy().into_owned()),("PATH".to_owned(),dir.path().join("bin").to_string_lossy().into_owned())].into()));
        // Sem `session_id` no metadata: se `claude_launch::prepare` rodasse de novo, falharia com `launch_meta`.
        // Com `config_dir` apontando para arquivo comum, se `reconcile_account` rodasse de novo, falharia antes.
        let fake_config = dir.path().join("nao-e-pasta");
        std::fs::write(&fake_config, b"x").unwrap();
        let mut target = RuntimeTarget {
            key:"k".into(), generation:1, name:"cl".into(), provider:"claude".into(),
            metadata:json!({"name":"cl","key":"k","headless":true,"cwd":dir.path(),"config_dir":fake_config}),
            binding:CanoBinding { pid:0,escuta:String::new(),token:String::new(),versao:2 },
            lease_path:dir.path().join("q.lock"), state_path:dir.path().join("q.json"), projection_dir:dir.path().join("projection"),
            transcript:dir.path().join("conv.jsonl"), created:0.0,
        };
        let prepared = PreparedClaudeLaunch {
            launch: super::super::claude_launch::Launch { program: vec!["claude".into(), "-p".into()], env: Default::default() },
            stamp: None,
            cwd: dir.path().to_path_buf(),
            reconciled: true,
        };
        let err = launch_if_needed_with_prepared(&policy, &mut target, dir.path(), Some(prepared)).await.err().expect("deve falhar no spawn sem cano");
        assert_ne!(err.code, "launch_meta", "não pode chamar claude_launch::prepare novamente quando já preparado");
        assert_ne!(err.code, "reconcile_account", "não pode reconciliar novamente quando já reconciliado");

        // Se o cwd divergir ou `reconciled == false`, descarta a receita preparada e volta para o caminho normal.
        let unreconciled = PreparedClaudeLaunch {
            launch: super::super::claude_launch::Launch { program: vec!["claude".into(), "-p".into()], env: Default::default() },
            stamp: None,
            cwd: dir.path().to_path_buf(),
            reconciled: false,
        };
        target.metadata["config_dir"] = Value::Null;
        let err = launch_if_needed_with_prepared(&policy, &mut target, dir.path(), Some(unreconciled)).await.err().expect("deve falhar em launch_meta");
        assert_eq!(err.code, "launch_meta", "sem reconciliação prévia deve recalcular via claude_launch::prepare");

        let stale_prepared = PreparedClaudeLaunch {
            launch: super::super::claude_launch::Launch { program: vec!["claude".into(), "-p".into()], env: Default::default() },
            stamp: None,
            cwd: dir.path().join("outra-pasta"),
            reconciled: true,
        };
        let err = launch_if_needed_with_prepared(&policy, &mut target, dir.path(), Some(stale_prepared)).await.err().expect("deve falhar em launch_meta");
        assert_eq!(err.code, "launch_meta", "cwd diferente deve recalcular via claude_launch::prepare");
    }

    #[tokio::test]
    async fn launch_if_needed_skips_reconcile_when_reconciled_hint_matches() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let hangar_account = home.join(".claude-extra");
        std::fs::create_dir_all(&hangar_account).unwrap();
        std::fs::write(hangar_account.join(crate::accounts::storage::CLAUDE_MARKER), "").unwrap();
        // O arquivo da conta principal só aparece na conta do Hangar se a reconciliação rodar.
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/CLAUDE.md"), "regras").unwrap();
        let shared = hangar_account.join("CLAUDE.md");
        let mut env = crate::accounts::environment::AccountEnvironment::capture();
        env.home = home.clone();
        env.claude_base = home.join(".claude");
        let policy = PolicyClient::new().with_codex_environment(env);
        let mut target = RuntimeTarget {
            key:"k-rec".into(), generation:1, name:"cl".into(), provider:"claude".into(),
            metadata:json!({"name":"cl","key":"k-rec","headless":true,"cwd":dir.path(),"config_dir":hangar_account}),
            binding:CanoBinding { pid:0,escuta:String::new(),token:String::new(),versao:2 },
            lease_path:dir.path().join("q.lock"), state_path:dir.path().join("q.json"), projection_dir:dir.path().join("projection"),
            transcript:dir.path().join("conv.jsonl"), created:0.0,
        };
        // Com chave, cwd e config_dir batendo: pula `reconcile_sidecar_account` e vai direto ao `claude_launch::prepare` (que falha em `launch_meta` sem `session_id`).
        let hint = ClaudeLaunchPrep::Reconciled {
            key: "k-rec".into(),
            cwd: dir.path().to_path_buf(),
            config_dir: Some(hangar_account.to_string_lossy().into_owned()),
        };
        let err = launch_if_needed_with_prep(&policy, &mut target, dir.path(), Some(hint)).await.err().expect("sem session_id deve falhar em launch_meta");
        assert_eq!(err.code, "launch_meta", "hint igual segue para prepare");
        assert!(!shared.exists(), "hint igual deve pular reconcile_sidecar_account");

        // Chave diferente não reaproveita o hint e executa `reconcile_sidecar_account`.
        let wrong_key = ClaudeLaunchPrep::Reconciled {
            key: "outra-chave".into(),
            cwd: dir.path().to_path_buf(),
            config_dir: Some(hangar_account.to_string_lossy().into_owned()),
        };
        let err = launch_if_needed_with_prep(&policy, &mut target, dir.path(), Some(wrong_key)).await.err().expect("sem session_id deve falhar em launch_meta");
        assert_eq!(err.code, "launch_meta");
        assert!(shared.exists(), "chave diferente precisa reconciliar antes de prepare");
        std::fs::remove_file(&shared).unwrap();

        // Cwd diferente não reaproveita o hint.
        let wrong_cwd = ClaudeLaunchPrep::Reconciled {
            key: "k-rec".into(),
            cwd: dir.path().join("outra-pasta"),
            config_dir: Some(hangar_account.to_string_lossy().into_owned()),
        };
        let err = launch_if_needed_with_prep(&policy, &mut target, dir.path(), Some(wrong_cwd)).await.err().expect("sem session_id deve falhar em launch_meta");
        assert_eq!(err.code, "launch_meta");
        assert!(shared.exists(), "cwd diferente precisa reconciliar antes de prepare");
    }

    #[test]
    fn held_empty_live_channel_survives_another_lookup() {
        // O `open` pega o canal e o ator só escreve no primeiro passo: outra procura no meio não o apaga.
        let registry = RuntimeRegistry::new("instance".into());
        let held = registry.live_sender("a");
        let _other = registry.live_sender("b");
        held.send_replace(Some(Arc::new(LiveState::default())));
        assert!(registry.live("a").borrow().is_some(),"o feed lê o mesmo canal que o ator segura");
        drop(held);
        registry.live_sender("a").send_replace(None);
        let _ = registry.live_sender("c");
        assert!(!registry.live.lock().unwrap().contains_key("a"),"vazio, sem dono e sem receptor: sai");
    }

    #[tokio::test]
    async fn failed_codex_open_shows_its_error_until_the_next_open() {
        let dir = tempfile::tempdir().unwrap();
        let registry = RuntimeRegistry::new("instance".into());
        let rx = registry.live("cx");
        // Cano gravado que não atende: a conexão falha.
        let target = RuntimeTarget { key:"k".into(),generation:1,name:"cx".into(),provider:"codex".into(),
            metadata:json!({"name":"cx","key":"k","headless":true}),
            binding:CanoBinding { pid:42,escuta:"tcp:127.0.0.1:9".into(),token:"t".into(),versao:2 },
            lease_path:dir.path().join("q.lock"),state_path:dir.path().join("q.json"),projection_dir:dir.path().join("projection"),
            transcript:dir.path().join("rollout.jsonl"),created:0.0 };
        let error = registry.open(target.clone()).await.unwrap_err();
        assert_eq!(rx.borrow().as_ref().and_then(|s|s.error.clone()).map(|(code,_)|code),Some(error.code.clone()));
        // Pedido torto (provedor de fora) não acende problema.
        registry.live_sender("cx").send_replace(None);
        let other = RuntimeTarget { provider:"pi".into(),..target };
        assert_eq!(registry.open(other).await.unwrap_err().code,"runtime_provider");
        assert!(rx.borrow().is_none());
    }

    #[tokio::test]
    async fn close_keeps_the_error_of_a_life_that_failed() {
        let registry = RuntimeRegistry::new("instance".into());
        let rx = registry.live("a");
        let failed = LiveState { error:Some(("queue_io".into(),"fila recusou".into())),..Default::default() };
        registry.live_sender("a").send_replace(Some(Arc::new(failed)));
        registry.clear_live("a").await;
        assert!(rx.borrow().as_ref().is_some_and(|s|s.error.is_some()),"o hub segue mostrando a falha depois do close");
        registry.live_sender("a").send_replace(Some(Arc::new(LiveState::default())));
        registry.clear_live("a").await;
        assert!(rx.borrow().is_none(),"vida que acabou bem: o canal esvazia");
    }

    #[tokio::test]
    async fn close_leaves_the_channels_of_a_new_life_with_the_same_name() {
        let registry = RuntimeRegistry::new("instance".into());
        // A vida nova já pegou os canais e escreveu, mas ainda não entrou em `entries`.
        let status = registry.terminal_status_sender("a");
        status.send_replace(super::super::terminal_status::TerminalStatus { input_stalled:Some("delivery_unproved".into()),..Default::default() });
        let live = registry.live_sender("a");
        live.send_replace(Some(Arc::new(LiveState::default())));
        registry.clear_live("a").await;
        assert_eq!(registry.terminal_status("a").borrow().input_stalled.as_deref(),Some("delivery_unproved"));
        assert!(registry.live("a").borrow().is_some(),"o canal da vida nova segue com o valor dela");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn subscribing_readers_do_not_prevent_closed_channels_from_clearing() {
        let registry = Arc::new(RuntimeRegistry::new("instance".into()));
        let status = registry.terminal_status("a");
        let live = registry.live("a");
        let reader_registry = registry.clone();
        let readers = std::thread::spawn(move || {
            for _ in 0..10_000 {
                let _status = reader_registry.terminal_status("a");
                let _live = reader_registry.live("a");
            }
        });
        for _ in 0..1_000 {
            registry.terminal_status_sender("a").send_replace(super::super::terminal_status::TerminalStatus {
                input_stalled:Some("composer_busy".into()),..Default::default()
            });
            registry.live_sender("a").send_replace(Some(Arc::new(LiveState::default())));
            registry.clear_live("a").await;
            assert_eq!(*status.borrow(), Default::default(),"assinar não conserva o bloqueio encerrado");
            assert!(live.borrow().is_none(),"assinar não conserva a vida encerrada");
        }
        readers.join().unwrap();
    }

    #[tokio::test]
    async fn one_sse_reader_multiple_keys() {
        let registry = RuntimeRegistry::new("instance".into());
        let mut receiver = registry.subscribe();
        assert_eq!(registry.events.receiver_count(),1);
        for key in ["claude-key","codex-key"] {
            assert!(registry.events.send(RuntimeEvent { key:key.into(),generation:1,revision:1,channel:"state".into(),data:json!({}) }).is_ok());
        }
        assert_eq!(receiver.recv().await.unwrap().key,"claude-key");
        assert_eq!(receiver.recv().await.unwrap().key,"codex-key");
    }

    /// Cano de verdade (um `sh` com o argv do cano da chave, em grupo próprio) e um `claude` de mentira filho
    /// dele, que some junto com o cano: o bastante para o fechamento provar e matar a vida.
    #[cfg(target_os="linux")]
    /// `agent`: um processo de verdade fora do grupo do cano faz o `claude`, e sobrevive a ele.
    struct ParkProcesses {canos:std::sync::Mutex<Vec<i64>>,dir:std::path::PathBuf,agent:std::sync::Mutex<Option<i64>>}
    #[cfg(target_os="linux")]
    const FAKE_AGENT:i64=10_000_000;
    #[cfg(target_os="linux")]
    impl crate::list::procs::ProcessView for ParkProcesses {
        fn children(&self,_:Duration)->std::io::Result<Arc<crate::list::procs::ChildrenMap>> {
            let agent=*self.agent.lock().unwrap();
            Ok(Arc::new(self.canos.lock().unwrap().iter().filter(|pid|process::probe_alive(**pid as u32)).map(|pid|(*pid,vec![agent.unwrap_or(pid+FAKE_AGENT)])).collect()))
        }
        fn argv(&self,_:i64)->Vec<String> {vec![]}
        fn cwd(&self,_:i64)->Option<std::path::PathBuf> {Some(self.dir.clone())}
        fn env_var(&self,_:i64,_:&str)->std::io::Result<Option<std::ffi::OsString>> {Ok(None)}
        fn start_time(&self,pid:i64)->Option<f64> {crate::list::procs::SystemProcs::default().start_time(pid)}
        fn recipe(&self,pid:i64)->std::io::Result<crate::list::procs::ProcessRecipe> {
            let environ=vec![format!("CLAUDE_CONFIG_DIR={}",self.dir.display()).into()];
            if *self.agent.lock().unwrap()==Some(pid) {
                let birth=crate::list::procs::SystemProcs::default().recipe(pid)?.birth;
                return Ok(crate::list::procs::ProcessRecipe {pid,birth,executable:"/fixture/claude".into(),cwd:self.dir.clone(),argv:vec!["claude".into(),"--session-id".into(),"a".into()],environ,cgroup:None});
            }
            let canos=self.canos.lock().unwrap().clone();
            let cano=if canos.contains(&pid) {pid} else {pid-FAKE_AGENT};
            if !canos.contains(&cano) || !process::probe_alive(cano as u32) {return Err(std::io::ErrorKind::NotFound.into());}
            let (birth,argv,executable)=if pid==cano {(crate::terminal_facts::agent_birth(cano as u32).unwrap(),vec!["hangar-cano".into()],"/fixture/hangar-cano")}
                else {(1000.0,vec!["claude".into(),"--session-id".into(),"a".into()],"/fixture/claude")};
            Ok(crate::list::procs::ProcessRecipe {pid,birth,executable:executable.into(),cwd:self.dir.clone(),argv,environ:vec![format!("CLAUDE_CONFIG_DIR={}",self.dir.display()).into()],cgroup:None})
        }
    }
    /// Processo do teste que nunca sobra: morto e colhido na limpeza, também quando o teste falha.
    #[cfg(target_os="linux")]
    struct Reaped(std::process::Child);
    #[cfg(target_os="linux")]
    impl Drop for Reaped {fn drop(&mut self) {let _=self.0.kill();let _=self.0.wait();}}
    /// O processo que se passa pelo cano da chave e o cano falso que responde por ele e anota cada linha recebida.
    #[cfg(target_os="linux")]
    async fn park_cano(dir:&std::path::Path,key:&str) -> (Reaped,String,Arc<std::sync::Mutex<Vec<String>>>,tokio::task::JoinHandle<()>) {
        use std::os::unix::process::CommandExt;
        use tokio::io::{AsyncBufReadExt,AsyncWriteExt,BufReader};
        let log=dir.join(format!("cano-{}.log",&key[..16]));
        let child=Reaped(std::process::Command::new("python3").args(["-c","import time; time.sleep(300)","--escuta","fixture","--log"]).arg(&log).process_group(0).spawn().unwrap());
        let deadline=std::time::Instant::now()+Duration::from_secs(10);
        while process::liveness(child.0.id(),key)!=process::Liveness::Ours {
            assert!(std::time::Instant::now()<deadline,"o processo do cano não chegou ao argv");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();
        let lines=Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen=lines.clone();
        let server=tokio::spawn(async move {
            let (socket,_)=listener.accept().await.unwrap();let mut socket=BufReader::new(socket);let mut line=String::new();socket.read_line(&mut line).await.unwrap();
            let snapshot=json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,"pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
            socket.get_mut().write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
            loop {line.clear();if socket.read_line(&mut line).await.unwrap_or(0)==0 {break;} seen.lock().unwrap().push(line.clone());}
        });
        (child,format!("tcp:{address}"),lines,server)
    }

    /// O vigia estaciona só a sessão parada há o prazo e sem nada na fila; o processo morre e o arquivo
    /// da sessão fica igual. A mensagem seguinte reabre a sessão pelo arquivo e é entregue uma vez.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn idle_claude_headless_is_parked_and_the_next_message_reopens_it() {
        let home=tempfile::tempdir().unwrap();
        let key="ab".repeat(16);
        let (mut first,escuta,_,server)=park_cano(home.path(),&key).await;
        let sidecar=json!({"name":"cl","key":key,"cwd":home.path(),"session_id":"a","headless":true,"initialized":true,"permission_mode":"manual",
            "cano":{"pid":first.0.id(),"escuta":escuta,"token":"fixture","versao":2}});
        let dir=home.path().join(".hangar/claude-headless");std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cl.json"),sidecar.to_string()).unwrap();
        let processes=Arc::new(ParkProcesses {canos:std::sync::Mutex::new(vec![i64::from(first.0.id())]),dir:home.path().into(),agent:Default::default()});
        let env=crate::accounts::environment::AccountEnvironment::from_map([("HOME".to_owned(),home.path().to_string_lossy().into_owned())].into());
        let registry=Arc::new(RuntimeRegistry::new("instance".into()).with_processes(processes.clone()).with_codex_environment(env));
        registry.bind_lifecycle();
        let hubs=crate::side::Hubs::default();registry.bind_hubs(hubs.downgrade());
        registry.open_claude_headless("cl",false).await.unwrap().unwrap();
        let state_path=registry.claude_dirs().1.join("runtime").join(format!("{key}.json"));

        registry.park_idle_claude(Duration::from_secs(65*60)).await;
        assert!(registry.has_entry(Some(&key),"cl").await && process::probe_alive(first.0.id()),"parada há menos que o prazo fica aberta");

        // A fila é do ator, que a regrava da memória: a mensagem entra e sai por ele. O aviso de limite a
        // segura sem entregar, e o estacionamento não olha esse aviso, só a fila.
        let (sink,_hits)=tokio::sync::mpsc::unbounded_channel();
        registry.set_limit_sink(sink);
        registry.usage_limit(LimitHit {name:"cl".into(),provider:"claude".into(),account:None,limit:UsageLimit {window:"five_hour".into(),resets_at:None}});
        registry.queue_action("cl","x".into(),Action::Append {text:"t".into(),delivered:false,ts:None,pre_transcript:false,entry_id:Some("x".into())}).await.unwrap();
        registry.park_idle_claude(Duration::ZERO).await;
        assert!(registry.has_entry(Some(&key),"cl").await && process::probe_alive(first.0.id()),"mensagem por entregar na fila segura a sessão");
        assert_eq!(registry.queue_action("cl","x-cancel".into(),Action::Cancel {entry_id:"x".into()}).await.unwrap(),json!("cancelled"));
        registry.release_limit("cl");

        let before=std::fs::read(dir.join("cl.json")).unwrap();
        registry.park_idle_claude(Duration::ZERO).await;
        assert!(!registry.has_entry(None,"cl").await,"estacionada sai do Rust");
        first.0.wait().unwrap();
        assert!(!process::probe_alive(first.0.id()),"o processo da sessão morreu");
        assert_eq!(std::fs::read(dir.join("cl.json")).unwrap(),before,"o arquivo da sessão fica igual");
        assert!(super::super::queue::state_exists(&state_path),"a fila fica");
        assert!(registry.runtime_lost("cl").await.is_none(),"estacionada não é sessão perdida");
        assert_eq!(crate::state::parked::parked_state_at("cl",home.path()).map(|state|state.state),Some("idle".into()),"a lista mostra a parada");
        let diary=home.path().join(".hangar/logs/diario/servidor-rust");
        let deadline=std::time::Instant::now()+Duration::from_secs(10);
        while !std::fs::read_dir(&diary).into_iter().flatten().flatten().any(|file|std::fs::read_to_string(file.path()).unwrap_or_default().contains("\"sessao.estacionada\"")) {
            assert!(std::time::Instant::now()<deadline,"o estacionamento vai ao diário");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        server.abort();

        // O lançamento pelo spec grava o cano novo no arquivo da sessão (`launch_if_needed`); aqui o cano
        // novo já está de pé, para não subir `claude` nem `systemd-run` de verdade.
        let (second,escuta,lines,server)=park_cano(home.path(),&key).await;
        let mut relaunched=sidecar.clone();
        relaunched["cano"]=json!({"pid":second.0.id(),"escuta":escuta,"token":"fixture","versao":2});
        std::fs::write(dir.join("cl.json"),relaunched.to_string()).unwrap();
        processes.canos.lock().unwrap().push(i64::from(second.0.id()));
        let crate::session_write::Write::Rust(pass,target)=crate::session_write::route_write(&registry,"cl",crate::session_write::WriteRoute::Input,Duration::from_secs(5)).await
            else {panic!("a mensagem seguinte reabre a sessão no Rust")};
        // O cano falso não confirma a escrita: o envio fica esperando, e o que conta é a linha que chegou.
        let send=tokio::spawn(async move {
            let _pass=pass;
            target.handle.command(RuntimeCommand {operation_id:"oi".into(),kind:OperationKind::Input,payload:json!({"text":"oi-depois-de-estacionar","pre_transcript":false})}).await
        });
        let delivered=||lines.lock().unwrap().iter().filter(|line|line.contains("oi-depois-de-estacionar")).count();
        let deadline=std::time::Instant::now()+Duration::from_secs(10);
        while delivered()==0 {
            assert!(std::time::Instant::now()<deadline,"a mensagem chegou ao processo novo");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(delivered(),1,"entregue uma vez");
        send.abort();
        registry.close(&key,1).await.unwrap();
        server.abort();
    }

    /// Texto que nasce no Python (orq, recibo, recado) chega pela porta privada com chave e geração: na sessão
    /// estacionada ele reabre pelo arquivo e é entregue uma vez; um envio em curso impede estacionar.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn a_private_submit_reopens_a_parked_claude_and_one_in_flight_blocks_parking() {
        let home=tempfile::tempdir().unwrap();
        let key="cd".repeat(16);
        let (first,escuta,_,server)=park_cano(home.path(),&key).await;
        let sidecar=json!({"name":"cl","key":key,"cwd":home.path(),"session_id":"a","headless":true,"initialized":true,"permission_mode":"manual",
            "cano":{"pid":first.0.id(),"escuta":escuta,"token":"fixture","versao":2}});
        let dir=home.path().join(".hangar/claude-headless");std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cl.json"),sidecar.to_string()).unwrap();
        let processes=Arc::new(ParkProcesses {canos:std::sync::Mutex::new(vec![i64::from(first.0.id())]),dir:home.path().into(),agent:Default::default()});
        let env=crate::accounts::environment::AccountEnvironment::from_map([("HOME".to_owned(),home.path().to_string_lossy().into_owned())].into());
        let registry=Arc::new(RuntimeRegistry::new("instance".into()).with_processes(processes.clone()).with_codex_environment(env));
        registry.bind_lifecycle();
        let hubs=crate::side::Hubs::default();registry.bind_hubs(hubs.downgrade());
        registry.open_claude_headless("cl",false).await.unwrap().unwrap();

        {
            let barrier=registry.barrier(&key).await;
            let _in_flight=barrier.park.read().await;
            registry.park_idle_claude(Duration::ZERO).await;
            assert!(registry.has_entry(Some(&key),"cl").await,"envio em curso pela porta privada impede estacionar");
        }
        registry.park_idle_claude(Duration::ZERO).await;
        assert!(!registry.has_entry(None,"cl").await,"estacionada");
        server.abort();

        let (second,escuta,lines,server)=park_cano(home.path(),&key).await;
        let mut relaunched=sidecar.clone();
        relaunched["cano"]=json!({"pid":second.0.id(),"escuta":escuta,"token":"fixture","versao":2});
        std::fs::write(dir.join("cl.json"),relaunched.to_string()).unwrap();
        processes.canos.lock().unwrap().push(i64::from(second.0.id()));
        let envelope=Envelope {protocol:0,instance:"instance".into(),key:key.clone(),generation:1,operation_id:"orq".into(),
            clock:ClockSample {monotonic_s:0.0,epoch_s:0.0},command:json!({"kind":"submit","text":"orq-depois-de-estacionar","pre_transcript":false})};
        // O cano falso não confirma a escrita: o envio fica esperando, e o que conta é a linha que chegou.
        let send={let registry=registry.clone();tokio::spawn(async move {dispatch(&registry,&envelope).await})};
        let delivered=||lines.lock().unwrap().iter().filter(|line|line.contains("orq-depois-de-estacionar")).count();
        let deadline=std::time::Instant::now()+Duration::from_secs(10);
        while delivered()==0 {
            assert!(!send.is_finished(),"o envio do Python falhou: {:?}",send.is_finished());
            assert!(std::time::Instant::now()<deadline,"o texto do Python chegou ao processo novo");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(delivered(),1,"entregue uma vez");
        send.abort();
        registry.close(&key,1).await.unwrap();
        server.abort();
    }

    /// Estacionar com o agente que não morre: o erro aparece uma vez e a sessão sai do Rust, em vez de ficar
    /// com o ator parado e cada rodada seguinte dar `runtime_closed`. Enquanto o agente viver, a sessão
    /// fica perdida com código e a escrita seguinte não sobe outro Claude na mesma conversa.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn a_park_whose_agent_survives_releases_the_entry() {
        let home=tempfile::tempdir().unwrap();
        let key="ef".repeat(16);
        let (first,escuta,_,server)=park_cano(home.path(),&key).await;
        let sidecar=json!({"name":"cl","key":key,"cwd":home.path(),"session_id":"a","headless":true,"initialized":true,"permission_mode":"manual",
            "cano":{"pid":first.0.id(),"escuta":escuta,"token":"fixture","versao":2}});
        let dir=home.path().join(".hangar/claude-headless");std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cl.json"),sidecar.to_string()).unwrap();
        let processes=Arc::new(ParkProcesses {canos:std::sync::Mutex::new(vec![i64::from(first.0.id())]),dir:home.path().into(),agent:Default::default()});
        let env=crate::accounts::environment::AccountEnvironment::from_map([("HOME".to_owned(),home.path().to_string_lossy().into_owned())].into());
        let registry=Arc::new(RuntimeRegistry::new("instance".into()).with_processes(processes.clone()).with_codex_environment(env));
        registry.bind_lifecycle();
        let hubs=crate::side::Hubs::default();registry.bind_hubs(hubs.downgrade());
        let agent=Reaped(std::process::Command::new("sleep").arg("300").spawn().unwrap());
        *processes.agent.lock().unwrap()=Some(i64::from(agent.0.id()));
        registry.open_claude_headless("cl",false).await.unwrap().unwrap();
        let error=registry.park_claude(&key,1,"cl",Duration::ZERO).await.expect_err("o agente não morreu");
        assert_eq!(error.code,"lifecycle_agent_still_alive");
        assert!(!registry.has_entry(None,"cl").await,"a sessão sai do Rust com o ator parado");
        assert!(registry.park_claude(&key,1,"cl",Duration::ZERO).await.unwrap().is_none(),"a rodada seguinte não acha o que estacionar");
        assert!(registry.runtime_lost("cl").await.is_some(),"perdida com código, não pronta para entregar");
        let refused=registry.adopt_now("cl").await.expect("é sessão Claude sem terminal daqui").expect_err("nada sobe por cima do Claude vivo");
        assert_eq!(refused.code,"lifecycle_agent_still_alive");
        assert!(!registry.has_entry(None,"cl").await,"nenhuma vida nova");
        drop(agent);
        server.abort();
    }

    /// Registro de teste sobre os processos falsos do cano, com a espera da reabertura automática curta.
    #[cfg(target_os="linux")]
    fn park_registry(home:&std::path::Path,processes:Arc<ParkProcesses>,configure:impl FnOnce(RuntimeRegistry)->RuntimeRegistry) -> (Arc<RuntimeRegistry>,crate::side::Hubs) {
        let env=crate::accounts::environment::AccountEnvironment::from_map([("HOME".to_owned(),home.to_string_lossy().into_owned())].into());
        let registry=Arc::new(configure(RuntimeRegistry::new("instance".into()).with_processes(processes).with_codex_environment(env)));
        registry.bind_lifecycle();
        let hubs=crate::side::Hubs::default();registry.bind_hubs(hubs.downgrade());
        (registry,hubs)
    }

    /// O dono fecha pelo nome a sessão sem terminal aberta no Rust (o `DELETE` que o Python atende: o sidecar
    /// sai, depois o cano morre). A queda que o ator vê não religa: nenhum erro no canal do nome e a entrada sai.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn owner_close_does_not_schedule_respawn() {
        let home=tempfile::tempdir().unwrap();
        let (key,name)=("a1".repeat(16),"cl-owner-close");
        let (mut cano,escuta,_,server)=park_cano(home.path(),&key).await;
        let sidecar=json!({"name":name,"key":key,"cwd":home.path(),"session_id":"a","headless":true,"initialized":true,"permission_mode":"manual",
            "cano":{"pid":cano.0.id(),"escuta":escuta,"token":"fixture","versao":2}});
        // A reabertura lê o sidecar na pasta do ciclo de vida (a temporária, nos testes).
        let files=[home.path().join(".hangar/claude-headless"),super::super::lifecycle::claude_sidecar_dir().unwrap()].map(|dir|{
            std::fs::create_dir_all(&dir).unwrap();let file=dir.join(format!("{name}.json"));std::fs::write(&file,sidecar.to_string()).unwrap();file
        });
        let processes=Arc::new(ParkProcesses {canos:std::sync::Mutex::new(vec![i64::from(cano.0.id())]),dir:home.path().into(),agent:Default::default()});
        let (diag,reports)=diag_sink().await;
        let (registry,_hubs)=park_registry(home.path(),processes,|registry|registry.with_diagnostics(diag).with_respawn_base(Duration::from_millis(20)));
        registry.open_claude_headless(name,false).await.unwrap().unwrap();

        for file in &files { std::fs::remove_file(file).unwrap(); }
        cano.0.kill().unwrap();cano.0.wait().unwrap();
        server.abort();
        let deadline=std::time::Instant::now()+Duration::from_secs(20);
        while registry.has_entry(None,name).await {
            let error=registry.live_sender(name).borrow().as_ref().and_then(|state|state.error.clone());
            assert!(error.is_none(),"o fechamento pelo nome virou religação com erro no canal da sessão: {error:?}");
            assert!(std::time::Instant::now()<deadline,"a entrada da sessão fechada pelo nome não saiu do Rust");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let error=registry.live_sender(name).borrow().as_ref().and_then(|state|state.error.clone());
        assert!(error.is_none(),"a sessão fechada ficou com erro no canal: {error:?}");
        // A gravação que o ator deixou de fazer (o sidecar sumiu) vai ao diário, sem virar erro.
        crate::diag::test_support::wait_for(reports.path(), |report| report["codigo"]=="claude_sidecar_absent" && report["sessao"]==name).await;
        let absent=||crate::diag::test_support::rows(reports.path()).iter().filter(|report|report["codigo"]=="claude_sidecar_absent" && report["sessao"]==name).count();
        assert_eq!(absent(),1,"uma vez por sessão");
    }

    /// Diário real em pasta temporária para os testes do ciclo de vida.
    pub(crate) async fn diag_sink() -> (crate::diag::DiagClient,Arc<tempfile::TempDir>) {
        let reports = Arc::new(tempfile::tempdir().unwrap());
        let diag = crate::diag::DiagClient::new().with_diary(Some(reports.path().to_owned()));
        (diag,reports)
    }

    /// `close()` sem matar (troca de nome ou de conta pelo Python, parada do servidor) com um `claude_exit` que
    /// chega junto: a religação aceita depois do cancelamento do `close` não religa a sessão recém-fechada.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn a_respawn_admitted_after_the_close_cancelled_does_not_reopen_the_closed_session() {
        let home=tempfile::tempdir().unwrap();
        let (key,name)=("c3".repeat(16),"cl-close-race");
        let (cano,escuta,accepts,_cut,_,server)=serving_cano(home.path(),&key,|_|false).await;
        let sidecar=json!({"name":name,"key":key,"cwd":home.path(),"session_id":"a","headless":true,"initialized":true,"permission_mode":"manual",
            "cano":{"pid":cano.0.id(),"escuta":escuta,"token":"fixture","versao":2}});
        // O `close` sem matar deixa o sidecar: só a vaga da religação pode impedir a volta.
        let files=[home.path().join(".hangar/claude-headless"),super::super::lifecycle::claude_sidecar_dir().unwrap()].map(|dir|{
            std::fs::create_dir_all(&dir).unwrap();let file=dir.join(format!("{name}.json"));std::fs::write(&file,sidecar.to_string()).unwrap();file
        });
        let processes=Arc::new(ParkProcesses {canos:std::sync::Mutex::new(vec![i64::from(cano.0.id())]),dir:home.path().into(),agent:Default::default()});
        let (registry,_hubs)=park_registry(home.path(),processes,|registry|registry.with_respawn_base(Duration::from_millis(20)));
        registry.open_claude_headless(name,false).await.unwrap().unwrap();
        let deadline=std::time::Instant::now()+Duration::from_secs(20);
        while registry.live_sender(name).borrow().as_ref().and_then(|state|state.binding.clone()).is_none() {
            assert!(std::time::Instant::now()<deadline,"o ator não publicou o vínculo");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let barrier=registry.barrier(&key).await;
        let guard=barrier.lock().await;
        // Operação de mentira: o `close` a cancela antes de esperar a barreira, e isso diz que ele já passou dali.
        let probe=Arc::new(std::sync::atomic::AtomicBool::new(false));
        *barrier.operation.lock().unwrap()=Some((name.into(),probe.clone()));
        let close={let registry=registry.clone();let key=key.clone();tokio::spawn(async move {registry.close(&key,1).await})};
        while !probe.load(std::sync::atomic::Ordering::Acquire) {
            assert!(std::time::Instant::now()<deadline,"o close não cancelou");
            tokio::task::yield_now().await;
        }
        registry.schedule_claude_respawn(&key,1).await;
        assert!(barrier.operation.lock().unwrap().as_ref().is_some_and(|(_,flag)|!Arc::ptr_eq(flag,&probe)),"a religação foi aceita depois do cancelamento");
        drop(guard);
        close.await.unwrap().unwrap();
        while barrier.operation.lock().unwrap().is_some() {
            assert!(std::time::Instant::now()<deadline,"a religação não terminou");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let error=registry.live_sender(name).borrow().as_ref().and_then(|state|state.error.clone());
        let reopened=registry.has_entry(None,name).await;
        if reopened {registry.close(&key,1).await.unwrap();}
        assert!(!reopened && error.is_none(),"a sessão fechada voltou ({reopened}) ou ficou com erro ({error:?}); conexões ao cano: {}",accepts.load(std::sync::atomic::Ordering::SeqCst));
        for file in &files {let _=std::fs::remove_file(file);}
        server.abort();
    }

    /// Cano de verdade da chave e um servidor que atende várias conexões: `refuse(n)` fecha a n-ésima (a
    /// primeira é 1) logo depois do pedido; `cut` derruba a conexão servida; `lines` anota o que chega depois do retrato.
    #[cfg(target_os="linux")]
    #[allow(clippy::type_complexity)]
    async fn serving_cano(dir:&std::path::Path,key:&str,refuse:fn(usize)->bool)
        -> (Reaped,String,Arc<std::sync::atomic::AtomicUsize>,Arc<tokio::sync::Notify>,Arc<std::sync::Mutex<Vec<String>>>,tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncBufReadExt,AsyncWriteExt,BufReader};
        let (child,_,_,unused)=park_cano(dir,key).await;
        unused.abort();
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();
        let (accepts,cut)=(Arc::new(std::sync::atomic::AtomicUsize::new(0)),Arc::new(tokio::sync::Notify::new()));
        let lines=Arc::new(std::sync::Mutex::new(Vec::new()));
        let (counted,cutting,seen)=(accepts.clone(),cut.clone(),lines.clone());
        let server=tokio::spawn(async move {
            let mut connections=tokio::task::JoinSet::new();
            while let Ok((socket,_))=listener.accept().await {
                let n=counted.fetch_add(1,std::sync::atomic::Ordering::SeqCst)+1;
                let (cutting,seen)=(cutting.clone(),seen.clone());
                connections.spawn(async move {
                    let mut socket=BufReader::new(socket);let mut line=String::new();
                    if socket.read_line(&mut line).await.unwrap_or(0)==0 || refuse(n) {return;}
                    let snapshot=json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,"pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
                    if socket.get_mut().write_all(format!("{snapshot}\n").as_bytes()).await.is_err() {return;}
                    loop {
                        line.clear();
                        tokio::select! { _=cutting.notified()=>break, read=socket.read_line(&mut line)=>if read.unwrap_or(0)==0 {break} else {seen.lock().unwrap().push(line.clone())} }
                    }
                });
            }
        });
        (child,format!("tcp:{address}"),accepts,cut,lines,server)
    }

    /// Conversa aberta (`request_reopen`) numa sessão sem terminal saudável com religação marcada para
    /// daqui a uma hora: a tentativa marcada sai na hora, sem reabrir a sessão nem abrir outra tentativa.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn request_reopen_wakes_the_scheduled_reconnect_of_a_healthy_headless_claude() {
        let home=tempfile::tempdir().unwrap();
        let (key,name)=("b2".repeat(16),"cl-reopen-wake");
        let (cano,escuta,accepts,cut,_,server)=serving_cano(home.path(),&key,|n|n==2).await;
        let dir=home.path().join(".hangar/claude-headless");std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}.json")),json!({"name":name,"key":key,"cwd":home.path(),"session_id":"a","headless":true,"initialized":true,
            "permission_mode":"manual","cano":{"pid":cano.0.id(),"escuta":escuta,"token":"fixture","versao":2}}).to_string()).unwrap();
        let processes=Arc::new(ParkProcesses {canos:std::sync::Mutex::new(vec![i64::from(cano.0.id())]),dir:home.path().into(),agent:Default::default()});
        let hour=Duration::from_secs(3600);
        let (registry,_hubs)=park_registry(home.path(),processes,|registry|registry.with_reconnect_waits(vec![Duration::ZERO,hour],vec![Duration::ZERO,hour],hour));
        registry.open_claude_headless(name,false).await.unwrap().unwrap();
        let accepted=||accepts.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(accepted(),1);

        cut.notify_one();
        let deadline=std::time::Instant::now()+Duration::from_secs(20);
        while accepted()<2 {
            assert!(std::time::Instant::now()<deadline,"a primeira tentativa (espera zero) não saiu");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // A recusa marca a próxima para daqui a uma hora; o pedido só antecipa a marcada, então repeti-lo é inofensivo.
        while accepted()<3 {
            assert!(std::time::Instant::now()<deadline,"a conversa aberta não antecipou a religação marcada");
            registry.request_reopen(name);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(accepted(),3,"uma tentativa só, sem outra aberta pelo pedido");
        let (generation,handle)=registry.entries.lock().await.get(&key).map(|entry|(entry.generation,entry.handle.clone())).expect("a sessão segue aberta");
        assert_eq!(generation,1,"religar não é reabrir");
        let snapshot=handle.snapshot().await.unwrap();
        assert!(snapshot["error"].is_null(),"religada sem erro: {snapshot}");
        registry.close(&key,1).await.unwrap();
        server.abort();
    }

    /// D2 vale para o Codex sem terminal também: abrir a conversa acorda a religação marcada do ator dele.
    #[tokio::test]
    async fn request_reopen_wakes_the_reconnect_of_a_headless_codex() {
        let registry=Arc::new(RuntimeRegistry::new("instance".into()));registry.bind_lifecycle();
        let (handle,wakes)=super::super::actor::RuntimeHandle::counting_wakes("CX",1);
        let binding=crate::interactions::InteractionBinding {key:"CX".into(),conversation:"thread".into(),generation:1};
        let dir=tempfile::tempdir().unwrap();
        registry.entries.lock().await.insert("CX".into(),Entry {generation:1,handle:EntryHandle::Headless(handle),lease_path:dir.path().join("CX.lock"),name:"cx-wake".into(),mods_life:0,provider:"codex".into(),account_key:None,relaunch:None,settings_owner:None,
            mode_source:crate::terminal_facts::ModeSource {binding,transcript:"t.jsonl".into(),confirmed:None},live:registry.live_sender("cx-wake"),runtime_target:None,cano_birth:None,auto_respawn:None,respawn_inflight:false});
        registry.request_reopen("cx-wake");
        tokio::time::timeout(Duration::from_secs(5),async {while wakes.load(std::sync::atomic::Ordering::SeqCst)==0 {tokio::time::sleep(Duration::from_millis(10)).await;}})
            .await.expect("a conversa aberta não acordou a religação do Codex");
    }

    /// Sessão sem terminal com o cano vivo da chave (`refuse` decide quais conexões ele recusa) e a subida do
    /// servidor sobre ela.
    #[cfg(target_os="linux")]
    #[allow(clippy::type_complexity)]
    async fn boot_over_live_cano(home:&std::path::Path,key:&str,name:&str,initialized:bool,refuse:fn(usize)->bool,configure:impl FnOnce(RuntimeRegistry)->RuntimeRegistry)
        -> (Reaped,Arc<std::sync::atomic::AtomicUsize>,Arc<std::sync::Mutex<Vec<String>>>,tokio::task::JoinHandle<()>,Arc<RuntimeRegistry>,crate::side::Hubs) {
        let (cano,escuta,accepts,_cut,lines,server)=serving_cano(home,key,refuse).await;
        let dir=home.join(".hangar/claude-headless");std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}.json")),json!({"name":name,"key":key,"cwd":home,"session_id":"a","headless":true,"initialized":initialized,
            "permission_mode":"manual","cano":{"pid":cano.0.id(),"escuta":escuta,"token":"fixture","versao":2}}).to_string()).unwrap();
        let processes=Arc::new(ParkProcesses {canos:std::sync::Mutex::new(vec![i64::from(cano.0.id())]),dir:home.into(),agent:Default::default()});
        let (registry,hubs)=park_registry(home,processes,configure);
        registry.clone().register_claude_headless().await;
        (cano,accepts,lines,server,registry,hubs)
    }

    /// Mensagem pelo caminho do app (`route_write`), sem esperar a confirmação que o cano falso não manda.
    #[cfg(target_os="linux")]
    async fn send_text(registry:&Arc<RuntimeRegistry>,name:&str,id:&str,text:&str) -> Result<RuntimeReply,RuntimeError> {
        let crate::session_write::Write::Rust(pass,target)=crate::session_write::route_write(registry,name,crate::session_write::WriteRoute::Input,Duration::from_secs(5)).await
            else {panic!("a escrita não chegou ao ator do Rust")};
        let _pass=pass;
        let command=RuntimeCommand {operation_id:id.into(),kind:OperationKind::Input,payload:json!({"text":text,"pre_transcript":false})};
        // A confirmação inclui fsync; o ensaio não mede a velocidade do disco do runner.
        tokio::time::timeout(Duration::from_secs(5),target.handle.command(command)).await.unwrap_or_else(|_|Err(failure("fixture_no_ack")))
    }

    /// Subida com o cano vivo da chave que recusa a primeira conexão: a sessão nasce com ator, saudável e sem
    /// aviso, religa na tentativa seguinte e entrega o que chega depois.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn boot_with_live_unreachable_cano_keeps_retrying() {
        let home=tempfile::tempdir().unwrap();
        let (key,name)=("d4".repeat(16),"cl-boot-retry");
        let (_cano,accepts,lines,server,registry,_hubs)=boot_over_live_cano(home.path(),&key,name,true,|n|n==1,|registry|registry).await;
        let handle=registry.handle(&key,1).await.expect("cano vivo na subida nunca fica sem ator");
        let snapshot=handle.snapshot().await.unwrap();
        assert!(snapshot["error"].is_null() && snapshot["view"]["alive"]!=false,"nasce saudável: {snapshot}");
        assert!(registry.runtime_lost(name).await.is_none(),"sem código de sessão perdida");
        let deadline=std::time::Instant::now()+Duration::from_secs(20);
        while accepts.load(std::sync::atomic::Ordering::SeqCst)<2 {
            assert!(std::time::Instant::now()<deadline,"a religação não tentou de novo");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let view=handle.view().await.unwrap();
        assert!(view["public_state"]["problema"].is_null(),"religar não mostra aviso: {view}");
        let _=send_text(&registry,name,"depois","oi-depois-da-subida").await;
        let delivered=||lines.lock().unwrap().iter().filter(|line|line.contains("oi-depois-da-subida")).count();
        while delivered()==0 {
            assert!(std::time::Instant::now()<deadline,"a sessão religada não entregou");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(delivered(),1,"entregue uma vez");
        assert_eq!(accepts.load(std::sync::atomic::Ordering::SeqCst),2,"uma religação só");
        registry.close(&key,1).await.unwrap();
        server.abort();
    }

    /// Escrita que chega na subida antes da primeira conexão ao cano vivo: espera na fila e sai quando ele atende.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn boot_write_before_the_first_connection_waits_and_is_delivered() {
        let home=tempfile::tempdir().unwrap();
        let (key,name)=("e5".repeat(16),"cl-boot-write");
        let hour=Duration::from_secs(3600);
        let (_cano,accepts,lines,server,registry,_hubs)=boot_over_live_cano(home.path(),&key,name,true,|n|n<=2,
            |registry|registry.with_reconnect_waits(vec![Duration::ZERO,hour],vec![Duration::ZERO,hour],hour)).await;
        let deadline=std::time::Instant::now()+Duration::from_secs(20);
        while accepts.load(std::sync::atomic::Ordering::SeqCst)<2 {
            assert!(std::time::Instant::now()<deadline,"a primeira tentativa do ator não saiu");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let delivered=||lines.lock().unwrap().iter().filter(|line|line.contains("oi-antes-de-conectar")).count();
        let reply=send_text(&registry,name,"antes","oi-antes-de-conectar").await.expect("a escrita entra no ator");
        assert_eq!(reply.disposition,Disposition::Deferred,"sem conexão, fica na fila: {reply:?}");
        while delivered()==0 {
            assert!(std::time::Instant::now()<deadline,"a mensagem da fila não saiu ao conectar");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(delivered(),1,"entregue uma vez");
        assert_eq!(accepts.load(std::sync::atomic::Ordering::SeqCst),3,"a mensagem antecipou a tentativa marcada");
        registry.close(&key,1).await.unwrap();
        server.abort();
    }

    /// Sessão que ainda não tinha inicializado e cujo cano não atendeu na subida: o `initialize` sai na
    /// primeira conexão, uma vez.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn boot_without_initialization_initializes_on_the_first_connection() {
        let home=tempfile::tempdir().unwrap();
        let (key,name)=("f6".repeat(16),"cl-boot-init");
        let (_cano,accepts,lines,server,registry,_hubs)=boot_over_live_cano(home.path(),&key,name,false,|n|n==1,|registry|registry).await;
        let initializes=||lines.lock().unwrap().iter().filter(|line|line.contains("initialize")).count();
        let deadline=std::time::Instant::now()+Duration::from_secs(20);
        while initializes()==0 {
            assert!(std::time::Instant::now()<deadline,"o initialize não saiu ao conectar (conexões: {})",accepts.load(std::sync::atomic::Ordering::SeqCst));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(initializes(),1,"uma vez");
        assert_eq!(accepts.load(std::sync::atomic::Ordering::SeqCst),2);
        registry.close(&key,1).await.unwrap();
        server.abort();
    }

    /// Ator sem conexão não leu o retrato (turno, perguntas): parado há qualquer tempo, mesmo além do
    /// `PARK_AFTER`, não é estacionado, senão o vigia mataria um turno vivo.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn boot_unconnected_actor_idle_past_park_after_is_not_parked() {
        let home=tempfile::tempdir().unwrap();
        let (key,name)=("a7".repeat(16),"cl-boot-park");
        let (cano,accepts,_lines,server,registry,_hubs)=boot_over_live_cano(home.path(),&key,name,true,|_|true,|registry|registry).await;
        assert!(registry.has_entry(Some(&key),name).await,"nasce com ator");
        // `ZERO` = qualquer tempo parado conta como acima do prazo.
        registry.park_idle_claude(Duration::ZERO).await;
        assert!(registry.has_entry(Some(&key),name).await,"sem conexão a sessão não é estacionada");
        assert!(process::probe_alive(cano.0.id()),"o cano segue vivo (conexões: {})",accepts.load(std::sync::atomic::Ordering::SeqCst));
        registry.close(&key,1).await.unwrap();
        server.abort();
    }

    /// Abertura sem adoção do cano que não atende (a reabertura que acabou de subir um cano novo): falha na
    /// hora e não deixa ator, para quem subiu o cano desfazer.
    #[cfg(target_os="linux")]
    #[tokio::test]
    async fn open_of_a_just_launched_cano_that_refuses_fails_at_once() {
        let home=tempfile::tempdir().unwrap();
        let (key,name)=("b8".repeat(16),"cl-open-fresh");
        let (cano,escuta,_accepts,_cut,_lines,server)=serving_cano(home.path(),&key,|_|true).await;
        let processes=Arc::new(ParkProcesses {canos:std::sync::Mutex::new(vec![i64::from(cano.0.id())]),dir:home.path().into(),agent:Default::default()});
        let (registry,_hubs)=park_registry(home.path(),processes,|registry|registry);
        let queue=home.path().join("queue");
        let meta=json!({"name":name,"key":key,"cwd":home.path(),"session_id":"a","headless":true,"initialized":true,"permission_mode":"manual",
            "cano":{"pid":cano.0.id(),"escuta":escuta,"token":"fixture","versao":2}});
        let target=RuntimeTarget {key:key.clone(),generation:1,name:name.into(),provider:"claude".into(),metadata:meta,
            binding:CanoBinding {pid:cano.0.id(),escuta,token:"fixture".into(),versao:2},lease_path:queue.join("lease"),state_path:queue.join("state.json"),
            projection_dir:queue.clone(),transcript:home.path().join("a.jsonl"),created:0.0};
        std::fs::create_dir_all(&queue).unwrap();
        let opened=tokio::time::timeout(Duration::from_secs(30),registry.open_headless_locked(target,None,false,false)).await.expect("a abertura não espera");
        assert!(opened.is_err(),"cano novo que não atende é falha da abertura: {opened:?}");
        assert!(!registry.has_entry(Some(&key),name).await,"sem ator para o cano recém-subido");
        server.abort();
    }

    #[test]
    fn an_unreadable_transfer_record_is_an_error_not_a_missing_dossier() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let base = home.join(".hangar/conversation-transfers");
        std::fs::create_dir_all(&base).unwrap();
        let id = "55555555-5555-4555-8555-555555555555";
        std::fs::write(base.join(format!("{id}.json")), b"{").unwrap();
        let queue_dir = home.join("queue");
        let error = inject_inline_into_queue_file(&queue_dir, home, "k", id, 0.0).unwrap_err();
        assert_eq!(error.code, "transfer_record_unreadable");
        // Registro ausente continua sendo "sem dossiê".
        assert!(!inject_inline_into_queue_file(&queue_dir, home, "k", "66666666-6666-4666-8666-666666666666", 0.0).unwrap());
    }

    /// Sessão Antigravity/Codex/Kimi já registrada no `RuntimeRegistry` não é Claude: `adopt_claude` e
    /// `claude_spec` devolvem `None`, deixando `session_spec_for_transfer` ler o spec do provedor real
    /// (necessário para a troca pelo seletor de modelos com `when_idle: true`).
    #[tokio::test]
    async fn session_spec_for_transfer_skips_claude_adoption_for_antigravity_entry() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let env = crate::accounts::environment::AccountEnvironment::from_map([("HOME".into(), home.to_string_lossy().into_owned())].into());
        let registry = Arc::new(RuntimeRegistry::new("instance".into()).with_codex_environment(env));
        let watcher = Arc::new(crate::runtime::codex_terminal::Watcher::new(crate::runtime::codex_terminal::WatchConfig {
            home: home.to_path_buf(),
            queue_dir: home.join(".claude/.hangar-queue"),
            mux: crate::list::mux::Mux::with_program("false", Duration::from_secs(1)),
            mux_program: "false".into(),
        }).with_scope_probe(Vec::new));
        registry.bind_watcher(watcher.clone());

        let agy_key = "691586c0a84e5556ef9791b00847adf5";
        let agy_spec = crate::session_open::SessionSpec {
            version: crate::session_open::SPEC_VERSION,
            key: agy_key.into(),
            name: "agy-session".into(),
            cwd: home.to_string_lossy().into_owned(),
            provider: crate::session_open::AgentProvider::Antigravity,
            surface: crate::session_open::Surface::Terminal,
            account: crate::session_open::Account::Antigravity { gemini_home: None },
            account_source: crate::session_open::AccountSource::Default,
            model: None, effort: None, service_tier: None,
            permission_mode: Some(crate::session_open::PermissionMode::BypassPermissions),
            subagent_model: None, customizations: None, jev: true, code_mode: false, read_only: false,
            worktree: None, creator: None, created_at: 1.0, conversation: None, name_auto: None,
            rename_suggestion: None, rename_weak_at: None, rename_dismissed: false,
            description: None, description_suggestion: None, description_auto_done: false,
            hooks_off: false, auto_continue_off: false, scheduled_task: None, bench_env: None, bench_isolation: None,
        };
        crate::session_open::record::write(home, &agy_spec).unwrap();

        let (agy_handle, _) = super::super::actor::RuntimeHandle::counting_wakes(agy_key, 1);
        let agy_binding = crate::interactions::InteractionBinding { key: agy_key.into(), conversation: "conv-1".into(), generation: 1 };
        registry.entries.lock().await.insert(agy_key.into(), Entry {
            generation: 1, handle: EntryHandle::Headless(agy_handle), lease_path: home.join("agy.lock"),
            name: "agy-session".into(), mods_life: 0, provider: "antigravity".into(),
            account_key: None, relaunch: None, settings_owner: None,
            mode_source: crate::terminal_facts::ModeSource { binding: agy_binding, transcript: home.join("t.jsonl"), confirmed: None },
            live: registry.live_sender("agy-session"), runtime_target: None, cano_birth: None, auto_respawn: None, respawn_inflight: false,
        });

        let claude_key = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let (claude_handle, _) = super::super::actor::RuntimeHandle::counting_wakes(claude_key, 1);
        let claude_binding = crate::interactions::InteractionBinding { key: claude_key.into(), conversation: "conv-2".into(), generation: 1 };
        registry.entries.lock().await.insert(claude_key.into(), Entry {
            generation: 1, handle: EntryHandle::Headless(claude_handle), lease_path: home.join("cl.lock"),
            name: "claude-session".into(), mods_life: 0, provider: "claude".into(),
            account_key: None, relaunch: None, settings_owner: None,
            mode_source: crate::terminal_facts::ModeSource { binding: claude_binding, transcript: home.join("c.jsonl"), confirmed: None },
            live: registry.live_sender("claude-session"), runtime_target: None, cano_birth: None, auto_respawn: None, respawn_inflight: false,
        });

        // Sidecar Claude residual (ex.: transferência cujo cleanup falhou) não pode sobrepor entrada viva não-Claude.
        let residual_dir = home.join(".hangar/claude-headless");
        std::fs::create_dir_all(&residual_dir).unwrap();
        std::fs::write(
            residual_dir.join("agy-session.json"),
            json!({"name": "agy-session", "key": "old-key", "cwd": home, "session_id": "old-sid", "headless": true}).to_string(),
        ).unwrap();

        let make_claim = || crate::runtime::claude_terminal::PluginClaim { key: "old-key".into(), conversation: "old-sid".into() };
        assert!(watcher.adopt_claude(&registry, "agy-session").await.is_none(), "entrada Antigravity não deve ser tratada como Claude");
        assert_eq!(registry.adopt_claude_by_plugin("agy-session", make_claim()).await.unwrap(), false, "plugin /pull atrasado não adota entrada não-Claude");
        assert!(registry.claude_spec("agy-session").await.is_none(), "claude_spec deve devolver None para entrada não-Claude mesmo com sidecar residual");
        let resolved = registry.session_spec_for_transfer("agy-session").await
            .expect("session_spec_for_transfer deve encontrar o spec Antigravity")
            .expect("leitura do spec Antigravity deve ter sucesso");
        assert_eq!(resolved.provider, crate::session_open::AgentProvider::Antigravity);
        assert_eq!(resolved.key, agy_key);
        assert!(matches!(watcher.adopt_claude(&registry, "claude-session").await, Some(Ok(()))), "entrada Claude continua sendo reconhecida");
        assert_eq!(registry.adopt_claude_by_plugin("claude-session", make_claim()).await.unwrap(), true, "entrada Claude continua reconhecida em adopt_claude_by_plugin");

        // Durante troca de provedor (entrada já publicada como Antigravity/Codex, registro ainda Claude), recusar leitura em vez de devolver spec obsoleto.
        let mut stale_spec = agy_spec;
        stale_spec.provider = crate::session_open::AgentProvider::Claude;
        crate::session_open::record::write(home, &stale_spec).unwrap();
        let mismatch = registry.session_spec_for_transfer("agy-session").await
            .expect("session_spec_for_transfer deve retornar erro quando o registro pertence a outro provedor")
            .expect_err("spec com provedor divergente deve ser recusado");
        assert_eq!(mismatch.code, "session_spec_provider_mismatch");
    }
}
