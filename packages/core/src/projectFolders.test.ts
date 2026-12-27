import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { listFolderForServer, projectFoldersForServer, removeRootForServer } from './api';
import { _resetApiEnvForTests, configureApi } from './apiEnv';

const server = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' };

beforeEach(() => {
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
});
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); });

it('lê, navega e tira uma pasta pelo texto gravado, com o caminho escapado', async () => {
  const folders = { listed: [], found: [] };
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => Response.json(folders));
  expect(await projectFoldersForServer(server)).toEqual(folders);
  await removeRootForServer(server, { entry: '~/a & b', path: '/h/a & b' });
  await listFolderForServer(server, '~/Área');
  const calls = fetch.mock.calls.map(([url, init]) => ({ url: new URL(String(url)), method: init?.method ?? 'GET' }));
  expect(calls.map(({ url, method }) => `${method} ${url.pathname}`)).toEqual(['GET /api/fs/project-folders', 'DELETE /api/fs/roots', 'GET /api/fs/list']);
  expect(Object.fromEntries(calls[1].url.searchParams)).toEqual({ entry: '~/a & b', path: '/h/a & b' });
  expect(calls[2].url.searchParams.get('path')).toBe('~/Área');
});
