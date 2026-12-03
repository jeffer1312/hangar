import { currentActivity } from './format';
import type { SessionInfo } from './types';

export type RowSummaryKind = 'reply' | 'question' | 'working';

export interface RowSummary {
  text: string;
  kind: RowSummaryKind;
}

export interface KeptRowSummary {
  jsonl: string | null;
  summary: RowSummary;
}

export function rowSummaryKey(session: { serverId: string; name: string; outside?: unknown }): string {
  return `${session.serverId}::${session.name}${session.outside ? '::outside' : ''}`;
}

/**
 * Resumo vindo do retrato atual da sessão (pergunta > atividade em `working` > resposta em `idle`).
 * Textos vazios ou só com espaços são descartados para não apagar a segunda linha guardada.
 */
export function freshRowSummary(
  session: Pick<SessionInfo, 'state' | 'question' | 'label' | 'last_reply' | 'current_tool'>,
  options: { current_tool: boolean },
): RowSummary | null {
  const question = session.question?.trim();
  if (question) return { text: question, kind: 'question' };
  if (session.state === 'working') {
    const working = currentActivity(session, options)?.trim() || session.label?.trim();
    return working ? { text: working, kind: 'working' } : null;
  }
  if (session.state === 'idle') {
    const reply = session.last_reply?.trim();
    return reply ? { text: reply, kind: 'reply' } : null;
  }
  return null;
}

/**
 * A linha só troca quando há texto novo: no vão entre etapas ou estados (atividade some entre chamadas, turno começa
 * sem rótulo, parou e a resposta ainda não chegou) segura a anterior, para o card não encolher de 3 para 2 linhas.
 * Só conversa trocada (`/clear`, outro transcript) descarta a guardada; transcript desconhecido preserva o já visto.
 */
export function keepRowSummary(
  cache: Map<string, KeptRowSummary>,
  key: string,
  jsonl: string | null | undefined,
  fresh: RowSummary | null,
): RowSummary | null {
  const transcript = jsonl?.trim() || null;
  const previous = cache.get(key);
  if (transcript && previous?.jsonl && previous.jsonl !== transcript) {
    cache.delete(key);
  }
  if (fresh) {
    const seen = transcript ?? cache.get(key)?.jsonl ?? null;
    const current = cache.get(key);
    if (!current || current.jsonl !== seen || current.summary.text !== fresh.text || current.summary.kind !== fresh.kind) {
      cache.set(key, { jsonl: seen, summary: fresh });
    }
    return fresh;
  }
  return cache.get(key)?.summary ?? null;
}

/**
 * Remove do cache sessões encerradas em servidores que responderam nesta rodada; servidores fora do ar mantêm o cache
 * até voltarem.
 */
export function pruneRowSummaries(
  cache: Map<string, KeptRowSummary>,
  rows: readonly { serverId: string; name: string; outside?: unknown }[],
  answeredServerIds: ReadonlySet<string>,
): void {
  const live = new Set(rows.map(rowSummaryKey));
  for (const key of cache.keys()) {
    const sep = key.indexOf('::');
    const serverId = sep >= 0 ? key.slice(0, sep) : key;
    if (!live.has(key) && answeredServerIds.has(serverId)) cache.delete(key);
  }
}
