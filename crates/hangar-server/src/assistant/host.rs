//! O `AppState` no papel de `Host` do serviço do Assistente.
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use hangar_api::assistant::FollowUpEvent;
use hangar_api::chat::ChatEvent;
use hangar_api::session::SessionRow;
use hangar_core::clock::wall_now;
use hangar_integrations::IntegrationConfig;
use hangar_whatsapp::Reading;
use hangar_zap::{VoiceEngine, ZapClient, ZapManager};
use serde_json::Value;

use super::Assistant;
use super::engine::Classified;
use super::service::Host;
use super::service::followup::FollowedTurn;
use super::service::host::{Attachments, PersonalWhatsapp, RowFeed};
use super::service::zap::OwnerNotice;
use crate::claude_p::Output;
use crate::groups::link_return;
use crate::groups::peers::PeerClient;
use crate::list::hub::InternalSubscription;
use crate::mcp::identity::ASSISTANT;
use crate::routes::AppState;

/// O teto de mensagens por leitura do serviço: a página traz as mais novas.
const WATCHED_PAGE: u32 = 200;

impl Host for AppState {
    fn assistant(&self) -> &Arc<Assistant> {
        &self.assistant
    }

    fn hangar_dir(&self) -> &Path {
        &self.hangar_dir
    }

    fn port(&self) -> u16 {
        self.cfg.listen.port()
    }

    fn server_id(&self) -> String {
        self.current_server_id()
    }

    fn machine_name(&self) -> String {
        crate::dream::machine_name(self.current_server_id())
    }

    fn ready(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.startup.wait())
    }

    fn peers(&self) -> &PeerClient {
        &self.peers
    }

    fn integrations(&self) -> Result<Vec<IntegrationConfig>, String> {
        self.integrations.registry.list().map_err(crate::mcp::integrations::map_registry_error)
    }

    fn codex_accounts(&self) -> Result<Vec<String>, &'static str> {
        let accounts = self.accounts.visible_codex_accounts().map_err(|error| error.code)?;
        Ok(accounts.into_iter().map(|account| account.id).collect())
    }

    fn rows(&self) -> BoxFuture<'_, Option<Arc<Vec<SessionRow>>>> {
        Box::pin(async move { self.list.refresh().await.ok().map(|produced| produced.rows) })
    }

    fn find_row<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<SessionRow>> {
        Box::pin(async move { self.list.find_row(name).await.ok().flatten() })
    }

    fn row_feed(&self) -> Box<dyn RowFeed> {
        Box::new(self.hub.subscribe_internal(&self.list, &self.devices, &self.diag))
    }

    fn session_target(self: Arc<Self>, raw: String) -> BoxFuture<'static, Result<String, String>> {
        Box::pin(async move { super::suggest::session_target(&self, &raw).await })
    }

    fn local_turn(self: Arc<Self>, row: SessionRow, event: FollowUpEvent, opened: bool) -> BoxFuture<'static, Option<FollowedTurn>> {
        Box::pin(async move {
            if matches!(event, FollowUpEvent::Finished | FollowUpEvent::Limited | FollowUpEvent::Unknown) && link_return::continues_alone(&self, &row).await {
                return None;
            }
            let (server, beta) = (self.current_server_id(), crate::coordination_beta::enabled(&self));
            let read = tokio::task::spawn_blocking(move || {
                if event == FollowUpEvent::Finished && crate::scheduled_tasks::watch::background_open(&row, wall_now()).unwrap_or(false) {
                    return None;
                }
                Some(link_return::followed_turn(&row, ASSISTANT, &server, opened, beta))
            })
            .await
            .ok()
            .flatten()?;
            Some(read.unwrap_or_else(|error| {
                tracing::warn!(code = "assistant_followup_unread", kind = ?error.kind(), "conversa da sessão acompanhada ilegível; a rodada só propõe cartão");
                FollowedTurn::Unknown
            }))
        })
    }

    fn remote_turn(&self, events: Vec<ChatEvent>, whole: bool, opened: bool) -> FollowedTurn {
        link_return::followed_events(events, whole, ASSISTANT, &self.current_server_id(), opened, crate::coordination_beta::enabled(self))
    }

    fn answered(&self, events: &[ChatEvent]) -> bool {
        link_return::final_answer(events).is_some()
    }

    fn attachments(&self, names: &[String]) -> Attachments {
        match super::uploads(self) {
            Ok(vault) => super::round::load_attachments(&vault, names),
            Err(_) => Attachments::unopened(names),
        }
    }

    fn claude_outcome(&self, out: &Output) -> Classified {
        super::round::claude_outcome(out)
    }

    fn personality(&self) -> BoxFuture<'_, Option<String>> {
        Box::pin(super::look::personality(&self.hangar_dir))
    }

    fn media_unread(&self, code: &str) -> bool {
        super::media::unread(code)
    }

    fn push(self: Arc<Self>, message_id: &str, text: &str) -> Result<(), &'static str> {
        crate::push::send::Sender::from_state(self)?.assistant(message_id, text);
        Ok(())
    }

    fn owner_quiet(self: Arc<Self>) -> BoxFuture<'static, bool> {
        Box::pin(async move { super::zap::owner_quiet(&self).await })
    }

    fn quiet_hours(self: Arc<Self>) -> BoxFuture<'static, bool> {
        Box::pin(async move { super::zap::quiet_hours(&self).await })
    }

    fn zap_manager(self: Arc<Self>) -> Arc<ZapManager> {
        crate::zap_update::manager(&self)
    }

    fn assistant_here(self: Arc<Self>) -> BoxFuture<'static, bool> {
        // A resposta guardada do zap: a nova pergunta a todos os peers.
        Box::pin(async move { crate::zap_update::manager(&self).assistant_here().await })
    }

    fn personal_whatsapp(self: Arc<Self>) -> BoxFuture<'static, PersonalWhatsapp> {
        Box::pin(async move {
            let Some(whatsapp) = self.whatsapp.get() else { return PersonalWhatsapp::Absent };
            match whatsapp.reading().await {
                Reading::Absent => PersonalWhatsapp::Absent,
                Reading::Down(reason) => PersonalWhatsapp::Down(reason),
                Reading::On => PersonalWhatsapp::On,
            }
        })
    }

    fn personal_messages(self: Arc<Self>, chat: String, since: String, before: Option<String>) -> BoxFuture<'static, Result<Value, String>> {
        Box::pin(async move {
            let whatsapp = self.whatsapp.get().ok_or_else(|| "whatsapp_off".to_owned())?;
            // Só o código: a frase do serviço pode citar a conversa.
            whatsapp.messages(&chat, Some(&since), before.as_deref(), WATCHED_PAGE).await.map_err(|refusal| refusal.code)
        })
    }

    fn call_voice(self: Arc<Self>, client: ZapClient, notice: Arc<dyn OwnerNotice>) -> Arc<dyn VoiceEngine> {
        Arc::new(super::call::AssistantVoice::new(&self, client, notice))
    }
}

impl RowFeed for InternalSubscription {
    fn rows(&self) -> Option<Arc<Vec<SessionRow>>> {
        InternalSubscription::rows(self)
    }

    fn wait_rows(&self, timeout: Duration) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            InternalSubscription::wait_rows(self, timeout).await;
        })
    }
}
