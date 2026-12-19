import * as m from './paraglide/messages';
import { formatElapsed } from './format';
import type { SessionInfo, State } from './types';

/** Subagentes rodando numa sessão: quantos e a época em segundos do começo do mais antigo. */
export interface SubagentsRunning { count: number; since: number | null }

const validStart = (t: number | null | undefined): t is number => typeof t === 'number' && Number.isFinite(t) && t > 0;

/** O que a conversa aberta sabe dos subagentes; `loaded` falso enquanto ela não carregou. */
export interface OpenSubagents extends SubagentsRunning { loaded: boolean }

/** Uma fonte só, sem somar nem tirar o maior: com a conversa aberta carregada, vale o que ela (e a gaveta Agentes)
 *  sabe; nas outras linhas, ou antes de carregar, vale a lista. Sessão morta não tem subagente rodando. */
export function subagentsRunning(
  row: (Partial<Pick<SessionInfo, 'subagents_running' | 'subagents_since'>> & { state?: State | null }) | null | undefined,
  open?: OpenSubagents | null,
): SubagentsRunning | null {
  if (row?.state === 'dead') return null;
  const shown = open?.loaded ? open : { count: row?.subagents_running ?? 0, since: row?.subagents_since ?? null };
  if (shown.count <= 0) return null;
  return { count: shown.count, since: validStart(shown.since) ? shown.since : null };
}

export function subagentsCountLabel(count: number): string {
  return count === 1 ? m.linked_children_count_one() : m.linked_children_count({ count });
}

export function subagentsBackgroundLabel(count: number): string {
  return count === 1 ? m.subagents_background_one() : m.subagents_background({ count });
}

/** Há quanto tempo o mais antigo roda; vazio sem começo conhecido. */
export function subagentsAge(since: number | null, nowMs: number): string {
  return since === null ? '' : formatElapsed(Math.max(0, nowMs / 1000 - since));
}
