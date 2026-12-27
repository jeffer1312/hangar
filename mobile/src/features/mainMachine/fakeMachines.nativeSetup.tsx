import { vi } from 'vitest';
import { configureApi, _limparEsfriamentoParaTestes, _resetRotasForTests, type Server } from '@hangar/core';

/** O que cada máquina responde em `/api/main-machine`: o único dublê destes testes é a rede. */
export interface FakeMachine {
  choice: { main: string; apart: string[]; stamp: number; origin: string } | null;
  main_known?: boolean;
  steps?: Record<string, string>;
  error?: string | null;
  differences?: object[];
  conflicts?: object[];
  syncs?: object[];
  /** Recusa a gravação com este código. */
  refuse?: string;
  /** A gravação só responde quando isto resolve. */
  hold?: Promise<void>;
  /** Não aceita a senha do aparelho. */
  deny?: boolean;
  /** Não responde nunca. */
  hang?: boolean;
}
export interface FakeCall { machine: string; request: string; body: any }

export const STEPS_DONE = { settings: 'done', keys: 'done', rules: 'done' };
export const STEPS_WAITING = { settings: 'waiting', keys: 'waiting', rules: 'waiting' };

export function fakeNetwork(machines: Record<string, FakeMachine>, onPost: (machine: string, path: string, body: any) => void = () => {}) {
  const calls: FakeCall[] = [];
  _limparEsfriamentoParaTestes();
  _resetRotasForTests();
  configureApi({ getBaseUrl: () => 'https://active.test', getToken: () => 'active', origin: null, onUnauthorized: () => {}, createEventSource: vi.fn() });
  vi.stubGlobal('fetch', vi.fn<typeof fetch>(async (input, init) => {
    const url = new URL(String(input));
    const name = url.host.replace('.test', '');
    const machine = machines[name];
    const method = init?.method ?? 'GET';
    const body = init?.body ? JSON.parse(init.body as string) : undefined;
    calls.push({ machine: name, request: `${method} ${url.pathname}`, body });
    if (!machine) throw new TypeError('offline');
    if (machine.hang) return new Promise<Response>(() => {});
    if (method === 'PUT') await machine.hold;
    const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });
    if (machine.deny) return json({}, 401);
    if (url.pathname === '/api/peers') return json([]);
    if (!url.pathname.startsWith('/api/main-machine')) return json({}, 404);
    if (method === 'PUT') {
      if (machine.refuse) return json({ detail: { code: machine.refuse, params: {}, msg: machine.refuse } }, 500);
      machine.choice = { main: body.main, apart: body.apart, ...(body.version ?? { stamp: body.known + 1, origin: name }) };
    } else if (method === 'POST') onPost(name, url.pathname, body);
    if (/\/differences\/(sync|copy)$/.test(url.pathname)) return json({ id: 'sync-1' });
    const { choice, main_known = !!choice, steps = STEPS_DONE, error = null, differences = [], conflicts = [], syncs = [] } = machine;
    return json({ machine: name, choice, main_known, role: null, steps, synced_at: null, error, failures: [], conflicts, differences, syncs });
  }));
  return calls;
}

export const fakeServer = (id: string, extra: Partial<Server> = {}): Server => ({ id, label: id, baseUrl: `https://${id}.test`, token: `token-${id}`, ...extra });
