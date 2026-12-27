import type { SessionInfo } from './types';

/** Campo de `/api/config` com o limite do autocompact do Claude, em milhares de tokens; `null` = sem limite escolhido. */
export const COMPACT_LIMIT_KEY = 'auto_compact_thousands';
export const COMPACT_LIMIT = { min: 100, max: 1000, step: 50 } as const;
/** O `COMPACT_RESERVE` do servidor: o Claude compacta esse tanto antes do limite. */
const RESERVE = 33;

/** Onde o Claude compacta com esse limite, que a janela do modelo (`contextK`, em milhares) corta. */
export const compactPoint = (limit: number, contextK?: number | null): number => 
  Math.max(0, (contextK ? Math.min(limit, contextK) : limit) - RESERVE);

/** O mínimo da compactação da conversa parada que nunca chega a valer: a conversa é compactada antes de alcançá-lo. */
export const idleNeverRuns = (idleMin: number, limit: number | null): boolean => limit !== null && idleMin >= compactPoint(limit);

/** Só a sessão Claude do dono, com conta do Claude: motor tem limite próprio, e a máquina de outra pessoa não se configura. */
export const compactLimitEditable = (s: Pick<SessionInfo, 'provider' | 'engine' | 'engine_account' | 'guest_kind' | 'owner'> | null | undefined): boolean =>
  s?.provider === 'claude' && !s.engine && !s.engine_account && !s.guest_kind && !s.owner;
