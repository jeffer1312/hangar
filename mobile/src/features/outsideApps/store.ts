import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { comTeto, errorClass, isMissingRoute, readOutsideApps, readOutsideHistory, registrarDiag, type ConnectedApp, type OutsideAppsView, type OutsideHistory, type Server } from '@hangar/core';
import { keptGet, keptSet, serverScope, useKept, useKeptPage } from '../config/keptState';
import { freshHistory, olderHistory } from './model';

type Keys = (field: string) => string;
/** `outdated`: o servidor é de antes desta tela. */
export type OutsideFailure = '' | 'outdated' | 'failed';

/** O servidor segura a leitura por até 8 s; além disto, a conexão morreu calada. */
const READ_MS = 20_000;
export const RETRY_MS = 3_000;

// A leitura que espera mudança e a que segue um toque correm juntas: a que começou antes não cobre a mais nova.
const order = new Map<string, { started: number; applied: number }>();

export async function readNow(server: Server, k: Keys, since?: number, signal?: AbortSignal): Promise<OutsideAppsView> {
  const key = k('view');
  const turn = order.get(key) ?? { started: 0, applied: 0 };
  order.set(key, turn);
  const mine = ++turn.started;
  const view = await readOutsideApps(server, since, comTeto(signal, READ_MS));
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
        since = (await readNow(server, k, since, stop.signal)).rev;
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

const HISTORY_MS = 8_000;

/** A mais nova primeiro. Chegou mais de uma página desde a última leitura: busca até encostar no que já se tinha. */
async function readNewest(server: Server, app: string, known: number | undefined, signal: AbortSignal): Promise<OutsideHistory> {
  let history = await readOutsideHistory(server, app, undefined, comTeto(signal, HISTORY_MS));
  for (let end = history.items.at(-1); known !== undefined && history.more && end && end.id > known;) {
    history = olderHistory(history, await readOutsideHistory(server, app, end.id, comTeto(signal, HISTORY_MS)));
    const next = history.items.at(-1);
    if (next === end) break;
    end = next;
  }
  return history;
}

/** `missing`: o servidor não tem a rota. `older`: falhou a página mais antiga, e não a leitura. */
export type HistoryFailure = '' | 'missing' | 'failed' | 'older';

/** O que o app fez: relê a cada `rev` da vista, sem perder as páginas já abertas. */
export function useOutsideHistory(server: Server, app: string, k: Keys, rev: number, live: boolean) {
  const key = k(`history:${app}`);
  const [history] = useKept<OutsideHistory | null>(key, null);
  const [failure, setFailure] = useState<HistoryFailure>('');
  const [reading, setReading] = useState(false);
  const [round, setRound] = useState(0);
  useEffect(() => {
    if (!live) return;
    const stop = new AbortController();
    readNewest(server, app, keptGet<OutsideHistory | null>(key, null)?.items[0]?.id, stop.signal).then((fresh) => {
      if (stop.signal.aborted) return;
      keptSet<OutsideHistory | null>(key, (known) => freshHistory(known, fresh), null);
      setFailure((now) => (now === 'older' ? now : ''));
    }, (e: unknown) => { if (!stop.signal.aborted) setFailure(isMissingRoute(e) ? 'missing' : 'failed'); });
    return () => stop.abort();
  }, [server, app, key, rev, live, round]);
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
  const retry = () => { if (failure === 'older') void older(); else { setFailure(''); setRound((n) => n + 1); } };
  return { history, failure, reading, older, retry };
}

export interface StrayApp { server: Server; app: ConnectedApp }
const NO_APPS: Readonly<Record<string, readonly ConnectedApp[]>> = {};

/** Os que ficaram ligados a uma máquina que não é a principal. Cada uma é lida uma vez; trocada a principal, de novo. */
export function useStrayApps(others: readonly Server[], main: string): { strays: StrayApp[]; forget: (stray: StrayApp) => void } {
  const [apps, setApps] = useState(NO_APPS);
  const round = useRef({ main, asked: new Set<string>() });
  useEffect(() => {
    if (round.current.main !== main) { round.current = { main, asked: new Set() }; setApps(NO_APPS); }
    const now = round.current;
    for (const server of others) {
      if (now.asked.has(server.id)) continue;
      now.asked.add(server.id);
      readOutsideApps(server).then((view) => { if (round.current === now) setApps((all) => ({ ...all, [server.id]: view.apps })); }, (e: unknown) => {
        registrarDiag({ evento: 'outside_apps.stray_read_failed', nivel: 'aviso', codigo: 'outside_apps_stray_read_failed', classe: errorClass(e) }, server.baseUrl);
      });
    }
  }, [others, main]);
  const strays = useMemo(() => others.flatMap((server) => (apps[server.id] ?? []).map((app) => ({ server, app }))), [others, apps]);
  const forget = useCallback(({ server, app }: StrayApp) => setApps((all) => ({ ...all, [server.id]: (all[server.id] ?? []).filter((one) => one.id !== app.id) })), []);
  return { strays, forget };
}
