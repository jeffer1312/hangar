import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vitest';
import { configureApi, type Server } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';
import { _limparEsfriamentoParaTestes } from '../../../../packages/core/src/esfriamento';
import * as m from '@hangar/core/src/paraglide/messages';
import { checkTypedFolder, loadAccounts, loadModels, loadProjects, modelsKey, typedFolder } from './suggestionData';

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

it('caminho digitado: só ~, ~/, absoluto e disco do Windows; o resto é busca', () => {
  expect(['~', '~/x', '/srv', 'C:\\proj\\app', '~outro', 'hangar'].map(typedFolder)).toEqual(['~', '~/x', '/srv', 'C:\\proj\\app', null, null]);
});

it('o caminho digitado vai à raiz que o contém; só o 404 é "não existe", e o ~ é tentado raiz a raiz', async () => {
  const scans: string[] = [];
  fetchMock.mockImplementation(async (url) => {
    const u = new URL(String(url));
    scans.push(u.search);
    const root = u.searchParams.get('root');
    if (u.searchParams.get('path') === '/srv/novo') return new Response(JSON.stringify({ detail: 'path not found' }), { status: 404 });
    if (u.searchParams.get('path') === '/srv/trancada') return new Response(JSON.stringify({ detail: 'sem permissão' }), { status: 500 });
    if (root === '/home/j/sistemas' && u.searchParams.get('path') === '~/estudos') return new Response(JSON.stringify({ detail: 'escapes' }), { status: 400 });
    // O servidor devolve a pasta resolvida (sem barra final, no Windows com a grafia dele): só a do ~ substitui a digitada.
    const resolved = u.searchParams.get('path') === '~/estudos' ? '/home/j/estudos' : u.searchParams.get('path')?.replace(/[\\/]+$/, '').toLowerCase();
    return new Response(JSON.stringify({ entries: [], error: null, path: resolved }), { status: 200 });
  });
  expect(await checkTypedFolder(server, 'C:\\Proj\\App\\', ['C:\\proj'])).toEqual({ state: 'use', path: 'C:\\Proj\\App\\' });
  expect(await checkTypedFolder(server, '/srv/novo', ['/srv'])).toEqual({ state: 'missing' });
  expect((await checkTypedFolder(server, '/srv/trancada', ['/srv'])).state).toBe('failed');
  expect(await checkTypedFolder(server, '/etc', ['/srv'])).toEqual({ state: 'outside' });
  expect(await checkTypedFolder(server, '~/estudos', ['/home/j/sistemas', '/home/j'])).toEqual({ state: 'use', path: '/home/j/estudos' });
});

it('o prazo estourado diz que a máquina não respondeu; o cancelamento de quem chama sobe; o ~ sem a pasta aberta é servidor antigo', async () => {
  // O prazo é o AbortSignal.timeout trocado por um sinal que o teste dispara: sem esperar o relógio.
  const teto = new AbortController();
  vi.spyOn(AbortSignal, 'timeout').mockReturnValue(teto.signal);
  fetchMock.mockImplementation((url, init) => {
    // Como o fetch real: sinal já disparado não chega a pedir.
    if (init?.signal?.aborted) return Promise.reject(new DOMException('aborted', 'AbortError'));
    if (new URL(String(url)).searchParams.get('path') !== '/srv/lenta') return Promise.resolve(new Response(JSON.stringify({ entries: [], error: null }), { status: 200 }));
    return new Promise((_, reject) => init?.signal?.addEventListener('abort', () => reject(new DOMException('signal timed out', 'TimeoutError'))));
  });
  expect(await checkTypedFolder(server, '~/x', ['/home/j'])).toEqual({ state: 'failed', error: m.assistant_suggest_path_server_old() });
  const gone = new AbortController();
  gone.abort();
  await expect(checkTypedFolder(server, '/srv/x', ['/srv'], gone.signal)).rejects.toBeDefined();
  const slow = checkTypedFolder(server, '/srv/lenta', ['/srv']);
  teto.abort(new DOMException('signal timed out', 'TimeoutError'));
  try {
    expect(await slow).toEqual({ state: 'failed', error: m.assistant_suggest_path_timeout() });
  } finally {
    // O prazo estourado esfria a máquina, como no uso real: o teste seguinte começa com ela de volta.
    _limparEsfriamentoParaTestes();
  }
});

it('raiz que não lê aparece no erro dos projetos, e a leitura das raízes que falha não vira lista vazia', async () => {
  routes['/api/fs/roots'] = () => new Response(JSON.stringify([{ name: 'a', path: '/a' }, { name: 'b', path: '/b' }]), { status: 200 });
  routes['/api/fs/scan'] = () => new Response(JSON.stringify({ entries: [{ name: 'x', path: '/a/x', is_git: false, has_claude_md: false }], error: null }), { status: 200 });
  fetchMock.mockImplementation(async (url) => {
    const u = new URL(String(url));
    if (u.pathname === '/api/fs/scan' && u.searchParams.get('root') === '/b') return new Response('{}', { status: 500 });
    return routes[u.pathname]();
  });
  const projects = await loadProjects(server);
  expect(projects.folders).toEqual(['/a/x']);
  expect(projects.error).toContain('/b');
  fetchMock.mockImplementation(async () => new Response('{}', { status: 500 }));
  await expect(loadProjects(server)).rejects.toBeTruthy();
});
