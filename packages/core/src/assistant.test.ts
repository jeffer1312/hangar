import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import { discoverAssistant } from './assistant';
import { _limparEsfriamentoParaTestes } from './esfriamento';
import type { Server } from './servers';

const server = (id: string, extra: Partial<Server> = {}): Server => ({ id, label: id, baseUrl: `https://${id}.test`, token: `token-${id}`, ...extra });
const status = (enabled: boolean, machine: string) => ({ enabled, machine, running: false,
  settings: { enabled, configured: false, times: ['08:00'], weekdays: [1], model: 'sonnet', budget_usd: 0.5, notes: [] } });

beforeEach(() => {
  _resetApiEnvForTests();
  _limparEsfriamentoParaTestes();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
});
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); });

it('acha a máquina ligada; a que falhou fica desconhecida, a antiga e a desligada não', async () => {
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
    const url = new URL(String(input instanceof Request ? input.url : input));
    expect(url.pathname).toBe('/api/assistant');
    if (url.hostname === 'down.test') throw new TypeError('fetch failed');
    if (url.hostname === 'broken.test') return new Response('{}', { status: 500 });
    if (url.hostname === 'old.test') return new Response('{"detail":"Not Found"}', { status: 404 });
    return new Response(JSON.stringify(status(url.hostname === 'owner.test', url.hostname)), { status: 200 });
  });
  const result = await discoverAssistant([server('down'), server('broken'), server('old'), server('off'), server('owner'),
    server('guest', { invite: true })]);
  expect(result.owner?.server.id).toBe('owner');
  expect(result.owner?.status.machine).toBe('owner.test');
  expect(result.unknown.map((s) => s.id)).toEqual(['down', 'broken']);
});

it('nenhuma ligada e todas responderam: sem dona e sem desconhecidas', async () => {
  vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response(JSON.stringify(status(false, 'x')), { status: 200 }));
  expect(await discoverAssistant([server('a'), server('b')])).toEqual({ owner: null, unknown: [] });
});
