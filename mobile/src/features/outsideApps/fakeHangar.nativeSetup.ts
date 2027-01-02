import { vi } from 'vitest';
import { configureApi, _limparEsfriamentoParaTestes, _resetRotasForTests, type ConnectedApp, type OutsideAppsView, type OutsideDeed, type Server } from '@hangar/core';

export const ADDRESS = 'https://casa.hangar.test/mcp/apps';
export const SERVER: Server = { id: 'casa', label: 'casa', baseUrl: 'https://casa.test', token: 't' };
export const MESA: Server = { id: 'mesa', label: 'mesa', baseUrl: 'https://mesa.test', token: 't2' };
/** O tamanho da página do servidor. */
const HISTORY_PAGE = 30;
/** O que cada máquina diz da principal. `apps` nulo: um Hangar sem a rota dos apps. */
export interface FakeMachine { main: string | null; off?: boolean; apps?: ConnectedApp[] | null }
/** Sem nome próprio, vale o do catálogo. */
export const MUSE: ConnectedApp = { id: 'muse-1', kind: 'muse', name: '', address: 'app:muse-1', last_seen: null, last_deed: null, notes: [], opened: [] };

/** O servidor dos apps de fora (a máquina `casa`): segura a leitura com `since` até a lista mudar, como o de verdade. A rede é o único dublê. */
export function fakeHangar(first: Partial<OutsideAppsView> = {}) {
  const hangar = {
    view: { rev: 1, address: ADDRESS, fault: false, window: null, requests: [], apps: [], ...first } as OutsideAppsView,
    /** Com mais de uma máquina, o que cada uma responde, pelo nome. */
    machines: {} as Record<string, FakeMachine>,
    /** `GET /?since=1`, `POST /window`… na ordem em que chegaram; os de outra máquina levam o nome dela na frente. */
    calls: [] as { request: string; body: unknown }[],
    /** O código com que a próxima leitura falha; 200 responde. */
    readStatus: 200,
    /** O código com que as gravações são recusadas; 200 grava. */
    writeStatus: 200,
    /** O motivo que vai com `writeStatus`. */
    writeCode: '',
    /** O que o app fez, da mais nova à mais velha; nulo: um Hangar sem a rota. */
    deeds: [] as OutsideDeed[] | null,
    /** O código com que a lista do que ele fez falha; 200 responde. */
    historyStatus: 200,
    /** Os próximos pedidos de abrir a entrada que valem, mas cuja resposta se perde. */
    lostOpens: 0,
    /** Os próximos pedidos de fechar a entrada que não chegam. */
    lostCloses: 0,
    change(part: Partial<OutsideAppsView>): void {
      hangar.view = { ...hangar.view, ...part, rev: hangar.view.rev + 1 };
      for (const wake of waiting.splice(0)) wake();
    },
    requests: (): string[] => hangar.calls.map((call) => call.request),
  };
  const waiting: (() => void)[] = [];
  const closed = new Set<string>();
  const lost = () => new TypeError('network');
  const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });
  _limparEsfriamentoParaTestes();
  _resetRotasForTests();
  configureApi({ getBaseUrl: () => SERVER.baseUrl, getToken: () => SERVER.token, origin: null, onUnauthorized: () => {}, createEventSource: vi.fn() });
  vi.stubGlobal('fetch', vi.fn<typeof fetch>(async (input, init) => {
    const url = new URL(String(input));
    const method = init?.method ?? 'GET';
    const name = url.host.replace('.test', '');
    const machine = hangar.machines[name];
    if (machine?.off) return json({}, 503);
    if (url.pathname === '/api/main-machine' && method === 'GET' && machine) {
      const choice = machine.main === null ? null : { main: machine.main, apart: [], stamp: 10, origin: 'casa' };
      return json({ machine: name, choice, main_known: choice !== null, steps: {} });
    }
    if (!url.pathname.startsWith('/api/outside-apps')) return json({}, 404);
    hangar.calls.push({ request: `${name === SERVER.id ? '' : `${name} `}${method} ${url.pathname.replace('/api/outside-apps', '') || '/'}${url.search}`, body: init?.body ? JSON.parse(String(init.body)) : undefined });
    if (name !== SERVER.id) return !machine?.apps ? json({}, 404) : json(method === 'GET' ? { ...hangar.view, apps: machine.apps } : { ok: true });
    if (method !== 'GET') {
      if (hangar.writeStatus !== 200) return json(hangar.writeCode ? { detail: { code: hangar.writeCode, params: {}, msg: hangar.writeCode } } : {}, hangar.writeStatus);
      const ending = url.pathname.split('/window/')[1];
      if (ending) {
        if (hangar.lostCloses > 0) { hangar.lostCloses -= 1; throw lost(); }
        closed.add(ending);
        if (hangar.view.window?.id === ending) hangar.change({ window: null });
      } else if (url.pathname.endsWith('/window')) {
        const { app, id } = JSON.parse(String(init?.body)) as { app: string; id: string };
        if (closed.has(id)) return json({ code: 'outside_app_window_closed' }, 409);
        hangar.change({ window: { id, kind: app, stage: 'waiting', expires_at: 9_999_999_999 } });
        if (hangar.lostOpens > 0) { hangar.lostOpens -= 1; throw lost(); }
      }
      return json({ ok: true });
    }
    if (url.pathname.endsWith('/history')) {
      if (!hangar.deeds || hangar.historyStatus !== 200) return json({}, hangar.deeds ? hangar.historyStatus : 404);
      const before = Number(url.searchParams.get('before') ?? Infinity);
      const rest = hangar.deeds.filter((deed) => deed.id < before);
      return json({ items: rest.slice(0, HISTORY_PAGE), more: rest.length > HISTORY_PAGE });
    }
    if (hangar.readStatus === 200 && url.searchParams.get('since') === String(hangar.view.rev)) {
      await new Promise<void>((resolve, reject) => {
        waiting.push(resolve);
        init?.signal?.addEventListener('abort', () => reject(new DOMException('aborted', 'AbortError')), { once: true });
      });
    }
    return hangar.readStatus === 200 ? json(hangar.view) : json({}, hangar.readStatus);
  }));
  return hangar;
}
