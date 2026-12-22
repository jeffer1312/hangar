import { isInternalCoordReply, stripCoordReplyPrefix } from './coordination';
import { currentActivity, shownState } from './format';
import * as m from './paraglide/messages';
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

export interface RowSummaryOptions {
  current_tool: boolean;
  /** Beta "Nova coordenação" ligado no servidor da sessão. */
  coordination?: boolean;
  /** Filhas ligadas a esta sessão que ainda trabalham ou esperam resposta. */
  waitingChildren?: number;
}

export function rowSummaryKey(session: { serverId: string; name: string; outside?: unknown }): string {
  return `${session.serverId}::${session.name}${session.outside ? '::outside' : ''}`;
}

/**
 * Resumo vindo do retrato atual da sessão (pergunta > atividade em `working` > resposta em `idle`).
 * Textos vazios ou só com espaços são descartados para não apagar a segunda linha guardada.
 */
export function freshRowSummary(
  session: Pick<SessionInfo, 'state' | 'question' | 'label' | 'last_reply' | 'current_tool'> & Partial<Pick<SessionInfo, 'awaiting_reply'>>,
  options: RowSummaryOptions,
): RowSummary | null {
  const question = session.question?.trim();
  if (question) return { text: question, kind: 'question' };
  if (session.state === 'working') {
    const working = currentActivity(session, options)?.trim() || session.label?.trim();
    return working ? { text: working, kind: 'working' } : null;
  }
  if (session.state === 'idle') {
    const waiting = options.coordination && shownState(session) === 'idle' ? options.waitingChildren ?? 0 : 0;
    if (waiting > 0) {
      return { text: waiting === 1 ? m.coord_row_waiting_one() : m.coord_row_waiting_many({ n: waiting }), kind: 'working' };
    }
    const raw = session.last_reply?.trim();
    if (raw && !options.coordination && isInternalCoordReply(raw)) return null;
    const reply = raw && options.coordination ? stripCoordReplyPrefix(raw).trim() : raw;
    return reply ? { text: reply, kind: 'reply' } : null;
  }
  return null;
}

function conversationReset(
  previous: KeptRowSummary | undefined,
  transcript: string | null,
  tracked: boolean | undefined,
): boolean {
  if (!previous?.jsonl) return false;
  if (transcript && previous.jsonl !== transcript) return true;
  // `/clear` no Antigravity volta a sessão para `Opening` (`jsonl: null, tracked: false`).
  return transcript === null && tracked === false;
}

/**
 * Consulta somente-leitura para uso durante o render: nunca muta o cache.
 */
export function readRowSummary(
  cache: ReadonlyMap<string, KeptRowSummary>,
  key: string,
  jsonl: string | null | undefined,
  fresh: RowSummary | null,
  tracked?: boolean,
): RowSummary | null {
  if (fresh) return fresh;
  const transcript = jsonl?.trim() || null;
  const previous = cache.get(key);
  if (!previous || conversationReset(previous, transcript, tracked)) return null;
  return previous.summary;
}

/**
 * A linha só troca quando há texto novo: no vão entre etapas ou estados (atividade some entre chamadas, turno começa
 * sem rótulo, parou e a resposta ainda não chegou) segura a anterior, para o card não encolher e voltar a crescer.
 * Conversa trocada (outro transcript ou `/clear` com `jsonl: null` e `tracked: false`) descarta a guardada;
 * transcript desconhecido sem `tracked: false` preserva o já visto.
 */
export function keepRowSummary(
  cache: Map<string, KeptRowSummary>,
  key: string,
  jsonl: string | null | undefined,
  fresh: RowSummary | null,
  tracked?: boolean,
): RowSummary | null {
  const transcript = jsonl?.trim() || null;
  const previous = cache.get(key);
  if (conversationReset(previous, transcript, tracked)) {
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
  const existing = cache.get(key);
  if (existing && transcript && existing.jsonl === null) {
    cache.set(key, { jsonl: transcript, summary: existing.summary });
  }
  return existing?.summary ?? null;
}

/**
 * Remove do cache sessões encerradas em servidores que responderam nesta rodada e sessões de servidores removidos;
 * servidores temporariamente fora do ar mantêm o cache até voltarem.
 */
export function pruneRowSummaries(
  cache: Map<string, KeptRowSummary>,
  rows: readonly { serverId: string; name: string; outside?: unknown }[],
  answeredServerIds: ReadonlySet<string>,
  knownServerIds?: ReadonlySet<string>,
): void {
  const live = new Set(rows.map(rowSummaryKey));
  for (const key of cache.keys()) {
    const sep = key.indexOf('::');
    const serverId = sep >= 0 ? key.slice(0, sep) : key;
    const removedServer = knownServerIds !== undefined && !knownServerIds.has(serverId);
    if (!live.has(key) && (answeredServerIds.has(serverId) || removedServer)) cache.delete(key);
  }
}
