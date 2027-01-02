import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  closeOutsideWindow, errorClass, freshHistory, isMissingRoute, machineUnanswered, olderHistory, readOutsideApps, readOutsideHistory, registrarDiag,
  type ConnectedApp, type MainMachineReads, type OutsideAppsView, type OutsideHistory, type Server,
} from '@hangar/core';
import { keptGet, keptSet, serverScope, useKept, useKeptPage } from '../config/keptState';

type Keys = (field: string) => string;
/** `outdated`: o servidor é de antes desta tela. */
export type OutsideFailure = '' | 'outdated' | 'failed';

export const RETRY_MS = 3_000;

// A leitura que espera mudança e a que segue um toque correm juntas: a que começou antes não cobre a mais nova.
const order = new Map<string, { started: number; applied: number }>();

export async function readNow(server: Server, k: Keys, since?: number, signal?: AbortSignal): Promise<OutsideAppsView> {
  const key = k('view');
  const turn = order.get(key) ?? { started: 0, applied: 0 };
  order.set(key, turn);
  const mine = ++turn.started;
  const view = await readOutsideApps(server, since, signal);
  if (mine > turn.applied) {
    turn.applied = mine;
    keptSet<OutsideAppsView | null>(key, view);
    keptSet<OutsideFailure>(k('failure'), '');
  }
  return view;
}

const pause = (ms: number, signal: AbortSignal) => new Promise<void>((resolve) => {
  const end = () => { clearTimeout(timer); signal.removeEventListener('abort', end); resolve(); };
  const timer = setTimeout(end, ms);
  signal.addEventListener('abort', end);
});

/** Lê e fica esperando mudança até o retorno ser chamado. */
export function watchOutsideApps(server: Server, k: Keys): () => void {
  const stop = new AbortController();
  void (async () => {
    let since: number | undefined;
    let missed = 0;
    while (!stop.signal.aborted) {
      try {
        const { rev } = await readNow(server, k, since, stop.signal);
        // A descartada por ter começado antes não mudou a tela: a espera continua do que está à vista.
        since = keptGet<OutsideAppsView | null>(k('view'), null)?.rev ?? rev;
        missed = 0;
      } catch (e) {
        if (stop.signal.aborted) return;
        if (isMissingRoute(e)) { keptSet<OutsideFailure>(k('failure'), 'outdated'); return; }
        missed += 1;
        // Uma falha só, com a lista à vista, é a rede voltando do segundo plano.
        if (missed > 1 || keptGet<OutsideAppsView | null>(k('view'), null) === null) keptSet<OutsideFailure>(k('failure'), 'failed');
        await pause(RETRY_MS, stop.signal);
      }
    }
  })();
  return () => stop.abort();
}

export function useOutsideApps(server: Server, live: boolean) {
  const k = useKeptPage('outside_apps', serverScope(server));
  const [view] = useKept<OutsideAppsView | null>(k('view'), null);
  const [failure, setFailure] = useKept<OutsideFailure>(k('failure'), '');
  const [round, setRound] = useState(0);
  useEffect(() => (live ? watchOutsideApps(server, k) : undefined), [server, k, live, round]);
  const refresh = useCallback(async () => { await readNow(server, k); }, [server, k]);
  const retry = useCallback(() => { setFailure(''); setRound((n) => n + 1); }, [setFailure]);
  return { k, view, failure, refresh, retry };
}

const unanswered = (e: unknown): boolean => (e as { status?: number } | null)?.status === undefined || machineUnanswered(e);

const CLOSE_AGAIN_MS = [1_000, 3_000, 8_000];
/** Fecha a entrada sem segurar a tela. Sem resposta, insiste: aberta, ela deixaria alguém entrar sem ninguém olhando. */
export async function closeWindow(server: Server, window: string): Promise<void> {
  for (const wait of [...CLOSE_AGAIN_MS, null]) {
    try { await closeOutsideWindow(server, window); return; } catch (e) {
      if (wait === null || !unanswered(e)) {
        registrarDiag({ evento: 'outside_apps.close_failed', nivel: 'aviso', codigo: 'outside_apps_close_failed', classe: errorClass(e) }, server.baseUrl);
        return;
      }
      await new Promise<void>((resolve) => { setTimeout(resolve, wait); });
    }
  }
}

/** A mais nova primeiro. Chegou mais de uma página desde a última leitura: busca até encostar no que já se tinha. */
async function readNewest(server: Server, app: string, known: number | undefined, signal: AbortSignal): Promise<OutsideHistory> {
  let history = await readOutsideHistory(server, app, undefined, signal);
  for (let end = history.items.at(-1); known !== undefined && history.more && end && end.id > known;) {
    history = olderHistory(history, await readOutsideHistory(server, app, end.id, signal));
    const next = history.items.at(-1);
    if (next === end) break;
    end = next;
  }
  return history;
}

/** `missing`: o servidor não tem a rota. `older`: falhou a página mais antiga, e não a leitura. */
export type HistoryFailure = '' | 'missing' | 'failed' | 'older';

/** O que o app fez: relê quando `lastDeed` muda, sem perder as páginas já abertas. */
export function useOutsideHistory(server: Server, app: string, k: Keys, lastDeed: number | null, live: boolean) {
  const key = k(`history:${app}`);
  const [history] = useKept<OutsideHistory | null>(key, null);
  const [failure, setFailure] = useState<HistoryFailure>('');
  const [reading, setReading] = useState(false);
  const [round, setRound] = useState(0);
  const read = useRef<number | null | undefined>(undefined);
  useEffect(() => {
    if (!live || read.current === lastDeed) return;
    const stop = new AbortController();
    readNewest(server, app, keptGet<OutsideHistory | null>(key, null)?.items[0]?.id, stop.signal).then((fresh) => {
      if (stop.signal.aborted) return;
      read.current = lastDeed;
      keptSet<OutsideHistory | null>(key, (known) => freshHistory(known, fresh), null);
      setFailure((now) => (now === 'older' ? now : ''));
    }, (e: unknown) => { if (!stop.signal.aborted) setFailure(isMissingRoute(e) ? 'missing' : 'failed'); });
    return () => stop.abort();
  }, [server, app, key, lastDeed, live, round]);
  const older = async () => {
    const end = keptGet<OutsideHistory | null>(key, null)?.items.at(-1);
    if (!end || reading) return;
    setReading(true);
    setFailure('');
    try {
      const page = await readOutsideHistory(server, app, end.id);
      keptSet<OutsideHistory | null>(key, (known) => known && olderHistory(known, page), null);
    } catch { setFailure('older'); } finally { setReading(false); }
  };
  const retry = () => { if (failure === 'older') void older(); else { read.current = undefined; setFailure(''); setRound((n) => n + 1); } };
  return { history, failure, reading, older, retry };
}

export interface StrayApp { server: Server; app: ConnectedApp }
const NO_APPS: Readonly<Record<string, readonly ConnectedApp[]>> = {};

/** Os que ficaram ligados a uma máquina que não é a principal. Cada uma é lida uma vez; na volta da que caiu, ou trocada a principal, de novo.
 *  `others` nulo: ainda não se sabe quais são. */
export function useStrayApps(others: readonly Server[] | null, reads: MainMachineReads, main: string): { strays: StrayApp[]; forget: (stray: StrayApp) => void } {
  const [apps, setApps] = useState(NO_APPS);
  const round = useRef({ main, asked: new Set<string>() });
  useEffect(() => {
    if (round.current.main !== main) { round.current = { main, asked: new Set() }; setApps(NO_APPS); }
    const now = round.current;
    for (const server of others ?? []) {
      if (reads[server.id]?.state !== 'ok') { now.asked.delete(server.id); continue; }
      if (now.asked.has(server.id)) continue;
      now.asked.add(server.id);
      readOutsideApps(server).then((view) => { if (round.current === now) setApps((all) => ({ ...all, [server.id]: view.apps })); }, (e: unknown) => {
        if (unanswered(e)) now.asked.delete(server.id);
        registrarDiag({ evento: 'outside_apps.stray_read_failed', nivel: 'aviso', codigo: 'outside_apps_stray_read_failed', classe: errorClass(e) }, server.baseUrl);
      });
    }
  }, [others, reads, main]);
  const strays = useMemo(() => (others ?? []).flatMap((server) => (apps[server.id] ?? []).map((app) => ({ server, app }))), [others, apps]);
  const forget = useCallback(({ server, app }: StrayApp) => setApps((all) => ({ ...all, [server.id]: (all[server.id] ?? []).filter((one) => one.id !== app.id) })), []);
  return { strays, forget };
}

/** Uma falta de resposta isolada não vale como máquina desligada: fica a leitura boa de antes até a segunda seguida. */
export function useSteadyReads(reads: MainMachineReads): MainMachineReads {
  const [seen, setSeen] = useState({ reads, steady: reads });
  if (seen.reads === reads) return seen.steady;
  const steady = Object.fromEntries(Object.entries(reads).map(([id, read]) => {
    const before = seen.reads[id];
    return [id, read === before ? seen.steady[id] : read.state === 'offline' && before?.state === 'ok' ? before : read];
  }));
  setSeen({ reads, steady });
  return steady;
}
