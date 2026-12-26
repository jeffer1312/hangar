import {
  activeChildrenByParent, freshRowSummary, isFallenSession, keepRowSummary, pruneRowSummaries, readRowSummary, rowSummaryKey, shownState, waitsForUser,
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
  return { ...options, coordination: true, waitingChildren: beta.activeChildren[`${session.serverId}::${session.name}`]?.count ?? 0 };
}

// "Aguardando N filhas" é estado vivo: não vira a linha guardada, que segue sendo a última resposta real.
function waitingNow(session: Pick<AggSession, 'state' | 'awaiting_reply'>, options: RowSummaryOptions): boolean {
  return !!options.coordination && (options.waitingChildren ?? 0) > 0 && shownState(session) === 'idle';
}

/** A linha é memoizada: assina o Beta e as filhas ativas da coordenadora para redesenhar quando mudam. */
export function useCoordinationSummary(session: Pick<AggSession, 'serverId' | 'name'>): number {
  return useCoordinationBeta((st) => (st.enabledByServer[session.serverId] === true
    ? st.activeChildren[`${session.serverId}::${session.name}`]?.count ?? 0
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
 * Leitura pura da segunda linha da sessão para uso no render (nunca muta o cache). De quem espera a
 * pessoa, só a última resposta fica guardada: pergunta já respondida ou atividade antiga passaria pelo pedido de agora.
 */
export function readSessionSummary(session: AggSession, options: { current_tool: boolean }): RowSummary | null {
  if (session.state === 'dead' || isFallenSession(session)) return null;
  const summaryOpts = summaryOptions(session, options);
  const fresh = freshRowSummary(session, summaryOpts);
  if (waitingNow(session, summaryOpts)) return fresh;
  const summary = readRowSummary(kept, rowSummaryKey(session), session.jsonl, fresh, clearSignal(session));
  return !fresh && summary?.kind !== 'reply' && waitsForUser(session) ? null : summary;
}

// Só o Antigravity volta a `jsonl: null` com `tracked: false` num `/clear`; nos outros é um vão passageiro.
function clearSignal(session: Pick<AggSession, 'provider' | 'tracked'>): boolean | undefined {
  return session.provider === 'antigravity' ? session.tracked : undefined;
}

export type TrackedSummarySession = Pick<
  AggSession,
  'serverId' | 'name' | 'state' | 'problema' | 'question' | 'label' | 'last_reply' | 'current_tool' | 'jsonl' | 'tracked' | 'provider'
  | 'linked_by' | 'awaiting_reply' | 'engine'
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
  idents?: ReadonlyMap<string, string>,
): void {
  const live = rows.filter((row) => row.state !== 'dead' && !isFallenSession(row));
  pruneRowSummaries(kept, live, answeredServerIds, knownServerIds);
  useCoordinationBeta.getState().setActiveChildren(activeChildrenByParent(live, idents));
  for (const row of live) {
    keepSessionSummary(row, { current_tool: currentToolEnabled });
  }
}

export function clearKeptRowSummaries(): void {
  kept.clear();
}
