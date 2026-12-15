//! Fim do login OAuth que volta pelo app (`hangar://slack/callback`): quem abre o login guarda qual servidor o
//! começou, e o retorno vai só a ele.
use super::*;
use std::sync::{LazyLock, Mutex};

const CALLBACK: &str = "hangar://slack/callback";
/// O mesmo prazo do `state` no servidor (`DEFAULT_STATE_TTL`): depois disso ele recusaria de qualquer jeito.
const PENDING_TTL: Duration = Duration::from_secs(600);

// ponytail: só na memória; o app reaberto no meio do login pede para conectar de novo.
static PENDING: Mutex<Vec<(String, Api, Duration)>> = Mutex::new(Vec::new());
static CLOCK: LazyLock<Instant> = LazyLock::new(Instant::now);

fn now() -> Duration { CLOCK.elapsed() }

/// Guarda `state → servidor` do endereço de autorização, antes de abrir o navegador.
pub(crate) fn remember_pending(authorize_url: &str, api: &Api) { remember_at(authorize_url, api, now()); }

fn remember_at(authorize_url: &str, api: &Api, now: Duration) {
    let Some(state) = url::Url::parse(authorize_url).ok()
        .and_then(|url| url.query_pairs().find(|(key, _)| key == "state").map(|(_, value)| value.into_owned()))
        .filter(|state| !state.is_empty()) else { return };
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    pending.retain(|(_, _, at)| now.saturating_sub(*at) < PENDING_TTL);
    pending.push((state, api.clone(), now));
}

/// O retorno do login, e não convite, importação ou par.
pub(super) fn is_callback(link: &str) -> bool {
    link.strip_prefix(CALLBACK).is_some_and(|rest| rest.is_empty() || rest.starts_with(['?', '#']))
}

/// O servidor do login e o que repassar a ele, uma vez só; `None` = `state` desconhecido, usado ou vencido.
fn take_callback(link: &str, now: Duration) -> Option<(Api, Vec<(String, String)>)> {
    let url = url::Url::parse(link).ok()?;
    let query: Vec<(String, String)> = url.query_pairs().filter(|(key, _)| matches!(key.as_ref(), "code" | "error" | "state"))
        .map(|(key, value)| (key.into_owned(), value.into_owned())).collect();
    let state = query.iter().find(|(key, _)| key == "state").map(|(_, value)| value.as_str()).filter(|state| !state.is_empty())?;
    if !query.iter().any(|(key, _)| key == "code" || key == "error") { return None; }
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let index = pending.iter().position(|(known, _, _)| known == state)?;
    let (_, api, at) = pending.swap_remove(index);
    (now.saturating_sub(at) < PENDING_TTL).then_some((api, query))
}

/// O texto do `<p>` da página que a rota devolve (o servidor escapa só estas cinco entidades).
fn page_reason(status: u16, body: &str) -> String {
    let Some(text) = body.split_once("<p>").and_then(|(_, rest)| rest.split_once("</p>")).map(|(text, _)| text) else {
        return format!("HTTP {status}");
    };
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#x27;", "'").replace("&amp;", "&")
}

impl Hangar {
    pub(super) fn finish_oauth_link(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((api, query)) = take_callback(link, now()) else {
            window.push_notification(Notification::warning(tr_shared("integrations_oauth_callback_expired", &[])), cx);
            return;
        };
        window.push_notification(Notification::info(tr_shared("integrations_oauth_callback_working", &[])), cx);
        run(&self.runtime, async move {
            let query: Vec<(&str, &str)> = query.iter().map(|(key, value)| (key.as_str(), value.as_str())).collect();
            api.server_page(&["integrations", "oauth", "callback"], &query, 30).await
        }, window, cx, |this, result, window, cx| {
            // Refeita na próxima vez que aparecer, a lista já mostra a conta ligada.
            this.integrations_page = None;
            let failed = |reason: &str| Notification::warning(tr_shared("integrations_oauth_callback_failed", &[("reason", reason)]));
            let note = match result {
                Ok((status, _)) if (200..300).contains(&status) => Notification::success(tr_shared("integrations_oauth_callback_done", &[])),
                Ok((status, body)) => failed(&page_reason(status, &body)),
                Err(error) => failed(&super::integrations::integrations_failure(&error)),
            };
            window.push_notification(note, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{is_callback, page_reason, remember_at, take_callback};
    use crate::api::Api;
    use std::time::Duration;

    fn authorize(state: &str) -> String { format!("https://slack.com/oauth/v2/authorize?client_id=1&state={state}&code_challenge=x") }

    #[test]
    fn only_the_slack_callback_leaves_the_invite_route() {
        assert!(is_callback("hangar://slack/callback?code=x&state=s"));
        assert!(!is_callback("hangar://convite/h:8443/AB"));
        assert!(!is_callback("hangar://slack/callbackx?state=s"));
        assert!(!is_callback("hangar://importar#x"));
    }

    #[test]
    fn the_callback_goes_once_to_the_server_that_started_the_login() {
        let (home, work) = (Api::new("http://home.test:8765", "fixture-home").unwrap(), Api::new("http://work.test:8765", "fixture-work").unwrap());
        let now = Duration::from_secs(5);
        remember_at(&authorize("oc-home"), &home, now);
        remember_at(&authorize("oc-work"), &work, now);
        let (api, query) = take_callback("hangar://slack/callback?code=c%2F1&state=oc-work&extra=1", now).expect("pending state");
        assert!(api.same_credential(&work));
        assert_eq!(query, [("code".to_owned(), "c/1".to_owned()), ("state".to_owned(), "oc-work".to_owned())]);
        // Usado uma vez: o mesmo link de novo não chama servidor nenhum.
        assert!(take_callback("hangar://slack/callback?code=c&state=oc-work", now).is_none());
        let (api, query) = take_callback("hangar://slack/callback?error=access_denied&state=oc-home", now).expect("pending state");
        assert!(api.same_credential(&home));
        assert_eq!(query, [("error".to_owned(), "access_denied".to_owned()), ("state".to_owned(), "oc-home".to_owned())]);
    }

    #[test]
    fn unknown_or_expired_state_reaches_no_server() {
        let api = Api::new("http://home.test:8765", "fixture-home").unwrap();
        let start = Duration::from_secs(5);
        remember_at(&authorize("oc-old"), &api, start);
        assert!(take_callback("hangar://slack/callback?code=c&state=oc-forged", start).is_none());
        assert!(take_callback("hangar://slack/callback?code=c", start).is_none());
        // Só o state: nem chama servidor nem gasta o login, que ainda pode voltar certo.
        assert!(take_callback("hangar://slack/callback?state=oc-old", start).is_none());
        assert!(take_callback("hangar://slack/callback?error=access_denied&state=oc-old", start).is_some());
        remember_at(&authorize("oc-old"), &api, start);
        assert!(take_callback("hangar://slack/callback?code=c&state=oc-old", start + Duration::from_secs(600)).is_none());
    }

    #[test]
    fn refusal_reason_is_the_page_text_without_html() {
        let page = "<!doctype html><html><body><h1>Falha</h1><p>invalid_grant: &lt;x&gt; &amp; &quot;y&quot; &#x27;z&#x27;</p></body></html>";
        assert_eq!(page_reason(400, page), "invalid_grant: <x> & \"y\" 'z'");
        assert_eq!(page_reason(502, "Bad Gateway"), "HTTP 502");
    }
}
