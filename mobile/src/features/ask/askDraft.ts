import type { AskQuestionPayload } from '@hangar/core';
import type { PickState } from './buildAnswers';

/** Onde a pessoa parou na folha de perguntas: fechar para ler a conversa não perde a etapa nem as escolhas. */
export interface AskDraft {
  step: number;
  picks: PickState[];
  /** A resposta livre que estava sendo digitada na etapa atual, ainda sem confirmar. */
  typing?: string;
}

// Poucas perguntas ficam pendentes ao mesmo tempo; o teto só impede que a memória cresça sem fim.
const LIMIT = 20;
const drafts = new Map<string, AskDraft>();

/** A conversa de um rascunho. */
export function askDraftScope(serverId: string, session: string): string {
  return `${serverId}/${session}`;
}

/**
 * A mesma identidade que remonta o `AskStepper`: pergunta nova começa do zero. `scope` é a conversa (servidor e
 * sessão): o Pi e o Kimi mandam a pergunta sem identidade, e a mesma pergunta noutra conversa não herda as escolhas.
 */
export function askDraftKey(scope: string, payload: AskQuestionPayload): string {
  return JSON.stringify([scope, payload.interaction_id, payload.request_id, payload.questions]);
}

export function readAskDraft(scope: string, payload: AskQuestionPayload): AskDraft | undefined {
  const draft = drafts.get(askDraftKey(scope, payload));
  const total = payload.questions?.length ?? 0;
  if (!draft || draft.picks.length !== total || draft.step < 0 || draft.step > total) return undefined;
  return draft;
}

export function saveAskDraft(scope: string, payload: AskQuestionPayload, draft: AskDraft): void {
  const key = askDraftKey(scope, payload);
  drafts.delete(key);
  drafts.set(key, draft);
  while (drafts.size > LIMIT) drafts.delete(drafts.keys().next().value!);
}

export function clearAskDraft(scope: string, payload: AskQuestionPayload): void {
  drafts.delete(askDraftKey(scope, payload));
}

/** Só para testes: cada teste começa sem rascunho de outro. */
export function _resetAskDraftsForTests(): void {
  drafts.clear();
}
