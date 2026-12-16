import { create } from 'zustand';
import { launchFromCard, type AssistantLaunch, type AssistantLaunchToken, type AssistantTaskSuggestion } from '@hangar/core';
import type { CreatedSession } from './suggestion';

export type SuggestionSheetPart = AssistantLaunchToken | 'target' | 'dismiss';
export type LaunchPhase = { phase: 'busy' } | { phase: 'done' } | { phase: 'error'; error: string };
/** Por que a folha abriu sem o dono pedir: o Iniciar sem pasta. */
export type SuggestionSheetHint = 'pick-folder';

/** A frase de cada cartão, por id: a linha que desmonta ao rolar a conversa não perde a troca nem o Iniciar em curso. */
export const useSuggestionState = create<{
  edits: Record<string, AssistantLaunch>;
  /** A sessão escolhida no "Mandar para", quando o dono trocou a sugerida. */
  targets: Record<string, string>;
  launch: Record<string, LaunchPhase>;
  /** A sessão que nasceu num Iniciar cuja marcação falhou: o próximo Iniciar só marca, sem criar outra. */
  created: Record<string, CreatedSession>;
  sheet: { card: AssistantTaskSuggestion; part: SuggestionSheetPart; hint?: SuggestionSheetHint } | null;
}>(() => ({ edits: {}, targets: {}, launch: {}, created: {}, sheet: null }));

export const currentLaunch = (card: AssistantTaskSuggestion, edits = useSuggestionState.getState().edits) =>
  edits[card.id] ?? launchFromCard(card);

// O erro do Iniciar fala da escolha anterior: trocar a frase o apaga.
const withoutError = (launch: Record<string, LaunchPhase>, cardId: string) => {
  if (launch[cardId]?.phase !== 'error') return launch;
  const { [cardId]: _old, ...rest } = launch;
  return rest;
};

export function editLaunch(card: AssistantTaskSuggestion, patch: Partial<AssistantLaunch>): void {
  useSuggestionState.setState((s) => ({
    edits: { ...s.edits, [card.id]: { ...currentLaunch(card, s.edits), ...patch } }, launch: withoutError(s.launch, card.id),
  }));
}

export function resetLaunch(cardId: string): void {
  useSuggestionState.setState((s) => {
    const { [cardId]: _edit, ...edits } = s.edits;
    const { [cardId]: _target, ...targets } = s.targets;
    return { edits, targets, launch: withoutError(s.launch, cardId) };
  });
}

export const setSendTarget = (cardId: string, session: string) =>
  useSuggestionState.setState((s) => ({ targets: { ...s.targets, [cardId]: session }, launch: withoutError(s.launch, cardId) }));

export function setLaunchPhase(cardId: string, phase: LaunchPhase | null): void {
  useSuggestionState.setState((s) => {
    const { [cardId]: _old, ...rest } = s.launch;
    return { launch: phase ? { ...rest, [cardId]: phase } : rest };
  });
}

export function setCreated(cardId: string, created: CreatedSession | null): void {
  useSuggestionState.setState((s) => {
    const { [cardId]: _old, ...rest } = s.created;
    return { created: created ? { ...rest, [cardId]: created } : rest };
  });
}

export const openSuggestionSheet = (card: AssistantTaskSuggestion, part: SuggestionSheetPart, hint?: SuggestionSheetHint) =>
  useSuggestionState.setState({ sheet: hint ? { card, part, hint } : { card, part } });
export const closeSuggestionSheet = () => useSuggestionState.setState({ sheet: null });
