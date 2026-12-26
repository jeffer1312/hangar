import { composeLettered, editDictationSegments, mergeLettered, toggleLettered, type LetteredPicks } from '@hangar/core';
import { chatStore } from '../stores/chat';
import { readDraft, segmentsOf, spansFor, writeDraft } from '../stores/drafts';
import { letteredRoute, useLetteredPicks } from '../stores/letteredPicks';

const NONE: LetteredPicks = new Map();

/**
 * Marca, troca ou desmarca a letra e põe a resposta montada (`1A 2B`) no começo do rascunho, trocando a anterior onde
 * ela estiver. O Composer relê o rascunho pelo `draftUpdate`, como nos atalhos que preenchem o campo. Devolve se marcou.
 */
export function pickLetter(serverId: string, name: string, message: string, number: number | null, letter: string): boolean {
  const chat = chatStore(serverId, name).use;
  // Editando uma mensagem da fila, o campo mostra ela, não o rascunho: a letra iria para um texto escondido.
  if (chat.getState().queueEdit) return false;
  const route = letteredRoute(serverId, name);
  const entry = useLetteredPicks.getState()[route];
  // Resposta nova recomeça a escolha; o texto que a anterior pôs no campo segue conhecido, para ser trocado.
  const picks = toggleLettered(entry?.message === message ? entry.picks : NONE, number, letter);
  const composed = composeLettered(picks);
  const current = readDraft(serverId, name)
    ?? { version: 1 as const, text: '', revision: 0, transcript: null, attachments: [], submission: null };
  const text = mergeLettered(current.text, entry?.composed ?? '', composed);
  writeDraft(serverId, name, { ...current, text, ...spansFor(text, editDictationSegments(current.text, text, segmentsOf(current))),
    revision: current.revision + 1 });
  useLetteredPicks.setState({ [route]: { message, picks, composed } });
  chat.setState((s) => ({ draftUpdate: s.draftUpdate + 1 }));
  return true;
}

