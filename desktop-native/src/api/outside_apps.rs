//! Apps de fora ligados ao Hangar pelo MCP (`/api/outside-apps`): a leitura, as ações e as regras, as mesmas de
//! `packages/core/src/outsideApps.ts`. A lista de apps é o arquivo que o core lê.
use std::{sync::LazyLock, time::Duration};

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Api, Failure, parse};
use crate::i18n::tr_shared;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { Muse, Chatgpt, Claude, Grok, #[default] #[serde(other)] Other }

impl Kind {
    pub fn key(self) -> &'static str {
        match self { Kind::Muse => "muse", Kind::Chatgpt => "chatgpt", Kind::Claude => "claude", Kind::Grok => "grok", Kind::Other => "other" }
    }

    /// Onde a pessoa usa este app, como chave de tradução.
    pub fn place_key(self) -> &'static str {
        match self {
            Kind::Muse => "outside_apps_where_muse",
            Kind::Chatgpt | Kind::Claude => "outside_apps_where_web",
            Kind::Grok => "outside_apps_where_grok",
            Kind::Other => "outside_apps_where_other",
        }
    }
}

/// O que a pessoa leva ao app: um pedido para colar na conversa, o endereço para os ajustes dele, ou uma página já preenchida.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Handoff { Message, Address, Open }

#[derive(Clone, Debug, Deserialize)]
pub struct Entry { pub kind: Kind, name: String, pub handoff: Handoff, link: String }

impl Entry {
    pub fn name(&self) -> String { if self.name.is_empty() { tr_shared("outside_apps_other", &[]) } else { self.name.clone() } }

    /// O que vai para a área de transferência.
    pub fn copy_text(&self, address: &str) -> String {
        if self.handoff != Handoff::Message { return address.to_owned(); }
        tr_shared(if self.kind == Kind::Grok { "outside_apps_message_grok" } else { "outside_apps_message_muse" }, &[("url", address)])
    }

    /// O app tem uma página conhecida para abrir.
    pub fn has_page(&self) -> bool { !self.link.is_empty() }

    /// Onde o app se abre; `None` quando não há página conhecida.
    pub fn link(&self, address: &str) -> Option<String> {
        let address: String = url::form_urlencoded::byte_serialize(address.as_bytes()).collect();
        self.has_page().then(|| self.link.replace("{url}", &address))
    }
}

pub fn catalog() -> &'static [Entry] {
    static CATALOG: LazyLock<Vec<Entry>> = LazyLock::new(|| serde_json::from_str(include_str!("../../../packages/core/src/outsideApps.json")).expect("valid bundled catalog"));
    &CATALOG
}

pub fn entry(kind: Kind) -> &'static Entry { catalog().iter().find(|entry| entry.kind == kind).unwrap_or(&catalog()[catalog().len() - 1]) }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage { Found, Linking, Linked, Declined, #[default] #[serde(other)] Waiting }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState { Working, Asking, Done, Closed, Elsewhere, #[default] #[serde(other)] Unknown }

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OutsideWindow { pub id: String, pub kind: Kind, pub stage: Stage, pub app_id: Option<String> }

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Ask { pub id: String, pub code: String, pub name: String, pub returns_to: String }

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Note { pub id: String, pub text: String, pub from: Option<String>, pub read_at: Option<u64> }

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OpenedSession { pub session: String, pub state: SessionState, pub delivered: bool }

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ConnectedApp {
    pub id: String, pub kind: Kind, pub name: String, pub last_seen: Option<u64>, pub notes: Vec<Note>, pub opened: Vec<OpenedSession>,
    /// A última coisa que o app fez: o histórico só muda com ela.
    pub last_deed: Option<u64>,
}

impl ConnectedApp {
    pub fn name(&self) -> String { if self.kind == Kind::Other && !self.name.is_empty() { self.name.clone() } else { entry(self.kind).name() } }

    /// Usado há menos de cinco minutos: para quem olha, é agora.
    pub fn used_now(&self, now: f64) -> bool { self.last_seen.is_some_and(|at| now - (at as f64) < 300.) }

    /// A mais nova das que ele abriu.
    pub fn session(&self) -> Option<&OpenedSession> { self.opened.first() }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OutsideView {
    pub rev: u64,
    /// O endereço do MCP; `None` com o Hangar Connect desligado.
    pub address: Option<String>,
    /// O arquivo dos apps não se leu: nada se conecta até ele voltar.
    pub fault: bool,
    pub window: Option<OutsideWindow>,
    pub requests: Vec<Ask>,
    pub apps: Vec<ConnectedApp>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Listed, Opened, Sent, Answered, Stopped, Closed, ReadSession, Searched, MemoryRead, MemorySaved, MemoryRemoved, Scheduled, Integration, Browser, Files, Whatsapp,
    Paused, #[default] #[serde(other)] Other,
}

/// `target`: a sessão, o título da nota, a integração; nunca o texto de uma mensagem.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Deed { pub id: u64, pub at: u64, pub action: Action, pub target: Option<String>, pub ok: bool }

/// Da mais nova à mais velha; `more`: há mais velhas que estas.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DeedPage { pub items: Vec<Deed>, pub more: bool }

/// O que o app fez e sobre o quê.
pub fn deed_text(deed: &Deed) -> (String, String) {
    let title = tr_shared(match deed.action {
        Action::Listed => "outside_apps_did_listed",
        Action::Opened => "outside_apps_did_opened",
        Action::Sent => "outside_apps_did_sent",
        Action::Answered => "outside_apps_did_answered",
        Action::Stopped => "outside_apps_did_stopped",
        Action::Closed => "outside_apps_did_closed",
        Action::ReadSession => "outside_apps_did_read_session",
        Action::Searched => "outside_apps_did_searched",
        Action::MemoryRead => "outside_apps_did_memory_read",
        Action::MemorySaved => "outside_apps_did_memory_saved",
        Action::MemoryRemoved => "outside_apps_did_memory_removed",
        Action::Scheduled => "outside_apps_did_scheduled",
        Action::Integration => "outside_apps_did_integration",
        Action::Browser => "outside_apps_did_browser",
        Action::Files => "outside_apps_did_files",
        Action::Whatsapp => "outside_apps_did_whatsapp",
        Action::Paused => "outside_apps_did_paused",
        Action::Other => "outside_apps_did_other",
    }, &[]);
    if deed.action == Action::Paused { return (title, tr_shared("outside_apps_history_paused", &[])); }
    let not_done = (!deed.ok).then(|| tr_shared("outside_apps_history_not_done", &[]));
    (title, deed.target.clone().filter(|target| !target.is_empty()).into_iter().chain(not_done).collect::<Vec<_>>().join(" · "))
}

/// Onde a ligação está: `Steps` até chegar um pedido, `Expired` quando o prazo passou sem nenhum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase { Steps, Allow, Linking, Done, Declined, Expired }

impl OutsideView {
    /// A espera aberta por esta tela. A de outro aparelho não conta: tomou o lugar da nossa.
    pub fn own_window(&self, id: Option<&str>) -> Option<&OutsideWindow> { self.window.as_ref().filter(|window| id == Some(window.id.as_str())) }
}

pub fn phase(view: &OutsideView, window: Option<&str>) -> Phase {
    let Some(window) = view.own_window(window) else { return Phase::Expired };
    match window.stage {
        Stage::Linked => Phase::Done,
        Stage::Linking => Phase::Linking,
        _ if !view.requests.is_empty() => Phase::Allow,
        Stage::Declined => Phase::Declined,
        Stage::Waiting | Stage::Found => Phase::Steps,
    }
}

/// A frase da sessão aberta pelo app.
pub fn session_line(app: &str, session: Option<&OpenedSession>) -> String {
    let Some(session) = session else { return tr_shared("outside_apps_session_none", &[]) };
    let key = match session.state {
        SessionState::Working => "outside_apps_session_working",
        SessionState::Asking => "outside_apps_session_asking",
        SessionState::Done if session.delivered => "outside_apps_session_delivered",
        SessionState::Done => "outside_apps_session_done",
        SessionState::Elsewhere => "outside_apps_session_elsewhere",
        SessionState::Closed => "outside_apps_session_closed",
        SessionState::Unknown => "outside_apps_session_unknown",
    };
    tr_shared(key, &[("app", app)])
}

const ROOT: &str = "outside-apps";
/// O servidor segura a leitura com `since` por até 8 s.
const WATCH_SECONDS: u64 = 20;
const SEND_SECONDS: u64 = 15;
/// Quanto esperar entre as tentativas de fechar a espera sem rede.
const CLOSE_AGAIN: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(8)];

/// Ninguém do outro lado respondeu: faltou rede, ou quem recusou foi o caminho (502 a 504).
pub(crate) fn unanswered(error: &Failure) -> bool { error.status.is_none_or(|status| (502..=504).contains(&status)) }

impl Api {
    pub async fn outside_apps(&self, since: Option<u64>) -> Result<OutsideView, Failure> {
        let since = since.map(|rev| rev.to_string());
        let query: Vec<(&str, &str)> = since.iter().map(|rev| ("since", rev.as_str())).collect();
        parse(self.server_read(&[ROOT], &query, WATCH_SECONDS).await?)
    }

    /// `id` é sorteado por quem abre: só ele fecha esta espera.
    pub async fn open_outside_window(&self, kind: Kind, id: &str) -> Result<(), Failure> {
        self.server_send(Method::POST, &[ROOT, "window"], Some(json!({"app": kind.key(), "id": id})), SEND_SECONDS).await.map(drop)
    }

    /// Sem rede, tenta mais algumas vezes: a espera esquecida aberta deixaria um app pedir para entrar sem ninguém olhando.
    pub async fn close_outside_window(&self, id: &str) -> Result<(), Failure> {
        let mut waits = CLOSE_AGAIN.into_iter();
        loop {
            match self.server_send(Method::DELETE, &[ROOT, "window", id], None, SEND_SECONDS).await {
                Err(error) if unanswered(&error) => match waits.next() {
                    Some(wait) => tokio::time::sleep(wait).await,
                    None => return Err(error),
                },
                other => return other.map(drop),
            }
        }
    }

    pub async fn answer_outside_request(&self, id: &str, allow: bool) -> Result<(), Failure> {
        let decision = if allow { "allow" } else { "decline" };
        self.server_send(Method::POST, &[ROOT, "requests", id], Some(json!({"decision": decision})), SEND_SECONDS).await.map(drop)
    }

    /// O que já tinha saído, por outra tela ou numa resposta que se perdeu, conta como desconectado.
    pub async fn disconnect_outside_app(&self, id: &str) -> Result<(), Failure> {
        match self.server_send(Method::DELETE, &[ROOT, id], None, SEND_SECONDS).await {
            Err(error) if error.code.as_deref() == Some("outside_app_unknown") => Ok(()),
            other => other.map(drop),
        }
    }

    /// `before` é o `id` da última já mostrada.
    pub async fn outside_history(&self, id: &str, before: Option<u64>) -> Result<DeedPage, Failure> {
        let before = before.map(|id| id.to_string());
        let query: Vec<(&str, &str)> = before.iter().map(|id| ("before", id.as_str())).collect();
        parse(self.server_read(&[ROOT, id, "history"], &query, SEND_SECONDS).await?)
    }

    /// As mais novas, até encostar em `known`, a mais nova já mostrada: sem isso, muita coisa de uma vez deixaria um buraco no meio.
    pub async fn outside_history_since(&self, id: &str, known: Option<u64>) -> Result<DeedPage, Failure> {
        let mut read = self.outside_history(id, None).await?;
        while read.more && let Some(known) = known && let Some(last) = read.items.last().map(|deed| deed.id).filter(|last| *last > known) {
            let older = self.outside_history(id, Some(last)).await?;
            read.more = older.more && !older.items.is_empty();
            read.items.extend(older.items);
        }
        Ok(read)
    }

    pub async fn leave_outside_note(&self, id: &str, text: &str) -> Result<(), Failure> {
        self.server_send(Method::POST, &[ROOT, id, "notes"], Some(json!({"text": text})), SEND_SECONDS).await.map(drop)
    }

    pub async fn remove_outside_note(&self, id: &str, note: &str) -> Result<(), Failure> {
        self.server_send(Method::DELETE, &[ROOT, id, "notes", note], None, SEND_SECONDS).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(value: serde_json::Value) -> OutsideView { serde_json::from_value(value).unwrap() }

    #[test]
    fn the_catalog_is_the_one_the_core_reads() {
        assert_eq!(catalog().iter().map(|entry| entry.kind).collect::<Vec<_>>(), [Kind::Muse, Kind::Chatgpt, Kind::Claude, Kind::Grok, Kind::Other]);
        for entry in catalog() { assert_eq!(serde_json::to_value(entry.kind).unwrap(), entry.kind.key()); }
    }

    #[test]
    fn the_claude_page_opens_with_the_address_filled_in() {
        let link = entry(Kind::Claude).link("https://casa.socket.hangar.dev.br/mcp/app").unwrap();
        assert!(link.ends_with("connectorUrl=https%3A%2F%2Fcasa.socket.hangar.dev.br%2Fmcp%2Fapp"), "{link}");
        assert_eq!(entry(Kind::Other).link("https://x"), None);
    }

    #[test]
    fn only_the_apps_that_take_a_message_get_one() {
        crate::i18n::english_in_this_thread(false);
        let address = "https://casa.hangar.dev.br/mcp";
        assert!(entry(Kind::Muse).copy_text(address).contains(address) && entry(Kind::Muse).copy_text(address) != address);
        assert_ne!(entry(Kind::Grok).copy_text(address), entry(Kind::Muse).copy_text(address));
        assert_eq!(entry(Kind::Chatgpt).copy_text(address), address);
    }

    #[test]
    fn the_phase_follows_only_the_window_this_screen_opened() {
        let at = |stage: &str, requests: usize| view(json!({"rev": 3, "window": {"id": "ours", "kind": "muse", "stage": stage, "expires_at": 9},
            "requests": (0..requests).map(|n| json!({"id": n.to_string(), "code": "4821", "name": "Muse", "returns_to": "muse.ai"})).collect::<Vec<_>>()}));
        assert_eq!(phase(&OutsideView::default(), Some("ours")), Phase::Expired);
        assert_eq!(phase(&at("found", 1), Some("theirs")), Phase::Expired, "a janela é de outro aparelho");
        assert_eq!(phase(&at("found", 1), None), Phase::Expired);
        for (stage, requests, expected) in [("waiting", 0, Phase::Steps), ("found", 0, Phase::Steps), ("found", 1, Phase::Allow), ("declined", 0, Phase::Declined),
            ("linking", 1, Phase::Linking), ("linked", 0, Phase::Done)] {
            assert_eq!(phase(&at(stage, requests), Some("ours")), expected, "{stage} com {requests}");
        }
    }

    #[test]
    fn what_a_newer_server_sends_does_not_break_the_reading() {
        let view = view(json!({"rev": 1, "news": true, "window": {"id": "w", "kind": "gemini", "stage": "thinking"},
            "apps": [{"id": "a", "kind": "gemini", "name": "Gemini", "last_seen": null, "opened": [{"session": "x", "at": 1, "state": "dreaming", "delivered": false}]}]}));
        assert_eq!(view.window.unwrap(), OutsideWindow { id: "w".into(), kind: Kind::Other, stage: Stage::Waiting, app_id: None });
        assert_eq!((view.apps[0].name(), view.apps[0].session().unwrap().state), ("Gemini".to_owned(), SessionState::Unknown));
    }

    #[test]
    fn what_the_app_did_says_on_what_and_whether_it_worked() {
        crate::i18n::english_in_this_thread(false);
        let read: DeedPage = serde_json::from_value(json!({"items": [
            {"id": 4, "at": 9, "app": "muse", "action": "sent", "target": "precos", "ok": false}, {"id": 3, "at": 8, "action": "listed", "ok": true},
            {"id": 2, "at": 7, "action": "paused", "ok": false}, {"id": 1, "at": 6, "action": "teleported", "target": "x", "ok": true},
        ], "more": true})).unwrap();
        let (texts, not_done): (Vec<_>, _) = (read.items.iter().map(deed_text).collect(), tr_shared("outside_apps_history_not_done", &[]));
        assert_eq!(texts[0].1, format!("precos · {not_done}"));
        assert_eq!(texts[1].1, "");
        assert_eq!(texts[2].1, tr_shared("outside_apps_history_paused", &[]), "a pausa não é uma falha do app");
        assert_eq!(texts[3], (tr_shared("outside_apps_did_other", &[]), "x".to_owned()), "ação de um servidor mais novo");
    }

    #[test]
    fn five_minutes_still_count_as_now() {
        let app = |last_seen| ConnectedApp { last_seen, ..Default::default() };
        assert!(app(Some(1_000)).used_now(1_299.));
        assert!(!app(Some(1_000)).used_now(1_300.) && !app(None).used_now(0.));
    }

    #[test]
    fn the_session_line_says_whether_the_answer_was_read() {
        crate::i18n::english_in_this_thread(false);
        let session = |state, delivered| OpenedSession { session: "precos".into(), state, delivered };
        let line = |state, delivered| session_line("Muse", Some(&session(state, delivered)));
        assert_ne!(line(SessionState::Done, true), line(SessionState::Done, false));
        assert!(line(SessionState::Working, false).contains("Muse"));
        assert_ne!(session_line("Muse", None), line(SessionState::Closed, false));
        assert_ne!(line(SessionState::Unknown, false), line(SessionState::Closed, false), "sem saber dela, a tela não diz que fechou");
    }
}
