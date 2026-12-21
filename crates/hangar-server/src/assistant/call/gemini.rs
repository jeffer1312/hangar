//! A voz do Gemini na ligação: o `agy` da ligação (`agent_call`) com o `/voice live` ligado ao microfone falso
//! (`hangar_agy_mic`). Conversa nova a cada ligação: o `agy` sobe com o contexto dela e cai no fim.
use std::sync::Arc;
use std::time::Duration;

use hangar_agy_mic::{AgyMic, MicOptions, SpeechSink};
use hangar_zap::{CallLine, CallStart};

use super::context::Prepared;
use super::{EndSignal, Ended, Talk, ended};
use crate::routes::AppState;

/// O que liga a voz no `agy`.
const VOICE_LIVE: &str = "/voice live";
/// Quanto o `/voice live` tem para ligar o microfone e o alto-falante depois de digitado.
const VOICE_LIVE_WAIT: Duration = Duration::from_secs(20);

/// A ligação inteira no `agy`, até o zap encerrar ou a voz cair. A voz que não abre desliga a ligação e volta o motivo.
pub(super) async fn talk(st: &Arc<AppState>, call: &CallStart, prepared: &Prepared, line: CallLine, end: &mut EndSignal) -> Talk {
    let CallLine { mut heard, speech } = line;
    let voice = speech.clone();
    let sink: SpeechSink = Arc::new(move |pcm: &[i16]| voice.speak(pcm));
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
    let outcome = live(st, call, prepared, &mic, end).await;
    st.agent_call.stop(st).await;
    mic.stop().await;
    forward.abort();
    match outcome {
        Ok(Ended::ByZap) => Talk::default(),
        Ok(Ended::ByVoice) => {
            speech.hang_up();
            Talk::default()
        }
        Err(reason) => {
            speech.hang_up();
            Talk::failed(reason)
        }
    }
}

/// Abre o `agy`, liga a voz e espera o fim. `Err` com o motivo quando a voz não chegou a abrir.
async fn live(st: &Arc<AppState>, call: &CallStart, prepared: &Prepared, mic: &AgyMic, end: &mut EndSignal) -> Result<Ended, String> {
    let start = crate::agent_call::CallStart {
        mode: call.mode,
        round_token: prepared.round_token().map(str::to_owned),
        mic: mic.env_value(),
        instructions: prepared.instructions.clone(),
    };
    // O fim da ligação no meio da subida solta o `start`, que fecha o que abriu.
    tokio::select! {
        started = st.agent_call.start(st, start) => started.map_err(|error| error.to_string())?,
        () = ended(end) => return Ok(Ended::ByZap),
    }
    st.agent_call.send_line(VOICE_LIVE).await.map_err(|error| error.to_string())?;
    let mut links = mic.links();
    let opened = tokio::select! {
        opened = tokio::time::timeout(VOICE_LIVE_WAIT, links.wait_for(|links| links.microphone && links.speaker)) => {
            matches!(opened, Ok(Ok(_)))
        }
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
