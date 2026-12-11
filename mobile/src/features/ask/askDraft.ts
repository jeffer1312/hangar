import type { AskQuestionPayload } from '@hangar/core';
import type { PickState } from './buildAnswers';

/** Onde a pessoa parou na folha de perguntas: fechar para ler a conversa não perde a etapa nem as escolhas. */
export interface AskDraft {
  step: number;
  picks: PickState[];
}

// Poucas perguntas ficam pendentes ao mesmo tempo; o teto só impede que a memória cresça sem fim.
const LIMIT = 20;
const drafts = new Map<string, AskDraft>();

/** A mesma identidade que remonta o `AskStepper`: pergunta nova começa do zero. */
export function askDraftKey(payload: AskQuestionPayload): string {
  return JSON.stringify([payload.interaction_id, payload.request_id, payload.questions]);
}

export function readAskDraft(payload: AskQuestionPayload): AskDraft | undefined {
  const draft = drafts.get(askDraftKey(payload));
  const total = payload.questions?.length ?? 0;
  if (!draft || draft.picks.length !== total || draft.step < 0 || draft.step > total) return undefined;
  return draft;
}

export function saveAskDraft(payload: AskQuestionPayload, draft: AskDraft): void {
  const key = askDraftKey(payload);
  drafts.delete(key);
  drafts.set(key, draft);
  while (drafts.size > LIMIT) drafts.delete(drafts.keys().next().value!);
}

export function clearAskDraft(payload: AskQuestionPayload): void {
  drafts.delete(askDraftKey(payload));
}

/** Só para testes: cada teste começa sem rascunho de outro. */
export function _resetAskDraftsForTests(): void {
  drafts.clear();
}
