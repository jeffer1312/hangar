import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import voices from '../voices.json' with { type: 'json' };
import { directory } from './media.mjs';
import { cachedClips } from './voice-clips.mjs';
export { cacheDir } from './voice-clips.mjs';

const engine = 'omnivoice==0.2.1';
const worker = join(directory, 'colab/omnivoice_job.py');
// Outra versão do pacote ou do worker pode mudar a voz: as duas entram na chave do cache.
const workerHash = createHash('sha256').update(readFileSync(worker)).digest('hex');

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

/**
 * Devolve um WAV por pedido `{ text, style }`. Falas já sintetizadas vêm do cache;
 * só as que faltam ligam uma GPU no Colab, numa sessão só.
 */
export async function synthesize(requests, {
  voice: name, cache, generate, log, cacheOnly,
}) {
  const voice = voiceSpec(name);
  const styles = {};
  const clips = requests.map(({ text, style }) => {
    styles[style] = styleSpec(voice, style);
    const spoken = styledText(text, styles[style]);
    const id = clipKey(voice, styles[style], spoken);
    return { id, text: spoken, style };
  });
  return cachedClips(clips, {
    package: engine, voice: { url: voice.url, sha256: voice.sha256, text: voice.text }, styles,
  }, { engine: 'OmniVoice', worker, cache, generate, log, cacheOnly });
}
