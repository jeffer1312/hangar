import {
  freshRowSummary, isFallenSession, keepRowSummary, pruneRowSummaries, readRowSummary, rowSummaryKey, shownState,
  type AggSession, type KeptRowSummary, type RowSummary, type RowSummaryOptions,
} from '@hangar/core';
import { useCoordinationBeta } from '../../stores/coordinationBeta';

// Última segunda linha exibida de cada sessão viva: evita que o card encolha e volte a crescer quando
// atividade/rótulo/resposta some entre uma etapa e outra, inclusive quando a linha desmonta no scroll.
// Somente `trackSessionSummaries` (chamado pelo store de sessões) grava/poda o cache; componentes fazem
// leitura pura (`readSessionSummary`), evitando mutação em render e contaminação por animações/prévias.
const kept = new Map<string, KeptRowSummary>();
// Espelho puro da preferência `current_tool`, atualizado por `stores/rowOptions` para não acoplar
// `stores/sessions` ao módulo nativo `prefs` (MMKV).
let currentToolEnabled = false;

function summaryOptions(session: Pick<AggSession, 'serverId' | 'name'>, options: { current_tool: boolean }): RowSummaryOptions {
  const beta = useCoordinationBeta.getState();
  if (beta.enabledByServer[session.serverId] !== true) return options;
  return { ...options, coordination: true, waitingChildren: beta.waitingByParent[`${session.serverId}::${session.name}`] ?? 0 };
}

// "Aguardando N filhas" é estado vivo: não vira a linha guardada, que segue sendo a última resposta real.
function waitingNow(session: Pick<AggSession, 'state' | 'awaiting_reply'>, options: RowSummaryOptions): boolean {
  return !!options.coordination && (options.waitingChildren ?? 0) > 0 && shownState(session) === 'idle';
}

/** A linha é memoizada: assina o Beta e as filhas ativas da coordenadora para redesenhar quando mudam. */
export function useCoordinationSummary(session: Pick<AggSession, 'serverId' | 'name'>): number {
  return useCoordinationBeta((st) => (st.enabledByServer[session.serverId] === true
    ? st.waitingByParent[`${session.serverId}::${session.name}`] ?? 0
    : -1));
}

export function setKeptSummaryCurrentTool(enabled: boolean): void {
  if (!enabled && currentToolEnabled) {
    for (const [key, entry] of kept.entries()) {
      if (entry.summary.kind === 'working') kept.delete(key);
    }
  }
  currentToolEnabled = enabled;
}

/**
 * Leitura pura da segunda linha da sessão para uso no render (nunca muta o cache).
 */
export function readSessionSummary(session: AggSession, options: { current_tool: boolean }): RowSummary | null {
  if (session.state === 'dead' || isFallenSession(session)) return null;
  const summaryOpts = summaryOptions(session, options);
  const fresh = freshRowSummary(session, summaryOpts);
  if (waitingNow(session, summaryOpts)) return fresh;
  return readRowSummary(kept, rowSummaryKey(session), session.jsonl, fresh, clearSignal(session));
}

// Só o Antigravity volta a `jsonl: null` com `tracked: false` num `/clear`; nos outros é um vão passageiro.
function clearSignal(session: Pick<AggSession, 'provider' | 'tracked'>): boolean | undefined {
  return session.provider === 'antigravity' ? session.tracked : undefined;
}

export type TrackedSummarySession = Pick<
  AggSession,
  'serverId' | 'name' | 'state' | 'problema' | 'question' | 'label' | 'last_reply' | 'current_tool' | 'jsonl' | 'tracked' | 'provider'
  | 'linked_by' | 'awaiting_reply'
> & { outside?: unknown };

/**
 * Atualiza o cache para uma sessão viva e devolve a segunda linha resultante.
 */
export function keepSessionSummary(session: TrackedSummarySession, options: { current_tool: boolean }): RowSummary | null {
  const summaryOpts = summaryOptions(session, options);
  const fresh = freshRowSummary(session, summaryOpts);
  if (waitingNow(session, summaryOpts)) return fresh;
  return keepRowSummary(kept, rowSummaryKey(session), session.jsonl, fresh, clearSignal(session));
}

/**
 * Alimenta o cache a cada nova publicação da lista (mesmo com a linha fora da tela) e poda sessões encerradas,
 * caídas ou de servidores removidos.
 */
export function trackSessionSummaries(
  rows: readonly TrackedSummarySession[],
  answeredServerIds: ReadonlySet<string>,
  knownServerIds?: ReadonlySet<string>,
  options: { current_tool: boolean } = { current_tool: currentToolEnabled },
): void {
  const live = rows.filter((row) => row.state !== 'dead' && !isFallenSession(row));
  pruneRowSummaries(kept, live, answeredServerIds, knownServerIds);
  const waiting: Record<string, number> = {};
  for (const row of live) {
    const state = shownState(row);
    if (!row.linked_by || (state !== 'working' && state !== 'awaiting_input')) continue;
    const parent = `${row.serverId}::${row.linked_by}`;
    waiting[parent] = (waiting[parent] ?? 0) + 1;
  }
  useCoordinationBeta.getState().setWaitingChildren(waiting);
  for (const row of live) {
    keepSessionSummary(row, options);
  }
}

export function clearKeptRowSummaries(): void {
  kept.clear();
}
