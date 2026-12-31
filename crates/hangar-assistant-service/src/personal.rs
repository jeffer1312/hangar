//! O vigia do WhatsApp pessoal: o `hangar-whatsapp` não avisa de mensagem nova, então o servidor relê, sem IA, as conversas
//! que o dono marcou e só acorda uma rodada quando uma delas recebe mensagem.
use std::time::Duration;

use chrono::{DateTime, Utc};
use hangar_api::assistant::WhatsappNumber;
use hangar_assistant::personal::look;
use hangar_assistant::stamp;

use super::{SharedHost, with_store};

const TICK: Duration = Duration::from_secs(2 * 60);
/// O `since` do serviço conta em segundos: uma folga traz as mensagens do mesmo segundo da marca.
const OVERLAP: chrono::Duration = chrono::Duration::seconds(1);

pub(super) async fn watch(st: SharedHost) {
    st.ready().await;
    let mut failing: Option<String> = None;
    loop {
        tokio::time::sleep(TICK).await;
        let failed = pass(&st, Utc::now()).await.err();
        // Uma vez por falha nova: o serviço fora do ar é lido de novo a cada volta.
        if let Some(kind) = &failed
            && failing != failed
        {
            tracing::warn!(code = "assistant_personal_watch_failed", %kind, "os contatos vigiados do WhatsApp pessoal não se leram; tenta de novo depois");
        }
        failing = failed;
    }
}

/// Uma volta do vigia; `Err` = o código da falha. Nada do que as mensagens dizem vai ao log.
async fn pass(st: &SharedHost, now: DateTime<Utc>) -> Result<(), String> {
    let watched = with_store(st, |store| {
        let settings = store.settings()?;
        let mine = settings.watched_contacts.iter().filter(|contact| settings.active() && contact.number == WhatsappNumber::Personal);
        Ok(mine.map(|contact| contact.jid.clone()).collect::<Vec<_>>())
    })
    .await
    .map_err(|error| error.code.to_string())?;
    if watched.is_empty() || !st.clone().assistant_here().await {
        return with_store(st, |store| store.drop_personal()).await.map_err(|error| error.code.to_string());
    }
    // Antes das pausas: a conversa marcada no silêncio começa a contar já.
    let marks = with_store(st, move |store| store.personal_marks(&watched, now)).await.map_err(|error| error.code.to_string())?;
    if st.clone().owner_quiet().await || !st.clone().personal_whatsapp_on().await {
        return Ok(());
    }
    let mut failed = None;
    let mut queued = false;
    for (jid, mark) in marks {
        let page = match st.clone().personal_messages(jid.clone(), stamp(mark.at - OVERLAP)).await {
            Ok(page) => page,
            // A conversa que não se lê não segura as outras.
            Err(code) => {
                failed = Some(code);
                continue;
            }
        };
        let seen = look(&page, &mark, now);
        if !seen.answered && seen.news.is_none() {
            continue;
        }
        queued |= with_store(st, move |store| store.personal_looked(&jid, &seen)).await.map_err(|error| error.code.to_string())?;
    }
    if queued && let Some(dispatch) = st.assistant().dispatch() {
        dispatch.personal_queued();
    }
    failed.map_or(Ok(()), Err)
}
