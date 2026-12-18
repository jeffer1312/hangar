import * as m from './paraglide/messages';
import { formatElapsed } from './format';
import type { SessionInfo } from './types';

/** Subagentes rodando numa sessão: quantos e a época em segundos do começo do mais antigo. */
export interface SubagentsRunning { count: number; since: number | null }

const validStart = (t: number | null | undefined): t is number => typeof t === 'number' && Number.isFinite(t) && t > 0;

/** Junta a lista do servidor com o que a conversa aberta já sabe: a lista chega com atraso, e a
 *  conversa pode não ter carregado o lançamento do subagente. */
export function subagentsRunning(
  row: Pick<SessionInfo, 'subagents_running' | 'subagents_since'> | null | undefined,
  local?: SubagentsRunning | null,
): SubagentsRunning | null {
  const listed = row?.subagents_running ?? 0;
  const known = local?.count ?? 0;
  const count = Math.max(listed, known);
  if (count <= 0) return null;
  const starts = [listed > 0 ? row?.subagents_since : null, known > 0 ? local?.since : null].filter(validStart);
  return { count, since: starts.length ? Math.min(...starts) : null };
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
