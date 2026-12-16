import { create } from 'zustand';
import { launchFromCard, type AssistantLaunch, type AssistantLaunchToken, type AssistantTaskSuggestion } from '@hangar/core';

export type SuggestionSheetPart = AssistantLaunchToken | 'target' | 'dismiss';
export type LaunchPhase = { phase: 'busy' } | { phase: 'done' } | { phase: 'error'; error: string };

/** A frase de cada cartão, por id: a linha que desmonta ao rolar a conversa não perde a troca nem o Iniciar em curso. */
export const useSuggestionState = create<{
  edits: Record<string, AssistantLaunch>;
  /** A sessão escolhida no "Mandar para", quando o dono trocou a sugerida. */
  targets: Record<string, string>;
  launch: Record<string, LaunchPhase>;
  sheet: { card: AssistantTaskSuggestion; part: SuggestionSheetPart } | null;
}>(() => ({ edits: {}, targets: {}, launch: {}, sheet: null }));

export const currentLaunch = (card: AssistantTaskSuggestion, edits = useSuggestionState.getState().edits) =>
  edits[card.id] ?? launchFromCard(card);

export function editLaunch(card: AssistantTaskSuggestion, patch: Partial<AssistantLaunch>): void {
  useSuggestionState.setState((s) => ({ edits: { ...s.edits, [card.id]: { ...currentLaunch(card, s.edits), ...patch } } }));
}

export function resetLaunch(cardId: string): void {
  useSuggestionState.setState((s) => {
    const { [cardId]: _edit, ...edits } = s.edits;
    const { [cardId]: _target, ...targets } = s.targets;
    return { edits, targets };
  });
}

export const setSendTarget = (cardId: string, session: string) =>
  useSuggestionState.setState((s) => ({ targets: { ...s.targets, [cardId]: session } }));

export function setLaunchPhase(cardId: string, phase: LaunchPhase | null): void {
  useSuggestionState.setState((s) => {
    const { [cardId]: _old, ...rest } = s.launch;
    return { launch: phase ? { ...rest, [cardId]: phase } : rest };
  });
}

export const openSuggestionSheet = (card: AssistantTaskSuggestion, part: SuggestionSheetPart) => useSuggestionState.setState({ sheet: { card, part } });
export const closeSuggestionSheet = () => useSuggestionState.setState({ sheet: null });
