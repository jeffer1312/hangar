import { rmSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import pronunciation from '../pronunciation.json' with { type: 'json' };
import { asset, ffmpeg, probe } from './media.mjs';
import { fps } from './story.mjs';
import { cacheDir } from './voice-clips.mjs';

export function takeVoiceKey(mode, requested, env) {
  const key = requested ? env.ELEVENLABS_API_KEY : undefined;
  // Remotion e os processos de mídia herdam o ambiente do Node.
  delete env.ELEVENLABS_API_KEY;
  if (requested && mode !== 'render') throw new Error('preview não gera voz');
  if (requested && !key?.trim()) throw new Error('Defina ELEVENLABS_API_KEY para gerar voz');
  return key;
}

export function spoken(line, overrides) {
  for (const [brand, sound] of Object.entries({ ...pronunciation, ...overrides }).sort(([a], [b]) => b.length - a.length)) {
    line = line.replaceAll(brand, sound);
  }
  return line;
}

export async function speak(captions, {
  key, voice = 'ORgG8rwdAiMYRug8RJwR', model = 'eleven_multilingual_v2',
}, send = fetch) {
  const parts = captions.map(line => spoken(line));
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

export function musicLevel(below = 12) {
  if (!Number.isFinite(below) || below < 0 || below > 40) {
    throw new Error('--music-below vai de 0 a 40 dB abaixo da voz');
  }
  return -17 - below;
}

// Fim de frase pede respiro; trecho cortado no meio da frase emenda quase direto.
export function pauseAfter(caption) {
  return /[.!?…:;]["”')\]]*\s*$/.test(caption) ? 0.35 : 0.12;
}

export function cueTimes(captions, durations) {
  let at = 0;
  const starts = captions.map((caption, i) => {
    const start = at;
    at = Math.round((at + durations[i] + (i < captions.length - 1 ? pauseAfter(caption) : 0)) * 1000) / 1000;
    return start;
  });
  return { starts, end: at };
}

// O silêncio das pontas de cada fala somaria à pausa calculada entre os trechos.
const trim = 'silenceremove=start_periods=1:start_threshold=-50dB,areverse,' +
  'silenceremove=start_periods=1:start_threshold=-50dB,areverse';

// Cada trecho de legenda é uma fala própria: a duração real dela marca a troca da legenda.
function joinClips(sources, captions, path) {
  const files = sources.map((source, i) => {
    const file = path.replace(/\.wav$/, `-${i + 1}.wav`);
    ffmpeg(['-i', source, '-af', trim, '-c:a', 'pcm_s16le', file]);
    return file;
  });
  const durations = files.map(file => probe(file, 'a:0').duration);
  const mute = durations.findIndex(seconds => !(seconds > 0));
  if (mute >= 0) throw new Error(`A fala ${mute + 1} saiu muda; apague ${basename(sources[mute])} de ${cacheDir} e gere de novo`);
  const { starts, end } = cueTimes(captions, durations);
  const args = files.flatMap(file => ['-i', file]);
  const pads = files.map((_, i) => `[${i}:a:0]aresample=48000,aformat=channel_layouts=mono,` +
    `apad=pad_dur=${i < files.length - 1 ? starts[i + 1] - starts[i] - durations[i] : 0}[c${i}]`);
  ffmpeg([...args, '-filter_complex',
    pads.join(';') + ';' + files.map((_, i) => `[c${i}]`).join('') + `concat=n=${files.length}:v=0:a=1[out]`,
    '-map', '[out]', '-c:a', 'pcm_s16le', path]);
  for (const file of files) rmSync(file);
  return { starts, end: probe(path, 'a:0').duration };
}

export async function soundtrack(scenes, {
  key, voice, model, music, narration, clipVoice, musicBelow,
}, output, duration) {
  if ([key, narration, clipVoice].filter(Boolean).length > 1) {
    throw new Error('Escolha apenas uma fonte de narração');
  }
  if (!music && !narration && !key && !clipVoice) return;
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

  if (clipVoice) {
    const requests = scenes.flatMap(scene => scene.captions.map(caption => ({
      text: caption, style: scene.style,
    })));
    const clips = await clipVoice.synthesize(requests);
    const late = [];
    let next = 0;
    for (const [i, scene] of scenes.entries()) {
      const file = join(output, `voice-${i + 1}.wav`);
      const { starts, end } = joinClips(clips.slice(next, next += scene.captions.length), scene.captions, file);
      if (end > scene.frames / fps) late.push(`cena ${i + 1}: fala de ${end.toFixed(2)} s em ${scene.frames / fps} s`);
      scene.starts = starts;
      scene.voiceEnd = end;
      tracks.push({ file, delay: scene.from * (48000 / fps) });
    }
    // As falas ficam no cache: ajustar as durações e repetir não liga a GPU de novo.
    if (late.length) throw new Error('A fala excede a cena. Aumente a duração: ' + late.join('; '));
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
      `loudnorm=I=${tracks.length ? musicLevel(musicBelow) : -17}:TP=-2:LRA=7,${stereo},afade=t=in:d=0.3,` +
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
