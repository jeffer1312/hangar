use super::{cloud::{self, AttemptFailure}, model::ProviderConfig, process::{self, ManagedChild}};
use crate::dictation::timing::wav_chunks;
use bytes::Bytes;
use std::ops::Range;

const MAX_AUDIO: u64 = 100 * 1024 * 1024;
/// OpenAI, Groq e OpenRouter recusam arquivo acima de 25 MB; a folga cobre o resto do formulário.
pub(crate) const CLOUD_PART_MAX: usize = 20 * 1024 * 1024;
const WAV_HEADER: usize = 44;
/// Só formatos com o som dentro do próprio arquivo. Playlist e lista de arquivos ficam de fora: o áudio pode vir de
/// convidado, e elas fariam o FFmpeg abrir outra gravação do servidor.
const CONVERTIBLE: &str = "aac,ac3,aiff,amr,amrnb,amrwb,asf,avi,caf,flac,matroska,mov,mp3,mpegts,ogg,w64,wav,wv";

/// O formato e onde ficam as amostras, só para WAV PCM de 16 bits.
fn pcm16(content: &[u8]) -> Option<([u8; 16], Range<usize>)> {
    let (fmt, data) = wav_chunks(content)?;
    let fmt: [u8; 16] = content[fmt].get(..16)?.try_into().ok()?;
    (fmt[..2] == [1, 0] && fmt[2..4] != [0, 0] && fmt[14..] == [16, 0]).then_some((fmt, data))
}

fn loudness(samples: &[u8]) -> u64 {
    samples.chunks_exact(2).map(|s| u64::from(i16::from_le_bytes([s[0], s[1]]).unsigned_abs())).sum()
}

/// Bem abaixo da fala mais baixa que o app reconhece como voz: só microfone aberto sem ninguém falando.
const SILENCE_MEAN: u64 = 100;

fn silent(samples: &[u8], frame: usize) -> bool {
    samples.chunks(frame).all(|samples| loudness(samples) <= SILENCE_MEAN * (samples.len() as u64 / 2))
}

fn wav_part(fmt: &[u8; 16], samples: &[u8]) -> Bytes {
    let mut part = Vec::with_capacity(WAV_HEADER + samples.len());
    part.extend_from_slice(b"RIFF");
    part.extend_from_slice(&((WAV_HEADER - 8 + samples.len()) as u32).to_le_bytes());
    part.extend_from_slice(b"WAVEfmt ");
    part.extend_from_slice(&16u32.to_le_bytes());
    part.extend_from_slice(fmt);
    part.extend_from_slice(b"data");
    part.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    part.extend_from_slice(samples);
    part.into()
}

/// WAV PCM acima de `max` sai em partes de tamanho parecido, na ordem, cada corte no trecho mais silencioso em volta
/// do ponto ideal, para não partir palavra. O que cabe, ou não é WAV PCM, sai como entrou. Parte muda não sai: o serviço
/// a devolve sem texto, e isso derrubaria as outras.
pub(crate) fn split_wav(content: Bytes, max: usize) -> Vec<Bytes> {
    if content.len() <= max { return vec![content]; }
    let Some((fmt, data)) = pcm16(&content) else { return vec![content] };
    let samples = &content[data];
    let block = 2 * usize::from(u16::from_le_bytes([fmt[2], fmt[3]]));
    let rate = u32::from_le_bytes([fmt[8], fmt[9], fmt[10], fmt[11]]) as usize;
    // Procura em 10 s, em quadros de 200 ms.
    let window = rate.saturating_mul(10).min(max / 4);
    let frame = ((rate / 5).min(window) / block * block).max(block);
    let count = samples.len().div_ceil(max - window - WAV_HEADER).max(1);
    let mut cuts = vec![0];
    for k in 1..count {
        let from = (samples.len() / count * k).saturating_sub(window / 2) / block * block;
        let quietest = samples[from..(from + window).min(samples.len())].chunks_exact(frame).enumerate()
            .min_by_key(|(_, samples)| loudness(samples)).map_or(0, |(i, _)| i);
        cuts.push(from + quietest * frame + frame / 2 / block * block);
    }
    cuts.push(samples.len());
    let parts: Vec<_> = cuts.windows(2).map(|cut| &samples[cut[0]..cut[1]]).filter(|part| !silent(part, frame))
        .map(|part| wav_part(&fmt, part)).collect();
    if parts.is_empty() { vec![content] } else { parts }
}

/// WAV de qualquer formato interno, pelo conteúdo: o nome vem do aparelho e pode errar.
pub(crate) fn is_wav(content: &[u8]) -> bool {
    content.starts_with(b"RIFF") && content.get(8..12) == Some(b"WAVE".as_slice())
}

fn pcm_wav(content: &[u8]) -> bool {
    content.len() >= 44 && &content[..4] == b"RIFF" && &content[8..16] == b"WAVEfmt "
        && &content[20..24] == b"\x01\x00\x01\x00" && &content[24..28] == b"\x80\x3e\x00\x00"
        && &content[34..36] == b"\x10\x00"
}

pub(crate) async fn normalize(provider: &ProviderConfig, content: Bytes, name: Option<&str>) -> Result<Bytes, AttemptFailure> {
    if pcm_wav(&content) { return Ok(content); }
    let directory = tempfile::Builder::new().prefix("hangar-transcription-").tempdir()
        .map_err(|_| AttemptFailure::unavailable("audio_scratch_failed", "Não foi possível preparar o áudio para conversão."))?;
    let input = directory.path().join(cloud::filename(name));
    let output = directory.path().join("converted.wav");
    tokio::fs::write(&input, content).await
        .map_err(|_| AttemptFailure::unavailable("audio_scratch_failed", "Não foi possível guardar o áudio temporário."))?;
    let program = if provider.converter_path.trim().is_empty() { "ffmpeg" } else { provider.converter_path.trim() };
    let mut command = process::command(&process::expand_path(program));
    command.args(["-nostdin", "-y", "-hide_banner", "-loglevel", "error", "-format_whitelist", CONVERTIBLE, "-protocol_whitelist", "file", "-i"])
        .arg(&input).args(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-fs"])
        .arg(MAX_AUDIO.to_string()).arg(&output);
    let mut process = ManagedChild::spawn(command, "audio_conversion_failed",
        "Não foi possível executar o FFmpeg. Instale o conversor ou confira seu caminho no servidor.").await?;
    let status = process.child.wait().await
        .map_err(|_| AttemptFailure::unavailable("audio_conversion_failed", "A conversão do áudio não terminou corretamente."))?;
    process.stop().await;
    if !status.success() {
        return Err(AttemptFailure::unavailable("audio_conversion_failed", "O FFmpeg não conseguiu converter esta gravação."));
    }
    let size = tokio::fs::metadata(&output).await.map(|m| m.len()).unwrap_or(0);
    if size == 0 || size >= MAX_AUDIO {
        return Err(AttemptFailure::unavailable("audio_conversion_failed", "O áudio convertido está vazio ou excede o limite de 100 MiB."));
    }
    let result = tokio::fs::read(&output).await
        .map_err(|_| AttemptFailure::unavailable("audio_conversion_failed", "Não foi possível ler o áudio convertido."))?;
    if !pcm_wav(&result) {
        return Err(AttemptFailure::unavailable("audio_conversion_failed", "O conversor não produziu WAV PCM compatível."));
    }
    Ok(Bytes::from(result))
}
