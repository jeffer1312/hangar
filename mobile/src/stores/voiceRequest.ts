import { formatCountdown } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

// O pedido que acompanha, na mensagem, o áudio da fala que não virou texto. Vai depois do caminho, onde a bolha não o mostra;
// é por ele que a bolha sabe que o arquivo é fala, e quanto dura.
export const voiceRequest = (durationMs?: number): string => (durationMs === undefined ? m.dictation_audio_request()
  : m.dictation_audio_request_time({ time: voiceLength(durationMs) }));

/** Como a fala aparece onde não cabe a pílula. */
export const voiceLength = (durationMs?: number): string => (durationMs === undefined ? m.media_cache_audio() : formatCountdown(Math.round(durationMs / 1000)));

/** A fala que ainda não saiu, numa linha de texto. */
export const voiceToSend = (durationMs?: number): string => (durationMs === undefined ? m.dictation_to_send()
  : m.dictation_to_send_time({ time: voiceLength(durationMs) }));

/** O que o pedido logo depois de `file` diz da fala; nulo quando o arquivo é um anexo comum. */
export function voiceRequestOf(text: string, file: string): { durationMs?: number } | null {
  const at = text.indexOf(`${file} `);
  if (at < 0) return null;
  const rest = text.slice(at + file.length + 1);
  // A mensagem pode ter saído de um aparelho no outro idioma.
  for (const locale of ['pt', 'en'] as const) {
    if (rest.startsWith(m.dictation_audio_request({}, { locale }))) return {};
    const [before, after] = m.dictation_audio_request_time({ time: '\n' }, { locale }).split('\n');
    const time = rest.startsWith(before) ? /^[\d:]+/.exec(rest.slice(before.length))?.[0] : undefined;
    if (time && rest.startsWith(after, before.length + time.length)) {
      return { durationMs: time.split(':').reduce((total, part) => total * 60 + Number(part), 0) * 1000 };
    }
  }
  return null;
}
