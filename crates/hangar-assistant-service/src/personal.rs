//! O vigia do WhatsApp pessoal: o `hangar-whatsapp` não avisa de mensagem nova, então o servidor relê, sem IA, as conversas
//! que o dono marcou e só acorda uma rodada quando uma delas recebe mensagem. Também fecha a resposta à espera do Aprovar
//! quando o dono já respondeu pelo celular.
use std::time::Duration;

use chrono::{DateTime, Utc};
use hangar_api::assistant::WhatsappNumber;
use hangar_assistant::personal::look;
use hangar_assistant::{Error, stamp};
use serde_json::{Value, json};

use super::host::PersonalWhatsapp;
use super::{SharedHost, with_store};

const TICK: Duration = Duration::from_secs(2 * 60);
/// O `since` do serviço conta em segundos: uma folga traz as mensagens do mesmo segundo da marca.
const OVERLAP: chrono::Duration = chrono::Duration::seconds(1);
/// Páginas de uma conversa por volta: o que passa disso é mais velho que centenas de mensagens novas.
const PAGES: usize = 5;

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

/// Dá para atender os contatos vigiados agora: fora do silêncio, com o Assistente nesta máquina e o WhatsApp de pé. Os avisos
/// dele desligados não param o vigia: o dono ainda vê a conversa e o cartão no app.
pub(super) async fn ready(st: &SharedHost) -> bool {
    !st.clone().quiet_hours().await && st.clone().assistant_here().await && st.clone().personal_whatsapp().await == PersonalWhatsapp::On
}

fn code_of(error: Error) -> String {
    error.code.to_string()
}

/// Uma volta do vigia.
///
/// # Errors
///
/// O código da falha. Nada do que as mensagens dizem vai ao log.
pub async fn pass(st: &SharedHost, now: DateTime<Utc>) -> Result<(), String> {
    let (watched, replies) = with_store(st, |store| {
        let settings = store.settings()?;
        if !settings.active() {
            return Ok((Vec::new(), Vec::new()));
        }
        let mine = settings.watched_contacts.iter().filter(|contact| contact.number == WhatsappNumber::Personal);
        Ok((mine.map(|contact| contact.jid.clone()).collect::<Vec<_>>(), store.open_replies()?))
    })
    .await
    .map_err(code_of)?;
    if watched.is_empty() && replies.is_empty() {
        return with_store(st, |store| store.drop_personal()).await.map_err(code_of);
    }
    // Antes das pausas: a conversa marcada no silêncio começa a contar já.
    let marks = with_store(st, move |store| store.personal_marks(&watched, now)).await.map_err(code_of)?;
    if st.clone().quiet_hours().await {
        return Ok(());
    }
    if !st.clone().assistant_here().await {
        return with_store(st, |store| store.drop_personal()).await.map_err(code_of);
    }
    if st.clone().personal_whatsapp().await != PersonalWhatsapp::On {
        return Ok(());
    }
    let mut failed = None;
    for (chat, at) in replies {
        match read(st, &chat, at).await {
            Ok(page) => {
                if with_store(st, move |store| store.close_answered_replies(&chat, &page, now)).await.map_err(code_of)? > 0 {
                    st.assistant().mark_changed();
                }
            }
            // A conversa que não se lê não segura as outras.
            Err(code) => failed = Some(code),
        }
    }
    let mut queued = false;
    for (jid, mark) in marks {
        let page = match read(st, &jid, mark.from() - OVERLAP).await {
            Ok(page) => page,
            Err(code) => {
                failed = Some(code);
                continue;
            }
        };
        let seen = look(&page, &mark, now);
        if seen.answered.is_none() && seen.news.is_none() {
            continue;
        }
        queued |= with_store(st, move |store| store.personal_looked(&jid, &mark, &seen)).await.map_err(code_of)?;
    }
    if queued && let Some(dispatch) = st.assistant().dispatch() {
        dispatch.personal_queued();
    }
    failed.map_or(Ok(()), Err)
}

async fn read(st: &SharedHost, chat: &str, since: DateTime<Utc>) -> Result<Value, String> {
    whole(chat, |chat, before| st.clone().personal_messages(chat, stamp(since), before)).await
}

/// A conversa inteira, das páginas mais novas às mais velhas: o serviço corta em `more`. As seguintes saem pela conversa que a
/// primeira achou, que pode não ter o nono dígito de `chat`: o id de onde seguir só existe nela.
async fn whole<F: Future<Output = Result<Value, String>>>(chat: &str, page: impl Fn(String, Option<String>) -> F) -> Result<Value, String> {
    let mut whole = page(chat.to_owned(), None).await?;
    let found = whole["chat"].as_str().unwrap_or(chat).to_owned();
    for _ in 1..PAGES {
        let first = whole["messages"][0]["id"].as_str().filter(|_| whole["more"] == true).map(str::to_owned);
        let Some(first) = first else { break };
        let older = page(found.clone(), Some(first)).await?;
        let mut messages = older["messages"].as_array().cloned().unwrap_or_default();
        messages.extend(whole["messages"].as_array().cloned().unwrap_or_default());
        whole["messages"] = json!(messages);
        whole["more"] = older["more"].clone();
    }
    Ok(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_chat_with_more_pages_is_read_to_the_oldest() {
        let page = |id: &str, more: bool| json!({"chat": "real", "messages": [{"id": id}], "more": more});
        let read = whole("digitado", |chat, before| {
            std::future::ready(Ok(match (chat.as_str(), before.as_deref()) {
                ("digitado", None) => page("A3", true),
                ("real", Some("A3")) => page("A2", true),
                ("real", Some("A2")) => page("A1", false),
                other => panic!("página a mais: {other:?}"),
            }))
        })
        .await
        .unwrap();
        assert_eq!(read["messages"], json!([{"id": "A1"}, {"id": "A2"}, {"id": "A3"}]));
    }
}
