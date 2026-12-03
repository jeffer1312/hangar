import { composeLettered, mergeLettered, toggleLettered, type LetteredPicks } from '@hangar/core';
import { chatStore } from '../stores/chat';
import { readDraft, writeDraft } from '../stores/drafts';
import { letteredRoute, useLetteredPicks } from '../stores/letteredPicks';

const NONE: LetteredPicks = new Map();

/**
 * Marca, troca ou desmarca a letra e põe a resposta montada (`1A 2B`) no começo do rascunho, trocando a anterior onde
 * ela estiver. O Composer relê o rascunho pelo `draftUpdate`, como nos atalhos que preenchem o campo.
 */
export function pickLetter(serverId: string, name: string, message: string, number: number | null, letter: string): void {
  const route = letteredRoute(serverId, name);
  const entry = useLetteredPicks.getState()[route];
  // Resposta nova recomeça a escolha; o texto que a anterior pôs no campo segue conhecido, para ser trocado.
  const picks = toggleLettered(entry?.message === message ? entry.picks : NONE, number, letter);
  const composed = composeLettered(picks);
  const current = readDraft(serverId, name)
    ?? { version: 1 as const, text: '', revision: 0, transcript: null, attachments: [], submission: null };
  writeDraft(serverId, name, { ...current, text: mergeLettered(current.text, entry?.composed ?? '', composed), revision: current.revision + 1 });
  useLetteredPicks.setState({ [route]: { message, picks, composed } });
  chatStore(serverId, name).use.setState((s) => ({ draftUpdate: s.draftUpdate + 1 }));
}

