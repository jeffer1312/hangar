import type { ChatEvent } from './types';

type Speech = Pick<ChatEvent, 'kind' | 'text' | 'progress_update'>;

/** Frase de andamento do Claude: o Claude Code a mostra aberta, como fala, então ela fica fora do bloco de raciocínio. */
export const isProgressUpdate = (ev: Speech): boolean => ev.kind === 'thinking' && !!ev.progress_update && !!ev.text?.trim();

/** O que as telas mostram como fala do agente. Quem procura a resposta final usa só `assistant_msg`. */
export const isAgentSpeech = (ev: Speech): boolean => ev.kind === 'assistant_msg' || isProgressUpdate(ev);

const flat = (text: string) => text.replace(/^[ \t]*[-•◦▪][ \t]+/gm, '').replace(/[`*_~#>]/g, '').replace(/\s+/g, ' ').trim();
/** A prévia na tela é esta frase de andamento, agora gravada. Só ela sai: outra resposta pode seguir em voo, e
 * começo curto coincide por acaso (o mesmo limite do `preview_matches` do desktop). */
export function recordsPreview(ev: Speech, preview: string): boolean {
  if (!preview || !isProgressUpdate(ev)) return false;
  const text = flat(ev.text ?? ''), shown = flat(preview);
  return !!shown && (text === shown || ([...shown].length >= 16 && text.includes(shown)));
}
