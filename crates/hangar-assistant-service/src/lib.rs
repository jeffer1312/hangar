//! O Assistente de uma máquina: o banco (`hangar-assistant`), as rodadas em curso, o liga-sozinho, as sessões
//! acompanhadas, o WhatsApp do agente e o despachante. O que é do servidor (motores, lista, push, MCP) entra pelo `Host`.
#![forbid(unsafe_code)]

pub mod enable;
pub mod engine;
pub mod followup;
pub mod host;
pub mod personal;
pub mod round;
pub mod steps;
pub mod zap;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use chrono::{DateTime, Utc};
use hangar_api::assistant::{AgentMessage, RoundCall, RoundTrigger};
use hangar_assistant::personal::ChatRead;
use hangar_assistant::{DispatchHandle, Error, HostFuture, Store, store_path};
use hangar_core::phone::same_jid;
use serde_json::Value;
use subtle::ConstantTimeEq;
use tokio::sync::watch;

pub use host::{Host, SharedHost, WeakHost};
pub use round::spawn;

/// Roda o acesso ao banco (SQLite, disco) fora do executor; a tarefa que cai vira `assistant_unavailable`.
pub async fn blocking<T: Send + 'static>(run: impl FnOnce() -> Result<T, Error> + Send + 'static) -> Result<T, Error> {
    tokio::task::spawn_blocking(run).await.map_err(|_| Error::unavailable())?
}

/// O banco do Assistente desta máquina (aberto no primeiro uso) dentro de `blocking`.
pub async fn with_store<T: Send + 'static>(
    st: &SharedHost,
    run: impl FnOnce(&Arc<Store>) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let st = st.clone();
    blocking(move || run(&st.assistant().store(st.hangar_dir())?)).await
}

/// Recusa da gravação que chegou depois do fim da rodada.
pub const ROUND_CLOSED: &str = "assistant_round_closed: a rodada terminou";

/// A rodada em curso, como o MCP a vê.
#[derive(Clone, Debug)]
pub struct ActiveRound {
    pub id: String,
    pub trigger: RoundTrigger,
    /// Dividido por todos os pedidos da rodada: o token de cada um cai no mesmo `Grant`.
    guards: Arc<RoundGuards>,
}

/// O que a rodada acumula entre as chamadas do MCP para decidir se age direto ou propõe cartão.
#[derive(Debug, Default)]
struct RoundGuards {
    third_party_read: AtomicBool,
    /// O motor da tentativa lê terceiros sem o servidor ver: nem a ordem citada do dono age direto.
    cards_only: AtomicBool,
    /// Quantos fatos duráveis em Conhecimento esta rodada já gravou sem ordem explícita do dono.
    auto_memory_saves: AtomicU8,
    /// A rodada leu dado do dono (e-mail, Memória, diário, sessões): a resposta do WhatsApp a quem não é o dono vira
    /// cartão. Separado do `third_party_read`, que toda rodada com lote do WhatsApp já liga.
    owner_data_read: AtomicBool,
    /// O lote do WhatsApp do agente que a rodada atende (`RoundOrigin::Whatsapp`).
    whatsapp: Mutex<Vec<AgentMessage>>,
    /// A sessão que a rodada acompanha (`RoundOrigin::SessionFollowUp`).
    followed: OnceLock<followup::Followed>,
    /// As conversas vigiadas do WhatsApp pessoal que a rodada atende, e só elas (`RoundOrigin::PersonalWhatsapp`).
    personal: OnceLock<Vec<String>>,
    /// O recado direto da rodada de acompanhamento já saiu ou está saindo.
    resumed: AtomicBool,
    /// A última resposta de cada sessão quando a rodada a leu: a resposta pronta (`PendingAsk`) só vale para a que ela leu.
    read_replies: Mutex<HashMap<String, String>>,
}

impl ActiveRound {
    /// A rodada leu texto de terceiros (integração, WhatsApp, conversa de outra sessão, arquivo).
    pub fn mark_third_party_read(&self) {
        self.guards.third_party_read.store(true, Ordering::SeqCst);
    }

    /// O que a rodada pedir dali em diante pode ter vindo de terceiros.
    pub fn read_third_party(&self) -> bool {
        // A conversa da sessão acompanhada é texto de terceiros desde o começo da rodada.
        self.followed().is_some() || self.read_outside()
    }

    /// A sessão que a rodada acompanha.
    pub fn followed(&self) -> Option<&followup::Followed> {
        self.guards.followed.get()
    }

    /// A rodada nasceu de mensagem de um contato vigiado do WhatsApp pessoal.
    pub fn serves_personal(&self) -> bool {
        self.guards.personal.get().is_some()
    }

    /// A rodada nasceu de outra conversa do WhatsApp pessoal: o que se leu numa não vira resposta noutra.
    pub fn serves_other_chat(&self, chat: &str) -> bool {
        self.guards.personal.get().is_some_and(|chats| !chats.iter().any(|served| same_jid(served, chat)))
    }

    /// A ordem é do dono: ele escreveu no app, ou sozinho pelo número de agente.
    pub fn owner_asked(&self) -> bool {
        self.trigger == RoundTrigger::Owner || (self.has_whatsapp() && !self.serves_third_party())
    }

    /// Leu texto de terceiros além da sessão que acompanha: o recado a ela vira cartão.
    pub fn read_outside(&self) -> bool {
        self.guards.third_party_read.load(Ordering::SeqCst)
    }

    pub fn note_reply(&self, session: String, reply: String) {
        lock(&self.guards.read_replies).insert(session, reply);
    }

    pub fn reply_read(&self, session: &str) -> Option<String> {
        lock(&self.guards.read_replies).get(session).cloned()
    }

    /// Reserva o único recado direto da rodada; `false` se ela já o tentou.
    pub fn reserve_resume(&self) -> bool {
        !self.guards.resumed.swap(true, Ordering::SeqCst)
    }

    /// A rodada trouxe dado do dono para o contexto (`hangar_assistant::zap::reads_owner_data`, ou uma ação direta).
    pub fn mark_owner_data_read(&self) {
        self.guards.owner_data_read.store(true, Ordering::SeqCst);
    }

    pub fn read_owner_data(&self) -> bool {
        self.guards.owner_data_read.load(Ordering::SeqCst)
    }

    /// A mensagem `seq` do lote do WhatsApp desta rodada.
    pub fn whatsapp_message(&self, seq: i64) -> Option<AgentMessage> {
        lock(&self.guards.whatsapp).iter().find(|message| message.seq == seq).cloned()
    }

    /// A rodada atende mensagens do WhatsApp do agente: o cartão dela também pede a decisão ao dono por lá.
    pub fn has_whatsapp(&self) -> bool {
        !lock(&self.guards.whatsapp).is_empty()
    }

    /// O lote do WhatsApp desta rodada tem mensagem de quem não é o dono, ou de grupo.
    pub fn serves_third_party(&self) -> bool {
        lock(&self.guards.whatsapp).iter().any(hangar_assistant::zap::from_third_party)
    }

    /// Toda ação vira cartão, com ou sem ordem citada.
    pub fn cards_only(&self) -> bool {
        self.guards.cards_only.load(Ordering::SeqCst)
    }

    /// Reserva uma vaga do limite de gravações autônomas em Conhecimento desta rodada (CAS sem lock).
    pub fn try_reserve_auto_memory_save(&self, limit: u8) -> bool {
        let mut current = self.guards.auto_memory_saves.load(Ordering::SeqCst);
        while current < limit {
            match self.guards.auto_memory_saves.compare_exchange(
                current,
                current + 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
        false
    }

    /// Devolve a vaga reservada quando a gravação falha ou resulta em nota idêntica já salva.
    pub fn release_auto_memory_save(&self) {
        let mut current = self.guards.auto_memory_saves.load(Ordering::SeqCst);
        while current > 0 {
            match self.guards.auto_memory_saves.compare_exchange(
                current,
                current - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return,
                Err(actual) => current = actual,
            }
        }
    }
}

/// O que a rodada gravou pelo MCP: o fim dela decide entre a linha `quiet` e o push.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoundWrites {
    /// Gravações aceitas: mensagens, cartões e notas.
    pub messages: usize,
    /// Id e texto da última mensagem gravada com `notify`: o push da rodada.
    pub notify: Option<(String, String)>,
    /// As leituras que falharam (`integration_call`, `assistant_media` como `whatsapp`): (integração, motivo curto), uma
    /// por integração, a última vale.
    pub read_failures: Vec<(String, String)>,
    /// A mídia que não foi lida: (fonte, arquivo, motivo). O arquivo do WhatsApp é o `media::file_key`; o do Slack, o
    /// `file_id`. A falha da fonte em `read_failures` fica enquanto sobrar uma dela.
    unread_media: Vec<(String, String, String)>,
    /// O arquivo que cada `path` pedido ao `assistant_media` resolveu (`media::file_key`): vira `RoundCall::file`.
    media_files: Vec<(String, String)>,
    /// As tools do Hangar que agiram direto (`Round::actions`).
    pub actions: Vec<RoundCall>,
    /// Gravou fora da conversa (nota, pendência nova ou reaberta, ação direta do Hangar): a rodada não vira "nada novo"
    /// mesmo sem mensagem dela.
    pub acted: bool,
    /// Deixou cartão para o dono.
    pub cards: bool,
    /// O que ela leu de cada conversa do WhatsApp pessoal.
    pub chats_read: Vec<ChatRead>,
    /// As pendências (pela chave) e as respostas (pelo JID) que ela levou ao dono: dizem de que conversas ele já sabe.
    pub told: Vec<String>,
    /// Se leu o WhatsApp pessoal: `false` sem ele no pedido ou com o serviço fora do ar em alguma leitura; `None` = nem
    /// listou as conversas.
    pub whatsapp_read: Option<bool>,
    /// O Desfazer da aparência que a rodada mudou e nenhuma mensagem dela levou ainda.
    pub look_undo: Option<String>,
}

impl RoundWrites {
    /// O arquivo que o `path` destes argumentos do `assistant_media` resolveu na rodada.
    pub fn media_file(&self, arguments: &Value) -> Option<String> {
        let path = arguments.get("path")?.as_str()?;
        self.media_files.iter().find(|(asked, _)| asked == path).map(|(_, file)| file.clone())
    }

    /// Uma por fonte: a última falha vale.
    fn failed(&mut self, source: &str, reason: &str) {
        self.read_failures.retain(|(id, _)| id != source);
        self.read_failures.push((source.to_owned(), reason.to_owned()));
    }
}

/// O Aprovar e o Descartar das rotas para a decisão que chega por fora delas (a resposta do dono no WhatsApp do
/// agente): o mesmo caminho, com as mesmas conferências.
pub trait CardDesk: Send + Sync {
    fn approve<'a>(&'a self, id: &'a str) -> HostFuture<'a, Result<Value, Error>>;
    /// O "Agora não": só esconde, sem resolver a pendência nem entrar no "não sugira".
    fn dismiss<'a>(&'a self, id: &'a str) -> HostFuture<'a, Result<Value, Error>>;
}

struct Grant {
    token: String,
    trigger: RoundTrigger,
    guards: Arc<RoundGuards>,
    /// `None` depois do `end_round`. Presa durante a gravação da rodada: o fim dela espera a que está em curso.
    writes: Arc<Mutex<Option<RoundWrites>>>,
}

pub struct Assistant {
    store: OnceLock<Arc<Store>>,
    rounds: Mutex<HashMap<String, Grant>>,
    changed: watch::Sender<u64>,
    pendings: Arc<watch::Sender<u64>>,
    /// Muda a cada `stop_round`; a rodada em curso para quando ele muda.
    stop: watch::Sender<u64>,
    dispatch: OnceLock<DispatchHandle>,
    /// Muda a cada sessão que passa a ser acompanhada: acorda o observador.
    followups: watch::Sender<u64>,
    /// O que a rodada em curso lê agora (`reading_source`); muda `reading_changed`.
    reading: Mutex<Option<String>>,
    reading_changed: watch::Sender<u64>,
    /// A ponte do WhatsApp do agente, que é do despachante: fraca, para o estado não a prender.
    zap: Mutex<Weak<zap::ZapBridge>>,
    /// O Aprovar e o Descartar das rotas, para a decisão que chega pelo WhatsApp seguir o mesmo caminho.
    cards: Mutex<Option<Arc<dyn CardDesk>>>,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            store: OnceLock::new(),
            rounds: Mutex::default(),
            changed: watch::Sender::new(0),
            pendings: Arc::new(watch::Sender::new(0)),
            stop: watch::Sender::new(0),
            dispatch: OnceLock::new(),
            followups: watch::Sender::new(0),
            reading: Mutex::default(),
            reading_changed: watch::Sender::new(0),
            zap: Mutex::new(Weak::new()),
            cards: Mutex::default(),
        }
    }
}

impl Assistant {
    /// Muda a cada gravação do `/mcp/assistant/` e a cada fim de rodada; o valor só conta as mudanças.
    pub fn changed(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// Avisa quem segue `changed`; as rotas que gravam no Assistente também chamam.
    pub fn mark_changed(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    pub(crate) fn followups_changed(&self) -> watch::Receiver<u64> {
        self.followups.subscribe()
    }

    pub fn mark_followups_changed(&self) {
        self.followups.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Muda a cada gravação só de pendência: a lista publica sem `messages_changed`.
    pub fn pendings_changed(&self) -> watch::Receiver<u64> {
        self.pendings.subscribe()
    }

    /// Uma pendência mudou sem mensagem nova (registro, fechar, adiar, dispensar).
    pub fn mark_pendings_changed(&self) {
        self.pendings.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// As contagens (`unseen_cards` / `open_cards`) mudaram sem mensagem nova (ex.: `POST /api/assistant/seen`).
    pub fn mark_counts_changed(&self) {
        self.pendings.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// O que a rodada em curso lê agora ("Slack", "suas sessões"); `None` fora dela ou antes da primeira leitura.
    pub fn reading(&self) -> Option<String> {
        lock(&self.reading).clone()
    }

    /// Muda a cada troca de `reading`: a lista publica sem `messages_changed`.
    pub fn reading_changed(&self) -> watch::Receiver<u64> {
        self.reading_changed.subscribe()
    }

    pub(crate) fn set_reading(&self, source: Option<String>) {
        let mut reading = lock(&self.reading);
        if *reading != source {
            *reading = source;
            self.reading_changed.send_modify(|n| *n = n.wrapping_add(1));
        }
    }

    /// Para a rodada em curso (desligar o Assistente): ela termina `failed`, sem push. A seguinte roda normal.
    pub fn stop_round(&self) {
        self.stop.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// O sinal de parada visto a partir de agora: `changed()` só acorda num `stop_round` posterior.
    pub(crate) fn stop_signal(&self) -> watch::Receiver<u64> {
        self.stop.subscribe()
    }

    /// Liga a ponte do WhatsApp do agente às ferramentas `zap_*` da rodada e ao aviso do fim dela.
    pub fn set_zap(&self, bridge: &Arc<zap::ZapBridge>) {
        *lock(&self.zap) = Arc::downgrade(bridge);
    }

    /// A ponte do WhatsApp do agente, enquanto o despachante existe.
    pub fn zap(&self) -> Option<Arc<zap::ZapBridge>> {
        lock(&self.zap).upgrade()
    }

    pub fn set_cards(&self, desk: Arc<dyn CardDesk>) {
        *lock(&self.cards) = Some(desk);
    }

    pub(crate) fn cards(&self) -> Option<Arc<dyn CardDesk>> {
        lock(&self.cards).clone()
    }

    /// O despachante desta máquina, depois da subida (`spawn`): `settings_changed` e `request`.
    pub fn dispatch(&self) -> Option<&DispatchHandle> {
        self.dispatch.get()
    }

    /// O despachante que o teste monta no lugar do da subida; `false` com um já ligado.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_dispatch(&self, handle: DispatchHandle) -> bool {
        self.dispatch.set(handle).is_ok()
    }

    /// O banco em `store_path(hangar_dir)`, aberto no primeiro uso; falha de abertura não fica guardada.
    /// Abre e lê o disco: no async, só dentro de `blocking`.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco não abre.
    pub fn store(&self, hangar_dir: &Path) -> Result<Arc<Store>, Error> {
        if let Some(store) = self.store.get() {
            return Ok(store.clone());
        }
        let opened = Arc::new(Store::open(&store_path(hangar_dir))?);
        let pendings = self.pendings.clone();
        opened.on_pendings_expired(move || pendings.send_modify(|n| *n = n.wrapping_add(1)));
        Ok(self.store.get_or_init(|| opened).clone())
    }

    /// Abre o MCP para a rodada e devolve o token dela: 32 bytes aleatórios em hex, que valem até o
    /// `end_round`.
    pub fn begin_round(&self, round_id: &str, trigger: RoundTrigger) -> String {
        let token = hangar_core::ids::random_hex(32);
        let writes = Arc::new(Mutex::new(Some(RoundWrites::default())));
        let guards = Arc::default();
        self.rounds().insert(round_id.to_owned(), Grant { token: token.clone(), trigger, guards, writes });
        token
    }

    /// O lote do WhatsApp do agente que a rodada atende: as ferramentas `zap_*` respondem só a ele.
    pub fn attach_whatsapp(&self, round_id: &str, messages: Vec<AgentMessage>) {
        if let Some(grant) = self.rounds().get(round_id) {
            *lock(&grant.guards.whatsapp) = messages;
        }
    }

    /// A rodada só atende contatos vigiados do WhatsApp pessoal: o texto deles já conta como lido.
    pub(crate) fn attach_personal(&self, round_id: &str, chats: Vec<String>) {
        if let Some(grant) = self.rounds().get(round_id) {
            let _ = grant.guards.personal.set(chats);
            grant.guards.third_party_read.store(true, Ordering::SeqCst);
        }
    }

    /// A sessão que a rodada acompanha: só o recado a ela sai direto.
    pub(crate) fn attach_followup(&self, round_id: &str, followed: followup::Followed) {
        if let Some(grant) = self.rounds().get(round_id) {
            let _ = grant.guards.followed.set(followed);
        }
    }

    /// A rodada lê texto de terceiros que o MCP não vê (a pesquisa do motor): o que ela pedir dali em diante vira cartão.
    pub fn mark_third_party_read(&self, round_id: &str) {
        if let Some(grant) = self.rounds().get(round_id) {
            grant.guards.third_party_read.store(true, Ordering::SeqCst);
        }
    }

    /// A rodada lê dado do dono que o MCP não vê (a pasta interna do motor): a resposta do WhatsApp a quem não é o dono vira
    /// cartão.
    pub fn mark_owner_data_read(&self, round_id: &str) {
        if let Some(grant) = self.rounds().get(round_id) {
            grant.guards.owner_data_read.store(true, Ordering::SeqCst);
        }
    }

    /// Liga ou desliga, para a tentativa em curso, a regra de que toda ação vira cartão.
    pub fn set_cards_only(&self, round_id: &str, on: bool) {
        if let Some(grant) = self.rounds().get(round_id) {
            grant.guards.cards_only.store(on, Ordering::SeqCst);
        }
    }

    /// Fecha o MCP da rodada: o token deixa de valer no pedido seguinte, e a gravação em curso termina antes.
    /// `None` = rodada desconhecida.
    pub fn end_round(&self, round_id: &str) -> Option<RoundWrites> {
        let slot = self.rounds().remove(round_id)?.writes;
        self.set_reading(None);
        lock(&slot).take()
    }

    /// O que a rodada aberta já gravou.
    pub fn writes(&self, round_id: &str) -> Option<RoundWrites> {
        let slot = self.slot(round_id)?;
        lock(&slot).clone()
    }

    pub fn round_for_token(&self, token: &[u8]) -> Option<ActiveRound> {
        if token.is_empty() {
            return None;
        }
        // Confere todas sem parar na primeira: o tempo da resposta não diz qual rodada casou.
        let mut found = None;
        for (id, grant) in self.rounds().iter() {
            if bool::from(grant.token.as_bytes().ct_eq(token)) {
                found = Some(ActiveRound { id: id.clone(), trigger: grant.trigger, guards: grant.guards.clone() });
            }
        }
        found
    }

    /// Grava pela rodada só enquanto ela está aberta. Fica presa só a desta rodada, não o registro de todas: o
    /// `end_round` espera a gravação em curso, e depois dele nada entra (Parar ou prazo no meio de uma chamada). Quem
    /// chama avisa as telas (`mark_changed` ou `mark_pendings_changed`): o registro que não mudou nada não avisa.
    ///
    /// # Errors
    ///
    /// `ROUND_CLOSED` com a rodada fechada, ou o erro da própria gravação.
    pub fn write<T>(&self, round_id: &str, write: impl FnOnce(&mut RoundWrites) -> Result<T, String>) -> Result<T, String> {
        let closed = || ROUND_CLOSED.to_owned();
        let slot = self.slot(round_id).ok_or_else(closed)?;
        let mut guard = lock(&slot);
        let writes = guard.as_mut().ok_or_else(closed)?;
        let out = write(writes)?;
        writes.messages += 1;
        Ok(out)
    }

    /// Uma tool do Hangar vai agir direto: conta como gravação antes, para a rodada que bate no limite depois dela não
    /// repetir a ação noutra conta.
    pub fn mark_acting(&self, round_id: &str) {
        let Some(slot) = self.slot(round_id) else { return };
        if let Some(writes) = lock(&slot).as_mut() {
            writes.messages += 1;
        }
    }

    /// A ação direta deu certo: entra no registro da rodada (`Round::actions`).
    pub fn record_action(&self, round_id: &str, call: RoundCall) {
        let Some(slot) = self.slot(round_id) else { return };
        if let Some(writes) = lock(&slot).as_mut() {
            writes.actions.push(call);
            writes.acted = true;
        }
        self.mark_changed();
    }

    /// Uma leitura da rodada falhou (`integration_call`, `assistant_media`): o fim dela diz o que não leu no lugar do
    /// "Nada novo.".
    pub fn read_failed(&self, round_id: &str, integration: &str, reason: &str) {
        let Some(slot) = self.slot(round_id) else { return };
        if let Some(writes) = lock(&slot).as_mut() {
            writes.failed(integration, reason);
        }
    }

    /// A rodada leu uma página de uma conversa do WhatsApp pessoal.
    pub fn chat_read(&self, round_id: &str, read: ChatRead) {
        let Some(slot) = self.slot(round_id) else { return };
        if let Some(writes) = lock(&slot).as_mut() {
            match writes.chats_read.iter_mut().find(|known| same_jid(&known.chat, &read.chat)) {
                Some(known) => known.join(read),
                None => writes.chats_read.push(read),
            }
        }
    }

    /// Até onde a rodada leu a conversa `chat` do WhatsApp pessoal; `None` = não a leu.
    pub fn chat_read_until(&self, round_id: &str, chat: &str) -> Option<DateTime<Utc>> {
        let slot = self.slot(round_id)?;
        let writes = lock(&slot);
        writes.as_ref()?.chats_read.iter().find(|read| same_jid(&read.chat, chat)).map(ChatRead::last)
    }

    /// A rodada listou as conversas do WhatsApp pessoal (`ok`), ou não pôde lê-lo.
    pub fn whatsapp_read(&self, round_id: &str, ok: bool) {
        let Some(slot) = self.slot(round_id) else { return };
        if let Some(writes) = lock(&slot).as_mut() {
            writes.whatsapp_read = Some(ok && writes.whatsapp_read != Some(false));
        }
    }

    /// O `path` pedido ao `assistant_media` resolveu `file`.
    pub fn media_asked(&self, round_id: &str, path: &str, file: &str) {
        let Some(slot) = self.slot(round_id) else { return };
        if let Some(writes) = lock(&slot).as_mut() {
            writes.media_files.retain(|(asked, _)| asked != path);
            writes.media_files.push((path.to_owned(), file.to_owned()));
        }
    }

    /// Uma mídia de `source` (o WhatsApp ou o id do Slack) não foi lida: o fim da rodada diz que a fonte ficou sem ler até
    /// `file` abrir.
    pub fn media_failed(&self, round_id: &str, source: &str, file: &str, reason: &str) {
        let Some(slot) = self.slot(round_id) else { return };
        if let Some(writes) = lock(&slot).as_mut() {
            writes.unread_media.retain(|(s, f, _)| !(s == source && f == file));
            writes.unread_media.push((source.to_owned(), file.to_owned(), reason.to_owned()));
            writes.failed(source, reason);
        }
    }

    /// A mídia `file` de `source` abriu: a falha dela sai do fim da rodada; a de outro arquivo fica, e a falha de outra
    /// leitura da mesma fonte (a busca do Slack que caiu) também.
    pub fn media_read(&self, round_id: &str, source: &str, file: &str) {
        let Some(slot) = self.slot(round_id) else { return };
        if let Some(writes) = lock(&slot).as_mut() {
            let Some(at) = writes.unread_media.iter().position(|(s, f, _)| s == source && f == file) else { return };
            let (_, _, cleared) = writes.unread_media.remove(at);
            if !writes.read_failures.iter().any(|(id, reason)| id == source && *reason == cleared) {
                return;
            }
            match writes.unread_media.iter().rev().find(|(s, _, _)| s == source).map(|(_, _, reason)| reason.clone()) {
                Some(reason) => writes.failed(source, &reason),
                None => writes.read_failures.retain(|(id, _)| id != source),
            }
        }
    }

    fn slot(&self, round_id: &str) -> Option<Arc<Mutex<Option<RoundWrites>>>> {
        self.rounds().get(round_id).map(|grant| grant.writes.clone())
    }

    fn rounds(&self) -> MutexGuard<'_, HashMap<String, Grant>> {
        lock(&self.rounds)
    }
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hangar_api::assistant::RoundTrigger;

    use super::{Assistant, ROUND_CLOSED};

    /// A gravação não prende o registro das rodadas: o token de outra rodada se confere no meio dela.
    #[test]
    fn write_leaves_the_round_registry_free() {
        let assistant = Assistant::default();
        assistant.begin_round("r1", RoundTrigger::Manual);
        let other = assistant.begin_round("r2", RoundTrigger::Owner);
        let seen = assistant.write("r1", |_| Ok(assistant.round_for_token(other.as_bytes()).map(|round| round.id))).unwrap();
        assert_eq!(seen.as_deref(), Some("r2"));
        assert_eq!(assistant.end_round("r1").map(|writes| writes.messages), Some(1));
        assert_eq!(assistant.write("r1", |_| Ok(())), Err(ROUND_CLOSED.to_owned()), "depois do fim nada entra");
    }

    /// O fim da rodada que chega no meio de uma gravação espera por ela e a conta; a seguinte encontra a rodada fechada.
    #[test]
    fn end_round_waits_for_the_write_in_flight() {
        let assistant = Arc::new(Assistant::default());
        let token = assistant.begin_round("r1", RoundTrigger::Manual);
        let (entered, inside) = std::sync::mpsc::channel();
        let (go, release) = std::sync::mpsc::channel::<()>();
        let writer = {
            let assistant = assistant.clone();
            std::thread::spawn(move || assistant.write("r1", |_| {
                entered.send(()).unwrap();
                release.recv().unwrap();
                Ok(())
            }))
        };
        inside.recv().unwrap();
        let ender = {
            let assistant = assistant.clone();
            std::thread::spawn(move || assistant.end_round("r1"))
        };
        // O token sai antes de o fim esperar a gravação: daqui em diante ele está esperando.
        while assistant.round_for_token(token.as_bytes()).is_some() {
            std::thread::yield_now();
        }
        go.send(()).unwrap();
        assert_eq!(writer.join().unwrap(), Ok(()));
        assert_eq!(ender.join().unwrap().map(|writes| writes.messages), Some(1), "o fim contou a gravação em curso");
        assert_eq!(assistant.write("r1", |_| Ok(())), Err(ROUND_CLOSED.to_owned()));
    }
}
