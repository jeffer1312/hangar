import {
  freshRowSummary, isFallenSession, keepRowSummary, pruneRowSummaries, rowSummaryKey,
  type AggSession, type KeptRowSummary, type RowSummary,
} from '@hangar/core';

// Última segunda linha exibida de cada sessão viva: evita que o card encolha de 3 para 2 linhas quando
// atividade/rótulo/resposta some entre uma etapa e outra, inclusive quando a linha desmonta no scroll.
const kept = new Map<string, KeptRowSummary>();
// Espelho puro da preferência `current_tool`, atualizado por `stores/rowOptions` para não acoplar
// `stores/sessions` ao módulo nativo `prefs` (MMKV).
let currentToolEnabled = false;

export function setKeptSummaryCurrentTool(enabled: boolean): void {
  currentToolEnabled = enabled;
}

/**
 * Devolve a segunda linha da sessão (nova, ou a última guardada da mesma conversa quando a nova vem vazia).
 */
export function keepSessionSummary(session: AggSession, options: { current_tool: boolean }): RowSummary | null {
  return keepRowSummary(kept, rowSummaryKey(session), session.jsonl, freshRowSummary(session, options));
}

/**
 * Alimenta o cache a cada nova publicação da lista (mesmo com a linha fora da tela) e poda sessões encerradas
 * nos servidores que responderam.
 */
export function trackSessionSummaries(
  rows: readonly AggSession[],
  answeredServerIds: ReadonlySet<string>,
  options: { current_tool: boolean } = { current_tool: currentToolEnabled },
): void {
  pruneRowSummaries(kept, rows, answeredServerIds);
  for (const row of rows) {
    if (!isFallenSession(row)) keepSessionSummary(row, options);
  }
}

export function clearKeptRowSummaries(): void {
  kept.clear();
}
