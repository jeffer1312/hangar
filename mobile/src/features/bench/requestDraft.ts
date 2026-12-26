import { useCallback, useEffect, useMemo } from 'react';
import {
  benchDraftConflict, benchRequestFailure, getBenchAgents, getBenchDraft, saveBenchRequestDraft, type BenchAgentEntry, type BenchDraft, type BenchRequestDraft, type Server,
} from '@hangar/core';
import { prefs } from '../../stores/prefs';
import { keptGet, keptSet, serverScope, useKept, useKeptPage } from '../config/keptState';
import type { Load } from './BenchParts';
import { useLoad } from './benchLoad';

// O rascunho do pedido mora no servidor e vale em todo aparelho. Aqui fica o que a pessoa mudou e ainda não gravou.
interface Pending {
  /** O que o servidor tem, com a revisão sobre a qual gravar. */
  base: BenchDraft | null;
  mine: BenchRequestDraft | null;
  edits: number;
  saved: number;
  /** Os agentes criados aqui, que a lista lida ainda não traz. */
  made: BenchAgentEntry[];
  error: string | null;
}
const EMPTY: Pending = { base: null, mine: null, edits: 0, saved: 0, made: [], error: null };
const SAVE_AFTER_MS = 600;
const CONFLICT_TRIES = 3;
const timers = new Map<string, ReturnType<typeof setTimeout>>();
const saving = new Map<string, Promise<BenchDraft>>();

const read = (key: string) => keptGet<Pending>(key, EMPTY);
const patch = (key: string, next: (prev: Pending) => Pending) => keptSet<Pending>(key, next, EMPTY);

// O que ainda não chegou ao servidor fica também no aparelho: o ditado apaga o áudio contando com o texto.
const localKey = (server: Server) => `bench.draft.v1:${server.id}`;
function keepLocally(server: Server, key: string): boolean {
  const { mine, edits, saved } = read(key);
  try {
    if (mine && edits !== saved) prefs.set(localKey(server), JSON.stringify(mine));
    else prefs.remove(localKey(server));
    return true;
  } catch { return false; }
}
function storedLocally(server: Server): BenchRequestDraft | null {
  try {
    const stored: Partial<BenchRequestDraft> | null = JSON.parse(prefs.getString(localKey(server)) ?? 'null');
    return typeof stored?.text === 'string' && Array.isArray(stored.files) && Array.isArray(stored.competitors) ? stored as BenchRequestDraft : null;
  } catch { return null; }
}

async function save(server: Server, key: string): Promise<BenchDraft> {
  for (let conflicts = 0; ;) {
    const { base, mine, edits, saved } = read(key);
    if (!base || !mine) throw new Error('bench_draft_unread');
    if (saved === edits) return base;
    try {
      const next = await saveBenchRequestDraft(server, base.revision, mine);
      patch(key, (prev) => ({ ...prev, base: next, saved: edits, error: null }));
      if (read(key).base === next) keepLocally(server, key);
      // A troca de servidor zerou a página: a cópia só sai se for o que acabou de ser gravado.
      else if (prefs.getString(localKey(server)) === JSON.stringify(mine)) prefs.remove(localKey(server));
    } catch (e) {
      // Outro aparelho gravou antes: esta escolha vai por cima da versão nova.
      const now = benchDraftConflict(e);
      if (now && conflicts < CONFLICT_TRIES) {
        conflicts += 1;
        patch(key, (prev) => ({ ...prev, base: now }));
        continue;
      }
      patch(key, (prev) => ({ ...prev, error: benchRequestFailure(e).text }));
      throw e;
    }
  }
}

/** Grava o que falta e devolve o rascunho gravado; uma gravação por vez. */
function flush(server: Server, key: string): Promise<BenchDraft> {
  clearTimeout(timers.get(key));
  timers.delete(key);
  const going = saving.get(key);
  if (going) return going;
  const next = save(server, key).finally(() => saving.delete(key));
  saving.set(key, next);
  return next;
}
// A falha já fica guardada em `error`, que a tela mostra.
const flushQuietly = (server: Server, key: string) => void flush(server, key).catch(() => {});

export interface RequestDraft {
  load: Load<BenchAgentEntry[]>;
  retry: () => void;
  /** `null` até a primeira leitura. */
  draft: BenchDraft | null;
  roster: BenchAgentEntry[];
  error: string | null;
  /** Falso = a mudança não entrou no rascunho ou só existe na memória. */
  edit: (change: (draft: BenchRequestDraft) => BenchRequestDraft) => boolean;
  learn: (agent: BenchAgentEntry) => void;
  flush: () => Promise<BenchDraft>;
}

const merged = ({ base, mine }: Pending): BenchDraft | null => (base && mine ? { ...base, request: mine } : null);

export function useRequestDraft(server: Server): RequestDraft {
  const key = useKeptPage('bench', serverScope(server))('request-draft');
  const [state] = useKept<Pending>(key, EMPTY);
  const [load, retry] = useLoad<BenchAgentEntry[]>(async () => {
    const [draft, roster] = await Promise.all([getBenchDraft(server), getBenchAgents(server)]);
    // O que ainda não foi gravado aqui não se perde para a leitura, nem o que se gravou enquanto ela vinha.
    patch(key, (prev) => (prev.base && draft.revision < prev.base.revision ? prev : prev.edits === prev.saved ? { ...prev, base: draft, mine: draft.request, error: null } : { ...prev, base: draft }));
    // O app fechou antes de gravar: o que ficou no aparelho vai por cima, como a mudança feita agora iria.
    const { base, edits } = read(key);
    const local = base && !edits ? storedLocally(server) : null;
    if (local) {
      patch(key, (prev) => ({ ...prev, mine: local, edits: prev.edits + 1 }));
      flushQuietly(server, key);
    }
    return roster;
  }, `${server.id}|${server.baseUrl}`, { failure: (e) => benchRequestFailure(e).text });
  useEffect(() => () => { if (timers.has(key)) flushQuietly(server, key); }, [server, key]);
  const roster = useMemo(() => {
    const known = load.kind === 'ok' ? load.data : [];
    return [...known, ...state.made.filter((x) => !known.some((y) => y.id === x.id))];
  }, [load, state.made]);
  return {
    load, retry, roster, draft: useMemo(() => merged(state), [state]), error: state.error,
    edit: useCallback((change) => {
      const before = read(key).edits;
      patch(key, (prev) => (prev.mine ? { ...prev, mine: change(prev.mine), edits: prev.edits + 1 } : prev));
      clearTimeout(timers.get(key));
      timers.set(key, setTimeout(() => flushQuietly(server, key), SAVE_AFTER_MS));
      return read(key).edits !== before && keepLocally(server, key);
    }, [server, key]),
    learn: useCallback((agent) => patch(key, (prev) => ({ ...prev, made: [...prev.made.filter((x) => x.id !== agent.id), agent] })), [key]),
    flush: useCallback(() => flush(server, key), [server, key]),
  };
}
