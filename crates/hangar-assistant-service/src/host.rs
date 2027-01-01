//! O que o Assistente usa do servidor que o hospeda.
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures_util::future::BoxFuture;
use hangar_api::assistant::FollowUpEvent;
use hangar_api::chat::ChatEvent;
use hangar_api::session::SessionRow;
use hangar_claude_p::Output;
use hangar_integrations::IntegrationConfig;
use hangar_peer_store::client::PeerClient;
use hangar_zap::{VoiceEngine, ZapClient, ZapManager};
use serde_json::Value;

use super::Assistant;
use super::engine::Classified;
use super::followup::FollowedTurn;
use super::zap::OwnerNotice;

pub type SharedHost = Arc<dyn Host>;
pub type WeakHost = Weak<dyn Host>;

/// O servidor visto pelo Assistente. Cada chamada lê o estado de agora: nada daqui guarda cópia dele.
pub trait Host: Send + Sync + 'static {
    fn assistant(&self) -> &Arc<Assistant>;
    fn hangar_dir(&self) -> &Path;
    /// A porta do `/mcp/assistant/` no loopback.
    fn port(&self) -> u16;
    /// O id desta máquina entre os peers; vazio sem ele.
    fn server_id(&self) -> String;
    /// O nome desta máquina, que desempata duas ligadas.
    fn machine_name(&self) -> String;
    /// Termina quando a subida do servidor acabou.
    fn ready(&self) -> BoxFuture<'_, ()>;
    fn peers(&self) -> &PeerClient;
    /// As integrações configuradas; `Err` com a frase do registro ilegível.
    fn integrations(&self) -> Result<Vec<IntegrationConfig>, String>;
    /// Os ids das contas Codex desta máquina; `Err` com o código. Lê o disco.
    fn codex_accounts(&self) -> Result<Vec<String>, &'static str>;

    /// As sessões desta máquina, relidas agora; `None` = a lista não respondeu.
    fn rows(&self) -> BoxFuture<'_, Option<Arc<Vec<SessionRow>>>>;
    fn find_row<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<SessionRow>>;
    /// Assina a lista sem contar como app aberto.
    fn row_feed(&self) -> Box<dyn RowFeed>;
    /// A sessão que `raw` nomeia, `nome` desta máquina ou `servidor::nome` com o id do peer; `Err` com a frase ao modelo.
    fn session_target(self: Arc<Self>, raw: String) -> BoxFuture<'static, Result<String, String>>;
    /// Quem pediu o último turno da sessão `row` desta máquina, parada em `event`; `None` = ela segue sozinha.
    fn local_turn(self: Arc<Self>, row: SessionRow, event: FollowUpEvent, opened: bool) -> BoxFuture<'static, Option<FollowedTurn>>;
    /// O mesmo pelo fim da conversa lido noutra máquina; `whole` = os eventos vêm desde o começo.
    fn remote_turn(&self, events: Vec<ChatEvent>, whole: bool, opened: bool) -> FollowedTurn;
    /// O último turno de `events` terminou numa resposta final.
    fn answered(&self, events: &[ChatEvent]) -> bool;

    /// Os anexos do dono do cofre, prontos para o pedido. Lê o disco.
    fn attachments(&self, names: &[String]) -> Attachments;
    /// O desfecho do `claude -p` da rodada.
    fn claude_outcome(&self, out: &Output) -> Classified;
    /// O jeito de falar com o dono que ele escolheu, pronto para o pedido; `None` no padrão.
    fn personality(&self) -> BoxFuture<'_, Option<String>>;
    /// O código do erro do `assistant_media` diz que a mídia ficou sem ler.
    fn media_unread(&self, code: &str) -> bool;

    /// O push do Assistente ao dono; `Err` com o código quando não há configuração dele.
    fn push(self: Arc<Self>, message_id: &str, text: &str) -> Result<(), &'static str>;
    /// O push do Assistente ao dono está segurado: horário de silêncio, ou os avisos dele desligados.
    fn owner_quiet(self: Arc<Self>) -> BoxFuture<'static, bool>;
    /// Só o horário de silêncio.
    fn quiet_hours(self: Arc<Self>) -> BoxFuture<'static, bool>;
    fn zap_manager(self: Arc<Self>) -> Arc<ZapManager>;
    /// O Assistente roda nesta máquina (`hangar_assistant::assistant_here`).
    fn assistant_here(self: Arc<Self>) -> BoxFuture<'static, bool>;
    /// Se dá para ler o WhatsApp pessoal desta máquina agora.
    fn personal_whatsapp(self: Arc<Self>) -> BoxFuture<'static, PersonalWhatsapp>;
    /// As mensagens mais novas de `chat` no WhatsApp pessoal desde `since` e, com `before`, antes dessa mensagem, como
    /// `GET /v1/messages`; `Err` com o código.
    fn personal_messages(self: Arc<Self>, chat: String, since: String, before: Option<String>) -> BoxFuture<'static, Result<Value, String>>;
    /// O motor de voz das ligações do zap de `client`; fraco no servidor.
    fn call_voice(self: Arc<Self>, client: ZapClient, notice: Arc<dyn OwnerNotice>) -> Arc<dyn VoiceEngine>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PersonalWhatsapp {
    /// Sem número pareado aqui.
    Absent,
    /// Pareado e fora do ar, com o motivo.
    Down(String),
    On,
}

/// A assinatura da lista de sessões; soltar encerra.
pub trait RowFeed: Send + Sync {
    /// Linhas da última produção boa e completa; `None` antes dela ou com a lista em erro.
    fn rows(&self) -> Option<Arc<Vec<SessionRow>>>;
    /// Espera até `timeout` pela primeira produção boa.
    fn wait_rows(&self, timeout: Duration) -> BoxFuture<'_, ()>;
}

/// Os anexos que a rodada leva: as imagens, os nomes delas e o que ficou de fora, com o motivo.
#[derive(Default)]
pub struct Attachments {
    pub blocks: Vec<Value>,
    pub images: Vec<String>,
    pub unopened: Vec<String>,
}

impl Attachments {
    /// O motivo do anexo que não abriu, inclusive com o cofre ilegível.
    pub const UNOPENED: &'static str = "o arquivo não abriu";

    /// Nenhum de `names` abriu.
    #[must_use]
    pub fn unopened(names: &[String]) -> Self {
        Self { unopened: names.iter().map(|name| format!("{name}: {}", Self::UNOPENED)).collect(), ..Self::default() }
    }
}
