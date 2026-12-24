//! O que a busca e o Arquivo pedem ao servidor: os registros que só ele sabe ler, quem fez o pedido,
//! a lista de sessões e o `claude -p`.
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::Request;
use axum::http::Method;
use axum::response::Response;
use hangar_api::chat::ChatEvent;
use hangar_archive_resume::ArchiveRecords;
use hangar_core::account_env::AccountEnvironment;
use hangar_core::diag::DiagClient;
use serde_json::Value;

use super::Index;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Os registros das conversas transferidas e as contas pelas credenciais, lidos do disco na hora.
pub trait Records: ArchiveRecords + Send + Sync {
    /// A fase da transferência que tem a thread Codex como destino; `None` = nunca foi transferida.
    fn thread_phase(&self, home: &Path, codex_home: &Path, thread: &str) -> Result<Option<String>, String>;
    fn native_record(&self, home: &Path, provider: &str, thread: &str) -> io::Result<Option<Value>>;
    fn archive_record(&self, home: &Path, codex_home: &Path, thread: &str) -> io::Result<Option<Value>>;
    fn load_record(&self, home: &Path, id: &str) -> io::Result<Option<Value>>;
    /// O arquivo ainda começa pelo trecho que a transferência importou.
    fn verify_boundary(&self, record: &Value, path: &Path, owner_home: &Path) -> io::Result<()>;
    /// O histórico inteiro: a origem congelada e os turnos depois da fronteira.
    fn archived_history(&self, record: &Value, path: &Path, owner_home: &Path) -> io::Result<Vec<ChatEvent>>;
    fn archived_claude_tail(&self, record: &Value, path: &Path, home: &Path, limit: usize) -> io::Result<Vec<ChatEvent>>;
    fn historical_image(&self, record: &Value, event_id: &str, index: i64) -> io::Result<Option<(Vec<u8>, String)>>;
    /// A conta da credencial que o Pi e o omp usam no provedor de modelo `provider`.
    fn pi_account(&self, env: &AccountEnvironment, provider: &str) -> Option<String>;
    fn kimi_account(&self, env: &AccountEnvironment) -> Option<String>;
    /// O observador do índice viu estes transcripts crescerem.
    fn transcripts_changed(&self, paths: &[PathBuf]);
}

/// Onde moram as conversas dos outros agentes e quem lê os registros delas.
#[derive(Clone)]
pub struct Agents {
    pub env: AccountEnvironment,
    pub records: Arc<dyn Records>,
}

/// A máquina como o Arquivo a lê num pedido.
#[derive(Clone)]
pub struct Machine {
    pub agents: Agents,
    pub hangar_dir: PathBuf,
    pub index: Index,
}

impl Machine {
    pub(crate) fn env(&self) -> &AccountEnvironment { &self.agents.env }
    pub(crate) fn records(&self) -> &dyn Records { &*self.agents.records }
}

/// O convidado com login que fez o pedido.
pub trait Guest: Send + Sync {
    /// A pasta dele, como foi cadastrada.
    fn root(&self) -> &Path;
    /// Ele vê a sessão com este nome.
    fn sees(&self, session: &str) -> bool;
    /// A conversa recebeu nota da memória do dono: fica fora do alcance dele.
    fn private_conversation(&self, sid: &str) -> bool;
}

/// O pedido admitido; `guest` ausente = o dono.
pub struct Admitted {
    pub req: Request,
    pub guest: Option<Arc<dyn Guest>>,
}

/// Uma sessão da lista que tem transcript.
pub struct LiveSession {
    pub jsonl: String,
    pub name: String,
}

pub trait Host: Send + Sync + 'static {
    /// Montada a cada pedido: o índice e o ambiente podem ter sido trocados desde o anterior.
    fn machine(&self) -> Machine;
    fn diag(&self) -> DiagClient;
    /// Deixa passar o dono e o convidado com login no método dado; `Err` traz a resposta dos demais.
    fn admit(&self, peer: SocketAddr, req: Request, method: Method) -> BoxFuture<'_, Result<Admitted, Response>>;
    /// `Err` = o código de por que a lista não respondeu.
    fn live_sessions(&self) -> BoxFuture<'_, Result<Vec<LiveSession>, &'static str>>;
    /// A chave mestra das automações; `Err` = o código de configuração inválida.
    fn automations(&self) -> Result<bool, &'static str>;
    /// Uma pergunta ao `claude -p` do servidor: a resposta, ou a frase da falha.
    fn ask<'a>(&'a self, prompt: &'a str) -> BoxFuture<'a, Result<String, String>>;
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use hangar_account_catalog::{AccountCatalog, Provider};
    use hangar_archive_resume::CodexAccounts;
    use hangar_session_open_policy::{OpenError, SessionSpec};

    use super::*;

    /// Máquina sem conversa transferida; a credencial do Pi, do omp e do Kimi é a da conta `kimi:apikey`.
    #[derive(Default)]
    pub(crate) struct FakeRecords {
        /// A thread cujo registro de transferência não pôde ser lido.
        pub(crate) broken_thread: Mutex<Option<&'static str>>,
    }

    impl ArchiveRecords for FakeRecords {
        fn codex_accounts(&self, env: &BTreeMap<String, String>, _: Option<&str>) -> Result<CodexAccounts, OpenError> {
            let env = AccountEnvironment::from_map(env.clone());
            let all = AccountCatalog::new(&env).snapshot(Provider::Codex).map_err(|e| OpenError::new(e.status, e.code, e.message))?;
            Ok(CodexAccounts { candidates: all.clone(), all })
        }
        fn archived_claude(&self, _: &Path, _: &str) -> Option<SessionSpec> { None }
    }

    impl Records for FakeRecords {
        fn thread_phase(&self, _: &Path, _: &Path, thread: &str) -> Result<Option<String>, String> {
            if *self.broken_thread.lock().unwrap() == Some(thread) { return Err("transfer_index_json".into()); }
            Ok(None)
        }
        fn native_record(&self, _: &Path, _: &str, _: &str) -> io::Result<Option<Value>> { Ok(None) }
        fn archive_record(&self, _: &Path, _: &Path, _: &str) -> io::Result<Option<Value>> { Ok(None) }
        fn load_record(&self, _: &Path, _: &str) -> io::Result<Option<Value>> { Ok(None) }
        fn verify_boundary(&self, _: &Value, _: &Path, _: &Path) -> io::Result<()> { Ok(()) }
        fn archived_history(&self, _: &Value, _: &Path, _: &Path) -> io::Result<Vec<ChatEvent>> { Ok(Vec::new()) }
        fn archived_claude_tail(&self, _: &Value, _: &Path, _: &Path, _: usize) -> io::Result<Vec<ChatEvent>> { Ok(Vec::new()) }
        fn historical_image(&self, _: &Value, _: &str, _: i64) -> io::Result<Option<(Vec<u8>, String)>> { Ok(None) }
        fn pi_account(&self, _: &AccountEnvironment, provider: &str) -> Option<String> {
            matches!(provider, "openai-codex" | "opencode-go").then(|| "kimi:apikey".into())
        }
        fn kimi_account(&self, _: &AccountEnvironment) -> Option<String> { Some("kimi:apikey".into()) }
        fn transcripts_changed(&self, _: &[PathBuf]) {}
    }
}
