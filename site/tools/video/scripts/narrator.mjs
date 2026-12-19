import { spoken } from './audio.mjs';
import { styleSpec, synthesize, voiceSpec } from './omnivoice.mjs';
import { loadLia } from './voxcpm.mjs';

export function narrator(mode, options, home) {
  const { voice, narration, omnivoice, lia, style, 'no-voice': silent, 'cache-only': cacheOnly } = options;
  if ([voice, narration, omnivoice, lia, silent].filter(Boolean).length > 1) {
    throw new Error('Escolha apenas uma opção: --lia, --omnivoice, --voice, --narration ou --no-voice');
  }
  if (style && !omnivoice) throw new Error('--style só vale com --omnivoice');
  if (mode === 'preview' && (voice || omnivoice || lia || cacheOnly)) throw new Error('preview não gera voz');
  if (cacheOnly && (voice || narration || silent)) throw new Error('--cache-only só vale com Lia ou OmniVoice');
  if (mode === 'preview' || voice || narration || silent) return;
  if (omnivoice) {
    const spec = voiceSpec(omnivoice);
    const defaultStyle = style ?? 'calmo';
    styleSpec(spec, defaultStyle);
    return {
      credit: spec.credit,
      synthesize: requests => synthesize(requests.map(clip => ({
        text: spoken(clip.text), style: clip.style ?? defaultStyle,
      })), { voice: omnivoice, cacheOnly }),
    };
  }
  const personal = loadLia({ home, required: Boolean(lia || cacheOnly) });
  if (personal) return { synthesize: requests => personal.synthesize(requests, { cacheOnly }) };
}
