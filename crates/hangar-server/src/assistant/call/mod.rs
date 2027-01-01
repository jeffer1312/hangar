//! A ligação do número de agente com o Assistente como cérebro: o motor de voz que a ponte do zap
//! (`hangar_zap::ZapCallBridge`) chama a cada ligação. Com o dono, a voz é a que ele escolheu, relida a cada ligação
//! (`Settings::call_voice`): o Gemini pelo `agy` da ligação (`gemini`) ou o realtime do Codex na conta escolhida
//! (`codex`); o recado de outra pessoa vai sempre pelo Gemini (`voice_for`). Com o dono, a voz leva as instruções dele,
//! as pendências e a memória, e as ações viram cartão numa rodada aberta só para a ligação; com outra pessoa, só anota o recado, sem nada do dono (`context`). No fim, a transcrição vai
//! ao zap e ao diário, e o recado vira pendência e aviso ao dono.
mod codex;
mod context;
mod gemini;
mod owner;
// O zap falso dos testes escuta num socket Unix.
#[cfg(all(test, unix))]
mod tests;

use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use chrono::{DateTime, Utc};
use hangar_api::assistant::{CallVoice, PendingKind, Settings};
use hangar_assistant::{Error, JournalKind, JournalRecord, JournalStatus, PENDING_QUOTE_MAX, Track, stamp};
use hangar_zap::{CallEnd, CallLine, CallMode, CallStart, Contact, LiveCall, LiveVoice, Speaker, TranscriptLine, VoiceEngine, ZapClient, ZapManager};
use tokio::sync::watch;

use super::zap::OwnerNotice;
use super::{lock, with_store};
use crate::routes::AppState;

pub(crate) use gemini::{VOICE_LIVE, turn_on};
pub(crate) use owner::call_owner;

/// O fim da ligação visto pelo motor: `None` enquanto ela está no ar.
type EndSignal = watch::Receiver<Option<CallEnd>>;

/// Falas guardadas de uma ligação: passou disso, as seguintes ficam fora da transcrição.
const TRANSCRIPT_LINES_MAX: usize = 2000;
/// O começo do recado que vai no aviso ao dono.
const NOTICE_EXCERPT: usize = 300;
/// O que quem ligou para deixar recado recebe por mensagem quando a voz não atendeu: a mensagem de texto segue pela fila.
const MESSAGE_FALLBACK: &str = "O Assistente não conseguiu atender a ligação agora. Mande o recado por mensagem aqui que ele chega.";
/// A marca do recado que passou do teto da pendência: o resto fica na transcrição.
const QUOTE_CUT: &str = "\n[\u{2026} o recado continua na transcrição da ligação]";
/// Prazo da busca do nome de quem está na ligação: até ele chegar, a tela mostra o número.
const NAME_TIMEOUT: Duration = Duration::from_secs(5);

/// O motor de voz da ponte do zap. Uma ligação por vez: a seguinte espera a anterior fechar o motor dela.
pub(crate) struct AssistantVoice {
    st: Weak<AppState>,
    client: ZapClient,
    notice: Arc<dyn OwnerNotice>,
    /// Presa da abertura ao fim de cada ligação, o motor fechado inclusive.
    turn: Arc<tokio::sync::Mutex<()>>,
    current: Arc<Mutex<Option<Current>>>,
}

/// A ligação em curso, do `started` ao `ended` da ponte.
struct Current {
    id: String,
    end: watch::Sender<Option<CallEnd>>,
    /// A ligação na tela, do anúncio ao `ended`: depois de a voz parar, o desligar ainda toca a fala que sobrou.
    _on_air: Option<OnAir>,
}

impl AssistantVoice {
    /// O motor das ligações do zap de `client`. Fraco no estado: a ponte não prende o servidor.
    pub(crate) fn new(st: &Arc<AppState>, client: ZapClient, notice: Arc<dyn OwnerNotice>) -> Self {
        Self { st: Arc::downgrade(st), client, notice, turn: Arc::default(), current: Arc::default() }
    }
}

impl VoiceEngine for AssistantVoice {
    fn started(&self, call: CallStart, line: CallLine) {
        let (end_tx, end) = watch::channel(None);
        let previous = lock(&self.current).replace(Current { id: call.id.clone(), end: end_tx, _on_air: None });
        // Soltar a anterior tira da tela o anúncio dela.
        if let Some(previous) = previous {
            tracing::warn!(code = "assistant_call_replaced", previous = %previous.id, call = %call.id, "ligação nova sem o fim da anterior");
            previous.end.send_replace(Some(CallEnd::Dropped));
        }
        let job = Job { st: self.st.clone(), client: self.client.clone(), notice: self.notice.clone() };
        // A ponte não lê nem fala enquanto o `started` não volta: o motor abre numa tarefa à parte.
        tokio::spawn(job.run(call, line, end, self.turn.clone(), self.current.clone()));
    }

    fn ended(&self, id: &str, end: CallEnd) {
        let finished = lock(&self.current).take_if(|current| current.id == id);
        // Soltar a ligação tira o anúncio da tela, depois do fim mandado ao trabalho dela.
        if let Some(current) = finished {
            current.end.send_replace(Some(end));
        }
    }
}

/// O que uma ligação precisa do servidor.
struct Job {
    st: Weak<AppState>,
    client: ZapClient,
    notice: Arc<dyn OwnerNotice>,
}

impl Job {
    /// A ligação inteira. O anúncio sai antes da vez do motor: a ligação que espera a anterior salvar a transcrição já
    /// aparece na tela e se desliga dela. O motor só abre na vez.
    async fn run(self, call: CallStart, line: CallLine, end: EndSignal, turn: Arc<tokio::sync::Mutex<()>>, current: Arc<Mutex<Option<Current>>>) {
        let started = Utc::now();
        let settings = {
            let Some(st) = self.st.upgrade() else {
                line.speech.hang_up();
                return;
            };
            let settings = with_store(&st, |store| store.settings()).await;
            if let Ok(settings) = &settings {
                announce(&st, &self.client, &current, &call, voice_for(call.mode, settings), started);
            }
            settings
        };
        drop(current);
        let _turn = turn.lock_owned().await;
        self.serve(call, line, end, started, settings).await;
    }

    /// A vez do motor: a ligação nos números da semana, a voz e o fim, que grava a transcrição.
    async fn serve(self, call: CallStart, line: CallLine, mut end: EndSignal, started: DateTime<Utc>, settings: Result<Settings, Error>) {
        let Some(st) = self.st.upgrade() else {
            line.speech.hang_up();
            return;
        };
        let id = call.id.clone();
        if let Err(error) = with_store(&st, move |store| store.count_zap_call(&id, started)).await {
            tracing::warn!(code = error.code, detail = ?error.detail, call = %call.id, "ligação do agente fora dos números da semana");
        }
        let settings = match settings {
            Ok(settings) => settings,
            Err(error) => {
                tracing::warn!(code = error.code, detail = ?error.detail, call = %call.id, "configuração do Assistente ilegível; ligação desligada");
                line.speech.hang_up();
                let talk = Talk::failed(format!("a configuração do Assistente não se leu ({})", error.message));
                finish(&st, &self.client, &*self.notice, &call, None, talk, started).await;
                return;
            }
        };
        // A ligação que acabou enquanto esperava a vez não abre motor.
        if end.borrow().is_some() {
            finish(&st, &self.client, &*self.notice, &call, None, Talk::default(), started).await;
            return;
        }
        let voice = voice_for(call.mode, &settings);
        let prepared = context::prepare(&st, &call, &settings, started).await;
        let talk = match voice {
            CallVoice::Gemini => gemini::talk(&st, &call, &prepared, line, &mut end).await,
            CallVoice::Codex => codex::talk(&st, &call, &settings, &prepared, line, &mut end).await,
        };
        prepared.close(&st);
        finish(&st, &self.client, &*self.notice, &call, prepared.round_id(), talk, started).await;
    }
}

/// Anuncia `call` se ela ainda é a ligação em curso: a que o `ended` já levou não volta à tela.
fn announce(st: &Arc<AppState>, client: &ZapClient, current: &Mutex<Option<Current>>, call: &CallStart, voice: CallVoice, started: DateTime<Utc>) {
    if let Some(current) = lock(current).as_mut().filter(|current| current.id == call.id) {
        current._on_air = Some(OnAir::announce(st, client, call, voice, started));
    }
}

/// A ligação na tela do número de agente (`call` do `GET /api/zap`); soltar a tira.
struct OnAir {
    zap: Arc<ZapManager>,
    id: String,
}

impl OnAir {
    /// Anuncia a ligação com a voz que atende e busca na agenda do zap o nome de quem está do outro lado.
    fn announce(st: &Arc<AppState>, client: &ZapClient, call: &CallStart, voice: CallVoice, started: DateTime<Utc>) -> Self {
        let zap = crate::zap_update::manager(st);
        let voice = match voice {
            CallVoice::Gemini => LiveVoice::Gemini,
            CallVoice::Codex => LiveVoice::Codex,
        };
        zap.call_started(LiveCall { id: call.id.clone(), contact: call.with.clone(), name: String::new(), started_at: started, voice, mode: call.mode });
        let on_air = Self { zap: Arc::clone(&zap), id: call.id.clone() };
        let (lookup, id, with) = (client.clone().with_timeout(NAME_TIMEOUT), call.id.clone(), call.with.clone());
        tokio::spawn(async move {
            match lookup.contacts(number(&with)).await {
                Ok(contacts) => {
                    if let Some(name) = contact_name(&contacts, &with) {
                        zap.call_named(&id, name);
                    }
                }
                Err(error) => tracing::debug!(call = %id, %error, "nome de quem está na ligação sem a agenda do zap; a tela mostra o número"),
            }
        });
        on_air
    }
}

impl Drop for OnAir {
    fn drop(&mut self) {
        self.zap.call_ended(&self.id);
    }
}

/// O nome de `jid` na busca da agenda do zap; o `@lid` com número vale pela conversa do telefone.
fn contact_name(contacts: &[Contact], jid: &str) -> Option<String> {
    contacts
        .iter()
        .filter(|contact| contact.jid == jid || contact.chat().is_some_and(|(chat, _)| chat == jid))
        .map(|contact| contact.name.trim())
        .find(|name| !name.is_empty())
        .map(str::to_owned)
}

/// A voz da ligação. A escolha do dono vale só com ele: o app-server do Codex carrega as instruções globais da conta
/// (`AGENTS.override.md`), que nenhum ajuste da thread desliga, e o recado não pode levar nada do dono.
fn voice_for(mode: CallMode, settings: &Settings) -> CallVoice {
    match mode {
        CallMode::Owner => settings.call_voice,
        CallMode::Message => CallVoice::Gemini,
    }
}

/// Como a ligação acabou do lado do motor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// O zap encerrou a ligação (desligou, caiu, ou a ponte parou).
    ByZap,
    /// A voz parou sozinha: a ligação precisa ser desligada.
    ByVoice,
}

/// Até o zap encerrar a ligação; o motor solto pela ponte também encerra.
async fn ended(end: &mut EndSignal) {
    let _ = end.wait_for(Option::is_some).await;
}

/// O que a voz deixou da ligação.
#[derive(Debug, Default)]
struct Talk {
    transcript: Vec<TranscriptLine>,
    /// Por que a voz não abriu ou caiu: vai ao dono.
    failure: Option<String>,
}

impl Talk {
    fn failed(reason: String) -> Self {
        Self { transcript: Vec::new(), failure: Some(reason) }
    }
}

/// As falas da ligação, com a hora contada do começo.
struct Transcript {
    started: std::time::Instant,
    lines: Vec<TranscriptLine>,
}

impl Transcript {
    fn new() -> Self {
        Self { started: std::time::Instant::now(), lines: Vec::new() }
    }

    fn push(&mut self, who: Speaker, text: &str) {
        let text = text.trim();
        if text.is_empty() || self.lines.len() >= TRANSCRIPT_LINES_MAX {
            return;
        }
        let em_ms = i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX);
        self.lines.push(TranscriptLine { who, text: text.to_owned(), em_ms });
    }
}

/// O número de quem está do outro lado, sem o sufixo do JID.
fn number(jid: &str) -> &str {
    jid.split('@').next().unwrap_or(jid)
}

/// A transcrição em texto, uma fala por linha.
fn transcript_text(lines: &[TranscriptLine]) -> String {
    lines
        .iter()
        .map(|line| {
            let who = match line.who {
                Speaker::Person => "Pessoa",
                Speaker::Agent => "Assistente",
            };
            format!("{who}: {}", line.text)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// O recado na pendência: inteiro até o teto dela, cortado com a marca acima dele.
fn quote_of(text: &str) -> String {
    if text.len() <= PENDING_QUOTE_MAX {
        return text.to_owned();
    }
    let mut end = PENDING_QUOTE_MAX - QUOTE_CUT.len();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{QUOTE_CUT}", &text[..end])
}

/// O começo do texto, numa linha só.
pub(super) fn excerpt(text: &str, max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut short: String = flat.chars().take(max).collect();
    short.push('\u{2026}');
    short
}

/// O fim da ligação: a transcrição vai ao zap e ao diário; o recado de quem não é o dono vira pendência e aviso; a voz
/// que não abriu vira aviso, e quem ligou para deixar recado recebe `MESSAGE_FALLBACK` por mensagem.
async fn finish(st: &Arc<AppState>, client: &ZapClient, notice: &dyn OwnerNotice, call: &CallStart, round: Option<&str>, talk: Talk,
    started: DateTime<Utc>) {
    let who = number(&call.with).to_owned();
    if let Some(reason) = &talk.failure {
        notice.notify(format!("A ligação de {who} pelo WhatsApp do agente ficou sem a voz do Assistente: {reason}."));
        if call.mode == CallMode::Message
            && let Err(error) = client.send(&format!("hangar-call-{}", call.id), &call.with, MESSAGE_FALLBACK).await
        {
            tracing::warn!(code = "assistant_call_fallback_unsent", call = %call.id, %error, "a frase a quem ligou sem a voz não saiu");
        }
    }
    if !talk.transcript.is_empty()
        && let Err(error) = client.save_transcript(&call.id, &talk.transcript).await
    {
        tracing::warn!(code = "assistant_call_transcript_unsaved", call = %call.id, %error, "transcrição da ligação não chegou ao zap");
    }
    let text = transcript_text(&talk.transcript);
    let outcome = match (call.mode, talk.failure.is_some()) {
        (_, true) => format!("Ligação de {who} pelo WhatsApp do agente sem a voz do Assistente."),
        (CallMode::Owner, false) => format!("Ligação com o dono pelo WhatsApp do agente ({who})."),
        (CallMode::Message, false) => format!("Recado por ligação de {who} pelo WhatsApp do agente."),
    };
    let record = JournalRecord {
        topic_key: Some(format!("zap-call:{}", call.id)),
        round_id: round.map(str::to_owned),
        kind: Some(JournalKind::Other),
        status: Some(if talk.failure.is_some() { JournalStatus::Failed } else { JournalStatus::Done }),
        target: Some(who.clone()),
        outcome: Some(outcome),
        findings: (!text.is_empty()).then(|| text.clone()),
        // A fala da voz pode repetir o que ela leu nas integrações; a de quem liga é sempre de fora.
        contains_third_party: true,
        ..JournalRecord::default()
    };
    if let Err(error) = with_store(st, move |store| store.record_journal(record, Utc::now())).await {
        tracing::warn!(code = error.code, detail = ?error.detail, call = %call.id, "ligação do agente fora do diário do Assistente");
    }
    if call.mode != CallMode::Message || talk.failure.is_some() {
        return;
    }
    let said = if text.is_empty() { None } else { Some(quote_of(&text)) };
    let why = if said.is_some() {
        format!("Ligou para o WhatsApp do agente e deixou recado ({}).", started.format("%d/%m %H:%M UTC"))
    } else {
        "Ligou para o WhatsApp do agente; a voz não registrou o que foi dito.".to_owned()
    };
    let track = Track {
        key: format!("zap-call:{}", call.id),
        kind: PendingKind::Waiting,
        source: "hangar".to_owned(),
        who: Some(who.clone()),
        title: format!("Recado por ligação de {who}"),
        why,
        quote: said,
        link: None,
        at: stamp(started),
        session: None,
        reply_card: None,
        task_card: None,
        ask: None,
        stale: None,
        urgent: false,
        owed: None,
    };
    match with_store(st, move |store| store.track_call_message(track, Utc::now())).await {
        Ok(_) => st.assistant.mark_pendings_changed(),
        Err(error) => tracing::warn!(code = error.code, detail = ?error.detail, call = %call.id, "recado da ligação sem pendência"),
    }
    notice.notify(if text.is_empty() {
        format!("{who} ligou para o WhatsApp do agente; a voz não registrou o recado.")
    } else {
        format!("{who} ligou para o WhatsApp do agente e deixou recado: \u{201c}{}\u{201d}", excerpt(&text, NOTICE_EXCERPT))
    });
}
