import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import pronunciation from '../pronunciation.json' with { type: 'json' };
import { asset, ffmpeg, probe } from './media.mjs';
import { fps } from './story.mjs';

export function takeVoiceKey(mode, requested, env) {
  const key = requested ? env.ELEVENLABS_API_KEY : undefined;
  // Remotion e os processos de mídia herdam o ambiente do Node.
  delete env.ELEVENLABS_API_KEY;
  if (requested && mode !== 'render') throw new Error('preview não gera voz');
  if (requested && !key?.trim()) throw new Error('Defina ELEVENLABS_API_KEY para gerar voz');
  return key;
}

function spoken(line) {
  for (const [brand, sound] of Object.entries(pronunciation)) {
    line = line.replaceAll(brand, sound);
  }
  return line;
}

export async function speak(captions, {
  key, voice = 'ORgG8rwdAiMYRug8RJwR', model = 'eleven_multilingual_v2',
}, send = fetch) {
  const parts = captions.map(spoken);
  const text = parts.join(' ');
  const url = `https://api.elevenlabs.io/v1/text-to-speech/${encodeURIComponent(voice)}/with-timestamps?output_format=mp3_44100_128`;
  const response = await send(url, {
    method: 'POST',
    redirect: 'error',
    signal: AbortSignal.timeout(45000),
    headers: { 'xi-api-key': key, 'Content-Type': 'application/json' },
    body: JSON.stringify({
      text, model_id: model, language_code: 'pt',
      voice_settings: { stability: 0.48, similarity_boost: 0.78, style: 0.25, use_speaker_boost: true },
    }),
  }).catch(() => { throw new Error('Falha de conexão com a ElevenLabs. Confira o consumo antes de repetir.'); });
  if (!response.ok) throw new Error(`ElevenLabs: HTTP ${response.status}`);
  const data = await response.json().catch(() => { throw new Error('Resposta inválida da ElevenLabs'); });
  const { audio_base64, alignment } = data ?? {};
  if (typeof audio_base64 !== 'string' || !audio_base64) throw new Error('Áudio ausente na resposta inválida');
  if (!Array.isArray(alignment?.characters) || alignment.characters.join('') !== text ||
      alignment.character_start_times_seconds?.length !== alignment.characters.length) {
    throw new Error('A ElevenLabs não retornou alinhamento compatível com a fala');
  }
  const audio = Buffer.from(audio_base64, 'base64');
  let offset = 0;
  const starts = parts.map(part => {
    const start = alignment.character_start_times_seconds[offset];
    offset += [...part].length + 1;
    return start;
  });
  if (starts.some((s, i) => !Number.isFinite(s) || s < 0 || (i > 0 && s <= starts[i - 1]))) {
    throw new Error('Tempos de alinhamento inválidos');
  }
  return { audio, starts };
}

export function checkDuration(seconds, limit) {
  if (!Number.isFinite(seconds) || seconds <= 0) throw new Error('Áudio sem duração válida');
  if (seconds > limit) throw new Error(`A fala (${seconds}s) excede o espaço disponível (${limit}s)`);
}

export async function soundtrack(scenes, { key, voice, model, music, narration }, output, duration) {
  if (key && narration) throw new Error('Escolha --voice ou --narration');
  if (!music && !narration && !key) return;
  const bed = music && asset(music);
  if (bed) checkDuration(probe(bed, 'a:0').duration, Infinity);
  const tracks = [];
  if (narration) {
    const file = asset(narration);
    checkDuration(probe(file, 'a:0').duration, duration);
    tracks.push({ file, delay: 0 });
  }
  if (key) {
    for (const [i, scene] of scenes.entries()) {
      const { audio, starts } = await speak(scene.captions, { key, voice, model });
      const file = join(output, `voice-${i + 1}.mp3`);
      writeFileSync(file, audio, { flag: 'wx' });
      const seconds = probe(file, 'a:0').duration;
      checkDuration(seconds, scene.frames / fps);
      if (starts.at(-1) >= seconds) throw new Error('Legenda depois do fim da fala');
      scene.starts = starts;
      scene.voiceEnd = seconds;
      tracks.push({ file, delay: scene.from * (48000 / fps) });
    }
  }

  const args = [];
  const filters = [];
  const stereo = 'aformat=sample_rates=48000:channel_layouts=stereo';
  for (const [i, { file, delay }] of tracks.entries()) {
    args.push('-i', file);
    filters.push(`[${i}:a:0]asetpts=PTS-STARTPTS,loudnorm=I=-17:TP=-2:LRA=7,${stereo},adelay=${delay}S:all=1[v${i}]`);
  }
  const sum = n => `amix=inputs=${n}:normalize=0,apad,atrim=duration=${duration}`;
  if (tracks.length) {
    filters.push(tracks.map((_, i) => `[v${i}]`).join('') + sum(tracks.length) +
      (bed ? ',asplit=2[voice][key]' : '[out]'));
  }
  if (bed) {
    args.push('-stream_loop', '-1', '-i', bed);
    const fade = Math.min(1.5, duration / 2);
    filters.push(`[${tracks.length}:a:0]atrim=duration=${duration},asetpts=PTS-STARTPTS,` +
      `loudnorm=I=${tracks.length ? -24 : -17}:TP=-2:LRA=7,${stereo},afade=t=in:d=0.3,` +
      `afade=t=out:st=${duration - fade}:d=${fade}${tracks.length ? '[music]' : '[out]'}`);
    if (tracks.length) {
      filters.push('[music][key]sidechaincompress=threshold=0.03:ratio=5:attack=15:release=380[bed]',
        `[bed][voice]${sum(2)},alimiter=limit=0.86:latency=1[out]`);
    }
  }
  const path = join(output, 'mix.m4a');
  ffmpeg([...args, '-filter_complex', filters.join(';'), '-map', '[out]', '-c:a', 'aac', '-b:a', '224k', path]);
  return path;
}
