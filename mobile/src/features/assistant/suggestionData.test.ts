import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vitest';
import { configureApi, type Server } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';
import { loadAccounts, loadModels, modelsKey } from './suggestionData';

const server: Server = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' };
let routes: Record<string, () => Response>;
let fetchMock: MockInstance<typeof globalThis.fetch>;

beforeEach(() => {
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => server.baseUrl, getToken: () => server.token, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  routes = {};
  fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url) => {
    const route = routes[new URL(String(url)).pathname];
    if (!route) throw new Error(`Rota inesperada: ${String(url)}`);
    return route();
  });
});
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); });

it('cota com corpo que não vira JSON não derruba a lista de contas: ela vem sem o número', async () => {
  routes['/api/claude-configs'] = () => new Response(JSON.stringify([{ path: '/h/.claude-x', label: 'Felizardo', active: true }]), { status: 200 });
  routes['/api/cotas'] = () => new Response('[{"cred', { status: 200 });
  expect(await loadAccounts(server, 'claude')).toEqual([{ id: '/h/.claude-x', label: 'Felizardo', usedPct: null }]);
});

it('os modelos são os da conta da frase: config_dir no Claude, codex_account no Codex; a conta entra na chave', async () => {
  routes['/api/model-options'] = () => new Response(JSON.stringify({ kind: 'picker', reduced: false, models: [] }), { status: 200 });
  await loadModels(server, 'claude', '/h/.claude-b');
  await loadModels(server, 'codex', 'work');
  await loadModels(server, 'claude', null);
  const queries = fetchMock.mock.calls.map(([url]) => Object.fromEntries(new URL(String(url)).searchParams));
  expect(queries).toEqual([{ provider: 'claude', config_dir: '/h/.claude-b' }, { provider: 'codex', codex_account: 'work' }, { provider: 'claude' }]);
  expect(modelsKey(server, 'codex', 'work')).not.toBe(modelsKey(server, 'codex', 'home'));
});
