import { editDictationSegments, pickLettered } from '@hangar/core';
import { chatStore } from '../stores/chat';
import { readDraft, segmentsOf, spansFor, writeDraft } from '../stores/drafts';
import { letteredRoute, useLetteredPicks } from '../stores/letteredPicks';

/**
 * Marca ou desmarca a letra e leva a resposta (`1A 2BC`) ao rascunho: no lugar da que a pergunta já tinha, senão no
 * fim do texto. O Composer relê o rascunho pelo `draftUpdate`, como nos atalhos que preenchem o campo. Devolve se marcou.
 */
export function pickLetter(serverId: string, name: string, message: string, number: number | null, letter: string): boolean {
  const chat = chatStore(serverId, name).use;
  // Editando uma mensagem da fila, o campo mostra ela, não o rascunho: a letra iria para um texto escondido.
  if (chat.getState().queueEdit) return false;
  const route = letteredRoute(serverId, name);
  const current = readDraft(serverId, name)
    ?? { version: 1 as const, text: '', revision: 0, transcript: null, attachments: [], submission: null };
  const picked = pickLettered(useLetteredPicks.getState()[route], message, number, letter, current.text);
  let text = current.text;
  let segments = segmentsOf(current);
  for (const step of picked.steps) {
    segments = editDictationSegments(text, step, segments);
    text = step;
  }
  writeDraft(serverId, name, { ...current, text, ...spansFor(text, segments), revision: current.revision + 1 });
  useLetteredPicks.setState({ [route]: picked.entry });
  chat.setState((s) => ({ draftUpdate: s.draftUpdate + 1 }));
  return true;
}

