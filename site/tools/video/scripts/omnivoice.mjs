import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import voices from '../voices.json' with { type: 'json' };
import { directory } from './media.mjs';
import { runRemote, withGpu } from './colab.mjs';

const engine = 'omnivoice==0.2.1';
const worker = join(directory, 'colab/omnivoice_job.py');
// Outra versão do pacote ou do worker pode mudar a voz: as duas entram na chave do cache.
const workerHash = createHash('sha256').update(readFileSync(worker)).digest('hex');
export const cacheDir = join(directory, 'out/voice-cache');

export function voiceSpec(name) {
  if (!Object.hasOwn(voices, name)) {
    throw new Error(`Voz OmniVoice desconhecida: ${name}. Use ${Object.keys(voices).join(', ')}`);
  }
  return voices[name];
}

export function styleSpec(voice, name) {
  if (!Object.hasOwn(voice.styles, name)) {
    throw new Error(`Estilo de voz desconhecido: ${name}. Use ${Object.keys(voice.styles).join(', ')}`);
  }
  return voice.styles[name];
}

// Exclamação puxa a entonação entusiasmada da referência; o estilo sereno fala com ponto.
export function styledText(text, style) {
  return style.exclamation === false ? text.replace(/!+/g, '.') : text;
}

export function clipKey(voice, style, text) {
  return createHash('sha256')
    .update(JSON.stringify([engine, workerHash, voice.sha256, voice.text, style, text]))
    .digest('hex').slice(0, 32);
}

async function remote(clips, job, scratch, log) {
  const jobFile = join(scratch, 'job.json');
  writeFileSync(jobFile, JSON.stringify({ ...job, clips }));
  const tar = join(scratch, 'result.tar');
  try {
    await withGpu(session => runRemote(session, {
      files: { 'job.py': worker, 'job.json': jobFile },
      script: 'job.py', result: 'result.tar', local: tar, scratch, log,
    }), { log });
  } catch (error) {
    // Resultado já baixado (parcial, ou completo com falha só no desligamento) ainda vai para o cache.
    if (existsSync(tar)) {
      execFileSync('tar', ['-xf', tar, '-C', scratch]);
      error.partialDir = join(scratch, 'out');
    }
    throw error;
  }
  execFileSync('tar', ['-xf', tar, '-C', scratch]);
  return join(scratch, 'out');
}

/**
 * Devolve um WAV por pedido `{ text, style }`. Falas já sintetizadas vêm do cache;
 * só as que faltam ligam uma GPU no Colab, numa sessão só.
 */
export async function synthesize(requests, {
  voice: name, cache = cacheDir, generate = remote, log = console.log,
}) {
  const voice = voiceSpec(name);
  const styles = {};
  const clips = new Map();
  const files = requests.map(({ text, style }) => {
    styles[style] = styleSpec(voice, style);
    const spoken = styledText(text, styles[style]);
    const id = clipKey(voice, styles[style], spoken);
    const file = join(cache, id + '.wav');
    if (!existsSync(file)) clips.set(id, { id, text: spoken, style });
    return file;
  });
  if (!clips.size) return files;
  log(`OmniVoice: ${clips.size} fala(s) nova(s), ${requests.length - clips.size} do cache`);
  mkdirSync(cache, { recursive: true });
  const scratch = mkdtempSync(join(tmpdir(), 'hangar-voz-'));
  try {
    let out;
    let failure;
    try {
      out = await generate([...clips.values()], {
        package: engine, voice: { url: voice.url, sha256: voice.sha256, text: voice.text }, styles,
      }, scratch, log);
    } catch (error) {
      failure = error;
      out = error.partialDir;
    }
    for (const id of out ? clips.keys() : []) {
      const source = join(out, id + '.wav');
      if (!existsSync(source)) {
        if (failure) continue;
        throw new Error('O Colab não devolveu a fala ' + id);
      }
      // Cópia interrompida não pode virar fala válida no cache.
      const partial = join(cache, `${id}.wav.${process.pid}.tmp`);
      copyFileSync(source, partial);
      renameSync(partial, join(cache, id + '.wav'));
    }
    if (failure) throw failure;
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
  return files;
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
