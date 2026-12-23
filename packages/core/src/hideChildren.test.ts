import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import { _limparEsfriamentoParaTestes } from './esfriamento';
import { parseHideChildren, putHideChildren } from './hideChildren';
import type { Server } from './servers';

const server: Server = { id: 'pc', label: 'pc', baseUrl: 'https://pc.test', token: 'token-pc' };
const fetchMock = vi.fn<typeof fetch>();

beforeEach(() => {
  _limparEsfriamentoParaTestes();
  fetchMock.mockReset();
  vi.stubGlobal('fetch', fetchMock);
  configureApi({ getBaseUrl: () => 'https://active.test', getToken: () => 'active-token', origin: null, onUnauthorized: () => {}, createEventSource: vi.fn() });
});
afterEach(() => { vi.unstubAllGlobals(); _resetApiEnvForTests(); });

it('saves the choice on the given machine and returns the one in force', async () => {
  fetchMock.mockImplementation(async () => new Response(JSON.stringify({ configured: true, enabled: true, stamp: 901 }), { status: 200 }));
  await expect(putHideChildren(server, true, { known: 900 })).resolves.toEqual({ configured: true, enabled: true, stamp: 901 });
  const put = fetchMock.mock.calls.find(([, init]) => init?.method === 'PUT')!;
  expect(String(put[0])).toBe('https://pc.test/api/hide-children');
  expect(JSON.parse(put[1]?.body as string)).toEqual({ enabled: true, if_absent: false, known: 900 });
});

it('ignores an event it cannot read', () => {
  expect(parseHideChildren('{"configured":true,"enabled":true,"stamp":5}')).toEqual({ configured: true, enabled: true, stamp: 5 });
  for (const bad of ['{', 'null', '{"configured":true,"enabled":"sim","stamp":5}', '{"configured":true,"enabled":true}']) {
    expect(parseHideChildren(bad)).toBeNull();
  }
});
