//! O que a memória, o Sonho e as chaves de API pedem ao servidor ([`Host`]) e o estado dos três ([`MemoryState`]).
use std::any::Any;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;
use futures_util::future::BoxFuture;
use hangar_api::chat::ChatEvent;
use hangar_api::session::SessionRow;
use hangar_connect::{devices, supervisor::Supervisor};
use hangar_core::account_env::AccountEnvironment;
use hangar_core::diag::DiagClient;
use hangar_core::edge::Edge;
use hangar_peer_store::client::PeerClient;
use hangar_transcript::InternalInfo;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::memory;

#[cfg(test)]
pub(crate) mod testing;

/// A sessão que um agente provou ser pelos cabeçalhos.
pub struct AgentSession {
    pub name: String,
    /// Pela chave da sessão, não pelo pane.
    pub by_key: bool,
}

/// A transferência entre provedores que envolve uma sessão.
pub struct Transfer {
    pub id: String,
    pub phase: String,
}

/// O que a memória confere no registro de abertura de uma sessão.
pub struct SessionRecord {
    pub key: String,
    pub provider: String,
    pub read_only: bool,
    pub created_at: f64,
}

/// Entrada do cofre desta máquina que se usa sem perguntar ao dono.
pub struct VaultEntry {
    pub id: String,
    pub updated_at: f64,
    pub password: Zeroizing<String>,
    /// Enquanto vive, o cofre não muda.
    pub lease: Box<dyn Any + Send + Sync>,
}

/// A API e os modelos da organização do ditado, que também anotam a memória.
#[derive(Clone, Default)]
pub struct WriterConfig {
    pub llm_base_url: String,
    pub llm_api_key: String,
    pub llm_model: String,
    pub llm_reasoning_effort: String,
    pub claude_model: String,
    pub codex_model: String,
}

/// Um pedido ao CLI de uma conta; `effort` vazio usa o padrão do modelo.
#[derive(Clone, Copy)]
pub struct WriterCall<'a> {
    pub model: &'a str,
    pub effort: Option<&'a str>,
    pub system_prompt: &'a str,
    pub input: &'a str,
    pub timeout: Duration,
}

/// A conta Claude ou Codex que responde pela CLI. Os erros são códigos do ditado.
pub trait Writer: Send + Sync {
    fn provider(&self) -> &str;
    /// O catálogo de modelos da conta.
    fn models(&self) -> BoxFuture<'_, Result<Vec<Value>, &'static str>>;
    /// O modelo que a organização do ditado usaria nesta conta.
    fn default_model<'a>(&'a self, config: &'a WriterConfig) -> BoxFuture<'a, Result<String, &'static str>>;
    fn run<'a>(&'a self, call: WriterCall<'a>) -> BoxFuture<'a, Result<String, &'static str>>;
}

/// O servidor visto daqui. Método sem `async` pode ler disco: chamar fora da thread assíncrona.
pub trait Host: Send + Sync + 'static {
    /// Termina quando a subida preparou o que o relógio do Sonho lê.
    fn ready(&self) -> BoxFuture<'_, ()>;
    /// Id desta máquina entre as do dono; vazio = sem id.
    fn server_id(&self) -> String;
    /// Registra um aviso que não vai à tela da conversa.
    fn report_hidden(&self, code: &str, detail: &str);

    /// As sessões descobertas; `None` quando a descoberta não respondeu.
    fn sessions(&self) -> BoxFuture<'_, Option<Arc<Vec<SessionRow>>>>;
    /// A sessão numa descoberta feita agora; `Err` quando ela não respondeu.
    fn fresh_session<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, ()>>;
    /// A chave estável da sessão, perguntada ao pane quando a linha não a tem.
    fn session_key<'a>(&'a self, row: &'a SessionRow) -> BoxFuture<'a, Option<String>>;
    /// O que o ator da sessão com terminal de Pi, omp, Kimi e afins diz dela; `None` = a linha não é de um deles.
    fn other_terminal<'a>(&'a self, row: &'a SessionRow) -> Option<BoxFuture<'a, Option<InternalInfo>>>;
    /// A vida da sessão relida agora.
    fn session_life<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<String>>;
    /// Um convidado está abrindo ou assumindo esta sessão.
    fn guest_opening(&self, name: &str) -> bool;
    /// A sessão de quem chama, só por chave ou pane.
    fn agent_session<'a>(&'a self, headers: &'a HeaderMap) -> BoxFuture<'a, Option<AgentSession>>;
    /// A sessão é da bancada; registro ilegível é erro.
    fn bench_session(&self, home: &Path, name: &str) -> std::io::Result<bool>;
    fn session_transfer(&self, home: &Path, row: &SessionRow) -> Result<Option<Transfer>, String>;
    fn session_record(&self, home: &Path, key: &str) -> std::io::Result<Option<SessionRecord>>;
    /// A conversa composta de uma sessão transferida; `None` sem transferência publicada.
    fn published_history(&self, home: &Path, name: &str, info: &InternalInfo) -> std::io::Result<Option<Vec<ChatEvent>>>;
    /// Os textos das tarefas agendadas; `None` antes de o motor delas abrir.
    fn scheduled_prompts(&self) -> Option<Vec<String>>;

    /// O índice de conversas da busca.
    fn search_index(&self) -> PathBuf;
    /// Os transcripts que o índice marcou como do próprio Hangar.
    fn internal_paths(&self) -> HashSet<String>;
    /// Como começa cada pedido interno do Hangar.
    fn internal_prefixes(&self) -> Vec<String>;

    /// Os ajustes gravados do servidor (`runtime-config.json`); arquivo ilegível é erro.
    fn runtime_config(&self) -> Result<Map<String, Value>, String>;
    /// Os mesmos ajustes, com o arquivo ilegível lido como vazio.
    fn runtime_config_or_empty(&self) -> Option<Map<String, Value>>;
    /// Grava ajustes a pedido do cadastro de chaves, mantendo os vínculos.
    fn apply_runtime_config(&self, changes: &Map<String, Value>, remove: &BTreeSet<String>) -> Result<(), String>;
    /// Entrada livre do cofre desta máquina; `None` sem cofre aqui, sem a entrada ou se ela pede confirmação.
    fn vault_entry<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<VaultEntry>>;

    /// O `claude` do PATH do servidor.
    fn claude_command(&self) -> Option<tokio::process::Command>;
    /// A CLI de `claude` ou `codex` está nesta máquina.
    fn has_cli(&self, provider: &str) -> bool;
    /// As pastas das contas de `claude` ou `codex` que as telas mostram.
    fn account_homes(&self, provider: &str) -> Vec<PathBuf>;
    /// A cota das contas; `cached` não consulta a rede. `None` quando não se lê.
    fn quotas(&self, cached: bool) -> BoxFuture<'_, Option<Value>>;
    /// O último catálogo de modelos que o CLI do Claude devolveu.
    fn claude_models(&self) -> Vec<Value>;
    /// Vaga das chamadas de fundo ao modelo, dividida com as sugestões de nome.
    fn background_slot(&self) -> Option<tokio::sync::SemaphorePermit<'static>>;
    fn writer_config(&self) -> BoxFuture<'_, Result<WriterConfig, ()>>;
    fn account_writer(&self, provider: &str, home: &Path) -> Result<Box<dyn Writer>, &'static str>;
    /// Quem responde pela conta (ou motor) da própria sessão.
    fn session_writer(&self, row: &SessionRow) -> Result<Box<dyn Writer>, &'static str>;
    /// Pede à API da organização do ditado, nas vagas dela.
    fn external_prompt<'a>(&'a self, config: &'a WriterConfig, system_prompt: &'a str, input: &'a str, timeout: Duration)
        -> BoxFuture<'a, Result<String, &'static str>>;
}

/// O que a memória guarda enquanto o servidor vive. Uma cópia divide os mesmos dados.
#[derive(Clone, Default)]
pub struct Services {
    pub recall: Arc<memory::recall::Service>,
    pub memory_sync: Arc<memory::replication::Service>,
    pub team_locks: Arc<memory::team::RegistryLocks>,
    pub team_transport: Arc<memory::team::transport::Service>,
    pub embeddings: Arc<memory::embedding::Service>,
}

/// O estado do recurso. O servidor o monta a cada uso, a partir do estado dele já pronto: não fica cópia velha.
pub struct MemoryState {
    /// `~/.hangar`.
    pub hangar_dir: PathBuf,
    pub env: AccountEnvironment,
    /// A pasta pessoal da lista de sessões; `None` sem as pastas dela, e nenhuma sessão é da memória.
    pub list_home: Option<PathBuf>,
    pub edge: Edge,
    pub diag: DiagClient,
    pub peers: Arc<PeerClient>,
    pub connect_devices: Arc<devices::Store>,
    pub connect_supervisor: Arc<Supervisor>,
    /// O Connect que publica a porta de convidado; `None` sem convites.
    pub guest_connect: Option<Arc<Supervisor>>,
    pub host: Arc<dyn Host>,
    pub recall: Arc<memory::recall::Service>,
    pub memory_sync: Arc<memory::replication::Service>,
    pub team_locks: Arc<memory::team::RegistryLocks>,
    pub team_transport: Arc<memory::team::transport::Service>,
    pub embeddings: Arc<memory::embedding::Service>,
}

impl MemoryState {
    /// A troca de id com o servidor de pé vale na hora.
    pub(crate) fn current_server_id(&self) -> String {
        self.host.server_id()
    }
}

/// Relógio monotônico das esperas daqui: não anda com a hora de parede.
pub(crate) fn uptime() -> Duration {
    static ANCHOR: LazyLock<Instant> = LazyLock::new(Instant::now);
    Instant::now().saturating_duration_since(*ANCHOR)
}
