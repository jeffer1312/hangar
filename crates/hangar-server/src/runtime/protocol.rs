use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

pub use hangar_core::{
    clock::ClockSample,
    net::MAX_FRAME,
    runtime_reply::{Disposition, RuntimeError, RuntimeReply},
};
pub use hangar_claude_engine::protocol::{
    CanoSnapshot, DiagEvent, Effect, EngineInput, FORMAT_REFRESH_S, FormatGate, OperationKind,
    RequestId, ReservedAsyncAnswer, RuntimeCommand, UsageLimit, WriteOutcome,
};

pub const MAX_ENVELOPE: usize = 2 * MAX_FRAME + 1024;

/// Identidade estável do trabalho em andamento; prévias e alterações da fila não a modificam.
pub fn turn_marker(view: &Value) -> Option<Value> {
    if view["terminal"] == true {
        return view["working_revision"].as_u64().filter(|revision| *revision > 0)
            .map(|revision| serde_json::json!({"working_revision": revision}));
    }
    if view["in_progress"] != true { return None; }
    for key in ["turn_id", "turn_started"] {
        let value = &view[key];
        if value.is_number() || value.as_str().is_some_and(|s| !s.is_empty()) {
            return Some(serde_json::json!({(key): value}));
        }
    }
    None
}

/// Texto completo do último bloco que acabou; `count` é único no processo (0: nenhum bloco) e diz ao feed
/// que há um novo, também quando o ator da conversa reabre. Dois fins na
/// mesma rodada do feed: só o último sai ao vivo, e o outro vem da conversa gravada.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EndedBlock { pub count: u64, pub text: std::sync::Arc<str> }

impl EndedBlock {
    pub fn new(text: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self { count: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed), text: text.into() }
    }
}

/// Último valor da sessão sem terminal para o hub dela (`RuntimeRegistry::live`): a prévia sai
/// só por aqui, fora do `events`, e o feed do hub a publica coalescida.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveState {
    pub binding: Option<hangar_interactions::InteractionBinding>,
    pub public_state: Value,
    pub preview: String,
    /// Sem valor conserva os sinalizadores dos atores anteriores; o texto permanece em `preview`.
    pub preview_flags: Option<(bool, bool, bool)>,
    pub thinking: String,
    /// Último bloco terminado da prévia e do pensamento. O canal só guarda o valor mais novo: sem isto o vazio do fim
    /// sobrescreve o texto completo antes de o feed o ler.
    pub preview_ended: EndedBlock,
    pub thinking_ended: EndedBlock,
    pub tool: String,
    /// Codex: objeto JSON `{item: rabo da saída}` dos comandos rodando.
    pub output: String,
    /// Erro durável do ator: (código, frase).
    pub error: Option<(String, String)>,
    /// Modelo, uso de contexto e custo que a linha da lista mostra (`current_model`, `token_usage` e `cost` da vista do ator).
    pub usage: Value,
    /// `{id: {"state"}}` de cada subagente da vista do ator, com o estado cru (`list::subagents_count::actor_states`): só o
    /// que a contagem da lista precisa.
    pub subagent_states: Value,
}

pub type LiveSender = tokio::sync::watch::Sender<Option<std::sync::Arc<LiveState>>>;
pub type LiveReceiver = tokio::sync::watch::Receiver<Option<std::sync::Arc<LiveState>>>;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeEvent {
    pub key: String,
    pub generation: u64,
    pub revision: u64,
    pub channel: String,
    pub data: Value,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanoBinding {
    pub pid: u32,
    pub escuta: String,
    pub token: String,
    pub versao: u32,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeTarget {
    pub key: String,
    pub generation: u64,
    pub name: String,
    pub provider: String,
    pub metadata: Value,
    pub binding: CanoBinding,
    pub lease_path: PathBuf,
    pub state_path: PathBuf,
    pub projection_dir: PathBuf,
    pub transcript: PathBuf,
    pub created: f64,
}

/// O ator recebeu o comando e saiu sem responder: o efeito pode ter acontecido. Ator que já tinha
/// saído antes do envio continua `runtime_closed`.
pub const REPLY_LOST: &str = "runtime_reply_lost";
