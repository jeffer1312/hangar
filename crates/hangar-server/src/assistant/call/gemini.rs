//! A voz do Gemini na ligação: o `agy` da ligação (`agent_call`) com o `/voice live` ligado ao microfone falso
//! (`hangar_agy_mic`). Conversa nova a cada ligação: o `agy` sobe com o contexto dela e cai no fim. A transcrição sai da
//! conversa falada que o `agy` grava (`voice_chats`), nunca da tela do terminal.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hangar_agy_mic::{AgyMic, Links, MicOptions, Speech, SpeechSink};
use hangar_antigravity::{Account, paths};
use hangar_transcript::agy_voice::{self, VoiceSpeaker};
use hangar_zap::{CallLine, CallStart, Speaker, TranscriptLine};
use tokio::sync::watch;

use super::context::{OPENING_NOTE, Prepared};
use super::{EndSignal, Ended, TRANSCRIPT_LINES_MAX, Talk, ended};
use crate::routes::AppState;

/// O que liga a voz no `agy`.
pub(crate) const VOICE_LIVE: &str = "/voice live";
/// Quanto o `agy` tem para subir e ligar o microfone e o alto-falante.
const VOICE_LIVE_WAIT: Duration = Duration::from_secs(40);
/// De quanto em quanto o `/voice live` é digitado de novo: enquanto sobe, o `agy` o perde ou recusa, sem avisar o Hangar.
const VOICE_LIVE_RETRY: Duration = Duration::from_millis(1500);
/// Quanto o `agy` tem para gravar a conversa falada depois de o microfone cair, antes de ele ser fechado.
const VOICE_SAVE_WAIT: Duration = Duration::from_secs(5);
/// Intervalo entre as leituras do arquivo enquanto o `agy` grava: ele não avisa.
const VOICE_SAVE_POLL: Duration = Duration::from_millis(200);

/// A ligação inteira no `agy`, até o zap encerrar ou a voz cair. A voz que não abre desliga a ligação e volta o motivo.
pub(super) async fn talk(st: &Arc<AppState>, call: &CallStart, prepared: &Prepared, line: CallLine, end: &mut EndSignal) -> Talk {
    let CallLine { mut heard, speech } = line;
    let voice = speech.clone();
    let sink: SpeechSink = Arc::new(move |speech: Speech<'_>| match speech {
        Speech::Pcm(pcm) => voice.speak(pcm),
        Speech::Cleared => voice.clear(),
    });
    let mic = match AgyMic::bind(sink, MicOptions::default()).await {
        Ok(mic) => Arc::new(mic),
        Err(error) => {
            speech.hang_up();
            return Talk::failed(format!("o microfone do agy não abriu ({error})"));
        }
    };
    let forward = tokio::spawn({
        let mic = mic.clone();
        async move {
            while let Some(pcm) = heard.recv().await {
                mic.hear(pcm);
            }
        }
    });
    let since = unix_ms();
    let outcome = live(st, call, prepared, &mic, end).await;
    // O microfone cai antes do `agy`: a conversa falada fecha e ele a grava antes de ser fechado.
    mic.stop().await;
    forward.abort();
    let (home, workspace) = (st.accounts.env.home.clone(), crate::agent_call::workspace(&st.hangar_dir));
    if outcome.is_ok() {
        wait_saved(&home, &workspace, since).await;
    }
    st.agent_call.stop(st).await;
    let transcript = if outcome.is_ok() { read_transcript(home, workspace, since).await } else { Vec::new() };
    if outcome.is_ok() && transcript.is_empty() {
        tracing::warn!(code = "assistant_call_transcript_missing", call = %call.id, "a conversa falada do agy não trouxe fala nenhuma");
    }
    match outcome {
        Ok(Ended::ByZap) => Talk { transcript, failure: None },
        Ok(Ended::ByVoice) => {
            speech.hang_up();
            Talk { transcript, failure: None }
        }
        Err(reason) => {
            speech.hang_up();
            Talk::failed(reason)
        }
    }
}

/// As falas finais da conversa que o `agy` da ligação gravou na pasta dela desde `since_ms`, com quem falou e o tempo
/// desde o começo da conversa falada. Sem a conversa, nenhuma.
pub(super) fn transcript_of(home: &Path, workspace: &Path, since_ms: u64) -> Vec<TranscriptLine> {
    let chat = voice_chat_at(home, workspace, since_ms).unwrap_or_else(|(path, error)| {
        unreadable(&path, &error);
        None
    });
    chat.unwrap_or_default().lines.into_iter().take(TRANSCRIPT_LINES_MAX).map(|line| TranscriptLine {
        who: match line.speaker {
            VoiceSpeaker::Person => Speaker::Person,
            VoiceSpeaker::Voice => Speaker::Agent,
        },
        text: line.text,
        em_ms: line.offset_ms,
    }).collect()
}

/// A conversa falada da ligação; `Ok(None)` quando ninguém digitou o `/voice live` na pasta dela desde `since_ms`. O
/// arquivo que ainda não existe é conversa vazia, porque o `agy` pode não tê-lo gravado; o que existe e não se lê volta
/// com o caminho.
pub(super) fn voice_chat_at(home: &Path, workspace: &Path, since_ms: u64) -> Result<Option<agy_voice::VoiceChat>, (PathBuf, std::io::Error)> {
    let account = Account::default();
    let Some(path) = paths::conversation_in_workspace(&account, home, workspace, since_ms)
        .and_then(|conversation| account.voice_chat_path(home, &conversation)) else { return Ok(None) };
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(agy_voice::voice_chat(&text))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Some(agy_voice::VoiceChat::default())),
        Err(error) => Err((path, error)),
    }
}

fn unreadable(path: &Path, error: &std::io::Error) {
    tracing::warn!(code = "assistant_call_voice_unreadable", path = %path.display(), %error, "a conversa falada do agy não se leu");
}

async fn read_transcript(home: PathBuf, workspace: PathBuf, since_ms: u64) -> Vec<TranscriptLine> {
    tokio::task::spawn_blocking(move || transcript_of(&home, &workspace, since_ms)).await.unwrap_or_else(|error| {
        tracing::warn!(code = "assistant_call_voice_read_panicked", %error, "a leitura da conversa falada do agy caiu");
        Vec::new()
    })
}

/// Até o `agy` fechar a conversa falada da ligação, com teto: sem conversa nesta ligação não há o que esperar.
async fn wait_saved(home: &Path, workspace: &Path, since_ms: u64) {
    let deadline = tokio::time::Instant::now() + VOICE_SAVE_WAIT;
    loop {
        let (home, workspace) = (home.to_owned(), workspace.to_owned());
        // O arquivo que não se lê não melhora esperando: a espera acaba ali.
        let chat = match tokio::task::spawn_blocking(move || voice_chat_at(&home, &workspace, since_ms)).await {
            Ok(Ok(chat)) => chat,
            Ok(Err((path, error))) => {
                unreadable(&path, &error);
                return;
            }
            Err(error) => {
                tracing::warn!(code = "assistant_call_voice_read_panicked", %error, "a leitura da conversa falada do agy caiu");
                return;
            }
        };
        match chat {
            None => return,
            Some(chat) if chat.stopped => return,
            Some(_) if tokio::time::Instant::now() >= deadline => {
                tracing::warn!(code = "assistant_call_voice_unsaved", "o agy não fechou a conversa falada no prazo; ele fecha sem esperar");
                return;
            }
            Some(_) => tokio::time::sleep(VOICE_SAVE_POLL).await,
        }
    }
}

/// Agora, em ms desde 1970, no mesmo relógio do `timestamp` do `history.jsonl` do `agy`.
fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
}

/// Digita o `/voice live` até o `agy` ligar o microfone e o alto-falante; `false` no fim do prazo.
pub(crate) async fn turn_on<F>(links: &mut watch::Receiver<Links>, mut type_command: impl FnMut() -> F) -> Result<bool, String>
where
    F: Future<Output = Result<(), String>>,
{
    let deadline = tokio::time::Instant::now() + VOICE_LIVE_WAIT;
    while tokio::time::Instant::now() < deadline {
        // Uma das conexões já de pé é a voz abrindo: digitado agora, o comando entraria na conversa.
        let opening = { let links = links.borrow(); links.microphone || links.speaker };
        if !opening {
            type_command().await?;
        }
        if let Ok(on) = tokio::time::timeout(VOICE_LIVE_RETRY, links.wait_for(|links| links.microphone && links.speaker)).await {
            return Ok(on.is_ok());
        }
    }
    Ok(false)
}

/// Abre o `agy`, liga a voz e espera o fim. `Err` com o motivo quando a voz não chegou a abrir.
async fn live(st: &Arc<AppState>, call: &CallStart, prepared: &Prepared, mic: &AgyMic, end: &mut EndSignal) -> Result<Ended, String> {
    let start = crate::agent_call::CallStart {
        mode: call.mode,
        round_token: prepared.round_token().map(str::to_owned),
        mic: mic.env_value(),
        instructions: format!("{}\n\n{OPENING_NOTE}", prepared.instructions),
        opening: prepared.opening.clone(),
    };
    // O fim da ligação no meio da subida solta o `start`, que fecha o que abriu.
    tokio::select! {
        started = st.agent_call.start(st, start) => started.map_err(|error| error.to_string())?,
        () = ended(end) => return Ok(Ended::ByZap),
    }
    let mut links = mic.links();
    let opened = tokio::select! {
        opened = turn_on(&mut links, || async { st.agent_call.send_line(VOICE_LIVE).await.map_err(|error| error.to_string()) }) => opened?,
        () = ended(end) => return Ok(Ended::ByZap),
    };
    if !opened {
        return Err(format!("o /voice live do agy não ligou o microfone e o alto-falante em {} s", VOICE_LIVE_WAIT.as_secs()));
    }
    tracing::info!(call = %call.id, "voz do Gemini ligada na ligação do agente");
    tokio::select! {
        _ = links.wait_for(|links| !(links.microphone && links.speaker)) => {
            tracing::info!(call = %call.id, "o /voice live do agy fechou; ligação desligada");
            Ok(Ended::ByVoice)
        }
        () = ended(end) => Ok(Ended::ByZap),
    }
}
