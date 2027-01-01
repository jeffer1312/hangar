//! O que a chamada fez de fato ("O que foi feito") e o aviso de que a voz disse ter feito algo que não aconteceu.
use super::{Controller, Forwarded, Key};
use crate::call::{Activity, CallId};
use crate::claims::{Act, Claim, Ran, SETTLE, unfulfilled};
use crate::log;
use serde_json::{Value, json};
use std::collections::VecDeque;

const DONE_KEEP: usize = 20;
const RAN_KEEP: usize = 64;
const TURNS_KEEP: usize = 32;
const DOUBTS_KEEP: usize = 16;
/// A hora da transcrição do Google vem em segundos inteiros, e o microfone só acusa a fala depois de ela começar.
const LINE_SLACK_MS: i64 = 1_500;
/// A mesma afirmação chega por mais de um caminho (a transcrição do áudio e a do `agy`): avisa uma vez.
const SAME_CLAIM_MS: i64 = 60_000;

pub(super) fn now_ms() -> i64 { chrono::Local::now().timestamp_millis() }

/// `asked_at`: a hora da fala de onde `asked` veio; a mais perto da ação vence.
struct Done { id: u64, text: String, asked: Option<String>, asked_at: i64, at: i64, session: Option<Key> }

struct Deed { act: Option<Act>, session: Option<Key>, ok: bool, at: i64 }

/// Fala da voz que afirma uma ação, à espera do prazo da ferramenta. `sessions`: as abertas quando ela falou.
struct Doubt { text: String, at: i64, since: i64, due: i64, sessions: Vec<Key> }

/// Ação que começou e ainda não respondeu; `session` vazia é a que está nascendo.
struct Doing { id: u64, act: Act, text: String, session: Option<Key> }

pub(super) struct Warning { id: u64, act: Act, session: Option<Key>, text: String, can_run: bool }

#[derive(Default)]
pub(super) struct Deeds {
    doing: Vec<Doing>,
    done: VecDeque<Done>,
    ran: VecDeque<Deed>,
    /// Quando começou cada fala dele.
    turns: VecDeque<i64>,
    asked: Option<(String, i64)>,
    /// O texto da fala dele vem das linhas do `agy`, depois da ação; no Codex vem com o pedido.
    by_lines: bool,
    doubts: VecDeque<Doubt>,
    warned: Option<(Act, Option<Key>, i64)>,
    warning: Option<Warning>,
    /// Última leitura de conversa: a voz lendo em voz alta diz "fechei" pela boca da sessão.
    read_at: Option<i64>,
    /// Ferramentas que rodam fora do controlador.
    outside: usize,
    next: u64,
}

fn push<T>(list: &mut VecDeque<T>, item: T, keep: usize) {
    if list.len() == keep { list.pop_front(); }
    list.push_back(item);
}

impl Deeds {
    fn id(&mut self) -> u64 { self.next += 1; self.next }

    fn start(&mut self, act: Act, text: String, session: Option<Key>) {
        let id = self.id();
        self.doing.push(Doing { id, act, text, session });
    }

    /// A ação respondeu, bem ou mal. Sem `session`, a mais antiga daquele tipo.
    pub(super) fn end(&mut self, act: Act, session: Option<&Key>) {
        let same = |d: &Doing| d.act == act && (session.is_none() || d.session.is_none() || d.session.as_ref() == session);
        if let Some(i) = self.doing.iter().position(same) { self.doing.remove(i); }
    }

    pub(super) fn end_all(&mut self) { self.doing.clear(); }

    /// Fala nova dele que já chegou em texto.
    pub(super) fn asked(&mut self, text: String, at: i64) {
        push(&mut self.turns, at, TURNS_KEEP);
        self.asked = Some((text, i64::MAX));
    }

    /// Fala nova dele, só pelo microfone: o texto vem depois, em `line`.
    pub(super) fn talked(&mut self, at: i64) {
        self.by_lines = true;
        push(&mut self.turns, at, TURNS_KEEP);
        self.asked = None;
    }

    /// O texto de uma fala dele, com a hora em que ela aconteceu.
    pub(super) fn line(&mut self, text: &str, at: i64) {
        if !self.by_lines || text.trim().is_empty() { return; }
        let next = self.turns.iter().copied().find(|start| *start > at + LINE_SLACK_MS);
        if next.is_none() { self.asked = Some((text.to_owned(), at)); }
        for done in &mut self.done {
            if done.at >= at && next.is_none_or(|next| done.at < next) && done.asked_at < at {
                (done.asked, done.asked_at) = (Some(text.to_owned()), at);
            }
        }
    }

    /// Deu certo e entra na lista. `tapped`: pelo botão do aviso, sem fala. Sem `act`, o que se sabe que não mexeu em sessão (uma
    /// nota guardada) não explica a voz dizer que fechou uma: quem pode ter mexido em qualquer coisa chama também `other`.
    pub(super) fn did(&mut self, text: String, act: Option<Act>, session: Option<Key>, tapped: bool, at: i64) {
        if let Some(act) = act { self.end(act, session.as_ref()); }
        if self.warning.as_ref().is_some_and(|w| Some(w.act) == act && (w.session.is_none() || w.session == session)) { self.warning = None; }
        if act.is_some() { push(&mut self.ran, Deed { act, session: session.clone(), ok: true, at }, RAN_KEEP); }
        let (asked, asked_at) = match &self.asked {
            _ if tapped => (None, i64::MAX),
            Some((asked, from)) => (Some(asked.clone()), *from),
            None => (None, i64::MIN),
        };
        let id = self.id();
        self.done.push_front(Done { id, text, asked, asked_at, at, session });
        self.done.truncate(DONE_KEEP);
    }

    /// O pedido que foi junto com a abertura da sessão, já dito na linha dela.
    pub(super) fn sent_too(&mut self, session: Key, at: i64) {
        push(&mut self.ran, Deed { act: Some(Act::Send), session: Some(session), ok: true, at }, RAN_KEEP);
    }

    /// Algo que rodou e pode ter mudado qualquer coisa: explica o que a voz disser.
    pub(super) fn other(&mut self, at: i64) { push(&mut self.ran, Deed { act: None, session: None, ok: true, at }, RAN_KEEP); }

    /// A ferramenta foi chamada; o resultado ainda não se sabe.
    pub(super) fn tried(&mut self, act: Act, at: i64) { push(&mut self.ran, Deed { act: Some(act), session: None, ok: false, at }, RAN_KEEP); }

    pub(super) fn read(&mut self, at: i64) { self.read_at = Some(at); }

    /// A voz falou, a partir de `at`. `late`: a linha pode juntar o fim da resposta anterior, então o que foi feito para ela
    /// também explica.
    pub(super) fn said(&mut self, text: String, at: i64, late: bool, sessions: Vec<Key>, now: i64) {
        let names: Vec<&str> = sessions.iter().map(|(_, name)| name.as_str()).collect();
        if unfulfilled(&text, &[], &names).is_none() { return; }
        let since = self.turns.iter().rev().filter(|start| **start <= at).nth(usize::from(late)).copied().unwrap_or(i64::MIN);
        let due = now.max(at + SETTLE.as_millis() as i64);
        push(&mut self.doubts, Doubt { text, at, since, due, sessions }, DOUBTS_KEEP);
    }

    /// As afirmações cujo prazo passou sem nada que as explique.
    fn settle(&mut self, now: i64) -> Vec<(Claim, Option<Key>, i64)> {
        let (due, waiting): (Vec<Doubt>, Vec<Doubt>) = std::mem::take(&mut self.doubts).into_iter().partition(|d| d.due <= now);
        self.doubts = waiting.into();
        due.into_iter().filter_map(|doubt| {
            if self.read_at.is_some_and(|at| at >= doubt.since) { return None; }
            let ran: Vec<Ran<'_>> = self.ran.iter().map(|deed| Ran { act: deed.act, session: deed.session.as_ref().map(|(_, name)| name.as_str()),
                ok: deed.ok, recent: deed.at >= doubt.since }).collect();
            let names: Vec<&str> = doubt.sessions.iter().map(|(_, name)| name.as_str()).collect();
            let claim = unfulfilled(&doubt.text, &ran, &names)?;
            Some((claim, claim.session.map(|i| doubt.sessions[i].clone()), doubt.at))
        }).collect()
    }

    /// Falso quando a mesma afirmação já foi avisada.
    fn first_warning(&mut self, act: Act, session: &Option<Key>, at: i64) -> bool {
        let known = self.warned.as_ref().is_some_and(|(a, s, when)| *a == act && s == session && (at - when).abs() < SAME_CLAIM_MS);
        if !known { self.warned = Some((act, session.clone(), at)); }
        !known
    }

    pub(super) fn clear_warning(&mut self) { self.warning = None; }

    /// A sessão que a voz disse ter fechado fechou por outro caminho.
    pub(super) fn closed_elsewhere(&mut self, gone: impl Fn(&Key) -> bool) {
        if self.warning.as_ref().is_some_and(|w| w.act == Act::Close && w.session.as_ref().is_some_and(&gone)) { self.warning = None; }
    }

    pub(super) fn doing_json(&self) -> Value {
        self.doing.last().map_or(Value::Null, |d| json!({"id": d.id, "action": action_code(d.act), "text": d.text, "session": session_json(d.session.as_ref())}))
    }

    pub(super) fn done_json(&self) -> Value {
        self.done.iter().map(|d| json!({"id": d.id, "text": d.text, "asked": d.asked, "at": d.at, "session": session_json(d.session.as_ref())})).collect()
    }

    pub(super) fn warning_json(&self) -> Value {
        let Some(w) = &self.warning else { return Value::Null };
        let (run, leave) = buttons(w.act);
        json!({"id": w.id, "text": w.text, "action": w.can_run.then_some(run), "dismiss": if w.can_run { leave } else { "Entendi" },
            "session": session_json(w.session.as_ref())})
    }
}

fn session_json(session: Option<&Key>) -> Value { session.map_or(Value::Null, |(server, name)| json!({"server": server, "name": name})) }

fn buttons(act: Act) -> (&'static str, &'static str) {
    match act {
        Act::Close => ("Fechar agora", "Deixar aberta"),
        Act::Interrupt => ("Interromper agora", "Deixar trabalhando"),
        Act::Open => ("Abrir agora", "Deixar como está"),
        Act::Send => ("Enviar agora", "Entendi"),
    }
}

fn warning_text(claim: &Claim, name: Option<&str>) -> String {
    let (did, doing, still, none) = match claim.act {
        Act::Close => ("fechou", "estava fechando", "a sessão continua aberta", "nenhuma foi fechada"),
        Act::Interrupt => ("interrompeu", "estava interrompendo", "a sessão continua trabalhando", "nenhuma foi interrompida"),
        Act::Open => ("abriu", "estava abrindo", "ela não foi aberta", "nenhuma foi aberta"),
        Act::Send => ("mandou o pedido para", "estava mandando o pedido para", "nada foi enviado", "nada foi enviado"),
    };
    let said = if claim.doing { doing } else { did };
    match name { Some(name) => format!("A voz disse que {said} a {name}, mas {still}."), None => format!("A voz disse que {said} uma sessão, mas {none}.") }
}

fn action_code(act: Act) -> &'static str {
    match act { Act::Close => "close", Act::Interrupt => "interrupt", Act::Open => "open", Act::Send => "send" }
}

fn doing_text(act: Act, name: &str) -> String {
    let doing = match act {
        Act::Close => "Fechando a sessão",
        Act::Interrupt => "Interrompendo a sessão",
        Act::Open => "Abrindo a sessão",
        Act::Send => "Mandando o pedido para a sessão",
    };
    if name.is_empty() { doing.to_owned() } else { format!("{doing} {name}") }
}

/// O que uma ferramenta de MCP fez, em frase; `None` para a que só lê ou não se sabe o que mudou.
fn outside_deed(tool: &str, arguments: &Value) -> Option<(String, Option<Act>, Option<String>)> {
    let arg = |key: &str| arguments[key].as_str().map(str::trim).filter(|text| !text.is_empty()).map(|text| super::assist::cut(text, 80));
    let titled = |what: &str, key: &str| arg(key).map_or_else(|| what.to_owned(), |text| format!("{what}: {text}"));
    let on = |what: &str, act: Act, key: &str| arg(key).map(|name| (format!("{what} {name}"), Some(act), Some(name)));
    let plain = |text: String| Some((text, None, None));
    match tool {
        "send" => on("Mandou um recado para a sessão", Act::Send, "alvo"),
        "new_session" => on("Abriu a sessão", Act::Open, "nome"),
        "close_session" => on("Fechou a sessão", Act::Close, "alvo"),
        "interrupt" => on("Interrompeu a sessão", Act::Interrupt, "alvo"),
        "group" => plain("Avisou o grupo".to_owned()),
        "pair" => plain("Agrupou sessões".to_owned()),
        "unpair" => plain("Tirou uma sessão do grupo".to_owned()),
        "session_rename" => plain(titled("Mudou o nome da sessão", "new_name")),
        "notify_owner" => plain("Mandou um aviso".to_owned()),
        "memory_save" => plain(titled("Guardou na memória", "title")),
        "memory_forget" => plain("Apagou da memória".to_owned()),
        "scheduled_tasks" => match arguments["action"].as_str()? {
            "create" => plain(arguments["task"]["name"].as_str().map_or_else(|| "Agendou uma tarefa".to_owned(),
                |name| format!("Agendou uma tarefa: {}", super::assist::cut(name, 80)))),
            "update" | "enable" | "disable" | "connect_github" | "connect_panel" => plain("Mudou uma tarefa agendada".to_owned()),
            "delete" => plain("Apagou uma tarefa agendada".to_owned()),
            "run" => plain("Rodou uma tarefa agendada".to_owned()),
            _ => None,
        },
        "assistant_pending_track" => plain(titled("Anotou uma pendência", "title")),
        "assistant_pending_resolve" => plain("Deu baixa numa pendência".to_owned()),
        "assistant_suggest_task" => plain(titled("Deixou um cartão no Assistente", "title")),
        "assistant_propose_action" => plain("Deixou um cartão no Assistente".to_owned()),
        "assistant_look" if arguments["action"] != "get" => plain("Mudou a aparência do Assistente".to_owned()),
        _ => None,
    }
}

/// O que se sabe que fez e mesmo assim chega a qualquer sessão: o recado do grupo e a tarefa que roda.
fn outside_reaches_sessions(tool: &str, arguments: &Value) -> bool {
    tool == "group" || tool == "scheduled_tasks" && arguments["action"] == "run"
}

/// Ferramentas de MCP que só leem; as outras contam como algo que pode ter mudado qualquer coisa.
fn outside_reads(tool: &str) -> bool {
    ["_read", "_search", "_list", "_status", "_tools"].iter().any(|end| tool.ends_with(end))
        || matches!(tool, "sessions" | "machines" | "accounts" | "who_am_i" | "hangar_help" | "whatsapp_chats" | "org_members")
}

impl Controller {
    /// Uma ação sobre a sessão começou; quem a termina é `did`, `end` ou a falha.
    pub(super) fn doing(&mut self, act: Act, name: &str, session: Option<Key>) {
        self.deeds.start(act, doing_text(act, name), session);
        self.dirty = true;
    }

    fn session_named(&self, name: &str) -> Option<Key> {
        self.rows.iter().find(|(_, row)| row.name == name).map(|(machine, row)| (machine.clone(), row.name.clone()))
    }

    /// Uma ação que deu certo. `tapped`: pelo botão do aviso.
    pub(super) fn did(&mut self, tapped: bool, text: String, act: Option<Act>, session: Option<Key>) {
        self.deeds.did(text, act, session, tapped, now_ms());
        self.dirty = true;
    }

    /// Uma ação que deu certo e pode ter mexido em qualquer coisa.
    pub(super) fn did_anything(&mut self, text: String) {
        self.did(false, text, None, None);
        self.deeds.other(now_ms());
    }

    pub(super) fn voice_said(&mut self, text: String, at: i64, late: bool) {
        let sessions = self.rows.iter().map(|(machine, row)| (machine.clone(), row.name.clone())).collect();
        self.deeds.said(text, at, late, sessions, now_ms());
    }

    /// Ferramenta de MCP, que não passa pelo controlador: `ok` vazio é o começo.
    pub(super) fn outside(&mut self, tool: &str, arguments: &Value, ok: Option<bool>) {
        let Some(ok) = ok else {
            self.deeds.outside += 1;
            self.voice.outside_tool();
            if let Some((_, Some(act), Some(name))) = outside_deed(tool, arguments) { self.doing(act, &name, self.session_named(&name)); }
            return;
        };
        self.deeds.outside = self.deeds.outside.saturating_sub(1);
        if tool == "session_read" { self.deeds.read(now_ms()); }
        let deed = outside_deed(tool, arguments);
        if !ok {
            if let Some((_, Some(act), Some(name))) = deed { self.deeds.end(act, self.session_named(&name).as_ref()); self.dirty = true; }
            return;
        }
        match deed {
            Some((text, act, name)) => {
                let session = name.and_then(|name| self.session_named(&name));
                self.did(false, text, act, session);
                if outside_reaches_sessions(tool, arguments) { self.deeds.other(now_ms()); }
            }
            None if !outside_reads(tool) => self.deeds.other(now_ms()),
            None => {}
        }
    }

    /// Uma escrita em serviço ligado, que só o servidor sabe distinguir da leitura.
    pub(super) fn wrote_outside(&mut self, text: String) { self.did_anything(text); }

    /// Com ferramenta em curso ninguém sabe ainda se a voz mentiu.
    fn busy(&self) -> bool {
        self.snap.activity != Activity::Idle || self.snap.computer.is_some() || self.closing || self.deeds.outside > 0 || !self.forwarded.is_empty()
    }

    pub(super) fn check_claims(&mut self, now: i64) {
        if self.busy() { return; }
        for (claim, session, at) in self.deeds.settle(now) { self.warn(claim, session, at); }
    }

    fn warn(&mut self, claim: Claim, session: Option<Key>, at: i64) {
        let row = session.as_ref().and_then(|key| self.rows.iter().find(|(machine, row)| *machine == key.0 && row.name == key.1)).map(|(_, row)| row);
        let settled = match (claim.act, &session, row) {
            // Fechada por outro caminho enquanto o prazo corria.
            (_, Some(_), None) => true,
            (Act::Interrupt, Some(_), Some(row)) => row.state != "working",
            (Act::Open, Some(key), Some(_)) => self.screen_key().as_ref() == Some(key),
            _ => false,
        };
        if settled { return; }
        let can_run = match (claim.act, row) {
            (Act::Close, Some(row)) => super::tools::closable(row),
            (Act::Interrupt, Some(_)) => true,
            (Act::Open, Some(_)) => !self.detached && self.can("switch_session"),
            _ => false,
        };
        if !self.deeds.first_warning(claim.act, &session, at) { return; }
        log(format!("voice told an action that did not happen act={:?} named={} can_run={can_run}", claim.act, session.is_some()));
        let text = warning_text(&claim, session.as_ref().map(|(_, name)| name.as_str()));
        let id = self.deeds.id();
        self.deeds.warning = Some(Warning { id, act: claim.act, session, text, can_run });
        self.dirty = true;
    }

    /// Ele tocou num dos botões do aviso.
    pub(super) fn answer_warning(&mut self, id: u64, run: bool) {
        let Some(warning) = self.deeds.warning.take_if(|w| w.id == id) else { log("unfulfilled answer to an old warning"); return };
        log(format!("unfulfilled answered act={:?} run={run}", warning.act));
        self.dirty = true;
        let (true, true, Some(key)) = (run, warning.can_run, warning.session) else { return };
        let call = CallId::BUTTON;
        match warning.act {
            Act::Close if self.closing => self.action_failed("close_session", "Já há um fechamento em andamento; espere o resultado.".to_owned()),
            Act::Close => self.close_key(call, key),
            Act::Interrupt => self.interrupt_key(call, key),
            Act::Open => { let args = self.switch_args(&key); self.send_tool("switch_session", args, Forwarded::Switch(call, key)); }
            Act::Send => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: i64 = SETTLE.as_millis() as i64;

    fn key(name: &str) -> Key { (String::new(), name.to_owned()) }
    fn open() -> Vec<Key> { ["teste", "backup"].map(key).to_vec() }
    fn found(deeds: &mut Deeds, now: i64) -> Vec<(Act, Option<Key>)> { deeds.settle(now).into_iter().map(|(claim, session, _)| (claim.act, session)).collect() }

    #[test]
    fn a_claim_waits_for_the_tool_before_it_counts() {
        let mut deeds = Deeds::default();
        deeds.asked("fecha a sessão de teste".into(), 1_000);
        deeds.said("Fechando a sessão teste.".into(), 2_000, false, open(), 3_000);
        assert!(found(&mut deeds, 2_000 + WAIT - 1).is_empty(), "a ferramenta ainda pode vir");
        assert_eq!(found(&mut deeds, 2_000 + WAIT), [(Act::Close, Some(key("teste")))]);
        assert!(found(&mut deeds, 9_000 + WAIT).is_empty(), "uma vez só");

        deeds.said("Fechando a sessão teste.".into(), 2_000, false, open(), 3_000);
        deeds.did("Fechou a sessão teste".into(), Some(Act::Close), Some(key("teste")), false, 9_000);
        assert!(found(&mut deeds, 2_000 + WAIT).is_empty(), "a ferramenta veio dentro do prazo");
    }

    #[test]
    fn what_was_done_for_the_speech_before_only_explains_a_late_line() {
        let told = "Fechei a sessão para você.";
        for (late, warns) in [(false, true), (true, false)] {
            let mut deeds = Deeds::default();
            deeds.talked(1_000);
            deeds.did("Fechou a sessão teste".into(), Some(Act::Close), Some(key("teste")), false, 5_000);
            deeds.talked(10_000);
            deeds.said(told.into(), 11_000, late, open(), 40_000);
            assert_eq!(!found(&mut deeds, 40_000).is_empty(), warns, "late={late}");
        }
    }

    #[test]
    fn a_saved_note_does_not_explain_a_close_and_an_open_ended_action_does() {
        for (open_ended, warns) in [(false, true), (true, false)] {
            let mut deeds = Deeds::default();
            deeds.asked("fecha a sessão de teste".into(), 1_000);
            deeds.said("Fechei a sessão teste.".into(), 2_000, false, open(), 3_000);
            deeds.did("Guardou na memória: café".into(), None, None, false, 4_000);
            if open_ended { deeds.other(4_000); }
            assert_eq!(!found(&mut deeds, 2_000 + WAIT).is_empty(), warns, "open_ended={open_ended}");
        }
    }

    #[test]
    fn a_reading_aloud_is_not_the_voice_telling_what_it_did() {
        let mut deeds = Deeds::default();
        deeds.asked("lê a sessão backup".into(), 1_000);
        deeds.read(2_000);
        deeds.said("Ela respondeu. Fechei a sessão teste.".into(), 3_000, false, open(), 3_000);
        assert!(found(&mut deeds, 3_000 + WAIT).is_empty());
    }

    #[test]
    fn each_deed_keeps_the_request_that_led_to_it() {
        let asked = |deeds: &Deeds| deeds.done_json().as_array().unwrap().iter().map(|d| d["asked"].as_str().map(str::to_owned)).collect::<Vec<_>>();
        let mut deeds = Deeds::default();
        deeds.asked("fecha a sessão de teste".into(), 1_000);
        deeds.did("Fechou a sessão teste".into(), Some(Act::Close), Some(key("teste")), false, 2_000);
        deeds.did("Fechou a sessão backup".into(), Some(Act::Close), Some(key("backup")), true, 3_000);
        assert_eq!(asked(&deeds), [None, Some("fecha a sessão de teste".to_owned())], "a mais nova primeiro; a do botão não foi falada");

        // No Google o texto chega depois da ação, com a hora da fala.
        let mut deeds = Deeds::default();
        deeds.talked(1_200);
        deeds.did("Fechou a sessão teste".into(), Some(Act::Close), None, false, 6_000);
        deeds.talked(9_000);
        deeds.did("Foi para a sessão backup".into(), Some(Act::Open), None, false, 14_000);
        deeds.line("fecha a sessão de teste", 1_000);
        assert_eq!(asked(&deeds), [None, Some("fecha a sessão de teste".to_owned())], "a fala velha não vale para a ação da nova");
        deeds.line("abre a backup", 8_000);
        assert_eq!(asked(&deeds)[0].as_deref(), Some("abre a backup"));
        assert_eq!(asked(&deeds)[1].as_deref(), Some("fecha a sessão de teste"));
    }

    #[test]
    fn the_list_keeps_the_newest_and_a_deed_clears_its_warning() {
        let mut deeds = Deeds::default();
        for n in 0..DONE_KEEP as i64 + 5 { deeds.did(format!("ação {n}"), None, None, false, n); }
        let list = deeds.done_json();
        assert_eq!(list.as_array().unwrap().len(), DONE_KEEP);
        assert_eq!(list[0]["text"], format!("ação {}", DONE_KEEP + 4));
        let warning = |deeds: &mut Deeds| deeds.warning = Some(Warning { id: 7, act: Act::Close, session: Some(key("teste")), text: "x".into(), can_run: true });
        warning(&mut deeds);
        deeds.did("Fechou a sessão backup".into(), Some(Act::Close), Some(key("backup")), false, 1);
        assert_eq!(deeds.warning_json()["id"], 7, "fechar outra não resolve");
        deeds.did("Fechou a sessão teste".into(), Some(Act::Close), Some(key("teste")), false, 2);
        assert!(deeds.warning_json().is_null());
        warning(&mut deeds);
        deeds.closed_elsewhere(|key| key.1 == "teste");
        assert!(deeds.warning_json().is_null());
    }

    #[test]
    fn an_action_shows_while_it_runs_and_leaves_when_it_answers() {
        let mut deeds = Deeds::default();
        deeds.start(Act::Close, "Fechando a sessão teste".into(), Some(key("teste")));
        deeds.start(Act::Send, "Mandando".into(), Some(key("backup")));
        deeds.end(Act::Send, Some(&key("teste")));
        assert_eq!(deeds.doing_json()["session"]["name"], "backup", "a de outra sessão não termina esta");
        deeds.end(Act::Send, Some(&key("backup")));
        assert_eq!((&deeds.doing_json()["session"]["name"], &deeds.doing_json()["action"]), (&json!("teste"), &json!("close")));
        deeds.did("Fechou a sessão teste".into(), Some(Act::Close), Some(key("teste")), false, 1);
        assert!(deeds.doing_json().is_null());
        deeds.start(Act::Open, "Abrindo a sessão".into(), None);
        deeds.did("Abriu a sessão nova".into(), Some(Act::Open), Some(key("nova")), false, 2);
        assert!(deeds.doing_json().is_null(), "a que nasceu termina a abertura sem nome");
    }

    #[test]
    fn an_outside_tool_is_told_when_it_changed_something_and_known_as_a_reading_when_not() {
        let told = |tool: &str, arguments: Value| outside_deed(tool, &arguments).map(|(text, ..)| text);
        assert!(told("scheduled_tasks", json!({"action": "create", "task": {"name": "backup diário"}})).unwrap().contains("backup diário"));
        assert_eq!(told("scheduled_tasks", json!({"action": "list"})), None);
        assert!(told("assistant_pending_resolve", json!({"key": "a"})).is_some());
        assert!(told("assistant_look", json!({"action": "set", "look": {"color": "#112233"}})).is_some());
        assert_eq!(told("assistant_look", json!({"action": "get"})), None);
        assert_eq!(told("integration_call", json!({"integration": "slack", "tool": "send_message"})), None, "leitura ou escrita, só o servidor sabe");
        assert!(!outside_reads("integration_call") && outside_reads("integrations_list") && outside_reads("assistant_journal_search"));
    }
}
